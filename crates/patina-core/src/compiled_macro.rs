//! Compiled macro data structures
//!
//! This module contains the data structures for compiled syntax-rules macros.
//! These are separate from the macro compilation/expansion logic (in patina-macros)
//! to allow `Value::Macro` to store `CompiledMacro` directly without `dyn Any`.
//!
//! Key types:
//! - `Pattern` - Compiled pattern for matching
//! - `Template` - Compiled template for expansion
//! - `Identifier` - Hygienic identifier with scope information
//! - `CompiledRule` - A single pattern/template rule
//! - `CompiledMacro` - Complete compiled macro definition
//! - `LiteralId` - A literal of a macro's patterns or templates, by index
//!
//! None of them holds a value. The literals of a macro's patterns and
//! templates are its macro object's (`heap/block_macros.rs`), which traces
//! them, and a pattern or template names one by index (#718).

use crate::Trace;
use crate::environment::Environment;
use crate::pvref::PVRef;
use crate::scope::{ScopeId, ScopeSet};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

// ============================================================================
// LiteralId
// ============================================================================

/// A literal of a macro's patterns or templates: its index among the
/// literals the macro object holds (`heap/block_macros.rs`, #718).
///
/// The object traces its literals, and one is read through the macro's
/// value (`Heap::macro_literal`, `Cx::macro_literal`). So no pattern or
/// template holds a word, and a `CompiledMacro` held anywhere, cloned or
/// outliving its object, names nothing a collection can free.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LiteralId(u32);

impl LiteralId {
    /// The literal at `index` among its macro object's.
    pub fn new(index: usize) -> Self {
        Self(u32::try_from(index).expect("fewer than 2^32 literals in one macro"))
    }

    /// Its index among its macro object's literals.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl std::fmt::Display for LiteralId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{}", self.0)
    }
}

// ============================================================================
// Pattern
// ============================================================================

/// Compiled pattern for PVREF-based macro system
///
/// This is compiled once at macro definition time and reused for all expansions.
/// Based on Gauche's pattern compilation approach (macro.c:400+).
///
/// It holds no value, so it has no trace: its literals are its macro
/// object's ([`LiteralId`], #718).
#[derive(Clone, Debug)]
pub enum Pattern {
    /// Wildcard (_) - matches anything, binds nothing
    Wildcard,

    /// Literal value that must match exactly: one of the macro object's
    /// literals.
    Literal(LiteralId),

    /// Pattern variable - binds to matched expression
    ///
    /// Uses PVREF (Pattern Variable Reference) for O(1) lookup.
    Var(PVRef),

    /// List pattern: (p1 p2 p3)
    List(Vec<Pattern>),

    /// Vector pattern: #(p1 p2 p3)
    Vector(Vec<Pattern>),

    /// Dotted list pattern: (p1 p2 . rest)
    ///
    /// Matches an improper list where the tail is bound to a variable.
    DottedList {
        patterns: Vec<Pattern>,
        tail: Box<Pattern>,
    },

    /// Ellipsis pattern: (p1 ... p2)
    ///
    /// Matches zero or more repetitions of the subpattern.
    Ellipsis {
        /// Pattern to repeat
        subpattern: Box<Pattern>,

        /// Ellipsis nesting level (1 for first ..., 2 for nested, etc.)
        level: u8,

        /// Number of items after this ellipsis (excluding final CDR)
        ///
        /// This is Gauche's optimization that avoids backtracking.
        /// Example: From (x ... y z), x ... has num_following = 2
        num_following: usize,

        /// Pattern variables used in this subpattern
        ///
        /// Precomputed list of PVREFs for efficient matching.
        vars: Vec<PVRef>,
    },
}

impl Pattern {
    /// Check if this pattern is a wildcard
    pub fn is_wildcard(&self) -> bool {
        matches!(self, Pattern::Wildcard)
    }

    /// Check if this pattern is a literal
    pub fn is_literal(&self) -> bool {
        matches!(self, Pattern::Literal(_))
    }

