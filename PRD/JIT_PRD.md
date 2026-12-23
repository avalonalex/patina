# A faster interpreter, then a Cranelift JIT: design and plan

| | |
|---|---|
| Date | 2026-12-23, repository `main` at `a8469135`. Line numbers quoted from other files are that revision's |
| Status | **Proposed.** Every decision in [§2](#2-owner-decisions) is open, and nothing here is built. No Cranelift code has been compiled either: its packages may be fetched only after decision [D4](#d4) |
| When | The JIT waits for the garbage-collector redesign ([#647]). The interpreter stages [V1](#v1)–[V4](#v4) and a one-week probe of Cranelift, [J1](#j1), can start earlier |
| Takes over from | [`VM_OPTIMIZATION_ROADMAP.md`](VM_OPTIMIZATION_ROADMAP.md): its §10 (JIT) and §2 (flat encoding), and the parts of §4 and §5 that [V2](#v2) names |
| Builds on | [`GC_PRD.md`](GC_PRD.md) §11.2, §13, §14 and stage 6, the collector's contract with compiled code. [§7](#7-fit-with-the-gc-plan) says what this plan uses, what it leaves out and what it asks to change |
| Research record | [`PRD/study/jit/`](study/jit/README.md): measurements, prototypes, nine records on prior art and on Patina, four checks of their claims, and three competing designs with two reviews |
| Work items | GitHub issues: the tracking issue [TRACKING], and one issue for each stage when it starts |

**Contents.** [1. Summary](#1-summary) · [2. Owner decisions](#2-owner-decisions) · [3. What there is to
win](#3-what-there-is-to-win) · [4. Prior art and the choice of Cranelift](#4-prior-art-and-the-choice-of-cranelift) ·
[5. Design of the compiled tier](#5-design-of-the-compiled-tier) · [6. Using Cranelift](#6-using-cranelift) · [7. Fit
with the GC plan](#7-fit-with-the-gc-plan) · [8. Testing](#8-testing) · [9. Stages](#9-stages) · [10. Kill criteria and
risks](#10-kill-criteria-and-risks) · [11. Not verified](#11-not-verified) · [12. Documents and
references](#12-documents-and-references)

**Reading paths.** *Owner:* [§1](#1-summary), [§2](#2-owner-decisions), [§9](#9-stages),
[§10](#10-kill-criteria-and-risks). *Implementer:* [§3](#3-what-there-is-to-win) to [§8](#8-testing). *GC stage author:*
[§7](#7-fit-with-the-gc-plan).

**Conventions.** **[P]** marks a measurement of ours on one machine (Apple M4 Pro, macOS 27.2, 2026-12-23), **[S]** a
fact read in source, **[R]** a figure somebody else reported, and **[I]** a prediction or a judgement. "Times as fast"
is the geometric mean over the R7RS benchmark programs, in processor cycles. Effort is in engineer-weeks [I]. It gives
sizes and order, not dates: GC stages 5a–5c were estimated at 35–56 weeks and landed in 17 days.

**Terms.**

| Term | Meaning |
|---|---|
| Body | The code of one procedure. It is the unit that gets compiled |
| Frame; window | A procedure's record on the VM's register stack: five header words, then its registers, which are its window |
| Fragment | A stretch of a body from one entry to the next call. It becomes one Cranelift function, which ends in a jump |
| Exit | Compiled code hands control back to the interpreter and names the bytecode to go on with |
| Helper | A Rust function that compiled code calls. In this plan every helper is of the GC plan's class `Leaf`: it never collects, runs Scheme or blocks |
| Tier | The JIT as a whole: compiled bodies and the code that runs them |
| Faster interpreter | The interpreter after stages [V1](#v1) to [V3](#v3) |
| Write-through | Every bytecode's result goes to its frame slot at once, even if a register also keeps it |
| Poll | The test for a pending collection or interrupt. It shares one compare with the check for room on the stack |
| Root map | For one point in a body, the registers whose values are still needed. The collector reads it |
| Template | Machine code prepared in advance, then copied and filled in at run time. The main alternative to Cranelift |
| Call kernels | Five small programs that do little but call: `fib`, `tak`, `takl`, `ntakl` and `sum` |

## 1. Summary

| Question | Answer | Where |
|---|---|---|
| Does a Cranelift JIT make sense for Patina? | Yes, but last, and only if a trial passes. Over a good interpreter it should make the benchmark suite 1.5–1.7 times as fast, and programs that mostly call about 4 times. Chez, 30 times as fast as today's VM, would still be about six times as fast | [§3](#3-what-there-is-to-win) |
| What comes first? | The interpreter. One added attribute makes today's VM 1.35 times as fast, and compiling `let` in place brings that to 1.58. Both are measured | [§3](#3-what-there-is-to-win), [V1](#v1)–[V4](#v4) |
| How would the JIT work? | Hot procedures become machine code that runs on the VM's own frames. The code never guesses, and it hands everything rare back to the interpreter | [§5](#5-design-of-the-compiled-tier) |
| Why Cranelift, and what speaks against it? | It is written in Rust and has guaranteed tail calls on both processors. But it compiles slowly: 25–50 µs a bytecode in the project nearest to ours. That project and another Scheme in Rust both left it for templates this autumn | [§4](#4-prior-art-and-the-choice-of-cranelift), [§6](#6-using-cranelift) |
| What does the GC work have to change? | Little. The plan's frames suit compiled code. This plan needs less than the contract offers, and asks for seven changes | [§7](#7-fit-with-the-gc-plan) |
| When can it start? | [V1](#v1) now. The probe [J1](#j1) as soon as its download is approved. The trial after GC stages 5e and 5f | [§9](#9-stages) |
| What does it cost? | 11–18 weeks for the interpreter, which stand on their own, then 15–23 for the JIT [I] | [§9](#9-stages) |
| What must the owner decide now? | [D1](#d1), the order; [D3](#d3), register liveness in the bytecode compiler; and the first half of [D4](#d4), fetching Cranelift for the probe. The rest can wait for the stages that need them | [§2](#2-owner-decisions) |

**What each step buys.** Speed relative to today's VM:

| After | Speed | Basis |
|---|---|---|
| [V1](#v1): the dispatch function inlined | 1.35 | measured, 36 programs |
| [V2](#v2): `let` compiled in place | 1.58 | measured, the same programs |
| [V3](#v3): the loop keeps its pointers in local variables | about 2.7 | predicted; only small kernels were run |
| [V4](#v4): a quarter less time outside bytecode | about 3.0 | predicted |
| [J3](#j3): the compiled tier | 4.7–5.1, or 3.8 if its code is twice as dear as our model's | predicted, runs of 1 s with compile time |
| *For scale: Chibi, Gauche, Chez* | *0.6, 2.1, 30* | *measured on the same programs* |

1. **The interpreter is where the time is, and much of it is avoidable.** The median program spends 88% of its time
   there [P]. The dispatch loop calls a function for each bytecode and keeps its program counter in memory, and every
   `let` makes a closure and calls it.
2. **Interpreter work reaches everything; a JIT does not.** It speeds up cold code, short runs, x86-64 macOS and hosts
   that forbid executable memory. The JIT needs all of it too, except [V3](#v3), which competes with it for the same
   gain.
3. **The ceiling is low.** After [V3](#v3) the median program spends 59% of its time in bytecode. Compiled code that
   took no time at all would make it 2.5 times as fast [I]. That is why [V4](#v4) speeds up the other 41%.
4. **So the JIT must earn its place, and it may well fail.** A probe of one week shows what code Cranelift makes for us
   and what compiling costs. A trial of three to four weeks then runs the whole suite. The JIT goes on only if it is at
   least 1.5 times as fast as the interpreter of the day ([D2](#d2)). We predict 1.53–1.70 [I]. Code 1.4 times as dear
   as our model's would miss the mark.
5. **The design trades a few percent of speed for having little that can go wrong.** Frames are always as the
   interpreter would leave them, compiled code never raises, collects or captures, and nothing it assumes can turn false
   while it runs. So there is no deoptimization, no invalidation, no stack map and no unwinding
   ([§5](#5-design-of-the-compiled-tier)).
6. **It must be easy to remove.** The tier is one module of `patina-vm` behind a Cargo feature, and a pull request that
   deletes it leaves the interpreter as it was.
7. **No program is known to be too slow today.** The case for a JIT rests on benchmarks and on what the project learns
   from building one. [D2](#d2) asks which of the two counts.

## 2. Owner decisions

**How to decide.** Change a decision's status here to "Decided YYYY-MM-DD", or write in the alternative chosen. A
decision still proposed when the stage that needs it starts blocks that stage's issue. All eight are **proposed**.

| # | Question | Recommended | Needed by |
|---|---|---|---|
| [D1](#d1) | What comes first, the interpreter or the JIT? | The interpreter | [V2](#v2) |
| [D2](#d2) | What is the JIT for, and what must the trial show? | Speed: 1.5 times over the interpreter of that day | [J2](#j2) |
| [D3](#d3) | Which of Track P's non-goals fall? | Register liveness now; the JIT when the trial has passed | [V2](#v2) |
| [D4](#d4) | May Cranelift be fetched, and may it become a dependency? | Fetch it now for the probe. Depend on it only after a passed trial, on its long-support line | [J1](#j1), [J3](#j3) |
| [D5](#d5) | May release builds stop filling new windows? | Yes, once the root maps have been checked for a month | [J3](#j3) |
| [D6](#d6) | What becomes of GC stage 6? | The probe and the trial replace it, and freeze nothing | GC 5f's closing |
| [D7](#d7) | May the tier ship for arm64 alone? | No. The trial must pass on x86-64 Linux too | [J2](#j2) |
| [D8](#d8) | Is the JIT on by default? | In the `patina` command, after 30 clean nights | [J4](#j4) |

<a id="d1"></a>**D1. What comes first?**

- **(a) The interpreter ([V1](#v1)–[V4](#v4)), then the JIT if a trial passes.** *For:* the gain reaches every program
  and every platform; 1.58 times of it is already measured; each stage stands alone. *Against:* the JIT comes last, and
  looks smaller when it does: about 1.6 times instead of nearly 3.
- **(b) [V1](#v1) and [V2](#v2), then the JIT.** *For:* 6–10 weeks less before the trial. *Against:* cold code, short
  runs and machines without a JIT stay at about 1.6 times today's speed.
- **(c) The JIT on today's VM.** *For:* it starts soonest. *Against:* it would compile a closure call for every `let`,
  and its trial would take the credit for what [V1](#v1) and [V2](#v2) give without it.

**Recommended: (a).** [V1](#v1) is worth doing under any of the three.

<a id="d2"></a>**D2. What is the JIT for, and what must the trial show?** Speed here is over the interpreter of that
day: the mean of the suite, in runs of 1 s, compile time included.

- **(a) Speed, with a low bar: 1.3 times.** *For:* it likely passes. *Against:* the project takes on a code generator
  and executable memory for a gain few users would notice.
- **(b) Speed, with a real bar: 1.5 times, and 1.35 without the five call kernels.** *For:* a real test. We predict
  1.53–1.70, and 1.36–1.53 without the kernels [I]. *Against:* a month of work may end with "no".
- **(c) To learn from it and to show it.** No bar for speed, except that no program gets slower. The limit on its size
  then decides what stays. *For:* Patina exists to be read as well as run, and a small JIT on a readable VM is rare.
  *Against:* the upkeep is the same, and it does not end.

**Recommended: (b),** fixed before the trial so that its result cannot move it.

<a id="d3"></a>**D3. Which of Track P's non-goals fall?** `TRACK_P_PERFORMANCE_PRD.md` §3 defers flat encoding, threaded
dispatch, liveness-based register allocation and the JIT, to keep the VM readable.

- **(a) None.** *For:* the clearest compiler. *Against:* [V2](#v2) is lost, and with it the way to a JIT.
- **(b) Liveness now, and the JIT when the trial has passed.** *For:* it is all this plan needs. The interpreter stays
  one `match` over a Rust `enum` with named fields: in our kernels typed instructions ran as fast as packed words [P].
  *Against:* one more pass in the bytecode compiler.
- **(c) Threaded dispatch too.** *For:* 15–25% fewer cycles in two kernels [P]. *Against:* the loop can no longer be
  read as the VM's specification, or there are two loops to keep in step.

**Recommended: (b).**

<a id="d4"></a>**D4. May Cranelift be fetched, and may it become a dependency?** It brings about 28 new packages and
267,000 lines of Rust, under Apache-2.0 with the LLVM exception, and added 20 s to one project's clean build [R]. Two
facts speak against it. Two Schemes written in Rust used it and left it this autumn, one of them over compile time and
memory ([§4.2](#42-two-schemes-that-left-cranelift)). And five critical security advisories in 2026 concerned its code,
none of which Rust's advisory tools report for these packages [S].

- **(a) No.** *For:* nothing to update or audit. *Against:* no JIT, unless we write our own templates: 4,000–8,000
  lines, mostly `unsafe` [I].
- **(b) In two steps.** Now, it may be fetched outside the repository for [J1](#j1), and later on an unmerged branch for
  [J2](#j2). If the trial passes, `patina-vm` depends on it behind a feature that is off, on the long-support line.
  *For:* nothing is taken on before it has shown its worth; one upgrade a year; today's Rust builds it. *Against:* that
  line, now 0.135, receives fewer fixes, and its checked additions take two or three instructions more than the coming
  0.140's.
- **(c) The same, on the monthly line.** *For:* the best code and every fix. *Against:* an upgrade at least every two
  months, each needing one of the three newest Rust releases. Its current release, 0.139, miscompiles some stores at
  every optimisation level but `none` [S].

**Recommended: (b), at `opt_level=none`.**

<a id="d5"></a>**D5. May release builds stop filling new windows?** Every push now writes a harmless value into each
register that is not an argument (`GC_PRD.md` §11.1). In our model that fill takes nearly half of a compiled call: 10
cycles with it, 5.4 without [P].

- **(a) No.** *For:* memory stays safe even if a root map is wrong. *Against:* the tier gains about a tenth less.
- **(b) Yes, in plain release builds,** once [V2](#v2)'s check has run in every test lane for a month without a finding.
  The check walks each compiled body and proves that every register a root map names was written on every path. *For:*
  the speed. *Against:* a map that is wrong and passes the check would let the collector follow a stale address.

**Recommended: (b).** It extends the ruling of 2026-11-26 on [#714], which already lets a tail call's reused window go
unfilled. Check builds keep the fill.

<a id="d6"></a>**D6. What becomes of GC stage 6?** It is a spike that then freezes an interface for compiled code.

- **(a) Keep it.** *For:* later GC stages can rely on a fixed interface. *Against:* it fixes an interface before its
  only user exists.
- **(b) The probe and the trial take its place, and freeze nothing.** Compiled code and the runtime it calls live in one
  crate and change together. *For:* one piece of work instead of two. *Against:* GC stages 7–9 must run the tier's tests
  when they change something it reads.

**Recommended: (b).** Stage 6 was also to settle three of the GC plan's kill criteria. The probe answers what K6 still
asks before 5f closes. K7 and K11 concern compiled code only, so they lapse if there is none
([§7.4](#74-the-gc-plans-questions-to-its-spike)).

<a id="d7"></a>**D7. May the tier ship for arm64 alone?** GitHub's hosted x86-64 machines cannot count cycles or
instructions, only time.

- **(a) Yes.** x86-64 stays interpreted. *For:* one processor to test and tune. *Against:* most Linux users would get
  nothing from the JIT [I].
- **(b) No. The trial must pass on x86-64 Linux before anything is merged,** by time on hosted machines. *For:* no extra
  cost, and their noise of about 10% cannot hide a gain of 1.5 times [I]. *Against:* later gates of a few percent cannot
  be checked there.
- **(c) No, and on a dedicated machine, bought or rented.** *For:* the same gates on both processors. *Against:* it
  costs money and upkeep.

**Recommended: (b).**

<a id="d8"></a>**D8. Is the JIT on by default?**

- **(a) Never.** *For:* nobody runs compiled code unasked. *Against:* few would ever use it.
- **(b) On in the `patina` command after 30 nights in which every test lane agreed; embedders ask for it.** *For:* users
  get the speed, and a host that runs other people's code never makes executable memory by surprise. *Against:* two
  defaults to explain.
- **(c) On from its first merge.** *For:* the most testing. *Against:* a wrong instruction is a memory-safety hole, and
  users would find it first.

**Recommended: (b).**

## 3. What there is to win

Details, methods and per-program tables: [`measurements.md`](study/jit/measurements.md).

**Where the VM stands [P].** Chez Scheme is 25 times as fast over 40 programs and Gauche 1.9 times over 44; Chibi takes
1.8 times as long as Patina over 41. A call costs the VM about 100 cycles. Chez needs four.

**Cycles per call or loop turn [P].** Only the first column is Patina. The others are models: a small interpreter in
stable Rust with typed instructions, and hand-written C that stands for compiled code. The C follows the VM's frame
rules. It is not Cranelift's output.

| | VM today | Faster interpreter | Compiled, windows filled | Compiled, write-through, no fill | Compiled, no fill |
|---|---|---|---|---|---|
| `fib`, per call | 102 | 33 | 10 | 6.9 | 5.4 |
| `tak`, per call | 119 | 33 | 10 | 8.4 | 5.6 |
| named `let` loop, per turn | 91 | 22 | – | 4.8 | 3.1 |

- **The interpreter gains from its loop, not from denser instructions.** With the program counter and the frame's
  address in local variables, typed instructions of 24 bytes ran as fast as ones of 8, and both at least as fast as
  packed 32-bit words. So [V3](#v3) keeps the instruction type.
- **For compiled code, frame upkeep is the cost.** Filling the window costs as much as everything else in a call.

**What the bytecode looks like [P].**

- **Hot code is small.** In a run of a tenth of a second, the median program enters 12 bodies more than 1,000 times.
  They hold 181 bytecodes together.
- **Calls are close together.** A hot body has two fragments of 7.5 bytecodes each. So the cost of a call decides the
  outcome, and code quality between calls matters less.
- **Callees are easy to find.** Of the closure calls executed, 93% go to a `let`, a local procedure or a global, and 43%
  are a procedure calling itself. No profile is needed to see that.
- **Types are stable.** No arithmetic site saw both fixnums and other numbers in any program.

**What is outside the bytecode [P, I].** After [V3](#v3) it is 41% of the time of an average program: 20% in primitives,
13% in allocation, 7% in other runtime work and 1–2% in collection. The largest shares are float arithmetic in calls to
generic primitives (`sumfp`, `fibfp`), copying continuations (`ctak`) and `length` (`destruc`), which hashes every pair
to find cycles: 117 cycles an element, where an interpreted loop takes 79.

**What compile time does [I].** Speed over the faster interpreter for the design of
[§5](#5-design-of-the-compiled-tier), by the length of the run. Compiling costs 25 µs a bytecode, and time outside the
bytecode is as today:

| | 0.03 s | 0.1 s | 0.3 s | 1 s | 10 s |
|---|---|---|---|---|---|
| Compiling stops the program; a body waits for 6,000 entries for each of its bytecodes | 1.31 | 1.43 | 1.53 | 1.62 | 1.71 |
| The same, with calls and additions dearer than the model's | 1.28 | 1.37 | 1.45 | 1.53 | 1.59 |
| A second thread compiles; a body waits for 1,000 entries | 1.61 | 1.68 | 1.71 | 1.73 | 1.73 |
| Templates instead of Cranelift: 0.3 µs a bytecode, code 1.18 times slower | 1.59 | 1.61 | 1.62 | 1.62 | 1.62 |

- **A low entry count is wrong for Cranelift.** A hot body repays its compile after 29,000–56,000 entries. At a
  threshold of 1,000 without a second thread, `compiler` would run 2.7 times slower than interpreted in a run of 0.1 s.
- **With a second thread, Cranelift matches or beats templates at every length.** Without one, templates win in runs of
  less than a second.
- **Code quality matters more than compile speed.** At 50 µs a bytecode the tier loses 2–3% in runs of 1 s. Code twice
  as dear as the model's leaves a gain of only 1.24 times.

## 4. Prior art and the choice of Cranelift

### 4.1 What first tiers gain elsewhere

| System | Its first compiled tier, over its own interpreter [R] | Lesson for us |
|---|---|---|
| Guile 3 | 2.8 times; 2.1 against its previous interpreter | The nearest relative: Scheme, VM frames, no type profile. One person wrote nearly all of it |
| Hermes | 1.8 times; 1.45 on a Scheme program compiled to JavaScript | Translates one bytecode at a time onto the interpreter's frames, as we would. 108 places where a frame slot could be out of date had to be found |
| V8 Sparkplug | 1.4 times | Keeping the interpreter's frame makes entry and exit trivial |
| LuaJIT Remake | 1.65 times | A fast interpreter first, then a tier measured against it |
| CPython | 1.0–1.1 times | Leaves type checks and helper calls in place. Its removal was decided on 2026-12-15 |

The median of eight production systems is about 1.6 times ([`dynamic-jits.md`](study/jit/research/dynamic-jits.md)).
None of the eight uses a general code generator for its first tier. Our prediction of 1.53–1.70 sits around that median,
so it assumes ordinary work and no better.

**Taken from them:** the interpreter's own frame in both tiers; one tier with no type profile; a compile budget from the
first day; a cap on code, and "stop compiling" as the answer when it is reached. **Not taken:** inline caches, tracing,
on-stack replacement, a second tier. Each brings invalidation or deoptimization, and an optimising tier costs about ten
times as much as a first one.

### 4.2 Two Schemes that left Cranelift

| | Teramim, which runs Guile's Scheme on a register VM | CapyScheme |
|---|---|---|
| Its use of Cranelift | A tier merged 2026-12-07, with frames on the VM's own stack, as here | An ahead-of-time back end, deleted 2026-10-17 |
| Now | Templates, since 2026-12-20 | A bytecode compiler, and templates since 2026-10-18 |
| What it reports [R] | Over 79 programs the templates' code is 1.18 times slower, but peak memory falls to 0.76. Compiling its largest program takes 25 ms instead of 3,075 | The new version is 1.3 times as fast on the R7RS programs. Loop-heavy arithmetic was faster under Cranelift |

**What follows for us.** Teramim compiled a body after about 1,000 calls, on two extra threads, and `compiler` still
spent three seconds of processor time on it. This design waits for 6,000 entries for each bytecode, so it compiles far
less: 4 ms in a 1 s run of the median program [I]. Whether that is enough is what [J1](#j1) and [J2](#j2) must show, and
templates are the way out if it is not. CapyScheme's comparison is between two versions of a system, not two code
generators.

### 4.3 What Cranelift gives, and what we must supply

| Need | Cranelift [S] | Consequence |
|---|---|---|
| Calls that do not deepen the native stack | The `Tail` calling convention, whose `return_call_indirect` is always a jump, on both processors | Fragments join by tail calls. Six arguments travel in registers |
| Cheap entry and exit of a fragment | No native frame on arm64 for a fragment without an ordinary call; on x86-64 always four instructions | x86-64 gains less |
| No cost for rare paths | One ordinary call anywhere in a function, even on a path never taken, puts a frame on every path | Rare paths leave the fragment instead of calling ([§5.10](#510-exits-errors-and-continuations)) |
| Overflow and tag tests | Plain instructions. An addition with an overflow branch takes four instructions on arm64 until 0.140, and more than two on x86-64 until 0.138 | Acceptable at first |
| Code in our own memory | Compiled bytes need no patching if every call goes through an address in a register | We copy the bytes ourselves ([§6](#6-using-cranelift)) |
| The collector's roots | Stack maps, which we do not need | Values live in the VM's frames ([§5.3](#53-frames-and-values)) |
| Fast compilation | 25–50 µs a bytecode in the nearest project, 7–25 in two others [R] | Compile little, late, and later on a second thread ([§5.9](#59-when-to-compile)) |
| Inline caches, side exits, deoptimization | Nothing | The design needs none |

### 4.4 The alternatives

| Alternative | For | Against | Verdict |
|---|---|---|---|
| Stop after the interpreter | No dependency, no executable memory | Leaves about 1.6 times on the table | The result if the trial fails |
| Our own templates | Compiles about 100 times faster; less memory | 4,000–8,000 lines, mostly `unsafe`, for each processor in part; code about 1.18 times slower [R] | The fallback if Cranelift is too slow to compile |
| LLVM, GCC | The best code | A C++ toolchain; 11 and 46 times Cranelift's compile time in one database's comparison [R] | No |
| Small generators in C (MIR, PHP's IR) | Fast to compile | A C dependency with few maintainers | No |
| Compile Scheme ahead of time | No warm-up | Another project: it needs a linker and does not help `eval` | Not this plan |

Only the translator names Cranelift, about a third of the tier's code, so a switch to templates would keep the rest.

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
- **There is one direction of dependency.** The interpreter knows two things about compiled code: a code descriptor's
  entry address, and a nonzero return address in a frame.

### 5.2 From bytecode to fragments

A body is cut after each call that is not a tail call. `fib` has three fragments, at bytecodes 0, 7 and 10 (3 and 12
cannot be reached and are left out):

```text
 0  LtImm       r2 ← r0 < 2            fragment 1: entered by a call
 1  JumpUnless  r2 → 4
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
sketch, not generated code; the study's [C model](study/jit/probes/model/model.c) has the same shape and was measured.

```text
     fp.code, fp.closure, fp.registers ← fib's descriptor, clo, 13
     if the program has redefined < or − → exit(pc 0)       one bit test for the whole fragment
 0   n ← fp.r0 ;  if n is not a fixnum → exit(pc 0)
     t ← n < 2 ;  fp.r2 ← t as a boolean
 1   if not t, go to 4
 2   k ← fp.ret ;  if k = 0 → exit(pc 2) ;  jump k(fp, n)
 4   f ← the global's value ;  if unbound → exit(pc 4) ;  fp.r6 ← f
 5   a ← n − 1 ;  if it overflows → exit(pc 5) ;  fp.r7 ← a
 6   if f is not a procedure of one argument → exit(pc 6)
     new ← fp + size(fib)
     if new + size(f's frame) ≥ vm.limit → exit(pc 6)       room on the stack, and the poll
     fp.pc ← 7                                              what the interpreter would write
     new.ret, new.caller, new.result, new.r0 ← fragment 2, size(fib), r5, a
     jump f.code.entry(new, f)
```

The translator is a function from plain data to plain data. It takes a copy of the body, its root maps and the addresses
it may embed, and answers machine code, the entry offsets of the fragments and a table for debugging. So it holds no
heap reference and no `unsafe` code, and it can run on another thread later without a change.

Of the 45 opcodes the bytecode compiler emits today, 33 translate to inline code, four call a helper (`MakeClosure`,
`AllocCell` and the two primitive calls), and eight always exit: `StoreGlobal`, `Define`, `PushWind`, `PopWind`,
`Apply`, `TailApply` and the two `CallWithValues`. **An opcode the translator does not know is an exit,** so the tier
can grow one opcode at a time and every program runs from the first day.

### 5.3 Frames and values

- **A compiled procedure runs on the interpreter's frame, unchanged:** return address, link, code, program counter with
  result register, closure, registers. Every value in it is tagged.
- **Every result is written to its slot at once.** Later reads in the same fragment use the register that still holds
  it. So at each bytecode boundary the frame is exactly what the interpreter would have left, and an exit needs only a
  program counter. In our model this costs 1.6 cycles a call in `fib` and 2.8 in `tak`; over the suite, about 6% [I].
- **Nothing else is kept across a call, a poll or an exit.** A collector that moves objects (GC stage 8) needs nothing
  more from the tier.
- **The descriptor gains two words:** `entry`, the address to jump to, and `shape`, the argument count and the frame's
  size. An uncompiled body's `entry` is a stub that finishes the header and exits, so no caller has to test for it.

### 5.4 Calls, returns and tail calls

- **Call.** Test the procedure tag, load the descriptor, compare the argument count, and compare the end of the new
  frame with the stack limit. If any test fails, exit at this bytecode. Nothing has been written yet, so the interpreter
  simply makes the call. Otherwise store the program counter to resume at, write the new frame's header and arguments,
  and jump to `entry`.
- **The limit is also the poll.** An event such as a pending collection sets the limit to zero. The call then exits, the
  interpreter polls or collects, and enters the callee's compiled code itself. This matters for testing: under a
  collector that has the next collection pending at every poll, compiled code still runs.
- **Return.** Load the frame's return address. If it is zero, exit, and the interpreter's `Return` does what it does
  today. Otherwise jump there with the value. The fragment that receives it subtracts its own frame's size to get back
  to its frame.
- **Tail call.** Make the same tests, then write the arguments, the code, the closure and the register count over the
  current frame, and jump.

**Only a compiled call writes a nonzero return address.** Every frame that Rust pushes has zero there today [S]. Those
are the frames whose return has more to do than jump: end a nested loop, close a prompt, or drop an exception handler.
So all of them return through the interpreter, and compiled returns need no test for these duties. Continuations keep
zero in the frames they copy, which the GC plan already requires, and those frames must go on holding zero once they are
resumed ([§7.3](#73-what-it-asks-to-change)). Marking such frames instead would take eight rules
([`source.md`](study/jit/checks/source.md), D4).

**Returns by a jump, not a native return.** The processor predicts native returns from a stack of its own and jumps from
history. The two cost the same in our kernels: 5.4 cycles against 5.5 for `fib`. When a procedure returns to 64 places
in random order, the jump costs 16–20 cycles more [P]. Guile changed to paired calls for this reason in 2019. Cranelift
can express a native return only together with a native frame, and those bring back the unwinding this design avoids.

### 5.5 Loops

A loop in Scheme is a procedure that tail-calls itself. [V2](#v2) removes the box around such a procedure, so that a
call to it can be seen to reach the frame's own code. In the body's first fragment it compiles to a poll and a jump
back: 4.8 cycles a turn in the model, and 2.7 with the callee known. From a later fragment it is a tail call. The
bytecode needs no backward jump for this. A running loop gets into compiled code at its next turn, because each turn
passes the procedure's entry.

### 5.6 Globals, primitives and redefinition

- **Globals.** The record that stands for a global never moves, so its address is a constant in the code; two loads and
  a test for "unbound" follow. GC row C would make it one load. The tier does not need row C.
- **Inlined primitives.** Fifteen primitives have opcodes of their own, such as `car` and `+`. A program may redefine
  any of them. One word in the VM's state holds a bit for each, set for good when that happens. A fragment tests the
  bits it relies on once, at its start. That is enough: a name is only redefined by bytecodes that exit, so it cannot
  happen inside a fragment. A body that fails the test is interpreted from then on.
- **Other primitives.** 281 of the 345 can neither block nor call back into the program [P]. They go through one helper.
  The others exit. Each primitive must state its class; today's classification calls all 323 with the common signature
  `Leaf`, `read-char` included, so it cannot be used as it is.

### 5.7 Arithmetic and floats

- **Fixnum arithmetic is inline,** with overflow and tag tests. An overflow, a bignum or a wrong type exits. A helper
  would serve these cases too, but a call on a rare path puts a native frame on the common one
  ([§4.3](#43-what-cranelift-gives-and-what-we-must-supply)).
- **Float arithmetic is inline as well, on the encoding that GC stage 5f settles.** That is why the trial waits for 5f.
  If 5f keeps self-tagged floats, compiled code should carry the decoded number in a register beside the tagged word.
  The model shows why: translated one operation at a time, self-tagged floats run at 0.6–1.1 times the speed of boxed
  ones, because each result crosses between float and general registers twice. With the decoded number carried they run
  3.3–6.1 times as fast as boxed ones [P]. No type profile is needed, since decoding a word that is not a float is
  harmless as long as the word is tested before the number is used.
- **If 5f goes back to boxes,** every float result needs an allocation. Then floats stay in helpers at first, and float
  code gains little.

### 5.8 Allocation and stores

- **`cons` is inline** once GC 5e lets compiled code read the allocation pointer. When the buffer is full, exit.
- **Closures and cells use helpers** at first. They live in a second buffer that compiled code cannot reach yet
  ([§7.3](#73-what-it-asks-to-change)). [V2](#v2) removes many of the closures. What is left is the first thing to
  improve.
- **Stores into the heap are inline while the heap has no write barrier.** On a heap with one they go through a helper,
  so GC stage 7 can land without touching the tier. An inline barrier can follow.

### 5.9 When to compile

- **Each body counts its entries down** from 6,000 for each bytecode it has (`fib`: 78,000), at about three instructions
  a call. At zero it is compiled and entered at once. In the simulation no program then runs more than 1% slower than
  interpreted, even in a run of 0.03 s [I].
- **Compiling runs on the program's own thread at first:** 4 ms of a 1 s run in the median program and 36 ms at most
  [I]. [J4](#j4) moves it to a second thread, which allows a threshold of 1,000 entries.
- **Limits.** A body over 500 bytecodes stays interpreted; the largest hot one we saw has 302. Code stops growing at 8
  MiB a heap, and then nothing new is compiled.
- **A body whose guesses fail goes back.** If more than one entry in ten ends at a failed type test, its `entry` becomes
  the stub again, for good. The code stays, because nothing in it has become wrong.

### 5.10 Exits, errors and continuations

- **There are two kinds of exit.** *Go on at this bytecode* is the common one: the interpreter runs the bytecode again
  and raises today's error with today's source location. That is safe because each inline opcode makes all its tests
  before it changes anything. *Raise* is for an error from a helper, which may have had effects: the helper leaves the
  error in the VM's state and the loop raises it.
- **After an exit the interpreter goes on** until the next call, self tail call or return that leads into compiled code.
- **So no collection, error, capture or nested loop ever finds compiled code on the native stack.** A Rust panic must
  not cross compiled code either: a helper catches it, exits, and the loop raises it again.
- **Debugging, tracing and the deterministic scheduler** for threads run interpreted.

### 5.11 Code memory

A heap maps chunks of 64 KiB as it needs them, with ordinary page protection (`mprotect`). A chunk is writable only
while the interpreter copies a finished body into it, and executable the rest of the time. That is possible because the
interpreter compiles only when no compiled code of that heap is running. A body holds its chunk until the GC releases
the code's unit, and a chunk is unmapped with its last body. Bodies are never replaced, so nothing has to wait for old
code to finish.

The GC plan proposes more: one `MAP_JIT` reservation, slabs, epochs and a cap (its decision 20, still open). That works
inside a hardened macOS app, where `mprotect` does not. But GitHub's hosted Macs do not enforce its protection [S], so
only a real Mac could test it. [J3](#j3) proposes the change to decision 20 when it starts.

### 5.12 Module, switches and tools

- **One module,** `crates/patina-vm/src/jit/`, behind the Cargo feature `jit`: the translator (Cranelift, no `unsafe`),
  the code memory, the entry function, and the helpers. `unsafe` stays in the four crates that have it today. Expected
  size 2,000–3,500 lines [I].
- **Three ways to switch it off:** build without the feature, `PATINA_JIT=off`, and an interpreter setting for
  embedders.
- **Platforms.** arm64 on macOS and Linux, and x86-64 Linux. x86-64 macOS stays interpreted, since Apple is retiring it.
  Where the system refuses executable memory, the program runs interpreted and `(jit-stats)` says so.
- **To see what it does:** `patina --dump` marks fragments and exits, a build with Cranelift's disassembler prints the
  machine code beside the bytecode, and `(jit-stats)` counts bodies, bytes, compile time and exits by reason. On Linux
  it writes the map file that `perf` reads.

## 6. Using Cranelift

What an implementer needs from its documentation and source, read at the versions named in
[`cranelift.md`](study/jit/checks/cranelift.md) [S].

**Three packages.** `cranelift-codegen` compiles one function of Cranelift's intermediate form (CLIF) to bytes.
`cranelift-frontend` builds that form from mutable variables. `cranelift-native` describes the processor the program
runs on. `cranelift-jit` is not used: it can free only a whole module at once, and it does not know `MAP_JIT`.

**The steps.**

1. **Once for a heap:** build a `TargetIsa` from the settings below and `cranelift-native`'s description. Compile the
   entry function: it has the platform's C convention, calls a fragment, and passes its two results back to Rust.
2. **For each fragment:** create a function with the one signature all fragments share, in the `Tail` convention: `(vm,
   fp, word) → (exit, fp)`. The word is the procedure when a call enters and the result when a return does. Declare a
   variable for each register the fragment reads or writes, translate opcode by opcode, and mark the exit blocks cold.
3. **Embed addresses as constants,** and call helpers through them. Then the code needs no relocation. The translator
   checks that the list is empty.
4. **Compile** with a `Context` that is reused from fragment to fragment, and dropped after an unusually large body.
5. **Install:** copy the bytes into a chunk at the alignment the compiler asks for, make it executable, and clean the
   caches. On arm64 the host must do that itself: clean the data cache, then invalidate the instruction cache.
6. **On failure,** keep the body interpreted and count it. Compiling answers an error, and it may also panic, so the
   call runs under `catch_unwind`.

**Settings.**

| Setting | Value | Why |
|---|---|---|
| `opt_level` | `none` | Our fragments are short, and this skips the passes behind both known wrong-code bugs of 0.139 |
| `preserve_frame_pointers` | on for x86-64, off for arm64 | x86-64 tail calls assert it. On arm64 it would give every fragment a frame |
| `enable_verifier` | on in test lanes, off otherwise | It is on by default, and costs 16–27% of compile time [R] |
| `regalloc_checker` | on in one test lane | It checks the register allocator's work |
| `unwind_info` | off | On by default. Nothing unwinds through a fragment |
| `enable_probestack`, `is_pic`, `enable_pinned_reg` | off | Fragments have no large frames, and the VM's state travels as an argument. Cranelift's own fuzzer never tests the pinned register |

**Versions.**

| Line | Release | For us |
|---|---|---|
| Long support | 0.135, with fixes until August 2028. The next is 0.147, in August 2027 | What [J3](#j3) would depend on |
| Newest that Rust 1.97.1 builds | 0.138.2 | Short overflow checks on x86-64. The probe compares it with 0.135 |
| Newest | 0.139.1, needs Rust 1.98 | Two known wrong-code bugs, at every level but `none` |
| Next | 0.140, due 2027-01-20 | Short overflow checks on arm64 too |

**Upkeep.** Pin the exact version. Once a year, move to the next long-support release: one comparable project changed
about 250 lines over twelve upgrades [R]. Cranelift calls its interface unstable, and use outside Wasmtime is in its
lowest support tier. Security advisories are filed against Wasmtime, not against these packages, so `cargo audit` stays
silent; someone has to read [Wasmtime's list](https://github.com/bytecodealliance/wasmtime/security/advisories) once a
month.

## 7. Fit with the GC plan

### 7.1 What it uses as planned

Tagged values in the one register stack; root maps by program counter, which only the bytecode compiler makes; `(code,
pc)` as the point to resume at; no return address in a continuation's copies; allocation that never collects; one poll
word; attributes fixed for a heap's life (GC decision 25); the rules for addresses that code may embed (immortal, the
body's own descriptor, or non-moving and held by the unit); no unwinding through fragments.

### 7.2 What it leaves out

The contract also describes `Transfer` helpers, `WATCHED` guards with invalidation, inline caches, a pinned register for
the VM's state, resume tables and code freed by epoch. This tier needs none of them: what a `Transfer` helper would do,
an exit does. The contract stays right for a later tier.

### 7.3 What it asks to change

1. **Windows need not be filled** in plain release builds ([D5](#d5)); `GC_PRD.md` §11.1, invariant 1.
2. **The probe and the trial replace stage 6** ([D6](#d6)).
3. **A zero return address stays zero.** The plan rebuilds return addresses when a continuation is resumed (§13), and
   when a return passes the marker that stage 7 leaves in the stack (§11.1). Here zero means that the interpreter has to
   finish the frame. A rebuilt address would skip that, and an exception handler would stay installed.
4. **The stack limit is the lower of two ends:** the stack's own, and that of the memory granted so far. Today only the
   first is in the word that compiled code can test. A deep compiled recursion could then lose live frames when a
   collection gives pages back ([`source.md`](study/jit/checks/source.md), D1).
5. **Two rules that both tiers must share.** The poll tests "at or above the limit", as the VM does; §12 says "above".
   And a tail call to code with fewer registers records the smaller number, because a compiled call places the next
   frame right after its own registers.
6. **Three pieces of work that no GC issue lists yet,** all for [#1057]: the heap must report how to allocate by bumping
   a pointer, where it now reports `ARENA`; counting allocations by kind must leave the allocation path; and the second
   allocation buffer must be where compiled code can read it.
7. **Code memory becomes smaller** ([§5.11](#511-code-memory)); GC decision 20. [J3](#j3) proposes it.

Smaller corrections to its text are listed in [§12](#12-documents-and-references).

### 7.4 The GC plan's questions to its spike

| | Question | First answer, from the C model [P] | Who settles it |
|---|---|---|---|
| K6 | Do self-tagged floats make compiled float code at least 1.3 times as fast? | 3.3–6.1 times, but only if the compiler carries the decoded number; 0.6–1.1 times otherwise | [J1](#j1), with Cranelift, before 5f.6 gives its verdict. Without a probe, 5f decides from the interpreter's own gain and this model |
| K7 | Does a call through two loads cost over 3% more than through one? | No measurable cost | [J1](#j1). Only compiled code asks |
| K11 | Are fragments over 8% slower than native calls and returns? | No: 5.4 against 5.5 cycles in `fib`, 5.6 against 6.0 in `tak`. Random return targets cost more ([§5.4](#54-calls-returns-and-tail-calls)) | [J1](#j1), with a kernel of 64 return places. Only compiled code asks |

### 7.5 Order

| This plan | Waits for | Because | Does not wait for |
|---|---|---|---|
| [V1](#v1) | – | One attribute and one function. It moves every later baseline, so criterion K9 must compare builds that both have it, or neither | anything |
| [V2](#v2) | – | Best before 5e.4, which resets the collection counts that tests pin. If 5f.2 comes first, after that: it edits the same compiler pass | 5d |
| [V3](#v3) | 5e.2, 5f.2 | They edit the same instructions, and 5e.2 removes the borrow checks inside them. Never beside 5f.3, which must land alone | 5g, row C |
| [V4](#v4) | – | Profile first. Allocation belongs to 5e, continuation copies to 5d.6, floats to 5f.2 | – |
| [J1](#j1) | – | It runs outside the repository. K6 needs its answer before 5f.6 | anything |
| [J2](#j2) | [V2](#v2), [V3](#v3), 5e, 5f | Exact root maps; a fair baseline; inline allocation; the float encoding | 5g, row C, stages 7–9 |
| [J3](#j3) | GC decisions 20 and 25 | Code memory; fixed attributes | row C, stages 7–9 |

**Later GC stages.** Stage 7 (generations) finds stores in helpers. Stage 8 (moving) needs the tier to load constants
that can move from the descriptor, never to embed them; it does so from the start. Threads need the poll the tier
already has.

## 8. Testing

A wrong instruction here is a memory-safety hole, because heap words are raw addresses. The tier therefore reuses every
test there is, and adds ways to force its rare paths.

| Instrument | What it finds |
|---|---|
| **`PATINA_JIT=eager`:** compile every body at its first entry, then run every suite: chibi's 1,226 tests, the control-flow matrix, Larceny, the GC stress and zeal lanes | Most wrong translations, on tests that exist already |
| **A count of compiled entries,** with a floor in each lane | A lane that passes because nothing ran compiled |
| **`PATINA_JIT_EXIT=n`:** exit at every nth test as if it had failed | Wrong resume points and stale slots |
| **`PATINA_JIT_STOP=n`:** compile only the first n bodies | Narrows a failure to one body by halving |
| **Check builds:** helpers validate each heap address and trap on a retired register. Compiled loads mask the stamp that these builds keep in an address's top bits | Root map errors, stale references |
| **The map check of [V2](#v2),** on every body compiled to bytecode | A register that a map names but some path never wrote |
| **A program generator,** nightly, with the shapes [#587] asks for: tree-walker, interpreter and eager mode must agree | What nobody thought to test |
| **Cranelift's verifier and register-allocation checker,** in test lanes only | Malformed input to Cranelift, and its own errors |
| **Pinned instruction counts** for ten small procedures | Silent loss of code quality |

**Lanes.** Eager mode on arm64 macOS and on arm64 and x86-64 Linux; a build without the feature; an exit lane at n = 7
beside GC stress. That adds about 60 job-minutes to the 116 of a full CI run today [I]. Before the default changes
([D8](#d8)), 30 nights without a difference.

## 9. Stages

Each stage has its own issue and can be the last one. Gates are geometric means in cycles over the study's 36 programs,
on an arm64 Mac, in ten interleaved rounds. No stage may make start-up (9–41 ms today) or the loading of a library more
than 2% slower in instructions.

**The interpreter.** Each stage pays on its own, with or without a JIT.

| # | Stage | Weeks | Gate | Waits for |
|---|---|---|---|---|
| <a id="v1"></a>**V1** | **Quick wins.** Inline `dispatch_one_instruction`, one attribute. Find cycles in `length` and `list?` without a hash set. Bring the study's A/B script into `scripts/`. Fix [#1200] and [#1201], because later stages are tested against the interpreter | 0.5–1 | At least 1.3 times today; suites unchanged | the owner's word |
| <a id="v2"></a>**V2** | **The bytecode compiler.** Root maps from real liveness, with a check on every body. Then `let` in place. No box for a local procedure that is bound once. The rules 4 and 5 of [§7.3](#73-what-it-asks-to-change). An instruction that can run Scheme before it has written its result leaves a harmless value there first | 4–7 | At least 1.5 times today; stress and zeal lanes green | [D1](#d1), [D3](#d3) |
| <a id="v3"></a>**V3** | **The loop.** Program counter, frame address and code address in local variables. Each frequent instruction does its work in its arm, without a call or a `Result`. The instruction type stays, and shrinks only where a measurement asks for it | 3–5 | At least 1.3 times [V2](#v2), and still one readable `match`; else it is dropped | GC 5e.2, 5f.2 |
| <a id="v4"></a>**V4** | **Runtime operations,** from profiles. Primitive calls whose argument count is checked once, at load, and whose arguments are read from the frame. Then what the profiles of the slowest programs name. Allocation, continuation copies and floats are the GC plan's own work | 3–5 | A quarter less time outside bytecode in the median program | – |

**The JIT.**

| # | Stage | Weeks | Gate | Waits for |
|---|---|---|---|---|
| <a id="j1"></a>**J1** | **The probe,** outside the repository, in one week. The C model's kernels built through Cranelift 0.135 and 0.138 on both processors: `fib`, `tak`, the loop, 64 return places, and floats in the three forms of [§5.7](#57-arithmetic-and-floats). And the time and memory it takes to compile the suite's hot bodies | 1 | [JK1](#jk1) | [D4](#d4), first half |
| <a id="j2"></a>**J2** | **The trial,** on a branch that is not merged. In order: the cost of entering and leaving; all 33 inline opcodes; the suite, on arm64 and x86-64. It compares windows filled or not, and each result stored at once or at calls | 3–4 | [D2](#d2), on both processors ([D7](#d7)); [JK3](#jk3), [JK4](#jk4) | [V2](#v2), [V3](#v3), GC 5e and 5f, [D2](#d2) |
| <a id="j3"></a>**J3** | **The tier, merged and off by default,** behind the feature: code memory, helpers with checked classes, switches, statistics, test lanes, a document for readers | 8–12 | Eager lanes green; within 10% of the trial's gain; [JK5](#jk5), [JK6](#jk6) | a passed trial, [D4](#d4), [D5](#d5), GC decisions 20 and 25 |
| <a id="j4"></a>**J4** | **On by default.** A compile thread. Tuning on x86-64 | 3–6 | 30 clean nights; no program over 3% slower than interpreted | [D8](#d8) |
| <a id="j5"></a>**J5** | **Later, each with its own decision:** inlining and loops without calls, in the bytecode compiler, so both tiers gain; one-load globals (GC row C); an inline barrier | not priced | – | measurements from [J4](#j4) |

**Total [I]:** 11–18 weeks for the interpreter and 15–23 for the JIT. Weeks have been a poor guide in this project, so
the limits in [§10](#10-kill-criteria-and-risks) count lines and results instead.

**If the JIT is refused** at [J1](#j1) or [J2](#j2), the project keeps an interpreter about three times as fast as
today's, checked root maps, the measuring scripts, and no new dependency. The interpreter can then run loops as backward
jumps in the bytecode, which this design leaves out because compiled code does not need them.

**What can start now.** [V1](#v1), and [J1](#j1) once the download is approved. A week spent on anything else here is a
week the GC plan waits.

## 10. Kill criteria and risks

| # | If | Then |
|---|---|---|
| <a id="jk1"></a>JK1 | in the probe, the kernels take over 1.5 times the C model's cycles, or the hot bodies over 100 µs a bytecode to compile | no trial with Cranelift. Put templates, or no JIT, to the owner |
| <a id="jk2"></a>JK2 | the trial misses [D2](#d2)'s number on either processor | stop. Keep [V1](#v1)–[V4](#v4), and record the result in the tracking issue |
| <a id="jk3"></a>JK3 | a program stays over 3% slower than interpreted, in runs of 0.1 s or 1 s, after one round of repair | stop |
| <a id="jk4"></a>JK4 | the trial would pass without its compile time, or it adds over a quarter to a program's peak memory | stop, and put the templates of [§4.4](#44-the-alternatives) to the owner as a decision of its own |
| <a id="jk5"></a>JK5 | [J3](#j3) passes 3,500 lines, tests not counted | stop and re-plan with the owner before going on |
| <a id="jk6"></a>JK6 | the feature, built in but switched off, costs the interpreter over 1% in instructions | fix it before merging |
| <a id="jk7"></a>JK7 | a second wrong answer turns up within 90 days of the default changing | off by default again. A third: remove the tier |
| <a id="jk8"></a>JK8 | a Cranelift upgrade takes over a week, or a miscompile on our targets stays unfixed for 30 days | off by default until it is resolved |

**Risks.**

- **Our model flatters Cranelift.** clang compiled it, its branches are predictable, and it leaves out the checks for
  redefined primitives and two or three instructions a call. At twice the cost the tier gains only 1.24 times. The probe
  settles this first, because everything else depends on it.
- **Exits may be frequent.** A loop that calls a cold or uncompiled procedure pays an exit and an entry each time.
  Nobody has measured their cost. It is the trial's first measurement.
- **The loop may give less than the model says.** Only small kernels back [V3](#v3)'s number, and real instructions
  carry checks that the model does not.
- **Root maps carry more weight** once windows are not filled ([D5](#d5)). The prototype of `let` in place returned
  wrong values after a collection, because today's maps come from register ranges instead of liveness. And today's maps
  list an instruction's result register before the result is there. So liveness comes first in [V2](#v2), and the
  harmless value with it.
- **Two sessions in one code base.** [V2](#v2) and [V3](#v3) touch files that GC 5e and 5f touch. [§7.5](#75-order)
  gives the order.

## 11. Not verified

- No Cranelift output: its speed, size, compile time and memory here are other projects' figures.
- Nothing on x86-64 or Linux.
- The faster interpreter ran three kernels, not whole programs.
- The two measured interpreter changes were throwaway prototypes. Both passed the R7RS suite (1,226 of 1,226), also with
  a collection every 64 allocations. With the first alone, a debug build also passed the VM crate's 191 tests and the
  900 integration tests that are not ignored. The other suites did not run on them.
- Predictions add up assumed costs for each opcode.
- The lost frames that rule 4 of [§7.3](#73-what-it-asks-to-change) prevents were found by reading the code. The case
  cannot be run before compiled calls exist.

## 12. Documents and references

**Changed with this file:** [`AGENTS.md`](../AGENTS.md) (its list of planning documents), [`PRD/README.md`](README.md),
[`PRD/study/README.md`](study/README.md), [`VM_OPTIMIZATION_ROADMAP.md`](VM_OPTIMIZATION_ROADMAP.md) §2, §4, §5 and §10,
and the sentence in [`GC_PRD.md`](GC_PRD.md) §1 that said no JIT PRD exists.

**To change when a decision is made:** `TRACK_P_PERFORMANCE_PRD.md` §3 ([D3](#d3)); `GC_PRD.md` stage 6 ([D6](#d6)),
§11.1 ([D5](#d5)) and decision 20 ([J3](#j3)); `docs/VM_DECISIONS.md`, `docs/VM_COMPILER.md`, `docs/VM_ISA.md` and
`docs/VM_RUNTIME.md` with [V2](#v2), [V3](#v3) and [J3](#j3); `docs/TEST_ORGANIZATION.md` with the new lanes. [J3](#j3)
would add one document for readers, `docs/VM_JIT.md`, if the owner agrees then.

**Corrections `GC_PRD.md` could take** at its next edit: §11.2 still calls decision 8 proposed (line 973); §12's
compiled poll tests "above the limit" where the VM tests "at or above" (line 1221); §6 gives the descriptor's header as
48 bytes, and it is 56 as built (line 456); on x86-64 every fragment sets up a native frame, which §11.2 does not say.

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
[#714]: https://github.com/avalonalex/patina/issues/714
[#1057]: https://github.com/avalonalex/patina/issues/1057
[#1200]: https://github.com/avalonalex/patina/issues/1200
[#1201]: https://github.com/avalonalex/patina/issues/1201
