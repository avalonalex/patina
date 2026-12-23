# Check of claims D1 to D17 against the repository

Date: 2026-12-23. Tags: **[S]** read at the source named, **[P]** computed, counted or run by me, **[I]** inference.

**Result: 10 confirmed, 7 right in part, none refuted.** The parts that are wrong matter for the design in three places:

1. **D4.** The marked return works only with eight extra rules, and the frame to mark is not the one that opened the
   extent. The search also found two defects in today's VM.
2. **D10.** The liveness analysis already handles a loop. What does not is the list of points that have a map, the
   poll placement and the entry at pc 0.
3. **D8.** Part of the missing work is listed, in #1057. Three pieces of it are listed nowhere.

**What I read.** The checkout `wt-jit`. Its HEAD differs from main `a8469135` only under `PRD/study/`, so every line
number below is `a8469135`'s [P]. `main` moved during the check: stage 5d.3 landed as `20ab39d5` (#1195, 21:18 UTC). It
changed no file of `crates/patina-vm` [P], so the VM findings hold there. It did change `layouts.rs`, `AGENTS.md`,
`PRD/GC_PRD.md` and `docs/GC_DESIGN.md`, so line numbers in those four may have shifted.

**What I ran.** I compiled nothing. I ran the release binary that was already in the checkout (built 12:24 that day) on
small programs of my own, with chibi 0.12.0 and Gauche 0.9.15 beside it. They are in
[`../probes/control/`](../probes/control/), where `run/` below points; the disassembly listings are not kept.

**Words used.** *Window*: a frame's registers. *Extent*: the time a prompt or handler is installed. *Descriptor*: the
heap object that stands for a piece of code. *Poll*: the check at a frame's entry for a posted collection or interrupt.
`vm/`, `core/` and `gc/` are `crates/patina-vm/src/`, `crates/patina-core/src/` and `crates/patina-gc/src/`.

## The table

