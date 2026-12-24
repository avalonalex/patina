# JIT tier design in production dynamic-language VMs, end of 2026

Research record for a Cranelift-based JIT in an R7RS-small Scheme VM written in Rust. Read on 2026-12-23.
Nothing was built or run for it.

Tags: **[S]** read at the linked source; **[R]** reported by a source not opened; **[I]** inference; **[P]**
computed here from published figures, or measured in pixels from a published chart. Keys such as V1 point to
"Sources". "x" is always a speed ratio, higher is faster.

## Versions and dates read

| Project | State read |
|---|---|
| V8, JavaScriptCore, SpiderMonkey | main of 2026-12-22, 2026-12-16 and 2026-12-18 |
| Hermes | branch `static_h`, 2026-12-23; last JIT commit 2026-12-04 |
| CRuby | master 2026-12-23; 4.1.0-preview2 (2026-12-08); 4.1.0 not yet released |
| CPython | 3.15.0 (2026-10-09); main 2026-12-18 |
| Erlang/OTP, PHP | OTP 29.2.1 (2026-12-21) and master; PHP 8.6.1 (2026-12-17) and master |
| LuaJIT, Luau, PyPy | v2.1 of 2026-11-28; release 751 (2026-12-18); main 2026-12-23 |
| LuaJIT Remake / Deegen | paper v2 (2024-11-24; OOPSLA 2026); repository idle since 2025-02-18 |
| Guile | main; `jit.c` last changed 2026-11-05 |

## Summary

1. A first tier that keeps the interpreter's frame and mainly removes dispatch and operand decoding gains
   **1.3x to 2.8x over its own interpreter** on suites, median about 1.6x over eight systems, or 1.7x with
   YJIT's later figure [P, §1]. No source read here supports 10x from such a tier for a dynamic language.
2. CPython is the counterexample: about 1.0x in 3.13 and 3.14, then 7–8% (x86-64 Linux) and 11–12% (AArch64
   macOS) in 3.15 [S P1 P2]. Its Steering Council ordered the JIT out of `main` on 2026-12-15; removal is
   under way [S P3 P4].
3. The difference comes from what is left once dispatch is gone: C bodies, reference counts, type guards,
   helper calls, allocation. Hermes gains 3.0x on Richards but 1.45x on Earley-Boyer, which is Scheme code
   compiled to JavaScript and spends 63% of its time in the runtime [P H2, S H3 X9].
4. The closest shipped-source design to ours is **Hermes' JIT**: one bytecode at a time, no IR, registers
   homed in the VM frame and cached between calls. It reports scores that give **1.76x** over its interpreter
   [P H2].
5. Caching VM registers between bytecodes is second-order on applications: 0–5% in YJIT [S R4], within noise
   in V8, where it is off by default [P V9]. It is worth 1.1–1.6x on small loops and calls [S R4].
6. On a VM-owned stack, returning by an indirect jump has a known cost. Guile did so, found the jumps stalling
   at return sites, and switched to paired call/return instructions in June 2019 [S G2 G3]. Our fragments
   return by indirect jump.
7. Stale registers and stale frame slots are the typical wrong-code bug: a CVE in OTP that shipped for 2.5
   years, and 108 affected sites in Hermes [S E7 H4].
8. An optimising tier costs an order of magnitude more. Maglev's source is 15 times Sparkplug's [P V6]; ZJIT
   took two years and ten named authors to reach 0.99x of YJIT [S R2 R3]. Guile's baseline JIT is nearly all
   one person's work [P G1].
9. Policy failures repeat: counters that resonate with loop counts, functions that never return and so are
   never charged, huge run-once functions, recompile storms (§4).
10. The interpreter compared against moves the result: CPython's 10–15% tail-call gain was 1–5% [S P7], and
    Guile's 2.84x is 2.13x against its previous interpreter [P G5].

## 1. Baseline tiers