    /// Check if this pattern is a variable
    pub fn is_var(&self) -> bool {
        matches!(self, Pattern::Var(_))
    }

    /// Check if this pattern is an ellipsis
    pub fn is_ellipsis(&self) -> bool {
        matches!(self, Pattern::Ellipsis { .. })
    }

    /// Whether this pattern has subpatterns, for a walk of it that grows its
    /// stack where it goes deeper (`walk::ensure_sufficient_stack_if`, #617).
    pub fn is_nested(&self) -> bool {
        !matches!(
            self,
            Pattern::Wildcard | Pattern::Literal(_) | Pattern::Var(_)
        )
    }

    /// Get the PVREF if this is a variable pattern
    pub fn as_var(&self) -> Option<PVRef> {
        match self {
            Pattern::Var(pvref) => Some(*pvref),
            _ => None,
        }
    }
}

impl Drop for Pattern {
    fn drop(&mut self) {
        // As `CoreExpr`'s, a level of the pattern at a time (#617).
        if self.is_nested() && !crate::walk::has_stack_room() {
            crate::walk::drop_deep(std::mem::replace(self, Pattern::Wildcard));
        }
    }
}

impl std::fmt::Display for Pattern {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Pattern::Wildcard => write!(f, "_"),
            Pattern::Literal(id) => write!(f, "<literal {id}>"),
            Pattern::Var(pvref) => write!(f, "?{}", pvref),
            Pattern::List(patterns) => {
                write!(f, "(")?;
                for (i, p) in patterns.iter().enumerate() {
                    if i > 0 {
                        write!(f, " ")?;
                    }
                    write!(f, "{}", p)?;
                }
                write!(f, ")")
            }
            Pattern::Vector(patterns) => {
                write!(f, "#(")?;
                for (i, p) in patterns.iter().enumerate() {
                    if i > 0 {
                        write!(f, " ")?;
                    }
                    write!(f, "{}", p)?;
                }
                write!(f, ")")
            }
            Pattern::DottedList { patterns, tail } => {
                write!(f, "(")?;
                for (i, p) in patterns.iter().enumerate() {
                    if i > 0 {
                        write!(f, " ")?;
                    }
                    write!(f, "{}", p)?;
                }
                write!(f, " . {})", tail)
            }
            Pattern::Ellipsis {
                subpattern,
                level,
                num_following,
                vars,
            } => {
                write!(
                    f,
                    "(... {} @level={} following={} vars={:?})",
                    subpattern, level, num_following, vars
                )
            }
        }
    }
}

// ============================================================================
// Identifier (for hygiene)
// ============================================================================

/// Identifier for hygiene
///
/// Wraps a symbol with scope information for hygienic macro expansion.
/// Uses Racket-style scope sets for hygiene.
///
/// ## Hygiene Model (Scope Sets)
///
/// - **Free variables** (bound at macro definition time): Have `definition_scopes` set
///   to the scope set at macro definition time.
///
/// - **Introduced identifiers** (from macro template): Have `definition_scopes` as None.
///   They get an expansion scope during expansion via the flip-scope algorithm.
#[derive(Clone, Debug)]
pub struct Identifier {
    name: Rc<str>,
    /// The written template occurrence, independent of its hygiene scopes.
    pub source: Option<crate::SourceLocation>,
    /// Scope set from macro definition time (for scope-based hygiene).
    ///
    /// - `Some(scopes)` = FREE VARIABLE with definition-time scopes.
    /// - `None` = INTRODUCED IDENTIFIER (will get expansion scope via flip-scope).
    definition_scopes: Option<ScopeSet>,
    /// The macro object's literal that holds `name`'s interned symbol, which
    /// the identifier each use makes of this one carries, read with no
    /// lookup of its spelling (#790). `None` for an identifier compiled with
    /// no macro object to hold it, whose uses intern `name`.
    symbol: Option<LiteralId>,
}

impl Identifier {
    /// Create a new identifier without definition scopes (introduced identifier)
    pub fn new(name: impl Into<Rc<str>>) -> Self {
        Self {
            name: name.into(),
            source: None,
            definition_scopes: None,
            symbol: None,
        }
    }

