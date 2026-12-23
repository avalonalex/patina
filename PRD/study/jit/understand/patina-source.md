# The repository as a compile source for a JIT

**Read on 2026-12-23**: `main` at `a8469135` (2026-12-23), read-only; nothing in it was built, changed or
run except the `--dump` of a release binary (arm64, Rust 1.97.1, built from that commit the same day), which I
also disassembled with `objdump`. Machine: Apple M4 Pro, macOS 27.2.

**Citations.** `file:line`, under `crates/patina-vm/src/`: `in` types/instruction.rs, `co`
types/code_object.rs, `fs` types/frame_stack.rs, `vs` runtime/vm_state.rs, `es` runtime/execution_state.rs,
`ct` runtime/control.rs, `gr` runtime/vm_state/gc_roots.rs, `be` backend.rs, `p1`–`p5` compiler/pass*N*_*.rs,
`pc` compiler/primitive_calls.rs.
`re` is `crates/patina-primitives/src/registry.rs`; `heap/` is `crates/patina-core/src/heap/`; `lib/` is
`lib/scheme/base/`. G*n* are the gaps of [`gc-contract.md`](gc-contract.md); MEAS is
[`measurements.md`](../measurements.md) (2026-12-23, same machine). **Tags:** [S] read at the source, which is what an
untagged statement is; [R] measured elsewhere in this study, not re-run; [I] inference; [P] counted here.
Instruction counts are executed arm64 instructions on the hit path, counted by script from the disassembly
[P].

## Summary

- **Small instruction set.** Of 57 variants, 35 compile inline, 6 to `Leaf` calls, 4 to `Transfer` calls; 7
  are runtime-only and 5 are never emitted.
- **A dispatch costs 60 instructions before its semantics**, 52% of `fib`; GC stages 5e–5f remove none of
  them. The count reproduces `fib`'s measured 742.3 a call to 0.2.
- **Today's interpreter is the wrong baseline.** One inlining attribute and `let` compiled in place cut it to
  0.65 of its instructions and 0.63 of its cycles [R, MEAS].
- **A call and its return cost 343 instructions in `fib`.** The fragment sequence needs about 38, plus one
  per live value [I].
- **Returns can be free** if each extent marks its frame in `link` and points its `ret` at a stub. (Checked later:
  the mark needs eight rules, and one *return floor* word needs none of them; see
  [`../checks/source.md`](../checks/source.md), D4.)
- **345 primitives, 281 true leaves by a strict count.** A call costs 235–247 instructions around the handler; compiled,
  about n + 4 to n + 8 [I].
- **Rebinding is one-way today:** one bit per primitive for the whole heap, never cleared. `WATCHED` needs a
  test in two functions, in one under variant C.
- **Every inlined primitive is a suspension point**, because a rebound one calls its replacement from that
  pc. Leave the body there; do not split the fragment.
- **Bytecode is the tier-1 source.** It is the only form that survives loading and its jumps go forward. But
  it hides loops and known callees, boxes every `letrec` name, and its root maps are not liveness.
- **The control boundary of issue 174 exists, as Rust.** It needs native shims; its ten stubs can stay
  interpreted.

## 1. Every instruction

Each arm reads operands and writes its result through a bounds check on the whole stack. "Now" includes the
60 of section 2. "Compiled" counts arm64 instructions with operands in registers, under the final encoding:
`car`, tests, `+`, `(- a 1)`, `vector-ref`, free variables and calls are `PRD/study/gc/design/DESIGN.md`
1958–2030's [S], the rest follow its rules [I]. L loads, S stores, B branches, a pair counting once; an
embedded address adds up to 3. `!` marks a cold path that can raise. *p* is the primitive's id and its global's
link. **What stops it being inline today:** **b** the accessors' borrow flag, region `Option` and address
checks (until 5e); **c** accounting per object in Rust (until 5e.4, G10); **t** tags and offsets that change
at 5f; **s** the shadow bit in a growable `Vec` (until row C and `WATCHED`, G9, G15); **a** the second
allocation buffer, out of reach (G7); **f** the top frame's pc, base and length in private fields (G5).

