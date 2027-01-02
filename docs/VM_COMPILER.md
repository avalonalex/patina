# Patina VM: Compiler Design

**Status:** Implemented — Phase 2A complete
**Input:** `CoreExpr` (from `patina-frontend` desugarer)
**Output:** `CodeObject` (bytecode for `patina-vm`)
**See also:** [VM_ISA.md](./VM_ISA.md), [VM_DECISIONS.md](./VM_DECISIONS.md)

---

## 1. Design Philosophy

The compiler is structured as a **sequence of independent passes**, each transforming
one IR into the next. This mirrors Racket BC's multi-pass pipeline.

Each pass is a pure function. No shared mutable state between passes.
Intermediate IRs can be inspected for debugging.

---

## 2. Pipeline Overview

```
CoreExpr          (from patina-frontend)
    │
    ▼
 Shared lowering: patina_frontend::lower_quasiquotes
    │  Not a VM pass. Both backends run it before lowering anything,
    │  so no Quasiquote reaches either — its template becomes calls
    │  of the registry's list/append/list->vector, as values
    │
    ▼
 Pre-pass B: Alpha Rename (alpha_rename.rs)
    │  Resolves variables by the scopes they carry (scope_resolve.rs)
    │  Renames all lambda params to unique names
    │  Detects internal defines, adds them to scope frames
    │
    ▼
 Pass 1: Analysis (pass1_analysis.rs)
    │  AnalysisInfo — free vars per lambda, assigned variables
    │
    ▼
 Pass 2: Closure Conversion (pass2_closure.rs)
    │  ClosedExpr — flat capture lists, MutableCell boxing
    │  Internal defines → SetLocal/WriteLocalCell
    │  `((lambda (x …) …) a …)`, a `let` → a Let in the frame around it
    │
    ▼
 Pass 3: Tail Position Marking (pass3_tail.rs)
    │  TailedExpr — every App/Apply marked tail or non-tail
    │
    ▼
 Pass 4: Register Allocation (pass4_registers.rs)
    │  RegExpr — every binding/temporary assigned a register
    │
    ▼
 Pass 5: Code Generation (pass5_codegen.rs)
       CodeObject — Vec<Instruction>, constant pool, source map
```

The entry point is `compile_with_qq_resolving()` in `compiler/mod.rs`, which
chains the shared quasiquote lowering → alpha rename → 5 passes. The lowering
is shared rather than the compiler's own: the tree-walker calls it too, from
the `eval` primitive's callback and from `eval_cps`.

It takes the form's literal pool beside the tree (#705; `docs/GC_DESIGN.md`
§9.7). A `CoreExpr` holds each heap literal as an entry of the pool, which
roots it, and pass 2 copies each literal's word into the `ClosedExpr`. From
there the words reach the code object's constants, which nothing roots
until `VmState::load_unit` has put them in the unit's code descriptors, so
each caller hands the pool to `load_unit` with the code. It drops the pool
once the descriptors hold the constants, before the form runs: from there
the unit's `AssertNoGc` window covers the descriptors, which nothing roots
until a frame or the stub's `CALLEE` register holds them
(`docs/GC_DESIGN.md` §7, the windows S1 and S2).

---

## 3. Input: `CoreExpr`

The compiler receives `CoreExpr` from the `patina-frontend` desugarer.
The 13 `CoreExprKind` variants:

```
Literal, Var, Quote, Quasiquote, Lambda, If, Set, Begin,
Define, Import, Expand, App, Apply
```

- `Import` is intercepted before compilation in the VM's `eval_datum`, which
  `Backend::eval_in` and the deprecated `eval` reach
