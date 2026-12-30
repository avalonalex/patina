//! CPS (Continuation-Passing Style) Intermediate Representation
//!
//! This module defines `CpsExpr`, a continuation-passing style IR that makes
//! control flow explicit. Every sub-expression has an explicit continuation
//! representing "what to do next with the result".
//!
//! # Architecture
//!
//! ```text
//! CoreExpr → [CPS Transform] → CpsExpr → [CPS Evaluator] → Value
//! ```
//!
//! # Why CPS?
//!
//! CPS transformation is essential for implementing:
//! - `call/cc` (call-with-current-continuation)
//! - Delimited continuations (`shift`/`reset`)
//! - `dynamic-wind` (proper entry/exit handler invocation)
//! - Exception handling (`guard`, `raise`)
//!
//! In CPS, the continuation is always explicit, making it trivial to:
//! - Capture the current continuation (it's just a parameter)
//! - Invoke a different continuation (just call it)
//! - Implement delimited capture (capture up to a prompt marker)
//!
//! # Design Notes
//!
//! ## Continuation Representation
//!
//! Continuations are represented as `ContVar` (a variable name bound to a
//! continuation value). When evaluated, a `ContVar` resolves to a `Value::Continuation`.
//!
//! ## Tail Calls
//!
//! CPS naturally preserves tail call optimization. A tail call in direct style
//! becomes passing the current continuation to the callee in CPS.
//!
//! ## Administrative vs User Continuations
//!
//! - **Administrative continuations**: Introduced by CPS transformation for
//!   sequencing (e.g., evaluating arguments left-to-right). These are internal.
//! - **User continuations**: Captured by `call/cc` or `shift`. These are
//!   first-class values that can be stored and invoked.

use crate::Trace;
use crate::binding_record::BindingLink;
use crate::environment::RC_COUNTS;
use crate::error::SourceLocation;
use crate::heap::Heap;
use crate::heap::account::CodeCharge;
use crate::scope::ScopeSet;
use crate::tagged_value::TaggedValue;
use std::cell::OnceCell;
use std::rc::Rc;

/// Symbol type (interned string)
pub type Symbol = Rc<str>;

/// Continuation variable - names a continuation in scope
pub type ContVar = Symbol;

/// CPS Expression wrapper with optional source location
///
/// This struct wraps a `CpsExprKind` with an optional source location,
/// enabling error messages to include file/line/column information.
///
/// Its trace (derived, #686) reports the literals under it. Each shared
/// child, an `Rc<CpsExpr>`, goes to core's `walks::expr_literals`, which
/// walks a node once however many closures share it, memoized in the
/// visitor's walk state, and grows the stack as it goes (#617); an application's own arguments are traced in place, a level
/// deep. The sentinel test `expression_literals_under_every_node` reaches a
/// literal through each.
#[derive(Debug, Clone, Trace)]
pub struct CpsExpr {
    /// The expression kind
    pub kind: CpsExprKind,
    /// Source location (populated in Phase 2)
    #[trace(skip, reason = "a file position")]
    pub source: Option<SourceLocation>,
}

impl CpsExpr {
    /// Create a new CpsExpr with no source location
    pub fn new(kind: CpsExprKind) -> Self {
        Self { kind, source: None }
    }

    /// Create a new CpsExpr with a source location
    pub fn with_source(kind: CpsExprKind, source: SourceLocation) -> Self {
        Self {
            kind,
            source: Some(source),
        }
    }

    /// Create a new CpsExpr with an optional source location
    pub fn with_opt_source(kind: CpsExprKind, source: Option<SourceLocation>) -> Self {
        Self { kind, source }
    }

    /// Create a new Rc<CpsExpr> with no source location
    pub fn rc(kind: CpsExprKind) -> Rc<Self> {
        Rc::new(Self::new(kind))
    }

    /// Check if this is a trivial expression (no control effects)
    pub fn is_trivial(&self) -> bool {
        self.kind.is_trivial()
    }

    /// Get a human-readable description of the expression type
    pub fn expr_kind(&self) -> &'static str {
        self.kind.expr_kind()
    }
}

impl Drop for CpsExpr {
    fn drop(&mut self) {
        // The drop glue that follows recurses into the children, a level of
        // the code at a time; where the stack has no room for that, they go
        // to a new segment (#617). A leaf, most of any tree, has none.
        if self.kind.is_nested() && !crate::walk::has_stack_room() {
            let placeholder = CpsExprKind::Literal(TaggedValue::UNSPECIFIED);
            crate::walk::drop_deep(std::mem::replace(&mut self.kind, placeholder));
        }
    }
}

impl std::fmt::Display for CpsExpr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.kind, f)
    }
}

