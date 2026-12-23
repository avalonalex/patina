# What a JIT could win here: measurements and prototypes

What limits the VM's speed today, what cheaper changes than a JIT buy, and how much is left for compiled code to win.

- **Date and revision:** 2026-12-23, `main` at `a8469135`, plain release build.
- **Machine:** Apple M4 Pro (8 performance and 4 efficiency cores), 24 GiB, macOS 27.2, Rust 1.97.1. Nothing was
  measured on x86-64.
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
4. No Cranelift code was compiled. A hand-written C model of compiled code, under the frame rules of `PRD/GC_PRD.md`
   §11, runs `fib` in 5.4 cycles a call against today's 102. An interpreter with a compact encoding, written in stable
   Rust, needs 40 [P].
5. **Filling each new window nearly doubles the cost of a compiled call**, even with vector stores [P].
6. Returning by an indirect jump costs the same as a native return on this machine, except where one procedure returns
   to many call sites in random order. There it costs 17–20 cycles more [P].
7. Predicted for the suite, relative to today: a compact interpreter 2.7 times, tier 1 4.4–4.9 times, or 3.6 if its code
   is half as good as assumed. **So tier 1 is worth about 1.4–1.8 times over a good interpreter**, and about 4 times on
   call-bound programs [I].
8. **At Cranelift's published compile cost a hot body must be entered about 40,000 times before compiling it pays,** not
   1,000. With a threshold set that way, Cranelift and a template JIT come within about 5% of each other in runs of
   0.3 s or more. Compiling on a second thread closes the gap in shorter ones too [I].
9. Hot code is small. At a threshold of 1,000 entries the median program compiles 12 bodies and 181 bytecodes [P].
10. **93% of executed closure calls go to a callee that needs no profile to find** (mean of 41 programs): a `let`, a
    local procedure in a cell, or a global. 43% are a procedure calling itself. No arithmetic site saw both fixnums and
    other numbers in any program [P].
11. **In compiled code, self-tagged flonums pay only if the compiler carries the decoded number beside the tagged
    word.** Then a float loop runs 3.3–6.1 times as fast as with boxes. Without that, it runs at 0.6–1.1 times their
    speed [P].
12. **The design the PRD recommends** (every result stored at once, windows not filled) is predicted to run
    1.6–1.7 times as fast as the compact interpreter in runs of 1 s with its compile time counted, and 1.24 times if its
    code is twice as dear [I].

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

## 2. Three changes to the interpreter

They were built and measured in a throwaway copy ([`interp-steps.patch`](probes/patches/interp-steps.patch)).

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
  hot body anywhere has 302 bytecodes. With a threshold of 1,000 entries the hot bodies cover at least 97.7% of the
  bytecodes in every program but `string` (94.9%) and `compiler` (84.5%).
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

For each program: the bytecodes it executes with `let` in place, times an assumed cost for each kind, plus the time it
spends today outside the interpreter, unchanged ([`predict.py`](probes/r7rs/predict.py)) [I]. The compiled costs assume
4 cycles for a call and 2 for a return, 0.8 for arithmetic with its checks, 1 for a global, and 6 for a call to a
primitive. The compact interpreter's are 14, 7, 4, 4 and 12. Both sets were chosen to agree with section 3.

| 36 programs, geometric mean | Over today | Over the compact interpreter |
|---|---|---|
| the two changes of section 2 (measured) | 1.58 | – |
| compact interpreter | 2.7 | 1 |
| tier 1, each compiled operation twice as dear as assumed | 3.6 | 1.4 |
| tier 1, windows filled (12 cycles a call) | 4.4 | 1.65 |
| tier 1 | 4.9 | 1.8 |
| tier 1, and the time outside the interpreter halved | 7.3 | 2.1 (both halved) |

- Chez is 30 times as fast as today's VM on the same programs, so even the best row leaves a factor of about four. That
  remainder is the work of an optimizing compiler (inlining, known calls, loops without frames, unboxed arithmetic) and
  of faster primitives, not of machine code as such.
