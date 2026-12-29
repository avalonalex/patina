# A faster interpreter, then a Cranelift JIT: design and plan

| | |
|---|---|
| Date | 2026-12-23, repository `main` at `a8469135`. Line numbers quoted from other files are that revision's |
| Status | **[V1](#v1), the interpreter's quick wins, is done: 1.39 times as fast (2026-12-26, [#1403]). The probe [J1](#j1) passed on the same day ([#1397]). [V2](#v2), the bytecode compiler, is done: 1.24 times as fast again (2026-12-27, [#1410]). [V3](#v3), the dispatch loop, is done: 1.53 times as fast again (2026-12-27, [#1422]). [V4](#v4), the runtime operations, is done, and with it the interpreter: 1.12 times as fast again, about 3 times in all (2026-12-27, [#1425]). The trial, [J2](#j2), passed (2026-12-27, [#1432]). [J3](#j3), the tier itself, is in the VM, 3.1 times as fast as the interpreter (2026-12-28, [#1441]), and on by default in the `patina` command since that day ([D8](#d8)).** Floats stay in the value word (the owner's ruling of that day on [K6](#74-what-gc-stage-6-was-to-do)). Of [J4](#j4), the compile thread and the tuning on x86-64 are not started. All decisions in [§2](#2-owner-decisions) are taken. The study's prototypes, the probe and the trial's branch are throwaway |
| When | After stage 5 of the garbage-collector redesign ([#647]), which closed on 2026-12-26. Each stage starts on the owner's word. [V1](#v1)'s two bug fixes went ahead of that ([#1215]) |
| Takes over from | [`VM_OPTIMIZATION_ROADMAP.md`](VM_OPTIMIZATION_ROADMAP.md): its §10 (JIT) and §2 (flat encoding), and the parts of §4 and §5 that [V2](#v2) names |
| Builds on | [`GC_PRD.md`](GC_PRD.md) §11.2, §13, §14 and stage 6, the collector's contract with compiled code. [§7](#7-fit-with-the-gc-plan) says what this plan uses, what it leaves out and what it asks to change |
| Research record | [`PRD/study/jit/`](study/jit/README.md): measurements, prototypes, nine records on prior art and on Patina, four checks of their claims, and three competing designs with two reviews |
| Work items | GitHub issues: the tracking issue [#1207], and one issue for each stage when it starts |

**Contents.** [1. Summary](#1-summary) · [2. Owner decisions](#2-owner-decisions) · [3. What there is to
win](#3-what-there-is-to-win) · [4. Prior art and the choice of Cranelift](#4-prior-art-and-the-choice-of-cranelift) ·
[5. Design of the compiled tier](#5-design-of-the-compiled-tier) · [6. Using Cranelift](#6-using-cranelift) · [7. Fit
with the GC plan](#7-fit-with-the-gc-plan) · [8. Testing](#8-testing) · [9. Stages](#9-stages) · [10. Kill criteria and
risks](#10-kill-criteria-and-risks) · [11. Not verified](#11-not-verified) · [12. Documents and
references](#12-documents-and-references)

**Reading paths.** *Owner:* [§1](#1-summary), [§2](#2-owner-decisions), [§5.1](#51-overview) for the picture,
[§9](#9-stages), [§10](#10-kill-criteria-and-risks). *Implementer:* [§3](#3-what-there-is-to-win) to
[§10](#10-kill-criteria-and-risks). *GC stage author:* [§7](#7-fit-with-the-gc-plan).

**Conventions.** **[P]** marks a measurement of ours on one machine (Apple M4 Pro, macOS 27.2, 2026-12-23), **[S]** a
fact read in source, **[R]** a figure somebody else reported, and **[I]** a prediction or a judgement. "Times as fast"
is the geometric mean over the R7RS benchmark programs, in processor cycles; comparisons with Chez, Gauche and Chibi are
in elapsed time. Effort is in engineer-weeks [I]. It gives sizes and order, not dates: GC stages 5a–5c were estimated at
35–56 weeks and landed in 17 days.

**Terms.**

| Term | Meaning |
|---|---|
| Body | The code of one procedure. It is the unit that gets compiled |
| Frame; window | A procedure's record on the VM's register stack: five header words, then its registers, which are its window |
| Fragment | A stretch of a body from one entry to the next call. It becomes one Cranelift function, which ends in a jump |
| Exit | Compiled code hands control back to the interpreter and names the bytecode to go on with |
| Helper | A Rust function that compiled code calls. In this plan every helper is of the GC plan's class `Leaf`: it never collects, runs Scheme or blocks |
| Tier | One of the two ways to run a body, interpreted or compiled. "The tier" alone means the compiled one |
| Write-through | Every bytecode's result goes to its frame slot at once, even if a register also keeps it |
| Poll | The test for a pending collection or interrupt. It shares one compare with the check for room on the stack |
| Root map | For one point in a body, the registers whose values are still needed. The collector reads it |
| Template | Machine code prepared in advance, then copied and filled in at run time. The main alternative to Cranelift |
| C model | A small C program, written by hand and compiled by clang, that stands for compiled code. It gives the last three columns of [§3](#3-what-there-is-to-win)'s first table. The predictions use assumed costs for each bytecode instead. Neither is Cranelift's output |
| Call kernels | Small programs that do little but call: `fib`, `tak`, `takl`, `ntakl` and `sum` |

## 1. Summary

| Question | Answer | Where |
|---|---|---|
| Does a Cranelift JIT make sense for Patina? | Yes: the trial passed on 2026-12-27. It makes the benchmark suite 3.4 times as fast as the improved interpreter on arm64, and 3.0–3.25 times on x86-64 | [§3](#3-what-there-is-to-win) |
| What comes first? | The interpreter. One added attribute makes today's VM 1.35 times as fast, compiling `let` in place brings that to 1.58, and a new dispatch loop to 2.2–2.4. All three are measured on prototypes | [§3](#3-what-there-is-to-win), [V1](#v1)–[V4](#v4) |
| How would the JIT work? | The interpreter counts how often each procedure is entered. A hot one is cut into pieces that end at calls, and Cranelift turns each piece, bytecode by bytecode, into machine code. That code works on the VM's own frames and jumps from procedure to procedure, so the native stack does not grow. It tests everything it relies on; when a test fails, it hands over to the interpreter at that bytecode | [§5](#5-design-of-the-compiled-tier) |
| Why Cranelift, and what speaks against it? | It is written in Rust and has guaranteed tail calls on both processors. But it compiles slowly: 25–50 µs a bytecode in the project nearest to ours, though only 6–12 in our probe. That project and another Scheme in Rust both left it for templates, in October and December 2026 | [§4](#4-prior-art-and-the-choice-of-cranelift), [§6](#6-using-cranelift) |
| What does the GC work have to change? | Little. The plan's frames suit compiled code, and this plan needs less than the contract offers. It asks for nine changes, and gives the rest of stage 6 new owners | [§7](#7-fit-with-the-gc-plan) |
| When can it start? | It has: the interpreter's four stages, [V1](#v1) to [V4](#v4), and the trial, [J2](#j2), are done, and so is [J3](#j3), the tier (2026-12-28, [#1441]). It is on by default in the `patina` command ([D8](#d8)). The rest of [J4](#j4), a compile thread and tuning on x86-64, is not started | [§9](#9-stages) |
| What does it cost? | 11–18 weeks for the interpreter, which stand on their own, then 15–23 for the JIT and about 2–3 a year to keep it [I] | [§9](#9-stages) |
| What must the owner decide, and when? | Nothing now. [D8](#d8), the last, was taken on 2026-12-28, as were GC decisions 20 and 25, which [J3](#j3) needed. The rest of [J4](#j4) starts on the owner's word | [§2](#2-owner-decisions) |

**What each step buys.** Speed relative to today's VM:

| After | Speed | Basis |
|---|---|---|
| [V1](#v1): the dispatch function inlined | 1.35 | measured, 36 programs; 1.35 again as merged, and 1.39 with the rest of V1 |
| [V2](#v2): `let` compiled in place | 1.58 | measured, the same programs; about 1.7 as merged, with the rest of V1 and V2: 1.39 times 1.24 |
| [V3](#v3): a loop that keeps its state in local variables | 2.2–2.4 | measured on a prototype, the same programs; about 2.6 as merged: 1.39 times 1.24 times 1.53 |
| [V4](#v4): a quarter less time outside the bytecode | about 2.5 | predicted; about 3 as merged: 1.39 times 1.24 times 1.53 times 1.12 |
| [J3](#j3): the compiled tier | 5.2–5.7, or 4.0 if its code is twice as dear as we assume | predicted before the probe, 28 of the programs, runs of 1 s with compile time. The trial measured 3.44 times the finished interpreter over all 36, which makes about 10 |
| *For scale: Chibi, Gauche, Chez* | *0.6, 2.1, 30* | *measured on 33 to 36 of the same programs, in elapsed time* |

1. **The interpreter is where the time is, and much of it is avoidable.** The median program spends 88% of its time
   there [P]. The dispatch loop calls a function for each bytecode and keeps its program counter in memory, and every
   `let` makes a closure and calls it.
2. **Interpreter work reaches more than a JIT does.** It also speeds up cold code, short runs, x86-64 macOS and hosts
   that forbid executable memory. Neither shortens start-up, because that is loading libraries, not running bytecode
   [P]. Compiled code gains from [V2](#v2) and [V4](#v4) too, but hardly from [V3](#v3): a faster loop and compiled code
   save the same time, so whichever comes second looks smaller.
3. **After [V3](#v3), 29% of an average program's time is outside the bytecode,** in primitives and allocation [P].
   Compiled code cannot make that faster, so it limits what the JIT gains. [V4](#v4) and the GC plan work on it. In
   samples of the 36 programs it was 21% on average before V4 and 14% after.
4. **The JIT must earn its place.** The probe has shown what code Cranelift makes for us and what compiling costs: the
   code costs 0.82–0.95 times what we assumed, on arm64 and on three x86-64 machines, and compiling 6–12 µs a bytecode
   instead of 25 [P]. The trial then ran the whole suite. The JIT was to go on only if it was at least 1.5 times as fast
   as the interpreter of the day ([D2](#d2)), on x86-64 too ([D7](#d7)). It was 3.44 times as fast on arm64 and 3.01 and
   3.25 times in two hosted x86-64 jobs, where we had predicted about 2.5 [P]. That is more than most others got: of
   eleven systems on record, seven reached 1.5 and three reached 2, two of them Schemes. Entering a compiled body and
   leaving it at once costs about 2.1 ns more than interpreting it.
5. **The design trades a few percent of speed for having little that can go wrong.** Frames are always as the
   interpreter would leave them, compiled code never raises, collects or captures, and nothing it assumes can turn false
   while it runs. So there is no deoptimization, no invalidation, no stack map and no unwinding
   ([§5](#5-design-of-the-compiled-tier)).
6. **It must be easy to remove.** The tier is one module of `patina-vm` behind a Cargo feature, with a few changes
   outside it ([§5.12](#512-module-switches-and-tools)), and one pull request can take it out again.
7. **No program is known to be too slow today.** The case for a JIT rests on benchmarks and on what the project learns
   from building one. [D2](#d2) asks which of the two counts.

## 2. Owner decisions

**How to decide.** Write "Decided YYYY-MM-DD" and the option chosen in place of the recommendation. A decision still
proposed when the stage that needs it starts blocks that stage's issue. All ten are
decided.

| # | Question | Recommended | Needed by |
|---|---|---|---|
| [D1](#d1) | What comes first, the interpreter or the JIT? | **Decided 2026-12-27:** the interpreter, all four stages, then the JIT if its trial passes | [V2](#v2) |
| [D2](#d2) | What is the JIT for, and what must the trial show? | **Decided 2026-12-26:** speed, 1.5 times over the interpreter of that day, and 1.35 without the call kernels | [J1](#j1) |
| [D3](#d3) | May the loop use threaded dispatch? | **Decided 2026-12-27:** no, one readable `match` | [V3](#v3) |
| [D4](#d4) | May Cranelift be fetched, and may it become a dependency? | **Decided 2026-12-26 and 2026-12-27:** yes to both. `patina-vm` depends on 0.135, its long-support line, behind a feature that the `patina` command turns on | [J1](#j1), [J3](#j3) |
| [D5](#d5) | May release builds stop filling new windows? | **Decided 2026-12-27:** yes, and each collection clears the unused part of the stack | [J2](#j2) |
| [D6](#d6) | What becomes of GC stage 6? | **Decided 2026-12-26:** the probe and the trial replace it, and freeze nothing | GC 5f's closing |
| [D7](#d7) | May the tier ship for arm64 alone? | **Decided 2026-12-27:** no, the trial must pass on x86-64 Linux too. A miss there alone comes back to the owner | [J2](#j2) |
| [D8](#d8) | Is the JIT on by default? | **Decided 2026-12-28:** yes, in the `patina` command; a host asks for it. Earlier that day it was no | [J4](#j4) |
| [D9](#d9) | Does the GC plan wait for [V2](#v2)? | **Decided 2026-12-24:** no, [V2](#v2) follows GC stage 5 | GC 5e.4 |
| [D10](#d10) | When may [V1](#v1)'s speed-ups merge? | **Decided 2026-12-24:** after GC stage 5's exit | GC 5e.4 |

<a id="d1"></a>**D1. What comes first?**

- **(a) The interpreter ([V1](#v1)–[V4](#v4)), then the JIT if a trial passes.** *For:* the gain reaches every program
  and every platform; 2.2 times of it is measured on prototypes; each stage stands alone. *Against:* the JIT comes last,
  and looks smaller when it does: about 2.1 times instead of 2.8. If it is kept, [V3](#v3)'s 3–5 weeks will have added
  only about 7% to the final speed [I].
- **(b) [V1](#v1) and [V2](#v2), then the JIT.** *For:* 6–10 weeks less before the trial, and nearly the same end if the
  JIT is kept: 4.4–4.7 times today's speed instead of 4.7–5.1, both before [V4](#v4) [I]. *Against:* until [V3](#v3) is
  built, cold code, short runs and machines without a JIT stay at about 1.6 times today's speed. If the JIT is kept that
  may be for good, because [V3](#v3) then adds little. And a bar of 1.5 proves little over a loop that slow.
- **(c) The JIT on today's VM.** *For:* it starts soonest. *Against:* it would compile a closure call for every `let`,
  and its trial would take the credit for what [V1](#v1) and [V2](#v2) give without it.

**Decided 2026-12-27: (a),** as recommended. That takes liveness-based register
allocation off the non-goals of `TRACK_P_PERFORMANCE_PRD.md` §3, because [V2](#v2)'s root maps need it. The JIT left
that list when the trial passed.

<a id="d2"></a>**D2. What is the JIT for, and what must the trial show?** Speed here is over the interpreter of that
day: the mean of the suite, in runs of 1 s, compile time included.

- **(a) Speed, with a low bar: 1.3 times.** *For:* it likely passes. *Against:* the project takes on a code generator
  and executable memory for a gain few users would notice.
- **(b) Speed, with a real bar: 1.5 times, and 1.35 without the call kernels.** *For:* a real test. With [V4](#v4) done
  we predict 2.05–2.25, and 1.79–1.97 without the kernels, on arm64 and over the 28 programs with every input at hand
  [I]. There is no prediction for x86-64. *Against:* a month of work may end with "no". And the number says as much
  about [V3](#v3) as about the JIT ([D1](#d1)).
- **(c) To learn from it and to show it.** No bar for speed, except that no program gets slower. The limit on its size
  then decides what stays. *For:* Patina exists to be read as well as run, and a small JIT on a readable VM is rare.
  *Against:* the upkeep is the same, and it does not end.

**Decided 2026-12-26: (b).** The owner set it before the probe's cycles for `fib`, `tak` and the loop were read. The
probe's ratios for K6, K7 and K11 and its compile times were known by then ([#1397]).

<a id="d3"></a>**D3. May the loop use threaded dispatch?** [V3](#v3) gives the VM a faster loop. In its prototype the
one jump from which every bytecode leaves takes 21% of the time [P].

- **(a) No: one `match` over a Rust `enum` with named fields.** *For:* the loop stays the readable description of what
  each instruction does, and typed instructions ran as fast as packed ones in our kernels [P]. Track P asks for this
  even if its non-goals are taken up again: the `match` loop must remain as a documented reference. *Against:* that jump
  keeps its cost.
- **(b) Yes: a function for each instruction, which jumps to the next.** *For:* 9% and 22% fewer cycles than (a) in two
  kernels, measured in C [P]. *Against:* stable Rust does not guarantee the tail calls it needs. And the loop can no
  longer be read as the VM's specification, or there are two loops to keep in step.

**Decided 2026-12-27: (a),** as recommended, with the owner's word to finish the interpreter: [V3](#v3), then
[V4](#v4).

<a id="d4"></a>**D4. May Cranelift be fetched, and may it become a dependency?** It brings about 28 new packages and
267,000 lines of Rust, all under permissive licences (Cranelift's own is Apache-2.0 with the LLVM exception), and added
20 s to one project's clean build [R]. Two facts speak against it.

- *Two Schemes written in Rust used it and left it* in October and December 2026, one of them over compile time and
  memory ([§4.2](#42-the-schemes-that-used-cranelift)). Three others still use it: scheme-rs, on 0.135 and with
  functions joined by tail calls as here; Steel, on 0.119; and CrabScheme, on 0.131, unchanged since July.
- *Five critical security advisories in 2026 concerned its code,* and Rust's advisory tools report none of them for
  these packages [S]. None would have reached this design on 0.135: two were fixed before that release, and the other
  three need functions far larger than our limit of 500 bytecodes. But one of the two was in an ordinary arm64 load.

The options:

- **(a) No.** *For:* nothing to update or audit. *Against:* no JIT, unless we write our own templates: 4,000–8,000
  lines, mostly `unsafe` [I].
- **(b) In two steps.** Now, it may be fetched outside the repository for [J1](#j1), and on unmerged branches for
  [J1](#j1)'s x86-64 half and for [J2](#j2). If the trial passes, `patina-vm` depends on it behind a feature that is
  off, on the long-support line. *For:* nothing is taken on before it has shown its worth; one upgrade a year; today's
  Rust builds it. *Against:* only security fixes are sure to reach that line, now 0.135, and Wasmtime does not count a
  wrong value as one. Its policy promises a patch release for any miscompile, yet two store errors corrected in October
  are still in it. Both need Cranelift's optimizer to be on [S]. Its checked additions take two instructions more than
  the coming 0.140's.
- **(c) The same, on the monthly line.** *For:* the best code and every fix. *Against:* an upgrade at least every two
  months, each needing one of the three newest Rust releases. Its current release, 0.139, also gets some stores wrong
  when the optimizer is on; that fix is merged and comes with 0.140 [S].

**Recommended: (b), with Cranelift's optimizer off** (`opt_level=none`), which avoids those store errors.

**First half decided 2026-12-26: yes.** Cranelift 0.135.12 and 0.138.2 were fetched for the probe.

**Second half decided 2026-12-27, after the trial passed: (b),** as recommended. `patina-vm` depends on 0.135.12 behind
the feature `jit`, which was off by default until [D8](#d8) turned it on in the `patina` command.

<a id="d5"></a>**D5. May release builds stop filling new windows?** Every push now writes a harmless value into each
register that is not an argument (`GC_PRD.md` §11.1). In the C model that takes nearly half of a compiled call:
10 cycles with it, 5.4 without [P].

- **(a) No.** *For:* memory stays safe even if a root map is wrong, and nothing changes. *Against:* the tier loses 5–8%
  of its speed [I].
- **(b) Yes, for the frames of procedures, once [V2](#v2)'s check has run in every test lane for a month without a
  finding.** The check walks each compiled body and proves that every register a root map names was written on every
  path. Three rules cover what it cannot see: the runtime's own stub frames keep the fill, the map after a tail call
  names no register, and a frame at a program counter without a map stops the program. *For:* the speed. *Against:* a
  map that is wrong and passes the check would let the collector follow a stale address.
- **(c) Yes, for the frames of procedures, and each collection also clears the stack from its top to the end of the
  memory granted so far.** The runtime's own stub frames keep the fill, as in (b), because their maps name every
  register. *For:* the same speed, without the month. A register nobody wrote then holds a word no older than the last
  collection, and what was alive since then is not freed before the next one. So a wrong map can keep garbage alive, but
  never leads to a freed object. *Against:* about 1 µs a collection for the usual 256 KiB, and after a deep recursion
  4.5 µs for each MiB that it wrote [P]. Every fragment must start at a multiple of 8, so that an old return address in
  such a register reads as a number. And nobody has built it.

**Decided 2026-12-27: (c),** as recommended. It goes further than the ruling of 2026-11-26 on [#714], which lets a tail
call's reused window go unfilled, but it rests on the same argument. Check builds keep the fill. Since [V2](#v2) they
prove each map as they compile a body, and stop when a collection finds the fill in a register that a map names. The
trial measures filled against unfilled windows, and if the gain is under about 3%, the fill stays. The interpreter gains
less than compiled code: 4% fewer instructions over the suite and about 2% fewer cycles, in a throwaway build with its
code aligned [P].

**Read by the trial, 2026-12-27:** unfilled windows make compiled programs 8.3% faster in runs of 1 s on arm64 and
3.2–3.5% on x86-64, so the fill goes.

<a id="d6"></a>**D6. What becomes of GC stage 6?** It is a spike that then freezes an interface for compiled code.

- **(a) Keep it.** *For:* later GC stages can rely on a fixed interface. *Against:* it fixes an interface before its
  only user exists.
- **(b) The probe and the trial take its place, and freeze nothing.** Compiled code and the runtime it calls live in one
  crate and change together. *For:* one piece of work instead of two. *Against:* GC stages 7–9 must run the tier's tests
  when they change something it reads. The stage's other work needs new owners ([§7.4](#74-what-gc-stage-6-was-to-do)).
  And it changes three rulings: decisions 4 and 24 of the GC plan name the freeze, and decision 4 on [#697] gives stage
  6 the table of runtime helpers. It also takes `nboyer` out of the criteria K7 and K11, because the probe cannot run
  it.

**Decided 2026-12-26: (b)** ([#1397]). Stage 6 was also to settle three of the GC plan's kill criteria, and the probe
has read all three ([§7.4](#74-what-gc-stage-6-was-to-do)).

<a id="d7"></a>**D7. May the tier ship for arm64 alone?** GitHub's hosted x86-64 machines cannot count cycles or
instructions, only time.

- **(a) Yes.** x86-64 stays interpreted. *For:* one processor to test and tune. *Against:* most Linux users would get
  nothing from the JIT [I].
- **(b) No. The trial must pass on x86-64 Linux before anything is merged,** by time on hosted machines. *For:* no extra
  cost. *Against:* compiled code is dearer there ([§4.3](#43-what-cranelift-gives-and-what-we-must-supply)) and nobody
  has predicted by how much. So this is where the trial is likeliest to fail, and a failure there would also stop the
  JIT on arm64.
- **(c) No, and on a dedicated machine, bought or rented.** *For:* the same gates on both processors. *Against:* it
  costs money and upkeep.

**Decided 2026-12-27: (b), with one change:** a miss on arm64 ends the trial, but a miss on x86-64 alone comes back to the
owner, who then chooses between arm64 only, more work on x86-64, and stopping. No new hardware.

Hosted machines are exact enough, measured the same day [P]. An interpreter against a copy of itself, 36 programs in
eight rounds, read 0.997, 0.997 and 0.999 on three machines, each within 0.7% at 95% confidence. A single run is usually
off by about 1%. Counts of instructions under Valgrind repeat within 0.05%. So gates of a few percent can be checked
there too ([`measurements.md`](study/jit/measurements.md#11-the-interpreter-on-x86-64)).

<a id="d8"></a>**D8. Is the JIT on by default?**

- **(a) Never.** *For:* nobody runs compiled code unasked. *Against:* few would ever use it.
- **(b) On in the `patina` command after 30 nights in which every test lane agreed; embedders ask for it.** *For:* users
  get the speed, and a host that runs other people's code never makes executable memory by surprise. *Against:* two
  defaults to explain.
- **(c) On from its first merge.** *For:* the most testing. *Against:* a wrong instruction is a memory-safety hole, and
  users would find it first.

**Recommended: (b).**

**Decided 2026-12-28: on by default,** in the owner's words "let's turn jit on by default". Earlier that day it was to
stay off for now. This is (b) without its 30 nights: the `patina` command is built with the tier, and a host asks for it
with the feature `jit` of `patina-vm`. [JK7](#jk7) watches it from this day, and the nightly lanes go on.

Compared before the change, on arm64 [P]: 3,000 random programs of the inline instructions, 418,485 answers, interpreted,
compiled at once, compiled with every seventh test failing, and compiled with a collection every eight polls; and 4,500
random programs of handlers, prompts, winds and continuations in the first three of these ways. No answer differed. All
Rust tests ran with the tier on, and none found a wrong answer. Two things outside the tier had to follow it into every
build. Cranelift turns on a layout of `smallvec` that makes frames and expressions 8 bytes smaller, so every build has it
now, and the sizes that the heap's accounts pin do not depend on the feature. And a census build counts the pairs that
compiled code makes.

<a id="d9"></a>**D9. Does the GC plan wait for [V2](#v2)?** [V2](#v2) changes how the bytecode compiler assigns
registers, and with that how often programs collect. Tests pin those counts. They are set twice either way: [V2](#v2)'s
pull requests lower the ones they move, and GC stage 5e.4 measures all of them again.

- **(a) Yes: [V2](#v2) goes between GC 5e.3 and 5e.4.** *For:* the suite is about 1.2 times as fast from then on, though
  about a third of its programs gain nothing. *Against:* the GC plan stands still for 4–7 weeks [I], and the old way
  must stay behind a switch until stage 5's exit has been read ([D10](#d10)).
- **(b) No: [V2](#v2) follows stage 5.** *For:* the GC plan goes on without a break, and stage 5's exit compares the
  heap and nothing else. *Against:* [V3](#v3) and the trial come later.
- **(c) Both at once, in two sessions.** *For:* nobody waits. *Against:* [V2](#v2) and GC 5f.2 edit the same compiler
  pass.

**Decided 2026-12-24: (b).** The owner's decision was wider than the question: this whole track waits until the GC work
is done. That is read here as the end of GC stage 5.

<a id="d10"></a>**D10. When may [V1](#v1)'s speed-ups merge?** They are one attribute and two functions. The GC plan's
criterion K9 asks stage 5 to end at least 5% faster than the build of stage 4's end, built again (ruling of 2026-11-28,
decision 25 on [#782]). Each sub-stage's own check reads against the same build. The attribute alone would pass that,
whatever the new heap did. The rest of [V1](#v1), two bug fixes and a benchmark set, does not touch those readings.

- **(a) After stage 5's exit.** *For:* the ruling stands, and the GC work is left alone. *Against:* the cheapest gain of
  this plan waits: 27–40 weeks by the GC plan's estimate, about two at the pace of its stages 5a–5c [I].
- **(b) Before it, and those readings use a build without them.** *For:* programs gain sooner, and the ruling keeps its
  base and its 5%. *Against:* it amends the ruling, and what is compared is not quite what ships.
- **(c) Before it, and stage 4's end is built again with them.** *For:* what ships is compared. *Against:* it amends the
  ruling too, and it makes the test easier: they take a quarter off both times, so a saving of about 4% of the old time
  would read as 5% [I].

**Decided 2026-12-24: (a),** by the same decision, and without a date after which (b) would apply. The benchmark set
waits too. Only the two bug fixes went ahead ([#1215]).

## 3. What there is to win

Details, methods and per-program tables: [`measurements.md`](study/jit/measurements.md).

**Where the VM stands [P].** Chez Scheme is 25 times as fast over 40 programs and Gauche 1.9 times over 44; Chibi takes
1.8 times as long as Patina over 41. On the 36 programs of [§1](#1-summary)'s table the figures are 30, 2.1 and 0.6. A
call costs the VM about 100 cycles. Chez needs four.

**Cycles per call or loop turn [P].** The first two columns are Patina. The others are models: a small interpreter in
stable Rust with typed instructions, and the C model, which follows the VM's frame rules.

| | VM today | [V3](#v3)'s prototype | Small interpreter | C model, windows filled | C model, write-through, no fill | C model, no fill |
|---|---|---|---|---|---|---|
| `fib`, per call | 102 | 46 | 33 | 10 | 6.9 | 5.4 |
| `tak`, per call | 119 | 61 | 36 | 10 | 8.4 | 5.6 |
| named `let` loop, per turn | 91 | 37 | 21 | – | 4.8 | 3.1 |

- **The interpreter gains from its loop, not from denser instructions.** In the small interpreter, typed instructions of
  24 bytes took 33, 36 and 21 cycles, ones of 8 bytes 33, 33 and 22, and packed 32-bit words 40, 33 and 33. So the
  layout matters little, and [V3](#v3) keeps the instruction type.
- **A faster loop pays only if it runs nearly everything.** The prototype gained nothing while it handled 70% of the
  bytecodes, because each exit to the old loop costs about 60 instructions. With calls and returns inside, it was
  1.19 times as fast, and 1.43 with the rest. Compiled code that exits often would meet the same cost.
- **For compiled code, frame upkeep is the cost.** Filling the window costs as much as everything else in a call.

**What the bytecode looks like [P].**

- **Hot code is small.** In a run of a tenth of a second, the median program enters 12 bodies more than 1,000 times.
  They hold 181 bytecodes together.
- **Calls are close together.** A hot body has two fragments of 7.5 bytecodes each. So the cost of a call decides the
  outcome, and code quality between calls matters less.
- **Callees are easy to find.** Of the closure calls executed, 93% go to a `let`, a local procedure or a global, and 43%
  are a procedure calling itself. No profile is needed to see that.
- **Types are stable.** No arithmetic site saw both fixnums and other numbers in any program.

**What is outside the bytecode [P].** With [V3](#v3)'s prototype it is 29% of the time of an average program. Divided as
in today's profile, that is 14% in primitives, 8% in allocation, 5% in other runtime work and 1% in collection [I]. The
largest shares are copying continuations (`ctak`, 88%), `length`, which hashes every pair to find cycles (most of the
70% in `destruc`; [#1204]), and float arithmetic in calls to generic primitives (`sumfp` and `fibfp`, 69% and 62%).

**What compile time does [I].** The predictions do not use the C model's cycles. They add up assumed costs for each
bytecode, about 1.6 times the C model's, and take the rest from measurements of [V3](#v3)'s prototype. Speed over that
prototype for the design of [§5](#5-design-of-the-compiled-tier), by the length of the run, over 28 programs. Compiling
costs 25 µs a bytecode, and time outside the bytecode is as today:

| | 0.03 s | 0.1 s | 0.3 s | 1 s | 10 s |
|---|---|---|---|---|---|
| Compiling stops the program; a body waits for 3,000 entries for each of its bytecodes | 1.52 | 1.75 | 1.96 | 2.14 | 2.31 |
| The same, with calls and additions dearer than assumed | 1.46 | 1.65 | 1.83 | 1.97 | 2.11 |
| The same, with all compiled code twice as dear as assumed | 1.25 | 1.36 | 1.45 | 1.53 | 1.60 |
| A second thread compiles; a body waits for 1,000 entries | 2.03 | 2.22 | 2.31 | 2.35 | 2.37 |
| Templates instead of Cranelift: 0.3 µs a bytecode, code 1.18 times slower | 2.11 | 2.16 | 2.17 | 2.18 | 2.18 |

With [V4](#v4) done, the first three rows read 2.25, 2.05 and 1.57 at 1 s.

The probe [J1](#j1) has since measured both assumptions. Code costs 0.92 times what the table assumes on the Mac, and
compiling 6.1 µs a bytecode [P]. The first row then reads 1.84, 2.08, 2.24, 2.35 and 2.44, and 2.50 at 1 s with
[V4](#v4) done [I] ([`measurements.md`](study/jit/measurements.md) §10).

- **A low entry count is wrong for Cranelift.** Half of the hot bodies repay their compile after 16,000 to 38,000
  entries. At a threshold of 1,000 without a second thread, `compiler` would take 2.9 times as long as interpreted in a
  run of 0.03 s.
- **With a second thread, Cranelift is ahead of templates from runs of 0.1 s.** Without one, templates are ahead in runs
  of up to a second. The 1.18 compares whole runs, with Cranelift compiling on two other threads, so the templates' code
  alone may be slower by more [I].
- **Code quality matters more than compile speed.** At 50 µs a bytecode the tier loses 4% in runs of 1 s. Code twice as
  dear as assumed costs it 29%.

## 4. Prior art and the choice of Cranelift

### 4.1 What first tiers gain elsewhere

| System | Its first compiled tier, over its own interpreter [R] | Lesson for us |
|---|---|---|
| Guile 3 | 2.8 times; 2.1 against its previous interpreter | The nearest relative: Scheme, VM frames, no type profile. One person wrote nearly all of it |
| Hermes | 1.8 times; 1.45 on a Scheme program compiled to JavaScript | Translates one bytecode at a time onto the interpreter's frames, as we would. One bug with frame slots that were out of date touched 108 places, and one central rule fixed it |
| V8 Sparkplug | 1.4 times | Keeping the interpreter's frame makes entry and exit trivial |
| LuaJIT Remake | 1.65 times | A fast interpreter first, then a tier measured against it |
| CPython | 1.0–1.1 times | Leaves type checks and helper calls in place. Its removal from the main branch was decided on 2026-12-15, because the agreed plan for its upkeep that the project had asked for did not come in six months, not because of its speed |

The median of the eight systems in our record whose first tier paid is about 1.7 times
([`dynamic-jits.md`](study/jit/research/dynamic-jits.md)). Two more gained almost nothing, CPython until 3.15 and PHP on
WordPress; over all ten it is about 1.6. None of the eight uses a general code generator for its first tier.

**Our prediction of 2.05–2.25 is well above that,** so it needs a reason. Scheme programs call more often than most, and
calls are what this tier makes cheapest: the call kernels gain about five times, the other programs 1.8–2.0. Guile
gained 2.8. Teramim ([§4.2](#42-the-schemes-that-used-cranelift)), which the medians above leave out, gained 2.7 over 79
programs on arm64 with its templates [R]. But ours is a computation and not a result, which is why a trial comes before
the tier.

**Taken from them:** the interpreter's own frame in both tiers; one tier with no type profile; a compile budget from the
first day; a cap on code, and "stop compiling" as the answer when it is reached. **Not taken:** inline caches, tracing,
on-stack replacement, a second compiled tier. Each brings invalidation or deoptimization, and an optimising tier costs
about ten times as much as a first one.

### 4.2 The Schemes that used Cranelift

| | Teramim, which runs Guile's Scheme on a register VM | CapyScheme |
|---|---|---|
| Its use of Cranelift | A tier merged 2026-12-07, with frames on the VM's own stack, as here | An ahead-of-time back end, deleted 2026-10-17 |
| Now | Templates, since 2026-12-20 | A bytecode compiler, and templates since 2026-10-18 |
| What it reports [R] | Over 79 programs, timed from start to exit, templates run 1.18 times slower, but peak memory falls to 0.76. Compiling the benchmark `compiler` takes 25 ms instead of 3,075 | The new version is 1.3 times as fast on the R7RS programs. Loop-heavy arithmetic was faster under Cranelift |

**What follows for us.** Teramim compiled a body after about 1,000 calls, on two extra threads, and `compiler` still
spent three seconds of processor time on it. This design waits for 3,000 entries for each bytecode, so it compiles far
less: 5 ms in a 1 s run of the median program, or 1.4 ms at the price the probe measured [I]. Whether that is enough is
what [J2](#j2) must show, and templates are the way out if it is not. CapyScheme's comparison is between two versions
of a system, not two code generators.

**scheme-rs went the other way,** from LLVM to Cranelift in August 2025, and is still on it. Each procedure and each
escaping continuation is a `Tail` function of its own, as here. It has no interpreter, so it compiles everything before
it runs [S].

### 4.3 What Cranelift gives, and what we must supply

| Need | Cranelift [S] | Consequence |
|---|---|---|
| Calls that do not deepen the native stack | The `Tail` calling convention, whose `return_call_indirect` is always a jump, on both processors | Fragments join by tail calls. Six arguments travel in registers |
| Cheap entry and exit of a fragment | No native frame on arm64 for a fragment that makes no ordinary call, spills nothing and needs no saved register; on x86-64 always at least four instructions. There a fragment has nine free registers, and one that needs a tenth pays three saves and three restores [P] | x86-64 gains less. The translator addresses both frames from the pointer it was given, and keeps no copy of a frame's address |
| No cost for rare paths | One ordinary call anywhere in a function, even on a path never taken, puts a frame on every path | Rare paths leave the fragment instead of calling ([§5.10](#510-exits-errors-and-continuations)) |
| Overflow and tag tests | Plain instructions. An addition with an overflow branch takes four instructions; from 0.138 on x86-64 and from 0.140 on arm64 it takes two, if the branch is in the same block and the sum is used only after it. On arm64 a constant operand costs one more | Acceptable at first |
| Code in our own memory | If every call goes through an address in a register, compiled bytes need one kind of patch: the addresses of a body's own fragments | We copy the bytes and fill those in ourselves ([§6](#6-using-cranelift)) |
| The collector's roots | Stack maps, which we do not need | Values live in the VM's frames ([§5.3](#53-frames-and-values)) |
| Fast compilation | 6.1 µs a bytecode in our probe on the Mac, 8.6 and 12.1 on two hosted x86-64 machines [P]; 25–50 in the nearest project, 7–25 in two others [R] | Compile little, late, and later on a second thread ([§5.9](#59-when-to-compile)) |
| Inline caches, side exits, deoptimization | Nothing | The design needs none |

### 4.4 The alternatives

| Alternative | For | Against | Verdict |
|---|---|---|---|
| Stop after the interpreter | No dependency, no executable memory | Leaves a factor of about two on the table [I] | The result if the trial fails |
| Our own templates | Compiles about 100 times faster; less memory | 4,000–8,000 lines, mostly `unsafe`, for each processor in part; runs about 1.18 times slower [R] | The fallback if Cranelift is too slow to compile |
| LLVM, GCC | The best code | A C++ toolchain; 11 and 46 times Cranelift's compile time in one database's comparison [R] | No |
| Small generators in C (MIR, PHP's IR) | Fast to compile | A C dependency with few maintainers | No |
| Compile Scheme ahead of time | No warm-up | Another project: it needs a linker and does not help `eval` | Not this plan |

Only the translator names Cranelift, about two thirds of the tier's code [I]. A switch to templates would replace it and
keep the rest.

## 5. Design of the compiled tier

The aim is the smallest tier that can pass [D2](#d2). Where a rule costs speed, the text says how much.

### 5.1 Overview

```text
            the bytecode compiler (V2)
        bytecode and root maps: one set for both tiers
              │                              │
              ▼                              ▼  hot bodies only
   ┌──────────────────────┐  enter  ┌──────────────────────────┐
   │   interpreter loop   │ ──────► │  fragments (Cranelift)   │──┐ jump to the
   │   one Rust `match`   │ ◄────── │  a plain return to leave │◄─┘ next fragment
   └──────────┬───────────┘   exit  └──────┬─────────────┬─────┘
              │                            │             └─ call ─► `Leaf` helpers (Rust)
              ▼                            ▼
        one register stack: the same frames for both
```

- **The interpreter's loop stays the driver.** It enters compiled code through one small generated function and gets
  back a reason with a program counter, and a frame. Fragments jump to each other, so the native stack never gets deeper
  than that one call, and leaving is an ordinary return.
- **The bytecode is the source.** Its program counters are already the points where errors, continuations and the
  collector find a procedure, and no other form of the code is kept after loading.
- **There is one direction of dependency.** The interpreter knows two things about compiled code: a body's entry
  address, and a nonzero return address in a frame.

### 5.2 From bytecode to fragments

A body is cut after each call that is not a tail call. A fragment takes in all the code up to the next such call, so
what follows an `if` with a call in one branch is translated twice. `fib` has three fragments, at bytecodes 0, 7 and 10
(1, 3 and 12 are left out: compiled code reaches none of them, since 1 is where the interpreter goes on when 0 cannot
answer):

```text
 0  TestJump…   r0 < 2, else → 4        fragment 1: entered by a call
 2  Return      r0
 4  LoadGlobal  r6 ← fib
 5  SubImm      r7 ← r0 − 1
 6  Call        r5 ← r6(r7)
 7  LoadGlobal  r8 ← fib               fragment 2: entered by a return, with the result
 8  SubImm      r9 ← r0 − 2
 9  Call        r7 ← r8(r9)
10  Add         r1 ← r5 + r7           fragment 3: entered by a return, with the result
11  Return      r1
```

Fragment 1 in outline. `fp` is the frame, `clo` the procedure and `vm` the VM's state, each in a register. This is a
sketch, not generated code; the study's [C model](study/jit/probes/model/model.c) has nearly the same shape and was
measured.

```text
     fp.code, fp.closure, fp.registers ← fib's descriptor, clo, 13
     if the program has redefined < or − → exit(pc 0)       one bit test for the whole fragment
 0   n ← fp.r0 ;  if n is not a fixnum → exit(pc 0)
     if not n < 2, go to 4
 2   k ← fp.ret ;  if k = 0 → exit(pc 2) ;  jump k(fp, n)
 4   f ← the global's value ;  if unbound → exit(pc 4) ;  fp.r6 ← f
 5   a ← n − 1 ;  if it overflows → exit(pc 5) ;  fp.r7 ← a
 6   if f is not a procedure of one argument → exit(pc 6)
     new ← fp + size(fib)
     if new + size(f's frame) ≥ vm.limit → exit(pc 6)       room on the stack, and the poll
     fp.r5 ← a harmless value                               the map at 7 names r5 already
     fp.pc ← 7                                              what the interpreter would write
     new.ret, new.caller, new.result, new.r0 ← fragment 2, size(fib), r5, a
     jump f.code.entry(new, f)
```

The translator is a function from plain data to plain data. It takes a copy of the body, its root maps and the addresses
it may embed, and answers machine code, the entry offsets of the fragments, the places where their addresses go, and a
table for debugging. So it holds no heap reference and no `unsafe` code, and it can run on another thread later without
a change. The interpreter installs what comes back, between runs of compiled code, and drops it if the unit was released
meanwhile. The unit's id and generation tell; an address does not, because it may have been used again.

Of the 38 opcodes the bytecode compiler emits today (45 before [V4](#v4) made one of the predicates), 27 translate to
inline code, six call a helper (`MakeClosure`, `AllocCell`, the two primitive calls, `Apply` and `TailApply`), and five
always exit: `Define`, `PushWind`, `PopWind` and the two `CallWithValues`. **An opcode the
translator does not know is an exit,** so the tier
can grow one opcode at a time and every program runs from the first day.

### 5.3 Frames and values

- **A compiled procedure runs on the interpreter's frame, unchanged:** return address, link, code, program counter with
  result register, closure, registers. Every value in it is tagged.
- **Every result is written to its slot at once.** Later reads in the same fragment use the register that still holds
  it. So at each bytecode boundary the frame is exactly what the interpreter would have left, and an exit needs only a
  program counter. In the C model this costs 1.6 cycles a call in `fib` and 2.8 in `tak`.
- **Nothing else is kept across a call, a poll or an exit.** A collector that moves objects (GC stage 8) needs nothing
  more from the tier.
- **A body gains three words:** `entry`, the address to jump to; the count of [§5.9](#59-when-to-compile); and
  `takes` with `window`, the number of arguments a call must pass and the bytes of the registers. They are in the VM's
  `CodeBody`, not in the heap's descriptor as the trial had them: so the heap's layout stays, and a build without the
  feature is what it was ([#1441], step 3). A call then reads one word more to find them. One more such
  read on top made the 13 programs that call most 2% slower, and `fib` 5% (step 5), so they stay there.
- **No call matches the `takes` of a body that has no compiled code,** so the test of the argument count also tells
  whether there is any, and the interpreter makes the call and counts the entry. The stub that this plan had for it is
  not needed. The same goes for procedures with rest arguments, whose list a helper builds. Primitives,
  parameters and continuations have tags of their own.

### 5.4 Calls, returns and tail calls

- **Call.** Test the procedure tag, load the descriptor, compare the argument count, and compare the end of the new
  frame with the stack limit. If any test fails, exit at this bytecode. Nothing has been written yet, so the interpreter
  simply makes the call. Otherwise read the arguments first, because the register that will take the result may hold one
  of them. Put a harmless value there, because the map at the next bytecode names it already. Then store the program
  counter to resume at, write the new frame's five words and its arguments, and jump to `entry`. The caller has all five
  at hand; the trial's callee wrote three of them. So a frame is complete at every jump, whoever pushed it.
- **A call of anything else goes to one more helper** ([#1441], step 6): of a compiled procedure that takes a list of the
  rest, of a primitive held as a value, of `values`, and every `apply`. It reads the arguments, up to 16 of them, pushes
  the frame that the code in line would or calls the primitive, and answers where to go on and with which word. The
  code that calls it is shared by the process, and a call site jumps there: a fragment that called Rust itself would set
  up a native frame wherever it starts, which cost `tak` 20%. What this helper cannot do is still the interpreter's:
  procedures with no compiled code, parameters, continuations, and the control primitives.
- **The limit is also the poll.** An event such as a pending collection sets the limit to zero. The call then exits, the
  interpreter polls or collects, and enters the callee's compiled code itself. This matters for testing: under a
  collector that has the next collection pending at every poll, compiled code still runs, but only each body's first
  fragment. Every call exits, so the interpreter pushes every frame with a zero return address, and every return comes
  back to it. The later fragments meet collections only in the stress lanes, which leave some polls quiet.
- **The limit is never above what the stack was granted,** which grows in steps ([§7.3](#73-what-it-asks-to-change),
  item 4). The word holds the lower of the stack's limit and one byte past the granted end. The interpreter, whose top
  never passes that end, so sees no poll in it; a compiled call that would pass it exits, and the interpreter's push gets
  the stack more.
- **Return.** Load the frame's return address. If it is zero, exit, and the interpreter's `Return` does the rest.
  Otherwise jump there with the value. The fragment that receives it subtracts its own frame's size to get back to its
  frame. When the interpreter returns from a frame that compiled code pushed, it goes on in the caller's fragment too.
- **Tail call.** Make the same tests, read all the arguments, write them over the current frame with the code, closure
  and register count, and jump to `entry`. The rest of the header stays, and with it where the frame returns to.

**Only a compiled call writes a nonzero return address.** Every frame that Rust pushes has zero there today [S]. Those
are the frames whose return has more to do than jump: end a nested loop, close a prompt, or drop an exception handler.
So all of them return through the interpreter, and compiled returns need no test for these duties. A continuation
holds zero in every frame it copies, as the GC plan requires: the pass that clears a copy's dead registers writes it
(step 5). Those frames must go on holding zero once they are resumed ([§7.3](#73-what-it-asks-to-change)). Marking such
frames instead would take eight rules ([`source.md`](study/jit/checks/source.md), D4).

**One duty is not the frame's own.** An abort can leave an exception handler in the place of another one ([#922]), and
the next return from below its depth closes it, whichever frame returns. The interpreter's loop knows the topmost depth
with a duty, its *floor*, and enters compiled code for no frame below that. Every frame that compiled code pushes is then
above the floor, and stays there until the interpreter returns to its caller.

**Returns do not poll, but a posted collection must not wait for ever.** While a deep recursion returns, nothing calls,
so nothing is collected ([#1205]). GC 5e gives the interpreter's `Return` a bound ([§7.3](#73-what-it-asks-to-change),
item 5): it collects once the wait has passed 64 MiB of allocation, or the heap is at its limit. Compiled code keeps to
the same bound without a test at each return, because only allocation makes the wait longer. When the buffer for `cons`
is full the fragment exits anyway, and a helper does nothing once either has happened, so that compiled code exits at
its bytecode. The interpreter does that, and its next return collects. Without this rule a recursion that made 800 MB on
its way back held all of it, and 102 MB interpreted.

**Returns by a jump, not a native return.** The processor predicts native returns from a stack of its own and jumps from
history. The two cost the same in our kernels: 5.4 cycles against 5.5 for `fib`. When a procedure returns to 64 places
in random order, the jump costs 16–20 cycles more [P]. Guile changed to paired calls for this reason in 2019. Cranelift
can express a native return only together with a native frame, and those bring back the unwinding this design avoids.

### 5.5 Loops

A loop in Scheme is a procedure that tail-calls itself. [V2](#v2) removes the box around such a procedure, so that a
call to it can be seen to reach the frame's own code. In the body's first fragment it compiles to a poll and a jump
back: 2.7 cycles a turn in the C model, against 4.8 when the procedure is still read from its box and tested. From a
later fragment it is a tail call. The bytecode needs no backward jump for this. A running loop gets into compiled code
at its next turn, because each turn passes the procedure's entry.

The translator takes a tail call for such a one if the callee was read by `LoadSelf`, or from a global that holds a
closure of the same body when it is compiled. The second kind is compared with the running closure at every turn, and
exits if it is another. The arguments stay in the processor's registers from turn to turn, as words: a number is decoded
anew at each turn.

### 5.6 Globals, primitives and redefinition

- **Globals.** The record that stands for a global never moves, so its address is a constant in the code; two loads and
  a test for "unbound" follow. GC row C would make it one load, which is worth 0.4% of instructions and is put off
  ([#1483]). The tier does not need that. Row C must leave the code
  that sets the bits of the next point ([§7.3](#73-what-it-asks-to-change), item 9).
- **Inlined primitives.** Fifteen primitives have opcodes of their own, such as `car` and `+`. A program may redefine
  any of them. One word among those that compiled code reads at fixed places, `redefined` at 0x5C, has a bit for each,
  one bit for all the compositions such as `cadr`, and one for each of the two control forms that `JumpUnlessShadowed`
  tests, `call-with-values` and `dynamic-wind`. A bit is set for good when its name is redefined
  where code compiled before may stand on it ([#1482]). (The interpreter's own
  bits, one for each registered primitive in a vector that grows, stay as they are.) A fragment tests the bits it relies
  on once, as soon as it has completed its frame's header or stored the result it was handed, because an exit passes on
  the frame and nothing else. Once is enough: a name is only redefined by bytecodes that exit, so it cannot happen
  inside a fragment. A body that fails the test is interpreted from then on, and one whose bits are set already is never
  compiled. An assignment to a global is inline, but exits where the global holds a primitive: the interpreter then sets
  the bit.
- **Other primitives** go through one helper, which first asks whether the program has redefined the name. If it has,
  compiled code exits at this bytecode. A primitive is called only if it takes the context and is of the class `Leaf`
  (`PrimClass`), and any other call exits. Since GC stage 5e the class says what it should: the ten reads and
  `notify-idle`, which may wait, are `Transfer`, and a test lists them. A host states the class of its own.

### 5.7 Arithmetic and floats

- **Fixnum arithmetic is inline,** with overflow and tag tests. An overflow, a bignum or a wrong type exits. A helper
  would serve these cases too, but a call on a rare path puts a native frame on the common one
  ([§4.3](#43-what-cranelift-gives-and-what-we-must-supply)).
- **Float arithmetic is inline as well, on the self-tagged floats of GC stage 5f,** which the owner ruled on 2026-12-26
  stay in the value word. Compiled code should carry the decoded number in a register beside the tagged word.
  The C model shows why: translated one operation at a time, self-tagged floats run at 0.6–1.1 times the speed of boxed
  ones, because each result crosses between float and general registers twice. With the decoded number carried they run
  3.3–6.1 times as fast as boxed ones [P]. A box can carry its number too, and against that form the probe found 1.39
  times on the Mac and 1.16–1.29 on x86-64 ([§7.4](#74-what-gc-stage-6-was-to-do)) [P]. No type profile is needed, since
  decoding a word that is not a float is harmless as long as the word is tested before the number is used. Where neither
  operand's kind is known, the code has one way for fixnums and one for floats, and what it learns there spares later
  tests of the same registers. A fixnum beside a float exits, unless it is a literal.
- **A float outside the encoding's range** (a zero, or a very large or small magnitude) is still a box. The probe's code
  left for the interpreter when a result was one. That is too dear for zeros, which are 13% of `fibfp`'s results
  ([#1058]). Zeros share one box for each sign, so compiled code answers those two boxes, and knows them by their
  addresses. Any other box exits.

### 5.8 Allocation and stores

- **`cons` is inline.** When the buffer is full, exit. In a build with the heap's checks a helper makes the pair, because
  the heap counts and stamps each object there.
- **Closures and cells are made by helpers** at first, because they live in a second buffer that compiled code cannot
  reach yet ([§7.3](#73-what-it-asks-to-change), item 6). Reading and writing a cell is inline. The helper for
  `MakeClosure` marks the code's unit as escaped, as the interpreter does. Otherwise the code of a finished form could be
  freed under a living closure. [V2](#v2) removes many of the closures. What is left is the first thing to improve.
- **Stores into the heap are inline, and a heap with a write barrier has no compiled code yet.** Before the first body is
  translated the tier asks the heap for its attributes (`GcAttrs`), and compiles for none that has a barrier, a mark in
  the stack or another kind of poll. So the barrier of GC stage 7 can land without touching the tier; a helper for the
  stores brings the two together. The barrier's mark in the stack needs a rule from both sides
  ([§7.3](#73-what-it-asks-to-change), item 3). An inline barrier can follow.

### 5.9 When to compile

- **Each body counts its entries down** from 2,000, and from two more for each bytecode that the machine has compiled by
  then, at about three instructions a call. At zero it is compiled and entered at once. So a program that has spent much on
  compiling must want the next body more: without the second part `compiler`, which has many bodies, ran 14% slower than
  interpreted in runs of 0.1 s, and with it 1% ([#1441], step 6). The study counted 3,000 for each bytecode of the body
  (`fib`: 39,000), and the trial found this better. Compiled code leaves the call of an uncompiled body to the
  interpreter, which counts it, so a procedure that only compiled code calls is compiled as well. While the JIT is
  switched off nothing is counted.
- **Compiling runs on the program's own thread at first:** 5 ms of a 1 s run in the median program and 41 ms at most
  [I]. [J4](#j4) moves it to a second thread, which allows a threshold of 1,000 entries.
- **Limits.** A body over 500 bytecodes stays interpreted, and so does one whose fragments together hold over 1,000.
  Such repeats add 8% over 44 programs [P], but 70 conditional calls in a row turn 492 bytecodes into 15,000. The
  largest hot body we saw has 389, and about 500 with repeats (in `dynamic`, with `let` in place). Code stops growing at
  8 MiB a heap, or at a 16th of the heap's limit where that is less. Then nothing new is compiled until some code goes,
  and a body that was refused waits for twice as many entries before it asks again.
- **A body that keeps failing its tests stays compiled.** This plan had it go back to the interpreter once more than one
  entry in ten ended at a failed test, for which compiled code would have had to count its entries, at about three
  instructions a call. Measured in [J3](#j3)'s seventh step, there is little to win: of 21 loops written to leave
  compiled code at every turn, 17 run no slower than interpreted, and the slowest, which captures a continuation each
  time, 7% slower. So the rule was left out.

### 5.10 Exits, errors and continuations

- **There are two kinds of exit.** *Go on at this bytecode* is the common one: the interpreter runs the bytecode again
  and raises today's error with today's source location. That is safe because each inline opcode makes all its tests
  before it changes anything. A helper that finds no room for a large object exits this way too, since it has changed
  nothing: the interpreter collects and tries again (`GC_PRD.md` §8, step 6). *Raise* is for an error from a
  helper, which may have had effects: the helper leaves the error with the tier (`Jit::failure`) and answers that there
  is no value. Compiled code has one exit for each bytecode, the same for both kinds, and the loop tells them apart: with
  an error there it goes on past the failing bytecode, and raises it. That is where the interpreter's own program counter
  stands when it raises, and both the source location and the root map are looked up from it. What raises also puts a
  harmless value in the register of the missing result, as it does for the interpreter, because the handler may collect.
- **After an exit the interpreter goes on** until the next call, tail call or return that leads into compiled code.
- **So no collection, error, capture or nested loop ever finds compiled code on the native stack.** A nested loop may
  itself run compiled code. A collection posted inside one waits until it ends, unless the loop runs a library's load,
  and until then every compiled call exits. A Rust panic must not cross compiled code either: a helper catches it,
  exits, and the loop raises it again.
- **Debugging, tracing and the deterministic scheduler** for threads run interpreted.

### 5.11 Code memory

A machine maps blocks of 64 KiB as it needs them, with ordinary page protection (`mprotect`). A block is writable only
while the interpreter copies a finished body into it, and executable the rest of the time. That is possible because the
interpreter installs a body only when no compiled code of that machine is running. A body holds its block until the GC
releases the code's unit, and a block is unmapped with its last body, but for one empty block, which stays for the next
body: a program can run many forms that are each compiled and gone again. Bodies are never replaced, so nothing has to
wait for old code to finish. A body that needs more than a block has one of its own, of as many times 64 KiB as it takes.

Each block is charged to the heap as code is (`Heap::charge_code`), so it is in `(gc-stats)`'s `code-bytes` and counts
toward the heap's limit. A program of the benchmark set holds 12 KiB of machine code in the median, and `compiler`,
with the most, 322 KiB. So most programs have one block.

What it costs: one body that lives keeps its whole block, and the room of the bodies that went is not used again before
the block is.

The GC plan had proposed more: one `MAP_JIT` reservation, slabs, epochs and a cap. That works inside a hardened macOS
app with the entitlement `allow-jit`, where `mprotect` needs the wider `allow-unsigned-executable-memory`. But GitHub's
hosted Macs do not enforce its protection [S], so only a real Mac could test it. The owner decided for the blocks on 2026-12-28 (GC decision 20).

### 5.12 Module, switches and tools

- **One module,** `crates/patina-vm/src/jit/`, behind the Cargo feature `jit`. At most 4,000 lines ([JK5](#jk5)). Its
  files, in the order to read them:

  | File | Holds |
  |---|---|
  | `mod.rs` | What a fragment is; when to compile; the switches; `(jit-stats)` |
  | `translate.rs` and the files under it | The translator: one function for each kind of opcode. They alone name Cranelift, and have no `unsafe` |
  | `marks.rs` | The bits for what a program redefines |
  | `code_memory.rs`, `enter.rs`, `helpers.rs` | The `unsafe` code |

  [`docs/VM_JIT.md`](../docs/VM_JIT.md) describes it for readers.

- **Outside the module these things change:** the descriptor's two words (`patina-core`); the loop, which counts entries
  and handles those words and a nonzero return address; the word for redefined primitives; the class each primitive
  states; the clear at each collection and the stack limit that follows the granted memory
  ([§7.3](#73-what-it-asks-to-change), items 1 and 4); and the zero that a capture writes over each return address
  ([§5.4](#54-calls-returns-and-tail-calls)). `unsafe` stays in the four crates that have it today.
- **Three ways to switch it off:** build without the feature (`--no-default-features` for the `patina` command), `PATINA_JIT=off`, and `HeapConfig::max_code(0)` for
  embedders. With another number that setting is the limit of the machine code, 8 MiB unless set. No variable sets it.
- **Platforms.** arm64 on macOS and Linux, and x86-64 Linux. x86-64 macOS stays interpreted, since Apple is retiring it.
  Where the system refuses executable memory, the program runs interpreted and `(jit-stats)` says so.
- **To see what it does:** `(jit-stats)`, of `(patina debug)`, answers an alist on either backend and in every build. Its
  first entry is `tier`: `on`, `eager`, `off`, `unavailable` where the system or the processor refuses, or `absent` in a
  build without the feature and on the tree-walker. Where the tier is on, counts follow:

  | Key | Counts |
  |---|---|
  | `bodies`, `bodies-compiled` | The bodies that have machine code now, and all that ever had |
  | `bodies-refused` | The times that a body was due and there was no room for it |
  | `instructions-compiled` | The bytecodes translated, with those of a body that then had no room |
  | `block-bytes`, `block-limit` | The bytes of the blocks, and the most there may be |
  | `compile-us` | Microseconds spent compiling |
  | `call-exits`, `return-exits`, `other-exits` | How often compiled code left at a call or a return that is the interpreter's, or at another instruction |
  | `failures` | How often it left because a helper failed, which raises an error |

  `PATINA_JIT_STOP=n` prints the bytecode of the `n`th body it compiles ([§8](#8-testing)). Not built, since nothing has
  needed them: `patina --dump` marking fragments and exits, a build with Cranelift's disassembler, and on Linux a map file
  for `perf`.

## 6. Using Cranelift

What an implementer needs from its documentation and source, read at 0.138.2, 0.139.1 and the main branch
([`cranelift.md`](study/jit/checks/cranelift.md)) [S]. The settings and the rules for frames hold in 0.135.12 too.

**Three packages.** `cranelift-codegen` compiles one function of Cranelift's intermediate form (CLIF) to bytes.
`cranelift-frontend` builds that form from mutable variables. `cranelift-native` describes the processor the program
runs on. `cranelift-jit` is not used: it can free only a whole module at once, and it does not know `MAP_JIT`.

**The steps.**

1. **Once for a heap:** build a `TargetIsa` from the settings below and `cranelift-native`'s description. Compile the
   entry function: it has the platform's C convention, calls a fragment, and passes its two results back to Rust.
2. **For each fragment:** create a function with the one signature all fragments share, in the `Tail` convention: `(vm,
   fp, word) → (exit, fp)`. The word is the procedure when a call enters and the result when a return does. Declare a
   variable for each register the fragment reads or writes, translate opcode by opcode, and mark the exit blocks cold.
3. **Embed addresses as constants,** and call helpers through them. One address is not known yet: a call stores that of
   the fragment its callee returns to. Take it with `func_addr`, from a name not marked `colocated`. Cranelift then
   leaves a hole of eight bytes, the relocation `Abs8`, and step 5 fills it. The translator checks that the list of
   relocations holds nothing else.
4. **Compile** with a `Context` that is reused from fragment to fragment, and dropped after an unusually large body.
5. **Install:** copy the bytes into a chunk at the alignment the compiler asks for, and at a multiple of 8 at least
   ([D5](#d5)). Write in the addresses that step 3 left open. Make the chunk executable, and clean the caches. On arm64
   the host must do that itself: clean the data cache, then invalidate the instruction cache.
6. **On failure,** keep the body interpreted and count it. Compiling answers an error, and it may also panic, so the
   call runs under `catch_unwind`. After either, and whenever the translator gives up halfway, drop the `Context` and
   the `FunctionBuilderContext` and make new ones: a builder that did not finish leaves its blocks and variables behind,
   and only a debug build checks for them.

**Settings.**

| Setting | Value | Why |
|---|---|---|
| `opt_level` | `none` | Our fragments are short, and this skips the pass behind the two store errors of 0.135 and the two known bugs of 0.139 |
| `preserve_frame_pointers` | on for x86-64, off for arm64 | x86-64 tail calls assert it. On arm64 it would give every fragment a frame |
| `sign_return_address` (arm64) | off, set after `cranelift-native` has filled in the builder | Off by default, but `cranelift-native` turns it on on macOS. It adds two instructions to every fragment that has a frame, so to each that calls a helper |
| `enable_verifier` | on in test lanes, off otherwise | It is on by default, and costs a sixth to a third of compile time [R] |
| `regalloc_checker` | on in one test lane | It checks the register allocator's work |
| `unwind_info` | off | On by default. Nothing unwinds through a fragment |
| `use_bti` (arm64) | off | The jump to another fragment goes through `x1`, and the landing pad it adds, `bti c`, accepts a jump only through `x16` or `x17` [P] |
| `enable_probestack`, `is_pic`, `enable_pinned_reg` | off | Fragments have no large frames, and the VM's state travels as an argument. Cranelift's own fuzzer never tests the pinned register |

**Versions.**

| Line | Release | For us |
|---|---|---|
| Long support | 0.135, with security fixes until August 2028. Fixes for wrong code are promised too, but October's two have not come. The next is 0.147, in August 2027 | What [J3](#j3) would depend on |
| Newest that Rust 1.97.1 builds | 0.138.2 | Short overflow checks on x86-64. The probe found its code within 5% of 0.135's, but for one float loop that is 10% faster on one machine |
| Newest | 0.139.1, needs Rust 1.98 | Two known wrong-code bugs, at every level but `none` |
| Next | 0.140, due 2027-01-20 | Short overflow checks on arm64 too |

**Upkeep.** Pin the exact version. Once a year, move to the next long-support release: one comparable project changed
about 250 lines over twelve upgrades [R]. Cranelift calls its interface unstable, and features that Wasmtime does not
use itself are in its lowest support tier. We need three of them: additions that report signed overflow, arm64 code
without a frame, and the eight-byte address of step 3. arm64 itself is in the second tier, because it is not fuzzed
continuously; x86-64 is in the first. By policy only first-tier bugs count as security bugs, though the arm64 ones of
2026 did get advisories. They are filed against Wasmtime, not against these packages, so `cargo audit` stays silent;
someone has to read [Wasmtime's list](https://github.com/bytecodealliance/wasmtime/security/advisories) once a month.

## 7. Fit with the GC plan

In this section, a § without a link is one of `GC_PRD.md`'s.

### 7.1 What it uses as planned

Tagged values in the one register stack; root maps by program counter, which only the bytecode compiler makes; `(code,
pc)` as the point to resume at; no return address in a continuation's copies; allocation that never collects; one poll
word; attributes fixed for a heap's life (GC decision 25); the rules for addresses that code may embed (immortal, the
body's own descriptor, or non-moving and held by the unit); no unwinding through fragments.

### 7.2 What it leaves out

The contract also describes `Transfer` helpers, `WATCHED` guards with invalidation, inline caches, a pinned register for
the VM's state, resume tables and code freed by epoch. This tier needs none of them: what a `Transfer` helper would do,
an exit does. One detail differs: a result arrives as a fragment's third argument, where §11.1 has it first. The
contract stays right for a later tier.

### 7.3 What it asks to change

1. **The windows of procedures need not be filled** in plain release builds, if each collection clears the unused part
   of the stack instead ([D5](#d5)), before the VM lowers the end of the granted memory, as it does after every
   collection. It changes §11.1, invariants 1 and 3. Nothing else may lower that end without clearing first. `GC_PRD.md`
   §7 also plans to lower it at returns to the top level.
2. **The probe and the trial replace stage 6** ([D6](#d6), [§7.4](#74-what-gc-stage-6-was-to-do)).
3. **A zero return address stays zero,** and stage 7 uses it for its mark. The plan rebuilds return addresses when a
   continuation is resumed (§13). Here zero means that the interpreter has to finish the frame. A rebuilt address would
   skip that, and an exception handler would stay installed. For the mark that it leaves in the stack (§11.1), stage 7
   sets a flag in `link`, or puts a trampoline in place of a compiled frame's return address. Here it always sets the
   flag and writes zero as the return address, so that the interpreter finishes that return and moves the mark. Compiled
   code keeps the flag bits of `link` when it stores a frame's register count.
4. **The stack limit is the lower of two ends:** the stack's own, and that of the memory granted so far. Today only the
   first is in the word that compiled code can test. A deep compiled recursion could then lose live frames when a
   collection gives pages back ([`source.md`](study/jit/checks/source.md), D1), and [D5](#d5)'s clear would miss what it
   wrote. So the word must follow the granted end: up at every grant, and down once a collection has lowered it. The
   VM's stack-exhausted error tests the same limit today, and must keep to the stack's own end.
5. **Three rules that both tiers must share.** A tail call to code with fewer registers records the smaller number,
   because a compiled call places the next frame right after its own registers. The poll tests "at or above the limit",
   as the VM does; a compiled call makes it before it writes the new frame, where §12 has the callee make it afterwards.
   And while a recursion returns, a posted collection waits for little more than 64 MiB of allocation, and not at all
   once the heap is at its limit ([#1205], [§5.4](#54-calls-returns-and-tail-calls)). §12 makes no return a poll, and
   `docs/GC_DESIGN.md` §7 says why: a collection that waits until the stack is shallow is shorter.

   GC 5e brings this third rule to the interpreter. Under the limit that 5e puts on the heap, a recursion that allocates
   small objects while it returns could use up the 4 MiB in reserve (`GC_PRD.md` §8, step 7) and abort, where a
   collection would have saved it ([the reasons, on
   #1057](https://github.com/avalonalex/patina/issues/1057#issuecomment-8016986358)). The bound of 64 MiB comes first,
   best after 5e.4, which moves the byte counts it reads. The pull requests that bring the limit (5e.7 to 5e.9) add the
   other half, collecting at once when the heap has reached it. Only that half prevents the abort, because 64 MiB is far
   more than the reserve. [V2](#v2) waits for the bound: today the closure call of a `let` mostly bounds the wait, and
   V2 removes that call. In [V3](#v3)'s prototype the bound kept the short pauses that [#700] won by not polling at
   returns, and cost 0.3% in instructions; collecting at any return made a deep recursion 25% slower [P].
6. **Three more changes in GC 5e,** listed in [a comment on
   #1057](https://github.com/avalonalex/patina/issues/1057#issuecomment-8015993063): the heap reports how to allocate by
   bumping a pointer, where it now reports `ARENA`; counting by kind leaves the allocation path; and stress counts
   polls, compiled ones too, without holding the limit at zero. [J2](#j2) needs all three. The second allocation buffer
   can wait, because closures use helpers at first ([§5.8](#58-allocation-and-stores)). [J2](#j2) adds the descriptor's
   two words ([§5.3](#53-frames-and-values)). `entry` is written again when a body is compiled or given up, an exception
   to §6 that §11.2 already makes, and the planned `resume` word is not needed.
7. **Code memory becomes smaller** ([§5.11](#511-code-memory)); GC decision 20, taken on 2026-12-28. The cap is
   `HeapConfig::max_code`, and not the variable `PATINA_JIT_CODE_MAX` that the GC plan named. Two gates in §19 fall away, in its rows for the JIT, stage 7 and SRFI 18: equal
   Tick counts, because the deterministic scheduler runs interpreted, and `jit-invalidate`, because nothing is ever
   invalidated.
8. **Stage 5's exit, and each sub-stage's own check, need a fair comparison:** [D10](#d10).
9. **Row C must leave the tier its test,** if it is ever built: the owner put it off on 2026-12-28 ([#1483]). The GC
   plan puts row C after stage 5 and before the first merged JIT stage (its §19), and row C deletes the bits that
   record which primitives a program has redefined. This plan does not wait for row C. Whichever lands second, one bit
   must remain for each inlined primitive and each of the two control forms, set for good when the cell that holds it
   is given another value. Without it, a fragment would have to test one cell for every primitive it uses. That takes
   back a part of what was decided for row C (GC decision 2): the code that sets the bits stays, and restoring a
   primitive brings back the interpreter's fast path only, not compiled code. **The owner decided for these permanent
   bits on 2026-12-27** ([#1441]).

One more sentence of the contract does not apply: §11.3 keeps a nested loop in the interpreter so that no body is freed
while a fragment waits below it. Here no fragment ever waits.

### 7.4 What GC stage 6 was to do

**Its three questions.**

| | Question | First answer, from the C model [P] | The probe's answer, 2026-12-26 [P] |
|---|---|---|---|
| K6 | Do self-tagged floats make compiled float code at least 1.3 times as fast? | 3.3–6.1 times, but only if the compiler carries the decoded number; 0.6–1.1 times otherwise | **Yes on arm64, 1.39 times; no on x86-64, 1.16–1.29.** The rival is a box that also carries its decoded number, which the C model did not try; over plain boxes the gain is 1.4–2.4. The other four clauses passed at 5f.6. By the rule a miss sends the floats back to boxes. **The owner ruled on 2026-12-26 that they stay in the value word** ([#1397]) |
| K7 | Does a call through two loads cost over 3% more than through one? | No measurable cost | **No,** but for `tak` on one of three x86-64 machines, 3.8%. The others are between 3.3% faster and 2.1% slower. The two-load call stays |
| K11 | Are fragments over 8% slower than native calls and returns? | No: 5.4 against 5.5 cycles in `fib`, 5.6 against 6.0 in `tak` | **No,** on every machine: from 14% faster to 3.9% slower. With 64 return places in random order, which is reported and not judged, 20–34% slower |

**The rest of its work.**

| Work | Where it goes |
|---|---|
| How a store, or a new body, becomes visible to another thread (§18.2, rule 4): 3–5 days of measuring | The `threaded` build, if GC decision 7 ever starts it. Stage 9's lanes run on one OS thread |
| K2's compiled half | Before an inline barrier is written ([J5](#j5)). Until then K2 is judged without it |
| K7's second half, the poll that counts for the deterministic scheduler | The GC plan's SRFI 18 row, for the interpreter's poll only: that scheduler runs interpreted ([§5.10](#510-exits-errors-and-continuations)) |
| The helper table with its call-graph test, and refusing a body compiled for other heap attributes | Done with [J3](#j3)'s sixth step, and more simply. There are five helpers. Each has the machine by a shared reference, and all that collects or runs Scheme needs it by a unique one, so the compiler refuses what a call-graph test would look for. The attributes are asked for before anything is compiled ([§5.8](#58-allocation-and-stores)) |
| When the heap bit, the eight tags and the 61-bit fixnum become binding, so that K6 can no longer fire | Done: they are binding since the owner's ruling on K6 of 2026-12-26, the row above |
| The code-memory interface | Done with [J3](#j3)'s seventh step: a body's code is added when it is compiled and released with its unit ([§5.11](#511-code-memory)) |
| The instructions for `car` and `vector-ref` on arm64, and the barrier's slow path as a stub that saves every register | [J2](#j2); and with an inline barrier ([J5](#j5)) |
| The frozen `Mutator` and `GcAttrs` | Not frozen. The tests of their offsets stay |

### 7.5 Order

| This plan | Waits for | Because | Does not wait for |
|---|---|---|---|
| [V1](#v1) | GC stage 5's exit ([D10](#d10)) | Its attribute and two functions move every later reading, criterion K9's among them. Its benchmark set waits by the owner's decision alone | anything, for its two bug fixes |
| [V2](#v2) | [D1](#d1); GC stage 5's exit ([D9](#d9)), and in it [#1205] | The exit then compares the heap and nothing else, and 5f.2, which edits the same compiler pass, is done. V2 may start on `let` only once the bound of [#1205] is there | – |
| [V3](#v3) | [V2](#v2), [D3](#d3), GC 5e.2 and 5f.2 | They edit the same instructions, and 5e.2 removes the borrow checks inside them. Never beside 5f.3, which must land alone | 5g, row C |
| [V4](#v4) | [V3](#v3) or its refusal | Profile first. It changes the primitive calls, whose arms [V3](#v3) rewrites and from which GC 5e.2 takes the heap borrows. Allocation belongs to 5e, continuation copies to 5d.6, floats to 5f.2 | – |
| [J1](#j1) | nothing more: it ran on 2026-12-26, after GC stage 5 | It judged K6's last clause after 5f had closed | – |
| [J2](#j2) | [J1](#j1) with [JK1](#jk1) passed, [V2](#v2), [V3](#v3) or its refusal, [V4](#v4), GC 5e and 5f, [D2](#d2), [D5](#d5), [D7](#d7) | Exact root maps; a fair baseline; inline allocation; the float encoding | row C and stages 7–9. Nor 5g by itself, but [#1052] runs 5g before 5f, partly because K6 waits for the spike. |
| [J3](#j3) | a passed trial, [D4](#d4), GC decisions 20 and 25 | Code memory; fixed attributes; the test for redefined primitives | row C, stages 7–9 |

**Later GC stages.** Stage 7 (generations) finds stores in helpers, and its mark in the stack needs the rule of
[§7.3](#73-what-it-asks-to-change), item 3. Stage 8 (moving) needs the tier to load constants that can move from the
descriptor, never to embed them; it does so from the start. Green threads need the poll the tier already has, and
[D5](#d5)'s clear on every stack that ran since the last collection, parked and finished ones too. The clear writes all
the memory granted, so those stacks must get theirs in steps far smaller than 256 KiB. Several OS threads on one heap
would also need code memory that stays executable while a body is added (§18), which [§5.11](#511-code-memory) does not
offer.

## 8. Testing

A wrong instruction here is a memory-safety hole, because heap words are raw addresses. The tier therefore reuses every
test there is, and adds ways to force its rare paths.

| Instrument | What it finds |
|---|---|
| **`PATINA_JIT=eager`:** compile every body at its first entry, then run every suite: Chibi's 1,226 tests, the control-flow matrix, Larceny, the GC stress and zeal lanes, and the steady-state lane | Most wrong translations, on tests that exist already |
| **A count of compiled entries, by call and by return,** with a floor for each in every lane that can reach it | A lane that passes because nothing ran compiled, or only first fragments did |
| **`PATINA_JIT_EXIT=n`:** exit at every nth test as if it had failed, but give no body up for it | Wrong resume points and stale slots |
| **`PATINA_JIT_STOP=n`:** compile only the first n bodies | Narrows a failure to one body by halving |
| **Check builds:** helpers validate each heap address and trap on a retired register. A collection or a capture stops when a procedure's map names a register that still holds the fill. Compiled loads mask the stamp that these builds keep in an address's top bits, and `cons` goes through a helper that stamps the new address | Root map errors, a forgotten harmless value, stale references |
| **The map check of [V2](#v2),** on every body compiled to bytecode | A register that a map names but some path never wrote |
| **A program generator,** nightly, with the shapes [#587] asks for: tree-walker, interpreter and eager mode must agree | What nobody thought to test |
| **Cranelift's verifier and register-allocation checker,** in test lanes only | Malformed input to Cranelift, and its own errors |
| **Pinned instruction counts** for ten small procedures | Silent loss of code quality |

**Lanes.** Eager mode on arm64 macOS and on arm64 and x86-64 Linux; eager mode on a plain release build with
`PATINA_GC_ZEAL=entry` and under GC stress, where the inline `cons` meets frequent collections; a build without the
feature; an exit lane at n = 7 beside GC stress. That adds about 60 job-minutes [I] to the 116 of CI run 51444611562
(`main` at `b17eea3f`; that day's runs took 106–122) [P]. The plan was to see 30 nights without a
difference before the default changed; the owner changed it earlier ([D8](#d8)).

**As built** ([J3](#j3)'s eighth step): CI's job "Compiled tier" and three nightly lanes, which
[`docs/TEST_ORGANIZATION.md`](../docs/TEST_ORGANIZATION.md) lists. Four things differ from the table. The count of
compiled entries is the count of exits that [§5.12](#512-module-switches-and-tools) has: before its work, each lane runs a
recursion of 1,973 calls and fails if it left compiled code 100 times, which is what running only first fragments looks
like. The generator is the one that the tier's own tests grew, with calls, escapes, re-entries, raises and winds; [#587]'s
wider one stays its own issue. A turn to fail that falls on a helper comes before the helper runs, since what it did is
not done twice. And the steady-state lane takes the blocks of machine code off its count of live bytes and limits their
growth apart, because one block is most of what a short row may grow by.

## 9. Stages

Each stage has its own issue and can be the last one. Gates are geometric means in cycles over the study's 36 programs,
on an arm64 Mac, in ten interleaved rounds. No stage may make start-up (about 10 ms today [P]) or the loading of
libraries (half a second for eighteen R7RS-large ones [P]) more than 2% slower in instructions.

**The interpreter.** Each stage pays on its own, with or without a JIT.

| # | Stage | Weeks | Gate | Waits for |
|---|---|---|---|---|
| <a id="v1"></a>**V1** | **Quick wins.** Inline `dispatch_one_instruction`, one attribute ([#1203]). Find cycles in `length` and `list?` without a hash set ([#1204]). Give the benchmark runner a set `r7rs` of the study's 36 programs, those with a figure under "Inlined" in [`measurements.md`](study/jit/measurements.md) §6, so that `run_gc_benchmarks.sh --base` measures the gates. Fix [#1200] and [#1201], because later stages are tested against the interpreter. **Done 2026-12-26 ([#1403])** | 0.5–1 | At least 1.3 times the build it starts from; suites unchanged. **Read: 1.39** [1.35, 1.44], and no program slower | [D10](#d10), for the first two |
| <a id="v2"></a>**V2** | **The bytecode compiler,** by the four rules below this table. **Done 2026-12-27 ([#1410])** | 4–7 | At least 1.1 times the build it starts from; stress and zeal lanes green; the capture targets (`docs/TEST_ORGANIZATION.md`) hold, or the owner has their basis taken again, because frames change size; [#1205]'s program still waits for little more than 64 MiB, with a `let` around its recursive call too. **Read: 1.24** [1.17, 1.33], no program over 4% slower, start-up and library loading 2.6% faster; the capture targets run 40% fewer instructions than their basis, and one clause, `poll-callcc`'s bytes, fails as before the stage, on a fixed difference of what its two programs cost to compile; [#1205]'s program waits for 64 MiB either way | [D1](#d1), [D9](#d9), [#1205] in GC 5e |
| <a id="v3"></a>**V3** | **The loop.** Program counter, frame address and code address in local variables, and one way out that writes them back, which a type enforces. Each frequent instruction does its work in its arm, without a call or a `Result`; calls and returns come first. Operands and jump targets are checked once, when code is loaded. The instruction type stays. Check builds run the same loop. **Done 2026-12-27 ([#1422])** | 3–5 | At least 1.3 times the build it starts from, which already has GC 5e.2 and 5f.2, and still one readable `match`. Else it is dropped, and [D2](#d2)'s mark goes back to the owner, because a slow loop flatters the JIT. **Read: 1.53** [1.47, 1.59] with one `match`, and no program slower; start-up takes 0.9% more instructions and the loading of libraries 4.7% fewer. Every program of the capture targets takes fewer instructions than before the stage, but the clause for `abort100`'s instructions fails: its figure is that program less a twin that returns through the same 100 frames, and the stage took 34% of the program's instructions and 50% of the twin's. The owner accepted it that day, recorded as red until the targets' basis was taken again, once, after [V4](#v4) | [V2](#v2), [D3](#d3), GC 5e.2, 5f.2 |
| <a id="v4"></a>**V4** | **Runtime operations,** from profiles. Primitive calls whose argument count is checked once, at load, and whose arguments are read from the frame. Then what the profiles of the slowest programs name. Allocation, continuation copies and floats are the GC plan's own work. **Done 2026-12-27 ([#1425])** | 3–5 | A quarter less time outside bytecode in the median program, from the build it starts from. What GC 5e and 5f save does not count. **Read: 55% less,** the middle half of the programs between 35% and 80%: what a program saves in cycles over what it spent outside the loop, for the 31 programs with 5% or more there. That counts what the loop itself gained too, so it was read a second way: the share of samples outside the loop times the cycles, before and after, is 47% less. The programs are 1.12 times as fast [1.09, 1.16]: 11.0% fewer cycles and 9.0% fewer instructions, and none is slower. Four take 2.7% to 8.1% more instructions, `takl` the most, in no more cycles. Start-up and the loading of libraries take at most 0.4% more instructions | [V3](#v3) or its refusal |

**The rules of [V2](#v2), in the order they land.**

1. *Root maps come from real liveness,* with a check on every body. The map after a tail call names no register. An
   instruction that can raise or run Scheme before it has written its result leaves a harmless value there, once its
   operands are read: the interpreter at calls and on its slow paths, compiled code at calls and at a *Raise* exit.
   Never before an exit that runs the bytecode again, because the result's register is often an operand's too.
2. *`let` compiles in place,* once a return bounds the wait for a collection ([§7.3](#73-what-it-asks-to-change),
   item 5).
3. *No box for a local procedure that is bound once* and that nothing reads or captures before it is made. Procedures
   that call each other keep theirs. So does every other assigned variable, captured or not: a continuation entered
   again restores registers, not boxes.
4. *A tail call to code with fewer registers records the smaller number.*

**The JIT.**

| # | Stage | Weeks | Gate | Waits for |
|---|---|---|---|---|
| <a id="j1"></a>**J1** | **The probe. Done 2026-12-26 ([#1397]), [JK1](#jk1) passed.** As planned: outside the repository, in one week; its x86-64 half on an unmerged branch. The C model's kernels, with the costs added that [§10](#10-kill-criteria-and-risks) says it leaves out, built through Cranelift 0.135 and 0.138 on both processors: `fib` and `tak`, each also with the entry one load away (for K7) and with Cranelift's ordinary calls and returns over the same frames (for K11); the loop; 64 return places; and floats in the three forms of [§5.7](#57-arithmetic-and-floats). And the time and memory it takes to compile the suite's hot bodies, which a throwaway script turns from `patina --dump` listings into Cranelift's form: right in size and shape only, because that code never runs. What [JK1](#jk1) reads comes first. On x86-64, a hosted machine, the C model runs beside it and the two are compared by time | 1 | [JK1](#jk1) | [D4](#d4), first half; [D2](#d2) |
| <a id="j2"></a>**J2** | **The trial. Done 2026-12-27 ([#1432]), passed.** On a branch that is not merged. In order: the cost of entering and leaving; all 26 inline opcodes and the four helpers; captures that write zero return addresses; the suite, on arm64 and x86-64. It compares windows filled or not, and each result stored at once or at calls | 3–4 | [D2](#d2), on both processors ([D7](#d7)), read from the build that [J3](#j3) would merge: every result stored at once, windows as [D5](#d5) decides, compiled on the program's own thread; [JK3](#jk3), [JK4](#jk4). **Read: 3.44** on arm64 and 3.25 and 3.01 on x86-64; without the call kernels 3.11, 2.92 and 2.68. Runs of 0.1 s: 2.40 and 1.69 | [J1](#j1) with [JK1](#jk1) passed, [V2](#v2), [V3](#v3) or its refusal, [V4](#v4), GC 5e and 5f, [D2](#d2), [D5](#d5), [D7](#d7) |
| <a id="j3"></a>**J3** | **The tier, merged and off by default,** behind the feature, in the steps [#1441] lists: code memory, helpers with checked classes, switches, statistics, test lanes, a document for readers. **Done 2026-12-28** | 8–12 | Eager lanes green, with the steady-state rows `eval-lambda` and `eval-redefine` among them; code bytes charged to the heap and shown in `(gc-stats)`; a host's `Leaf` primitive that allocates, called from compiled code, leaves the heap verifier clean; still at [D2](#d2)'s numbers; [JK5](#jk5), [JK6](#jk6). **Read: 3.12** on arm64 and 3.12 on x86-64; without the call kernels 2.85 and 2.82. About 3,645 lines; switched off, 0.004% more instructions. The other clauses are green | a passed trial, [D4](#d4), GC decisions 20 and 25 |
| <a id="j4"></a>**J4** | **On by default. Done 2026-12-28 ([D8](#d8)), before the rest of this stage and without its gate.** Not started: a compile thread; tuning on x86-64 | 3–6 | 30 clean nights, counted from the day the compile thread is in; still at [D2](#d2)'s numbers; no program over 3% slower than interpreted | [D8](#d8) |
| <a id="j5"></a>**J5** | **Later, each with its own decision:** inlining and loops without calls, in the bytecode compiler, so both tiers gain; an inline barrier. One-load globals would come with GC row C, which is put off: they save 0.4% of instructions ([#1483]) | not priced | – | measurements from [J4](#j4) |

**Total [I]:** 11–18 weeks for the interpreter and 15–23 for the JIT, then about 2–3 a year to keep it. Weeks have been
a poor guide in this project, so the limits in [§10](#10-kill-criteria-and-risks) count lines and results instead.

**If the JIT is refused** at [J2](#j2), the project keeps an interpreter about 3 times as fast as the one this plan
began with, checked root maps, the benchmark set, and no new dependency.

**Where it stands.** The trial, [J2](#j2), passed on 2026-12-27; [its report](https://github.com/avalonalex/patina/issues/1432#issuecomment-8137101501)
has every reading, what is weak and what did not run. [J3](#j3) began that day on the owner's word ([#1441]), in steps
that each leave every program right. Where the trial found a better way than [§5](#5-design-of-the-compiled-tier) says,
the step that builds it changes the text there. With its fourth step, compiled code does arithmetic, tests, pairs,
vectors and globals; with its fifth, calls between compiled procedures; with its sixth, helpers for closures, assigned
variables, primitives and every other call. With its seventh, machine code goes with the code it was made from, has a
limit and counts in the heap, and `(jit-stats)` reports it. Its eighth step added the test lanes of [§8](#8-testing) and
[`docs/VM_JIT.md`](../docs/VM_JIT.md). That was the last. The owner decided on [D8](#d8) that day:
the tier stays off by default for now. Later the same day the owner turned it on, in the `patina` command.

**What [J4](#j4) starts from: short runs on x86-64.** In runs of 0.1 s the tier makes the suite 1.75 times as fast there, but
three programs are slower than interpreted: `maze` by 7%, `dynamic` by 6% and `compiler` by 5% (the medians of 15 rounds
on a hosted Xeon 6975P-C). The trial read the same three at 5–7%. On the arm64 Mac, where [JK3](#jk3) is read, `compiler`
is the slowest, by 1%, and `maze` is 1.4 times as fast. In runs of 1 s no program is slower on x86-64, and on arm64 one
is, `ctak` by 1.6%.

## 10. Kill criteria and risks

| # | If | Then |
|---|---|---|
| <a id="jk1"></a>JK1 | the probe, with the Cranelift line of [D4](#d4) and on either processor, finds compiled code over 2.15 times as dear as the study assumed, at 25 µs a bytecode; over 2.05 times at 50 µs; or over 1.9 times at 100 µs [I]. There the study's computation ([`measured.py`](study/jit/probes/r7rs/measured.py)), with [V4](#v4) done, falls to one of the numbers of [D2](#d2) (b); for (a) the limits are 2.7, 2.6 and 2.5. How dear it is: the probe's cycles for `fib`, `tak` and the loop that still reads its procedure from a box, over the assumed 11, 10 and 9.5, as a geometric mean, with every result stored at once and windows not filled. On x86-64, where a hosted machine counts no cycles: the probe's time over the C model's, divided by 1.6. **Read 2026-12-26: passed.** 0.92 on the Mac, and 0.95, 0.92 and 0.82 on three x86-64 machines, at 6.1–12.1 µs a bytecode, where the limit is 2.2. **Read again 2026-12-27**, with the finished interpreter's own profile: passed. The computation gives 2.82 and 2.58 at the probe's prices, and falls to [D2](#d2)'s numbers at 2.2 times the assumed cost | no trial with Cranelift. Put templates, or no JIT, to the owner |
| <a id="jk2"></a>JK2 | the trial misses either of [D2](#d2)'s numbers on arm64, for any reason but compile time. **Read 2026-12-27: passed** | stop. Keep [V1](#v1)–[V4](#v4), and record the result in the tracking issue. A miss on x86-64 alone goes to the owner ([D7](#d7)) |
| <a id="jk3"></a>JK3 | a program stays over 3% slower than interpreted, in runs of 0.1 s or 1 s, after one round of repair. Read in cycles on the arm64 Mac, one binary with the JIT on and off. **Read 2026-12-27: passed;** the slowest is `compiler` in runs of 0.1 s, 1.7% slower | stop |
| <a id="jk4"></a>JK4 | the trial misses [D2](#d2)'s numbers but would reach them if compile time were left out, or it adds over a quarter, and over 16 MB, to a program's peak memory. **Read 2026-12-27: passed;** it adds 3.6 MB at most | stop, and put the templates of [§4.4](#44-the-alternatives) to the owner as a decision of its own |
| <a id="jk5"></a>JK5 | [J3](#j3) passes 4,000 lines, tests not counted. (3,500 until 2026-12-28: the owner raised it with six of J3's eight steps built, at about 3,250) | stop and re-plan with the owner before going on |
| <a id="jk6"></a>JK6 | the feature, built in but switched off, costs the interpreter over 1% in instructions, as the mean of the suite | fix it before merging |
| <a id="jk7"></a>JK7 | a second wrong answer turns up within 90 days of the default changing | off by default again. A third: remove the tier |
| <a id="jk8"></a>JK8 | a Cranelift upgrade takes over a week, or a miscompile that our code can reach at our settings is not fixed within 30 days in the release we use, by a fix we carry back ourselves if need be | off by default until it is resolved |

**Risks.**

- **The C model flatters Cranelift.** clang compiled it, its branches are predictable, and it leaves out the checks for
  redefined primitives, the harmless value stored before each call, the count of entries, and two or three instructions
  a call. The assumed costs allow for some of this: they are about 1.6 times the C model's. **Settled by the probe,**
  which left out none of it: its code costs about 1.8 times the C model's on the Mac, and 1.3 to 1.5 times on x86-64.
- **Exits may be frequent.** A loop that calls a cold or uncompiled procedure, or one with rest arguments such as `map`,
  pays an exit and an entry each time. In [V3](#v3)'s prototype, leaving the loop often enough ate all its gain.
  **Settled by the trial:** about 2.1 ns a crossing. Its first form did exit too often, in `compiler` above all, so
  calls of any procedure now go through one helper instead.
- **[V3](#v3)'s prototype is not [V3](#v3).** It is unchecked code in the files of the day, and GC 5e and 5f will change
  what surrounds it. Its gate is set below its measurement for that reason. **Settled:** as built, checked when code is
  loaded and the only loop, it gave 1.53 times where the prototype gave 1.43. And the better the loop, the smaller the JIT
  looks: over the leanest prototype we predict 1.9–2.1, or 1.44 if compiled code is twice as dear as we assume, which
  would miss [D2](#d2)'s mark.
- **Root maps carry more weight** once windows are not filled ([D5](#d5)). The first version of the `let` prototype
  returned wrong values after a collection, because today's maps come from register ranges instead of liveness; keeping
  registers in stack order fixed it. And today's maps list an instruction's result register before the result is there.
  So liveness comes first in [V2](#v2), and the harmless value with it.

## 11. Not verified

- Cranelift's output beyond the probe's kernels: `fib`, `tak`, loops, returns and floats. The suite's hot bodies were
  compiled for their time and size, and never ran.
- The interpreter prototypes were throwaway builds. All passed the R7RS suite, and
  [`measurements.md`](study/jit/measurements.md) §2 says what else each one passed. Debug and check builds of the loop,
  the GC lanes and Larceny did not run.
- Predictions add up assumed costs for each opcode.
- The lost frames that item 4 of [§7.3](#73-what-it-asks-to-change) prevents were found by reading the code. The case
  cannot be run before compiled calls exist.

## 12. Documents and references

**Changed with this file:** [`AGENTS.md`](../AGENTS.md) (its list of planning documents), [`PRD/README.md`](README.md),
[`PRD/study/README.md`](study/README.md), [`VM_OPTIMIZATION_ROADMAP.md`](VM_OPTIMIZATION_ROADMAP.md) §2, §4, §5 and §10,
and [`GC_PRD.md`](GC_PRD.md): the sentence in §1 that said no JIT PRD exists, and four corrections, in §6 (the
descriptor's size as built), §11.2 (decision 8's status, and x86-64's native frames) and §12 (the poll's comparison).
Its entry for stage 5e has named the bound of [#1205] since that moved there from [V2](#v2).

**To change when a decision is made:** `TRACK_P_PERFORMANCE_PRD.md` §3 (for [D1](#d1) and [D3](#d3), done on 2026-12-27);
`GC_PRD.md` in every place that [§7.3](#73-what-it-asks-to-change), [§7.4](#74-what-gc-stage-6-was-to-do), [D6](#d6) and [D10](#d10) name,
each when its decision is made or its stage starts (for [D6](#d6) and the probe's readings, done on 2026-12-26);
`docs/GC_DESIGN.md` §7 on returns (GC 5e, with [#1205]);
`docs/VM_DECISIONS.md`, `docs/VM_COMPILER.md`, `docs/VM_ISA.md` and `docs/VM_RUNTIME.md` with [V2](#v2), [V3](#v3) and
[J3](#j3); `docs/TEST_ORGANIZATION.md` with the new lanes, and its list of crates, which still expects a crate
`patina-jit`. [J3](#j3) added one document for readers, [`docs/VM_JIT.md`](../docs/VM_JIT.md), as the owner agreed on
2026-12-28.

**Cranelift documentation used:** the [release and support policy](https://docs.wasmtime.dev/stability-release.html),
the [support tiers](https://github.com/bytecodealliance/wasmtime/blob/v52.0.1/docs/stability-tiers.md), the [release
notes](https://github.com/bytecodealliance/wasmtime/blob/v52.0.1/RELEASES.md), [Cranelift's
README](https://github.com/bytecodealliance/wasmtime/blob/v52.0.1/cranelift/README.md), its
[settings](https://github.com/bytecodealliance/wasmtime/blob/v52.0.1/cranelift/codegen/meta/src/shared/settings.rs), and
its calling-convention sources for
[arm64](https://github.com/bytecodealliance/wasmtime/blob/v52.0.1/cranelift/codegen/src/isa/aarch64/abi.rs) and
[x86-64](https://github.com/bytecodealliance/wasmtime/blob/v52.0.1/cranelift/codegen/src/isa/x64/abi.rs). Every other
source is listed in the study's records.

[#587]: https://github.com/avalonalex/patina/issues/587
[#647]: https://github.com/avalonalex/patina/issues/647
[#697]: https://github.com/avalonalex/patina/issues/697
[#700]: https://github.com/avalonalex/patina/issues/700
[#714]: https://github.com/avalonalex/patina/issues/714
[#782]: https://github.com/avalonalex/patina/issues/782
[#922]: https://github.com/avalonalex/patina/issues/922
[#1052]: https://github.com/avalonalex/patina/issues/1052
[#1058]: https://github.com/avalonalex/patina/issues/1058
[#1200]: https://github.com/avalonalex/patina/issues/1200
[#1201]: https://github.com/avalonalex/patina/issues/1201
[#1203]: https://github.com/avalonalex/patina/issues/1203
[#1204]: https://github.com/avalonalex/patina/issues/1204
[#1205]: https://github.com/avalonalex/patina/issues/1205
[#1207]: https://github.com/avalonalex/patina/issues/1207
[#1215]: https://github.com/avalonalex/patina/pull/1215
[#1397]: https://github.com/avalonalex/patina/issues/1397
[#1403]: https://github.com/avalonalex/patina/issues/1403
[#1410]: https://github.com/avalonalex/patina/issues/1410
[#1422]: https://github.com/avalonalex/patina/issues/1422
[#1425]: https://github.com/avalonalex/patina/issues/1425
[#1432]: https://github.com/avalonalex/patina/issues/1432
[#1441]: https://github.com/avalonalex/patina/issues/1441
[#1482]: https://github.com/avalonalex/patina/issues/1482
[#1483]: https://github.com/avalonalex/patina/issues/1483
