# A JIT for Patina: the most speed for the effort

2026-12-23, `main` at `a8469135`. **MEAS** is `PRD/study/jit/measurements.md`, **PRD** is `PRD/GC_PRD.md`. The research
records are **CTR** (`gc-contract`), **SRC** (`patina-source`), **SCH** (`scheme-compilers`), **LANG**, **ABI** and
**PROJ** (`cranelift-…`), **DYN** (`dynamic-jits`), **PLAT** (`platform-testing`). [S] read there or in the code, [P]
computed by me, [I] inference. My speeds are predictions for 36 R7RS programs: counted bytecodes times assumed cycles
(MEAS §6), plus measured time outside the interpreter. Nobody has compiled Cranelift code for Patina, measured x86-64,
or run Guile on this machine.

## 1. Thesis and expected gain

Machine code comes last, not first. Make the interpreter fast, frames cheap and runtime operations inline, and turn
loops into jumps. Then add one Cranelift tier on the same frames. Then feed that tier inlined code and raw floats.

Patina takes 25 times as long as Chez and 1.9 times as long as Gauche (MEAS §1). Published ratios put it 8 to 11 times
behind Guile 3.0.11 [P]; the lower figure goes through Gauche, the higher through Chez.

| After | Speed over today, low / base / high [P] | Weeks | Gain per week |
|---|---|---|---|
| J1 quick wins | 1.6 (1.58 measured) | 2 | 0.25 |
| J4 compact encoding | 2.8 | 5 | 0.11 |
| J5 runtime operations | 3.1 / 3.1 / 3.6 | 4 | 0.03; 0.05 under compiled code |
| J6 loops, known calls | 3.6 / 3.6 / 4.2 | 5 | 0.03 |
| J8 tier 1, with spike and freeze | 5.0 / 6.9 / 9.1 | 20 | 0.02 / 0.03 / 0.04 |

Gain per week is the natural logarithm of the step's factor over its weeks. Low: as base, but compiled operations cost
twice what is assumed. Base: J5 saves half of what it could. High: all of it. J3 enables the others; J9 is not counted.

The base case ends 4.3 times behind Chez (30 today on these programs) and 1.1 to 1.6 times behind Guile: level on calls
and floats, about twice behind on symbolic programs [P].

There is a precedent. In Guile the bytecode optimiser gained 3.67 times and the JIT 2.84 (SCH). Baseline tiers elsewhere
gain 1.3 to 2.8 times over their interpreters, median 1.6 (DYN). My 1.4 to 2.2 for tier 1 is inside that range.

## 2. Before any code generator

- **J1.** Mark `dispatch_one_instruction` (`vm_state.rs:2985`, one caller) `#[inline(always)]`: 1.35 times alone.
  Compile `let` in place. Both: 1.58. The R7RS suite passes, also under GC stress; no other tests were run (MEAS §2).
  Replace the `HashSet` in `Heap::list_len` and `is_list` (`heap/mod.rs:3519–3554`), which takes 17% of `destruc` and
  25% of `paraffins` (MEAS §8).
- **J3.** Today's register maps say "written on some path" (`pass5_codegen.rs`, `register_root_maps`) [S]. Compute "will
  be read again" instead. That allows register reuse, and frames without **fill**, the writing of every register of a
  new frame.
- **J4.** Keep one readable `match` over one Rust enum, still the documented reference, at 8 bytes instead of 40: tag,
  count, three `u16`. `func_id` and `link` move to a side table indexed by pc, read on slow paths. I checked every
  variant: only `VectorSet` and `TestJumpUnless` have one operand too many, and it moves there too [P]. Arguments are
  evaluated straight into the callee's window when no later argument makes a call, so `Call { dst, base, argc }` needs
  no `Vec` and mostly no copy. `pc`, `fp` and the code pointer become locals of the loop; do that first, and stop if it
  gives most of the gain.
- **J5.** Resolve primitive arity at load and pass a slice of the frame: the wrapper takes 4.7% on average, 13–18% in
  float kernels [P]. Allocate pairs, closures and cells inline. Give arithmetic a flonum case beside the fixnum case.
