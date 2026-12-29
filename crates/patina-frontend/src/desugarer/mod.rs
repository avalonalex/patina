// DesugarError is large, but boxing it would add complexity for minimal benefit
#![allow(clippy::result_large_err)]

//! Desugarer: Transform surface syntax (TaggedValue) to core IR (CoreExpr)
//!
//! This module converts Scheme's surface syntax into a minimal core IR.
//! It handles the **6 core forms** that cannot be expressed as macros:
//! - `quote`, `lambda`, `if`, `set!`, `define`, `begin`
//!
//! # Architecture
//!
//! ```text
//! Parser → TaggedValue → Macro Expander → TaggedValue → Desugarer → CoreExpr → Evaluator
//! ```
//!
//! # Design Decision: Core Forms Only
//!
//! **This desugarer intentionally handles ONLY core forms, not derived forms.**
//!
//! ## Why Not Desugar Derived Forms (let, cond, and, or, etc.)?
//!
//! Derived forms like `let`, `cond`, `and`, `or` are **already handled by macros**
//! in `lib/scheme/base-extras.scm`. The macro expander transforms them BEFORE
//! the desugarer runs:
//!
//! ```text
//! (let ((x 1)) x)
//!   → [Macro Expander] → ((lambda (x) x) 1)
//!   → [Desugarer] → CoreExpr::App { func: Lambda {...}, ... }
//! ```
//!
//! **The desugarer never sees "let"** - it's already been transformed by macros!
//!
//! Implementing `desugar_let`, `desugar_cond`, etc. would be:
//! - **Dead code** - Never called in normal operation (macros expand first)
//! - **Redundant** - Same logic as macro definitions
//! - **Misleading** - Suggests desugarer is "macro-independent" when it's not
//!
//! ## What If We Need Macro-Independent Desugaring Later?
//!
//! If we ever need to desugar derived forms without macro expansion
//! (e.g., for testing, bootstrapping, or alternative pipelines), we can
//! add them back. The implementations are straightforward:
//! - `let` → lambda application
//! - `cond` → nested `if`
//! - `and`/`or` → short-circuit `if`
//!
//! But until we have a concrete use case, we keep the desugarer simple
//! and focused on its actual job: translating core forms to IR.
//!
//! ## Core Forms vs Derived Forms
//!
//! | Form | Type | Handled By | Notes |
//! |------|------|------------|-------|
//! | `quote` | Core | Desugarer | Cannot be macro |
//! | `lambda` | Core | Desugarer | Cannot be macro |
//! | `if` | Core | Desugarer | Cannot be macro |
//! | `set!` | Core | Desugarer | Cannot be macro |
//! | `define` | Core | Desugarer | Cannot be macro |
//! | `begin` | Core | Desugarer | Cannot be macro |
//! | `let`, `let*`, `letrec` | Derived | Macros | Expand before desugarer |
//! | `cond`, `case`, `when`, `unless` | Derived | Macros | Expand before desugarer |
//! | `and`, `or` | Derived | Macros | Expand before desugarer |
//! | `do` | Derived | Macros | Expand before desugarer |
//!
//! ## See Also
//! - `lib/scheme/base-extras.scm` - Macro definitions for derived forms
//! - `PRD/phase1/CORE_IR_MIGRATION.md` - Full architecture design

mod declarations;
mod error;
mod quasiquote;
mod utils;

pub use error::{DesugarError, Result};

use crate::source_map::SourceMap;
use patina_core::error::SourceLocation;
use patina_core::scope_trace::RelinkKind;
use patina_core::source_document::ExpansionChain;
use patina_core::walk::OpenNodes;
use patina_core::{
    CoreForm, Cx, Link, LinkKind, Lit, LiteralPool, NamespaceView, RelinkTarget, RelinkedName,
    Value,
};
use patina_ir::{CoreExpr, CoreExprKind};
use patina_macros::IdentifierKey;
use patina_macros::macro_expander::utils::list_to_vec_with_tail;
use patina_runtime::{Environment, HasDiagnostic, ScopeId, ScopeSet};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The context one top-level form is desugared in: the mutation context,
/// which it dereferences to, and what desugaring the form keeps that names
/// its values. Made by `desugar_tagged` for the form and dropped with it, so
/// nothing of the form outlives the context (#704).
pub(crate) struct FormCx<'a, 'gc> {
    cx: &'a mut Cx<'gc>,
    /// The compilation's literal pool, where every heap datum the form
    /// quotes goes (#705): a node holds the entry, the pool roots the datum.
    literals: &'a LiteralPool,
    /// Syntax-to-datum copies shared by every quote in this form, so that a
    /// datum two quotes insert stays one object (`quoted_datum`).
    quoted: HashMap<Value<'gc>, Value<'gc>>,
    /// The forms of each file this form has included, by the file and whether
    /// its case is folded: a body's scan reads a file before the body is
    /// desugared (#1421), and both have to see the same forms.
    included: HashMap<(PathBuf, bool), Rc<[Value<'gc>]>>,
    /// The included files a body's scan is inside, by their forms, innermost
    /// last.
    scanned_files: Vec<Rc<[Value<'gc>]>>,
}

/// What the scan of a body for its definitions keeps beside their names.
#[derive(Default)]
struct BodyScan {
    /// The forms the scan is inside.
    open: OpenNodes,
    /// How often it gave up on an expansion of the form it reads now.
    cuts: usize,
    /// The body binds a macro to the name of a form that the walk over its
    /// written definitions reads, so what that walk took for a definition may
    /// be a use of the macro (#1426).
    rebound: bool,
    /// Whether the scan is one walk that takes the written definitions where
    /// they stand, among the macros the body defines.
    in_order: bool,
}

/// The names a body defines, as a scan of it finds them, each with the scopes
/// its definition is written with.
#[derive(Default)]
struct BodyNames {
    variables: Vec<(Rc<str>, ScopeSet)>,
    /// Only the keywords that have scopes, those a template wrote, which need
    /// the body's as well ([`Desugarer::scope_keywords`]). One that a program
    /// wrote has none of its own, and stands in the body's as a reference to
    /// it does.
    keywords: Vec<(Rc<str>, ScopeSet)>,
}

impl BodyNames {
    /// Take the names `found` in a form of the body, each with the scopes that
    /// `here` says it has outside of that form, or not at all.
    fn take(&mut self, found: BodyNames, here: impl Fn(ScopeSet) -> Option<ScopeSet>) {
        let names = |found: Vec<(Rc<str>, ScopeSet)>| {
            let names = found.into_iter();
            names.filter_map(|(name, scopes)| Some((name, here(scopes)?)))
        };
        self.variables.extend(names(found.variables));
        self.keywords.extend(names(found.keywords));
    }
}

impl<'gc> Deref for FormCx<'_, 'gc> {
    type Target = Cx<'gc>;

    fn deref(&self) -> &Cx<'gc> {
        self.cx
    }
}

impl<'gc> DerefMut for FormCx<'_, 'gc> {
    fn deref_mut(&mut self) -> &mut Cx<'gc> {
        self.cx
    }
}

/// Clears a form's declarations, views and all, when it drops: at the end of
/// `Desugarer::desugar_tagged`, whether the form desugared, failed or
/// unwound. Their declaration cells are values of the form's context, which
/// a collection after it may sweep (#834).
struct ResetDeclarations<'a>(&'a RefCell<declarations::Declarations>);

impl Drop for ResetDeclarations<'_> {
    fn drop(&mut self) {
        // `try_borrow_mut`: an unwind out of a borrow of the table must not
        // panic again here; the borrow's own drop runs first in that case.
        if let Ok(mut declarations) = self.0.try_borrow_mut() {
            *declarations = declarations::Declarations::default();
        }
    }
}

/// Whether a desugared body contributes any definition, looking through
/// `Begin`.
///
/// `begin` splices, so a definition inside one is a definition of the body
/// however deep it sits — and that is not an exotic shape here but the usual
/// one: `define-values` and `define-record-type` both expand to a `begin` of
/// definitions. Testing only the top level of the body saw `(define-values (a
/// b) …)` inside a `let-syntax` as no definition at all and let both names
/// escape into the enclosing body.
///
/// `patina-vm`'s `body_defines::for_each_define` answers the same question
/// over the same type and cannot be shared: it lives downstream of this crate.
fn body_binds_definitions(exprs: &[CoreExpr]) -> bool {
    exprs.iter().any(|e| match &e.kind {
        CoreExprKind::Define { .. } => true,
        CoreExprKind::Begin(inner) => body_binds_definitions(inner),
        _ => false,
    })
}

/// Numbers the top-level forms the desugarers expand, for the expansion
/// chains each makes (`Desugarer::form`). Zero is no form.
static NEXT_FORM: AtomicU64 = AtomicU64::new(1);

/// The use's location `loc` with an expansion of `macro_name` added to its
/// chain, as the output flip's stamp gives an identifier with no location
/// of its own (#794): for an expansion whose form has none (#792). A
/// location with no document holds no chain, and the reader makes none
/// (#794).
fn expanded_at_use(mut loc: SourceLocation, macro_name: &str, form: u64) -> SourceLocation {
    if let Some(span) = &mut loc.span {
        let prefix = ExpansionChain::extendable(span.expansion_chain.as_ref(), form);
        span.expansion_chain = Some(ExpansionChain::extend(
            prefix,
            std::sync::Arc::from(macro_name),
            form,
        ));
    }
    loc
}

/// The spellings one expansion's relinking gave, keyed by the spelling the
/// template wrote, and the scope that says which occurrences they apply to.
struct Renames<'a, 'gc> {
    aliases: &'a HashMap<Rc<str>, Aliases<'gc>>,
    /// The expansion's own scope — see `MacroExpansion::scope`.
    expansion_scope: ScopeId,
    /// Each pair and vector the rewrite has met, with its copy
    /// (`rewrite_refs`).
    met: RefCell<FxHashMap<Value<'gc>, Value<'gc>>>,
}

/// The spellings relinking gave the mentions of one written spelling, each
/// as the symbol its renamed occurrences carry, which no table interns
/// (`Cx::relinked_name`, #790).
enum Aliases<'gc> {
    /// The macro mentions the spelling under one identity, so every
    /// occurrence the expansion introduced is that mention. All a written
    /// macro has, and the usual case for a generated one.
    Sole(RelinkedName<'gc>),
    /// The macro mentions it under several, which only a generated macro can
    /// (`CompiledMacro::inherited_identifiers`), and they need not mean one
    /// binding. Each identity that was relinked, as the scopes the mention
    /// carries in the template — an occurrence in the expansion carries those
    /// and the expansion's scope — with its own spelling.
    PerIdentity(Vec<(ScopeSet, RelinkedName<'gc>)>),
}

/// `name` as relinking spells the mention `identity` of it by a macro defined
/// in `def_env` (#837): `name.<environment id>`, then `-<scope id>` for each
/// scope the mention carries, then `.<environment id>` again for as long as
/// `taken` has the candidate.
///
/// A function, and nothing remembers what it answered: the spelling is bound
/// nowhere and interned nowhere, so it is no name to any reader. It is what
/// tells a relinked identifier from the others that carry its expansion's
/// scope, in the form's table (`EarlyBinding::relinked`), and only the
/// macro's own templates write those: `taken` is what keeps it clear of the
/// names they write and of the spellings the same expansion has already
/// given, so that within one expansion a spelling means one binding. Across
/// expansions the table's guard separates them. Only `%identifier-position`
/// compares the spellings of two, to tell apart fields that have one name
/// (#887).
fn relink_spelling(
    name: &str,
    def_env: &Environment,
    identity: &ScopeSet,
    taken: impl Fn(&str) -> bool,
) -> Rc<str> {
    use std::fmt::Write;
    let id = def_env.env_id();
    let mut spelling = format!("{name}.{id}");
    for scope in identity.iter() {
        let _ = write!(spelling, "-{}", scope.0);
    }
    while taken(&spelling) {
        let _ = write!(spelling, ".{id}");
    }
    Rc::from(spelling)
}

/// Whether relinking may not give `candidate` to a mention of `compiled`'s
/// (`relink_spelling`'s `taken`): it is a name the macro's own templates
/// write, or one an enclosing expansion put in them, either of which the
/// expansion introduces under its own scope as it does the mention; or it
/// is one of the spellings `given` to another mention in this expansion.
fn spelling_is_taken(
    compiled: &patina_core::CompiledMacro,
    given: &[Rc<str>],
    candidate: &str,
) -> bool {
    compiled.template_symbols.contains(candidate)
        || compiled.inherited_identifiers.contains_key(candidate)
        || given.iter().any(|spelling| &**spelling == candidate)
}

/// The spelling a head must have for `(apply f args)` to be lowered to
/// `CoreExpr::Apply`, and the name the `apply` primitive is registered under
/// — the filter in front of, and the answer to, the binding check that decides
/// the lowering (`Desugarer::head_is_the_apply_primitive`, #443).
const APPLY: &str = "apply";

/// Desugarer converts Value (surface syntax) to CoreExpr (core IR)
///
/// **Macro-Aware Design**: The desugarer can optionally take an environment
/// to enable macro expansion during desugaring. This allows the desugarer to:
/// 1. Check if a form is a macro
/// 2. Expand the macro
/// 3. Recursively desugar the expanded result
///
/// This approach means we don't need to pre-expand all macros before desugaring.
/// The desugarer handles macro expansion selectively, only when encountering
/// macro calls during the desugaring process.
///
/// **Scope-Based Hygiene**: The desugarer tracks a current scope set that
/// accumulates as we enter binding forms (lambda, let-syntax, etc.). This
/// enables scope-based hygiene lookup where identifiers carry scope information.
///
/// **Name Shadowing**: a local binding is recorded in the environment at the
/// scopes of the body that binds it, so shadowing is resolution: in
/// `(let ((let odd?)) (let 8))` the inner `let` resolves to the variable, not
/// the macro.
/// What a head symbol, variable reference, `set!` target or transformer's
/// head names, when it names syntax rather than a value.
///
/// Returned by [`Desugarer::resolve_syntax`], which is the single place that
/// decides. Head position acts on both variants, a variable reference and a
/// `set!` target refuse both, and the head of a transformer has to be the
/// keyword `syntax-rules`.
enum SyntaxRef<'gc> {
    CoreSyntax(CoreForm),
    /// A macro: its object, which holds the literals its rules name (#718),
    /// and the object's body.
    Macro(Value<'gc>, Rc<patina_core::CompiledMacro>),
}

impl SyntaxRef<'_> {
    /// How to name this in a diagnostic.
    fn describe(&self) -> &'static str {
        match self {
            SyntaxRef::CoreSyntax(_) => "a syntactic keyword",
            SyntaxRef::Macro(..) => "a macro",
        }
    }
}

/// What a name means to a macro's environment, where a namespace here
/// imports that very location: the location, and the link to the record the
/// macro's environment finds for the name, pooled in this form's pool
/// (`Desugarer::import_of`, #837).
type ImportOf = Option<(patina_core::BindingLocation, Link)>;

/// What early binding (#438, `Desugarer::early_bound`) has to remember across
/// one top-level form. Shared, not cloned, with the child desugarers made for
/// nested scopes, and emptied when `desugar_tagged` returns.
#[derive(Default)]
struct EarlyBinding {
    /// The scope of each expansion, in this form, of a macro defined in
    /// another program or library, with the environment it was defined in.
    foreign: RefCell<FxHashMap<ScopeId, Rc<Environment>>>,
    /// Whether this form linked a reference early, which is what tells
    /// settling it has something to take back.
    linked: Cell<bool>,
    /// Per macro environment, then name: the location the name means there
    /// and the link to its record there, where a namespace here imports that
    /// location, or `None` where it is not an import to bind. Pool indices
    /// and locations, never a handle: each `Link` is an entry of the pool of
    /// the form that made it, which `finish_form` forgets with the form; the
    /// memo is also emptied mid-form wherever a top-level variable is
    /// declared or an import runs, so one record may be pooled twice in a
    /// form, which is one operand still: the backends key a linked operand
    /// by its record, not by its entry. Two levels so that a hit is looked
    /// up by `&str`, without minting a key — this is asked once per reference
    /// a library macro makes, and with the default hasher and a cloned key it
    /// was most of what early binding cost. Not keyed by the namespace here
    /// as well: every desugarer that shares this one desugars one form in one
    /// environment, or a frame made under it, so all hang from the same
    /// nearest namespace (#835).
    imports: RefCell<FxHashMap<u64, FxHashMap<Rc<str>, ImportOf>>>,
    /// The definitions this form's expansions introduced: name, and scopes.
    introduced: RefCell<Vec<(Rc<str>, ScopeSet)>>,
    /// The identifiers this form's expansions relinked (#837): the scope of
    /// the expansion that relinked each, its guard, then the spelling the
    /// identifier was given there. An identifier is one of them only if it
    /// carries the guard, which the expander puts on what a template
    /// introduced and on nothing a use site wrote, and is spelled so. Pool
    /// indices and names, never a handle; emptied by `finish_form`.
    relinked: RefCell<FxHashMap<ScopeId, FxHashMap<Rc<str>, Relinked>>>,
    /// Whether `relinked` holds anything: the test in front of every lookup
    /// of it, so that a form that relinks nothing pays one load for each.
    any_relinked: Cell<bool>,
    /// The relinked references this form emitted: the spelling the template
    /// wrote, which the emitted node carries, the occurrence's scopes, and
    /// the spelling relinking gave it. What settling needs to give a
    /// reference back to the spelling its definition has
    /// (`Desugarer::settle_early_bindings`).
    relinked_emits: RefCell<Vec<RelinkedEmit>>,
    /// The form a body scan runs inside (`for_scan`), whose relinked
    /// identifiers the scan reads beneath its own; `None` for a form's own.
    outer: Option<Rc<EarlyBinding>>,
}

/// What one expansion's relinking gave one spelling (#837).
#[derive(Clone)]
struct Relinked {
    /// The link to the target's record, in this form's pool
    /// (`LinkKind::Relinked`).
    link: Link,
    /// The spelling the template has, for the emitted node: what was written
    /// there, or what an earlier relinking gave it (`written_spelling`).
    written: Rc<str>,
}

/// One mention relinking decides (`Desugarer::note_relinked`): the spelling
/// a macro's templates wrote, under one of the identities they mention it
/// by, in one expansion.
struct Mention<'a> {
    /// The expansion's scope, the guard of its entries in the form's table.
    guard: ScopeId,
    /// The spelling the templates wrote.
    name: &'a Rc<str>,
    /// The scopes the mention carries in the template.
    identity: &'a ScopeSet,
}

/// A relinked reference a form emitted (`EarlyBinding::relinked_emits`).
struct RelinkedEmit {
    /// The spelling the template wrote, which the node carries.
    written: Rc<str>,
    /// The occurrence's scopes.
    scopes: ScopeSet,
    /// The spelling relinking gave it.
    spelling: Rc<str>,
}

/// What tells the fields of a record apart
/// (`Desugarer::desugar_identifier_position_tagged`).
struct FieldIdentity<'gc> {
    /// The field's name as data.
    name: Value<'gc>,
    /// Its scopes, which with the name say which identifier it is.
    scopes: ScopeSet,
    /// Its spelling in the expansion.
    spelling: Rc<str>,
}

/// What `Desugarer::settle_early_bindings` reads of a finished form.
struct FinishedForm {
    /// The definitions it introduced: name, and scopes.
    introduced: Vec<(Rc<str>, ScopeSet)>,
    /// Whether it linked a reference early.
    linked: bool,
    /// The relinked references it emitted.
    relinked_emits: Vec<RelinkedEmit>,
}

impl EarlyBinding {
    /// Whether no form is in progress — what `desugar_tagged` finds on entry.
    fn is_idle(&self) -> bool {
        self.foreign.borrow().is_empty()
            && !self.linked.get()
            && self.imports.borrow().is_empty()
            && self.introduced.borrow().is_empty()
            && self.relinked.borrow().is_empty()
            && !self.any_relinked.get()
            && self.relinked_emits.borrow().is_empty()
    }

    /// Forget the form, handing back what settling it needs.
    fn finish_form(&self) -> FinishedForm {
        self.foreign.borrow_mut().clear();
        self.imports.borrow_mut().clear();
        self.relinked.borrow_mut().clear();
        self.any_relinked.set(false);
        FinishedForm {
            introduced: std::mem::take(&mut *self.introduced.borrow_mut()),
            linked: self.linked.replace(false),
            relinked_emits: std::mem::take(&mut *self.relinked_emits.borrow_mut()),
        }
    }

    /// The guard and the pooled link of the identifier `name` at `scopes`,
    /// if an expansion of this form relinked it (#837): the entry under the
    /// **oldest** scope the identifier carries that has the spelling.
    ///
    /// At most one of its scopes has it: the identifier was renamed by one
    /// expansion, whose scope it has carried since, and an expansion that
    /// emitted it again relinked its own mentions under spellings of their
    /// own. Asserted in debug builds.
    ///
    /// A body scan's table is asked first, then the form's it runs inside.
    fn relinked(&self, name: &str, scopes: &ScopeSet) -> Option<(ScopeId, Link)> {
        let found = {
            let table = self.relinked.borrow();
            let mut answers = scopes.iter().filter_map(|scope| {
                let entry = table.get(scope)?.get(name)?;
                Some((*scope, entry.link))
            });
            let found = answers.next();
            debug_assert!(
                found.is_none() || answers.next().is_none(),
                "two expansions of one form relinked `{name}` at {scopes}"
            );
            found
        };
        found.or_else(|| self.outer.as_ref()?.relinked(name, scopes))
    }

    /// The spelling the template wrote for the entry
    /// [`relinked`](Self::relinked) answered under `guard`.
    fn written(&self, guard: ScopeId, name: &str) -> Rc<str> {
        let own = self
            .relinked
            .borrow()
            .get(&guard)
            .and_then(|spellings| spellings.get(name))
            .map(|entry| Rc::clone(&entry.written));
        own.unwrap_or_else(|| {
            self.outer
                .as_ref()
                .expect("the entry `relinked` answered")
                .written(guard, name)
        })
    }

    /// Whether the table, or the form's a scan runs inside, has an entry
    /// for `spelling` under `guard`.
    fn has_relinked(&self, guard: ScopeId, spelling: &str) -> bool {
        self.relinked
            .borrow()
            .get(&guard)
            .is_some_and(|spellings| spellings.contains_key(spelling))
            || self
                .outer
                .as_ref()
                .is_some_and(|outer| outer.has_relinked(guard, spelling))
    }

    /// What a body scan inside the form `outer` remembers (#837): a table
    /// of its own, empty, for the scan's expansions, which are thrown away
    /// with it, over the form's, which the scan reads and never writes. So
    /// a body whose forms are headed by a keyword the enclosing expansion
    /// relinked is scanned as it will be desugared, and nothing speculative
    /// reaches the real form.
    fn for_scan(outer: &Rc<EarlyBinding>) -> Rc<EarlyBinding> {
        let scan = EarlyBinding {
            outer: Some(Rc::clone(outer)),
            ..EarlyBinding::default()
        };
        scan.any_relinked.set(outer.any_relinked.get());
        Rc::new(scan)
    }

    /// Record that the expansion whose scope is `guard` relinked an
    /// identifier it spelled `spelling`.
    fn relink(&self, guard: ScopeId, spelling: Rc<str>, relinked: Relinked) {
        self.relinked
            .borrow_mut()
            .entry(guard)
            .or_default()
            .insert(spelling, relinked);
        self.any_relinked.set(true);
    }
}

/// What `Desugarer::compile_syntax_rules_tagged` answers: a transformer's
/// compiled body, the literals its rules name by index, and the relinked
/// identifiers among them, each with its record (#837).
type CompiledTransformer<'gc> = (
    patina_macros::CompiledMacro,
    Vec<Value<'gc>>,
    Vec<patina_core::Carried<'gc>>,
);

/// How a reference was answered (`Desugarer::resolve_reference`). `Copy`:
/// every reference takes one back, and none of them should drop a string
/// for it.
#[derive(Clone, Copy)]
enum Reached {
    /// A binding whose scopes select it.
    Scoped,
    /// Its spelling, in the environment.
    ByName,
    /// The record an expansion of this form relinked it to (#837), pooled.
    Relinked(Link),
}

/// Where definitions in a splicing syntax form belong. Its keyword scopes
/// distinguish local macros, but are not part of the enclosing definitions.
#[derive(Clone)]
struct SplicingContext {
    env: Rc<Environment>,
    scopes: ScopeSet,
    keyword_scopes: Vec<ScopeId>,
}

/// What the desugarer calls to load and install an import set into an
/// environment. It takes the form's context, through which the staged
/// import's bindings are copied into the target (`Cx::copy_binding`), each
/// namespace step borrowing the context's heap (#834).
type ImportHandler<'a> =
    dyn for<'gc> Fn(&crate::ImportSet, &Rc<Environment>, &mut Cx<'gc>) -> Result<()> + 'a;

/// What turns parsed forms into `CoreExpr`: expanding macros, resolving
/// identifiers against scope sets, and compiling `define-syntax`.
///
/// **The raw layer** (#831): outside the embedding API's promise
/// (`docs/README.md`, "Changing the embedding API"), though
/// `patina-interpreter` re-exports it. Its methods change without a
/// deprecated twin.
pub struct Desugarer<'a> {
    /// The environment head symbols resolve in.
    ///
    /// Not optional: since core syntactic keywords became bindings and the
    /// spelling fallback was deleted, a desugarer without an environment could
    /// not desugar `(quote x)` — it would compile a call to an unbound
    /// `quote`. `patina_runtime::stdlib::seed_core_syntax` makes one holding
    /// exactly the keywords: the desugarer's equivalent of
    /// `(null-environment)`.
    env: Rc<Environment>,

    /// Current scope set for scope-based hygiene
    /// Accumulates scopes as we enter binding forms
    current_scopes: ScopeSet,

    /// Optional source map for looking up source positions of parsed forms
    source_map: Option<Rc<RefCell<SourceMap>>>,

    /// Virtual filesystem for `include` / `include-ci` forms.
    /// Defaults to `NativeFs` when not explicitly set.
    fs: std::sync::Arc<dyn patina_core::FileSystem>,

    /// Directories a relative `include` path is resolved against, innermost
    /// last: the directory of the file being desugared, then of each file an
    /// `include` has opened on the way here. Shared (not cloned) with the
    /// child desugarers made for nested scopes, so an `include` inside a
    /// `let-syntax` body pushes and pops the same stack. Empty for a program
    /// that has no file (the REPL, `eval`), where the cwd is what is left.
    include_dirs: Rc<RefCell<Vec<std::path::PathBuf>>>,

    /// See [`EarlyBinding`].
    early: Rc<EarlyBinding>,

    /// Lookup-only declarations, shared across this form and discarded on exit.
    declarations: Rc<RefCell<declarations::Declarations>>,

    /// The forms being desugared, outermost first — so that one met again
    /// inside itself is refused (`desugar_open_form`). Shared with the child
    /// desugarers made for nested scopes, like `early`, since a form's
    /// elements are desugared by them.
    open_forms: Rc<RefCell<OpenNodes>>,

    /// The number of the top-level form being desugared, which the
    /// expansion chains it makes record (`ExpansionChain::form`): an
    /// expansion extends only a chain its own form made (#612). Shared with
    /// the child desugarers.
    form: Rc<Cell<u64>>,

    splicing: Option<Rc<SplicingContext>>,
    /// Splicing forms behave as ordinary local syntax in operand positions.
    definition_context: Cell<bool>,
    /// Imports are declarations only at top level, including spliced forms.
    /// A lambda body is a definition context but is not an import context.
    top_level: Cell<bool>,
    import_handler: Option<&'a ImportHandler<'a>>,
}

