# JIT proposal, sceptic's angle: fix the interpreter, then make the JIT earn its place

2026-12-23, against `main` a8469135. [P] means computed by me from the study's raw counts (`work-skeptic/`), [I] judgement. Other brackets name the source I read: MEAS is `measurements.md`, the rest are research records. "Gain" is a geometric mean in cycles over MEAS §6's 36 programs on an M4 Pro.

## 1. Thesis and expected gain

**Do not commit to a JIT.** Improve the interpreter first: 2.7× is predicted, 1.58× measured. Then let one small Cranelift tier compete for the rest. I expect 1.4–1.6× over the *improved* interpreter [I], the only honest baseline. At every gate the default is no.

| | Gain over today | JIT's own gain | Time / Gauche's | Time / Chez's |
|---|---|---|---|---|
| today | 1 | | 2.1 | 30 |
| dispatch inlined, `let` in place: **measured** [MEAS §2] | 1.58 | | 1.3 | 19 |
| compact interpreter: predicted [MEAS §6] | 2.7 | | 0.8 | 11 |
| JIT, code twice as dear as the C model | 3.6 | **1.37** | 0.6 | 8 |
| JIT, code as good as the C model | 4.9 | **1.83** | 0.4 | 6 |

The last two columns are [P], on 36 and 33 common programs.

**The case against.**

1. *The margin is thin.* In the last row's case 12 of 36 programs gain under 1.5× from the JIT; in the row above, 28 do. Without `fib`, `tak`, `takl`, `ntakl` and `sum`, the last row's 1.83× is 1.63× [P].
2. *The ceiling is low.* On the compact interpreter the median program spends 60% of its time in bytecode. Infinitely fast compiled code would speed it up 2.5×, and a quarter of programs under 1.7× [P].
3. *Others' results agree.* Eight first-tier JITs gained 1.3–2.8× over their own interpreters, median 1.6×. CPython's gained 7–12% and was ordered out of its main branch on 2026-12-15 [jits].
4. *It is dear.* By §14's estimates the interpreter costs 6–11 weeks per doubling of speed, the JIT 15–42 [P].
5. *The dependency outweighs the project.* It adds about 28 packages to a lock file of 175, and 267,000 lines of Rust [project]; this repository has 257,000, tests included [P]. Cranelift had five critical advisories in 2026, and `cargo audit` is silent about its crates [project]. A miscompile here is a memory-safety hole.
6. *It states the semantics twice.* 3,100–4,800 new lines, whose output no compiler checks, repeat 778 readable lines of dispatch [source].
7. *It cannot merge soon.* Stage 5's rest, row C and stage 6 come first: about 26–42 estimated weeks [contract, P], though recent stages landed much faster.

**The case for.** Teramim, the closest design, gained 2.7× over its interpreter on 79 programs (with templates), and Guile 2.84× [languages, jits]. Call-bound programs would gain about 4×. Hot code is small, 12 bodies and 181 bytecodes in the median program [MEAS §5], so compiling costs 5 ms even at 25 µs a bytecode. And the interpreter's 2.7× is predicted from two kernels. If its operations cost half as much again, it reaches 2.1×, and the JIT's margin rises to 1.8–2.4× [P]. So the gates measure.

**The alternatives.**

- *Nothing:* wrong. A 292-line throwaway patch gave 1.58×.
- *Interpreter only:* my default.
- *Templates* (machine code prepared per instruction) compile 100× faster and run 1.18× slower [languages]. They would save those 5 ms, for a nightly compiler or 2,000–3,000 lines of assembler per architecture [alternatives].
- *Ahead of time* needs the same frames and guards, and `eval` still needs the interpreter. A bytecode cache serves start-up, 9–41 ms, better [alternatives].

## 2. Before any code generator