| Tier | Type knowledge | Gain over its own interpreter | Compile speed, code size | Tier-up |
|---|---|---|---|---|
| V8 Sparkplug | feedback vector; since 2026-08-25 feedback bytes inside patchable code [S V7] | 1.45x JetStream, 1.41x Speedometer (Chrome 117, M2 Air, 2023) [S V3]; +5–10% Speedometer when TurboFan is present (2021) [S V1] | 100–1000x faster than TurboFan; code 5–6x the bytecode's bytes (2021) [S V2] | 8 invocations x bytecode length [S V6] |
| JSC Baseline | polymorphic ICs, value profiles | over 2x, JetStream 2, author's machine, informal [S J1] | DFG compiles about 4x slower [S J1] | 500 points; entry 15, loop 1 [S J3] |
| SpiderMonkey Baseline | CacheIR ICs shared with the interpreter | 1.33x Speedometer over the IC-equipped interpreter, 2.2x over the C++ one (Windows 10, 2019) [P M1] | not stated | 100 [S M3] |
| Hermes | hidden-class caches; types within a block | 1.76x, 14 Octane tests (x86-64 Linux, clang 18, October 2026) [P H2] | not stated | 32 >> 2·loop depth [S H1] |
| CRuby YJIT | types seen as each block compiles | 1.38x railsbench (3.2, 2023-01) [S R5]; 1.92x headline set (3.4, x86-64, 2025-01) [S R6] | process memory +21% in 3.3 [S R6] | 30 calls, 120 in large apps [S R7] |
| BeamAsm | none; compiler types since 2022 | estone 1.5x, JSON 1.3–2.3x, RabbitMQ 1.3–1.5x (x86-64, 2020-09) [S E1] | code about 10% larger than the interpreter's [S E3] | none: everything at load |
| Guile 3 | none | 2.84x, r7rs-benchmarks geomean (one run each, machine unnamed, 2026-10) [P G5] | see §4 | 1000; entry 30, loop 2 [S G1] |
| LuaJIT Remake | polymorphic ICs | 1.65x, 44 benchmarks, GC off (i7-12700H, 2024) [P D1] | 19.1M bytecodes/s; 91 bytes per bytecode [S D1] | hotness, at entries and loops [S D1] |
| CPython JIT | specialised bytecodes; recorded traces from 3.15 | 1.0x, then 1.07–1.12x, pyperformance geomean [S P1 P2] | prebuilt stencils | not read |
| Luau | bytecode types; tag statistics (2026) | 1.5–2.5x on heavy compute, little on object code (2023) [S L3] | fixed memory cost, not quantified [S L3] | opt-in, or 20,000 hits [S L2] |

**Frame.** Every tier above uses its interpreter's frame layout or home slots [S]. Sparkplug changes the
meaning of one slot [S V1]; JSC's Baseline and LLInt agree at every bytecode boundary, so control moves either
way without translation [S J2]. In LuaJIT Remake an entry into the middle of a function is a plain branch [S
D1]. BeamAsm keeps the layout although no interpreter runs beside it [S E2].

**What goes.** All remove dispatch and operand decoding. The template tiers do not remove type checks: they
move them into an inline cache or a helper [S V1 J1 E2]. YJIT drops checks already proven on the path to a
block, and Hermes drops those proven earlier in the same block [S R7 H1].

**None uses a general SSA back end for its first tier.** They emit through a macro assembler, a small
assembler library or prebuilt stencils; YJIT and Luau add light IRs of their own [S R7 L2]. Stencils set the
bar: a WebAssembly compiler built from them compiled 4.9–6.5x faster than V8's Liftoff and its code ran 39–63%
faster (2021) [S X2].

## 2. Optimising tiers

