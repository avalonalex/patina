# Judgement: technical soundness of the three JIT proposals

2026-12-23. Tags: [S] read at the source named, [P] computed or run by me, [I] inference. MEAS is `measurements.md` (14:08 version), SRC and CLIF are `checks/source.md` and `checks/cranelift.md`, PLAN is `PRD/GC_PRD.md`. Code paths without a crate are under `crates/patina-vm/src/`. I compiled nothing. I ran the study's scripts and binaries, and small programs of my own.

*Window*: a procedure's registers on the VM's stack. *Map*: which of them the collector must follow at one instruction. *Poll*: the check at each procedure's entry; its word reads 0 while a collection waits. *`ret`*: a frame's return address; 0 means "return to the interpreter". *Handler*: an exception handler.

## Verdict

**Build the cautious proposal's tier, with the changes below.** After every bytecode its frames are the interpreter's, so errors, continuations and collections reach code that already works. Its faults have local fixes. The other two leave out rules that their own return schemes need.

| Proposal | Of 10 | In one line |
|---|---|---|
| Cautious | 8 | The only return rule that survives captured continuations without extra marks |
| Sceptic | 6 | Sound exits and a healthy default of "no", but two frame rules are missing and two gates measure the wrong thing |
| Fast | 5 | The right first experiment, but a return can jump to address 0 |

## Wrong in all three