/// CPS Expression Kind - every sub-expression has explicit continuation
///
/// In CPS, there are two kinds of expressions:
/// - **Trivial expressions**: Evaluate immediately without control effects
///   (literals, variables, lambdas). These don't need continuations.
/// - **Serious expressions**: May have control effects (applications, if).
///   These take an explicit continuation.
#[derive(Debug, Clone, Trace)]
pub enum CpsExprKind {
    // ==================== Trivial Expressions ====================
    // These evaluate immediately and don't invoke continuations directly.
    // They're used as arguments to serious expressions.
    /// Literal value (self-evaluating)
    /// Example: 42, #t, "hello"
    Literal(TaggedValue),

    /// Variable reference
    /// Example: x, my-function
    ///
    /// Read by name. A reference the desugarer bound early is a
    /// [`LinkedVar`](CpsExprKind::LinkedVar) instead.
    Var { name: Symbol, scopes: ScopeSet },

    /// Continuation variable reference
    /// Example: k, return
    /// Resolves to a continuation value in the environment
    ContRef(ContVar),

    /// Lambda abstraction (CPS lambda takes continuation parameter)
    /// Example: (lambda (x y) body) becomes (lambda (x y k) body')
    ///
    /// In CPS, every user lambda takes an extra continuation parameter.
    /// When called, the lambda will eventually invoke this continuation
    /// with its result.
    ///
    /// Its payload is the [`LambdaShape`] every closure of it shares (#989),
    /// traced by the derive through the `Rc`.
    Lambda(Rc<LambdaShape>),

    // ==================== Serious Expressions ====================
    // These may have control effects and work with continuations.
    /// Let-bind a trivial expression and continue
    /// (let ((x trivial)) body)
    ///
    /// This is the CPS equivalent of sequencing. We bind the result of
    /// a trivial expression and continue with the body.
    LetVal {
        name: Symbol,
        value: Rc<CpsExpr>, // Must be trivial
        body: Rc<CpsExpr>,
    },

    /// Let-bind a continuation and continue
    /// (let-cont ((k (x) body)) expr)
    ///
    /// This defines a local continuation `k` that takes parameter `x`
    /// and executes `body`. The continuation is then available in `expr`.
    LetCont {
        /// Continuation name
        name: ContVar,
        /// Parameter the continuation receives, or `None` where the body does
        /// not use the value: it is dropped then, and nothing keeps it alive
        /// while the body runs (#640)
        param: Option<Symbol>,
        /// Continuation body
        cont_body: Rc<CpsExpr>,
        /// Expression where the continuation is in scope
        body: Rc<CpsExpr>,
    },

    /// Application (call a function with continuation)
    /// (f arg1 arg2 ... k)
    ///
    /// In CPS, all calls are tail calls. The continuation `k` represents
    /// "what to do with the result".
    App {
        func: Rc<CpsExpr>,  // Must be trivial (evaluates to procedure)
        args: Vec<CpsExpr>, // Must be trivial
        cont: ContVar,      // Continuation to receive result
    },

    /// Apply - like App but last arg is a list to flatten
    /// (apply f arg1 arg2 ... list k)
    ///
    /// The last argument must be a list whose elements are appended to the
    /// preceding arguments. This is the CPS form of Scheme's `apply`.
    Apply {
        func: Rc<CpsExpr>,  // Must be trivial (evaluates to procedure)
        args: Vec<CpsExpr>, // Must be trivial, last is a list to flatten
        cont: ContVar,      // Continuation to receive result
    },

    /// Continuation invocation (return a value via continuation)
    /// (k value)
    ///
    /// This "returns" by invoking the continuation with the value.
    /// This is how values flow back to callers in CPS.
    Continue {
        cont: ContVar,
        value: Rc<CpsExpr>, // Must be trivial
    },

    /// Conditional
    /// (if test (k1) (k2))
    ///
    /// In CPS, both branches are continuation invocations or tail expressions.
    If {
        test: Rc<CpsExpr>,       // Must be trivial
        consequent: Rc<CpsExpr>, // Serious expression
        alternate: Rc<CpsExpr>,  // Serious expression
    },

    /// Set! (mutation)
    /// (set! var value then-continue)
    Set {
        var: Symbol,
        scopes: ScopeSet,
        value: Rc<CpsExpr>, // Must be trivial
        cont: Rc<CpsExpr>,  // What to do after mutation
    },

    /// Definition at top level or in a body.
    ///
    /// `scopes` mirrors `Set`'s, and for the same reason: the defined
    /// identifier's hygiene scopes are part of which binding this is, not
    /// decoration on it. Unlike the CoreExpr variant's, these are the scopes
    /// the binding *lives at*: the CPS transform stamps a source-written
    /// internal define with its body's `binding_scopes`, exactly as
    /// `application.rs` binds a source-written parameter. Empty only for a
    /// top-level define, which is a plain global.
    Define {
        name: Symbol,
        scopes: ScopeSet,
        /// Source-written definitions retain a name-only view. Every
        /// macro-introduced definition is private to its scopes (#269, #427).
        /// Recorded before the transform adds body scopes
        /// to source-written definitions, which otherwise look introduced.
        #[trace(skip, reason = "a flag")]
        visible_by_name: bool,
        value: Rc<CpsExpr>, // Must be trivial
        cont: Rc<CpsExpr>,  // What to do after definition
    },