| Tier | Needs | Speculation and exit | Gain | Cost |
|---|---|---|---|---|
| V8 Maglev | feedback vectors | one forward pass to an SSA graph; checks plus dependencies; abstract interpreter frame at each exit [S V3] | charts only; −10% energy on Speedometer [S V3] | compiles 10x slower than Sparkplug, 10x faster than TurboFan [S V3]; 4.10 MB of source against 0.28 MB [P V6] |
| V8 TurboFan | the same, later | as above | with it V8 runs JetStream 4.35x as fast as Ignition alone [S V3] | 11.2 MB of source [P V6]; leaving the sea of nodes halved compile time [S V5]; Turbolev default in main 2026-12-15 [S V7] |
| JSC DFG and FTL | value, IC and exit profiles | exit to Baseline costs about 2.5 µs (DFG), 10 µs (FTL) [S J1] | DFG over 2x Baseline; FTL 1.1x DFG on JetStream 2, +40% on Richards [S J1 J2] | two more compilers |
| SpiderMonkey Warp | CacheIR from the baseline tiers | bailout to Baseline | over the old Ion: Speedometer +10–12%, JS memory −8%; slower on Octane and Kraken (2020) [S M2] | replaced a global type-inference system |
| CRuby ZJIT | 5 profiled calls [S R7] | side exit to the interpreter | 0.99x YJIT on 16 headline benchmarks, 1.16x on 33 smaller ones (2026-12-23) [S R2] | begun early 2025; four people full-time by May, ten authors by December [S R3] |
| PHP JIT | traces or functions | side exits, blacklists | bench.php 2.3x [P Z1], WordPress +3.5% [P Z1] (2019) | rebuilt on an SSA IR in 2023: +5–10% on bench.php, nothing on applications, function compile up to 4x slower, smaller code [S Z2] |
| PyPy, LuaJIT | traces | guards, then side traces | PyPy about 3.2x CPython 3.11 [S Y2]; LuaJIT Remake's baseline is 33% slower than LuaJIT's JIT [S D1] | — |

JSC's author derives from his exit costs that a guard must hold with probability above 0.9994 to pay in the
DFG [S J1]. A tier that does not speculate avoids both the bet and the machinery [I].

CPython's optimiser shows the cost in correctness: a contributor's validator for it found about 50
reproducible bugs, some crashes and some wrong results (reported 2026-12-16) [S P3].

## 3. One simple tier first: the evidence

**Where it paid:** Guile 2.84x, JSC over 2x, Hermes 1.76x, LuaJIT Remake 1.65x, BeamAsm about 1.5x, Sparkplug
1.41–1.45x, YJIT 1.38x in Ruby 3.2 and 1.92x in 3.4, SpiderMonkey 1.33x. **Where it did not:** CPython 3.13
and 3.14 about 1.0x; PHP on WordPress +3.5%.

**What it cost in people.** Guile's JIT is one file of 6,371 lines; one author made 157 of its 164 commits
since 2018 [P G1]. BeamAsm went from prototype to merge in about eight months of 2020 with two main developers
[S E4].

What explains the spread, strongest evidence first:

1. **Time spent outside compiled code.** Hermes' ratios track it: Richards 3.04x, with 97% of samples in JIT
   code after its property caches improved; Earley-Boyer 1.45x at 63% in the runtime; Splay 1.06x; RegExp
   0.98x [P H2, S H3]. BeamAsm's own notes say computation gains much and message passing little [S E1].
2. **Grain of the bytecode.** Guile lowered its bytecode on purpose, so tag tests, loads and shifts are
   separate instructions and dispatch is a large share [S G6]. CPython's micro-ops keep whole C bodies. On
   x86-64, 3.14's JIT sped up richards (44.5 to 37.8 ms) and slowed nbody (91.8 to 104 ms) [S P5]. The 3.15
   gains came with trace recording, basic register allocation and fewer reference-count operations [S P1 P6].
   At the other extreme, a WebAssembly baseline compiler gains 10–15x over its in-place interpreter (suite
   averages, 2023) [S X1]: its opcodes are typed and tiny, so little is left after dispatch [I].
3. **Quality of the interpreter replaced.** SpiderMonkey's Baseline JIT is 2.2x its C++ interpreter but 1.33x
   the interpreter that already had inline caches [P M1]. Guile 3 with its JIT off is 1.34x slower than Guile
   2.2.7, so users gained 2.13x, not 2.84x [P G5].
4. **Checks left in place.** With compiler-supplied types, BeamAsm's `<` guard fell from 11 instructions to 4
   (OTP 25) [S E5]. Removing feedback checks from V8's binary operations gave +2% Speedometer 3 in an
   experiment with its upper tiers off (2025-06) [S V8].
5. **Helper hits moved inline.** Hermes' inline property writes gave +5.2% on a React benchmark and +14.7% on
   Richards, cutting one helper from 810M calls to 67M [S H1].
6. **The call sequence.** Guile named three fixes that mattered: not initialising every frame slot eagerly,
   smaller frames, and paired call/return. Between the two releases top-level `fib(40)` went from 4.08 to 3.37 s
   (i7-7500U, June 2019) [S G3]. The smaller frames applied only where the compiler knows the callee; there `fib`
   went from 2.82 to 1.96 s. No figure isolates the return change.
