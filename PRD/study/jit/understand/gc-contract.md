# The GC redesign's plan as the JIT's contract: an audit

**Read on 2026-12-23**, on `main` at `a8469135` (2026-12-23): `PRD/GC_PRD.md` in full (2,949 lines);
`docs/GC_DESIGN.md`, `docs/VM_RUNTIME.md` and the source where they show what is built; the study records of
2026-09-30 to 2026-10-01 under `PRD/study/gc/`; and the GitHub issues under Sources. Nothing was built, run
or measured.

**Citations.** L*n* is line *n* of `PRD/GC_PRD.md` at that commit. `fs:` is
`crates/patina-vm/src/types/frame_stack.rs`, `vs:` is `crates/patina-vm/src/runtime/vm_state.rs`, `GD:` is
`docs/GC_DESIGN.md`. [S] read at the source, [R] reported by a study record, [I] inference, [P] counted or
computed here. Sections 1, 2, 3 and 5 are [S] at the lines given unless tagged.

## Summary

- **The contract is usable.** Section 1 numbers its 64 obligations for the JIT plan to cite. Of the October
  study's nine gaps (`followup/contract/jit.md` §7), seven are closed, one waits for the spike, one is open
  (G22).
- **What is missing lies between the PRD and the VM built since stage 4d.** Four omissions would lose or
  corrupt frames: the stack's granted end (G1), windows that never shrink (G2), work at each return (G3) and
  the pc at ordinary calls (G5). Each has a small fix.
- **The ABI describes one allocation buffer; the heap uses two.** Closures and flonums, 53.9% of the VM's
  allocations, bump the one compiled code cannot reach (G7).
- **Three things the contract relies on are not on `main`, and no stage owns them:** the descriptor's
  `entry` and `resume` words, the `WATCHED` flag, and attributes that allow inline allocation (G8–G10).
- **A spike can start now**, except its flonum part, once decisions 20 and 25 and the Cranelift dependency
  are ruled on.
- **The first merged stage waits for stage 5's exit, stage 6's freeze and row C;** row C waits for decision
  3.
- **Stages 5f and 6 wait for each other over K6** (G11). Splitting stage 6 resolves it.
- **No JIT kill criterion has been read.** K2's JIT arm has no stage, K11 has no defined baseline, and no
  threshold has a derivation.
- **One quoted number is wrong,** the back-edge poll's 0.3–1.9%; the others checked match their records.

## 1. What the plan obliges a JIT to do

SP is a suspension point: any call that is not `Leaf`.

**Frames and publication**

- **FR1** At every SP each Scheme value is in a VM frame, tagged: §11.2 L975–976, §6 L413–418, §14
  L1790–1791.
- **FR2** No Cranelift stack maps, frame walker, unwinder or `stack_switch`; no derived pointer across an
  SP: L976–977, L1787–1793.
- **FR3** One 40 B header, registers from `fp+40`; `ret` is a raw cache, 0 in interpreter frames and
  captured copies: §11.1 L923–937.
- **FR4** Values cached in SSA are stored before each SP; tier 2 may unbox inside a block but publishes
  tagged words: L979–981.
- **FR5** `pc` (29 bits) and `ap` are published at every `Transfer`: L936–937, L992.
- **FR6** A push writes an immediate into every non-parameter slot; in a plain release build a tail call's
  reused window is exempt, for a JIT too: L952.
- **FR7** Liveness maps are the bytecode compiler's; every suspended pc has one: L953.
- **FR8** A collection overwrites dead slots, so nothing may live in a slot its map retires: L954.
- **FR9** Frames never move; a tail call copies `link` and `ret`; any write into, or activation of, a
  suspended frame goes through `return_into`: L909, L958–967.

**Helpers**

- **HE1** Each is `Leaf` or `Transfer`, perhaps `NoAlloc`, in a checked table built at stage 6: L983–987.
- **HE2** `Leaf` never collects, runs Scheme, transfers, blocks or enters a safe region; its error is a
  status, raised on a `Transfer` path: L991, L571.