1. **Inline `dispatch_one_instruction`** into its loop and **compile `let` in place** (`pass5_codegen.rs`). Measured; ship it.
2. **Root maps from real liveness.** `register_root_maps` walks forward and lists slots that *may* have been written, so each new window must be filled first. A backward walk lists only live values, and the fill can go. In the model the fill is 8 of the 13 cycles of a compiled `fib` call [MEAS §3]. These maps made the first `let` prototype give wrong values after a collection, so this precedes any register reuse.
3. **No cell for a `lambda` bound once** by `letrec` or a named `let`. 39% of calls go through such a cell; closure variables and cells are 23% of bytecodes [MEAS §5]. A loop's back-edge becomes a known self tail call.
4. **Compact encoding:** 32-bit words in place of a 40-byte enum holding `Vec`s. One table generates encoder, decoder and disassembler; the loop stays one readable `match`.
5. **§5's frame rules**, as interpreter rules.
6. **Runtime costs no JIT touches.** `length`'s `HashSet` is a quarter of `paraffins`; a primitive call spends 235 instructions around its handler [MEAS §7, source]. Halving all time outside the interpreter lifts the compact one to 3.4×, near the pessimistic JIT's 3.6×. It would also lift the JIT's margin, to 1.5–2.1× [P].

Why first: each step pays without a JIT, a JIT needs steps 2–5, and step 4 renumbers the `pc` a JIT resumes by.

## 3. Tiers

Two: the interpreter, and one compiled tier that never speculates on types. No arithmetic site mixed types, and 93% of closure calls need no profile [MEAS §5]. An optimising tier costs about ten times more [jits]. The JIT is a Cargo feature, off by default.

## 4. Unit and source

The unit is a body, the bytecode of one `lambda`, cut into *fragments* at its non-tail calls: 2.0 fragments of 7.5 bytecodes in a hot body [MEAS §5]. The source is the compact bytecode, the only form alive after load. All its jumps go forward, so one pass suffices. The 41 of 57 instructions that suit inline code or a direct helper call [source] are compiled; any other becomes an exit (§8), so every body compiles.

## 5. Frames, calls, returns, tail calls, fill

Scheme values live only in the interpreter's frames: `fp+0` ret, `+8` link, `+16` code, `+24` meta with the pc, `+32` closure, `+40` r0 [GC plan §11.1]. Fragments use Cranelift's `Tail` convention, with the `Mutator` in x21 or r15.

- **Call.** Store live registers and the next pc. Check callee and arity. Write five header words, with `ret` the next fragment's address. Poll. Jump through a new descriptor word, `entry`. For uncompiled code `entry` holds the exit stub's address, so no test is needed.
- **Return.** Load `ret`, pop, jump. `ret` = 0 means an interpreted caller, which the driver resumes from `(code, pc)`. A frame that must close a prompt or handler, or end a nested loop, gets a stub's address in `ret`, so ordinary returns pay nothing.
- **Known self tail call.** Move the arguments, test `reg_limit` (2 instructions), branch to the head.
- **Other tail call.** Check arity first, then overwrite the window and write `code`, `closure` and `nregs`. Today `replace_top` keeps a larger old window.
- **Fill.** None. Check builds still fill with `DEAD_SLOT`.

The model prices a `fib` call at 47 instructions and 5.4 cycles, against 206 and 40 for the compact interpreter [MEAS §3]. On x86-64 Cranelift adds four frame instructions to each fragment [abi], eight a call, 17% more [P].

## 6. Loops

Each loop stays its own body, and its back-edge is a self tail call to pc 0. A running loop thus enters compiled code at its next iteration, its frame unchanged. The price: do not merge loops into their parents before the JIT is decided. Merging gained a median 1.41× on ML programs in 2001 [schemes]; do it if the answer is no.

## 7. Globals, primitives, guards, rebinding

Compiled code loads a global on each use: two dependent loads now, one after the GC plan's variant C. A known callee saves about one cycle a call [MEAS §3], so callees are never embedded.

Inlined primitives (`car`, `+`) assume that their global is not rebound. A `WATCHED` flag is tested in the two functions that change bindings, `Heap::store_cell` and `Heap::set_record_cell` (`block_records.rs`). The first rebinding **discards all the heap's compiled code**: reset each `entry`, zero each `ret` that points into it (captured frames hold none), free it. After three, the heap stays interpreted. No per-body dependency lists are needed.

## 8. Errors, exits and resuming

One mechanism, two reasons:

- **Resume.** Before an instruction it cannot finish, compiled code stores its live registers and that instruction's pc, and jumps to a stub that returns to `run_loop_until_outcome`. The interpreter runs the instruction from its start. Causes: a failed type check, fixnum overflow, a poll, a callee that is no closure, a store to a watched cell, an uncompiled instruction, an allocation needing a collection. Each check precedes every effect, so this is safe.
- **Raise.** A primitive ran and failed. Its stored error goes to `attach_source_location` and `route_error`, as today. It never runs twice.

Compiled code thus has no error paths and no code for continuations or handlers. And none of it is on the native stack when Rust calls Scheme, collects or frees code.

The price is small. Over 41 programs the median share of `Call`s whose callee is no closure is 0.00%. Only `ctak`, at 64%, passes 2%, and it gains just 1.14× in the best case [P]. Flonum arithmetic is a direct call, not an exit. A body that exits on over a tenth of its entries goes back to the interpreter for good.

The interpreter re-enters compiled code at a call, at a return whose `ret` is set, and at a loop's next iteration; no table of resume addresses is needed.

## 9. When, where, caps

Compile a body once interpreting it has cost what compiling will. At 5.3 cycles a bytecode, 8.9 bytecodes an entry, 15.5 a body and 4.5 GHz (assumed), that is about 1,500 entries per microsecond of compile time per bytecode [P]: 15,000 at 10 µs, 37,000 at 25 µs. Start at 16,384. At 10,000 entries the median program's hot bodies still cover 99.9% of bytecodes, in runs of at least 0.12 s [P]. At 25 µs and a 1.5× gain, a program must run about 17 ms before the JIT repays its compiling [P].

Compile on the heap's own thread, synchronously, so that runs repeat. Caps: 320 bytecodes a body (the largest hot one has 302), so 8 ms at 25 µs; and 4 MiB of code a heap, 46,000 bytecodes at another system's 91 bytes each [jits]. At a cap, stop compiling, without an error. The counter costs 3 instructions a call [source].

## 10. Code memory

One 64 MiB reservation per process. Heaps lease 64 KiB chunks and share no page. Freed blocks are filled with trap instructions. Code dies with its unit, through the GC plan's code-release hook (§9.7), or all at once (§7). No fragment runs then, so no epochs are needed. macOS uses `MAP_JIT` and its per-thread switch, about 31–34 ns; Linux uses `mprotect` [platform]. Code counts as external bytes, with a `(gc-stats)` key.

## 11. Platforms

macOS arm64, Linux arm64, Linux x86-64. macOS x86-64 stays interpreted: macOS 27 has the last full Rosetta [platform]. Where the system refuses executable memory, the heap runs interpreted. Hosted Macs do not enforce the write switch [platform]: test releases on a real one.

## 12. The code generator

Cranelift 0.140 or later, due 2027-01-20. It needs a newer Rust than the pinned 1.97.1, which stops at 0.138; 0.139 miscompiles at `speed`. 0.140 halves arm64's overflow check and lets a call say what memory it touches [project, abi]. Use only its codegen, frontend and native crates, pinned exactly, in a new crate, `patina-jit`, the fifth with `unsafe`. Every call is indirect; assert that no relocations remain.