    /// Create a new identifier with definition scopes (free variable)
    pub fn with_scopes(name: impl Into<Rc<str>>, scopes: ScopeSet) -> Self {
        Self {
            name: name.into(),
            source: None,
            definition_scopes: Some(scopes),
            symbol: None,
        }
    }

    /// Get the identifier's name
    pub fn name(&self) -> &Rc<str> {
        &self.name
    }

    /// The macro object's literal that holds the name's interned symbol
    /// (#790), if the compiler put it there.
    pub fn symbol(&self) -> Option<LiteralId> {
        self.symbol
    }

    /// Name the macro object's literal `symbol`, which holds the name's
    /// interned symbol (#790): the template compiler's.
    pub fn set_symbol(&mut self, symbol: LiteralId) {
        self.symbol = Some(symbol);
    }

    /// Check if this is a free variable (has definition scopes)
    pub fn is_free_variable(&self) -> bool {
        self.definition_scopes.is_some()
    }

    /// Get the definition scopes
    pub fn definition_scopes(&self) -> Option<&ScopeSet> {
        self.definition_scopes.as_ref()
    }
}

impl std::fmt::Display for Identifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.name)
    }
}

// ============================================================================
// Template
// ============================================================================

/// Compiled template for PVREF-based macro system
///
/// Compiled once at macro definition time and reused for all expansions.
/// Based on Gauche's template compilation approach.
///
/// It holds no value, so it has no trace: its literals are its macro
/// object's ([`LiteralId`], #718).
#[derive(Clone, Debug)]
pub enum Template {
    /// Literal value (inserted as-is): one of the macro object's literals.
    Literal(LiteralId),

    /// Symbol to be inserted (hygienically renamed)
    Symbol(Identifier),

    /// Pattern variable reference
    ///
    /// Uses PVREF for O(1) lookup from pattern match bindings.
    Var(PVRef),

    /// List template: (t1 t2 t3)
    List(Vec<Template>),

    /// Vector template: #(t1 t2 t3)
    Vector(Vec<Template>),

    /// Dotted list template: (t1 t2 . rest)
    DottedList {
        templates: Vec<Template>,
        tail: Box<Template>,
    },

    /// Ellipsis template: (t1 ... t2)
    ///
    /// Repeats the subtemplate for each bound value.
    Ellipsis {
        /// Template to repeat
        subtemplate: Box<Template>,

        /// Ellipsis nesting level
        level: u8,

        /// Number of consecutive ... in the template
        ///
        /// - 1 = normal single ellipsis: `x ...`
        /// - 2 = `x ... ...`, one loop inside another (R7RS 4.3.2), and so on
        nesting: u8,

        /// Pattern variables used in this subtemplate
        vars: Vec<PVRef>,
    },
}

impl Template {
    /// Check if this template is a literal
    pub fn is_literal(&self) -> bool {
        matches!(self, Template::Literal(_))
    }

    /// Check if this template is a symbol
    pub fn is_symbol(&self) -> bool {
        matches!(self, Template::Symbol(_))
    }

    /// Check if this template is a variable
    pub fn is_var(&self) -> bool {
        matches!(self, Template::Var(_))
    }

    /// Check if this template is an ellipsis
    pub fn is_ellipsis(&self) -> bool {
        matches!(self, Template::Ellipsis { .. })
    }

    /// Whether this template has subtemplates, for a walk of it that grows its
    /// stack where it goes deeper (`walk::ensure_sufficient_stack_if`, #617).
    pub fn is_nested(&self) -> bool {
        !matches!(
            self,
            Template::Literal(_) | Template::Symbol(_) | Template::Var(_)
        )
    }

    /// Get the PVREF if this is a variable template
    pub fn as_var(&self) -> Option<PVRef> {
        match self {
            Template::Var(pvref) => Some(*pvref),
            _ => None,
        }
    }