    // No control operators: every control procedure — `call/cc`, the prompt
    // API, `dynamic-wind` — is claimed at *apply* time by the tree-walker
    // (`cps_eval/application.rs`), so that it works as a value as well as in
    // operator position. `Prompt`, `Control` and `Abort` nodes existed here
    // until 2026-09-04 with nothing emitting them, and `CallCC` until #441,
    // made of any call *spelled* `call/cc`.

    // ==================== Primitives ====================
    /// Primitive operation (known at compile time)
    /// These don't need CPS transformation since they don't capture continuations.
    PrimOp {
        #[trace(skip, reason = "which primitive")]
        op: CpsPrimitive,
        args: Vec<CpsExpr>,
        cont: ContVar,
    },

    // Note: Parameterize is now a macro using dynamic-wind (lib/scheme/base/parameters.scm)
    // The CpsExpr::Parameterize variant has been removed.
    /// Halt - top-level continuation (program termination)
    /// This is the "end of the program" continuation.
    Halt(Rc<CpsExpr>),

    // ==================== Linked references (#837) ====================
    // Last, so that the variants before them keep the discriminants they
    // had: placed after `Var` and `Set`, they moved the dispatch on the
    // kind in `eval_trivial_tagged` behind more compares, which cost a
    // tree-walker `fib` more than the variants saved (measured 2026-11-14).
    /// A reference the desugarer bound early (#438, #837): its
    /// [`LinkedRef`]'s `link` is the binding record its expansion linked,
    /// which the tree-walker reads in place of resolving the spelling — its
    /// one read by record. A variant of its own rather than a field of
    /// `Var`, so that a read by name tests nothing for it: the step loop's
    /// dispatch on the kind is the test (§5.3's first mitigation; a field
    /// cost an unlinked read a test and its arguments, measured 2026-11-14).
    /// It always carries scopes ([`CpsExprKind::linked_var`] refuses one
    /// without, C4). Its payload is behind one `Rc`, so that the variant
    /// adds one field to the kind's drop glue, clone and trace, as `Halt`
    /// does, rather than three: a payload in place cost the tree-walker's
    /// workloads 0.2–0.4% in instructions, which the `Rc` takes back
    /// (measured 2026-11-15). Traced by the derive, through the `Rc`,
    /// so a closure's or a continuation's body, and the trampoline's step,
    /// keep the record while they hold the node.
    LinkedVar(Rc<LinkedRef>),

    /// An assignment the desugarer bound early: it writes its
    /// [`LinkedAssign`]'s record, as a [`LinkedVar`](CpsExprKind::LinkedVar)
    /// reads one (#837). Its payload is behind one `Rc`, as `LinkedVar`'s is.
    LinkedSet(Rc<LinkedAssign>),
}

/// A [`CpsExprKind::LinkedVar`]'s payload (#837). Made by
/// [`CpsExprKind::linked_var`], which refuses one without scopes (C4); its
/// fields are public, so the constructor, not the type, holds C4.
#[derive(Debug, Trace)]
pub struct LinkedRef {
    /// The spelling, for an error and the display; never resolved.
    pub name: Symbol,
    /// The reference's scopes: never empty.
    pub scopes: ScopeSet,
    /// The binding record the reference reads.
    pub link: BindingLink,
}

/// Traced wherever its node is: each is held by the node
/// [`CpsExprKind::linked_var`] made and by that node's clones, and the
/// visitor walks a node once however many paths reach it.
impl crate::heap::trace::TraceThroughRc for LinkedRef {}

/// A [`CpsExprKind::LinkedSet`]'s payload (#837). Made by
/// [`CpsExprKind::linked_set`], which refuses one without scopes (C4); its
/// fields are public, so the constructor, not the type, holds C4.
#[derive(Debug, Trace)]
pub struct LinkedAssign {
    /// The spelling, for an error and the display; never resolved.
    pub var: Symbol,
    /// The assignment's scopes: never empty.
    pub scopes: ScopeSet,
    /// The value to store: trivial.
    pub value: Rc<CpsExpr>,
    /// What to do after the store.
    pub cont: Rc<CpsExpr>,
    /// The binding record the assignment writes.
    pub link: BindingLink,
}

/// Traced wherever its node is, as [`LinkedRef`] is.
impl crate::heap::trace::TraceThroughRc for LinkedAssign {}

