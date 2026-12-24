# Native code and JITs for Scheme: what was measured

Research record for the JIT design study, read on 2026-12-23. Tags: [S] read at the source, [R] reported by
a source I could not check, [I] my inference, [P] my count or arithmetic. A tag on a lead-in covers the list
under it. Codes such as (G3) point to "Sources".

**Versions read.** Guile 3.0.12 (2026-12-01), Chez Scheme 10.4.1 `7d82bd86` (2026-09-05), Racket `50f1f606`
(2026-08-29), Gambit 4.9.8 `ab6f255c` (2026-08-27), Larceny `fef550c7` (2017-09-08), Bigloo 4.7b
(2026-09-30), MIT Scheme master (2026-09-22), Pycket (2025-08-26), and the R7RS benchmark run of 2026-02-03
(B1).

**Left to the GC study** (`PRD/study/gc/`). Constant-time capture and stack caches: `research/chez.md` §12,
`research/ocaml-gambit.md` §3.5, `research/racket-larceny.md` §3.8. Rebinding in other Schemes:
`gaps/global-binding-cells.md` §2.

## Summary

- **Optimise the bytecode first.** With the JIT on throughout, Guile's optimiser makes code 3.7 times as
  fast (53 programs, 2020). The JIT makes code 2.8 times as fast (2026), but only 2.1 times as fast as the
  older VM, whose bytecode suited an interpreter better [P, from charts].
- **Of those passes, Patina's compiler has only inlined primitives.** Each `let` allocates a closure and
  calls it. In 74 classic programs that is 21% of call sites and half of closure creations, and the median
  run between two non-tail calls is 5 instructions [P].
- **Most callees are known without a profile.** 56% of those call sites name a top-level procedure that the
  program defines once, 21% are a `let`, and 12% call a local procedure through a cell [P].
- **The best-measured passes are static.** Assignment-free `letrec` gave 1.44 times (geomean), contification
  1.41 and inlining 1.24 (medians), known calls 15 to 50% [S, P]. Contification turns a procedure that
  always returns to one place into a block or a loop.
- **Removing type checks is worth about 10%,** even when more than half of them go [S]. Floats are the
  exception.
- **Returning by a plain jump works, at a price on `fib`.** Chez and Gambit's native back end do it; Guile
  gave it up in 2019. On x86-64, return prediction is worth about 2% over a benchmark set and 15 to 30% on
  `fib` [S], so K11 (fragments at most 8% slower than native call and return) could fire there on `fib`
  alone [I]. On an Apple M4 Pro a C model shows little loss, unless one procedure is called from many places
  in random order (L1).
- **A redefinable global can be called with no type check and no invalidation.** Chez keeps a code pointer
  beside the value [S].
- **Compiling single lambdas on demand failed in Racket.** It compiles whole units and interprets run-once
  code [S].
- **Tracing wins loops and loses branchy code.** On such code one Scheme tracer ran up to 4.5 times slower
  than the interpreter beneath it [S].
- **`call/cc` costs what the stack design costs.** `ctak` takes 0.9 s in Chez and 83 s in Guile [S], which
  copies the stack, as the plan does.

## 1. Guile 3: a template JIT over an ahead-of-time optimiser

**Design** [S] (G1).

- Each VM instruction becomes a fixed template, with the interpreter's own stack reads and writes. Registers
  hold only the thread and the stack pointer.
- A frame has three words of overhead: machine return address, virtual return address, link. The virtual one
  is always valid, so the interpreter and captured continuations need nothing else.
- Calls and returns are paired on this side stack (commit `7cbbc83d`, 2019-06-20). A call branches with link
  to an inline stub, which stores the hardware's return address in the frame and jumps to the callee. A
  return loads it back and executes `ret`, so the CPU predicts it. Before, both were jumps, and returns
  stalled the pipeline (G4).
- Only the interpreter enters native code, and it runs any callee that has none. An unknown callee costs a
  helper call.
- One counter per function never decays: 30 points a call, 2 a loop iteration, limit 1,000, so about 34
  calls or 500 iterations [P]. A hot loop compiles the whole function and enters at the loop's label. The
  limit fell from 50,000 in April 2019, when emission became cheap.