| Variant (`in` line) | Operands | Interpreter's steps | Now | Class | Compiled | Stops |
|---|---|---|---|---|---|---|
| `LoadImmediate` 142 | dst, val | → dst | 70 | inline | 0–1 | |
| `LoadConst` 136 | dst, idx | bounds test; constant → dst | 76 | inline | 0, or 1 (1L) | |
| `Move` 145 | dst, src | src → dst | 74 | inline | 0 | |
| `Jump` 185 | target | → pc | 63 | inline | 0–1 | |
| `JumpUnless` 191 | cond, target | compare with `#f`; → pc | 70, 73 | inline | 2 (1B) | |
| `JumpUnlessShadowed` 213 | form, target | control form's bit; → pc | 68 | inline | 0 if watched, else 3 (1L 1B) | s |
| `LoadClosure` 148 | dst, slot | frame's closure, its variable → dst | 113 | inline | 1 (1L) | b |
| `ReadCell` 164 | dst, cell | cell's value → dst | 107 | inline | 1 (1L) | b |
| `WriteCell` 167 | cell, src | src → cell | 105 | inline | 1 (1S), then the log | b |
| `LoadGlobal` 152 | dst, link | record → cell → value, `UNBOUND` test → dst | 100 | inline, cold `Transfer`! | variant R 4 (2L 1B), C 3 (1L 1B) | b |
| `StoreGlobal` 155 | link, src | cell and old value; mark a rebound primitive; → cell | 122 + mark | `Leaf`; `Transfer` once watched | call | b s |
| `Define` 659 | link, src | the same, by name | not counted | same | call | |
| `AllocCell` 161 | dst, src | new 16 B cell → dst | 141 | inline, `Leaf` refill | 7 (1S 1B) | a c |
| `MakeClosure` 177 | dst, code, free_vars | descriptor constant, n registers → closure → dst; unit's `escaped` | 174, 192, 212 (n = 0–2) | inline, `Leaf` refill | 8 + n/2 (2 + n/2 S, 1B) | a c |
| `Cons` 339 | a, b, dst, *p* | new pair → dst | 140 | inline, `Leaf` refill | 6 (1S 1B) | c s |
| `Car`, `Cdr` 348, 355 | src, dst, *p* | tag test; field → dst | 115, 116 | inline! | 4 (1L 1B) | b s t |
| `Not`, `NullP` 362, 429 | same | compare → boolean | 83 | inline | 2 (1B) as a test, 3 as a value | s |
| `PairP`, `VectorP` 436, 443 | same | tag test → boolean | 84 | inline | 3 (1B), 4 | s |
| `Eq` 331 | a, b, dst, *p* | compare words → boolean | 87 | inline | 2 (1B), 3 | s |
| `Lt`, `NumEq` 314, 322 | same | two tests; compare → boolean | 90 | inline, slow `Leaf`! | 5 (2B) | s |
| `LtImm`, `NumEqImm` 413, 421 | a, imm, dst, *p* | one test; compare → boolean | 87 | same | 4 (2B) | s |
| `TestJumpUnless` 383 | test, a, b, dst, target, *p* | one of the seven tests above → dst and pc | 89–102 | as its test | its test; dst only if live | s |
| `Add`, `Sub` 290, 298 | a, b, dst, *p* | two tests; checked result → dst | 96 | inline, slow `Leaf`! | 5 (2B) | s |
| `AddImm`, `SubImm` 397, 405 | a, imm, dst, *p* | one test; same | 92, 93 | same | 4 (2B) | s |
| `Mul` 306 | a, b, dst, *p* | two tests; same | 99 | same | 8 (2B) | s |
| `VectorRef` 451 | v, i, dst, *p* | tag, index, bounds; element → dst | 151 | inline! | 10 (2L 3B) | b s t |
| `VectorSet` 460 | v, i, val, dst, *p* | same; val → element | 160 | inline! | 10 (1L 1S 3B), then the log | b s t |
| `Call` 222 | func, args, dst | section 3 | 229–250 | inline for closures, else `Transfer`! | section 3 | b f |
| `TailCall` 229 | func, args | section 3 | 234–306 | same | section 3 | b f |
| `Return` 244 | val | section 3 | 114, 129 | inline | 5 (1L 1B) | f |
| `CallPrimitive`, `-Direct` 255, 269 | *p*, args, dst | section 4 | 235, 247 + handler | `Leaf` or `Transfer`! | section 4 | s |
| `Apply`, `TailApply` 235, 238 | func, args, (dst) | spread the last list into a `Vec`; call | not counted | `Transfer`! | call | |
| `CallWithValues`, `TailCall-` 475, 482 | consumer, producer_result, (dst) | unpack the values into a `Vec`; call | not counted | `Transfer`! | call | |
| `PushWind` 497 | before, after | handler extent, record → wind stack | 91 + extent | `Leaf` | call | |
| `PopWind` 502 | | pop the wind stack | 65 | `Leaf` | call | |
| `ResumeWindJump` 517, `ResumeComposableInvoke` 542, `ResumeRaise` 570, `ResumeForce` 588, `ResumePrimitive` 610, `CollectAtCall` 631, `LoadLibraryAtCall` 654 | a stub's registers | rest of a runtime operation | | runtime-only | none | |
| `JumpIf` 188, `AbortToPrompt` 671, `CaptureComposable` 677, `InvokeContinuation` 684, `Nop` 692 | | working arms the compiler never emits [P, searched] | | interpreter | none | |