/// A lambda's shape (#989, plan D6): everything a closure of it has but its
/// environment. The CPS transform makes one per `CpsExprKind::Lambda` node,
/// and every closure of that lambda shares it, so making a closure copies
/// nothing out of the node: a closure is its shape's `Rc` and its frame's,
/// in a host payload slab entry (#990), and its heap slot.
/// Traced wherever it is reached, from the node or from a closure: `body`
/// goes to core's `walks::expr_literals`, which walks it once however many
/// closures share it. Not `Clone`: the shape is shared, never copied.
#[derive(Debug, Trace)]
pub struct LambdaShape {
    /// Regular parameters.
    #[trace(skip, reason = "names and scope ids")]
    pub params: Vec<CpsParam>,
    /// Variadic parameter, if any.
    #[trace(skip, reason = "a name and scope ids")]
    pub variadic: Option<CpsParam>,
    /// Continuation parameter (always present in CPS).
    pub cont_param: ContVar,
    /// Body in CPS form.
    pub body: Rc<CpsExpr>,
    /// The scopes a parameter written in source stands in — see
    /// [`CoreExprKind::Lambda`]'s field of the same name. Empty when the
    /// parameters carry their own scopes instead.
    ///
    /// [`CoreExprKind::Lambda`]: crate::core_expr::CoreExprKind::Lambda
    #[trace(skip, reason = "scope ids")]
    pub binding_scopes: Rc<crate::ScopeSet>,
    /// What the shape is charged as external bytes, once a closure of it, or
    /// of a lambda around it, has been made (#1354).
    #[trace(skip, reason = "a byte count")]
    pub charge: ShapeCharge,
}

/// A [`LambdaShape`]'s charge as external bytes (#1354), empty when the CPS
/// transform makes the shape, and given back when the shape drops.
#[derive(Debug, Default)]
pub struct ShapeCharge(OnceCell<CodeCharge>);

impl LambdaShape {
    /// Charge the shape's code to `heap` as external bytes, unless it has
    /// been: at the making of its first closure, which is what can keep it
    /// past its form. Each lambda inside it is charged with it, on its own
    /// account, so that one whose closure outlives this shape stays charged
    /// for itself alone.
    #[inline]
    pub(crate) fn charge_code(&self, heap: &Heap) {
        if self.charge.0.get().is_none() {
            self.charge_with_inner(heap);
        }
    }

    #[cold]
    fn charge_with_inner(&self, heap: &Heap) {
        let mut shapes = vec![self];
        while let Some(shape) = shapes.pop() {
            shape.charge.0.get_or_init(|| {
                let bytes = shape.own_bytes(&mut shapes);
                CodeCharge::new(heap, bytes)
            });
        }
    }

    /// The bytes of the shape and of its body's nodes, without the lambdas
    /// inside it, which are added to `inner`. A loop, since a body is as
    /// deep as its code (#617). The CPS transform shares no node, so each is
    /// met once. The names it makes, a continuation's and what that takes,
    /// are counted where they are bound; a program's are not, as a frame's
    /// are not (`Environment::frame_bytes`), nor is what a node's location
    /// names.
    fn own_bytes<'a>(&'a self, inner: &mut Vec<&'a LambdaShape>) -> usize {
        let param_bytes = |param: &CpsParam| param.scopes.heap_bytes();
        let made = |name: &Symbol| RC_COUNTS + name.len();
        let mut bytes = RC_COUNTS
            + size_of::<LambdaShape>()
            + self.params.capacity() * size_of::<CpsParam>()
            + self.params.iter().map(param_bytes).sum::<usize>()
            + self.variadic.as_ref().map_or(0, param_bytes)
            + made(&self.cont_param);
        let mut nodes = vec![&self.body];
        let mut in_place: Vec<&CpsExpr> = Vec::new();
        loop {
            let node = if let Some(node) = in_place.pop() {
                node
            } else if let Some(node) = nodes.pop() {
                bytes += RC_COUNTS + size_of::<CpsExpr>();
                node
            } else {
                return bytes;
            };
            match &node.kind {
                CpsExprKind::Literal(_) | CpsExprKind::ContRef(_) => {}
                CpsExprKind::Var { name: _, scopes } => bytes += scopes.heap_bytes(),
                CpsExprKind::Lambda(shape) => inner.push(shape),
                CpsExprKind::LetVal {
                    name: _,
                    value,
                    body,
                } => nodes.extend([value, body]),
                CpsExprKind::LetCont {
                    name,
                    param,
                    cont_body,
                    body,
                } => {
                    bytes += made(name) + param.as_ref().map_or(0, made);
                    nodes.extend([cont_body, body]);
                }
                CpsExprKind::App {
                    func,
                    args,
                    cont: _,
                }
                | CpsExprKind::Apply {
                    func,
                    args,
                    cont: _,
                } => {
                    bytes += args.capacity() * size_of::<CpsExpr>();
                    nodes.push(func);
                    in_place.extend(args);
                }
                CpsExprKind::Continue { cont: _, value } | CpsExprKind::Halt(value) => {
                    nodes.push(value)
                }
                CpsExprKind::If {
                    test,
                    consequent,
                    alternate,
                } => nodes.extend([test, consequent, alternate]),
                CpsExprKind::Set {
                    var: _,
                    scopes,
                    value,
                    cont,
                }
                | CpsExprKind::Define {
                    name: _,
                    scopes,
                    visible_by_name: _,
                    value,
                    cont,
                } => {
                    bytes += scopes.heap_bytes();
                    nodes.extend([value, cont]);
                }
                CpsExprKind::PrimOp {
                    op: _,
                    args,
                    cont: _,
                } => {
                    bytes += args.capacity() * size_of::<CpsExpr>();
                    in_place.extend(args);
                }
                CpsExprKind::LinkedVar(linked) => {
                    bytes += RC_COUNTS + size_of::<LinkedRef>() + linked.scopes.heap_bytes()
                }
                CpsExprKind::LinkedSet(linked) => {
                    bytes += RC_COUNTS + size_of::<LinkedAssign>() + linked.scopes.heap_bytes();
                    nodes.extend([&linked.value, &linked.cont]);
                }
            }
        }
    }
}