- **J6.** `letrec`, named `let`, `do` and internal `define` assign a variable that starts as `#f` (`binding.scm:35–47`),
  so the compiler boxes the procedure (`pass1_analysis.rs:161–167`) [S]. A name bound once to a `lambda` needs no cell.
  If all its calls are tail calls from one body, it becomes a loop there. Otherwise its calls skip the closure and arity
  checks. 39% of closure calls go to such names (MEAS §5).

**Why first.** The gain per week is higher or about equal. The tier cannot merge before GC stage 6; this can. Without
J5, about 70% of the median program's time would be outside compiled code [P]. A faster interpreter also raises the
count at which compiling a bytecode pays from about 11,000 executions to 29,000 [P], so a slow code generator is good
enough. And if the tier fails, 3.6 times stays.

## 3. Tiers

The interpreter and one compiled tier. J9 is that tier with better input, not a second compiler. No template tier: with
a threshold set by cost, templates and Cranelift come within about 5% in runs of 0.3 s or more (MEAS §7), and templates
cost another 4,700 lines (LANG §4). No type profile: no arithmetic site mixed number types, and 93% of callees are known
without one (MEAS §5).

## 4. Unit and source form

The unit is a loaded body, after J6 has merged loops into it. The source is its bytecode and maps, so there is one
definition of meaning and every resume point is a bytecode pc.

`translate(body, start_pc)` emits a **fragment**: straight code up to the next call that can suspend. It starts at pc 0,
after each such call, or at a loop header. The median program has 12 hot bodies, 181 bytecodes, two fragments a body
(MEAS §5). The translator tracks known types itself, since Cranelift learns nothing from an earlier branch (ABI).

## 5. Frames, calls, returns, tail calls, fill

Fragments run on the interpreter's frames, as decision 8 says: `ret`, `link`, `code`, `meta`, `closure`, then `r0…`.
Values stay in machine registers between suspension points and are stored, tagged, at each one. Changes, all before
stage 6 freezes the frame:

- **No fill in plain release.** With J3's maps, a slot nobody wrote is never listed. The call stores an immediate in its
  own `dst`, which is listed while the callee runs. `fib` takes 5.4 cycles a call without fill, 10–13 with it (MEAS §3).
  Over the suite that is 1.11 times [P].
- **`nregs` leaves `link`;** the descriptor has it. A tail call then writes only `code` and `closure`, and windows
  shrink as well as grow (CTR G2).
- **Calls.** The caller writes the five words (three stores on arm64 [I]), checks arity against one packed descriptor
  word, and jumps. The callee compares its top with `reg_limit`, which is also the check for a pending collection or
  interrupt. Known callees get a direct jump.
- **Returns.** Value in `x2`, load `ret`, jump. A frame with extra duties (exit depth, no destination, a prompt or
  handler to close, `control.rs:1274`) has `ret` point at a stub that does them, so ordinary returns test nothing.
  Frames the interpreter pushes hold the address of one stub that re-enters it, where the plan has 0.
- **Tail calls.** Check arity, move arguments, jump. A self tail call is a branch.

An indirect return costs 17–20 cycles more when 64 sites call in random order (MEAS §4). So the spike has a third arm:
paired machine call and return instructions on the same frames.

## 6. Loops

Allow backward jumps in bytecode. The header is a `Loop` instruction. It polls with two machine instructions and counts
one tick, as the self tail call it replaces would, so deterministic schedules match. Loop variables stay in registers:
3.1 cycles an iteration in the model, 8.2 through slots (MEAS §3).

To enter a running loop, the interpreter counts at `Loop`, and at the threshold compiles a fragment starting there. It
loads the live registers from the frame, exactly as after a call. It needs no other metadata.

## 7. Globals, primitives, guards, rebinding

Wait for row C: a global is then one load. When compiled code assumes a global's value, that global is **watched**: the
code is listed against it, and an assignment invalidates the code. So hot code has no guard. `Heap::store_cell` owns the
test (CTR G9). A watched procedure is a known callee. Heap stores emit the barrier that stage 6 freezes.

