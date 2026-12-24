# Judgement: the owner's interest

2026-12-23. [S] read at the source named, [P] computed or counted by me, [I] inference. MEAS is `measurements.md`; SRC, CRAN and LANG are `checks/source.md`, `cranelift.md` and `languages.md`. The authors' scripts repeat their headline figures [P].

## 1. Ruling

**Build cautious's compiled tier, in skeptic's order of commitment, after an interpreter track that includes fast's runtime work.** The answer to "do we want a JIT?" stays no until a trial passes.

- **cautious, 8 of 10.** Every stage before the trial pays alone. Least code to keep; one pull request removes it. A suite-wide answer after three weeks of JIT work. But it leaves out runtime operations and hides what dropping GC stage 6 costs.
- **skeptic, 7.** Best order, most honest about cost. But its tier waits for work it does not need, and its one-week test would probably end the JIT over a cost that hardly matters.
- **fast, 5.5.** Right about runtime operations and about when to change the encoding. But 38–55.5 weeks, nine questions, and no suite-wide figure before a stage of 14–18 weeks is built.

## 2. What a user gets

| Work | Speed |
|---|---|
| dispatch inlined, `let` in place | 1.58× today's, measured [S, MEAS §2] |
| compact interpreter | 2.7× today's, predicted from two kernels [S, MEAS §6]; 2.1× if its operations cost half as much again [P] |
| a quarter of the time outside bytecode removed | 1.12× over the compact interpreter; half removed, 1.28× [P] |
| cautious's tier, 1 s run | 1.50× over the compact interpreter; 1.27× if equally dearer [P] |

Interpreter work helps every program on both processors, JIT or not. The tier saves 330 ms of a 1 s run but 26 ms of a 0.1 s run [P]. Start-up, 9–41 ms [S, `alternatives.md`], gains nothing.

Cautious's largest mistake is to leave out runtime operations. Halving their time is worth as much as its tier's bad case. It also helps the tier: with a quarter gone, and safe primitives called directly, 1.50 becomes 1.64 [P]. As modelled, its compiled primitive call costs 14 cycles, the interpreter's 12 [S, MEAS §6].

A reader pays with a second definition of each opcode. Cautious keeps it to one function per opcode, in the order of the interpreter's `match`. Skeptic replaces the enum a reader starts from with packed words. Fast adds backward jumps, watch lists and inlined frames.

## 3. The design I would build