    /// Visit every free identifier name in this template.
    ///
    /// Pattern variables (`Template::Var`) are excluded by construction: they
    /// are substituted from the macro call, not introduced by the template.
    pub fn for_each_symbol(&self, f: &mut dyn FnMut(Rc<str>)) {
        self.for_each_identifier(&mut |id| f(id.name().clone()));
    }

    /// Visit every `Template::Symbol`'s identifier in this template, in
    /// order: [`for_each_symbol`](Self::for_each_symbol)'s walk, with the
    /// identifier's scopes as well as its name.
    pub(crate) fn for_each_identifier(&self, f: &mut dyn FnMut(&Identifier)) {
        // As deep as the template: grown as it goes (#617).
        crate::walk::ensure_sufficient_stack_if(self.is_nested(), || match self {
            Template::Symbol(id) => f(id),
            Template::List(items) | Template::Vector(items) => {
                for i in items {
                    i.for_each_identifier(f);
                }
            }
            Template::DottedList { templates, tail } => {
                for i in templates {
                    i.for_each_identifier(f);
                }
                tail.for_each_identifier(f);
            }
            Template::Ellipsis { subtemplate, .. } => subtemplate.for_each_identifier(f),
            Template::Literal(_) | Template::Var(_) => {}
        })
    }
}

impl Drop for Template {
    fn drop(&mut self) {
        // As `CoreExpr`'s, a level of the template at a time (#617).
        if self.is_nested() && !crate::walk::has_stack_room() {
            let placeholder = Template::Var(PVRef::new(0, 0));
            crate::walk::drop_deep(std::mem::replace(self, placeholder));
        }
    }
}

impl std::fmt::Display for Template {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Template::Literal(id) => write!(f, "<literal {id}>"),
            Template::Symbol(id) => write!(f, "{}", id),
            Template::Var(pvref) => write!(f, "${}", pvref),
            Template::List(templates) => {
                write!(f, "(")?;
                for (i, t) in templates.iter().enumerate() {
                    if i > 0 {
                        write!(f, " ")?;
                    }
                    write!(f, "{}", t)?;
                }
                write!(f, ")")
            }
            Template::Vector(templates) => {
                write!(f, "#(")?;
                for (i, t) in templates.iter().enumerate() {
                    if i > 0 {
                        write!(f, " ")?;
                    }
                    write!(f, "{}", t)?;
                }
                write!(f, ")")
            }
            Template::DottedList { templates, tail } => {
                write!(f, "(")?;
                for (i, t) in templates.iter().enumerate() {
                    if i > 0 {
                        write!(f, " ")?;
                    }
                    write!(f, "{}", t)?;
                }
                write!(f, " . {})", tail)
            }
            Template::Ellipsis {
                subtemplate,
                level,
                nesting,
                vars,
            } => {
                write!(
                    f,
                    "(...{} {} @level={} nesting={} vars={:?})",
                    " ...".repeat((nesting - 1) as usize),
                    subtemplate,
                    level,
                    nesting,
                    vars
                )
            }
        }
    }
}

// ============================================================================
// CompiledRule and CompiledMacro
// ============================================================================

/// Compiled macro rule
///
/// Contains both pattern and template in PVREF-based representation,
/// along with metadata for efficient matching and expansion. It holds no
/// value, as neither do they.
#[derive(Clone, Debug)]
pub struct CompiledRule {
    /// Compiled pattern
    pub pattern: Pattern,

    /// Compiled template
    pub template: Template,

    /// Number of pattern variables in this rule
    pub num_pvars: usize,

    /// Maximum ellipsis nesting level in this rule
    pub max_level: usize,

    /// Mapping from pattern variable names to their PVREFs (for debug output)
    pub pvar_names: HashMap<PVRef, Rc<str>>,
}