**Shadowed sites.** Any variant with *p* may find its primitive rebound and call a closure from that
pc, so `suspends_after` maps the pc after each (`p5`:636–699), and a site followed by the `Return` of its
result must stay a tail call (`ct`:4883–4894). Making that call from compiled code would cost each site a
resume entry, so a fragment. Leaving for the interpreter there keeps fragments whole; `WATCHED` later removes
the test [I].

## 2. What a dispatch costs

`dispatch_one_instruction` (`vs`:2985) is a real call on every instruction [P]:

| Fixed part | Instructions | What removes it, short of a JIT [I] |
|---|---|---|
| arguments, call, prologue, epilogue | 25 | inlining it into the loop |
| writing `Ok(None)` and testing `Result<Option<_>>` twice | 9 | the same |
| `refresh_code`'s compare (`es`:1021) | 3 | switching code only at calls and returns |
| pc load and store, stack base | 5 | locals |
| body, length, bounds check, instruction address | 7 | an instruction pointer |
| tracer `Option`, twice (`vs`:3013, 4084) | 4 | a second loop for traced runs |
| opcode, table, indirect branch | 7 | nothing; it is the interpreter |
| **total** (19 loads, 9 stores, 9 branches) | **60** | |

A JIT removes all 60; 5e–5f remove none. Within the arms:

- **5e removes** the borrow flag (8 instructions shared, 7 exclusive), the region `Option` (3) and each
  address check (5–6), about 28 of `LoadClosure`'s 53, and the accounting, about 16 per pair or cell. That is
  roughly a tenth of `nboyer`'s instructions [I].
- **Row C replaces** the shadow test, 4 while no primitive is rebound and 8 after, with a compare of the
  cell's value, no cheaper in the interpreter [I].
- **There is no poll per instruction** (`vs`:2587): 7 instructions at frame entry (`vs`:2739).
- A change of code adds 15 (`switch_code`, `es`:1032).

**Checks.** Counted, `fib` is 742.5 instructions a call over 6.5 dispatches; measured, 742.3 and 102 cycles
(R7RS `fib`, n = 27, this binary) [R]. `tak` and three loops leave 31–41 a tail call: the one `memcpy`, which
is outside the binary. With the opcode histogram of 2026-09-30 (`PRD/study/gc/understand/jit-readiness.md`
46–57), `nboyer` averages 126 a bytecode [I].

**The interpreter can still move.** `#[inline(always)]` on that one function gives 0.76 of the instructions
and 0.74 of the cycles (geomean, 36 R7RS programs); with `let` compiled in place, 0.65 and 0.63 [R, MEAS §2].
`fib` falls to 0.713 of its instructions, 33 a dispatch: the first two rows [I].

## 3. Calls and returns

R is the callee's register count, n the arguments, m the caller's live values.

| Transition | Stack words read / written | Now | All loads / stores | Fragment [I] |
|---|---|---|---|---|
| `Call`, own code (`fib`: n 1, R 13) | 2 + n = 3 / 6 + R + n = 20 | 229 | 60 / 36 | 33 + m |
| its `Return` | 5 / 1 | 114 | 32 / 14 | 5 |
| `Call`, other code (n 2, R 8) | 4 / 16 | 245 | 70 / 38 | 30 + m |
| its `Return` | 5 / 1 | 129 | 37 / 18 | 5 |
| self `TailCall`, n 2 | 1 + n = 3 / 1 + n = 3 | 234–244 | | moves + 3 |
| other `TailCall`, n 2 | 2 + n = 4 / 2 + n = 4 | 296–306 | | 19 |