impl<'a> Desugarer<'a> {
    /// Create a new desugarer with macro expansion support
    ///
    /// This allows the desugarer to expand macros as it encounters them.
    /// The environment is used to look up macro definitions.
    ///
    /// The desugarer compiles `define-syntax` immediately during desugaring
    /// and installs macros in the environment, returning `CoreExpr::Literal(Unspecified)`.
    pub fn with_env(env: Rc<Environment>) -> Self {
        Self {
            env,
            current_scopes: ScopeSet::new(),
            source_map: None,
            fs: std::sync::Arc::new(patina_core::NativeFs),
            include_dirs: Rc::new(RefCell::new(Vec::new())),
            early: Rc::default(),
            declarations: Rc::default(),
            open_forms: Rc::default(),
            form: Rc::default(),
            splicing: None,
            definition_context: Cell::new(true),
            top_level: Cell::new(true),
            import_handler: None,
        }
    }

    /// Create a new desugarer with environment and source map
    ///
    /// The source map is used to look up source positions recorded by the parser.
    /// These positions are attached to the resulting CoreExpr nodes.
    pub fn with_env_and_source_map(
        env: Rc<Environment>,
        source_map: Rc<RefCell<SourceMap>>,
    ) -> Self {
        Self {
            env,
            current_scopes: ScopeSet::new(),
            source_map: Some(source_map),
            fs: std::sync::Arc::new(patina_core::NativeFs),
            include_dirs: Rc::new(RefCell::new(Vec::new())),
            early: Rc::default(),
            declarations: Rc::default(),
            open_forms: Rc::default(),
            form: Rc::default(),
            splicing: None,
            definition_context: Cell::new(true),
            top_level: Cell::new(true),
            import_handler: None,
        }
    }

    /// Set the virtual filesystem for `include` handling.
    pub fn with_fs(mut self, fs: std::sync::Arc<dyn patina_core::FileSystem>) -> Self {
        self.fs = fs;
        self
    }

    /// Name the directory of the file whose forms this desugarer will see,
    /// so a relative `include` inside them resolves beside that file. The
    /// library loaders call this with the `.sld`'s directory; without it the
    /// only candidate is the current working directory.
    pub fn with_include_base(self, dir: std::path::PathBuf) -> Self {
        self.include_dirs.borrow_mut().push(dir);
        self
    }

    /// [`Self::with_include_base`] for a library's source path, when there is
    /// one — the shape every library loader has in hand. One helper so the
    /// three loaders (VM backend, VM runtime, tree-walker) cannot drift.
    pub fn with_include_base_of(self, source: Option<&std::path::Path>) -> Self {
        match source.and_then(|p| p.parent()) {
            Some(dir) if !dir.as_os_str().is_empty() => self.with_include_base(dir.to_path_buf()),
            _ => self,
        }
    }

    /// Create a new desugarer with environment and specific scope set
    ///
    /// Used when creating child desugarers that inherit scope context.
    pub fn with_env_and_scopes(env: Rc<Environment>, scopes: ScopeSet) -> Self {
        Self {
            env,
            current_scopes: scopes,
            source_map: None,
            fs: std::sync::Arc::new(patina_core::NativeFs),
            include_dirs: Rc::new(RefCell::new(Vec::new())),
            early: Rc::default(),
            declarations: Rc::default(),
            open_forms: Rc::default(),
            form: Rc::default(),
            splicing: None,
            definition_context: Cell::new(true),
            top_level: Cell::new(true),
            import_handler: None,
        }
    }

    /// The environment head symbols resolve in, whose heap is the one a
    /// form this desugarer expands must be read on.
    pub fn env(&self) -> &Rc<Environment> {
        &self.env
    }

    /// Get the current scope set
    pub fn current_scopes(&self) -> &ScopeSet {
        &self.current_scopes
    }

    /// Create a child desugarer with an additional scope
    ///
    /// Used when entering a binding form (lambda, let-syntax, etc.)
    #[allow(dead_code)]
    fn with_fresh_scope(&self) -> (Self, ScopeId) {
        let scope = ScopeId::fresh();
        let new_scopes = self.current_scopes.with_scope(scope);
        let desugarer = Self {
            env: self.env.clone(),
            current_scopes: new_scopes,
            source_map: self.source_map.clone(),
            fs: self.fs.clone(),
            include_dirs: self.include_dirs.clone(),
            early: Rc::clone(&self.early),
            declarations: self.declarations.clone(),
            open_forms: Rc::clone(&self.open_forms),
            form: self.form.clone(),
            splicing: self.splicing.clone(),
            definition_context: Cell::new(self.definition_context.get()),
            top_level: Cell::new(self.top_level.get()),
            import_handler: self.import_handler,
        };
        (desugarer, scope)
    }

    /// Put `binding_scope` on this body's references to the names `binders`
    /// binds. A reference a template made to a name that same template binds
    /// carries the template's scopes, never this form's, so without this the
    /// binding installed below is unreachable from it.
    fn scope_body<'gc>(
        binders: &[(Rc<str>, ScopeSet)],
        body_tvs: &[Value<'gc>],
        binding_scope: ScopeId,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Vec<Value<'gc>> {
        let names: HashSet<Rc<str>> = binders.iter().map(|(name, _)| name.clone()).collect();
        if names.is_empty() {
            return body_tvs.to_vec();
        }
        body_tvs
            .iter()
            .map(|&form| patina_macros::add_scope_to_bound_names(form, &names, binding_scope, cx))
            .collect()
    }

    /// Put `binding_scope`, the scope of the body `forms`, on the names of the
    /// `keywords` it defines, where they are defined and where they are used
    /// (#1508). It answers whether that changed a form.
    ///
    /// A template gives one scope set to all that it writes. A keyword it
    /// defines in a body and a definition it writes outside of that body for
    /// the same name therefore had the same scopes, and no reference could
    /// say which one it means. With the body's scope, one that is written in
    /// the body means the body's, and one that a macro from outside puts there
    /// has not got the scope and means the one outside.
    ///
    /// Only an identifier with the very scopes of the definition is the same
    /// name. By the spelling, as [`scope_body`] goes, a keyword that the use
    /// of the macro names would capture what the template means by a name of
    /// its own that is written alike.
    ///
    /// [`scope_body`]: Self::scope_body
    fn scope_keywords<'gc>(
        keywords: &[(Rc<str>, ScopeSet)],
        forms: &mut [Value<'gc>],
        binding_scope: ScopeId,
        cx: &mut FormCx<'_, 'gc>,
    ) -> bool {
        let mut unscoped = patina_macros::SameIdentifiers::new();
        for (name, scopes) in keywords {
            if !scopes.contains(&binding_scope) {
                let same_name = unscoped.entry(Rc::clone(name)).or_default();
                same_name.push(scopes.clone());
            }
        }
        if unscoped.is_empty() {
            return false;
        }
        let mut changed = false;
        for form in forms {
            let scoped =
                patina_macros::add_scope_to_identifiers(*form, &unscoped, binding_scope, cx);
            changed |= scoped != *form;
            *form = scoped;
        }
        changed
    }