/// Compiled macro definition
///
/// Contains all rules for a syntax-rules macro in compiled form: the body
/// of a macro object, which holds the literals its rules name
/// (`heap/block_macros.rs`, #718). The object holds the body in its host
/// payload (`MacroPayload`, 4g.8, #1026), beside the relinks it carries,
/// and the payload drops in the drain after the collection that finds the
/// object dead, not in the sweep.
///
/// Its trace (derived, #686) reports the environments it keeps live,
/// reached through the payload; the object traces the literals. Pinned by the sentinel test
/// `compiled_macro_fields`.
///
/// It also holds scopes off the heap: `definition_scopes`, each
/// `Template::Symbol` identifier's scopes, the sets in
/// `inherited_identifiers` and the scopes of `foreign_expansions`. The
/// object interns their union once when it is made (`template_scopes`,
/// the object's `scopes` word) and marks it as an identifier's set is,
/// so the heap's live-scope report,
/// `Heap::scope_is_carried`, counts them while the macro lives (#789,
/// `docs/GC_DESIGN.md` §9.10). Only binding scopes, which the desugarer
/// mints, are its own: the other two places copy what its literals carry,
/// so an expansion scope it can put on a reference is in the table through
/// a literal anyway. Pinned by `a_macros_template_scopes_live_with_it`.
#[derive(Clone, Debug, Trace)]
pub struct CompiledMacro {
    /// Macro name (for error messages)
    pub name: Rc<str>,

    /// The macros that wrote this one, for the new expander's errors (#1640):
    /// what it makes names them before it.
    #[trace(skip, reason = "names")]
    pub written_by: Option<crate::source_document::ExpansionChain>,

    /// Compiled rules (tried in order, first-match-wins)
    #[trace(
        skip,
        reason = "patterns and templates, which hold no value: they name their literals by index, and the macro object traces those (#718)"
    )]
    pub rules: Vec<CompiledRule>,

    /// Maximum number of pattern variables in any rule
    #[trace(skip, reason = "a count")]
    pub max_pvars: usize,

    /// Scope set at macro definition time (for scope-based hygiene)
    ///
    /// Free variables in templates will carry this scope set.
    pub definition_scopes: ScopeSet,

    /// Free identifier names appearing in this macro's templates.
    ///
    /// Only these may be relinked to `definition_env`. Identifiers that arrive
    /// by pattern-variable substitution are the caller's code and belong to the
    /// use site; after expansion both look alike in the output tree, so the
    /// distinction has to be recorded here, where the templates are still
    /// separable from the arguments.
    #[trace(skip, reason = "names")]
    pub template_symbols: HashSet<Rc<str>>,

    /// Identifiers an enclosing expansion put into this macro's templates,
    /// by name, each with the scope sets it was seen carrying.
    ///
    /// A macro *generated* by another macro has no text of its own: what its
    /// template mentions reaches the compiler as identifiers the generator's
    /// expansion produced, which compile to `Template::Literal` so they keep
    /// that identity, and so never enter `template_symbols`. They are this
    /// macro's references all the same — written, by way of the generator,
    /// where this macro was defined — and relinking has to carry them back
    /// to `definition_env` like any other. Without this a generated macro
    /// exported from a library reached none of the library's own bindings
    /// (issue #402, triage family 47).
    ///
    /// The scope sets are kept because such an identifier, unlike a symbol
    /// written here, can carry an expansion scope that *selects* a binding,
    /// and because one spelling can arrive under several and mean a different
    /// binding under each — the generator's `tmp`, which the template binds,
    /// beside a caller's `tmp`, which is free. The relinker decides each of
    /// these separately: a mention is relinked by name only where it
    /// resolves to the binding the name alone reaches, and each mention
    /// that is relinked gets a spelling of its own (#837).
    #[trace(skip, reason = "names, each with the scope sets it arrived under")]
    pub inherited_identifiers: HashMap<Rc<str>, Vec<ScopeSet>>,

    /// The environment this macro was defined in, when one was available.
    ///
    /// A template's free identifiers denote whatever they were bound to *here*,
    /// not at the use site — R7RS referential transparency. Without this the
    /// expansion emits a bare name that is resolved in the importing program,
    /// so a macro could only ever reference bindings its caller happened to
    /// have. Library-private helpers are the common casualty.
    ///
    /// Traced: a live macro keeps its definition environment live, since its
    /// templates may reference bindings that exist nowhere else (#38).
    pub definition_env: Option<Rc<Environment>>,

    /// The expansions of macros from *another* program or library whose
    /// scopes this macro's inherited identifiers carry, each with the
    /// environment that macro was defined in.
    ///
    /// Early binding (#438) binds a template's reference to an import where it
    /// is emitted, so that a program's later definition of the spelling cannot
    /// capture it; it recognises such a reference by a foreign expansion's
    /// scope, and the record of which scopes are foreign lasts one top-level
    /// form. A macro a library's generator defines *in the program* is used
    /// in later forms too, where its template's references carry the
    /// generator's expansion scope and nothing says that expansion was
    /// foreign. So the record is taken when the macro is compiled — in the
    /// form that ran the generator, while it is still known — and put back
    /// for the form of each expansion (#446). Empty for a written macro.
    ///
    /// Traced. Early binding asks these environments only for the binding
    /// record a name's walk finds there, which the reference links (#837),
    /// never for a value. The registry roots each while its
    /// library is registered; once a redefinition replaces the library,
    /// nothing else need: an importer holds the library's cells, not its
    /// environment, since the import owners that kept every replaced one
    /// went with #834's binding records. So this edge can be what keeps such
    /// an environment, and it is traced because the macro holds them by `Rc`
    /// for as long as it lives, and an environment kept alive with its values
    /// swept is #38's shape. It is one of the holders of a replaced library's
    /// namespace that #614's release settles, and is **counted** among them
    /// rather than replaced (#837; `PRD/GC_PRD.md` §17.2): where the template
    /// names a procedure of the generator's library, that procedure's closure
    /// keeps the namespace anyway, so a narrower edge (the records alone)
    /// would release nothing there, and it would have to hold every name a
    /// later expansion asks early binding about, or turn "bound early" into
    /// "left alone" silently. 4b.11's audit lists the edge. Otherwise one or
    /// two environments the walk has nearly always seen already.
    pub foreign_expansions: Vec<(ScopeId, Rc<Environment>)>,
}