- Code goes to 256 KiB arenas, writable and executable (`MAP_JIT` on Apple), never freed.

**What the JIT gained.**

- R7RS benchmarks, October 2026, one run each, machine unnamed (G3): geomean 2.84 times as fast with the JIT
  as without [P]. Without it, Guile 3 is 1.34 times slower than 2.2.7, the last version before the JIT, most
  likely because its bytecode was split into smaller instructions [I]. So users gained 2.13 times [P].
  Compiling at the first call changed nothing. In the same run 3.0.0 (January 2020) scores 1.14 and the
  current branch 1.17, lower being better: six years without a gain [S].
- `fib(40)`, i7-7500U, June 2019 (G4): bytecode 7.81 s, first JIT 4.08 s, tuned 3.37 s, and 1.96 s with a
  lexically known callee (2.82 s before the tuning). Chez 9.5 took 0.93 and 0.79 s, LuaJIT 0.94 and 0.72 s,
  gcc 0.30 s [S]. The tuning was paired returns, no eager frame initialisation and, for known callees only,
  smaller frames, with no figure for each.
- Guix, a real application: 7% and 10% less elapsed time on two commands with much I/O [S] (G5).

**What the optimiser gained,** with the JIT on throughout, 53 programs, June 2020 [P, read from a chart]
(G6). Partial evaluation and inlined primitives gave 2.14 times (`-O1` over `-O0`). Contification, closure
optimisation, type inference, unboxing and CSE gave another 1.58 (`-O2`), and everything together 3.67
(`-O3`). For `-O2` over `-O0`: `tak` 8.9, `fib` 7.6, `nboyer` 5.2, `earley` 3.5, `deriv` 2.4, `fibfp` 1.4.
The optimiser is about 10 times slower than the non-optimising baseline compiler, which exists for that
reason [S].

**Later posts by Andy Wingo,** who wrote the JIT and the optimiser [S].

- Cross-module inlining (3.0.8, 2022) changed none of his usual benchmarks (G7).
- Splitting checked accesses slowed the interpreter from 97 to 115 ms on a loop over 40 MB of floats, in
  return for removable checks and a simpler JIT (2018, G8).
- He sees arithmetic as the only clear use of inline caches in Scheme (2018, G9).
- The manual names missing speculative inlining as the main weakness, and native code produced ahead of time
  as the probable next step (G2). I found no branch, release note or post up to December 2026 that does
  either.
- In April 2026 he ran a bytecode interpreter compiled to WebAssembly under Wasmtime, which uses Cranelift
  (x86-64, Threadripper PRO 5955WX). With tail-call dispatch it took 6.5 times as long as native assembler,
  with a switch 4.3 times. He points to the few register arguments of the tail-call ABI (G10).

## 2. Chez Scheme and Racket CS

**Calls** [S] (C1). Compiled code uses no machine call or return instruction. The continuation is a list of
heap segments. A call stores a return address in the frame and jumps; a return is an indirect jump. A
one-shot variant that lets a return re-join a split stack is worth 1.5 times on one continuation-mark
microbenchmark and 4 to 7% in five Racket applications (2020, laptop i7) (O4).

**Compiler** [S]. About 50 small passes (C7), led by `cp0` (inlining, folding) and `cptypes` (type
recovery). It built Racket's 1.2 million lines in under 20 minutes in January 2019; macro expansion took
about ten times as long as compilation (R2).

**What each part buys.**

- Known local calls (Chez 5, 1994): 15 to 50% on benchmarks whose globals were made local, and a compiler
  25% faster [S] (C2). They skip the procedure check, the load through the closure, the argument-count check
  and, without free variables, the closure.
- Inlining, the ancestor of `cp0` (1997, 150 MHz MIPS R4400, 15 programs, against whole-block compilation):
  median 1.24 and geomean 1.45 at the best setting, 1.09 and 1.35 at a small one [P] (C3). Code often
  shrinks.
- Closure optimisation (2012, 67 programs): 58% less closure allocation, no run time given [S] (C5).
- Type recovery (2011): 59% fewer checks executed, no run time given [S] (C6). The release notes warn that
  it may gain little, since the removed branches were predictable (C8).
