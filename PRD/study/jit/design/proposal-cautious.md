# The cautious JIT: the least that is worth building

*2026-12-23, against `main` at `a8469135`.*

**Sources.** M2 is section 2 of `measurements.md`; GC, PS, CA, CP, DJ, SC, AL and PT are the records `gc-contract`, `patina-source`, `cranelift-abi`, `cranelift-project`, `dynamic-jits`, `scheme-compilers`, `alternatives` and `platform-testing`; PRD is `PRD/GC_PRD.md`. [S] I read in the source, [P] I computed, [I] I infer. Paths are under `crates/patina-vm/src/` unless they say otherwise.

## 1. Thesis and expected gain

Make the interpreter and the bytecode compiler good first. Then try one small compiled tier for three weeks. Build it only if it beats that interpreter by 1.5 times, and shape it so that one pull request can delete it.

|Step|Speed|Evidence|
|---|---|---|
|Dispatch inlined, `let` in place|1.58× today's VM|measured, 36 programs [M2]|
|Compact interpreter|2.7× today's VM|predicted [M6]|
|This tier over that interpreter, 1 s runs|1.50×; 1.27× if compiled operations cost half as much again|predicted, 28 programs [P]|

The last row is the study's script [M7], compiling at 25 µs a bytecode, with the dearer costs of a simpler design: 5.5 cycles for a call and 14 for a primitive, not 4 and 6. The study's costs give 1.70. Without four call kernels I get 1.34; in 0.1 s runs, 1.35. First tiers elsewhere gained about 1.6 [DJ, summary, median]. The odds are even at best [I], so the plan must be worth doing if the trial fails.

It is: ln 2.7 over 8.5–13 weeks is 0.08–0.12 a week; ln 1.5 over the tier's 13–18 weeks is 0.02–0.03 [P, on my estimates]. The interpreter's gain also reaches cold code, x86-64 and hosts that forbid a JIT.

## 2. Before any code generator

1. **Inline `dispatch_one_instruction`** (`runtime/vm_state.rs:2985`): one attribute, 1.35 times [M2]. Replace the `HashSet` in `list_len` and `is_list` (`patina-core/src/heap/mod.rs`, near 3518): 25% of `paraffins` [M8].
2. **Derive the root maps from real liveness.** Today they come from ranges of allocated registers (`register_root_maps`, `compiler/pass5_codegen.rs:462`), which gave the first `let` prototype wrong values after a collection [M2]. Jumps only go forward [S], so one backward pass suffices. A forward pass then checks, on every compile, that each listed slot was written on every path; a call's own destination gets an immediate first.
3. **Compile `let` in place, and drop the box of a procedure bound once.** The second saves only 5% of instructions [M2], but section 6 needs it.
4. **Fix two frame rules,** or compiled pushes can lose frames [GC4, G1–G2]. `reg_limit` becomes the lower of the stack's cap and its granted end, less one largest frame. Every tail call writes its callee's register count.
5. **Shrink `Instruction` from 40 bytes to 8.** It stays a Rust enum with named fields, run by one `match`. Call arguments take consecutive registers instead of a `Vec`, and `link`, which only the rebound path reads [S], moves to a side table.

Step 2 makes step 3 safe. Step 3 decides which instructions exist, so the encoding follows it, and compiled code, which stores pcs, follows the encoding. A JIT judged against today's VM would take the credit for all of it. Step 5 starts by timing the enum against packed 32-bit words, on which the 2.7 rests [M3, S].

## 3. Tiers

Two: the interpreter and one compiled tier. The tier guesses nothing, so nothing it compiles is ever invalidated or recompiled. Optimising tiers cost about ten times as much [DJ, summary]. The next gain belongs in the bytecode compiler: inlining gave 1.24 times elsewhere, and turning local procedures into blocks 1.41 [SC6, medians].

## 4. Unit and source form

The unit is one procedure body. The source is its bytecode, whose pcs are the resume points; no other form survives loading [PS6]. The translator cuts the body after each non-tail call. Each piece, a *fragment*, becomes one Cranelift function in the `Tail` convention, where a tail call is always a jump. A hot body has two, of 7.5 bytecodes on average [M5]. The last is compiled first, so each return address is a known constant.