impl Pattern {
    /// The bytes this pattern's tree owns beyond its own node: each `Vec` at
    /// its capacity and each `Box`'s node, walked as deep as the pattern
    /// (#1026). As deep as the program wrote it: grown as it goes (#617).
    fn owned_bytes(&self) -> usize {
        crate::walk::ensure_sufficient_stack_if(self.is_nested(), || match self {
            Pattern::Wildcard | Pattern::Literal(_) | Pattern::Var(_) => 0,
            Pattern::List(items) | Pattern::Vector(items) => {
                nodes_bytes(items, Pattern::owned_bytes)
            }
            Pattern::DottedList { patterns, tail } => {
                nodes_bytes(patterns, Pattern::owned_bytes)
                    + size_of::<Pattern>()
                    + tail.owned_bytes()
            }
            Pattern::Ellipsis {
                subpattern,
                level: _,
                num_following: _,
                vars,
            } => {
                size_of::<Pattern>()
                    + subpattern.owned_bytes()
                    + vars.capacity() * size_of::<PVRef>()
            }
        })
    }
}

impl Template {
    /// [`Pattern::owned_bytes`] for a template: an identifier's own
    /// definition scopes are its, its name is shared and not counted.
    fn owned_bytes(&self) -> usize {
        crate::walk::ensure_sufficient_stack_if(self.is_nested(), || match self {
            Template::Literal(_) | Template::Var(_) => 0,
            Template::Symbol(id) => id
                .definition_scopes
                .as_ref()
                .map_or(0, ScopeSet::heap_bytes),
            Template::List(items) | Template::Vector(items) => {
                nodes_bytes(items, Template::owned_bytes)
            }
            Template::DottedList { templates, tail } => {
                nodes_bytes(templates, Template::owned_bytes)
                    + size_of::<Template>()
                    + tail.owned_bytes()
            }
            Template::Ellipsis {
                subtemplate,
                level: _,
                nesting: _,
                vars,
            } => {
                size_of::<Template>()
                    + subtemplate.owned_bytes()
                    + vars.capacity() * size_of::<PVRef>()
            }
        })
    }
}