1. **Now:** inline the dispatch function; stop `length` hashing every pair. One pull request, between two GC sub-stages.
2. **Now, one week, outside the repository:** put the C model's `fib`, `tak` and loop through Cranelift on both processors, and time compiling real hot bodies (skeptic's J0, part of fast's J2).
3. **Before GC stage 5e.4:** exact register maps, with cautious's check on every compile. Then `let` in place, no box for a procedure bound once, and cautious's two frame rules.
4. **Beside 5d and 5e:** runtime operations, until the median time outside bytecode falls by a quarter (skeptic's gate). Inline float arithmetic is already 5f.2.
5. **After 5f.2 and the VM part of 5e.2:** keep the loop's pointers in local variables first, as fast says. Then build the 8-byte typed instruction, and keep it only if it adds 1.25×.
6. **Checkpoint:** the owner sees measured figures and allows a trial, or not.
7. **Trial, three to four weeks, never merged:** cautious's tier on the whole suite, compile time included, on arm64, then on x86-64 by wall time. It passes at 1.5×, and at 1.35× without the five call kernels, which otherwise carry the mean [I].
8. **Merge, off by default,** after 5e and 5f: one module, at most 3,500 lines. On by default in the command-line program after 30 clean nights. Embedders ask for it.

The authors' estimates for these parts sum to 26–37 weeks [P]. They rest on judgement: GC stages planned at 35–56 weeks took 17 days [S, `gc-contract.md`]. So limits in weeks (cautious's 15, skeptic's 28) stop nothing. Limit lines, pull requests and CI minutes.

## 4. Unsound or risky

- **Fast and skeptic can lose live frames.** Their calls test only `reg_limit`. A collection gives back stack pages above a recorded end and never looks at the real top (`frame_stack.rs:348–364` [S]; conditions in SRC D1). Cautious fixes it.
- **Their return stubs need eight rules that neither states** [S, SRC D4]. Cautious's one rule replaces them: only a compiled call writes a nonzero return word. A Rust push writes 0 (`:906`) and a tail call leaves the word alone (`:950–984`) [S].
- **Fast and skeptic ship `let` in place before exact maps.** The first prototype gave wrong values that way [S, MEAS §2]. The repaired one keeps the dead parameters of a tail-position `let` reachable until the frame ends, a leak programs do not have today [I, SRC].
- **Fast says entering a loop needs no other metadata.** The loop's head needs a map, and a fresh box each round for a captured, assigned variable; otherwise closures share one [S, SRC D10].
- **Skeptic's J0 limits sit at or below Cranelift's published cost,** 25–50 µs a bytecode [S, LANG B3]. It allows 25, and 150 µs a fragment, which is 20 [P]. Yet 50 instead of 25 slows the tier's runs by 2% at 1 s and 6% at 0.1 s [P, MEAS §7].
- **Skeptic's Gate A passes more easily the worse the interpreter is.** Its 60% forecast omits its own I4; I get 66% [P].
- **Gates with holes.** Cautious passes S3 at 2.2× and drops it under 2.0–2.1×; the pessimistic forecast is 2.1× [P]. Fast's J8, between 1.3 and 1.5, stays merged but off, though its decision 8 says optional code rots.
- **Work that pays only if the tier ships:** fast's J2, J7 and most of J3, up to 9 weeks; skeptic's J0 and J1, 4–6; cautious's S4, 3.

## 5. Where they disagree

| Question | Ruling | Reason |
|---|---|---|
| Typed 8-byte instruction (cautious, fast) or 32-bit words (skeptic) | typed, after timing both | Named fields stay readable, and Track P's non-goal names flat words. But 2.7× rests on words [S, `interp.rs`]. |
| Encoding soon (cautious, skeptic) or after 5e (fast) | after | 5e.2 and 5f.2 edit the same code; the dispatch function alone has 18 heap borrows [P]. |
| Store each result at once (cautious) or only at calls | at once | About 6% [S, MEAS §6] removes stale slots, the typical wrong-code bug [S, `dynamic-jits.md`]. |
| Loops as separate bodies (cautious, skeptic) or backward jumps (fast) | separate | A self tail call already enters at the start. Merge loops if the JIT is refused, as skeptic says. |
| Rebinding: one test a fragment (cautious), discard all code (skeptic), watch lists (fast) | one test | Nothing to invalidate. |
| Wait for the GC plan's row C, one-load globals (fast, skeptic)? | no | Two loads work. A call's second load cost nothing in the model [S, MEAS §9]; for globals that is [I]. |
| Cranelift's long-support line (cautious) or 0.140 and later | long-support | One upgrade a year, no new Rust. The price is a longer overflow check, on x86-64 too, which cautious omits [S, CRAN A4]. |
| Module (cautious, fast) or new crate (skeptic) | module | Internals stay private; no fifth crate with `unsafe`. |
| x86-64 before the merge (fast, skeptic) or after (cautious) | before | Otherwise 8–12 weeks may buy an arm64-only tier. Wall time can show 1.5×, so fast's rented machine is not needed. |
| Compile-cost limit of 25, 30 or 50 µs a bytecode | 50 | Section 4. Also refuse any slower program, or a quarter more peak memory. |

## 6. What only the owner can decide

The project asks its owner only what is hard to undo, one question at a time. Fast asks two engineering questions (4, 6) and bundles three GC decisions into its ninth. Seven remain:

1. **What is the JIT for?** Nobody asks. If for speed, use the gates above; the odds are about even [I]. If to learn from and to show, the limit on readable code should rule instead.
2. **Lift two of Track P's non-goals,** liveness and a compact instruction? No means stopping near 1.6×. I say yes.
3. **The stop rule,** fixed before the trial. I say 1.5×, and no JIT under it.
4. **Is an arm64-only JIT acceptable?** I say no.
5. **Cranelift for good,** about 30 more packages? No proposal says that two Schemes close to this design dropped it for templates, on 2026-10-17 and 2026-12-20 [S, LANG B1, B4]. Only skeptic reports five critical advisories in 2026 that `cargo audit` does not show.
6. **Stop filling new windows in release builds?** It gives 1.50 instead of 1.43, and removes the net under a wrong map. Yes, after cautious's clean month.
7. **Replace GC stage 6 by the trial?** Cautious does not say that stage 6 also settles three kill criteria: K6 (self-tagged floats), K7 (two-load calls) and K11 (returns by jump). I say yes, if the trial carries those kernels and the PRD says who decides them without one.

Only fast says that each week here delays the GC plan by a week.

## 7. What all three miss

- **K9.** Stage 5 must beat the archived stage-4 build by 5%. A 1.35–1.58× faster interpreter would hide any loss, so put it on both sides.
- **Pinned figures.** `let` in place moves collection minimums, Larceny rows and captured bytes. Land it before 5e.4 re-pins them [SRC].
- **#1200 and #1201.** Compiled code is tested against the interpreter, so fix its two known handler defects first.
- **Start-up.** Two name a bytecode cache, the one thing that helps short scripts; nobody plans it. The map check runs on every library load, so every stage needs a load-time gate.
- **Reading.** Which documents change, and where a reader starts.
- **Upkeep.** Nobody prices the added CI lanes. Fast gives neither upkeep nor a line count.
- **Need.** No proposal names a program that is too slow.
- **Unowned work.** The GC plan's K2 counts on box-free `letrec`; no stage owns it.
- **Floats.** K6's kernel must carry the decoded number beside the tagged word, or it misjudges the encoding [S, MEAS §9].

## 8. Not checked

No Cranelift output, x86-64 or Linux figure exists, and the compact interpreter has run two kernels. I read the return rule and the page-loss case; I ran neither. I did not open web sources or live issues. A draft PRD appeared in the checkout while I worked; I did not read it.