Of the 45 opcodes emitted today, 33 compile inline. Four (`MakeClosure`, `AllocCell`, both `CallPrimitive`s) call a *door*: a Rust function that can neither run Scheme nor collect. Eight leave for the interpreter: `StoreGlobal`, `Define`, `PushWind`, `PopWind`, `Apply`, `TailApply`, `CallWithValues`, `TailCallWithValues` [P, PS1].

**One rule replaces most of the usual machinery: each result goes to its frame slot at once, and later reads in the fragment take it from a register.** At every bytecode boundary the frame is the interpreter's, and an exit saves only a pc. Hermes had 108 places where a slot could be stale [DJ, summary]; here there is none. The price is about 7%: storing late would give 1.61 instead of 1.50 [P].

## 5. Frames, calls, returns, tail calls, window fill

The frame is the interpreter's, unchanged: `ret` at `fp+0`, `link` +8, `code` +16, `meta` +24, closure +32, registers from +40 [PRD 11.1]. The code descriptor gains two raw words after its seven: `entry`, a code address, and `shape`, the argument and register counts. An uncompiled body's `entry` is a stub that returns to the interpreter, so no caller tests it.

- **Enter and leave.** The interpreter's loop stays the driver and calls `enter(target, fp, value)`, a small generated function. Fragments jump to each other, so the native stack stays one call deep. Each leaves by returning `(reason, fp, pc)`, which one Rust function, `resync`, hands to `FrameStack`.
- **Call.** Test the tag, load the descriptor, compare `shape`; a mismatch leaves at this pc. Store the next pc in `meta`, write the callee's header and arguments, with `ret` the next fragment's address, and jump to `entry`.
- **Callee's entry.** Compare the window's top with `reg_limit` (`Mutator` 0x30): stack check and poll in one. On failure, leave at pc 0.
- **Return.** Load `ret`. If it is 0, leave, and the interpreter's `Return` takes over. Otherwise jump there with the value.
- **Tail call.** Compare `shape` first. Then write arguments, `code`, closure and register count, and jump.

Only a compiled `Call` writes a nonzero `ret`. Rust pushes the frame above every handler and prompt (`runtime/control.rs:923`, `:3595`), under every nested loop and for every stub, and Rust writes 0 [S]. So a return that must close a handler or end a loop always reaches the interpreter. A capture writes 0 into its copies (`retire_snapshot`) [PRD 13]. That replaces frame flags, return stubs and resume tables; check builds assert it.

**Window fill.** A push fills the new window today [PRD 11.1]. With vector stores a `fib` call takes 10 cycles, without the fill 5.4 [M3]. Step 2's check makes it needless; decision 4 drops it.

## 6. Loops

A loop is a procedure that tail-calls itself. After step 3 the callee is the frame's own closure, so the call becomes a poll and a jump back inside one Cranelift function, or a jump through `entry` if an ordinary call lies between. The entry counter counts these calls and trips at pc 0, where compiled code begins, so a running loop enters at its next turn. Backward jumps in the bytecode would add a poll, a fixpoint for liveness and entries in mid-body [SC, design 5].

## 7. Globals, primitives, guards, rebinding

- **Globals.** A binding record never moves [S], so its address is a constant; two loads and an unbound test follow. One emitter function holds this, so the tier need not wait for variant C, which saves a load.
- **Inlined primitives.** Fifteen have opcodes [S, `compiler/primitive_calls.rs`]. One word on the VM gets a bit for each, set where `mark_shadowed_primitive` sets today's. A fragment tests it once, at its start. That suffices: only `StoreGlobal`, `Define`, imports and host definitions rebind a name [S], and those run in the interpreter. Rebinding is for good [PS4], so a body whose test fails stays interpreted. A test at every use costs Gambit about 13% [SC6].
- **Other primitives.** The 323 that take only the context share one door, slow and float arithmetic included; the other 22 leave [PS4].
- **Allocation and stores.** `cons` is inline once 5e allows it, and leaves when the buffer is full. Stores are inline while the heap's barrier is `None`, else they use a door, so generations need no change here.

## 8. Errors, exits, resuming

Compiled code never raises. A failed test returns its pc; the interpreter runs that instruction again and raises today's error with its source line. This is safe because each instruction tests before it changes anything. A door parks its error on the VM and the loop routes it.