- **HE3** `Transfer` publishes, services events and answers continue-or-target with a value; the fragment
  reloads: L992.
- **HE4** Only the runtime's own helpers may be `NoAlloc`: L557–560.
- **HE5** Rust panics stop at the helper boundary: L1013–1015.
- **HE6** `reference-barrier` stays an opaque helper: L656.

**Calls, returns, entries, tier-up**

- **CA1** `CallConv::Tail` fragments are the only baseline: L977–979.
- **CA2** A result is the resume entry's first argument (`x2`, `rdi`): L945–946.
- **CA3** Rust enters through a trampoline that saves, sets and restores the pinned register: L1008–1011.
- **CA4** `(code, pc)` is the authority; `ret` is re-derived from `desc.resume[pc]`: L1334–1335.
- **CA5** Tier-up and invalidation are `Transfer` helpers that write `desc.entry` as data: L992, L1000–1001,
  L1335.
- **CA6** An attached debugger hook pins the interpreter: L1017–1021.
- **CA7** So does a nested entry beneath a `Cx`, and an FFI callback: L1038–1040, L1114–1115.

**Embedded addresses and invalidation**

- **EM1** Four embeddable cases; anything else is one load from the descriptor's constants: L994–999.
- **EM2** Never embed the `Mutator`; never patch code outside `install_code`: L999–1001, L1788–1789.
- **EM3** Inline caches sit in a traced per-body table, hold only non-moving references and immediates, and
  take descriptors through `CodeStore::escape`: L1003–1006, L714–717.
- **EM4** Depending on a cell's value needs `WATCHED`, under variant R on the record too: L872–875,
  L997–998, L1176.
- **EM5** Invalidation re-derives `ret` in every affected frame of every thread, except the watermark's:
  L1336–1339.

**Allocation**

- **AL1** Allocation is never an SP; nothing is published around it: §8 L546–550.
- **AL2** `ap` and `limit` in SSA, one check per block, tags added and never or-ed, the refill a `Leaf`:
  L555–557.
- **AL3** Every word is written, padding as fixnum 0: L554, L559–560.
- **AL4** `ap` is written back and reloaded around every call but `NoAlloc` ones: L557–559.
- **AL5** Inline up to 256 B; larger through the runtime: L1723, L566–567.
- **AL6** User-sized constructors answer `Oom`, then collect and retry at the call: L571.
- **AL7** Offsets come from `declare_layouts!`: L192–193, L482–486.

**Barriers**

- **BA1** Emit what `GcAttrs.barrier` names, and nothing for `None`: §10 L865–870, L1743–1746.
- **BA2** The granule-log sequence, with a call-free cold block: L828–843.
- **BA3** Bulk stores log ranges: L847–849.
- **BA4** Elide only literal immediates, booleans, and initializing stores with no SP since the allocation:
  L853–855.
- **BA5** A store into a `WATCHED` cell is a `Transfer`: L872–875.

**Polls and interrupts**

- **PO1** The entry poll is the stack check, run once header, arguments and window are complete: §12 L1221,
  L1226–1227.
- **PO2** A self tail call polls in 2 instructions: L1222.
- **PO3** A `Transfer` polls inside its helper: L1223.
- **PO4** The cold path tells a stack limit from an event: L1228.
- **PO5** Under `Tick`, decrement where the bytecode would, inlined callees included: L1234–1238.

**Code memory and freeing**

- **CM1** A reservation of its own, W^X toggled only in `install_code`: L255, L504, L729–730.
- **CM2** `install_code` records a body's `GcAttrs` and refuses a mismatch: L1744–1746.
- **CM3** Replaced bodies are freed by epoch, by the outermost driver, with no fragment on the native stack:
  §9.7 L727–730.
- **CM4** At the cap, tiering stops without an error: §17.3 L2029.
- **CM5** Code counts as external bytes, has a `(gc-stats)` key, is reserved before the heap and draws on a
  shared budget: L1798–1799, L1994, L2005, L2012.

**Continuations**