- **The ceiling is low.** The compact interpreter would spend 59% of the median program's time on bytecode. Compiled
  code that took no time at all would make that program 2.5 times as fast, and a quarter of the programs less than
  1.7 times (32 programs with every input at hand).
- **Write-through frames cost about 6%.** With 0.25 cycles more for each result, the price of section 3, tier 1 is worth
  1.72 times over the compact interpreter instead of 1.82 (32 programs). The dearer costs that one of the proposals
  assumes (5.5 cycles for a call, 3 for a return, 14 for a primitive) give 1.60.
- **The average leans on five call kernels.** Without `fib`, `tak`, `takl`, `ntakl` and `sum`, tier 1 is worth
  1.64 times over the compact interpreter instead of 1.82, and 1.29 if its code is twice as dear. In 10 of the 32
  programs the gain is below 1.5 times.
- The prediction is too high for `ctak`, whose interpreter share is largely copying of continuations.
- Time outside the interpreter sets the limit. While it stays as it is, making the interpreted part 20 times as fast
  would still give only 5.7 times.

Speed over today's VM. The first two columns are measured, the other three predicted:

| Program | Inlined | Inlined, `let` in place | Compact interpreter | Tier 1, windows filled | Tier 1 |
|---|---|---|---|---|---|
| array1 | 1.59 | 1.53 | 2.5 | 5.1 | 5.1 |
| browse | 1.31 | 1.74 | 2.5 | 3.6 | 3.6 |
| compiler | 1.29 | 1.80 | 4.2 | 6.5 | 7.2 |
| conform | 1.31 | 1.54 | 3.4 | 6.1 | 7.9 |
| cpstak | 1.36 | 1.42 | 3.1 | 6.6 | 6.6 |
| ctak | 1.04 | 1.05 | 3.1 | 3.5 | 3.5 |
| deriv | 1.49 | 1.41 | 2.6 | 4.2 | 5.0 |
| destruc | 1.30 | 1.34 | 1.6 | 2.0 | 2.0 |
| diviter | 1.49 | 1.45 | 2.0 | 3.2 | 3.2 |
| divrec | 1.42 | 1.41 | 1.7 | 2.3 | 2.6 |
| dynamic | 1.27 | 1.80 | 2.5 | 3.0 | 3.2 |
| fft | 1.48 | 2.24 | 2.6 | 3.2 | 3.2 |
| fib | 1.38 | 1.37 | 2.9 | 6.4 | 11.7 |
| fibfp | 1.20 | 1.22 | 1.6 | 1.9 | 2.1 |
| gcbench | 1.30 | 1.28 | 1.7 | 2.1 | 2.2 |
| matrix | 1.38 | 1.85 | 3.4 | 5.6 | 6.0 |
| maze | 1.35 | 1.84 | 2.9 | 4.5 | 5.0 |
| mazefun | 1.29 | 1.41 | 2.5 | 4.2 | 4.4 |
| mbrot | 1.26 | 1.97 | 2.2 | 2.6 | 2.6 |
| nboyer | 1.41 | 1.62 | 3.2 | 6.3 | 7.3 |
| ntakl | 1.43 | 1.38 | 3.4 | 11.2 | 13.6 |
| nucleic | 1.23 | 1.58 | 2.6 | 3.6 | 4.1 |
| paraffins | 1.27 | 1.21 | 1.4 | 1.7 | 1.7 |
| parsing | 1.37 | 1.75 | 2.5 | 3.5 | 3.7 |
| peval | 1.33 | 1.95 | 3.2 | 5.0 | 5.4 |
| pnpoly | 1.37 | 2.30 | 2.9 | 4.0 | 4.0 |
| primes | 1.49 | 1.49 | 2.2 | 3.5 | 3.9 |
| puzzle | 1.38 | 2.21 | 2.9 | 5.2 | 5.2 |
| quicksort | 1.39 | 2.45 | 3.5 | 5.6 | 6.1 |
| sboyer | 1.33 | 1.32 | 3.5 | 7.9 | 9.6 |
| scheme | 1.36 | 1.47 | 3.2 | 5.6 | 6.8 |
| simplex | 1.43 | 1.50 | 3.2 | 5.7 | 6.3 |
| sum | 1.45 | 1.28 | 3.1 | 13.0 | 13.0 |
| sumfp | 1.14 | 1.17 | 1.7 | 2.2 | 2.2 |
| tak | 1.39 | 1.41 | 3.2 | 8.2 | 13.9 |
| takl | 1.45 | 2.68 | 4.5 | 10.6 | 11.4 |