After an exit the interpreter carries on, and enters compiled code again at the next call, self tail call, or return to a nonzero `ret`. So no collection, raise, capture or nested loop ever finds compiled code on the native stack. Other JITs' stack maps, unwinding and frame rebuilding do not arise.

## 9. When to compile

Each body counts its entries down, self tail calls included, from 6,000 for each of its bytecodes (`fib`: 78,000), at about 3 instructions a call [PS7]. At zero the interpreter compiles the body if it has not, and enters it. `fib` repays its compile after about 50,000 calls [P: 13 × 25 µs × 4 GHz ÷ 26 cycles saved]. With this threshold none of the 28 programs runs over 2% slower than interpreted, even for 0.03 s [P]; at 1,000 entries `compiler` ran 2.7 times slower [M7]. S4 resets the number.

Compiling runs on the heap's own thread: 4 ms of a 1 s run in the median program, 36 at most [P]. A second thread could at best give 1.58 instead of 1.50 [P], and would make tests unrepeatable.

A body over 500 bytecodes stays interpreted, since it would take 12.5 ms; the largest hot one has 302 [M5]. Code stops at 8 MiB a heap, sixteen times what `compiler` needs at 91 bytes a bytecode [P from M1, DJ1]. If Cranelift panics, catch it and never try that body again [CP3].

## 10. Code memory and freeing

A heap maps 64 KiB chunks from its first compile on. Each body holds a counted reference to its chunk until its unit is released (`patina-core/src/heap/code_store.rs`); the last one unmaps it. Bodies are never replaced, so there are no epochs or free lists. Rust compiles and frees only when no compiled code is running, so a whole chunk can change protection. New code runs interpreted first, so an `eval` loop cannot flood it.

## 11. Platforms

- **`mprotect` first, on both systems.** A pair of changes costs 0.5–3.7 µs against 100–500 for a compile [PT, summary]. A hardened macOS app is killed when it runs such code [PT1.4], so embedders must ask for the JIT, and `MAP_JIT` waits for a host that needs it.
- **arm64 first, macOS and Linux.** A fragment there needs no native frame, or three instructions with a door; x86-64 always pays four [CA2].
- **x86-64 Linux** follows through its own gate. **x86-64 macOS** stays interpreted, since Apple is ending it [PT1.4].
- Where executable memory is refused, programs run interpreted and `(gc-stats)` says so.

## 12. The code generator

Cranelift's `codegen`, `frontend` and `native` only, about 28 new crates [CP6], behind a Cargo feature. The tier is a module, `crates/patina-vm/src/jit/`, so `unsafe` stays in its four crates.

- **Version:** the long-support line, 0.135.12. Rust 1.97.1 builds it, and it gets fixes until 2028-08-20 [CP1]. PT asks for 0.138 because of a cache-cleaning crate and branch-target marks; I use neither [PT2].
- **`opt_level=none`.** 0.139's known miscompile sits in passes that `none` skips [CP2–3], and `speed` gained the closest project nothing [CP4]. The verifier runs in tests only.
- **No relocations:** every call is indirect and every address a constant [CP3]. The context is an ordinary argument; the pinned register costs a move a read and has open bugs [CA3, CP2].

Nothing would make me replace Cranelift: if it fails, the tier goes. Templates of our own mean 4,000–8,000 lines, mostly `unsafe` [AL3], for about the same speed [M, summary].

I expect 2,000–2,500 code lines [I]; PS8's 3,100–4,800 include invalidation, resume tables and 25 shims. Each opcode gets one emitter function, in the order of the `match`: the interpreter is the specification.

## 13. Testing