Replace it if its code passes the speed gate but compiling fails the cost gate (templates, by the owner's choice), or if a release drops `Tail` or the pinned register.

## 13. Testing

- `PATINA_JIT=eager` compiles each body at its first call. It reruns 3,120 Rust tests, 79 suite files, chibi's 1,226 and Larceny [source].
- `PATINA_JIT_EXIT=N` forces an exit at every Nth exit point. It tests §8's claim.
- The GC stress, zeal and differential lanes gain an eager column. There `DEAD_SLOT` catches a register that compiled code forgot to store, the commonest bug of such JITs [jits].
- Nightly, generated programs must print the same in both tiers.
- CI gains a Linux arm64 lane and builds with the feature off and on.

## 14. Stages

| Stage | Work | Gate | Engineer-weeks [I] | Waits for |
|---|---|---|---|---|
| I1 | §2 step 1; `length` | ≥ 1.4× over a8469135 | 1–2 | nothing: **now** |
| I2 | steps 2, 3, 5 | ≥ 1.7×; no release fill | 3–5 | I1 |
| I3 | step 4 | ≥ 2.2×; loop under 778 lines | 3–5 | I2; before stage 6 freezes |
| I4 | step 6 | median outside time down a quarter | 2–3 | nothing: **now**, beside 5d |
| J0 | compile hot bodies, throwaway branch | §16.2 | 1 | §15.3: **now** |
| Gate A | profile; the owner decides | §16.1 | – | I1–I4, J0 |
| J1 | running spike, unmerged, as stage 6's | §16.3 | 3–5 | Gate A; GC decisions 20, 25 |
| J2 | first merged tier, feature off | §16.4 | 6–9 | stage 5's exit, stage 6, row C |
| J3 | hardening; default on | 30 clean nights | 3–4 | J2 |

Every stage also passes the GC differential, stress and zeal lanes. Interpreter: 9–15 weeks. JIT: 13–19, then 2–3 a year.

## 15. Owner decisions

1. **JIT after Gate A?** (a) Only if the gates pass: recommended. (b) Commit now: 13–19 weeks may buy only 1.4×. (c) Never: simplest, but call-bound code stays about 4× slower.
2. **Track P's non-goals.** (a) Lift flat encoding and liveness: recommended; costs the enum's directness. (b) Liveness only: about 1.7× [I]. (c) Neither: stop near 1.6×.
3. **Cranelift.** (a) On unmerged branches only, until J1 passes: recommended. (b) In `main` behind a feature now: 28 packages before any proof. (c) Refuse: the JIT ends.
4. **Window fill** (GC invariant 1). (a) Drop it in both tiers: recommended; maps must be exact. (b) Keep it: simpler maps, twice the cycles per compiled call.
5. **GC decision 3, when `define` rebinds.** (a) Adopt the plan's cases: recommended; unblocks row C. (b) Leave it: J2 cannot merge.
6. **Stage 6.** (a) Settle flonums and encoding, but freeze the JIT ABI only after Gate A: recommended. (b) As planned: risks an ABI for a JIT that never comes.
7. **GC decisions 20 and 25.** Adopt 25. Amend 20 to one reservation per process and no epochs.
8. **Default at J3.** (a) On after 30 clean nights: recommended. (b) Opt-in for good: safer, but rots.

## 16. Kill criteria

Cycles come from interleaved runs with `/usr/bin/time -l`, on the study's R7RS programs.

1. **Gate A.** Stop if the median program spends under 56% of its time in bytecode (`profile_groups.py`). If compiled code runs bytecode 2.5× faster, midway between §1's cases, 1.5× needs 56%. I predict 60% [P].
2. **J0.** Stop if compiling costs over 25 µs a bytecode or 150 µs a fragment, or raises peak memory over 10% on `compiler`.
3. **J1.** Stop under 1.5× over I4's interpreter on `fib`, `nboyer`, `deriv`, `browse`, `compiler`, `matrix`, `conform`, `fft`, `paraffins` and `dynamic`, on arm64 or on x86-64. It passes only if Cranelift's code costs at most 1.5× the model's [P]. Hosted x86-64 runners lack cycle counters [platform], so use wall time there.
4. **J2.** Do not merge under 1.5× on the 36 programs, or with any program over 3% slower, start-up over 1 ms longer, or the idle feature costing the interpreter over 2%.
5. **After merge.** Two wrong-code bugs on `main` in six months turn the default off. Upkeep over 3 weeks a year, two years running, removes the tier.
6. **Budget.** Stop when J stages pass 28 weeks, 1.5× the high estimate.

## 17. Left out, and why

- *Optimising tier, inlining, type feedback:* §3's counts do not justify them.
- *Paired native calls and returns:* 5.5 cycles against 5.4 in the model [MEAS §3].
- *Background compiling:* runs would not repeat.
- *Inline allocation of closures and flonums:* they use a second buffer that the plan's ABI lacks [contract G7]. Pairs are inline.

**Not checked.** No Cranelift output was measured, and nothing ran on x86-64 or Linux. I did not recheck the records' web sources. I re-ran the study's model binary: 20 of 21 cycle figures agreed within 10%; compiled list reversal read 10 cycles, not 15.