## 7. What compile time does to a run

A computation, not a measurement ([`tierup.py`](probes/r7rs/tierup.py)) [I]. For 28 programs with all the inputs: the
entries and executed bytecodes of each body ([`bodies.py`](probes/r7rs/bodies.py)) [P], the assumed costs of section 6,
and a compile cost for each body that reaches the threshold. Compiling stops the program, except in the last three rows,
where one spare core does it and the program goes on interpreting meanwhile. Speed is over the compact interpreter, by
the time the run takes there; the worst program is in brackets.

| Compile cost per bytecode, and when a body is compiled | 0.03 s | 0.1 s | 0.3 s | 1 s | 10 s |
|---|---|---|---|---|---|
| free | 1.82 | 1.82 | 1.82 | 1.82 | 1.82 |
| 25 µs, at 1,000 entries | 1.16 (0.23) | 1.45 (0.37) | 1.64 (0.62) | 1.75 (1.01) | 1.81 |
| 25 µs, at break-even | 1.39 (0.96) | 1.55 (1.00) | 1.67 (1.10) | 1.74 (1.13) | 1.81 |
| 50 µs, at 1,000 entries | 0.91 (0.13) | 1.26 (0.21) | 1.52 (0.38) | 1.69 (0.72) | 1.80 |
| 50 µs, at break-even | 1.29 (0.89) | 1.46 (0.98) | 1.60 (1.02) | 1.70 (1.13) | 1.80 |
| 0.3 µs, code 1.18 times slower, at break-even | 1.68 (1.12) | 1.70 (1.12) | 1.71 (1.12) | 1.71 (1.12) | 1.72 |
| **25 µs on a second thread,** at 1,000 entries | 1.68 (1.13) | 1.77 (1.13) | 1.80 (1.13) | 1.82 (1.13) | 1.82 |
| 25 µs on a second thread, at break-even | 1.48 (1.01) | 1.63 (1.09) | 1.72 (1.13) | 1.78 (1.13) | 1.82 |
| 50 µs on a second thread, at 1,000 entries | 1.61 (1.12) | 1.73 (1.13) | 1.78 (1.13) | 1.81 (1.13) | 1.82 |

25–50 µs is what Teramim published for Cranelift; 0.3 µs and 1.18 are its figures for templates
([`cranelift-languages.md`](research/cranelift-languages.md)). **Break-even** is the entry count at which the time
already lost to interpreting equals the cost of compiling, so waiting for it never costs more than twice the best
choice.

- **1,000 entries is far too early for Cranelift.** A compiled bytecode saves 3.9 cycles in the median program, and
  25 µs is 100,000 cycles. Hot bodies break even at 29,000 to 56,000 entries (quartiles; median 39,000), against 350 to
  670 at 0.3 µs.
- **A fixed low threshold makes some programs slower than the interpreter,** `compiler` by 2.7 times in a run of 0.1 s.
  A threshold taken from the measured cost and the body's size does not.
- **With such a threshold the choice of code generator matters little here.** Cranelift is behind in runs under about
  half a second and ahead by about 5% in long ones.
- **A second thread removes most of what is left,** and lets the threshold be low again: 1,000 entries is then the
  better choice, no program loses, and Cranelift is ahead of templates from runs of 0.1 s. The compiling still costs
  memory and a core: 8 ms in the median program and 392 ms in `compiler`, in a run of 1 s.
