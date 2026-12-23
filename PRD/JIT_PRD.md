# A faster interpreter, then a Cranelift JIT: design and plan

| | |
|---|---|
| Date | 2026-12-23, repository `main` at `a8469135`. Line numbers quoted from other files are that revision's |
| Status | **Proposed.** Every decision in [§2](#2-owner-decisions) is open, and nothing here is built. No Cranelift code has been compiled either: its packages may be fetched only after decision [D4](#d4) |
| When | The compiled tier waits for the garbage-collector redesign ([#647]). Stages [J0](#j0) and [J1](#j1) improve the interpreter and can start earlier |
| Takes over from | [`VM_OPTIMIZATION_ROADMAP.md`](VM_OPTIMIZATION_ROADMAP.md): its §10 (JIT) and §2 (flat encoding), and the parts of §4 and §5 that [J1](#j1) names |
| Builds on | [`GC_PRD.md`](GC_PRD.md) §11.2, §13, §14 and stage 6, the collector's contract with compiled code. [§6](#6-fit-with-the-gc-plan) says what this plan uses, what it leaves out and what it asks to change |
| Research record | [`PRD/study/jit/`](study/jit/README.md): measurements, prototypes, nine records on prior art and on Patina, four checks of their claims, and three competing designs with their reviews |
| Work items | GitHub issues: the tracking issue [TRACKING], and one issue for each stage when it starts |

**Contents.** [1. Summary](#1-summary) · [2. Owner decisions](#2-owner-decisions) ·
[3. What there is to win](#3-what-there-is-to-win) · [4. Prior art and the choice of Cranelift](#4-prior-art-and-the-choice-of-cranelift) ·
[5. Design of the compiled tier](#5-design-of-the-compiled-tier) · [6. Fit with the GC plan](#6-fit-with-the-gc-plan) ·
[7. Testing](#7-testing) · [8. Stages](#8-stages) · [9. Kill criteria and risks](#9-kill-criteria-and-risks) ·
[10. Not verified](#10-not-verified) · [11. Documents and references](#11-documents-and-references)

**Reading paths.** *Owner:* [§1](#1-summary), [§2](#2-owner-decisions), [§8](#8-stages),
[§9](#9-kill-criteria-and-risks). *Implementer:* [§3](#3-what-there-is-to-win) to [§7](#7-testing). *GC stage author:*
[§6](#6-fit-with-the-gc-plan).

**Conventions.** **[P]** marks a measurement of ours on one machine (Apple M4 Pro, macOS 27.2, 2026-12-23), **[S]** a
fact read in source, **[R]** a figure somebody else reported, and **[I]** a prediction or a judgement. "Times as fast" is
the geometric mean over the R7RS benchmark programs, in processor cycles. Effort is in engineer-weeks [I]. It gives sizes
and order, not dates: GC stages 5a–5c were estimated at 35–56 weeks and landed in 17 days.

**Terms.**

| Term | Meaning |
|---|---|
| Body | The code of one procedure. It is the unit that gets compiled |
| Frame; window | A procedure's record on the VM's register stack: five header words, then its registers, which are its window |
| Fragment | A stretch of a body from one entry to the next call. It becomes one Cranelift function, which ends in a jump |
| Exit | Compiled code hands control back to the interpreter and names the bytecode to go on with |
| Helper | A Rust function that compiled code calls. In this plan every helper is of the GC plan's class `Leaf`: it never collects, runs Scheme or blocks |
| Write-through | Every bytecode's result goes to its frame slot at once, even if a register also keeps it |
| Compact interpreter | The interpreter after [J2](#j2), with 8-byte instructions |
| Poll | The test for a pending collection or interrupt. It shares one compare with the stack check at each procedure's entry |
| Root map | For one point in a body, the registers whose values are still needed. The collector reads it |

## 1. Summary

| Question | Answer | Where |
|---|---|---|
| Does a Cranelift JIT make sense for Patina? | Yes, but as the last of three steps, and only if a trial passes a gate. Over a good interpreter it should make the benchmark suite 1.5–1.6 times as fast, and small call-bound programs about 4 times. It will not reach Chez, which is 30 times as fast as today's VM | [§3](#3-what-there-is-to-win) |
| What comes first? | The interpreter. One added attribute makes today's VM 1.35 times as fast. Compiling `let` in place brings that to 1.58. Both are measured | [§3](#3-what-there-is-to-win), [J0](#j0)–[J2](#j2) |
| How would the JIT work? | One compiled tier that never guesses. A hot body becomes a few Cranelift functions, which run on the VM's own frames and leave everything rare to the interpreter | [§5](#5-design-of-the-compiled-tier) |
| Why Cranelift, and what is the risk? | It is written in Rust and has guaranteed tail calls on both processors. The risk is compile time: 25–50 µs a bytecode in the project nearest to ours, which has since left Cranelift over it | [§4](#4-prior-art-and-the-choice-of-cranelift) |
| What does the GC work have to change? | Little. The plan's frames suit compiled code. This plan needs less than the contract offers, and asks for five changes | [§6](#6-fit-with-the-gc-plan) |
| When can it start? | [J0](#j0) now. The trial needs GC stage 5e. The tier needs GC decisions 20 and 25 as well | [§8](#8-stages) |
| What does it cost? | 23–36 weeks in all [I]. The first 9–14 improve the interpreter and stand on their own | [§8](#8-stages) |
| What must the owner decide now? | [D1](#d1) (the order) and [D2](#d2) (lifting Track P's non-goals). The other seven can wait for the stages that need them | [§2](#2-owner-decisions) |

**What each step buys.** Speed relative to today's VM:

| After | Speed | Basis |
|---|---|---|
| [J0](#j0): the dispatch function inlined | 1.35 | measured, 36 programs |
| [J1](#j1): `let` compiled in place | 1.58 | measured, the same programs |
| [J2](#j2): a compact instruction format | about 2.7 | predicted; only small kernels were run |
| [J4](#j4): the compiled tier | 4.1–4.3, or 3.3 if its code is twice as dear as our model's | predicted, runs of 1 s with compile time |
| Primitives, allocation and collection twice as fast as well | about 6 | predicted; not planned here |
| *For scale: Chibi, Gauche, Chez* | *0.6, 2.1, 30* | *measured on the same programs* |

1. **The interpreter is where the time is, and much of it is avoidable.** The median program spends 88% of its time
   there [P]. The dispatch loop calls a function for each bytecode, `let` makes a closure and calls it, and an
   instruction takes 40 bytes.
2. **Interpreter work reaches everything; a JIT does not.** It speeds up cold code, short runs, x86-64 macOS and hosts
   that forbid executable memory. All of it is needed for the JIT too, except the compact format, which competes with it
   for the same gain.
3. **The ceiling is low.** After [J2](#j2) the median program spends 59% of its time in bytecode. Compiled code that took
   no time at all would make it 2.5 times as fast [I].
4. **So the JIT must earn its place.** A trial of three to four weeks on a branch measures it. It goes on only if it makes
   the compact interpreter at least 1.5 times as fast ([D3](#d3)). The prediction is 1.53–1.62 [I], so it may well fail.
5. **The design trades a few percent of speed for having little that can go wrong.** Frames are always as the interpreter
   would leave them, compiled code never raises, collects or captures, and nothing it assumes can turn false while it
   runs. So there is no deoptimization, no invalidation, no stack map and no unwinding ([§5](#5-design-of-the-compiled-tier)).
6. **It must be easy to remove.** The tier is one module of `patina-vm` behind a Cargo feature, and a pull request that
   deletes it leaves the interpreter as it was.

## 2. Owner decisions

**How to decide.** Change a decision's status here to "Decided YYYY-MM-DD", or write in the alternative chosen. A
decision still proposed when the stage that needs it starts blocks that stage's issue.

| # | Question | Recommended | Needed by |
|---|---|---|---|
| [D1](#d1) | What comes first, the interpreter or the JIT? | The interpreter, then a gate | [J1](#j1) |
| [D2](#d2) | Which of Track P's non-goals fall? | Liveness-based registers, a compact typed instruction, the JIT | [J1](#j1) |
| [D3](#d3) | How much must the trial gain? | 1.5 times over the compact interpreter | [J3](#j3) |
| [D4](#d4) | May Cranelift become a dependency, and which release line? | Yes: the long-support line, behind a feature | [J3](#j3) |
| [D5](#d5) | May release builds stop filling new windows? | Yes, once the root maps are checked | [J4](#j4) |
| [D6](#d6) | How is code memory managed? | Small chunks with ordinary page protection | [J4](#j4) |
| [D7](#d7) | What becomes of GC stage 6? | The trial replaces it, and it freezes nothing | GC 5f's closing |
| [D8](#d8) | Is the JIT on by default? | In the `patina` command, after 30 clean nights | [J5](#j5) |
| [D9](#d9) | Where is x86-64 measured? | On a dedicated Linux machine | [J5](#j5) |

All nine are **proposed**.

<a id="d1"></a>**D1. What comes first?**

- **(a) The interpreter ([J0](#j0)–[J2](#j2)), then the JIT if a trial passes.** *For:* the gain reaches every program and
  every platform; 1.58 times of it is already measured; each stage stands alone. *Against:* the JIT comes last, and looks
  smaller when it does, 1.6 times instead of nearly 3.
- **(b) [J0](#j0) and [J1](#j1), then the JIT, without the compact format.** *For:* 4–6 weeks less before the trial.
  *Against:* cold code, short runs and machines without a JIT stay at about 1.6 times today's speed.
- **(c) The JIT on today's VM.** *For:* it starts soonest. *Against:* it would compile a closure call for every `let`, and
  its trial would take the credit for what [J0](#j0) and [J1](#j1) give without it.

**Recommended: (a).** [J0](#j0) is worth doing under any of the three.

<a id="d2"></a>**D2. Which of Track P's non-goals fall?** `TRACK_P_PERFORMANCE_PRD.md` §3 defers flat encoding, threaded
dispatch, liveness-based register allocation and the JIT, to keep the VM readable.

- **(a) None.** *For:* the clearest code. *Against:* only [J0](#j0) and part of [J1](#j1) are left of this plan.
- **(b) Liveness-based registers, a compact typed instruction and the JIT.** The instruction stays a Rust `enum` with
  named fields, run by one `match`. *For:* most of the gain, and one readable loop. *Against:* one more pass in the
  bytecode compiler, and a second execution engine once the JIT lands.
- **(c) Threaded dispatch and hand-packed words too.** *For:* 15–25% fewer cycles in two kernels [P]. *Against:* the
  loop can no longer be read as the VM's specification, or there are two loops to keep in step.

**Recommended: (b).**

<a id="d3"></a>**D3. How much must the trial gain?** Measured over the compact interpreter: the geometric mean of the
suite, in runs of 1 s, compile time included.

- **(a) 1.3 times.** *For:* it likely passes. *Against:* the project takes on a code generator and executable memory for
  a gain few users would notice.
- **(b) 1.5 times.** *For:* a real test: the prediction is 1.53–1.62, and 1.36–1.45 without the five small call-bound
  programs [I]. *Against:* three to four weeks may well end with "no".
- **(c) 1.8 times.** *For:* no doubt about the value. *Against:* it almost surely means no JIT.

**Recommended: (b),** fixed before the trial so that its result cannot move it.

<a id="d4"></a>**D4. May Cranelift become a dependency, and which release line?** It brings about 28 new packages and
267,000 lines of Rust, under Apache-2.0 with the LLVM exception, and added 20 s to one project's clean build [R]. Under a
"yes" it is fetched for the trial branch first, and reaches `main` only at [J4](#j4), behind a feature that is off.

- **(a) No.** *For:* nothing to update or audit. *Against:* no JIT, unless we write our own templates: 4,000–8,000 lines,
  mostly `unsafe` [I].
- **(b) Yes, on the long-support line.** Today that is 0.135, with fixes until August 2028; the next is 0.147, due in
  August 2027 [S]. *For:* one upgrade a year, and today's Rust builds it. *Against:* it receives fewer fixes, and each
  addition on arm64 takes two more instructions than in the coming 0.140.
- **(c) Yes, on the monthly line.** *For:* the best code and every fix. *Against:* an upgrade at least every two months,
  each needing one of the three newest Rust releases. Its current release, 0.139, miscompiles some stores at
  `opt_level=speed` [S].

**Recommended: (b), at `opt_level=none`,** which skips the passes at fault. The trial also measures the newest release.

<a id="d5"></a>**D5. May release builds stop filling new windows?** Every push now writes a harmless value into each
register that is not an argument (`GC_PRD.md` §11.1). In our model that fill takes half of a compiled call: 10 cycles
with it, 5.4 without [P].

- **(a) No.** *For:* memory stays safe even if a root map is wrong. *Against:* the tier gains about a tenth less.
- **(b) Yes, in plain release builds,** once [J1](#j1)'s check has run in every test lane for a month without a finding.
  The check walks each compiled body and proves that every register a root map names was written on every path. *For:*
  the speed. *Against:* a map that is wrong and passes the check would let the collector follow a stale address.

**Recommended: (b).** It extends the ruling of 2026-11-26 on [#714], which already lets a tail call's reused window go
unfilled. Check builds keep the fill.

<a id="d6"></a>**D6. How is code memory managed?** This would amend GC decision 20, still proposed.

- **(a) As the GC plan proposes:** one `MAP_JIT` reservation, slabs, epochs and a cap. *For:* it works inside a hardened
  macOS app and reuses space tightly. *Against:* more code, and GitHub's hosted Macs do not enforce its protection, so
  only a real Mac can test it [S].
- **(b) Chunks of 64 KiB,** switched between writable and executable with `mprotect`. Each counts its live bodies and is
  unmapped with the last. *For:* small, and ordinary page protection is enforced on every test machine. *Against:* a
  hardened macOS app cannot use it, and one live body keeps its whole chunk.

**Recommended: (b),** and (a)'s mapping when a host asks for it.

<a id="d7"></a>**D7. What becomes of GC stage 6?** It is a spike that then freezes an interface for compiled code.

- **(a) Keep it.** *For:* later GC stages can rely on a fixed interface. *Against:* it fixes an interface before its only
  user exists.
- **(b) The trial takes its place and freezes nothing.** Compiled code and the runtime it calls live in one crate and
  change together. *For:* one piece of work instead of two. *Against:* GC stages 7–9 must run the tier's tests when they
  change something it reads.

**Recommended: (b).** The GC plan's three questions to the spike ([K6, K7 and K11](#64-the-gc-plans-questions-to-its-spike))
have first answers in the study. GC 5f waits for one of them, so this decision is due when 5f closes.

<a id="d8"></a>**D8. Is the JIT on by default?**

- **(a) Never.** *For:* nobody runs compiled code unasked. *Against:* few would ever use it.
- **(b) On in the `patina` command after 30 nights in which every test lane agreed; embedders ask for it.** *For:* users
  get the speed, and a host that runs other people's code never makes executable memory by surprise. *Against:* two
  defaults to explain.
- **(c) On from its first merge.** *For:* the most testing. *Against:* a wrong instruction is a memory-safety hole, and
  users would find it first.

**Recommended: (b).**

<a id="d9"></a>**D9. Where is x86-64 measured?** GitHub's hosted machines cannot count cycles or instructions.

- **(a) Nowhere.** Compiled code ships for arm64, and x86-64 stays interpreted. *For:* free. *Against:* most Linux users
  get no JIT.
- **(b) On a dedicated x86-64 Linux machine, bought or rented.** *For:* the same gates on both processors. *Against:* it
  costs money and upkeep.
- **(c) On hosted machines, by wall-clock time.** *For:* free. *Against:* the noise hides anything below about 10% [I].

**Recommended: (b) by [J5](#j5),** and (a) until then.

## 3. What there is to win

Details, methods and per-program tables: [`measurements.md`](study/jit/measurements.md).

**Where the VM stands [P].** Chez Scheme is 25 times as fast over 40 programs and Gauche 1.9 times over 44; Chibi takes
1.8 times as long as Patina over 41. A call costs the VM about 100 cycles. Chez needs four.

**Cycles per call or loop turn [P].** The last four columns are models: the interpreter is a small one in stable Rust,
and "compiled" is hand-written C under the VM's frame rules, not Cranelift output.

| | VM today | Compact interpreter | Compiled, windows filled | Compiled, write-through, no fill | Compiled, no fill |
|---|---|---|---|---|---|
| `fib`, per call | 102 | 40 | 10 | 6.9 | 5.4 |
| `tak`, per call | 119 | 33 | 10 | 8.4 | 5.6 |
| named `let` loop, per turn | 91 | 34 | – | 4.8 | 3.1 |

**What the bytecode looks like [P].**

- **Hot code is small.** In a run of a tenth of a second, the median program enters 12 bodies more than 1,000 times. They
  hold 181 bytecodes together.
- **Calls are close together.** A hot body has two fragments of 7.5 bytecodes each. So the cost of a call decides the
  outcome, and code quality between calls matters less.
- **Callees are easy to find.** Of the closure calls executed, 93% go to a `let`, a local procedure or a global, and 43%
  are a procedure calling itself. No profile is needed to see that.
- **Types are stable.** No arithmetic site saw both fixnums and other numbers in any program.

**What compile time does [I].** Speed over the compact interpreter for the design of [§5](#5-design-of-the-compiled-tier),
by the length of the run. Compiling costs 25 µs a bytecode:

| | 0.03 s | 0.1 s | 0.3 s | 1 s | 10 s |
|---|---|---|---|---|---|
| Compiling stops the program; a body waits for 6,000 entries for each of its bytecodes | 1.31 | 1.43 | 1.53 | 1.62 | 1.71 |
| The same, with calls and additions dearer than the model's | 1.28 | 1.37 | 1.45 | 1.53 | 1.59 |
| A second thread compiles; a body waits for 1,000 entries | 1.61 | 1.68 | 1.71 | 1.73 | 1.73 |
| Templates instead of Cranelift: 0.3 µs a bytecode, code 1.18 times slower | 1.59 | 1.61 | 1.62 | 1.62 | 1.62 |

- **A low entry count is wrong for Cranelift.** A hot body repays its compile after 29,000–56,000 entries. At a threshold
  of 1,000 without a second thread, `compiler` would run 2.7 times slower than interpreted in a run of 0.1 s.
- **With a second thread, Cranelift matches or beats templates at every length.** Without one, templates win in runs of
  less than a second.

## 4. Prior art and the choice of Cranelift

### 4.1 What first tiers gain elsewhere

| System | Its first compiled tier, over its own interpreter [R] | Lesson for us |
|---|---|---|
| Guile 3 | 2.8 times; 2.1 against its previous interpreter | The nearest relative: Scheme, VM frames, no type profile. One person wrote nearly all of it |
| Hermes | 1.8 times; 1.45 on a Scheme program compiled to JavaScript | Translates one bytecode at a time onto the interpreter's frames, as we would. 108 places where a frame slot could be out of date had to be found |
| V8 Sparkplug | 1.4 times | Keeping the interpreter's frame makes entry and exit trivial |
| LuaJIT Remake | 1.65 times | A compact interpreter first, then a tier measured against it |
| CPython | 1.0–1.1 times | Leaves type checks and helper calls in place. Its removal was decided on 2026-12-15 |
| Teramim (Guile's VM in Rust) | 2.7 times | The closest design to ours in Rust. It used Cranelift, then left it for templates |

The median of eight production systems is about 1.6 times ([`dynamic-jits.md`](study/jit/research/dynamic-jits.md)). None
of the eight uses a general code generator for its first tier. Our prediction of 1.53–1.62 sits at that median, so it
assumes ordinary work and no better.

**Taken from them:** the interpreter's own frame in both tiers; one tier with no type profile; a compile budget from the
first day; a cap on code, and "stop compiling" as the answer when it is reached. **Not taken:** inline caches, tracing,
on-stack replacement, a second tier. Each brings invalidation or deoptimization, and an optimising tier costs about ten
times as much as a first one.

### 4.2 What Cranelift gives, and what we must supply

| Need | Cranelift [S] | Consequence |
|---|---|---|
| Calls that do not deepen the native stack | The `Tail` calling convention, whose `return_call_indirect` is always a jump, on both processors | Fragments join by tail calls. Six arguments travel in registers |
| Cheap entry and exit of a fragment | No native frame on arm64 for a fragment without an ordinary call; on x86-64 always four instructions | x86-64 gains less |
| No cost for rare paths | It saves registers at a function's entry even if only a cold block makes a call | Rare paths leave through a tail call to a shared stub |
| Overflow and tag tests | Plain instructions. On arm64 an overflow branch takes four instructions until 0.140 | Acceptable at first |
| Code in our own memory | Compiled bytes need no patching if every call is indirect | We copy the bytes ourselves. The `cranelift-jit` package, which can free only whole modules, is not needed |
| The collector's roots | Stack maps, which we do not need | Values live in the VM's frames ([§5.3](#53-frames-and-values)) |
| Fast compilation | 25–50 µs a bytecode in the nearest project [R]; the verifier adds 16–27% [R] | Compile little, late, and later on a second thread ([§5.9](#59-when-to-compile)) |
| Inline caches, side exits, deoptimization | Nothing | The design needs none |

**Upkeep.** A release a month, two months of support outside the long-support line, and an interface the project still
calls unstable. The best comparable user changed about 250 lines over twelve upgrades [R]. Cranelift outside Wasmtime is
in its lowest support tier. Five critical security advisories in 2026 concerned its code, and Rust's advisory tools
report none of them for these packages. Someone has to watch for them.

### 4.3 The alternatives

| Alternative | For | Against | Verdict |
|---|---|---|---|
| Stop after the interpreter | No dependency, no executable memory | Leaves about 1.6 times on the table | The result if the trial fails |
| Our own templates (copy and patch) | Compiles about 100 times faster; less memory | 4,000–8,000 lines, mostly `unsafe`, for each processor in part; code about 1.18 times slower [R] | The fallback if Cranelift is too slow to compile |
| LLVM, GCC | The best code | A C++ toolchain; 11 and 46 times Cranelift's compile time in one database's comparison [R] | No |
| Small generators in C (MIR, PHP's IR) | Fast to compile | A C dependency with few maintainers | No |
| Compile Scheme ahead of time | No warm-up | Another project: it needs a linker and does not help `eval` | Not this plan |

**When to switch to templates:** if compiling costs more than 30 µs a bytecode with the verifier off, or adds more than a
quarter to a program's peak memory ([JK3](#jk3)). Only the translator names Cranelift, about a third of the tier's code,
so a switch keeps the rest.

## 5. Design of the compiled tier

The aim is the smallest tier that can pass [D3](#d3). Where a rule costs speed, the text says how much.

### 5.1 Overview

```text
            the bytecode compiler (J1, J2)
        bytecode and root maps: one set for both tiers
              │                              │
              ▼                              ▼  hot bodies only
   ┌──────────────────────┐  enter  ┌──────────────────────────┐
   │   interpreter loop   │ ──────► │  fragments (Cranelift)   │──┐ jump to the
   │   one Rust `match`   │ ◄────── │  one tail call to leave  │◄─┘ next fragment
   └──────────┬───────────┘   exit  └──────┬─────────────┬─────┘
              │                            │             └─ call ─► `Leaf` helpers (Rust)
              ▼                            ▼
        one register stack: the same frames for both
```

- **The interpreter's loop stays the driver.** It enters compiled code through one small generated function and gets back
  a reason, a frame and a program counter. Fragments jump to each other, so the native stack never gets deeper than that
  one call.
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
     if fp + size(fib) ≥ vm.limit → exit(pc 0)          stack check and poll in one compare
     n ← fp.r0
 0   if n is not a fixnum → exit(pc 0)
     t ← n < 2 ;  fp.r2 ← t as a boolean
 1   if not t, go to 4
 2   k ← fp.ret ;  if k = 0 → exit(pc 2) ;  jump k(n)
 4   f ← the global's value ;  if unbound → exit(pc 4) ;  fp.r6 ← f
 5   a ← n − 1 ;  if it overflows → exit(pc 5) ;  fp.r7 ← a
 6   if f is not a procedure of one argument → exit(pc 6)
     fp.pc ← 7                                          what the interpreter would write
     new ← fp + size(fib)
     new.ret, new.caller, new.result, new.r0 ← fragment 2, size(fib), r5, a
     jump f.code.entry(new, f)
```

The translator is a function from plain data to plain data. It takes a copy of the body, its root maps and the addresses
it may embed, and answers machine code, the entry offsets of the fragments and a table for debugging. So it holds no
heap reference and no `unsafe` code, and it can run on another thread later without a change.

Of the 45 opcodes the bytecode compiler emits today, 33 translate to inline code, four call a helper (`MakeClosure`,
`AllocCell` and the two primitive calls), and eight always exit: `StoreGlobal`, `Define`, `PushWind`, `PopWind`, `Apply`,
`TailApply` and the two `CallWithValues`. **An opcode the translator does not know is an exit,** so the tier can grow one
opcode at a time and every program runs from the first day.

### 5.3 Frames and values

- **A compiled procedure runs on the interpreter's frame, unchanged:** return address, link, code, program counter with
  result register, closure, registers. Every value in it is tagged.
- **Every result is written to its slot at once.** Later reads in the same fragment use the register that still holds it.
  So at each bytecode boundary the frame is exactly what the interpreter would have left, and an exit needs only a
  program counter. In our model this costs 1.6 cycles a call in `fib` and 2.8 in `tak`; over the suite, about 6% [I].
- **Nothing else is kept across a call, a poll or an exit.** A collector that moves objects (GC stage 8) needs nothing
  more from the tier.
- **The descriptor gains two words:** `entry`, the address to jump to, and `shape`, the argument and register counts. An
  uncompiled body's `entry` is a stub that exits to the interpreter, so no caller has to test for it.

### 5.4 Calls, returns and tail calls

- **Call.** Test the procedure tag, load the descriptor, compare the argument count; if either test fails, exit at this
  bytecode. Then store the program counter to resume at, write the callee's header and arguments, and jump to `entry`.
- **Entry.** Compare the top of the new window with the stack limit. An event such as a pending collection sets the limit
  to zero, so this is also the poll. On failure, exit at bytecode 0.
- **Return.** Load the frame's return address. If it is zero, exit, and the interpreter's `Return` does what it does
  today. Otherwise jump there with the value.
- **Tail call.** Check the argument count, then write the arguments, the code, the closure and the register count over
  the current frame, and jump.

**Only a compiled call writes a nonzero return address.** Every frame that Rust pushes has zero there today [S]. Those are
the frames whose return has more to do than jump: end a nested loop, close a prompt, or drop an exception handler. So all
of them return through the interpreter, and compiled returns need no test for these duties. Continuations keep zero in
the frames they copy, which the GC plan already requires. The check on GC decision 8 found that marking such frames
instead would take eight rules ([`source.md`](study/jit/checks/source.md), D4).

**Returns by a jump, not a native return.** The processor predicts native returns from a stack of its own and jumps from
history. The two cost the same in our kernels: 5.4 cycles against 5.5 for `fib`. When a procedure returns to 64 places in
random order, the jump costs 16–20 cycles more [P]. Guile changed to paired calls for this reason in 2019. Cranelift can
express a native return only together with a native frame, and those bring back the unwinding this design avoids.

### 5.5 Loops

A loop in Scheme is a procedure that tail-calls itself. [J1](#j1) removes the box around such a procedure, so that a call
to it can be seen to reach the frame's own code. It compiles to a poll and a jump back inside one Cranelift function: 4.8
cycles a turn in the model, and 2.7 with the callee known. The bytecode needs no backward jump for this. A running loop
gets into compiled code at its next turn, because each turn passes the procedure's entry.

### 5.6 Globals, primitives and redefinition

- **Globals.** The record that stands for a global never moves, so its address is a constant in the code; two loads and a
  test for "unbound" follow. GC row C would make it one load. The tier does not need row C.
- **Inlined primitives.** Fifteen primitives have opcodes of their own, such as `car` and `+`. A program may redefine any
  of them. One word in the VM's state holds a bit for each, set for good when that happens. A fragment tests the bits it
  relies on once, at its start. That is enough: a name is only redefined by bytecodes that exit, so it cannot happen
  inside a fragment. A body that fails the test is interpreted from then on.
- **Other primitives.** 281 of the 345 can neither block nor call back into the program [P]. They go through one helper.
  The others exit. Each primitive must state its class; today's classification calls all 323 with the common signature
  `Leaf`, `read-char` included, so it cannot be used as it is.

### 5.7 Arithmetic and floats

Fixnum operations are inline, with overflow and tag tests. Anything else goes to the primitive's helper.

**Floats** stay in helpers until GC stage 5f settles their encoding. If it keeps self-tagged floats, compiled code should
carry the decoded number in a register beside the tagged word. The model shows why: translated one operation at a time,
self-tagged floats run at 0.6–1.1 times the speed of boxed ones, because each result crosses between float and general
registers twice. With the decoded number carried they run 3.3–6.1 times as fast as boxed ones [P]. No type profile is
needed, since decoding a word that is not a float is harmless as long as the word is tested before the number is used.

### 5.8 Allocation and stores

- **`cons` is inline** once GC 5e lets compiled code read the allocation pointer. When the buffer is full, exit.
- **Closures, cells and floats use helpers** at first. They live in a second buffer that compiled code cannot reach yet
  ([§6.3](#63-what-it-asks-to-change)). Closures and floats are 54% of the VM's allocations today [S, #1055 and #1058],
  and [J1](#j1) removes many of the closures. What is left is the first thing to improve.
- **Stores into the heap are inline while the heap has no write barrier.** On a heap with one they go through a helper, so
  GC stage 7 can land without touching the tier. An inline barrier can follow.

### 5.9 When to compile

- **Each body counts its entries down** from 6,000 for each bytecode it has (`fib`: 78,000), at about three instructions a
  call. At zero it is compiled and entered at once. In the simulation no program then runs more than 1% slower than
  interpreted, even in a run of 0.03 s [I].
- **Compiling runs on the program's own thread at first:** 4 ms of a 1 s run in the median program and 36 ms at most [I].
  [J5](#j5) moves it to a second thread, which allows a threshold of 1,000 entries.
- **Limits.** A body over 500 bytecodes stays interpreted; the largest hot one we saw has 302. Code stops growing at 8 MiB
  a heap, and then nothing new is compiled. If Cranelift panics, the panic is caught and the body stays interpreted.

### 5.10 Exits, errors and continuations

- **There are two kinds of exit.** *Go on at this bytecode* is the common one: the interpreter runs the bytecode again and
  raises today's error with today's source location. That is safe because each inline opcode makes all its tests before
  it changes anything. *Raise* is for an error from a helper, which may have had effects: the helper leaves the error in
  the VM's state and the loop raises it.
- **After an exit the interpreter goes on** until the next call, self tail call or return that leads into compiled code.
- **So no collection, error, capture or nested loop ever finds compiled code on the native stack.** A Rust panic in a
  helper is caught at the helper's boundary.
- **Debugging, tracing and the deterministic scheduler** for threads run interpreted.

### 5.11 Code memory

Under [D6](#d6) (b): a heap maps chunks of 64 KiB as it needs them. A chunk is writable only while the interpreter
copies a finished body into it, and executable the rest of the time. That is possible because the interpreter compiles
only when no compiled code of that heap is running. The bytes are ready as soon as the instruction cache is flushed,
which the host must do itself. A body holds its chunk until the GC releases the code's unit. Bodies are never replaced,
so nothing has to wait for old code to finish.

### 5.12 Module, switches and tools

- **One module,** `crates/patina-vm/src/jit/`, behind the Cargo feature `jit`: the translator (Cranelift, no `unsafe`),
  the code memory, the entry function, and the helpers. `unsafe` stays in the four crates that have it today. Expected
  size 2,000–3,500 lines [I].
- **Three ways to switch it off:** build without the feature, `PATINA_JIT=off`, and an interpreter setting for embedders.
- **Platforms.** arm64 on macOS and Linux first, then x86-64 Linux after its own gate. x86-64 macOS stays interpreted,
  since Apple is retiring it. Where the system refuses executable memory, the program runs interpreted and
  `(jit-stats)` says so.
- **To see what it does:** `patina --dump` marks fragments and exits, a build with Cranelift's disassembler prints the
  machine code beside the bytecode, and `(jit-stats)` counts bodies, bytes, compile time and exits by reason. On Linux it
  writes the map file that `perf` reads.

## 6. Fit with the GC plan

### 6.1 What it uses as planned

Tagged values in the one register stack; root maps by program counter, which only the bytecode compiler makes;
`(code, pc)` as the point to resume at; no return address in a continuation's copies; allocation that never collects; one
poll word; attributes fixed for a heap's life (GC decision 25); the rules for addresses that code may embed (immortal, the
body's own descriptor, or non-moving and held by the unit); no unwinding through fragments.

### 6.2 What it leaves out

The contract also describes `Transfer` helpers, `WATCHED` guards with invalidation, inline caches, a pinned register for
the VM's state, resume tables and code freed by epoch. This tier needs none of them: what a `Transfer` helper would do,
an exit does. The contract stays right for a later tier. The VM's state travels as an ordinary argument, because reading
a pinned register costs a move each time and has open defects on arm64 [S]. The trial measures both.

### 6.3 What it asks to change

1. **Windows need not be filled** in plain release builds ([D5](#d5)); `GC_PRD.md` §11.1, invariant 1.
2. **Code memory** becomes smaller ([D6](#d6)); GC decision 20.
3. **Stage 6 is replaced by the trial** ([D7](#d7)).
4. **Two rules for the stack.** The limit that compiled code compares with must not lie above the memory the collector has
   granted. Otherwise a deep compiled recursion can lose live frames when pages are given back. And a tail call to
   smaller code must record the smaller register count. Both are part of [J1](#j1).
5. **Three pieces of work that no GC issue lists yet,** all for [#1057]: the heap must report how to allocate by bumping a
   pointer, where it now reports `ARENA`; counting allocations by kind must leave the allocation path; and the second
   allocation buffer must be where compiled code can read it.

Smaller corrections to its text are listed in [§11](#11-documents-and-references).

### 6.4 The GC plan's questions to its spike

| | Question | First answer, from the C model [P] | Left for the trial |
|---|---|---|---|
| K6 | Do self-tagged floats make compiled float code at least 1.3 times as fast? | 3.3–6.1 times, but only if the compiler carries the decoded number; 0.6–1.1 times otherwise | Confirm with Cranelift. 5f need not wait for it |
| K7 | Does a call through two loads cost over 3% more than through one? | No measurable cost | x86-64 |
| K11 | Are fragments over 8% slower than native calls and returns? | No: 5.4 against 5.5 cycles in `fib`, 5.6 against 6.0 in `tak`. Random return targets cost more ([§5.4](#54-calls-returns-and-tail-calls)) | `nboyer`, and x86-64 |

### 6.5 Order

| This plan | Waits for | Because | Does not wait for |
|---|---|---|---|
| [J0](#j0) | – | One attribute and one function. It moves every later baseline, so GC criterion K9 must compare builds that both have it, or neither | anything |
| [J1](#j1) | – | Best before 5e.4, which resets the collection counts that tests pin, or after 5f.2, which edits the same compiler pass | 5d, 5e |
| [J2](#j2) | 5e.2, 5f.2 | They edit the same instructions. Never beside 5f.3, which must land alone | 5g, row C |
| [J3](#j3) | 5e | Inline allocation | 5g, row C, stages 7–9 |
| [J4](#j4) | GC decisions 20 and 25 | Code memory, fixed attributes | row C, stages 7–9 |

**Later GC stages.** Stage 7 (generations) finds stores in helpers. Stage 8 (moving) needs the tier to load constants that
can move from the descriptor, never to embed them; it does so from the start. Threads need the poll the tier already has.

## 7. Testing

A wrong instruction here is a memory-safety hole, because heap words are raw addresses. The tier therefore reuses every
test there is, and adds ways to force its rare paths.

| Instrument | What it finds |
|---|---|
| **`PATINA_JIT=eager`:** compile every body at its first entry, then run every suite: chibi's 1,226 tests, the control-flow matrix, Larceny, the GC stress and zeal lanes | Most wrong translations, on tests that exist already |
| **`PATINA_JIT_EXIT=n`:** exit at every nth test as if it had failed | Wrong resume points and stale slots |
| **`PATINA_JIT_STOP=n`:** compile only the first n bodies | Narrows a failure to one body by halving |
| **Check builds:** helpers validate each heap address and trap on a retired register | Root map errors, stale references |
| **The map check of [J1](#j1),** on every body compiled to bytecode | A register that a map names but some path never wrote |
| **A program generator ([#587]),** nightly: tree-walker, interpreter and eager mode must agree | What nobody thought to test |
| **Cranelift's verifier and register-allocation checker,** in test lanes only | Malformed input to Cranelift, and its own errors |
| **Pinned instruction counts** for ten small procedures | Silent loss of code quality |

**Lanes.** Eager mode on arm64 macOS and on arm64 and x86-64 Linux; a build without the feature; an exit lane at n = 7
beside GC stress. Before the default changes ([D8](#d8)), 30 nights without a difference.

## 8. Stages

Each stage has its own issue and can be the last one. Gates are geometric means in cycles over the study's 36 programs, on
an arm64 Mac, in ten interleaved rounds.

| # | Stage | Weeks | Gate | Waits for |
|---|---|---|---|---|
| <a id="j0"></a>**J0** | **Quick wins.** Inline `dispatch_one_instruction`, one attribute; check debug builds. Find cycles in `length` and `list?` without a hash set. Bring the study's A/B script into `scripts/` | 0.5–1 | At least 1.3 times today; suites unchanged | the owner's word |
| <a id="j1"></a>**J1** | **The bytecode compiler.** Root maps from real liveness, with a check on every body. `let` in place. No box for a local procedure that is bound once. Call arguments in consecutive registers. The two stack rules of [§6.3](#63-what-it-asks-to-change). [#1200] and [#1201] fixed first | 4–7 | At least 1.5 times today; stress and zeal lanes green | [D1](#d1), [D2](#d2) |
| <a id="j2"></a>**J2** | **Compact instructions.** 8 bytes, still an `enum` with named fields. Primitive calls that check their argument count once, at compile time, and take their arguments from the frame | 4–6 | At least 1.3 times [J1](#j1), or it is dropped | GC 5e.2, 5f.2 |
| <a id="j3"></a>**J3** | **The trial,** on a branch that is not merged. In order: compile cost and memory for the suite's hot bodies; enter and exit cost; all 33 inline opcodes; the suite. It compares windows filled or not, write-through or not, a pinned register or an argument, 0.135 or the newest release | 3–4 | [D3](#d3), and [JK2](#jk2)–[JK3](#jk3) | [D3](#d3), [D4](#d4), GC 5e |
| <a id="j4"></a>**J4** | **The tier, merged and off by default,** behind the feature: code memory, helpers with checked classes, switches, statistics, test lanes. arm64, then x86-64 Linux | 8–12 | Eager lanes green; within 10% of the trial's gain; the interpreter at most 1% slower for having it | a passed trial, [D5](#d5), [D6](#d6), GC decisions 20 and 25 |
| <a id="j5"></a>**J5** | **On by default.** A compile thread. Tuning on x86-64 | 3–6 | 30 clean nights; no program over 3% slower than interpreted; x86-64 passes [D3](#d3) too | [D8](#d8), [D9](#d9) |
| <a id="j6"></a>**J6** | **Later, each with its own decision:** inlining and loops without calls, in the bytecode compiler, so both tiers gain; floats carried in registers; one-load globals (GC row C); an inline barrier | not priced | – | measurements from [J5](#j5) |

**Total: 23–36 weeks:** 9–14 for [J0](#j0)–[J2](#j2), 3–4 for the trial, 11–18 for the tier.

**If the trial fails,** the project keeps an interpreter about 2.7 times as fast as today's, checked root maps, the
measuring scripts, and no new dependency.

**What can start now.** [J0](#j0), and [J1](#j1)'s two bug fixes. The rest should not compete with GC stage 5.

## 9. Kill criteria and risks

| # | If | Then |
|---|---|---|
| <a id="jk1"></a>JK1 | the trial misses [D3](#d3)'s number | stop. Keep [J0](#j0)–[J2](#j2), and record the result in the tracking issue |
| <a id="jk2"></a>JK2 | a program stays over 3% slower than interpreted, in runs of 0.1 s or 1 s, after one round of repair | stop |
| <a id="jk3"></a>JK3 | compiling costs over 30 µs a bytecode (median, verifier off), or adds over a quarter to a program's peak memory | stop, and put the template design of [§4.3](#43-the-alternatives) to the owner as a decision of its own |
| <a id="jk4"></a>JK4 | [J4](#j4) passes 4,500 lines or 18 weeks | stop and re-plan with the owner before going on |
| <a id="jk5"></a>JK5 | the feature, built in but switched off, costs the interpreter over 1% in instructions | fix it before merging |
| <a id="jk6"></a>JK6 | a second wrong answer turns up within 90 days of the default changing | off by default again. A third: remove the tier |
| <a id="jk7"></a>JK7 | a Cranelift upgrade takes over a week, or a miscompile on our targets stays unfixed for 30 days | off by default until it is resolved |
| <a id="jk8"></a>JK8 | [J2](#j2) gains less than 1.3 times over [J1](#j1) | drop the format, keep [J1](#j1), and measure the trial against that |

**Risks.**

- **Our model flatters Cranelift.** clang compiled it, its branches are predictable, and it leaves out the checks for
  redefined primitives and two or three instructions a call. At twice the cost the tier gains only 1.24 times and
  [JK1](#jk1) fires. The trial's first week settles it.
- **Exits may be frequent.** A loop that calls a cold or uncompiled procedure pays an exit and an entry each time. Nobody
  has measured their cost. It is the trial's second measurement.
- **The compact format may give less than 2.7 times.** Only small kernels back that number.
- **Root maps carry more weight** once windows are not filled ([D5](#d5)). The prototype of `let` in place returned wrong
  values after a collection, because today's maps come from register ranges instead of liveness. That is why liveness is
  the first part of [J1](#j1).
- **Two sessions in one code base.** [J1](#j1) and [J2](#j2) touch files that GC 5e and 5f touch. [§6.5](#65-order) gives
  the order.

## 10. Not verified

- No Cranelift output: its speed, size, compile time and memory here are other projects' figures.
- Nothing on x86-64 or Linux.
- The compact interpreter ran three kernels, not whole programs.
- The two measured interpreter changes were throwaway prototypes. They passed the R7RS suite (1,226 of 1,226), also with
  a collection every 64 allocations. No other suite ran on them, and debug builds with the inlined dispatch were not
  tried.
- Predictions add up assumed costs for each opcode. They assume the time outside bytecode stays as it is.
- The defect that rule 4 of [§6.3](#63-what-it-asks-to-change) prevents was found by reading the code. It cannot be run
  before compiled pushes exist.

## 11. Documents and references

**Changed with this file:** [`PRD/README.md`](README.md), [`PRD/study/README.md`](study/README.md),
[`VM_OPTIMIZATION_ROADMAP.md`](VM_OPTIMIZATION_ROADMAP.md) §2, §4, §5 and §10, and the sentence in
[`GC_PRD.md`](GC_PRD.md) §1 that said no JIT PRD exists.

**To change when a decision is made:** `TRACK_P_PERFORMANCE_PRD.md` §3 ([D2](#d2)); `GC_PRD.md` decision 20 and stage 6
([D6](#d6), [D7](#d7)) and §11.1 ([D5](#d5)); `docs/VM_DECISIONS.md`, `docs/VM_COMPILER.md`, `docs/VM_ISA.md` and
`docs/VM_RUNTIME.md` with [J1](#j1), [J2](#j2) and [J4](#j4); `docs/TEST_ORGANIZATION.md` with the new lanes.

**Corrections `GC_PRD.md` could take** at its next edit: §11.2 still calls decision 8 proposed (line 973); §12's compiled
poll tests "above the limit" where the VM tests "at or above" (line 1221); §6 gives the descriptor's header as 48 bytes,
and it is 56 as built (line 456); on x86-64 every fragment sets up a native frame, which §11.2 does not say.

**Cranelift documentation used:** the [release and support policy](https://docs.wasmtime.dev/stability-release.html), the
[support tiers](https://github.com/bytecodealliance/wasmtime/blob/v52.0.1/docs/stability-tiers.md), the
[release notes](https://github.com/bytecodealliance/wasmtime/blob/v52.0.1/RELEASES.md),
[Cranelift's README](https://github.com/bytecodealliance/wasmtime/blob/v52.0.1/cranelift/README.md), its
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