7. **Traffic to the frame.** In a WebAssembly baseline compiler, storing value tags at every instruction cost
   2.4–3.3x; deferring them to points where they can be observed left 0.9–4.9% [S X1].

## 4. Policy

- **Where to count.** V8 moved its budget charge from return to function entry in April and November 2026:
  deep recursion and suspended async functions had never been charged [S V7]. JSC and Guile weight entries
  above loop iterations [S J3 G1].
- **Resonance.** PHP changed its loop threshold from 64 to 61: loops whose count plus one divided 64 were
  always traced at their exit and never compiled [S Z3]. PyPy uses 1039 [S Y1]; LuaJIT adds random bits to its
  penalties [S L1].
- **Size.** Since 2026-11-30 JSC keeps functions of bytecode cost 50,000 or more in the interpreter longer:
  they ran once and produced megabytes of code [S J4]. Luau gives up at 1M IR instructions [S L2].
- **Compile cost sets the threshold.** Guile first used a library that built and optimised a graph. Replacing
  it with direct emission let the threshold fall from 50,000 to 1,000 [S G2 G4].
- **Background compilation.** V8 and JSC compile even the first tier off-thread [S V6 J3]; SpiderMonkey landed
  that machinery but left it off while tuning (March 2025) [S M4]. Hermes and Guile compile synchronously [S
  H1 G1]. V8's `predictable` mode turns the first off [S V6]. CRuby 4.1 adds a compile-time budget for the
  process [S R1].
- **Code memory.** Hermes stops at 32 MB and frees nothing [S H1]. YJIT stops near 128 MiB; its code
  collector, off since 3.3, discards everything [S R7]. LuaJIT flushes all traces when full [S L1]. Luau stops
  at 256 MB and interprets the rest [S L2]. V8 drops bytecode unused for 180 s, but not baseline code by
  default [S V6]. I found no least-recently-used eviction in any of them.
- **Recompile storms.** Caps: Hermes 2 per function after 64 declined fast paths, Luau 5 [S H1 L2]. JSC
  doubles its thresholds per recompile, and since 2026-12-01 does not count, up to three times, invalidations
  a recompile would not repeat [S J4]. Hermes' polymorphic caches took its TypeScript benchmark from 80
  recompiles to 334 for a flat score [S H3].
- **Warm-up.** On Shopify's storefront ZJIT needs 35–45 minutes to YJIT's 5–10, and is 4.5% slower for the
  first 30 (2026-12) [S R2]. In a study of seven JIT VMs and GCC, at most 43.5% of pairs of VM and benchmark
  reliably reached a steady peak [S X3].
- **W^X.** Flipping page protection per compile roughly doubled Sparkplug's compile time on Speedometer;
  batching is the remedy [S V2 V6]. Firefox measured under 1% on Octane and Kraken (2015) [S M5].
- **Defects with consequences.** OTP's AArch64 register cache trusted clobbered registers from OTP 27.0
  (2024-05) to 29.1.3 (2026-11-24); XML input could crash the VM [S E7]. PHP's JIT put process-private
  pointers in shared memory while compiling, a CVE of December 2026 [S Z5].
- **Default.** YJIT, ZJIT, PHP's JIT (since 8.4), Hermes' and CPython's all ship off [S R1 Z3 H1 P2].

## 5. Interpreter techniques that compete

- **CPython 3.14's tail-calling interpreter** was announced at 10–15%. The base build had a Clang 19
  regression; against Clang 18 the gain is 1.03x on an i5-13500 and 1.00x on an M1 (2025-03) [S P7]. Later
  figures: about 5% on AArch64 macOS, and 15–20% on Windows over a plain `switch` (Ryzen 7 5800X), where the
  official 3.15 builds now use it [S P8 P1].
- **PHP** shows the same: under Clang its older VM took 1.78 s on bench.php against 1.01 s for GCC's; the
  tail-call VM takes 1.02 s (2025-02) [S Z4].
- **LuaJIT Remake's** generated interpreter is 2.79x PUC Lua and 1.31x LuaJIT's assembly interpreter; its JIT
  adds 1.65x on top [S D1, P].
