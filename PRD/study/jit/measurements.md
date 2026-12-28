# What a JIT could win here: measurements and prototypes

What limits the VM's speed today, what cheaper changes than a JIT buy, and how much is left for compiled code to win.

- **Date and revision:** 2026-12-23, `main` at `a8469135`, plain release build.
- **Machine:** Apple M4 Pro (8 performance and 4 efficiency cores), 24 GiB, macOS 27.2, Rust 1.97.1. Nothing was
  measured on x86-64. Section 10 is later, and says its own machines.
- **Method:** instructions and cycles come from `/usr/bin/time -l`, as the difference of a long and a short run, so that
  process start-up is subtracted. `Malloc…` variables were out of the environment. Other sessions were compiling on the
  machine for part of the day. Instruction counts repeat to 0.5%. The cycle ratio of one program repeats to about 10%
  (24% at worst), and the means below to about 2%.
- **Programs:** the R7RS benchmark programs in a local Larceny checkout, read in place and not copied here, with inputs
  cut so that an iteration takes milliseconds.
- **Tags:** [P] measured here. [S] read in source. [I] inference or prediction.
- **Probes:** [`probes/`](probes/README.md). The prototypes were throwaway builds and are not for merging.

## Summary

1. The VM takes **25 times** as long as Chez Scheme (geometric mean, 40 programs), 1.9 times as long as Gauche's
   bytecode interpreter (44) and 0.55 times as long as Chibi's (41) [P].
2. Most of the time is in the interpreter: 88% in the median of 40 programs, and 57–64% in the three that do little but
   float arithmetic, where boxing and primitives take the rest [P].
3. **Two small interpreter changes made the VM 1.58 times as fast** over 36 programs: inlining the dispatch function
   (one attribute, 1.35 times alone) and compiling `let` in place instead of as a closure call. A third, no box for a
   local procedure bound once, removes 5% more of the instructions [P].
4. **A faster dispatch loop, also built, brings that to 2.3 times:** 2.2 if it keeps today's check of every register,
   2.4 in its leanest form. It gained nothing until it ran calls and returns itself, because each exit from it costs
   about 60 instructions [P].
5. A hand-written C model of compiled code, under the frame rules of `PRD/GC_PRD.md` §11, runs `fib` in 5.4
   cycles a call. Today's VM takes 102 and the faster loop 46 [P].
6. **Filling each new window nearly doubles the cost of a compiled call** in the model, even with vector stores [P].
   Over the suite it costs the tier 5–8% [I].
7. Returning by an indirect jump costs the same as a native return on this machine, except where one procedure returns
   to many call sites in random order. There it costs 17–20 cycles more [P].
8. **Predicted: a first compiled tier makes the suite 2.0–2.1 times as fast as the faster loop,** in runs of 1 s with
   compile time counted, or 1.5 times if its code is twice as dear as assumed. Programs that do little but call gain
   about five times. Together with the interpreter's changes that is about five times today's speed [I].
9. **At Cranelift's published compile cost a hot body must be entered about 25,000 times before compiling it pays,** not
   1,000. With a rule that waits that long, templates are ahead of Cranelift in runs of up to a second and behind in
   longer ones. With a second thread Cranelift is ahead from runs of 0.1 s [I].
10. Hot code is small. At a threshold of 1,000 entries the median program compiles 12 bodies and 181 bytecodes [P].
11. **93% of executed closure calls go to a callee that needs no profile to find** (mean of 41 programs): a `let`, a
    local procedure in a cell, or a global. 43% are a procedure calling itself. No arithmetic site saw both fixnums and
    other numbers in any program [P].
12. **In compiled code, self-tagged flonums pay only if the compiler carries the decoded number beside the tagged
    word.** Then a float loop runs 3.3–6.1 times as fast as with boxes. Without that, it runs at 0.6–1.1 times their
    speed [P]. Boxes can carry it too, though, and against those the gain is 1.4 times on the Mac and 1.2–1.3 on x86-64
   (13).