- `PATINA_JIT=eager` compiles each body at its first entry. Tests build interpreters in one place [PS8], so one variable re-runs chibi, Larceny, the 68-row control matrix and the stress and zeal lanes.
- `leave=n` forces an exit at every nth test; `stop=n` compiles only n bodies, to find a bad one by halving.
- In check builds two emitter functions, for heap loads and slot reads, strip address stamps and trap on `DEAD_SLOT` [GC4, G6].
- CI also builds without the feature, and gains an arm64 Linux lane.
- A program generator (#587) runs nightly: VM, tree-walker and later eager mode must agree. Racket's found nine bugs in two days [PT5.2].

## 14. Stages

Weeks are sizes, not dates: stages 5a–5c, planned at 35–56 weeks, landed in 17 days [GC2].

|Stage|Gate|Weeks|Waits for|
|---|---|---|---|
|**S1** Decisions 1–2; baselines, the C model on x86-64 among them; step 1|≥1.3× today (cycles, geomean)|1–2|nothing; start now|
|**S2** Steps 2–4|≥1.6× today; stress and zeal green|4–6|nothing; start now|
|**S3** Step 5; program generator|≥2.2× today; suites unchanged|4–6|S2; measured again after 5e|
|**S4** Trial on an arm64 branch, then thrown away|section 16, rows 1–3|3|S3, decisions 2–4; replaces GC stage 6|
|**S5** Tier merged, off by default|eager lanes green; S4's gain kept|8–12|5e, 5f, GC decisions 20 and 25; not row C or stage 7|
|**S6** On by default in the command-line program|30 nights without a difference|2–3|S5; x86-64 repeats S4's gate|

Total 22–32. S1 to S3 stand alone; S4 leaves only an answer, so it gets three weeks. If it fails, the project still has a VM 2.2 times as fast, a program generator and no new dependency.

## 15. Owner decisions

1. **Track P's non-goals.** (a) Keep all: S1 and `let` in place only. (b) Lift liveness-based allocation and a compact typed instruction. (c) Lift threaded dispatch too: 15–25% fewer cycles in two kernels [AL1.4], but the readable loop goes. *(b).*
2. **The stop rule:** 1.3, 1.5 or 1.8 times over S3. A low one accepts a permanent cost for a gain few notice; a high one almost surely means no JIT. *1.5, fixed before S4.*
3. **The dependency.** (a) None, so no JIT. (b) The long-support line: one upgrade a year, but two more instructions in each arm64 addition [CA4]. (c) The monthly line: the reverse. *(b).*
4. **Filling pushed windows.** (a) Keep it: safe even against a wrong map, but 1.43 instead of 1.50 [P]. (b) Drop it in release builds; a pc without a map must then stop the program. *(b), once step 2's check has run clean in every lane for a month.*
5. **Code memory** (GC decision 20). (a) The plan's `MAP_JIT` reservation, slabs and epochs. (b) Section 10: smaller, but no use in a hardened app. *(b), until such a host asks.*
6. **GC stage 6.** (a) Spike and ABI freeze as planned. (b) S4 instead, freezing nothing: the ABI's only user lives in the same crate. *(b).*

## 16. Kill criteria

On an M-series Mac: cycles from `time -l`, ten interleaved rounds, the study's 36 programs, compile time included.

1. S4 gains under 1.5 times over S3 (geomean, 1 s runs): stop.
2. A program stays over 3% slower than interpreted, at 0.1 s or 1 s, after one round of repair: stop.
3. Compiling costs over 30 µs a bytecode (median, verifier off), or adds a quarter to a program's peak memory: stop.
4. S5 passes 3,500 code lines or 15 weeks: delete.
5. Built in but switched off, the feature costs the interpreter over 1% in instructions: fix before merging.
6. A second wrong answer within 90 days of default-on: off again. A third: delete.
7. A Cranelift upgrade takes over a week, or a miscompile on our targets stays unfixed for 30 days: off.
8. S3 adds under 1.25 times over S2: drop the encoding, keep S2.

## 17. Left out

- **A second tier, type profiles, inline caches, `WATCHED` cells:** each needs invalidation, the hardest part to test.
- **Native call and return:** if fragments lose, the JIT ends.
- **Unboxed floats:** float programs gain only 1.16–1.28 here [P]; primitives and boxing limit them.
- **Background compiling, eviction, code on disk:** the threshold makes the first two pointless; start-up is a caching problem.

**Not checked.** No Cranelift code was generated, the compact interpreter has run only kernels, and nothing ran on x86-64. My costs are assumptions: they put `fib` at 13 cycles a call, where the study's C model ran between 5.4 and 17 [P, M3]. The cost of entering and leaving is unknown; S4 measures it first. Weeks and line counts are my judgement.