- **Rust.** `become` is still marked incomplete on 2026-12-23 [S X6]; its proponents aim at 2027 [S X5]. One
  small VM went from a `match` loop to nightly tail calls and gained 2.0x and 1.6x on an M1, 1.5x and 1.5x on
  x86-64 (2026-04) [P X4].

**Implication [I].** A `match` loop is the kind of interpreter that flatters a JIT. Two numbers are needed:
the gain over today's loop, which users feel, and the gain over the best interpreter we could ship, which
justifies a code generator. What only a JIT removes is operand decoding, constant operands, frame traffic
within a block, and calls to shared bodies.

## 6. The closest design

**Hermes** [S H1]. Each VM register has a home slot in the VM frame. It may also be cached in two ways: a
callee-saved register for the whole function, only for values the compiler knows are not pointers; or a
temporary within a basic block. Temporaries are written back and dropped at every block boundary and before
every runtime call, and the collector sees pointers only in the frame: our publish-before-suspension rule.
Slow paths sit out of line. There is no speculation, OSR or deoptimisation. It differs from us in using native
calls between compiled functions.

**Gain.** 1.76x geomean over 14 Octane tests, x86-64, 64-bit values, medians of five (2026-10-24) [P H2].
Earlier charts give 1.44x on a Raspberry Pi 5 (2024-11) and 1.29x with 32-bit values (2025-06), so the trend
is not like for like [P H5]. No source isolates what the register caching contributes.

**Ablations of register caching elsewhere:**

| System | Change | Applications | Small kernels |
|---|---|---|---|
| YJIT (2023-04, x86-64) | stack temporaries in 5 registers, spilled at calls and exits | 0.99–1.05x | fannkuch 1.30x, binarytrees 1.11x, nbody 1.06x, fib 1.61x [S R4] |
| YJIT (2024) | locals, then arguments | 0–2%, then 2–4% on five benchmarks [S R4] | — |
| V8 (2026-12-03, flag off) | copies of recent slots | Speedometer 3.1: +0.10% ±0.17 (M4 Pro), +0.27% ±0.39 (Windows) [P V9] | JetStream 3 between −0.18% and +0.56% [P V9] |
| Cog Smalltalk (2010) | operands and arguments in registers | recompiling the system: 7.7% less time | sends 2.0x, empty loop 3.6x [S X7, P] |
| BeamAsm (2022–2024) | cache of loaded VM registers | no speed figure; on AArch64, 21,193 loads removed across OTP and Elixir's library [S E6] | — |
| JSC "LOL" (2025-12 on) | allocation across bytecodes, replayed to rebuild state in slow paths | off by default, no figures [S J3 J4] | — |

**How compiled code returns**, the point where we differ from most of them:

| Return | Used by |
|---|---|
| native call and return, native stack grows | Sparkplug, JSC, SpiderMonkey, Hermes, ZJIT [S V1 J1 M1 H1 R7] |
| native call and return, return address moved into the VM frame | Guile since 2019-06-20, HHVM; BeamAsm runs on the Erlang stack itself [S G2 X8 E3] |
| indirect jump through an address found from the VM frame | YJIT, Luau, LuaJIT Remake; Guile before June 2019; our fragments [S R7 L2 D2 G3] |

LuaJIT Remake is also the closest match to *fragments*: the code after a call is a separate function, entered
by a guaranteed tail call through the return address in the frame, on a stack of the VM's own, which its
coroutines need [S D1 D2].

## What this means for the design

Lessons ranked by how well the evidence supports them for one or two people.

**Strong**

1. **Build one tier with the interpreter's frames and no speculation; stop there until a measurement argues
   otherwise.** Eight systems gained 1.3–2.8x this way, Guile's and BeamAsm's with one or two people. Of the
   optimising tiers read here only LuaJIT's and PHP's come from so few [I].
2. **Plan for about 1.5–2.5x on call and arithmetic code, and 1.0–1.5x on allocation-heavy symbolic code**
   [I]. Hermes' Earley-Boyer includes nboyer itself [S X9].
3. **Spend effort on inline hits, not on allocation of registers.** Fixnum arithmetic and comparison,
   `car`/`cdr`, closure and cell reads, global loads, inline allocation and known calls should never reach a
   helper on the common path. In our own histograms those are most of fib's and nboyer's dispatches
   (`jit-readiness.md` §2.3).