13. **Three days later a probe compiled the kernels with Cranelift** ([section
    10](#10-the-probe-with-cranelift-2026-12-26)). Its code costs 0.82–0.95 times what the prediction assumes, on the
    Mac and on three x86-64 machines, and compiling 6–12 µs a bytecode instead of 25 [P]. At those prices the compiled
    tier makes the suite 2.3 times as fast as the faster loop [I].

## 1. Where the VM stands

Time of one iteration, Patina over the other system. Chez ran each program as a script at its default optimization
level, with top-level definitions open to change, which is the fairer comparison. As closed programs they ran 5% faster
still.

| Against | Programs | Geometric mean | Median |
|---|---|---|---|
| Chez 10.4.1, script | 40 | 25.0 | 28 |
| Chez 10.4.1, closed program | 37 | 26.3 | 31 |
| Gauche 0.9.15 | 44 | 1.89 | 2.3 |
| Chibi 0.12.0 | 41 | 0.55 | 0.65 |

`ack`, `earley`, `graphs`, `lattice` and `mperm` hit the limit of 25 s for a run and are left out. A dash marks a
program that one system could not run or finish. Gambit is not installed here.

**Interpreter** is the share of samples in the dispatch loop, calls, returns and frames; the rest is primitives,
allocation and collection. Memory moves count as interpreter, which overstates it for `string` (string copying) and for
`ctak` and `fibc`, where about 45% of all samples copy continuations. **Hot bodies** are procedure bodies entered at
least 1,000 times in a run of about 0.12 s, with their total bytecodes and non-tail calls.

| Program | Time over Chez | over Gauche | over Chibi | Interpreter | Hot bodies | Their bytecodes | Their calls |
|---|---|---|---|---|---|---|---|
| array1 | 20 | 2.9 | 1.8 | 89% | 2 | 38 | 0 |
| browse | 39 | 2.4 | 0.03 | 77% | 27 | 477 | 13 |
| compiler | – | 2.3 | 0.65 | 90% | 405 | 5,480 | 374 |
| conform | 29 | 2.0 | 0.64 | 94% | 71 | 985 | 102 |
| cpstak | 47 | 1.00 | 0.51 | 92% | 4 | 56 | 0 |
| ctak | 79 | 1.6 | 0.28 | 73% | 5 | 60 | 3 |
| deriv | 69 | 1.0 | 0.44 | 88% | 11 | 196 | 15 |
| destruc | 66 | 3.3 | 1.6 | 55% | 16 | 255 | 7 |
| diviter | 25 | 1.9 | 0.84 | 78% | 6 | 82 | 3 |
| divrec | 17 | 1.1 | 0.98 | 71% | 4 | 52 | 3 |
| dynamic | 24 | 2.9 | 0.18 | 72% | 154 | 1,689 | 90 |
| equal | 1.9 | 0.08 | – | – | 9 | 83 | 5 |
| fft | 12 | 3.3 | 0.29 | 71% | 12 | 259 | 4 |
| fib | 21 | 1.6 | 1.2 | 100% | 1 | 13 | 2 |
| fibc | 82 | 1.9 | 0.51 | 89% | – | – | – |
| fibfp | 12 | 2.4 | 0.78 | 57% | 1 | 16 | 2 |
| gcbench | – | 1.3 | – | 60% | 13 | 166 | 12 |
| matrix | 87 | 2.3 | 0.53 | 89% | 103 | 1,373 | 70 |
| maze | 43 | 2.8 | 0.72 | 86% | 104 | 1,396 | 115 |
| mazefun | 26 | 1.1 | 0.52 | 83% | 44 | 539 | 32 |
| mbrot | 12 | 4.0 | 0.42 | 64% | 8 | 121 | 2 |
| nboyer | 36 | 2.6 | 0.68 | 93% | 15 | 260 | 15 |
| nqueens | 31 | 1.2 | 1.0 | 96% | – | – | – |
| ntakl | 24 | 1.8 | 1.4 | 100% | 2 | 39 | 4 |
| nucleic | 19 | 2.4 | 0.49 | 81% | 148 | 2,205 | 290 |
| paraffins | 5.0 | 1.0 | – | 46% | 4 | 76 | 4 |
| parsing | 44 | 0.70 | 0.06 | 78% | 63 | 993 | 56 |
| peval | 59 | 2.8 | 0.62 | 87% | 85 | 1,653 | 91 |
| pnpoly | 24 | 5.1 | 0.53 | 79% | 10 | 156 | 5 |
| primes | 28 | 1.2 | 1.3 | 83% | 4 | 66 | 4 |
| puzzle | 51 | 3.6 | 0.65 | 87% | 24 | 385 | 10 |
| quicksort | – | 2.7 | 0.48 | 89% | 24 | 425 | 10 |
| ray | 25 | 2.8 | 0.33 | – | – | – | – |
| sboyer | 54 | 2.3 | 0.72 | 96% | 16 | 280 | 16 |
| scheme | 23 | 1.5 | 0.44 | 92% | 92 | 1,185 | 57 |
| simplex | 53 | 2.4 | 0.69 | 90% | 71 | 1,815 | 70 |
| slatex | 2.5 | 1.2 | 0.28 | – | – | – | – |
| string | 1.1 | 0.84 | 0.12 | 91% | 2 | 51 | 1 |
| sum | 33 | 2.4 | 1.2 | 100% | 1 | 10 | 0 |
| sumfp | 15 | 4.3 | 0.74 | 59% | 1 | 12 | 0 |
| tail | – | 1.2 | 0.77 | – | – | – | – |
| tak | 29 | 2.0 | 0.94 | 100% | 1 | 23 | 3 |
| takl | 60 | 4.2 | 0.86 | 96% | 3 | 28 | 1 |
| triangl | 44 | 4.3 | 1.1 | 98% | – | – | – |

## 2. Changes to the interpreter

Four changes were built and measured in a throwaway copy. The first three are in
[`interp-steps.patch`](probes/patches/interp-steps.patch).

**Inline the dispatch function.** `dispatch_one_instruction` (`runtime/vm_state.rs:2985`) has one caller, the loop, and
LLVM does not inline it because it is large. So every bytecode saves and restores twelve registers and returns a
`Result<Option<_>>` through memory. `#[inline(always)]` removes that.

**Compile `let` in place.** The expander turns `let` into `((lambda (x) …) e)`, and the compiler makes a closure, calls
it and drops it. The prototype gives each variable a register of the enclosing frame. It handles only fixed-arity `let`
whose variables are never assigned and whose body has no internal definition. So `letrec`, named `let` and `do` still go
through an assigned, boxed variable.

**No box for a procedure bound once.** `letrec`, named `let`, `do` and an internal `define` of a `lambda` put the
procedure in a box, because the expander writes them with `set!`. If nothing assigns the name again and no earlier
statement mentions it, the prototype keeps the procedure in a register, and the procedure finds itself in its own frame.
Mutually recursive procedures keep their boxes.

| 36 programs, geometric mean over today | Instructions | Cycles | Speed |
|---|---|---|---|
| dispatch inlined | 0.76 | 0.74 | 1.35 times |
| dispatch inlined, `let` in place | 0.65 | 0.63 | **1.58 times** |
| `let` in place alone (41 programs) | 0.87 | 0.86 | 1.17 times |
| no box, over both changes (35 programs) | 0.95 | not read | about 1.05 times |

The last row's cycles were spoiled by other work on the machine; its instruction counts were not. **Published figures do
not carry over:** Chez's authors gained 1.44 times from the same transformation
([`scheme-compilers.md`](research/scheme-compilers.md) §6), where a direct call replaced an indirect one. Here the
dispatch costs far more than the box, and the gain is 5%.

The R7RS suite passed (1,226 of 1,226) with inlining alone, with the first two changes, and with all three, the last two
also under `PATINA_GC_STRESS=64` [P]. With inlining alone, a debug build also passed the VM crate's 191 tests and the
900 integration tests that are not ignored [P]. No other test was run on the prototypes. Link-time optimization on top
of the inlining gave nothing: fat LTO with one codegen unit retired 1% more instructions over ten programs, thin LTO
with `panic=abort` 1% fewer [P].

On loops of a few bytecodes, before inlining, per iteration:

| Loop | Instructions | Cycles |
|---|---|---|
| global procedure calling itself | 679 | 77 |
| the same with one `let` | 1,483 | 190 |
| the same, `let` in place | 762 | 86 |
| the same with three nested `let`s | 3,547 | 488 |
| the same, `let`s in place | 946 | 112 |
| named `let` | 799 | 93 |
| `do` | 799 | 91 |
| with a call to another procedure | 1,225 | 162 |

Entering a named `let` costs 219 cycles more than calling a global procedure that loops: a closure, a box and an extra
call [P].

**What went wrong on the way matters to a JIT.** The first version answered wrong values once a collection ran. The
liveness maps are derived from ranges of allocated registers, not from which registers are still read
(`pass5_codegen.rs`, `register_root_maps`), so a register given out of stack order fell inside a range the maps called
dead, and the collector overwrote it. Keeping stack order fixed it. A register allocator that does better than a bump
allocator needs maps computed from real liveness first [S, P].

### A faster loop, built

[`fast-loop.patch`](probes/patches/fast-loop.patch), on top of the other patch, adds a second dispatch loop of about 560
lines. It keeps the program counter, the frame's registers and the code's tables in local variables. Each instruction
does its work inside its arm. When the old loop has to take over, it leaves with a small code instead of a `Result`. The
steps differ in which bytecodes it runs itself. All were built with `let` in place, on both sides of each comparison
[P]:

| Build | Bytecodes it runs itself | Instructions | Cycles | Speed over `let` in place | Over today |
|---|---|---|---|---|---|
| Step 1: those that stay in one frame | 70% | 0.89 | 1.01 | 0.99 | – |
| Step 2: also calls, tail calls and returns | 85% | 0.74 | 0.84 | 1.19 | 1.9 |
| **Step 3: nearly all** | 99.5% | 0.63 | 0.70 | **1.43** | **2.3** |
| Step 3 with today's checks of each register and of the program counter | 99.5% | 0.70 | 0.74 | 1.36 | about 2.2 |
| Step 3 without range checks on heap reads | 99.5% | 0.55 | 0.68 | 1.48 | – |
| Leanest: also raw fixnum arithmetic and plain argument loops | 99.5% | 0.52 | 0.66 | 1.53 | 2.4 |

39 programs, except the last column, which covers the 36 of the table above (over all 39 it reads 1.86, 2.25 and 2.38).
The same binary against itself gave 1.00.

- **Partial coverage gains nothing.** Leaving the loop and coming back costs about 60 instructions, because all that it
  holds in local variables must be written back and read again. Step 1 ran 70% of all bytecodes itself and was no
  faster. Compiled code that exits often would meet the same cost.
- **Calls cost more than the kernels of section 3 say.** In step 3 a call of `fib` takes 311 instructions and 46 cycles,
  one of `tak` 339 and 61, and a turn of the named `let` loop 307 and 37. The kernels take 33, 33–36 and 21–22 cycles.
  Nobody has explained the difference in `tak`.
- **What is left.** The time outside the loop is 29% on average and 22% in the median program. The one dispatch jump
  that all bytecodes share takes 21% of the samples; asking LLVM to duplicate it changed nothing. Filling the window
  takes 16% of `tak` in the leanest build. In `mbrot`, 30% goes to preparing a primitive's context and checking its
  argument count.
- **It is a prototype.** Every step passed the R7RS suite (1,226 of 1,226), with and without `let` in place, also with a
  collection every 64 allocations. In a release build 875 integration tests passed. With `let` in place 874 did, and the
  one that failed asserts how `let` compiles. The two forms without range checks read a closure with 1,000 or more free
  variables wrongly. Not run on any form: debug and check builds, Clippy, Larceny's suites and the VM crate's own tests.
- **What a clean version needs:** one way out that writes everything back, which a type should enforce
  (`docs/VM_RUNTIME.md` §2.1 keeps the program counter in the frame stack on purpose); operands and jump targets checked
  once, when code is loaded, if the check at each use is to go; one borrow of the heap for the loop's life instead of
  one for each instruction; a primitive's address and argument count found at load; and the same loop in check builds,
  or those would test another one.

### Smaller frames

Giving temporaries back earlier shrank frames (`fib` from 13 registers to 11, `tak` from 17 to 14) and changed nothing
measurable in the interpreter. It would matter to compiled code, which fills or skips those slots (section 3).

## 3. A model of compiled code

[`model.c`](probes/model/model.c) writes out by hand, for two procedures, the code a compiler could emit under the frame
and value contract: 40-byte headers, tagged values in frame slots at every call, overflow and tag checks, a limit check
at each entry, and one C function for each fragment between calls, joined by guaranteed tail calls. clang compiled it.
It is not Cranelift output, and Cranelift's code will be somewhat worse. Branches are predicted almost perfectly here,
and three costs of the real thing are left out: the checks for a rebound primitive; except in the row that names a
return floor, the return path's check for prompts and handlers; and two or three instructions a call for the header. The
model writes the register that takes the result beside the caller's pc, where the VM keeps it in the callee's header
(`meta`), and it writes the callee's `link` from one constant, which only a procedure calling itself can do.

Instructions and cycles per call:

| Variant | `fib` | `tak` |
|---|---|---|
| the VM today | 742 / 102 | 795 / 119 |
| compact interpreter, stable Rust, one `match` loop | 206 / 40 | 210 / 33 |
| compact interpreter, C, threaded by tail calls | 189 / 30 | 200 / 28 |
| the same, new windows not filled | 137 / 24 | 160 / 25 |
| fragments, every value through its frame slot | 101 / 17 | – |
| fragments, values cached in registers between calls | 88 / 13 | 90 / 15 |
| the same, windows filled with vector stores | 52 / 10 | 54 / 10 |
| **the same, windows not filled** | **47 / 5.4** | **48 / 5.6** |
| the same, callee known | 34 / 4.5 | 37 / 5.4 |
| windows not filled, and a return floor | 50 / 5.5 | 49 / 5.8 |
| windows not filled, each result also written to its frame slot at once | 54 / 6.9 | 56 / 8.4 |
| native call and return over the same frames | 48 / 5.5 | 52 / 6.0 |
| native code without VM frames | 15 / 3 | 23 / 3.5 |
| Chez, script | – / 4.4 | – / 4.0 |

Per iteration of a loop over two variables: the VM today (named `let`) 799 / 91, the Rust interpreter 174 / 34,
fragments through frame slots 49 / 8.2, cached 20 / 3.1, cached with each result also written at once 29 / 4.8. With the
loop's procedure known, cached is 11 / 2.2 and written at once 18 / 2.7. Reversing a list, one `cons` a step: C
interpreter 180 / 27, cached fragments 24 / 15. Searching one: 184 / 23 and 18 / 3.3.

**The interpreter gains from its loop, not from a denser instruction**
([`interp_enum.rs`](probes/model/interp_enum.rs)). The rows above decode packed 32-bit words. The same loop over typed
instructions, a Rust `enum` with named fields, is as fast or faster, and at 24 bytes an instruction as fast as at 8 [P]:

| Instructions | `fib` | `tak` | loop |
|---|---|---|---|
| packed 32-bit words | 205 / 40 | 214 / 33 | 174 / 33 |
| `enum` of 8 bytes, one-byte registers | 191 / 33 | 198 / 33 | 162 / 22 |
| `enum` of 8 bytes, 16-bit registers, arguments in the registers after the procedure | 224 / 40 | 214 / 40 | 146 / 25 |
| `enum` of 24 bytes, 16-bit registers, a pointer to the argument list, as in the VM | 195 / 33 | 200 / 36 | 156 / 21 |

What these loops share, and the VM lacks, is a program counter, a frame pointer and a code pointer in local variables,
and arms that work on them without a call. The kernels fit any first-level cache, so a large program may still want
smaller instructions; the VM's take up to 40 bytes.

- **The window fill is the largest single cost left.** Frame invariant 1 (`GC_PRD.md` §11.1) has every push fill the
  registers that are not parameters. `fib` has 13 registers and one parameter. Without the fill a call takes 5.4 cycles
  instead of 10–13.
- **Clearing the unused stack at each collection would be cheap.** It is what `JIT_PRD.md` D5 (c) puts in the fill's
  place. [`clear.c`](probes/model/clear.c) clears 256 KiB, the step in which the stack grows, in 1.1 µs, and each
  further MiB in 4.5 µs, with the memory in the cache or out of it.
- **Fragments cost no more than native calls here.** With the callee known on both sides, the VM's frames cost
  1–2 cycles a call against native code that has none.
- **A return floor is nearly free.** A return owes more than a jump: it may have to close a prompt or a handler, or
  leave a nested loop. One word that holds the deepest frame with such a duty covers all of them
  ([`checks/source.md`](checks/source.md), D4). Comparing the frame with it costs 1 to 4 instructions a call and no
  cycles that these runs could tell from noise.
- **Write-through is cheap.** If every result goes to its frame slot at once and later reads come from a register, the
  frame is the interpreter's after every bytecode, and compiled code can stop at any of them with nothing to save. That
  costs 1.6 cycles a call in `fib`, 2.8 in `tak` and under 2 for a loop's turn, against storing only before calls.
- **Caching values between calls is worth 2–3 cycles a call** in these procedures, where almost every bytecode is next
  to a call. Loops gain more.

## 4. Returning by an indirect jump

A fragment returns with an indirect jump, which the return-address predictor does not see.
[`retpred.c`](probes/model/retpred.c) calls one small procedure from many sites. Cycles per call, loop included:

| Call sites | Order | Branches in the callee | Indirect jump | Native return |
|---|---|---|---|---|
| 1 | – | 0 | 7.3 | 6.0 |
| 8 | random | 0 | 38 | 36 |
| 8 | random | 8 random | 47 | 45 |
| 8 | repeating | 4 | 9.4 | 10.0 |
| 64 | random | 0 | 55 | 39 |
| 64 | random | 4 random | 64 | 45 |

So the design is safe on this machine until one hot procedure is called from dozens of places in an unpredictable order,
as a helper such as `memv` or a tree walker is. The choice must be measured again on x86-64 and with a many-site
program, not only with `fib` and `tak` [I].

## 5. What the bytecode looks like

From a counting build ([`dispatch-counter.patch`](probes/patches/dispatch-counter.patch)), 38 programs, mean share of
executed bytecodes, and the same for 36 of them with `let` in place:

| Bytecode | Today | `let` in place |
|---|---|---|
| closure variables and boxes | 23% | 20% |
| moves and constants | 16% | 16% |
| tests and branches | 11% | 13% |
| pairs, `eq?`, predicates (inline) | 9% | 11% |
| fixnum arithmetic and comparison (inline) | 8% | 10% |
| tail calls | 6% | 6% |
| globals | 6% | 6% |
| calls | 5% | 6% |
| returns | 5% | 5% |
| calls to primitives | 5% | 4% |
| making closures | 2.5% | 0.9% |
| vectors (inline) | 2% | 3% |

- **`let` in place removes 15% of all bytecodes** (geometric mean of the 16 programs whose two runs did the same work).
- **Procedures are short:** 8.7 bytecodes for each entry in the median program, in a window of 13 registers on average.
- **The hot set is tiny.** Five bodies cover 90% of the bytecodes in the median program and ten cover 99%. The largest
  hot body has 302 bytecodes (in `compiler`), or 389 with `let` in place (in `dynamic`). With a threshold of 1,000
  entries the hot bodies cover at least 97.7% of the bytecodes in every program but `string` (94.9%) and `compiler`
  (84.5%).
- **Fragments are small too:** 2.0 for each hot body and 7.5 bytecodes in each, counting only non-tail calls as cuts.
- **Types are stable.** No arithmetic bytecode met fixnums on some executions and anything else on others.
- **Call sites are mostly fixed.** A closure call reached a second callee in more than 1% of calls in only nine
  programs: `scheme` 60%, `cpstak` 29%, `deriv` 16%, `peval` 9%, `conform` 8%, `compiler` 2.5%, `mazefun`, `nucleic` and
  `matrix` 1–2%.

**Where the callee of an executed closure call comes from** (41 programs, mean share of calls, today's bytecode):

| The callee is | Share | Of these, a procedure calling itself |
|---|---|---|
| the `lambda` of a `let` | 19% | – |
| a local procedure in a cell (named `let`, `do`, `letrec`, internal `define`) | 39% | 27% |
| a global | 35% | 15% |
| a free variable | 4% | 0.1% |
| a parameter | 2% | – |
| the result of a call, or read from a pair or vector | 2% | – |

- Every cell and global site met one callee in the whole run. That is an observation: a compiler can prove it for a cell
  nothing assigns again, and for a global only under a guard.
- The first three rows make up 99.6% of the calls in the median program. They are the minority only in `scheme` (27%),
  an interpreter built from closures. `cpstak` (57%), `deriv` (64%), `matrix` (71%) and `equal` (73%) follow.
- Between two transfers (closure call, tail call or return) the median program executes 6.6 bytecodes.

## 6. Prediction for the suite

For each of 28 programs with every input at hand: the bytecodes it executes with `let` in place, times an assumed cost
for each kind once compiled, plus the time it spends outside the dispatch loop, as measured on step 3 of section 2's
prototype ([`measured.py`](probes/r7rs/measured.py)) [I].

**The assumed costs** are 4 cycles for a call and 2 for a return, 0.8 for arithmetic with its checks, 1 for a global, 6
for a call to a primitive, and 0.25 more for each result stored at once. They come to 11 cycles for a call of `fib`, 10
for one of `tak` and 9.5 for a loop's turn: 1.6 times the C model's on average. "Dearer calls" takes 5.5 for a call, 3
for a return, 1.1 for arithmetic and 14 for a primitive. Neither set was measured.

The tier's speed over the interpreter, in runs of 1 s, compile time included (section 7). The second figure of a pair
leaves out the call kernels (`tak`, `takl`, `ntakl` and `sum`; `fib` is not among the 28):

| Time outside the loop | The interpreter gains | Costs as assumed | Dearer calls | Twice as dear as assumed |
|---|---|---|---|---|
| as today | – | **2.14 / 1.86** | 1.97 / 1.71 | 1.53 / 1.41 |
| a quarter less | 1.08 | **2.25 / 1.97** | 2.05 / 1.79 | 1.57 / 1.45 |
| half | 1.18 | 2.40 / 2.12 | 2.17 / 1.90 | 1.61 / 1.50 |
| as today, over the leanest loop | – | 1.99 / 1.75 | 1.84 / 1.61 | 1.42 / 1.32 |
| a quarter less, over the leanest loop | 1.08 | 2.09 / 1.84 | 1.90 / 1.67 | 1.44 / 1.35 |
| as today, over the build with `let` in place but without the new loop | – | 2.89 / 2.49 | 2.68 / 2.31 | – |

- **Over today's VM** the tier is then about 5 times as fast: 2.3 for the interpreter, times 1.97–2.14. Without the new
  loop it would be 4.4–4.7. So once a tier exists, the loop adds about 7%.
- **How dear may compiled code be?** The gain falls to 1.5 times once every compiled bytecode costs 2.1 times what is
  assumed, at 25 µs a bytecode, or 1.8 times at 100 µs. That is about three times the C model's cycles.
- **What limits it is the time outside the loop:** 14% in primitives, 8% in allocation, 5% in other runtime work and 1%
  in collection, on average. The largest shares are `ctak` (88%, copying continuations), `destruc` (70%), `sumfp` (69%)
  and `fibfp` (62%). Compiled code that took no time and cost nothing to make would run the suite 5.5 times as fast as
  the loop, or 3.8 times without the call kernels.
- **The gain is uneven.** `ctak` gains 1.1 times and six of the 28 programs gain less than 1.5, or ten with dearer
  calls. The four call kernels gain about five times.
- **Filling the windows** would cost the tier 5–8%: a compiled call takes 4.6 to 8 cycles more, and the gain falls from
  2.14 to 1.98–2.04.

Speed over today's VM. The first four columns and the share outside the loop are measured, the last two predicted (costs
as assumed):

| Program | Inlined | and `let` in place | and the loop | leanest loop | Outside the loop | Tier over the loop | Tier over today |
|---|---|---|---|---|---|---|---|
| array1 | 1.59 | 1.53 | 2.8 | 3.6 | 17% | 2.2 | 6.1 |
| browse | 1.31 | 1.74 | 2.1 | 2.1 | 36% | 1.9 | 4.0 |
| compiler | 1.29 | 1.80 | 2.1 | 2.2 | 33% | 1.3 | 2.8 |
| conform | 1.31 | 1.54 | 2.1 | 2.2 | 8% | 3.0 | 6.3 |
| cpstak | 1.36 | 1.42 | 2.4 | 2.4 | 1% | 4.6 | 10.8 |
| ctak | 1.04 | 1.05 | 1.1 | 1.1 | 88% | 1.1 | 1.2 |
| deriv | 1.49 | 1.41 | 1.8 | 1.8 | 18% | – | – |
| destruc | 1.30 | 1.34 | 1.7 | 1.8 | 70% | 1.2 | 2.1 |
| diviter | 1.49 | 1.45 | 2.7 | 3.1 | 28% | 1.8 | 4.8 |
| divrec | 1.42 | 1.41 | 2.5 | 2.5 | 28% | 1.7 | 4.3 |
| dynamic | 1.27 | 1.80 | 2.2 | 2.3 | 47% | 1.4 | 3.2 |
| fft | 1.48 | 2.24 | 3.3 | 3.7 | 49% | 1.5 | 5.1 |
| fib | 1.38 | 1.37 | 2.2 | 2.2 | 0% | – | – |
| fibc | – | – | 1.3 | 1.3 | 76% | – | – |
| fibfp | 1.20 | 1.22 | 1.7 | 1.8 | 62% | 1.4 | 2.4 |
| gcbench | 1.30 | 1.28 | 1.9 | 2.0 | 57% | – | – |
| matrix | 1.38 | 1.85 | 2.7 | 3.0 | 18% | 2.3 | 6.1 |
| maze | 1.35 | 1.84 | 2.6 | 2.7 | 22% | 2.0 | 5.1 |
| mazefun | 1.29 | 1.41 | 2.1 | 2.1 | 31% | 2.0 | 4.2 |
| mbrot | 1.26 | 1.97 | 2.6 | 2.7 | 69% | – | – |
| nboyer | 1.41 | 1.62 | 2.1 | 2.2 | 10% | – | – |
| nqueens | – | – | 2.0 | 1.9 | 6% | – | – |
| ntakl | 1.43 | 1.38 | 1.7 | 1.7 | 0% | 6.2 | 10.7 |
| nucleic | 1.23 | 1.58 | 1.9 | 2.1 | 34% | – | – |
| paraffins | 1.27 | 1.21 | 1.6 | 1.6 | 69% | – | – |
| parsing | 1.37 | 1.75 | 2.7 | 3.0 | 38% | 1.6 | 4.1 |
| peval | 1.33 | 1.95 | 2.7 | 2.8 | 22% | 2.0 | 5.4 |
| pnpoly | 1.37 | 2.30 | 3.9 | 4.5 | 41% | 1.6 | 6.2 |
| primes | 1.49 | 1.49 | 2.2 | 1.9 | 20% | 2.3 | 5.0 |
| puzzle | 1.38 | 2.21 | 3.5 | 4.3 | 22% | 2.0 | 7.0 |
| quicksort | 1.39 | 2.45 | 3.7 | 4.0 | 11% | 2.6 | 9.5 |
| sboyer | 1.33 | 1.32 | 2.1 | 2.1 | 6% | – | – |
| scheme | 1.36 | 1.47 | 2.0 | 2.4 | 17% | 2.5 | 5.0 |
| simplex | 1.43 | 1.50 | 2.3 | 2.5 | 19% | 1.9 | 4.3 |
| sum | 1.45 | 1.28 | 2.7 | 3.6 | 0% | 3.6 | 9.6 |
| sumfp | 1.14 | 1.17 | 1.8 | 1.9 | 69% | 1.3 | 2.3 |
| tak | 1.39 | 1.41 | 1.8 | 2.1 | 0% | 5.9 | 10.7 |
| takl | 1.45 | 2.68 | 3.9 | 3.9 | 0% | 4.5 | 17.5 |
| triangl | – | – | 2.8 | 3.0 | 1% | – | – |

**An earlier form of this section** modelled the interpreter as well, from the kernels of section 3. It said 2.7 times
today's speed for the loop where 2.3 was then measured, and so 1.4–1.8 times for the tier over it. The proposals and
reviews in [`design/`](design/) and some of the checks were written against those figures.
[`predict.py`](probes/r7rs/predict.py) computes them.

## 7. What compile time does to a run

A computation, not a measurement [I], for the same 28 programs. It adds the entries and executed bytecodes of each body
([`bodies.py`](probes/r7rs/bodies.py)) [P] and a compile cost for each body that reaches the threshold. Compiling stops
the program, except in the rows for a second thread, where one spare core does it and the program goes on interpreting
meanwhile. Speed is over the measured loop, by the time the run takes there; the worst program in a run of 0.03 s is in
brackets.

| Compile cost per bytecode, and when a body is compiled | 0.03 s | 0.1 s | 0.3 s | 1 s | 10 s |
|---|---|---|---|---|---|
| free | 2.37 | 2.37 | 2.37 | 2.37 | 2.37 |
| 25 µs, at 1,000 entries | 1.38 (0.35) | 1.78 | 2.07 | 2.24 | 2.35 |
| 25 µs, at break-even | 1.58 (0.98) | 1.86 | 2.06 | 2.22 | 2.34 |
| **25 µs, at 3,000 entries for each bytecode of the body** | 1.52 (0.99) | 1.75 | 1.96 | **2.14** | 2.31 |
| the same with dearer calls | 1.46 (0.99) | 1.65 | 1.83 | 1.97 | 2.11 |
| the same with code twice as dear as assumed | 1.25 (0.96) | 1.36 | 1.45 | 1.53 | 1.60 |
| 25 µs, at 6,000 entries for each bytecode | 1.44 (0.99) | 1.66 | 1.87 | 2.07 | 2.29 |
| 50 µs, at 6,000 entries for each bytecode | 1.40 (0.97) | 1.61 | 1.83 | 2.05 | 2.28 |
| **25 µs on a second thread,** at 1,000 entries | 2.03 (1.11) | 2.22 | 2.31 | 2.35 | 2.37 |
| the same with dearer calls | 1.89 (1.11) | 2.04 | 2.11 | 2.14 | 2.15 |
| 50 µs on a second thread, at 1,000 entries | 1.88 (1.10) | 2.12 | 2.26 | 2.33 | 2.37 |
| templates: 0.3 µs, code 1.18 times slower, at break-even | 2.11 (1.11) | 2.16 | 2.17 | 2.18 | 2.18 |
| the same with dearer calls | 1.91 (1.11) | 1.95 | 1.96 | 1.97 | 1.97 |

25–50 µs is what Teramim published for Cranelift, and 0.3 µs and 1.18 are its figures for templates
([`cranelift-languages.md`](research/cranelift-languages.md)). The 1.18 compares whole runs, with Cranelift compiling on
two other threads, so the templates' code alone may be slower by more. **Break-even** is the entry count at which the
time already lost to interpreting equals the cost of compiling, so waiting for it never costs more than twice the best
choice.

- **1,000 entries is far too early for Cranelift** on the program's own thread. Half of the hot bodies break even
  between 16,000 and 38,000 entries (median 25,000). At 1,000, `compiler` would take 2.9 times as long as interpreted in
  a run of 0.03 s.
- **A count that grows with the body's size is a rule a compiler can apply,** since it needs no knowledge of the future.
  At 3,000 entries for each bytecode no program loses over 1%, and the median program spends 5 ms compiling in a run of
  1 s, `compiler` 41. The number follows from the compile cost: at 50 µs it is 6,000.
- **Slower compiling matters less than dearer code.** At 50 µs instead of 25 the tier loses 4% in runs of 1 s, and 8% in
  runs of 0.1 s.
- **On the program's own thread, templates are ahead in runs of up to a second and Cranelift by 6% in long ones.** With
  a second thread Cranelift is ahead from runs of 0.1 s.
- **A second thread lets the threshold be low again.** No program loses. The compiling still costs memory and a core.
- The computation spreads each body's entries evenly over the run. A program with phases gains less. It leaves out the
  cost of handing the code over, and any slowing of the program by the other thread.

## 8. Side findings

- **`length` hashes every pair.** `Heap::list_len` and `is_list` detect cycles with a `HashSet` under Rust's default
  hash (`patina-core/src/heap/mod.rs`, about line 3518). `(length l)` costs 117 cycles an element, against 79 for a loop
  written in Scheme and run by the VM. Hashing takes at least 25% of `paraffins` and 17% of `destruc` [P]. Two functions
  in the same file, `spine` and `spine_is_circular`, find a cycle with a second pointer at half the speed and allocate
  nothing; `list_len` and `is_list` could do the same. Filed as
  [#1204](https://github.com/avalonalex/patina/issues/1204).
- **Without the closure of a `let`, nothing is collected while a deep recursion returns.** A return is not a poll site
  (`docs/GC_DESIGN.md` §7, since #700), but a `let` calls a closure, and a call polls. `(+ (f (- n 1)) (vector-length
  (make-vector 100 0)))` at a depth of 300,000 lets 225 MiB pile up and peaks at 298 MB. With a `let` around the
  recursive call it peaks at 64 MB, and at 298 again once `let` is compiled in place [P]. If every return polls, a list
  of 10⁶ built by recursion takes 25% longer and its longest pause goes from 4 ms to 12. If a return collects only once
  the wait has passed 64 MiB, the first program peaks at 132 MB and the second is as before. The test costs 0.3% in
  instructions over 39 programs [P]. Filed as [#1205](https://github.com/avalonalex/patina/issues/1205).
- **Continuation capture is copying.** In `ctak` and `fibc`, 44–49% of the samples copy frames or retire snapshots. A
  JIT does not touch that.
- **Start-up is loading, not running.** At `b17eea3f`, a script that only imports `(scheme base)` takes 41 M cycles, or
  10 ms, and one that imports all fourteen R7RS-small libraries 49 M. One that imports eighteen R7RS-large libraries
  takes 2,106 M, or half a second, and 7.0 G instructions [P]. A sampling profile of it shows macro expansion, scope
  sets and hashing, and next to nothing in the dispatch loop. So neither a faster loop nor a JIT shortens it. The check
  of root maps that the plan adds would lengthen it, and so needs a limit.

## 9. Two questions the GC plan leaves to its spike

The plan's kill criteria K6 and K7 wait for a spike on Cranelift (`GC_PRD.md` §20). The model can speak to both now, on
this machine and without Cranelift.

**K7: is a call through two loads too slow?** A call reads the code descriptor from the closure and the entry address
from the descriptor. Built so that the closure holds the entry itself, `fib` takes 5.7 cycles a call instead of 5.4 and
`tak` 5.6 instead of 5.6 (two rounds, within 0.1) [P]. **The second load costs nothing here**, since the branch is
predicted long before the address arrives.

**K6: what do self-tagged flonums give compiled code?** [`floats.c`](probes/model/floats.c) runs three loops, each one
fragment, and writes every result to a frame slot. Cycles per turn, two rounds within 0.1 except `sum` with boxes
(within 0.9) [P]:

| Loop | Boxes, buffer 32 KiB | Boxes, buffer 8 MiB | Self-tagged | Self-tagged, decoded number carried | Unboxed in the loop |
|---|---|---|---|---|---|
| `x ← x·0.5 + 1` | 21.0 | 21.3 | 34.0 | 5.9 | 5.4 |
| one Mandelbrot step | 58.9 | 65.4 | 53.5 | 9.6 | 8.8 |
| sum of a vector's elements | 13.1 | 12.0 | 16.6 | 3.9 | 2.6 |

- **Translated one operation at a time, self-tagging gains nothing,** although it stores half as much and allocates
  nothing. Each operation moves its result from a float register to a general one, encodes it, and the next moves it
  back. In a loop where each turn needs the last one's result, those moves are the time. Boxes avoid them: the next
  operation loads the number straight into a float register.
- **Carrying the decoded number beside the tagged word makes it 3.3 to 6.1 times as fast as boxes,** close to code that
  never boxes. The compiler keeps both in registers. The word is still made, tested and stored, but no later operation
  waits for it.
- **That needs no type profile.** Decoding a word that is not a flonum gives a useless number, not a fault. So a loop
  can carry the decoded form of a variable of unknown type and test the word before it uses the number. A box cannot be
  opened before it is tested.
- So K6's float kernel must be compiled this way. Otherwise it would reject the encoding for the wrong reason. The
  comparison leaves out collection, which favours boxes.

## 10. The probe with Cranelift, 2026-12-26

[J1](../../JIT_PRD.md#j1) of the plan, which also took the place of the GC plan's stage 6
([#1397](https://github.com/avalonalex/patina/issues/1397)). Real Cranelift code this time: a translator from
`patina --dump` listings, by the rules of the plan's §5.2–5.8, over the VM's own frame layout, with everything the C
model left out. The rules for reading it were posted before anything was timed; what changed afterwards is said below.

- **Versions.** Cranelift 0.135.12 is judged, and 0.138.2 was measured beside it. Bytecode from `main` at `a8469135`.
- **Machines.** The M4 Pro of the other sections, in cycles. Three of GitHub's hosted x86-64 machines, in processor
  time.
- **Method.** Code and data are placed at new addresses in every round, over many short processes. Figures are medians,
  except K7's, which are means over the placements.
- **Correctness.** 99 kernels and forms gave their known answers, under both versions and on both processors, with
  Cranelift's verifier and register-allocation checker on.

**How dear compiled code is, for JK1.** `fib`, `tak` and the loop that reads its procedure from a box, over the 11, 10
and 9.5 cycles the prediction assumes. On x86-64, the time over the C model's on the same machine, divided by 1.6 [P]:

| | `fib` | `tak` | loop | Geometric mean |
|---|---|---|---|---|
| Mac, cycles | 9.99 | 11.59 | 7.08 | **0.92** |
| AMD EPYC 7763, ns | 5.03 | 5.48 | 3.26 | **0.95** |
| AMD EPYC 9V74, ns | 4.06 | 4.30 | 2.73 | **0.92** |
| Intel Xeon 8573C, ns | 4.31 | 4.71 | 3.69 | **0.82** |

**Cranelift's code costs a little less than the study assumed.** The limit for a trial was 2.15. A loop whose procedure
is known, as the plan's [V2](../../JIT_PRD.md#v2) would make it, takes 3.5 cycles a turn on the Mac. Filling new windows
makes `fib` and `tak` cost 1.5 times as much on the Mac and the Intel machine, and 1.3 times on the AMD ones.

**What compiling costs.** 311 bodies have over 1% of their program's executed bytecodes. 305 of them were compiled, 7,983
bytecodes in 37 programs. They were found in the listings by their length, and six had no match there [P]:

| | Mac | A hosted x86-64 machine | Another, in the first run |
|---|---|---|---|
| Time a bytecode | 6.1 µs | 8.6 µs | 12.1 µs |
| The same with the single-pass register allocator, whose code is 1.8–1.9 times as large | 3.9 µs | 5.3 µs | 7.3 µs |
| Machine code a bytecode | 46 B | 57 B | 62 B |

The last column was measured before the change of frame addresses told of below, so the two hosted machines cannot be
compared. On the Mac that change took the price from 6.7 µs to 6.1, and the code from 49 B to 46. The predictions use
12.1 µs for x86-64 all the same, as the worst seen. One program's hot bodies take 0.8 ms in the median and 5.8 ms at
most, on the Mac. The compiler's own memory for one body is 34 KiB in the median and 1 MiB at most.

**The prediction of section 6 at these prices** [I]. 28 programs, runs of 1 s, over the faster loop; the second figure
of a pair leaves out the call kernels:

| | Time outside the bytecode as today | A quarter less, after V4 |
|---|---|---|
| As the study assumed, 25 µs | 2.14 / 1.86 | 2.25 / 1.97 |
| As measured on the Mac | 2.35 / 2.05 | 2.50 / 2.20 |
| At the dearest prices on a hosted machine | 2.27 / 1.97 | 2.40 / 2.11 |
| Twice as dear as measured on the Mac | 1.66 / 1.53 | 1.71 / 1.58 |

By the length of the run, as measured on the Mac: 1.84 at 0.03 s, 2.08 at 0.1 s, 2.24 at 0.3 s and 2.44 at 10 s. The
third row uses x86-64's prices with the Mac's interpreter: the finished interpreter's own times there are in section 11.

**The GC plan's three questions** [P]. Bold is past its limit:

| | Limit | Mac | AMD 7763 | AMD 9V74 | Intel 8573C |
|---|---|---|---|---|---|
| K6: self-tagged floats over the faster form of box | at least 1.30 | 1.385 | **1.289** | **1.277** | **1.163** |
| – `x ← x·0.5 + 1` / Mandelbrot step / sum of a vector | | 1.31 / 1.54 / 1.32 | 1.44 / 1.37 / 1.08 | 1.44 / 1.30 / 1.11 | 1.31 / 1.22 / 0.98 |
| – over plain boxes, as in section 9 | | 2.39 | 2.06 | 1.89 | 1.42 |
| – over the faster form, buffer of 8 MiB | | 1.41 | 1.34 | 1.30 | 1.22 |
| K7: the two-load call over a one-load entry, `fib` / `tak` | at most 1.03 | 0.989 / 1.004 | 0.986 / **1.038** | 0.967 / 1.006 | 1.003 / 1.021 |
| – the second load alone, same tests on both sides | | 0.996 / 0.998 | 1.001 / 1.020 | 1.011 / 1.003 | 1.007 / 1.009 |
| K11: fragments over native calls, `fib` / `tak` | at most 1.08 | 0.937 / 0.856 | 0.989 / 0.979 | 0.957 / 0.926 | 1.039 / 0.924 |
| – 64 return places in random order (reported) | | 1.20 | 1.29 | 1.34 | 1.28 |

- **K6: section 9 compared with the wrong box.** A box can carry its decoded number too, and then most of the gap
  closes: the box is still allocated and stored, but no later operation waits for it. That form is the fair rival, and
  it is 1.7 to 2.6 times as fast as a plain box in the first loop. In cycles on the Mac: 6.4 against 8.4, 17.2 against
  26.4, and 5.6 against 7.5. The comparison still leaves out collection, which favours boxes.
- **The owner kept the floats in the value word** on 2026-12-26, though x86-64 is under the limit.
- **K6 with 0.138.2** is 1.40 on the Mac, 1.35 and 1.31 on the AMD machines and 1.18 on the Intel one.
- **K7: `tak` on one AMD machine is the one miss,** 3.8% with a 95% interval of 3.4–4.2%. Half of it is the load and
  half is where the tests stand.
- **K11: a fragment's jump costs at most 4% more than a native return, and often less,** except with many return places in random order.

**What the generated code taught.**

- **On x86-64 a fragment has nine free registers.** The `Tail` convention makes the called side save the others, so a
  fragment that needs a tenth pays three saves and three restores. The first translation kept the next frame's address
  in a register, and that alone made `tak`'s calls 14–25% slower than a one-load entry. Addressing both frames from the
  pointer the fragment was given ended it.
- **`fib` has two speeds, 20% apart, by the address its code lands at.** Aligning fragments to 8, 32 or 64 bytes does
  not help. A comparison of two builds must place the code many times.
- **Landing pads would break the design's jumps.** With `use_bti` a function starts with `bti c`, but the jump to
  another fragment goes through `x1`, and `bti c` accepts a jump only through `x16` or `x17`.
- **Facts the GC plan's stage 6 wanted,** in both versions: a prologue does not save the pinned register; two results of
  the `Tail` convention arrive in `x2` and `x3` (`rax` and `rcx`); a test of one bit becomes `tbnz`, or `test` and
  `jnz`.

**What changed after the rules were posted.** K7 was to be read from medians. `fib`'s two speeds make a median jump by
10% from sample to sample, so it is read from means; three small samples had already been seen. And the x86-64 machines
were measured twice, before and after the change of frame addresses above. It was announced, made for every form alike,
and followed by one rerun. In the first run K6 read 1.24, 1.28 and 1.16, K7 up to 1.25 and K11 up to 1.27. JK1's cycles
stayed unread until the owner had set the mark.

## 11. The interpreter on x86-64

2026-12-27, on GitHub's hosted Linux machines (`ubuntu-latest`), to learn whether they can judge the trial ([D7](../../JIT_PRD.md#d7)).
The 36 programs, eight rounds in random order, processor time. "Start" is `a17d9aab`, before V1; "V3" is `d93e2101`;
"now" is `4df22186`, after V4. The branch `x86-timing-probe`, never merged, holds the script and the workflow.

| Over "now", geometric mean [95% interval] [P] | Intel 6975P-C | Intel 6975P-C | AMD 9V45 |
|---|---|---|---|
| A copy of the same build | 0.997 [0.995, 0.999] | 0.999 [0.996, 1.002] | 0.997 [0.990, 1.004] |
| V3 | 1.063 [1.061, 1.064] | 1.065 [1.063, 1.068] | 1.096 [1.088, 1.103] |
| Start | 2.59 [2.59, 2.60] | 2.61 [2.60, 2.62] | 3.08 [3.07, 3.09] |

- **They are exact enough.** One run of one program is off by 0.6% in the median on Intel and 1.3% on AMD, and by 4–7%
  at the 95th percentile. By program, the medians of the copy lie between 0.985 and 1.027.
- **V4 gains less there:** 1.06 to 1.10 times, where the Mac read 1.12.
- **Instructions under Valgrind's `cachegrind`** differ between two runs of one build by 0.01% in the median and 0.05%
  at most. V3 over now: 1.070.

## Not measured

- What it costs to enter compiled code and to leave it.
- Compiled code's effect on programs that spend their time in allocation or primitives, beyond the prediction.
- The faster loop in the form in which it could be merged, and in debug and check builds.