/// Traced wherever it is reached: from its node and from every closure of
/// it, the exception `TraceThroughRc`'s doc records. Its one traced field is
/// `body`, an `Rc<CpsExpr>`, which the visitor memoizes by address; a traced
/// field the visitor does not memoize would be walked once for each live
/// closure, and needs a memo of the shape's own first.
impl crate::heap::trace::TraceThroughRc for LambdaShape {}

/// A parameter in CPS lambda
#[derive(Debug, Clone)]
pub struct CpsParam {
    pub name: Symbol,
    pub scopes: ScopeSet,
}

impl CpsParam {
    pub fn simple(name: impl Into<Symbol>) -> Self {
        Self {
            name: name.into(),
            scopes: ScopeSet::new(),
        }
    }

    pub fn with_scopes(name: impl Into<Symbol>, scopes: ScopeSet) -> Self {
        Self {
            name: name.into(),
            scopes,
        }
    }
}

/// Primitive operations in CPS
///
/// These are operations that are known to not capture continuations,
/// so they can be compiled more efficiently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpsPrimitive {
    // Arithmetic
    Add,
    Sub,
    Mul,
    Div,
    Quotient,
    Remainder,
    Modulo,

    // Comparison
    NumEq,
    Lt,
    Gt,
    Lte,
    Gte,

    // List operations
    Cons,
    Car,
    Cdr,
    List,

    // Type predicates
    IsNull,
    IsPair,
    IsNumber,
    IsBoolean,
    IsString,
    IsSymbol,
    IsProcedure,
    IsContinuation,

    // Equality
    Eq,
    Eqv,
    Equal,

    // Vector operations
    MakeVector,
    VectorRef,
    VectorSet,
    VectorLength,

    // String operations
    MakeString,
    StringRef,
    StringLength,

    // I/O (simple, non-continuation-capturing)
    Display,
    Newline,

    // Continuation predicates
    IsPromptTag,
}