4. **Put publish-before-suspension in one function that every opcode uses, and test it differentially.**
   Hermes' bug passed its assertions because the stale value was well formed [S H4]; a heap verifier would
   miss it too [I]. Capture a continuation at every suspension point and compare slots with the interpreter's.
   An SSA back end removes OTP's kind of bug (a clobbered register trusted), not Hermes' (a slot not written)
   [I].
5. **Fix the metric, the baseline interpreter and the kill criteria first.** CPython's JIT ended for want of
   an agreed plan as much as speed [I from P2 P3].

**Moderate**

6. **Measure returns before freezing the fragment ABI.** Guile's experience is direct evidence against
   indirect-jump returns, though without an isolated figure; LuaJIT Remake shows the shape can still be fast.
   The spike needs three arms: fragments, native calls, and paired call/return on VM frames. I expect the
   third to need hand-written stubs, since a tail call emits a jump [I].
7. **Do not fill new windows in compiled code unless a map needs it.** Eager slot initialisation was one of
   Guile's three costs [S G3]. With precise maps at every suspension point an unwritten slot is dead [I]; the
   plan already exempts the windows that tail calls reuse.
8. **Give the tier a compile-time gate.** Fast generators allow thresholds of 8–100 calls; Guile's
   graph-building library ran with 50,000. With Cranelift, expect a higher threshold, and measure microseconds
   per bytecode in the spike [I]. PHP's move to an SSA IR bought 5–10% on kernels for up to 4x the compile
   time [S Z2].
9. **Policy from day one:** count at entry, weight by size, use a prime threshold, delay huge run-once forms,
   compile synchronously, cap total code and then stop. Leave the JIT off by default at first.

**Weak**

10. Register caching within a block is nearly free in an SSA builder, so do it, but gate nothing on it [I].
11. Epoch freeing of replaced bodies goes beyond what the small-team JITs here do. Freeing with the code unit
    suits `eval`-heavy sessions; replacement matters only once something recompiles [I].
12. Code size: at 91 bytes per bytecode, compiled code would be about 2.3 times our 40-byte instructions [P,
    from D1 and `instruction.rs`].

**Tensions with the existing documents**

- `VM_OPTIMIZATION_ROADMAP.md` §10 estimates 10–100x for hot loops. A baseline tier will not do that; even
  JSC's four tiers span about 18x per bytecode by its author's regression [P J1].
- `GC_PRD.md` decision 8 names Sparkplug and SpiderMonkey Baseline as precedents. They support shared frames,
  not fragments: both use native call and return. Guile before June 2019 and LuaJIT Remake are nearer. The
  decision does note that Guile 3 pairs its calls, but K11 has no arm that measures it.
- `GC_PRD.md` §11.1's first invariant fills every non-parameter slot at each push, binding on the JIT too; see
  lesson 7.
- `jit-readiness.md` quotes dispatch as 66–76% of samples. The source table counts the whole dispatch
  function, inlined opcode bodies included, so it is not the share a JIT can remove.
- K1 to K19 and the spike's exit gates say nothing of compile time or code size; §17.3 only caps code memory.

## Not found or not verified

- No published figure isolates Guile's return change, Hermes' register caching or BeamAsm's cache.
- Maglev's and Warp's gains over their baselines appear only in charts or relative to older tiers.
- No code size per bytecode for JSC, SpiderMonkey, Hermes, Guile or Luau; no staffing figures for V8, JSC or
  Hermes.
- Not reachable: the YJIT paper (MPLR 2023), V8's Sparkplug+ design document, Intel's post on profile-guided
  tiering (+5.2% Speedometer 3 on Lunar Lake [R]), and a July 2026 article putting PyPy 50–90% ahead of
  CPython 3.15 [R].
- The author of Guile's comparison warns against general conclusions from his single runs.
- Hermes' build leaves the JIT out unless a flag is set (`CMakeLists.txt`); React Native 0.84 made the engine
  its default without mentioning a JIT [S H6].
- Hermes' design documents read like agent working notes; I took their measurements as stated.

## Sources

