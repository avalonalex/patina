# Patina VM: Instruction Set Architecture

**Status:** Implemented — Phase 2A complete, 1226/1226 R7RS chibi tests passing
**See also:** [VM_COMPILER.md](./VM_COMPILER.md), [VM_RUNTIME.md](./VM_RUNTIME.md), [VM_DECISIONS.md](./VM_DECISIONS.md)

---

## 1. Overview

Patina VM is a **register machine**. Each function activation owns a contiguous
window of registers in a shared array. Instructions reference registers by index
within the current window. There is no operand stack.

**Value type:** `TaggedValue` throughout — same type used by the tree-walker and
`patina-primitives`. No conversion overhead.

---

## 2. Machine Model

### 2.1 Register Windows

```
Register stack:  … | ret | link | code | meta | closure | r0 | r1 | ... | rN | ret | …
                     ^ the frame's header                 ^                    ^ the next frame
                                                          register_base        register_base + num_regs
```

- The frames and their registers are one buffer of words (GC stage 4d.7b,
  #908), which for the machine's own stack is a reservation of address
  space that never moves (4d.7c). A frame is a header of five words
  followed by its window.
- Each frame owns the words `[register_base .. register_base + num_regs]`.
- Register `r0` in a frame = word `register_base + 0` of the stack.
- Instructions always use **frame-relative** indices (u16).
- The compiler assigns registers at compile time; no runtime allocation.

### 2.2 Call Frame

```text
fp+0   ret      0 in an interpreter's frame
fp+8   link     distance to the caller in bytes | nregs | flags
fp+16  code     the code's descriptor, a value (#942)
fp+24  meta     pc | return_reg
fp+32  closure  the closure, a `0101` word, or CallFrame::NO_CLOSURE
fp+40  r0 … rₙ₋₁
```

- `link`: how far below this frame's header its caller's is, in bytes, and
  the window's size. The bottom frame's distance is its own header's size.
  Its flags are zero until stage 7 has one to set.
- `code`: the code's descriptor (a `T_CODE` object in the non-moving space, #942, #1055), a
  reference, which keeps the code's unit loaded while the frame or a
  captured copy of it lives (#943).
- `meta`: the pc the frame resumes at, an instruction index below 2²⁹, and
  `return_reg`, the register of the caller that `Return` writes.
- `closure`: read for a closure's free variables (`LoadClosure`), and by a
  procedure that refers to itself (`LoadSelf`).

A continuation's snapshot is a copy of the stack's words. `CallFrame` is a
read-only view of a header (`pc`, `register_base`, `num_regs`, `closure`,
`return_reg`, `desc`), which the
step tracer and the collector's walk read a frame through; nothing stores
one. `docs/VM_DECISIONS.md` §4 has the layout's source.

### 2.3 Code Object

```rust
pub struct CodeObjectId(pub u64);  // slot (low 32 bits) + generation (high 32)

pub struct CodeObject {                    // the compiler's output
    pub body:         CodeBody,             // what the load puts in the code store
    pub constants:    Vec<TaggedValue>,     // constant pool; the load moves it to the descriptor
    pub links:        Rc<LinkTable>,        // the unit's globals, linked at load (§3); to the descriptor
}

pub struct CodeBody {                      // Send + Sync (C11, #946)
    pub id:           CodeObjectId,
    pub name:         Option<Arc<str>>,     // for debugging/error messages
    pub instructions: Vec<Instruction>,
    pub num_regs:     u16,                  // registers needed
    pub arity:        Arity,                // fixed / variadic
    pub source_map:   Vec<(usize, Option<SourceLocation>)>, // pc → source loc, or none (#792)
    pub register_roots: Option<RegisterMaps>, // pc → id of a possible-root bitset in the unit's table
    pub escaped:      Escaped,              // the unit's escaped bit, an Arc<AtomicBool> its members share (#943, #946)
}

pub enum Arity {
    Fixed(u16),          // exactly N args
    Variadic(u16),       // at least N args; rest collected into a list
}
```

Loaded code is a heap object, its descriptor (#942), which holds its
constants and its unit's link table, and owns the entry of the heap's code
store that holds the body, the `CodeBody` above: the load moves the
constants and the link table out of the `CodeObject` into the descriptor
and puts the body alone in the store (#946). `VmState::code_slots`
names each descriptor, weakly, in the slot its `CodeObjectId` gives
(`docs/GC_DESIGN.md` §5.2).

`source_map` is sorted by pc, and an error at a pc reports the last entry at
or before it. Codegen adds an entry before the code of each expression that
has a location, but not of a constant or a local variable, whose code cannot
fail (#1410), and again before an instruction that follows its operands'
code and can fail (a call, an apply, a global store), where a call with no
location of its own takes the nearest enclosing expression's in the same
procedure (#792). With neither, it adds an entry of no location if the map
has an entry already, so the instruction does not report an expression
before it; the error's report stops there, as at a pc before the first
entry. A procedure with no entry keeps an empty map, and the report skips
its frame for its caller's. It skips the frame of code from a library Patina
comes with too, told by the file the entry names, so an error under `map` or in
a converter `parameterize` calls is reported at the program's call (#806).
Where no frame is the program's, the innermost of those is reported.

`register_roots` names the registers live at each pc (#1410). Collection and
continuation capture clear excluded slots; ordinary instruction dispatch
does not consult the maps. It is a dense index, one `u16` per pc, into the
unit's deduplicated bitsets, with `0xFFFF` at every pc no frame can be
suspended at (#905). Runtime stubs map every register live at every pc;
`None` retains all registers for hand-built code. See `VM_COMPILER.md` §10.4.

The compiler names code by a label, which `MakeClosure` in the code around it
uses too. `VmState::load_unit` gives each code object a slot and an id in
place of its label, and a descriptor (a `T_CODE` object) that holds
its constants and its unit's link table; it rewrites each `MakeClosure`'s
label to the index of the child's descriptor in the maker's constants
(§4.3), so it makes each descriptor after the ones it holds. A slot whose
code has been let go is given to later code with the next generation, so the
store grows with the code loaded at once rather than with all the code ever
compiled (#352). A lookup checks the generation: an id naming code that has
gone finds nothing rather than whatever took its slot, and an empty slot
holds nothing. A slot that has used every generation is not given out
again, so ids never repeat. Before it answers, it links the unit's table in
the namespace the unit was compiled in (§4.1, #836), so no read goes through
an unlinked entry. It answers the unit as a `LoadedUnit`, its id and its top
descriptor with an `AssertNoGc` window open over them, since until a frame
holds its code nothing roots its descriptors (the slots hold them weakly),
and only the table they hold traces the placeholders it linked; `execute`,
`execute_nested` and `execute_lent` (a load stub's lent load, #948) close
the window once they have pushed the unit's frame.
For `eval` the window stays open until the unit's top descriptor is in the
stub frame's `CALLEE` register, which the frame enters with no closure
(#943), since nothing roots the descriptor before then (#836;
`docs/GC_DESIGN.md` §7, the windows S1 and S2).

What one compilation produces — a top-level form's code and the code of the
lambdas in it — is loaded as a unit (#338). A unit's code lives while any of
its descriptors is marked: by a frame, a captured continuation, a closure,
the running code or another member's constants (#943). Each unit has an
escaped bit its members share, which `MakeClosure` and a capture over one of
its frames set; a finished form whose unit never escaped is released at once,
with no collection, and an escaped one lets each member go after the
collection that finds its descriptor dead (the code-release hook). A unit's
link table is traced from its descriptors, never from the code store
(`docs/GC_DESIGN.md` §5.2, "Code liveness").

### 2.4 Flat Closures

```text
a + 0    code     the code's descriptor, a T_CODE object (#943)
a + 8    fv₀      captured values, indexed by slot
a + 16   fv₁      … as many as the descriptor counts
```

A headerless object of the collector's small-object space since GC stage
5c.4 (#1055), named by the word `a | 110` (`docs/VM_DECISIONS.md` §3). The
closure holds its code's descriptor, which keeps the code loaded while the
closure lives and counts the closure's free variables, and no environment:
its code reads its globals through its unit's link table.

Free-variable analysis at compile time determines which variables are captured.
Assigned local variables are boxed in a `MutableCell`, a 16 B object of the
collector's blocks (GC stage 5c.10), at the binding site; the cell pointer is
what gets captured. A local procedure bound once is not (#1410,
`VM_COMPILER.md` §7.4).

---

## 3. Instruction Encoding

Each instruction is a Rust enum variant. The VM does not use a binary wire format
— instructions live as `Vec<Instruction>` in `CodeObject`.

```rust
pub type Reg = u16;         // register index (frame-relative)
pub type ConstIdx = u32;    // index into CodeObject::constants
pub type LinkIdx = u32;     // index into CodeObject::links (patina_core)
```

An instruction that names a global — `LoadGlobal`, `StoreGlobal`, `Define`,
`CallPrimitive` and the inline opcodes of §4.5 — carries a `LinkIdx`, not
the name: an index into its code unit's link table (`CodeObject::links`),
one table per unit, made by the compiler and shared by every member of the
unit. The table holds the unit's global spellings, each once, and, once
`VmState::load_unit` has linked it, the binding record each one names in the
namespace the unit was compiled in, which the global instructions read
(§4.1). Whatever needs an operand's name (a definition, the cold read and a
store the record cannot resolve, an unbound-variable error, the
disassembler, the tracer) reads it there (#836).

---

## 4. Instruction Set

### 4.1 Load / Store

| Instruction | Operands | Semantics |
|---|---|---|
| `LoadConst` | `dst: Reg, idx: ConstIdx` | `dst ← constants[idx]` |
| `LoadImmediate` | `dst: Reg, val: TaggedValue` | `dst ← val` (fixnum/bool/char/null inline) |
| `Move` | `dst: Reg, src: Reg` | `dst ← src` (register copy, covers local loads) |
| `LoadClosure` | `dst: Reg, slot: u16` | `dst ← current_closure.free_vars[slot]` |
| `LoadSelf` | `dst: Reg` | `dst ← current_closure`, in the code of a procedure bound once (`VM_COMPILER.md` §7.4) |
| `LoadGlobal` | `dst: Reg, link: LinkIdx` | `dst ←` the binding the unit's link table's entry `link` links (error if unbound) |
| `StoreGlobal` | `link: LinkIdx, src: Reg` | that binding's cell `← src` (error if unbound) |

Both global instructions read through the unit's link table (#836, which
replaced Track P P4's per-site inline cache). `VmState::load_unit` links
each entry, before any read goes through it, to the binding record its name
has in the namespace the unit was compiled in (`LinkTable::link_in`,
`Environment::link_record`): the namespace's own record, or an import's,
which names the exporting library's cell; in a host namespace (#835) a
read-through record over the parent's record; for a name the namespace does
not bind yet, a placeholder, which a later `define` or import of the name
adopts, keeping its word; and for a name the namespace reaches by a visible
scoped definition, the heap's by-name record (which served a name it reached
by a macro-expansion alias too, until #837's second PR deleted the alias;
the record outlives that stack, #837's D5, #892). A debug build
refuses a link in any other namespace than the one the unit was compiled in.

`LoadGlobal` follows `link[k] → record → cell → value` under one shared
borrow of the heap, with one compare against `UNBOUND` (`LinkTable::get`):
every own and imported variable answers there. A placeholder, a read-through
record, the by-name record and that of a name which has become a keyword hold
`UNBOUND` in their own cell and take the
cold read (`LinkTable::read_cold`), which answers a read-through record's
parent unless the host namespace now reaches the name by a visible scoped
definition, and otherwise reads the name in the table's
namespace, as `Environment::get` does; nothing binding it is the
unbound-variable error, a keyword is an error that names it (#1624), and
neither is remembered. `StoreGlobal` resolves
the cell the same way (`LinkTable::assignee`: the record's own cell when it
holds a binding, or a read-through record's parent's), marks the primitive
the store replaces (§4.5) and then stores (#852's order); anything else, a
placeholder among them, is stored by name in the table's namespace, where an
unbound name is the error. Redefinition stores into the cell, and a
definition over an import or an import over a definition re-points the
record, never the entry, so a linked read always sees the current binding.
The table is invisible to the ISA: operands, semantics and error behavior are
as they were. The hot paths read nothing of the table but the entry; the cold
paths read the operand's name (§3). An entry pass 5 pinned to the record a
linked operand names (#837; `VM_COMPILER.md` §10.5) is the exception:
`link_in` leaves it, and the cold read and store never go by its name, so
a read or store that its record cannot answer is the unbound-variable
error. A pinned entry is an early-bound operand's or a relinked one's. The
two read and store alike; they differ only at compile time, where a
relinked callee takes no fast path (`VM_COMPILER.md` §10.5). The desugarer
makes both: an early-bound one for a template's reference to a binding the
use site imports too, and a relinked one for a reference to a binding its
library holds privately or the use site means something else by.

### 4.2 MutableCell Operations

For variables that are mutated after being captured by a closure (letrec*
semantics, `set!` on captured vars).

| Instruction | Operands | Semantics |
|---|---|---|
| `AllocCell` | `dst: Reg, src: Reg` | Allocate `MutableCell(src)` on heap, store pointer in `dst` |
| `ReadCell` | `dst: Reg, cell: Reg` | `dst ← *cell` (read through MutableCell) |
| `WriteCell` | `cell: Reg, src: Reg` | `*cell ← src` (write through MutableCell) |

### 4.3 Closure Creation

| Instruction | Operands | Semantics |
|---|---|---|
| `MakeClosure` | `dst: Reg, code: ClosureCode, free_vars: Vec<Reg>` | Read the child's descriptor from the running code's constants at `code`'s index, allocate a closure of the descriptor, its free variables `regs.map(\|r\| reg[r])` written in place (the descriptor counts them), store its word in `dst`, and set the unit's escaped bit |

`code` is the child's label as pass 5 emits it, and the index of the child's
descriptor in the maker's constants once `load_unit` has loaded the unit
(§2.3); the dispatch loop reads only the latter.

`free_vars` is a list of register indices whose current values are captured.

### 4.4 Control Flow

| Instruction | Operands | Semantics |
|---|---|---|
| `Jump` | `target: usize` | `pc ← target` |
| `JumpIf` | `cond: Reg, target: usize` | `if reg[cond] != #f: pc ← target` |
| `JumpUnless` | `cond: Reg, target: usize` | `if reg[cond] == #f: pc ← target` |
| `JumpUnlessShadowed` | `form: ControlForm, target: usize` | `if form's procedure is not shadowed: pc ← target` |

All Scheme values except `#f` are truthy (R7RS §6.3).

`JumpUnlessShadowed` is the guard in front of the sequence a head-position
`call-with-values` or `dynamic-wind` compiles to (§4.6 and §7.3, #442). Pass 5
emits the sequence where the operator is *bound* to the form's procedure when
the site is compiled — a renamed import and a library template's early-bound
reference included, the latter judged by the record it links (`car@linked`,
#837), a program's own definition of the name not, nor a name answered
by name alone (the name-only view of a scoped definition), nor a relinked
operand — and puts the ordinary `LoadGlobal` + `Call` of the operator
between the guard and the sequence. `VmState::shadowed_controls` holds
one bit per form, set when any
global binding holding the form's procedure is given another value; every
writer of a value reports that, as it does for `CallPrimitive`'s shadow bits
(§4.5). Clear, the operator is still the procedure and the site jumps to the
sequence; set, it falls through and calls whatever the operator holds now. The
bit is VM-wide and one-way: once any binding of the procedure is rebound, every
site of that form takes the ordinary call for the rest of the run.

### 4.5 Function Calls

| Instruction | Operands | Semantics |
|---|---|---|
| `Call` | `func: Reg, args: Vec<Reg>, dst: Reg` | Non-tail call; push frame, copy args to callee params |
| `TailCall` | `func: Reg, args: Vec<Reg>` | Tail call; reuse frame, no stack growth |
| `Apply` | `func: Reg, args: Vec<Reg>, dst: Reg` | Like `Call` but last arg is spread as a list |
| `TailApply` | `func: Reg, args: Vec<Reg>` | Like `TailCall` but last arg is spread as a list |
| `Return` | `val: Reg` | Pop frame, write val to caller's return_reg |
| `CallPrimitive` | `func_id: PrimitiveFnId, link: LinkIdx, args: Box<[Reg]>, dst: Reg, entry: PrimitiveEntry` | Call primitive directly without pushing a frame — but for a resumable primitive that asks for a call, which pushes `resume_stub`'s frame to make it and return the primitive's value to `dst` (§4.8); `link`, the global the callee resolved from, supports the redefinition deopt (below) |

**What a primitive call need not ask again** (#1425). `entry` is the
primitive's handler where the primitive takes the context (`PrimitiveFn::new_cx`)
and takes as many arguments as the site passes, and nothing otherwise. The
loader fills it in (`VmState::enter_primitives`), so a call through it finds no
handler and counts no arguments: it reads its registers and calls. A site with
none, of a wrong count among them, goes the general way, and has its error
where the call is made. Two things take an entry's site off the short way, each
a bit per primitive: the program has rebound the name (`shadowed_primitives`,
below), or a host has put another primitive in the registry under the same
qualified name since the code was loaded (`replaced_primitives`).

**Inline primitive opcodes** (Track P P3). Fixed-arity fast paths for the
hottest primitives, emitted only when the callee is a `GlobalRef` that
resolved to that primitive at compile time *and* the call site has the exact
arity; all other shapes use `CallPrimitive`. Every opcode carries the same
`(func_id, link)` pair as `CallPrimitive`.

| Instruction | Fast path | Falls back when |
|---|---|---|
| `Add` / `Sub` / `Mul` | both fixnums, no overflow → machine op; both flonums, out of the loop (below) | any other pair of operands, overflow (handler promotes to bignum), type error |
| `Cons` | always (`alloc_pair`) | rebound name only |
| `Car` / `Cdr` | native pair | non-pair (handler raises the type error) |
| `Cxr` | a pair at every step of `path`, for `caar` to `cddddr` | a step that finds no pair (handler raises the type error) |
| `Test` | by its `test`, a `TestOp` (the next table); `dst ← #t` or `#f` | by its `test` |
| `VectorRef` | vector + in-bounds fixnum index | wrong types or out of bounds (handler raises) |
| `VectorSet` | vector + in-bounds fixnum index; `dst ← unspecified` | wrong types or out of bounds |

| `TestOp` | Of | Fast path | Falls back when |
|---|---|---|---|
| `Not` | `a` | always (truthiness test) | rebound name only |
| `NullP` / `PairP` / `VectorP` / `SymbolP` | `a` | always (the word's tag) | rebound name only |
| `Eq` | `a`, `b` | always (the words compared, no heap read, #1025) | rebound name only |
| `Lt` / `Gt` / `Le` / `Ge` / `NumEq` | `a`, `b` | both fixnums → machine compare; both flonums, out of the loop (below) | any other pair of operands |
| `ZeroP` | `a` | a fixnum | any other operand |
| `LtLiteral` / … / `NumEqLiteral` | `a`, and a fixnum of 16 bits in the place of register `b` | a fixnum | any other operand |

A predicate that joins them is a variant of `TestOp`, an answer in the dispatch
loop (`test!`) and a name in `inline_op_for` (#1425). Until then each was an
instruction of its own, `Lt` and `NullP` among them.

The fallback for every opcode is `exec_call_primitive` — the same registry
handler the generic path calls — so results, numeric promotion, and error
messages are identical by construction, not by parallel implementation.

Two flonums are answered between the two, by `flonum_op` (5f.2, #1058):
the call the fallback makes, with no handler, context or arity check behind
it. It runs `Heap::flonum_add` and its fellows, which the handler's own
arithmetic answers two flonums by, so the two cannot differ. `TestJumpUnless`
takes the same way for the comparisons. The flonums' code is a function of its own
because in the dispatch loop it cost programs that use no flonum: `tak` took
3.3% more instructions, against 0.1%. A flonum with a fixnum is the
handler's.

**Operand placement and fused forms** (Track P P5). Resolved-primitive call
sites whose arguments are all atoms read local-variable operands *in place*
(no staging `Move`s — `CallPrimitive` and the inline opcodes accept
arbitrary registers; staged temps remain for any call with a non-atomic
argument, preserving evaluation order). On top of that:

| Instruction | Operands | Semantics |
|---|---|---|
| `AddImm` / `SubImm` | `a: Reg, imm: TaggedValue, dst: Reg` + deopt pair | The register op with a fixnum-literal *right* operand absorbed (`(+ x 1)`, `(- x 1)`); a comparison absorbs one too, as a `Literal` test, if it fits 16 bits; same fast/fallback split as the register form. Right side only, even for the commutative ops — the deopt passes `[a, imm]` to whatever the name is bound to, and a rebind need not be commutative. |
| `TestJumpUnless` | `test: TestOp, a: Reg, b: Reg, dst: Reg, target: usize` + deopt pair | Fused predicate + branch, always emitted with the plain `JumpUnless dst` still at the next pc. Fast path: write `dst`, then jump to `target` (test false) or over the `JumpUnless` (test true) — one dispatch instead of two. `test` is as in `Test`, and so is what `b` is. |

One instruction covers every predicate rather than one variant per
predicate, so there is a single fused-branch arm, deopt path, and emission
site, and it answers as `Test` does, by the same code. Its slow paths fall through to the
kept `JumpUnless`, which is therefore both the deopt landing and the slow
path's branch.

Only a predicate feeding a branch fuses; the same predicate used as a value
(returned, bound, passed) stays a `Test`.

Pass 5 also threads branch tails to their `Return` in place (`Jump → Return`
becomes `Return`; `Move d←s; Jump → Return d` becomes `Return s`), replacing
instructions without moving any pc, so an `if` in tail position returns in
one dispatch per arm.

**Primitive redefinition deopt.** Emitting `CallPrimitive`/inline opcodes
assumes the global still binds the primitive at run time. That assumption is
checked, not trusted: `Define`/`StoreGlobal`, an import, and a host's
definition through `Backend::define_in`, or the deprecated `define` (#673,
#839), set a per-primitive bit in
`VmState::shadowed_primitives` when they take a primitive from a binding that
code compiled before may stand on, and
every fast path tests its bit (one load+mask) before firing. A definition
marks by the environment's own binding, the only one a fast path compiled
there stands on (`define_global`), and the namespace notes on the heap which
primitive that is. A definition over an import, or an import,
leaves the exporter's cell as it is and gives only this namespace's record
another, so it marks where code compiled in the namespace relies on the record,
which the compiler notes in it when it gives a call a fast path (`rely_on`,
#1482). So a program that defines a `car` of its own before it uses the name
marks nothing, and its libraries' `car` stays fast. The expander binds names
too, by a `define-syntax` and by an import that stands behind a definition in
one form (#1642). The namespace notes those in the same way, and the machine
marks them before the program runs again (`VmState::mark_hidden_primitives`).
A call compiled before then reads the name, and is an error while that is a
keyword (#1624).
What is written into a cell
marks always, since other namespaces' records may name the cell. A set bit routes
the call through the binding the site's `link` links in the frame's unit's
table, read as `LoadGlobal` reads it, and full call dispatch, which is exactly
the pre-P2 behavior; the table is read only on this path, so the unshadowed
one reads no table. See
`PRD/TRACK_P_PERFORMANCE_PRD.md` §P3 for the design space if this ever needs
revisiting (immutable library bindings, optimize levels, n-ary
canonicalization).

**Call dispatch order** (for `Call`/`TailCall`):
1. A closure: push its frame, or reuse this one's in tail position
2. A control primitive (`vm_control_primitive`): the machine runs it
3. Any other primitive: a value, or a stub frame for one that suspends
4. A parameter object: its value, or `%parameter-set!`
5. A continuation, full or delimited

Each question of a callee that is no closure is a tag test and a compare of its
header's kind. Asking them in another order, or once for all kinds, was
measured to save nothing (#1058, 5f.3).

**TailCall codegen**: passes `arg_tmps` directly to TailCall instruction (NOT
pre-moved to r0..rn). The VM's TailCall dispatch reads all arg values first,
then writes to callee base. This avoids clobbering `func.dst` if it falls in
the param slot range.

### 4.6 Multiple Values

`(values …)` is intercepted as a control primitive (§5) and answers a value:
one argument is itself, and any other count is a `#<values>` heap object.
There is no side channel. `call-with-values` compiles
to instruction-level sequences ending in `CallWithValues` /
`TailCallWithValues`, where its operator is bound to `call-with-values`
(behind `JumpUnlessShadowed`, §4.4). Its value form runs the tail sequence
from a stub (§4.8):

| Instruction | Operands | Semantics |
|---|---|---|
| `CallWithValues` | `dst: Reg, consumer: Reg, producer_result: Reg` | Call consumer with the elements of a `#<values>` producer result, or with the result itself; result → `dst` |
| `TailCallWithValues` | `consumer: Reg, producer_result: Reg` | Tail-position variant: a tail call of the consumer, dispatched as `TailCall`'s callee is — a closure reuses the frame, a primitive runs before the frame is popped (#420) |

A continuation resumed with several values delivers the same object. Until
this was so, a `VmState::value_buffer` carried the values beside the result,
and went stale when a `values` call's result was discarded.

### 4.7 Global Definitions

| Instruction | Operands | Semantics |
|---|---|---|
| `Define` | `link: LinkIdx, src: Reg` | define `name` as `reg[src]` (top-level `define`) by name in the namespace the unit's link table was linked in, `name` the table's entry `link`; a placeholder or read-through record the load linked for it is adopted, keeping its word |

### 4.8 Miscellaneous

| Instruction | Semantics |
|---|---|
| `Nop` | No operation. Used for patching. |
| `ResumeWindJump` | Take the next step of a continuation jump that is running wind thunks (§7.3). Never emitted by the compiler: it is the whole body of the stub frame the runtime pushes under each thunk. |
| `ResumeComposableInvoke` | Take the next step of a composable-continuation invoke that is running the `before` thunks of the extents it re-enters. Never emitted by the compiler, and the analogue of `ResumeWindJump`: it is the whole body of the stub frame pushed under each of those thunks, so that the rest of the invoke is a pc a re-entering continuation restores. It is a separate mechanism rather than a use of the jump's because a jump's target *replaces* the machine and a composable invoke's *extends* it — the handlers a thunk runs under differ accordingly (`VM_RUNTIME.md` §5.3). |
| `PopHandler` | End the handler of a `with-exception-handler`, whose thunk has returned: take the newest link off the chain of handlers (`VM_RUNTIME.md` §2.5). Never emitted by the compiler — the middle instruction of `handler_stub`. A frame rather than a depth of the stack, so that a continuation captured under the handler ends it where it comes to stand (issue #922). |
| `RefuseReturn` | Refuse the return of a procedure that a Rust primitive called, where the primitive has returned already: pop the frame and raise an error a program can catch, in the frame that called the primitive (`VM_RUNTIME.md` §4.4) and under the handlers that were in effect there. Extents of the procedure's that are still open are left first, and it runs again after each thunk (issue #1614). Never emitted by the compiler — the second and last instruction of `callback_stub`, whose frame stands for the primitive while the procedure runs. The primitive takes the value itself while it is there, so only a frame that a continuation brings back afterwards reaches this (issue #1066). |
| `ResumeRaise` | The bookkeeping a `raise` owes once its handler has returned: end the handler's run, so that it is the current one again for the rest of its thunk (R7RS 6.11), and for a non-continuable raise raise the secondary exception. Never emitted by the compiler — the middle instruction of `raise_step_stub`. A frame rather than Rust, so that a continuation captured inside the handler carries the debt: `guard`'s `handler-k` and a composable continuation captured in the handler both replay it (issue #178). |
| `ResumeForce` | What `force` owes once a delayed promise's thunk has returned (R7RS 7.3): keep the promise's value if the thunk forced it re-entrantly; take the returned promise's state for a `delay-force`, and go round again from the top of the frame if that is not done; otherwise make the promise done with what the thunk returned. Never emitted by the compiler — the middle instruction of `force_stub`. A frame rather than Rust, so that a continuation captured inside the thunk, re-entered after `force` returned, still settles the promise and returns its first value (issue #476). |
| `ResumePrimitive` | A resumable primitive's call (or collection) has returned: resume the primitive (`PrimitiveRegistry::resume`) with the state it kept and the result. If it is done, its value is what the frame returns; if it asks for another call (`patina_primitives::Step::Call`), the frame goes round again from the top with the new callee and arguments, switching to the stub for their count. Never emitted by the compiler — the middle instruction of `resume_stub`. The general form of `ResumeForce`: a primitive that calls a procedure the program gave it hands the call to the machine rather than making it from Rust, so that a continuation captured inside the call, re-entered after the primitive returned, resumes the primitive again — a parameter's converter (issue #478). A `Step::Eval`, `eval`'s or `load`'s datum, is compiled into a unit linked in its environment (#836), whose top descriptor the frame enters with no closure (#943); this instruction then releases the unit, unless it escaped, so that the code is let go as soon as nothing else needs it (issue #477). After a `CollectAtCall` it resumes the primitive with whether the collection ran in place of a result; after a `LoadLibraryAtCall`, with the library or the error its load failed with (`PrimitiveRegistry::resume_loaded`, #947), and, finding the load still in flight, as when a continuation captured in the library's body is re-entered after the load, with the library from the registry, or an error where the load never finished, so that the call returns again (#981). |
| `CollectAtCall { at }` | Collect at a resumable primitive's call (`patina_primitives::Step::Collect`, issue #639): `(gc)`'s full collection, and the collection an open that ran out of descriptors, `load`'s read of its file among them, retries after (#607). Never emitted by the compiler — the first instruction of `collect_stub`, `resume_stub`'s collecting variant. The caller waits at the call's return pc beneath the frame, which holds the primitive's state. It clears the register the call's value goes to (a liveness map keeps a call's destination from the call on), collects through `GcController::collect_at_call` — only with the defer depth at 1, and in every GC mode; elsewhere it posts the collection for the next safe point that may collect and counts it as deferred — and leaves whether it collected in the frame's `RESULT` register for the `ResumePrimitive` that follows. So `(gc)` collects before its caller's next instruction whether or not a safe point comes between. `at` is that collection's kind (`AtCall::Asked`), or `AtCall::Idle` for the one that comes before a read of standard input that would wait (5e.6, #1057), in a stub code object of its own (`resume_step::IDLE`); it is never posted, and the `ResumePrimitive` calls the read again. Or `AtCall::Room`, for the one that makes room for something large (5e.8), never posted either: in a stub of its own (`resume_step::ROOM`), whose `ResumePrimitive` calls the primitive again, or before a capture (`resume_step::CAPTURE`), followed by a `TailApply` of the capturing procedure in the `ResumePrimitive`'s place. |
| `LoadLibraryAtCall` | Load a library at a built-in primitive's call (`patina_primitives::BuiltinStep::LoadLibrary`, issue #947): the loads of `environment`, `null-environment` and `scheme-report-environment`. Never emitted by the compiler — the first instruction of `load_stub`, a variant of the resume stubs' layout (`resume_step::LOAD`). The caller waits at the call's return pc beneath the frame, which holds the primitive's state and, in `CALLEE`, the library's name. It runs the machine's loader across a re-entry boundary, with the dispatching loop's driver lent to it, so that the load collects (4e.8b, #948; `docs/GC_DESIGN.md` §7), marks the load in flight in the frame's `EVAL` register while it runs, with a mark of the load's own, and leaves the library, or the error its load failed with, for the `ResumePrimitive` that follows — in the frame that still holds that mark: a continuation re-entered during the load that restores another call's frames in its place has left the load, which delivers nothing, and control goes on in the restored frames (#981, #1066). A body that fails leaves its frames above the stub: the instruction resumes the primitive with the failure itself, raises an error it answers over them, and otherwise drops them, with the handlers and prompts they installed, and goes on in the stub frame. It clears nothing of the caller's. |

**Twelve** instruction sequences are likewise never emitted by the compiler but
built by the runtime as whole code objects: the two one-instruction stubs
above (`wind_jump_stub`, `invoke_step_stub`), the two-instruction stub an
**abort** lands on (`abort_handler_stub`, #1029 — one code object per shape
of the handler's call: `TailCall handler(val)` for one value, `TailCall
handler(val, val2)` for two, which spares the protocol's usual abort of a
value and a continuation a list, and `TailApply handler(vals)` for any other
count; the handler called in tail position of its prompt's call with the
abort's values; until then `Call handler(val, k)` / `Return`; and since
#981 a `Return` after the tail call, below), the three-instruction stub
`with-exception-handler` runs its thunk in (`handler_stub`, #922 — `Call thunk` /
`PopHandler` / `Return`), the two-instruction stub that stands for a Rust
primitive while a procedure it called runs (`callback_stub`, #1066 — a `Call`,
which no frame runs, since each starts past it, and `RefuseReturn`), the three-instruction stub a
**raise** runs its handler in (`raise_step_stub` — `Call handler(exception)` /
`ResumeRaise` / `Return`, which is what makes everything the raise still owes
a pc), the three-instruction stub `force` runs a delayed promise's thunk in
(`force_stub`, #476 — `Call thunk` / `ResumeForce` / `Return`, where
`ResumeForce` settles the promise or, for a `delay-force`, sends the frame
round again with the next thunk), the three-instruction stub a resumable
primitive's call runs in (`resume_stub`, #478 — `Call callee(args…)` /
`ResumePrimitive` / `Return`, one code object per argument count up to three,
and `Apply callee args` over a list past that, all with the same window so a
frame can change stub between calls), the three-instruction stub a resumable
primitive's collection runs in (`collect_stub`, #639 — `CollectAtCall` /
`ResumePrimitive` / `Return`, with `resume_stub`'s window, so a frame can go
from a call to a collection and back), the three-instruction stub a built-in
primitive's load runs in (`load_stub`, #947 — `LoadLibraryAtCall` /
`ResumePrimitive` / `Return`, with the same window), the six-instruction stub
the **value form** of `dynamic-wind` runs
(`value_wind_stub`) — `Call before` / `PushWind` / `Call body` / `PopWind` /
`Call after` / `Return`, the same instructions in the same order that pass 5
emits for head position (`gen_inline_control` in `pass5_codegen.rs`),
differing only in an unconditional `Return` and a dedicated discard slot for
the two thunk results — and the three-instruction stub the value form of
`call-with-values` runs (`value_cwv_stub`, #442) — `Call producer` /
`TailCallWithValues consumer` / `Return`, head position's tail sequence. A
`Return` after a tail call, here and in the abort's stub, is reached only
where the callee was a primitive that has returned and a continuation
captured beneath it brings a value back: an `import` that `eval` or `load`
ran from Rust (#981). The value-form
stubs exist so that work the runtime owes after a thunk returns is a *pc* a
captured continuation restores, rather than a Rust frame it cannot.

---

## 5. Control Primitives (Continuations, Exceptions, Values)

Continuation and exception operations are **not ISA instructions**. They are
handled as **VM control primitives** — intercepted at `Call`/`TailCall` dispatch
time before normal call resolution.

The `VmControlPrimitive` enum:

| Variant | Scheme form |
|---|---|
| `DynamicWind` | `dynamic-wind` |
| `CallWithContinuationPrompt` | `call-with-continuation-prompt` |
| `AbortCurrentContinuation` | `abort-current-continuation` |
| `CallWithCurrentContinuation` | `call/cc` |
| `CallWithComposableContinuation` | `call-with-composable-continuation` (#1029) |
| `DefaultPromptHandler` | none: what an abort calls for a `#f` handler (#1029) |
| `Values` | `values` |
| `CallWithValues` | `call-with-values` |
| `Apply` | `apply` |
| `WithExceptionHandler` | `with-exception-handler` |
| `Raise` | `raise` |
| `RaiseContinuable` | `raise-continuable` |
| `Error` | `error` |
| `Exit` | `exit` |
| `Force` | `force` |

These are detected via `vm_control_primitive()` which checks if a function value
matches a known control primitive, then dispatched via `handle_control_primitive()`.

---

## 6. Tail Call Semantics

Tail call elimination is **mandatory** per R7RS §6.11.

The compiler detects tail position during compilation:
- The body of a `Lambda` is in tail position.
- The last expression of a `Begin` in tail position is in tail position.
- The consequent and alternate of an `If` in tail position are in tail position.
- An `App`/`Apply` in tail position emits `TailCall`/`TailApply`.

`TailCall` reuses the current frame so the call stack does not grow for
tail-recursive loops.

---

## 7. Continuation Semantics

### 7.1 Stack Snapshot Model

A capture copies the register stack's words, frames and registers together,
and the winds and prompts, each an extent (a heap
vector), and the exception handlers' chain, a word, into the payload of one heap
object (§7.4, #945).

```
capture:  one heap object: head (extents, handlers, fixnums), re-entry ids, copy of the stack's words
invoke:   copy the words back, restore the extents, run wind transitions, deliver value
```

### 7.2 Prompt Stack

```rust
pub struct PromptFrame {
    pub tag:                     TaggedValue,
    pub stack_depth:             Depth,
    pub handler:                 TaggedValue,
    pub dst:                     Reg,
    pub dynamic_wind_depth:      usize,
    pub handlers:                HandlerChain,  // in effect where the prompt was made
}
```

`HandlerChain` is the exception handlers in effect as one word, the newest link of a
chain of immutable heap objects (`VM_RUNTIME.md` §2.5).

### 7.3 Dynamic Wind

The VM maintains a `Vec<DynamicWindRecord>`. Each record is one `dynamic-wind`
call: its thunks, and the exception handlers and prompts that call had.

```rust
pub struct DynamicWindRecord {
    pub id:       u64,
    pub before:   TaggedValue,
    pub after:    TaggedValue,
    pub handlers: HandlerChain,
    pub prompts:  usize,          // how many were live
}
```

Records are minted only by `PushWind` and popped by `PopWind` or by a
continuation jump's travel; `ResumeWindJump` and the composable-continuation
invokes re-push records that already exist. Nothing needs the frame depth a
record used to carry, and it no longer has one.

Invoking a full continuation *travels* between the live wind stack and the
target's, one thunk per step: leave the innermost extent the two do not share
(pop the record, run its `after`), then enter the target's remaining extents
outermost first (run `before`, push the record when it returns). Each thunk
runs as an ordinary call under a one-instruction stub frame
(`ResumeWindJump`), which is what makes "the rest of the jump" a resumable
frame rather than a Rust call — a continuation captured inside a thunk
captures the stub, and re-entering it finishes the thunk and then the jump.

Each thunk also runs under `handlers` — its *own* call's, not those in effect
at the jump. R7RS 6.10 puts the thunks in the dynamic environment of the
`dynamic-wind` call, and 6.11 puts the exception handlers in that environment;
together they are the `finally` rule of Track L §6. The prompts are in it as well:
an `after` thunk that a jump runs finds only the first `prompts` of them (#1273).

### 7.4 Continuation Storage

A continuation is one heap object whose payload is words (GC stage 4e.5,
#945; in the collector's blocks since 5d.6, #1056), of one kind for a full one
and another for a delimited one, written at the capture and never again. The VM lays the words out (`types::continuation`): a
head of extents, the handlers' word and fixnums, eight words of a full one and five
of a delimited one, a full one's re-entry boundary ids, then the copy
of the register stack. Core traces every word and charges the words as heap
bytes (`VM_RUNTIME.md` §2.6). Until 4e.5 continuations lived in weak side
tables on VmState behind opaque `VmContinuationRef { id, bytes }` handles.

---

## 8. GC Interaction

The VM's roots, and how the collector reaches what is not a root, are in
`docs/GC_DESIGN.md` §5.2: the registers and each frame's closure as slots;
each unit's code, constants and link table kept by its descriptors, which
frames, the running code, closures and constants mark, never by the code
store (#943); the machine's `globals`; and the dynamic stacks,
pinned. A captured continuation is no root: a heap object of words, which
the marker traces from whatever holds it (#945). Where the machine may collect,
and the windows in which it must not, are in §7 of the same document.

---

## 9. What Is Deliberately Out of Scope (Phase 2A)

| Feature | Deferred to |
|---|---|
| Profiling / type feedback | Phase 2B |
| JIT compilation | Phase 2D+ |
| Binary bytecode serialization | Phase 2B+ |
| `syntax-case` procedural macros | Phase 3 |
