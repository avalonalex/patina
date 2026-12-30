# Phase 2 VM: Settled Architecture Decisions

**Status:** Authoritative Reference — all decisions implemented and verified
**Last updated:** 2026-03-14

This document records every architecture decision for the Phase 2 VM backend.
It is the single source of truth. All other VM docs should be consistent with it.

---

## 1. Machine Architecture: Register Machine

**Decision:** Register-based VM (not stack-based).

Each frame owns a register window: a contiguous run of words on the one
register stack, after the frame's five-word header (§4). Local variables and
temporaries are accessed by index (O(1), no hash lookup). Global variables are linked once per distinct name when a
code unit loads (an operand the desugarer linked has an entry of its own,
preset by pass 5 with its record and left alone at load, #837, whether
early binding linked it or relinking; the compiler keeps the two apart and
gives a relinked one no fast path), and read by index through the unit's
link table
(#836). A
name lookup is left to `Define`; to the cold read or store of a name not yet
bound; to every read and store of a name its namespace reaches by a
visible scoped definition, which is bound and goes by name each time (and
of one it reached by a macro-expansion alias, until #837's second PR deleted
the alias);
and, in a host namespace that has such names, to the test that a name it
reads or writes through its parent is not one of them (`docs/VM_ISA.md`
§4.1).

**Why:** Register machines are easier to optimize (SSA, inlining, type
specialization). Lua 5, V8, and Chez Scheme all use register/slot machines.

---

## 2. Value Representation: Unified `TaggedValue`

**Decision:** The VM uses `TaggedValue` as its value type — the same type as the
tree-walker. No separate `VmVal`, no conversion overhead, no boundary cost on
primitive calls.

**Why:** Chez Scheme uses a single `ptr` type everywhere. One type, shared heap,
no conversion is the right baseline.

---

## 3. Closures: Flat Representation

**Decision:** a VM closure is flat: its code's descriptor, then its free
variables, inline, in one headerless object of the collector's small-object
space (GC stage 5c.4, #1055; `PRD/GC_PRD.md` §6's procedure row).

```text
a + 0    code     the code's descriptor, a `T_CODE` object (#942, #1055)
a + 8    fv₀      captured values by index, O(1) access
a + 16   fv₁
…                 as many as the descriptor counts, `8 + 8n` bytes in all,
                  padded to a granule with fixnum 0
```

Its word is `a | 0101`, its address with §5's procedure tag; in a check build
the granule's stamp sits in bits 48–63, as a pair's. The closure has no header, so its length is its descriptor's: the
descriptor's `meta` word counts the free variables its code captures, which
pass 5 records on the `CodeBody` (`num_free`) and `load_unit` hands to the
descriptor, and the collector reads that count to size the closure (the kind's
`length:` clause, `docs/GC_DESIGN.md` §3.2). A closure of more free variables
than the space's 8 KiB holds, more than 1,022, keeps them all in a vector, its
one word after the descriptor's.
`MakeClosure` writes its registers straight into the closure as it is made;
`LoadClosure` reads one word, and the funnel's store (`ClosureFree`) writes
one. A closure holds no `Rc` and needs no `Drop`.

The code is a heap object, its descriptor (#942): the constants and its
unit's link table, which it holds and traces (#943), the VM's id of the
code, and the entry it owns in the heap's code store, which holds the body
(`docs/GC_DESIGN.md` §5.2, "Code descriptors"). The body is a `CodeBody`,
the part of a `CodeObject` the load does not move to the descriptor: it
holds no heap value and no link table, and is `Send + Sync` (C11, #946); the
dispatch loop reads the running unit's link table through the running
descriptor. A frame's header holds the descriptor as its `code` word, a
closure as its `code`, and `MakeClosure` names its lambda's descriptor by an
index into the maker's constants, which `load_unit` fills. A unit's code
lives while one of its descriptors is marked, and a finished form's unit
that no `MakeClosure` and no capture escaped is released at once (#943,
`GC_DESIGN.md` §5.2, "Code liveness"): `MakeClosure` sets its unit's escaped
bit with one store, and the closure keeps no copy of the code's id, which
until 4e.3 it kept for a count of the code's live closures.

Free variable analysis runs at compile time. Variables are resolved to
`Move` (local), `LoadClosure { slot }`, or `LoadGlobal { link }` at bytecode
emission, `link` indexing the name in the code unit's link table
(`docs/VM_ISA.md` §3, #836), or for a reference the desugarer linked, the
record it linked, in a pinned entry (#837, `docs/VM_COMPILER.md` §10.5).
No runtime hash lookup for local/closure variables.

**Global variables** are never captured into a closure's free variables — `LoadGlobal`
reads them at run time through the record the unit's link table linked at
load, so a later definition or import of the name is seen
(`docs/VM_ISA.md` §4.1).

**Assigned local variables**, those a `set!` names and internal defines, are
wrapped in a heap-allocated `MutableCell` at the binding site, captured or not:
a continuation entered again restores registers, and must not undo an
assignment. Only the cell pointer is captured. A local procedure that is bound
once, a loop's or a local `define`'s, needs none (#1410, `docs/VM_COMPILER.md`
§7.4).

---

## 4. Continuations: Stack-Snapshot + Control Primitives

**Decision:**
- Continuations are captured by snapshotting the register stack and the
  dynamic state.
- A frame is a header of five words on the register stack, below its
  registers, and a snapshot is a copy of the stack's words (GC stage 4d.7b,
  #908).
- The machine's stack is a reservation of address space the size of its
  cap, which never moves and takes pages as they are written (4d.7c): a
  frame has one address for its life. A snapshot is copied out of it into
  the payload of one heap object (4e.5, #945; Continuation Storage below);
  until 4e.5 it was a vector.
- Continuation operations are **VM control primitives** intercepted at call
  dispatch, not ISA instructions.

### The frame header

```text
fp+0   ret      0, or where in compiled code it returns to (#1441)
fp+8   link     distance to the caller in bytes | nregs | flags
fp+16  code     the code's descriptor, a value (#942)
fp+24  meta     pc | return_reg
fp+32  closure  the closure, a `0101` word, or CallFrame::NO_CLOSURE
fp+40  r0 … rₙ₋₁
```

The layout is `PRD/GC_PRD.md` §11.1's, which the interpreter, JIT code and
captured continuations share (decision 8, ruled 2026-11-24). Every word is a
value or a fixnum, so a copy can be traced word by word — the `code` word a
reference to the code's descriptor since #942, which keeps its constants and
its unit's link table traced — and `link` is a
distance, so a run of frames can be copied to another place and still be
walked. `types/frame_stack.rs` has the encoding and the operations;
`docs/VM_RUNTIME.md` §2.1 has what the machine keeps beside the stack.

Until 4d.7b the frames were a vector of `CallFrame` records beside the
registers, and this section's invariant was that `CallFrame` derive `Clone`,
since a continuation cloned the vector. `CallFrame` is now a read-only view
of a header, which nothing stores.

### Control Primitives

| `VmControlPrimitive` | Scheme form |
|---|---|
| `CallWithCurrentContinuation` | `call/cc` — snapshot full stack |
| `CallWithContinuationPrompt` | `call-with-continuation-prompt` — push prompt |
| `AbortCurrentContinuation` | `abort-current-continuation` — unwind to prompt |
| `DynamicWind` | `dynamic-wind` — before/body/after |
| `Values` / `CallWithValues` | `values` / `call-with-values` |
| `WithExceptionHandler` | `with-exception-handler` |
| `Raise` / `RaiseContinuable` / `Error` | `raise` / `raise-continuable` / `error` |

### Continuation Storage

**A continuation is one heap object of words** (GC stage 4e.5, #945; ruled
2026-11-28 on #782), of one of two kinds, a full one and a delimited one: a
header that counts its words, then the words, in the collector's blocks or,
over 8 KiB, the large-object space since 5d.6 (#1056;
`patina-core/src/heap/block_continuations.rs`; a boxed slice in the object
arena until then), written once, at the capture, and never again. The
VM lays the words out (`types::continuation`): an eight-word head of its three
extents and fixnums (base, hole, exit status, flags, depths), a full one's
re-entry boundary ids, then a copy of the register stack. The heap copies the
words from the live stack straight into the object, whose top frame's pc is in
its header (`FrameStack::words_to_copy`), and lends the VM the payload once,
before any word names the object, to retire the copy's dead registers and its
hole and to make its outermost frame a bottom one. Core needs nothing of the
layout: every word is a value or a fixnum, traced as a vector's, and the
object is charged as heap bytes at the allocation, 8 a word and a header, to
a granule, and counted in L by the marker while
the object lives (D6). A reader takes the head as a `Copy` value
(`VmContinuation::read`) within an instruction and reads the stack through the
rooted handle (`VmState::arrive_full`, `finish_delimited_invoke`), so nothing
holds a copy of a payload across a call. Multi-shot comes free from the
immutability. Until 4e.5 continuations used **side tables** on VmState
(`continuation_store`, `delimited_continuation_store`), weak, of
`Rc<VmContinuation>` snapshots behind opaque `VmContinuationRef { id, bytes }`
handles, whose `bytes` charged the snapshot to the trigger (#606); they kept
`patina-core` free of the VM's types, which the words do too.

**Captured extents are heap data** (GC stage 4e.4, #944; decision 18's
interim shape, ruled 2026-11-28 on #782). A snapshot's winds and prompts
are each one immutable heap vector of its records' words
(`types::continuation::Extent`), or `()` when empty. The live stacks stay Rust
`Vec`s; a capture writes vectors, charged as heap bytes, and an arrival reads them
back. The extents are words of the continuation's head since 4e.5 (#945), which made
the continuation itself a heap object. The handlers were a third such stack until
#922.

**The exception handlers belong to the continuation** (#922, #1212). The handlers in
effect are a chain of immutable heap objects, one word, which both backends share
(`patina_core::handler_chain`), and everything that has to come back to an
environment keeps that word: a prompt, a wind record, a captured continuation. A
raise marks its handler as running and does not take it off, and a handler ends at
an instruction of the frame that installed it. So nothing asks for a count of
handlers or for the depth one was installed at, which is how #162, #1200, #1201 and
#1210 were each fixed and the next one left. A delimited capture has only the
handlers installed inside its prompt (D7 on #782), and so has a wind record it
carries: what was outside is the invoke site's, for the region's raises, its
handlers' and its wind thunks' alike (#945's question). The control-flow matrix's
`resume+outer-handler` and `abort-from-handler` rows and `prompts.scm` pin it.

**A wind thunk that a jump runs has the prompts of its `dynamic-wind` call**
(#1273): an `after` thunk cannot abort into the extent being left. A `before` thunk
still has the jump site's, since the jump has not arrived, as Gauche has it.

---

## 5. Garbage Collection

**Settled (2026-08-01):** Non-moving stop-the-world mark-and-sweep, shared by
both backends — cycles from `set-car!`/`set-cdr!` and from closure ↔
environment references are reclaimed. It ran over typed arenas until GC stage
5e.1 (#1057), and every object is in the collector's blocks since, where none
owns a Rust value. The Rust values an object names, a tree-walker closure's
frame among them, are held in the heap's host payload table by `Rc`, and are
dropped after the collection that finds their object dead, which is what
breaks a cycle through them (`docs/GC_DESIGN.md` §8).

The VM roots `VmState` (`runtime/vm_state/gc_roots.rs`). Until 4e.5 (#945) that
included the one member no heap scan could reach, the continuation side tables,
traced weakly (the heap held only an opaque `VmContinuationRef { id, bytes }`); a
continuation is a heap object of words now, which the marker traces as an edge.
A frame's closure is a value, traced like the frame's registers; until #682 it
was a bare object index, with a visitor method of its own.

**On by default** since 2026-08-03 (#11; `PATINA_GC=0` opts out), at zero
standing cost since that day's trigger redesign (#8: the decision is made
where memory is taken, at a refill of the allocation buffer since 5e.4,
#1057; a safe point reads one word, the `Mutator`'s poll word since #699,
and only at frame entries and transfer returns since #700) — see
`docs/GC_DESIGN.md` for the design, root inventory, safe-point protocol, and
staging.

**Only the driver collects, and one nested loop is lent it** (#702, #948).
The outermost dispatch loop holds the carrier's `GcDriver`; every nested loop
runs with none, under a `NoGcScope`, and collects nothing, for good, except
the loops of a load a load stub's `LoadLibraryAtCall` starts, at dispatch
level, which that instruction lends the driver through a `LentDriver` only
it can make (Q3 on #782, 4e.8b). The stub frame beneath them is suspended at
the pc past the instruction, whose map keeps every register, and the frames
beneath it at their calls' return pcs, so a collection there clears only
dead registers. The tree-walker's load at a call stays deferred (the owner's
ruling of 2026-12-01 on #977's Q3).

---

## 6. Primitives: Shared `patina-primitives` Crate

**Decision:** ~338 primitives in `patina-primitives`, shared by tree-walker
and VM, each taking the context. The 16 resumable ones (13 registered with
`PrimitiveFn::new_resumable`, and the 3 environment procedures, built-ins
registered with `PrimitiveRegistry::register_builtin`) and the 6 higher-order
ones take the `ApplyContext` trait beside it, which each backend provides.

**The signature is the context's** (#706; `PRD/GC_PRD.md` §11.3's `Prim`).
Every primitive takes the context. One that calls nothing back takes it alone;
the kind that took the heap went with the last of its files, I/O's (#706, part
12):

```rust
// A primitive that takes the context: reads and allocates through the `Cx`,
// and its arguments and value are values of it.
pub type CxHandler =
    for<'gc> fn(&mut Cx<'gc>, &[Value<'gc>]) -> Result<Value<'gc>, EvalError>;
```

- **The machine makes the context.** It does so where it calls the
  primitive, between its safe points, through `ApplyContext::call_cx`. The VM
  and the tree-walker hand the argument words over as values with no copy
  (`patina_core::heap::cx::enter_call`, `unsafe`, for the trusted crates), and
  lend the context the heap's instance, which each keeps from construction. A
  primitive that takes the context cannot call back, so it reaches no safe
  point, and nothing collects while it runs.
- **The VM calls one directly** at a `CallPrimitive` site
  (`PrimitiveRegistry::cx_handler`), with no `ApplyContext` and no `Step`
  between, since it cannot call back. The handler is found, and the count of
  arguments checked, once, when the site's code is loaded (`PrimitiveEntry`,
  #1425), and the call reads its arguments from the frame's registers. A higher-order or resumable
  primitive's call pays about 10 instructions for the check, and so does one
  that reads or that makes something large, which the machine may suspend
  for a collection and call again (`PrimitiveRegistry::may_suspend`; 5e.6
  and 5e.8, #1057).
- **Without a machine**, an embedder's own `ApplyContext` makes each context
  itself, beneath a `NoGcScope`, each word crossing through a handle
  (`NoGcScope::cross_all`), as the registry's test `Embedder` does.
- **Instance data** comes through the context's instance (`Cx::instance`):
  the command line, the features, the file system that every primitive
  opening, reading or listing a file asks (`Instance::fs`), and the current
  input, output and error ports, which a port-taking primitive called
  without its port uses (`Instance::current_port`, #618). A primitive keeps
  no port of its own.
- **Stores** go through the funnel (`Cx::store`, the ranges), and a record's
  field through its `RecordField`.
- **The datum writer** reads an object's kind through `Cx::object_type`
  and each kind through the context's accessors; it is lent no object
  (#1053). Its `_tagged` entry points
  cross a word in for a host (`NoGcScope::cross`).
- **A resumable primitive** starts and resumes with the context, and answers
  a `Step<'gc>` of its values. The step leaves the context as words
  (`Step::tagged`, `TaggedStep`), for the machine to keep where its collector
  sees them. The registry makes the context through `ApplyContext::step_cx`,
  and hands the half the `ApplyContext` beside it, which `load` asks for the
  interaction environment. A parameter's value is stored through the funnel's
  `ParamValue`, or after a converter its twin `ConvertedParamValue`, which the
  GC census counts apart.
- **A higher-order primitive** takes the context, and calls back through the
  `ApplyContext` beside it (`ApplyContext::apply_in`), whose answer is a value
  of the context. What it holds across the call stays live: the call runs on a
  nested loop with no driver, which cannot collect, and a load stub's lent
  load never starts beneath it (§5). They are `force` and `call-with-values`,
  whose Rust versions no machine runs, and `interaction-environment` and
  `jit-stats`, which only ask the `ApplyContext` a question; `member` and
  `assoc` with a comparator and `call-with-port` were too, until #1503.
  `force` stores through `PromiseBox`. A host's resumable primitive has the
  same `ApplyContext`, and may call back through it.
- **The environment procedures load at their call** (#947): `environment`,
  `null-environment` and `scheme-report-environment` are built-ins, resumable
  primitives whose step is the workspace-internal `BuiltinStep`, and ask for
  each library with `BuiltinStep::LoadLibrary`, which the machine runs from
  the stub frame (the VM's `load_stub`, the tree-walker's
  `StepResult::LoadAtCall`) and resumes them with the library or the error
  its load failed with. None of them loads from Rust. On the VM the load
  collects, with the driver `LoadLibraryAtCall` lends it (§5, #948); on the
  tree-walker it defers for good.
- **`parameterize`'s primitives call nothing from Rust** (#784):
  `%parameter-install!` takes the context alone and stores through
  `ParamValue`, and `%parameterize-swap!` stores through it too, for a list of
  parameter objects. A list with a procedure a program wrote to act as a
  parameter goes through Scheme: the swap, resumable since #817, has the
  machine call the loop (`%parameterize-each`), which calls such a procedure
  as the machine calls any. On its first use on a heap the swap has the
  machine evaluate the loop (`Step::Eval`, in an environment of `(scheme
  base)`'s exports), and the heap keeps it; so the template names nothing
  more than it did before #784, and a start compiles none of the loop. Both
  read every old value before they store any (#808, #809), and the loop makes
  each binding in a `dynamic-wind` of its own around the rest, so that an
  install left half-made undoes itself (#810, #811).
- **No heap in `patina-primitives`** (#706): a primitive reaches the heap
  only through its context. `ApplyContext` hands out neither the heap nor the
  file system, and every context comes from the machine (`call_cx`,
  `step_cx`). A host that holds a word crosses it into a context to write it
  (`patina_interpreter::format_write_tagged`), as a machine does for an error
  message.

---

## 7. Tail Calls

**Decision:** Explicit `TailCall` instruction in ISA. Compiler detects tail
positions and emits `TailCall` instead of `Call`. `TailCall` reuses the current
frame.

**TailCall arg handling:** Arguments are read into temporaries, then the VM
collects all values first before writing to callee base. This avoids clobbering
when `func.dst` falls in the param slot range.

---

## 8. Code Sharing with Tree-Walker

~80% of the codebase is reused. The VM receives `CoreExpr` from the same
frontend pipeline and compiles direct-style (no CPS transform).

| Component | Shared? | Notes |
|-----------|---------|-------|
| `TaggedValue` / `SharedHeap` | Yes | Same types throughout the machines and hosts; a primitive sees only its context's values (§6) |
| `CoreExpr` IR | Yes | VM compilation source |
| Frontend (lexer/parser/desugarer) | Yes | Unchanged |
| Library system | Yes | Backend-agnostic |
| `Backend` trait | Yes | VM implements same trait |
| `patina-primitives` (~338 prims) | Yes | Shared crate; each machine makes the context every primitive takes (§6) |
| CPS transform / `CpsExpr` | No | VM compiles direct-style |

---

## 9. String Representation: Fixed-Width Character Array

**Decision:** A string holds a fixed-width unit a character, a 32-bit Unicode
scalar value. O(1) `string-ref`/`string-set!` as required by R7RS. External
interface is UTF-8.

The characters were a `Vec<char>` until GC stage 5d.3 (#1056), and are the
string object's own words since (`docs/GC_DESIGN.md` §3.2). The owner kept
UTF-32 over UTF-8 then (D1a (a), 2026-12-23): UTF-8 would halve the bytes of
most strings, but make `string-ref` a search or need an index beside the text.

---

## 10. Compiler Pipeline

**Decision:** 2 pre-passes + 5 compilation passes, all pure stateless
transformations. See [VM_COMPILER.md](./VM_COMPILER.md).

```
CoreExpr → Quasiquote Expansion → Alpha Rename →
  Analysis → Closure Conversion → Tail Marking →
  Register Allocation → Code Generation → CodeObject
```

The alpha-rename pre-pass bridges macro hygiene (scope-set resolution) from the
tree-walker's runtime approach to compile-time resolution.