V8: **V1** https://v8.dev/blog/sparkplug (2021-05-27). **V2** Sparkplug design document (2021-02)
https://docs.google.com/document/d/13c-xXmFOMcpUQNqo66XWQt3u46TsBjXrHrh4c045l-A. **V3**
https://v8.dev/blog/maglev (2023-12-05). **V5** https://v8.dev/blog/leaving-the-sea-of-nodes (2025-03-25).
**V6** source, main 2026-12-22: https://github.com/v8/v8 `src/flags/flag-definitions.h`,
`src/execution/tiering-manager.cc`; directory sizes 2026-12-23. **V7** commits in the same repository:
2bf36e101794, a73b3af97702 (Sparkplug+), 386b30db666b, 843de09435ac (budget at entry), 77a0656d009c
(Turbolev). **V8** https://chromium-review.googlesource.com/c/v8/v8/+/6627216 (2025-06). **V9** commit
c3fee27e6588 and Pinpoint jobs https://pinpoint-dot-chromeperf.appspot.com/job/ 15b1a0ec590000,
10cfc0a9590000, 17e72c10190000, 171bfae5190000, 14b9bf42190000 (October–December 2026).

JavaScriptCore: **J1** https://webkit.org/blog/10308/speculation-in-javascriptcore/ (2020-07-29). **J2**
https://webkit.org/blog/3362/introducing-the-webkit-ftl-jit/ (2014-05-13). **J3**
https://github.com/WebKit/WebKit `Source/JavaScriptCore/runtime/OptionsList.h` (2026-12-16). **J4** commits
ab55d8679525 (LOL, 2025-12-19), 1ae0058830d5 (2026-11-30), 16e22b7ec4f0 (2026-12-01), e37ffd25fa47
(2026-12-02).

SpiderMonkey: **M1**
https://hacks.mozilla.org/2019/08/the-baseline-interpreter-a-faster-js-interpreter-in-firefox-70/. **M2**
https://hacks.mozilla.org/2020/11/warp-improved-js-performance-in-firefox-83/. **M3**
https://github.com/mozilla-firefox/firefox `js/src/jit/JitOptions.cpp` (2026-12-18). **M4**
https://spidermonkey.dev/blog/2025/03/17/newsletter-firefox-135-137.html. **M5**
https://jandemooij.nl/blog/wx-jit-code-enabled-in-firefox/ (2015-12-29).

Hermes, https://github.com/facebook/hermes branch `static_h`: **H1** `doc/JIT.md` (2026-12-04). **H2**
`doc/superpowers/specs/2026-10-24-jit-getbyid-chain-design.md`. **H3**
`…/2026-10-14-jit-getbyid-polymorphic-design.md`. **H4** `…/2026-08-23-x86-64-jit-design.md`. **H5**
`doc/blog/2024-11-09-octane-benchmark-jit-progress.md` and
`doc/blog/2025-07-15-static-h-performance-june-2025.md`. **H6**
https://reactnative.dev/blog/2026/02/11/react-native-0.84.

CRuby: **R1** https://github.com/ruby/ruby `NEWS.md` (2026-12-23). **R2**
https://railsatscale.com/2026-12-22-is-zjit-as-fast-as-yjit-yet/. **R3**
https://railsatscale.com/2025-12-24-launch-zjit/. **R4** https://github.com/ruby/ruby/pull/7651 (2023-04-04),
and pulls 11157 (2024-07-15) and 11280 (2024-08-28). **R5**
https://shopify.engineering/ruby-yjit-is-production-ready (2023-01-17). **R6**
https://railsatscale.com/2025-01-10-yjit-3-4-even-faster-and-more-memory-efficient/. **R7** `doc/jit/yjit.md`,
`doc/jit/zjit.md`, `yjit/src/codegen.rs`, `zjit/src/codegen.rs` (2026-12-23).

CPython: **P1** https://docs.python.org/3/whatsnew/3.15.html (2026-10-09). **P2**
https://peps.python.org/pep-0836/ (2026-07-02, withdrawn 2026-10-19). **P3**
https://discuss.python.org/t/an-announcement-from-the-steering-council-regarding-the-jit-project/107638 (posts
1, 45, 46). **P4** https://github.com/python/cpython/issues/163777 (pulls 163778 and 163843 merged;
`Python/jit.c` still present 2026-12-23). **P5** https://fidget-spinner.github.io/posts/jit-reflections.html
(2025-07-05). **P6** https://blog.python.org/2026/03/jit-on-track/ (2026-03-23). **P7**
https://blog.nelhage.com/post/cpython-tail-call/ (2025-03-09). **P8**
https://fidget-spinner.github.io/posts/no-longer-sorry.html (2025-12-24).