/// A `Vec` of tree nodes' bytes: its buffer at capacity, and what each node
/// owns.
fn nodes_bytes<T>(nodes: &Vec<T>, owned: fn(&T) -> usize) -> usize {
    nodes.capacity() * size_of::<T>() + nodes.iter().map(owned).sum::<usize>()
}

impl CompiledMacro {
    /// The bytes the body holds in Rust (#1026), what a macro's payload
    /// charges as external bytes (`PRD/GC_PRD.md` §15, "macro bodies"; the
    /// owner's ruling of 2026-12-04, Q4 (a)): its `Rc` allocation, each
    /// rule's pattern and template trees and pattern variables' table, its
    /// scope sets and its tables of names, each at capacity. The names
    /// themselves, `Rc<str>`s the symbol table and the source share, are
    /// not counted, as a frame's are not (`Environment::frame_bytes`), nor
    /// are the environments it holds, which the frame account charges.
    /// Fixed once the body is made: nothing changes a body behind its `Rc`.
    pub(crate) fn heap_bytes(&self) -> usize {
        use crate::environment::{RC_COUNTS, hash_table_bytes};
        let rules: usize = self
            .rules
            .iter()
            .map(|rule| {
                rule.pattern.owned_bytes()
                    + rule.template.owned_bytes()
                    + hash_table_bytes::<PVRef, Rc<str>>(rule.pvar_names.capacity())
            })
            .sum();
        let inherited: usize = self
            .inherited_identifiers
            .values()
            .map(|sets| {
                sets.capacity() * size_of::<ScopeSet>()
                    + sets.iter().map(ScopeSet::heap_bytes).sum::<usize>()
            })
            .sum();
        RC_COUNTS
            + size_of::<CompiledMacro>()
            + self.rules.capacity() * size_of::<CompiledRule>()
            + rules
            + self.definition_scopes.heap_bytes()
            + hash_table_bytes::<Rc<str>, ()>(self.template_symbols.capacity())
            + hash_table_bytes::<Rc<str>, Vec<ScopeSet>>(self.inherited_identifiers.capacity())
            + inherited
            + self.foreign_expansions.capacity() * size_of::<(ScopeId, Rc<Environment>)>()
    }
}

/// Traced wherever it is reached, which is from its macro's host payload
/// alone (`MacroPayload`, #1026): each macro object is made with a body of
/// its own, and the other holders of its `Rc`, an expansion's, are not
/// traced. Its traced fields are environments, which core's walks walk once,
/// recorded in the visitor's walk state.
impl crate::heap::trace::TraceThroughRc for CompiledMacro {}

impl CompiledMacro {
    /// Collect the free identifier names mentioned by every rule's template.
    pub fn collect_template_symbols(rules: &[CompiledRule]) -> HashSet<Rc<str>> {
        let mut out = HashSet::new();
        for rule in rules {
            rule.template.for_each_symbol(&mut |name| {
                out.insert(name);
            });
        }
        out
    }