    fn enter_binding_form(
        &self,
        binders: impl IntoIterator<Item = (Rc<str>, ScopeSet)>,
        binding_scope: ScopeId,
        cx: &Cx<'_>,
    ) -> Self {
        let binders: Vec<(Rc<str>, ScopeSet)> = binders.into_iter().collect();
        let new_scopes = self.current_scopes.with_scope(binding_scope);

        // A local binding is a binding. Recording it in the environment at the
        // body's scope set is what lets `resolve_syntax` answer by ordinary
        // set-of-scopes resolution — innermost wins, because the innermost
        // binder's scope set is the largest one the reference contains — with
        // no separate shadowing rule to keep in step. The value is a marker:
        // nothing reads it, and all that matters is that it is neither core
        // syntax nor a macro, so a name bound here answers "not syntax".
        // An empty scope set would not make a narrow binding, it would make a
        // global one: `insert_scoped` treats "no scopes" as "not scoped" and
        // falls through to `define`. Every binding form must therefore hand a
        // fresh scope down with its names; asserting it here is what turns a
        // future omission into a test failure instead of a captured keyword.
        debug_assert!(
            binders.is_empty() || !new_scopes.is_empty(),
            "local bindings need a scope of their own: {:?}",
            binders.iter().map(|(name, _)| name).collect::<Vec<_>>()
        );
        // A child environment even when this body binds no names, because the
        // body is still a body: an internal `define-syntax` installs itself in
        // `self.env`, so reusing the parent is what let `(define (f) (define-
        // syntax m …) …)` leak `m` into the enclosing environment. Keeping the
        // parent when the formals happened to be empty, and not otherwise, made
        // that depend on an unrelated property of the lambda.
        let env = if new_scopes.is_empty() {
            self.env.clone()
        } else {
            #[expect(
                clippy::disallowed_methods,
                reason = "[cx] a body's expansion environment, held across no re-entry: a body is \
                          not an import context (`top_level` is false, so `desugar_import_tagged` \
                          refuses one), and expansion reaches no other safe point, so no Scheme \
                          runs while it lives. Its binders are bound to `UNSPECIFIED`; a macro an \
                          internal `define-syntax` binds here outlives it only through a live \
                          macro's definition environment, which the collector traces"
            )]
            let child = Rc::new(Environment::child_frame(self.env.clone()));
            for (name, as_written) in &binders {
                // Each binder at the scopes it was *written* with plus this
                // form's — the rule `desugar_let_syntax_impl_tagged` states
                // for a keyword. A binder written in source carries none of
                // its own and stands in the accumulated scopes.
                let scopes = if as_written.is_empty() {
                    new_scopes.clone()
                } else {
                    as_written.with_scope(binding_scope)
                };
                // A frame's own binding, through a shared context: it takes
                // no borrow of the heap and allocates nothing (#834).
                cx.define_with_scopes_in_frame(
                    NamespaceView::of(&child),
                    name.to_string(),
                    scopes,
                    Value::UNSPECIFIED,
                );
            }
            child
        };

        Self {
            env,
            current_scopes: new_scopes,
            source_map: self.source_map.clone(),
            fs: self.fs.clone(),
            include_dirs: self.include_dirs.clone(),
            early: Rc::clone(&self.early),
            declarations: self.declarations.clone(),
            open_forms: Rc::clone(&self.open_forms),
            form: self.form.clone(),
            splicing: None,
            definition_context: Cell::new(true),
            top_level: Cell::new(false),
            import_handler: self.import_handler,
        }
    }

    /// The names a body's internal definitions bind.
    ///
    /// R7RS §5.3.2 gives internal definitions `letrec*` scope: they bind over
    /// the *whole* body, so `(define (f) (define if 3) (+ if 1))` is a legal
    /// program in which `if` is a variable in both forms. That has to be known
    /// before any form is desugared — otherwise the definition's own body, and
    /// every later form, still resolves the name to whatever the enclosing
    /// environment calls it, which since #89 means the value-position check
    /// rejects a legal program and head position silently picks the core form
    /// over the local binding.
    ///
    /// Only definitions *written* in the body are seen here. The ones a macro
    /// use expands into (`define-values`, `define-record-type`) are found by
    /// [`produced_definition_names`] once these are entered.
    ///
    /// [`produced_definition_names`]: Self::produced_definition_names
    fn body_definition_names<'gc>(
        &self,
        body_tvs: &[Value<'gc>],
        cx: &mut FormCx<'_, 'gc>,
        scan: &mut BodyScan,
    ) -> BodyNames {
        let mut names = BodyNames::default();
        for tv in body_tvs {
            self.collect_definition_names(*tv, cx, &mut names, scan);
        }
        names
    }

    /// Enter a body's own definitions, which bind over all of it: the ones
    /// written there, and then the ones its macro uses produce. `self` has
    /// entered the body, whose scope is `binding_scope`.
    fn enter_body_definitions<'gc>(
        &self,
        body_tvs: &[Value<'gc>],
        binding_scope: ScopeId,
        cx: &mut FormCx<'_, 'gc>,
    ) -> (Self, Vec<Value<'gc>>) {
        let mut scan = BodyScan::default();
        let defined = self.body_definition_names(body_tvs, cx, &mut scan);
        if !scan.rebound {
            let (body, mut forms) = self.enter_found_names(defined, body_tvs, binding_scope, cx);
            let produced = body.produced_definition_names(&mut forms, binding_scope, cx, &mut scan);
            if !scan.rebound {
                return body.enter_found_names(produced, &forms, binding_scope, cx);
            }
        }
        // The body binds its own macro to `define`, or to another form that
        // the first walk reads. So `(define when 1)` may be a use of the macro
        // that defines nothing, and only what stands before it tells (#1426):
        // read the body again, in one walk that takes its forms in order.
        let mut scan = BodyScan {
            in_order: true,
            ..BodyScan::default()
        };
        let mut forms = body_tvs.to_vec();
        let names = self.produced_definition_names(&mut forms, binding_scope, cx, &mut scan);
        self.enter_found_names(names, &forms, binding_scope, cx)
    }

    /// Enter `names`, which a scan of the body `body_tvs` found: its variables
    /// as [`enter_binding_form`] enters any other names, and of its keywords
    /// only the scope, since each is bound when its definition is reached. A
    /// body in which it found no variables gets no extra environment.
    ///
    /// [`enter_binding_form`]: Self::enter_binding_form
    fn enter_found_names<'gc>(
        &self,
        names: BodyNames,
        body_tvs: &[Value<'gc>],
        binding_scope: ScopeId,
        cx: &mut FormCx<'_, 'gc>,
    ) -> (Self, Vec<Value<'gc>>) {
        let mut body_tvs = Self::scope_body(&names.variables, body_tvs, binding_scope, cx);
        Self::scope_keywords(&names.keywords, &mut body_tvs, binding_scope, cx);
        let body = if names.variables.is_empty() {
            self.with_new_env(Rc::clone(&self.env), self.current_scopes.clone())
        } else {
            self.enter_binding_form(names.variables, binding_scope, cx)
        };
        (body, body_tvs)
    }

    /// The names a body's *macro uses* define — `define-values`,
    /// `define-record-type`, anything whose expansion is a definition — which
    /// [`body_definition_names`] cannot see, since it reads the forms as
    /// written.
    ///
    /// Without them the body's desugar-time reads went wrong in both
    /// directions chibi and Gauche get right: a body-local `else` from
    /// `define-values` or a record accessor was matched as `cond`'s literal,
    /// even from a procedure defined before it, and a body-local `when` was
    /// refused as syntax used as a value.
    ///
    /// Each body form whose head names a macro is expanded here only to read
    /// what it defines, and the expansion is thrown away: the form is
    /// desugared from its original text, and expanded again, with every name
    /// found here bound. That is one extra expansion per macro use at a body's
    /// top level, and it keeps this a pre-pass — nothing it does is visible
    /// except the names. Source stamping is skipped; what the scan's
    /// expansions relink goes in a table of the scan's own
    /// (`EarlyBinding::for_scan`), so library-private syntax is recognized
    /// and nothing of it reaches the form.
    /// An expansion that fails is ignored, since the dispatch
    /// that desugars the form expands it again and reports the failure.
    ///
    /// Only names from the use site are kept. A name the expansion introduced
    /// carries the scope that expansion minted, and the real expansion mints
    /// a different one, so nothing could reach a binding recorded for it here.
    ///
    /// Asked after the written definitions are entered, so a macro use is
    /// expanded, and its literals are matched, as the real desugar will do it.
    /// In order (`BodyScan::in_order`), it is asked of the body alone, and
    /// takes the written definitions too.
    ///
    /// It can find a keyword that has not got the body's scope yet
    /// ([`scope_keywords`]). A use of it may then have been taken for one of
    /// another definition, so `body_tvs` get the scope and are read again.
    /// That ends, since fewer names are without the scope each time.
    ///
    /// [`body_definition_names`]: Self::body_definition_names
    /// [`scope_keywords`]: Self::scope_keywords
    fn produced_definition_names<'gc>(
        &self,
        body_tvs: &mut [Value<'gc>],
        binding_scope: ScopeId,
        cx: &mut FormCx<'_, 'gc>,
        scan: &mut BodyScan,
    ) -> BodyNames {
        loop {
            let names = self.scan_produced_names(body_tvs, cx, scan);
            if !Self::scope_keywords(&names.keywords, body_tvs, binding_scope, cx) {
                return names;
            }
        }
    }

    /// One reading of a body for [`Self::produced_definition_names`].
    fn scan_produced_names<'gc>(
        &self,
        body_tvs: &[Value<'gc>],
        cx: &mut FormCx<'_, 'gc>,
        scan: &mut BodyScan,
    ) -> BodyNames {
        // The scan may bind a splice's private keywords and define-syntax
        // forms to discover later definitions. None of those speculative
        // bindings should escape into the real expansion environment.
        #[expect(
            clippy::disallowed_methods,
            reason = "[cx] a speculative scan's environment, dropped when the scan ends and held \
                      across no re-entry: the scan only expands macros and reads names, over a \
                      body, which is not an import context (`top_level` is false), and expansion \
                      reaches no other safe point, so no Scheme runs while it lives"
        )]
        let mut probe = self.with_new_env(
            Rc::new(Environment::child_frame(self.env.clone())),
            self.current_scopes.clone(),
        );
        probe.early = EarlyBinding::for_scan(&self.early);
        probe.declarations = Rc::new(RefCell::new(self.declarations.borrow().clone()));
        let mut names = BodyNames::default();
        for tv in body_tvs {
            scan.cuts = 0;
            probe.collect_produced_names(*tv, cx, &mut names, 0, scan);
        }
        names
    }

    /// Add the names the macro uses in `tv` define to `out`, descending through
    /// `begin`, the clause a `cond-expand` takes, the files an `include` names
    /// and each expansion, with the macros `tv` defines. `depth` bounds a macro
    /// that expands into a use of itself forever, which the real desugar would
    /// not finish either, and `cuts` counts the times it did: one that expands
    /// into two such uses reaches the bound 2^65 times, so after a few the rest
    /// is not scanned.
    ///
    /// A form reached again inside itself — a datum label can write one — is
    /// not scanned again, and a circular `begin` is scanned once round (#459):
    /// the desugar that follows refuses both.
    fn collect_produced_names<'gc>(
        &self,
        tv: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
        out: &mut BodyNames,
        depth: usize,
        scan: &mut BodyScan,
    ) {
        // One more than 64, for the step `define-record-type` takes to hand
        // each field the list of all (#887).
        const DEPTH_LIMIT: usize = 65;
        const CUT_LIMIT: usize = 64;
        if depth > DEPTH_LIMIT {
            scan.cuts += 1;
            return;
        }
        // Nor is one nested past the limit code is held to (#617): the
        // desugar that follows refuses it too. The scan grows its stack
        // until then.
        if scan.cuts > CUT_LIMIT
            || !tv.is_pair()
            || scan.open.depth() >= patina_core::walk::MAX_FORM_DEPTH
            || !scan.open.enter(tv.tagged())
        {
            return;
        }
        patina_core::walk::ensure_sufficient_stack(|| {
            self.collect_produced_names_of_form(tv, cx, out, depth, scan)
        });
        scan.open.leave();
    }

    /// [`Self::collect_produced_names`] for a pair it has entered.
    fn collect_produced_names_of_form<'gc>(
        &self,
        tv: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
        out: &mut BodyNames,
        depth: usize,
        scan: &mut BodyScan,
    ) {
        let (head, cdr) = { cx.get_pair(tv) };
        let Some((head_name, head_scopes)) = self.identifier_of(head, cx) else {
            return;
        };
        match self
            .resolve_syntax(&head_name, &head_scopes, cx)
            .ok()
            .flatten()
        {
            Some(SyntaxRef::CoreSyntax(CoreForm::DefineSyntax)) => {
                // A body can define a macro that generates a later variable
                // definition, or that hides an outer one which would (#1406,
                // #1380). Compile only in this scan's isolated environment;
                // real desugaring still reports any error with source context.
                let _ = self.desugar_define_syntax_tagged(cdr, cx);
                if scan.in_order {
                    out.keywords.extend(self.defined_scoped_keyword(cdr, cx));
                }
            }
            Some(SyntaxRef::CoreSyntax(CoreForm::Define)) if scan.in_order => {
                if let Some(binder) = self.defined_name(cdr, cx) {
                    self.bind_found_names(std::slice::from_ref(&binder), cx);
                    out.variables.push(binder);
                }
            }
            Some(SyntaxRef::CoreSyntax(
                form @ (CoreForm::SplicingLetSyntax | CoreForm::SplicingLetrecSyntax),
            )) => {
                let Ok((body, forms)) = self.prepare_local_syntax(
                    cdr,
                    cx,
                    form == CoreForm::SplicingLetrecSyntax,
                    true,
                ) else {
                    return;
                };
                let mut found = BodyNames::default();
                for form in forms {
                    if !scan.in_order {
                        let written = found.variables.len();
                        body.collect_definition_names(form, cx, &mut found, scan);
                        body.bind_found_names(&found.variables[written..], cx);
                    }
                    body.collect_produced_names(form, cx, &mut found, depth + 1, scan);
                }
                out.take(found, |scopes| Some(body.spliced_definition_scopes(scopes)));
            }
            Some(SyntaxRef::CoreSyntax(CoreForm::Begin)) => {
                let (forms, _) = cx.spine(cdr);
                for form in forms {
                    self.collect_produced_names(form, cx, out, depth, scan);
                }
            }
            Some(SyntaxRef::CoreSyntax(CoreForm::CondExpand)) => {
                for form in self.cond_expand_clause(cdr, cx).unwrap_or_default() {
                    self.collect_produced_names(form, cx, out, depth, scan);
                }
            }
            Some(SyntaxRef::CoreSyntax(form @ (CoreForm::Include | CoreForm::IncludeCi))) => {
                self.scan_included(cdr, form == CoreForm::IncludeCi, cx, |form, cx| {
                    self.collect_produced_names(form, cx, out, depth, scan);
                });
            }
            Some(SyntaxRef::Macro(mac, compiled_macro)) => {
                self.put_back_carried(mac, &compiled_macro, cx);
                let Ok(expansion) = self.expand_macro(mac, &compiled_macro, tv, cx, None) else {
                    return;
                };
                let expanded = self.link_definition_env_refs(
                    expansion.form,
                    expansion.scope,
                    &compiled_macro,
                    cx,
                );
                let mut found = BodyNames::default();
                if !scan.in_order {
                    self.collect_definition_names(expanded, cx, &mut found, scan);
                    self.bind_found_names(&found.variables, cx);
                }
                self.collect_produced_names(expanded, cx, &mut found, depth + 1, scan);
                out.take(found, |scopes| {
                    (!scopes.contains(&expansion.scope)).then_some(scopes)
                });
            }
            _ => {}
        }
    }

    /// Bind `names`, which the scan of a body has just found in an expansion or
    /// a splice, in the scan's own environment, as variables. The forms after
    /// them are then read as the real desugar will read them: a use of a name
    /// that is a variable by now expands no outer macro of that name, and
    /// matches no literal of it.
    fn bind_found_names(&self, names: &[(Rc<str>, ScopeSet)], cx: &mut FormCx<'_, '_>) {
        let current_scopes = match &self.splicing {
            Some(context) => &context.scopes,
            None => &self.current_scopes,
        };
        for (name, as_written) in names {
            let scopes = self.spliced_definition_scopes(as_written.clone());
            let scopes = if scopes.is_empty() {
                current_scopes.clone()
            } else {
                scopes
            };
            cx.define_with_scopes_in_frame(
                NamespaceView::of(&self.env),
                name.to_string(),
                scopes,
                Value::UNSPECIFIED,
            );
        }
    }

    /// Add the names `tv` defines to `out`, descending through `begin`, the
    /// clause a `cond-expand` takes and the files an `include` names, which
    /// splice their contents into the body they appear in.
    ///
    /// The head is resolved, not spelled, so a `define` reached under an
    /// import rename counts and one shadowed by a parameter does not.
    ///
    /// A `begin` reached again inside itself is not scanned again, and a
    /// circular one is scanned once round (#459): the desugar that follows
    /// refuses both.
    fn collect_definition_names<'gc>(
        &self,
        tv: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
        out: &mut BodyNames,
        scan: &mut BodyScan,
    ) {
        // Nor is one nested past the limit (#617), which the desugar that
        // follows refuses too; the scan grows its stack until then.
        if !tv.is_pair()
            || scan.open.depth() >= patina_core::walk::MAX_FORM_DEPTH
            || !scan.open.enter(tv.tagged())
        {
            return;
        }
        patina_core::walk::ensure_sufficient_stack(|| {
            self.collect_definition_names_of_form(tv, cx, out, scan)
        });
        scan.open.leave();
    }

    /// [`Self::collect_definition_names`] for a pair it has entered.
    fn collect_definition_names_of_form<'gc>(
        &self,
        tv: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
        out: &mut BodyNames,
        scan: &mut BodyScan,
    ) {
        let (head, cdr) = { cx.get_pair(tv) };
        let Some((head_name, head_scopes)) = self.identifier_of(head, cx) else {
            return;
        };
        // A pre-pass, so an ambiguous head is not raised here: it reads as
        // "not a definition form", the body is scoped without that name, and
        // the dispatch that actually desugars the form resolves the same head
        // and reports it. Raising twice for one defect, once from a scan the
        // program did not ask for, would only make the message worse.
        match self
            .resolve_syntax(&head_name, &head_scopes, cx)
            .ok()
            .flatten()
        {
            Some(SyntaxRef::CoreSyntax(CoreForm::Define)) => {
                out.variables.extend(self.defined_name(cdr, cx));
            }
            Some(SyntaxRef::CoreSyntax(CoreForm::DefineSyntax)) => {
                self.note_rebound_form(cdr, cx, scan);
                out.keywords.extend(self.defined_scoped_keyword(cdr, cx));
            }
            Some(SyntaxRef::CoreSyntax(CoreForm::Begin)) => {
                let (forms, _) = cx.spine(cdr);
                for form in forms {
                    self.collect_definition_names(form, cx, out, scan);
                }
            }
            Some(SyntaxRef::CoreSyntax(CoreForm::CondExpand)) => {
                for form in self.cond_expand_clause(cdr, cx).unwrap_or_default() {
                    self.collect_definition_names(form, cx, out, scan);
                }
            }
            Some(SyntaxRef::CoreSyntax(form @ (CoreForm::Include | CoreForm::IncludeCi))) => {
                self.scan_included(cdr, form == CoreForm::IncludeCi, cx, |form, cx| {
                    self.collect_definition_names(form, cx, out, scan);
                });
            }
            _ => {}
        }
    }

    /// Note in `scan` whether `(define-syntax . args)` binds the name of a form
    /// that [`Self::collect_definition_names`] reads. That walk asks, which
    /// reads each expansion too before the second walk goes into it.
    fn note_rebound_form<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
        scan: &mut BodyScan,
    ) {
        let Some((name, scopes)) = self.defined_keyword(args, cx) else {
            return;
        };
        scan.rebound |= matches!(
            self.resolve_syntax(&name, &scopes, cx),
            Ok(Some(SyntaxRef::CoreSyntax(
                CoreForm::Define
                    | CoreForm::Begin
                    | CoreForm::CondExpand
                    | CoreForm::Include
                    | CoreForm::IncludeCi
            )))
        );
    }

    /// The name that `(define-syntax . args)` binds.
    fn defined_keyword<'gc>(
        &self,
        args: Value<'gc>,
        cx: &FormCx<'_, 'gc>,
    ) -> Option<(Rc<str>, ScopeSet)> {
        let binder = args.is_pair().then(|| cx.get_pair(args).0)?;
        self.identifier_of(binder, cx)
    }

    /// [`Self::defined_keyword`] for [`BodyNames::keywords`].
    fn defined_scoped_keyword<'gc>(
        &self,
        args: Value<'gc>,
        cx: &FormCx<'_, 'gc>,
    ) -> Option<(Rc<str>, ScopeSet)> {
        self.defined_keyword(args, cx)
            .filter(|(_, scopes)| !scopes.is_empty())
    }

    /// The name that `(define . args)` binds.
    fn defined_name<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Option<(Rc<str>, ScopeSet)> {
        let target = args.is_pair().then(|| cx.get_pair(args).0)?;
        self.define_target(target, cx)
    }

    /// The name a `define` target binds: the symbol itself, or — for the
    /// procedure shorthand, curried arbitrarily deep — the one at the head of
    /// the nested formals.
    ///
    /// The chain of cars can come back on itself — `(define #0=(#0#) 1)` —
    /// and then there is no name (#459). A tortoise at half speed meets the
    /// walk only on such a cycle, as in `Heap::spine`.
    fn define_target<'gc>(
        &self,
        tv: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Option<(Rc<str>, ScopeSet)> {
        let mut current = tv;
        let mut slow = tv;
        let mut move_slow = false;
        loop {
            if let Some(binder) = self.identifier_of(current, cx) {
                return Some(binder);
            }
            if !current.is_pair() {
                return None;
            }
            current = cx.car(current);
            if move_slow {
                slow = cx.car(slow);
                if current == slow {
                    return None;
                }
            }
            move_slow = !move_slow;
        }
    }

    /// A symbol or identifier's name and scopes, if `tv` is one.
    fn identifier_of<'gc>(&self, tv: Value<'gc>, cx: &Cx<'gc>) -> Option<(Rc<str>, ScopeSet)> {
        utils::symbol_or_identifier(tv, cx)
    }

    /// What syntax, if any, this identifier names here.
    ///
    /// The one answer to "is this name syntax?", the same for all four places that
    /// have to ask: head position, where it selects a form or a macro
    /// expansion; value position, where it is a mistake; a `set!` target,
    /// where it is also a mistake; and the head of a transformer, where it has
    /// to be `syntax-rules`. The first three were separate lookups with two
    /// different shadowing rules and two different environment queries, and
    /// nothing kept them in step — a binding one of them called syntax and
    /// another did not would silently reopen the `#<macro>`-as-a-value hole.
    /// The fourth compared the word until #1295.
    ///
    /// There is no shadowing rule here, and that is the point. A local variable
    /// is an ordinary binding in the environment, recorded at the scopes of the
    /// body that binds it, so shadowing is just resolution: the binding with
    /// the largest scope set the reference contains wins, which orders an inner
    /// keyword ahead of an outer variable without anything having to say so.
    ///
    /// This used to be a set of *spellings* consulted before the lookup, which
    /// had no ordering and applied only to a reference written without scopes.
    /// Both halves were wrong, in opposite directions: an outer variable vetoed
    /// an inner `let-syntax` keyword, and a macro-introduced reference skipped
    /// the check entirely so a template naming a definition-site local spelled
    /// `if` was reported as a keyword.
    ///
    /// Hygiene still holds, and by the same rule rather than an exemption: a
    /// macro-introduced reference carries the scopes of the macro's definition
    /// site, so `(let ((if 'captured)) (my-cond #t 'ok))` resolves the
    /// template's `if` where the template was written — the special form. That
    /// is `test_special_form_not_captured` in `patina-tests`' hygiene suite.
    ///
    /// `Err` when two visible bindings of the name are unordered by subset, so
    /// resolution has no most specific one to return. That is a defect in the
    /// program's binding structure and it is settled by the time expansion
    /// reaches here, which is why it is reported now and not at runtime.
    fn resolve_syntax<'gc>(
        &self,
        name: &str,
        scopes: &ScopeSet,
        cx: &FormCx<'_, 'gc>,
    ) -> Result<Option<SyntaxRef<'gc>>> {
        self.resolve_reference(name, scopes, cx)
            .map(|(syntax, _)| syntax)
    }

    /// [`resolve_syntax`], also saying how the name was answered
    /// ([`Reached`]): by a binding whose scopes select it, **by its
    /// spelling**, which is the first thing early binding asks of a
    /// reference (`early_bound`), or by the record an expansion of this form
    /// relinked it to (#837).
    ///
    /// The order is the rule. A binding whose scopes select the identifier
    /// comes first, as it always has: a template's own binder of a
    /// relinked spelling, a definition already declared at its scopes, a
    /// keyword an expansion defined (`define_syntax_binding`). Where none
    /// does, the form's table is asked before the spelling, and only for
    /// an identifier that carries scopes of its own, since only an
    /// identifier a template introduced can be a relinked one
    /// (`EarlyBinding::relinked`). So the spelling relinking gave an
    /// identifier names nothing to this resolution: a program's own
    /// definition of that spelling is the program's, and does not capture
    /// the reference. A keyword's record answers its macro or its
    /// core-syntax marker, as a binding would.
    ///
    /// [`resolve_syntax`]: Self::resolve_syntax
    fn resolve_reference<'gc>(
        &self,
        name: &str,
        scopes: &ScopeSet,
        cx: &FormCx<'_, 'gc>,
    ) -> Result<(Option<SyntaxRef<'gc>>, Reached)> {
        // A reference written in source carries no scopes of its own, but it is
        // not therefore at top level: the scopes it stands in are the ones the
        // desugarer has accumulated on the way here. Passing those is what lets
        // an enclosing binder be *seen* rather than merely vetoed by spelling,
        // and so what orders an inner keyword ahead of an outer variable. A
        // macro-introduced reference already carries its own and keeps them.
        let own = scopes;
        let scopes = if own.is_empty() {
            &self.current_scopes
        } else {
            own
        };
        let (mut value, selected) = cx
            .resolve_with_scopes(&self.expansion_env(&self.env, cx), name, scopes)
            .map_err(|mut ambiguous| {
                if let Some(written) = self.written_spelling(name, own) {
                    ambiguous.name = written.to_string();
                }
                DesugarError::AmbiguousReference(ambiguous.to_string())
            })?;
        let mut reached = if selected {
            Reached::Scoped
        } else {
            Reached::ByName
        };
        if !selected
            && !own.is_empty()
            && self.early.any_relinked.get()
            && let Some((_, link)) = self.early.relinked(name, own)
        {
            // The pool is this form's, so the link is one of its entries,
            // and its record is live beneath the form's context.
            value = cx.linked_value(cx.linkable(cx.literals, link));
            reached = Reached::Relinked(link);
        }
        let Some(tv) = value else {
            return Ok((None, reached));
        };
        if let Some(form) = cx.get_core_syntax(tv) {
            return Ok((Some(SyntaxRef::CoreSyntax(form)), reached));
        }
        Ok((
            cx.get_macro(tv).map(|body| SyntaxRef::Macro(tv, body)),
            reached,
        ))
    }

    /// The spelling a template wrote for the identifier `name` at `scopes`,
    /// if an expansion of this form relinked it (#837): what a message
    /// should name it by, and what it is as data (#887), since the spelling
    /// relinking gave it is no name a program wrote.
    ///
    /// A template can have a spelling of an earlier relinking, where it names
    /// a definition that a macro introduced under its library's private name.
    /// The table has that one's entry too, and it is asked until it has none:
    /// under the older scopes alone, since only an earlier expansion can have
    /// given a template its spelling. A later one can give the same spelling
    /// to another name, where a library itself writes one that looks relinked.
    fn written_spelling(&self, name: &str, scopes: &ScopeSet) -> Option<Rc<str>> {
        if scopes.is_empty() || !self.early.any_relinked.get() {
            return None;
        }
        let (guard, _) = self.early.relinked(name, scopes)?;
        let written = self.early.written(guard, name);
        let earlier = self.written_spelling(&written, &scopes.older_than(guard));
        Some(earlier.unwrap_or(written))
    }

    /// Reject a reference to syntax where a value is expected.
    ///
    /// R7RS puts syntactic keywords and variables in disjoint categories (§3.1)
    /// and its `⟨expression⟩` grammar (§7.1.3) admits only the latter, so
    /// `(procedure? if)` is not a well-formed procedure call at all. Whether to
    /// *report* that is a choice the report leaves open — the reasoning, the
    /// references and the residual cases live in
    /// `crates/patina-tests/tests/syntax_as_a_value.rs`, which is where to look
    /// before changing this.
    ///
    /// Quoted data never reaches here (it desugars to a literal), and neither
    /// do `syntax-rules` patterns and templates, which the macro expander
    /// handles.
    fn reject_syntax_as_value(
        &self,
        name: &str,
        scopes: &ScopeSet,
        cx: &FormCx<'_, '_>,
    ) -> Result<()> {
        self.checked_reference(name, scopes, cx).map(|_| ())
    }

    /// [`reject_syntax_as_value`], handing back how the reference was
    /// answered — the one resolution serving that check, early binding and
    /// a relinked reference's link.
    ///
    /// [`reject_syntax_as_value`]: Self::reject_syntax_as_value
    fn checked_reference(
        &self,
        name: &str,
        scopes: &ScopeSet,
        cx: &FormCx<'_, '_>,
    ) -> Result<Reached> {
        match self.resolve_reference(name, scopes, cx)? {
            (None, reached) => Ok(reached),
            (Some(found), _) => {
                // A relinked identifier is named as its template wrote it.
                let written = self.written_spelling(name, scopes);
                Err(DesugarError::InvalidSyntax(format!(
                    "invalid use of syntax as a value: `{}` is {}",
                    written.as_deref().unwrap_or(name),
                    found.describe()
                )))
            }
        }
    }

    /// The name and the link a reference to `name` at `scopes`, or an
    /// assignment of it, is emitted with, having refused syntax where a
    /// value is expected.
    ///
    /// A reference relinking linked (#837) carries **the spelling its
    /// template wrote** and the link to the record of its macro's binding:
    /// a linked node's name is what a backend prints, in an error, a
    /// disassembly and the trace, and never what it reads by. Early binding
    /// is not asked about it. Any other reference keeps its name, and is
    /// bound early where `early_bound` says so.
    fn linked_reference(
        &self,
        name: Rc<str>,
        scopes: &ScopeSet,
        op: patina_core::scope_trace::Op,
        cx: &mut FormCx<'_, '_>,
    ) -> Result<(Rc<str>, Option<Link>)> {
        match self.checked_reference(&name, scopes, cx)? {
            Reached::Relinked(link) => {
                let (guard, _) = self
                    .early
                    .relinked(&name, scopes)
                    .expect("the entry the resolution answered");
                let written = self.early.written(guard, &name);
                self.early.relinked_emits.borrow_mut().push(RelinkedEmit {
                    written: Rc::clone(&written),
                    scopes: scopes.clone(),
                    spelling: name,
                });
                // After this neither backend resolves the reference, so
                // this is where the trace says how it was bound, unless
                // settling takes the link back at the form's end
                // (`settle_early_bindings`).
                patina_core::scope_trace::resolve(
                    &written,
                    scopes,
                    0,
                    None,
                    op,
                    patina_core::scope_trace::Outcome::Relink,
                );
                Ok((written, Some(link)))
            }
            reached => {
                let by_name = matches!(reached, Reached::ByName);
                let link = self.early_bound(&name, scopes, by_name, op, cx);
                Ok((name, link))
            }
        }
    }

    /// Create a child desugarer with a new environment (for let-syntax bodies)
    ///
    /// It uses the new environment and scopes.
    fn with_new_env(&self, env: Rc<Environment>, scopes: ScopeSet) -> Self {
        Self {
            env,
            current_scopes: scopes,
            source_map: self.source_map.clone(),
            fs: self.fs.clone(),
            include_dirs: self.include_dirs.clone(),
            early: Rc::clone(&self.early),
            declarations: self.declarations.clone(),
            open_forms: Rc::clone(&self.open_forms),
            form: self.form.clone(),
            splicing: self.splicing.clone(),
            definition_context: Cell::new(self.definition_context.get()),
            top_level: Cell::new(self.top_level.get()),
            import_handler: self.import_handler,
        }
    }

    /// Put back, for the form being desugared, what the macro `mac` carries
    /// from the form that made it. Called before `mac` is expanded, since
    /// the expansion's literal matching reads both.
    ///
    /// - A macro a foreign generator defined carries that generator's
    ///   expansion scope on its template's references, and the record that
    ///   the expansion was foreign did not outlive the form that ran the
    ///   generator. It is put back, so that those references are bound
    ///   early here as they were there (#446).
    /// - A generated macro carries the identifiers its generator's
    ///   expansion relinked, each with the record it was relinked to
    ///   (#837, `relinks_carried_by`). Each goes back in the form's table
    ///   under its own guard and spelling, pooled in this form's pool, so
    ///   that the identifier means in this form what it meant in the one
    ///   that relinked it. An entry the form already has is left: it is
    ///   the same one, put back by an earlier expansion of the macro or
    ///   made by the generator's own expansion in this form.
    ///
    /// A written macro carries neither, and pays two emptiness tests.
    fn put_back_carried<'gc>(
        &self,
        mac: Value<'gc>,
        compiled: &patina_core::CompiledMacro,
        cx: &FormCx<'_, 'gc>,
    ) {
        if !compiled.foreign_expansions.is_empty() {
            let mut foreign = self.early.foreign.borrow_mut();
            for (scope, env) in &compiled.foreign_expansions {
                foreign.entry(*scope).or_insert_with(|| Rc::clone(env));
            }
        }
        for carried in cx.macro_relinks(mac) {
            if self.early.has_relinked(carried.guard, &carried.spelling) {
                continue;
            }
            // Pooled beneath the context that read it out of the macro,
            // which is what its brand allows: the pool roots the record
            // for the rest of the form.
            let link = cx.literals.add_link(carried.link);
            self.early.relink(
                carried.guard,
                carried.spelling,
                Relinked {
                    link,
                    written: carried.written,
                },
            );
        }
    }

    /// The relinked identifiers among `literals`, the words a macro being
    /// compiled holds, each with the record the form's table has for it
    /// (#837): what the macro object carries to the forms that expand it
    /// (`put_back_carried`), where this form's table is gone.
    ///
    /// The literals, not the identifiers its templates inherited: a
    /// relinked identifier in a generated macro's literals list or pattern
    /// is compared by binding at each later match and is in no template,
    /// and the macro object's literals hold every word the macro holds
    /// (#718), each identifier as itself. A macro compiled in a later form
    /// from a carried identifier carries it on, under the guard it has had
    /// since it was relinked.
    ///
    /// Empty, without a walk, in a form that relinked nothing.
    fn relinks_carried_by<'gc>(
        &self,
        literals: &[Value<'gc>],
        cx: &FormCx<'_, 'gc>,
    ) -> Vec<patina_core::Carried<'gc>> {
        let mut carried: Vec<patina_core::Carried<'gc>> = Vec::new();
        if !self.early.any_relinked.get() {
            return carried;
        }
        for &literal in literals {
            let Some((mut name, mut scopes)) = cx.get_identifier_data(literal) else {
                continue;
            };
            if scopes.is_empty() {
                continue;
            }
            // Its entry, and the one before it for as long as what the
            // template had was itself a relinked spelling: the later form
            // follows them to the name first written (`written_spelling`,
            // #887).
            while let Some((guard, link)) = self.early.relinked(&name, &scopes) {
                if carried
                    .iter()
                    .any(|seen| seen.guard == guard && seen.spelling == name)
                {
                    break;
                }
                let written = self.early.written(guard, &name);
                carried.push(patina_core::Carried {
                    written: Rc::clone(&written),
                    spelling: std::mem::replace(&mut name, written),
                    guard,
                    link: cx.linkable(cx.literals, link),
                });
                scopes = scopes.older_than(guard);
            }
        }
        carried
    }

    /// The macro object of a transformer `compile_syntax_rules_tagged`
    /// compiled: with the relinks it carries where it carries any (#837).
    fn alloc_compiled_macro<'gc>(
        compiled: CompiledTransformer<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Value<'gc> {
        let (compiled, literals, relinks) = compiled;
        if relinks.is_empty() {
            cx.alloc_macro(Rc::new(compiled), literals)
        } else {
            cx.alloc_macro_with_relinks(Rc::new(compiled), literals, relinks)
        }
    }

    /// Rewrite a macro expansion's free identifiers so they resolve where the
    /// macro was defined.
    ///
    /// A `syntax-rules` template may name a helper private to the library that
    /// defines the macro. The expansion carries only the bare name, so at the
    /// use site it would compile to a global load that is not there. Each
    /// such mention is *relinked*: the identifiers the expansion introduced
    /// for it are given a spelling of their own (`relink_spelling`), and the
    /// form's table says they mean the record of the binding the macro's
    /// own environment has for the name (`note_relinked`, #837). Nothing is
    /// installed in any environment and nothing is interned: the spelling is
    /// bound nowhere, so it is no name to a program, and what the
    /// identifiers mean travels with them, in the form's table and, across
    /// forms, in the macro object of a generated macro that keeps one
    /// (`relinks_carried_by`, `put_back_carried`). Until #837's second PR
    /// each got an alias in the use site's global environment instead, a
    /// name a program could read and define over.
    ///
    /// The definition binding wins whenever the two environments disagree
    /// (R7RS 4.3.2), so a use-site binding of the same name does not displace
    /// it. Where both reach the same binding — the common case, since most
    /// template references are to names both sides imported — nothing is
    /// rewritten.
    ///
    /// The names considered are the ones the macro's templates mention, in
    /// either of the two forms a mention takes: a symbol written in the
    /// template (`template_symbols`), or an identifier an enclosing expansion
    /// put there (`inherited_identifiers`), which is all a macro *generated*
    /// by another macro has. Considering only the first left such a macro,
    /// once exported, unable to reach the library that defined it — and,
    /// where the importing program bound the same name, reaching that instead
    /// (issue #402, triage family 47).
    ///
    /// A written macro mentions a name under one identity, its definition
    /// scopes. A generated one can mention it under several, so the decision
    /// and the spelling are per identity ([`Aliases`]).
    ///
    /// The record is asked of the macro's own environment
    /// (`Cx::relink_link`, the owner's ruling E1) and entered under the
    /// expansion's scope and the spelling. `resolve_reference` answers an
    /// identifier of the expansion from the table before its spelling: a
    /// reference among them is emitted as a link to that record, a head as
    /// the keyword the record holds, and the literal matcher compares the
    /// record's location.
    ///
    /// A mention this macro carries from an earlier expansion, already in
    /// the table, is not relinked again by its name: it keeps its spelling
    /// and its record, whatever the macro's environment has since defined
    /// under that spelling.
    fn link_definition_env_refs<'gc>(
        &self,
        expanded: Value<'gc>,
        expansion_scope: ScopeId,
        compiled_macro: &patina_core::CompiledMacro,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Value<'gc> {
        let Some(def_env) = compiled_macro.definition_env.as_ref() else {
            return expanded;
        };
        // Where a name needs no relinking — both sides reach one binding — the
        // reference is still bound to that binding, but later, where it is
        // known to *be* a reference (`early_bound`). That needs to know the
        // expansion came from somewhere else, which only this function does.
        if def_env.root_id() != self.env.root_id() {
            self.early
                .foreign
                .borrow_mut()
                .insert(expansion_scope, Rc::clone(def_env));
        }
        let definition_scopes = &compiled_macro.definition_scopes;
        let template_symbols = &compiled_macro.template_symbols;
        let inherited_identifiers = &compiled_macro.inherited_identifiers;
        if def_env.env_id() == self.env.env_id()
            || (template_symbols.is_empty() && inherited_identifiers.is_empty())
        {
            return expanded;
        }

        // Decide once per *name* rather than once per occurrence: the answer
        // depends only on the two environments, both fixed for this call. This
        // keeps the tree walk to a map lookup per leaf, and skips it entirely
        // when nothing needs relinking — which is the usual outcome, since
        // `let`, `cond` and friends only reference primitives.
        let mut renames: HashMap<Rc<str>, Aliases<'gc>> = HashMap::new();
        // The spellings this call has given, which no other mention of it
        // may be given (`relink_spelling`'s `taken`).
        let mut given: Vec<Rc<str>> = Vec::new();
        // Each name once: the written ones, then those only an enclosing
        // expansion put here. A name can be both.
        let names = template_symbols.iter().chain(
            inherited_identifiers
                .keys()
                .filter(|name| !template_symbols.contains(*name)),
        );
        let definition_lookup = self.expansion_env(def_env, cx);
        let use_lookup = self.expansion_env(&self.env, cx);
        for name in names {
            // The cheap test first: it settles nearly every name — `list`,
            // `if` and the rest are one binding on both sides — and the
            // per-mention question below walks the scoped tables, once for
            // each identity a generated macro mentions the name under.
            //
            // It asks whether the two environments reach one *location* by
            // this name, which they do for anything both imported, by any
            // route: an import is the exporting library's location (#406),
            // the cell its binding names (#834), and no export is installed
            // as a copy (#427 refuses a macro-introduced definition's bare
            // export, and a spelling relinking gave an identifier is bound
            // nowhere, so it is no export, #846). Until imports
            // shared, there was nothing to ask but whether they
            // held equal values, and two variables that are both `0`, `#f`
            // or `'()` — which is what variables start as — read as one
            // binding. A library macro's `(set! X (+ X 1))` over its private
            // `(define X 0)` then bumped the importing program's
            // `(define X 0)`, silently, and only while the two happened to be
            // equal (#407; the `equal` rows of `hygiene_matrix.rs`).
            //
            // Measured 2026-09-19 over every suite file, the compat corpus
            // and both Larceny lanes, some 34,000 decisions: none differs
            // from what the value comparison decided, so this costs no
            // expansion a relinking it did not have. It decides differently only
            // where two bindings hold equal values — which is the defect. Nor
            // does asking cost more than comparing did: 12,000 expansions of
            // a library macro, a 16-library start-up and chibi's suite all
            // time within half a percent of `main`, on both backends.
            //
            // The test is about the *name*, so it settles a name only when
            // every mention of it is the name. A generated macro can also
            // mention it under scopes that select another definition of the
            // spelling — one its generator introduced (#408, below) — and
            // those are decided one by one. A locally defined transformer can
            // also mention a scoped keyword, including a splice's private
            // helper (#424), so nonempty definition scopes require that check
            // even for written template symbols.
            let def_location = cx.binding_location(NamespaceView::of(&definition_lookup), name);
            let same_by_name = def_location.is_some()
                && cx.binding_location(NamespaceView::of(&use_lookup), name) == def_location;
            let may_mean_another = !definition_scopes.is_empty()
                || (inherited_identifiers.contains_key(name)
                    && def_env.has_introduced_definition(name));
            if !may_mean_another && (def_location.is_none() || same_by_name) {
                continue;
            }

            // Every identity the macro mentions this name under: the macro's
            // definition scopes for a symbol written in the template, its own
            // scopes for an identifier an enclosing expansion put there.
            let mut identities: Vec<&ScopeSet> = Vec::new();
            if template_symbols.contains(name) {
                identities.push(definition_scopes);
            }
            for scopes in inherited_identifiers.get(name).into_iter().flatten() {
                if !identities.contains(&scopes) {
                    identities.push(scopes);
                }
            }
            let one_identity = identities.len() == 1;

            // A name the definition site bound *lexically* is not free, and
            // relinking it would defeat the binding it actually names.
            //
            // `get` is the name-only view of the environment and deliberately
            // skips local variables, so it cannot tell `(let ((f …)) …)` around
            // this macro from a global `f` somewhere above — it answers with the
            // global either way. Asking again with the mention's own scopes is
            // what distinguishes them: a different binding means something
            // shadows the by-name view here, and ordinary set-of-scopes
            // resolution is what should decide the reference. Without this, a
            // `let-syntax` transformer's `(f x)` inside `(let ((f …)) …)` was
            // relinked to whatever `f` the enclosing program happened to define
            // — Larceny's `base` measured it as `number->string`.
            //
            // An empty scope set *is* the name-only view, so the top-level
            // and library case — the common one — answers without a walk.
            //
            // An ambiguous answer is also a disagreement: it has not
            // identified a binding, so there is none to relink to.
            //
            // The question is asked of the *binding*, not of its value
            // (`Environment::name_reaches_binding_of`). It compared values
            // until an inherited identifier could reach here (#402), and for
            // those that is not good enough: such an identifier carries its
            // generator's expansion scope, which is exactly what selects a
            // definition the same expansion introduced over another of the
            // same spelling — a plain one beside it, or the one a second run
            // of the generator introduced — and two such definitions
            // routinely start out equal (`(define count 0)`). Compared by
            // value they read as one binding, so both generated macros were
            // relinked onto whichever the name alone reaches and bumped a
            // single counter from outside the library; and once the values
            // diverged the same use was refused, so what a program answered
            // depended on what it had already run. A target *by name* can
            // only be what the name alone reaches, so a mention that means
            // another binding never gets one: it is relinked to the
            // binding itself where the last paragraph below can name it, and
            // is otherwise left to scoped resolution rather than answered
            // with the wrong one. Re-audit if internal defines' scoped
            // bindings ever become relink targets.
            //
            // Decided per identity, and each identity that passes gets a
            // spelling of its own, because a generated macro can mention one
            // spelling as two different things: `(let ((tmp 'local)) (list
            // tmp arg))` with the library's own `tmp` arriving through `arg`
            // holds a `tmp` the generator introduced, which the template
            // binds, and a `tmp` with no scopes, which is free. One name for
            // the spelling renamed both alike and the `let` captured the free
            // one — `(local local)` where chibi and Gauche answer `(local
            // lib)`. A written macro cannot do that (everything written in it
            // shares its definition scopes), which is why one per name was
            // enough before #402.
            //
            // **A mention that means another binding is relinked to *that*
            // binding, where it is a top-level definition a macro introduced**
            // (#408). Leaving it to scoped resolution was the right refusal
            // and not an answer: the use site is another library or a
            // program, whose scoped tables cannot see into this one, so the
            // reference was unbound — or, where the importer had the
            // spelling, the importer's. The shapes are the ordinary ones for
            // a definer with private state: a plain definition of the
            // spelling beside the introduced one, or the definer simply run
            // twice. `Environment::introduced_definition` says which
            // definition the mention's scopes select and how the backend
            // holds it; a lexical binding is still left alone, for the
            // reason above.
            let mut made: Vec<(ScopeSet, Rc<str>)> = Vec::new();
            for identity in identities {
                // A macro exported from a splice can refer to a private local
                // keyword. Its scopes identify a real expansion-time binding,
                // even when the bare name has no binding at either site.
                if let Some((home, scopes)) = cx.scoped_macro_binding(def_env, name, identity) {
                    if cx
                        .scoped_binding_of(NamespaceView::of(&self.env), name, identity)
                        .ok()
                        .flatten()
                        != Some(scopes.clone())
                    {
                        // The keyword's record, asked of the environment
                        // that holds it (#837).
                        let linkable = cx.relink_link(
                            NamespaceView::of(&home),
                            name,
                            RelinkTarget::ScopedKeyword(&scopes),
                        );
                        if let Some(spelling) = self.note_relinked(
                            Mention {
                                guard: expansion_scope,
                                name,
                                identity,
                            },
                            compiled_macro,
                            &mut given,
                            RelinkKind::ScopedKeyword,
                            linkable,
                            cx,
                        ) {
                            made.push((identity.clone(), spelling));
                        }
                    }
                    continue;
                }
                let alias_to =
                    match cx.name_reaches_binding_of(NamespaceView::of(def_env), name, identity) {
                        // The name is the binding. Nothing to do where the use
                        // site's is the same one, or where it reaches nothing.
                        Ok(true) if def_location.is_none() || same_by_name => continue,
                        // Nor for a mention the form's table already
                        // answers: an identifier an earlier expansion
                        // relinked, which this macro carries with its record
                        // (`put_back_carried` ran before the expansion). It
                        // keeps its spelling and its scopes and means that
                        // record. That its spelling is also a name here, one
                        // the macro's own environment has since defined, is
                        // a definition of the program's, and no binding of
                        // the identifier's (#837).
                        Ok(true) if self.early.relinked(name, identity).is_some() => continue,
                        Ok(true) => None,
                        Ok(false) => {
                            match cx.introduced_definition(
                                NamespaceView::of(def_env),
                                name,
                                identity,
                            ) {
                                // Held by the definition environment's root.
                                Some(found) => {
                                    let home = def_env.root();
                                    // Inside the library that holds it, scoped
                                    // resolution already sees it.
                                    if Rc::ptr_eq(&home, &self.env.root()) {
                                        continue;
                                    }
                                    Some((home, found))
                                }
                                None => continue,
                            }
                        }
                        Err(_) => continue,
                    };
                // The target's record (#837), asked of the real definition
                // environment, never of its declarations view: a
                // declaration's cell is a location of this form's
                // desugaring, not the cell the definition will have.
                let (kind, linkable) = match &alias_to {
                    None => (
                        RelinkKind::ByName,
                        cx.relink_link(NamespaceView::of(def_env), name, RelinkTarget::ByName),
                    ),
                    Some((home, found)) => (
                        RelinkKind::Introduced,
                        cx.relink_link(
                            NamespaceView::of(home),
                            name,
                            RelinkTarget::Introduced(found),
                        ),
                    ),
                };
                if let Some(spelling) = self.note_relinked(
                    Mention {
                        guard: expansion_scope,
                        name,
                        identity,
                    },
                    compiled_macro,
                    &mut given,
                    kind,
                    linkable,
                    cx,
                ) {
                    made.push((identity.clone(), spelling));
                }
            }
            let aliases = match made.as_slice() {
                [] => continue,
                [(_, spelling)] if one_identity => {
                    Aliases::Sole(cx.relinked_name(Rc::clone(spelling)))
                }
                _ => Aliases::PerIdentity(
                    made.into_iter()
                        .map(|(identity, spelling)| (identity, cx.relinked_name(spelling)))
                        .collect(),
                ),
            };
            renames.insert(name.clone(), aliases);
        }
        if renames.is_empty() {
            return expanded;
        }
        let renames = Renames {
            aliases: &renames,
            expansion_scope,
            met: RefCell::default(),
        };
        self.rewrite_refs(expanded, &renames, cx)
    }

    /// Relink one mention (#837): spell it (`relink_spelling`, clear of the
    /// names `compiled_macro`'s templates write and of the spellings `given`
    /// in this call), and enter in the form's table that the identifiers the
    /// mention's expansion introduced under that spelling mean the record
    /// `linkable` names, which is pooled here, beneath the context that
    /// found it, and which the pool roots from here on. `resolve_reference`
    /// answers them from the table; the spelling is bound nowhere. Answers
    /// the spelling, for `rewrite_refs` to give the mention's occurrences.
    ///
    /// A target with no record (`linkable` is `None`: a frame's own
    /// variable, which no program makes a relink target) gets no entry and
    /// no spelling: the mention is left as its template wrote it.
    ///
    /// Every relinking writes its record to the scope trace, with or
    /// without a link: a keyword and a binder are never emitted as a
    /// reference, so this is the only record of the spelling they were
    /// given, and of a target that had no record.
    fn note_relinked(
        &self,
        mention: Mention<'_>,
        compiled_macro: &patina_core::CompiledMacro,
        given: &mut Vec<Rc<str>>,
        kind: RelinkKind,
        linkable: Option<patina_core::Linkable<'_>>,
        cx: &FormCx<'_, '_>,
    ) -> Option<Rc<str>> {
        let Mention {
            guard,
            name,
            identity,
        } = mention;
        let Some(linkable) = linkable else {
            patina_core::scope_trace::relink(name, name, guard, kind, false);
            return None;
        };
        let def_env = compiled_macro
            .definition_env
            .as_ref()
            .expect("a relinking macro has a definition environment");
        let spelling = relink_spelling(name, def_env, identity, |candidate| {
            spelling_is_taken(compiled_macro, given, candidate)
        });
        patina_core::scope_trace::relink(name, &spelling, guard, kind, true);
        given.push(Rc::clone(&spelling));
        let link = cx.literals.add_link(linkable);
        self.early.relink(
            guard,
            Rc::clone(&spelling),
            Relinked {
                link,
                written: Rc::clone(name),
            },
        );
        Some(spelling)
    }

    /// The use site's own name for the *location* a template's variable
    /// reference means, where the use site imported it — so that the reference
    /// goes on meaning that location whatever the spelling later comes to
    /// mean there (#438). `None` leaves the reference as it was written.
    ///
    /// When the use site and the definition site reach one binding by a name,
    /// relinking has nothing to correct, and the template's reference used to
    /// stay the bare name. That is right when it is decided and can be made
    /// wrong afterwards: a global name is looked up when it *runs*, and a
    /// program that then defines the spelling itself — `count`, or `car` —
    /// gets a binding of its own under it (`Environment::define`), which the
    /// template's reference then read and assigned. chibi and Gauche bind a
    /// template's reference when it is expanded, and both keep it the
    /// library's.
    ///
    /// **Called where a reference or an assignment is emitted, and nowhere
    /// else.** A first version renamed the identifier in the expansion's
    /// *syntax*, where relinking renames, and review found
    /// what that costs when it happens to every imported name rather than to
    /// the rare one that needs relinking: whether a template's `car` is a
    /// reference is not known until it is resolved. It was a `case` datum
    /// (`((+) …)` stopped matching), a `let` binder (capturing another
    /// expansion's renamed reference), a `define` target, data handed to a
    /// quoting macro,
    /// and `cond-expand`'s `not` — five silent wrong answers, none of which a
    /// lane caught, all pinned now in `expansion/imported-names-in-templates.scm`.
    /// Here the position is known: this *is* a variable reference.
    ///
    /// The conditions, each of which leaves the reference alone when it fails:
    ///
    /// - It carries the scope of an expansion of a macro from **another**
    ///   program or library (`EarlyBinding::foreign`, which relinking fills).
    ///   A macro of the use site's own is not bound early: chibi and Gauche
    ///   *disagree* about it (chibi keeps the import, Gauche follows the
    ///   definition), and what Patina already answers is Gauche's.
    /// - No binding's scopes select it — it is not a local variable, nor a
    ///   definition a macro introduced — so it is headed for the by-name view.
    ///   (`by_name`: the resolution that refused syntax as a value already
    ///   knows, and a second one per reference was a measurable cost.)
    /// - By name it reaches, from here and from the namespace above it
    ///   that imports it (`import_of`), the very location the macro's own
    ///   environment
    ///   reaches: an import of the use site's that is the binding the
    ///   template meant.
    ///
    /// No name is left out for its spelling. Five were until 2026-09-23,
    /// because some part of Patina decided what a call meant from the name on
    /// its `Var`, and renaming the reference changed what the program did:
    /// `apply` (#443), `call/cc` and `call-with-current-continuation` (#441),
    /// and `call-with-values` and `dynamic-wind` (#442). Each recogniser now
    /// asks what the name is bound to, so a linked reference is recognised
    /// as the name is. A new fast path has to do the same, or this binding
    /// defeats it:
    /// on the VM `primitive_calls` asks a linked callee's record (#837).
    ///
    /// The answer is a link (#837): the reference keeps its spelling and its
    /// scopes, and carries the binding record the macro's environment finds
    /// for the name (`Cx::early_link`, the owner's ruling E1), which both
    /// backends read and write in place of the spelling — the VM through a
    /// pinned link-table entry, the tree-walker through the record its
    /// `CpsExpr` carries. Until 4b.10 it was an alias, a second record over
    /// the import's cell in a slot of the use site's namespace, spelled
    /// `name.N`: a name a program could read, and define over to change
    /// code compiled before (#837's question 3). The reference keeps its
    /// scopes, which is what lets `settle_early_bindings` take a decision
    /// back, and which a linked node must have (C4).
    ///
    /// Cost, measured 2026-09-19 against `main`, best of 9 interleaved: 2–4% on
    /// 12,000 expansions of templates that each call a dozen imported
    /// procedures — the worst case, since this runs once per such reference —
    /// 1–2% on a 16-library start-up and on chibi's suite, and nothing at run
    /// time. It was 6–8% before the one resolution was shared with the
    /// syntax-as-value check, the per-name part memoised under a fast hasher,
    /// and internal recursion taken off the entry point's bookkeeping.
    fn early_bound(
        &self,
        name: &Rc<str>,
        scopes: &ScopeSet,
        by_name: bool,
        op: patina_core::scope_trace::Op,
        cx: &mut FormCx<'_, '_>,
    ) -> Option<Link> {
        if !by_name || scopes.is_empty() {
            return None;
        }
        let def_env = {
            let foreign = self.early.foreign.borrow();
            if foreign.is_empty() {
                return None;
            }
            // The expansion that put it here is the latest one it carries.
            let latest = scopes
                .iter()
                .filter(|scope| foreign.contains_key(scope))
                .max_by_key(|scope| scope.0)?;
            Rc::clone(&foreign[latest])
        };
        // What the *name* means to the macro's environment and to the
        // namespaces here is the same for every reference in a form, so it is
        // asked once per name. What is asked per reference is only whether a
        // frame in between has the spelling — in which case it is somebody's
        // variable.
        let macro_env = def_env.env_id();
        let known = self
            .early
            .imports
            .borrow()
            .get(&macro_env)
            .and_then(|names| names.get(&**name).cloned());
        let import = known.unwrap_or_else(|| {
            let import = self.import_of(name, &def_env, cx);
            self.early
                .imports
                .borrow_mut()
                .entry(macro_env)
                .or_default()
                .insert(Rc::clone(name), import.clone());
            import
        });
        let (location, link) = import?;
        if cx
            .binding_location(NamespaceView::of(&self.env), name)
            .as_ref()
            != Some(&location)
        {
            return None;
        }
        self.early.linked.set(true);
        // After this neither backend resolves the reference, so this is
        // where the trace says how it was bound — unless settling takes the
        // link back at the form's end, when the backend's own record follows
        // this one (`settle_early_bindings`).
        patina_core::scope_trace::resolve(
            name,
            scopes,
            0,
            None,
            op,
            patina_core::scope_trace::Outcome::EarlyLink,
        );
        Some(link)
    }

    /// The location `name` means to `def_env`, with a link to the record
    /// `def_env`'s walk finds for it (`Cx::early_link`, the owner's ruling
    /// E1), pooled in this form's pool, when a namespace here imports that
    /// very location (`Cx::imports_location`): the nearest namespace
    /// (`Environment::namespace_root`), else each namespace above it in
    /// turn. For a host form that is its host namespace, then the global
    /// namespace (the owner's ruling (c) of 2026-11-07 on #835's question
    /// 3): a library macro used in a host namespace that imported the
    /// location keeps it past a later host definition of the name (#851),
    /// and one the host does not import is bound early by the global
    /// namespace's import, as before. Anywhere else the nearest namespace is
    /// the root, which has no parent. Nothing is installed in any of them
    /// (#837): each is only asked.
    fn import_of(
        &self,
        name: &Rc<str>,
        def_env: &Rc<Environment>,
        cx: &mut FormCx<'_, '_>,
    ) -> ImportOf {
        let (location, linkable) = cx.early_link(NamespaceView::of(def_env), name)?;
        let mut target_env = self.env.namespace_root();
        loop {
            if cx.imports_location(NamespaceView::of(&target_env), name, &location) {
                // Pooled beneath the context that found it, which is what
                // its brand allows: the pool roots the record from here.
                return Some((location, cx.literals.add_link(linkable)));
            }
            let next = target_env.parent()?.namespace_root();
            target_env = next;
        }
    }

    /// A definition whose name carries scopes, for `settle_early_bindings`.
    ///
    /// That is every definition a macro introduced — and also every internal
    /// `define` a program wrote, since a body scopes the names it defines.
    /// Those are recorded too, which is the conservative choice and not a
    /// proven necessity: a recorded definition that is no reference's
    /// candidate changes nothing, and costs a walk of the form only when the
    /// form also bound something early. Recording just the ones that carry a
    /// foreign expansion's scope would save that walk; review of #444 argued
    /// it is unsafe, because a body's scope is added to names *by spelling*
    /// and might reach a template's reference. In the plain case it does not
    /// — a library template's `vector-length` inside a body that defines its
    /// own keeps only its expansion's scope, and answers the library's, as
    /// chibi and Gauche do — but the general claim was not settled either
    /// way, so the filter was not taken.
    fn note_introduced_definition(&self, name: &Rc<str>, scopes: &ScopeSet) {
        if !scopes.is_empty() {
            self.early
                .introduced
                .borrow_mut()
                .push((Rc::clone(name), scopes.clone()));
        }
    }

    /// Take back the early bindings a finished top-level form proved wrong.
    /// (`EarlyBinding::finish_form` is what forgets the form.)
    ///
    /// One shape is not knowable when a reference is emitted: the *same
    /// expansion* also introducing a top-level definition of the name — a
    /// definer whose private `count` happens to share a spelling with an
    /// import of the use site's. That definition is in no environment until
    /// it runs, so nothing's scopes select the reference yet, and it looks
    /// headed for the import. It is known by the end of the form, since an
    /// expansion's output lies within one form: every introduced definition
    /// has been emitted, and a reference whose scopes one of them is a
    /// candidate for loses its link (#837), and is resolved by its spelling,
    /// which it never left, as a reference bound late is.
    ///
    /// A form that defines nothing under scopes, or binds nothing early, is
    /// returned untouched without being walked, and that is nearly all of
    /// them: 2 walks in chibi's suite's 3,980 forms, measured during review.
    /// The rest — a form with an internal `define` *and* an early-bound
    /// reference, which ordinary code does have — is rebuilt node by node,
    /// once.
    fn settle_early_bindings(expr: CoreExpr, finished: FinishedForm) -> CoreExpr {
        let FinishedForm {
            introduced,
            linked,
            relinked_emits,
        } = finished;
        // A relinked reference has something to take back only where the
        // form defined the spelling relinking gave it: a scan of two short
        // lists, so that a form with a relinked reference and an internal
        // `define` of some other name is not walked for it (#837).
        let relinked = relinked_emits.iter().any(|emit| {
            introduced
                .iter()
                .any(|(defined, _)| *defined == emit.spelling)
        });
        if introduced.is_empty() || !(linked || relinked) {
            return expr;
        }
        fn settle(
            expr: &CoreExpr,
            introduced: &[(Rc<str>, ScopeSet)],
            emits: &[RelinkedEmit],
        ) -> CoreExpr {
            let introduced_here = |name: &Rc<str>, scopes: &ScopeSet| {
                introduced.iter().any(|(defined, at)| {
                    defined == name && patina_core::scope_resolve::is_candidate(at, scopes)
                })
            };
            // Grown with the depth of the code (#617). The rebuild carries
            // every other node's link (`map_children`).
            let mut settled = patina_core::walk::ensure_sufficient_stack(|| {
                expr.map_children(|child| settle(child, introduced, emits))
            });
            let (name, scopes, link) = match &mut settled.kind {
                CoreExprKind::Var { name, scopes, link } => (name, scopes, link),
                CoreExprKind::Set {
                    var,
                    scopes,
                    link,
                    value: _,
                } => (var, scopes, link),
                _ => return settled,
            };
            match link.map(Link::kind) {
                None => {}
                Some(LinkKind::Early) => {
                    if introduced_here(name, scopes) {
                        *link = None;
                    }
                }
                // A relinked node carries the spelling its template wrote;
                // the definition is named by the spelling relinking gave
                // the binder with its references, which this occurrence
                // had when it was emitted. Scopes are only ever added to
                // an identifier, so two mentions of one written name do not
                // come to share a scope set, and the pair names one emit.
                Some(LinkKind::Relinked) => {
                    let emit = emits
                        .iter()
                        .find(|emit| emit.written == *name && emit.scopes == *scopes)
                        .expect("a relinked node was emitted by this form");
                    if introduced_here(&emit.spelling, scopes) {
                        *link = None;
                        *name = Rc::clone(&emit.spelling);
                    }
                }
            }
            settled
        }
        settle(&expr, &introduced, &relinked_emits)
    }

    /// The spelling relinking gave `tv`, if it is an identifier *this
    /// expansion introduced* and the definition site's binding for its
    /// spelling was relinked.
    ///
    /// Only an identifier carrying the expansion's scope qualifies. The
    /// expander puts that scope on everything the template introduced and on
    /// nothing that arrived through a pattern variable — a user's symbol
    /// comes out of the expansion as an identifier too, but one *without*
    /// this scope, since the input flip put it there and the output flip
    /// took it off. So the `list` a template writes is renamed and the
    /// `(list 1 2 3)` the user wrote inside the macro call is not — they can
    /// mean different procedures, and under SRFI 101, where the program's
    /// `list` builds random-access lists and `(chibi test)`'s builds pairs,
    /// they do. Renaming by spelling alone rewrote the user's as well; that
    /// is Larceny family 35.
    fn introduced_alias<'gc>(
        &self,
        tv: Value<'gc>,
        renames: &Renames<'_, 'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Option<RelinkedName<'gc>> {
        let (name, scopes) = cx.get_identifier_data(tv)?;
        if !scopes.contains(&renames.expansion_scope) {
            return None;
        }
        match renames.aliases.get(&*name)? {
            Aliases::Sole(alias) => Some(*alias),
            // Which mention this occurrence is: the output flip added the
            // expansion's scope to what the template held, and nothing else
            // has touched it yet.
            Aliases::PerIdentity(aliases) => {
                let identity = scopes.without_scope(renames.expansion_scope);
                aliases
                    .iter()
                    .find(|(mention, _)| *mention == identity)
                    .map(|(_, alias)| *alias)
            }
        }
    }

    /// Substitute `renames` into `tv`, for the identifiers this expansion
    /// introduced (`introduced_alias`), wherever they stand, inside a quote
    /// too. Whether one is a reference is not known yet, since a macro may
    /// still take the quote apart or make a pattern variable of it, and need
    /// not be: as data it is the name its template wrote (`identifier_datum`,
    /// #887).
    ///
    /// An expansion can be circular, share a part many times or be nested
    /// deeper than code may be: the reader accepts datum labels, a macro
    /// passes on what it was given (#459), and `quote` keeps a datum of any
    /// depth (#617). So a pair or vector met again is not walked again, but is
    /// its copy, or itself where it is met inside itself; and the walk grows
    /// its stack.
    fn rewrite_refs<'gc>(
        &self,
        tv: Value<'gc>,
        renames: &Renames<'_, 'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Value<'gc> {
        if tv.is_pair() || tv.is_vector() {
            if let Some(&copy) = renames.met.borrow().get(&tv) {
                return copy;
            }
            renames.met.borrow_mut().insert(tv, tv);
            let rewritten = patina_core::walk::ensure_sufficient_stack(|| {
                let (mut elems, tail) = if tv.is_vector() {
                    (cx.vector_elements(tv).to_vec(), None)
                } else {
                    match list_to_vec_with_tail(tv, cx) {
                        Some((elems, tail)) => (elems, Some(tail)),
                        // A circular spine is left as it is, with what the
                        // template wrote in front of it: the desugarer
                        // refuses it as code, and as data a name that is
                        // not relinked is itself.
                        None => return tv,
                    }
                };
                let mut changed = false;
                let mut rewrite = |old| {
                    let new = self.rewrite_refs(old, renames, cx);
                    changed |= new != old;
                    new
                };
                for elem in &mut elems {
                    *elem = rewrite(*elem);
                }
                let tail = tail.map(rewrite);
                match tail {
                    _ if !changed => tv,
                    Some(tail) => cx.list_from_iter_with_tail(elems, tail),
                    None => cx.alloc_vector(elems),
                }
            });
            renames.met.borrow_mut().insert(tv, rewritten);
            return rewritten;
        }
        let Some(alias) = self.introduced_alias(tv, renames, cx) else {
            return tv;
        };
        // The renamed occurrence keeps the scopes it had: the expansion's is
        // what makes it the relinked identifier, in the form's table, and
        // the spelling does not tell two expansions of one macro apart
        // (`relink_spelling`); their scopes do, as they do for any other
        // identifier. Stripped, one expansion's binder of a library's
        // private name captured the same name free in another expansion
        // nested inside it: `(m (m 0))` answered `(lib (local 0))` where
        // chibi and Gauche answer `(lib (lib 0))`
        // (`macro_definition_env.rs`).
        let scopes = cx
            .get_identifier_data(tv)
            .map(|(_, scopes)| scopes)
            .unwrap_or_default();
        // The renamed copy is located where its original is: it takes the
        // original's source id, form span and all, with no write to the
        // document tables (#791).
        cx.alloc_relinked_copy(tv, &alias, scopes)
    }

    /// `value` as data: each identifier in it replaced by the symbol
    /// [`identifier_datum`](Self::identifier_datum) answers. Every step that
    /// makes data of syntax reads the syntax through here: `quote`, a
    /// self-evaluating vector, a `cond-expand` requirement and an import
    /// set, whose grammars read names, what `syntax-error` prints, and the
    /// names `%identifier-position` compares. A quasiquote's template asks
    /// `identifier_datum` itself, node by node.
    fn quoted_datum<'gc>(&self, value: Value<'gc>, cx: &mut FormCx<'_, 'gc>) -> Value<'gc> {
        let FormCx { cx, quoted, .. } = cx;
        if !self.early.any_relinked.get() {
            return utils::strip_identifiers_tagged(value, cx, quoted);
        }
        cx.map_syntax_identifiers_memo(value, quoted, |cx, identifier, _, _| {
            self.identifier_datum(identifier, cx)
        })
    }

    /// The symbol the identifier `tv` stands for as data, or `None` if `tv`
    /// is no identifier: the name its template wrote, where the form's table
    /// answers it (#887), since the spelling relinking gave it is no name a
    /// program wrote, and otherwise the symbol it carries, with no lookup of
    /// its spelling (`Cx::identifier_datum`, #790).
    fn identifier_datum<'gc>(&self, tv: Value<'gc>, cx: &Cx<'gc>) -> Option<Value<'gc>> {
        if self.early.any_relinked.get() {
            let (name, scopes) = cx.get_identifier_data(tv)?;
            if let Some(written) = self.written_spelling(&name, &scopes) {
                return Some(cx.intern_symbol(&written));
            }
        }
        cx.identifier_datum(tv)
    }

    /// Look up authoritative provenance for a syntax node.
    fn lookup_source<'gc>(&self, tv: Value<'gc>, cx: &Cx<'gc>) -> Option<SourceLocation> {
        cx.source(tv)
    }

    /// Desugar a form (surface syntax) to CoreExpr (core IR), reading and
    /// expanding it through `cx`.
    ///
    /// This is the primary entry point for desugaring, once per top-level
    /// form.
    pub fn desugar_tagged<'gc>(
        &self,
        tagged: Value<'gc>,
        cx: &mut Cx<'gc>,
        literals: &LiteralPool,
    ) -> Result<CoreExpr> {
        // The entry point, and only that: everything inside a form recurses
        // through `desugar_form`. So returning from here is the end of a
        // top-level form — where early bindings are settled
        // (`settle_early_bindings`) and the form forgotten, whether or not it
        // desugared. Recursing through here instead would forget a form
        // halfway through it, which is what the assertion is for.
        debug_assert!(
            self.early.is_idle() && self.open_forms.borrow().is_empty(),
            "`desugar_tagged` is the per-form entry point; recurse through `desugar_form`"
        );
        // A form's declarations hold cells of its context (#834), so none
        // may outlive the form: cleared at entry, and on the way out by a
        // guard, so that a form that unwinds clears them too.
        debug_assert!(
            self.declarations.borrow().is_empty(),
            "a form's declarations outlived it"
        );
        let _reset = ResetDeclarations(&self.declarations);
        *self.declarations.borrow_mut() = declarations::Declarations::default();
        self.form.set(NEXT_FORM.fetch_add(1, Ordering::Relaxed));
        let mut cx = FormCx {
            cx,
            literals,
            quoted: HashMap::new(),
            included: HashMap::new(),
            scanned_files: Vec::new(),
        };
        let result = self.desugar_form(tagged, &mut cx);
        let finished = self.early.finish_form();
        result.map(|expr| Self::settle_early_bindings(expr, finished))
    }

    /// Expand a form while installing its imports in source order. Both
    /// backends, including their eval/load and library paths, use this entry.
    /// The callback retains its own error type: a library initializer can
    /// raise or escape, which must not become a string-only syntax error.
    pub fn desugar_with_imports<'gc, E>(
        &self,
        tagged: Value<'gc>,
        cx: &mut Cx<'gc>,
        literals: &LiteralPool,
        import: impl FnMut(&crate::ImportSet, &Rc<Environment>) -> std::result::Result<(), E>,
        syntax_error: impl FnOnce(DesugarError) -> E,
    ) -> std::result::Result<CoreExpr, E> {
        // Loading an import can execute Scheme. The unfinished input, include
        // datums, and partially built IR live in this Rust stack until we
        // return; none is yet a machine root. They are values of `cx`, and
        // nothing collects while a context lives (#624, #704).
        let import = RefCell::new(import);
        let failure = RefCell::new(None);
        let handler = |set: &crate::ImportSet, env: &Rc<Environment>, cx: &mut Cx<'_>| {
            // When a variable has been declared earlier in this form, an
            // import can supersede its expansion binding. Stage the import
            // to learn exactly which names it installs, preserving shared
            // locations when bringing them into the real environment.
            #[expect(
                clippy::disallowed_methods,
                reason = "[cx] stages one import's bindings, locations the loaded library owns \
                          (#406), before they are copied into `env`: no value of its own, and the \
                          whole expansion runs in the caller's context, beneath which nothing \
                          collects"
            )]
            let staged = (!self.declarations.borrow().is_empty())
                .then(|| Rc::new(Environment::child_frame(env.clone())));
            if let Err(error) = import.borrow_mut()(set, staged.as_ref().unwrap_or(env)) {
                *failure.borrow_mut() = Some(error);
                return Err(DesugarError::Other("import failed".into()));
            }
            if let Some(staged) = staged {
                let target = NamespaceView::of(env);
                for name in cx.local_names(NamespaceView::of(&staged)) {
                    cx.copy_binding(target, name.as_str(), &staged, &name);
                    self.declarations
                        .borrow_mut()
                        .forget(env, &name, &ScopeSet::new());
                }
            }
            Ok(())
        };
        let desugarer = Desugarer {
            env: self.env.clone(),
            current_scopes: self.current_scopes.clone(),
            source_map: self.source_map.clone(),
            fs: self.fs.clone(),
            include_dirs: self.include_dirs.clone(),
            early: self.early.clone(),
            declarations: self.declarations.clone(),
            open_forms: self.open_forms.clone(),
            form: self.form.clone(),
            splicing: self.splicing.clone(),
            definition_context: Cell::new(self.definition_context.get()),
            top_level: Cell::new(self.top_level.get()),
            import_handler: Some(&handler),
        };
        let result = desugarer.desugar_tagged(tagged, cx, literals);
        if let Some(error) = failure.into_inner() {
            Err(error)
        } else {
            result.map_err(syntax_error)
        }
    }

    /// An operand is not a definition context. Restore the caller's context
    /// even when expansion fails; nested body desugarers start a new context.
    fn desugar_expression<'gc>(
        &self,
        tagged: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let previous = self.definition_context.replace(false);
        let top_level = self.top_level.replace(false);
        let result = self.desugar_form(tagged, cx);
        self.definition_context.set(previous);
        self.top_level.set(top_level);
        result
    }

    /// One form, and what every form recurses through. Internal recursion
    /// comes here rather than through `desugar_tagged`, whose bookkeeping is
    /// per top-level form and was a measurable cost per *node*.
    ///
    /// So it is also where the desugarer's stack grows: every level of the
    /// code it desugars is a call here, and a few more frames below it, and
    /// code nested deeply ran the thread out of stack and aborted the process
    /// (#617). Only a compound form goes deeper. How deep it may go is
    /// `desugar_open_form`'s to say.
    fn desugar_form<'gc>(&self, tagged: Value<'gc>, cx: &mut FormCx<'_, 'gc>) -> Result<CoreExpr> {
        patina_core::walk::ensure_sufficient_stack_if(tagged.is_pair(), || {
            let source = self.lookup_source(tagged, cx);
            let mut expr = self
                .desugar_form_inner(tagged, cx)
                .map_err(|error| error.at_opt(source.clone()))?;
            if expr.source.is_none() {
                expr.source = source;
            }
            Ok(expr)
        })
    }

    fn desugar_form_inner<'gc>(
        &self,
        tagged: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let _phase = patina_core::scope_trace::enter(patina_core::scope_trace::Phase::Desugar);
        // Immediate values - no heap access needed
        if tagged.is_fixnum() {
            return Ok(CoreExpr::new(CoreExprKind::Literal(
                cx.literals.add(tagged),
            )));
        }
        if tagged.is_char() {
            return Ok(CoreExpr::new(CoreExprKind::Literal(
                cx.literals.add(tagged),
            )));
        }
        if tagged == Value::TRUE || tagged == Value::FALSE {
            return Ok(CoreExpr::new(CoreExprKind::Literal(
                cx.literals.add(tagged),
            )));
        }
        if tagged == Value::NULL {
            return Ok(CoreExpr::new(CoreExprKind::Literal(
                cx.literals.add(tagged),
            )));
        }
        if tagged == Value::UNSPECIFIED {
            return Ok(CoreExpr::new(CoreExprKind::Literal(
                cx.literals.add(tagged),
            )));
        }
        if tagged == Value::EOF {
            return Ok(CoreExpr::new(CoreExprKind::Literal(
                cx.literals.add(tagged),
            )));
        }

        // Symbol - variable reference without scopes
        if let Some(name) = cx.get_symbol_name(tagged).map(Rc::<str>::from) {
            let scopes = ScopeSet::new();
            self.reject_syntax_as_value(&name, &scopes, cx)?;
            return Ok(CoreExpr::new(CoreExprKind::var(name, scopes)));
        }

        // Identifier - variable reference with scopes (for hygiene)
        if let Some((name, scopes)) = cx.get_identifier_data_any(tagged) {
            let (name, link) =
                self.linked_reference(name, &scopes, patina_core::scope_trace::Op::Get, cx)?;
            return Ok(CoreExpr::new(CoreExprKind::linked_var(name, scopes, link)));
        }

        // Native heap types - self-evaluating literals
        // String - native heap strings now support mutation directly
        if tagged.is_string() {
            return Ok(CoreExpr::new(CoreExprKind::Literal(
                cx.literals.add(tagged),
            )));
        }
        if tagged.is_vector() {
            let datum = self.quoted_datum(tagged, cx);
            return Ok(CoreExpr::new(CoreExprKind::Literal(cx.literals.add(datum))));
        }
        // Numeric types stored natively on heap
        if cx.is_complex(tagged) {
            return Ok(CoreExpr::new(CoreExprKind::Literal(
                cx.literals.add(tagged),
            )));
        }
        if cx.is_real(tagged) {
            return Ok(CoreExpr::new(CoreExprKind::Literal(
                cx.literals.add(tagged),
            )));
        }
        if cx.is_bigint(tagged) {
            return Ok(CoreExpr::new(CoreExprKind::Literal(
                cx.literals.add(tagged),
            )));
        }
        if cx.is_rational(tagged) {
            return Ok(CoreExpr::new(CoreExprKind::Literal(
                cx.literals.add(tagged),
            )));
        }
        if cx.is_bytevector(tagged) {
            return Ok(CoreExpr::new(CoreExprKind::Literal(
                cx.literals.add(tagged),
            )));
        }

        // Pair - special form or application
        if tagged.is_pair() {
            // desugar_form attaches this node's location unless a nested
            // expression or error already has a more precise one.
            return self.desugar_open_form(tagged, cx);
        }

        // All valid AST types should be handled above
        Err(DesugarError::InvalidSyntax(
            "Cannot desugar unknown tagged value type".to_string(),
        ))
    }

    /// [`Self::desugar_list_tagged`], for a form that is not circular.
    ///
    /// The reader accepts datum labels, so a program can hold a form whose
    /// spine comes back on itself, `(begin . #0=(1 . #0#))`, or one that
    /// contains itself, `#0=(list 1 #0#)`. Neither is code — R7RS 2.4 allows a
    /// cycle only in a literal — and each walk of the first collected until
    /// memory ran out while the second recursed until the stack overflowed
    /// (#459). Checked here, where every compound form comes through, as
    /// Gauche checks `list?` at the head of each form and chibi `sexp_listp`.
    /// A circular literal is untouched: `quote` does not desugar its datum.
    ///
    /// And where a form nested past [`MAX_FORM_DEPTH`] is refused, counting
    /// what macros expanded it into (#617): every compound form is entered
    /// here, so the forms open here are the depth.
    ///
    /// [`MAX_FORM_DEPTH`]: patina_core::walk::MAX_FORM_DEPTH
    fn desugar_open_form<'gc>(
        &self,
        form: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        if cx.spine_is_circular(form) {
            return Err(DesugarError::InvalidSyntax(format!(
                "a form must be a proper list, not a circular one: {}",
                cx.format(form)
            )));
        }
        if self.open_forms.borrow().depth() >= patina_core::walk::MAX_FORM_DEPTH {
            return Err(DesugarError::nested_too_deeply(form, cx));
        }
        if !self.open_forms.borrow_mut().enter(form.tagged()) {
            return Err(DesugarError::InvalidSyntax(format!(
                "a form cannot contain itself: {}",
                cx.format(form)
            )));
        }
        let desugared = self.desugar_list_tagged(form, cx);
        self.open_forms.borrow_mut().leave();
        desugared
    }

    /// Desugar a list (a pair) - special form or application
    fn desugar_list_tagged<'gc>(
        &self,
        list: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        // Step 1: Get car/cdr
        let (car, cdr) = cx.try_pair(list).ok_or_else(|| {
            DesugarError::InvalidSyntax("Expected a pair in desugar_list_tagged".to_string())
        })?;

        // Step 2: Extract operator name and the scopes it was written with
        // (immutable access only). The scopes used to be discarded here and the
        // head looked up without them, while value position looked up *with*
        // them — one of the two ways the two lookups had drifted apart before
        // `resolve_syntax` merged them.
        let (name, head_scopes) = match self.identifier_of(car, cx) {
            Some((name, scopes)) => (Some(name), scopes),
            None => (None, ScopeSet::new()),
        };

        // Step 3: Resolve the head symbol, once, for everything a binding can
        // make it mean.
        //
        // A `syntax-rules` macro and a core syntactic keyword are both syntax
        // that the head names, and both are ordinary bindings, so one lookup
        // must find whichever the environment holds. Asking only about macros
        // here is what let `(define-syntax if …)` take effect while
        // `(define (if a b c) …)` did not: the macro was looked up and the
        // procedure was not, so the name match below still claimed the form.
        //
        // The lookup behind `resolve_syntax` is shared with value position,
        // `set!` and the head of a transformer, so all four agree on what
        // counts as syntax. A name bound to anything else answers `None` here
        // and falls through to an ordinary application, which is what lets a
        // definition shadow a keyword.
        let (macro_to_expand, core_form) = match &name {
            Some(sym) => match self.resolve_syntax(sym, &head_scopes, cx)? {
                Some(SyntaxRef::Macro(mac, m)) => (Some((mac, m)), None),
                Some(SyntaxRef::CoreSyntax(form)) => (None, Some(form)),
                None => (None, None),
            },
            _ => (None, None),
        };

        // Handle macro expansion. The expander hands back the expanded form,
        // and also the scope this expansion minted, which the relinker below
        // needs.
        if let Some((mac, compiled_macro)) = macro_to_expand {
            // Save call-site source location before expansion
            let call_site_source = self.lookup_source(list, cx);

            self.put_back_carried(mac, &compiled_macro, cx);

            // The expansion is stamped with where the use is as the output
            // flip copies it, in the same walk (#794).
            let stamp = call_site_source
                .as_ref()
                .map(|call_site| patina_core::ExpansionStamp::new(call_site, self.form.get()));
            let patina_macros::MacroExpansion {
                form: expanded_tagged,
                scope: expansion_scope,
            } = self
                .expand_macro(mac, &compiled_macro, list, cx, stamp.as_ref())
                .map_err(|e| match e {
                    // Refused as every resolution the rule does not determine is,
                    // not reported as a failed expansion.
                    patina_macros::MacroError::AmbiguousReference(message) => {
                        DesugarError::AmbiguousReference(message)
                    }
                    // Every `syntax-rules` rule refused the form. The expander's
                    // message says so; wrapping it as "Macro expansion failed:
                    // Invalid syntax: …" said "Invalid syntax" twice and nothing
                    // more (#432).
                    patina_macros::MacroError::NoMatchingPattern(name) => {
                        DesugarError::InvalidSyntax(format!(
                            "no `syntax-rules` pattern of `{name}` matches this use"
                        ))
                    }
                    // What it would have substituted nests past the limit
                    // the desugarer holds the expansion to anyway (#617).
                    patina_macros::MacroError::NestedTooDeeply => {
                        DesugarError::nested_too_deeply(list, cx)
                    }
                    other => {
                        DesugarError::InvalidSyntax(format!("Macro expansion failed: {}", other))
                    }
                })?;

            // Referential transparency: a template's free identifiers denote what
            // they were bound to where the macro was *defined*. Link any that the
            // use site cannot resolve back to the definition environment before
            // desugaring, otherwise they become bare global loads here and fail.
            let expanded_tagged = self.link_definition_env_refs(
                expanded_tagged,
                expansion_scope,
                &compiled_macro,
                cx,
            );

            // Continue desugaring the expansion
            let mut expr = self.desugar_form(expanded_tagged, cx)?;
            // An expansion whose form has no location, one whose head is no
            // identifier (`((f))`), is located at the use, with this
            // expansion in its chain, as the stamp located such a form
            // before a list was located by its head (#792).
            if expr.source.is_none() {
                expr.source = call_site_source
                    .map(|loc| expanded_at_use(loc, &compiled_macro.name, self.form.get()));
            }
            return Ok(expr);
        }

        // A core syntactic keyword, reached through its binding. Dispatch on
        // the *form* rather than on the name it was reached by, which is what
        // makes an import rename work: after `(rename (begin blk))`, `(blk 1 2)`
        // arrives here as `Begin`.
        if let Some(form) = core_form {
            return self.desugar_core_form(form, cdr, cx);
        }

        // `(apply f args)` is lowered to `CoreExpr::Apply`, an optimisation,
        // where the head is bound to the `apply` primitive itself — keyed on
        // the binding, as `core_form` above is (#443). A program's own
        // `(define (apply f xs) …)` is an ordinary call now, where the
        // spelling alone used to lower it and ignore the definition; so is a
        // local `apply`, which resolves to its own binding and not the
        // primitive. The spelling stays as a filter in front: resolving every
        // head's value would cost each application a second lookup, and a
        // head spelled otherwise was never lowered.
        if let Some(sym) = &name
            && sym.as_ref() == APPLY
            && self.head_is_the_apply_primitive(sym, &head_scopes, cx)
        {
            return self.desugar_apply_tagged(list, cdr, cx);
        }

        // Regular application
        self.desugar_app_tagged(list, cx)
    }

    /// Desugar a core syntactic keyword in head position.
    ///
    /// The single dispatch point for the forms the desugarer implements. It
    /// takes a [`CoreForm`] rather than a name so that a keyword reached under
    /// an import rename or a prefix lands in the same arm as one spelled out.
    fn desugar_core_form<'gc>(
        &self,
        form: CoreForm,
        cdr: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        match form {
            CoreForm::Quote => self.desugar_quote_tagged(cdr, cx),
            CoreForm::Quasiquote => self.desugar_quasiquote_tagged(cdr, cx),
            CoreForm::Lambda => self.desugar_lambda_tagged(cdr, cx),
            CoreForm::If => self.desugar_if_tagged(cdr, cx),
            CoreForm::Set => self.desugar_set_tagged(cdr, cx),
            CoreForm::Define => self.desugar_define_tagged(cdr, cx),
            CoreForm::DefineSyntax => self.desugar_define_syntax_tagged(cdr, cx),
            CoreForm::LetSyntax => self.desugar_let_syntax_tagged(cdr, cx),
            CoreForm::LetrecSyntax => self.desugar_letrec_syntax_tagged(cdr, cx),
            CoreForm::SplicingLetSyntax => {
                self.desugar_let_syntax_impl_tagged(cdr, cx, false, true)
            }
            CoreForm::SplicingLetrecSyntax => {
                self.desugar_let_syntax_impl_tagged(cdr, cx, true, true)
            }
            CoreForm::Begin => self.desugar_begin_tagged(cdr, cx),
            CoreForm::Import => self.desugar_import_tagged(cdr, cx),
            CoreForm::CondExpand => self.desugar_cond_expand_tagged(cdr, cx),
            CoreForm::Include => self.desugar_include_tagged(cdr, cx, false),
            CoreForm::IncludeCi => self.desugar_include_tagged(cdr, cx, true),
            CoreForm::SyntaxError => self.desugar_syntax_error_tagged(cdr, cx),
            CoreForm::Expand => self.desugar_expand_tagged(cdr, cx),
            CoreForm::IdentifierPosition => self.desugar_identifier_position_tagged(cdr, cx),

            // Auxiliary keywords mean something only inside an enclosing form:
            // `else` inside `cond`, `unquote` inside a template, `syntax-rules`
            // inside `define-syntax`. In head position each is a mistake, and
            // saying which beats reporting that a symbol is not a procedure —
            // which is what `(else 1)` used to report, because `base.sld` bound
            // `else` to the symbol `'else` to get it through an import set.
            //
            // A catch-all rather than the seven variants spelled out again:
            // `CoreForm::is_dispatching` is the one place that classification
            // lives, and listing it twice is how the two come to disagree. The
            // cost is that a *new* dispatching form with no arm above lands
            // here instead of failing to compile — which the assertion turns
            // into a loud failure across the test suite.
            form => {
                debug_assert!(
                    !form.is_dispatching(),
                    "`{form}` is classified as dispatching but has no arm in desugar_core_form"
                );
                Err(DesugarError::InvalidSyntax(format!(
                    "invalid use of auxiliary syntax: {}",
                    form
                )))
            }
        }
    }

    /// Desugar lambda
    fn desugar_lambda_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let args_vec = utils::list_to_vec_tagged(args, cx)?;

        if args_vec.is_empty() {
            return Err(DesugarError::InvalidSyntax(
                "lambda requires formals and body".to_string(),
            ));
        }

        let formals_tv = args_vec[0];
        let body_tvs: Vec<_> = args_vec[1..].to_vec();

        if body_tvs.is_empty() {
            return Err(DesugarError::EmptyBody("lambda".to_string()));
        }

        let params = utils::convert_formals_tagged(formals_tv, cx)?;

        // Create a fresh scope for this lambda's bindings
        // This is used for:
        // 1. Non-macro parameters (they have no scopes, need fresh scope)
        // 2. let-syntax inside the lambda (to capture lexical context)
        let binding_scope = ScopeId::fresh();
        let body_scopes = self.current_scopes.with_scope(binding_scope);

        // Desugar body with:
        // 1. The new scope set (for hygiene)
        // 2. The parameters, which shadow outer bindings of those names
        // 3. The body's own internal definitions, which bind over all of it
        let binders = utils::formals_to_binders(&params);
        let body_tvs = Self::scope_body(&binders, &body_tvs, binding_scope, cx);
        let body_desugarer = self.enter_binding_form(binders, binding_scope, cx);

        let (body_desugarer, body_tvs) =
            body_desugarer.enter_body_definitions(&body_tvs, binding_scope, cx);

        // Desugar body expressions with internal define-syntax handling
        let body = body_desugarer.desugar_body_tagged(&body_tvs, cx, &body_scopes)?;

        Ok(CoreExpr::new(CoreExprKind::Lambda {
            params,
            body,
            // The set the body was desugared with, unconditionally — the
            // `define` shorthand says the same thing at its own `Lambda`.
            // There used to be a whole-lambda `has_macro_scopes` gate that
            // zeroed this when *any* parameter carried scopes, but both
            // readers already dispatch per parameter on `ScopedParam::scopes`
            // before looking here, so the gate only ever spoke for the mixed
            // case — and there it silently disagreed with the shorthand.
            binding_scopes: Rc::new(body_scopes),
        }))
    }

    /// Desugar a body that may contain internal define-syntax forms
    ///
    /// Matches the behavior of `desugar_body_with_internal_defines`: when encountering
    /// `define-syntax`, creates a child environment to scope the macro locally instead
    /// of polluting the global environment. `self` is the desugarer that has
    /// entered the body.
    fn desugar_body_tagged<'gc>(
        &self,
        body_tvs: &[Value<'gc>],
        cx: &mut FormCx<'_, 'gc>,
        body_scopes: &ScopeSet,
    ) -> Result<Vec<CoreExpr>> {
        let env = self.env.clone();

        let mut body_exprs = Vec::new();
        let mut current_env = env.clone();
        let mut current_desugarer = self.with_new_env(env, body_scopes.clone());

        for tv in body_tvs {
            // Check if this is a define-syntax form BEFORE desugaring.
            // Asked of `current_desugarer`, not `self`: the answer depends on
            // what `define-syntax` is bound to *here*, which the body's own
            // shadows and earlier internal macros can change. The transformer
            // is compiled there too, for what `syntax-rules` is bound to.
            let define_syntax_info = current_desugarer.try_parse_define_syntax_tagged(*tv, cx);

            if let Some((macro_name, binder_scopes, transformer_tv)) = define_syntax_info {
                // Compile the macro immediately
                let compiled = current_desugarer.compile_syntax_rules_tagged(
                    transformer_tv,
                    cx,
                    macro_name.clone(),
                    &current_env,
                    body_scopes,
                )?;

                // Create a new child environment with the macro binding
                #[expect(
                    clippy::disallowed_methods,
                    reason = "[cx] binds an internal `define-syntax`'s macro for the rest of the \
                              body's expansion, held across no re-entry: a body is not an import \
                              context (`top_level` is false, so `desugar_import_tagged` refuses \
                              one), and expansion reaches no other safe point. Afterwards the \
                              macro lives only through a live macro's definition environment, \
                              which the collector traces"
                )]
                let new_env = Rc::new(Environment::child_frame(current_env.clone()));
                let tv = Self::alloc_compiled_macro(compiled, cx);
                current_desugarer.define_syntax_binding(
                    &new_env,
                    macro_name,
                    binder_scopes,
                    tv,
                    cx,
                );

                current_env = new_env.clone();
                current_desugarer = current_desugarer.with_new_env(new_env, body_scopes.clone());
            } else {
                let desugared = current_desugarer.desugar_form(*tv, cx)?;

                // Every expression is kept, including one that desugars to
                // `Literal(Unspecified)`.
                //
                // This used to drop those, to discard the placeholder a
                // `define-syntax` leaves behind — but that arm is the `if let`
                // above, which never reaches here, so the filter only ever hit
                // *real* expressions that happen to evaluate to unspecified. A
                // bare `(begin)` is one, and dropping it was wrong twice over:
                // as a body's only form it produced "Body must contain at least
                // one expression", and as a body's *last* form it silently
                // handed the body the previous expression's value, where R7RS
                // 4.1.4 says a body's value is its last expression's.
                body_exprs.push(desugared);
            }
        }

        if body_exprs.is_empty() {
            return Err(DesugarError::InvalidSyntax(
                "Body must contain at least one expression (not just define-syntax)".to_string(),
            ));
        }

        Ok(body_exprs)
    }

    /// Try to parse a form as a define-syntax form
    ///
    /// Returns (macro_name, binder_scopes, transformer_tv) if the form is a
    /// (define-syntax name transformer) form.
    fn try_parse_define_syntax_tagged<'gc>(
        &self,
        tagged: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Option<(Rc<str>, ScopeSet, Value<'gc>)> {
        // Must be a pair
        if !tagged.is_pair() {
            return None;
        }

        // Recognized through its binding, not its spelling, as the head of
        // every form is (#88, audit F4). A shadowed `define-syntax` is an
        // ordinary call, and one reached under an import rename still defines
        // a macro.
        let head = { cx.get_pair(tagged).0 };
        let is_define_syntax = self
            .identifier_of(head, cx)
            .and_then(|(name, scopes)| self.resolve_syntax(&name, &scopes, cx).ok().flatten())
            .is_some_and(|found| matches!(found, SyntaxRef::CoreSyntax(CoreForm::DefineSyntax)));
        if !is_define_syntax {
            return None;
        }
        let (_, cdr) = cx.get_pair(tagged);

        // Parse (name transformer) from cdr
        if !cdr.is_pair() {
            return None;
        }
        let (name_tv, rest) = cx.get_pair(cdr);
        if !rest.is_pair() {
            return None;
        }
        let (transformer_tv, tail) = cx.get_pair(rest);
        if tail != Value::NULL {
            return None;
        }

        let (macro_name, binder_scopes) = utils::symbol_or_identifier(name_tv, cx)?;

        Some((macro_name, binder_scopes, transformer_tv))
    }

    /// Desugar if
    fn desugar_if_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let args_vec = utils::list_to_vec_tagged(args, cx)?;

        match args_vec.len() {
            2 => {
                let test = self.desugar_expression(args_vec[0], cx)?;
                let then = self.desugar_expression(args_vec[1], cx)?;
                Ok(CoreExpr::new(CoreExprKind::If {
                    test: Rc::new(test),
                    then: Rc::new(then),
                    else_: CoreExpr::rc(CoreExprKind::Literal(Lit::UNSPECIFIED)),
                }))
            }
            3 => {
                let test = self.desugar_expression(args_vec[0], cx)?;
                let then = self.desugar_expression(args_vec[1], cx)?;
                let else_ = self.desugar_expression(args_vec[2], cx)?;
                Ok(CoreExpr::new(CoreExprKind::If {
                    test: Rc::new(test),
                    then: Rc::new(then),
                    else_: Rc::new(else_),
                }))
            }
            _ => Err(DesugarError::WrongArgCount {
                form: "if".to_string(),
                expected: "2 or 3".to_string(),
                got: args_vec.len(),
            }),
        }
    }

    /// Desugar set!
    fn desugar_set_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let args_vec = utils::list_to_vec_tagged(args, cx)?;

        if args_vec.len() != 2 {
            return Err(DesugarError::WrongArgCount {
                form: "set!".to_string(),
                expected: "2".to_string(),
                got: args_vec.len(),
            });
        }

        let var_tv = args_vec[0];
        let Some((name, scopes)) = self.identifier_of(var_tv, cx) else {
            return Err(DesugarError::InvalidSyntax(
                "set! requires a symbol as first argument".to_string(),
            ));
        };

        // `set!` refuses syntax for the same reason a value reference does, and
        // by the same call. R7RS §5.3.1 licenses a *definition* over a
        // syntactic keyword — "if ⟨variable⟩ is not bound, or is a syntactic
        // keyword, then the definition will bind ⟨variable⟩ to a new location"
        // — and says nothing of the sort for `set!`, whose ⟨variable⟩ must
        // already be one (§4.1.6, §3.1). chibi rejects `(set! if 5)` with the
        // same message it gives for `(list if)`; Gauche accepts it and then
        // breaks inside its own startup code. Without this, reading syntax was
        // an error while overwriting it silently succeeded.
        let (name, link) =
            self.linked_reference(name, &scopes, patina_core::scope_trace::Op::Set, cx)?;

        let value = self.desugar_expression(args_vec[1], cx)?;

        let mut expr = CoreExpr::new(CoreExprKind::linked_set(name, scopes, Rc::new(value), link));
        expr.source = self.lookup_source(var_tv, cx);
        Ok(expr)
    }

    /// Desugar define
    fn desugar_define_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let args_vec = utils::list_to_vec_tagged(args, cx)?;

        if args_vec.is_empty() {
            return Err(DesugarError::InvalidSyntax(
                "define requires at least a name".to_string(),
            ));
        }

        let first = args_vec[0];

        // Check if it's function shorthand: (define (name params...) body...)
        if first.is_pair() {
            let (name, name_scopes, formals_tv) = utils::parse_define_function_tagged(first, cx)?;
            let name_scopes = self.spliced_definition_scopes(name_scopes);
            let body_tvs: Vec<_> = args_vec[1..].to_vec();

            if body_tvs.is_empty() {
                return Err(DesugarError::EmptyBody("define".to_string()));
            }

            let params = utils::convert_formals_tagged(formals_tv, cx)?;
            self.declare_top_level_variable(&name, &name_scopes, cx);

            // Create a fresh binding scope for this lambda, and give the body
            // the scopes that include it.
            //
            // The shorthand is a lambda, and its body has to be scoped like
            // one. Taking `self.current_scopes` unchanged left the set *empty*
            // at top level, and an empty scope set is not a narrow scope but no
            // scope at all: `Environment::insert_scoped` routes it to a plain
            // `define`, so `(define (f if) …)` installed a name-visible global
            // `if` that shadowed the special form for every macro-introduced
            // reference as well as its own body. `a_generated_macro_keeps_its_
            // keywords_under_a_shorthand_parameter` pins it.
            let binding_scope = ScopeId::fresh();
            let body_scopes = self.current_scopes.with_scope(binding_scope);

            // Create the body's desugarer, binding the formals and the body's
            // own internal definitions (see `body_definition_names`).
            let binders = utils::formals_to_binders(&params);
            let body_tvs = Self::scope_body(&binders, &body_tvs, binding_scope, cx);
            let body_desugarer = self.enter_binding_form(binders, binding_scope, cx);

            let (body_desugarer, body_tvs) =
                body_desugarer.enter_body_definitions(&body_tvs, binding_scope, cx);

            let body: Vec<CoreExpr> = body_tvs
                .iter()
                .map(|tv| body_desugarer.desugar_form(*tv, cx))
                .collect::<Result<Vec<_>>>()?;

            self.note_introduced_definition(&name, &name_scopes);
            return Ok(CoreExpr::new(CoreExprKind::Define {
                name,
                scopes: name_scopes,
                value: CoreExpr::rc(CoreExprKind::Lambda {
                    params,
                    body,
                    binding_scopes: Rc::new(body_scopes.clone()),
                }),
            }));
        }

        // Simple variable define: (define name value)
        //
        // The scope set travels with the name. A macro-introduced binding is
        // only distinguishable from the same name introduced by another
        // expansion by its scopes, so dropping them here is what made a
        // recursive macro's per-element temporaries collapse onto one.
        let (name, name_scopes) = self.identifier_of(first, cx).ok_or_else(|| {
            DesugarError::InvalidSyntax("define requires a symbol as first argument".to_string())
        })?;

        let name_scopes = self.spliced_definition_scopes(name_scopes);

        if args_vec.len() != 2 {
            return Err(DesugarError::WrongArgCount {
                form: "define".to_string(),
                expected: "2".to_string(),
                got: args_vec.len(),
            });
        }

        self.declare_top_level_variable(&name, &name_scopes, cx);
        let value_tv = args_vec[1];
        let value = self.desugar_expression(value_tv, cx)?;

        self.note_introduced_definition(&name, &name_scopes);
        Ok(CoreExpr::new(CoreExprKind::Define {
            name,
            scopes: name_scopes,
            value: Rc::new(value),
        }))
    }

    /// Desugar begin
    fn desugar_begin_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let exprs = utils::list_to_vec_tagged(args, cx)?;

        if exprs.is_empty() {
            // (begin) with no body is valid in Scheme, returns unspecified
            return Ok(CoreExpr::new(CoreExprKind::Literal(Lit::UNSPECIFIED)));
        }

        let body: Vec<CoreExpr> = exprs
            .iter()
            .map(|tv| self.desugar_form(*tv, cx))
            .collect::<Result<Vec<_>>>()?;

        Ok(CoreExpr::new(CoreExprKind::Begin(body)))
    }

    /// Whether the head `name`, written with `scopes`, is bound to the `apply`
    /// primitive — what lets `(apply f args)` be lowered to `CoreExpr::Apply`
    /// (#443). Asked of the value, so an import rename or prefix of the real
    /// `apply` still is it, and anything else of that spelling is not.
    fn head_is_the_apply_primitive(&self, name: &str, scopes: &ScopeSet, cx: &Cx<'_>) -> bool {
        // As `resolve_reference` does: a head written in source stands in the
        // scopes the desugarer has accumulated, so a local `apply` is seen.
        let scopes = if scopes.is_empty() {
            &self.current_scopes
        } else {
            scopes
        };
        let Ok((Some(value), _)) =
            cx.resolve_with_scopes(&self.expansion_env(&self.env, cx), name, scopes)
        else {
            return false;
        };
        cx.get_procedure(value).is_some_and(|procedure| {
            matches!(
                procedure.as_ref(),
                patina_core::procedure::Procedure::Primitive { name: APPLY, .. }
            )
        })
    }

    /// Desugar apply
    fn desugar_apply_tagged<'gc>(
        &self,
        list: Value<'gc>,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let args_vec = utils::list_to_vec_tagged(args, cx)?;

        if args_vec.len() < 2 {
            // Don't reject at compile time — fall through to regular
            // procedure call so the runtime raises the arity error.
            // This allows (guard ...) and (test-error ...) to catch it.
            return self.desugar_app_tagged(list, cx);
        }

        let func = self.desugar_expression(args_vec[0], cx)?;
        let operands: Vec<CoreExpr> = args_vec[1..]
            .iter()
            .map(|tv| self.desugar_expression(*tv, cx))
            .collect::<Result<Vec<_>>>()?;

        Ok(CoreExpr::new(CoreExprKind::Apply {
            func: Rc::new(func),
            args: operands,
        }))
    }

    /// Desugar application
    fn desugar_app_tagged<'gc>(
        &self,
        list: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let exprs = utils::list_to_vec_tagged(list, cx)?;

        if exprs.is_empty() {
            return Err(DesugarError::InvalidSyntax("Empty application".to_string()));
        }

        let func = self.desugar_expression(exprs[0], cx)?;
        let operands: Vec<CoreExpr> = exprs[1..]
            .iter()
            .map(|tv| self.desugar_expression(*tv, cx))
            .collect::<Result<Vec<_>>>()?;

        Ok(CoreExpr::new(CoreExprKind::App {
            func: Rc::new(func),
            args: operands,
        }))
    }

    /// Desugar quote: (quote datum) → Quote(datum)
    ///
    /// Strips identifiers to symbols in quoted data (hygiene cleanup).
    fn desugar_quote_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let args_vec = utils::list_to_vec_tagged(args, cx)?;
        if args_vec.len() != 1 {
            return Err(DesugarError::WrongArgCount {
                form: "quote".to_string(),
                expected: "1".to_string(),
                got: args_vec.len(),
            });
        }
        let datum = self.quoted_datum(args_vec[0], cx);
        Ok(CoreExpr::new(CoreExprKind::Quote(cx.literals.add(datum))))
    }

    /// Desugar quasiquote: `(quasiquote template)` → `Quasiquote`, holding
    /// what the template builds with its unquoted expressions desugared here,
    /// in this form (`quasiquote.rs`).
    fn desugar_quasiquote_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let args_vec = utils::list_to_vec_tagged(args, cx)?;
        if args_vec.len() != 1 {
            return Err(DesugarError::WrongArgCount {
                form: "quasiquote".to_string(),
                expected: "1".to_string(),
                got: args_vec.len(),
            });
        }
        let template = self.derive_quasi_template(args_vec[0], cx)?;
        Ok(CoreExpr::new(CoreExprKind::Quasiquote(template)))
    }

    /// Desugar define-syntax
    ///
    /// Extracts name and transformer from the args, and passes the transformer
    /// to `compile_syntax_rules_tagged`.
    fn desugar_define_syntax_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let args_vec = utils::list_to_vec_tagged(args, cx)?;

        if args_vec.len() != 2 {
            return Err(DesugarError::InvalidSyntax(
                "define-syntax requires (define-syntax name transformer)".to_string(),
            ));
        }

        let Some((name, binder_scopes)) = self.identifier_of(args_vec[0], cx) else {
            return Err(DesugarError::InvalidSyntax(
                "define-syntax requires (define-syntax name transformer)".to_string(),
            ));
        };

        // Compile macro immediately and install in environment
        let env = &self.env;

        let compiled = self.compile_syntax_rules_tagged(
            args_vec[1],
            cx,
            name.clone(),
            env,
            &self.current_scopes,
        )?;

        // Install in environment
        let tv = Self::alloc_compiled_macro(compiled, cx);
        self.define_syntax_binding(env, name, binder_scopes, tv, cx);

        Ok(CoreExpr::new(CoreExprKind::Literal(Lit::UNSPECIFIED)))
    }

    /// Both written body forms and expanded `define-syntax` forms bind the
    /// keyword at its own scopes (#269). A caller-supplied name with no
    /// scopes stands in the body's context, just like a source reference.
    /// Top-level keywords keep their existing name visibility; #427 changes
    /// introduced variables only.
    ///
    /// **Except a binder relinking renamed** (#837), which is bound at its
    /// scopes at top level too. A template that defines a keyword spelled
    /// as its library's private one has its binder renamed with its
    /// references, and the references are answered by the form's table
    /// where no binding's scopes select them (`resolve_reference`): bound
    /// by name, the keyword the expansion itself introduced would be passed
    /// over for the library's. Bound at the binder's scopes it is selected,
    /// in the expansion that defined it and in every later expansion of a
    /// macro generated there, whose identifiers carry those scopes; and two
    /// runs of one definer keep two keywords, each under its own scopes.
    /// Nothing else is bound by name for a spelling relinking gave: an
    /// introduced `define` is declared at its scopes (#427), and the local
    /// syntax forms bind in a frame at scopes. The VM's compiler departs
    /// from that in one shape: it binds a definition a template places in
    /// an expression position inside a procedure body by its bare spelling,
    /// as a global, a relinked spelling like any other (#885).
    ///
    /// Written through `cx`, whose heap a namespace's step borrows (#834).
    fn define_syntax_binding<'gc>(
        &self,
        env: &Environment,
        name: Rc<str>,
        binder_scopes: ScopeSet,
        value: Value<'gc>,
        cx: &mut Cx<'gc>,
    ) {
        let (env, current_scopes) = match &self.splicing {
            Some(context) => (context.env.as_ref(), &context.scopes),
            None => (env, &self.current_scopes),
        };
        // Asked before a splice's scopes are stripped: the table answers
        // the identifier as the expansion left it.
        let relinked_binder = self.written_spelling(&name, &binder_scopes).is_some();
        let as_written = binder_scopes;
        let binder_scopes = self.spliced_definition_scopes(as_written.clone());
        if current_scopes.is_empty() && !relinked_binder {
            debug_assert!(
                self.written_spelling(&name, &as_written).is_none(),
                "a relinked binder `{name}` bound by name"
            );
            self.declarations
                .borrow_mut()
                .forget(env, &name, &ScopeSet::new());
            cx.define(NamespaceView::of(env), name, value);
        } else {
            let scopes = if binder_scopes.is_empty() {
                current_scopes.clone()
            } else {
                binder_scopes
            };
            self.declarations.borrow_mut().forget(env, &name, &scopes);
            cx.define_with_scopes(NamespaceView::of(env), name, scopes, value);
        }
    }

    fn spliced_definition_scopes(&self, mut scopes: ScopeSet) -> ScopeSet {
        if let Some(context) = &self.splicing {
            for scope in &context.keyword_scopes {
                scopes = scopes.without_scope(*scope);
            }
        }
        scopes
    }

    /// Desugar import: (import import-set ...) → Import { import_sets }
    fn desugar_import_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        if !self.top_level.get() {
            return Err(DesugarError::InvalidSyntax(
                "import is only allowed at top level".into(),
            ));
        }
        let import_sets = utils::list_to_vec_tagged(self.quoted_datum(args, cx), cx)?;

        if import_sets.is_empty() {
            return Err(DesugarError::InvalidSyntax(
                "import requires at least one import set".to_string(),
            ));
        }

        if let Some(import) = self.import_handler {
            // Each set is parsed and imported in turn, so a malformed set
            // leaves the ones before it imported.
            for &set in &import_sets {
                let set =
                    crate::LibraryDefinition::parse_import_set_tagged(set, cx).map_err(|e| {
                        DesugarError::InvalidSyntax(format!("Invalid import set: {e}"))
                            .with_diagnostic(e.diagnostic())
                    })?;
                import(&set, &self.env, cx)?;
            }
            // A later macro reference may now reach a different imported
            // location. Keep the links already emitted, but refresh lookups.
            self.early.imports.borrow_mut().clear();
            return Ok(CoreExpr::new(CoreExprKind::Literal(Lit::UNSPECIFIED)));
        }
        Ok(CoreExpr::new(CoreExprKind::Import {
            import_sets: import_sets
                .into_iter()
                .map(|set| cx.literals.add(set))
                .collect(),
        }))
    }

    /// `expand` never had executable semantics: the VM discarded it and the
    /// CPS transform panicked. Refuse it consistently until a debugging API
    /// is designed, without expanding (or importing from) its operand.
    fn desugar_expand_tagged<'gc>(
        &self,
        _args: Value<'gc>,
        _cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        Err(DesugarError::InvalidSyntax(
            "expand is not supported in executable code".into(),
        ))
    }

    /// `(%identifier-position identifier (field ...))`: the place in the
    /// list of the field that the identifier names, or `#f`; and for a list
    /// of identifiers in front, the list of their places.
    ///
    /// `define-record-type` finds its fields by it
    /// (`lib/scheme/base/records.scm`). Two fields can be different
    /// identifiers of one name, one the program's and one that a macro's
    /// template adds, and quoted they are one symbol (#887). So of the fields
    /// with the identifier's name as data it is the one with its scopes too,
    /// or else the one most like it. One with its spelling comes first, which
    /// every mention that the written macros of one library make of a name of
    /// the library gets; then one that no other identifier in front is; then
    /// one that is not from outside the macro that wrote the identifier, as
    /// one with no scope that the identifier lacks is; and then the first.
    fn desugar_identifier_position_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let args_vec = utils::list_to_vec_tagged(args, cx)?;
        let [wanted, fields] = args_vec[..] else {
            return Err(DesugarError::WrongArgCount {
                form: CoreForm::IdentifierPosition.to_string(),
                expected: "2".to_string(),
                got: args_vec.len(),
            });
        };
        let several = wanted.is_pair() || wanted.is_null();
        let wanted = if several {
            utils::list_to_vec_tagged(wanted, cx)?
        } else {
            vec![wanted]
        };
        let fields = utils::list_to_vec_tagged(fields, cx)?
            .into_iter()
            .map(|field| self.field_identity(field, cx))
            .collect::<Result<Vec<_>>>()?;
        let wanted = wanted
            .into_iter()
            .map(|identifier| self.field_identity(identifier, cx))
            .collect::<Result<Vec<_>>>()?;
        let itself = |wanted: &FieldIdentity<'gc>| {
            let mut fields = fields.iter();
            fields.position(|field| field.name == wanted.name && field.scopes == wanted.scopes)
        };
        let found: Vec<Option<usize>> = wanted.iter().map(itself).collect();
        let most_like = |wanted: &FieldIdentity<'gc>| {
            let named = fields.iter().enumerate();
            let named = named.filter(|(_, field)| field.name == wanted.name);
            // From the end, since the last of the greatest is what it answers.
            let best = named.rev().max_by_key(|(place, field)| {
                let taken = found.contains(&Some(*place));
                let from_outside = field.scopes.is_subset_of(&wanted.scopes);
                (field.spelling == wanted.spelling, !taken, !from_outside)
            });
            best.map(|(place, _)| place)
        };
        let places: Vec<Value<'gc>> = wanted
            .iter()
            .zip(&found)
            .map(|(identifier, itself)| itself.or_else(|| most_like(identifier)))
            .map(|place| place.map_or(Value::FALSE, |place| Value::fixnum(place as i64)))
            .collect();
        let places = if several {
            cx.list_from_iter(places)
        } else {
            places[0]
        };
        let places = cx.literals.add(places);
        Ok(CoreExpr::new(CoreExprKind::Literal(places)))
    }

    /// What `%identifier-position` compares of `field`.
    fn field_identity<'gc>(
        &self,
        field: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<FieldIdentity<'gc>> {
        let Some((spelling, scopes)) = utils::symbol_or_identifier(field, cx) else {
            let datum = self.quoted_datum(field, cx);
            return Err(DesugarError::InvalidSyntax(format!(
                "Field name must be a symbol, got {}",
                cx.format(datum)
            )));
        };
        let name = self.identifier_datum(field, cx).unwrap_or(field);
        Ok(FieldIdentity {
            name,
            scopes,
            spelling,
        })
    }

    /// Desugar let-syntax
    fn desugar_let_syntax_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        self.desugar_let_syntax_impl_tagged(args, cx, false, false)
    }

    /// Desugar letrec-syntax
    fn desugar_letrec_syntax_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        self.desugar_let_syntax_impl_tagged(args, cx, true, false)
    }

    /// Bind local keywords, shared by ordinary and splicing syntax forms.
    fn prepare_local_syntax<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
        is_letrec: bool,
        splicing: bool,
    ) -> Result<(Self, Vec<Value<'gc>>)> {
        let env = &self.env;

        let let_syntax_scope = ScopeId::fresh();
        let definition_scopes = self.current_scopes.with_scope(let_syntax_scope);

        let args_vec = utils::list_to_vec_tagged(args, cx)?;

        let form_name = match (splicing, is_letrec) {
            (true, true) => "splicing-letrec-syntax",
            (true, false) => "splicing-let-syntax",
            (false, true) => "letrec-syntax",
            (false, false) => "let-syntax",
        };

        if args_vec.is_empty() || (!splicing && args_vec.len() < 2) {
            let required = if splicing {
                "a binding list"
            } else {
                "bindings and at least one body expression"
            };
            return Err(DesugarError::InvalidSyntax(format!(
                "{form_name} requires {required}"
            )));
        }

        // Parse bindings: ((name transformer) ...)
        let bindings_list = utils::list_to_vec_tagged(args_vec[0], cx)?;

        // Determine compilation environment, and the scopes the transformers
        // are written in.
        //
        // R7RS §4.3.1: only `letrec-syntax` makes the keywords it binds visible
        // inside its own transformers. Under `let-syntax` a transformer is
        // written *outside* them, so its template's free identifiers must
        // resolve where the form appears — at `self.current_scopes`, without
        // the fresh scope — and a sibling keyword is simply not in scope there.
        // Giving both forms the body's scopes is what made `let-syntax`
        // resolve a sibling, which is half of family 23.
        // Both forms compile their transformers in the environment the form
        // appears in. `letrec-syntax` used to get a fresh child here, but the
        // keywords are installed into `body_env` below and never into this one,
        // so the child was empty and looked up identically to its parent — the
        // sibling visibility that distinguishes `letrec-syntax` comes from
        // set-of-scopes resolution against `body_env`, which is why
        // `rec-scope` in `let_syntax_body_definitions_and_transformer_scope`
        // passes. Its one observable effect was that `definition_env` could
        // never equal the use-site environment, so `link_definition_env_refs`
        // ran its whole per-symbol loop for every `letrec-syntax` macro.
        let compile_env = env.clone();
        let transformer_scopes = if is_letrec {
            definition_scopes.clone()
        } else {
            // A distinct fresh scope, not the *absence* of one. What a
            // `let-syntax` transformer must not carry is `let_syntax_scope`,
            // which is what would let its template resolve a sibling keyword;
            // it still needs a scope set of its own, because the template
            // compiler treats an empty one as "no scopes available" and falls
            // back to marks-and-ribs hygiene (`compile_template`'s symbol
            // case), where identifiers introduced by different expansions of
            // one rule collapse into a single identity —
            // `test_generated_template_capture_keeps_expansions_distinct`.
            // Extra scopes on a reference are harmless to resolution: a
            // binding matches when its scopes are a *subset* of the
            // reference's, so this only withholds the one binding it should.
            self.current_scopes.with_scope(ScopeId::fresh())
        };

        // Compile each macro binding — pass transformer TaggedValue directly
        let mut macro_bindings = Vec::new();
        for binding_tv in bindings_list {
            let binding_vec = utils::list_to_vec_tagged(binding_tv, cx)?;
            if binding_vec.len() != 2 {
                return Err(DesugarError::InvalidSyntax(
                    "Each let-syntax binding must be (name transformer)".to_string(),
                ));
            }

            // The binder's own scopes as written, kept beside its name: when
            // this whole `let-syntax` came out of a template, they are the
            // identity that references introduced by that same expansion carry.
            let Some((name, binder_scopes)) = self.identifier_of(binding_vec[0], cx) else {
                return Err(DesugarError::InvalidSyntax(
                    "Macro name must be a symbol".to_string(),
                ));
            };

            // `letrec-syntax` puts its scope on its transformers as well as
            // its body (Racket's `letrec-syntaxes+values` does the same), so
            // a scoped identifier inside a transformer — a sibling keyword a
            // template generated — can reach that keyword's binding. Under
            // `let-syntax` the transformers are outside the form's scope and
            // are left as written.
            let transformer = if is_letrec {
                patina_macros::add_scope_to_scoped_identifiers(binding_vec[1], let_syntax_scope, cx)
            } else {
                binding_vec[1]
            };
            let compiled_macro = self.compile_syntax_rules_tagged(
                transformer,
                cx,
                name.clone(),
                &compile_env,
                &transformer_scopes,
            )?;

            macro_bindings.push((name, binder_scopes, compiled_macro));
        }

        // Create environment with macro bindings.
        //
        // Bound *with* the body's scopes, not unscoped: a local variable is a
        // scoped binding now, so a keyword left unscoped could never outrank an
        // enclosing variable of the same spelling — set-of-scopes resolution
        // prefers the largest scope set the reference contains, and an unscoped
        // binding is only reached when nothing scoped matches at all. Binding
        // the keyword at `definition_scopes` is what makes the inner
        // `let-syntax` win over an outer `(let ((f …)) …)`, which is R7RS
        // §4.3.1 and what `let_syntax_body_definitions_and_transformer_scope`
        // pins.
        // A splice leaves definitions (including macros) in this environment.
        // Keep its private keywords here too, under the fresh scope only:
        // an escaping transformer retains access to its helpers, whereas a
        // surrounding source reference cannot see them. A child environment
        // would strand those scoped helpers once the splice has ended.
        #[expect(
            clippy::disallowed_methods,
            reason = "[cx] binds a non-splicing `let-syntax` body's keywords to their macros for \
                      the body's expansion, held across no re-entry: that body is not an import \
                      context (its `top_level` is set false below), and expansion reaches no other \
                      safe point. A splicing body reuses `env` and builds nothing here. Afterwards \
                      a macro lives only through a live macro's definition environment, which the \
                      collector traces"
        )]
        let body_env = if splicing {
            env.clone()
        } else {
            Rc::new(Environment::child_frame(env.clone()))
        };
        for (name, binder_scopes, compiled) in macro_bindings {
            let tv = Self::alloc_compiled_macro(compiled, cx);
            // Bound at the binder's scopes *as written* plus this form's —
            // Racket's rule for a binder — where a binder written in source
            // carries none of its own and stands in the scopes accumulated
            // so far, exactly as a reference written in source does. A
            // reference reaches the binding when the binding's scopes are a
            // subset of its own, which is: a symbol in the body (resolved
            // with `definition_scopes`); an empty-scoped identifier in the
            // body, which is a user's symbol that passed through a pattern
            // variable and resolves the same way; and a scoped identifier in
            // the body, which `add_scope_to_scoped_identifiers` gave
            // `let_syntax_scope` above. That last case is chibi's `(m k)`:
            // `m`'s template binds `n` and references it as `(n z)`, binder
            // and reference `bound-identifier=?`.
            //
            // What does *not* reach it: a reference a transformer introduces,
            // which carries the transformer's scopes and — under `let-syntax`
            // — never this form's, so a sibling keyword stays invisible
            // (R7RS §4.3.1) and an outer keyword of the same spelling is
            // found instead; and a reference another macro's template
            // introduces into the body, which carries only that expansion's
            // scopes. Binding the keyword unscoped as well, as #124 did,
            // made it reachable from every reference of that spelling, and a
            // `let-syntax ((quote …))` around a *call* captured the `(quote
            // d)` in the callee's template until the stack went — the
            // `let-syntax` half of Larceny family 33.
            let as_written = if binder_scopes.is_empty() {
                &self.current_scopes
            } else {
                &binder_scopes
            };
            // Through `cx`: `body_env` is the enclosing namespace when a
            // splice is at top level, whose step borrows the heap (#834).
            cx.define_with_scopes(
                NamespaceView::of(&body_env),
                name.to_string(),
                as_written.with_scope(let_syntax_scope),
                tv,
            );
        }

        let mut body_desugarer = self.with_new_env(body_env, definition_scopes.clone());
        body_desugarer.definition_context.set(true);
        body_desugarer
            .top_level
            .set(splicing && self.top_level.get());
        body_desugarer.splicing = if splicing {
            let mut context =
                self.splicing
                    .as_deref()
                    .cloned()
                    .unwrap_or_else(|| SplicingContext {
                        env: self.env.clone(),
                        scopes: self.current_scopes.clone(),
                        keyword_scopes: Vec::new(),
                    });
            context.keyword_scopes.push(let_syntax_scope);
            Some(Rc::new(context))
        } else {
            None
        };

        // The body as written gets this form's scope on every identifier that
        // carries scopes of its own — what Racket does on entering a binding
        // form, and what lets the binding above tell a reference *in* the
        // body from one a transformer will introduce later. A body with no
        // such identifiers, the usual one, comes back unchanged.
        let body_tvs: Vec<Value<'gc>> = args_vec[1..]
            .iter()
            .map(|&form| patina_macros::add_scope_to_scoped_identifiers(form, let_syntax_scope, cx))
            .collect();

        Ok((body_desugarer, body_tvs))
    }

    fn desugar_let_syntax_impl_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
        is_letrec: bool,
        splicing: bool,
    ) -> Result<CoreExpr> {
        let splicing = splicing && self.definition_context.get();
        let (body_desugarer, body_tvs) =
            self.prepare_local_syntax(args, cx, is_letrec, splicing)?;
        if splicing {
            let body = body_tvs
                .into_iter()
                .map(|form| body_desugarer.desugar_form(form, cx))
                .collect::<Result<Vec<_>>>()?;
            return Ok(CoreExpr::new(CoreExprKind::Begin(body)));
        }

        // The body is a ⟨body⟩, and means what `(let () body ...)` means there:
        // its definitions bind over all of it, and have a scope of their own,
        // which the form's transformers, being outside the body, do not carry
        // (#1421). At the keywords' scope alone a definition would capture a
        // `letrec-syntax` template's mention of its name. The environment is
        // the keywords', which nothing else shares.
        let body_scope = ScopeId::fresh();
        let (body_desugarer, body_tvs) = body_desugarer
            .with_new_env(
                Rc::clone(&body_desugarer.env),
                body_desugarer.current_scopes.with_scope(body_scope),
            )
            .enter_body_definitions(&body_tvs, body_scope, cx);
        let desugared_body =
            body_desugarer.desugar_body_tagged(&body_tvs, cx, &body_desugarer.current_scopes)?;

        // R7RS §4.3.1: the body of `let-syntax` is a ⟨body⟩, so a definition in
        // it is local to it and does not reach the enclosing body.
        //
        // Asked of the *desugared* body, not the forms as written. A definition
        // here is very often one a macro produced — that is much of the point of
        // binding a keyword around a body — and `(def x 56)` is a macro call
        // until it is expanded, so reading the source forms saw no definition
        // and let the `x` it binds escape and overwrite the enclosing one. That
        // is the first half of Larceny's family 23.
        //
        // Still asked, rather than wrapping unconditionally: the wrapper costs a
        // closure and puts the body out of tail position, and a body with no
        // definitions needs neither.
        let has_internal_defines = body_binds_definitions(&desugared_body);

        if has_internal_defines {
            Ok(CoreExpr::new(CoreExprKind::App {
                func: CoreExpr::rc(CoreExprKind::Lambda {
                    params: patina_ir::Formals::Fixed(vec![]),
                    body: desugared_body,
                    // The set this body was desugared with. Nothing reads it
                    // while the wrapper takes no parameters, but it is the
                    // answer that stays right if one is ever added.
                    binding_scopes: Rc::new(body_desugarer.current_scopes.clone()),
                }),
                args: vec![],
            }))
        } else if desugared_body.len() == 1 {
            Ok(desugared_body.into_iter().next().unwrap())
        } else {
            Ok(CoreExpr::new(CoreExprKind::Begin(desugared_body)))
        }
    }

    /// Desugar cond-expand: (cond-expand clause ...)
    fn desugar_cond_expand_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let forms = self.cond_expand_clause(args, cx)?;
        self.desugar_cond_expand_body_tagged(&forms, cx)
    }

    /// The forms of the clause that `(cond-expand clause ...)` takes. The body
    /// scan asks it too, so that both read the same clause.
    fn cond_expand_clause<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<Vec<Value<'gc>>> {
        use crate::cond_expand::evaluate_feature_requirement_tagged;

        let clauses = utils::list_to_vec_tagged(args, cx)?;

        if clauses.is_empty() {
            return Err(DesugarError::InvalidSyntax(
                "cond-expand requires at least one clause".to_string(),
            ));
        }

        // From the interpreter's instance — so a backend that named itself is
        // visible here, and to `(features)`, and to the library parser,
        // without any of them being threaded through the others.
        let instance = cx.instance();
        let features = instance.features_and_close().clone();

        let can_load_library =
            |lib_name: &[String]| crate::cond_expand::library_available(instance, lib_name);

        for (i, &clause_tv) in clauses.iter().enumerate() {
            let mut clause_list = utils::list_to_vec_tagged(clause_tv, cx)?;

            if clause_list.is_empty() {
                return Err(DesugarError::InvalidSyntax(
                    "cond-expand clause cannot be empty".to_string(),
                ));
            }

            // Names, not references: `else`, the features, the operators
            // and a library's name.
            let requirement_tv = self.quoted_datum(clause_list[0], cx);
            let forms = clause_list.split_off(1);

            // Check for 'else' clause
            let is_else = self
                .identifier_of(requirement_tv, cx)
                .is_some_and(|(name, _)| &*name == "else");

            if is_else {
                if i != clauses.len() - 1 {
                    return Err(DesugarError::InvalidSyntax(
                        "cond-expand: else clause must be last".to_string(),
                    ));
                }
                return Ok(forms);
            }

            // Evaluate the feature requirement
            let matches = evaluate_feature_requirement_tagged(
                requirement_tv,
                cx,
                &features,
                &can_load_library,
            )
            .map_err(|e| {
                DesugarError::InvalidSyntax(format!(
                    "cond-expand: invalid feature requirement: {}",
                    e
                ))
            })?;

            if matches {
                return Ok(forms);
            }
        }

        Err(DesugarError::InvalidSyntax(
            "cond-expand: no matching clause".to_string(),
        ))
    }

    /// Desugar the body of a cond-expand clause
    fn desugar_cond_expand_body_tagged<'gc>(
        &self,
        body: &[Value<'gc>],
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        if body.is_empty() {
            return Ok(CoreExpr::new(CoreExprKind::Literal(Lit::UNSPECIFIED)));
        }

        let desugared: Vec<CoreExpr> = body
            .iter()
            .map(|tv| self.desugar_form(*tv, cx))
            .collect::<Result<_>>()?;

        if desugared.len() == 1 {
            Ok(desugared.into_iter().next().unwrap())
        } else {
            Ok(CoreExpr::new(CoreExprKind::Begin(desugared)))
        }
    }

    // =========================================================================
    // syntax-error
    // =========================================================================

    /// (syntax-error message args ...) — signal a compile-time error
    ///
    /// R7RS Section 4.3.1: "It is an error" at macro expansion time.
    /// The first argument must be a string literal (the message); any remaining
    /// arguments are irritants displayed alongside it.
    fn desugar_syntax_error_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let parts = utils::list_to_vec_tagged(self.quoted_datum(args, cx), cx)?;

        if parts.is_empty() {
            return Err(DesugarError::InvalidSyntax(
                "syntax-error requires at least a message argument".to_string(),
            ));
        }

        // Extract message string
        let message = {
            cx.get_string_contents(parts[0])
                .unwrap_or_else(|| cx.format(parts[0]))
        };

        // Format irritants
        if parts.len() > 1 {
            let irritants: Vec<String> = { parts[1..].iter().map(|tv| cx.format(*tv)).collect() };
            Err(DesugarError::InvalidSyntax(format!(
                "syntax-error: {} {}",
                message,
                irritants.join(" ")
            )))
        } else {
            Err(DesugarError::InvalidSyntax(format!(
                "syntax-error: {}",
                message
            )))
        }
    }

    // =========================================================================
    // include / include-ci
    // =========================================================================

    /// (include filename ...) or (include-ci filename ...)
    ///
    /// R7RS Section 4.1.7: Reads the contents of each file as if by repeated
    /// applications of `read`, and effectively replaces the include expression
    /// with a begin expression containing the read expressions.
    /// include-ci reads as if each file began with `#!fold-case`.
    fn desugar_include_tagged<'gc>(
        &self,
        args: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
        case_insensitive: bool,
    ) -> Result<CoreExpr> {
        let filenames = utils::list_to_vec_tagged(args, cx)?;

        if filenames.is_empty() {
            return Err(DesugarError::InvalidSyntax(
                "include requires at least one filename".to_string(),
            ));
        }

        let mut all_exprs: Vec<CoreExpr> = Vec::new();

        for &filename_tv in &filenames {
            let (path, forms) = self.included_file(filename_tv, cx, case_insensitive)?;
            let desugared: Result<Vec<CoreExpr>> = self.beside(&path, || {
                forms
                    .iter()
                    .map(|&form| self.desugar_form(form, cx))
                    .collect()
            });
            all_exprs.extend(desugared?);
        }

        if all_exprs.is_empty() {
            Ok(CoreExpr::new(CoreExprKind::Literal(Lit::UNSPECIFIED)))
        } else if all_exprs.len() == 1 {
            Ok(all_exprs.into_iter().next().unwrap())
        } else {
            Ok(CoreExpr::new(CoreExprKind::Begin(all_exprs)))
        }
    }

    /// Hand each form of the files that an `include` in a body names to `scan`.
    /// A file that cannot be read has none: the desugar that follows says why.
    /// Nor has one that the scan is inside already, which that desugar refuses.
    fn scan_included<'cx, 'gc>(
        &self,
        args: Value<'gc>,
        case_insensitive: bool,
        cx: &mut FormCx<'cx, 'gc>,
        mut scan: impl FnMut(Value<'gc>, &mut FormCx<'cx, 'gc>),
    ) {
        for filename in utils::list_to_vec_tagged(args, cx).unwrap_or_default() {
            let Ok((path, forms)) = self.included_file(filename, cx, case_insensitive) else {
                return;
            };
            if cx.scanned_files.iter().any(|open| Rc::ptr_eq(open, &forms)) {
                return;
            }
            cx.scanned_files.push(Rc::clone(&forms));
            self.beside(&path, || {
                for &form in forms.iter() {
                    scan(form, cx);
                }
            });
            cx.scanned_files.pop();
        }
    }

    /// The path of the file that `filename` names in an `include`, and its
    /// forms, which are read once for the top-level form being desugared.
    fn included_file<'gc>(
        &self,
        filename: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
        case_insensitive: bool,
    ) -> Result<(PathBuf, Rc<[Value<'gc>]>)> {
        // Extract the filename string
        let filename = {
            cx.get_string_contents(filename).ok_or_else(|| {
                DesugarError::InvalidSyntax(format!(
                    "include: expected string filename, got {}",
                    cx.type_name(filename)
                ))
            })?
        };

        // Resolve the path: beside the including file if it is there,
        // otherwise relative to the cwd. The second is chibi's convention
        // and what a program run from its own directory relies on; the
        // first is what every implementation that runs Larceny's suite
        // does for a file that includes a sibling, and it wins only when
        // the file actually exists there, so nothing that resolved before
        // resolves differently now.
        //
        // We look at the source map to find the current file being compiled.
        let path = match self.resolve_include_base_dir() {
            Some(ref base) if self.fs.file_exists(&base.join(&filename)) => base.join(&filename),
            _ => PathBuf::from(&filename),
        };
        let file = self.fs.canonicalize(&path).unwrap_or_else(|_| path.clone());
        let key = (file, case_insensitive);
        if let Some(forms) = cx.included.get(&key) {
            return Ok((path, Rc::clone(forms)));
        }

        // Read the file
        let content = self.fs.read_to_string(&path).map_err(|e| {
            DesugarError::InvalidSyntax(format!("include: cannot read '{}': {}", path.display(), e))
                .with_diagnostic(
                    patina_runtime::Diagnostic::new(
                        patina_runtime::DiagnosticKind::Io,
                        e.to_string(),
                    )
                    .at_path(path.display().to_string()),
                )
        })?;

        // Parse the file contents
        let parse_error = |e: crate::ParseError| {
            DesugarError::InvalidSyntax(format!(
                "include: parse error in '{}': {}",
                path.display(),
                e.format_in_source(&path.display().to_string(), &content)
            ))
            .with_diagnostic(
                patina_runtime::Diagnostic::new(
                    patina_runtime::DiagnosticKind::Parse,
                    e.to_string(),
                )
                .at_path(path.display().to_string()),
            )
        };
        let forms: Rc<[Value<'gc>]> =
            crate::Parser::new_program(&content, &path.display().to_string(), case_insensitive)
                .map_err(parse_error)?
                .parse_all(cx)
                .map_err(parse_error)?
                .into();
        cx.included.insert(key, Rc::clone(&forms));
        Ok((path, forms))
    }

    /// Do `work` on the forms of the included file at `path`, with that
    /// file's directory on the stack, so that its own relative includes
    /// resolve beside it. Popped on the error path too: a desugarer
    /// outlives one failed `include` (the REPL's does), and a stale
    /// entry would misdirect the next one.
    ///
    /// A path resolved from the cwd is bare ("x.scm") and its parent
    /// is "", which must not become the innermost directory — that
    /// would hide the program's own directory from the nested
    /// includes; leave the stack alone and they see what this one saw.
    fn beside<T>(&self, path: &Path, work: impl FnOnce() -> T) -> T {
        let directory = path.parent().filter(|d| !d.as_os_str().is_empty());
        if let Some(directory) = directory {
            self.include_dirs.borrow_mut().push(directory.to_path_buf());
        }
        let done = work();
        if directory.is_some() {
            self.include_dirs.borrow_mut().pop();
        }
        done
    }

    /// The directory a relative `include` path is tried against first: the
    /// innermost entry of `include_dirs` — the directory of the file
    /// currently being desugared — or, for a program that has no file, the
    /// directory of the source the parser was given, when that is a real
    /// path. `None` means only the cwd is available.
    ///
    /// This used to walk every location in the source map and take the first
    /// with a file path. The map is a `HashMap`, so which file won was not
    /// deterministic, and a library's forms (parsed without a source map)
    /// could only ever be resolved against whatever *program* was in it.
    fn resolve_include_base_dir(&self) -> Option<std::path::PathBuf> {
        if let Some(dir) = self.include_dirs.borrow().last() {
            return Some(dir.clone());
        }
        self.source_map.as_ref().and_then(|sm| {
            let sm = sm.borrow();
            let source = sm.primary_source()?;
            if source.starts_with('<') || source.is_empty() {
                return None;
            }
            std::path::Path::new(source)
                .parent()
                .map(|p| p.to_path_buf())
        })
    }

    // =========================================================================
    // Shared helpers
    // =========================================================================

    /// Compile a syntax-rules transformer with scope-based
    /// hygiene: its body, the literals its rules name by index, which
    /// its macro object holds (`Heap::alloc_macro`, #718), and the relinked
    /// identifiers among them with their records, which it carries
    /// (`relinks_carried_by`, #837).
    ///
    /// The transformer's head is recognized through its binding (#1295), as
    /// the head of every form is, so `self` is the desugarer that stands where
    /// the transformer does.
    fn compile_syntax_rules_tagged<'gc>(
        &self,
        transformer_tv: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
        name: Rc<str>,
        env: &Rc<Environment>,
        scopes: &ScopeSet,
    ) -> Result<CompiledTransformer<'gc>> {
        use patina_macros::Compiler;

        let list = utils::list_to_vec_tagged(transformer_tv, cx)?;

        let head = list.first().and_then(|&head| self.identifier_of(head, cx));
        let Some((head, head_scopes)) = head else {
            return Err(DesugarError::InvalidSyntax(
                "expected a `syntax-rules` transformer".to_string(),
            ));
        };
        let found = self.resolve_syntax(&head, &head_scopes, cx)?;
        if !matches!(found, Some(SyntaxRef::CoreSyntax(CoreForm::SyntaxRules))) {
            // A relinked head is named as its template wrote it.
            let written = self.written_spelling(&head, &head_scopes);
            return Err(DesugarError::InvalidSyntax(format!(
                "expected a `syntax-rules` transformer, but `{}` is not bound to that keyword here",
                written.as_deref().unwrap_or(&head)
            )));
        }

        if list.len() < 2 {
            return Err(DesugarError::InvalidSyntax(
                "syntax-rules requires literals and rules".to_string(),
            ));
        }

        // Check for custom ellipsis: (syntax-rules my-ellipsis (lits...) rules...)
        let (custom_ellipsis, literals_index) = {
            let second = list[1];
            if second == Value::NULL || second.is_pair() {
                // It's a list (literals list) — no custom ellipsis
                (None, 1)
            } else if let Some((name, _)) = self.identifier_of(second, cx) {
                (Some(name), 2)
            } else {
                return Err(DesugarError::InvalidSyntax(
                    "syntax-rules: expected literals list or ellipsis identifier".to_string(),
                ));
            }
        };

        if custom_ellipsis.is_some() && list.len() < 3 {
            return Err(DesugarError::InvalidSyntax(
                "syntax-rules with custom ellipsis requires literals and rules".to_string(),
            ));
        }

        let literals = self.parse_literals_list_tagged(list[literals_index], cx)?;

        // Parse rules as (pattern, template) pairs, converting to Value at the boundary
        let rules_start = literals_index + 1;
        let rules = self.parse_macro_rules_tagged(&list[rules_start..], &name, cx)?;

        let macro_name = name.clone();
        let expansion_env = self.expansion_env(env, cx);
        let mut compiler =
            Compiler::with_env_and_scopes(literals, custom_ellipsis, expansion_env, scopes.clone());
        let compiled = compiler.compile_macro(cx, name, rules);
        let (mut compiled, literals) = compiled.map_err(|e| match e {
            // A pattern or template nested past the limit code is held to
            // (#617).
            patina_macros::MacroError::NestedTooDeeply => {
                DesugarError::nested_too_deeply(transformer_tv, cx)
            }
            e => DesugarError::InvalidSyntax(format!("Failed to compile macro {macro_name}: {e}")),
        })?;
        // Compilation consults declarations (notably a bound `...`), but an
        // escaping transformer must retain the live environment, not its view.
        compiled.definition_env = Some(env.clone());
        compiled.foreign_expansions = self.foreign_expansions_carried_by(&compiled);
        let relinks = self.relinks_carried_by(&literals, cx);
        Ok((compiled, literals, relinks))
    }

    /// The foreign expansions (`EarlyBinding::foreign`) whose scopes the
    /// identifiers `compiled` inherited carry, for its `foreign_expansions`.
    ///
    /// Asked while the form that expanded the generator is still being
    /// desugared, which is the last moment the record is there: it is emptied
    /// at the end of the form (#446).
    fn foreign_expansions_carried_by(
        &self,
        compiled: &patina_core::CompiledMacro,
    ) -> Vec<(ScopeId, Rc<Environment>)> {
        let foreign = self.early.foreign.borrow();
        if foreign.is_empty() {
            return Vec::new();
        }
        let mut carried: Vec<(ScopeId, Rc<Environment>)> = Vec::new();
        for scopes in compiled.inherited_identifiers.values().flatten() {
            for scope in scopes.iter() {
                if let Some(env) = foreign.get(scope)
                    && !carried.iter().any(|(seen, _)| seen == scope)
                {
                    carried.push((*scope, Rc::clone(env)));
                }
            }
        }
        carried
    }

    /// Parse the literals list: (lit1 lit2 ...)
    fn parse_literals_list_tagged<'gc>(
        &self,
        literals_tv: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<Vec<IdentifierKey>> {
        let items = utils::list_to_vec_tagged(literals_tv, cx)?;
        let mut literals = Vec::new();
        for item in items {
            // The scopes are kept, not discarded: literal membership is decided
            // by identifier identity, so an introduced literal must not match a
            // substituted pattern identifier of the same name.
            if let Some(key) = IdentifierKey::from_cx(item, cx) {
                literals.push(key);
            } else {
                return Err(DesugarError::InvalidSyntax(
                    "syntax-rules literals must be symbols".to_string(),
                ));
            }
        }
        Ok(literals)
    }

    /// Parse macro rules
    ///
    /// Each rule is a list `(pattern template)`. Returns the
    /// pattern/template pairs. `name` is for error
    /// messages — a rule-shape error in a library with fifty macros is
    /// undiagnosable without it, and this message is the most frequent row
    /// in the compat harness's parse-error histogram.
    fn parse_macro_rules_tagged<'gc>(
        &self,
        rules_tvs: &[Value<'gc>],
        name: &str,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<Vec<(Value<'gc>, Value<'gc>)>> {
        if rules_tvs.is_empty() {
            return Err(DesugarError::InvalidSyntax(format!(
                "syntax-rules must have at least one rule, in macro {name}"
            )));
        }

        let mut rules = Vec::new();
        for &rule_tv in rules_tvs {
            let rule_list = utils::list_to_vec_tagged(rule_tv, cx)?;

            if rule_list.len() != 2 {
                return Err(DesugarError::InvalidSyntax(format!(
                    "Each syntax-rules rule must have exactly 2 elements \
                     (pattern template), in macro {name}"
                )));
            }

            rules.push((rule_list[0], rule_list[1]));
        }

        Ok(rules)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_core::TaggedValue;
    use patina_ir::Formals;

    /// A desugarer for one test, with the literal pool its trees' literals
    /// are entries of (#705).
    struct TestDesugarer {
        desugarer: Desugarer<'static>,
        literals: LiteralPool,
    }

    impl TestDesugarer {
        fn desugar_tagged<'gc>(&self, tagged: Value<'gc>, cx: &mut Cx<'gc>) -> Result<CoreExpr> {
            self.desugarer.desugar_tagged(tagged, cx, &self.literals)
        }

        /// The word a literal of a tree this desugared stands for.
        fn word(&self, lit: Lit) -> TaggedValue {
            self.literals.word(lit)
        }
    }

    /// Run `f` with a desugarer whose environment holds the syntactic
    /// keywords, in a context over that environment's heap.
    fn with_desugarer<R>(f: impl for<'gc> FnOnce(&TestDesugarer, &mut Cx<'gc>) -> R) -> R {
        let heap = patina_core::new_shared_heap();
        let env = Rc::new(Environment::with_heap(&heap));
        patina_runtime::stdlib::seed_core_syntax(&env, &heap);
        let desugarer = TestDesugarer {
            desugarer: Desugarer::with_env(env),
            literals: LiteralPool::new(&heap.borrow()),
        };
        patina_core::NoGcScope::with_cx(&heap, |cx| f(&desugarer, cx))
    }

    /// Build a proper list
    fn make_list<'gc>(items: &[Value<'gc>], cx: &mut Cx<'gc>) -> Value<'gc> {
        cx.list_from_iter(items.iter().copied())
    }

    /// Intern a symbol
    fn sym<'gc>(name: &str, cx: &mut Cx<'gc>) -> Value<'gc> {
        cx.intern_symbol(name)
    }

    // =========================================================================
    // %identifier-position
    // =========================================================================

    /// `%identifier-position` answers the place of the same identifier, name
    /// and scopes; where the list has none, that of one of the name with a
    /// scope the identifier lacks, before an earlier one without; and `#f`
    /// where the list has no such name. For a list of identifiers it answers
    /// a list of that. It refuses what is not an identifier (#887). Where
    /// relinking has renamed some of them, `macro_definition_env.rs` holds
    /// what a record's fields are found by.
    #[test]
    fn an_identifiers_position_is_its_own_before_its_names() {
        fn position<'gc>(
            d: &TestDesugarer,
            wanted: Value<'gc>,
            fields: &[Value<'gc>],
            cx: &mut Cx<'gc>,
        ) -> String {
            let fields = make_list(fields, cx);
            let form = make_list(&[sym("%identifier-position", cx), wanted, fields], cx);
            match &d.desugar_tagged(form, cx).unwrap().kind {
                CoreExprKind::Literal(places) => cx.format(d.literals.value(cx, *places)),
                other => panic!("not a literal: {other:?}"),
            }
        }
        with_desugarer(|d, cx| {
            let of = ScopeSet::singleton(ScopeId::fresh());
            let (x, y, z) = (sym("x", cx), sym("y", cx), sym("z", cx));
            let scoped = cx.alloc_identifier("x".into(), of.clone());
            let the_same = cx.alloc_identifier("x".into(), of);
            let stranger = cx.alloc_identifier("x".into(), ScopeSet::singleton(ScopeId::fresh()));
            for (identifier, fields, expected) in [
                (the_same, vec![y, x, scoped], "2"),
                (x, vec![scoped, x], "1"),
                (x, vec![y, x, x], "1"),
                (stranger, vec![y, scoped, x], "1"),
                (stranger, vec![y, x, scoped], "2"),
                (stranger, vec![y, x, x], "1"),
                (z, vec![x, y], "#f"),
                (z, vec![], "#f"),
                (Value::NULL, vec![x], "()"),
            ] {
                assert_eq!(position(d, identifier, &fields, cx), expected);
            }
            let several = make_list(&[the_same, z, x, stranger], cx);
            assert_eq!(position(d, several, &[y, x, scoped], cx), "(2 #f 1 2)");

            let fields = make_list(&[x], cx);
            let nested = make_list(&[x, fields], cx);
            for operands in [
                vec![],
                vec![x],
                vec![x, y],
                vec![x, fields, x],
                vec![Value::fixnum(0), fields],
                vec![nested, fields],
            ] {
                let mut form = vec![sym("%identifier-position", cx)];
                form.extend(operands);
                let form = make_list(&form, cx);
                assert!(d.desugar_tagged(form, cx).is_err());
            }
        });
    }

    // =========================================================================
    // The spelling relinking gives a mention
    // =========================================================================

    /// `relink_spelling` (#837) answers a spelling that is not the written
    /// one and starts with it, the same each time it is asked, another for
    /// another mention of the name and for another environment, and one
    /// `taken` does not have. The test reads the shape nowhere: it compares
    /// answers.
    #[test]
    fn a_relinked_spelling_is_a_function_of_its_mention_clear_of_what_is_taken() {
        with_desugarer(|d, _| {
            let env = Rc::clone(d.desugarer.env());
            let other_env = Environment::with_heap(&patina_core::new_shared_heap());
            let (bare, scoped) = (ScopeSet::new(), ScopeSet::singleton(ScopeId::fresh()));
            let free = |_: &str| false;

            let first = relink_spelling("secret", &env, &bare, free);
            assert!(first.starts_with("secret.") && &*first != "secret");
            assert_eq!(first, relink_spelling("secret", &env, &bare, free));
            let second_mention = relink_spelling("secret", &env, &scoped, free);
            assert_ne!(first, second_mention, "two mentions of one name");
            assert!(second_mention.starts_with("secret."));
            assert_ne!(
                first,
                relink_spelling("secret", &other_env, &bare, free),
                "two environments"
            );
            assert_ne!(first, relink_spelling("other", &env, &bare, free));

            // A taken candidate is passed over, as often as it takes.
            let second = relink_spelling("secret", &env, &bare, |candidate| candidate == &*first);
            assert_ne!(first, second);
            assert!(second.starts_with("secret."));
            let third = relink_spelling("secret", &env, &bare, |candidate| {
                candidate == &*first || candidate == &*second
            });
            assert!(third != first && third != second);
            assert!(third.starts_with("secret."));
        });
    }

    /// What relinking may not spell a mention (`spelling_is_taken`): a name
    /// the macro's templates write, a name an enclosing expansion put in
    /// them, and a spelling already given in the same expansion. Each alone
    /// takes a candidate, and nothing else does.
    #[test]
    fn a_spelling_is_taken_by_the_macros_own_names_and_by_the_expansions() {
        let compiled = patina_core::CompiledMacro {
            name: Rc::from("m"),
            rules: Vec::new(),
            max_pvars: 0,
            definition_scopes: ScopeSet::new(),
            template_symbols: HashSet::from([Rc::from("written")]),
            inherited_identifiers: HashMap::from([(Rc::from("inherited"), vec![ScopeSet::new()])]),
            definition_env: None,
            foreign_expansions: Vec::new(),
        };
        let given: [Rc<str>; 1] = [Rc::from("given")];
        assert!(spelling_is_taken(&compiled, &[], "written"));
        assert!(spelling_is_taken(&compiled, &[], "inherited"));
        assert!(!spelling_is_taken(&compiled, &[], "given"));
        assert!(spelling_is_taken(&compiled, &given, "given"));
        assert!(!spelling_is_taken(&compiled, &given, "free"));
    }

    // =========================================================================
    // The form's table of relinked identifiers
    // =========================================================================

    /// A body scan's table (#837, `EarlyBinding::for_scan`) answers the
    /// entries of the form it runs inside, and keeps its own to itself: the
    /// scan's expansions are thrown away, and what they relinked must not
    /// reach the form.
    #[test]
    fn a_scans_table_reads_the_forms_and_keeps_its_own() {
        with_desugarer(|d, cx| {
            let env = Rc::clone(d.desugarer.env());
            let link_of = |name: &str, value: i64| {
                cx.define(
                    NamespaceView::of(&env),
                    Rc::from(name),
                    Value::fixnum(value),
                );
                let record = cx
                    .relink_link(NamespaceView::of(&env), name, RelinkTarget::ByName)
                    .expect("a namespace's slot has a record");
                d.literals.add_link(record)
            };
            let (secret, other) = (link_of("secret", 1), link_of("other", 2));
            let (form_guard, scan_guard) = (ScopeId::fresh(), ScopeId::fresh());
            let at = |guard: ScopeId| ScopeSet::singleton(guard);

            let form = Rc::new(EarlyBinding::default());
            form.relink(
                form_guard,
                Rc::from("secret.1"),
                Relinked {
                    link: secret,
                    written: Rc::from("secret"),
                },
            );
            let scan = EarlyBinding::for_scan(&form);
            assert!(scan.any_relinked.get(), "the form's flag is the scan's");
            assert_eq!(
                scan.relinked("secret.1", &at(form_guard)),
                Some((form_guard, secret)),
                "the scan answers the form's entry"
            );
            assert_eq!(&*scan.written(form_guard, "secret.1"), "secret");
            assert!(scan.has_relinked(form_guard, "secret.1"));
            assert_eq!(scan.relinked("secret.1", &at(scan_guard)), None);

            scan.relink(
                scan_guard,
                Rc::from("other.2"),
                Relinked {
                    link: other,
                    written: Rc::from("other"),
                },
            );
            assert_eq!(
                scan.relinked("other.2", &at(scan_guard)),
                Some((scan_guard, other))
            );
            assert_eq!(&*scan.written(scan_guard, "other.2"), "other");
            assert_eq!(
                form.relinked("other.2", &at(scan_guard)),
                None,
                "the scan's entry does not reach the form"
            );
            assert!(!form.has_relinked(scan_guard, "other.2"));
            assert!(form.relinked_emits.borrow().is_empty());

            let idle = EarlyBinding::for_scan(&Rc::new(EarlyBinding::default()));
            assert!(
                !idle.any_relinked.get(),
                "a scan in a form that relinked nothing starts with nothing"
            );
            assert_eq!(idle.relinked("secret.1", &at(form_guard)), None);
        });
    }

    /// `written_spelling` follows a spelling that an earlier expansion gave a
    /// template back to the name first written, and stops at a library's own
    /// name that looks like such a spelling, though a later expansion has
    /// given that spelling to another name (#887).
    #[test]
    fn a_written_spelling_is_looked_for_in_earlier_expansions_only() {
        with_desugarer(|d, cx| {
            let env = Rc::clone(d.desugarer.env());
            cx.define(NamespaceView::of(&env), Rc::from("x"), Value::fixnum(1));
            let record = cx
                .relink_link(NamespaceView::of(&env), "x", RelinkTarget::ByName)
                .expect("a namespace's slot has a record");
            let link = d.literals.add_link(record);
            let (older, later) = (ScopeId::fresh(), ScopeId::fresh());
            for (guard, spelling, written) in [
                (older, "x.1", "x"),
                (later, "x.1.2", "x.1"),
                (older, "y.2.1", "y.2"),
                (later, "y.2", "y"),
            ] {
                let written = Rc::from(written);
                let entry = Relinked { link, written };
                d.desugarer.early.relink(guard, Rc::from(spelling), entry);
            }
            let both = ScopeSet::singleton(older).with_scope(later);
            let written = |name| d.desugarer.written_spelling(name, &both);
            assert_eq!(written("x.1.2").as_deref(), Some("x"));
            assert_eq!(written("y.2.1").as_deref(), Some("y.2"));
            assert_eq!(written("x"), None);
        });
    }

    // =========================================================================
    // Self-evaluating literals
    // =========================================================================

    #[test]
    fn test_desugar_integer() {
        with_desugarer(|desugarer, cx| {
            let tagged = Value::fixnum(42);
            let result = desugarer.desugar_tagged(tagged, cx).unwrap();
            if let CoreExprKind::Literal(v) = result.kind {
                let v = desugarer.word(v);
                assert!(v.is_fixnum() && v.as_fixnum_unchecked() == 42);
            } else {
                panic!("Expected Literal, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_desugar_boolean() {
        with_desugarer(|desugarer, cx| {
            let result = desugarer.desugar_tagged(Value::TRUE, cx).unwrap();
            if let CoreExprKind::Literal(v) = result.kind {
                let v = desugarer.word(v);
                assert_eq!(v, TaggedValue::TRUE);
            } else {
                panic!("Expected Literal, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_desugar_string() {
        with_desugarer(|desugarer, cx| {
            let tagged = cx.alloc_string("hello".to_string());
            let result = desugarer.desugar_tagged(tagged, cx).unwrap();
            if let CoreExprKind::Literal(v) = result.kind {
                let v = desugarer.word(v);
                assert!(!v.is_immediate());
            } else {
                panic!("Expected Literal, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_desugar_character() {
        with_desugarer(|desugarer, cx| {
            let tagged = Value::character('a');
            let result = desugarer.desugar_tagged(tagged, cx).unwrap();
            if let CoreExprKind::Literal(v) = result.kind {
                let v = desugarer.word(v);
                assert!(v.is_char() && v.as_char_unchecked() == 'a');
            } else {
                panic!("Expected Literal, got {:?}", result);
            }
        });
    }

    // =========================================================================
    // Variables
    // =========================================================================

    #[test]
    fn test_desugar_variable() {
        with_desugarer(|desugarer, cx| {
            let x = sym("x", cx);
            let result = desugarer.desugar_tagged(x, cx).unwrap();
            if let CoreExprKind::Var { name, scopes, link } = &result.kind {
                assert_eq!(name.as_ref(), "x");
                assert!(scopes.is_empty());
                assert_eq!(*link, None);
            } else {
                panic!("Expected Var, got {:?}", result);
            }
        });
    }

    // =========================================================================
    // Core Form: quote
    // =========================================================================

    #[test]
    fn test_desugar_quote_symbol() {
        with_desugarer(|desugarer, cx| {
            let list = make_list(&[sym("quote", cx), sym("x", cx)], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Quote(val) = result.kind {
                let val = desugarer.word(val);
                assert!(!val.is_immediate());
            } else {
                panic!("Expected Quote, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_desugar_quote_list() {
        with_desugarer(|desugarer, cx| {
            let inner = make_list(&[Value::fixnum(1), Value::fixnum(2), Value::fixnum(3)], cx);
            let list = make_list(&[sym("quote", cx), inner], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            assert!(matches!(&result.kind, CoreExprKind::Quote(_)));
        });
    }

    // =========================================================================
    // Core Form: lambda
    // =========================================================================

    #[test]
    fn test_desugar_lambda_fixed_params() {
        with_desugarer(|desugarer, cx| {
            // (lambda (x y) (+ x y))
            let params = make_list(&[sym("x", cx), sym("y", cx)], cx);
            let body = make_list(&[sym("+", cx), sym("x", cx), sym("y", cx)], cx);
            let list = make_list(&[sym("lambda", cx), params, body], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Lambda { params, body, .. } = &result.kind {
                assert!(matches!(params, Formals::Fixed(_)));
                assert_eq!(body.len(), 1);
            } else {
                panic!("Expected Lambda, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_desugar_lambda_variadic() {
        with_desugarer(|desugarer, cx| {
            // (lambda args (car args))
            let body = make_list(&[sym("car", cx), sym("args", cx)], cx);
            let list = make_list(&[sym("lambda", cx), sym("args", cx), body], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Lambda { params, body, .. } = &result.kind {
                assert!(matches!(params, Formals::Variadic(_)));
                assert_eq!(body.len(), 1);
            } else {
                panic!("Expected Lambda, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_desugar_lambda_rest_params() {
        with_desugarer(|desugarer, cx| {
            // (lambda (x y . rest) x) — improper list formals
            let rest = sym("rest", cx);
            let y = sym("y", cx);
            let y_rest = cx.alloc_pair(y, rest);
            let x = sym("x", cx);
            let formals = cx.alloc_pair(x, y_rest);
            let list = make_list(&[sym("lambda", cx), formals, sym("x", cx)], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Lambda { params, .. } = &result.kind {
                assert!(matches!(params, Formals::Mixed { .. }));
            } else {
                panic!("Expected Lambda, got {:?}", result);
            }
        });
    }

    // =========================================================================
    // Core Form: if
    // =========================================================================

    #[test]
    fn test_desugar_if_three_args() {
        with_desugarer(|desugarer, cx| {
            // (if #t 1 2)
            let list = make_list(
                &[
                    sym("if", cx),
                    Value::TRUE,
                    Value::fixnum(1),
                    Value::fixnum(2),
                ],
                cx,
            );
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::If { test, then, else_ } = &result.kind {
                assert!(
                    matches!(&test.kind, CoreExprKind::Literal(v) if v.as_immediate() == Some(TaggedValue::TRUE))
                );
                assert!(
                    matches!(&then.kind, CoreExprKind::Literal(v) if v.as_immediate() == Some(TaggedValue::fixnum(1)))
                );
                assert!(
                    matches!(&else_.kind, CoreExprKind::Literal(v) if v.as_immediate() == Some(TaggedValue::fixnum(2)))
                );
            } else {
                panic!("Expected If, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_desugar_if_two_args() {
        with_desugarer(|desugarer, cx| {
            // (if #t 1)
            let list = make_list(&[sym("if", cx), Value::TRUE, Value::fixnum(1)], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::If { test, then, else_ } = &result.kind {
                assert!(
                    matches!(&test.kind, CoreExprKind::Literal(v) if v.as_immediate() == Some(TaggedValue::TRUE))
                );
                assert!(
                    matches!(&then.kind, CoreExprKind::Literal(v) if v.as_immediate() == Some(TaggedValue::fixnum(1)))
                );
                assert!(
                    matches!(&else_.kind, CoreExprKind::Literal(v) if v.as_immediate() == Some(TaggedValue::UNSPECIFIED))
                );
            } else {
                panic!("Expected If, got {:?}", result);
            }
        });
    }

    // =========================================================================
    // Core Form: set!
    // =========================================================================

    #[test]
    fn test_desugar_set() {
        with_desugarer(|desugarer, cx| {
            // (set! x 42)
            let list = make_list(&[sym("set!", cx), sym("x", cx), Value::fixnum(42)], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Set {
                var,
                scopes,
                value,
                link,
            } = &result.kind
            {
                assert_eq!(var.as_ref(), "x");
                assert!(scopes.is_empty());
                assert_eq!(*link, None);
                assert!(
                    matches!(&value.kind, CoreExprKind::Literal(v) if v.as_immediate() == Some(TaggedValue::fixnum(42)))
                );
            } else {
                panic!("Expected Set, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_desugar_set_non_symbol_error() {
        with_desugarer(|desugarer, cx| {
            // (set! 123 42) - invalid
            let list = make_list(
                &[sym("set!", cx), Value::fixnum(123), Value::fixnum(42)],
                cx,
            );
            let result = desugarer.desugar_tagged(list, cx);
            assert!(result.is_err());
        });
    }

    // =========================================================================
    // Core Form: define
    // =========================================================================

    #[test]
    fn test_desugar_define_variable() {
        with_desugarer(|desugarer, cx| {
            // (define x 42)
            let list = make_list(&[sym("define", cx), sym("x", cx), Value::fixnum(42)], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Define { name, value, .. } = &result.kind {
                assert_eq!(name.as_ref(), "x");
                assert!(
                    matches!(&value.kind, CoreExprKind::Literal(v) if v.as_immediate() == Some(TaggedValue::fixnum(42)))
                );
            } else {
                panic!("Expected Define, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_desugar_define_function() {
        with_desugarer(|desugarer, cx| {
            // (define (add x y) (+ x y))
            let name_params = make_list(&[sym("add", cx), sym("x", cx), sym("y", cx)], cx);
            let body = make_list(&[sym("+", cx), sym("x", cx), sym("y", cx)], cx);
            let list = make_list(&[sym("define", cx), name_params, body], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Define { name, value, .. } = &result.kind {
                assert_eq!(name.as_ref(), "add");
                assert!(matches!(&value.kind, CoreExprKind::Lambda { .. }));
            } else {
                panic!("Expected Define, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_desugar_define_variadic() {
        with_desugarer(|desugarer, cx| {
            // (define (f . args) args) — improper list
            let f = sym("f", cx);
            let args_sym = sym("args", cx);
            let name_params = cx.alloc_pair(f, args_sym);
            let list = make_list(&[sym("define", cx), name_params, sym("args", cx)], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Define { name, value, .. } = &result.kind {
                assert_eq!(name.as_ref(), "f");
                if let CoreExprKind::Lambda { params, .. } = &value.kind {
                    assert!(matches!(params, Formals::Variadic(_)));
                } else {
                    panic!("Expected Lambda, got {:?}", value);
                }
            } else {
                panic!("Expected Define, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_desugar_define_mixed_variadic() {
        with_desugarer(|desugarer, cx| {
            // (define (f x y . rest) rest) — improper list with fixed + rest
            let y = sym("y", cx);
            let rest = sym("rest", cx);
            let y_rest = cx.alloc_pair(y, rest);
            let x = sym("x", cx);
            let x_y_rest = cx.alloc_pair(x, y_rest);
            let f = sym("f", cx);
            let name_params = cx.alloc_pair(f, x_y_rest);
            let list = make_list(&[sym("define", cx), name_params, sym("rest", cx)], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Define { name, value, .. } = &result.kind {
                assert_eq!(name.as_ref(), "f");
                if let CoreExprKind::Lambda { params, .. } = &value.kind {
                    if let Formals::Mixed { fixed, rest } = params {
                        assert_eq!(fixed.len(), 2);
                        assert_eq!(fixed[0].name.as_ref(), "x");
                        assert_eq!(fixed[1].name.as_ref(), "y");
                        assert_eq!(rest.name.as_ref(), "rest");
                    } else {
                        panic!("Expected mixed formals, got {:?}", params);
                    }
                } else {
                    panic!("Expected Lambda, got {:?}", value);
                }
            } else {
                panic!("Expected Define, got {:?}", result);
            }
        });
    }

    // =========================================================================
    // Core Form: begin
    // =========================================================================

    #[test]
    fn test_desugar_begin_single_expr() {
        with_desugarer(|desugarer, cx| {
            // (begin 42)
            let list = make_list(&[sym("begin", cx), Value::fixnum(42)], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Begin(exprs) = &result.kind {
                assert_eq!(exprs.len(), 1);
                assert!(
                    matches!(&exprs[0].kind, CoreExprKind::Literal(v) if v.as_immediate() == Some(TaggedValue::fixnum(42)))
                );
            } else {
                panic!("Expected Begin, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_desugar_begin_multiple_exprs() {
        with_desugarer(|desugarer, cx| {
            // (begin 1 2 3)
            let list = make_list(
                &[
                    sym("begin", cx),
                    Value::fixnum(1),
                    Value::fixnum(2),
                    Value::fixnum(3),
                ],
                cx,
            );
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Begin(exprs) = &result.kind {
                assert_eq!(exprs.len(), 3);
            } else {
                panic!("Expected Begin, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_desugar_begin_empty() {
        with_desugarer(|desugarer, cx| {
            // (begin) → #<unspecified>
            let list = make_list(&[sym("begin", cx)], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Literal(v) = result.kind {
                let v = desugarer.word(v);
                assert_eq!(v, TaggedValue::UNSPECIFIED);
            } else {
                panic!("Expected Literal, got {:?}", result);
            }
        });
    }

    // =========================================================================
    // Application
    // =========================================================================

    #[test]
    fn test_desugar_application() {
        with_desugarer(|desugarer, cx| {
            // (+ 1 2)
            let list = make_list(&[sym("+", cx), Value::fixnum(1), Value::fixnum(2)], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::App { func, args } = &result.kind {
                assert!(matches!(&func.kind, CoreExprKind::Var { .. }));
                assert_eq!(args.len(), 2);
            } else {
                panic!("Expected App, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_desugar_lambda_application() {
        with_desugarer(|desugarer, cx| {
            // ((lambda (x) x) 42)
            let params = make_list(&[sym("x", cx)], cx);
            let lambda = make_list(&[sym("lambda", cx), params, sym("x", cx)], cx);
            let list = make_list(&[lambda, Value::fixnum(42)], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::App { func, args } = &result.kind {
                assert!(matches!(&func.kind, CoreExprKind::Lambda { .. }));
                assert_eq!(args.len(), 1);
            } else {
                panic!("Expected App, got {:?}", result);
            }
        });
    }

    // =========================================================================
    // Error cases
    // =========================================================================

    #[test]
    fn test_desugar_empty_list_literal() {
        with_desugarer(|desugarer, cx| {
            // () as a literal is fine (Null)
            let result = desugarer.desugar_tagged(Value::NULL, cx);
            assert!(result.is_ok());
        });
    }

    // =========================================================================
    // cond-expand
    // =========================================================================

    #[test]
    fn test_cond_expand_r7rs_feature() {
        with_desugarer(|desugarer, cx| {
            // (cond-expand (r7rs 42))
            let clause = make_list(&[sym("r7rs", cx), Value::fixnum(42)], cx);
            let list = make_list(&[sym("cond-expand", cx), clause], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Literal(v) = result.kind {
                let v = desugarer.word(v);
                assert!(v.is_fixnum() && v.as_fixnum_unchecked() == 42);
            } else {
                panic!("Expected Literal, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_cond_expand_patina_feature() {
        with_desugarer(|desugarer, cx| {
            // (cond-expand (patina (quote patina-impl)))
            let quoted = make_list(&[sym("quote", cx), sym("patina-impl", cx)], cx);
            let clause = make_list(&[sym("patina", cx), quoted], cx);
            let list = make_list(&[sym("cond-expand", cx), clause], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            assert!(matches!(&result.kind, CoreExprKind::Quote(_)));
        });
    }

    #[test]
    fn test_cond_expand_else_clause() {
        with_desugarer(|desugarer, cx| {
            // (cond-expand (nonexistent 1) (else 99))
            let c1 = make_list(&[sym("nonexistent", cx), Value::fixnum(1)], cx);
            let c2 = make_list(&[sym("else", cx), Value::fixnum(99)], cx);
            let list = make_list(&[sym("cond-expand", cx), c1, c2], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Literal(v) = result.kind {
                let v = desugarer.word(v);
                assert!(v.is_fixnum() && v.as_fixnum_unchecked() == 99);
            } else {
                panic!("Expected Literal, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_cond_expand_no_match_error() {
        with_desugarer(|desugarer, cx| {
            // (cond-expand (nonexistent 1))
            let clause = make_list(&[sym("nonexistent", cx), Value::fixnum(1)], cx);
            let list = make_list(&[sym("cond-expand", cx), clause], cx);
            let result = desugarer.desugar_tagged(list, cx);
            assert!(result.is_err());
            let err_msg = format!("{:?}", result.unwrap_err());
            assert!(err_msg.contains("no matching clause"));
        });
    }

    #[test]
    fn test_cond_expand_and_requirement() {
        with_desugarer(|desugarer, cx| {
            // (cond-expand ((and r7rs patina) 100))
            let req = make_list(&[sym("and", cx), sym("r7rs", cx), sym("patina", cx)], cx);
            let clause = make_list(&[req, Value::fixnum(100)], cx);
            let list = make_list(&[sym("cond-expand", cx), clause], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Literal(v) = result.kind {
                let v = desugarer.word(v);
                assert!(v.is_fixnum() && v.as_fixnum_unchecked() == 100);
            } else {
                panic!("Expected Literal, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_cond_expand_or_requirement() {
        with_desugarer(|desugarer, cx| {
            // (cond-expand ((or nonexistent r7rs) 200))
            let req = make_list(
                &[sym("or", cx), sym("nonexistent", cx), sym("r7rs", cx)],
                cx,
            );
            let clause = make_list(&[req, Value::fixnum(200)], cx);
            let list = make_list(&[sym("cond-expand", cx), clause], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Literal(v) = result.kind {
                let v = desugarer.word(v);
                assert!(v.is_fixnum() && v.as_fixnum_unchecked() == 200);
            } else {
                panic!("Expected Literal, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_cond_expand_not_requirement() {
        with_desugarer(|desugarer, cx| {
            // (cond-expand ((not nonexistent) 300))
            let req = make_list(&[sym("not", cx), sym("nonexistent", cx)], cx);
            let clause = make_list(&[req, Value::fixnum(300)], cx);
            let list = make_list(&[sym("cond-expand", cx), clause], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Literal(v) = result.kind {
                let v = desugarer.word(v);
                assert!(v.is_fixnum() && v.as_fixnum_unchecked() == 300);
            } else {
                panic!("Expected Literal, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_cond_expand_multiple_expressions() {
        with_desugarer(|desugarer, cx| {
            // (cond-expand (r7rs 1 2 3))
            let clause = make_list(
                &[
                    sym("r7rs", cx),
                    Value::fixnum(1),
                    Value::fixnum(2),
                    Value::fixnum(3),
                ],
                cx,
            );
            let list = make_list(&[sym("cond-expand", cx), clause], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Begin(exprs) = &result.kind {
                assert_eq!(exprs.len(), 3);
            } else {
                panic!("Expected Begin, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_cond_expand_first_match_wins() {
        with_desugarer(|desugarer, cx| {
            // (cond-expand (r7rs 1) (patina 2) (else 3))
            let c1 = make_list(&[sym("r7rs", cx), Value::fixnum(1)], cx);
            let c2 = make_list(&[sym("patina", cx), Value::fixnum(2)], cx);
            let c3 = make_list(&[sym("else", cx), Value::fixnum(3)], cx);
            let list = make_list(&[sym("cond-expand", cx), c1, c2, c3], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Literal(v) = result.kind {
                let v = desugarer.word(v);
                assert!(v.is_fixnum() && v.as_fixnum_unchecked() == 1);
            } else {
                panic!("Expected Literal, got {:?}", result);
            }
        });
    }

    #[test]
    fn test_cond_expand_else_not_last_error() {
        with_desugarer(|desugarer, cx| {
            // (cond-expand (else 1) (r7rs 2))
            let c1 = make_list(&[sym("else", cx), Value::fixnum(1)], cx);
            let c2 = make_list(&[sym("r7rs", cx), Value::fixnum(2)], cx);
            let list = make_list(&[sym("cond-expand", cx), c1, c2], cx);
            let result = desugarer.desugar_tagged(list, cx);
            assert!(result.is_err());
            let err_msg = format!("{:?}", result.unwrap_err());
            assert!(err_msg.contains("else clause must be last"));
        });
    }

    #[test]
    fn test_cond_expand_empty_body() {
        with_desugarer(|desugarer, cx| {
            // (cond-expand (r7rs))
            let clause = make_list(&[sym("r7rs", cx)], cx);
            let list = make_list(&[sym("cond-expand", cx), clause], cx);
            let result = desugarer.desugar_tagged(list, cx).unwrap();
            if let CoreExprKind::Literal(v) = result.kind {
                let v = desugarer.word(v);
                assert_eq!(v, TaggedValue::UNSPECIFIED);
            } else {
                panic!("Expected Literal(Unspecified), got {:?}", result);
            }
        });
    }
}