About 290 of 345 primitives cannot suspend (SRC). Add inline forms for `>`, `<=`, `>=`, `eqv?`, `zero?`, `quotient`,
`remainder`, `vector-length`, `string-ref`, `set-car!`, `cadr` and `char=?`. The rest are direct calls with their
arguments in place, 4 to 8 instructions around the handler against about 240 today (SRC).

## 8. Errors, exits, resuming

A bytecode either completes or has had no effect. When compiled code cannot finish one, a cold block stores dirty
registers and the pc and tail-calls one shared exit. The interpreter then runs that same bytecode. So every error,
handler and caret message comes from the interpreter, and no tables are needed to rebuild its state. The exit is a tail
call because an ordinary call anywhere in an arm64 fragment adds three instructions to its hot path (ABI §2).

Compiled code is entered again at the next call, return or loop header. A body that exits 100 times at one pc is
compiled again with a helper there; after three compiles it stays interpreted [I]. J9's inlined frames are written out
as ordinary frames in the cold block.

## 9. When, where, caps

- **When.** Entries plus loop iterations reach compile cost over saving. A compiled bytecode saves 3.9 cycles, so at 25
  µs a bytecode a body breaks even at about 39,000 (MEAS §7). Start at a prime near 30,000, weighted by size, and reset
  it from the spike. Waiting loses little: bodies entered 10,000 times in 0.12 s already cover 99.9% of the median
  program's bytecodes [P].
- **Thread.** The running one: 7 ms in the median 1 s run, 67 ms at worst (MEAS §7). Move to a background thread if any
  program spends over 5%. `CodeBody` is already `Send + Sync`.
- **Caps.** 1,000 bytecodes a body (the largest hot one has 302). 32 MiB of code a process, about 350,000 bytecodes at
  the 91 bytes another baseline tier reports (DYN). Code that runs once is never compiled.

## 10. Code memory

Our own allocator, not `JITModule`. One 128 MiB reservation a process, within reach of a direct arm64 jump; heaps lease
64 KiB chunks. Code goes with its unit's descriptors. Replaced code waits until every stack has been scanned once, since
a frame's authority is `(code, pc)`, not `ret`. At the cap, stop compiling.

## 11. Platforms

| | Writing code | Note |
|---|---|---|
| arm64 macOS | `MAP_JIT`, per-thread switch, about 33 ns (PLAT) | first |
| arm64 Linux | `mprotect` | with it |
| x86-64 Linux | `mprotect` | four extra instructions a fragment (ABI §2); measured before it ships |
| x86-64 macOS | – | interpreter only |

## 12. Code generator

Cranelift: `codegen`, `frontend`, `native` only, optimization `none`, which gave better code than `speed` in the closest
project (LANG §4). Spike on 0.138.2, the newest that Rust 1.97.1 builds. Merge on 0.140 or later, which halves the arm64
overflow check. Never 0.139 at `speed`, which drops stores (PROJ).

The translator speaks to a trait of about 60 operations [I], not to Cranelift. Replace Cranelift with templates if it
costs over 50 µs a bytecode, or if compile time makes any 1 s program slower than the interpreter.

## 13. Testing

Off switches come first: Cargo feature `jit`, `PATINA_JIT=off|on|eager`, and one per interpreter. `eager` compiles each
body at first call, so one variable re-runs 3,120 Rust tests, chibi, Larceny, the control-flow and hygiene matrices, and
the GC stress, zeal and differential lanes, byte for byte. Add an arm64 Linux job, refused allocations, a 64 KiB code
cap, generated programs nightly, and `STOP_AFTER=N` to find the bad body. Translator modules carry
`#[forbid(unsafe_code)]`; unsafe code stays in `patina-vm`'s code memory and entry stubs.

## 14. Stages

Every stage passes full CI. Gates are geometric means in cycles over the stage before. Weeks are the plan's
engineer-weeks: good for order, not dates. Total 38–55.5; before the tier 18–27.5. The GC plan needs 26.5–41.5 before a
tier can merge [P, from CTR and PRD §19].