- A new back end with graph colouring (2013, i7-3960X): code 15 to 27% faster for 1.6 to 1.75 times the
  compile time [S] (C7).
- House rule: an optimisation that does not speed up the compiler by more than it costs is dropped [S] (C2).

**Racket CS's JIT mode** [S].

- Compiling lambdas on demand cut the compile time of one expansion from 2,852 to 1,044 ms, since only a
  third of that code ran (January 2018, 2013 MacBook Pro, R1). But loading all of Racket took 1,600 ms
  against 1,200, and splitting units cost an indirection per nested call and a closure slot.
- Interpreting the run-once code instead was the main compile-time gain by 2020 (R4).
- Its README now says: "JIT mode does not perform well and probably should be discontinued." (R5)
- Units of up to 10,000 terms become machine code. Above that the outer layer is interpreted and inner
  lambdas are compiled. Compile-time code of the module being expanded is interpreted (R5).
- Against the older Racket, bytecode with a JIT (2019, i7-2600): 0.61 of the run time (1.16 with mutable
  pairs), but 462 against 269 ms to load and 56 against 32 s to compile from source (R3).

## 3. Gambit: versioning instead of profiling

- All back ends translate one register-machine code, the GVM: to C, to native code (x86, ARM, RISC-V), or to
  JavaScript and similar. The native ones use only jumps, for returns too. The x86-64 one beat C by 9 to 10%
  on `ack`, `fib` and `tak` (i7-7700K, 2018) [S] (A1).
- **Basic-block versioning** compiles one copy of a block per set of known types. Done lazily in a
  JavaScript JIT, it removed 71% of type tests, against 16% for a static analysis [R] (2015, through A4).
  Done statically (2024, i7-7700K, at most 2 versions), it removed 54% of checks in Gambit and 62% in
  Bigloo, for about 10% less time on 12 larger programs [S] (A3). The authors expect more where a type test
  needs a memory load.
- Defence data of October 2026 [S] (A4): with one version, which is plain forward type propagation, Gambit
  took 0.91 of the time and 0.80 of the compile time. With two it was 0.89 and 1.05, with twenty 0.94 and
  8.4. Most checks that remain are on values read from data structures.
- **Across procedures:** LC, a lazy JIT with no IR (2017, i7-4870HQ), passed types through calls and
  returns, and removed 46% more checks than versioning within procedures. `sum` ran up to 42% faster and
  `fibfp` 23%, mainly from untagged floats in registers. Large programs took 1.5 to 1.7 times as long to
  compile [S] (A5).
- Gambit's main branch has no versioning. Bigloo ships it, off by default [S].

## 4. Tracing and partial evaluation