**`Call`** (`vs`:3213) reads the closure's code word, compares it with the running code, else reads the
descriptor; checks arity; writes the caller's pc, five header words and R fill words (`fs`:883); copies the
arguments; polls (`ct`:186–228). **`TailCall`** (`vs`:3244) copies the arguments through a 16-word buffer,
which a `memcpy` first initialises (31–41 instructions, 5% of a counting loop), then writes `closure`, and
`code` if it changes (`ct`:4775, 4805). **`Return`** (`vs`:3320) reads the result, `link` and `meta`, tests
the exit depth, reloads the caller's pc and code, writes one register and sweeps extents.

**The fragment**, for `fib`: tag test and two dependent loads 5; next pc 2; header 8; argument 1; `fp`,
count and branch 3; at entry, count 2, stack limit 4, `nregs` 1, fill 7; return 5 (`ldp`, `ubfx`, `sub`,
`mov`, `br`). With its arithmetic, a compiled `fib` call would take about 55 instructions against 742 [I]. The
C model in MEAS §3, written separately, runs 52 with windows filled and 47 without, in 10 and 5.4 cycles
against 102; Chez takes 24.5–33.5 instructions [R]. The model leaves out rebinding tests and what a return
owes.

**The fill** nearly doubles a compiled call's cycles in that model. It could go if every map listed only slots
already written [I]. Today's list a call's `dst` while the callee runs (`p5`:534), and may list a slot that
only one branch wrote (`p5`:459). A backward pass cures the second. For the first, store an immediate in `dst`
before the call: the map cannot omit it, since some polls run at that pc once the value has arrived
(`vs`:3240, 3348).

**Two traps.** *Arity:* both tail calls check it before they overwrite the window (`ct`:4781, 4812), so the
error names the calling frame. A check at the callee's entry comes too late for a tail call. Check at the
site from the descriptor, or pass arguments in registers and let the callee store them [I]. *Window size:* a
tail call keeps the larger window (`fs`:957), which a fixed frame size cannot (G2), and only the callee
knows the `nregs` that `link` must hold.

**Rest lists** are consed from the caller's registers, or from the buffer in a tail call (`ct`:204–218,
502–509). A compiled variadic callee conses from its own window, so its stack check must cover the larger of
R and n. **More than 16 arguments** only turns the tail call's buffer into a `Vec` (`vs`:3277); a callee that
is no closure always gets a `Vec` (`vs`:3235, 3282). Compiled code needs neither.

**What a return owes besides the branch:**

| Duty | Where |
|---|---|
| close prompts and handlers whose thunk's frame returned: 13 instructions, 3 loads when none is live, 5–6 more per live one [P] | `ct`:1274, `es`:1113–1130 |
| stop at the driver's exit depth | `vs`:3320 |
| no destination (`NO_RETURN`), or a refused one (`DeadReturn`) | `es`:707–777 |
| winds: nothing, `PopWind` is an instruction | `ct`:1252 |

An extent records the depth at which its thunk's frame starts. It cannot be swept lazily: once the stack
regrows past that depth, a dead extent looks live. **So mark the frame** [I]: whoever opens an extent, or
starts a nested loop or a callback, sets a flag in that frame's `link` and points its `ret` at a stub that
does these duties. The flag is the authority, since invalidation re-derives `ret` and captured copies hold 0.
Tail calls keep both words, and so must the control primitives that pop and push. A stale mark costs one
empty sweep. Ordinary compiled returns pay nothing; the interpreter tests one bit of a word it already loads.
A watermark, one word with the highest live extent, also works, for about 3 instructions a return.