- Without one, at break-even and 25 µs, a run of 1 s spends 7 ms compiling in the median program and 67 ms at most.
- **The design the PRD recommends,** with every result stored at once, by the same computation:

  | Assumed cost of compiled code | Compiled | 0.03 s | 0.1 s | 0.3 s | 1 s | 10 s |
  |---|---|---|---|---|---|---|
  | the model's, plus the stores | same thread, at break-even | 1.34 | 1.48 | 1.59 | 1.66 | 1.72 |
  | | same thread, at 6,000 entries for each bytecode of the body | 1.31 | 1.43 | 1.53 | 1.62 | 1.71 |
  | | second thread, at 1,000 entries | 1.61 | 1.68 | 1.71 | 1.73 | 1.73 |
  | the dearer costs of [`proposal-cautious.md`](design/proposal-cautious.md) | same thread, at break-even | 1.30 | 1.41 | 1.50 | 1.55 | 1.60 |
  | | same thread, at 6,000 entries for each bytecode of the body | 1.28 | 1.37 | 1.45 | 1.53 | 1.59 |
  | | second thread, at 1,000 entries | 1.52 | 1.58 | 1.60 | 1.61 | 1.61 |
  | twice the model's, stores included | same thread, at break-even or at 6,000 | 1.12 | 1.17 | 1.21 | 1.24 | 1.27 |

  Without the call kernels the first row reads 1.49 at 1 s, and 13 of the 28 programs gain less than 1.5 times. The rule
  of 6,000 entries is the one a compiler can apply, since it needs no knowledge of the future. Under it the 1 s column
  reads 1.62 and 1.53; without the call kernels 1.45 and 1.36; and 15 and 19 programs gain less than 1.5 times. Over
  today's VM that is 4.3 and 4.1 times, and 3.3 at twice the cost.
- **Faster runtime operations help the interpreter and the tier alike.** Runs of 1 s, 6,000 entries for each bytecode,
  [`plan.py`](probes/r7rs/plan.py) [I]. The second figure of a pair leaves out the five call kernels:

  | Time outside bytecode | The interpreter gains | The tier gains over it: model's costs | dearer calls | twice the model's |
  |---|---|---|---|---|
  | as today | – | 1.62 / 1.45 | 1.53 / 1.36 | 1.24 / 1.18 |
  | a quarter less | 1.12 | 1.70 / 1.53 | 1.59 / 1.42 | 1.26 / 1.20 |
  | half | 1.27 | 1.82 / 1.65 | 1.68 / 1.51 | 1.30 / 1.24 |

- **How dear may compiled code be?** The tier's gain falls to 1.5 times once every compiled bytecode costs 1.25 times
  the model's figure, or 1.4 times once a quarter of the time outside bytecode is gone.
- **Slower compiling matters less than dearer code.** At 50 µs a bytecode instead of 25 the tier loses 2–3% in runs of
  1 s and 4–5% in runs of 0.1 s.
- The computation spreads each body's entries evenly over the run. A program with phases gains less. It leaves out the
  cost of handing the code over and any slowing of the program by the other thread.

## 8. Side findings

- **`length` hashes every pair.** `Heap::list_len` and `is_list` detect cycles with a `HashSet` under Rust's default
  hash (`patina-core/src/heap/mod.rs`, about line 3518). `(length l)` costs 117 cycles an element, against 79 for a loop
  written in Scheme and run by the VM. Hashing takes at least 25% of `paraffins` and 17% of `destruc` [P]. Two functions
  in the same file, `spine` and `spine_is_circular`, find a cycle with a second pointer at half the speed and allocate
  nothing; `list_len` and `is_list` could do the same.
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

## Not measured

- Any code generated by Cranelift, its size, or its compile time.
- x86-64, and Linux.
- Compiled code's effect on programs that spend their time in allocation or primitives, beyond the prediction.
- The compact interpreter on whole programs. Section 3 covers two kernels.