impl CpsPrimitive {
    /// Get the pre-computed qualified name for registry lookup.
    ///
    /// All CPS primitives are from "scheme.base", so the qualified name
    /// is always "scheme.base/<name>". Returns `&'static str` — zero allocation.
    ///
    /// Returns `None` for primitives that are handled specially (IsContinuation,
    /// IsPromptTag) and don't go through the registry.
    pub fn qualified_name(&self) -> Option<&'static str> {
        match self {
            CpsPrimitive::Add => Some("scheme.base/+"),
            CpsPrimitive::Sub => Some("scheme.base/-"),
            CpsPrimitive::Mul => Some("scheme.base/*"),
            CpsPrimitive::Div => Some("scheme.base//"),
            CpsPrimitive::Quotient => Some("scheme.base/quotient"),
            CpsPrimitive::Remainder => Some("scheme.base/remainder"),
            CpsPrimitive::Modulo => Some("scheme.base/modulo"),
            CpsPrimitive::NumEq => Some("scheme.base/="),
            CpsPrimitive::Lt => Some("scheme.base/<"),
            CpsPrimitive::Gt => Some("scheme.base/>"),
            CpsPrimitive::Lte => Some("scheme.base/<="),
            CpsPrimitive::Gte => Some("scheme.base/>="),
            CpsPrimitive::Cons => Some("scheme.base/cons"),
            CpsPrimitive::Car => Some("scheme.base/car"),
            CpsPrimitive::Cdr => Some("scheme.base/cdr"),
            CpsPrimitive::List => Some("scheme.base/list"),
            CpsPrimitive::IsNull => Some("scheme.base/null?"),
            CpsPrimitive::IsPair => Some("scheme.base/pair?"),
            CpsPrimitive::IsNumber => Some("scheme.base/number?"),
            CpsPrimitive::IsBoolean => Some("scheme.base/boolean?"),
            CpsPrimitive::IsString => Some("scheme.base/string?"),
            CpsPrimitive::IsSymbol => Some("scheme.base/symbol?"),
            CpsPrimitive::IsProcedure => Some("scheme.base/procedure?"),
            CpsPrimitive::Eq => Some("scheme.base/eq?"),
            CpsPrimitive::Eqv => Some("scheme.base/eqv?"),
            CpsPrimitive::Equal => Some("scheme.base/equal?"),
            CpsPrimitive::MakeVector => Some("scheme.base/make-vector"),
            CpsPrimitive::VectorRef => Some("scheme.base/vector-ref"),
            CpsPrimitive::VectorSet => Some("scheme.base/vector-set!"),
            CpsPrimitive::VectorLength => Some("scheme.base/vector-length"),
            CpsPrimitive::MakeString => Some("scheme.base/make-string"),
            CpsPrimitive::StringRef => Some("scheme.base/string-ref"),
            CpsPrimitive::StringLength => Some("scheme.base/string-length"),
            CpsPrimitive::Display => Some("scheme.base/display"),
            CpsPrimitive::Newline => Some("scheme.base/newline"),
            // Special-cased primitives handled before registry lookup
            CpsPrimitive::IsContinuation | CpsPrimitive::IsPromptTag => None,
        }
    }
}

impl CpsExprKind {
    /// A reference read by name: a bare symbol's, a scoped one's that no
    /// early binding linked, or a temporary of the transform's.
    pub fn var(name: Symbol, scopes: ScopeSet) -> Self {
        CpsExprKind::Var { name, scopes }
    }

    /// A reference that reads `link`'s record when it has one (#837): a
    /// [`LinkedVar`](CpsExprKind::LinkedVar), else a `Var`.
    ///
    /// # Panics
    ///
    /// Where `link` is `Some` and `scopes` is empty, in every build: a link
    /// is made only for a macro-introduced reference, which carries its
    /// expansion's scope, so one without them is a desugarer's defect (C4).
    pub fn linked_var(name: Symbol, scopes: ScopeSet, link: Option<BindingLink>) -> Self {
        match link {
            None => CpsExprKind::Var { name, scopes },
            Some(link) => {
                assert!(
                    !scopes.is_empty(),
                    "a linked reference without scopes: {name} (#837)"
                );
                CpsExprKind::LinkedVar(Rc::new(LinkedRef { name, scopes, link }))
            }
        }
    }

    /// An assignment that writes `link`'s record when it has one (#837): a
    /// [`LinkedSet`](CpsExprKind::LinkedSet), else a `Set`.
    ///
    /// # Panics
    ///
    /// As [`linked_var`](Self::linked_var)'s.
    pub fn linked_set(
        var: Symbol,
        scopes: ScopeSet,
        value: Rc<CpsExpr>,
        cont: Rc<CpsExpr>,
        link: Option<BindingLink>,
    ) -> Self {
        match link {
            None => CpsExprKind::Set {
                var,
                scopes,
                value,
                cont,
            },
            Some(link) => {
                assert!(
                    !scopes.is_empty(),
                    "a linked assignment without scopes: {var} (#837)"
                );
                CpsExprKind::LinkedSet(Rc::new(LinkedAssign {
                    var,
                    scopes,
                    value,
                    cont,
                    link,
                }))
            }
        }
    }

    /// The record a linked reference or assignment reads or writes (#837),
    /// and `None` for every other node.
    pub fn link(&self) -> Option<BindingLink> {
        match self {
            CpsExprKind::LinkedVar(linked) => Some(linked.link),
            CpsExprKind::LinkedSet(linked) => Some(linked.link),
            _ => None,
        }
    }

    /// Whether this node has subexpressions: a walk of the tree goes deeper
    /// from it, and grows its stack to (#617).
    pub fn is_nested(&self) -> bool {
        !matches!(
            self,
            CpsExprKind::Literal(_)
                | CpsExprKind::Var { .. }
                | CpsExprKind::LinkedVar(_)
                | CpsExprKind::ContRef(_)
        )
    }

    /// Check if this is a trivial expression (no control effects)
    pub fn is_trivial(&self) -> bool {
        matches!(
            self,
            CpsExprKind::Literal(_)
                | CpsExprKind::Var { .. }
                | CpsExprKind::LinkedVar(_)
                | CpsExprKind::ContRef(_)
                | CpsExprKind::Lambda(_)
        )
    }