    /// Every scope this macro holds off the heap (#789): `definition_scopes`,
    /// each `Template::Symbol` identifier's scopes, each set in
    /// `inherited_identifiers`, and each scope of `foreign_expansions`, as one
    /// set. Its macro object interns it when it is made and marks it as it
    /// marks an identifier's (its `scopes` word), so that the
    /// heap's scope-set report counts it while the macro lives. Empty for a
    /// macro written at top level, which costs the table nothing.
    ///
    /// Each place is read, whatever the compiler puts there: today a
    /// symbol's scopes are `definition_scopes` or none, and the other two
    /// copy what the object's literals carry, so most of the union is in the
    /// table already.
    pub(crate) fn template_scopes(&self) -> ScopeSet {
        let mut scopes = self.definition_scopes.clone();
        for rule in &self.rules {
            rule.template.for_each_identifier(&mut |id| {
                for &scope in id.definition_scopes().iter().flat_map(|set| set.iter()) {
                    scopes.add_scope(scope);
                }
            });
        }
        for set in self.inherited_identifiers.values().flatten() {
            for &scope in set.iter() {
                scopes.add_scope(scope);
            }
        }
        for &(scope, _) in &self.foreign_expansions {
            scopes.add_scope(scope);
        }
        scopes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pattern_wildcard() {
        let pat = Pattern::Wildcard;
        assert!(pat.is_wildcard());
        assert!(!pat.is_var());
        assert_eq!(format!("{}", pat), "_");
    }

    #[test]
    fn test_pattern_var() {
        let pvref = PVRef::new(0, 0);
        let pat = Pattern::Var(pvref);
        assert!(pat.is_var());
        assert_eq!(pat.as_var(), Some(pvref));
    }

    #[test]
    fn test_template_literal() {
        let tmpl = Template::Literal(LiteralId::new(3));
        assert!(tmpl.is_literal());
        assert_eq!(format!("{}", tmpl), "<literal #3>");
    }

    #[test]
    fn test_template_symbol() {
        let tmpl = Template::Symbol(Identifier::new("if"));
        assert!(tmpl.is_symbol());
        assert_eq!(format!("{}", tmpl), "if");
    }

    #[test]
    fn test_identifier_free_variable() {
        let id = Identifier::with_scopes("x", ScopeSet::new());
        assert!(id.is_free_variable());
        assert_eq!(id.name().as_ref(), "x");
    }

    /// A body of `rules` and nothing else.
    fn body_of(rules: Vec<CompiledRule>) -> CompiledMacro {
        CompiledMacro {
            written_by: None,
            name: Rc::from("m"),
            rules,
            max_pvars: 1,
            definition_scopes: ScopeSet::new(),
            template_symbols: HashSet::new(),
            inherited_identifiers: HashMap::new(),
            definition_env: None,
            foreign_expansions: vec![],
        }
    }

    /// `heap_bytes` walks each rule's trees (#1026): a rule of
    /// `(_ x ...)` => `(f . (x ...))`, with `f`'s definition scopes its own,
    /// adds the rule, its pattern's and template's buffers and boxed nodes,
    /// the ellipses' variable lists and the pattern variables' table to the
    /// same body without it.
    #[test]
    fn a_bodys_bytes_walk_its_rules_trees() {
        use crate::environment::hash_table_bytes;
        let x = PVRef::new(0, 0);
        let scopes = ScopeSet::singleton(ScopeId(7));
        let rule = CompiledRule {
            pattern: Pattern::List(vec![
                Pattern::Wildcard,
                Pattern::Ellipsis {
                    subpattern: Box::new(Pattern::Var(x)),
                    level: 1,
                    num_following: 0,
                    vars: vec![x],
                },
            ]),
            template: Template::DottedList {
                templates: vec![Template::Symbol(Identifier::with_scopes(
                    "f",
                    scopes.clone(),
                ))],
                tail: Box::new(Template::Ellipsis {
                    subtemplate: Box::new(Template::Var(x)),
                    level: 1,
                    nesting: 1,
                    vars: vec![x],
                }),
            },
            num_pvars: 1,
            max_level: 1,
            pvar_names: HashMap::from([(x, Rc::from("x"))]),
        };
        let table = hash_table_bytes::<PVRef, Rc<str>>(rule.pvar_names.capacity());
        // The list's two nodes, the ellipsis' boxed node and its one variable.
        let pattern = 2 * size_of::<Pattern>() + size_of::<Pattern>() + size_of::<PVRef>();
        // The list's one node and `f`'s scopes, the tail's boxed node, the
        // ellipsis' boxed node and its one variable.
        let template = size_of::<Template>()
            + scopes.heap_bytes()
            + size_of::<Template>()
            + size_of::<Template>()
            + size_of::<PVRef>();
        assert_eq!(
            body_of(vec![rule]).heap_bytes() - body_of(vec![]).heap_bytes(),
            size_of::<CompiledRule>() + pattern + template + table
        );
    }

    #[test]
    fn test_identifier_introduced() {
        let id = Identifier::new("y");
        assert!(!id.is_free_variable());
        assert!(id.definition_scopes().is_none());
    }
}