- **CO1** Captured copies hold no `ret`: §13 L1265–1267, L1340.
- **CO2** Nothing unwinds native frames: L1340–1341.
- **CO3** Invoking a continuation is an ordinary call whose body is a `Transfer`: L1260–1261.

**Threads**

- **TH1** `desc.entry` is written with a release store: §18.2 L2217 (h), L2715–2716.
- **TH2** Address dependencies may order loads only under `threaded`, with no value speculation: L2192–2193.
- **TH3** No unrooted value in SSA inside a safe region: L1249–1250.
- **TH4** One function installs code; code names no carrier: L2187–2189, L2219.
- **TH5** Before OS-thread carriers: dual-mapped code on Linux, and code reuse deferred until every carrier
  is quiescent: L2195–2196, L2306.

**Embedding and host primitives**

- **HO1** A host primitive declares its class and is always treated as allocating: §11.5 L1154.
- **HO2** Fast paths key on the imported binding, never the spelling: L1154.
- **HO3** Many heaps per process: L1009–1011.

**Testing**

- **TE1** Emitters against their Rust twins; the helper call-graph test; the host-`Leaf` allocation test;
  the `install_code` refusal; the embedded-address test: §16 L1871–1875.
- **TE2** A `jit-invalidate` zeal mode, on a generational heap once stage 7 is in: L731, L1768, L2454,
  L2459.
- **TE3** `Tick` counts equal to the interpreter's: L2457, L2459.
- **TE4** Cross-system replay runs with the JIT off: L2096.

## 2. What the plan delivers for a JIT, and when work can start

Estimates are engineer-weeks, all [I] in the plan's own notation.