| Id | Verdict | Exact statement | Source |
|---|---|---|---|
| D1 | confirmed | A collection gives back every stack page above the *granted* end or the first 1 MiB, whichever is higher. It then resets the granted end to the stack's top, rounded up to 256 KiB. The interpreter's push compares with the granted end and raises it. A push that compares only with `reg_limit` leaves it behind, so a later collection can zero pages that hold live frames. **Conditions:** the frames lie above the first MiB, a deeper stack had committed those pages before, and two collections pass: the first lowers the granted end, the second gives the pages back [I]. **A second effect:** `make_room` computes `granted - len` and assumes it cannot be negative. With `len` past the granted end, a release build would wrap and allow any push [I]. | [S] `vm/types/frame_stack.rs:328–335` (`grant`), `:348–364` (`observe`), `:407–412` (`make_room`), `:421` (debug assertion); called from `vm/runtime/vm_state.rs:1280–1291` after every collection; `gc/reservation.rs:213–225`: a page given back reads as zero. Not run. |
| D2 | confirmed | A tail call to code that needs no more registers keeps the window and its `nregs`. Only a growing one rewrites `link`. The root walk sizes the window from `link`, and **overwrites** every register the map does not keep, those past the callee's own count included. So a smaller fixed frame would make the walk write into the header of the frame above it. | [S] `vm/types/frame_stack.rs:950–984` (`replace_top`), `:991–1009` (grown case); `vm/runtime/vm_state/gc_roots.rs:352`, `:394–420` (`scan_window`). |
| D3 | partly | `Return` tests the exit depth (or the stack's base), then writes the value, then tests for finished prompts and handlers. **There is no separate test for a caller that awaits no value:** the bounds check on the register write covers it, and only its cold arm asks. The plan does say a normal return pays nothing, but **only about the stage 7 stack watermark**. It does not claim that for the exit-depth and extent tests. The plan's frame contract never lists those two duties. `docs/VM_RUNTIME.md` does. | [S] `vm/runtime/vm_state.rs:3320–3335`; `vm/runtime/execution_state.rs:707–740`, `:755–775`; `vm/runtime/control.rs:1274–1281`; `PRD/GC_PRD.md:957–966` (the sentence is at 961); `docs/VM_RUNTIME.md:786–817`. |
| D4 | partly | **Lazy sweeping by depth is unsound: right.** The VM once skipped some sweeps, and a dead handler stayed installed for the rest of the program. **Marked return: possible, but not as stated.** The frame to mark is the one that *starts at the extent's recorded depth*: the thunk's or prompt body's frame, or whatever replaces it. The frame that opened the extent is one below. An ordinary return is then free only under the eight rules in the next section. | [S] `vm/runtime/control.rs:1237–1281` (the comment records the past case); [P] probes below. |
| D5 | confirmed | Yes for all three. The captured-variable cell (16 B), the VM closure and the flonum are allocated in the apart lane. So are complex numbers, error objects and ports. The lane's buffer is `LocalAllocator::apart_buf`, whose comment says it is outside the `Mutator` because no compiled code reads it. The `Mutator` holds one buffer pair, for the main lane. The attribute type for inline allocation, `AllocAttrs::BumpPointer`, holds one pair of offsets too, so it cannot describe a second lane. The design document says stage 6 needs that buffer where its code can read it. | [S] `core/heap/block_boxes.rs:76`; `block_closures.rs:186`; `block_numbers.rs:51`, `:69`; `block_conditions.rs:83`; `block_ports.rs:56`; `gc/space/sos.rs:350–352`; `gc/mutator.rs:239`; `gc/attrs.rs:66–85`; `docs/GC_DESIGN.md:3124–3138`. |
| D6 | confirmed | The built descriptor is a header and six words (body, links, constants, meta, unit, store): 56 B plus 8 per constant, rounded up to 16. It has no entry, resume, register-count or arity word. The plan describes 48 B plus constants, with `entry` as its second word and `resume` as its third. A comment on #1055 (2026-12-20) leaves both to the JIT. | [S] `core/heap/layouts.rs:97–110`; `PRD/GC_PRD.md:456`, `:463–470`; #1055. |
| D7 | confirmed | No `WATCHED` flag exists; the only match in the crates is an unrelated static in a test. After an object is made, `store_cell` is the only writer of a cell's value and `set_record_cell` the only one of a record's cell. The other writes are the initial ones of the two allocators. **Note for the design:** `adopt_record` zeroes a record's flags word after it re-points the record, so a `WATCHED` bit kept there would be lost. | [S] `core/heap/block_records.rs:214–219`, `:225–231`, `:240–247`; [P] grep of every slot store in all crates. |
| D8 | partly | **The facts are right.** The heap answers `GcAttrs::ARENA`, and every allocation bumps Rust counters (allocations and bytes, plus counts per kind). **"No open sub-stage lists it" is right only in part.** #1054 (closed) says a bump fast path has no counter and that stress and the census then count on the slow path, and it sends inline allocation to #1057. #1057 moves pacing to the refill and makes stress count polls (5e.4), and retires the statistics keys shaped after the arenas (5e.3). **No row lists:** answering bump-pointer attributes in place of `ARENA`; taking the per-kind counts out of the allocators; putting the apart buffer where compiled code can read it (D5). #1052 leaves freezing the `GcAttrs` types to stage 6. | [S] `core/heap/mod.rs:1355–1363`, `:1381–1383`; `gc/attrs.rs:161–174`; `core/heap/block_pairs.rs:112–113`, `block_objects.rs:280–282`, `block_closures.rs:178–180`; #1052, #1054, #1056, #1057. |
| D9 | confirmed | Both paths check arity before they touch the window, so the error names the calling frame. **Scope:** this holds for closures. A tail call of an intercepted control primitive (`call/cc`, `raise` and the like) pops the frame first and checks its count afterwards, so that error names the frame below. | [S] `vm/runtime/control.rs:4781`, `:4812`; the other path `:4627–4665`. |
| D10 | partly | **Every jump goes forward: right.** Each is patched to a later pc, and 1,305 of 1,305 jumps in 6,366 disassembled code objects go forward. **The maps do not rest on it.** `register_root_maps` repeats until nothing changes, so it handles a loop as it stands. What rests on it is which pcs have a map (`is_suspension_point`, `suspends_after`), where the polls are, and the entry at pc 0. The changes are listed below. | [S] `vm/compiler/pass5_codegen.rs:282`, `:462–525`, `:607–680`; assertions at `vm/runtime/vm_state.rs:3175`, `:3183`, `:3194`, `:3205`, `:3852`; `PRD/GC_PRD.md:1215–1224`; [P] `run/many.dump`. |
| D11 | confirmed | `let` becomes a directly applied `lambda`. No pass treats that shape specially, so pass 5 emits `MakeClosure` and a call. `letrec`, `letrec*`, named `let` and `do` bind the name to `#f` and then assign it. Pass 2 boxes every assigned parameter and every internal `define` with no test for capture. `(letrec ((x 5)) …)` allocates a box although nothing captures `x`. Pass 2's header comment says a box needs both conditions, which is out of date. | [S] `lib/scheme/base/binding.scm:16–24`, `:35–47`; `iteration.scm:6–25`; `vm/compiler/pass1_analysis.rs:161–167`, `:193–196`; `pass2_closure.rs:12–26`, `:378–389`; [P] `run/d2.dump`. |
| D12 | partly | **"Without reusing them" is too strong.** After a non-tail call, pass 4 releases the argument registers and everything above them, and later expressions take them again. **Never released:** the registers of an operator, an `if` test, a non-final `begin` result, a `set!` or `define` temporary, or a tail call's arguments. Parameters and internal defines hold theirs for the whole frame. No pass finds a last use. **The second half is right:** a map keeps a register from its first write to the end of its expression's register range. | [S] `vm/compiler/pass4_registers.rs:237–240`, `:418–473` (its header, `:10`, says "freed on last use", which is wrong); `pass5_codegen.rs:457–461`, `:1001–1019`; [P] `run/c.scm`, `run/d2.dump`. |
| D13 | partly | **345 is right.** By handler: 323 take only the context, 6 are higher-order, 13 are resumable, 3 are resumable built-ins. **About 290 is slightly high: 281 by a strict reading.** Of the 323, 36 do port or file input and output, 4 are control primitives the VM intercepts, and 2 end the process. Counting calls that never wait (such as `char-ready?`) as safe gives 285 to 290. **Trap:** `PrimitiveFn::class()` answers `Leaf` for all 323, `read-char` and `raise` included, so it cannot be used as the list. | [P] count of registrations by script (`prims.py`), matching the disassembler's index `gc#339`; [S] `crates/patina-primitives/src/registry.rs:785–794`, `:870–886`. |
| D14 | confirmed | One bit per primitive, held by the VM's state, is only ever set. Every inline opcode and every direct primitive call tests it. **Condition:** it is set only when the binding replaced *held* the primitive. A library that leaves `car` out of its import and defines its own sets nothing. Measured on a loop of 5 million `car` calls in the main program: 145 ms; 272 ms once an imported library redefines `car`; 145 ms if that library excluded `car` first. | [S] `vm/runtime/vm_state.rs:250`, `:911–937`, `:2963–2981`, `:4254–4361`; [P] nine interleaved runs each, whole-process medians 155, 282 and 155 ms. |
| D15 | confirmed | As stated. Row C is outside the totals, at about 2 to 3 weeks. | [S] `PRD/GC_PRD.md:230`, `:231`, `:2452`. |
| D16 | partly | The rows do name each other over K6, but **only the closing of 5f (5f.6) waits**, not 5f. #1058 says 5f.1 to 5f.5 are not blocked, and its open question Q1 offers two ways out: close 5f on the other four clauses, or keep the switch off until the spike has read the fifth. The spike runs on an unmerged branch beside stage 5. The freeze does need 5f.3's tag map. So there is an order that works: 5f.1 to 5f.5, then the spike's kernel, then K6's verdict, then the freeze. | [S] `PRD/GC_PRD.md:2450`, `:2453`, `:2609`; #1058 (gate and Q1); #1052 (stage 6 beside stage 5). |
| D17 | confirmed | `AGENTS.md` names `patina-gc`, `patina-core`, `patina-vm` and `patina-tree-walker`. **But the GC plan and the GC design already add "the JIT crate"**, so only `AGENTS.md` is behind. A JIT inside `patina-vm` would need no change. What enforces the rule is each safe crate's own `forbid(unsafe_code)` and a clippy setting in the four crates' `Cargo.toml`. | [S] `AGENTS.md:237`; `PRD/GC_PRD.md:1071–1074`; `docs/GC_DESIGN.md:4323`; `Cargo.toml` of gc `:62`, core `:86`, vm `:51`, tree-walker `:50`. |

## D4: where a marked return fails, and the rule each case needs

The scheme: set a mark in the frame that starts at an extent's depth, and point its `ret` at a stub that closes the
extent. Every other return tests nothing. Today every return tests, so of these cases only the fifth goes wrong now.

| # | Case | What goes wrong | Rule |
|---|---|---|---|
| 1 | **A tail call that needs a larger window** | The grown path rebuilds `link` from distance and count and drops its flags. So do the capture copy and the append of a captured stack, for their outermost frame (`frame_stack.rs:1003`, `:669`, `:1153`). | Each of the three carries the mark. |
| 2 | **A control or resumable primitive in tail position** | It pops the marked frame and pushes another at the same depth: `call/cc`'s procedure, the raise stub, the stubs of `force`, `dynamic-wind`, `call-with-values` and a composable invoke, a prompt's body (`control.rs:4627–4665`, `:2427–2457`, `:3912–3943`). | The new frame inherits the mark. After a `raise-continuable` in tail position, the handler is put back at the stub's own depth (`vm_state.rs:3452–3456`), so the stub's return must close it. |
| 3 | **A composable continuation** | Its outermost frame lands at a new depth with a fresh `link`. It can carry extents that start exactly there, and it can replace a frame that was marked. | The outermost frame's mark is its own *or* that of the frame it replaces. |
| 4 | **An extent whose thunk is not a closure** | A continuation used as a prompt's body pushes frames that nobody marked. | After the call, mark whichever frame starts at the extent's depth. |
| 5 | **`call/cc` arrival** | The restored stack can hold an extent whose frame was already gone at capture. Arrival closes such prompts, but not handlers (`control.rs:1498–1518`). | Arrival closes both. **Today's VM is already wrong here.** With marks it would be worse: no later return would ever remove the handler [I]. |
| 6 | **Abort** | The abort's stub starts at the prompt's depth. An outer handler can have the same depth. | Always mark the stub, in the live stack and in the copied one. |
| 7 | **Nested driver loops** | A return at the running loop's exit depth must leave the loop and close nothing (`control.rs:1260–1267`). Which depth that is changes at run time, and a re-entered continuation can put an unmarked frame there. | The stub asks for the running loop's exit depth first. Every frame that starts at an exit depth needs a mark too, also after a re-entry. |
| 8 | **Two users of `ret`** | Stage 7's watermark swaps `ret` as well, and the plan says nothing else overwrites it (`GC_PRD.md:957–966`). Invalidation recomputes `ret`. | One stub serves both flags, and both keep the real target as `(code, pc)`. |

**Not failures.**

- `dynamic-wind`: its record is popped by an instruction, not by depth.
- The handlers put back for a thunk that a jump runs: they are clamped to the depth of the jump's own stub, below the
  thunk's frame, and arrival replaces the whole list (`control.rs:1650–1674`).
- A mark left behind after its extent is gone: it costs one empty sweep.
- `call/cc` in a non-tail position.

**A simpler form that needs none of the first seven rules [I].** Keep one word, a *return floor*: the deepest of the
running loop's exit depth, the top prompt's depth and the top handler's depth. A return to a depth above the floor has
no duty. Any other return takes today's path. Today's sweep also starts from the top entry of each list
(`execution_state.rs:1112–1130`), so the two top depths suffice. It costs a load, a compare and a branch on each return,
and stage 7's watermark could fold into the same word. The word must be kept current wherever an extent opens or closes,
a continuation arrives or a nested loop starts or ends. Case 5's defect still needs its own fix. I did not measure it.

**Probes** [P]. All on the VM, the tree-walker, chibi and Gauche unless noted.

| Program | Shape | VM | The others |
|---|---|---|---|
| `t9` | a handler's thunk whose tail expression is `(call/cc (lambda (k) (k 1)))`, then a raise | `((1 inner))` | `((1 outer))` |
| `t3` | the same as an early exit from a loop | `((3 inner))` | `((3 outer))` |
| `t1`, `t1b` | the same thunk's continuation re-entered later | `(inner)` | `(outer)` |
| `t7` | how long it lasts | the dead handler answers every later raise until that procedure returns | never |
| `t8` | the same exit, then `(error "real error")` under `guard` | "exception handler returned from non-continuable exception" | "real error" |
| `t2`, `t2g` | `raise-continuable` inside a prompt, handler outside it, then a second raise | "unhandled exception: 2" | tree-walker and Gauche (with its `reset`): `(((h 1)) (h 2))`; chibi does not define the procedures |
| `t4`, `t5`, `t6` | rules 6, 3 and 1 | right | tree-walker right; no outside run |

**The two defects, in short.**

- *A handler stays installed after its thunk is left through `call/cc`.* Cause: case 5. It needs the continuation to be
  called: with `(call/cc (lambda (k) 1))` in its place the answer is right [P]. #176 fixed the prompt half only.

  ```scheme
  (define (test)
    (let ((v (with-exception-handler
               (lambda (e) 'inner)
               (lambda () (call/cc (lambda (k) (k 1)))))))
      (list v (raise-continuable 'oops))))
  (with-exception-handler (lambda (e) 'outer) (lambda () (list (test))))
  ; VM: ((1 inner))    tree-walker, chibi, Gauche: ((1 outer))
  ```
- *A handler installed outside a prompt is gone after a continuable raise inside it.* Cause: the handler is put back at
  the prompt's depth and goes when the prompt's body returns (`control.rs:1049–1070`).

I found no issue for either, and filed none. (Both were reproduced and filed the same day:
[#1200](https://github.com/avalonalex/patina/issues/1200) and
[#1201](https://github.com/avalonalex/patina/issues/1201).)

## D10: what a backward jump would change

| Part | Today | Change |
|---|---|---|
| **Maps: the analysis** | `register_root_maps` re-queues a pc whose set grew | none |
| **Maps: which pcs have one** | pc 0 and the pc after each instruction that can suspend; a jump is not one | the loop header needs a map. Without one, a check build panics, and a plain release build keeps the whole window. |
| **Maps: what they keep** | no retirement is recorded for a tail call, since the frame ends there | retire the body's temporaries at the back edge. Otherwise the header's map keeps them from one round to the next. That only retains garbage; it is not unsafe [I]. |
| **Polls** | none on a jump. The loop's comment (`vm_state.rs:2593–2594`) and five assertions say why. | a polling back-edge instruction, or a poll whenever the target is not ahead |
| **pc 0 entry: boxes** | each round enters at pc 0, whose prologue makes a fresh box for each assigned parameter | the header must do the same for a loop variable that is assigned and captured. Otherwise closures made in different rounds share one box. |
| **pc 0 entry: tier-up** | each round passes the entry, so a counter and `desc.entry` there suffice | a loop that never leaves needs an entry at its header. The plan has none. |
| **Interrupts** | an error at a poll is located at the pc before the frame's (`vm_state.rs:2890`) | at a header that is the instruction before the loop, so the location would be wrong [I] |
| **`PRD/GC_PRD.md` §12** | line 1215 says codegen emits forward jumps only; the table has no back-edge row for the interpreter | reword 1215–1217, add the row, and settle how `ticks` counts it (1232–1239) |
| **Other documents** | `docs/GC_DESIGN.md:3587`, `docs/VM_COMPILER.md:380` | the same |

## Front-end changes against the open sub-stages (5d.4 to 5g)

5d.3 has landed, so the list starts at 5d.4. **Only 5f.2 names compiler files** (`pass5_codegen.rs`,
`primitive_calls.rs`, `instruction.rs`), and it can start at any time. The VM's runtime files are named by 5d.5, 5d.6,
5e.2, 5e.8, 5f.2, 5f.3 and 5f.4 [S, the issues' tables]. No open pull request touches `patina-vm` today [P].

| Change | Overlap | Risk | When |
|---|---|---|---|
| **Inline `dispatch_one_instruction`** | One attribute in `vm_state.rs` | No design conflict. It moves the baseline of every later comparison. Stage 5's exit is judged against the archived stage 4 build (K9), so a gain this large (the study measured 1.35 times) would hide a loss [I]. | Its own PR, between sub-stages. At the exit, compare with it on both sides or on neither. |
| **Compile `let` in place** | Passes 1, 4, 5 and a new pre-pass; meets 5f.2 in pass 5 | Fewer closures and calls, so every collection minimum pinned by allocation count moves, and so do the Larceny rows. Windows change size, and so do captured bytes, which 5d.6 and 5d.8 hold to "never above the basis". Today a tail-position `let` replaces the frame and frees dead parameters. In place they stay live to the frame's end, unless liveness is real [I]. | Before 5e.4, which re-pins every stress figure anyway. With or after real liveness. |
| **`letrec` without cells** | Passes 1, 2, 4, 5 | No sub-stage owns these files. K2's row in the plan counts on this change to cut the write barrier's cost, but no stage or issue owns it. The study's prototype finds the procedure in its own frame, so it writes no closure after making it; mutually recursive procedures keep their boxes there. A version that patches closures needs a store function of its own, and later a barrier; the closure's layout allows it. | Any time; before stage 7 measures the barrier. |
| **Real liveness in pass 4** | `pass4_registers.rs`, `register_root_maps`; meets 5f.2 in pass 5 and 5d.6 through what a capture keeps | No design conflict. A wrong map frees a live value, so it needs the check-build and zeal lanes. | Before or with `let` in place |
| **Compact instruction encoding** | `instruction.rs`, pass 5, `primitive_calls.rs`, every dispatch arm, the stubs, the disassembler and the tracer | **The largest collision.** 5e.2 edits the VM's 93 heap borrows in `vm_state.rs` and `control.rs`; 5f.2 to 5f.4 edit the same arms [P, grep]. | After 5f.2 and after 5e.2's VM part. Never open beside 5f.3, which must land alone. |

## Other facts that bear on the design

- **The plan's poll and the VM's differ at the exact limit.** The plan's compiled check is "top above limit"
  (`GC_PRD.md:1221`); the VM polls at "top at or above limit" (`vm_state.rs:2745`). The two tiers would refuse a stack
  one frame apart. [S]
- **`link`'s flag bits are unused today**, and its readers already ignore them, but its writers drop them (case 1).
  A JIT mark would be the first user, ahead of stage 7. [S] `frame_stack.rs:115–132`
- **D1 has a small fix.** `observe` could keep everything below the stack's top as well, and compiled code could raise
  the granted end when it hands the stack back. Or compiled pushes compare with the granted end. [I]
- **Comments that are out of date:** pass 2's header (boxing), pass 4's header ("freed on last use") and
  `compiler/mod.rs:11` ("linear-scan"). [S]

## What I could not check

- D1's page loss and the wrapped compare: both need compiled pushes, so I only read the code.
- Racket and Guile are not installed. The prompt defect (`t2`) has Gauche's `reset` as its only outside answer.
- Everything marked [I] about stage-exit figures. I built no variant and ran no lane.
- The strict count in D13 depends on what "blocks" means. I took every port and file operation as able to block.