- `Quasiquote` holds a `QuasiTemplate`: the structure the desugarer derived,
  with each unquoted expression already desugared where it was written
  (#445). The shared lowering (§4) turns it into calls
- `Expand` is handled during desugaring

---

## 4. Shared lowering — Quasiquote

**File:** `patina-frontend/src/quasiquote_lower.rs` (not this crate)
**Input:** `CoreExpr`
**Output:** `CoreExpr` with `Quasiquote` nodes replaced by `App` calls to
`list`, `append` and `list->vector`. The constructors are supplied by the
caller, because `patina-primitives` depends on the frontend and a pass there
cannot name `PrimitiveRegistry` without a cycle.

This is the second half of quasiquote. The first — reading the template,
tracking nesting depth, and desugaring each unquoted expression — is the
desugarer's (`patina-frontend/src/desugarer/quasiquote.rs`), because an
unquoted expression has to be desugared in its form: with the form's local
keywords and variables, and #438's early binding. Desugared afterwards, as it
was until #445, a `let-syntax` keyword was unbound inside an unquote.

The callee is the registry's `scheme.base` primitive as a *value* — a
`Literal` in operator position, allocated once per compilation unit that
needs it, and added to the form's literal pool — not a `Var` of that name. A quasiquote denotes the structure it
writes whatever `list` means where it appears: under `(import (srfi 101))`,
whose `list` builds random-access lists, `` `(1 ,x) `` must still be a pair,
and looked up by name it was not (Larceny triage family 34). That was the
VM's defect alone while the tree-walker built the structure directly; both go
through this lowering now, so the guarantee is one and so is the risk.

An unquotation takes any number of operands, which is R6RS 11.17's reading
rather than R7RS 7.1.4's — a deliberate extension, recorded in the module and
in `expansion/quasiquote-templates.scm`.

The derivation recognises `quasiquote`, `unquote` and `unquote-splicing` in a
template by what each is bound to there (#778), under whatever name it was
imported. A nested one that stays data is written as the plain symbol of its
name in `(scheme base)`, not as an identifier with scope marks.

---

## 5. Pre-pass B — Alpha Rename

**File:** `alpha_rename.rs`
**Input:** `CoreExpr` (after quasiquote expansion)
**Output:** `Renamed { expr, introduced_globals }` — the tree with all variables
uniquely renamed and scope sets cleared, plus the introduced binding identities
the pipeline records in the environment after codegen (see §5.1)

This pass bridges the gap between the tree-walker's runtime scope-set resolution
and the VM's compile-time variable resolution:

1. Walks the `CoreExpr` tree, building an environment of scoped bindings
2. Resolves `Var` references by the one lookup rule (`ScopeSet::binds`, asked
   through `scope_resolve::Choice`; `docs/MACRO_SYSTEM.md`, "Core Concept"),
   which the tree-walker's `get_with_scopes` asks too
3. Distinguishes "simple" bindings (non-macro params) from "scoped" bindings
   (macro-introduced params)
4. Uses `binding_scope` from Lambda nodes to give non-macro params proper scopes
5. Detects internal `define` forms and adds them to the current lambda's scope
   frame. The walk is `body_defines::for_each_define`, shared with Pass 1 —
   both passes must agree on which definitions a body has, and they look
   through `begin` at any depth because `begin` splices
6. Renames all parameters to unique names; clears scope sets in output

### 5.1 Macro-introduced top-level definitions

A definition a macro introduces at top level becomes a **global**, so it is
renamed like any other binding — but under a name derived from its *scope set*
rather than the per-form counter used for locals. `alpha_rename` runs once per
top-level form and the counter restarts each time, so two forms expanding one
macro otherwise mint the same global.

The definitions are collected wherever the form makes them outside every
lambda (`for_each_top_level_define`): through `begin`, as a body's are, and
also where a definition stands in an expression position — inside `when`, an
`if` branch, an operand, or a definition's or assignment's value. R7RS calls
such a definition an error and chibi refuses it, but Gauche and the
tree-walker bind it at top level at its scopes. (The desugarer lets one
through only at the top level of a program: in a body and in a library it is a
syntax error, #885.) Collected through `begin`
alone, it found no binding here and was defined by its bare spelling, one
global shared by every expansion of the macro (#884).

The generated spelling contains a space (`tmp #136`). That is deliberate: a
space is a delimiter, so the reader cannot produce the symbol from source, and
these names outlive the form that made them.

Renaming leaves the bare name unbound. The pass returns each introduced
definition's original name, scopes and renamed global in `introduced_globals`,
recorded where the `Define` is renamed, wherever it stands;
`compile_pipeline` records them with `Environment::define_introduced_global`
after codegen, so a failed compile leaves the environment untouched. The list
keeps every definition, even when one form introduces the same spelling twice.
Later forms and definition-environment relinking resolve through those binding
identities, so same-expansion references and generated library accessors reach
their private state.

In a namespace the renamed global is a record over a cell
(`docs/GC_DESIGN.md` §4.7, #834), held beside its identity and in no slot
since 5c.9 (#1055), so that a collection can drop the two together once
nothing reaches the definition (§9.10 there). The record is a placeholder,
made when the defining unit's link table asks for it at load, until the
global's `Define` runs; nothing is filled at compile time. The scope that
introduced the definition is derived from the identity, its largest scope
(`ScopeSet::introducing_scope`), and stored nowhere;
`Environment::introduced_records` answers each defined record with it, for
the tests. A host namespace (#835) holds its own as any namespace does. A call
of a renamed global takes no primitive's fast path, whatever it is bound to:
those are keyed on slots.

Since #427, the compiler installs no alias under the bare spelling. Such an
alias let an unrelated expansion — even a reference compiled before the
definition — reach a private global by name. With it removed, those references
stay unbound; ordinary source globals still support forward references.

```rust
struct Binding {
    name: Symbol,
    scopes: ScopeSet,
    is_simple: bool,
    unique_name: Symbol,
}
```

---

## 6. Pass 1 — Analysis

**File:** `pass1_analysis.rs`
**Input:** `CoreExpr` (alpha-renamed)
**Output:** `CoreExpr` (unchanged) + `AnalysisInfo` side table

### 6.1 Data Structures

```rust
pub struct LambdaInfo {
    /// Variables referenced in this lambda's body from outer scopes.
    pub free_vars: Vec<Symbol>,
}

pub struct AnalysisInfo {
    pub lambdas: HashMap<NodeId, LambdaInfo>,
    /// Every variable the unit assigns, `set!` targets and internal defines,
    /// with the number of places that do.
    pub assigned: HashMap<Symbol, u32>,
    /// Those a statement of their scope's body makes a `lambda`, before
    /// anything in the body refers to them.
    made_first: HashSet<Symbol>,
}

/// `((lambda (x …) body …) a …)`, with an argument for each parameter.
struct LetForm<'e> { vars, inits, body }
```

### 6.2 Algorithm

One recursive descent does three things:

1. Assigns a monotonic `NodeId(u32)` to every Lambda node that becomes a
   procedure. The operator of a `LetForm` becomes none (§7.3)
2. Collects the free variables of each such lambda
3. Counts the assignments of every `Set` target, and of every name a `Define`
   gives a value, wherever it stands, in `assigned`. Names are unique after `alpha_rename`, so one map answers for
   every scope. An internal define counts as assigned because it is, after its
   body's frame exists (letrec* semantics)
4. Goes through each body's statements in order, and puts in `made_first` a
   variable of that body's scope that one of them makes a `lambda` before any
   reference to it. One that is also assigned only once is a **procedure bound
   once** (`AnalysisInfo::is_procedure`, §7.4)

---

## 7. Pass 2 — Closure Conversion

**File:** `pass2_closure.rs`
**Input:** `CoreExpr` + `AnalysisInfo` + the form's `LiteralPool`, through
which each literal's word is copied into the output
**Output:** `ClosedExpr`

### 7.1 Key Types

```rust
pub enum VarLoc {
    Local,              // local register
    LocalBoxed,         // local register holding a MutableCell
    Closure(u16),       // closure slot (immutable capture)
    ClosureBoxed(u16),  // closure slot holding a MutableCell
    Itself,             // the closure the frame runs (§7.4)
    Global,             // global variable (LoadGlobal at runtime)
}

pub struct ClosedLambda {
    pub params: Vec<Symbol>,
    pub rest_param: Option<Symbol>,
    pub capture_list: Vec<Symbol>,      // variables to snapshot at MakeClosure
    pub itself: Option<Symbol>,         // the variable that is this procedure
    pub boxed_params: HashSet<Symbol>,  // params needing MutableCell wrapping
    pub body: Vec<ClosedExpr>,
    pub node_id: NodeId,
    pub internal_defines: Vec<Symbol>,
}

/// A `let` whose variables are locals of the frame around it.
pub struct ClosedLet {
    pub vars: Vec<Symbol>,
    pub inits: Vec<ClosedExpr>,
    pub internal_defines: Vec<Symbol>,
    pub boxed: HashSet<Symbol>,
    pub body: Vec<ClosedExpr>,
}
```

### 7.2 Key Rules

- **Capture list filters out Global vars** — globals are read at runtime
  through the unit's link table, linked when the unit loads (§10.5), not
  snapshotted into closures
- **Every assigned local is boxed**, captured or not, but for a procedure
  bound once (§7.4). A closure that captured
  it has to see later assignments, and so does a continuation entered again: a
  capture copies the frame's registers, so a variable kept in one would go
  back to what it was. A register that holds a variable is therefore written
  once, where the variable is bound
- An internal define is a local; `Define` inside a body is converted to
  `WriteLocalCell`, or `SetLocal` (§7.4). A body that defines a name twice would
  have one local of it, with one box (#1580); the desugarer refuses it (#1629)

### 7.3 `let` in place (#1410)

`let`, and all that expands to it (`let*`, `do`, `case`, `guard`, …), arrives
as a call of a `lambda` where it is written. Until #1410 the VM ran it as one: it
made a closure, called it and dropped it. Now such a call becomes a `Let`
node, whose variables are registers of the frame around it. It makes no
closure, pushes no frame, and captures nothing.

A call whose argument count is wrong stays a call, which reports it, and so
does one of a `lambda` with a rest parameter. A tail call in a `let`'s body is
one of the procedure around it, and its internal defines are locals of that
procedure's frame.

What follows from it:

- A `let` is no poll. A recursion with a `let` around its recursive call
  posts a collection and then waits for a return, whose wait #1205 bounds.
- An error in a `let`'s body is located in the procedure around it. If that
  has no location for it, the report goes to its caller, as for any procedure
  (`docs/VM_ISA.md`, `source_map`).
- A frame holds the variables of the `let`s that are open in it, and no
  register for one that has ended.

### 7.4 Procedures bound once (#1410)

A named `let`, a `do` loop and a local `define` of a `lambda` each assign a
variable that then never changes. Such a variable has no box:

- Its register is written where its `lambda` is made. `letrec`'s placeholder
  is dropped, since nothing reads it.
- Its own code refers to it as the closure its frame runs: `LoadSelf`. So it
  does not capture itself.
- Closures made later take the procedure from the register, and those made in
  its own code from the frame's closure.

It must be assigned in one place of the unit, by a statement of its own
scope's body, with a `lambda`, and nothing before that statement may refer to
it, in a closure or out of one. Of two procedures that call each other, the
one made later fails the last condition and keeps its box.

A program can tell only one thing apart. Where a continuation captured in the
body before that statement is entered again, the statement makes a second
procedure. A closure from the first time through keeps the first one, where a
box would have given it the second. They are the same code over the same
variables, so only `eq?` shows it.

---

## 8. Pass 3 — Tail Position Marking

**File:** `pass3_tail.rs`
**Input:** `ClosedExpr`
**Output:** `TailedExpr`

Annotates every `App` and `Apply` node with `is_tail: bool`.

`TailedLambda` and `TailedLet` carry the boxed variables and
`internal_defines` through to Pass 4.

### 8.1 Tail Position Rules (R7RS §3.5)

| Expression | Subexpressions in tail position |
|---|---|
| `Lambda` body | Last expression of body |
| `Let` body | Last expression (if the `Let` itself is in tail); an initialiser never |
| `Begin` | Last expression (if Begin itself is in tail) |
| `If` | Both `then` and `else_` (if If is in tail) |
| `App`/`Apply` | None — arguments are never in tail |
| `Define`/`Set` | Value is never in tail |

---

## 9. Pass 4 — Register Allocation

**File:** `pass4_registers.rs`
**Input:** `TailedExpr`
**Output:** `RegExpr` (allocated)

### 9.1 Key Types

```rust
pub struct RegExpr {
    pub kind: RegExprKind,  // 20+ variants with register indices
    pub dst: u16,           // destination register for this expression
}

pub struct RegLambda {
    pub node_id: NodeId,
    pub num_params: u16,
    pub rest_param: bool,
    pub body: Vec<RegExpr>,
    pub captures: Vec<CaptureSource>,
    pub bindings: RegBindings,
}

pub struct RegLet {
    pub inits: Vec<RegExpr>,  // each writes its variable's register
    pub bindings: RegBindings,
    pub body: Vec<RegExpr>,
}

/// What is left to do once a scope's registers hold what it starts with.
pub struct RegBindings {
    pub defines: Vec<u16>,    // boxed internal defines, which start UNSPECIFIED
    pub boxed: Vec<u16>,      // to wrap in a `MutableCell`, in order
}

pub enum CaptureSource {
    ParentReg(u16),                      // read from the register, no copy
    ParentClosureSlot { slot, scratch }, // loaded into `scratch` first
    ParentItself { scratch },            // likewise, the parent's own closure
    Global { name, scratch },            // likewise, through the link table
}
```

### 9.2 Allocation Strategy

Linear scan per function:
- `r0..r(n-1)`: parameters
- Next slots: internal define registers (after params)
- A `let`'s variables, its body's defines and the temporaries: the next free
  registers, free again when the expression that took them ends
- An expression writes its own `dst` and registers it took itself, no other

How many a frame has is pass 5's to say, once the code is final: one more than
the highest that an instruction names (`registers_named`, #1410). An operand
that is read where it is leaves the register given to it here unused.

A register is a `u16`. Code that needs more than 65,535 is refused with
`CompileError::TooManyRegisters`, which a program can catch around `eval`
(#1412).

`SetLocal` / `WriteLocalCell` in `RegExprKind` embed `value: Box<RegExpr>`.
`SetLocal`'s value goes straight to the variable's register.

The allocator says nothing of how long a register is needed: pass 5 works
that out from the finished bytecode (§10.4), whatever order registers were
given in.

---

## 10. Pass 5 — Code Generation

**File:** `pass5_codegen.rs`
**Input:** `RegExpr` (allocated)
**Output:** `CodeObject` + nested `CodeObject`s

### 10.1 Key Features

- **`CodeObjectId::label()`** — names each code object, and the `MakeClosure`
  that makes a closure of it (`ClosureCode::label`), until `VmState::load_unit`
  gives it a store slot and rewrites the operand to the index of its
  descriptor in the maker's constants
- **Forward jump patching** — emits `Jump { target: 0 }`, patches after body emission
- **Constant deduplication** — identical `TaggedValue` constants share pool entries
- **Two-pass top-level define** — pre-scans all `Define` names before compiling bodies
- **Nested lambdas** — compiled recursively, each gets own `CodeObject`, loaded
  with the top-level code as one unit, each member given a code descriptor
- **Link indices** — an instruction that names a global carries a `LinkIdx`
  into the unit's link table (§10.5)

### 10.2 A scope's prologue

At a lambda's entry, and after the last initialiser of a `let`, `gen_bindings`
emits:
1. `LoadImmediate UNSPECIFIED` for each internal define that is boxed
2. `AllocCell` for each boxed variable, internal defines among them, in the
   order of their registers, so that one source gives one code (#1398)

A `let`'s boxes wait for its **last** initialiser. A continuation captured in
a later initialiser and entered again would otherwise come back to a box that
the first time through has assigned.

### 10.3 Internal Define Codegen

`Define` in a body → `WriteLocalCell`, or for a procedure bound once (§7.4)
`SetLocal`, which is the code of its `lambda` and no more.

### 10.4 Register liveness (#1410)

Once a body's code is final, after return threading, `liveness.rs` computes
which registers are live at each PC: those that some path from there reads
before it writes them. Every jump goes forward, so one sweep from the last
instruction to the first is enough. At each PC it takes the union of the
successors' sets, removes the register the instruction writes
(`destination`) and adds the ones it reads (`for_each_read`). Both are
exhaustive matches, so a new instruction has to be placed. A fused predicate
has three successors: its fast true and false edges and the `JumpUnless` kept
for its slow path.

Two things about a frame that waits at a PC follow from what the instruction
before it is doing there:

- **A register that waits for a call's value** is in the set if the code goes
  on to read the value. It holds nothing left over from before the call: once
  a call has read its operands, and before it runs Scheme, it puts
  `UNSPECIFIED` into its destination (`ExecutionState::await_destination`),
  and an instruction that raised has the same done to its own
  (`clear_failed_destination`, in `route_error`).
- **A tail call has given its frame away**, so the set after one is empty,
  though another branch's code may start at that PC. A frame is found there
  while a primitive the tail call reached calls back into the program, or
  while a handler runs for an error of the call's own.

A variable is thus no root after its last use, though its procedure has not
returned; `reference-barrier` is a use. Until #1410 the sets came from the
ranges of registers pass 4 gave each expression (#423), by a forward
analysis of what might have been written, and a variable was kept until its
procedure returned.

A check build checks each body it compiles by a second analysis, forward and
from what is written (`Liveness::assert_written`): every register an
instruction reads, and every one that the set at a suspension point names,
was written on every path to it. And a collection or a capture in a check
build refuses a set that names a register holding `DEAD_SLOT`
(`gc_roots::assert_no_dead_slot`).

A frame is scanned or copied only where it can be suspended, so only those
PCs keep a bitset (#905, `PRD/GC_PRD.md` §11.1 invariant 2):
`CodeObject::register_roots` is a dense index of one `u16` per PC, the PC
past the end included, naming a bitset in a table of distinct bitsets that
every member of the unit holds through its own `Arc<[u64]>` (C11, #946),
each padded with zero words to the unit's widest member (`RegisterMaps`).
Pass 5 builds the table where it builds the unit's link table, and writes
`0xFFFF` for every other PC. The suspension points are PC 0, where a frame's
entry polls, and the PC after each instruction `suspends_after` names, an
exhaustive match beside `destination`: the calls that return to their
frame, every
inline primitive opcode (each has a shadow deoptimization that calls from
there), the tail calls (a non-procedure callee raises from the frame, and a
primitive or parameter callee runs with the frame on the stack), the
instructions that can raise (`LoadGlobal`, `StoreGlobal`, and `LoadConst`,
`LoadClosure`, `LoadSelf`, `ReadCell` and `WriteCell`, whose internal errors are
catchable), and `AbortToPrompt`, `CaptureComposable` and
`InvokeContinuation`. The bitset at a suspension point is the row of the
liveness there. A unit with more than 65,534 distinct bitsets gives the excess
one all-ones bitset rather than fail to compile. On libload at the end of
its imports (2026-11-22) the index and tables hold 601,586 B over 127,353
PCs, 54,919 of them `0xFFFF`, where a `Vec` per PC held 5,094,120 B, 40 B a
PC.

These are GC metadata, with no extra bytecode instructions. A collection
walks the frames, traces the slots each frame's map includes and clears the
excluded ones in the same pass (#906, `docs/GC_DESIGN.md` §5.2); a capture
clears them in a full or delimited continuation's snapshot, whose complete
register vector is then traced as before.
A check build clears them to `DEAD_SLOT` and panics where an instruction or a
call's argument copy reads one, so a map that excludes a register still to be
read fails at that read (#625, `docs/GC_DESIGN.md` §11 item 6). A frame found
at a `0xFFFF` PC means a missed suspension point: a check build panics where
the walk meets it, naming the code, the PC and the instruction before it, and a
plain release build keeps every register of the frame (#905).
The entry map also retires what the replaced activation left in a reused
tail-call window.
Runtime-built stubs carry
maps that keep every register at every PC (`RegisterMaps::all_live`), because
their register protocols are not compiler output; only hand-built code has
none.

### 10.5 Link indices (#836)

`LoadGlobal`, `StoreGlobal`, `Define`, `CallPrimitive` and the inline
opcodes carry a `link: LinkIdx` (a `u32`), not the global's name: an index
into the unit's link table, `CodeObject::links` (`patina_core::LinkTable`).

- **One interner per unit.** `Codegen.links` gives each distinct spelling an
  index the first time an operand naming it is emitted, so the indices are a
  function of the unit's code. `gen_lambda` moves the interner into the
  child `Codegen` with `std::mem::take` and back before the parent emits the
  closure's captures, so a spelling the parent and its lambdas both name has
  one index across the unit. The key is an `OperandKey` (#837): the
  spelling after `alpha_rename`, under which two unlinked operands of one
  spelling resolve to one binding, or, for an operand the desugarer linked,
  its record and what linked it: `Record` for early binding, `Relinked`
  for relinking. A linked `car` and the unit's own `car` get two indices,
  both spelled `car` in the table; two pool entries of one kind over one
  record get one; an early-bound and a relinked operand over one record
  get two, pinned to the same record.
  `primitive_calls`' map is keyed the same way. A callee early binding
  linked is eligible for `CallPrimitive`, an inline opcode or a control
  sequence by its record's value, never its spelling's binding. A callee
  relinking linked is never eligible: `resolve_primitive_calls` skips it
  ahead of reading its record, so it compiles to `LoadGlobal` and `Call`,
  or `TailCall` in tail position, whatever its record's cell holds. That
  is a rule of scope, not of
  soundness, and making one eligible later is deleting the skip and
  `OperandKey::Relinked`.
- **One table per unit.** The table exists only once the whole unit is
  compiled: a lambda's code waits as a pass-private `Member`, and
  `Pass5Codegen::run` makes the table and then every member's `CodeObject`,
  the top's and the nested ones', with one `Rc` of it. `VmState::load_unit`
  asserts in debug builds that every member holds that `Rc` and that every
  operand indexes into the table.
- **Overflow.** A unit naming more globals than a `u32` indexes is a
  `CompileError::Internal`, never a wrapped index.
- **The namespace it was compiled in.** `compile_pipeline` records on the
  table the `env_id` of the namespace it compiled the unit in
  (`LinkTable::set_compiled_in`), since pass 5 resolved the unit's primitive
  calls and macro-introduced names there; `compile`, for hand-built trees,
  leaves it 0. An id, so the table holds no namespace before it is linked.
- **Linked at load.** The compiler leaves the table's entries unlinked, but
  for pinned ones (below).
  `VmState::load_unit` links the table in the namespace the unit was compiled
  in before any read goes through it (`LinkTable::link_in`; `VM_ISA.md`
  §4.1), and a debug build refuses a link in another namespace than the one
  the compile recorded. The global instructions then read and store through
  the record each entry links; whatever needs an operand's name reads it in
  the table: `Define`, the cold read and a store the record cannot resolve,
  an unbound-variable error, the disassembler and the tracer, which print the
  spelling as before; a pinned entry is never read or written by name
  (below). A table compiled and never loaded, as the disassembler's and
  `--dump`'s, stays unlinked, but for its pinned entries, and serves its
  names alone.
  A runtime stub names no global and has an empty table
  (`LinkTable::empty`), which is never linked.
- **Pinned entries** (#837). A linked `Var` or `Set` reaches pass 5 as a
  `GlobalRef` or `SetGlobal` carrying its record: `alpha_rename` passes it
  through unresolved, keeping its spelling and link; pass 1 counts it in no
  lambda's free variables and marks nothing mutated; pass 2 makes it a
  global without `ctx.lookup`, copying the record out of the pool
  (`LiteralPool::link`); passes 3 and 4 carry it. What linked it, early
  binding or relinking, makes no difference here (#1640). Pass 5
  keys it (`OperandKey::of`), hands the table its record, and builds the
  table,
  when any entry is linked, with `LinkTable::with_links` (otherwise with
  `LinkTable::new`), which presets each linked entry with its
  record and pins it: `link_in` leaves it, and the cold paths
  (`LinkTable::read_cold`, `LinkTable::assignee`, `store_global_cold`) never
  read or write it by name, since its spelling in the unit's namespace may
  be another binding (#438). A definition and a global capture are never
  linked. The disassembler and the tracer print a pinned operand as
  `globals[f@linked]` on a load, store or definition, and name an inline
  primitive's operand `car@linked`. `VmBackend::compile_for_inspection` compiles a
  source's forms as the REPL's `(vm-compile …)` and `--dump` do, which
  print each form as it compiles, and answers the code unloaded, lent with
  the pools that root it, for a test that asserts what a form compiles to.
  The desugarer links an early-bound template reference since 4b.10's
  switch (#837): a library macro's `car` compiles to an inline `Car` on a
  `car@linked` operand, beside the unit's own `car` on an entry of its own
  (`vm_callprimitive.rs`'s fast-path test, and its test of a linked and an
  own operand of one spelling in one form). It links a relinked one too
  since #837's second PR: a template's reference to a binding its library
  holds privately, or one the use site means something else by, compiles
  to a `LoadGlobal` or a `StoreGlobal` of a pinned operand under the
  spelling the template wrote, `secret@linked`, and a call of one to what
  its record holds: an inline opcode or a primitive call where that is a
  primitive, as for any other operand (`vm_callprimitive.rs`'s
  `a_relinked_operand_is_printed_as_its_template_wrote_it`). The
  compiler's half is held by `primitive_calls.rs`'s
  `a_relinked_callee_has_the_fast_paths_of_an_early_one`, over links
  `Cx::relink_link` makes by hand.

---

## 11. What Each Pass Does NOT Do

| Pass | Does NOT |
|---|---|
| Pre-pass A (Quasiquote) | Rename variables, analyze free vars |
| Pre-pass B (Alpha Rename) | Box variables, allocate registers |
| Pass 1 (Analysis) | Modify the tree, allocate registers, emit instructions |
| Pass 2 (Closure Conversion) | Allocate registers, detect tail positions |
| Pass 3 (Tail Marking) | Allocate registers, know about closure slots |
| Pass 4 (Register Allocation) | Emit instructions, resolve jump targets |
| Pass 5 (Code Generation) | Make decisions — all decisions are in the input |

---

## 12. Instruction-Count Optimizations (Track P P5) and Future Passes

Landed in pass 5 (2026-08-08), all emission-level — instructions are only
chosen or replaced, never deleted, so no pc remapping exists anywhere:

| Optimization | Where | What it does |
|---|---|---|
| In-place operands | Resolved-primitive `App` emission | All-atomic-argument calls read `LocalRef` operands from their home registers — no staging `Move`s (any non-atomic argument falls the call back to staged temps, preserving evaluation order) |
| Immediate operands | Same | A fixnum-literal *right* operand is absorbed into `AddImm`/`SubImm`, or, if it fits 16 bits, into a comparison's `Test` or `TestJumpUnless` (`InlineOp::absorbs`) — no `LoadImmediate` (right side only: the deopt must preserve operand order for non-commutative rebinds) |
| Test-branch fusion | `If` emission | A predicate with a `TestOp` (`not`, `null?`, `eq?`, the comparisons and the rest), with a literal or without, feeding the branch becomes `TestJumpUnless`; the plain `JumpUnless` stays at the next pc as the deopt and slow-path landing |
| Return threading | `thread_returns`, after patching | `Jump → Return` and `Move d←s; Jump → Return d` rewritten to direct `Return`s in place; orphaned instructions keep their slots |

Measured on tak: 28 → 19 dispatches per iteration (−28% wall-clock). Test-branch
fusion (wave 2) then removed one dispatch per `if` on a predicate; see
PRD §P5.2 for its measurements and the ordering constraints found there.

Still future:

| Pass | Where it slots | What it does |
|---|---|---|
| Constant folding | Between 3 and 4 | Fold `(+ 1 2)` → `3` — **caution:** must not break R7RS redefinition semantics; a folded call leaves no deopt escape (see PRD §P3's design-space notes) |
| Inlining | Between 3 and 4 | Inline small known functions |
| Dead code elimination | Between 3 and 4 | Remove unreachable branches |
