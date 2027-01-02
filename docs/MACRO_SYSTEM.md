# Patina Macro System Architecture

**Last Updated:** 2025-12-13

This document provides a comprehensive overview of Patina's hygienic macro system, designed to help developers understand the implementation and prepare for future `syntax-case` support.

---

## Table of Contents

1. [Overview](#overview)
2. [Architecture](#architecture)
3. [Key Data Structures](#key-data-structures)
4. [Hygiene Mechanism](#hygiene-mechanism)
5. [Pattern Matching](#pattern-matching)
6. [Template Expansion](#template-expansion)
7. [Ellipsis Handling](#ellipsis-handling)
8. [Integration with Evaluator](#integration-with-evaluator)
9. [Debug Infrastructure](#debug-infrastructure)
10. [Future: syntax-case](#future-syntax-case)
11. [References](#references)

---

## Overview

Patina implements R7RS `syntax-rules` with full hygienic macro expansion using **scope sets**, as Racket does (Matthew Flatt, "Binding as Sets of Scopes", 2016). The rule that says which binding a reference means is not Racket's: it is the one of psyntax, asked of scope sets ([Core Concept](#core-concept), #1447).

### Feature Status

| Feature | Status |
|---------|--------|
| Basic pattern matching | ✅ Working |
| Pattern variables | ✅ Working |
| Literals (including `_`) | ✅ Working |
| Ellipsis (`...`) | ✅ Working |
| Nested ellipsis (`... ...`) | ✅ Working |
| Ellipsis escaping `(... template)` | ✅ Working |
| Macro-generating macros | ✅ Working |
| Hygienic renaming | ✅ Working |
| `let-syntax` / `letrec-syntax` | ✅ Working |
| SRFI 188 splicing local syntax | ✅ Working; also used by the R6RS facade |
| Custom ellipsis identifier | ✅ Working |

### Design Principles

1. **Scope-set hygiene** - No alpha-renaming; discrimination via scope sets
2. **Compiled macros** - Patterns and templates are compiled once, executed many times
3. **PVREF encoding** - O(1) pattern variable binding and lookup
4. **Gauche-inspired matching** - `num_following` optimization eliminates backtracking

---

## Architecture

### Crate Structure

```
crates/patina-macros/
├── src/
│   ├── lib.rs                    # Public API, MacroExpander trait
│   └── macro_expander/
│       ├── mod.rs                # Module exports
│       ├── interface.rs          # expand_macro() entry point
│       ├── compiler.rs           # Pattern/template compilation
│       ├── matcher.rs            # Pattern matching engine
│       ├── expander.rs           # Template expansion engine
│       ├── pattern.rs            # Pattern type (re-export from runtime)
│       ├── template.rs           # Template type (re-export from runtime)
│       └── utils.rs              # Shared utilities
```

### Shared Types (in patina-core)

Core types are defined in `patina-core` for cross-crate sharing, and
`patina-runtime` re-exports them (`pub use patina_core::*`):

```
crates/patina-core/src/
├── compiled_macro.rs   # CompiledMacro, Pattern, Template, Identifier
├── pvref.rs            # PVRef, MatchEnv, MatchValue
├── scope.rs            # ScopeId, ScopeSet
└── heap/
    ├── block_identifiers.rs # a syntax identifier, in the collector's blocks
    └── scope_sets.rs   # the heap's scope-set table, which holds its sets (#788)
```

### Processing Pipeline

```
Source: (define-syntax my-macro (syntax-rules (lit) ...))
                            ↓
                    [Compiler] compile_syntax_rules()
                            ↓
      a macro object: CompiledMacro { rules, ... } + its literals
                            ↓
                    Bound in the environment
                            ↓
Use: (my-macro arg1 arg2)
                            ↓
                    [Desugarer] detects macro, calls expand_macro()
                            ↓
                    [Interface] expand_macro_with_hygiene()
                            ↓
        ┌───────────────────┴───────────────────┐
        ↓                                       ↓
[Flip scope on INPUT]                   [Try each clause]
                                               ↓
                                        [Matcher] match_pattern()
                                               ↓
                                        MatchEnv with bindings
                                               ↓
                                        [Expander] expand()
                                               ↓
                                        Raw expansion result
        ↓                                       ↓
        └───────────────────┬───────────────────┘
                            ↓
                    [Flip scope on OUTPUT]
                            ↓
                    Final hygienic expansion
```

---

## Key Data Structures

### Pattern (compiled pattern representation)

```rust
pub enum Pattern {
    Wildcard,                    // _ (matches anything)
    Literal(LiteralId),          // Exact match required: one of the
                                 // macro object's literals (#718)
    Var(PVRef),                  // Pattern variable
    List(Vec<Pattern>),          // (p1 p2 p3)
    Vector(Vec<Pattern>),        // #(p1 p2 p3)
    DottedList {                 // (p1 p2 . rest)
        patterns: Vec<Pattern>,
        tail: Box<Pattern>,
    },
    Ellipsis {                   // p ... (zero or more)
        subpattern: Box<Pattern>,
        level: usize,            // Nesting depth
        num_following: usize,    // Elements after ellipsis (Gauche optimization)
        vars: Vec<PVRef>,        // Variables in subpattern
    },
}
```

### Template (compiled template representation)

```rust
pub enum Template {
    Literal(LiteralId),          // Self-evaluating constant, likewise
    Symbol(Identifier),          // Identifier (may need renaming)
    Var(PVRef),                  // Pattern variable substitution
    List(Vec<Template>),         // (t1 t2 t3)
    Vector(Vec<Template>),       // #(t1 t2 t3)
    DottedList {                 // (t1 t2 . rest)
        templates: Vec<Template>,
        tail: Box<Template>,
    },
    Ellipsis {                   // t ... or t ... ...
        subtemplate: Box<Template>,
        level: u8,               // Ellipsis level
        nesting: u8,             // How many follow: 1 for `t ...`
        vars: Vec<PVRef>,        // Variables driving iteration
    },
}
```

### PVRef (Pattern Variable Reference)

```rust
pub struct PVRef {
    level: u8,   // Ellipsis nesting depth (0 = not in ellipsis)
    index: u16,  // Variable index within pattern
}
```

**Level semantics:**
- Level 0: Simple binding (e.g., `x` in `(foo x)`)
- Level 1: Single ellipsis (e.g., `x` in `(foo x ...)`)
- Level 2: Double ellipsis (e.g., `x` in `(foo (x ...) ...)`)

### MatchEnv (pattern matching result)

```rust
pub struct MatchEnv {
    bindings: Vec<Option<MatchValue>>,
}

pub enum MatchValue {
    Leaf(Value),              // Single binding
    Branch(Vec<MatchValue>),  // Ellipsis repetitions
}
```

**Tree structure for nested ellipsis:**
```
Pattern: ((a b ...) ...)
Input:   ((1 2 3) (4 5))

MatchEnv:
  a → Branch([Leaf(1), Leaf(4)])
  b → Branch([
        Branch([Leaf(2), Leaf(3)]),
        Branch([Leaf(5)])
      ])
```

### ScopeSet (hygiene tracking)

```rust
pub struct ScopeSet {
    scopes: SmallVec<[ScopeId; 3]>,  // sorted; spills past three
}

pub struct ScopeId(pub usize);  // fresh from a process-wide counter, never reused
```

### The identifier (hygienic identifier)

A syntax identifier is a heap object. Since #790 it holds its spelling's
interned symbol, since #788 its scope set's id in the heap's scope-set
table, which keeps each distinct set once and frees a set at the first
collection after no live identifier carries it, and since #791 its
location's id in the heap's document tables. Its payload is `Copy` and
owns nothing. Since GC stage 5c.10 the object is 32 B in the collector's
blocks (`heap/block_identifiers.rs`), read out as this structure:

```rust
IdentifierData {
    name: TaggedValue,    // its spelling's symbol: interned, but for a relinked identifier's
    scopes: ScopeSetId,   // its set's entry in the heap's ScopeSetTable; 0 is the empty set
    source: SourceId,     // its location's entry in the heap's DocumentTable; 0 is none
    written: bool,        // a name the reader wrote, with a symbol's binding behavior
    relinked: bool,       // `name` is a relinked spelling's symbol, which no table holds
}
```

No code outside `patina-core` names a `ScopeSetId`: `Heap::get_identifier_data`
lends the set, `Cx::get_identifier_data` answers an owned one, and
`alloc_identifier` takes a `ScopeSet` and interns it. The accessors answer
the name's spelling, read through its symbol, and `alloc_identifier` interns
the spelling it is given; the reader, the copies, template instantiation and
quote stripping take or answer the symbol itself, with no lookup
(`docs/GC_DESIGN.md` §9.1). A relinked identifier's spelling is bound nowhere
and interned nowhere: its name is a symbol object only the identifiers that
carry it hold, made once per spelling a relinking gives (`Cx::relinked_name`).
In quoted data it stands for the name its template wrote, which the
desugarer's table of the form answers (#887; "Data" under relinking, below).

**Provenance** (#791). An identifier's location is its own span, its
expansion chain, and, for a list's head, the list's span, its form span,
which the reader records when the list closes. Every copy a scope edit, a
substitution mark or the relinker makes takes its original's source id, so
it is located where its original is, with no write. A template's
`Template::Symbol` keeps its location off the heap, and each instantiation
interns it. The expansion's stamp is made by the output flip (#794,
`Cx::rescope_identifiers_stamped`): given the use's location and the
form's number, which the desugarer hands
`expand_macro_at_sites` as an `ExpansionStamp`, the flip copies every
identifier of the expansion, a name the reader wrote too, with the same
name, scopes and `written` flag, and makes each copy already located, its
chain extended by this expansion. So `nope`, written inside `(wrap
(define-syntax bad …))`, reports `wrap → bad`, and no second walk of the
expansion follows the flip. An expansion made without a stamp, as the body
pre-pass and `expand_macro_with_scope` make, locates nothing. A template's literal is held as a copy whose
chain is the template's, which every use extends. `Heap::source` and
`Cx::source` build the `SourceLocation` from the entry.

**Which form a location names** (#792). A list is located by its head:
`Heap::source` of a pair is `Heap::form_span` of its car. The head of each
list a template builds takes the use's location as its form span
(`Expander::at_use`, decision 16), whatever its origin, written in the
template or substituted from the use: in place for the identifier a
`Template::Symbol` was just instantiated as, and as a copy for any other
head. A list substituted whole keeps its head's, so `(wrap (car 5))`
reports `(car 5)`, and `(bad 5)` whose template is `(car x)` reports
`(bad 5)`. A use with no location leaves no form span, never the template's
own list. An expansion whose form has none, `((f))`, is located at the use
with the expansion in its chain. What has no location: a list whose head is
no identifier (`((g) 1)`, `('car 5)`, `("ab" 0)`), a vector, a string, a
list whose head heads a second list through a datum label, and quoted data
given to `eval`; a report then names an enclosing form, the call that ran
the code, or nothing, never a neighbour.

A macro object holds a set's id too (#789; `heap/block_macros.rs`):
the union of every scope its `CompiledMacro` holds off the heap
(`definition_scopes`, each `Template::Symbol`'s scopes, `inherited_identifiers`
and `foreign_expansions`), interned when the object is made, so that a
collection counts them as carried while the macro lives, and keeps the
top-level definitions an expansion of it may name (`docs/GC_DESIGN.md`
§9.10).

---

## Hygiene Mechanism

Patina uses **scope sets** for hygiene, avoiding the complexity of alpha-renaming.

### Core Concept

Each identifier carries the scopes it has come through. There are two kinds:

- a **binding form's** scope: a `lambda`, a body and a `let-syntax` make one as they are entered, and put it on the identifiers that stand in them;
- an **expansion's** scope: each use of a macro makes one, and the identifiers that come from the template get it ([below](#flip-scope-algorithm)).

They are numbered in the order they are made, and an expansion's number is odd. A scope is always put on syntax while it is the newest one of all (a debug build checks this), so the scopes of an identifier, from the smallest to the largest, say what happened to it and in which order.

A binding of its name **captures** a reference (`ScopeSet::binds`) if

1. the reference carries the binding's *newest* scope, AND
2. both carry the same *expansions'* scopes up to that one.

Of several bindings that capture a reference, the one whose newest scope is newest is what the reference means. A binding without scopes captures every reference and loses to any other one. No reference is ambiguous.

The first condition says that the reference stands inside the form that made the binding. The second says that the two were one and the same identifier when that form was entered. They were not if an expansion had already put its scope on one of them and not on the other:

```scheme
(define y 1)
(define-syntax m (syntax-rules () ((_ w) (let ((w 2)) y))))
(m y)                                   ; 1
```

The use stands for `(let ((y 2)) y)`, where the first `y` comes from the use and the second from the template. If the expansion has the scope S329 and the `let` S332, then the variable is bound at `{S332}` and the reference stands at `{S329, S332}`. It carries S332. But below that it also has S329, an expansion's, and the variable does not. So these are two names, and the reference means the `y` of the program.

This is how psyntax decides, the expander of Chez Scheme (Dybvig, Hieb and Bruggeman, 1993): an expansion's scope is its *mark*, and a binding form's its *rib*. `scope_resolve.rs` has the argument why it is right, and all lookups go through it: the desugarer's, those of the VM's renamer, and the tree-walker's at each read.

**The rule until #1447** was Racket's: a binding captures a reference if *all* its scopes are among the reference's, and the largest such set wins. In the example `{S332}` is a subset of `{S329, S332}`, so the answer was 2 (#1381, #888). And where the use passes in a name that is bound beside one of the template's with the same spelling, neither set contained the other, which was an "ambiguous reference" error (#771). Against this, Racket puts one more scope on what a use passes in, a *use-site* scope, and takes it off definitions again. Patina never had it.

### Flip-Scope Algorithm

The key insight is the **flip-scope** operation:

```
flip(id, scope) = if scope ∈ id.scopes
                  then id.scopes - {scope}
                  else id.scopes ∪ {scope}
```

**Expansion process:**

1. **Before matching:** Flip `macro_scope` on INPUT
   - Adds scope to use-site identifiers

2. **During expansion:** Template identifiers get their definition-time scopes

3. **After expansion:** Flip `macro_scope` on OUTPUT
   - Use-site identifiers: scope added then removed → unchanged
   - Introduced identifiers: scope not present then added → has macro_scope

### Example

```scheme
(define-syntax swap!
  (syntax-rules ()
    ((swap! a b)
     (let ((tmp a))
       (set! a b)
       (set! b tmp)))))

(let ((tmp 1) (x 2))
  (swap! x tmp))
```

**Hygiene in action:**
- `tmp` in template (introduced): gets `macro_scope`
- `tmp` in input (use-site): no `macro_scope`
- They are distinguished by their scope sets!

### Binding Forms and Introduced Identifiers

Racket's expander puts a binding form's scope on the form's body when it
enters the form. Patina's desugarer gets the same effect two ways, and which
one applies depends on what the reference is:

- A **symbol** written in source carries no scopes and is resolved with the
  scopes the desugarer has accumulated on the way to it (`current_scopes`),
  which include every enclosing binding form's. Nothing is added to the tree.
- An **identifier with scopes** — one a macro introduced — carries its own
  and nothing of where it now sits. On entering a `let-syntax` the desugarer
  therefore walks the body as written and adds the form's scope to every such
  identifier (`add_scope_to_scoped_identifiers`), and under `letrec-syntax`
  to the transformer forms as well. That is what tells a reference *in* the
  body from one a transformer will introduce later: chibi's `(m k)` binds `n`
  and references it from the same template, and the reference gets the
  scope; a sibling transformer's reference to `n` under `let-syntax` does not.
- An **identifier with empty scopes** is a user's symbol that passed through
  a pattern variable (the input flip gave it the expansion scope, the output
  flip took it away). It resolves like a symbol. When the template compiler
  meets one inside a transformer it compiles, it stamps the transformer's
  definition scopes on it — what a symbol written there would get — while a
  substituted identifier that already has scopes is emitted verbatim, since
  its identity is the outer expansion's and adding the inner macro's context
  would let `(let ((if …)) …)` capture a generator's `if`.

A `let-syntax` binder is bound at its own scopes plus the form's, where a
binder written in source stands in `definition_scopes`. Binding it unscoped
as well, so that any reference of that spelling could reach it, is what let a
`let-syntax ((quote …))` around a *call* capture the callee template's
`quote` (Larceny triage family 33).

**Top-level definition order (#463).** Within one top-level form, including
nested `begin` and macro-generated definitions, a variable declaration affects
expansion from its own initializer or procedure body onward. Earlier expressions
and procedure bodies keep the expansion they already received. A body is not
taken so, but read to its end first ("A body", below), for its `letrec*` scope.

`Desugarer` records pending declarations in temporary lookup environments using
the ordinary scoped resolver. Head dispatch, syntax-as-value checks, `apply`
lowering, and macro literal comparisons all see those declarations. Compiled
transformers retain the real environments, and a relinked identifier's link
names a record of the real one (`Cx::relink_link` is never asked of a
declarations view): placeholders never overwrite runtime values or imported
locations. A later `define-syntax`
or import replaces the corresponding declaration for expansion. The temporary
views are discarded on success or error; actual variable assignment remains
the runtime's job. The isolated programs in `core_syntax_bindings.rs` exercise
these cases on both backends.

**A body (§5.3.2).** A definition in a body binds over all of it, the forms before
it included, and a form does not say what it defines before it is expanded. So a
body is taken in two steps (`desugarer/body.rs`, since #889).

1. It is *read*, once and from left to right. Each form is expanded until its
   head is no macro. A form that splices is replaced by its parts: those of a
   `begin` and of a splicing form, the clause that a `cond-expand` takes, and the
   files that an `include` names. A `define` binds its name at once, and a
   `define-syntax` its keyword. The right side of the one waits, and so does an
   expression. A second definition of a name is refused (#1629): R7RS 5.3.2 calls
   it an error. One name is one spelling with one set of scopes, so the `x` that
   a macro introduces and the program's `x` are two.
2. What waits is *desugared*, in order. All that the body defines is bound by
   then, so every reference finds it.

So a procedure can use a macro that its body defines further down (#1515), and a
definition under a name of a macro's own template is found, since the expansion
that is read is the one that is desugared (#889). No macro use is expanded twice:

- A use that has been expanded stays as it is. With a macro `m` outside of the
  body, `(m a)` before the body's own `(define (m x) x)` is a use of that macro.
  A literal is compared then too, with what the body has defined up to there.
- A definition that has been read stays one, though the body may go on to define
  a macro named `define` (#1426).
- An expression is read again in the second step, since the body may have made
  its head a macro by then. If that macro makes a definition, it comes too late:
  other forms have been read without it. So this is an error, `a macro that makes
  a definition has to be defined above its use`. chibi, Gauche and Chez refuse
  such a program too.

A body that ends with a definition has an unspecified value, and one with no form
at all is an error. An expression can stand above a definition. R7RS does not
allow that, chibi takes it, and Chez does not.

**A definition in an expression** (`Desugarer::may_define_here`). `(when #t
(define x 1))` in a body is a syntax error since #885, and so is a definition in
an operand, on a right side or in a branch: a definition stands where a form of
the body does, or a part of one that splices. A library is held to the same at
its top level. chibi and Chez say so too. At the top level of a program such a
definition is one of the program, as in Gauche. That is Patina's choice
(`PRD/macro/SYNTAX_CASE_DESIGN.md`, decision 12), and it holds for what `eval` and
`load` evaluate. In an immutable environment they refuse every definition there
is, of a variable and of a keyword, wherever it stands, but for those in a body
within the form (#855).

**The scope of a body.** The parameters of a procedure and what its body defines
are bound at one scope, the form's. A name that a macro has written has the
scopes of the template and not those of the place it stands in. So the form's
scope is put on every such name in the body as the body is entered, before any of
its forms is expanded (`scope_forms`). A template that defines one name in a body
and outside of it has therefore written two names (#1508), and a macro from
outside of the body that brings a reference to the name means the one outside:

```scheme
(define-syntax define-four
  (syntax-rules ()
    ((_ name)
     (begin
       (define (k) "s")
       (define (name)
         (define-syntax k (syntax-rules () ((_) 4)))
         (k))))))
(define-four a)
(a)                                     ; 4
```

What an expansion in the body writes later does not get the scope. It has the
expansion's own, which every name written beside it has too.

To put the scope on a body is a walk through all of it, and for bodies nested in
one another that takes the square of the depth. So a body without parameters
whose forms can define nothing goes without (`may_define`).

The body of a `let-syntax` or `letrec-syntax` is read in the same way. It has a
scope of its own inside the one of the form's keywords, so it means what
`(let () ...)` in its place means: a transformer of a `letrec-syntax` does not
see what the body defines (#1421).

**The keywords of a body (#1296).** All the macros that a body defines are
compiled and bound in one environment, the body's. So the templates and the
literals of such a macro find the macro itself, and the ones that come after it.
The macros of a `letrec-syntax` find each other in the same way: they are
compiled in the environment that binds the form's keywords, and have the form's
scope (`prepare_local_syntax`). Those of a `let-syntax` must not see the keywords
(R7RS §4.3.1). They are compiled in the environment around the form, and do not
have its scope.

**Splicing local syntax (#424).** `(srfi 188)` exports
`splicing-let-syntax` and `splicing-letrec-syntax`. They share keyword binding
and transformer compilation with the ordinary forms, but in a definition
context lower to `Begin` without a new runtime body. Their variable and
syntax definitions belong to the enclosing body; only the temporary keyword
scopes are removed from definition binders, preserving any macro-introduced
identity. A body reads a splice as a part of itself, so those names are bound
before its expressions are desugared, names generated by macros defined inside
the splice included. A splice that a library's macro writes is recognized even
when the caller has not imported `(srfi 188)`, since the macro is relinked.

Private keywords remain scoped bindings in the enclosing expansion environment.
An escaping transformer retains their scopes; surrounding source does not.
Across a library boundary, `Environment::scoped_macro_binding` locates the
actual helper binding and the relinker links the mention to its record
(`RelinkTarget::ScopedKeyword`). Runtime lexical variables still follow the
ordinary lexical resolution rules.

Operand positions, `if` branches, initializers and unquotes are expression
contexts: a splicing form there has an ordinary local body. Nested lambdas
start a fresh definition context. Empty splices are accepted in definition
contexts. `(r6rs base)` and `(rnrs base)` rename the SRFI forms to `let-syntax`
and `letrec-syntax`, accepting SRFI 188's mixed-form extension; `(scheme base)`
retains R7RS-small behavior. The two `expansion/splicing-*.scm` suites pin
these boundaries on both backends.

**Spliced imports (#435).** All evaluation entry points expand with an import
handler: scripts, the shared pipeline, `eval`/`load`, and both library-loading
paths. At top level, `begin`, selected `cond-expand` bodies, `include`/`include-ci`,
and SRFI 188 splices can contain imports. The handler installs bindings before
expanding the following form, including macros that form needs. Recognition
follows the keyword binding, including renamed keywords and macro output.
Library declaration imports still use the declaration parser; a library-body
import requires the keyword to be bound explicitly.

Imports run during expansion of the enclosing form, before its runtime
expressions. A library initializer therefore runs before an earlier `display`
in the same `begin`, matching Gauche; Chibi interleaves those operations.
Imports in operands, branches, lambda bodies, or ordinary local-syntax bodies
are syntax errors. An import in quoted data or an unselected `cond-expand`
branch does nothing. Import-set modifiers (`only`, `except`, `prefix`, and
`rename`) and their operands accept both plain symbols and scoped identifiers
from macro expansion (#546). These are names in the import grammar, rather
than variable references; recognizing the enclosing `import` still follows
its binding. Modified imports retain the exporting library's shared locations.

Import callbacks preserve backend errors and the importing evaluation's dynamic
context. Collection is deferred while expansion holds unfinished datums and IR
outside the machine's roots. Executable IR is checked for unhandled imports
before compilation/CPS lowering. The reserved `expand` form has no implemented
execution semantics and now reports a syntax error on both backends, rather
than being discarded on the VM or panicking on the tree-walker.

**A macro-introduced top-level definition is private to its binding identity.**
The VM renames it to a global no source mentions, derived from its scope set,
and records that identity in the environment. A later form can resolve it at
compile time, and the desugarer sees it during literal comparison and the
check for syntax used as a value. `Environment`'s candidate walk takes the
root's identities alongside its scoped table; the tree-walker files the
introduced definition in that scoped table itself. Neither keeps it for good:
since 5c.9 (#1055) a collection drops an introduced definition once no code
links it and nothing live carries the scope of the expansion that introduced
it, which no later form could name (`docs/GC_DESIGN.md` §9.10).

A spelling a macro introduces at every expansion has one such binding per
expansion, so each walk looks through the spelling's index rather than at
every binding of it (#613, `scope_index.rs`). A binding is filed under the
newest scope of its set, and a reference is shown the bindings filed under
the scopes it carries. All that capture it are among them, since the rule asks
for the binding's newest scope among the reference's, and the rule sees them in
the same order as a scan would give them. A namespace's list of a spelling,
a host namespace's included (#835), is indexed once it holds more than eight
bindings, and a frame's once it holds more than 64: a frame the tree-walker
builds per call holds what one form binds, which does not grow with the
program's history, and a `let-values` clause of nine formals already binds
nine parameters spelled `x`, so a lower bound would build an index on every
call of it.

Since #427, neither backend exposes an introduced variable through its bare
spelling; on the VM, one a macro introduces in an expression at the top level of a
program, inside `when` or an `if` branch, only since #884. The VM's former
bare-name alias let unrelated expansions reach a binding their scopes rejected; the tree-walker's name-visible view let plain
source and bare library exports reach it. Both views are gone. Caller-supplied
definition names stay public, and source-written parameters and internal
definitions retain the name visibility their source references need.

**A keyword is private in the same way since #1448.** A `define-syntax` that a
template writes at top level, under a name of its own, is bound at the binder's
scopes on both backends (`Desugarer::define_syntax_binding`). So two uses of a
definer have two keywords, and the macros that each use defines go on using
theirs. The program reaches neither by its name, its own macro or procedure of
the name stays, and a library cannot export such a keyword by its name. A name
that the use gives is bound by name, like any that the program writes. Until
then the plain name was bound, so the last use won. If one expansion defines a
name first as a keyword and then as a variable, the variable takes the
keyword's place (`Environment::define_introduced_global`).

The identity has a third reader since #408: **definition-environment
relinking across a library.** A generated macro's template can mention a
definition its own generator introduced — `(begin (define count 0)
(define-syntax name … count …))`, the ordinary shape of a definer with
private state. Used from outside the library, that mention has to reach the
private binding. Its bare spelling does not expose it, and may belong to
a plain definition instead. The mention's own scopes select the right one, so
the relinker asks `Environment::introduced_definition` which top-level
definition they select and links *that* definition's record
(`RelinkTarget::Introduced`) — the renamed global's on the VM, and on the
tree-walker the entry of the scope set the definition is filed under. A
scoped binding in a child frame is lexical and is never relinked. The
name-only view still serves the case where the two agree. `hygiene_matrix.rs`'s
`Introducing` makers score this. The identities have to be *all* there for
it to work: the VM records them a form at a time, and until #408 kept one
per spelling per form, which lost the first of two definitions one form
introduced.

**What relinking is, since #837's second PR.** A template identifier that
means a binding the use site cannot name — the library's private variable or
keyword, a definition an expansion introduced, a splice's keyword — or a
name the use site means something else by, is *relinked* when its macro is
expanded (`Desugarer::link_definition_env_refs`). Nothing is installed in any
environment. Until that PR each such mention got an alias in the use site's
global namespace, `name.N`, a name a program could read, assign, expand and
define over to change code compiled before it; chibi and Gauche leave no
such name.

- **The target is a record.** The relinker asks the macro's own environment
  for the record of the binding the mention means (`Cx::relink_link`, the
  owner's ruling E1: the record early binding links): a namespace's slot or
  import by name, an introduced definition's, a scoped keyword's entry. The
  record is pooled in the form's literal pool, which roots it until the
  form's code holds it.
- **The form's table.** `EarlyBinding::relinked` says, for the form being
  desugared, which identifiers mean which pooled record: keyed by the scope
  of the expansion that relinked the mention (its **guard**) and then by a
  spelling. An identifier is answered by the table only if it carries the
  guard, which the expander puts on what a template introduced and on
  nothing a use site wrote, and is spelled so. The table is emptied when the
  form ends.
- **The spelling.** The expansion's occurrences of the mention are renamed
  (`rewrite_refs`; only identifiers that carry the expansion's scope, family
  35's rule) to a spelling `relink_spelling` computes: the written name, the
  id of the macro's environment and the ids of the scopes the mention
  carries. Relinking binds it nowhere and interns it nowhere, so it is no
  name to any reader (but for one shape on the VM, below); it is what tells
  a relinked identifier from the others that carry its expansion's scope,
  and only the macro's own templates write those. So the spelling is kept
  clear of every name the macro's templates write or inherited, and of the
  spellings the same expansion has already given: a template that writes
  `secret` and also, literally, the spelling `secret` would otherwise be
  given reads its own binding by the second. Two expansions of one macro
  give one mention the same spelling; the guard keeps them apart. No test
  computes a spelling: a test that needs one reads it from what a generated
  macro carries (`common::carried_spelling`), or from the scope trace.
- **One reader.** `Desugarer::resolve_reference` resolves a head, the head
  of a transformer, a value reference, a `set!` target and a `quote` head
  alike: bindings the identifier's scopes select first, as always; then the
  form's table; then the name. A relinked keyword is answered with the macro
  its record holds and expanded; a relinked reference or assignment is
  emitted as a **link** to the record under the spelling its template wrote
  (`linked_var`, `linked_set`, `LinkKind::Relinked`), which both backends
  read and write in place of any name and which never takes a fast path
  (`docs/VM_COMPILER.md` §10). A linked node's errors, `--dump` and the
  trace print the written spelling; a reference that settling gives back,
  and a definition an expansion introduces, carry the spelling relinking
  gave and print it (`undefined variable: hidden.466` on the tree-walker,
  `` unbound variable: `hidden.429 #156` `` on the VM).
- **Data.** A relinked identifier that ends up as data is the name its
  template wrote (#887). chibi and Gauche both answer so in the shapes of
  `expansion/relinked-names.scm`; where they differ is held by
  `macro_definition_env.rs`'s
  `a_templates_name_is_data_past_what_the_references_agree_on` and the tests
  after it on a record's fields and on `syntax-error`. Every step that makes
  data of syntax goes through `Desugarer::identifier_datum`, which asks the
  table and then the identifier's own symbol: `quote` (and so a `case`
  datum, and what a macro quotes), a self-evaluating vector, a quasiquote's
  template, and, for their names, a `cond-expand` requirement, an import set
  and what `syntax-error` prints. A name is relinked twice where one library
  runs another's definer and a third place uses a macro the definer made
  there. Each entry has the spelling the template then had, so
  `Desugarer::written_spelling` goes from one to the one an earlier
  expansion made, back to the name first written, and a macro object carries
  them all. The private name
  a generated macro has for its ellipsis can be data as well: a template
  that escapes it, `(dots dots)`, holds the identifier itself, not a new one
  of its name (`compiler/template.rs`). Until #887 a relinked identifier
  was as data the spelling relinking gave it, interned, so no `case` datum
  and no feature name of a private name matched. A debug assertion in
  `Heap::identifier_datum` holds that no identifier marked as relinked is
  asked past the table; one made anew of such a spelling has no mark, and
  nothing would tell it. Two identifiers of one written name are then one
  symbol, a library's and the program's among them. `define-record-type`
  found a field by its symbol, so a field that a library's template adds and
  one that the program names alike would have been one field. It asks for
  the place of the field's identifier instead (`lib/scheme/base/records.scm`),
  which `%identifier-position` answers, a keyword that only
  `(patina internal syntax)` exports: of the fields with the identifier's
  name as data, the one with its scopes. Where none has them, as where a
  library writes a constructor's field in one macro and the field in the
  next, it is one with its spelling, which is how a field was found until
  #887. Of fields that are still alike, one that is another of the
  constructor's identifiers comes last, and before it one from outside the
  macro that wrote the identifier, as the program's own is. Some error messages
  still show the spelling (`Duplicate parameter 'secret.428' in lambda`).
- **A binder of a relinked spelling is bound at its scopes.** A template's
  own `let`, parameter or internal `define` of the name is renamed with its
  references and binds as any scoped binder does, selected before the table
  is asked. So does a top-level `define-syntax` (`define_syntax_binding`):
  a keyword an expansion introduces under its library's private spelling is
  that expansion's own, as one of any other name is since #1448.
  Two runs of one definer keep two keywords, and a macro generated before a
  definer runs expands the library's keyword, not the definer's: Gauche's
  answers, where chibi's top-level `define-syntax` lands on the library's
  keyword, and until that PR Patina's bound the alias's slot by name, so in
  both a generated macro expanded the newest definition. Nothing is bound
  by name under a relinked spelling: a debug assertion and the scope trace's
  `RELINK` records hold it. (Until #885 the VM bound a definition so that a
  template placed in an expression of a procedure's body. It is refused now.)
- **Settling.** A reference that stands above a definition which its own
  expansion produces at top level is answered by the table, since nothing
  selects it yet, and so is emitted as a link to the library's binding.
  `settle_early_bindings` takes the link back at the form's end, as it does
  an early one, and gives the node the spelling the definition has. In a body
  the definition is bound before any reference is desugared, and its scopes
  select it, so there is nothing to take back (#889).
- **Across forms.** A relinked identifier reaches a later form only in a
  macro object's literals: a generated macro's template or pattern. When
  such a macro is compiled, the table's entries for the relinked
  identifiers among its literals go into the macro object
  (`relinks_carried_by`; guard, spelling, written name and record, held in
  the object's host payload, `MacroPayload.relinks`, since 4g.8, #1026),
  and each later expansion of it puts them back
  into its form's table before matching (`put_back_carried`). A mention the
  macro carries is not relinked again by its name.
- **The literal matcher** asks the table before any name
  (`patina_macros::RelinkedNames`, "Literal Matching" below).

`expansion/relinked-names.scm` is the scoreboard of these shapes, scored by
Gauche through the oracle lane and by chibi by hand.

**Open after that PR, and repaired since:** that the markers of a
quasiquote were recognised by the name their template
wrote and not by their binding (#778); that a binder
a use passes in captured the template's own reference to that name at top level
(#888), with #1447; that a top-level `define-syntax` of a name that was *not*
relinked was bound by name (#890, #269's remaining half), with #1448; and that a
definition which an expansion produces into a body did not shadow the library's
private keyword of its name (#889), by the order in which a body is read.

**A template's reference to a name the use site imported is bound when it is
expanded** (#438). Where the use site and the definition site reach one
binding by a name, relinking has nothing to correct — but leaving the
reference as the bare name leaves it to be looked up when it *runs*, and a
program may by then have defined the spelling itself: `define` over an import
gives the importer a binding of its own, and the template's `count`, or `car`,
followed the name to it. So such a reference is **linked** (#837): it keeps
its spelling and its scopes and carries the binding record the macro's
environment finds for the name (`Cx::early_link`, the owner's ruling E1),
which both backends read and write in place of the spelling — the VM through
a pinned link-table entry, the tree-walker through the record its `CpsExpr`
carries. Nothing is minted. Until 4b.10 the reference was renamed to an
alias, `name.N`, a second record over the import's cell in a slot of the use
site's namespace: a name a program could read, and define to change code
compiled before it, where chibi and Gauche leave no name
(`expansion/template-references.scm`'s last two rows).

**The rule is: a name that a library's macro writes is looked up in that
library** (#1598, #1604; `Desugarer::written_in`, `Desugarer::library_link`),
whatever the place of the use has under the spelling. Two things follow that
"the use site imported it" missed until 2026-12-31:

- A name that the library does **not** bind is unbound, at a read and at a
  `set!`, though the program, a library that uses the macro or a namespace of
  `environment` has a variable, a procedure or a keyword of that name. The
  reference is linked to a record that holds nothing (`Cx::unbound_link`). So
  is `import`, which no library binds: a library's macro takes it from its use.
- A macro that a library's macro **made** in the program goes on meaning what
  the library binds, also where the program defines the name between making the
  macro and using it. By then the program's binding is another one, so what the
  use site has says nothing about what the template meant.

The library is that of the **oldest** expansion of another library's macro
among the identifier's scopes. An expansion takes its scope off again from what
it was handed, so what carries the scope was in the template; and a younger one
on the same identifier belongs to a macro that the older one generated, in a
third library. A name that the program hands in carries none, and is looked up
in the program. `expansion/names-of-another-library.scm` has the rows.

**Where** matters more than it looks. Relinking only records that the
expansion came from another program or library; the reference is linked where
the desugarer *emits a reference or an assignment* (`Desugarer::early_bound`), not
in the expansion's syntax where relinking renames. A first
version did it in the syntax, and an identifier there is not yet known to be a
reference: it was a `case` datum, a `let` binder, a `define` target, data
handed to a quoting macro and `cond-expand`'s `not` — five silent wrong
answers, pinned in `expansion/imported-names-in-templates.scm`. One decision
cannot be made even at emission — the same expansion also introducing a
definition of the name, which is in no environment until it runs — and is
taken back at the end of the top-level form (`settle_early_bindings`), which
clears the link and leaves the reference to its spelling. With
`PATINA_SCOPE_TRACE` set, a linked reference shows a desugar-time
`RESOLVE … via=early-link` record, after the desugarer's own resolution of it
(`via=byname`), and neither backend resolves it after. A reference settling
takes back shows the same record and then the backend's own (`phase=compile`
on the VM, `phase=run` on the tree-walker), which finds the introduced
definition. For a name the library does not bind the record says
`via=nowhere`.

A macro of the use site's own is not bound early (chibi and Gauche disagree
there). No name is left out for its spelling. Five were, listed in
`patina_core::by_spelling`, because some part of Patina recognised them from
the *reference* itself and renaming one changed what the program did; each
recogniser learned to ask what the name is bound to — `apply` (#443), both
spellings of `call/cc` (#441), and `call-with-values` and `dynamic-wind`,
whose instruction sequence on the VM now runs behind a guard (#442) — and the
list went with the last.

The identity is needed because `alpha_rename` runs once per top-level form and
builds its candidate frames from that form alone. A reference in a later form
carrying an earlier expansion's scopes therefore has no candidate, and before
this was recorded it left the renamer as its bare spelling and was answered at
run time by whatever that name meant — a user's global, or the alias. In the
assignment direction that silently wrote a macro's private state onto a user's
variable (Larceny triage family 40). Inside one form the scopes always decided
correctly, which is what shows the scope sets were never the missing piece.

What the identity does *not* fix is the opposite direction: a scoped reference
that resolves to nothing is still answered by the alias, where chibi and the
tree-walker refuse it. Refusing it means the alias must stop answering scoped
references, and the renamer discards the scope set on every reference it could
not resolve — so by run time there is nothing left to distinguish them. That
was recorded as needing scopes to survive the renamer. Measured 2026-09-13, it
needs less: with the bare-name views deleted, an unresolved scoped reference
still compiles to a bare load, only plain bindings answer it, and all three
family-40 rows refuse — pending the Larceny lanes and the compat corpus.
`PRD/macro/SYNTAX_CASE_DESIGN.md`, "Scoped Relinking, Sized", has the
measurement and the plan.

**Quoted data in a template is exempt from none of this.** `(quote datum)`
compiles as the list it is: the head is a reference resolved where the macro
was written, and the datum's symbols are renamed and relinked like any
others. If they are data in the end, they are the names the template wrote.
Until then nothing can say so: a macro that the expansion makes can have one
for a pattern variable or for its ellipsis (`'(got x)`), a macro can take one
out of its quote and use it as code, and a list that begins with the name
`quote` can be a binding or a parameter list. Relinking skipped the names
under a `quote` or a `quasiquote` until #1394, which left a template
with two spellings for one identifier, and each of those shapes went wrong
where the library binds the name (`expansion/relinked-names.scm`, "A name
inside a quote that a template writes"). An ellipsis escape written inside a
quote, `'(... ⟨template⟩)`, is compiled like any other: it had a walker of its
own until #1388, which refused a dotted list.

There used to be a shortcut — a datum holding no pattern variable *of the
macro being compiled* was emitted verbatim, hygiene and all skipped — and it
is worth knowing why it is gone, because the reasoning it failed on is easy
to repeat. A macro that writes a macro compiles the inner template as data,
so the inner `syntax-rules`'s own pattern variable is not a pattern variable
of the outer macro. `(quote x)` inside it therefore took the shortcut and
came out a bare symbol while the same `x` in the inner *pattern* was renamed,
leaving the inner macro unable to match its own template against its own
pattern. Removing the shortcut also stopped two expansion sites of one
template from sharing the object they quote; R7RS §4.1.2 permits either, and
chibi and Gauche both build one per site. Triage family 13 carries the
measurements.

### Literal Matching

R7RS §4.3.2 matches an input identifier against a literal by binding: the two
match when they reach the same lexical binding, or when neither reaches one
and they are spelled alike. `matches_literal`
(`patina-macros/src/macro_expander/matcher/literal.rs`) answers that by
resolving both — the literal where the macro was defined, the input where it
is used — through `Environment::scoped_binding_of`, which is the walk and the
rule a scoped read uses. Each side resolves at its identifier's own scopes or,
for an identifier carrying none beyond the expansion's flipped scope, at the
scopes of the site it was written in, exactly as `resolve_syntax` resolves a
head.

This can be answered at desugar time because every binding form the desugarer
enters records its binders in the environment at their scopes
(`enter_binding_form`), and a body each of its definitions as it is read
("A body", above), so a local binding exists to be found before
any code runs, and its scope set names it: each binding form mints a fresh
scope for what it binds.

Two cases compare by something other than which local binding is reached:

- **Globals spelled alike match where they are one binding, or where neither
  is bound** (`is_one_name`, #450, #1621). A program's
  `(define else #f)` over the import is therefore not `cond`'s `else`, and a
  library macro's `quote` literal does not match a use site whose `quote` is
  SRFI 101's — chibi and Gauche agree on both. A name bound on one side
  alone does not match: a library that does not bind its literal `by` does not
  mean the program's variable `by`, and one that does not import `else` has
  none for `cond`. chibi and Chez say the same, and Gauche matches it. That two
  variables hold one value does not make them one, a host's `define` of an
  import's value included. A name that a body defines below the use counts as
  unbound here, as the body has not been read so far.
- **Two global names, however spelled, are one binding by what they reach**
  (`denotes_same_binding`, #1285): a keyword is its object, and a variable is
  its location. The two match where both hold one and the same keyword,
  a core-syntax marker or a macro object, or where their locations are the
  same (`Environment::binding_location`). An import under another name is the
  exporter's cell, so `(rename (scheme base) (else alt))` matches `else`, and
  a procedure, a number or a string matches its own name under a prefix.
  Holding one value makes no two variables one: after `(define head car)`,
  `head` does not match a literal `car`, nor does SRFI 1's `first`. A library
  that means one binding by two names exports it by `rename`, as
  `(scheme r5rs)` does `inexact` under the name `exact->inexact`.

**A name that a library's macro wrote is looked up in that library** (#1621,
`written_in`), on either side, as a reference is (#1598). So two libraries that
do not bind `by` mean one by it, whatever the program that uses their macros has
under the name. And the literal of a macro that a library's macro *generated*
stays the library's, where the program gives its name a new binding later. The
generated macro carries what says so (`CompiledMacro::foreign_expansions`).

A program's namespace holds every name of `(scheme base)`, imported or not,
and a program's own literal finds those too. With `map` imported only as
`b:map`, the literal `map` matches `b:map`, where chibi and Gauche say no.

**A relinked identifier is compared by its record** (#837). After the local
bindings, which come first as above (a template's own binder of a relinked
spelling among them), each side asks the form's table about its identifier
(`Site::relinked`, a `patina_macros::RelinkedNames` the desugarer implements
over the table and the form's pool), and where either side is answered the
rules above are not used:

- both relinked: they match where the two records' cells are one location,
  or hold one keyword. Two libraries' imports of one binding are one cell,
  so `cond`'s `else` and a relinked `else` handed to it match. A frame's
  keyword, a `let-syntax`'s, has no cell: each expansion that relinks it
  makes a record over a fresh one, so mentions of it from two expansions are
  two locations, and it is the macro both hold that makes them one;
- one relinked, the other of the same spelling: they match only where the
  other's by-name location in its own site is the record's. A program's own
  binding of the spelling, and no binding at all, do not match: the
  spelling is no name;
- one relinked, the other spelled otherwise: the same, or both hold one
  keyword. Here the other can also be an identifier whose scopes select a
  top-level definition that a macro introduced. The library that holds the
  definition reaches it so, as in a literal of a macro that the same expansion
  defines, and a mention of it from another place is relinked to it. The two
  match if they mean the same definition (`is_introduced`, #1448). The first can
  have a record too: a definer whose own library has a binding of the name,
  run in another library, has its names relinked there. Its scopes still come
  first, and the record is not asked.

A site whose form has relinked nothing, and has no expansion of another
library's macro, passes no table, and pays nothing.

It replaced a set of spellings with a veto: the desugarer's `shadowed_names`
held every name bound around the use site, a literal was refused when the
input's spelling was in it, and further rules decided whose identifiers the
veto could reach. That got triage family 41 wrong in both directions — a
template's own `token` binding matched a helper's outer `token` literal, and
the caller's `token` passed through the same template was refused.

---

## Pattern Matching

### Entry Point

```rust
// In matcher.rs
impl Matcher {
    pub fn match_pattern(&self, pattern: &Pattern, input: &Value)
        -> Result<MatchEnv, MatchError>
}
```

### Key Algorithms

**1. List Matching with Ellipsis**

```rust
fn match_list(&self, patterns: &[Pattern], input: &Value, ...) {
    // Gauche-style: num_following tells us how many elements
    // to reserve for patterns after the ellipsis
    let to_consume = remaining_input - num_following;

    for each consumed element:
        match subpattern, collect bindings into Branch
}
```

**2. Literal Shadowing Check**

```rust
fn is_literal_shadowed(&self, lit: &Value, input: &Value) -> bool {
    // If literal is in shadowed_names (from let bindings at use-site),
    // it should NOT match
    self.shadowed_names.contains(&input_name)
}
```

---

## Template Expansion

### Entry Point

```rust
// In expander.rs
impl Expander {
    pub fn expand(&self, template: &Template, env: &MatchEnv)
        -> Result<Value, ExpandError>
}
```

### Key Algorithms

**1. Variable Substitution with Scope Marking**

`mark_substituted_tagged` (`macro_expander/expander/hygiene.rs`) marks
what a pattern variable holds as having come from the input, node by node
(`mark_node`):

```rust
// An identifier: a copy with macro_scope added to its set, kept at its
// location (Cx::add_scope_copying); one ScopeAddition memo for the walk
// interns each distinct result set once (#788).
// A symbol: a new identifier carrying that symbol (#790), its set
// {macro_scope} (Cx::alloc_identifier_adding_scope).
// A list: its elements marked in turn, by a loop over a stack of the lists
// it is inside, not a recursion (#617); a quote form or a macro definition
// is left as it is. A cycle anywhere in the value, or a list reached
// twice, leaves the whole value unmarked.
// Anything else (vectors included) passes through unchanged.
```

**2. Ellipsis Iteration**

```rust
// `t ... ...` is one loop inside another whose results are not grouped, for
// any number of ellipses (#1388).
fn expand_level(&self, ctx, level, indices, out) {
    let count = self.repetitions(ctx, level, indices);  // an error if the
                                                        // variables disagree
    for i in 0..count:
        indices[level] = i;
        if level is the innermost: out.push(expand_impl(subtemplate, env, indices))
        else: self.expand_level(ctx, level + 1, indices, out)
}
```

The variables that have an ellipsis at a level in the *pattern* say how often it
repeats, and have to agree. One that has fewer is the same in each repetition,
as in Gauche. A template with more ellipses than each of its variables has is
refused when the macro is defined (`compile_ellipsis_template`).

---

## Ellipsis Handling

### Pattern Compilation

```rust
// In compiler/helpers.rs: is `form` an ellipsis in this macro?
fn is_ellipsis(&self, cx: &Cx, form: Value) -> bool

// Compiling ellipsis pattern
fn compile_ellipsis_pattern(&mut self, subpat: &Value, level: usize,
                            num_following: usize) -> Result<Pattern, MacroError>
```

`...` and `_` are recognised by their **binding** (R7RS §4.3.2, #1623), each
where it stands: `Compiler::is_keyword` asks `Site::value_of`, which finds what a
reference in that place would. So where a variable has the name, or in a library
that does not import it, it is an ordinary identifier, and under another name it
is what it was. An ellipsis that a macro declares, `(syntax-rules ::: …)`, is no
reference: it is each identifier of its name and scopes, as a literal or a
pattern variable is.

In a pattern an ellipsis follows what it repeats. One that follows nothing, as at
the start of a list or vector, is refused when the macro is defined, and so is a
rule whose pattern does not begin with an identifier (R7RS 4.3.2, #1627). Until
2027-01-01 such an ellipsis was a pattern variable.

### num_following Optimization

Gauche's insight: pre-calculate how many elements follow the ellipsis to avoid backtracking.

```
Pattern: (a ... b c)
num_following = 2  // b and c

Input: (1 2 3 4 5)
a matches: 1, 2, 3  (leave 2 for b, c)
b matches: 4
c matches: 5
```

### Ellipsis Escaping

```scheme
(define-syntax define-begin-like
  (syntax-rules ()
    ((_ name)
     (define-syntax name
       (... (syntax-rules ()      ; <-- Escape: treat ... as literal
              ((name x ...)
               (begin x ...))))))))
```

**Implementation:**

```rust
fn compile_with_escaped_ellipsis(&mut self, form: &Value, level: usize) {
    let saved = std::mem::replace(&mut self.ellipsis, Ellipsis::Escaped);
    let result = self.compile_template(form, level);
    self.ellipsis = saved;
    result
}
```

A whole vector `#(... (x ...))` is read as the list of its elements would be, as
chibi and Gauche do; R7RS writes the escape as a list only.

---

## Integration with Evaluator

### Macro-Aware Desugaring

The desugarer (in `patina-frontend`) checks for macros during AST → CoreExpr conversion:

```rust
// In desugarer/mod.rs
fn desugar_list(&mut self, list: &Value, env: &Rc<Environment>) -> Result<CoreExpr> {
    // Check if operator is a macro
    if let Some(Value::Macro(compiled)) = env.get(&name) {
        // Expand the macro
        let expanded = expand_macro(compiled, form, env)?;
        // Recursively desugar the result
        return self.desugar(&expanded, env);
    }
    // ... normal processing
}
```

### Flip-Scope Integration

```rust
// In interface.rs
pub fn expand_macro_with_hygiene(
    compiled: &CompiledMacro,
    form: &Value,
    env: &Rc<Environment>,
) -> Result<Value, MacroError> {
    let macro_scope = ScopeId::fresh();

    // Step 1: Flip scope on input (mark use-site identifiers)
    let flipped_input = flip_scope(form, macro_scope);

    // Step 2: Try each clause
    for (pattern, template) in &compiled.clauses {
        if let Ok(match_env) = matcher.match_pattern(pattern, &flipped_input) {
            let expanded = expander.expand(template, &match_env)?;

            // Step 3: Flip scope on output, stamping each identifier with
            // the use's location where the desugarer passed a stamp (#794)
            return Ok(flip_scope(&expanded, macro_scope));
        }
    }

    Err(MacroError::NoMatchingPattern)
}
```

---

## Debug Infrastructure

Enable macro debugging in the REPL with:

```scheme
(macro-debug-mode 'on)   ; Enable debug output
(macro-debug-mode 'off)  ; Disable debug output
```

Or programmatically in Rust:

```rust
patina_runtime::macro_debug::enable();
patina_runtime::macro_debug::disable();
```

### Debug Output

```
[MACRO] Expanding macro: my-or
[MACRO]   Clause 1:
[MACRO]     Pattern: (my-or)
[MACRO]     Input: (my-or #f 1)
[MACRO]     Match: FAILED (TooFewElements)
[MACRO]   Clause 2:
[MACRO]     Pattern: (my-or ?test)
[MACRO]     Input: (my-or #f 1)
[MACRO]     Match: FAILED (TooManyElements)
[MACRO]   Clause 3:
[MACRO]     Pattern: (my-or ?test ?rest ...)
[MACRO]     Input: (my-or #f 1)
[MACRO]     Match: SUCCESS
[MACRO]     Bindings:
[MACRO]       test = #f
[MACRO]       rest = [1]
[SCOPE-SETS] Introduced 'let' (will get macro scope S42 on output flip)
[SCOPE-SETS] Free variable 'my-or' with scopes {}
```

### Scope trace — what bindings actually get bound at

`macro-debug-mode` narrates *expansion*. When the question is instead "what
scope set does this binding actually carry, and how was that reference
answered", use `PATINA_SCOPE_TRACE`:

```bash
PATINA_SCOPE_TRACE=/tmp/trace.txt ./target/release/patina --tree-walker prog.scm
```

**Use an absolute path** — the compat harness and the Larceny runner both `cd`
into a scratch directory they then delete.

**Trace one program, not a suite.** There is no sampling and no deduplication,
so cost scales with work done, not code size: a 300 000-iteration loop measured
**14x slower and 352 MB of trace**. Shrink the program first.

```text
RUN pid=4711
BIND    phase=desugar name="c" scopes={S136} byname=false
BIND    phase=run name="c" scopes={} byname=true
RESOLVE phase=run name="c" ref={S137} cands=0 picked=- via=byname op=set
WROTE   phase=run name="c" ref={S137} landed=byname
```

Those four lines were triage family 36 (fixed 2026-08-31; the `BIND
phase=run` line now reads `scopes={S136} byname=true`). The desugarer stamped
the internal define with `{S136}`; the binding that reached the runtime
carried nothing, so a reference at `{S137}` had no candidate, fell back to
spelling, and the write landed somewhere the rule never chose. A `let` binder
traced the same way kept its scopes at `phase=run` — that contrast was the
axis the family turned on, and is still the shape of trace this instrument
exists to catch.

| field | meaning |
|---|---|
| `phase` | `desugar` / `compile` (the VM's renamer) / `run`. Without it the desugarer's lookups and the evaluator's interleave indistinguishably. |
| `scopes` | what the binding is *filed under*. `{}` means the plain by-name table, where set-of-scopes resolution cannot see it. |
| `byname` | `visible_by_name` — whether a name-only lookup may also reach it. Source-written parameters and definitions need this view; introduced definitions stay scope-only. |
| `cands` | how many bindings captured the reference (`ScopeSet::binds`) — the same meaning at every site, so the backends can be compared. |
| `picked` / `via` | which binding won, and how it ended: `scoped`, `byname` (the rule declined and the by-name fallback answered), `unbound` (the rule declined and the fallback found nothing — on a name whose `BIND` shows a scoped binding, that is the fallback *refusing* a rejected binding, the family-36 rule at work), `early-link` (`phase=desugar`, `cands=0`: the desugarer bound a library macro's reference to the binding its macro means, #438, and linked its record, #837, so no backend resolves it after, unless the same form's settling takes the link back, when a backend's record follows), `relink` (`phase=desugar`, `cands=0`: the desugarer emitted a reference relinking had linked to its macro's own binding, #837, under the spelling the template wrote; it follows the resolution's own record for the spelling relinking gave the identifier, and is settled and followed as `early-link` is), `nowhere` (`phase=desugar`, `cands=0`: a library's macro wrote the name and the library does not bind it, #1598, so the desugarer linked the reference to a record that holds nothing; settled and followed as `early-link` is). At `phase=compile` the VM defers its fallback to runtime, so `byname` there means only "left to a by-name lookup". |
| `op` | `get`, `set`, or `bind` for a binding occurrence being renamed. The VM's renamer serves all three through one function. |
| `landed` | on `WROTE`: where a scoped write finally went. A write walks environment by environment, so its trace is a sequence; this is its conclusion. |

The new expander (`PATINA_EXPANDER=walk`, #1640) writes the same lines at
`phase=desugar`. What a name means is settled when it is looked at, so there is
one `RESOLVE` line for a name and no `RELINK`. `ref` has the scopes of the
identifier, which are the macro expansions that it came through, and `picked`
what the code names the variable by: a scope of its own for one of a procedure,
the scopes of the definition for one that a macro introduced. So the line
of a backend that follows has the scopes of `picked` as its `ref`. A name of
another library is `early-link` there, whether that library exports it or not. A
keyword has no scopes in the code, and its line says `picked=-`, with `cands=1`
if something in the form or a macro's definition bound it.

A `RELINK` record is written for each mention relinking decides to point at
its macro's own binding (#837), in every build, whether or not the mention is
ever emitted as a reference (a keyword is expanded, a binder binds):

```text
RELINK  phase=desugar name="secret" spelling="secret.57" guard=S140 target=byname record=linked
```

| field | meaning |
|---|---|
| `name` | the spelling the template wrote, or, for a mention that an earlier expansion relinked, the spelling it was given there. |
| `spelling` | the spelling the mention has in the expansion (`relink_spelling`: the written name, the macro's environment id, the mention's scope ids), which is bound nowhere. `RESOLVE` and `BIND` records name it by this one, except a `via=relink` record. A trace normaliser has to strip it: the environment id differs by backend and by what was loaded first. |
| `guard` | the scope of the expansion that relinked it, which every identifier it stands for carries. |
| `target` | how the binding is named: `byname` (what the name reaches in the macro's environment), `introduced` (a definition a macro introduced, which the mention's scopes select), `scoped-keyword` (a keyword bound at exactly the mention's scopes, a splice's). |
| `record` | `linked` where the target had a binding record, which the form's table then answers the identifier with; `none` where it had not: the mention is left as its template wrote it, and `spelling` repeats `name`. No program reaches a `none`: a frame's own variable is one, which only the raw frame API makes a macro's free name. |

Two checks read these records. The spellings they give must not meet the
names of a run's `BIND … byname=true` records: nothing may be bound by name
under a spelling relinking gave. And a `record=none` in a lane's traces is a
relink target with no record that a program reached.

`via=byname` is common — every reference to a global from a scoped context is
one — so treat it as a filter, not a verdict. What is worth grepping is
`via=unbound` on a name that *has* a name-visible scoped binding two lines
above: resolution rejected that binding and the fallback declined to
resurrect it by spelling (triage family 36's rule). If such a read instead
comes back `via=byname` with the rejected binding's own value, the rule has
been broken.

Records are **not** deduplicated, because order
and repetition are the signal. Off, the trace costs a `OnceLock` read and a
branch — measured on the tree-walker's hot path, interleaved, at no detectable
cost.

The paired instrument is `crates/patina-tests/tests/hygiene_matrix.rs`, which
enumerates hygiene *shapes* and scores both backends against two reference
implementations — chibi and Racket for its table of use-site binders, chibi
and Gauche for its table of generated and library-imported macros.
The trace explains a row; the matrix says which rows exist.

---

## Future: syntax-case

`syntax-case` is the procedural macro system that underlies `syntax-rules`. While `syntax-rules` is pattern-based and declarative, `syntax-case` provides full programmatic control.

**For detailed design and implementation plan, see [`PRD/macro/SYNTAX_CASE_DESIGN.md`](../PRD/macro/SYNTAX_CASE_DESIGN.md).**

The expander for it stands beside the one that this document describes, in `crates/patina-frontend/src/expander/`, and runs
with `PATINA_EXPANDER=walk` (#1640). Its `mod.rs` says how it goes through a program, and its `names.rs` what a name means.

### Why syntax-case?

`syntax-rules` cannot:
- Inspect syntax objects programmatically
- Generate identifiers dynamically
- Use guards/fenders on patterns
- Implement complex transformations

### Compatibility with Current Implementation

The current scope-set hygiene system is **fully compatible** with syntax-case:
- `ScopeSet` already tracks binding context
- `IdentifierData` carries hygiene information
- Flip-scope algorithm works for any macro type

**Key insight:** syntax-case adds procedural control over pattern matching and template construction—the underlying hygiene mechanism remains unchanged.

### Implementation Phases (Summary)

1. **Syntax Objects** - Add `Value::Syntax` with lexical context
2. **Context Utilities** - `datum->syntax`, `bound-identifier=?`, etc.
3. **syntax-case Form** - Pattern matching with fenders
4. **Quasisyntax** - Template construction (`#``, `#,`, `#,@`)
5. **syntax-rules via syntax-case** - Reimplement as macro
6. **Polish** - Error messages, documentation

---

## References

### Papers

1. **"Binding as Sets of Scopes"** - Matthew Flatt, 2016
   - Foundation for Patina's hygiene implementation
   - https://www.cs.utah.edu/plt/scope-sets/

2. **"Hygienic Macro Expansion"** - Kohlbecker et al., 1986
   - Original hygiene algorithm (historical reference)

3. **"Syntactic Abstraction in Scheme"** - Dybvig et al., 1993
   - `syntax-case` design paper; its marks and ribs are how Patina decides what a reference means (#1447)

### Reference Implementations

1. **Gauche** - Pattern matching with num_following optimization
   - `src/macro.c`
   - https://github.com/shirok/Gauche

2. **Chibi-scheme** - Compact R7RS implementation
   - `lib/init-7.scm`, `eval.c`
   - https://github.com/ashinn/chibi-scheme

3. **Racket** - Scope sets implementation
   - Expander in `racket/src/expander/`

### Patina Source Files

| File | Purpose |
|------|---------|
| `crates/patina-macros/src/macro_expander/compiler.rs` | Pattern/template compilation |
| `crates/patina-macros/src/macro_expander/matcher.rs` | Pattern matching |
| `crates/patina-macros/src/macro_expander/expander.rs` | Template expansion |
| `crates/patina-macros/src/macro_expander/interface.rs` | Entry point, flip-scope |
| `crates/patina-core/src/scope.rs` | ScopeId, ScopeSet |
| `crates/patina-core/src/heap/scope_sets.rs` | The heap's scope-set table, which an identifier's scopes are an id in (#788) |
| `lib/scheme/base-extras.scm` | Core macros (let, cond, case, do, etc.) |

### Test Files

| File | Coverage |
|------|----------|
| `crates/patina-tests/tests/scheme/expansion/hygiene.scm` | Hygiene, 63 rows; runs on both backends and under chibi and Gauche |
| `crates/patina-tests/tests/scheme/expansion/` | `syntax-rules-literals.scm`, `let-syntax.scm`, `ellipsis.scm` — the rest of what was `hygiene.rs` |
| `crates/patina-tests/tests/scheme/expansion/syntax-rules.scm` | Well-known macros (control flow, binding, mutation, loops); from `compliance/macros_advanced.rs`, which also fed `introduced-definitions.scm` and the three files above |
| `crates/patina-tests/tests/scheme/expansion/introduced-definitions.scm`, `introduced-keywords.scm` | What an expansion defines at top level under a name of its template's |
| `crates/patina-tests/tests/macro_expander_interface.rs` | Interface tests |

---

## Known Limitations

See `internal/MACRO_SYSTEM_KNOWN_LIMITATIONS.md` for:
- Edge case with binding before macro definition
- Workarounds and explanations