| Stage | What | Gate | Weeks | Waits for |
|---|---|---|---|---|
| J0 | Guile, Chez, Gauche on one machine; an x86-64 box | baseline repeats to 2% | 0.5–1 | nothing |
| J1 | dispatch, `let`, `length` | ≥ 1.5× | 1.5–2.5 | nothing |
| J2 | throwaway spike: five kernels, both processors, return forms, fill, compile cost | §16 | 2–3 | dependency approval |
| J3 | liveness, no fill, return stubs, `nregs` | matrix 68/68, stress and differential green, no program slower by 1% | 3–4 | J2; before stage 6 |
| J4 | locals, then 8-byte enum | ≥ 1.4× over J3 | 4–6 | J3; best after 5e |
| J5 | primitives, allocation, flonum arms | ≥ 25% fewer cycles outside dispatch | 3–5 | flonums: 5f |
| J6 | loops, known procedures | ≥ 1.1×; library load ≤ +5% | 4–6 | J3 |
| J7 | freeze ABI; float kernel | K6, K7 decided | 1–2 | 5f |
| J8 | tier 1 | ≥ 1.5× over J6; none over 5% slower; PRD §19's JIT row | 14–18 | stage 5's exit, stage 6, row C |
| J9 | watched inlining; raw floats between calls | ≥ 1.1× suite; ≥ 1.5× on floats | 5–8 | J8 |

**Start now:** J0, J1, J2. J3, J6 and J5's non-float half fit beside 5d and 5e. J4 rewrites every dispatch arm, and 5e
edits 18 heap borrows there [P], so it follows. With one owner, each week here delays the GC plan by a week; J1 repays
that at once.

## 15. Owner decisions

1. **Interpreter first?** (a) J1–J6, then the tier; (b) the tier after J1. (b) reaches about 4.9 times and stops, since
   the rest of the time is in the runtime [P]. **(a)**.
2. **Lift Track P's deferrals** of a compact encoding and liveness allocation? (a) yes, keeping one `match` loop; (b)
   no: the interpreter, and all cold code, stay 1.7 times slower [P]. **(a)**.
3. **Fill.** (a) drop it in plain release, extending the ruling on #714; (b) keep it and lose 10%. Check builds fill
   either way. **(a)**.
4. **Backward jumps**, amending PRD §12. (a) yes; (b) loops stay tail calls through slots. **(a)**.
5. **Cranelift**, about 28 new crates, 20 s of build, 1.1 MB (PROJ). (a) approve behind a feature; (b) our own
   templates. **(a)**.
6. **Spike now or at stage 6?** Now, except floats: J3 needs its answers.
7. **A dedicated x86-64 Linux machine.** Hosted runners have no cycle counters (PLAT). (a) rent one; (b) judge x86-64 by
   time. **(a)**.
8. **Default on?** (a) after four green weeks; (b) opt-in. **(a)**: optional code rots.
9. **Decisions 3, 20, 25** as the plan proposes; 20 and 25 with the spike.

## 16. Kill criteria

Cycles, at least five interleaved rounds of runs of 1 s or more, geometric mean of the pinned 36.

- **Spike:** over 11 cycles a `fib` call or 6 a loop iteration on the M4, twice the model: stop.
- **Returns:** fragments over 8% slower than paired calls on `fib`, `tak`, `nboyer` and a program with 64 call sites, on
  either processor: use paired calls. This restates K11.
- **J4** under 1.25 times: keep the 40-byte enum.
- **J6 passes:** any under 3% alone: drop it.
- **J8** under 1.5 times over J6: not the default. Under 1.3: delete it.
- **Compile cost** over 50 µs a bytecode, a 1 s program slower than the interpreter because of compiling, or peak memory
  up 25%: templates.
- **J9:** inlining under 1.1 times, or floats under 1.5 on the seven float programs: drop that half.

## 17. Left out

- **Type feedback, tracing, inline caches:** nothing in the counts needs them.
- **Native frames:** the model shows no gain over fragments here.
- **`ctak` and `fibc`,** 79 and 82 times behind Chez but level with Guile [P]. The cost is copying frames, which no JIT
  touches. At 10 times each, the 40-program mean moves 1.11 times: worth its own proposal later.
- **Code on disk, x86-64 macOS, the tree-walker.**

**Not checked:** J4 rests on two kernels and counted bytecodes. The prototypes ran only the R7RS suite.