1. **The zeal lanes would test nothing.** These test runs collect at every poll, so the next collection already waits when one returns (`patina-core/src/heap/gc.rs`, `GcMode::Zeal`) [S]. In each proposal a failed entry check hands the body to the interpreter. So no compiled code would get past its entry, and the lane would pass [I]. After a poll, compiled code must go on past its check, as PLAN §11.2 has it. Every lane must count compiled entries and fail below a floor.
2. **A dead handler would live longer.** When a continuation is resumed, the VM closes finished prompts (the bounds of delimited continuations) but not finished handlers (issue #1200; `runtime/control.rs`, about 1500–1531). Today the next ordinary return removes the dead one: I ran both shapes [P]. Compiled returns skip that step, so a later `raise` could get another answer [I]. Fix #1200 first. Composable continuations have the same fault, which the issue does not mention [P].
3. **Dropping the window fill needs a wider rule.** Today a push writes a harmless value into every register. A map lists an instruction's destination before the instruction has finished. Cautious and fast write a harmless value there first, but only for calls; the sceptic says nothing. An inline `car` that raises, or whose name was rebound, also runs Scheme above the frame, and the collector would follow a stale word. `suspends_after` (`compiler/pass5_codegen.rs`) lists every such instruction, and the write can sit on the slow path. Check builds still fill, and their verifier passes the filler (`patina-core/src/heap/verify.rs`), so the GC lanes would not show this [S, I].
4. **Stage 5's exit test stops working.** K9 asks for 5% over the archived stage 4 build. An interpreter 1.35–1.58 times as fast, merged first, hides any loss [S: PLAN §20, SRC]. Put the same change into the archived build.
5. **K6, the test of self-tagged floats, goes in a circle.** It needs compiled float code, and the last step of 5f waits for it. Fast's J7 waits for all of 5f. Cautious drops stage 6 and has no float test. The sceptic does not say [S: SRC D16].

## Cautious

- **Its stack reserve never fits.** The limit is the granted end (how far the stack may be written before asking) less one largest frame, 512 KiB. A grant leaves at most 256 KiB above the top (`types/frame_stack.rs:320–364`). So every compiled entry would fail [S, P]. One page is enough: before the callee's own check, a caller writes only a header and arguments.
- **Its `ret` is no longer a cache.** PLAN rebuilds `ret` from the frame's code and pc when a continuation is resumed and when stage 7's watermark, a marker planted in `ret`, fires (§11.1, §13). Either would turn a 0 into an address and skip a handler's close. PLAN must change [S, I].
- **Its stop at 30 µs a bytecode is misplaced.** Cranelift's published cost is 25–50 µs. In the study's model 25 µs gives 1.66 in 1 s runs, 50 gives 1.62 and 100 gives 1.58 [P].
- **Its stop rule equals its forecast:** 1.5. The study's range is 1.24–1.66 [S: MEAS §7]. How good Cranelift's code is decides that, and nothing asks before S4, after 9–14 weeks.
- **Version 0.135 costs x86-64 too:** extra instructions in each checked addition. It names only arm64 [S: CLIF A4].

## Sceptic

- **Compiled pushes can lose frames,** here and in fast. Both compare the top only with `reg_limit`. Pages above the granted end are given back, and only Rust pushes raise that mark. After two collections, live frames can read as zero [S: SRC D1].
- **A captured frame forgets its duty.** A frame that must close a handler holds a stub's address in `ret`. A captured copy holds 0, which here means a plain interpreted caller. SRC D4 lists eight cases such marks must handle; cautious needs rules for two, the fifth and the eighth.
- **Gate A measures the wrong factor.** It asks what share of time is bytecode. The share that a gain of 1.5 needs runs from 47% to 79% as Cranelift's code goes from the model's quality to half of it [P]. If the interpreter comes out 15% cheaper than assumed, the share is 55%, under the line of 56%, yet the tier would still gain 1.67 [P].
- **J0 stops at 150 µs a fragment,** about 20 µs a bytecode: below the published cost.

## Fast

- **A return can jump to address 0.** Its returns test nothing. Frames the interpreter pushes hold a stub's address, but captured copies hold 0 (PLAN §13), and it never says who refills them [S, I].
- **"Use paired calls" is another design, not a fallback.** In Cranelift a call returns only to the next instruction of its own function [S: CLIF A16]. Compiled callers would wait on the native stack, and every exit, capture and jump would have to unwind them [I].
- **Arguments evaluated "straight into the callee's window"** lie above the caller's frame. An inline primitive whose name was rebound calls Scheme there and overwrites them. "No later argument makes a call" does not exclude that [S, I].
- **One gain is claimed twice.** J5's inline allocation is also stage 5's bump allocation, which K9 measures (PLAN §19, row 5) [S, I].
- **Its floats are too cheap.** Its scripts charge 5 cycles for a compiled float operation. The model shows about 10 with boxes and 17 self-tagged, or 3 if the decoded number travels along [S: MEAS §9].
- **Watched globals:** an assignment must at once redirect every suspended return into the dropped code (PLAN §13). It says only when to free that code.
- **Loops:** its 3.1 against 8.2 cycles compares with values read from slots. A known self tail call with every result stored takes 2.7 [S: MEAS §3].

## Rulings

| Point | Ruling and reason |
|---|---|
| Returns | Cautious's: 0 means the interpreter finishes. Even a fuller test costs 1–4 instructions and no measurable cycles [S: MEAS §3] |
| Storing results | At once. It costs about 6%, and an exit saves only a pc [S: MEAS §6] |
| Rebound primitives | Cautious's one word, tested where each fragment starts. No primitive a fragment calls can rebind a program's name [S: `runtime/vm_state.rs` 4235–4345, `patina-primitives`] |
| Variant C of globals | Do not wait. A loaded body's binding records never change address [S: `patina-core/src/link_table.rs`] |
| Loops | Self tail calls first. Backward jumps need a map, a poll and fresh boxes [S: SRC D10] |
| First Cranelift test | Fast's: kernels now, on both processors, with K6's float kernel. Then cautious's trial, after the new encoding |
| VM context | An ordinary argument. Cranelift's fuzzer never tests the pinned register [S: CLIF] |
| New encoding | After 5f.2 and 5e.2's VM part, never beside 5f.3 [S: SRC] |
| Compile cost | Judge run time and memory, not microseconds |

**Only the owner can rule on:**

- The gain that keeps a JIT: 1.3, 1.5 or 1.8. Low accepts lasting upkeep for little; high almost surely means none.
- The encoding: a readable enum, or packed words that may be faster.
- The fill: keep it, or rest on exact maps, which widens the ruling on #714.
- Cranelift: none, a yearly line or a monthly one.
- Code memory: `mprotect`, or `MAP_JIT` so that hardened macOS apps can use it.
- On by default or on request; a dedicated x86-64 machine or none.

## Take

- *Cautious:* the return rule; storing at once; a module that one change can delete; caps on lines and weeks; `leave=n` and `stop=n`.
- *Fast:* early kernels with many call sites; `pc` and `fp` as local variables before any new encoding; primitive arity resolved at load.
- *Sceptic:* "no" as the default at each gate; a body that leaves on over a tenth of its entries goes back for good; code size in `(gc-stats)`; the rule on wrong answers after merging.

## What the PRD must add

1. The five shared faults, as rules with tests.
2. Who switches the heap to inline allocation. All three count on it, and no stage lists it. Closures and boxes also need a buffer that compiled code cannot reach today [S: SRC D5, D8].
3. A Rust panic in a helper must not cross compiled code (PLAN §11.2). Check builds panic by design.
4. Cleaning the instruction cache on arm64, which `cranelift-codegen` does not do; frame pointers on for x86-64, off for arm64 [S: CLIF].
5. Check builds keep a stamp in an address's top bits. Compiled loads must mask it; only cautious says so.
6. One comparison for both tiers: the VM polls "at or above" the limit, PLAN "above" [S: SRC].
7. Tracing and debugging keep the interpreter (PLAN §11.2).

## Checked and not checked

- Fragments repeat the code after a join. With `let` in place that adds 8% over 44 programs, counted statically [P], so the study's compile costs stand.
- No Cranelift code exists to test, and nothing ran on x86-64. My figures rest on the study's assumed costs. I did not read the records on other systems.