| Stage | What the JIT gets | State | Estimate |
|---|---|---|---|
| 3 (L2441) | `Mutator`, `GcAttrs`, entry polls, interrupts, host classes | done | 10–13 |
| 4b (L2443) | records, cells, link tables (variant R) | done | 14–21 |
| 4d (L2445) | a stack that never moves, 40 B headers, dense maps | done | 8.5–13 |
| 4e (L2446) | code descriptors, traced code, value-only captures | done | 9.5–12 |
| 5a–5c (L2450) | layout table; pairs, closures, cells, descriptors in blocks | done | 35–56 |
| 5d (#1056) | vectors (merged); strings, bignums, continuations | in progress | 7–10.5 |
| 5e (#1057) | no `RefCell`, pacing at refill, `try_alloc`, the reserve | future | 10–15.5 |
| 5f (#1058) | final tags, self-tagged flonums | future | 3.5–5.5 |
| 6 (L2453) | the spike, helper table, `install_code`, the freeze | future | 3–5 |
| C (L2452) | one-load globals, guards that recover | future | 2–3 |
| 7 (L2454) | an armed barrier, the watermark | future | 7–10 |
| 8, 9, P (L2455–2458) | moving; green threads; parallel marking | future | 6–9, 7–10, 4–6 |

Stage 5's exit adds 1–2 weeks; 5g gives the JIT only the shared budget. Stage 6 and row C have no issue.

**(a) A spike: now.** Frames, descriptors, captures, pairs, closures, cells and vectors exist. It can run on
the transitional tags (L405) and ignore pacing. That covers K7, K11, polls, returns, publication, the
barrier's cold path and the Cranelift facts. Its flonum part needs 5f's encoding, and first 5f.2's inline
operations, which need nothing from the new heap (#1058). The owner must first settle decisions 20 and 25
(L255, L260) and approve the dependency (L248).

**(b) A first merged stage: after stage 5's exit, stage 6's freeze and row C.** 5e removes the borrow
helpers would take and lets pacing see inline allocation (G10); 5f fixes the tags; row C needs decision 3
(L230–231). That is 21.5–33.5 estimated weeks of stage 5, counting all of 5d, plus 2–3 for C, with stage 6
beside them [P]. Estimates have not tracked elapsed time: 5a–5c, 35–56 weeks, landed from 2026-12-06 to
2026-12-23 [P, `git log`]. Plan on the order, not a date.

**Before that, off the GC's path [I]:** the JIT plan and its decisions; the code allocator, a crate with no
heap contact, after decision 20; interpreter-side fixes for G1–G5; profile counters.

## 3. What the plan leaves to the JIT's own plan

- The plan itself; until it exists, §11.2, §13, §14 and stage 6 stand in for it: L193–195.
- The code allocator (slabs, coalescing), the cap's default, the `eval-lambda` and `eval-redefine` rows:
  L255, L2029, L2459.
- Tier 2, and any design for native stack maps with deoptimization at capture: L980–981, L2615.
- Native call/ret, if K11 fires: L978–979, L2614.
- Lazy continuation chunks, only after the baseline and only on evidence: L1347–1349.
- A multi-carrier JIT, 2–4 weeks, or 6–10 as a retrofit: L2257.
- Whether compiled code keeps its pc in a local, and who first uses `reg_top` (#782, decisions A3 and A4).

It is silent on the code generator's version, the IR source, profiling, tier-up thresholds, compile-time
budgets, background compilation, inlining policy, native debug information, and JIT-on and JIT-off CI lanes
[P, searched].

## 4. Contradictions, ambiguities and gaps

**Unsound or undefined if built as written**

- **G1. The stack's granted end.** The entry check compares with `reg_limit` alone (L1221). As built, a push
  also asks `make_room`, and each collection gives back pages above what was granted since the last (`fs:`
  348–364, 405–412; `GD:` 3504–3515), so a compiled push that skips it can have live pages decommitted. The
  check also follows the header and argument stores, with no guard page (`fs:` 241–243), so near the cap a
  frame can be written past the end [I]. *Blocks the merged stage.* Fix: `reg_limit` is the lower of the
  limit and the granted end, the cold path grants, and one maximal frame (512 KiB) stays free below the cap.
- **G2. Windows never shrink.** A tail call to smaller code keeps the larger `nregs` (`fs:` 950–983). Code
  that pushes at a fixed `fp + #FRAME` (L1221) would put its callee inside a window the root walk still
  scans, and the walk would clear the callee's header as dead registers (`runtime/vm_state/gc_roots.rs`
  322–418) [I]. *Blocks the merged stage.* Fix: every tail call, the interpreter's too, sets `nregs` to the
  new code's count.
- **G3. Work at each return.** L960–961 says a normal return pays nothing, and names only the watermark. The
  interpreter's `Return` also tests the driver's exit depth, a caller that awaits no value, and finished
  prompts and handlers (`vs:` 3320–3335). *Blocks the merged stage.* Fix: whoever ties an extent or an exit
  to a frame sets that frame's `ret` to 0 or a runtime stub, so a compiled return stays load, test, branch.
  (Checked later: that needs eight rules, and one *return floor* word needs none of them; see
  [`../checks/source.md`](../checks/source.md), D4.)
- **G4. What `ret` = 0 means.** Interpreter frames hold 0 (L927); a re-derived `ret` is a resume address or
  the interpreter trampoline (L1334–1335); #782's survey expects the first return into a reinstated frame to
  pass through the interpreter. No line says what a compiled return does with 0, or whether the
  interpreter's `Return` enters a compiled caller. *Settle before the spike.* Fix: in every tier 0 means one
  stub serves the return from `(code, pc)`, using `desc.resume[pc]` if present.
- **G5. The pc at ordinary calls, and source locations.** Only a `Transfer` is told to publish pc (L992).
  Maps, captures and errors read every frame's pc, as the *next* pc: `attach_source_location` subtracts one
  (`vs:` 2877–2897). The top frame's pc, base and length are private Rust fields. *Blocks the merged stage.*
  Fix: store the next pc before every push, `Transfer` and raising path (not at every instruction: that cost
  the interpreter 10%, #782), and publish `fp`; helpers load the top frame from them.

**The ABI against the heap as built**

- **G6. Check builds.** Addresses carry a stamp in bits 48–63 (L1854–1858), which a tag-folded load would
  dereference. `DEAD_SLOT` is asserted in `reg_at` (L954), which compiled code bypasses. Stress will count
  polls (L1767), and a poll that stays on its fast path goes uncounted. Zeal `entry` does work: the poll
  word stays 0, so every poll goes cold. *Blocks testing.* Fix: an emitter check mode that masks addresses,
  compares reloads with `DEAD_SLOT` and, under stress, keeps `reg_limit` at 0; or no JIT in those builds,
  and a named release lane.
- **G7. Two allocation buffers.** `GcAttrs` names one `(ap, limit)` (L1698–1699, L1723). Since 5c.4
  closures, flonums and captured cells bump an *apart* buffer in a Rust structure
  (`crates/patina-gc/src/space/sos.rs` 347–368); `GD:` 3124–3138 says stage 6 needs it in reach. Closures
  are 32.24% and flonums 21.69% of VM allocations on the GC benchmark set at stage 4's exit (#1055, #1058).
  The `Mutator` has 9 spare bytes [P], and one check per block cannot span two buffers. *Blocks the freeze.*
  Fix: a second pair (128 B to 256 B, inside L2304's 1 KiB) and a lane per kind; or measure one lane for
  compiled code (`earley` ran 7.9% more cycles without the split).
- **G8. No `entry`, no `resume`.** The built descriptor has neither, nor arity or register count
  (`crates/patina-core/src/heap/layouts.rs` 97–110); #1055 leaves the two words to the JIT. §6 has
  descriptors written only at creation (L468), which CA5 contradicts. *Blocks the merged stage*, and
  undercuts row 6's promise that "the JIT track can start without touching the GC" (L2453). Fix: add both
  raw words at stage 6, with a stated exception.
- **G9. `WATCHED` has no owner.** L457–458 list the flag in rows marked built at 5c.8; #1055 records that it
  is not defined yet, with room for it. Row C assumes it (L2452) without listing it as work. L889 puts the
  test in `Cx::store`, which `StoreGlobal` does not use. *Blocks one-load globals.* Fix: name it in row C,
  test it in `Heap::store_cell`, where every cell write ends (`heap/block_records.rs` 207–219), and let no
  `Leaf` write a cell, since it cannot invalidate.
- **G10. Attributes and accounting.** The heap still answers `GcAttrs::ARENA`: runtime allocation and an
  empty layout table (`crates/patina-core/src/heap/mod.rs` 1379–1383). No item of #1052–#1059 switches it
  [P]. Until 5e.4 each allocation also updates Rust counters (same file, 1346–1363), so pacing would not see
  compiled bumps. *Blocks merging before 5e, not the spike.* Fix: add the switch to 5e.4.

**Sequencing and measurement**

- **G11. K6 is circular.** Row 5 gates 5f on K6 (L2450), row 6 decides it (L2453), one clause needs the
  spike's float kernel, and it must precede the freeze (L2609). #1058's Q1 is open. *Blocks the freeze.*
  Fix: spike part 1 now; flonums and the freeze after 5f.
- **G12. Native calls.** L241 does not rule out call and return instructions on these frames; L977–979 and
  L1791–1792 put native call/ret outside the contract. *Settle before the spike.* Fix: native *frames* are
  out; paired call and return *instructions* over VM frames are a third arm.
- **G13. K11's baseline.** Its native estimate (L2614) is undefined; only `design/proposal-jitfirst.md`
  1022–1028 describes such an arm. *Blocks K11's verdict.* Fix: define it first.
- **G14. K2's JIT arm.** Its programs include the spike's store kernels (L2629), but row 6 decides only K6,
  K7 and K11. *Not blocking.* Fix: add K2 to row 6.
- **G15. If variant C slips.** Each global costs a second dependent load, or `WATCHED` on two objects (L230,
  L1176). Each inlined primitive keeps a shadow test whose bits sit in a growable Rust `Vec` (`vs:` 933–937)
  and never clear. Globals were 15.4% of dispatches in `fib`, 14.3% in `tak`, 0.0% in `nboyer` [R,
  `understand/jit-readiness.md` 46–57, at `28a94f8`]. *Decision 3 blocks row C.* Fix: rule on it now, or
  replace the shadow tests with per-body `WATCHED` dependencies.

**Runtime interfaces**

- **G16. What a `Transfer` answers.** The contract has continue-or-target (L992). The control helpers answer
  a Rust `Result` and park an escape in the VM's state (`runtime/control.rs` 65–92). Errors do not fit
  `status: u32` (L1712), and no `Mutator` word leads to the VM: 0x50 leads to the heap (L1044, L1711).
  *Settle before the spike.* Fix: one shim layer, errors parked on the VM, and word 0x48 pointing at the
  VM's state until stage 9 gives it to `GreenThread`.
- **G17. A `Leaf` that outruns the reserve.** Past `max_heap` a small allocation draws on 4 MiB, and the
  process aborts if that ends before a poll (L572). Only the calls L571 lists can answer `Oom`; `append`,
  `list-copy` and others also build user-sized results [I]. *Not blocking:* the interpreter shares it, and
  K16 names the case (L2619). Fix: give them `Oom`, or class them `Transfer`.
- **G18. Native data.** Inline-cache tables, resume tables, runtime functions and a unit's `escaped` flag,
  which a compiled `MakeClosure` must set (L715), are not heap objects, so EM1 excludes them. *Not
  blocking.* Fix: say EM1 is about heap objects, and let the body's `CodeStore` entry own native data.
- **G19. Lent loads.** A load a stub starts may collect in a nested loop (L1099–1106); CA7 covers only
  entries beneath a `Cx`. *Not blocking.* Fix: such loops stay in the interpreter and free no bodies.
- **G20. The header.** #984 (open; 5–9% more cycles on barrier probes since 4e.2) names a body pointer in
  the frame as the cure, which changes FR3. *Settle before the freeze.*

**Smaller; none blocks**

- **G21. Tick.** `GcAttrs` fixes it per heap, so bodies bake it in, and a back-edge then exceeds PO2's 2
  instructions [I]. K7 has the fallback (L2610).
- **G22. Tier 2.** Materializing inlined frames, and publishing every slot the bytecode's map calls live,
  are in `design/DESIGN.md` 782 and `followup/contract/jit.md` §7, not in the PRD.
- **G23. The window fill.** L1221 prices frame entry at 0, but FR6 stores up to `nregs` words a call; mean
  windows ran from 6 (`fib`) to 11.1 (`deriv`) registers [R, `jit-readiness.md` 35]. Measure it in the
  spike.
- **G24. Generation-dependent barriers.** Decision 25 settles them if adopted: attributes are fixed at
  creation and a mismatch is refused. Otherwise a policy change must invalidate every body (L583–585).
- **G25. Stale text.** L973 calls decision 8 proposed; L2450 says 5c.7 waits; L1221 tests `>` where the VM
  tests `>=` (`vs:` 2738–2749); L456 gives a descriptor 48 fixed bytes, built with 56.

## 5. Kill criteria and owner decisions

None has been measured, so none has fired.

- **K2** (L2605): compiled field logging over 2× the card's cost on `vecsort` and `hashtab` leads to card
  marking.
- **K6** (L2609): five clauses, one of them the JIT's: a flonum microkernel gaining under 1.3× means 16 B
  boxes. The first clause should not bind: 87.27%, 99.98% and 99.81% of the flonums of `fibfp`, `mbrot` and
  `nucleic` are in band (#1058, measured under Chez).
- **K7** (L2610): a two-load call over 3% slower on `fib`, `tak`, `nboyer` leads to an entry branch patched
  in `install_code`; `Tick` over 1% confines it to scheduler builds.
- **K11** (L2614): fragments over 8% slower than native call/ret lead to a separate design.
- **K12** (L2615), later: tier 2 losing over 15% on call-heavy float code leads to more `Leaf` helpers
  first.
- **K8, K13, K15, K16** (L2611–2619): the watermark, reservations, lazy chunks, windows that cannot collect.

**Decisions** (L230–260). *Decided:* 2 (R now, C after stage 5), 8 (fragments on VM frames), 9 (interrupts),
14 (no new dependency without approval), 18 (eager captures), 21, 24. *In part:* 4 (tags and flonums bind at
stage 6's freeze), 7c (stage 6's additions open), 13. *Proposed:* 3, 5, 20, 25. A row still proposed when
its stage starts blocks that stage's issue (L219–220).

## 6. The numbers

- **Does not match.** L242 says dropping back-edge polls saves 0.3–1.9% in tight loops. The source
  (`research/cranelift-gc.md` 256–260, citing Lin et al., ISMM 2015) gives whole-benchmark Java geomeans for
  untaken yieldpoints: 1.9% conditional, 1.2% and 1.5% by trap, 0.3% for a patched NOP, which EM2 forbids.
  The one that applies is 1.9%; none is for a tight loop.
- **Match [P]:** 64% of stores and 99.4% (L373, L855), `gaps/workload-demographics.md`; calls at 10–31% of
  dispatches (L374), `jit-readiness.md` 46–57; 19.8% flonums (L232), `DIGEST.md` 222 (newer VM figure
  21.69%); the per-instruction poll's 1.1–1.4% (L1229), `GD:` at `28a94f8`; the threaded JIT's 0–4% (L2286)
  and 2–4 weeks (L2257), `followup/parallelism/ANSWER.md` 86, 235. The errata of `measure.md` withdraw its
  10–100× fence tail.
- **No derivation found:** K6's 1.3×, K7's 3%, K11's 8% and K12's 15% are judgements in `design/DESIGN.md`
  1556–1562; the 8% began as a bet (`proposal-jitfirst.md` 47).
- **Stale:** stage 6's 3–5 weeks is DESIGN's figure (line 1669), older than the row's helper table,
  `install_code` interface and 3–5 day publication spike (L2335).

## What this means for the design

1. Cite the IDs here and write only the deltas. The JIT plan should own G3–G7, G12, G13, G16 and G18.
2. Put decisions 3, 20 and 25, the Cranelift dependency, #1058's Q1 and G12's third arm to the owner in one
   batch.
3. Split stage 6: control flow, calls, allocation and barriers now; flonums and the freeze after 5f.
4. Ask the GC plan for five edits: G1 and G2 as VM rules, G8 and G9 as named work, G10's switch in 5e.4.
5. Do not merge against variant R: row C would throw its guards away [I].
6. Freeze nothing until G7 and G20 are settled; they change the `Mutator`'s size and the header.

## Not found or not verified

- No Cranelift source was read here; `research/cranelift-gc.md` and rows JIT-1 to JIT-10 of
  `design/REVIEW_DISPOSITIONS.md` did, as of 2026-09-30.
- G1's and G2's failures are read from the code, not reproduced; G17's primitives not traced.
- Whether stage 6 also freezes `Collector`'s receivers (#1052 leaves it open).
- `proposal-jitfirst.md` was read in part: its thesis, §8, §10, risks and decisions.

## Sources

All in the repository at `a8469135`; dates are the documents' own or their last commit's.

- `PRD/GC_PRD.md`, the plan; `docs/GC_DESIGN.md` and `docs/VM_RUNTIME.md`, what is built (2026-12-23).
- The source files cited above (2026-12-23).
- `PRD/study/gc/`, the research records (2026-09-30 and 2026-10-01):
  `followup/contract/{jit,prd-contract,ANSWER}.md`, `followup/parallelism/{ANSWER,measure,itemize}.md`,
  `design/{DESIGN,proposal-jitfirst,REVIEW_DISPOSITIONS}.md` (DESIGN last changed 2026-11-07),
  `research/cranelift-gc.md`, `understand/jit-readiness.md`, `gaps/workload-demographics.md`, `DIGEST.md`.
- `PRD/VM_OPTIMIZATION_ROADMAP.md` §10, which ranks the JIT last of ten (2026-10-01).
- GitHub issues, read 2026-12-23: #1053, #1054, #1055 (closed 2026-12-19, 12-20, 12-23); #174, #697, #699,
  #710, #714, #836, #908, #929 (closed); #647, #782, #984, #1052, #1056–#1059, #1113 (open).