Three places need care: handlers reinstated or clamped to a stub's depth (`es`:1136, `vs`:3424),
continuations appended at another depth (`es`:1309), and the sweep where a full continuation arrives (#176).

## 4. Primitives

**Types.** A `PrimitiveFn` (`re`:800) has an arity, a class and a handler (`re`:553): a function of the
context and a slice (`CxHandler`, `re`:83), a higher-order one, or a resumable one that answers `Step`s
(`re`:118; built-ins, 258).

**How many** [P]: 345 = 323 context-taking + 13 resumable + 3 built-in resumable + 6 higher-order. About 33 of
the 323 can block (reads, writes, closes, file and directory calls), which leaves about 290 leaves. The strict
count of [`../checks/source.md`](../checks/source.md) (D13) is 281.
`PrimClass` (`re`:790–886) calls all 323 `Leaf`, and nothing reads it yet. The VM intercepts 16 names,
cloning an `Rc` and comparing strings on each call through a variable (`ct`:3435–3507).

**A call today** (`vs`:3607, `ct`:4836–4940) takes the scratch `Vec`, copies the arguments in, tests the
shadow bit, looks the entry up twice, checks arity, builds a three-pointer context (`heap/cx/mod.rs`:237),
calls indirectly, moves a `Result` through memory, converts an error (`ct`:2269), writes `dst` and clears the
`Vec`: 235 instructions for one argument, 247 for two, without the handler.

**Compiled** [I]: n stores to a contiguous area, a direct call, a status test: about n + 4 to n + 8, plus the
handler; arity is checked at compile time.

**Rebinding.** `StoreGlobal`, `Define`, imports and host definitions compare the old value with the new; if
the old one was a primitive they set its bit, or its control form's, for good (`vs`:4254–4361, 911–921). The
bits belong to the heap: rebinding `car` in one library turns off its fast path in all code.

**What compiled code must watch** [I]: the cell behind each inlined primitive, control form or global, and
under variant R the record too. Every write of a cell ends in `Heap::store_cell` and every re-pointing in
`Heap::set_record_cell` (`heap/block_records.rs`:214, 225), so testing `WATCHED` there suffices. No flag
exists yet (G9).

## 5. Errors and control

**Finding the source.** The loop catches an error, and `attach_source_location` walks the frames and searches
the body's source map at pc − 1 (`vs`:2877, `co`:607). `route_error` (`vs`:2660) then allocates a condition,
and `vm_raise_value` (`ct`:1020) pushes a stub *above* the failing frame, which is traced at that pc, and
captured if the handler captures.

**What a compiled body keeps:** its bytecode body, for the source map, the maps and deoptimization, and the
store of the next pc on each error exit. Errors the machine raises are never continuable (`route_error`
passes `false`), so the failing frame's registers are never read again, and its cold blocks could store the
pc alone [I]. The stale words left in the window are safe, though they can retain garbage: each collection
marks what the listed slots name and overwrites the rest (`gr`:72, 91–96), so none outlives its referent. A
poll or a `Transfer` must store every live value.

**Functions a compiled tier enters and leaves:**

| Operation | Functions |
|---|---|
| calls of anything | `call_value` `ct`:4467, `call_any` 412, `tail_call_value` 4596, both `_with_probe` forms 4490, 4615 |
| primitives | `exec_call_primitive` 4836, `-_direct` 4917, `start_resumable` 2399 |
| `apply`, values | `spread_apply_args` 270, `unpack_values` 535 |
| raise | `vm_raise_value` 1020, `route_error` `vs`:2660 |
| `call/cc` | `capture_full` `vs`:1508, `step_wind_jump` `ct`:1378 |
| prompts, delimited | `call_with_prompt` 3587, `abort_to_prompt` 3661, `capture_delimited` 4101, `invoke_delimited` 4248 |
| winds | `captured_handlers` 3031, `push_wind`, `pop_wind` `es`:1105–1110 |
| events | `poll_slow` `vs`:2759, `collect_at_call` 2840, `load_at_call` `ct`:2621 |

Ten stubs (`ct`:1789–2092, 2928, 3830, 3880, 4045) hold what is owed after a Scheme call. All can stay
interpreted.

**Issue 174's boundary is there**, since 2026-09-11: `ct`:1–121 and `docs/VM_RUNTIME.md` §4.7 (:947) state
entry conditions, results and the escape protocol. It is a Rust interface: `&mut VmState`, register numbers,
slices, `Result<_, VmError>`, an escape parked in the state. A compiled tier needs one layer of shims over it
(G16).

## 6. The compiler as an IR source

| Pass | Keeps | Loses |
|---|---|---|
| desugarer (`CoreExpr`) | names, scopes, spans, linked records | `let`, `or`, `do`, `letrec`: already lambdas and `set!` |
| alpha-rename (alpha_rename.rs:217) | unique names, `x__#N` | scope sets |
| 1, analysis | free, assigned and internally defined names | where and how often a name is assigned |
| 2, closures | capture lists, boxes | |
| 3, tails; 4, registers (`p4`:45–189) | the last tree, with registers | local names; liveness is not used |
| primitive calls (`pc`:183) | callee's primitive index | user procedures are never resolved |
| 5, codegen (`p5`:359) | pcs, source map, maps, links, constants | tree, loops, lambda names (`p5`:1546) |

**At run time** there are the body (instructions, arity, register count, source map, maps, `co`:203), the
descriptor's constants and the unit's link table. No tree survives `compile_pipeline` (compiler/mod.rs:134).

**The maps are not liveness.** They are possible roots: a local stays set for its frame's life, and
temporaries retire by range where their expression ends (`p5`:457–525). A JIT needs a backward pass of its own
to know what to store before a suspension, and may skip a dead value that the map lists, for the reason in
section 5 [I]. In check builds such a slot can hold `DEAD_SLOT`, as an unwritten `dst` does now; the verifier
`GC_PRD` §16 plans refuses that (crates/patina-gc/src/verify.rs:271, not yet run in production).

**Which form to compile.** Tier 1: the bytecode. Its pcs are the resume points, and since every jump goes
forward, one pass sees each block's predecessors first [I]. Pass 4's tree has structure but no pcs, and would
have to be kept. A tier 2 that inlines should rebuild from `CoreExpr` [I].

**How names become cells.** `letrec` expands to a `let` of `#f` and a `set!` (`lib/`binding.scm:35–47), and
named `let` and `do` to `letrec` (binding.scm:21, iteration.scm:6). Pass 1 marks assigned names and every
internal define as mutated (`p1`:161–167, 193–196); pass 2 boxes each, captured or not (`p2`:378–389), and
its captures (`p2`:356–369). So a loop finds itself by `LoadClosure` and `ReadCell`: 220 of a named `let`
loop's 800 instructions an iteration [P], and in compiled code two loads, a tag test and a code compare that
a known callee would not need. Of executed closure calls, 39% find their callee in such a cell and 19% are a
`let`'s; closure variables and cells are 23% of executed bytecodes (means of 41 and 38 programs) [R, MEAS §5].

**Improvements that help both tiers**, by expected effect [I]:

1. **Compile a directly applied `lambda` in place.** `p5`:1230 has no case for it, so each `let` is a closure
   and a tail call. Prototype, without assigned variables or internal defines: 0.87 of the instructions and
   0.86 of the cycles (geomean, 41 programs) [R, MEAS §2].
2. **No cell for a `lambda` bound once** by `letrec` or an internal define. A self-reference is then the
   frame's own closure, and the self tail call a known back-edge.
3. **No cell for an assigned local that no closure captures.**
4. **Make the maps from liveness, then reuse registers after last use.** `fib` has 13 for one parameter.
   Without such maps, freeing registers out of stack order gave wrong values after a collection [R, MEAS §2].
5. **Fuse `LtImm` and `NumEqImm` with their branch** (`p5`:709–756 omits them): one dispatch less a test.
6. **More inline opcodes.** Only 15 exist (`pc`:83–155); `>`, `<=`, `>=`, `eqv?`, `vector-length`,
   `string-ref`, `set-car!`, `quotient` and `cadr` cost 235 or more.
7. **Keep lambda names**, load immediate constants with `LoadImmediate` (`p5`:1060), and classify control
   primitives by a flag.

## 7. Lifecycle

- **Units.** `load_unit` (`vs`:1068) gives one compilation's bodies to the `CodeStore` and allocates their
  descriptors. An entry is let go once, by step 8 after a collection or by the eager release
  (`heap/code_store.rs`:28–50); compiled memory must go with it.
- **Top-level forms, the REPL, Scheme `eval`, host calls** (`be`:351, 473; `vs`:1983): each is a unit,
  compiled, run once and released at once unless a closure escaped (`vs`:1234). A compiled `MakeClosure` must
  set that flag (`vs`:3165; G18). Tier by calls, since most such units run once [I].
- **Libraries** (`be`:826–912, `vs`:1675–1813): one unit per body form, run on nested or lent loops.
- **Counter.** Beside `arity` and `num_regs` in the body, which every call reads, self tail calls included,
  so loops count. It must be atomic, since the body is asserted `Sync` (`co`:258). About 3 instructions a
  call [I].
- **Entry and resume.** The descriptor has seven words, then constants from byte 56; `meta` has 9 free bits
  (heap/layouts.rs:97, heap/block_code.rs:92–100) [P]. `entry` and `resume` make 72 B; arity and `nregs` for
  a check at the call site make 80. The interpreter can test `entry` in `switch_code`, which runs only when
  the code changes; a self-call changes none, so there the tripped counter must lead in [I].
- **Nested loops.** `execute`, `execute_nested`, `execute_lent` (`vs`:2239, 2353, 2378) and a primitive's
  callback (`ct`:3374) all run `run_loop_until_outcome` (`vs`:2453) with an exit depth. It stays the driver;
  compiled code returns to it through the marked frame.
- **Hooks.** The tracer (`be`:323) is the only one. Attached, it must pin the interpreter.

## 8. Size of the work

Lines, then code lines without comments, blanks and tests [P]:

| Area | Lines | Code | Role |
|---|---|---|---|
| the dispatch arms (`vs`:2985–4093) | 1,109 | 778 | mirrored |
| `p5` | 2,221 | 1,184 | the nearest analogue of a translator |
| `ct` | 5,035 | 2,537 | wrapped by shims |
| the rest of `vs` | 4,374 | 1,855 | driver, units: touched |
| `es`, `fs` | 3,466 | 1,622 | frame top, returns: changed |
| `co`, `in` | 1,621 | 640 | counter; read |
| descriptors, code store, closures (`heap/`) | 1,910 | 890 | two or three words, freeing |
| link tables, binding records | 2,330 | 475 | `WATCHED` |
| `be`; `re` | 2,751 | 1,850 | tier policy; class |

My estimate [I]: a translator of 2,000–3,000 code lines, shims and trampolines 600–1,000, lifecycle and
policy 500–800, without the code allocator.

**Tests to reuse** [P, counts]: 3,120 `#[test]`s, 819 in `patina-tests`, whose 67 targets include the
control-flow matrix (68 rows), the hygiene matrix (139 shapes), the raise-site matrix,
`escape_from_primitive` (26), `vm_inline_opcodes`, `vm_callprimitive`, `retired_registers`,
`stack_cap_matrix` and `finished_forms_release_code`; 79 Scheme suite files; chibi's 1,226; Larceny's 8,536
assertions, 8,509 passing (VM, 2026-11-30); and the stress, zeal, differential, steady-state and soak lanes.
Integration tests build interpreters in one place (`crates/patina-tests/tests/common/mod.rs`) and lanes set
`PATINA_*` variables, so **one switch that compiles every body at its first call re-runs all of them** [I].
New tests are needed for deoptimization, invalidation, freed code and mixed-tier stacks.

## What this means for the design

1. **Improve the interpreter first**, then set the JIT's gates. Inlining the dispatch is one attribute, and
   items 1–4 of section 6 also decide what tier 1 can see.
2. **Compile bytecode**, with exits to the interpreter at rebound primitives. Derive the maps from liveness
   first, for both tiers: it decides the stores, the fill and register reuse.
3. **Take the duties off the ordinary return** (G3, G4) in the interpreter now, by a return floor or a marked
   return; it is cheaper there too.
4. **Specify tail calls exactly:** arity before the overwrite, `nregs` written, flags kept.
5. **Test `WATCHED` in two functions**, and count calls per body.
6. **Leave control in Rust:** about 25 functions behind shims, ten stubs interpreted, 45 opcodes to
   translate.

## Not found or not verified

- x86-64 counts; the arms of `Define`, `Apply` and `CallWithValues`; the marking function, handler extents
  and primitive handlers.
- Compiled sequences are estimates. Nothing was compiled.
- Improvements 2–7 are not measured, and the [R] figures are from builds I did not run. The `memcpy`'s 31–41
  is a remainder; its spread may be the stack's alignment.
- `ct`:3794–4380 was skimmed. Issue 174 was read only through the repository's documents.

## Sources

In the repository at `a8469135`: the files cited (2026-12-23); `PRD/GC_PRD.md` §6–§13 (2026-12-23);
`docs/VM_RUNTIME.md` §4.7, §5.5–5.6; `PRD/TRACK_Q_QUALITY_PRD.md`:172 (2026-09-11);
`scheme_tests/reports/` (Larceny, 2026-11-30); `PRD/study/gc/understand/jit-readiness.md` (2026-09-30);
`PRD/study/gc/design/DESIGN.md` (last changed 2026-11-07), `design/proposal-jitfirst.md` and
`followup/contract/jit.md` (2026-09-30 to 2026-10-01).

Of this study, all 2026-12-23: [`measurements.md`](../measurements.md) and [`gc-contract.md`](gc-contract.md). The
instruction counts came from small scripts over the addresses of one binary, which are not kept.