- **Pycket** (2015, Xeon E5-2650, 50 programs) was 45% faster than the older Racket on average, and from 4
  times slower to 470 times faster by program [S] (T1). It lost on `peval`, `dynamic`, `scheme` and `matrix`,
  whose control flow depends on data. (The draft of May 2015 also lists `parsing`; the published paper does not.)
  It wins `ctak` (74 ms against Chez's 156 in 2020, O4) because its frames are
  heap objects, not because it traces.
- **Nash**, a tracer for Guile (2016, i5-3427U, 57 programs), was 2.4 times as fast as Guile's VM: 47 times
  on `sumfp`, but 1.9 and 4.5 times slower on `parsing` and `dynamic` [S] (T2).
- **Pycket hosting all of Racket** (dissertation, September 2025) expands macros about two orders of
  magnitude slower than Racket CS. The author blames branchy, data-dependent code and GC pressure. His
  remedies did not close the gap [S] (T3).
- **Compilers derived from the interpreter.** weval specialises an interpreter ahead of time: 2.17 times for
  SpiderMonkey's and 1.84 for Lua's [S, abstract] (T4). Deegen generates a Lua interpreter and a baseline
  JIT from one description. The JIT is about 1.65 times as fast as that interpreter (44 programs, i7-12700H,
  GC off) [P] (T5). Each yields a first tier, without inlining across calls [I].

## 5. The 2026 field, and single lessons

Geomean of run time relative to Chez 10.3, computed from B1's raw data: Intel i3-N305, safe mode, 2026-02-03
[P]. Calls: `fib tak takl ack ntakl`. Floats: `fibfp sumfp mbrot mbrotZ nucleic pnpoly ray simplex fft`.
Closures: `cpstak lattice mazefun conform peval graphs`. Symbolic:
`nboyer sboyer deriv destruc browse paraffins earley matrix dynamic compiler`.

| System (programs finished) | All | Calls | Floats | Closures | Symbolic |
|---|---|---|---|---|---|
| Gambit 4.9.7 (56) | 1.23 | 0.89 | 0.73 | 1.95 | 1.39 |
| Loko 0.12.1 (53) | 1.54 | 0.98 | 1.11 | 1.15 | 0.97 |
| Bigloo 4.6a (50) | 1.59 | 0.94 | 2.05 | 2.18 | 1.85 |
| Racket CS 9.0 (56) | 1.72 | 1.04 | 1.17 | 1.38 | 2.07 |
| Larceny 1.3 (57) | 2.49 | 1.34 | 2.38 | 1.82 | 1.84 |
| Guile 3.0.11 (56) | 2.55 | 1.96 | 3.26 | 2.90 | 1.98 |
| CHICKEN 5.4 (56) | 3.36 | 5.34 | 2.42 | 4.17 | 3.65 |
| Cyclone 0.36 (56) | 3.41 | 4.75 | 2.47 | 5.80 | 4.18 |
| MIT 12.1 (55) | 5.25 | 2.03 | 2.79 | 5.10 | 2.46 |
| Gauche 0.9.15 (55) | 7.87 | 14.1 | 4.61 | 18.6 | 7.70 |

- **Guile brackets the prize.** An optimiser and a template JIT are 3.1 times as fast as Gauche, a tuned
  bytecode VM in C, and 2.5 times slower than Chez. On `nboyer` Guile is within 12% of Chez.
- **Twobit** (1994, about 5,000 lines) turns known local procedures into labels by lambda lifting. It
  matched Chez 4.1 on `fib` (6.9 against 7.0 s on a SPARCstation) [S] (O5). A small optimiser is enough [I].
- **CHICKEN and Cyclone** compile to C functions that never return [S] (O8, O10). Calls cost about 5 times
  Chez's, and continuations little (section 8).
- **Hopc** (2021, Xeon E5-1650) compiles JavaScript with guards and no profile. It was comparable with V8
  and two other JITs on 16 of 18 new programs, and 3 times slower on a float program, because it boxes
  doubles [S] (O9).

## 6. Which optimisations matter, and where they belong

**What Patina does today** [P]. I disassembled the 74 programs of Larceny's R7RS benchmark directory with
`--dump`, which runs nothing, and left out each program's `main` harness. The counts are static.

- `let` expands to an applied `lambda` (`lib/scheme/base/binding.scm`), which pass 5 compiles as
  `MakeClosure` and a call of a separate code object. Even Guile's unoptimised compiler keeps `let` in the
  frame (G12). A named `let` costs two closures, a cell and two calls to enter.
- Of 17,018 call sites, 9,527 (56%) name a top-level procedure that the program defines once and never
  assigns, 3,601 (21%) apply a `lambda` in place, 2,002 (12%) go through a `letrec` or internal-define cell,
  and 1,164 (7%) name an imported procedure. Without `compiler`, which has over half of the sites, the
  shares are 41, 25, 17 and 10%. Of 7,307 closure creations, 49% are for an applied `lambda`.
- Split at non-tail calls, the procedure bodies give 17,174 fragments: median 5 instructions, mean 6.6, and
  nine in ten have at most 12.
- Primitives are inlined behind a redefinition bit, and tests fuse with branches. I found no inlining of
  user procedures, known calls, contification or `letrec` treatment (`docs/VM_COMPILER.md` §12).

**The best number I found for each,** and its place.

- **Known calls.** 15 to 50% in Chez (C2). On `fib`, a lexical callee instead of a top-level one gave 1.17
  times in Chez, 1.31 in LuaJIT and 1.71 in Guile [P] (G4). *Bytecode compiler;* for globals, the JIT with a
  cached code pointer or a watched cell.
- **`letrec` without assignment.** 1.44 times, geomean of 18 programs in Chez, from 1.04 to 2.9 [P, read
  from a chart] (C4). The baseline, a `let` with `set!`, is what Patina does. A later algorithm leaves 0.1%
  of the bindings in Chez's own sources in need of a box, against 7.2% [S] (C9). *Bytecode compiler.*
- **Contification and loops.** Median 1.41, geomean 1.68 over 11 ML programs (MLton, 2001, 800 MHz Pentium
  III), for 1 to 3% of compile time [P] (O1). *Bytecode compiler.*
- **Inlining small procedures.** Median 1.24, geomean 1.45 (C3). *Bytecode compiler,* with a size limit.
  Only an unknown callee needs feedback.
- **Closure elimination.** 58% of closure allocation (C5). Lambda lifting alone gave GHC 0.7% (2019,
  i7-6700) [S] (O2). *Bytecode compiler,* lifting last.
- **Primitives inlined despite possible redefinition.** 6.1 times over calling them (geomean, 41 programs,
  Gambit 4.2.3, 2 GHz Opteron, 2007), with 79% more code. The guard costs about 13%. Inlining both the
  fixnum and the flonum case of arithmetic ran 1.34 times as fast as the fixnum case alone [S] (A2). *Both.*
- **Fixnum and pair checks.** About 10% (A3). Soft typing (1997) removed 90% of checks for 10 to 15% [R]
  (through A4). *JIT,* as a forward pass without feedback.
- **Flonum unboxing.** 580 to 99 ms on a loop summing 10 million doubles in Guile's bytecode VM (2016) [S]
  (G11); 23% on `fibfp` from typed returns (A5). Guile unboxes only within a procedure, and is still 5.3 and
  5.5 times slower than Chez on `fibfp` and `sumfp` [P] (B1). *JIT,* and the one case where run-time types
  clearly help.
- **Register allocation.** 15 to 27%, with the rest of a new back end (C7). *JIT;* Cranelift supplies it.

## 7. Redefinition with fast calls

- **Promise that it will not happen** [S]. Larceny assumes by default that standard procedures keep their
  meaning (O7). CHICKEN has a `block` declaration (O8), MIT Scheme `usual-integrations`. Guile resolves a
  primitive at compile time unless the file defines that name. In a declarative module, the default, a
  definition its file never assigns is treated as lexical (G12).
- **Check every time.** Gambit's default compares the global with the original procedure before the inlined
  code: 13% (A2).
- **Cache a code pointer beside the value.** Chez has done so since version 1 [S] (C1, C2). A symbol has a
  value slot and a code slot. A global call loads the closure and jumps through the code slot, with no
  procedure check. An assignment points the code slot at a stub. The next call runs the stub, which checks
  the value, repairs the slot and goes on.
- **Relink the callers.** In MIT Scheme each compiled block has a jump slot per name and argument count. The
  linker checks the count once and records the slot. An assignment rewrites every recorded slot [S] (O6).
  Calls pay nothing.
- **Make it an error.** In a Racket module, a variable that the module never assigns is constant, and
  redefining it raises an exception [S] (R5).

## 8. `call/cc` when code is compiled

Seconds, from B1 (`ctak 32 16 8`, `fibc 30 10`) [S]:

| | Chez | Cyclone | Racket | CHICKEN | Gambit | Larceny | Loko | Gauche | Guile | MIT |
|---|---|---|---|---|---|---|---|---|---|---|
| `ctak` | 0.90 | 1.45 | 2.25 | 2.60 | 3.57 | 7.38 | 20.0 | 26.8 | 83.0 | 300 |
| `fibc` | 0.59 | 1.98 | 1.44 | 2.33 | 2.24 | 4.54 | 9.53 | 18.9 | 37.9 | 183 |

- Guile copies its whole VM stack, and its C stack too, at each capture, and copies both back at each
  re-entry [S] (G13). The first copy is the plan's design A. Compiling the code does not make it cheaper.
- Frames on a stack are worth having. In one compiler with six strategies (2020, Xeon Gold 6142), contiguous
  and segmented stacks ran recursive programs 1.38 to 1.46 times as fast as heap closures. Heap closures won
  the continuation-heavy programs [S] (O3).
- **The price of unpaired returns,** from the same paper: `ret` beat pop-and-jump by 1.02 times overall,
  1.02 to 1.07 on recursive programs, and 1.15 to 1.3 on `fib` and `motzkin` [S] (O3). It is the only
  isolated measurement I found, and x86-64 only.

## What this means for the design

All of this is inference [I] from the evidence above.

1. **Make the front-end optimiser its own stage, before the JIT.** In order: keep `let` in the caller's
   frame; box only the `letrec` and internal defines that need it; known calls; contification; inlining of
   small procedures; removal of unused closures. It needs nothing from the collector and speeds up the
   interpreter at once. Take Chez's rule as its gate: each pass repays its own time when the libraries load.
   A prototype of the first step alone ran 1.17 times as fast over 41 programs (L1).
   (`PRD/VM_OPTIMIZATION_ROADMAP.md` §4 omits `let`, `letrec` and known calls.)
2. **Run the ABI spike on optimised bytecode.** Tier 1 keeps values in registers only between suspension
   points, and today's fragments are short, so calls and frame set-up would dominate the result. In the C
   model that caching saved 4 of 17 cycles a call on `fib`, but 5 of 8 an iteration in a loop (L1). On
   x86-64 each one also pays four frame instructions (`cranelift-abi.md`).
3. **Judge the JIT against the optimised interpreter.** Patina's bytecode is compound, like Guile 2.2's, so
   plan for about 2 times, not 2.8. I would stop below 1.5 (geomean, cycles). The gate must name its
   baseline: L1 predicts 4.4 to 4.9 times over today's VM, but only 1.4 to 1.8 over a compact interpreter.
   Programs that live in the runtime may gain only 10%.
4. **Use the bytecode as tier 1's source, as Guile does,** but keep it compound and split checks only inside
   the JIT. Let it carry what the optimiser knows: known callees, loops, proven checks.
5. **Decide how loops look before freezing the ABI.** A contified loop is a backward jump. The plan assumes
   forward jumps only, and entry at pc 0. Contification adds a poll on a jump, a fixpoint for liveness, and
   entry at a loop header. Keeping each loop as its own code object with a known self tail call preserves
   the plan's rule, but pays a call to enter and hides the caller's registers.
6. **Restate K11.** Judge it on a mixed set and report `fib` separately. Compare jumps, Guile's pairing and
   native frames on both instruction sets, with one program that calls a procedure from many sites. CLIF
   cannot express the pairing, but a small stub per call site might (untested): it branches with link to
   code that stores the return address in the frame and jumps to the callee, and the instruction after the
   branch jumps to the resume fragment. A return goes through a shared stub that loads the address back and
   executes `ret`.
7. **Try a code pointer in the global's cell, beside K7** (the cost of the two-load call). One load from the
   cell replaces the procedure test and both dependent loads, and nothing needs invalidation. Expect little
   on a wide core: in the C model a known callee saved 0.9 cycles a call on `fib` and 0.2 on `tak` (L1). A
   freed body must not stay cached: point at a stub of the descriptor, or clear the slot when the body is
   freed.
8. **Start with guards on primitives; let watched cells remove them later.** At most about 13% is at stake.
9. **Leave type feedback and tracing out of tier 1.** Remember what has been tested along each path, without
   duplicating code, and inline both the fixnum and the flonum case. No arithmetic site in the project's
   runs mixed the two (L1), so the second case costs code size, not time. Spend the effort on floats in
   arguments and results.
10. **Run K6 (self-tagged flonums) with live data.** On a nearly empty heap, Gambit's self-tagged floats
    were slightly slower than bump-allocated ones on many float programs; with live data they won [S] (A6).
11. **Compile a hot procedure with the local procedures it calls, not each lambda alone.** Never compile
    run-once top-level code, cap the size, and set the threshold from measured compile time. Guile's 34
    calls suit an emitter, not Cranelift.
12. **Put `ctak` and `fibc` among the post-JIT capture benchmarks** (decision 18). As other code gets
    faster, a copying capture takes a larger share.

## Not found or not verified

- No separate figure for paired returns in Guile, and no published one for jump-only returns on Apple or
  Neoverse cores. L1 has a C model's figures for an M4 Pro.
- No published run time for closure optimisation or type recovery in Chez, or for contification or lambda
  lifting in any Scheme. Those figures come from ML and Haskell.
- Values read from charts are good to about 0.02. Ratios from 1994 to 2007 come from old processors; C4
  names none in the text I read. G3 and B1 are single runs.
- My counts are of call sites. L1 §5 has the executed counterpart, measured the same day: 93% of closure calls go to a
  `let`, a cell or a global, and the fragments of the bodies that run hot have 7.5 bytecodes. The scripts are in
  [`../probes/callsites/`](../probes/callsites/). The binary came from `040e1fdc`, whose bytecode compiler and base
  library are those of `a8469135`.
- I read only the abstract of T4, and the defence data and notes behind A4, not the thesis.

## Sources

Guile, version 3.0.12 (2026-12-01), under https://codeberg.org/guile/guile/raw/tag/v3.0.12/

- G1: `libguile/jit.c` and its commit history.
- G2: `doc/ref/vm.texi`, the manual's "Just-In-Time Native Code".
- G12: `doc/ref/api-modules.texi`; `primitives.scm` and `compile-bytecode.scm` in
  `module/language/tree-il/`.
- G13: `libguile/vm.c`, `libguile/continuations.c`.

Guile, measurements by A. Babenhauserheide

- G3: Guile releases compared, and the JIT forced, normal and off. Page 2026-11-02, plot 2026-10-15.
  https://www.draketo.de/software/guile-fast

Guile, posts by Andy Wingo, dated in their addresses

- G4: https://wingolog.org/archives/2019/06/26/fibs-lies-and-benchmarks
- G5: https://wingolog.org/archives/2020/02/07/lessons-learned-from-guile-the-ancient-spry
- G6: https://wingolog.org/archives/2020/06/03/a-baseline-compiler-for-guile
- G7: https://wingolog.org/archives/2021/05/13/cross-module-inlining-in-guile
- G8: https://wingolog.org/archives/2018/01/17/instruction-explosion-in-guile
- G9: https://wingolog.org/archives/2018/02/07/design-notes-on-inline-caches-in-guile
- G10: https://wingolog.org/archives/2026/04/07/the-value-of-a-performance-oracle
- G11: https://wingolog.org/archives/2016/01/19/unboxing-in-guile

Chez and Racket

- C1: Chez checkout (2026-09-05): `IMPLEMENTATION.md`, `s/cpnanopass.ss`, `s/cpprim.ss`.
- C2: Dybvig, "The Development of Chez Scheme", 2006.
  https://web.archive.org/web/2020id_/http://www.cs.indiana.edu/~dyb/pubs/hocs.pdf
- C3: Waddell and Dybvig, on inlining, 1997.
  https://web.archive.org/web/2024/http://www.cs.indiana.edu/~dyb/pubs/inlining.pdf
- C4: Waddell, Sarkar and Dybvig, "Fixing Letrec", 2004.
  https://web.archive.org/web/2020id_/http://www.cs.indiana.edu/~dyb/pubs/fixing-letrec.pdf
- C5: Keep, Hearn and Dybvig, on closure optimisation, 2012. https://andykeep.com/pubs/scheme-12a.pdf
- C6: Adams et al., on type recovery, 2011.
  https://michaeldadams.org/papers/fast_flow_sensitive_cfa/paper-2011-oopsla.pdf
- C7: Keep and Dybvig, on the nanopass back end, 2013. https://andykeep.com/pubs/np-preprint.pdf
- C8: `release_notes/release_notes.stex` in the Chez checkout (2026-09-05).
- C9: A copy of Ghuloum and Dybvig, "Fixing Letrec (reloaded)", 2009.
  https://github.com/guenchi/Scheme/tree/master/doc
- R1: Flatt, extended status report, January 2018. https://users.cs.utah.edu/~mflatt/racket-on-chez-jan-2018
- R2: Flatt, status post, January 2019. https://blog.racket-lang.org/2019/01/racket-on-chez-status.html
- R3: Flatt et al., on rebuilding Racket on Chez, 2019.
  https://www-old.cs.utah.edu/plt/publications/icfp19-fddkmstz.pdf
- R4: Flatt, status post, February 2020. https://blog.racket-lang.org/2020/02/racket-on-chez-status.html
- R5: Racket checkout (2026-08-29): `racket/src/cs/README.txt`, `linklet.sls`.

Gambit and versioning

- A1: Huberdeau and Feeley, 2018, and `gsc/_t-cpu-*.scm` in the checkout (2026-08-27).
  https://web.archive.org/web/2022id_/http://www.iro.umontreal.ca/~feeley/papers/HuberdeauFeeleySFPW18.pdf
- A2: Feeley, on speculative inlining, 2007.
  https://web.archive.org/web/2015id_/http://www.iro.umontreal.ca/~feeley/papers/FeeleyIFL07.pdf
- A3: Melançon, Feeley and Serrano, on static block versioning, 2024.
  https://drops.dagstuhl.de/storage/00lipics/lipics-vol313-ecoop2024/LIPIcs.ECOOP.2024.28/LIPIcs.ECOOP.2024.28.pdf
- A4: Melançon, defence data and notes, October 2026. https://github.com/omelancon/phd-defense
- A5: Saleil and Feeley, on versioning across procedures (LC), 2017.
  https://drops.dagstuhl.de/storage/00lipics/lipics-vol074-ecoop2017/LIPIcs.ECOOP.2017.23/LIPIcs.ECOOP.2017.23.pdf
- A6: On float self-tagging, v3, 2025-08-01. https://arxiv.org/pdf/2411.16544

Tracing and generated compilers

- T1: Bauman et al., on Pycket, draft of 2015. https://khoury.northeastern.edu/~samth/pycket-draft.pdf
- T2: Hoshino, "Nash", 2016. https://www.schemeworkshop.org/2016/scheme16-paper3.pdf
- T3: Derici, dissertation, Indiana University, September 2025.
  https://github.com/cderici/dissertation/releases/download/latest-pdf/thesis.pdf
- T4: Fallin and Bernstein, weval, 2024-11-15. https://arxiv.org/abs/2411.10559
- T5: Xu and Kjolstad, Deegen, 2024-11-24. https://arxiv.org/pdf/2411.11469

Others

- O1: Fluet and Weeks, on contification, 2001.
  https://www.cs.cornell.edu/people/fluet/research/contification/ICFP01/icfp01.pdf
- O2: Graf and Peyton Jones, on lambda lifting, 2019. https://arxiv.org/pdf/1910.11717
- O3: Farvardin and Reppy, on stack strategies, 2020.
  https://wg28.mpi-sws.org/technical-presentations/files/cfdb7_uploads/1586292551-paper.pdf
- O4: Flatt and Dybvig, on continuation marks, 2020. https://www.cs.utah.edu/plt/publications/pldi20-fd.pdf
- O5: Clinger and Hansen, on Twobit, 1994.
  https://3e8.org/pub/scheme/doc/lisp-pointers/v7i3/p128-clinger.pdf
- O6: MIT Scheme, interface notes of the compiler (1991 to 1992),
  https://groups.csail.mit.edu/mac/projects/info/schemedocs/compiler-8.0/cmpint.txt and
  `src/microcode/lookup.c` (2026-09-22) at https://cgit.git.savannah.gnu.org/cgit/mit-scheme.git
- O7: Larceny checkout (2017-09-08): `doc/UserManual/running.txt`, `compiler.txt`.
- O8: CHICKEN 5, undated: https://wiki.call-cc.org/man/5/Declarations and
  https://wiki.call-cc.org/chicken-compilation-process
- O9: Serrano, on compiling JavaScript ahead of time, 2021.
  https://www.cs.tufts.edu/~nr/cs257/archive/manuel-serrano/aot-js.pdf
- O10: Cyclone, collector notes, undated. https://justinethier.github.io/cyclone/docs/Garbage-Collector
- L1: The project's own measurements and C model, Apple M4 Pro, 2026-12-23. `PRD/study/jit/measurements.md`
  at `9aa2f6f5`. The model is clang's output, not Cranelift's.
- B1: `all.csv`, and flags from the `bench` script, 2026-02-03. https://ecraven.github.io/r7rs-benchmarks/