    /// Get a human-readable description of the expression type
    pub fn expr_kind(&self) -> &'static str {
        match self {
            CpsExprKind::Literal(_) => "literal",
            CpsExprKind::Var { .. } | CpsExprKind::LinkedVar(_) => "var",
            CpsExprKind::ContRef(_) => "cont-ref",
            CpsExprKind::Lambda(_) => "lambda",
            CpsExprKind::LetVal { .. } => "let-val",
            CpsExprKind::LetCont { .. } => "let-cont",
            CpsExprKind::App { .. } => "app",
            CpsExprKind::Apply { .. } => "apply",
            CpsExprKind::Continue { .. } => "continue",
            CpsExprKind::If { .. } => "if",
            CpsExprKind::Set { .. } | CpsExprKind::LinkedSet(_) => "set!",
            CpsExprKind::Define { .. } => "define",
            CpsExprKind::PrimOp { .. } => "prim-op",
            CpsExprKind::Halt(_) => "halt",
        }
    }
}

impl std::fmt::Display for CpsExprKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CpsExprKind::Literal(v) => write!(f, "{}", v),
            CpsExprKind::Var { name, scopes } => {
                if scopes.is_empty() {
                    write!(f, "{}", name)
                } else {
                    write!(f, "{}@{}", name, scopes)
                }
            }
            CpsExprKind::LinkedVar(linked) => {
                write!(f, "{}@{}@linked", linked.name, linked.scopes)
            }
            CpsExprKind::ContRef(k) => write!(f, "#{}", k),
            CpsExprKind::Lambda(shape) => {
                let LambdaShape {
                    params,
                    variadic,
                    cont_param,
                    body,
                    binding_scopes: _,
                    charge: _,
                } = &**shape;
                write!(f, "(λ (")?;
                for (i, p) in params.iter().enumerate() {
                    if i > 0 {
                        write!(f, " ")?;
                    }
                    write!(f, "{}", p.name)?;
                }
                if let Some(rest) = variadic {
                    if !params.is_empty() {
                        write!(f, " ")?;
                    }
                    write!(f, ". {}", rest.name)?;
                }
                write!(f, ") #{} {})", cont_param, body)
            }
            CpsExprKind::LetVal { name, value, body } => {
                write!(f, "(let-val ({} {}) {})", name, value, body)
            }
            CpsExprKind::LetCont {
                name,
                param,
                cont_body,
                body,
            } => {
                write!(
                    f,
                    "(let-cont (({} {}) {}) {})",
                    name,
                    param.as_deref().unwrap_or("_"),
                    cont_body,
                    body
                )
            }
            CpsExprKind::App { func, args, cont } => {
                write!(f, "({}", func)?;
                for arg in args {
                    write!(f, " {}", arg)?;
                }
                write!(f, " #{})", cont)
            }
            CpsExprKind::Apply { func, args, cont } => {
                write!(f, "(apply {}", func)?;
                for arg in args {
                    write!(f, " {}", arg)?;
                }
                write!(f, " #{})", cont)
            }
            CpsExprKind::Continue { cont, value } => {
                write!(f, "(#{} {})", cont, value)
            }
            CpsExprKind::If {
                test,
                consequent,
                alternate,
            } => {
                write!(f, "(if {} {} {})", test, consequent, alternate)
            }
            CpsExprKind::Set {
                var, value, cont, ..
            } => {
                write!(f, "(set! {} {} {})", var, value, cont)
            }
            CpsExprKind::LinkedSet(linked) => {
                write!(
                    f,
                    "(set! {}@linked {} {})",
                    linked.var, linked.value, linked.cont
                )
            }
            CpsExprKind::Define {
                name, value, cont, ..
            } => {
                write!(f, "(define {} {} {})", name, value, cont)
            }
            CpsExprKind::PrimOp { op, args, cont } => {
                write!(f, "({:?}", op)?;
                for arg in args {
                    write!(f, " {}", arg)?;
                }
                write!(f, " #{})", cont)
            }
            CpsExprKind::Halt(v) => write!(f, "(halt {})", v),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As `CoreExpr`'s: a tree far deeper than a 256 KiB stack drops (#617).
    #[test]
    fn a_tree_deeper_than_the_stack_drops() {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                let mut nested = CpsExpr::new(CpsExprKind::Literal(TaggedValue::fixnum(0)));
                for _ in 0..100_000 {
                    nested = CpsExpr::new(CpsExprKind::Halt(Rc::new(nested)));
                }
                drop(nested);
            })
            .expect("spawn")
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    }

    /// A link leaves the node its size (#837, §5.1's check): `LinkedVar`
    /// and `LinkedSet` each hold one `Rc` (8 B) of their payload, so the
    /// 8 B slot the design held in reserve is not needed. Since #989
    /// `Lambda` holds one `Rc` of its shape too and is no longer the largest
    /// variant; `Define` is. Measured before #837's variants: 112 and 168;
    /// before #989, with `Lambda` the largest: 112 and 168.
    #[test]
    fn a_link_leaves_the_node_its_size() {
        assert_eq!(std::mem::size_of::<BindingLink>(), 8);
        assert_eq!(std::mem::size_of::<Rc<LinkedRef>>(), 8);
        assert_eq!(std::mem::size_of::<Rc<LinkedAssign>>(), 8);
        assert_eq!(std::mem::size_of::<Rc<LambdaShape>>(), 8);
        assert_eq!(std::mem::size_of::<CpsExprKind>(), 72);
        assert_eq!(std::mem::size_of::<CpsExpr>(), 128);
    }

    /// A lambda body far deeper than a 256 KiB stack drops from a bare
    /// shape (#989): the last `Rc<LambdaShape>` to go drops its body, a
    /// `CpsExpr` that checks its own stack room, so the shape adds one
    /// level between checks and no unchecked recursion.
    #[test]
    fn a_deep_lambda_body_drops_from_its_shape() {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                let shape = |body: CpsExpr| {
                    Rc::new(LambdaShape {
                        params: vec![CpsParam::simple("x")],
                        variadic: None,
                        cont_param: Rc::from("k"),
                        body: Rc::new(body),
                        binding_scopes: Rc::new(ScopeSet::new()),
                        charge: Default::default(),
                    })
                };
                let mut nested = CpsExpr::new(CpsExprKind::Literal(TaggedValue::fixnum(0)));
                for _ in 0..100_000 {
                    nested = CpsExpr::new(CpsExprKind::Lambda(shape(nested)));
                }
                let outermost = match &nested.kind {
                    CpsExprKind::Lambda(shape) => Rc::clone(shape),
                    _ => unreachable!(),
                };
                drop(nested);
                assert_eq!(Rc::strong_count(&outermost), 1);
                drop(outermost);
            })
            .expect("spawn")
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    }

    /// A linked node displays its link, and one without scopes is refused
    /// in every build (C4).
    #[test]
    fn a_linked_node_displays_and_needs_scopes() {
        use crate::binding_record::{BindingCell, Record};
        let heap = crate::heap::Heap::new();
        let cell = BindingCell::free(&heap, TaggedValue::fixnum(1));
        let link = BindingLink::new(Record::new(&heap, cell));
        let scopes = ScopeSet::from_iter([crate::scope::ScopeId(3)]);
        let var = CpsExprKind::linked_var("f".into(), scopes.clone(), Some(link));
        assert_eq!(var.to_string(), format!("f@{scopes}@linked"));
        assert_eq!(var.link(), Some(link));
        let unlinked = CpsExprKind::linked_var("f".into(), scopes.clone(), None);
        assert!(matches!(unlinked, CpsExprKind::Var { .. }), "{unlinked:?}");
        let set = CpsExprKind::linked_set(
            "f".into(),
            scopes,
            CpsExpr::rc(CpsExprKind::Literal(TaggedValue::fixnum(2))),
            CpsExpr::rc(CpsExprKind::Literal(TaggedValue::UNSPECIFIED)),
            Some(link),
        );
        assert!(set.to_string().starts_with("(set! f@linked 2 "), "{set}");
        assert_eq!(set.link(), Some(link));
        let unscoped = std::panic::catch_unwind(|| {
            CpsExprKind::linked_var("f".into(), ScopeSet::new(), Some(link))
        });
        assert!(unscoped.is_err(), "a linked reference needs scopes");
        let unscoped = std::panic::catch_unwind(|| {
            CpsExprKind::linked_set(
                "f".into(),
                ScopeSet::new(),
                CpsExpr::rc(CpsExprKind::Literal(TaggedValue::fixnum(2))),
                CpsExpr::rc(CpsExprKind::Literal(TaggedValue::UNSPECIFIED)),
                Some(link),
            )
        });
        assert!(unscoped.is_err(), "a linked assignment needs scopes");
    }

    #[test]
    fn test_cps_expr_is_trivial() {
        let lit = CpsExpr::new(CpsExprKind::Literal(TaggedValue::fixnum(42)));
        assert!(lit.is_trivial());

        let var = CpsExpr::new(CpsExprKind::var("x".into(), ScopeSet::new()));
        assert!(var.is_trivial());

        let cont_ref = CpsExpr::new(CpsExprKind::ContRef("k".into()));
        assert!(cont_ref.is_trivial());

        let app = CpsExpr::new(CpsExprKind::App {
            func: CpsExpr::rc(CpsExprKind::var("f".into(), ScopeSet::new())),
            args: vec![],
            cont: "k".into(),
        });
        assert!(!app.is_trivial());
    }
}