Erlang/OTP: **E1** https://github.com/erlang/otp/pull/2745 (merged 2020-09-22). **E2**
https://www.erlang.org/blog/a-first-look-at-the-jit/ (2020-11-03). **E3**
https://www.erlang.org/doc/apps/erts/beamasm.html (read 2026-12-23). **E4**
https://www.erlang.org/blog/the-road-to-the-jit/ (2020-12-01). **E5**
https://www.erlang.org/blog/type-based-optimizations-in-the-jit/ (2022-04-26). **E6** commit 06d402a75078
(2024-01-06). **E7** CVE-2026-115747, https://github.com/erlang/otp/security/advisories (2026-11-24); fix
841017c3c85c.

PHP: **Z1** https://wiki.php.net/rfc/jit (2019-01-28). **Z2** https://wiki.php.net/rfc/jit-ir (2023-09-20).
**Z3** https://github.com/php/php-src `UPGRADING` for 8.4 and 8.5; commit 3cd0383d918a (2025-05-16). **Z4**
https://github.com/php/php-src/pull/17849 (2025-02-18). **Z5**
https://access.redhat.com/security/vulnerabilities/RHSB-2026-023 (2026-12-17).

Lua and Python traces: **L1** https://luajit.org/running.html; `src/lj_trace.c` (2026-11-28). **L2**
https://github.com/luau-lang/luau `CodeGen/src/CodeGenContext.cpp`, `CodeGenA64.cpp` (2026-12-18). **L3**
https://devforum.roblox.com/t/luau-native-code-generation-preview-studio-beta/2572587 (2023-08-31). **Y1**
https://github.com/pypy/pypy `rpython/rlib/jit.py` (2026-12-23). **Y2** https://pypy.org/ (2026-12-08). **D1**
https://arxiv.org/abs/2411.11469 (v2, 2024-11-24). **D2** https://github.com/luajit-remake/luajit-remake
`deegen/deegen_ast_guest_language_funtion_return.cpp`, `deegen/deegen_register_pinning_scheme.cpp`.

Guile: **G1** https://codeberg.org/guile/guile `libguile/jit.c`, `jit.h` and their history (2026-12-23).
**G2** commits 7cbbc83dcbc1 (2019-06-20), 4088915a7ee9 (2019-04-25). **G3**
https://wingolog.org/archives/2019/06/26/fibs-lies-and-benchmarks. **G4**
https://wingolog.org/archives/2019/05/24/lightening-run-time-code-generation. **G5**
https://www.draketo.de/software/guile-fast (2026-11-02; plot of 2026-10-15). **G6**
https://wingolog.org/pub/fosdem-2019-guile-3-slides.pdf (February 2019).

Others: **X1** https://arxiv.org/abs/2305.13241 (v2, 2023-11-05). **X2** https://arxiv.org/abs/2011.13127
(OOPSLA 2021). **X3** https://arxiv.org/abs/1602.00602. **X4**
https://www.mattkeeter.com/blog/2026-04-05-tailcall/. **X5**
https://trifectatech.org/blog/tail-calls-project-goal/ (2026-04-14). **X6**
https://github.com/rust-lang/rust/issues/112788 and `compiler/rustc_feature/src/unstable.rs` (2026-12-23).
**X7** https://lists.squeakfoundation.org/pipermail/vm-dev/2010-December/006404.html (2010-12-31). **X8**
https://github.com/facebook/hhvm `hphp/runtime/vm/jit/vasm-instr.h` (2026-08-12). **X9**
https://github.com/chromium/octane `earley-boyer.js`.

In this repository, main at a8469135: `PRD/GC_PRD.md`, `PRD/VM_OPTIMIZATION_ROADMAP.md`,
`PRD/TRACK_P_PERFORMANCE_PRD.md` §1.6 and §1.8, `PRD/study/gc/understand/jit-readiness.md`,
`PRD/study/gc/followup/contract/jit.md`, `crates/patina-vm/src/types/instruction.rs`.
