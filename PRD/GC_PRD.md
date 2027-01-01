# Garbage collector: design and plan

| | |
|---|---|
| Date | 2026-10-01, repository `main` at `28a94f8` |
| Status | Proposed. The owner decisions of 2026-10-01, 2026-10-09 and 2026-11-01 are marked decided in §2; the other rows there, and the parts of 7c and 13 not yet decided, are proposed defaults awaiting owner review, except the two Open rows (7a, 7b). Amended 2026-10-01 after the GC–runtime contract study ([`ANSWER.md`](study/gc/followup/contract/ANSWER.md)) and the premature-collection study ([`ANSWER.md`](study/gc/followup/premature/ANSWER.md)) |
| Supersedes | The stage-5 PRD (formerly under `PRD/future/`, now [`PRD/ARCHIVE/GC_STAGE5_PRD.md`](ARCHIVE/GC_STAGE5_PRD.md)); §21 says where each of its items went |
| As built | [`docs/GC_DESIGN.md`](../docs/GC_DESIGN.md) describes the collector Patina runs today. It is rewritten as each stage lands; this file is the target and the plan |
| Research record | [`PRD/study/gc/`](study/gc/README.md), indexed by its README: the digest (`DIGEST.md`); studies of Patina today (`understand/`), of prior art (`research/`) and of six gaps (`gaps/`); the five candidate proposals, the recommended design this file condenses ([`DESIGN.md`](study/gc/design/DESIGN.md)), its review dispositions and the issue drafts (`design/`); the follow-ups on parallelism cost ([`ANSWER.md`](study/gc/followup/parallelism/ANSWER.md)), steady state ([`SECTION.md`](study/gc/followup/steady/SECTION.md)), the GC–runtime contract ([`ANSWER.md`](study/gc/followup/contract/ANSWER.md)) and premature collection, the live values collected so far, their causes and their prevention ([`ANSWER.md`](study/gc/followup/premature/ANSWER.md)), in `followup/` |
| Work items | GitHub issues. The present-day defects are filed and mapped to stages in §17.5 and §19; stage issues are filed as each stage starts (§22) |

**Contents.**
- [1. Executive summary](#1-executive-summary) and [2. Owner decisions](#2-owner-decisions).
- **Part I, the design contract (§3–§18):** [3. Prior art](#3-prior-art-what-we-take-from-whom) ·
  [4. Thesis](#4-thesis-and-key-bets) · [5. Value encoding](#5-value-encoding) · [6. Object model](#6-object-model) ·
  [7. Heap organisation](#7-heap-organisation) · [8. Allocation](#8-allocation) · [9. Collection](#9-collection) ·
  [10. Write barrier](#10-write-barrier) · [11. Roots](#11-roots-and-rooting) ·
  [12. Safepoints](#12-safepoints-and-polling) · [13. Continuations](#13-continuations-and-stacks) ·
  [14. Pluggability](#14-pluggability-contract) · [15. Pacing](#15-heap-sizing-pacing-and-observability) ·
  [16. Testing](#16-testing-and-verification) ·
  [17. Steady state and limits](#17-steady-state-the-memory-contract-and-limits) ·
  [18. Threading](#18-threading-readiness-and-future-parallelism-decision-7).
- **Part II, the plan (§19–§22):** [19. Stages](#19-stages) ·
  [20. Risks and kill criteria](#20-risks-mitigations-and-kill-criteria) ·
  [21. The stage-5 PRD's items](#21-where-the-stage-5-prds-items-went) · [22. Work items](#22-work-items).

**Reading paths.**
- **Owner:** the header, [§1](#1-executive-summary), [§2](#2-owner-decisions), [§19](#19-stages),
  [§20](#20-risks-mitigations-and-kill-criteria) ([K9](#k9), [K14](#k14)),
  [§17.1](#171-definition)–[§17.3](#173-limits), [§18.3](#183-cost) and [§18.7](#187-decision-record).
- **Implementer:** [§3](#3-prior-art-what-we-take-from-whom)–[§16](#16-testing-and-verification), then
  [§17](#17-steady-state-the-memory-contract-and-limits) and
  [§18](#18-threading-readiness-and-future-parallelism-decision-7).
- **Stage author:** the stage's row in [§19](#19-stages), the sections it names, and [§22](#22-work-items).

**Conventions.** **[P]** marks a measurement of Patina, or of an oracle where one is named, on one machine (Apple M4
Pro, macOS 27.2 arm64, 16 KiB pages, release build at `28a94f8`, 2026-10-01 unless stated), with the workload named.
Provenance: DESIGN Appendix B, which stage 0 re-measures after bringing in the harness, the census and the probes; for
[§17](#17-steady-state-the-memory-contract-and-limits), `PRD/study/gc/followup/steady/audit.md` and the linked issues;
for [§18](#18-threading-readiness-and-future-parallelism-decision-7), `PRD/study/gc/followup/parallelism/measure.md`.
**[S]** marks a fact read in source, at `28a94f8` or an upstream path; **[I]** marks judgement or estimate; **[A]**
marks an analogy from a published figure for another runtime.
[§18](#18-threading-readiness-and-future-parallelism-decision-7) also uses its source study's **[M]** (measured) and
**[E]** (estimate), defined there. Effort is in focused engineer-weeks [I]. "DESIGN" followed by a section or appendix
(H.1, E.2, Appendix G) points into [`PRD/study/gc/design/DESIGN.md`](study/gc/design/DESIGN.md), which keeps the
mechanism walkthroughs, derivations, inventories and work-item detail this file leaves out. **Where DESIGN or
`PRD/study/gc/design/ISSUES_DRAFT.md` differ from this file, this file holds**; [§22](#22-work-items) lists the known
differences. Stage numbers are this plan's; the archived stage-5 PRD and the GC history in `PRD/MILESTONES.md`,
`PRD/TRACK_P_PERFORMANCE_PRD.md` and `PRD/VM_OPTIMIZATION_ROADMAP.md` use the earlier GC staging (stages 1–4c, then
"5+"). K*n* is a kill criterion of [§20](#20-risks-mitigations-and-kill-criteria). "The matrix" is
`crates/patina-tests/tests/control_flow_matrix.rs` (84 rows [S]); "the hygiene matrix" is
`crates/patina-tests/tests/hygiene_matrix.rs` (139 shapes).

**Terms.**

| Term | Meaning |
|---|---|
| L | live bytes after the last major: marked bytes plus LOS and external bytes ([§15](#15-heap-sizing-pacing-and-observability), [§17.1](#171-definition)) |
| B | the memory budget: the smaller of physical RAM and the cgroup limit ([§17.3](#173-limits)) |
| F(L) | the footprint a steady program may reach: 1.1·(L + max(8 MiB, 2·L)) plus the free reserve ([§17.1](#171-definition)) |
| GBS | the GC benchmark set ([§16](#16-testing-and-verification)) |
| MMU | minimum mutator utilization: the smallest share of any window of a given length (here 10 ms) left to the program ([§15](#15-heap-sizing-pacing-and-observability)) |
| SATB | snapshot-at-the-beginning marking, an incremental discipline whose barrier logs overwritten values; reserved for slow paths, not built ([§10](#10-write-barrier), [§14](#14-pluggability-contract)) |
| BFG extension | Bacon–Fink–Grove: an object moved after its identity hash was taken carries the original hash in a trailing granule ([§9.8](#98-identity-hash)) |
| Granule; block | the 16 B unit of allocation and side metadata; blocks are 32 KiB ([§7](#7-heap-organisation)) |
| Mark-region | allocation by bumping into the holes between marked objects, with a lazy sweep that reads only metadata ([§7](#7-heap-organisation), [§9.3](#93-marking-order-lazy-sweep)) |
| Sticky marks | generations without copying: a marked object stays marked, and so old, until the next major ([§9.2](#92-minor-collection-sticky-marks-generational-heaps-only)) |
| Field logging; store buffer (SSB) | the write barrier logs the first store into an armed granule of an old object in a per-mutator sequential store buffer ([§10](#10-write-barrier)) |
| Watermark | a return barrier in the register stack: after a minor, the frames below it hold no young reference ([§11.1](#111-vm-frames-and-the-stack-watermark)) |
| SOS, LOS, NMS | the small-object, large-object and non-moving spaces ([§7](#7-heap-organisation)) |
| `Cx` | the context through which Rust code reads, writes and allocates heap values; nothing reachable from it can collect ([§11.3](#113-rust-code-the-soundness-boundary)) |
| Store funnel | `Cx::store`, the one Rust path that writes a value into a heap object ([§10](#10-write-barrier)) |
| `NoGcScope` | a window in which collection is deferred: confined, counted and bounded by [K16](#k16) ([§11.3](#113-rust-code-the-soundness-boundary), [§12](#12-safepoints-and-polling)) |
| `Leaf`, `Transfer` | the two helper classes: a `Leaf` never collects, runs Scheme, transfers control or blocks; a `Transfer` may, and the calling code resumes wherever the helper answers ([§11.2](#112-jit-frames-by-tier-the-tier-contract)) |
| Fragment | a unit of JIT code ending in a tail call (`CallConv::Tail`); a return goes through a trampoline, not a native `ret` ([§11.2](#112-jit-frames-by-tier-the-tier-contract)) |
| Carrier; green thread | a carrier is a `Mutator`, the context with which one OS thread runs Scheme; a green thread is an SRFI 18 thread scheduled on a carrier ([§18.1](#181-the-m1-design-and-its-n-ready-interfaces)) |
| Zeal | torture modes that collect, move or invalidate at every opportunity ([§14](#14-pluggability-contract)) |
| Strangler | stage 5's kind-by-kind migration, with the new heap beside the old arenas until 5e deletes them ([K10](#k10)) |
| Design A; C′ | continuation representations: A copies the stack into one immutable heap object at capture; C′ freezes frames into immutable chunks that are thawed lazily ([§13](#13-continuations-and-stacks)) |
| Variant R; variant C | global bindings. Under R a later `define` or import re-points the binding record that earlier code holds (today's behaviour); under C references bind to cells at compile time, as in chibi, Chez and Racket ([§11.6](#116-global-bindings-under-variant-r)) |
| Points A–D | where loading can collect: A between a library body's forms; B between libraries; D inside the forms of a body loaded from a top-level import, in the outermost loop. C, an import met mid-form, cannot ([§11.3](#113-rust-code-the-soundness-boundary)) |

## 1. Executive summary

**The owner's questions, answered.**

| Question | One-line answer | Where |
|---|---|---|
| What should be learned from prior art, Chez and the latest Java collectors included? | Taken: Chez's allocation-never-collects contract, tag-in-displacement addressing, layout generator and ¾-live evacuation rule; HotSpot's one GC interface for every tier, its generational evidence and its GCLocker lesson. Not taken: Chez's 19 spaces and store buffer, HotSpot's catalogue of collectors, and ZGC's and Shenandoah's load barriers and concurrent compaction (throughput first, decision 6) | [§3](#3-prior-art-what-we-take-from-whom), [§4](#4-thesis-and-key-bets) |
| How should the freedom to change representations be used? | Fully, because the measured costs are representational: 61-bit fixnums, raw tagged addresses, headerless pairs, self-tagged flonums, and objects with no Rust `Drop` payload. Observable effects are recorded as divergences | [§5](#5-value-encoding), [§6](#6-object-model); decisions 4, 5, 21; decision 19 |
| What does a Cranelift JIT need from the GC? | Scheme values in VM register frames at every call that can collect, so no Cranelift stack maps; a pinned `Mutator`; no frozen ABI (D6 (b) of `JIT_PRD.md`, 2026-12-26) | "For the JIT" below; [§11.2](#112-jit-frames-by-tier-the-tier-contract), [§13](#13-continuations-and-stacks), [§14](#14-pluggability-contract); stage 6; decisions 8, 9, 20, 25; [K6](#k6), [K7](#k7), [K11](#k11) |
| Is a pluggable design like Java's sensible? | The contract yes; a catalogue of collectors no | [§14](#14-pluggability-contract); decision 24 |
| What would shared-memory parallelism cost later? | Itemized, 9–18 engineer-months after the redesign; about 2–9 engineer-years with overrun and recovery; a single-thread tax of ≈2–5%. Proposed: not now | [§18.3](#183-cost), [§18.4](#184-single-thread-tax-the-threaded-build-with-one-carrier); decisions 7, 7c |
| What is steady state, and which limits apply? | Five clauses tested on deterministic readings; a memory contract that bounds every source of growth; limits derived from the machine's budget, raising a catchable condition that names what grew | [§17](#17-steady-state-the-memory-contract-and-limits); decision 15; SD1–SD9; stage 5g |
| Live values got collected in the current implementation: how do we prevent it? | In three layers, in this order: detection on today's collector now, so the next one panics where it happens ([#621]–[#626]), and no stage moves a collection point before it is in CI; the two live defects fixed at stage 2 ([#605], [#620]); then the bug made unwritable: rooted handles and the `Trace` derive (stage 2), the collect capability and the value brand (stage 3), continuations as heap objects (4e) and generated heap-kind traces (5a) | [§16](#16-testing-and-verification), [§14](#14-pluggability-contract), [§19](#19-stages); [§11.5](#115-embedding-api) |
| Where do the design and the plan live? | In this one file; `docs/GC_DESIGN.md` stays the description of the collector as built | decision 22 |
| Where is the research? | `PRD/study/gc/`, indexed by its README | [study README](study/gc/README.md) |

Decided on 2026-10-01: rows 1, 2, 6 (priority), 7 (threading model), 12, 14, 15 (scope) and 22 of
[§2](#2-owner-decisions); on 2026-10-09, 13 (handles and teardown); on 2026-11-01, SD3, and 7c, 9, 13 (calls, host
primitives and memory), 16, 19, 21 and SD1 as stages 0–3 acted on them, 7c and 13 in part. Every other row is a
proposed default, except the Open rows 7a and 7b.

1. **Representation first, collector second.** The measured costs are the representation (72 B enum slots, `Rc`
   payloads, relocating `Vec` arenas, `Rc<RefCell<Heap>>`, a sweep over the arena high-water mark), not mark-sweep:
   2.05× the bytes of a headered layout [P, 348 M-object census], and a 178 ms worst pause [P, first collection after
   loading 25 R7RS-large libraries], about 18 ms of it sweep and the rest releasing 2.9 M Rust `Drop` payloads and
   pruning provenance.
2. **Value word:** 61-bit fixnums under tag `000`; an exact heap bit; 4-bit heap tags from 16 B alignment; self-tagged
   flonums, kept by the owner's ruling on [K6](#k6); raw tagged addresses. **Objects:** headerless pairs, procedures and records; one
   immutable header elsewhere; no GC bits and no Rust `Drop` payload in any object; one layout specification generates
   size, trace, copy, verify and the JIT offsets.
3. **Heap:** one VA reservation per heap; 16 B granules with a side metadata byte; 32 KiB blocks; mark-region allocation
   with a lazy metadata-only sweep; a large-object space with young and old lists; a non-moving space for descriptors,
   record types, symbols, cells and binding records; an immortal space only for what the binary and the program text
   bound; decommit with hysteresis.
4. **Allocation never collects** (Chez runs a moving generational GC under the same contract); the fast path is
   `add; cmp; b.hi`; a user-sized request that finds the heap full collects and retries once, at its call.
5. **One production collector, `MarkRegion`:** non-moving and whole-heap first; sticky generations and Immix-style
   evacuation are per-heap settings fixed at creation, whose defaults measured gates set (decision 25); a copying
   nursery is the fallback ([K4](#k4)). The barrier is field logging on a per-granule armed bit, 4 aarch64
   instructions for heap values and 1 for immediates.
6. **Roots are precise.** VM register frames hold every Scheme value, tagged, at every non-`Leaf` call in every JIT
   tier; no Cranelift stack maps. Rust holds raw values freely inside a `Cx`, which cannot collect; only the driver's
   `GcDriver` (§11.3) can. **One poll word:** posting an event zeroes the stack limit that every frame entry checks.
7. **Weakness:** ephemerons resolved by key in one fixpoint; a fixed epilogue; a finalization registry; a weak symbol
   table; GC-time port flush, as chibi and Gauche do, and `EMFILE` collect-and-retry, as chibi does (Gauche does not
   retry). **Continuations** are immutable value-only heap objects (design A).
8. **Pacing and pauses:** throughput first (decided), so stop-the-world with no incremental or concurrent marking.
   Pacing is in bytes plus external bytes, deterministic; the whole-heap interval is `max(8 MiB, 2·L)`, L being the live
   bytes after the last major; minors and majors are budgeted in one form (a constant plus terms in frames, logged
   granules and marked MiB), no term growing with dead objects or heap size; parallel stop-the-world marking (stage P)
   is budgeted, because a single-threaded major at 1 GiB live is estimated at 120–320 ms [I].
9. **Steady state is a contract ([§17](#17-steady-state-the-memory-contract-and-limits)).** A program with bounded live
   data never hits a limit; one that grows hits one and is told what grew. Clauses SS1–SS5 define steady state on
   deterministic readings; rules M1–M5 bound every source of growth (run-time objects are mortal, Rust tables bounded or
   pruned, external bytes counted, no lookup scanning history, empty memory returned). Patina fails steady state today
   in the ways listed in [§17.5](#175-present-day-failures).
10. **Limits:** `max_heap` = min(4 GiB, 75%·B), B the smaller of RAM and the cgroup limit, counting external bytes; a
    catchable `&heap-exhausted` naming what grew, before a heap thrashes; an opt-in soft target later ([#1379]);
    `&stack-exhausted`; an idle trim at waits (5e; thread waits at stage 9). Most limits land in sub-stage 5g.
11. **Pluggability is a contract** ([§14](#14-pluggability-contract)): HotSpot's GC interface without its catalogue of
    collectors. One production collector type, none selectable at startup or by a non-additive feature; two named
    nulls, `NullGc` only in the conformance suite and `PATINA_GC=null` a measurement mode; no load barriers, no `dyn` on
    fast paths, no code patching, no MMTk dependency. Patina has one JIT and one collector, so a data description the
    emitter switches on suffices; a copying nursery is a `NurserySpace` composed into `MarkRegion`, and an experimental
    second implementation behind an additive feature is not excluded, with its own row and lanes (decision 24, decided
    2026-11-28).
12. **Threads and parallelism ([§18](#18-threading-readiness-and-future-parallelism-decision-7)):** SRFI 18 as M:1 green
    threads (decided) over a carrier/thread split, protocols written for N mutators. Shared-memory parallelism is **not
    now** (proposed). Like for like, both itemized with no overrun factor: the redesign is 170–251 engineer-weeks, and
    parallelism after it 38–77 more (29–61.5 with decision 7c's additions) [I]. Other runtimes' histories put the
    planning figure at about 2–9 engineer-years with overrun and recovery [A, I]. A threaded build's single-thread tax
    measured +1.9% on today's interpreter [P] and is estimated at ≈2–5%, up to ~7%, after the redesign [I].
13. **What it buys.** Stage 5's exit gates ([K9](#k9)), against the stage-4 baseline: GBS geomean ≥ 5% faster in cycles;
    peak RSS ≥ 30% lower on libload, gcold and queue3; queue3's max pause under 15 ms (41 ms today [P]); the post-load
    major at most half its baseline; `Drop`-carrying allocations ≤ 1%, vector and string arena slots counted; every
    class A–C steady-state row green. Later gains come only behind measured gates ([K1](#k1) generations, [K3](#k3)
    evacuation, stage P pauses). If stage 5 runs 2× over its estimate, whole-heap `MarkRegion` ships and stages 7–8
    wait ([K14](#k14)).
14. **What users and embedders will notice.** New default limits, a behaviour change: a program whose heap grows past
    min(4 GiB, 75%·B) (16 GiB until the owner's ruling of 2026-12-25), which before 5e ran until the machine's memory
    was exhausted, raises `&heap-exhausted` unless
    `--heap-max` or `PATINA_HEAP_MAX` raises the limit (5e); the main stack is capped at min(8 GiB, 25%·B), raised by
    `--stack-max` or `PATINA_STACK_MAX` (4d). Semantic changes, each in its own PR with its `DIVERGENCES.tsv` rows
    (decision 19): port `eq?` ([#608], 4a, with suite rows and no divergence row, since chibi and Gauche answer as
    Patina does), a canonical `%record-type-of` (4g, with a suite row; decision 1 on [#782]), symbol-keyed `eq?` table
    order (5c), flonum `eq?` and flonum-keyed ephemerons (5f), deep-bound `parameterize` (9), and the six
    define-after-use tests that flip under variant C (after stage 5). Diagnostics lose some locations at 4c, lost
    and never misattributed ([#792]; decisions 11 and 12 on [#782]): a form whose head is no identifier (`((g) 1)`,
    `('car 5)`, `("ab" 0)`), a vector or string literal, and quoted data given to `eval` have none, and an error in
    one names an enclosing form, the call that ran its code, or nothing. Embedders get `Owned` and environment handles,
    `Interpreter::call` and mandatory teardown (stages 2–3), and the `Backend` trait migrates one step per stage under
    [#601]'s deprecation convention. From stage 2 the VM evaluates in the environment it is given, as the tree-walker
    does, so a `define` evaluated in a host environment stops landing in the global one ([#620]). At 4b [#601]'s
    promise is drawn: `Interpreter::heap()`, `Environment::with_parent` and `Interpreter::global_env` are deprecated,
    the first for typed replacements such as `gc_stats()`; `Backend` gains handle methods as provided defaults; and the
    VM refuses a raw frame or a deeper chain handed to it to evaluate with an error naming its kind, where it had
    evaluated one by name, and Scheme `eval` and `load` through a specifier over one, and a host primitive's
    `Step::Eval` or `ApplyContext::eval_expr` in one, are refused alike (4b.8, [#835], [#853]; 4b's start
    decisions 5–7 on [#782]; [§11.5](#115-embedding-api)).

**For the JIT.** JIT code keeps every Scheme value in the VM's register frames, tagged, at every call that can collect,
so Cranelift stack maps are never needed. One context, the `Mutator`, sits in a pinned register (`x21` on aarch64, `r15`
on x64), set by a generated entry trampoline, and code is never patched at GC. A heap's `GcAttrs` are fixed when it
is created (decision 25), so no installed body runs under a barrier it was not compiled for. Allocation is
`add; cmp; b.hi`, the barrier 4 instructions, a call a tag test plus 2 dependent loads, a global 2 loads under variant
R or 1 under variant C ([§11.6](#116-global-bindings-under-variant-r)); polls are free at calls and 2 instructions at
back-edges.
**Trade-off:** returns go through a trampoline (the fragment model, [§11.2](#112-jit-frames-by-tier-the-tier-contract));
the JIT plan's probe measured it against native call/ret on 2026-12-26. It is within the 8% of [K11](#k11), so no
separate native design is opened. **JIT-only cost here: none any more.** Stage 6 was to freeze the `Mutator` ABI, the
helper classes, the frame contract and the entry trampoline; the owner gave its place to that plan's probe and trial,
which freeze nothing ([§19](#19-stages), row 6). **The JIT's own plan is [`PRD/JIT_PRD.md`](JIT_PRD.md)** (proposed
2026-12-23; its probe passed on 2026-12-26). [§11.2](#112-jit-frames-by-tier-the-tier-contract),
[§13](#13-continuations-and-stacks), [§14](#14-pluggability-contract) and stage 6 are the GC's contract with it; its §7
lists the changes it asks for.

**The plan ([§19](#19-stages)).** Stage 0 brings in the benchmark mode, census, probes and steady-state lane; 1 fixes
today's measured blow-ups on the current collector; 2 makes roots slot-based and embedding sound; 3–4 build the core
every candidate design needs; 5 is the new heap, with limits in 5g; 6 the JIT ABI spike; 7 and 8 generations and
evacuation behind measured gates; 9 threads readiness; P parallel marking. About 170–251 engineer-weeks in all [I],
roughly 39–58 months for one engineer (14–21 weeks less with two, a figure estimated before stage 4's re-estimate,
[§19](#19-stages)); 5–8 of those weeks are decision 7c's threading additions. The figure is itemized, with no overrun
factor; [K14](#k14) is its only calibration. It was re-summed on 2026-11-28 from the re-estimate of 2026-11-26, which
counts stage 4 at about 52–76 weeks, where its rows first gave 23–32 (ruling 9 on [#782]), and on 2026-12-04 with row
4f re-based at its exit (Q2 (b), the owner's ruling of 2026-12-04 on [#782]), which brings stage 4 to about 55–78, and
on 2026-12-05 with row 4g re-based at its exit (the owner's ruling of 2026-12-05 on [#782]), which brings it to about 55–79, and
on 2026-12-06 with row 5 re-based on the item tables of its plan (T2-3 (a), the owner's ruling of 2026-12-06 on
[#1052]), which counts stage 5 at about 54–86 weeks, where its row gave 16–21.

## 2. Owner decisions

**Stages 0–3** needed 7c, 19 and SD1 (stage 0), 16 and 21 (stage 1), 13 for handles (stage 2), and 9 and the rest of
13 (stage 3): 13's handles were decided on 2026-10-09, and the others on 2026-11-01 as those stages acted on them, 7c
and 13 in part (decision 24 on [#782]). **Stage 4 needs** SD3 (4b), decided 2026-11-01; 8, 15 (values), SD5 and
SD9 (4d), decided 2026-11-24, 15 (values) in part; and 18 (4e), decided 2026-11-28. Opening
4d's preparatory items beside 4b did not start 4d (decision 20 on [#782]): 8 gated only the interleaved frame layout,
and 15 (values), SD5 and SD9 only the stack-cap PR. Every other row can wait for the stage in its "Needed by" column.

**How to decide.** Change a row's Status to "Decided YYYY-MM-DD", or write the alternative chosen. A row still Proposed
when its Needed-by stage starts blocks that stage's issue.

Decided rows carry their date, and a row decided in part names what remains; the Open rows 7a and 7b have no default
yet; every other row is a proposed default. The decision column gives the decision or default in one sentence and the
section that specifies it. SD1–SD9 come from the steady-state study and keep their labels; SD2 is folded into
decision 11.

| # | Decision | Status | Decision, or **proposed default** | Consequence of the alternative | Precedent | Needed by |
|---|---|---|---|---|---|---|
| 1 | Tree-walker role | Decided 2026-10-01 | **Kept, and allowed to lag:** whole-heap, non-moving, collecting only at its outermost trampoline, M:1 and `!Send` ([§11.4](#114-the-tree-walker-it-stays-correct-and-may-lag), [§18](#18-threading-readiness-and-future-parallelism-decision-7)) | Full parity (heap frames) would cost 6–12 weeks and make tree-walker `define`s the dominant barrier site (12.48 M on nboyer [P]) | — | — |
| 2 | Global rebinding semantics | Decided 2026-10-01 | **Variant R at stage 4b, variant C after stage 5**, both specified in [§11.6](#116-global-bindings-under-variant-r); C is its own [§19](#19-stages) row | Staying on R costs the JIT a second dependent load per global, or `WATCHED` on record and cell. C gives one-load JIT globals and guards that recover when a program restores the procedure (today's shadow bit never clears) | C: chibi, Chez and Racket bind references at compile time | **Variant C is put off, 2026-12-28** (the owner, on [#1483]): variant R stays for now. Measured, one load instead of two is 0.6% fewer instructions in the interpreter and 0.4% in compiled code, with no difference in time; and C would break `(define f (let ((old f)) …))` over an import, which works today |
| 3 | When `define` rebinds; mid-program imports | Proposed | **Case by case** over six shapes (p7, p8, p9, q1, q2/q3, d1), recorded under R at stage 0 with their `DIVERGENCES.tsv` rows ([#603]); under C most follow all the oracles, p8 follows chibi and Chez (Gauche follows the import, as R does) and p9 follows chibi (cases: DESIGN E.2) | The oracles disagree on p8 and p9, so no single rule such as "bind at expansion time" describes C | chibi, Gauche and Chez disagree on p8 and p9 | row C, which is put off ([#1483]) |
| 4 | Value encoding | Decided 2026-11-28 in parts (ruling 8 on [#782]): raw addresses decided for 5a; 61-bit fixnums recorded as unchanged; the exact heap bit and eight primary heap tags confirmed as 5f's target; all three binding since the owner's ruling on [K6](#k6) of 2026-12-26, which took the place of stage 6's freeze (D6 (b) of `JIT_PRD.md`, [#1397]); self-tagged flonums kept under an amended [K6](#k6), whose clauses but the JIT one passed at 5f.6 (2026-12-26), and on which 5f closes (Q1 (a), the owner's ruling of that day on [#1058]); the JIT one was read by the JIT plan's probe the same day: passed on arm64 and missed on x86-64; **the owner ruled that day that the flonums stay in the value word** ([#1397]) | **Raw tagged addresses, 16 B aligned with a 4-bit low tag, turned into a pointer only as `base.with_addr(w & !15)` from the heap's reservation, never by an integer-to-pointer cast, with Miri on `patina-gc` and the core subset under `-Zmiri-strict-provenance` (5a); 61-bit fixnums under tag `000`; an exact heap bit (bit 2) and eight primary heap tags, the kind-to-tag table set at 5f from measured type-test frequencies as an engineering decision; sign-symmetric self-tagged flonums** ([§5](#5-value-encoding)); check builds keep a 16-bit generation stamp in bits 48–63 of a raw block address (T2-1 (a) on [#1052]; [§16](#16-testing-and-verification)) | NaN-boxing loses 61-bit fixnums; boxed flonums keep 19.8% of allocations [P]; offset addressing adds one `add` per access | Chez (tags folded into the displacement); CRuby flonums (the same exponent band, since Ruby 2.0); Gambit (self-tagging default in 4.9.6–4.9.7, reverted to heap flonums in 4.9.8) | 5a (addressing); 5f (heap bit, tags, flonums) |
| 5 | Strings and bignums | Decided 2026-12-23 (rulings D1a (a) and D1b (a) on [#1056]) | **UTF-32 inline strings (O(1) `string-set!`) and inline bignum limbs** ([§6](#6-object-model)) | UTF-8 halves string bytes but rewrites the string primitives (they kept working under UTF-32); `num-bigint` payloads would need finalization | — | 5d |
| 6 | Pauses: priority | Decided 2026-10-01 | **Throughput first; stop-the-world; bounded** ([§9](#9-collection), [§9.10](#910-pause-budgets)) | A hard latency target would add incremental marking through `barrier_mode`, with the barrier compiled into every heap that may run it ([§14](#14-pluggability-contract)) | Chez and Racket CS collect stop-the-world | — |
| 6 | Pauses: what "bounded" means | Proposed | **One budget form for minors and majors, with no term growing with dead objects or heap size**, checked by per-workload max pause and MMU(10 ms), the minimum mutator utilization over 10 ms windows ([§9.10](#910-pause-budgets)) | Another form changes the gates of stages 5, 7 and P; parallel marking (stage P) shortens majors without a latency target | Larceny's MMU log | 5 exit; 7b |
| 7 | SRFI 18 threading model | Decided 2026-10-01, by the research the owner delegated it to | **M:1 green threads, VM first, with interfaces written for N carriers over one heap** ([§18.1](#181-the-m1-design-and-its-n-ready-interfaces)) | — | Gambit, SRFI 18's reference implementation | 9 |
| 7 | Shared-memory parallelism | Proposed, pending owner review | **Not now**; start only when [§18.7](#187-decision-record)'s four conditions hold. Parallel stop-the-world marking (stage P) does not depend on this | Shared memory now or soon costs [§18.3](#183-cost)'s figures: 38–77 engineer-weeks itemized after stages 0–9 and P [I], about 2–9 engineer-years with overrun and recovery [A, I]. Isolates for share-nothing work: 3–5 weeks after 5e [I], starting no earlier than 5g, whose `MemoryBudget` they share | the retrofit histories of [§18.3](#183-cost) (OCaml, Racket places, CPython) | [§18.7](#187-decision-record)'s trigger |
| 7a | One threaded build or two | Open until [§18.7](#187-decision-record)'s trigger | — (one build only if the threaded build's tax is within the plan's 1% rule and its footprint within SS2's tolerance) | A higher threshold needs its own row | Chez kept a non-threaded build until 10.0 | [§18.7](#187-decision-record)'s trigger |
| 7b | `thread-terminate!` of a thread blocked in a system call | Open until [§18.7](#187-decision-record)'s trigger | — (may it wait for the call to return?) | — | — | [§18.7](#187-decision-record)'s trigger |
| 7c | Cheap threading additions | Decided 2026-11-01 in part, as stages 0, 2 and 3 acted on it; C6 is built (4b.2, [#830]: `NamespaceView`, a view type over `Environment`, the shape 4b's start decision 4 on [#782] set), C11 at 4e.6 ([#946]: `CodeBody: Send + Sync`), and the additions of stages 5, 6, 9 and P stay undecided (owner, 2026-11-02) | **Adopt [§18.6](#186-cheap-additions-decision-7c-scheduled-in-19)'s additions** in stages 0, 2, 3, 4b, 4e, 5, 6, 9 and P: 5–8 engineer-weeks [I] during the redesign | Drop them: the redesign's total falls by 5–8 weeks, and parallelism, if ever started, costs 9–15.5 weeks more (a net loss of 1–10 weeks) | — | 0 |
| 8 | JIT frame model and tiers | Decided 2026-11-24 | **JIT frames are the interpreter's frames in the one register stack: fragments are the only baseline**; every tier publishes tagged values at every suspension point; native frames on the machine stack only as a separate design if [K11](#k11) fires. Call and return instructions on these frames are not ruled out: Guile 3 pairs them on interpreter-format frames ([§11.2](#112-jit-frames-by-tier-the-tier-contract)) | Native call/ret needs native-stack abandonment at every `Transfer`, a depth cap and its own gates; native maps need a walker and deoptimization at capture | V8 Sparkplug; SpiderMonkey Baseline | 4d (frame header); 6 |
| 9 | Async interrupts in JIT code | Decided 2026-11-01, as stage 3 acted on it | **Yes:** free at calls, 2 instructions at back-edges, posted through a per-heap `InterruptHandle` that the REPL's SIGINT handler uses ([§12](#12-safepoints-and-polling)) | Back-edge polls go (0.3–1.9% saved in tight loops) and Ctrl-C fails in tight loops | V8 `StackGuard`; OCaml `young_limit` | 3 (`InterruptHandle`); 6 |
| 10 | Identity hashing | Decided 2026-12-23: O1 (a) on [#1055] | **Side-metadata `HASHED` plus the BFG extension on move; relative to the heap's first data byte; a symbol hashes by its name** ([§9.8](#98-identity-hash)) | Pin-on-hash blocks evacuation on eq-table heaps; GC-rehashed native tables mean rewriting SRFI 69/125 in Rust; a counter in a side table costs an entry and a lookup for every hashed object | Jikes RVM (`HASHED`, `HASHED_AND_MOVED`); Lilliput's repository, not the JDK as shipped, which keeps the hash in the header | 5c |
| 11, SD2 | Weakness scope and the symbol table | Decided 2026-11-28, with amendments (ruling 8 on [#782]) | **SRFI 124 and SRFI 254's ephemerons library now (`ephemeron-value`, `ephemeron-ref`), the composite `(srfi 254)` with guardians; a weak or ephemeron reference to an interned symbol strong, under §9.5's canonicality principle, uninterned symbols weak; a weak symbol table from 5c, with three conditions on 5c's issue; a symbol's identity hash a stored fixed-seed hash of its name, the interner a keyed hash seeded per heap; SRFI 125's weakness honoured over ephemerons after 5a's key-indexed fixpoint; guardians after stage 7, with a resurrection entry point reserved in 5a's traits; transport cells in Scheme, with no collector work** ([§9.5](#95-weak-references-and-ephemerons-with-no-on-rescans), [§17.2](#172-the-memory-contract)) | A strong symbol table, as in chibi and Gauche, keeps 32–48 B per symbol for ever, and the symbol rows of the steady-state lane become class D | Chez's weak table (its oblist flat at 49.4 MiB over 1 M symbols [P, Chez]), with chibi's and Gauche's key semantics (Chez breaks a symbol key referenced nowhere else unless the symbol has a property list or a top-level value) | 5a; 5c |
| 12 | Port finalization | Decided 2026-10-01 | **Flush and close at GC; `EMFILE` collect-and-retry where collection is possible; GC timing declared observable** ([§9.6](#96-finalization-and-ports-f1f7)) | Without it F2 and F3 stay divergent from chibi and Gauche, and descriptor exhaustion stays ([#607]) | chibi; Gauche | — |
| 13 | Embedding API: handles and teardown | Decided 2026-10-09 | **`Owned` and environment handles, rooted by a per-heap table the collector traces; each `eval_*` method gets an `_owned` twin returning `Owned`, a temporary name that the plain name takes back at 5e; a host environment keeps the meaning `Environment::with_parent` gives one, a child of the global environment; mandatory teardown** ([§11.5](#115-embedding-api)) | Scoped-only handles block long-lived host references; changing the `eval_*` return types in place breaks every host at once, against [#601]'s deprecation convention; a host environment built as a fresh namespace from import sets drops the meaning `with_parent` gives one today; without teardown every dropped interpreter leaks its heap ([#604], landed), and from 5e its reservation | Wasmtime and V8 handles | 2 |
| 13 | Embedding API: calls, host primitives and memory | Decided 2026-11-01 in part, as stage 3 acted on it; the `Backend` step's promise line is drawn (4b.3, [#831]) and its S1 taken (4b.12, [#839], the step's shape set by 4b's start decision 6 on [#782], [§11.5](#115-embedding-api)); `notify_idle` decided 2026-12-25 (Q4 (a) on [#1057]) and built at 5e.6; the near-limit and memory-pressure hooks and `MemoryBudget` were left out of 5g on 2026-12-26 ([#1377], [#1376]) | **Branded `with`, `Interpreter::call`, branded host primitives with a declared helper class (`Leaf` or `Transfer`, never `NoAlloc`), `interrupt_handle()`, many heaps per process, `Backend` migrated one step per stage, memory hooks, and an optional `MemoryBudget` shared by several heaps** ([§11.5](#115-embedding-api), [§17.3](#173-limits)) | Without `call` a host must evaluate source text to call a procedure; without a declared class the JIT treats every host primitive as `Transfer`; a trusted host `NoAlloc` lets safe Rust that allocates corrupt the heap under JIT code (an `unsafe` host `NoAlloc` declaration, or a context type with no allocation methods, would put that obligation on the embedder or on the type checker, and would save the write-back of `ap` and the reload of `ap` and `alloc_limit` around each host-primitive call [I]) | Wasmtime and V8 | 3; 5e (`notify_idle`); 5g (near-limit and memory-pressure hooks, the shared budget) |
| 14 | Dependencies; MMTk | Decided 2026-10-01, by the research the owner delegated it to: MMTk not adopted | **`patina-gc` depends on `libc` only**; loom models and any other new dependency wait for an explicit approval ([§14](#14-pluggability-contract)). Approved 2026-10-11: `syn`, `quote` and `proc-macro2` for the `Trace` derive's crate ([#686]) | An MMTk spike is 4–6 weeks, needs crate downloads, lives outside the default workspace, and MMTk's single instance per process conflicts with many heaps per process | in-tree collectors (Chez, OCaml) | 5a |
| 15 | Footprint and limits: scope | Decided 2026-10-01 | **Limits are part of the effort, organised around steady state** ([§17](#17-steady-state-the-memory-contract-and-limits)) | — | — | — |
| 15 | Footprint and limits: values | Decided 2026-11-24 in part: the interval as stage 1 built it ([#606]), the register stack's pages returned after 2 observations (4d) and `&stack-exhausted` (4d); the 2 majors of the heap's decommit on 2026-12-25 (Q5 (a) on [#1057]; built at 5e.5); `max_heap`'s default, 4 GiB in place of the 16 proposed, on 2026-12-25 (Q2 on [#1057]; built at 5e.7); `&heap-exhausted` built at 5e.9 and its payload at 5g.3; `MemoryBudget` ([#1376]) and the hooks that need a heap ceiling ([#1377]) were left out of 5g on 2026-12-26 (Q3 and Q4 on [#1059]); √L remains Proposed | **Whole-heap interval `max(8 MiB, 2·L)`, L being the live bytes after the last major; √L only for generational majors after an A/B; decommit with 2-major hysteresis; `max_heap` = min(4 GiB, 75%·B), its reservation from the heap ceiling; heaps given one `MemoryBudget` drawing these from its total; exhaustion raising `&heap-exhausted` or `&stack-exhausted`** ([§7](#7-heap-organisation), [§15](#15-heap-sizing-pacing-and-observability), [§17.3](#173-limits)). SD4–SD9 set the rest | Today only RAM limits a program, so these defaults are new limits; without a shared budget, N heaps or isolates in one process each default to 75%·B, and the process can be killed before any of them raises `&heap-exhausted`; larger ones cost VA per heap (318 heaps × 16 GiB is already about 5 TiB [P]), and none at all would need chained reservations ([K13](#k13)'s fallback, one more load in the barrier). √L without a nursery costs 1.15–2× more full marking and a 32 MiB first major [P] | .NET (75% of the container limit); Chez `heap-reserve-ratio` (decommit) | 4d; 5e; 5g |
| 16 | Front-end sequencing | Decided 2026-11-01, as stage 1 acted on it | **Unread provenance stores deleted in stage 1; identifiers as ids and inline provenance in stage 4c, before the new heap; lazy scope propagation as a parallel front-end project** ([§19](#19-stages)), since 2026-12-27 a part of the new expander (decision 1 of `macro/SYNTAX_CASE_DESIGN.md`) | Later: libload keeps 316 MiB of provenance [P], and syntax objects keep `Drop` | — | 1 |
| 17 | syntax-case timing | Decided 2026-12-27 (decisions 1 and 2 of `macro/SYNTAX_CASE_DESIGN.md`) | **After stage 5, when the owner wants it**, with an `ExpansionContext` (a literal pool and epoch-checked memos) that is a heap object and no root provider, and that retires the last `NoGcScope` at point C on the VM; sooner if [K16](#k16) fires there ([§11.3](#113-rust-code-the-soundness-boundary)) | Earlier: expansion needs rooting before the funnel exists | — | after 5 |
| 18 | Continuation end state | Decided 2026-11-28 (Q1 on [#782]) | **Design A** at stage 4e, in the interim shape: one arena object whose payload is a boxed slice of register-stack words, with winds, handlers and prompts as separate immutable heap objects; the slice charged as heap bytes from its first PR; a delimited capture records only the handlers and winds inside its own extent; C′ only if post-JIT capture-at-depth benchmarks demand it ([K15](#k15)), which records capture and reinstatement separately. Its case is exact accounting and the weak tables' deletion, not speed: in the toy as the research of 2026-11-28 on [#782] re-modelled it, it moves a depth-1,000 capture by −1 to −5% (−1 to −2% in 4e.1's re-run, [#941]), since the dead-slot walk is about 80% of the cost ([§13](#13-continuations-and-stacks)) | C′ earlier: O(1) capture sooner, at medium-high risk to the matrix | chibi, MIT Scheme, Guile, Racket BC and GHC's `control0#` copy eagerly (A); Chez (C′); Larceny and Gambit reinstate a frame at a time, C′'s family rather than A's | 4e |
| 19 | Recording divergences | Decided 2026-11-01, as stage 0 acted on it | **Record now the rebinding cases of decision 3 under R ([#603]); then each semantic change, in its own PR, with its oracle-scored rows** ([§19](#19-stages)'s rules) | — | — | 0 |
| 20 | JIT code memory | Decided 2026-12-28 (J3's seventh step, [#1441]) | **Blocks of 64 KiB in ordinary pages (`mmap`, `mprotect`), each writable only while a body is copied in, and unmapped with its last body, but for one that stays for the next body, under a cap** ([§9.7](#97-code-liveness-including-the-eager-release-contract), [§17.2](#172-the-memory-contract); [`JIT_PRD.md`](JIT_PRD.md) §5.11). Until then the proposal was one `MAP_JIT` reservation with slabs and epochs | A `MAP_JIT` reservation works in a hardened macOS app with the narrower of Apple's two entitlements (`allow-jit`), but hosted Macs do not enforce its protection, so no lane could test it. Freeing single bodies would keep less memory where one of a block's bodies lives | — | the JIT track's first merged stage |
| 21 | Budget order | Decided 2026-11-01, as stages 1–3 acted on it | **Representation first** (stages 1–5), algorithms second (7–8) ([§4](#4-thesis-and-key-bets)) | Collector-first builds an algorithm on 72 B slots and `Rc` payloads that must be rewritten anyway | — | before 1 |
| 22 | Home of the design and the plan | Decided 2026-10-01 | **One PRD file, this one**, superseding the archived stage-5 PRD; `docs/GC_DESIGN.md` stays the as-built description; the research record is `PRD/study/gc/`; work-item detail lives in the stage issues ([§22](#22-work-items)) | — | — | — |
| 23 | Threads blocked for ever | Proposed | **Rooted until they terminate**, through the scheduler's root provider, and scored by hand against Gambit and chibi on the `blocked-threads` probe (100 K threads blocked for ever on fresh mutexes nothing else reaches) ([§18.1](#181-the-m1-design-and-its-n-ready-interfaces)) | Collecting such a thread frees its stack and table entry through `FinalKind::Thread`, but diverges from both oracles (observable through Gambit's `thread-group->thread-list`, and through memory under SRFI 18 alone) and needs a `DIVERGENCES.tsv` row against each | Gambit (thread groups); chibi (its list of paused threads) | 9 |
| 24 | Pluggability | Decided 2026-11-28, with amendments (ruling 8 on [#782]); since 2026-12-26 `GcAttrs` is not frozen, and the tests of its offsets stay (D6 (b) of `JIT_PRD.md`, [#1397]) | **One production collector type, `MarkRegion<CoreModel>`, bound by `ActiveGc` behind `Collector<M>` and `GcAttrs`, downstream crates naming `Heap`, never `Heap<C>`; no collector type selectable at startup or by a non-additive Cargo feature, policies and modes being settings of that type per heap or per run; two named nulls, `NullGc<M>` in the conformance suite only and `PATINA_GC=null` a measurement mode not offered to embedders; a complete reference collector in 5a's conformance suite; a rule for retiring modes; the frozen `GcAttrs` keeping their `Call` and `Runtime` arms; an experimental second implementation behind an additive feature not excluded, with its own row and lanes** ([§14](#14-pluggability-contract)) | A HotSpot-style catalogue needs per-collector emitter hooks in every tier (for Patina an arm per new `GcAttrs` kind) and a test matrix per collector, its dominant cost, which would roughly double every GC lane [I]; HotSpot itself is retiring modes (JEPs 474, 490) | HotSpot's GC interface (JEP 304), without its catalogue | 5a |
| 25 | A heap's policy at run time | Decided 2026-12-28 (J3's seventh step, [#1441]) | **Fixed for the heap's life:** its policy bits and `GcAttrs` come from `HeapConfig` at creation; a measured gate changes the default for new heaps; the compiled tier compiles nothing for a heap whose attributes it was not written for ([§9](#9-collection), [§14](#14-pluggability-contract)) | Run-time adaptivity, a possible later project ([#1472]): a flip becomes a posted `POLICY` event that invalidates every installed body (§13) and runs a major arming every pointerful granule | HotSpot fixes its barrier set when the VM starts | 6 |
| SD1 | SS1–SS5 as acceptance criteria | Decided 2026-11-01, as stage 0 acted on it | **Yes, on deterministic readings**, phased in from stage 0 as [§19](#19-stages) lists; wall-clock pauses, MMU and RSS stay nightly signals ([§17.1](#171-definition)) | Guideline only | — | 0 |
| SD3 | Run-time cells, records, symbols | Decided 2026-11-01, its symbol part with decision 11 | **Mortal** (M1, [§17.2](#172-the-memory-contract)): run-time cells and binding records from 4b, the global and library namespaces being roots, so a specifier's or a replaced library's namespace dies with its holders; symbols with decision 11's weak table (5c) | Immortal: 274 binding records leaked per `(environment '(scheme base))` call, 8.8 KB at the final 32 B or 19.7 KB as 72 B arena slots, `env-churn` and `env-lambda` red on both backends, and pauses grow | — | 4b |
| SD4 | What `max_heap` counts | Decided 2026-12-25 (Q6 on [#1057]; built at 5e.7) | **External bytes included**; under a shared `MemoryBudget`, every member heap's bytes count against its total ([§17.3](#173-limits)) | Heap only (HotSpot, .NET, V8): Rust-table leaks get past the limit | — | 5e |
| SD5 | Stacks | Decided 2026-11-24 | **The main stack separate, default min(8 GiB, 25%·B), and at most 25% of `RLIMIT_AS` until 5e fits the heap ceiling; green-thread pages charged** ([§11.1](#111-vm-frames-and-the-stack-watermark), [§17.3](#173-limits)) | One budget for all (Gambit, Erlang, Chez; Go and GHC keep both a shared limit, off by default, and a cap per stack) | GHC (80% of RAM a thread); JVM, V8, OCaml | 4d |
| SD6 | Progress guard | Proposed; measured at 5g.2, and not built: 5e's rule ends such a heap without a counter (Q1 on [#1059]) | **Counts majors paced at a `max_heap` or shared-budget clamp, and bytes** ([§17.3](#173-limits)) | Time-based (HotSpot, V8, Go): not deterministic | HotSpot's overhead limit, without its time term | 5g |
| SD7 | Idle trim | Decided 2026-12-25 (Q3 (a) on [#1057]) | **On: at most one idle major per paced cycle, with back-off; only prompts and `notify_idle` in deterministic runs** ([§17.1](#171-definition)) | Off (G1 before JEP 346) or a timer (ZGC 300 s, V8 8 s) | G1 periodic collection (JEP 346), counted in waits rather than time | 5e |
| SD8 | Soft target | Left out of stage 5 by the owner on 2026-12-26; it is [#1379] | **Opt-in, in bytes** ([§17.3](#173-limits)) | `GOMEMLIMIT` with a CPU limiter | HotSpot's `SoftMaxHeapSize` | — |
| SD9 | Exit status on exhaustion | Decided 2026-11-24 | **The status of any uncaught error** ([§17.3](#173-limits)) | A distinct status (GHC: 2 for the stack, 251 for the heap) | Python, Node, Ruby, Java (1); Go, OCaml (2) | 4d |

**Part I, the design contract (§3–§18).** Every stage builds toward these sections; a stage that needs to change
them changes this text in its PR.

## 3. Prior art: what we take from whom

The last column condenses DESIGN Appendix G, which gives the detail and the source of each rejection.

| Decision | Taken from | Primary sources | Not taken, and why |
|---|---|---|---|
| Allocation never collects; collection only at polls; Rust holds raw values between polls | Chez Scheme; gc-arena's "mutation XOR collection" | Chez `c/alloc.c`, `s/library.ss:1194-1240`; https://github.com/kyren/gc-arena | Allocation that may collect, with handles everywhere (SpiderMonkey's exact rooting, V8 `HandleScope`, Racket BC `xform`): a rooting obligation on ~1,300 Rust call sites |
| Raw tagged addresses, tag folded into the displacement; 16 B alignment; headerless pair, procedure (code first) and record (type first) | Chez (`TYPE(x,t)`, closure code word) | Chez `s/cmacros.ss:478-481,822-829`, `c/types.h` | Today's per-arena `u32` indices; V8's 32-bit compressed fields and NaN-boxing, both of which lose 61-bit fixnums |
| Self-tagged flonums, judged with inline flonum operations in both arms | Melançon, Serrano, Feeley, OOPSLA 2025 (Gambit) | https://arxiv.org/abs/2411.16544 | Boxed flonums (19.8% of allocations [P]); NaN-boxing; judging by interpreter wall time, which generic numeric dispatch dominates |
| 16 B granules with a side metadata byte; mark-region allocation; lazy sweep that reads only metadata | Whippet nofl/mmc; Immix; RC Immix | https://github.com/wingo/whippet (`src/nofl-space.h`, `doc/collector-mmc.md`); https://www.steveblackburn.org/pubs/papers/immix-pldi-2008.pdf; https://www.steveblackburn.org/pubs/papers/rcix-oopsla-2013.pdf | Chez's 19 spaces × 8 generations and its 3-level radix lookup; size-class free lists (OCaml 5), +7% retired instructions in RC Immix |
| Opportunistic evacuation with a free-block reserve | Immix; Whippet `mmc.c`; Chez/Racket CS mark-in-place; Wingo's heap-growth livelock | Whippet `src/mmc.c:656-715`; Chez `c/gc.c:35-110,1010-1036`; https://wingolog.org/archives/2025/05/22/whippet-lab-notebook-guile-heuristics-and-heap-growth | Full copying (2× space); never moving (Wingo's fragmentation livelock has no other cure) |
| Sticky mark bits for generations, behind a measured switch | Demers et al., POPL 1990; MMTk StickyImmix (the Ruby and Julia defaults); Whippet mmc; JSC's eden collections. Weighed: Wingo's losses on nboyer and splay and Go's rejection of generational barriers, against HotSpot, where every collector family went generational (ZGC, JEP 439, its non-generational mode removed by JEP 490; Shenandoah, JEP 521) | https://wingolog.org/archives/2025/02/09/baffled-by-generational-garbage-collection; https://go.dev/blog/ismmkeynote; https://openjdk.org/jeps/439; https://openjdk.org/jeps/490; https://openjdk.org/jeps/521; https://github.com/mmtk/mmtk-core (`src/plan/sticky/immix`); https://webkit.org/blog/12967/understanding-gc-in-jsc-from-scratch/ | Assuming either answer: a switch and a measurement instead ([K1](#k1)); a copying nursery first, which needs the largest set of prerequisites ([K4](#k4)'s fallback) |
| Field-logging barrier with armed-bit polarity, an inline slow path, a per-mutator store buffer | LXR; Whippet; MMTk `FieldBarrier` | https://arxiv.org/abs/2210.17175; Whippet `api/gc-barrier.h:61-91`; https://wingolog.org/archives/2024/10/03/preliminary-notes-on-a-nofl-field-logging-barrier; https://www.steveblackburn.org/pubs/papers/barrier-ismm-2012.pdf; https://openjdk.org/jeps/522 | Chez's store buffer (0.5–1.0 entries per barrier store [P]); cards (they need heap parsability and misfire under sticky marks); OCaml's ref table, which does not deduplicate (24,504 entries against 5 on nboyer [P]) |
| One GC interface consumed by every execution tier; barriers expanded late from one definition; initializing stores unbarriered | HotSpot's GC interface (JEP 304: `CollectedHeap`, and a `BarrierSet` realized per tier as `BarrierSetAssembler`, `BarrierSetC1`, `BarrierSetC2`); JEP 475; G1's `on_slowpath_allocation_exit` | https://openjdk.org/jeps/304; https://openjdk.org/jeps/475 | HotSpot's several production collectors chosen at startup, and per-collector code-generation hooks in each compiler: Patina has one JIT and one collector (decision 24); expanding barriers early (10–20% of C2 compile time, JEP 475) |
| Windows that cannot collect are confined, counted and bounded, never silently extended | HotSpot's GCLocker, whose stalls JEP 423 removed from G1 by region pinning | https://openjdk.org/jeps/423 | Silently extending a window that cannot collect (GCLocker's stalls) |
| Ephemerons resolved by key; never older than key or value; one fixpoint | Whippet `gc-ephemeron.c`; SRFI 124, SRFI 254 | https://wingolog.org/archives/2025/01/09/ephemerons-vs-generations-in-whippet; https://srfi.schemers.org/srfi-254/srfi-254.html | Round-based rescans: O(n²) ([#609]) |
| A finalization registry split by generation; Rust-only finalizers; guardians fill queues | OCaml custom blocks; Chez guardians | https://openjdk.org/jeps/421; https://wingolog.org/archives/2024/07/22/finalizers-guardians-phantom-references-et-cetera | Java-style finalizers (deprecated by JEP 421: resurrection, unpredictable latency) |
| Young and old lists in the large-object space | MMTk's treadmill (`alloc_nursery`, `collect_nursery`) | https://github.com/mmtk/mmtk-core (`src/util/treadmill.rs`) | Releasing LOS runs only at majors: a dead young object over 8 KiB would wait up to 256 minors |
| Identity-hash state in side metadata, extension word on move | Bacon, Fink, Grove (ECOOP 2002); Jikes RVM; Lilliput's repository. The JDK's compact headers as shipped (JEP 519) keep a 31-bit hash in the header | https://github.com/JikesRVM/JikesRVM/blob/master/rvm/src/org/jikesrvm/objectmodel/JavaHeader.java; https://github.com/openjdk/lilliput/blob/master/src/hotspot/share/oops/markWord.hpp; https://openjdk.org/jeps/519 | Pinning on first hash (it blocks evacuation on eq-table heaps); a moved-hash side table (a probe on every call); GC-rehashed native tables (Patina's tables are Scheme) |
| JIT values published as tagged values to VM frames before every non-`Leaf` call; no native stack maps | V8 Sparkplug; SpiderMonkey Baseline; the Guile 3 JIT | https://v8.dev/blog/sparkplug; Cranelift `cranelift/codegen/src/ir/user_stack_maps.rs:6-13`; https://fitzgen.com/2024/09/10/new-stack-maps-for-wasmtime.html | Cranelift user stack maps in any tier; raw slots in published frames; conservative stack scanning (the [#423] tests forbid it) |
| Precise roots everywhere; no conservative scanning | V8 handles, SpiderMonkey `Rooted<T>` | https://webkit.org/blog/7122/introducing-riptide-webkits-retreating-wavefront-concurrent-garbage-collector/ | JSC's conservative, non-moving scan: Patina's references would be its worst case |
| Two helper classes, `Leaf` and `Transfer` | V8 Sparkplug, SpiderMonkey Baseline (runtime calls resume at bytecode resume points) | https://v8.dev/blog/sparkplug | A class that may collect but must return to the same fragment: preemption, signals and deoptimization all resume elsewhere |
| A minor-GC stack watermark as a strided return barrier | JEP 376; Loom return barriers; OCaml `Already_scanned` | https://openjdk.org/jeps/376; https://openjdk.org/jeps/444 | A compare on every `Return`; a minor forced whenever the stack grows; lowering one frame per cold path |
| Poll folded into the stack limit; owner-only reset with a re-check | V8 `StackGuard`; OCaml `young_limit`; Lin et al. on yieldpoint costs | V8 `src/execution/stack-guard.cc:38,169`; OCaml `runtime/domain.c:387-396,2022-2058`; https://doi.org/10.1145/2754169.2754187 | HotSpot's poll page, a trap Cranelift cannot express as a safepoint; today's per-instruction poll (+1.1–1.4%) |
| A deterministic tick quantum for preemption | Chez `%trap` | Chez `s/cmacros.ss:2119`, `s/library.ss:1194-1240` | Timer-driven preemption in the test lanes |
| Triggers in bytes plus external bytes; whole-heap interval 2·L; √L majors only beside a nursery; MemBalancer opt-in | Chez phantom bytes; OCaml custom memory; Racket CS; Kirisame, Shenoy, Panchekha | Racket `racket/src/cs/rumble/memory.ss:35-56,141-160`; https://arxiv.org/abs/2204.10455 | Counting objects (today); the √L rule without a nursery (1.15–2× more full marking [P]); time-based sizing in deterministic lanes |
| Decommit with hysteresis, in coalesced runs, after the pause | Chez `heap-reserve-ratio` | Chez `c/segment.c:460-484` | Decommitting to `reserve + 1·L` after every major (it re-faults the next cycle, 25–60 µs per MiB [P]); syscalls inside the pause; `MADV_FREE` alone, which leaves RSS unchanged on macOS [P] |
| Continuations as immutable traced snapshot objects (design A) | Larceny's stack-cache flush; Gambit; Chez (for C′) | Hieb, Dybvig, Bruggeman, PLDI 1990; Chez `c/schsig.c:58-150` | Segments or C′ first (medium-high risk to the matrix); Cranelift `stack_switch` (x64 only, one-shot) |
| Fast paths as data; static selection; spaces composed into plans; a null collector as lower bound | Whippet `api/gc-attrs.h`; MMTk plans; JEP 318 | https://openjdk.org/jeps/318; https://openjdk.org/jeps/474 | A catalogue of production collectors (ZGC, Shenandoah and Lua each retired a mode for its maintenance cost); `dyn` on fast paths |
| One declarative layout specification generates every traversal | Chez `s/mkgc.ss` (fused collection and accounting made "a GC with accounting about twice as fast" in Racket CS) | Chez `s/mkgc.ss:1-118`; https://github.com/cisco/ChezScheme/commit/37a515ca274e5f16510c1608ff37a9dae58ebd27; https://github.com/racket/racket/commit/282ec8125afe4ef05135e440ec72ee7d0f9d6f8d | Hand-written tracers: Patina's went exponential before deduplication (6.8 s per GC at depth 26) |
| A context that cannot collect; collection only through the driver's capability; a `'gc` brand; root scopes and owned handles only at boundaries | gc-arena; Wasmtime `RootScope`/`OwnedRooted`; Nova's `NoGcScope` | https://docs.wasmtime.dev; Wasmtime `crates/wasmtime/src/runtime/gc/enabled/rooting.rs:255-299,1379-1409`; https://trynova.dev/blog/garbage-collection-is-contrarian | Shadow stacks everywhere; conservative scanning of the Rust stack (Alloy); a brand without a separate collect capability, which lets values survive a nested collection |
| The mutator is the carrier, not the green thread; protocols written for N mutators; blocking calls leave the mutator | Go's per-P `mcache`; Loom carrier threads; OCaml 5 domains; Chez thread contexts | https://go.dev/src/runtime/mcache.go; https://openjdk.org/jeps/444; https://arxiv.org/abs/2004.11663; Chez `c/thread.c` (`Sdeactivate_thread`) | OS threads now; isolates as a premise of the GC |
| SRFI 18 objects on one shared heap; threads blocked for ever rooted until they terminate | SRFI 18; Gambit (thread groups hold every non-terminated thread); chibi (a global list of blocked threads) | https://srfi.schemers.org/srfi-18/srfi-18.html; Gambit `lib/_thread#.scm:1346`, `lib/_thread.scm:1649`; chibi `lib/srfi/18/threads.c:165-206` | Collecting a thread blocked for ever on unreachable objects: it diverges from Gambit and chibi (decision 23) |
| A weak symbol table; a memory budget from the container limit; an overhead-limit guard; idle uncommit | Chez (weak oblist); .NET (75% of the container limit); HotSpot's overhead limit; G1 periodic GC (JEP 346), ZGC uncommit | `PRD/study/gc/followup/steady/prior-art.md`; https://openjdk.org/jeps/346 | A strong symbol table (chibi, Gauche; decision 11); time-based overhead limits and idle timers, which are not deterministic (SD6, SD7) |
| A bespoke in-tree engine with MMTk-shaped seams | MMTk's binding decomposition | https://github.com/mmtk/mmtk-core | MMTk as the engine: one instance per process against 318 heaps in one test process [P], GC on worker threads, an untagged `ObjectReference` that forces pair headers (decision 14) |
| Patina's own code reservation with `MAP_JIT`; W^X toggled in one install function | — | Cranelift `cranelift/jit/src/memory/system.rs`, `cranelift/jit/src/backend.rs:164,206` | `cranelift-jit`'s `JITModule`: no `MAP_JIT`, and it frees only whole modules |
| No incremental or concurrent marking now; an SATB arm reserved for slow paths | Racket CS; LXR | https://arxiv.org/abs/2112.07880 | Load barriers and concurrent compaction (ZGC, Shenandoah: about 5.4% average read-barrier cost), against decision 6's throughput first; Larceny's regional collector (about 1.8× elapsed time) |
| Parallel stop-the-world marking on per-heap GC workers; evacuation destinations chosen sequentially | HotSpot Parallel and G1; MMTk work packets; Whippet's work-stealing tracer | Whippet `doc/collector-mmc.md`; https://wingolog.org/archives/2025/07/08/guile-lab-notebook-on-the-move | Chez's ownership-partitioned parallel collector (no speed-up with one mutator); racing evacuation with CAS forwarding (addresses would depend on the schedule) |

## 4. Thesis and key bets

Build first the common core every candidate design needs: a stable block heap; headers and inline payloads with no
Rust `Drop`; byte pacing; a slot-based root contract; a context type in place of `Rc<RefCell<Heap>>`, with collection
reachable only from the driver; global cells; continuations as heap objects; traced code liveness. The first
production collector is the plainest that removes the measured costs, **non-moving, whole-heap mark-region**;
generations and evacuation come later on the same space, metadata byte, barrier and JIT ABI, each a per-heap setting
fixed at the heap's creation, whose default a pre-registered measurement turns on (decision 25). The JIT-facing
contract was to be frozen after a throwaway Cranelift spike; since 2026-12-26 nothing freezes it ([§19](#19-stages), row
6).

| # | Bet | If wrong |
|---|---|---|
| B1 | **Representation dominates**; a copying nursery is second-order on Patina's bimodal survival | [K9](#k9) stops after stage 5 and re-plans; [K4](#k4) builds the copying nursery |
| B2 | **Allocation never collects**, through the JIT era | [K16](#k16) bounds the windows that cannot collect and adds a collection point at the offending site; making allocation collect is not the fallback (230–890 Rust functions hold values across allocation [S]) |
| B3 | **A granule field-logging barrier costs under 1% in the interpreter and at most 2% in JIT code** | [K2](#k2): the card plus young-filter runner-up |
| B4 | **Fragmentation is containable without moving** until evacuation lands | [K3](#k3) pulls evacuation forward |
| B5 | **No tier needs Cranelift stack maps or raw slots in published frames** | [K12](#k12): more `Leaf` helpers and inlining; native maps only through a separately approved design |
| B6 | **Self-tagged flonums pay** (≥ 70% immediate on float code; fewer bytes and cycles with inline flonum operations in both arms; ≤ 1% elsewhere) | [K6](#k6) was to revert to 16 B boxes. Settled 2026-12-26: they stay |

**Candidates considered.** Five architects each argued one starting philosophy, and this design is the synthesis
(DESIGN Appendix A records the panel's findings).

| Proposal | Starting philosophy | Kept | Dropped |
|---|---|---|---|
| [`proposal-chez.md`](study/gc/design/proposal-chez.md) | Chez-faithful hybrid: a copying nursery for every type, promotion into typed old spaces marked in place, ¾-live evacuation | allocation never collects; polls where every value is in VM memory; one declarative layout specification; the ¾-live evacuation rule; per-block pinning | the copying nursery as the first collector (it is [K4](#k4)'s fallback, since queue3 and deeprec survive 100%); typed old spaces; frozen-chunk continuations first (C′ comes later, if [K15](#k15) allows) |
| [`proposal-bounded.md`](study/gc/design/proposal-bounded.md) | RegionGen: a bounded-pause generational mark-region collector, starting from OCaml 5 | Whippet-style mark-region with a metadata-only lazy sweep; armed-bit field logging with an SATB arm in the slow path; pause budgets | incremental marking as a planned stage (no latency goal, decision 6); the chunked copying nursery; a register-stack scan budget, which would force 10³–10⁴ extra minors on deeprec; a fuel counter as the poll word (kept only as Tick mode for SRFI 18) |
| [`proposal-evolve.md`](study/gc/design/proposal-evolve.md) | A non-moving mark-region heap first, with evacuation and generations added as measured switches | the plan's spine: the common core, whole-heap non-moving `MarkRegion`, sticky generations and evacuation as per-heap switches, a measured win per stage | pin-on-hash, replaced by the BFG extension |
| [`proposal-mmtk.md`](study/gc/design/proposal-mmtk.md) | MMTk-shaped, with mmtk-core as a gated engine | MMTk-shaped seams (`ObjectModel`, plans, `BumpPointer` offsets); its own conclusion against MMTk on day one | the MMTk adapter stage (decision 14) |
| [`proposal-jitfirst.md`](study/gc/design/proposal-jitfirst.md) | Representation and ABI derived from the machine code a Cranelift tier should emit | the value word with one heap bit, VM frames as the only home of values, the poll folded into the stack limit, the ABI frozen after a spike | closures whose word 0 is a machine entry (word 0 is a descriptor reference, so code liveness is marking); the interpreter calling convention redesigned with continuations before the spike; a copying nursery as the second collector |

## 5. Value encoding

*Implements decision 4 (decided 2026-11-28 in parts: addressing for 5a, the heap bit and tags 5f's target; self-tagged
flonums kept by the owner's ruling of 2026-12-26 on [K6](#k6)).*

`Word` (today `TaggedValue`) stays `#[repr(transparent)] u64` and `Copy`.

```
 low bits      meaning                         decode / layout
 ...xxxx 000   fixnum, 61-bit signed           n = w >> 3 (arithmetic)
 ...xxxx 001   immediate (specials, chars,     low byte = sub << 3 | 001; payload in bits 8–63
               object headers)
 ...sxxx 010   flonum, self-tagged, band A     see below; bit 3 is the sign
 ...sxxx 011   flonum, self-tagged, band B
 ...a    1xx   HEAP REFERENCE (bit 2 set)      4-bit tag k = w & 15, address = w − k (16 B aligned)
```

| `w & 15` | Kind | Word 0 of the object | Field *i* load |
|---|---|---|---|
| `0100` | pair (headerless) | car | car `[w−4]`, cdr `[w+4]` |
| `0101` | VM closure (headerless) | code-descriptor reference (a `1111` value) | free variable *i* at `[w+3+8i]` |
| `0110` | vector | header | element *i* at `[w+2+8i]` |
| `0111` | record (headerless) | record-type reference | field *i* at `[w+1+8i]` |
| `1100` | string (pointer-free) | header | UTF-32 unit *i* at `[w−4+4i]` |
| `1101` | symbol (non-moving, mortal) | header | — |
| `1110` | bytevector (pointer-free) | header | byte *i* at `[w−6+i]` |
| `1111` | other headered object | header | word *k* at `[w−15+8k]` |

- **Fixnum `000`** lets a JIT add tagged words with `adds`/`b.vs`; a tagged index is a byte offset for 8-byte
  elements. **`#f` is `0x01`**, so `if` is one compare; today's specials keep their bit patterns
  (`crates/patina-core/src/tagged_value.rs`: `TaggedValue`'s special-value constants [S]).
- **One exact heap bit:** the barrier's value filter is one `tbz w, #2`, removing 64% of heap stores [P, store-mix
  census]. Seven kinds get primary tags, so their type tests need no header load (calls are 10–31% of dispatches [P]).
  5f.1 counted the type tests of the benchmark sets on both backends and kept this table ([#1058]): closures, pairs,
  vectors and records are most of what the VM asks for, and symbols lead what a program's own predicates read a header
  for. No workload asks for a bytevector, whose length check reads the header anyway; but no other kind earns its tag.
  A captured variable's cell, the most read, would save 0.2–0.7% of instructions on the rows that read it most and no
  cycles, and compiled code needs no test of one.
- **Code references are values** (`1111` references to code descriptors): code liveness is ordinary marking. The aarch64
  sequences (a checked `car` in 4 instructions, `vector-ref` in 10) are confirmed by stage 6; detail: DESIGN H.1.

**Flonums.** With `raw = f64::to_bits(d)` and `K = 1 << 60`: `encode(d) = rotate_left(raw − K, 4)`, immediate iff
`(w & 7) ∈ {0b010, 0b011}`; `decode(w) = rotate_right(w, 4) + K`. Exponent tops `011` and `100` land on tags `010` and
`011`, so every double with |d| in [2⁻²⁵⁵, 2²⁵⁷), of either sign, is immediate (Melançon, Serrano and Feeley's
three-band variant minus the ±0/subnormal band, which keeps the heap bit exact). Other doubles are 16 B boxes: ±0.0,
±∞ and the canonical NaN use **immortal canonical boxes**, so producing them never allocates. The encoding is
canonical, so `eqv?` is a bit compare for immediates. Observable changes (`eq?` on equal in-band flonums; SRFI 69 `eq?`
tables finding equal flonum keys; flonum-keyed ephemerons never breaking) are checked against the oracles in stage
5f and recorded in `DIVERGENCES.tsv` where they differ. Built at 5f.4 and turned on at 5f.5 ([#1058]), each canonical box
made when first used. The encoding was judged with type-specialised flonum arithmetic in both arms, because generic
numeric dispatch was about 51% of fibfp's samples [P], and passes each clause of [K6](#k6) but the JIT one (5f.6), which
it passes on arm64 and misses on x86-64. The owner kept it.

**Immediates (`001`).**

| Low byte | Value | Notes |
|---|---|---|
| `0x01`, `0x09`, `0x11`, `0x19`, `0x21` | `#f`, `#t`, `()`, eof, unspecified | unchanged |
| `0x29` | default-object | |
| `0x31` | `BWP`, a broken ephemeron's key and value | never reaches Scheme: `ephemeron-key` and `ephemeron-datum` answer `#f` for it (`crates/patina-tests/tests/ephemerons.rs`: `a_datum_referring_to_its_key_does_not_retain_it` [S]) |
| `0x39` | `UNBOUND`, a global-cell placeholder | never reaches Scheme |
| `0x41` | char | `(cp << 8) \| 0x41`; moves here from today's tag `010` |
| `0x81` | object header | `len << 16 \| type << 8 \| 0x81`; never a value |
| `0xD9` | `DEAD_SLOT` | fill for dead register slots in the debug-poison and zeal lanes (§11.1) |
| `0xE9` | `FWD_CHECK` | debug check word written into evacuated objects |
| `0xF1` | `IMPORTED`, a frame's import marker | renamed from `FORWARDED`, not deleted: never in a namespace, whose slot words are binding records (4b.6, [#834]; the owner's ruling D5/D6 of 2026-11-06 there) |
| `0xF9` | `GC_POISON` | debug and torture poison (exists today) |

**Forwarding** state lives in the side metadata byte (`FORWARDED`, §7), not in object words. An evacuated object's
word 0 holds the new untagged address, and a visitor rewrites a slot as `new | (old & 15)`, identically for
headerless and headered objects. Stages 5b–5e decoded a transitional tag map; the words carry the final tags since 5f.3
([#1058]).

## 6. Object model

**Header** (headered kinds only): `length / payload (48 bits) | type (8) | 0x81`, an immediate, written once by the
constructor. **No GC state and no mutable flags live in a header**: mark, end, log, hash and forwarding live in side
metadata. Immutability variants use distinct type codes (`T_VECTOR` = 1, `T_VECTOR_IMM` = 2, both below 32).

**Invariant W (value-only words).** Every word of every object the barrier can log, and every word of a captured
continuation, is a value or has low bits `000` (reads as a fixnum): headers are immediates, descriptor and record-type
references are values, constructors write padding as fixnum 0. A minor re-reads both words of a logged granule as
values (§10), so W makes granule logging sound; capture clears dead slots and no tier keeps raw slots in a published
frame (§11.2), so the core traces a continuation word by word without parsing frames (§13). A `CodeDesc`'s raw fields
are declared raw in the layout specification, never scanned, and never a barrier target.

**Layouts.** Sizes round up to 16 B; "pf" means pointer-free; "NMS" is the non-moving space (§7).

| Kind | Tag | Words | Bytes; space |
|---|---|---|---|
| pair | `0100` | car, cdr | 16 |
| procedure: VM closure | `0101` | descriptor ref, fv₀…fvₙ₋₁ | 8+8n |
| procedure: primitive | `1111` | header, index of its `Procedure` (fixnum) | 16; immortal |
| procedure: parameter | `1111` | header, value (transitional shallow binding by swap), converter; from stage 9: header, global-value cell, converter | 32 |
| procedure: continuation | `1111` | the captured object itself: "continuation (design A)" below | |
| procedure: tree-walker lambda | `1111` | header, host id (fixnum) | 16 |
| vector | `0110` | header(len), e₀… | 8+8n |
| record | `0111` | record-type reference, f₀…fₙ₋₁ | 8+8n |
| string | `1100` | header(len), UTF-32 units | 8+4n, pf |
| symbol | `1101` | header(len), hash (fixnum: fixed-seed hash of the UTF-8 name), UTF-8 bytes | 16+len, pf; NMS, allocated old (immortal when the binary names it) |
| bytevector | `1110` | header(len), bytes | 8+n, pf |
| flonum box | `1111` | header, f64 | 16, pf |
| bignum | `1111` | header(limbs; sign by type code), u64 limbs | 8+8n, pf |
| ratnum / complex | `1111` | header, num, den / re, im | 32 |
| cell (box, `MutableCell`) | `1111` | header, value | 16 |
| record type | `1111` | header, name, parent, uid, field names, nfields (fixnum), flags (fixnum), pointer mask | 64; NMS |
| identifier | `1111` | header(scope-set id in the length bits), symbol, source id (fixnum) | 32 |
| ephemeron | `1111` | header, key, value (reported through `SlotVisitor::ephemeron`, never as two strong slots), GC link (collector-private: fixnum 0 outside a collection, never traced) | 32 |
| promise | `1111` | header, box → `[hdr PBOX][done (fixnum)][value-or-thunk]` (SRFI 45 sharing) | 16 + 32 |
| values | `1111` | header(n), v₀… | 8+8n |
| condition | `1111` | header(kind), message, irritants, extra | 32 |
| prompt tag | `1111` | header, id (fixnum), name symbol | 32 |
| label placeholder (parser only) | `1111` | header, label (fixnum) | 16 |
| core syntax | `1111` | header, form (fixnum) | 16; immortal |
| port | `1111` | header, port id (fixnum) | 16 |
| host handle | `1111` | header(kind), host id (fixnum), optional literal vector | 16–32 |
| environment specifier | `1111` | header, namespace id, flags | 32 |
| thread (SRFI 18) | `1111` (`T_THREAD`) | header, thread id and state (fixnum: new, runnable, blocked, terminated; id −1 when no `GreenThread` exists), name, specific, thunk (until started) or result, end exception, joiners (a waiter queue) | 64 |
| mutex | `1111` (`T_MUTEX`) | header, name, specific, owner (a thread, or a state immediate: not owned, abandoned, not abandoned), waiters | 48 |
| condition variable | `1111` (`T_CONDVAR`) | header, name, specific, waiters | 32 |
| time (SRFI 18) | `1111` | header, f64 seconds | 16, pf |
| continuation (design A) | `1111` | header(words), meta (fixnums), dynamic-state references, frame words | variable; LOS above 8 KiB |
| code descriptor | `1111` (`T_CODE`) | see below | 48 + 8·nconst as planned here, 56 + 8·nconst as built at 5c.3 ([#1055]); NMS (primitive descriptors: immortal) |
| global cell (never a value) | — | header, value, name symbol, namespace id + flags (fixnum; includes `WATCHED`) | 32; NMS, allocated old. Built at 5c.8 ([#1055]) under `111`, without a name, which would intern one at every define and import. The word holds the macro or form of a name that is a keyword, and `#f` for a variable ([#1624](https://github.com/avalonalex/patina/issues/1624)) |
| binding record (variant R only; never a value) | — | header, cell reference, name symbol, flags (fixnum; includes `WATCHED`) | 32; NMS, allocated old. Built at 5c.8 ([#1055]) under `111`, the third word the parent's record of a host namespace's read-through record, fixnum 0 in any other |

Waiter queues are heap lists, written through the store funnel; a thread object's `GreenThread` (register stack,
frames) is Rust-owned in the per-heap thread table (§18).

**Code descriptor** (`T_CODE`, a heap object referenced by ordinary values): `w0` header (nconst); `w1` entry (raw: JIT
body or interpreter trampoline; the tier-up target); `w2` resume (raw: `*const ResumeTable`, return pc → resume entry);
`w3` body (raw: `*const CodeBody` with bytecode and safepoint maps, owned by the per-heap `CodeStore`); `w4` meta
(fixnum: nfree, nregs, arity, kind); `w5` unit (fixnum: unit id, generation); `w6…` constants (values, traced and
updatable; nested descriptors appear here as ordinary references). As built at 5c.3 the words before the constants are
seven: the header, the addresses of the body, the link table and the first constant, meta, unit, and the entry in the
code store; `entry` and `resume` are not there yet. JIT code loads constant *k* with one load through the descriptor
reference it holds. Descriptors are born old, written only by initializing stores, and pushed on the remember-whole list
(§10); inline caches live outside them, in the `CodeStore` (§11.2).

**No heap object owns a Rust value** (today 14 of 29 variants carry `Drop`, `Free` aside, by `census.rs`'s `payload_needs_drop`, and since 4g.9 `reentry_lint_control.rs`'s `DROP_PAYLOADS` holds each field that does, with the stage-5 sub-stage that takes it out ([#1027]); 16 of 28 at 4f's exit ([#994]); 18 at 4a, before 4f ([#988],
[#992]) and [#930] left a continuation, a specifier, a cell and a parameter only plain words and the library variant
went, while 4e's `VmCode` and the VM's two continuation objects came in with boxed words, and 4f.5's closure variant
([#990]) without; 19 before [#785] gave a port a `PortTable` id; and 47% of allocations [P, the finalization study's `w1.scm` at `28a94f8`, vector and string slots
counted]). Rust-owned resources live in per-heap side tables reached by a `u32` id (`PortTable`, `CodeStore`, the
thread table, `HostPayloadTable` for tree-walker closures, continuations and namespaces of environment specifiers,
macro bodies and FFI objects), each entry registered in the finalization registry (§9.6). At 4a only an open
file port registers, since its drop does I/O; a string, bytevector or standard port leaves the `PortTable` in the
sweep (`docs/GC_DESIGN.md` §4.5). Bignums keep inline limbs. A generated `const` assertion fails the build if any
laid-out type needs `Drop`.

**One layout specification.** `declare_layouts!` (defined in `patina-gc`, invoked in `patina-core`) generates the
`ObjectModel` implementation (the checked layout table every collector reads an object's size and values by, §14), the debug printer, the datum writer's kind view and
the JIT offset table, as Chez's `mkgc.ss` does, so misfiling a value-bearing variant as a leaf becomes a compile error
rather than the use-after-free it was on the arena heap, which went at 5e.1 ([#1057]). The Rust
structures that stay off the heap get the same guarantee from the `Trace` derive (§14).

## 7. Heap organisation

**One virtual-address reservation per heap**, sized from the **heap ceiling** (`HeapConfig::heap_ceiling`, by default
max(`max_heap`, min(16 GiB, 75%·B)), fitted under `RLIMIT_AS`; data plus metadata and block table, rounded to a 4
MiB run). `max_heap` defaults to min(4 GiB, 75%·B), where B is the smaller of physical RAM and the cgroup limit, and
counts committed data, LOS runs, metadata and external bytes (SD4); it is set by `PATINA_HEAP_MAX`, `--heap-max` or
`HeapConfig::max_heap`, and reaching it follows §17.3's steps. The reservation is mapped read-write with lazy commit
(`MAP_NORESERVE` on Linux), one VMA per heap, so `vm.max_map_count` is never at risk; 4,096 reservations of 16 GiB
succeed on the development machine, and one test process holds up to 318 live heaps [P]. `Drop for Heap` unmaps it,
which needs stage 2's teardown fix ([#604]). Memory returned is measured as resident size and `phys_footprint`.

```
reservation:  [ metadata: 1 byte per 16 B granule ][ block table: 16 B per block ][ data: blocks + LOS page runs ]
meta_bias = meta_base − (data_base >> 4);   meta(a) = *(meta_bias + (a >> 4))        // one shift, one load
separate:     per-mutator store buffer (256 MiB VA, lazily committed, guard page at the hard end);
              green-thread register stacks (main: min(8 GiB, 25%·B); others 256 MiB; §11.1, §18);
              machine code: blocks of 64 KiB, mapped as needed (decision 20)
```

**Spaces**, composed in the style of MMTk plans:

| Space | Holds | Allocation | Collection | Moves? |
|---|---|---|---|---|
| Small-object space (SOS) | objects up to 8 KiB | bump into holes; objects over 256 B through an overflow allocator that uses empty blocks only | mark-region; lazy sweep | no (stages 5–7); opportunistic evacuation from stage 8 |
| Large-object space (LOS) | objects over 8 KiB | 16 KiB page runs, first fit by size class; a new run joins the **young list** | young runs classified after every collection, old runs after majors; dead runs go to a recycle cache after the pause | never; buffers lent to FFI live here |
| Non-moving space (NMS) | code descriptors and record types (the former descriptor space); symbols, global cells and binding records; a future boot image's mutable objects (the immortal row) | `alloc_old` into dedicated blocks, bump into holes | mark-region with hole reuse, swept at majors only; code units released by the registry; the interner and namespaces pruned in epilogue step 6; reported by [K3](#k3) | never, not even under evacuation; JIT code may embed these addresses under §11.2's fourth case |
| Immortal space | only what the binary and program text bound (M1): primitive procedures and their descriptors, canonical flonum boxes, core syntax, a future boot image's immutable objects that reference nothing mortal (the image's cells, binding records, parameters, promise boxes and tables, which a program can mutate, and the objects that reference them are allocated old in the NMS through `alloc_old` and the remember-whole list) | append-only blocks with state `IMMORTAL` | never swept and never scanned: whatever it references is immortal too (a symbol that core syntax or a primitive names is interned here at startup) | never; JIT code may embed these addresses |

Granules are 16 B (56% of objects are exactly 16 B [P]); blocks 32 KiB; the metadata byte is the line table, at
granule size; the medium threshold is 256 B and the LOS threshold 8 KiB. The other parameters (recyclable threshold,
free and evacuation reserves, initial commit, decommit unit) and the 16 B block-table entry: DESIGN H.3.

**The metadata byte**, one per granule (6.25% of the data region):

| Bits | Field | Where it is valid | Writer |
|---|---|---|---|
| 0–2 | `STATE`: 0 = free or young-unmarked; 1, 2, 3 = rotating mark epochs; 4 = `FORWARDED`; 5–7 reserved (5 = `BUSY` for future parallel evacuation) | start granule | collector |
| 3 | `END`: last granule of a marked object | last granule | collector (marker) |
| 4 | `KEYHINT`: an ephemeron is pending on this key | start granule | collector |
| 5 | `HASHED`: an identity hash was taken | start granule | mutator, through `MetaByte` |
| 6 | `LOG`: armed; the first store into this granule must be logged | every granule | the collector arms it; the mutator barrier disarms it through `MetaByte` |
| 7 | `HASH_MOVED`: the copy carries a trailing extension granule holding the original hash | start granule | collector |

**Pinning is per block**, as in Chez's `must_mark`: a block with a non-zero pin count, or pinned this cycle, is never
an evacuation candidate. Identity hashing never pins (§9.8), so pins are rare (FFI buffers, mostly in the LOS, and
debugger event payloads).

**Decommit** has hysteresis and never runs inside the pause. A block becomes a candidate after 2 consecutive majors
empty; the heap keeps at least `(target − L) + free_reserve` of committed empty capacity. Whole 4 MiB-aligned runs are
decommitted data and metadata together; empty blocks inside runs that still hold a survivor, one by one, data pages
only. The epilogue queues the work and the poll slow path does it after the world is released, rate-limited and logged
as a non-mutator interval (an idle major completes it before its wait, §17.1). Linux uses `MADV_DONTNEED`; macOS
`mmap(MAP_FIXED)` over the range, because `MADV_FREE` alone leaves resident size unchanged there [P]. LOS runs pass
through a recycle cache of up to 32 MiB. Register stacks and store buffers follow the same rule, observed at majors and
at returns to the top level.

Built at 5e.5 ([#1057]; `docs/GC_DESIGN.md` §4.5) with the owner's ruling of 2026-12-25 for the 2 majors (Q5 (a)): in the
slices after the pause (§9.1), a run or 16 stretches of blocks a slice; the slices' time counts in `mmu-10ms`, and has no
column in the log, whose line is written as the pause ends; the recycle cache gives up as many pages as it held at its
smallest in the last cycle, where the heap holds more than it keeps; and where a program takes decommitted blocks again
within 8 majors, the next return waits 2 majors more, then 4, to 64. An idle major gives back what it alone found
empty, before its wait (5e.6; `docs/GC_DESIGN.md` §6).

## 8. Allocation

**The contract stays: allocation never collects.** A refill only posts a collection
(`crates/patina-core/src/heap/mod.rs` [S]), and 230–890 Rust functions hold unrooted values across allocation
and are correct only because of this. Allocation sites are never safepoints: JIT code publishes and reloads nothing
around them, and initializing stores need no barrier (JEP 475's condition). The slow path refills, overdrafts, posts
events and fails only at hard limits; it never collects and never runs Scheme.

**Fast paths.** In Rust, `alloc_small(bytes)` (a multiple of 16, at most 256) bumps `Mutator.ap` against `alloc_limit`
and otherwise calls the cold `alloc_slow`; the receiver is `&Cx`, and was `&mut Cx` until 5e.2
([#1057]). Constructors write **every word**, padding as fixnum 0; hole data is never zeroed, only a hole's
metadata bytes (debug builds fill holes with `GC_POISON`). In JIT code `ap` and `limit` (`Mutator` offsets 0 and 8,
MMTk's `BumpPointer` offsets) stay in SSA; one `add; cmp; b.hi` covers a basic block's summed allocation (OCaml's
Comballoc); tags are applied with `add`, never `orr`; the refill is a `Leaf` helper. Only `NoAlloc` helpers keep
`ap`/`limit` in SSA across a call, which a call-graph test and a debug assertion enforce. Only the runtime's own helpers
can be `NoAlloc`, because the call-graph test sees their bodies; a host primitive never is (§11.5). A conformance test
checks that the emitter writes every word of every inline-allocated kind (listing: DESIGN H.1).

**Slow path** `alloc_slow(m, bytes, kind)`, in order:

| Step | Rule |
|---|---|
| 1. Over 8 KiB | the LOS; the run joins the young list. User-sized requests go through `try_alloc` (step 6) |
| 2. Over 256 B | the overflow allocator, empty blocks only |
| 3. Otherwise, lazy-sweep the current block | from its cursor: a granule whose `STATE` is the current epoch starts a live object (skip to its `END`); any other run is a hole, whose metadata is zeroed and which becomes `(ap, limit)` |
| 4. Then | the next recyclable block, a free block, or newly committed blocks; a block whose `counted_epoch` is stale holds nothing live, and its metadata is cleared as it is taken, not in the pause |
| 5. Accounting at refill (built at 5e.4) | `bytes_since_gc += hole_bytes`, less what was left of the hole before; crossing the nursery budget or the major target makes an owner post of `GC_MINOR` or `GC_MAJOR` (§12) and allocation continues; [K16](#k16) bounds the windows in which a posted collection cannot run |
| 6. **User-sized requests are fallible, and retried after a collection** | `make-vector`, `make-string`, `make-bytevector`, string-port growth and `read-string` call `try_alloc(bytes) -> Result<_, Oom>` before any visible change. On `Oom` the machine treats the failure as `Step::Collect` (the mechanism `EMFILE` uses, §9.6): a full major at the call's return pc, where the arguments are still in the suspended frame, then one more call; only a second `Oom` raises `&heap-exhausted`. A request larger than `max_heap` − reserve − the uncollectable floor raises at once (§17.3). These primitives stay `Leaf` in JIT code, whose `Transfer` path for the status does the same; where collection is deferred (`NoGcScope`, a nested tree-walker trampoline) the first `Oom` raises. **Capture** (§13) does the same through `try_alloc` and never draws on the emergency reserve. **Built at 5e.8** as a question asked before the call does anything (`Cx::room_for`) in the place of a fallible allocation, by the copies, appends and conversions too; since 5e.9 what still does not fit raises `&heap-exhausted`; a large request or a capture may take the reserve ([`docs/GC_DESIGN.md`](../docs/GC_DESIGN.md) §6.5) |
| 7. Hard ceiling `max_heap` | a small infallible allocation dips into an emergency reserve (min(64 MiB, `max_heap` / 16) since 5e.7) and posts `HEAP_EXHAUSTED`; the next poll follows §17.3's steps (a maximal major, then a catchable `&heap-exhausted` if still over; uncaught, a non-zero exit). If the reserve runs out before a poll, the process flushes ports (F1) and aborts with a diagnostic and a non-zero exit. **Built at 5e.9** without the maximal major, which 5g.2 found nothing for before stage 8 (§17.3), and with no word posted: the poll that ran a collection asks the heap whether it found it full |

## 9. Collection

All collection is stop-the-world and deterministic: single-threaded in a fixed trace order, or, under stage P, with GC
workers whose marks, broken ephemerons and addresses do not depend on the schedule. It runs only at a poll (§12), with
every Scheme value in VM-managed memory, and only from code holding the driver's `GcDriver` (§11.3). **Per-heap
policy** `{ generational, evacuation }` is a runtime field read only by slow paths: VM heaps default to `{false, false}`
and a measured gate changes the default for new heaps, never a running heap's bits; tree-walker heaps stay
`{false, false}`. **Policy is fixed for a heap's life** (decision 25): the bits and the heap's `GcAttrs` (§14) come from
`HeapConfig` when the heap is created, because JIT code compiles the barrier kind in (§10); the adaptive bypass (§9.2)
and the fragmentation trigger (§9.4) choose which collections run, not the attributes. (Run-time adaptivity, a
possible later project, [#1472], would be a posted `POLICY` event serviced at a poll: it invalidates every installed
body through §13's path, then runs a major that arms every pointerful granule.) Step-by-step algorithm: DESIGN H.2.

### 9.1 Major collection

Retire every mutator's allocation buffer; **flip** the mark epoch (1 → 2 → 3 → 1, so no clearing pass); **drop** every
mutator's store buffer, range entries and remember-whole list; trace roots (pinning roots first; every rooted thread's
frames, ignoring watermarks, and dynamic-state slots; root scopes; handles; the global and library namespaces, which
reach their binding records and cells); mark (`STATE` set to the epoch, keeping `KEYHINT | HASHED | HASH_MOVED`; `END`
set; in generational mode `LOG` armed on every granule of a pointerful object; live granules counted per block under a
`counted_epoch` stamp); run the weak fixpoint and the epilogue (§9.5, §9.9). Cells are ordinary marked objects, not a
root region, so pause work does not grow with cell history, and a generational major re-derives every `LOG` bit by
marking. The **catch-up sweep** of blocks whose `swept_epoch` lags (so a stale epoch cannot alias), the NMS sweep and
**block classification** (empty, recyclable, full; decommit candidates; dead LOS runs) run after the world is
released, in slices from the poll slow path. Built at 5e.5 ([#1057]; `docs/GC_DESIGN.md` §4.5): a slice reads at most
1,024 block entries and clears at most 61 blocks' metadata, and a major that starts before the slices are through
finishes them in its own pause, since the catch-up sweep must come before its flip. Dead LOS runs stay in the pause, whose
term is the runs of the heap, live and dead.

### 9.2 Minor collection (sticky marks; generational heaps only)

"Old" means the start byte holds the current epoch, "young" `STATE` 0; minors do not flip the epoch. **Roots:** the
frames above the watermark of each thread with `ran_since_gc` (§11.1); every rooted thread's dynamic-state slots;
root scopes and handles; the remember-whole lists and range entries; young host-payload registrations; machine roots.
Each store-buffer entry is a granule whose two words are re-read as values (invariant W), their young referents marked
and the granule re-armed; range entries are scanned whole and re-armed. **Marking is promotion**: a survivor becomes
old in place, so promotion cannot fail. Weak processing covers young entries only. **Young LOS runs:** marked ones move
to the old list, unmarked ones are released into the recycle cache after the pause and counted in `bytes-reclaimed`
(MMTk's treadmill), so a dead young capture, large vector or string-port buffer does not wait for a major. Lazy sweep
then re-sweeps only blocks allocated into since the last GC, and each thread's watermark is reset.

Sticky loses where a copying nursery pays nothing for dead young objects ([K3](#k3), [K4](#k4)); the pre-planned fix is
a `NurserySpace` (§14). An **adaptive bypass** with hysteresis runs majors only while minors keep more than 30% of the
budget alive, and **backstops** force a major after 256 consecutive minors or max(1 GiB, 64·L) of nursery allocation,
which bounds how long ports, code and dead-key ephemerons wait.

### 9.3 Marking order, lazy sweep

A pair pushes its cdr and continues with its car, so the mark stack is bounded by car-nesting depth; large objects push
range entries processed 256 words per pop; past a cap the marker sets `RESCAN` on the blocks of unscanned objects and
later rescans them by start bytes, so no heap parsability is needed. That holds while a rescan can trace each object
from its start granule alone: it has no reference, so no tag, and traces a headerless object's words as values. So until
5c's dispatch through word 0, `LayoutTable::new` admits a headerless kind of value and fixnum words only (5a.6), which the
tree-walker lambda's host id above is not; how a rescan finds such a kind is a question before 5c (T2-E on [#1053]).
Before each flip a catch-up sweep clears the earlier epochs' start bytes of every block no sweep took to its end in that
major or the one before, since the epochs rotate through three values (5a.6, decision 9 on [#1053]). **Lazy sweep** runs per block, on demand (§8 step
3), at most once per cycle; it reads only metadata, writes only the metadata of the holes it passes, zeroing each, one too
small for the request too, which it skips (so a block the lazy sweep took to its end holds no stale byte; 5a.5, decision D7 on
[#1053]; one the catch-up sweep stamped keeps dead objects' other bits until a lazy sweep zeroes their holes),
never reads a dead object and never runs a destructor. The debug-poison and zeal lanes add an eager poisoning sweep and a quarantine (§16).

### 9.4 Evacuation and pinning (stage 8)

Evacuation starts at a major when the previous cycle's **fragmentation** (free granules not in holes of at least 256 B,
over committed SOS granules, measured after marking; [K3](#k3)'s metric) exceeds 10%, and stops below 5% (Whippet
`mmc.c:656-715`). A **footprint trigger** also evacuates the sparsest unpinned blocks whenever footprint − F(L)
exceeds max(64 MiB, 25%·F(L)) at 2 consecutive majors (§17.1). Candidates are SOS blocks under ¾ live with no pin
(Chez/Racket CS's `use_marks` rule); pinning roots are traced first. A reachable object in a candidate is copied once:
its start byte becomes `FORWARDED`, its word 0 the new address, and a `HASHED` object gets its extension granule
(§9.8); when the reserve runs out, the rest are marked in place. The LOS, the NMS, the immortal space, pinned blocks and
tree-walker heaps never move. The `move-all` torture mode makes every unpinned block a candidate and poisons
from-space.

### 9.5 Weak references and ephemerons, with no O(n²) rescans

*Implements decision 11 (decided 2026-11-28, with amendments).*

| Rule | Content |
|---|---|
| Canonicality | a weak reference never breaks for an object a program can re-create `eq?`-identically from data: interned symbols, record types through `%record-type-of` and core-syntax markers, each with a conformance test in which a key reachable only through the weak reference is collected, re-created and compared with `eq?` (5c.12, [#1055]: `canonical_keys` in `patina-gc`'s suite, and core's three in `ephemerons.rs` and `heap::trace_sentinels`). Heap numbers stay breakable (row 11's ruling of 2026-11-28 on [#782]). The record-type case holds since 4g.4 ([#1022]): `%record-type-of` answers the type object the record was made with, where it allocated a fresh wrapper on each call and an ephemeron keyed by one broke while the type lived (`a_record_types_ephemeron_holds_while_its_record_lives` in `ephemerons.rs`) |
| Key liveness | `is_live(K)` holds when K is an immediate, an immortal object, already marked, or, in a minor, old (NMS objects included). **Interned-symbol keys:** a weak or ephemeron reference to an interned symbol is strong: the fixpoint marks the symbol before epilogue step 6 prunes the interner, or a re-interned name would split `eq?` identity, so symbol-keyed ephemerons never break and symbol-keyed weak tables answer as they did while every collection re-marked every symbol, although the symbol table is weak (SD2; 5c.6, [#1055]). Uninterned symbols are weak like any object |
| What ships | SRFI 124 now, and SRFI 254's ephemerons library (done, [#1028]) as `(srfi 254 ephemerons-and-guardians ephemerons)`, the R7RS spelling of `(srfi :254 …)` (the mapping recorded with the [bundling policy](../docs/README.md#library-bundling-policy)), providing `ephemeron-value` and `ephemeron-ref`; the composite `(srfi 254)` with guardians (stage 7 or later); SRFI 125's weak and ephemeral key and value options honoured over ephemerons, done at 5a.12d ([#1143]), which corrected `lib/srfi/125.sld`'s comment: every weakness is ephemeral, as SRFI 125 allows, a key no other path holds goes after a collection, and a fixnum or interned-symbol key never breaks; transport cells in Scheme with SRFI 254's other parts (§9.9, step 4) |
| Key-indexed resolution (Whippet `gc-ephemeron.c`) | the generated trace reports an ephemeron only through `SlotVisitor::ephemeron` (§14). One whose key is not live is chained onto `pending[K]` through its link word and `KEYHINT` is set on K; marking (or copying) an object with `KEYHINT` pops the waiters and traces their values, so the work is linear in either order ([#609]). **As built:** `MarkRegion` does so for every ephemeron since 5e.1 ([#1057]). From 5a.12b until then an arena ephemeron, and an ephemeron whose key was an arena's, which had no metadata byte for `KEYHINT`, waited in a pending map keyed by the key's word, linear in either order too, at a hash probe per object marked while a key waited |
| **An ephemeron is never older than its key or value** | ephemerons are allocated only young, never in the LOS, NMS or immortal space, and promotion is age-monotone, so a minor examines only young ephemerons and treats old and immediate keys as live; no remembered-set edge exists for ephemerons |
| **`(gc)` is always a full major and collects at its call** | a `Transfer` primitive returning `Step::Collect(Major)`, serviced before the caller's next instruction with the caller suspended at a mapped return pc (§12). Three [#423] tests need this once the per-instruction poll goes (`crates/patina-tests/tests/ephemerons.rs`: `a_tail_call_retires_the_previous_register_window`, `a_self_tail_call_retires_its_argument_copies` and `a_continuation_does_not_resurrect_finished_temporaries` [S]), and the same file requires a dead key of any age to break after one `(gc)` (`a_datum_referring_to_its_key_does_not_retain_it`, `only_the_pairs_whose_keys_died_are_broken`, `a_pair_with_an_immediate_key_never_breaks` and `a_false_key_is_not_a_broken_pair` [S]). Inside `NoGcScope`, `(gc)` posts and counts a deferred poll |
| Breaking; one fixpoint | breaking writes `BWP` into key and value (§5). **One fixpoint** covers host payloads, ephemerons and, later, SRFI 254 guardians: sequencing weak kinds separately was a use-after-free (commit `1d18c49`). `reference-barrier` stays an opaque use in JIT code (a `Leaf`, `NoAlloc` identity helper) |

### 9.6 Finalization and ports (F1–F7)

**Registry** (part of the contract, §14): `FinalRegistry { young, old }` of entries
`{ obj, kind: Port | CodeUnit | HostPayload | Thread | Foreign, id }`, created only by slow-path constructors. After a
minor, a young entry whose object was marked or forwarded moves to `old`, and one **neither forwarded nor marked** is
queued, which is correct under sticky marking, in-place promotion and copying alike; after a major, unmarked old
entries are queued too. A runtime may also queue an entry it knows is finished (a terminated thread, §18). Queued
entries run in id order **after the pause and before Scheme resumes**: inside each collection entry, once the
collection returns and the heap borrow is released (the safe point's cold path, `collect_at_call`, and the loader's
retry collection through it), so an open retried after `Step::Collect` finds the dead ports' descriptors closed (F3);
never inside `collect` (§14), and F4 is asserted (decision 5 on [#782]). They are Rust-only (no allocation, no
Scheme): ports flush, close and free their slot, `MemoryFs` writers commit, threads release their stacks, namespaces
of dead environment specifiers go.

| Rule | Content |
|---|---|
| F1 | `end_process` and `emergency-exit` flush every open file port of every heap on the exiting thread, in the order the ports were opened, through a per-thread weak registry of `PortTable`s that prunes dropped heaps ([#786]). Per thread until the `threaded` build (stage 9) widens the registry to the process (decision 3 on [#782]); until then an interpreter on another thread loses what it left in its open file ports, an exception to §18.2 rule 1 |
| F2 | a collection that proves a file port dead flushes and closes it before Scheme resumes |
| F3 | each open, unclosed file port charges 8 KiB of external bytes; opens minus closes since the last major reaching min(128, `RLIMIT_NOFILE`/4) posts a major; on `EMFILE`/`ENFILE` the open returns `Step::Collect` with the file name as its state and opens once more when resumed, as chibi does (`eval.c:1300-1323`); `load` reads again the same way ([#607]). The loader's reads (a library's `.sld`, `include` and `include-library-declarations` files, and the path resolution of the last two) collect and read again when the load runs where collection is possible (a bare top-level `import` or `define-library`, and the libraries they import in turn; [#783]). A load where collection is deferred (an import met mid-form, point C; a load from a nested loop), an `include` form in a program or a library's body, and opens where collection is deferred raise on the first `EMFILE`, a documented limit (`docs/GC_DESIGN.md` §6) |
| F4 | finalization runs no Scheme and allocates nothing |
| F5 | dropping the heap finalizes every entry ([#604]) |
| F6 | a port is one canonical object, and the `current-*-port` parameters hold it ([#608], [#618]) |
| F7 | a `Foreign` finalizer never blocks: one that may (`sqlite3_close`, say) is handed to the blocking-I/O helper pool (the SRFI 18 row of §19) or runs in a safe region (§12), never in the poll slow path, where it would stall every green thread. F7 binds from stage 9; until then no green threads exist, so a finalizer that may block runs in the poll slow path and stalls only the program's one thread |

GC-time flushing is observable, so the tests that pin F1–F6 live outside the byte-identical differential lane.

### 9.7 Code liveness, including the eager-release contract

Code is released per unit (a top-level form and the lambdas compiled with it). Edges into a unit are ordinary
references to its descriptors (procedure word 0, frame `code` words in live stacks and captured continuations, nested
descriptors in constants), so a unit is live if any of its descriptors is marked; `live_closures`,
`gc_freed_closure_code_ids` and `RETIRED_VM_CLOSURE_CODE` went at 4e.3 ([#943]), with the `Rc` counts that kept units
loaded until then and the register stack's side vector of the frames' code. The `CodeStore` references descriptors
weakly. Each descriptor holds and traces its unit's link table, once a collection; the sweep moves a dead descriptor's
body and table to a pending list with its unit, and the VM drains it after the collection, before the collection's
record is finished: the code-release hook, through which an escaped unit is let go.

**The representation, chosen by 4e.2's spike ([#942]).** A descriptor is a heap object, `HeapObjectData::VmCode` until 5c.3 moved it into the non-moving space as §6's `T_CODE` ([#1055]),
holding its unit's id and its constants, a boxed slice outside the arena. The immutable body lives in a per-heap
`CodeStore` behind `HeapTable`, in the slot the descriptor names. The sweep moves the bodies of the descriptors it
frees to a pending list, and the VM drops them after the collection, outside the sweep and any borrow. The other
candidate, the body in the variant's own payload, read 0.86% more VM cycles on the geomean than the store, and up to
3.2% more on cross-procedure calls [P, [#942]]. Frame and closure code words are descriptor words. Three rules for the
dispatch path come from the spike:
- the loop's cache of the running descriptor is read by reference;
- the dispatch loop, not the per-instruction function, compares the top frame's word with the cache and refreshes
  the cache out of line;
- a self call reuses the cached body.

Tuned that way, the spike read −1.66% VM instructions and +0.31% cycles on the geomean against `main` [P, [#942]]. A
first build, which refreshed the cache inside the per-instruction function, read +1.42% and +2.76%: one more taken
branch per bytecode, which doubled the front end's idle slots and made an unrelated conditional branch mispredict.

**The eager-release contract ([#338]/[#352]).** `crates/patina-tests/tests/finished_forms_release_code.rs`'s
`a_form_that_leaves_nothing_behind_lets_its_code_go`, `forms_run_one_after_another_reuse_the_store_s_slots` and
`a_host_environment_s_form_lets_its_code_go` [S] run 2,000 forms **with no collection** and require each form's code
gone as soon as the form finishes. So each unit carries an **`escaped` bit**, set whenever a reference to one of its
descriptors can outlive the form: `MakeClosure` of a member; a capture over a frame of the unit; any other holder
(debugger hook, profiler sample, tracer snapshot, JIT inline cache), which obtains descriptor references only through
`CodeStore::escape`. A `Step::Eval` unit does not escape by being run: its stub enters its descriptor with no closure
(D4 on [#782]). A finished form whose unit never escaped is released at once (debug builds poison its descriptors' raw
fields and assert nothing references it); an escaped unit waits for a complete major. As built at 4e.3 ([#943]): the
bit is shared by the unit's members and set by one store, which a capture makes once for each run of frames in the
same code that its walk of the copy visits; a form whose frames an error left on the stack counts as
escaped; the check is the marker's, which refuses a released descriptor it reaches; and no other holder exists yet, so
`CodeStore::escape` is left to the first one. Inline
caches hold traced descriptor references (strong, or weak and cleared at epilogue step 5; stored as §11.2 says), so a
reused address never matches a stale entry.

**JIT bodies** go with their unit, at either of its two releases (decision 20). No body is ever replaced or
invalidated, and a unit is released only when no frame, closure or continuation has its code, so no epoch is needed. A
body's machine code is in a block of 64 KiB, which goes back to the system with the last body in it; one empty block
stays for the next body.

### 9.8 Identity hash

*Implements decision 10. Built in 5c.7 ([#1055]) for every object in the blocks, but for `HASH_MOVED`, which stage 8
adds with the first move. Since 5d.6 ([#1056]) that is every kind a program can make.*

```
identity-hash(v):
  immediate                → mix64(bits)
  symbol                   → stored hash (a fixed-seed hash of the name, so a re-interned symbol hashes the same)
  HASHED clear             → set HASHED (MetaByte::fetch_or); return mix64((addr − data_base) ^ seed)
  HASHED, not HASH_MOVED   → mix64((addr − data_base) ^ seed)
  HASH_MOVED               → the u64 in the trailing extension granule
```

Hashing relative to the first data byte is identical across runs despite ASLR. The reservation's own base would not
do: the data starts on a block, so its distance from that base follows where the system placed it. The seed is fixed,
and the mix is SplitMix64's finalizer; an image that stores a hash table fixes both. **No pinning:** evacuation copies a `HASHED`
object into `size + 16`, stores the original hash in the extension granule and sets `HASH_MOVED` (Bacon–Fink–Grove, as
in Jikes RVM), which works for headerless objects and costs nothing for objects never hashed. SRFI 69's
stored hashes (`lib/srfi/69/srfi-69-impl.scm`: `hash-by-identity` [S]) stay valid; `equal-hash`'s heap-index fallback
becomes `identity-hash`. A symbol's hash changes from the heap index to its name hash in its own PR (it reorders
symbol-keyed `eq?` tables). That hash is deterministic across runs and heaps and unchanged by re-interning; the
interner does not index by it but by a keyed hash seeded per heap, so names read from untrusted input cannot flood it,
and the two may share the symbol's stored word. Symbol-keyed `eq?` tables become floodable as string tables already
are; tree bins are the remedy if ever needed (row 11's ruling of 2026-11-28 on [#782]).

### 9.9 The epilogue, in a fixed order

This order is a contract obligation of every collector (§14); minors restrict every step to young entries.

1. Trace to completion.
2. **One fixpoint:** newly reached host payloads → ephemerons resolved by key → (later) guardians, which resurrect
   *before any breaking*.
3. Break the remaining pending ephemerons: key and value become `BWP`.
4. *Removed* (row 11's ruling of 2026-11-28 on [#782]); its number is kept, so references to later steps stand.
   SRFI 254's transport cells need no collector work: they ship in Scheme with SRFI 254's other parts, with
   `current-hash` as `identity-hash` and the guardian answering `#f`.
5. Weak-key tables and weak inline-cache entries: rekey forwarded keys, drop dead ones.
6. Prune the weak-id and host-payload tables, and from 4c the scope-set table and the document location tables (an
   identifier's scope-set id and source id never change, so an entry made since the last collection is carried only
   by young identifiers, and a minor prunes young entries alone); at majors also the symbol interner and the
   namespaces' weak entries (placeholders whose cell is still `UNBOUND` and that no live link table holds; since 5c.9,
   introduced definitions whose record the marking did not reach, §11.6, which core drops right after the major, before
   anything reads the marks: the epilogue's step does not hold the walk state that lists their namespaces).
7. Classify the finalization registry (§9.6) and queue the dead.
8. Code release (majors only).
9. Queue the post-pause work: dead LOS runs (after every collection: young runs after minors, young and old after
   majors) and, after majors, the catch-up sweep, the NMS sweep, block classification and decommit candidates.
10. Statistics and pacing: L is the marked bytes plus LOS and external bytes; `bytes-reclaimed` includes released LOS
    runs; the in-pause work counters of §17.1.
11. Release the world. Queued finalizers run inside the collection entry, once the collection returns and its
    heap borrow is released, before a retried open or Scheme resumes (§9.6); until 4e this falls before the VM's code
    release, step 8 (`docs/GC_DESIGN.md` §4.6). Post-pause work runs in rate-limited slices at later polls (an idle
    major completes it before its wait, §17.1). All of it is logged as non-mutator intervals.

### 9.10 Pause budgets

*Implements decision 6's budget form (proposed).*

Both kinds of pause have a budget of one form: a constant plus terms in work the program controls, and **no term in
dead objects, committed heap size or the arena high-water mark** (decision 6). Stage 5a's mark microbenchmark
(records, closures, vectors, deep stacks) measures a, b and c; stage 7b extends it with store-buffer entries to measure
c_min and d. Its first readings (5a.11, `crates/patina-gc/benches/mark.rs`, 2026-12-11) put b at 0.37–0.73 ms per live
MiB on dense chains and a at 21 ms per million frames, both over budget, and c under 1 µs. The catch-up sweep, which ran in the
pause until 5e.5 ([#1057]), added about 0.01 ms per dead MiB and 0.004 ms per committed MiB; and the same live list spread one
pair per 272 B costs 7.4× per object, a locality term the budget's form does not name. [#1113] has them and the
decision they need. The budgets are checked on the GBS, `deep-descent`, `deep-unwind` and `large-live` (0.5 and 1 GiB live)
by per-workload max pause and MMU(10 ms).

| Pause | Budget | Constants |
|---|---|---|
| Major | c + a·(frames in all rooted stacks) + b·(live MiB) | c ≤ 1 ms; a ≤ 15 ms per million frames (≈13 ns per frame with its registers [P, deeprec]); b ≤ 0.35 ms per live MiB single-threaded (3–8 ns per object at the 26.9 B mean), divided by the worker count under stage P |
| Minor | c_min + a·(frames above the watermarks) + d·(logged granules) + b·(survivor MiB) | c_min ≤ 0.25 ms; a and b as for majors, each rooted thread's dynamic-state slots counting as one frame and young LOS survivors as survivor bytes; d ≤ 10 ns per logged granule, the logged granules being the store buffers' exact entries plus the granules covered by range entries and remember-whole objects |

- **The frames terms have no limit:** a million-frame descent that then allocates costs about 13 ms in one minor.
  Forcing a minor whenever the stack grows is rejected (10³–10⁴ extra minors on deeprec); `deep-descent` and
  `deep-unwind` measure the cost.
- **The logged-granules term is bounded by the store buffer's soft limit**, about 1.25 ms / d rounded to a power of
  two (128 K granules, 1 MiB of entries, at d = 10 ns), set by stage 7b; a range entry or remember-whole object that
  would pass it is not logged, and the next collection is forced major (a major re-derives every bit).
- **The survivor term** is bounded by the nursery budget plus overdraft (4 MiB, about 1.4 ms), except that a surviving
  young LOS object is charged like any survivor.
- **Expected values** [I]: a per-workload max minor pause of at most 2 ms on the GBS; majors of about 5–15 ms at the
  measured maximum of 50 MB live; at 1 GiB live, about 40 M objects (2³⁰ / 26.9 B), so 120–320 ms single-threaded,
  inside b's budget but long, which is why stage P is budgeted. Today's worst pauses (queue3's 41 ms, mostly sweep;
  178 ms after a library load, mostly `Drop` and provenance [P]; a peak's sweep cost kept by every later pause,
  [#616]) are made of terms this design removes from the pause. Per-workload estimates: DESIGN E.4.

## 10. Write barrier

**Kind.** Pre-write **field logging** at granule granularity, with armed-bit polarity: fresh memory is unarmed, so
stores into young holders fall through; the first store into an armed granule of an old object logs that granule's
exact address into a per-mutator sequential store buffer (SSB) and disarms it. It needs no heap parsability (pairs
have no header) and deduplicates by construction (slow paths per run in simulation: nboyer 5, hashtab 131 K [P]).

**aarch64 fast path.** Holder `x0` (tagged), value `x1`, field at byte offset `OFF`, tag `T`; `x20` = `meta_bias`,
loaded once per fragment from `[x21, #0x10]` as a hoistable `readonly` load.

```
      add   x2, x0, #(OFF − T)        ; slot address (the store needs it anyway)
      tbz   x1, #2, 1f                ; [1] immediate value → no barrier
      lsr   x3, x2, #4                ; [2] granule index
      ldrb  w4, [x20, x3]             ; [3] metadata byte
      tbnz  w4, #6, log_cold          ; [4] LOG armed → cold block
1:    str   x1, [x2]
```

Four instructions for heap values, one for immediates; two fields in one granule share one entry. The cold block
disarms the granule (`ldclrb` under `threaded`), appends its address at `remset_cur`, and at the soft limit makes an
owner post of `GC_MINOR`. It is call-free (no tier declares stack maps, §11.2); stage 6 measures a `PreserveAll` stub
against it.

**Store buffer.** 256 MiB of reserved VA per mutator, lazily committed, with a guard page at the hard end (the Rust twin
checks the end). Its **soft limit is derived from the minor-pause budget** (§9.10) and is divided among carriers when
there are several (§18). **Bulk stores** (`store_range`, `fill_range`: `vector-fill!`, `vector-copy!`, string-port
growth) log one range entry and disarm its granules with one metadata `memset`; range entries and remember-whole objects
count their granules against the soft limit. If the poll slow path finds the buffer past its soft limit while
collection is deferred (`NoGcScope`, the `HEAP_EXHAUSTED` overdraft), it **discards** the buffer and forces the next
collection to be a major (§9.1).

**Filters, in order:** static elision (literal immediates; results of boolean-producing operations, never arithmetic,
which can overflow to bignums; initializing stores into objects allocated with no safepoint since); the dynamic value
filter (bit 2); a young holder (unarmed: 99.4% of the median workload's stores [P]); a granule already logged this
cycle (disarmed).

**Arming.** Marking arms every granule of every pointerful object it marks, in generational mode only, cells and
binding records included; minors re-arm what they process; sweep clears freed granules. Objects born old are exactly
those made by `alloc_old` (descriptors, record types, symbols, cells, binding records, a future boot image's mutable
objects, §7): created unarmed and, when pointerful, pushed on the **remember-whole list**, which the next minor scans
whole before arming them (G1's compensation). Immortal objects reference nothing mortal and need neither. Every other
allocation, LOS and overflow-allocator objects included, is born young.

**No barrier on** strings, bytevectors, bignums and symbols (pointer-free); register-stack and frame stores (roots,
covered by the watermark); continuation objects (immutable after capture); descriptors after creation; inline-cache
words, which live outside the heap and hold only NMS or immortal references and immediates (§11.2). A heap whose policy
is not generational reports `BarrierKind::None` for its whole life (§9): JIT code emits nothing, and the Rust funnel's
branch is never taken. (A future incremental mode is the exception: a heap that may run it reports `GranuleLog` from
creation, §14.)

**`WATCHED` cells.** A cell's flags word carries `WATCHED` once JIT code depends on its value; a store into a `WATCHED`
cell takes a `Transfer` cold path that invalidates the dependent bodies and deoptimizes the executing fragment before
stale code can observe the new value (§13). Until a JIT exists, the interpreter guards its inline primitive sites per
binding (decision 2).

**The Rust store funnel** is the only way to write a value into a heap object:

```rust
impl<'gc> Cx<'gc> {
    #[inline(always)]
    pub fn store<S: SlotOf<'gc>>(&mut self, slot: S, v: Value<'gc>) {
        let a = slot.addr();                               // PairCar, PairCdr, VectorElem (bounds-checked),
        if v.raw() & 0b100 != 0 {                          // CellValue, RecordField, ClosureFree (fix-up only),
            let m = self.mutator().meta(a);                // GlobalCellValue, PromiseBox, ParamValue
            if m.load() & LOG != 0 { self.log_granule_cold(a, m) }  // #[cold]: the twin of the JIT slow path
        }
        unsafe { HeapSlot::at(self.base(), a).store(v.raw()) }      // plain; relaxed AtomicU64 under `threaded`
        if S::IS_CELL { self.check_watched(slot) }         // #[cold] Transfer path when WATCHED (JIT era)
    }
    pub fn store_range(&mut self, v: Vector<'gc>, start: usize, src: impl ExactSizeIterator<Item = Value<'gc>>);
    pub fn fill_range(&mut self, v: Vector<'gc>, start: usize, len: usize, x: Value<'gc>);  // one range entry
}
/// Initializing stores: only through a token that holds the mutator borrow, so no safepoint can intervene,
/// and only with values of the same heap.
pub struct Fresh<'m, 'gc> { obj: Value<'gc>, _m: PhantomData<&'m mut Mutator> }
impl<'m, 'gc> Fresh<'m, 'gc> { pub fn init(&mut self, word: u32, v: Value<'gc>); pub fn finish(self) -> Value<'gc>; }
```

`HeapSlot::at` derives its pointer from the per-heap base (`base.with_addr(a)`), preserving provenance; debug builds
assert in `Fresh::init` that the holder is young or pre-logged. `Heap::vector_slice_mut`, `get_string_chars_mut` and
`get_bytevector_mut` went at stage 3 ([#708]), and records, parameters and promises are written through the funnel's
`RecordField`, `ParamValue` and `PromiseBox` slots ([#706]).

## 11. Roots and rooting

### 11.1 VM frames and the stack watermark

**The register stack never relocates.** Each green thread owns a fixed reservation, committed on demand: the main
thread's defaults to min(8 GiB, 25%·B) (8 GiB holds about 60 M frames; on the 7 GB macOS runner 25%·B is 1.75 GB, about
1.63 GiB, which still holds today's 10 M-frame recursion, 1.37 GB [P]), other green threads 256 MiB, set by
`PATINA_STACK_MAX`, `--stack-max` and `HeapConfig::max_stack` (decision 15, SD5); green-thread stacks follow §18.1's
stack rule. A cap that is set is held to B where it asks for more, and is what was asked where B cannot be read: a cap
is a bound on memory, and a reservation above the machine's memory only takes address space from the process's other
reservations (the owner's ruling of 2026-11-26 on [#782]'s Q9, [#929]). Within 1 MiB of the cap, the **soft limit**, the frame-entry check raises a catchable `&stack-exhausted`,
the last MiB being the handler's room. The condition is an error object, which `stack-exhausted?` from
`(patina limits)` recognises, and it is raised non-continuably. The soft limit is armed again when the stack top is at
or below it, with no margin, checked where a transfer lands, at each collection and at the end of each top-level form:
a margin below the limit leaves a `guard` near it with one catchable exhaustion and then none, the design CPython
withdrew after 3.9.9. A handler that runs past the cap abandons the form by the path an uncaught error takes. Uncaught,
the condition exits with the status of any uncaught error (SD9). (The owner's rulings of 2026-11-24 on [#782].)

Frames are **interleaved and position-independent**, with one header for the interpreter, JIT code and captured
continuations:

```
fp+0   ret      raw     cached resume address in the caller (JIT); 0 in interpreter frames; 0 in captured copies
fp+8   link     fixnum  caller distance in bytes (fp − caller_fp) [3–34] | nregs [35–50] | flags [51–62]
                        (stub kind; WM = "the return out of this frame crosses the watermark")
fp+16  code     value   reference to the code descriptor
fp+24  meta     fixnum  pc of the last suspension point [3–31] | return_reg (result register in the caller) [35–50]
fp+32  closure  value
fp+40  r0 … rₙ₋₁ tagged values only, in every tier, at every suspension point (§11.2)
```

The header is 40 B, the size `CallFrame` had as a stored record; `closure` becomes a traced value. A pc is 29 bits, so a
body has fewer than 2²⁹ instructions, checked at load (decision A3 on #782). The interpreter writes a frame's pc into its
header when it pushes a frame above it, and keeps the top frame's in a field beside the stack, which every reader of a pc
goes through (4d.7b, #908). `code` is a descriptor reference since
4e.2 ([#942]), which keeps the frame's unit loaded since 4e.3 ([#943]); from 4d to 4e it held the code object's
address, an 8-aligned pointer that the scan read as a fixnum and skipped, and a per-thread side vector of
`Rc<CodeObject>`, cloned by capture, kept each frame's unit loaded (DESIGN E.5), a reference for each run of
consecutive frames in the same code, the first frame of a run marked in the last of `link`'s flags (bit 62), until
4e.3 deleted both. The interpreter keeps its calling protocol (`return_reg` in the callee's frame);
prompts, handlers and winds record byte offsets from the stack base. The JIT delivers a result as the first
`CallConv::Tail` argument of the caller's resume entry (`x2` on aarch64, `rdi` on x64 [S]).

**Frame invariants.**

| # | Invariant | Content |
|---|---|---|
| 1 | Window initialization | every frame push, stub frames included, writes an immediate into every non-parameter slot of its window, so a window never holds a stale word from a popped frame. **One exception, in a plain release build** (the owner's ruling of 2026-11-26 on [#714]'s Q-4d3-1, option (b)): the window a tail call reuses is filled only as far as it grows. A slot the new activation has not written keeps the replaced activation's word, and there invariant 1 rests on invariant 3: the next collection or capture clears the slot, or traces it at a pc with no map, and nothing is freed before then, so the word never names a freed referent. Debug and `gc-check` builds fill the whole window with `DEAD_SLOT`, and every test runs in one; two also run in the plain release build, to pin what it reads (`retired_registers.rs`, `ephemerons.rs`). The fill cost loop- and tail-call-heavy code 2.5–4% of its instructions, and seven rows of 4d's exit check past the 1% rule. A JIT's tail call follows the same rule. **And since 2026-12-27** (the owner's D5 (c) of [`JIT_PRD.md`](JIT_PRD.md#d5), built in step 2 of [#1441]) **a plain release build does not fill the window of a call either**, in the interpreter or in compiled code: only frames the runtime pushes, its stubs' among them, are filled there. For that each collection also clears the stack past its top, up to the end of the memory granted so far, so the word in a slot nobody wrote is no older than the last collection and names nothing freed. Today's VM keeps words outside any frame's window in two places, which an interleaved stack cannot keep and 4d removes: `finish_wind_step` pops a wind step's stub frame and keeps its window as the only root of the step's target and value until the next step writes them (`ResumeWindJump`), and `scratch_return_reg` takes a slot past the top window, above which `call_any` then pushes the callee (`run_apply_proc`). How the wind step's target and value are rooted once the window goes waits for 4d's plan |
| 2 | Maps at every suspension point | the return pc of every call (including `CallPrimitive` and every inline primitive opcode, whose slow path or shadow deoptimization calls from that pc, `crates/patina-vm/src/runtime/control.rs`: `exec_call_primitive`, which the slow path of `inline_primitive!` reaches [S]); the pc after every instruction that can raise (`raise_step_stub` stays over the erroring frame while handler code runs, collects and captures, `control.rs`: `vm_raise_value` and `raise_step_stub` [S]); pc 0, where frame-entry polls are serviced; every `Transfer` helper site. The table is **dense**: a `pc → u16` map index per body (`0xFFFF` = never a suspension point) into deduplicated bitsets |
| 3 | Clearing, not skipping | the VM's root provider visits each live slot through the map, plus `code` and `closure` (`code` once for a run of adjacent frames that share it, as the visit left it, since marking a word twice does nothing more and descriptors never move, [#983]), and **overwrites each dead slot** with `UNSPECIFIED` (`DEAD_SLOT` in the debug-poison and zeal lanes): a wrong map can then retain garbage, which the [#423] tests catch, but never expose a freed referent. Stub frames carry an all-live map; a frame at a `0xFFFF` pc panics in debug builds and has every slot visited in release builds; debug builds assert in `reg_at` that no instruction reads a `DEAD_SLOT`; capture clears dead slots in the copy too (§13) |
| 4 | Other readers of raw registers | the `StepTracer` (`crates/patina-vm/src/tracer.rs` [S]), watchpoints, debugger hooks and `--dump` read registers only at suspension points, where 1 and 3 make every word a value or an immediate (the datum writer renders `DEAD_SLOT` as `#<dead>`); per instruction that holds only in the interpreter, which is why attached hooks pin the interpreter tier (§11.2) |
| 5 | Verifier | every frame pc reached during a scan or a capture has a map, and every visited register decodes to an immediate or a start granule |

**The stack watermark (generational heaps)** is a return barrier. After a minor every frame below the executing frame is
clean, so its caller becomes the watermark: the collector sets the `WM` flag in that frame's `link` word (interpreter)
or swaps its `ret` for a trampoline, saving the real target in the thread **as `(code, pc)`**, never as a raw address
(JIT). Every `Return` reads both words anyway, so normal returns pay nothing; the cold path lowers the watermark by a
stride of k frames (k = 64–256, tuned in stage 7). A tail call copies `link` and `ret`; nothing else overwrites a `ret`
that holds the trampoline (invalidation's re-derivation skips it, §13), and the saved `(code, pc)` stays valid whichever
body serves it. **Every write into, or activation of, a suspended frame** (value delivery, `ResumeWindJump`, raise
stubs, abort landing, delimited append, scheduler deliveries, debugger writes) goes through `return_into(frame)`, which
lowers the watermark first and sets the owning thread's `ran_since_gc`; reinstating a continuation resets the watermark
to the stack base. A minor scans only frames above the watermark of threads that ran, which removes deeprec's per-minor
scan of 11.5 M registers [P]. The verifier asserts that no frame below a watermark holds a young reference; [K8](#k8)
can switch the watermark off, leaving minors correct and slower.

### 11.2 JIT frames, by tier: the tier contract

*Implements decision 8 (decided 2026-11-24).*

**In every tier, VM register-stack frames are the only home of Scheme values at every suspension point (every non-`Leaf`
call), and there they hold only tagged values.** No tier uses Cranelift user stack maps, a native frame walker, an
unwinder or `stack_switch`, and derived pointers never live across a suspension point. The fragment model
(`CallConv::Tail` fragments with `return_call_indirect`) is the only baseline; native call/ret is outside this contract
([K11](#k11)). On x86-64 every such fragment still sets up and drops a native frame of its own, at least four
instructions ([`cranelift.md`](study/jit/checks/cranelift.md), A1). Tier 1 caches VM registers in SSA between suspension
points and stores dirty values before each; a later tier 2 may unbox and derive within a block but publishes **tagged
values only**, so the same `(code, pc)` means the same thing whichever tier wrote the frame, capture stays a `memcpy`,
and invariant W holds.

**Helper classes**, from a machine-checked `#[helper(class = …, noalloc)]` attribute and a table the JIT reads, both
built with the JIT's first merged stage, [J3](JIT_PRD.md#j3) (it was to be stage 6, by the owner's decision of 2026-10-19
on [#697], until D6 (b) of `JIT_PRD.md` moved it). Until then a
built-in primitive's class follows from its handler ([#706]): one that takes the context cannot run Scheme or collect,
so it is `Leaf` unless it blocks, and a higher-order or resumable one is `Transfer`. A host primitive declares its class
at registration (§11.5).

| Class | Contract | Examples |
|---|---|---|
| `Leaf` | never collects, runs Scheme, transfers control, blocks or enters a safe region; values stay in SSA across the call; an error comes back as a status, after which the fragment takes a `Transfer` path to raise it (or, for `Oom`, to collect and retry, §8). `NoAlloc` marks runtime helpers that do not touch the allocation buffer; a host primitive is never `NoAlloc` (§11.5) | the refill, bignum promotion, `eqv?`/`equal?`, flonum boxing, the user-sized constructors, non-blocking heap-only primitives |
| `Transfer` | anything else. The fragment publishes dirty values, `pc` and `ap`; the helper services pending events and answers `(Continue \| Target(entry), value)`, and the fragment reloads and continues or tail-calls the target (the interpreter's helpers answer the next `(code, pc)`). So a thread switch, a signal, a debugger stop or a deoptimization resumes elsewhere without any native frame resuming stale state | the poll slow path, calls of closures from helpers, resumable and higher-order primitives, `apply`, the deoptimization call of a shadowed inline primitive, `call/cc` and capture, continuation invocation, raise, the wind operations, abort, `(gc)`, blocking I/O, tier-up and invalidation, `WATCHED` stores |

**Embedded addresses.** Machine code embeds an address as an immediate only if it is (1) in the immortal space (§7);
(2) a descriptor of the body's own unit, freed with the body; (3) guarded by a `WATCHED` dependency that invalidates
the body before the referent can die; or (4) an NMS object (symbol, cell, binding record, descriptor, record type) that
the unit's constants or link table reference, so it lives while the body lives and never moves. Under variant R a cell
reached through a re-pointable record stays under rule (3). Anything else is one load from the descriptor's traced
constants, since a reused address could satisfy a stale type test. **The `Mutator` is never embedded** (it is always
in `x21`/`r15`), and code is never patched at GC; tier-up and invalidation write `desc.entry` (data, published under
§18.2 rule 4 (h)).

**Inline caches** live in a per-body table owned by the `CodeStore`, outside the heap, and are traced with their unit
(weak entries are cleared at epilogue step 5, §9.7). Their words hold only NMS or immortal references and immediates,
so no store into them needs a barrier and nothing they name moves; a cache that needs any other referent stores it
through the funnel into a heap object.

**The entry trampoline.** With `enable_pinned_reg`, Cranelift never saves the pinned register, yet `x21`/`r15` are
callee-saved for the Rust caller (`aarch64/abi.rs:1411-1417`, `x64/abi.rs:1140-1143` [S]). Rust enters JIT code through
a generated trampoline that saves the old pinned value, sets the `Mutator`, calls the `Tail` body and restores the old
value, so nested drivers and many heaps per process never corrupt a caller's `x21`.

**Panics never unwind through a fragment.** Cranelift frames carry no unwind registration, so a helper or host
primitive called from JIT code catches a Rust panic at its boundary and turns it into a fatal status, or aborts the
process.

**Debugging pins the interpreter tier** (`PRD/future/TREE_WALKER_HOOK_SYSTEM.md` §10.1). Attaching a `StepTracer`,
breakpoint, watchpoint or `DebugHook` happens only at a top-level-form boundary and sets a per-heap **tier-policy
flag**: nothing tiers up, no JIT body is entered, and running fragments leave their bodies through the `Transfer`
invalidation path (§13); detaching clears it at the next form boundary. A paused hook that evaluates Scheme re-enters
the machine beneath a `Cx`, so its evaluation runs under `NoGcScope` and its allocation is counted by [K16](#k16).

### 11.3 Rust code: the soundness boundary

**Capabilities.** The type system, not a runtime counter, decides who may collect.
- **The carrier's `GcDriver`** is the only capability that can collect (T2-13a (a) on [#1053], the owner's ruling of
  2026-12-06, which replaces `&mut Heap` here): one per carrier (C2), held by the VM's and tree-walker's outermost
  driver loops, the loader at points A and B (below), `eval_datum`, `run_forms`, and the embedding API's `eval_*` and
  `call`. Only it reaches `Collector::collect`, the contract's one `&mut self` method (§14), through
  `GcController::safe_point` and `collect_at_call`. After 5e the handle owns the heap, and every other method of the
  heap and of the collector takes a shared receiver.
- **`Cx<'gc>`** is the mutation and allocation context, created by `GcDriver::mutate` or a `NoGcScope`'s `mutate`
  (HRTB-branded, gc-arena's shape) or by a driver for one primitive call. **No method on `Cx` can collect.** A nested
  driver entry reachable from a `Cx` (point C, the residual `apply_proc` fallbacks, a paused debugger's evaluation,
  `across_reentry` until stage 4e, an FFI callback until callbacks become collecting driver entries, "FFI callbacks"
  below) runs its polls deferred: `NoGcScope` by type. So **a `Value<'gc>` cannot be alive while a collection runs**:
  the borrow checker refuses the driver's next safe point while a `Cx<'gc>` that `GcDriver::mutate` made is alive, every
  other `Cx` is beneath a `NoGcScope` (below), and roots carry values across. Such an entry also runs only the
  interpreter tier, as attached hooks do (§11.2), and only the outermost driver frees JIT bodies (§9.7), so no body is
  freed while a fragment beneath it is suspended on the native stack.
- **The VM and tree-walker cores are a trusted island**: their loops hold the driver, or a `NoGcScope`, and raw
  `Word`s in VM-managed memory, resting on the root-provider contract, generated traces (`declare_layouts!` for heap
  kinds, §6; the `Trace` derive for every Rust structure a root provider walks, §14), the verifier, the poison lanes
  and zeal. JIT entry passes the heap's shared part as a raw pointer (through the record at the `Mutator`'s word 0x50, §14), through
  which each helper takes a shared reference (Stacked Borrows, checked by Miri on the Rust twins). The one exclusive
  reference is the driver's to the collector, for `collect` alone, under its token: one driver per carrier,
  `no_gc_depth == 0`, and no live `Cx` (counted in check builds). The heap was behind a checked `RefCell` until
  5e.2 ([#1057]); its cell (`HeapCell`) counts the borrows of whoever is no context, in every build, and only the driver
  and a teardown take it whole (T2-13a (a), 2026-12-06).
- **`NoGcScope` is a type with a counter behind it.** The type is the rule: nothing beneath a `Cx` can name the
  carrier's `GcDriver`, so safe Rust there can neither collect nor forget a scope. The counter is the rule's run-time
  form for the trusted island, which reaches the heap through a raw pointer: each nested entry opens a `NoGcScope` guard
  that increments the `Mutator`'s `no_gc_depth` and records its site for [K16](#k16)'s counters, and the poll slow path
  collects only at depth 0 (§12). An island entry that forgets its guard is caught in debug builds, which count live
  `Cx`s and assert at every collection that none is live; the zeal-entry lane reaches that assertion at every poll site.

```rust
pub type Prim = for<'gc> fn(&mut Cx<'gc>, &[Value<'gc>]) -> Result<Value<'gc>, EvalError>;
// Value<'gc> = #[repr(transparent)] word + PhantomData<fn(&'gc ()) -> &'gc ()>  (invariant brand)
// Resumable primitives return Step<'gc>: Done | Call | Eval | Collect { kind, state }  (resumed with whether it collected)
// Step and TaggedStep stay at these four cases, documented as exhaustive; 4e's load step is internal to the built-ins (Q2 on #782)
```

The brand is pinned by `compile_fail` doctests (a value used after a may-collect call, a slice held across
`load_library`, a value in a `static`, a value escaping `interp.with`) in core, primitives, frontend, macros, the
embedding API and `patina-compat`: doctests rather than trybuild, which would be a new dependency (the owner's decision
on [#697], 2026-10-13). Values stored long-term outside the core crates (`CoreExpr`/`CpsExpr` literals, `Step`
state) use a `pub unsafe` raw-word API under a `NoGcScope` or a traced root, or the **`CoreExpr` literal pool**, a
traced table shared by both backends and scoped to one compilation (M2). A macro's literals are its macro object's,
which a pattern or template names by index and a context reads through the macro's value ([#718]).

**The unsafe boundary.** `#![forbid(unsafe_code)]` in `patina-primitives`, `patina-frontend`, `patina-macros`,
`patina-runtime`, `patina-ir`, `patina-pipeline`, `patina-interpreter` and `patina-compat` (none uses `unsafe` for heap
access today [S]), and `deny` with an audited allow for `patina-repl`'s two `std::env::set_var` calls; unsafe heap
access is confined to `patina-core`, `patina-gc`, `patina-vm`, `patina-tree-walker` and the JIT crate. `Word → Value`
and raw slot access are `pub unsafe fn`; release-mode reservation range checks guard the trust boundaries;
`PENDING_ESCAPE` leaves `thread_local!`. **Borrowing:** reads, mutation and allocation take `&Cx` since 5e.2 ([#1057]);
bulk reads answer a view tied to a `&Cx` borrow, which reads each slot as it is asked for; no public API returns `&BigInt`,
`&mut Vec<char>` or `&mut [Word]` into the heap.

**Crossing while the codemod converts.** Stage 3 converts the safe crates bottom-up (DESIGN E.5), so for a while a
caller that works in words calls code that takes a `Cx`: the desugarer calling the expander (until it took a context
in #704), the backends and `eval`'s check calling the desugarer, the registry calling a converted primitive. Such a
caller is a host of the code it calls, and its words cross as an embedder's values do ([#605]): each through an `Owned`
handle, read back with `Cx::held` inside the context, while what comes back leaves as a word. A caller that passes no
value in, as the parser's do, opens a context with no handle and takes words back out. No safe crate gains `unsafe`, no
safe `Word → Value` API is added, and each crossing goes when its caller converts ([#704]).

**Across a collection**, only these hold values: resumable-primitive state (in the VM `resume_stub` frame or the
tree-walker's `ResumePrimitive` continuation, both traced); a **`RootScope<'h>`**, which wraps the `&'h mut Heap`
capability so `mem::swap` cannot break LIFO, and whose `Rooted` values carry `{heap_id, generation}`, checked on `get`
(not built at 5e.2, [#1057]: the capability is the driver's alone, and the few values Rust code keeps are in handles);
an **`Owned` handle** (`{heap_id, index, generation}` plus a `Weak<HandleTable>`, so a `Drop` after teardown is a
no-op); `RootToken` and `PinToken`, which hold a `Weak` to their table.

**Loading and nested loops.** A bare top-level `(import …)` is recognized **by the binding of `import`**, never its
spelling, and processed outside the desugarer, so library bodies collect between forms (points A and B) and inside them
(point D, in the outermost loop); `define-library` is recognized the same way ([#610]) and its forms reach a collection
point ([#614]). Nested VM loops stay deferred through stage 4e's re-entry audit; 4e.5 deleted the weak continuation
tables ([#945]), whose soundness rested on "nested loops defer" (`crates/patina-vm/src/runtime/vm_state/gc_roots.rs`:
its module doc until then [S]); from 4e.8b a nested
loop may collect only if a stub frame's own load instruction started it, at dispatch level, with the driver lent
through a type only that instruction can make; every other native re-entry, and every loop beneath a `Cx`, stays
deferred for good, bounded by [K16](#k16) (Q3 on [#782], the owner's ruling of 2026-11-28). As built at 4e.8b
([#948]): the VM's `LoadLibraryAtCall` lends the dispatching loop's driver through a `LentDriver`, which only
`lend_for_load` makes, to the machine's loader, whose body forms run on `execute_lent` loops, and the loader hands
each body to its registry entry (`hand_to`); the tree-walker's `StepResult::LoadAtCall` stays deferred for good (the
owner's ruling of 2026-12-01 on #977's Q3). Point C (an import met mid-form) and nested tree-walker trampolines keep
`NoGcScope`. `%parameterize-swap!` stopped calling back at stage 4a
([#784]): a list with a procedure a program wrote goes through Scheme (`%parameterize-each`).

**FFI callbacks.** A synchronous C→Scheme callback is a driver entry like `Interpreter::call`. An FFI call that may call
back is a `Transfer`: it marshals its arguments first, holds only `Owned` handles and `PinToken`s across the C call and
no `Cx`, and the callback enters the machine behind a continuation barrier (a continuation captured inside it cannot be
reinstated once the C frame has returned), so a C event loop that calls Scheme for ever collects like any program.
Until that entry exists, a callback runs beneath the FFI primitive's `Cx` under `NoGcScope`, a [K16](#k16) site, and
in the interpreter tier only.

### 11.4 The tree-walker: it stays correct and may lag

Its job is to be easy to understand and to reason about, not to be fast: speed work goes to the VM, and later the JIT
(the owner's ruling of 2026-12-24 on [#1057], which ends the hold of a pull request for a small tree-walker cost). A
pull request states what it costs the tree-walker; one above +0.5% in instructions on the geomean, or past the stage's
budget, goes to the owner. Where a faster tree-walker and a plainer one differ, the plainer one wins, and soundness comes
before either.

Its heaps are `HeapPolicy { generational: false, evacuation: false }` **for good**: whole-heap and non-moving, sharing
the object model, primitives, allocator and funnel, collecting only at its outermost trampoline safepoint (nested
trampolines keep `NoGcScope`). Its `Rc<Environment>` frames, `ContValue` chains, `StepResult` fields, `CpsExpr` literals
and the pending escape are reported by value through `SlotVisitor::pinned`, sound because nothing in its heaps moves;
each one shared through `Rc` is walked once per collection, by a deduplicated walk that the final contract keeps (§14).
Tree-walker closures and captures are host-payload ids (4f.5 and 4f.3, [#990], [#988]); globals go through cells; an `Environment` is charged to the trigger
only when a registered host payload captures it, and counted in L while it lives once captured, so `(fib 25)`'s 1.09 M
environments [P] never drive a collection. This is reading A of 4f's charging (ruling 6 on [#782], 2026-11-28), a
change to what L means: L comes to include the frames of the live control stack that some payload once captured, and
a deep recursion's captured frames stay in L until the next collection after it returns. Every frame a payload
captures, temporaries frames included and never a namespace, is charged and counted exactly at `frame_bytes`, and
each continuation level a capture walks at `LEVEL_LINK_BYTES`, pinned at 208 B on 64-bit and counted at mark through
its frame's level flag. A dead payload's own bytes, and frames only dead payloads reached, leave L in the settlement
after marking; a namespace payload gives up its `NamespaceCharge` at classification only when queued entries hold
every `Rc` of its namespace. These are external bytes since 5c.11 ([#1055]), when tree-walker closures had left the
arenas (owner ruling of 2026-12-03 on [#782]): counted in `live-bytes`, `bytes-allocated` and `external-bytes`,
reported alone as `host-frame-bytes`, and, like other external bytes, in no reclaimed total when they are given back.
Until then they were payload bytes, in `committed-bytes` and `bytes-reclaimed`. **Conditions on the mechanism:** the stamp
is a `u32`, `epoch << 2 | flags`, with a level flag distinct from the charged state; a frame is stamped only after its
parent chain; growth into a frame stamped this epoch is charged at the `define`; a check build asserts the account
against an independent recount. A green thread is one suspended `StepResult` (§18.1). **A red tree-walker lane blocks
the stage that turned it red.**

### 11.5 Embedding API

*Implements decision 13: its handles and teardown decided 2026-10-09; its calls, host primitives and memory decided
2026-11-01 in part, as stage 3 acted on them; the `Backend` step's promise line is drawn (4b.3, [#831]) and its S1
taken (4b.12, [#839], the step's shape set by 4b's start decision 6 on [#782]); `notify_idle` was decided on 2026-12-25
(Q4 (a) on [#1057]) and built at 5e.6; the near-limit and memory-pressure hooks ([#1377]) and `MemoryBudget` ([#1376])
were left out of 5g on 2026-12-26.*

| Entry | Contract |
|---|---|
| `Interpreter::eval_*`, `interp.with` | Stage 2 gives each `eval_*` method a twin with the suffix `_owned` that returns `Owned`, and deprecates the bare-value method under [#601]'s convention; this fixes the use-after-free of an `eval_str` result read after a later collecting `eval_program` ([#605]). **The suffix is temporary:** at 5e the bare methods go and the plain names return `Owned`, the twins stay as deprecated aliases until 5g, and the final API keeps today's names. (Done at 5e.10, [#1057], with the `_tracked` names, `Interpreter::heap()`, `global_env()` and `raw_environment()`. The aliases went at 5g.9, [#1059].) A handle is read through its interpreter (`display_tagged`, or its raw word, valid until the next evaluation), so none is read after teardown, and one used with another interpreter panics on the heap-id check, as Wasmtime panics on a store mismatch. [#605] also covers every other public path that hands the host a raw value or environment: a host reads and binds globals through handles, and `global_env()`, `backend()` and `evaluator()` are documented as the raw layer, unrooted between calls. 4b deprecated `global_env()` and `raw_environment()` (S1, below, [#839]); no step replaces `backend()` or `evaluator()`, which stay in the raw layer beside the deprecated raw forms that 5e removes (DESIGN E.3). The handle table traces its handles rather than only marking them. `interp.with(\|cx: &mut Cx<'gc>\| …)` is branded and takes `&mut self`, so nothing that may collect runs inside it |
| Host environments | a rooted environment handle from [#605]'s table, in which both backends evaluate; before stage 2 a host-built `Environment::with_parent` lost its bindings at a later collection, and the VM's `Backend::eval` ignored the environment it was given ([#620]). The handle keeps `with_parent`'s meaning: a child of the global environment, whose own definitions stay in it and in which every other name, a global defined later included, resolves in the global environment, as the tree-walker answers. The VM moved to that answer at stage 2, a semantic change in its own PR ([#620]). At 4b the handle became a namespace handle whose namespace keeps the global namespace as its parent, so a name the child has not defined reads through to the parent's binding (DESIGN E.3; §11.6 has the mechanism): "host namespace" is a kind that `new_environment` sets, whose parent is the parentless global namespace (4b.8, [#835]). The VM came to refuse a raw frame or a deeper chain with an error naming its kind, where it had evaluated one by name, in a PR of its own after the kind's, as a semantic change (4b's start decision 5 on [#782]; [#835]), and then a frame reaching the compile of Scheme `eval`'s and `load`'s forms through an environment specifier a host made over one, or of a host primitive's `Step::Eval` or `ApplyContext::eval_expr`, with the same message (wrapped as the primitive's error through `eval_expr`), as a condition a program can catch (the owner's ruling (a) of 2026-11-07 on [#853]); the tree-walker still evaluates one by name |
| `Interpreter::call(&mut self, f: &Owned, args: &[Owned]) -> Result<Owned, InterpreterError<_>>` | a driver entry like `eval_*`: it may collect while the callee runs, with the arguments rooted by their handles, and a continuation captured inside it behaves as one captured inside `eval_*`. `Cx` has no `call`; a primitive needing a callback returns `Step::Call` |
| Host primitives | `register_primitive(lib, name, PrimSpec { f: Prim, arity, class })` and `register_resumable(lib, name, arity, f)`. `class` declares the helper class the JIT reads, `Leaf` or `Transfer` (`Transfer` for one that blocks; resumable means `Transfer`). **The JIT treats every registered host primitive as allocating:** it writes `ap` back before the call and reloads `ap` and `alloc_limit` after, whatever its class, since only the runtime's own helpers in `HelperTable`, checked by the call-graph test (§16), may be `NoAlloc`. A host `Leaf` is trusted only not to block: its `Cx` can neither collect nor call Scheme. A procedure argument is called only through `Step::Call`; registration exports the primitive from the library `lib`, so a program reaches it through `import` and fast paths key on that binding, never on the spelling |
| Memory hooks | an external-bytes accounter from stage 3 (V8's `ExternalMemoryAccounter`, Chez's phantom bytevectors); `Interpreter::notify_idle(&self) -> bool`, whether it collected, from 5e, over a provided method of `Backend`'s; left out of 5g ([#1377], [#1376]): a near-limit callback that may raise `max_heap` up to the heap ceiling and, under a shared `MemoryBudget`, no further than the budget's remaining total (V8 raises only inside its pre-reserved cage), a memory-pressure notification, and `HeapConfig`'s optional `Arc<MemoryBudget>`, shared by every heap created with it (§17.3) |
| `Interpreter::interrupt_handle()`; `Backend` | the `InterruptHandle` of §12. The public `Backend` trait migrates one step per stage under [#601]'s deprecation convention, with `scripts/check_embedding_features.sh` green at each (detail: DESIGN E.3; its handle methods keep S1's names at 5e, so an implementor migrates once, rather than following the first row's renaming: question 5 (a) on [#839], ruled 2026-11-16). Stage 3's step is its documentation: the trait keeps its words, documented as the raw layer, and gains handle methods at 4b with the namespace handle (S1, below), so an implementor migrates once (owner decision, 2026-10-21, [#710]: an `unsafe` raw-word API is out of reach of `patina-interpreter`, which forbids `unsafe`). `Interpreter::heap()` and the library loader's borrowed `&SharedHeap` stayed raw through stage 3 (owner decision, 2026-10-21, [#707]): `with` makes and reads values, but not the telemetry and teardown state their callers read. 4b takes its step in two parts (4b's start decisions 6 and 7 on [#782]). **The promise line** (4b.3, [#831]) came before the first records PR: one PR of documentation and deprecations drew [#601]'s promise. Inside it are `Interpreter`, `Owned` and `OwnedEnvironment`, `Backend`'s methods, and `SharedHeap` and `new_shared_heap` as opaque types; raw, promised nothing beyond their documented rules, are `Environment`'s and `Heap`'s methods, `Library`'s fields and `Desugarer`; `Environment::with_parent` and the public `hold_environment` of an arbitrary environment are deprecated, so from 5e, when the deprecated holders go, an `OwnedEnvironment` holds a namespace: a holder that takes only a namespace, `Heap::hold_namespace`, landed with 4b.8's host-namespace kind ([#835]), and `new_environment` answers a host namespace made held (`Heap::new_host_namespace`, the owner's ruling (a) of 2026-11-07 on [#835]'s question 4). The owner's rulings on [#831] ([the record](https://github.com/avalonalex/patina/issues/831#issuecomment-6677702006), 2026-11-05) set the rest: the names of `VmBackend`, `TreeWalker` and `Evaluator` are inside, with `new`, `with_fs`, `from_evaluator`, `Default`, the two library-search-path methods and `bootstrap_error`, and their other inherent methods are raw, as are `Evaluator`'s pub fields, `Procedure` and a `Cx` method whose signature names a raw type; `Library`'s methods are raw with its fields; `Cx::track_environment` is deprecated with `Cx::hold_environment`; the workspace's callers of `with_parent` moved to a `#[doc(hidden)]` twin, `Environment::child_frame`; and `display_notation` is `display_tagged`'s twin in display notation. With the promise, before the records and [#791], `heap()` and the loader are settled, amending the 2026-10-21 decision that they move with the trait: `heap()` is deprecated, with typed replacements (a `gc_stats()` snapshot of collections, handles, external bytes, deferred collections and ports; `take_interrupt()`, which clears a pending signal; `heap_probe()`, a `#[doc(hidden)]` teardown probe), and the loader keeps its borrowed `&SharedHeap`, documented as workspace-internal and outside the promise. **S1** (4b.12, [#839]) followed the link tables, before 4b's exit: `Backend` gained handle methods as provided defaults, `eval_in(env: &OwnedEnvironment, expr: &Owned, source_map: Option<&Rc<RefCell<SourceMap>>>) -> Result<Owned, _>`, `define_in(env, name, value: &Owned)`, `call_owned(f: &Owned, args: &[Owned]) -> Result<Owned, _>` and `global_namespace() -> OwnedEnvironment`, each over the old method, which both backends override through their own helpers; the old methods are deprecated for callers, and `eval` and `global_env` stay required of implementors until 5e, with `heap`, required and not deprecated (question 2 (a), ruled 2026-11-16); the consumer that `check_embedding_features.sh` builds implements the new methods; README says an implementation draws no warning and a call does; `Interpreter::global_env` and `raw_environment` are deprecated. 5e removes the old methods, their allows and pins, `Heap::hold_global`, deprecated with the holder its frame branch reaches, with the deprecated holders, and `StandardPipeline`'s per-call hold with the adapter, and owes an implementor an inside way to read and make handles, which since 5e.10 ([#1057]) is four of `Heap`'s methods, promised where the rest stay raw: `held`, `hold`, `held_environment` and `hold_namespace` |
| Teardown | dropping the interpreter tears its heap down: finalizers run, ports flush, the reservation is unmapped ([#604]). Current ports belong to the interpreter, never to the OS thread ([#618]). `patina-compat`'s reader uses `Heap::new_standalone()`, with collection off and no driver. Plugins never see `HeapIndex` or the encoding |

### 11.6 Global bindings under variant R

*Implements decision 2 (decided).*

Every off-heap holder of a value today has a stated fate (DESIGN E.1, carried to stage 0's tracking issue); the global
environment's is a design. Variant R (stage 4b) keeps today's "follow the name" semantics (decision 2): code compiled
before a later `define` over an import, or before a later import, sees the new binding ([#603] records where the
oracles differ).

| Element | Rule |
|---|---|
| Binding records | every name in a namespace (the global environment, a library's environment, an environment specifier, a host namespace) maps to a binding record over a cell: own definitions, imports and placeholders alike. Namespaces and frames stay one type, `Environment`, with a kind (namespace, host namespace, frame, temporaries) set at construction in place of `parent.is_none()` and `holds_temporaries`; a namespace keeps each record as the word in the name's slot, or in its scoped entry, and C6's read-mostly API is a view type over `Environment`. Records and cells are 32 B objects of the NMS since 5c.8 ([#1055]). Their home from 4b until then was chosen by 4b.1's spike at 4b's start, comparing a per-heap binding table addressed by id with records and cells as two-word pairs in the pair arena, on a global-read probe and `eval-fresh-names`. The constraint was `eval-fresh-names`' class-D bound, 216 B a fresh name against 180 B then, which two 72 B arena objects a name would pass (about 324 B), so arena objects were the fallback only with a declared re-pin of that row until 5c (4b's start decisions 2, 4 and 5 on [#782]). It chose the pairs, (a′), which the owner kept on 2026-11-03 on the condition that no import alias's key outlives its cell (a condition that lapsed with the import aliases' table at 4b.10, [#837]), and 4b.6 built them ([#834]): a record is the pair `(cell . flags)` and a cell the pair `(value . owner)`, which only core makes and reads (`crates/patina-core/src/binding_record.rs`, `docs/GC_DESIGN.md` §4.7). The records sit in the namespace's slots, which stay append-only (the owner's ruling D1 of 2026-11-06 on [#834], amending "in its `RareTables`"), and a frame's import is the frame-only `IMPORTED` marker in its slot beside the exporter's cell in a per-slot table, with no record (D5/D6 there). `Library.exports` maps names to cells, resolved one hop to the owning cell. A variable alias stops being a name at 4b (the reference links the definition's own record): early binding's aliases went with 4b.10's first PR ([#837]), whose early-bound reference links the record its macro's environment finds for the name and mints nothing, and relinking's went with its second, which 4b's exit did not wait for (R2 on [#782]); until 4b.10 an import alias was a second record over the import's cell. Since that second PR **no alias is a name, a variable's or a keyword's**: both kinds of relink target travel with the syntax ([#837]'s question 4, ruled (a) on 2026-11-16). A relinked identifier's target is a binding record in the expanding form's table and literal pool, in the code the form emits, and in the relinks of a generated macro that keeps the identifier; relinking installs nothing in a namespace and itself interns nothing (`docs/MACRO_SYSTEM.md`; `docs/GC_DESIGN.md` §3.3, §8); a relinked identifier that reaches a quote is the name its template wrote ([#887]; until then its spelling was interned, a symbol for each redefinition of its library). Between the two PRs keyword aliases were deduplicated by target ([#611]) and each held its target's binding record (R6 on [#782]), which reached the macro and so its `definition_env`: a replaced library whose own keyword was relinked stayed while the alias lived, as [#614]'s keyword variant measured (about +3 live objects, +1 symbol, +1 namespace and 32.6 KB a redefinition), and one whose relinked keyword it imported left +1 live object and +1 symbol a redefinition. All three relinking variants of [#614] are released now: `relinkv`, `relinkk` and `relinkki` read 0 live objects, 0 symbols, 0 namespaces, 0 binding records, 0 cells and 0 pairs a redefinition between 200 and 800 redefinitions on both backends, the external bytes within the run-to-run spread (measured 2026-11-17 at the switch's commit, [#837]; `a_redefined_library_is_released` pins each). The alias tables themselves (`AliasTarget`, `alias_bindings`, `relink_aliases`) went with that PR's last part, and with them the alias's half of the heap's by-name record; the record stays for the name-visible scoped definition it also serves, which on a VM heap only a raw call makes, and outlives the stack ([#837]'s D5, [#892]) |
| Link tables | each code unit keeps a table of record references indexed by its global operands, filled at load, placeholders included (lazy linking is rejected): a name with no binding yet gets a placeholder record whose cell holds `UNBOUND`. `LoadGlobal`, `StoreGlobal`, `Define`, and the deoptimization of `CallPrimitive` and the 20 inline primitive opcodes (`exec_call_primitive`, which looked the name up in `frame_globals` until 4b.9) take a link index; a read is `link[k] → record → cell → value`. From 4b to 4e a link table is traced precisely, by id: a marked closure queues its code id through the weak-id fixpoint, as continuation ids do, and the VM traces that unit's table once per collection; frames on the stack and in live continuations report their code's table; any other holder of a unit's code at a safe point reports it, or sits under an `AssertNoGc`. Never from the code store as a root: a top-level procedure definition links its own name's record, whose cell holds a closure of the same unit, so no such unit could be released, which would block [#614]'s remainder and leak the procedures a dropped host namespace defined. If a second id kind proves awkward, the fallback is an `Rc<LinkTable>` on `VmClosure`, whose removal from `SHARED_PAYLOADS` then moves to 4e (4b's start decisions 3 and 8 and decision 26 on [#782]). The id kind was built ([#836]; linking at load in [#867]), the dispatch loop's running code reporting its unit too (`RunningCode`), so the fallback was not taken, and `VmClosure.globals` left `SHARED_PAYLOADS` at 4b, with 4b.9's seventh PR |
| Re-pointing | a `define` over an import allocates a new cell and re-points `record.cell`; a `define` over the namespace's own binding stores into its cell (R7RS's "acts like `set!`"); an import re-points `record.cell` to the exporter's cell. Earlier code holds the record, so it sees the change when the `define` runs |
| Host namespaces | a host namespace (§11.5) gives a name it has not defined a child record that reads through to the global namespace's, so its code sees a later `define` or import there. `lookup_in`, `Environment::get` and `get_with_scopes`, and the tree-walker's `get` create no records. Today's primitive rules stay, an exception to the latch rule below: no `CallPrimitive` is compiled through a read-through record, and a child `define` over one marks nothing. A GBS A/B was to choose between a tag test on the global path and host opcodes, with host units linking the parent's record and re-linking through weak back-links if both missed the 1% gate (4b's start decisions 4 and 5 on [#782]). A1, the tag test, was built in [#867]; A2, host opcodes, was not, since the host probe read A1's read through a child record far better than the base's (the owner's ruling (b) of 2026-11-08 on [#836]'s question 6), and the fallback was not needed. On the probe, 4b.1's in a host namespace (`host_global_read`), a read over the loop costs, base → A1: own and imported +100.0 → +24.0 instructions; a name only the parent defines +490.1 → +106.1, only the parent imported +502.1 → +106.1; +63.0/+65.5 → +12.4/+12.5 cycles plain, +60.4/+62.7 → +11.3/+10.6 aligned. By slope, an iteration of a host loop: a linked hit 988.22 → 836.13, a read through the parent 1,378.15 → 918.13, a `set!` through the parent 1,798.26 → 986.1 [P, [#867], Apple M4 Pro; on [#782]]. 4b.8 built the kind ([#835]). A host namespace's parent is a parentless namespace, so none sits under a frame or under another host namespace. Its own definitions and imports are records over cells in its slots, as every namespace's are. A read-through record is the pair `(unbound . parent)`, the global namespace's record in its cdr and in its car a cell holding `UNBOUND`; it is kept out of the slots, in the host namespace's `RareTables`, adopted into a slot by a host `define` or import, keeping its word, and made only by a linker (`Environment::link_record`, which `LinkTable::link_in` calls when the VM loads a unit). A host namespace is charged by `NamespaceCharge` and indexed at a namespace's threshold, as every namespace is (the owner's ruling (a) of 2026-11-07 on [#835]'s question 2) |
| Ownership and mortality (M1, M2) | namespaces own their records and cells; the global and library namespaces are roots, and a specifier's, a host namespace's or a replaced library's namespace dies with its holders (SD3, 4b's start decisions 1 and 5 on [#782]), a host namespace's read-through records with it, at most one per name the global namespace binds (M2, [#835]): a record lives while a live link table names it, and a cell while a live record names it, by marks under (a′), the home 4b.6 built; since 4b.9's link tables a record's holder is a live link table or its namespace, and a frame that imports a binding holds no record but the exporter's cell itself, beside the `IMPORTED` marker in its slot (the owner's ruling D5/D6 of 2026-11-06 on [#834]), so an importer keeps an exporter's cell and not its namespace ([#834]), and a replaced library's namespace lives with its holders as §17.2 lists them ([#838]). Through 4b an environment specifier's namespace stays an `Rc<Environment>` charged by `NamespaceCharge` ([#636]) that dies with its specifier or the last unit compiled in it, as [#615]'s loop shows (flat near 19 MiB max RSS on the VM at 20,000 and 80,000 calls [P, 2026-11-01]); it became a host payload at 4f.7 ([#992]; built on Q1 (a), the owner's ruling of 2026-12-04 on [#782]), in the `HostPayloadTable` 4f built once, so it now dies in the drain after the collection that finds its last holder dead, or at code release, its `NamespaceCharge` given up at classification when the queued entries hold every `Rc` of it, and `EnvironmentSpecifier.env` is off `SHARED_PAYLOADS`. A raw namespace made with `Environment::with_heap`, which nothing roots between backend calls, stays outside [#601]'s promise: while its code runs, the units compiled in it hold it and the records their tables link, and otherwise only its caller does, so a collection between calls frees what `Backend::define` bound in it, on both backends ([#857]). S1 ([#839]) narrowed it: `Backend` has a rooted route, `Heap::hold_namespace` then `define_in` and `eval_in` through the handle, the repro's own calls are deprecated, and `with_heap`'s documentation says to keep that handle; a host that drops the handle and holds the same `Rc` again after a collection still reads freed slots, through raw calls at both ends; so does one that keeps the `Rc` `held_environment` answers for a host namespace past its last handle. #857 closes with S1, its acceptance amended to the promise's methods (the owner's ruling (a) of 2026-11-16 on [#839]'s question 3). Finalizing a dying specifier namespace through 4a's registry was to be priced only if the records-home spike put records in a per-heap table (decision 26 on [#782]), which it did not. A placeholder is a weak entry while its cell is still `UNBOUND` and no live link table holds its record, by marks. The fallback, strong placeholders until 5c if 4b ran long, was written as changing no lane verdict, which was wrong: it would have turned `unbound-ref`'s unlabelled `SS5:binding-records` and `SS5:cells` red under per-key SS5, needing a 'stage 5c' label on both from the owner ([K17](#k17), 4b's start decision 8). It was not taken: placeholders were weak from the commit that made them (R1), and those two clauses read flat. A host namespace's read-through record over a parent placeholder holds it only while a live link table links the child: an unlinked child goes in the same pass as an unlinked parent placeholder, and a child over a parent bound since stays weak until linked again (the owner's ruling (a) of 2026-11-08 on [#836]'s question 11). The mechanism built ([#836], by its fourth PR and [#867]): a link table traced by code id marks what it links; a pass at the sweep's start, after the mark bits are complete and before the pair arena's sweep, drops every unmarked entry, and a check build asserts that each one left holds `UNBOUND` (`check_swept`); the entries sit in a per-namespace `PlaceholderStore`, out of the slots, which stay append-only (P2, the owner's ruling (a) of 2026-11-08 on question 4); and the heap's `PlaceholderList` finds the stores, keyed by `env_id`, holding no namespace, a namespace's drop taking its store off at once (M2). A definition or an import adopts a placeholder into a slot, keeping its word. The tree-walker makes no placeholders (4b's start decision 8 on [#782]). **Macro-introduced definitions stay strong at 4b**, with an indexed lookup ([#613], landed), because a template can be their only reference (the `def-getter` shape, §17.4), each record keyed by identity, with the scope that introduced it derived from the identity as its largest scope and stored nowhere (`ScopeSet::introducing_scope`), so 5c can test it without a scan (4b's start decision 8 on [#782]; the owner's ruling D9 of 2026-11-06 on [#834], amending "with the scope that introduced it"). Since 4b.6 ([#834]) each has a record; since 5c.9 ([#1055]) the VM's is beside its identity and in no slot, and the tree-walker's is the scoped entry's word. Such an entry is reclaimed since 5c.9, on both backends, only when no live code links its record **and** no live holder carries the expansion scope that introduced it: a set some live identifier or macro object holds in the scope-set table, or a reference's in the tree-walker's live code, which `CpsExpr`'s trace reports (the owner's ruling (b) of 2026-12-22 on [#1055]'s O2, which decision 19 on [#782] left to 5c). The two are one rule in the marking, an ephemeron's with the scope as key, so a definition only its own value could name is garbage, where 4c.3's report ([#789]), asked after a marking that kept every definition, would have called it carried (`docs/GC_DESIGN.md` §9.10). Variant C keeps these rules |
| What goes; what stays | `GlobalCacheEntry` and the `env_id` cache went with linking at load ([#867]), and `frame_globals` and `VmClosure.globals` with 4b.9's seventh PR, `execute_in` merging into `execute`; `Owner` links went with 4b.6's records ([#834]). `FORWARDED` is renamed `IMPORTED`, not deleted: a frame's import marker, which no namespace holds (the owner's ruling D5/D6 of 2026-11-06 on [#834]). The shadow bitsets and `mark_if_*` stay: they latch when a record is re-pointed or a cell store replaces a primitive, and drive the per-site deoptimization ([#442]), with the host-namespace exception above. [#824]'s retired body-form closure went with `frame_globals`, and its re-entry test stays and passes (4b's start decision 3 on [#782]). Stage 4b measures the path against `frame_globals` rather than assuming a gain: at [#867], VM instructions −3.44% [−4.64, −2.38] against the stack's base `40752ee3`, `tak` −11.06%, and a global read 24 instructions over 4b.1's probe loop where it cost 100 [P]; at 4b.9's seventh PR, the deletions, −3.89% [−5.09, −2.79] against `40752ee3` and −0.48% [−0.69, −0.28] against [#867], `tak` −11.03% and level, the global read still 24, and the tree-walker, aligned, +1.20% [+1.05, +1.38] instructions and +0.59% [+0.19, +0.96] cycles against `791b7c5a`, +0.01% [−0.10, +0.12] against [#867] [P, 2026-11-12] |
| The JIT | under R it emits the two dependent loads, or embeds the cell with `WATCHED` on both record and cell; under C a JIT global is one load. The tree-walker reads root bindings through the same records, by name, with one exception since 4b.10 ([#837]'s first-PR question 1, ruled (a) on 2026-11-16, for an early-bound reference; its second PR reads a relinked one the same way): an early-bound or relinked reference, neither of which has a name to read by, reads and writes through the record its `CpsExpr` carries, so `CpsExpr` holds records beside the VM's link tables |

**Variant C** (put off on 2026-12-28, decision 2; what follows is the plan as it was. A redefinition no longer slows
code that does not stand on the name, which C would have brought too: [#1482]).
It was to come after stage 5, as §19's row C; how it answers the six rebinding shapes is decision 3.
References bind to cells at compile time, as in chibi, Chez and Racket. C deletes the records' indirection, the shadow
bitsets and `mark_if_*`, but keeps per-binding guards, because a program's `set!` of an imported primitive still
writes the library's shared cell ([#406]): `CallPrimitive`, the inline operations and `JumpUnlessCellHolds` take their
fast path only while `cell.value == expected`, keeping the tail-shape deoptimization, and JIT sites rely on `WATCHED`
(§10). One exception, the owner's ruling of 2026-12-27 on [#1441]: the word `redefined` (§14, 0x5C) and the code that
sets its bits stay, because compiled code tests that word once for all the operations a body has in line. So a restored
primitive brings back the interpreter's fast path and not the compiled one. The two set-after-use tests stay green; six
define-after-use tests flip, each with an oracle-scored `DIVERGENCES.tsv` row.

## 12. Safepoints and polling

*Implements decision 9 (decided 2026-11-01, as stage 3 acted on it).*

**Mutator words** (offsets in §14): `reg_limit` (`AtomicUsize`; non-zero values written only by the owner through
`set_limit`, zero by any poster), `event` (`AtomicU32`; remote posters `fetch_or`, the owner swaps), `pending`
(`Cell<u32>`, owner posts only) and `ticks` (`Cell<i32>`, stress's countdown of polls since 5e.4, and Tick mode's). Relaxed atomic loads and stores are plain
`ldr`/`str`, so the atomics cost nothing and a signal handler writing them is sound. **Event bits:** `GC_MINOR`,
`GC_MAJOR`, `PREEMPT`, `SIGNAL`, `DEBUGGER`, `TERMINATE`, `HANDSHAKE` (reserved), `FINALIZERS_PENDING`,
`DECOMMIT_PENDING`, `HEAP_EXHAUSTED`, `STACK_GROW`, `SWEEP_PENDING` (slices left of §9.1's sweep after the pause, 5e.5).

**Protocol.** Owner posts (allocation slow path, barrier soft limit, finalizers, decommit, stack growth):
`pending |= bit; reg_limit.store(0, Relaxed)`. Remote posts (signal handlers, timers, profilers; later, other
carriers): `event.fetch_or(bit, SeqCst); reg_limit.store(0, SeqCst)`. `set_limit(new)`, used by the poll slow path and
by a green-thread switch: store `new`, `fence(SeqCst)`, and store 0 again if `event` or `pending` is non-zero. The poll
slow path takes `pending.take() | event.swap(0, SeqCst)`, services it, then calls `set_limit(real_limit)`. This is
OCaml's protocol (`runtime/domain.c:387-396,2022-2058`): the fence makes a Dekker pair, so **no request is ever
lost**, and latency is bounded by the next frame entry, back-edge or `Transfer` return.

**`InterruptHandle`** (a heap's handle for signal handlers, timers and profilers, which cannot borrow an `Interpreter`;
there is no process-wide GC singleton): `InterruptHandle(Arc<InterruptCell { mutator: AtomicPtr<Mutator>, posting:
AtomicUsize }>)`, `Send + Sync + Clone`. `post(ev) -> bool` is async-signal-safe (lock-free atomics only, no
allocation, no panic path): `posting.fetch_add(1)`; load `mutator`; if non-null, `event.fetch_or(ev)` and
`reg_limit.store(0)`; `posting.fetch_sub(1)`; all `SeqCst`. Teardown stores null into `mutator`, waits until `posting`
reads 0, then frees the `Mutator`, so a poster either is waited for or does nothing. The REPL's SIGINT handler uses its
interpreter's handle through a `sigaction` wrapper in `patina-core`. Servicing `SIGNAL` raises a non-continuable
`&interrupt` at the poll, also under `NoGcScope`, where GC events stay deferred. `mutator` names the carrier that runs
Scheme: under M:1 the one carrier; when carriers share a mutator token (§18.7), it follows the holder.

**Where polls are.** Codegen emits forward jumps only, so every loop passes through a closure call or tail call (which
enters its callee through the check) or a `Transfer` operation (which polls on return). `Leaf` primitive sites cannot
loop and need no poll. A `Return` is no poll site, but it runs a collection that has waited for 64 MiB of allocation, so
that a deep recursion's ascent cannot hold one off for good ([#1205]).

| Site | Interpreter | JIT | Extra cost |
|---|---|---|---|
| **frame entry**: every non-tail call, every tail call (self or not, whatever the window), `Apply`, `TailApply` | after the header and arguments are stored and the window initialized: `top ≥ reg_limit`; an event is serviced at the callee's pc 0, whose map lists the parameters, `code` and `closure` | callee prologue: `ldr x9,[x21,#0x30]; add x10,fp,#FRAME; cmp x10,x9; b.hs cold` | **0**: the stack-overflow check is needed anyway (V8's `StackGuard` fold) |
| self tail call (every loop) | the frame is re-entered at pc 0 through the same check | `ldr x9,[x21,#0x30]; cbz x9, cold` at the back-edge | 2 instructions |
| **every `Transfer` return**: generic calls of non-closures, continuation reinstatement, abort landing, raise-stub push, `Step` results, `(gc)` | the helper services pending events before answering the next `(code, pc)` | the same, inside the helper | — |
| return to the driver | services pending work | the same | — |

**No collection sees a half-built frame**: the frame-entry check may detect an event early, but servicing waits until
the frame is complete (today `TailCall` stages arguments in a Rust buffer, `Running::tail_call` in
`vm_state/running.rs` [S]). The cold path tells a genuine stack limit from a posted event (`reg_limit == 0`). The interpreter's
per-instruction `gc_pending` load (+1.1–1.4%, as `docs/GC_DESIGN.md` §6.1 at `28a94f8` reports; not re-run) goes in
stage 3. Allocation and barrier slow paths only post. Zeal `entry` services an event at every poll site.

**Deterministic mode.** GC requests come only from byte thresholds and counts (§15), so the differential lanes run the
poll code production ships. `PollKind::Tick` exists only for SRFI 18's deterministic scheduler: poll sites also
decrement `ticks` (Chez's `%trap`) and expiry posts `PREEMPT`. `ticks` counts poll sites as the bytecode places them, in
every tier: a JIT back-edge decrements as the self tail call it compiles would, and an inlined callee as its frame
entry would, so a seeded schedule interleaves identically with the JIT on or off; a tier that counts otherwise keeps
JIT-on runs out of the byte-identical scheduler lanes. No timer runs under `PATINA_DETERMINISTIC=1`, the default in test
lanes ([K7](#k7) measures Tick's cost).

**Nested Rust loops** (replacing today's `GcDeferGuard` sites). The poll slow path collects only with the driver's
capability and `no_gc_depth == 0`; entries beneath a `Cx` run deferred. A deferred event stays posted while allocation
overdrafts; a store buffer past its soft limit is discarded with the next collection forced major (§10); `GcStats`
keeps the high-water bytes allocated since the last serviced poll and under one `NoGcScope`, with the opening site,
which [K16](#k16) bounds, so the GCLocker failure mode (JEP 423) stays visible, confined and measured. A driver about to
enter a known `NoGcScope` site first runs a major when headroom is below that site's high-water mark (§17.3).
Green-thread preemption is deferred while `reentry_depth > 0`.

**Safe regions.** `enter_safe_region`/`leave_safe_region` wrap blocking I/O and the future FFI; with one mutator they
are no-ops (Chez `Sdeactivate_thread`). One may be entered only when no unrooted heap value is on the Rust stack or in
JIT SSA: a `Leaf` helper never enters one, blocking primitives are `Transfer`, and the blocking part works on Rust
buffers (output formatted first; input read before anything is allocated, unlike today's `read`, which lexes while the
parser holds a half-built datum). The restructuring is required only before N > 1.

## 13. Continuations and stacks

*Implements decision 18 (decided 2026-11-28: design A in the interim shape).*

**Representation: design A.** A continuation is **one immutable, variable-size heap object** (`T_CONT`): meta words as
fixnums (kind, `deliver_reg`, the depth-at-capture byte offsets, `exit_status`, re-entry boundary ids), references to
the captured winds, handlers, prompts and parameterization, and the captured frame words. The object is the
continuation procedure itself, which the call path tells by its header; invoking one is a `Transfer`. (A wrapper on
`0101` whose descriptor is `CONT_INVOKE`, so that invoking one is an ordinary call, was planned here. Measured at 5f.3,
it could save a call nothing, and it costs an allocation at each capture: [#1058].)

**Capture** is a `memcpy` of `[base, top]` into an object allocated through `try_alloc` (collect-and-retry on `Oom`,
§8), then a pass over the copy that clears dead slots through the maps plus the `call/cc` `dst` hole (clearing that
hole fixed a 296 MB leak, `crates/patina-vm/src/runtime/control.rs`: the `CallWithCurrentContinuation` arm of
`handle_control_primitive` [S]), zeroes every `ret` and clears `WM` flags. **The copy is value-only**, so invariant W
holds and **the core traces a `T_CONT` word by word, like a vector**, without parsing frames; the frame and map formats
stay private to the VM, and code references in captured frames keep their units alive by ordinary marking. Captures
over 8 KiB go to the LOS, where minors release the dead ones (§9.2).

**Before stage 5.** This section describes the final form, and what it needs from the new heap arrives with stage 5: the
LOS at 5d, and collect-and-retry (`try_alloc`) at 5e. Invocation stays the VM's
control intercept. What a continuation is between 4e and stage 5 was settled with decision 18
on 2026-11-28: design A's interim shape (§2, row 18).

**The extents, as built at 4e.4 ([#944]; since [#922](https://github.com/avalonalex/patina/issues/922), 2026-12, the
handlers are no extent but a chain of heap objects that both backends share, `docs/VM_DECISIONS.md` §4, and what this
paragraph says of handler vectors is history).** A snapshot's winds, prompts and handlers are each one immutable heap vector
of its records' words (a handler two words, a wind record four, a prompt six, seven since #1215; counts and depths as fixnums), or `()`
when empty, which allocates nothing and replaced the `EMPTY_HANDLERS` thread-local. The VM has its own wind record,
whose handler stack is such a vector, shared by reference with every snapshot that copies the record; core's
`WindRecord<H>` stays the tree-walker's until 4f (D5 on [#782]). The live stacks stay Rust `Vec`s: a capture writes
vectors and an arrival reads them back, where `Vec` clones were. A capture's extents are charged as heap bytes where
they are made: an empty one nothing, a non-empty one a vector's slot (24 B) and 8 B a word, so a capture with no extent
charges 48 B less than at 4e.3 (the snapshot's three `Vec` headers are three words), and one under a wind, a prompt and
two handlers 16 B more where it makes all three vectors, or 40 B less where its handler vector is the one the live stack
already kept. A `dynamic-wind` under installed handlers takes the extent the live handler stack keeps, made
once while the stack is unchanged and shared with every full capture under it: one vector of 24 B plus 16 B a handler,
charged to the trigger, where each call malloc'd an uncharged `Rc<[_]>` slice (measured on the branch, [#944]: 0 B a call
in a loop under one, three or eight handlers while nothing in it pushes or pops a handler; 40, 72 and 152 B where a
handler is installed afresh each iteration, or where a `raise-continuable` or a `guard` in the loop pops and pushes one,
since any write to the live stack drops the extent it keeps). An abort's landing, and a delimited capture whose slice is
the whole stack, take the kept extent too. A delimited capture keeps only the handlers and winds above its prompt (D7),
which the matrix's `resume+outer-handler` rows pin for a raise in the resumed body; the wind records it keeps still carry
their own calls' whole handler stacks, outer handlers included, which an escape out of a resumed region runs an `after`
under, on both backends — whether to trim them is an owner's question on [#945], which 4e.5 left as it was.

**The object, as built at 4e.5 ([#945]; since 5d.6, [#1056], a headered object of the blocks, §6's `8 + 8n`, filled straight from the stack, its words and their meaning unchanged).** A continuation is one arena object, `HeapObjectData::VmContinuation` or
`VmDelimitedContinuation`, whose payload is a boxed slice of words written at the capture and never again. The VM lays
them out: an eight-word head — the three extents, the copy's base, the hole, and three fixnums of the kind's own (a full
one's exit status, flags and count of re-entry boundaries, whose ids follow the head; a delimited one's three capture
depths) — then the copy of the register stack, made straight from the live stack into the payload at its exact size,
with its top frame's pc spilled into its header and its dead registers and hole retired in place before the object is
made. Core traces every word as a vector's, and the words are charged as heap bytes at the allocation, 8 B a word, and
counted into L by the marker while the object lives (D6). An arrival copies the words back into the reservation and a
re-entry appends them; a reader holds the head as a `Copy` value within an instruction and reads the stack through the
rooted handle, so nothing holds a payload across a call (`exit_in_progress` and the wind steps read the target where
its stub frame roots it). Deleted with it: both weak side tables, the `VmContinuationRef`/`VmDelimitedContinuationRef`
handles and the heap's id counter, `RootProvider::trace_weak_ids` and `sweep_weak`, the fixpoint's id round and the
prune, `PhaseTimes.prune` (the log's `prune_us`), the two `AssertNoGc` windows over the weak stores, and `EMPTY_REENTRY`.
The head's 64 B replace the side table's `Rc` counts and the snapshot's 104 B struct: every capture probe charges
exactly 56 B less per capture than 4e.4 at the same words (measured on the branch, one run of each probe and twin per
binary: `samedepth1000` 160,360 → 160,304 B, `ctak-capture` 2,378 → 2,322 B, `abort100` 16,192 → 16,136 B), each
below the basis, and the reinstatement probes (`reenter1000`, `compose100`, `poll-callcc`) charge nothing on either.
Its first speed run failed five targets on three costs, each fixed on the branch ([#945] has the diagnosis and the
figures); the targets then pass at a geomean of −7.49% against the basis (4e.4: −4.18%), and whether a re-entry's copy
is judged in instructions or cycles is a question for the owner, recorded there (2026-11-30).

**Cost.** A capture at depth 1000 costs **about 14 µs and 160.5 KB** of `bytes-allocated` (160,536 B at `86baed1b` [P,
`samedepth1000`]; 24 µs and about 171 KB before stage 1): 160 B a frame, 15 registers of 8 B and a 40 B header. Design A
clears dead slots without compacting them, so its copy is the same 160 KB (15,020 registers and 1,002 headers), and its
gain is time and exact accounting, not bytes. The continuation toy's estimate, about 88 KB a capture [I] (5.0 µs and
64–80 KB in its model of today; design A about 5.8× below that model, with a bare `memcpy` and 24 B frames, corrected
for the dead-slot pass and 40 B headers), assumed 4–7 registers a frame. 4e.1 re-modelled the toy on #908's frames
with the real pass (2026-11-29, [#941]): design A moves a capture at depth 1,000 by −1 to −2% in time and a shallow
one (`ctak`, `fibc`) by −45 to −61%, and charges 350–390 B less a capture. The per-probe targets are ruling 5's on
[#782], in `crates/patina-tests/bench_programs/gc/targets.json`, run by `scripts/run_gc_benchmarks.sh targets`. **What this deleted** (4e.5, [#945]): `VmContinuationRef`,
`VmDelimitedContinuationRef`, both weak side tables, the VM's `trace_weak_ids`/`sweep_weak`, and the rule "store touched
within one dispatch", with it the reason nested VM loops must defer. **What it fixed:** captures
became heap bytes, where stage 1 charged a side-table snapshot to its handle (`VmContinuationRef { id, bytes }`, [#606];
before it, 80 K captures at depth 1000 reached 5.7 GB unseen by the trigger [P]).
Continuations are born young and written only by initializing stores, so they need no barrier; reinstatement copies
frames out and resets the watermark to the base; a future incremental mode must darken a continuation on reinstatement
(OCaml's fibers).

**JIT interaction.** **`(code, pc)` is the authoritative resume point**; `ret` is a cache, re-derived on reinstatement
from `desc.resume[pc]` (or the interpreter trampoline). Tier-up writes `desc.entry` and answers the new entry.
Invalidation (a `WATCHED` store, a tier-down, an attached debugger hook) marks dependent bodies invalid, deoptimizes the
executing fragment and re-derives the `ret` of every frame of the affected descriptors in every green thread's stack,
except a frame whose `ret` is the watermark trampoline: it keeps the trampoline, whose saved `(code, pc)` target (§11.1)
resolves to the current body when it fires, so the watermark survives invalidation. Replaced bodies are freed by epoch
(§9.7). Captured copies hold no `ret`, so a multi-shot continuation never jumps into discarded code, and nothing unwinds
native frames, which holds because fragments are the only baseline.

**Control semantics are unchanged:** multi-shot `call/cc` copies out on every invoke; `dynamic-wind` travels one thunk
per step through stub frames; delimited capture covers `[prompt_offset .. top]` and relocates by byte-offset arithmetic.
The matrix and `escape_from_primitive.rs` gate stage 4e on both backends.

**Later and optional: C′** freezes frames above a frozen watermark into immutable chunks thawed lazily through an
underflow stub frame (toy: 57 ns per capture at depth 1000), reusing this frame format and the watermark machinery; it
comes only after the baseline JIT and only if the capture-at-depth probes show a need ([K15](#k15)).

## 14. Pluggability contract

*Implements decision 24 (decided 2026-11-28, with amendments).*

**Principle.** The contract is pluggable; the collectors are not a catalogue. Fast paths are data that the JIT inlines
and `#[inline(always)]` Rust twins share (Whippet's `gc-attrs.h`; JEP 475); the collector is selected statically,
per-heap policy is a runtime field read only by slow paths and fixed for the heap's life (§9), and nothing on a fast
path is `dyn`. Against HotSpot's GC interface (JEP 304), `Collector<M>` plays `CollectedHeap` and `GcAttrs.barrier` the
per-tier `BarrierSet`, with `emit_alloc`, `emit_store` and `emit_poll` as the per-tier halves. Patina **adopts** one
barrier contract consumed by every tier and late barrier expansion from one definition; it **rejects** several
production collectors chosen at startup behind virtual calls (HotSpot itself retires modes for their maintenance cost,
JEPs 474 and 490) and per-collector code-generation hooks: with one JIT and one collector, a data description the
emitter switches on is enough.

```rust
// crate patina-gc: depends on libc only; no VM or core dependency; Miri-testable.

/// Implemented by `declare_layouts!` in patina-core (`CoreModel`) and by a test model in the conformance suite.
/// The model is data: it declares no method that takes an object (T2-A (d) and Q-N1 (c) on [#1053], the owner's
/// ruling of 2026-12-15). A collector, inside `patina-gc` (not a catalogue), reads an object by `LAYOUT` through a
/// span it validated (`Regions::object_at`, `span_of`) and the checked accessors of the block it lies in: its size,
/// `HASH_MOVED`'s 16 bytes included, its values by role, a continuation word by word, an ephemeron only through
/// `ephemeron`. The marker, the verifier and the conformance reference all do (5a.6, 5a.9, 5a.8), and stage 8's copy
/// will. What such a reader may assume of a word: an extent validated inside one block of this heap, whose words may
/// be any bits, so the reader never panics on them and never reads past the extent (decision 3 of 5a.6's plan).
/// So no provenance reaches the model; 5b's store funnel takes up the question for core's reads of a moved kind.
/// The macro's data-only `walks:` and `heap:` clauses name `Walks` and `Heap` (`()` where left out); `CoreModel`'s
/// are `TreeWalks` and its `Heap` (5a.3's PR 4b). `LayoutPromise` is the declarer's `unsafe impl` of what the
/// table's checks cannot test (T2-C (a′)): roles and `never_barrier`.
pub unsafe trait ObjectModel: LayoutPromise + Sized + 'static {
    const LAYOUT: &'static LayoutTable;                                    // tags, header types, JIT offsets
    type Walks: WalkState<Self>;           // the walk state every visitor answers (D1 (b), Q2 (B) on #1053)
    type Heap: 'static;                    // what a visitor lends a provider (Q1 (d)): core's `Heap`
    fn drain_walks<V: SlotVisitor<Self> + ?Sized>(v: &mut V) -> bool {      // provided, never overridden:
        <Self::Walks as WalkState<Self>>::drain(v)                         // the walk state's drain
    }
}

/// The declarer's promise of what `declare_layouts!`' checks cannot test (T2-C (a′) on [#1053]): no `fixnum`, `host`
/// or `link` field holds a reference, and a `never_barrier` kind is written only by its initializing stores. Written
/// beside the declaration with its reasons.
pub unsafe trait LayoutPromise {}

/// A model's walk state: the dedup sets and queues of the structures the embedder shares off the heap through `Rc`
/// (the tree-walker's, below), which a collection walks once. The drain lives with its state, as in boa_gc and
/// gc-arena, and is the collector's alone. It holds no heap pointer: `walks()` lends it to safe code. A collector marks
/// with the state its driver lends `collect`, made for that marking and read back after it (5a.3's PR 5).
pub trait WalkState<M: ObjectModel>: Default + 'static {
    fn drain<V: SlotVisitor<M> + ?Sized>(v: &mut V) -> bool { false }    // one item of queued work, if any
}
impl<M: ObjectModel> WalkState<M> for () {}

/// Slot-only visitor: frames are walked by the VM's RootProvider, not here. Slots are interior-mutable, so
/// providers keep `&self`. Unsafe (D3b (a) on #1053), since 5a.3's PR 4b in this crate and generic over the model;
/// core names it through an alias for `CoreModel`.
///
/// # Safety
/// An implementation promises, for every report it takes:
/// 1. Per-slot identity: after the visit each slot holds the word it held, or the word of the same object at its new
///    address; never any other word (the VM reads a frame's code word back unchecked).
/// 2. Its walk state: `walks` answers the visitor's own, or, for a collector's marker, the state `collect` was lent
///    (for completeness; nothing unsafe reads it).
/// 3. The heap it lends: `heap` answers `None`, or a heap that stays alive, and is not mutably borrowed, across all of
///    the visitor's reports, for as long as the visitor lives, and that is the heap whose objects the reported words name.
pub unsafe trait SlotVisitor<M: ObjectModel> {
    fn slot(&mut self, s: &HeapSlot);               // precise and updatable
    fn slots(&mut self, s: &[HeapSlot]);
    fn pinned(&mut self, v: Word);                  // precise, never updated; pins the block for this cycle
    fn host(&mut self, id: HostId);                 // edge to a host payload, traced in the fixpoint
    /// Emitted for T_EPHEMERON in place of two strong slots. A collector traces `datum` only once `key` is live and
    /// may break both (§9.5); a visitor that is not a collector may visit both.
    fn ephemeron(&mut self, e: Address, key: &HeapSlot, datum: &HeapSlot);
    /// Reserved for guardians (decision 11, below): the default panics until stage 7.
    fn guardian(&mut self, entry: Address, obj: &HeapSlot, rep: &HeapSlot) { unimplemented!() }
    fn walks(&mut self) -> &mut M::Walks;           // the visitor's walk state (clause 2)
    fn heap(&self) -> Option<&M::Heap> { None }     // the heap being marked, tied to the visitor's borrow
}
pub enum RootPass { Minor, Major }
/// What owns the values a collection starts from. Unsafe (D3b (a)), since 5a.3's PR 4c in this crate and generic
/// over the model; core's providers are `unsafe impl RootProvider<CoreModel> for P`. An embedder's adapter (core's
/// `WeakRoots<T>`, Q3 (a) on #1053) carries the impl for a crate that forbids unsafe code, so §11.3's list of the
/// crates that may hold unsafe code is unchanged.
///
/// # Safety
/// An implementation promises, in every call:
/// 1. Completeness: it reports every live value it owns, each where it lives (`slot`) or, where nothing may move it,
///    by copy (`pinned`). A provider that reports through the embedder's traces rests this on them, a safe trait;
///    whether `Trace` and `WalkState` become unsafe goes with 5b (decision 13 on #1053).
/// 2. Its own values: words of the values it holds, and slots it owns. Safe code can still forge a word through a
///    safe trace; the marker accepts any word without UB (it bounds-checks), a logic error until 5b.
/// 3. The lend: it lends the visitor only for the call, to its own traces and helpers, and keeps nothing of it, the
///    walk state included.
/// 4. Readiness: `ready` answers false whenever a report could not be made now; after it answers true, the call
///    that follows makes every report. It is asked only of registered providers: a lender guarantees its own ready.
pub unsafe trait RootProvider<M: ObjectModel> {
    fn trace_roots(&self, pass: RootPass, v: &mut dyn SlotVisitor<M>);  // D4: not `trace`, which collides with
                                                                        // the embedder's `Trace::trace` (E0034)
    fn ready(&self) -> bool { true }                // D5: a collection waits for every registered provider
}
// Registration is open (D19): RootSet<M>::register(self: &Rc<Self>, Box<dyn RootProvider<M>>) → RootToken<M>,
// which holds a Weak to the set. The set is behind a `HeapTable`, this crate's since 5a.3 too.

/// The heap's carriers and green threads, lent to `collect`: one `Mutator` under M:1, two in the two-mutator lane,
/// N later. A registry, not an owner (D7 (a) on [#1053]): each `Mutator` lives in its carrier, which the heap and the
/// machines share (core's pinned `Carrier`), so the set holds its address and yields `&Mutator`. `collect`, and
/// whatever it reaches through the set, writes only the `Mutator`'s cell and atomic words; `meta_bias` and `heap` are
/// written only by `bind_mutator`, before the carrier is shared. Declared at 5a.3; the heap holds one from 5a.12c,
/// beside the collector, so the driver lends both at once. A green thread's watermark is read and re-installed by the
/// root provider that owns its frames, from the machine's own record, which the machine lends in `Roots`; `threads()`
/// is the collector's view, for retiring; stages 7 and 9 fix the route (D6 (a)).
pub struct MutatorSet { /* mutators: HeapTable<Vec<NonNull<Mutator>>>, threads: Vec<ThreadGcState> */ }
impl MutatorSet {
    pub unsafe fn register(&self, m: NonNull<Mutator>);   // Safety: alive, at its address and never uniquely
                                                          // referenced until the last use of what the last
                                                          // `mutators` yields
    pub fn mutators(&mut self) -> impl Iterator<Item = &Mutator>;  // retire ap/limit; drain (minor) or drop
                                                                   // (major) the store buffer, range entries and
                                                                   // remember-whole list; deferral high-water counters
    pub fn threads(&mut self) -> impl Iterator<Item = &mut ThreadGcState>;  // every rooted green thread; none before 9
}
pub struct ThreadGcState { pub ran_since_gc: bool, pub watermark: usize /* byte offset */, pub stack: Range<Address> }

/// What `collect` starts from (D6 (a) on [#1053]): the providers the driver lends this collection (the machine's
/// state at its safe point), then those registered with the heap's `RootSet`. One view per collection: the driver asks
/// `ready` and, on true, collects at once, with nothing registered in between. The view keeps the registered
/// providers' copy, taken as they were asked, until it drops, after `collect` returns, so the driver owns that drop.
/// Private fields, so a per-thread part can join it later.
pub struct Roots<'r, M: ObjectModel> { /* lent: &'r [&'r dyn RootProvider<M>], registered: &'r RootSet<M>, copy */ }
impl<'r, M: ObjectModel> Roots<'r, M> {
    pub fn new(lent: &'r [&'r dyn RootProvider<M>], registered: &'r RootSet<M>) -> Self;
    pub fn ready(&self) -> bool;                                   // the registered ones; a lender guarantees its own
    pub fn for_each(&self, f: impl FnMut(&dyn RootProvider<M>));   // lent first, then registered, each once;
                                                                   // panics before a `ready` that answered true
}
/// The kinds of collection; core's `CollectKind`, re-exported at its old path (D14). Exhaustive; `Minor` joins at 7.
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum CollectionKind { Major }
/// A pin, held across a C call (§11.3), over the collector's `PinTable`: it holds a `Weak` to the table, so a drop
/// after teardown is a no-op. A collector that never moves an object answers `PinToken::inert` (D17).
pub struct PinToken { /* table: Weak<PinTable>, obj: Address */ }
// Declared at 5a.3, filled later (D15): AllocKind(KindId) and Oom { requested } when MarkRegion implements the
// contract; HeapError (#[non_exhaustive]) Reserve(ReserveError), and CarveTooSmall since 5a.6; WeakRegistry,
// #[non_exhaustive] and empty until 5a.7 (below).

/// Receivers (T2-13a (a) on [#1053], 2026-12-06): every method but `collect` takes `&self`; only the embedder's
/// collection driver reaches `collect` (core's `GcDriver`, §11.3). By design, no signature names a `RefCell`, a guard
/// or the embedder's heap. `collect` is safe (Q2 (a) on [#1053], 2026-12-10; its argument corrected in review): every
/// safe `patina-gc` method that reaches heap memory at an address (`space::Regions`' `slot`, `meta`, `block_meta`,
/// `entry`, which the spaces' methods go through) checks it against a reservation that stays mapped while borrowed and
/// answers a cell valid for any bits, so a freed word reads as some value, never as undefined memory. A wrong `roots`
/// can then break only code that trusts the collector's answers: the embedder's unsafe code, and the collector's own,
/// whose marking stays sound when a word it is shown names an object an earlier collection freed. Clauses 8 and 10 hold
/// for a heap whose every collection was lent its complete roots. The embedder keeps the route to `collect` behind its
/// own rules (core: crate-private `GcController::collect`, reached through `safe_point` and `collect_at_call`, which
/// take the `GcDriver`). A later safe API that reaches memory at an address without both properties (a reader that
/// answers a typed reference) reopens this. The spaces' decommit under a shared borrow (5e.5) keeps both: a freed page
/// stays mapped and reads as zero, a value every cell has.
///
/// # Safety
/// An implementation promises, for the heap it was made for (the same ten clauses as the code):
/// 1. Order: §9.9's steps 1–11 (step 4 removed), in that order; a step may be empty, none is reordered.
/// 2. Roots: every provider of `roots` traced once, with the pass of `kind`, in the view's order, through visitors
///    that keep `SlotVisitor`'s clauses; no provider, lent visitor or borrow of `roots` kept past the call (D6 (a)).
/// 3. The walk state: the marker's visitor answers `walks` from `walks()`, and the collector drains it through
///    `M::drain_walks` until it answers false, before step 2's fixpoint ends; any other visitor owns a default one.
/// 4. Safety, always (the obligations table below), including: retire every mutator's allocation buffer, and drain or
///    drop its logs (the buffer at 0x00 and the record `bind_mutator` made at 0x50, reached through `mutators`,
///    Q-N2 (b) on [#1053]; the logs' at stage 7).
/// 5. Completeness, in a collection reported `complete` (the obligations table below).
/// 6. Host edges reported through `host(id)` traced through the embedder's payload trace, on the collecting thread,
///    inside step 2's one fixpoint.
/// 7. The mutators: through `mutators` and every `&Mutator` passed, only cell and atomic words written, no reference
///    kept; `bind_mutator` alone writes the plain words, before sharing (D7 (a)).
/// 8. Allocation never collects, and answers memory of at least `bytes`, granule-aligned, that no live object occupies.
/// 9. Attributes and pins: `attrs` fixed for the collector's life; a pinned object, while reachable, stays put while
///    its token lives (a pin keeps an object in place, not alive); a collector that cannot pin moves nothing and
///    answers `PinToken::inert`.
/// 10. Liveness answers: `is_live` and `forwarded` answer truly, under the conditions their callers keep.
pub unsafe trait Collector<M: ObjectModel>: Sized + 'static {
    fn new(cfg: &HeapConfig, vm: Box<dyn VirtualMemory>) -> Result<Self, HeapError>;
    fn attrs(&self) -> GcAttrs;                                             // per heap, fixed (§9); the JIT reads it
    fn bind_mutator(&self, m: &mut Mutator);                                // before the carrier is shared (D7 (a))
    fn alloc_slow(&self, m: &Mutator, bytes: usize, k: AllocKind) -> NonNull<u8>;            // never collects
    fn try_alloc(&self, m: &Mutator, bytes: usize, k: AllocKind) -> Result<NonNull<u8>, Oom>; // user-sized; §8
    fn alloc_old(&self, m: &Mutator, bytes: usize, k: AllocKind) -> NonNull<u8>;             // NMS; remember-whole
    unsafe fn log_slow(&self, m: &Mutator, granule: Address);            // Rust twin of the inline slow path
    unsafe fn log_range(&self, m: &Mutator, obj: Address, start: usize, len: usize);  // bulk stores
    unsafe fn identity_hash(&self, m: &Mutator, obj: Address) -> u64;    // core's safe wrapper takes Value<'gc>
    unsafe fn pin(&self, obj: Address) -> PinToken;   // the caller keeps `obj` reachable; the pin only keeps it put
    unsafe fn is_live(&self, obj: Address) -> bool;   // the immortal space (primitives and their descriptors,
                                                      // canonical boxes, core syntax): true
    unsafe fn forwarded(&self, obj: Address) -> Option<Address>;
    fn requested(&self, m: &Mutator) -> Option<CollectionKind>;
    fn collect(&mut self, kind: CollectionKind, mutators: &mut MutatorSet, roots: &Roots<'_, M>,
               walks: &mut M::Walks, weak: &mut WeakRegistry) -> GcStats;
    // `roots`: asked `ready` by the driver and lent at once, nothing registered in between; `walks`: made by the
    // embedder for this marking and read back after it (core settles its frame account, #991, before it drops
    // `roots`; Q1 (A) on [#1053], 2026-12-10); a visitor the collector makes for anything else owns a default one.
    // Under `threaded`, stage 6's text adds `M::Walks: Send`; parallel marking may add provided `WalkState` methods
    // to fork and join the state.
    /// Reserved for guardians (decision 11, D16 on [#1053]): `rep == obj` where the object is its own representative.
    /// The default panics until stage 7.
    unsafe fn guard(&self, m: &Mutator, obj: Address, rep: Address) { unimplemented!() }
}
```

**Linkage.** `patina-gc` defines the traits, `MarkRegion<M: ObjectModel>` and, in its conformance suite only,
`NullGc<M>` and a complete reference collector; `patina-core` generates `CoreModel` and defines
`pub type ActiveGc = MarkRegion<CoreModel>;`, and downstream crates name `Heap`, never `Heap<C>`. `collect` takes
`&mut self`, and only the embedder's collection driver reaches it (core's `GcDriver`, §11.3); every other method takes
`&self` (T2-13a (a) on [#1053], 2026-12-06). It is lent everything per carrier and per thread it must retire, drain or
reset (`MutatorSet`), the roots of this collection as one view (`Roots`: the providers the machine lends, then the
registered ones; D6 (a)), the walk state its driver made for the marking, and the weak registry. `patina-gc` declares
the traits and these types at 5a.3. **As built at 5a's end**, nothing implements `Collector` outside a test: core's
collector keeps its crate-private trait (D18) and drives `MarkRegion<CoreModel>` through its inherent
`major_with_steps` (since 5a.12c, as `major_with_foreign` until 5e.1), and the conformance suite drives `MarkRegion<TestModel>`, `NullGc` and its reference
collector through an adapter over what a collection is lent (`conformance::UnderTest`), moving onto `Collector` with
the impl. `ActiveGc` is not among the suite's collectors; `heap::fixpoint_tests` holds it to core's own marking and sweep. `MarkRegion` exists from 5a.6 with
an inherent major beside the contract, lent the carriers as a `MutatorSet`, each bound to it, its record at 0x50 (Q-N2 (b)
on [#1053]); only tests instantiate it before 5a.12c. `VirtualMemory` is a trait so
that Miri can run on a `Vec`.

**Weak processing and finalization are part of the contract.** Every implementation of `Collector` (`MarkRegion`, the
conformance suite's `NullGc` and reference collector, and any experimental second implementation) implements
§9.5–§9.9 from these types and obligations alone; a copying nursery is a `NurserySpace` composed into `MarkRegion`
(below), under `MarkRegion`'s obligations rather than as a second collector:

```rust
pub struct WeakRegistry {           // per heap; lent to `collect`; no collector keeps a copy
                                    // 5a.3 declares it #[non_exhaustive] and empty (D15); 5a.7 adds these fields
    pub ephemerons: EphemeronTable, // per collection: pending[K] chains, KEYHINT bookkeeping, the to-break list
    pub host: HostPayloadTable,
    pub finals: FinalRegistry,
    // stage 7 or later (decision 11): pub guardians: GuardianTable
}
// Not `Send`: tree-walker payloads stay `!Send`; a threaded VM heap needs its own `Send + Sync` payload type (§18.6).
pub trait HostPayload {                        // tree-walker lambdas and continuations, macro bodies, libraries,
    fn trace(&self, v: &mut dyn SlotVisitor);  // namespaces, FFI; `slot`s, or `pinned` in tree-walker heaps;
                                               // collecting thread only; the visitor's model
                                               // parameter is 5a.7's to place
    fn external_bytes(&self) -> usize;         // charged at registration, credited at finalization (§15); a
                                               // tree-walker frame at its first capture in an epoch, and
                                               // credited by the settlement after marking (§11.4)
}
impl HostPayloadTable {
    pub fn register(&mut self, p: Box<dyn HostPayload>) -> HostId; // joins `young`
    pub fn store(&mut self, id: HostId, write: impl FnOnce(&mut dyn HostPayload)); // the one way to write a value
                                               // into a payload: runs `write`, then `dirty(id)` if the payload is old
    pub(crate) fn dirty(&mut self, id: HostId); // called only by `store`: a mutated old payload rejoins `young`
    pub fn trace_payload(&self, id: HostId, v: &mut dyn SlotVisitor); // the model parameter, as on `trace`: 5a.7's
    pub fn take(&mut self, id: HostId) -> Box<dyn HostPayload>;     // by its finalizer only
}
pub enum FinalKind { Port, CodeUnit, HostPayload, Thread, Foreign }
impl FinalRegistry {
    pub fn register(&mut self, obj: Address, kind: FinalKind, id: u32);   // slow-path constructors only; `young`
    pub fn queue(&mut self, id: u32);          // the runtime knows the object is finished (a terminated thread)
    pub fn drain(&mut self) -> impl Iterator<Item = (FinalKind, u32)> + '_;     // queued entries, in id order
    pub fn drain_all(&mut self) -> impl Iterator<Item = (FinalKind, u32)> + '_; // teardown (F5)
}
```

4f builds this table in an interim form ([#987], the 4f start's D2 on [#782]): a typed slab inside core, its entries a
closed internal enum stored inline and keyed by a `u32` `HostId` (with a generation in check builds), all
`pub(crate)`, rather than `Box<dyn HostPayload>`; the form 5a's trait takes is left to 5a's plan. Before 5c, whose
tree-walker lambda is the first host owner in blocks, the id became one word in every build (T2-B (a) on [#1053], the
owner's ruling of 2026-12-15): the index in bits 0–31 and a generation masked to 29 bits in bits 32–60, zero in a
release build, so the id is a fixnum's payload and a host field holds it (`HostId::to_word`, `from_word`). An id kept
past `2^29` reuses of its slot reads as current; core's `check_owner` catches that case independently.

5a.7 departs from the sketch in three places so far. Its PR 1 keeps the pending ephemerons in the marker, for one
marking, their chains in the ephemerons' own link words, so `WeakRegistry` has no `ephemerons` field. Its PR 2 builds
`FinalRegistry` with `register(obj: Word, …)` and `queue(kind, id)`, as core's registry needs until 5b (Q-W2 (a), the owner's ruling of 2026-12-15 on
[#1053], under which core adopted it at 5a.7's PR 5, [#1134]), and with drains that answer a `Vec`. Its
PR 3 traces payloads through `HostTable` (`id_of`, `trace`, `prune`), crate-private as `HostEdges` until Q-W1 (b) on
[#1053] made it public: the model's `ObjectModel::Hosts`, named by `declare_layouts!`' `hosts:` clause, which
`WeakRegistry<'h, M>` borrows for a collection and does not own (core keeps its table in an `Rc`); and only an owner object reports a payload's id, never another payload's `trace_payload`, since step 6
judges a payload by its owner's mark alone (core's `check_owner` already refuses the shape).

**Guardians** come at stage 7 or later (decision 11), but 5a's `SlotVisitor` and `Collector` traits reserve a
resurrection entry point for them (`SlotVisitor::guardian` and `Collector::guard` above, D16 on [#1053]; both default to a panic, and `rep == obj` covers the object as its own representative), unimplemented in `MarkRegion`, and the conformance plan records Chez's two
representative shapes now, the object as its own representative and a separate one (row 11's ruling of 2026-11-28 on
[#782]).

On a generational heap, a host payload written other than through `store` (through interior mutability, say) breaks
the contract; `PATINA_GC_VERIFY_ROOTS` catches it (§16). Tree-walker heaps never run minors (§11.4), so their payloads
need no `store`.

**Off-heap traces are generated, never written by hand.** Every `HostPayload`, and every Rust structure a root provider
walks (`VmState`, `Library`, `Environment`, `CompiledMacro`, `CpsContinuation`, `ContValue`, the wind, handler and
prompt records; `Environment` stays for good as the tree-walker's frame), gets its `trace` from a `Trace` derive that
names every field: a field whose type has no `Trace` does not compile, and a field is left out only by
`#[trace(skip, reason = "…")]`, so a new field cannot go untraced silently. `declare_layouts!` closes this gap for heap
kinds (§6), not for these structures, and both incidents of a missed trace edge so far (two edges in [#38], one in
[#47]) were in hand-written off-heap traces, the second hidden from every dynamic check because its values were also
reachable another way. A third edge, `CompiledMacro.foreign_expansions`, stayed untraced until [#623] traced it
(`trace_compiled_macro`, pinned by the sentinel test `compiled_macro_fields`). A proc-macro derive needs `syn` and
`quote` as direct dependencies, which decision 14 held to the owner's approval, given on 2026-10-11: the derive is a
proc-macro crate, `patina-trace-derive` ([#686]), with `proc-macro2` beside them, rather than the fallback, a
`macro_rules!` declaration in `declare_layouts!`' style. An enum variant's chain of pointers to `Self` is walked in a loop
(`#[trace(tail)]`), since a continuation's chain is as deep as the program's recursion. It lands at stage 2 with the
slot visitor, so 4b–4e reshape these structures under it, and 4f does not start without it: the tree-walker never moves
(§11.4), so `move-all` never checks its payloads' traces. Until then, and for heap kinds until `declare_layouts!` (5a),
[#623] names every traced field and tests each with a sentinel.

**The tree-walker's shared structures.** The final contract keeps a deduplicated walk, once per collection, of each
tree-walker structure shared through `Rc`: frames (`env`), continuation environments (`cont_env`) and code literals
(`expr_literals`). Tree-walker frames stay `Rc<Environment>` for good (decision 1, §11.4), and 4f's host payloads go on
holding them, continuation environments and code; walked without deduplication, a persistent chain costs exponential
time (`walks::cont_env`'s doc: 6.8 s for one collection at nesting depth 26; `docs/GC_DESIGN.md` §9.4). `patina-gc`'s
`SlotVisitor` above names no core type. Settled at 4f.8 ([#993]): the walks stayed declared on core's `SlotVisitor` until
5a, and `continuation` with them, for the tree-walker's parked escape, which holds a continuation bare, and for a
continuation value's `Jump` or `ComposableInvokeStep` target (a full jump's, or an abort's or exit's landing), wherever
that value lives: on the trampoline, or nested in another capture's payload when one is captured mid-jump, so a
payload's trace reaches the walk too. Since 5a.3 (D1 (b) on [#1053]) they are no methods of the trait: they are core's
functions (`heap/walks.rs`), recording each structure in the walk state every visitor answers from `walks()`, and
`host(id)` is declared on the trait (core's until 5a.3's PR 4b, `patina-gc`'s since), reported by the owner's arm in the marker's object trace and traced by
core's `trace_host`, which the region path's `ArenaSpace` and `GcVisitor` share; what a payload's trace meets still goes through the walks. The trait takes its object model's
type parameter, with `walks()` answering `M::Walks`, in `patina-gc` since 5a.3's PR 4b: core's `TreeWalks` is
`CoreModel::Walks`, and the marker drains it through `CoreModel::drain_walks`.

| Obligation of every `Collector` | Content |
|---|---|
| Order | §9.9's steps 1–11 (step 4 removed), in that order, in every collection; a step may be empty (`NullGc` leaves all but statistics and release empty), never reordered |
| Tracing | host edges reported through `host(id)` are traced through `trace_payload`, on the collecting thread, inside the one fixpoint of step 2, with ephemerons resolved by key and, later, guardians resurrecting before breaking |
| Safety, always | never break an ephemeron whose key is live; never queue a reachable registered object or payload; never finalize or decommit inside `collect`; never call a `HostPayload` off the collecting thread; leave every ephemeron link word at fixnum 0; retire every mutator's buffer and drain or drop every mutator's logs |
| Completeness, in collections reported `complete` (every `MarkRegion` major, `(gc)` included; never `NullGc`) | every ephemeron with an unreachable key is broken, and every unreachable registered object and payload is queued. Minors restrict steps 2–7 to young entries and treat old, immortal and immediate keys as live |

**The conformance suite** runs on `MarkRegion<TestModel>`, `NullGc<TestModel>`, a complete, test-only reference
collector over `TestModel`, which 5a adds so that the completeness obligations are checked against two implementations
(row 24's ruling of 2026-11-28 on [#782]), and `ActiveGc`: allocation and tracing; a
live-key ephemeron never broken, a dead-key one broken after a `complete` collection; a canonical key's never broken
(§9.5; 5c.12); a 16 K ephemeron chain resolved
with linear work (counted); mark sets checked against a naive-fixpoint reference marker ([#609]); host-payload edges
traced and an unreached payload queued; a young value stored into an old payload through `store` surviving the next
minor; `drain` in id order, `drain_all` at teardown, nothing finalized inside `collect`; the epilogue order; with two
`Mutator`s, both buffers retired and both logs drained.
Until the `Collector` impls (the allocator's state placed by Q-N2 (b) on [#1053], the host-payload table the model's by
Q-W1 (b)), 5a.8's first PR
runs it inside the crate, under `cfg(test)` (`patina-gc`'s `conformance` module), through an adapter over what a major
is lent today, on `MarkRegion`'s inherent major, a `NullGc` and the reference collector; it moves to
`crates/patina-gc/tests/` over `Collector` once both are ruled. Each entry checks soundness of every collector and,
where a collection reports itself complete, that it keeps, breaks and queues exactly what a naive search of the graph
says. The minor entry is written and ignored until stage 7, and the two `Mutator`s' logs join with it.

**The JIT ABI: `Mutator`, `#[repr(C)]`, 128-byte aligned, in `x21` (`r15` on x64)**, offsets asserted in CI. It
was to be frozen after stage 6's spike, and is not ([§19](#19-stages), row 6).

| Offset | Field | Type | Read by |
|---|---|---|---|
| 0x00 | `buffer.ap` | `Cell<usize>`, in one `BumpBuffer` with the limit (Q-N2 on [#1053]) | inline allocation (MMTk `BumpPointer` offset) |
| 0x08 | `buffer.limit` | `Cell<usize>` | inline allocation |
| 0x10 | `meta_bias` | `usize` (per-heap constant, written only by `bind_mutator`, before sharing) | barrier fast path (hoisted) |
| 0x18 | `remset_cur` | `Cell<*mut usize>` | barrier slow path |
| 0x20 | `remset_soft` | `Cell<*mut usize>` | barrier slow path |
| 0x28 | `reg_top` | `Cell<*mut Word>` | calls (current green thread) |
| 0x30 | `reg_limit` | `AtomicUsize` | call check, back-edge poll; non-zero values written only through `set_limit` |
| 0x38 | `event` | `AtomicU32` | poll slow path |
| 0x3C | `pending` | `Cell<u32>` | barrier slow path (owner posts) |
| 0x40 | `ticks` | `Cell<i32>` | stress (5e.4) and Tick mode |
| 0x44 | `barrier_mode` | `Cell<u8>` | slow paths only (0 generational; reserved: incremental update, SATB); a cell since 5a.3 (D7 (a) on [#1053]), so a collector sets it through the `&Mutator` that `MutatorSet` yields |
| 0x45 | `safepoint_state` | `AtomicU8` | protocol (`Running`/`AtSafepoint`/`InSafeRegion`) |
| 0x48 | `thread` | `Cell<*mut GreenThread>` | helpers |
| 0x50 | `record` | `*const ()` (D9 on [#1053]): the carrier's record in its collector, what Rust alone reads of its allocation state and later the heap's shared part (Q-N2 (b)); written only by `bind_mutator` and `unbind_mutator`, on a carrier not shared | slow paths, helpers |
| 0x58 | `status` | `Cell<u32>` | `Leaf` helper error and `Oom` status |
| 0x5C | `redefined` | `Cell<u32>` (step 4 of [#1441]) | each compiled fragment, once: a bit for every operation it has in line that the program may have redefined |
| 0x60 | `fenced_ap` | `usize`, reserved | §18 rule 4's standalone-fence variant, if stage 6 chooses it |
| 0x68 | `quiesce_epoch` | `u64`, reserved | deferred code-memory reuse under N carriers |
| 0x70 | `handshake` | `AtomicU32`, reserved | the stop-the-world handshake under N carriers |
| 0x74 | `no_gc_depth` | `Cell<u32>`, Rust only | the poll slow path: the open `NoGcScope`s (§11.3) |
| 0x78 | `driver_out` | `Cell<bool>`, Rust only | driver entries: whether the carrier's `GcDriver` is held (C2) |
| 0x7C | `live_cx` | `Cell<u32>`, Rust only | check builds: the live `Cx`s, which every collection asserts are none (§11.3) |

```rust
#[repr(C)] #[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GcAttrs {
    pub alloc: AllocAttrs,          // Runtime | BumpPointer { ap_off: 0x00, limit_off: 0x08, granule: 16, max_inline: 256 }
    pub barrier: BarrierKind,       // None | GranuleLog { bias_off: 0x10, shift: 4, log_bit: 6,
                                    //   cur_off: 0x18, soft_off: 0x20, pending_off: 0x3C, limit_off: 0x30 }
                                    // | Card { shift: u8, table_off: u16 } (runner-up) | Call(BarrierCall) (fallback; Leaf)
    pub value_filter_bit: Option<u8>,           // Some(2), since 5f.3; None for an SATB mode if one is
                                                //   ever configured
    pub poll: PollKind,             // LimitFold { limit_off: 0x30 } | Tick { ticks_off: 0x40, limit_off: 0x30 }
    pub watermark: WatermarkKind,   // None | ReturnBarrier { trampoline: usize, link_flag_bit: u8, stride: u16 }
    pub publication: Option<Publication>,  // FenceAtAllocation | ReleaseOnHeapStore | FenceOnHeapStore; read only
                                    //   under `threaded`, independent of `barrier` (§18 rule 4); None until stage 6
    pub can_move: bool, pub can_pin: bool,
    pub initializing_stores_need_barrier: bool, // false for every shipped configuration
    pub layout: &'static LayoutTable,           // the heap's model's
    // stage 6: pub helpers: &'static HelperTable, // class (Leaf | Transfer) and NoAlloc per runtime helper
}
/// A barrier's out-of-line slow path, equal by address (D10 on #1053): a false "unequal" makes `install_code`
/// refuse a body, the safe direction.
#[repr(transparent)] pub struct BarrierCall(pub unsafe extern "C" fn(m: *const Mutator, slot: Address, value: Word));
```

The JIT's emitters switch on these values at compile time; the interpreter's `#[inline(always)]` Rust versions are
generated from the same table, and the conformance tests compare the two. `install_code` records the `GcAttrs` a body
was compiled against and refuses a body whose attributes differ from its heap's, so no body runs under a policy it was
not compiled for (§9); a contract test checks the refusal. The frozen `GcAttrs` enums keep their `Call` and `Runtime`
arms (`BarrierKind::Call`, the fallback above, and `AllocAttrs::Runtime`, allocation only through the runtime, as
today's heap allocates; row 24's ruling of 2026-11-28 on [#782]). 5a.3 put `GcAttrs` in `patina-gc` with today's
collector's attributes, since 5e.1 `GcAttrs::non_moving` (no barrier, no inline allocation, a poll on `reg_limit`,
the model's layout table); `helpers` joins with the JIT's stage J3, and nothing freezes the struct (D10 on
[#1053], as D6 (b) of `JIT_PRD.md` changed it).

**One collector type, runtime modes.** No collector type is selectable at startup or by a non-additive Cargo feature;
no mutually exclusive cargo features exist, so CI's `cargo clippy --all-targets --all-features` stays green. Policies
and modes are settings of the one `MarkRegion<CoreModel>` type, either per heap (`HeapConfig`, fixed for the heap's
life) or per run, as `PATINA_GC` is today. **Two nulls:** `NullGc<M>` exists only in the conformance suite and is
never linked into the binary; `PATINA_GC=null` is a measurement mode of the shipped binary, not offered to embedders
(nor is a never-collect heap: nothing has asked for one, and `HeapConfig` can take one later). **Retiring modes:** when a measured gate makes a policy the
default for new heaps, the replaced policy is either kept as a named reference mode, with a stated purpose and its
lanes, or removed by a stated stage; the choice is made at that gate. Off and null are reference modes by purpose (row
24's ruling of 2026-11-28 on [#782]).

| Mode | Selected by | Purpose |
|---|---|---|
| whole-heap / sticky generational / with evacuation | per-heap policy, set from `HeapConfig` at creation (§9): generational once the generational experiment says so ([K1](#k1)); evacuation from stage 8 | production |
| off | `PATINA_GC=0`: no automatic trigger, but `(gc)` still runs a full major, as `GcMode::Off` does today | the differential reference run |
| null | `PATINA_GC=null`: no automatic trigger, `(gc)` a no-op, `BarrierKind::None`; a run that reaches `max_heap` fails | measurement only, not offered to embedders: the lower bound (JEP 318) |
| stress | `PATINA_GC_STRESS=n`: a collection at every nth poll (since 5e.4; every n allocations before) | differential lane |
| zeal | `PATINA_GC_ZEAL=major\|minor\|alternate\|move-all\|entry`, `PATINA_GC_VERIFY=1`, `PATINA_GC_VERIFY_ROOTS=1` | torture lanes |
| debug-poison | debug builds: eager poisoning sweep, hole quarantine, `DEAD_SLOT` fill | use-after-free detection |
| two-mutator | `PATINA_GC_MUTATORS=2`: two `Mutator`s alternate deterministically on one OS thread | N-readiness lane, generalized at stage 9 into a seeded multi-carrier simulation |
| GC workers | `PATINA_GC_WORKERS=n` (stage P); 1 in the deterministic lanes | large live heaps |
| standalone | `Heap::new_standalone()` | `patina-compat`'s reader |

The arenas' mark-sweep was not ported, and went at 5e.1; its oracle role passed to the off mode, the verifier and the
tests' reference marker, which marks by rounds. **Future collectors plug in** as follows. A **copying nursery** ([K4](#k4)) is a `NurserySpace` composed
into `MarkRegion`, never armed, promoting in place when survival is high or to-space short. **Incremental marking**
(only on a latency goal) uses `barrier_mode` in slow paths, so it needs `GcAttrs.barrier = GranuleLog` from creation on
every heap that may run it (a whole-heap heap emits no barrier whose slow path could switch, §10), and a rule for sticky
minors during an in-progress major, which share the `STATE` epoch (§9.2); SATB would also need `value_filter_bit = None`
and a JIT recompile. **Parallel stop-the-world marking** (stage P) uses per-heap GC workers, their number drawn from the
heap's memory budget (§17.3), spawned above a live-size threshold, CAS marking on the metadata byte during GC only, work
stealing and a sharded ephemeron fixpoint; roots stay on the collecting thread, evacuation destinations stay sequential,
and a `workers=4` lane must match the single-threaded lanes byte for byte (DESIGN H.4). An **MMTk-backed** collector is
not adopted (decision 14). An **experimental second implementation** behind an additive feature is not excluded; it
needs its own §2 row and lane set when proposed.

**Explicitly excluded:** load and read barriers; conservative scanning of VM, JIT or Rust stacks; collection inside
allocation or barrier slow paths, or reachable from a `Cx`; `dyn` on fast paths; patching machine code at GC, or
anywhere outside `install_code`; process-wide GC singletons (a `MemoryBudget` that several heaps share is passed in by
the embedder, §17.3); Java-style finalizers; Cranelift user stack maps, frame walkers and `stack_switch`; raw slots in
published frames, and native frames holding Scheme values across a suspension point (native call/ret needs its own
design, [K11](#k11)); embedding the `Mutator`, or an address outside §11.2's four cases; racing parallel evacuation;
more than one production collector type.

## 15. Heap sizing, pacing and observability

**Triggers are in bytes**, counted at refill and at LOS allocation, plus **external bytes** (Chez's phantom bytes,
OCaml's `caml_alloc_custom_mem`): 8 KiB per open, unclosed file port; the Rust size of code bodies, macro bodies and JIT
code; tree-walker environments held by registered host payloads (`host-frame-bytes`, 5c.11) and namespaces;
string-port buffers; what an embedder
reports through the accounter. Inputs are bytes and counts, never time, so pacing is deterministic. L is the live bytes
after the last major plus LOS and external bytes (M3). Compiled code counts toward the trigger and the limit, and is left
out of the L the target doubles ([#1354]): a VM major's cost does not follow it, and a load of 25 libraries peaked a
quarter higher on the VM with it in. The target is half the code at least, or a tree-walker program that keeps what it
compiles would have a major for every 8 MiB of it, each walking all of it.

| Case | Pacing |
|---|---|
| Whole-heap heaps (stages 5–6, tree-walker heaps for good, generational heaps in bypass) | the next major after **`max(8 MiB, 2·L)`** bytes of allocation, keeping the peak near 3× live. Racket CS's `L + 8192·√L` rule sits on an 8 MB-per-place nursery (`racket/src/cs/rumble/memory.ss:35-39` [S]); without one it would mean 1.15–2× more full marking than 2·L on the large-live GBS workloads, and its 32 MiB first major would lift small programs from 15–23 MB peaks to about 45 MB [P] |
| Generational heaps (stage 7 on) | majors at `L + max(8 MiB, min(8192·√L, 2·L))` only once an interleaved A/B shows it beats 2·L (about 1.8× live at peak at 100 MB, 1.26× at 1 GB); a fixed 4 MiB nursery budget (about 150 K objects [P]), adapting only through the deterministic bypass (§9.2) |
| Near the ceiling | the target never exceeds `max_heap` minus the emergency reserve, a shared `MemoryBudget`'s remaining total (§17.3), or the opt-in soft target (SD8; [#1379], not built); collections become more frequent instead (§17.3) |
| Adaptive pacing, opt-in (`PATINA_GC_PACING=adaptive`) | a MemBalancer major target `L + clamp(c·√(L·g/s), 0.25·L, 3·L)` (g the smoothed promotion rate, s the marking speed; EWMA with 10% hysteresis, because resizing at every GC is "giving control of your stereo's volume knob to a hyperactive squirrel", https://wingolog.org/archives/2024/09/18/whippet-progress-update-feature-complete), and a nursery sized toward the minor budget; never in test lanes, and the default only if it wins an A/B on RSS at constant GC time |
| Free reserve | after a major at least `max(8 blocks, 5%)` empty blocks, or the heap grows; two consecutive majors that each free under 1% raise the target ×1.5 (Wingo's livelock fix), and the boost decays at the first major that frees more than 10% (M5). Idle trim: §17.1 |

**Observability (stage 0 on).** Per collection, `GcStats` records kind, reason and `complete`; phase times; bytes
allocated, promoted, marked and freed; block counts, fragmentation and occupied against marked bytes; store-buffer
entries, range entries and logged granules; pinned blocks, mark-stack peak, frames scanned, deferred polls, buffer
discards and the in-pause work counters; **[K16](#k16)'s high-water marks** (bytes allocated between a posted event
and its servicing poll, and inside one `NoGcScope`, each with its site) beside a time-to-safepoint metric. Outside the
pause it logs finalizers, catch-up sweep, classification, LOS release, decommit, refill time, watermark cold returns,
idle majors and time in bypass. Cumulatively: the GC-time fraction, per-workload max pause for minors and majors, and
an **MMU** from every non-mutator interval at 1–100 ms windows (Larceny `gc_mmu_log.c`), kept in a ring buffer per
window; comparisons use per-workload max pause and MMU(10 ms), never pooled percentiles. Outputs: `PATINA_GC_LOG`
(CSV), `PATINA_GC_TRACE` (JSON phase events for the debugger hook system), and representation-independent
`(gc-stats)` keys from stage 1 (`live-bytes`, `committed-bytes`, `bytes-allocated`, `bytes-reclaimed`, `collections`,
`minors`, `majors`, `pause-max-us`, `mmu-10ms`, each limit beside its use), plus §17's per-owner, footprint and budget
keys.

## 16. Testing and verification

**Differential lanes** extend `scripts/run_gc_differential.sh`: every mode (off, default, stress, zeal, move-all,
two-mutator, GC workers) must be byte-identical to off on the chibi suite (`EXPECTED_TOTAL` 1226 [S]), in release and
debug-poison builds, on both backends wherever the mode applies; port-finalization and limits tests stay outside. Each
lane, named test and rewritten reclamation proof joins `docs/TEST_ORGANIZATION.md` in the stage that creates it
(drafts: DESIGN Appendix F). **Reclamation proofs** assert representation-independent keys (`live-bytes` after a full
`(gc)`, `committed-bytes` across churn, `collections`, and `bytes-reclaimed` > 0 against vacuous passes), from stage 1.

**The heap verifier** (`PATINA_GC_VERIFY=1`, before and after each collection under zeal) checks every heap-bit word
against a start granule of a matching kind, `END` bits against sizes, invariant W, remembered-set completeness (every
old granule holding a young reference is logged, in a range, or on the remember-whole list; cells armed after a
generational major), no young reference below a watermark and each thread's watermark frame still carrying its `WM` flag
or trampoline, a map at every frame pc, no reachable `FORWARDED`, `GC_POISON` or `DEAD_SLOT` word, `live_granules`, code
units, `HASH_MOVED` extensions and the LOS young list; `PATINA_GC_VERIFY_ROOTS=1` also checks every `RootScope`, `Owned`
and `RootProvider` word, and that every old host payload reaching a young referent has rejoined `young` (§14's `store`).
**Poison under lazy sweep:** from 5b the debug-poison and zeal lanes add an eager metadata-driven poisoning sweep, a
2-collection quarantine of freed holes, `PROT_NONE` on wholly free 4 MiB runs in single-interpreter zeal lanes, the
accessor poison assertions and the `DEAD_SLOT` fill, so a stale reference panics instead of reading reused memory
([#605]); these lanes compare program output, never identity-hash values. **Miri** runs on `patina-gc` and a
`patina-core` subset (funnel, `HeapSlot` slices, slot visitor, `Mutator` access, `RootScope`/`Owned`, the JIT-entry
handoff on the Rust twins), with strict provenance.

**Detection on today's collector.** Until stages 2–5 replace them with handles, the brand, generated traces, the
verifier and the poison lanes, these run on the arena collector, each detector shown to fire by a test of its own so
that a lane cannot go quietly blind:
- [#621]: every stale reference panics in debug and `gc-check` builds (a free slot reached by marking, a freed-slot
  check in every accessor, generation stamps in the value word), and the release GC lane runs the `gc-check` build at
  stress 1. The verifier (5a) and 5b's poisoning sweep, quarantine and `DEAD_SLOT` fill supersede it. Raw addresses
  lose its generation stamp in the value word, so check builds keep a 16-bit generation stamp in bits 48–63 of a raw
  block address, masked off in `HeapSlot::at` (ruling T2-1 (a) on [#1052], 2026-12-06, to be asked again at stage 5's
  exit), beside the verifier, the poisoning sweep and the quarantine; its generations, 2 B a granule, are carved into
  the heap's reservation in check builds only (the owner's ruling of 2026-12-18 on [#1054]). Built at 5b.1.
- [#622]: every Rust re-entry into the evaluator under a clippy rule, each existing call carrying its reason; the list
  is what stages 2 and 4e convert, and stage 3's brand supersedes it in the safe crates. It also brings C9's
  `thread_local!` check forward (§18.6).
- [#623]: every traced field named in trace code and tested with a sentinel reachable only through it, until the
  `Trace` derive (§14) for off-heap structures and `declare_layouts!` (5a) for heap kinds.
- [#624]: the deferral protocol asserted, and `AssertNoGc` around the windows only comments hold, checked at the poll
  sites, until stage 3's `NoGcScope` and zeal-entry.
- [#625]: retired VM registers filled with `DEAD_SLOT` and checked at every read and copy (§11.1's invariant 3, brought
  forward), with a zeal lane over the control suite.
- [#626]: more programs under stress: the GC- and control-relevant `cargo test` targets per PR, both Larceny lanes
  nightly in the `gc-check` build.

**Contract tests:** `Mutator` offsets, alignment and `GcAttrs`; emitters against their Rust twins once the spike exists;
a call-graph test of the helper table at stage 6 (no `Leaf` reaches a `Transfer` function, no `NoAlloc` an
allocation); a host `Leaf` primitive that allocates, called from JIT code, leaving the heap verifier clean (§11.5);
`install_code` refusing a body compiled against other `GcAttrs` (§14); embedded addresses limited to §11.2's four
cases; no `Drop` in layout payloads; compile-fail doctests of the brand; the conformance suite (§14); the
`InterruptHandle` tests; a CI check against new `thread_local!`, `static mut` and heap-side `Rc`/`RefCell`/`Cell`
(§18.6). **Scoreboards** gate every stage: both chibi scripts; the matrix on both backends with
`escape_from_primitive.rs` and the raise-site tests; the hygiene matrix, with
§17.4's `def-getter` maker; `ephemerons.rs`, `finished_forms_release_code.rs`, `gc_vm.rs`, `gc_tree_walker.rs`,
`unclosed_output_ports.rs`; `vm_callprimitive.rs` with its two set-after-use tests;
`crates/patina-tests/tests/scheme/control/parameters.scm`; the error-location tests in `interpreter_api.rs`;
`run_suite_oracles.sh` with `DIVERGENCES.tsv`; both Larceny lanes; `patina-compat check-smoke`;
`check_embedding_features.sh`; the steady-state lane's per-PR rows.

**The GC benchmark set (GBS):** twenty measured workloads in eight groups (allocation, mutation, large live heap,
flonum, continuations, deep recursion, library loading, supplementary), most Larceny-derived and so run from
`~/Project/reference/larceny` (LGPL, not vendored, skipped loudly when absent), plus vendored Patina-authored probes
(among them `large-live` at 0.5 and 1 GiB live, `deep-descent`, `deep-unwind`, `samedepth1000`,
`retained-continuations`, `frag-mix`, `port-churn`, `blocked-threads`), the barrier programs, fixnum twins, I/O
workloads and a tree-walker subset, run through a `gc` mode of `scripts/benchmarks.py`; the list lives in
`docs/TEST_ORGANIZATION.md`. **Statistics:** ABA ordering over at least 10 rounds; thresholds under 2% judged in
instructions retired or cycles, never wall time; bootstrap 95% confidence intervals, a gate passing only if its interval
clears the threshold; `PATINA_GC=null` as the lower bound.

**Named experiments.** **The barrier-tax experiment:** the barrier armed with minors off (every object treated as old,
bits re-armed and the buffer drained at each collection) against `BarrierKind::None`, in instructions, on the barrier
programs and the GBS; the bet is under 1% ([K2](#k2)). **The generational experiment:** generational on; barrier on
with minors off; barrier off and whole-heap; each with the bypass on and off, on the GBS and the tree-walker subset.
Generational must win on throughput, or on per-workload max pause and MMU(10 ms) without losing throughput, to become
the default ([K1](#k1)).

**Each stage proves itself** by filing its issue first, keeping every lane and scoreboard green on both backends,
showing its acceptance numbers by interleaved A/B with confidence intervals, keeping the verifier clean under zeal, and
recording any behaviour change as an oracle-scored `DIVERGENCES.tsv` row.

## 17. Steady state, the memory contract, and limits

*Implements decision 15's values and SD1–SD9 (SD1 and SD3 decided 2026-11-01, SD3's symbols going with decision 11;
the rest proposed).*

A program with bounded live data should never hit a limit; one that really grows should hit one and be told what
grew. Patina fails steady state today in the ways listed in §17.5; the design as first drafted would have made several
of them permanent. Detail and raw numbers: `PRD/study/gc/followup/steady/`
([`SECTION.md`](study/gc/followup/steady/SECTION.md), the audit `audit.md`, the limits survey `prior-art.md`).

### 17.1 Definition

| Term | Definition |
|---|---|
| Cycle; phase | a cycle is one iteration of what the program repeats: a request, a REPL form, an `eval`. A phase is a run of cycles doing the same work while the program's own live data (what its stacks, handles, ports, threads and nameable bindings reach) stays bounded; lane programs bound it by construction |
| L | `live-bytes` after a major: marked bytes, plus LOS bytes, plus external bytes (§15). `PATINA_GC_LOG` records it at every major; a window's L is its maximum |
| Footprint | `committed-bytes` (committed data blocks and LOS runs; arena capacity too before 5e.1) plus `external-bytes`. Metadata and the block table, 1/16 of the data, are reported apart as `metadata-bytes`; `max_heap` counts all three |
| Warm-up | the first N cycles of a phase, excluded from every comparison. N is set per row so that the plateau has begun (Chez's slope probe rises from 102 MB to 124 MB before a plateau that holds for 16× more work) and, for rows that test SS2 or SS3, so that warm-up has seen 3 paced majors |

A phase is in **steady state** when these clauses hold over the window from cycle N to 4N. Values are read at the
window's two ends right after two forced `(gc)` calls, which collect at their call from stage 1, so the readings are
deterministic.

| # | Clause | Test | Failing today |
|---|---|---|---|
| SS1 | L follows the program, not its history | L(4N) − L(N) ≤ 3N·8 B + 64 KiB | symbol churn: 192 B per symbol [P] (chibi 166, Chez 0) |
| SS2 | Footprint ≤ F(L) | at every paced major in the window, footprint ≤ F(L) = 1.1·(L + max(8 MiB, 2·L)) + free reserve | the arenas' high-water ([#616]); a dead unit's constants counted in L one collection longer (`const-lambda`, VM; [#866], fixed at 4e.2, [#942], and the row promoted) |
| SS3 | Pause work stationary | in-pause work counters (bytes marked, root words reported, a stack's live registers among them, and blocks touched): the second half's maximum ≤ 2× the first half's, or a small floor. The lane holds it since 5e.5 ([#1057]; `docs/GC_DESIGN.md` §6.2) | none since 5e.5: pauses after a dropped peak until then ([#616]) |
| SS4 | Operation cost flat | mutator CPU time per cycle over [3N, 4N) ≤ 1.5× that over [N, 2N), each segment the minimum of 3 runs | none since [#822] |
| SS5 | Side structures bounded | each per-owner count in `(gc-stats)` at 4N within max(16, 5%) of N; byte-valued keys under SS1's bound. Each per-owner key is a clause, labelled red or green on its own: `SS5:symbols`, `SS5:ports`, `SS5:cells`, `SS5:binding-records`, `SS5:namespaces`, `SS5:code-units`, answering 0 on the tree-walker, and `SS5:scope-sets`, which landed with 4c.2's scope-set table ([#788]). The runner change landed with [#841] (4b.4, [#832]), with `ports` checked from then on (4b's start decision 11 on [#782]). The later keys land with the tables they count, as the rulings of 2026-11-02 on [#782] place them: `cells`, `binding-records` and `namespaces` landed with 4b.6's ([#834]; R1, R11), where `hidden-define`'s `SS5:cells` and `SS5:binding-records`, one record and one cell a cycle, are labelled 'stage 5c' as a re-baseline (R1, amending start decision 11); and `code-units` landed with 4b.9's second PR ([#836]; R8), ahead of the link tables it was to come with, so that the PRs that build them hold `SS5:code-units` and a unit leak shows in the PR that causes it; the link tables landed with 4b.9's third PR ([#860]) and were linked at load with its sixth ([#867]), and closures stopped holding an environment with its seventh, with `SS5:code-units` green on every row that declares SS5 | fresh symbols (`sym-churn`, `unbound-ref`; stage 5c) |

Lane rows are classed by the audit's failure shapes: **A** a true leak (a fixed amount per cycle, for ever), **B** a
plateau set by a trigger blind to some bytes, **C** high-water retention (memory or pause cost of a peak never given
back), **D** live growth (a growing name set: outside the contract, kept as a cost regression check), **E** time
growth. SS1's bound catches a 32 B-per-cycle leak (one symbol in the new heap) from N ≈ 1,000, and today's smallest
class-A leak (192 B) with 24× margin. SS4's bound sits between flat cost (1.0) and cost proportional to history (2.33,
the shape of every class-E row; `hidden-define` fitted 2.0 at N = 2,000 [I] until [#822], and 1.0 since); timing one
process's loop excludes start-up and library load. In F(L), 1.1 is [K3](#k3)'s pre-stage-8 fragmentation allowance and
the free reserve is max(8 blocks, 5%). A row that declares SS2 or SS3 needs 2 paced majors in each half-window, or it
fails as vacuous, as `bytes-reclaimed` > 0 guards the reclamation proofs.

**Phase change.** Suppose live size falls from L to L′, because a peak was dropped or a deep recursion returned:

| Rule | Content |
|---|---|
| Pause | the first major after the drop does in-pause work within SS3's budget for L′ |
| **Empty memory returns** | runs of blocks and LOS runs that the drop left empty are decommitted within 2 majors, or at one idle major (below); empty blocks inside runs that still hold a survivor are decommitted one by one, data pages only; register stacks follow after 2 observations. Footprint is then ≤ F(L′) + `sparse-bytes`, the committed bytes of non-empty blocks under 25% live |
| **Partly occupied blocks are reused, not returned, until stage 8** | a non-moving heap cannot give back a block that one survivor holds. From stage 8 the footprint trigger (§9.4) evacuates the sparsest unpinned blocks whenever footprint − F(L) exceeds max(64 MiB, 25%·F(L)) at 2 consecutive majors; the bound becomes F(L′) plus that excess plus pinned blocks |
| **Idle trim** (SD7) | a drop is invisible until something marks, and a program that idles after a peak allocates nothing that would pace a major, so entering a wait runs one **idle major** when footprint exceeds 64 MiB and the back-off allows. It completes its post-pause work (catch-up sweep, classification, decommit) before the wait, without the per-poll rate limit and with the 2-major hysteresis waived; recomputes the target from L′, as any major does; and neither counts toward nor resets the livelock boost or the progress guard, though the empty blocks it keeps are the target's without the boost (5e.6) |
| Back-off | at most one idle major per paced cycle. One that returns less than max(64 MiB, 25% of footprint) doubles the number of paced majors before the next (1, 2, 4, …); the count resets to 1 when an idle major returns that much, or when a paced major's L exceeds 1.5× the L at which the count last doubled. A program whose L never drops pays at most log₂ P + 1 useless idle majors over P paced ones |
| Waits | from 5e: the REPL prompt; `notify_idle()`, and `(notify-idle)` in `(patina debug)`; entry to a read primitive whose buffer is empty, on a port that is not a regular file, through `Step::Collect` before anything is consumed. From stage 9: a thread wait with nothing runnable, and a read that blocks mid-datum once the reader lexes before it builds. Where collection is deferred, no trim runs. Under `PATINA_DETERMINISTIC=1` only the prompt and `notify_idle` qualify, because whether a pipe's buffer is empty depends on how the writer's bytes arrive. G1 used a timer for this case (JEP 346); Patina counts waits. Built at 5e.6 ([#1057]) for the prompt, `notify_idle`, `(notify-idle)` and standard input, the one input whose emptiness can be asked: a pipe or terminal opened by name comes through `FileSystem::open_read`, which answers no descriptor |
| Boost decay | the livelock boost (×1.5 after two majors that each free under 1%) decays: at the first major that frees more than 10%, the target is recomputed from 2·L. Built at 5e.4 ([#1057]): only a major the byte trigger brought counts toward the two, and the target is raised once, not again at each pair |

**Outside the contract:** growing name or live sets (class D: a fresh top-level name cost 365 B at `28a94f8` [P], and
180 B at `eval-fresh-names`' pin when the steady-state lane began on 2026-10-07, 158 B since 5d ([#1056]); the oracles 400–484; the lane fails a
20% regression); weak tables keyed by fresh interned symbols (class D: a weak reference keeps an interned symbol
alive, decision 11, §9.5); threads blocked for ever (decision 23); partly occupied blocks before stage 8; `NoGcScope`
windows, which may overshoot F(L) by [K16](#k16)'s bound, and by more in the shapes that [K16](#k16) leaves outside its
criterion for now (decision 10 on [#782]).

### 17.2 The memory contract

| Rule | Content |
|---|---|
| M1 | the immortal space holds only objects bounded by the binary and the program text: primitives and their descriptors, canonical flonum boxes, core syntax, and a future boot image's immutable objects that reference nothing mortal; the image's cells, binding records, parameters, promise boxes and tables, and the objects that reference them, are allocated old in the NMS (`alloc_old`, remember-whole), because nothing scans the immortal space. Everything created at run time is mortal (SD3). Objects that must not move go to the non-moving space, which majors sweep and which is never evacuated |
| M2 | every Rust table keyed by name, id or address is bounded by the program text, or loses entries when their heap object dies (finalization or epilogue step 6); the holder inventory (DESIGN E.1) names each owner |
| M3 | Rust bytes that a heap object keeps alive count as external bytes while the object lives: in L, in the trigger, and in `max_heap` (SD4). The frames a tree-walker payload captured are among them since 5c.11 ([#1055]), `host-frame-bytes` (§11.4). Today a namespace's charge (`NamespaceCharge`) counts its tables at their capacities, each slot's name and, since [#842] ([#833]), each spelling's own buffers: its scoped bindings' list and that list's index, and its introduced globals' identities and their index. Binding records and cells are pairs, in L as the pair arena's and never in the namespace's charge ([#834]). It still leaves out what an entry owns beyond its place in its buffer (a scope set's spilled part, an alias's or a scoped binding's name, a name another table shares) and allocator overhead; and the VM's code units and the objects arena's sweep vector, outside any namespace, which a stream of expansions grows to a high-water (4b's start decision 9 on [#782]) |
| M4 | no lookup scans a table that grows with history |
| M5 | empty memory returns: empty runs within 2 majors (one at an idle trim), register-stack pages after 2 observations; partly occupied blocks are reused for allocation and, from stage 8, evacuated by the footprint trigger; boosts to the pacing target decay |

| Source | Guarantee and the design change it needs | Today | Stage |
|---|---|---|---|
| Symbols | Reclaimed when unreferenced (SD2). Allocated old in the NMS, so only majors reclaim them, and the interner is pruned only in the major epilogue (step 6); per-generation pruning goes on stage 7's list. The stored identity hash is a fixed-seed hash of the UTF-8 name, deterministic across runs and heaps, so a re-interned symbol hashes the same; `identity-hash` of a symbol changes from the heap index to that hash in its own PR. The interner indexes names by a separate keyed hash seeded per heap, and the two may share the symbol's stored word (§9.8). A weak or ephemeron reference to an interned symbol is strong, so symbol-keyed weak tables answer as today (§9.5). 5c's issue carries three conditions: an inventory of every untraced holder of a symbol word; a conformance test that re-interns names after collections and compares them with held references; and a rule that a symbol handed across an untraced boundary is held by handle or pinned (row 11's ruling of 2026-11-28 on [#782]) | 192 B per symbol [P] | 5c |
| Global cells and binding records | Owned by namespaces; global and library namespaces are roots; placeholders weak; no aliases since [#837]'s second PR, a relinked identifier's record travelling with the syntax (bounded by program text before it); introduced definitions strong at 4b with an indexed lookup, reclaimed since 5c.9 under §11.6's two tests; cells stop being a root region (§9.1), so pauses stop growing with cell history. Variant C keeps this | [#611]; [#613]; [#1055] | [#611] now; 4b own; 5c sweep (introduced definitions at 5c.9) |
| Environment specifiers; host namespaces; redefined libraries | A specifier's namespace dies with its specifier or last unit (specifiers are immutable, so nothing defines into them). It stays an `Rc<Environment>` charged by `NamespaceCharge` ([#636]); it became a host payload at 4f.7 ([#992]), built on Q1 (a), which the owner ruled on 2026-12-04, and `EnvironmentSpecifier.env` is off `SHARED_PAYLOADS`: classification gives a namespace's charge up when the queued entries hold every `Rc` of it, and its drop, in the drain or at code release, gives nothing back again (ruling 6 (iv) on [#782]). A host namespace (since 4b.8, a kind that `Interpreter::new_environment` sets, whose parent is the global namespace; §11.5), charged by `NamespaceCharge` as a specifier's is ([#835]), and a replaced library's namespace die with their holders (SD3, 4b's start decisions 1 and 5 on [#782]; §11.6). `define-library` forms get a collection point. A macro that a library's generator defines holds the generator's environment in `foreign_expansions`, traced since [#623], so the environment and its values live as long as the macro: 4b counts that edge among a replaced namespace's holders, or replaces it with one that keeps only binding locations, all that early binding reads through it. 4b.10 counted it ([#837], §17.2's first option): where the template names a procedure of the generator's library, that procedure's closure keeps the namespace anyway, so a replacement releases nothing in the common case, and it would need every name a later expansion asks early binding about; a later narrowing (5c's NMS) can trim it. 4b.11's audit ([#838]) found that a replaced library's namespace lives only as long as a value or code taken from it (a closure, a continuation running its code, a live macro, a live generated macro's `foreign_expansions`, counted by the owner's ruling of 2026-11-16 on [#837]'s first PR, a kept specifier's or unreloaded importer's imports of values that reach its code), except where a macro-introduced definition links one of its bindings whose value reaches its code (until 5c.9, [#1055], since when the definition goes once nothing reaches it), or, on the VM until 4e.2, a loaded unit's constants closed a cycle through it ([#866], fixed at 4e.2, [#942], whose descriptors hold the constants and are traced only while reached). The audit's two other exceptions are closed by [#837]'s second PR, after which relinking installs no alias: a relinked variable's alias named the namespace for good, and a relinked keyword's record reached a macro it defined ([#837]'s question 4, ruled (a) on 2026-11-16). A relinked variable is now held by the code that expanded it, a relinked keyword by nothing once its form is done, and a live generated macro's carried relinks join the counted holders; `docs/GC_DESIGN.md` §8 | [#615]; [#614] (its remainder, [#838]) | 1 charge; 2 collection point; 4b; 4f host payload ([#992]) |
| Provenance; scope sets | A document owns its location table and compacts it while streaming; expansion chains are interned per document; the scope-set table is weak (ids recycled), and reports which expansion scopes live identifiers still carry. Built at 4c.2 ([#788]): a per-heap table, a plain `Heap` field under the heap's borrow (decision 18 on [#782]), each identifier holding its set's id, freed by the sweep for every set no marked identifier carries, charged as external bytes, counted by `scope-sets` (`docs/GC_DESIGN.md` §9.9). The report, built at 4c.3 ([#789]), is `Heap::scope_is_carried`, a scan of the table when asked: it counts the identifiers' sets and each live macro object's compiled-template scopes, which the macro object interns as one set and marks, and not tree-walker code (decision 19 on [#782]), which 5c.9's marking counts beside it ([#1055]; `docs/GC_DESIGN.md` §9.10) | [#612]; [#788]; [#789] | 1 chains; 4c |
| `CoreExpr` literal pool | Scoped to one compilation (§11.3) | — | 3 |
| Descriptors, record types | Mark-region with hole reuse inside the NMS; [K3](#k3) reports it | steady | 5c |
| JIT code | Freed per unit; a block of 64 KiB goes back with its last body; its blocks counted in `code-bytes` and its bodies in `(jit-stats)`; capped; gated by `eval-lambda` and `eval-redefine` | — | the JIT track's first merged stage (decision 20) |
| JIT embedded addresses | §11.2's fourth case: an NMS object that the unit's constants or link table reference may be embedded; under R a cell behind a re-pointable record stays under `WATCHED` | — | 5c, 6 |
| Heap blocks, LOS cache, mark segments | Empty runs returned within 2 majors (one at an idle trim); empty blocks in partly occupied runs decommitted one by one; partly occupied blocks reused, then evacuated by the footprint trigger (M5) | [#616] | 5e, 8 |
| Green-thread stacks | Fixed-size, never relocated, lazily committed, trimmed by page and charged, under a per-heap bound on stack address space; whether each thread gets its own reservation or a slot in a chunked one is decided by stage 9's probe (§18.1's stack rule). No guard page, since every push passes the frame-entry check (§11.1) | — | 9 |
| Ports | The `PortTable` registry prunes dropped heaps (`the_registry_prunes_dropped_heaps` in core, and `the_registry_of_port_tables_prunes_dropped_interpreters` on both backends, [#786]) | steady | 4a |

The design also fixes the failures that §17.5 lists without an issue, and those of [#604] and [#606]. Slot tables keep
their peak length (4–16 B per slot).

Each per-owner key arrives with its table, `code-units` ahead of 4b.9's link tables (§17.1's SS5 row): `symbols`,
`namespaces`, `cells`, `binding-records`, `code-units`, `descriptor-bytes`, machine code (a part of `code-bytes`; alone in `(jit-stats)`), `external-bytes` by kind,
`scope-sets`, `documents`, `ports` and `threads`. Alongside them `(gc-stats)` carries `metadata-bytes`,
`sparse-bytes` and `bytes-decommitted`; the in-pause work counters; from stage 0 `resident-bytes` and `cpu-us`; from 5e `memory-budget`.

### 17.3 Limits

A steady program stays under `max_heap` while F(L) plus metadata fits under `max_heap` less the reserve, min(64 MiB, `max_heap` / 16) since 5e.7. That allows L
up to about 27% of `max_heap`, or 1.1 GiB at 4 GiB. Beyond that the target clamps and majors come more often.

**Memory budget.** Defaults derive from B = min(physical RAM, the cgroup limit: v2 `memory.max`, v1
`memory.limit_in_bytes`), never from host RAM alone (.NET uses 75% of the container limit). When `RLIMIT_AS` is set,
the main stack, the store buffers and the JIT reservation are sized first and the heap reservation gets what remains;
`max_heap` is clamped to that reservation; startup falls back to smaller sizes rather than failing. B is detected, and
the main stack fitted under `RLIMIT_AS`, at stage 4d; the heap ceiling is fitted at 5e. macOS refuses to set `RLIMIT_AS`
(`ulimit -v` answers "Invalid argument" on macOS 27.2 [P]), so the tests that set it run on the Linux CI leg, with the
cgroup tests; the fitting logic is unit-tested on both legs with an injected limit.

**Process budget** ([#1376]; left out of 5g on 2026-12-26). `HeapConfig` takes an optional embedder-owned `Arc<MemoryBudget>`. Every heap created with the
same budget draws its `max_heap`, register-stack reservations, JIT code and GC worker count from it: the B-derived
defaults (75%·B, 25%·B) apply to the budget's total, `RLIMIT_AS` fitting is against the budget's remaining address
space, each heap's target is also clamped by the budget's **remaining total** (its total less what the budget's other
heaps hold), and the heap whose allocation would pass the total follows the steps below. Without one, each interpreter
has its own budget, as now. It is not a singleton (§14): an embedder that wants one budget per process, as isolates do
(§18.1), passes the same `Arc` to each interpreter.

| Limit | Counts | Default | Knobs | At the limit | Stage |
|---|---|---|---|---|---|
| Hard heap | committed data, LOS, metadata, external bytes (SD4) | min(4 GiB, 75%·B) | `PATINA_HEAP_MAX`, `--heap-max`, `HeapConfig::max_heap` | the steps below | 5e, 5g |
| Heap ceiling | the heap's reservation | max(`max_heap`, min(16 GiB, 75%·B)), within `RLIMIT_AS`: more than the default `max_heap`, so that a large object finds its blocks in a heap whose free ones are scattered | `HeapConfig::heap_ceiling` ([#1377], with the callback that reads it) | `max_heap`, and the embedder's raise of it, stop here | 5e, 5g |
| Soft heap | as the hard heap | off (SD8) | `PATINA_HEAP_SOFT_MAX`, `--heap-soft-max`, `HeapConfig::soft_max_heap` | clamps the target and never fails; lifts after 5 consecutive majors it clamped that each free < 2% | not in 5g ([#1379]) |
| Register stack | one thread's frames | main: min(8 GiB, 25%·B), which is 1.75 GB (about 1.63 GiB) on the 7 GB macOS runner and still holds the VM's 10 M frames (1.37 GB [P]); 256 MiB per green thread | `PATINA_STACK_MAX`, `--stack-max`, `HeapConfig::max_stack` | `&stack-exhausted` within 1 MiB of the cap | 4d |
| Stack address space | the green-thread stack reservations of one heap | set at stage 9 with §18.1's stack rule | — | `thread-start!` raises, as the thread limit does | 9 |
| Threads | started, unterminated | charged stacks under `max_heap`; one `--stack-max` slot of address space each | optional `PATINA_MAX_THREADS` | `thread-start!` raises `&heap-exhausted` | 9 |
| Native (Rust) stack | Rust recursion in the reader, expander, compiler and printer | the OS thread's stack (the main thread's `ulimit -s`; carriers spawned at the same size) | — | a catchable error from a depth guard; today a process abort ([#617]) | now |
| Descriptors | open file ports | `RLIMIT_NOFILE` | OS; lanes pin it | post a major when opens − closes since the last major reach min(128, limit/4); on `EMFILE`, collect and retry once, then a file error ([#607]) | 1, 4a |
| JIT code | blocks of machine code | 8 MiB, or a 16th of the heap's limit where that is less | `HeapConfig::max_code` | stop tiering up; no error | first merged JIT stage |
| Address space | heap reservation (from the ceiling); main stack; 256 MiB store buffer per mutator; JIT reservation; green-thread stacks | fitted under `RLIMIT_AS`; a stack cap or a heap ceiling that is set above B is held to B before it is reserved ([#929]; 5a builds the heap's) | — | smaller reservations, then [K13](#k13)'s fallback; the store buffer's soft limit collects first | 4d, 5a, 5e, 7, 9 |

**At the heap limit:**

| Step | Rule |
|---|---|
| 1. Target and immediate raise | the target never exceeds `max_heap` − reserve, nor a shared budget's remaining total. A user-sized request raises at once only if it exceeds `max_heap` − reserve − the uncollectable floor (the immortal space, metadata and block table, and the stacks of started threads), as Racket raises at once only for a request at least as large as the whole custodian limit, or one whose size is not a fixnum (`racket/src/thread/custodian.rkt:686-700`, `racket/src/cs/rumble/memory.ss:223-232` [S]). Every other failed request takes the single collect-and-retry of §8 step 6 |
| 2. Maximal major | (Not built: 5g.2 found none of the three caches to drop, [#1059]. It returns with stage 8.) Before raising, one major also drops caches (expansion memos, unreachable units, string-port slack) and, from stage 8, evacuates, as G1 and V8 do |
| 3. Progress guard (SD6) | (Not built, for the measurement on [#1059]: a heap is full where what is live leaves less than a 64th of the limit before the reserve, 5e.9.) 5 consecutive *counted* majors that each free under 2% of `max_heap` raise at the next poll. A major is counted when allocation reached a target clamped by `max_heap` or by a shared `MemoryBudget`'s remaining total, not by `soft_max_heap`; forced `(gc)`, idle, descriptor-pressure, retry and maximal majors neither count nor reset the run; any major that frees at least 2% resets it. These are HotSpot's overhead-limit counts without the time term. chibi has no guard: at its cap it ran at 100% CPU until killed after 30 s [P, chibi 0.12] |
| 4. The condition | `&heap-exhausted` is catchable (5e.9); its payload holds the limit, the managed bytes and what grew most, a key of `(gc-stats)`, since the last major that found less than half of the limit live (5g.3: since the previous major, as proposed, near the limit named what had grown by chance); uncaught, a non-zero exit (SD9). If the reserve runs out before a poll, the runtime flushes ports and aborts; to keep that rare, a driver about to enter a known `NoGcScope` site first runs a major when headroom is below what the site may take (5g.6: before each form of a library's body, and before a tree-walker load that a call asks for; a fixed room for each, measured over the bundled libraries, in place of the site's [K16](#k16) high-water mark, which the first long stretch would not have) |
| 5. Handler room | (5e.9: the handler has half of what is left of the reserve before the next condition, `heap_exhausted.rs`) a test proves that a handler for either condition fits in the reserve; if one does not, the runtime abandons the form without running handlers, by the path an uncaught error takes, as chibi does at its stack limit. Lua and Guile 3, cited here before, deliver the error to the nearest unwinding catch and run scope-exit code; an abandoned form runs its after thunks, by the owner's ruling on [#776] ([K19](#k19)) |

chibi thrashes and Gauche aborts (status 1) at their limits, so these tests stay outside the byte-identical lanes.

**Embedding hooks** are in §11.5 (a near-limit callback may raise `max_heap` only up to the heap ceiling and, under a
shared `MemoryBudget`, no further than the budget's remaining total, as V8 raises only inside its pre-reserved cage).
**Placement:** no new top-level stage; sub-stage 5g (3–4 engineer-weeks [I], about 1 of them the process budget, this
file's estimate, which was left out) and items in named stages (about 2–3 more [I]), listed in §19.

### 17.4 Verification

**The steady-state lane** (stage 0, `crates/patina-tests/bench_programs/gc/steady/`; Chez variants for scoring):

| Group | Rows |
|---|---|
| REPL-style | redefinition streams; the `guard` stream run from a file, from stdin and in REPL `-i`; `eval-redefine`; `eval-lambda`; `macro-eval` (`case`, `guard`, the standard macros); `hidden-define`; `unbound-ref`; `load-repeat`; `reimport`; library redefinition |
| Server-style | `steady-alloc` (a 20 K-slot ring); `peak-then-drop` with `pause-after-peak`; `peak-then-sparse` (keeps every 4,096th vector of the peak); `peak-then-idle` (one `(notify-idle)` after a drop); `deep-then-steady`; `port-churn`; `file-port-churn` |
| Churn | `sym-churn`; `eval-fresh-names` (class D); `env-churn`; `env-lambda`; `const-lambda`; `form-eval-fresh`; `record-redefine`; `cont-churn` at depths 10, 100 and 1,000; `interp-churn` (Rust) |
| Threads (stage 9) | `thread-churn`; `blocked-threads`; a 100 K-thread probe on Linux |

**Protocol.** Each run is one process to 4N cycles. At N and at 4N the probe calls `(gc)` twice, then reads
`live-bytes`, footprint, the per-owner keys, `resident-bytes` and `cpu-us`; the segments [N, 2N) and [3N, 4N) are
timed by `cpu-us` less in-pause time. Every row runs 3 times, on both backends; N is set per row from a time budget,
and each row prints the smallest leak it can detect, 64 KiB/3N + 8 B per cycle. **Before stage 1** (no `live-bytes`,
and `(gc)` not yet collecting at its call) the lane reads `resident-bytes` (`/proc/self/statm`, or `task_info`'s
footprint) after a `(gc)` at N, 4N and 16N, takes the median of 3 runs and fits a slope, with a floor of max(4 MiB,
10%). Max RSS (`ru_maxrss`) varies by 3 MiB for identical work, so it never gates. **The runner** is portable
(per-child rusage from `os.wait4`, units normalised); a missing measurement fails the row; every probe runs under a
timeout and a memory cap (`--heap-max` from 5e, a resident-size watchdog before), and a cap hit is red; rows red today
run capped, at a reduced N, until their fixing stage. **Cost:** 0.6–380 µs per cycle on the VM and 7.5 ms per
`interp-churn` cycle [P]; at N = 2,000 (100 for `interp-churn`) about 3–4 minutes on the VM and 6–8 on the tree-walker
[I], so the full lane runs nightly and each PR runs the rows under 2 s, about a minute on both backends. **Not gates:**
wall-clock max pause, MMU(10 ms) and RSS series are nightly signals (median of 5 runs; differences under 1 ms ignored).
**Oracles** are context: the target is no worse than the best oracle that is steady on the row.

**Hygiene.** Stage 0 adds a hygiene-matrix maker whose introduced definition only macro templates reach: the
`def-getter` shape, `(define secret 42)` beside a getter macro and a setter macro, with no getter procedure. It prints 7
today on both backends, on chibi and on Gauche; from 5a it also runs under zeal-major, so reclaiming introduced
definitions, since 5c.9, cannot drop a binding that a template still reaches. 4b adds a variant with a `(gc)` between its forms
(4b's start decision 8 on [#782]).

**The limits lane** (built at 5g.8, [#1059], outside the byte-identical lanes; `docs/TEST_ORGANIZATION.md`, "The limits
lane", says where each row is. Rows 2, 4, 6 and 12 changed when they were built, and row 11 is not in it):

| Test | Pass condition |
|---|---|
| Step test (Go `TestMemoryLimit`) | L at 10–80% of `--heap-max`; committed ≤ `max_heap`; nothing raised while F(L) fits |
| Return to baseline (ZGC `TestUncommit`, in majors) | small, medium and LOS spikes, twice, return to what the heap says it keeps: what lives, room until the next collection, a twentieth of the two, and `sparse-bytes`; a sparse variant (one object kept per MiB of each spike) the same, but for the blocks of what is kept, until stage 8, and against stage 8's bound after. The tests wait for as many as 72 majors, since memory taken again soon after it went back is kept for up to 64 more |
| Idle in a real blocking read | the harness holds a pipe open and samples footprint and resident size from outside: ≤ F(L′) + `sparse-bytes` |
| Overhead limit (HotSpot) | a program that only grows is told so within 100 majors, never a hang (the guard that would have counted 6 is not built, §17.3); L at 40% of `--heap-max` with 10 `(gc)` calls raises nothing |
| `large_request_after_garbage` | includes a drop-then-allocate case under `--heap-max 1G`: a 700 MiB table live at a major, then dropped, then `(make-vector 60000000)` succeeds |
| A downward `--heap-max` sweep over the chibi suite | every test passes on both backends under every limit from 1 GiB down to 16 MiB, the least that can be set, so that is the floor of each; CI runs the suite under 16 MiB. (Planned beside it was an allocation-failure zeal mode, after Lua's `EMERGENCYGCTESTS`, that makes every major maximal: there is no maximal major until stage 8) |
| Handler room | passes on both backends |
| `dropped_ports_do_not_run_out_of_descriptors` (`crates/patina-repl/tests/file_descriptors.rs`) | passes on both backends |
| 10 M-deep recursion at the default cap | passes on the VM; the tree-walker runs 1 M frames (10 M would need about 9.6 GiB) |
| Budget detection | on the Linux CI leg (§17.3), under a cgroup `memory.max` and under `ulimit -v`, startup succeeds with smaller reservations and `memory-budget` reports the limit; on both legs, the fitting logic's unit tests pass under an injected limit |
| Several heaps, one budget ([#1376]; not in 5g) | four interpreters sharing one `MemoryBudget`, one of them growing: it raises `&heap-exhausted` while the process's footprint stays under the budget's total, and the others run on; under `ulimit -v`, on Linux, every heap starts |
| Determinism replay | two runs on one machine, on Linux and on macOS, give the same collection reasons and `live-bytes` per major ([#1382], found by it); across the two systems, which nothing tests yet, only with the JIT off, from one working directory, with `--heap-max`, `ulimit -n 1024` and `PATINA_DETERMINISTIC=1` pinned, as in every lane that compares collection sequences |

**Soak:** from stage 5, a nightly hour of a REPL-like loop, slope-tested per major. Kill criteria
[K17](#k17)–[K19](#k19) are in §20.

### 17.5 Present-day failures

This is the one list of the ways Patina fails steady state today. A defect has a GitHub issue carrying its symptom,
repro and fix direction; the rest have no issue because the design fixes them at the stage named.

| Failure | Issue | Fixed at |
|---|---|---|
| A library macro with a private helper interns a new alias per top-level expansion | [#611] | now |
| Re-evaluating a quoted `case` datum with `eval` grows memory and time without bound | [#612] | 1, 4c |
| References to a macro-introduced top-level definition scan every earlier expansion | [#613] | 4b, its first item ([#822], the indexed lookup) |
| A macro-introduced top-level definition is kept for as long as its namespace, one per expansion: 225 B a cycle on the VM and 97 B on the tree-walker in `hidden-define`, whose SS1 is red on both [P, [#842]]; since 4b.6 each is also a binding record and a cell, 32 B more a cycle on both as two pairs and 64 B since 5c.8 ([#1055]), counted in `SS5:binding-records` and `SS5:cells` ([#834]); where such a definition's code links a binding of a library that is later redefined, and the binding's value reaches the library's code, it keeps that library's replaced namespace, about 32.8 KB a redefinition (`hidden-keep`; [#838]'s audit, R-C) | no issue: fixed by design (§17.2's global cells and binding records; 4b's start decision 8 on [#782]) | 5c (fixed at 5c.9, [#1055]: `hidden-define`'s records and cells read level between N and 4N on both backends, and a redefinition keeps no namespace) |
| A redefined library stays alive; a run of `define-library` forms never collects | [#614] | 2, 4b (fixed at 4b.11, [#838], closing [#614] by the owner's ruling (a) of 2026-11-16 on [#838]'s question 1; the relink-variable shape, the keyword shapes and the alias entries with [#837]'s second PR, done: no alias is installed ([#837]'s question 4, ruled (a) on 2026-11-16); the macro-introduced shape at 5c; the VM's constants cycle fixed at 4e.2, [#942], closing [#866], §17.2) |
| A loop of `(environment '(scheme base))` plateaus near 2.9 GiB | [#615] | 1 |
| After a dropped peak, every collection keeps the peak's sweep cost and the peak's memory stays resident | [#616] | 5e |
| Continuation churn plateaus, because the trigger does not see capture bytes | [#606] | 1 |
| Dropping an interpreter leaks its heap | [#604] | 2 |
| Unreferenced symbols are never reclaimed: 192 B per symbol [P] (chibi 166, Chez 0) | no issue: fixed by design | 5c (fixed at 5c.6, [#1055]: the intern table is weak, and `sym-churn` and `unbound-ref` read 0 B a cycle) |
| The VM's register stack keeps a deep recursion's pages: 139 MiB resident after 1 M frames return and two `(gc)`s [P, `86baed1b`] | fixed at 4d.8 ([#909]): the pages above what the stack reached since the collection before go back at each collection, so 8 MiB resident after the same, and `committed-stack-bytes` reads what is held | 4d |
| On the tree-walker, the system allocator keeps the Rust memory that a deep recursion's frames and continuation links used once they are freed: 483 MiB resident of a 979 MiB peak after 1 M frames and two `(gc)`s, with `committed-bytes` at 1.4 MiB, given back by a second deep recursion [P, `86baed1b`]; at 4f's exit 422 MiB of a 917 MiB peak, and 10 MiB after a second recursion of the same depth [P, `1cad50eb`, macOS 27.2.1] | [#780] | tree-walker lag (decision 1), kept open as recorded lag; the 1 M-deep peak held to 2% above 917.0 MiB (935 MiB) at each stage exit while the tree-walker lags, what stays reported, not bound (the owner's ruling of 2026-12-04 on [#780]) |
| Tree-walker environments are freed only when their procedure dies (by the drain after the collection since 4f.5, [#990], by the sweep before), and until 4f.6a the trigger saw them as an estimate, a one-parameter frame (572 B since [#837]'s second PR, 612 B before) for each closure: frame chains and frames only a continuation holds were missed, a wide frame was charged far under what it holds (a closure over a 64-parameter frame holds about 13,660 B, where the closure and its estimate are charged 820 B, about 17× under [P, `86baed1b`]; since 4f.4, #989, which took the parameters out of each closure, 732 B for a closure of any lambda, whatever its parameter count, so about 18.7× under for the same frame; since 4f.5, [#990], 644 B for a closure of any lambda in the arena account, plus its slab entry as external bytes, 24 B a slot in a release build (32 B in a check build) charged at the slab's capacity, between one and four slots for each entry it held at the last interval's peak (doubling growth; the slab keeps the room that peak needed and shrinks past four times it), so 668 B a closure at a full slab and up to 740 B, about 20.4× under (13,660 / 668) at best; since 4f.7, [#992], whose third payload kind takes the payload a tag word, 32 B a slot in a release build (40 B in a check build), so 676 B at a full slab and up to 772 B, about 20.2× under (13,660 / 676) at best), and a frame that several closures share was charged once for each. Replaced at 4f.6a ([#991]'s first PR): a frame is charged once an epoch at what it holds, with its chain, a frame several closures share once, and a frame a continuation holds too; and at 4f.6b ([#991]'s second PR) the growth of a frame charged this epoch at the define, so the settlement is never negative, which a check build asserts at every collection, with a per-frame recount that measures each frame again at its growth and at mark; the frames are reported as `host-frame-bytes`, a component of `committed-bytes` | [#637] (the estimate, closed by [#638]); [#991] (exact, 4f.6a and 4f.6b) | fixed; exact at 4f.6 |
| Tree-walker continuation captures were invisible to the trigger: 6,000 captures at depth 1,000 made no collection and peaked at 5.71 GiB footprint (RSS reads lower under memory compression), where the VM makes 107 collections and peaks at 16.3 MiB [P, `86baed1b`]. Fixed on its own by an estimate charge (2026-11-24): 666 collections and 16.8 MiB. The estimate is replaced by exact accounting: at 4f.6a ([#991]'s first PR) each level's frames at what they hold and its two continuation entries, and charged at the define as their frames grow (4f.6b) | [#656]; [#991] (exact, 4f.6a and 4f.6b) | fixed; exact at 4f.6 |
| On the tree-walker, a top-level variable assigned a literal keeps its previous value reachable | [#655] | a defect, fixed on its own |
| A dead unit's constants are counted in L one collection longer, and the pacer follows them: `const-lambda`'s SS2 red on the VM; and where a constant is a procedure of a library whose namespace holds a closure of the same unit, the unit and the namespace are kept for good, about 65 KB a redefinition (`evquote`; [#838]'s audit, R-D; the fix stays with this row by the owner's ruling (a) of 2026-11-16 on its question 2) | [#866] | 4e (fixed at 4e.2, [#942]: a unit's constants are its code descriptors', traced only while one is reached; `const-lambda`'s SS2 holds on the VM and is promoted, and R-D's cycle is released, `gc_vm.rs`' `a_library_body_s_code_quoting_its_own_procedure_lets_it_go`) |

## 18. Threading readiness and future parallelism (decision 7)

*Implements decisions 7 and 7c (7's threading model decided 2026-10-01, its shared-memory parallelism proposed; 7c
decided 2026-11-01 in part).*

**Status.** Decided: SRFI 18 ships as M:1 green threads, VM first, and the GC's interfaces are written for N carriers
over one heap. **Proposed, pending owner review: shared-memory parallelism is not a goal now**; this section records
what it would cost later and when to start. Parallel stop-the-world marking (stage P) needs GC worker threads, not
mutator threads, and does not depend on this decision. Detail: `PRD/study/gc/followup/parallelism/`
([`ANSWER.md`](study/gc/followup/parallelism/ANSWER.md), `itemize.md`, `measure.md`, `prior-art.md`) and
`PRD/study/gc/research/threads-*.md`.

**Bottom line** (`followup/parallelism/ANSWER.md` Part 1). Expect years, not months. After the redesign the itemized
work is 9–18 engineer-months; other runtimes' histories say to plan on two to four times that, plus a recovery phase,
about 2–9 engineer-years in all. The range is wide because the overrun factor rests on one quantified retrofit.

| Starting point | Work [E] | Confidence |
|---|---|---|
| Today's code, before or instead of the redesign | 79.5–145.5 weeks, **18–34 engineer-months**; plus 12–19 weeks for the SRFI 18 green threads it builds on | low |
| After redesign stages 0–9 and P | 38–77 weeks, **9–18 engineer-months**; plus 6–11 weeks for the SRFI 18 library | low–medium |
| The same, with the additions of §18.6 (decision 7c) | 29–61.5 weeks, **7–14 engineer-months**, after 5–8 weeks spent on the additions during the redesign (net saving 1–10 weeks) | low–medium |
| Planning figure, the build: 9–18 months × 2–4 [A] | **1.5–6 engineer-years** (1.1–4.8 with the additions) | low |
| Planning figure, recovery after the first supported release [A, E] | **0.4–3 engineer-years**: a quarter to half of the build, spread over about as long again | low |
| **Planning figure, total** | **about 2–9 engineer-years** (1.4–7 with the additions), to a supported, optional build with at most 5% tax, recovered | low |

**Labels in this section:** **[M]** measured on the development machine (Apple M4 Pro, arm64, macOS 27.2, release) on
2026-10-01, at `28a94f8`, with Rust 1.97.1; "[M, Chez]" is Chez Scheme measured there; **[E]** an engineering
estimate (every effort figure, in focused engineer-weeks for one engineer who knows the codebase); **[A]** as in the
Conventions. R1–R31 and C1–C17 are the rows of `itemize.md` §4.1 and §7; R32–R34 and the re-priced R26 are
`followup/parallelism/ANSWER.md`'s, which supersedes `itemize.md` where they differ.

### 18.1 The M:1 design and its N-ready interfaces

SRFI 18 needs a shared heap (threads share mutable state and may invoke each other's continuations) but not
parallelism; Gambit, its reference implementation, uses green threads. The carrier/thread split follows Go's per-P
allocation cache (`runtime/mcache.go`), Loom's carriers (JEP 444), OCaml 5's per-domain minor heaps (Sivaramakrishnan
et al., ICFP 2020) and Chez's thread contexts deactivated around blocking calls (`c/thread.c`). No OS threads are built
now; isolates stay optional.

**`Mutator` (carrier) and `GreenThread` are separate.** The `Mutator` owns the ABI block of §14, the allocation buffer,
the store buffer and remember-whole list, the root-scope stack and `no_gc_depth`, the handle table, safepoint state and
`current_thread`; under M:1 there is exactly one. A `GreenThread` owns its register stack and `ThreadGcState`
(watermark, `ran_since_gc`), its frames and re-entry fields, its dynamic environment (parameterization, current ports,
handlers, winds, prompts, as heap data) and scheduler links. A switch saves `reg_top` and installs the incoming limit
through `set_limit` (§12). `allocs_since_gc`, `gc_threshold`, `gc_pending` and `gc_defer_depth` leave `Heap`, and no
runtime state stays in `thread_local!`.

**SRFI 18 objects** (layouts in §6):

| Element | Rule |
|---|---|
| Objects | **thread** (`T_THREAD`): name, specific, thunk or result, end exception and joiners are heap data; its id names a `GreenThread` in the per-heap thread table (−1 before `thread-start!` and after termination); `thread-start!` takes its stack (the Stacks row below), so a thread never started holds no stack. **Mutex** and **condition variable**: waiter queues are heap lists of thread objects, written through the funnel. **Time**: a pointer-free box of seconds |
| Root rule | the scheduler is a root provider reporting every started, non-terminated thread (running, run queue, timer queue, blocked set); their frames and dynamic-state slots are roots in every collection (a minor scans only frames above the watermark of threads that ran). **A thread blocked for ever on objects nothing else reaches stays rooted until it terminates** (decision 23), as in Gambit, whose thread groups link every non-terminated thread (`lib/_thread#.scm:1346`, unlinked at termination, `lib/_thread.scm:1649`), and chibi, which keeps blocked threads on a global list (`lib/srfi/18/threads.c:165-206`). One-shot fibers or effect handlers, which nothing plans, would need a second root class: a stack owned by a heap object as a host payload and freed when that object dies, which this rule cannot express |
| Lifetime | every `GreenThread` is registered with `FinalKind::Thread`; termination queues the entry at once (`FinalRegistry::queue`), so a terminated thread, joined or not, gives its stack back at the next poll without a collection, its result staying in the heap object. An unreachable unterminated thread (only under decision 23's alternative) is queued by the collection that finds it; teardown drains every remaining entry (F5) |
| Stacks | **The stack rule.** Stage 9 runs `blocked-threads` at 100,000 threads (or 100,000 separate 256 MiB `MAP_NORESERVE` mappings) on Linux CI. If the probe passes, each green thread gets its own reservation; otherwise, fixed `--stack-max` slots carved from chunked reservations of 256 slots each (one VMA per 256 threads). Either way stacks are fixed-size, never relocated, lazily committed, trimmed and charged, under a per-heap bound on stack address space (100,000 threads × 256 MiB would be 25 TiB). The probe decides because Linux merges adjacent anonymous mappings with identical flags, so whether separate reservations each cost a mapping against `vm.max_map_count` (65,530) is unverified |
| Tree-walker; blocking | a tree-walker green thread is one suspended `StepResult` in the thread table, reported through `pinned`, switching only at the outermost trampoline safepoint. Under M:1, blocking inside a Rust re-entry raises (on either backend), and blocking I/O stalls every green thread until a helper pool or descriptor polling exists |

**N-ready now, at zero single-thread cost:** per-mutator allocation buffers, store buffers and remember-whole lists;
a block pool behind an uncontended mutex; mutators and threads lent to `collect` through `MutatorSet`; every mutator
read-modify-write of a metadata byte through `MetaByte` (plain under M:1, `fetch_and`/`fetch_or` under `threaded`);
heap words through `HeapSlot` (plain now, relaxed `AtomicU64` under `threaded`), with the funnel as the one Rust place
a threaded build enforces publication (rule 4; mechanism chosen by stage 6); a safepoint protocol written as request,
acknowledge, collect, release; posters that write only atomics; one interning function; traced one-word inline
caches; code installed through one function; the `Mutator` never embedded in machine code; continuations that refer to
no carrier state; the two-mutator lane (stage 9).

**Obligations of the `threaded` build** (before N > 1): atomic `u32`/`u8` sub-word stores for `string-set!` and
`bytevector-u8-set!`; acquire loads for heap references in Rust code, while JIT code may instead rely on address
dependencies under a documented exception (no value speculation or equality substitution); publication per rule 4;
safe regions entered only with no unrooted value on the Rust stack or in JIT SSA, with `read` lexing into Rust-owned
tokens first; and, because Linux `mprotect` is process-wide, a dual-mapped code reservation (a `memfd` with RW and RX
views) before OS-thread carriers (macOS `MAP_JIT` toggling is per thread [M, probe `mapjit.c`]). The `threaded` cargo
feature exists from stage 3 with the accessor bodies only, so CI's `--all-features` clippy lints it; no lane runs it
until stage 9, and enabling it needs decision 7. **Deferred until then:** OS-thread carriers, a `threaded` test lane,
handshakes, a `Send`/`Sync` heap, TSan, loom and Miri-concurrency lanes, freeze-and-slide stacks (C′).

**Isolates** (decision 7's cheaper alternative): one interpreter per OS thread, sharing nothing, built on its own thread
so no `Interpreter: Send` is needed; a host that moves an interpreter uses an audited `unsafe impl Send` wrapper (1–2
weeks [E]), sound only if no `Rc` reachable from it is shared outside, no `Owned` handle stays behind and the host's
primitives and payloads are `Send` (converting the remaining `Rc`s is rejected). They need defined semantics for stdin
lookahead, the exit status and copied messages, and parallelize only share-nothing work. Isolates in one process share
one `MemoryBudget` (§17.3), so N of them do not each default to 75%·B; they therefore start no earlier than [#1376], which
brings the budget. Cost: 3–5 weeks after 5e [E]; 6–20 with the 2–4× factor below, or 12–20 at Racket's places' 4× (the
closest analogue) [A].

### 18.2 Rules the plan keeps

| # | Rule | Content |
|---|---|---|
| 1 | Carriers and green threads are separate | §18.1; no runtime state lives in `thread_local!`. Exceptions until stage 9: exit's registry of `PortTable`s (F1, decision 3 on [#782]), and standard input's reader state (`STDIN_INPUT` and `STDIN_CARRY`), since a process has one standard input (decision 8 on [#782]) |
| 2 | Heap words have one way in | `HeapSlot`/`MetaByte` cover every access and the funnel every store; no `&` or `&mut` into heap words outlives one operation or crosses the embedding API |
| 3 | No shared read-modify-write on a hot path | no `Rc`, `RefCell` or `Drop` payloads in heap objects; each carrier's mutable data on its own 128-byte line |
| 4 | Publication is an invariant; stage 6 decides how it is enforced | under `threaded`: (a) every store that may make an object reachable by another carrier is ordered after that object's initializing stores, whatever the heap's `BarrierKind`; (b) the mechanism is `GcAttrs.publication` (`FenceAtAllocation \| ReleaseOnHeapStore \| FenceOnHeapStore`), separate from the generational barrier; (c) a store may skip publication only when its holder has not escaped since allocation (stored into the heap or a global cell, passed to a non-`Leaf` call, or returned); (d) a bulk range copy of heap values publishes with one store-store fence before the range, a named exception to (g); (e) Rust code loads heap references with Acquire; (f) only JIT code may rely on address dependencies, under a documented exception forbidding value speculation and equality substitution of loaded references; (g) release and acquire operations are preferred, and each standalone fence (the bulk range, C1's watermark if chosen, `set_limit`) is listed and checked by loom and the arm64 lanes, because ThreadSanitizer cannot; (h) every write of `desc.entry` (tier-up, and invalidation or tier-down back to the interpreter trampoline) is a release store, made after `install_code` has completed for the code it names, and a carrier context-synchronizes (`isb` on arm64) before it first enters code another carrier installed; stage 6 chooses where that synchronization happens |
| 5 | Protocols are written for N | request, acknowledge (at a poll or in a safe region), collect, release; posters write only atomics; safe regions are entered with no unrooted value; a mutex that must block tries first, then deactivates |
| 6 | One entry point per shared structure | interning, namespaces, code installation; inline caches are one traced word; continuations refer to no carrier |
| 7 | Limits are per heap, or per shared budget | several heaps share limits only through a `MemoryBudget` the embedder passes in (§17.3); pacing sums every carrier's allocation (R32); the store-buffer soft limit is divided among carriers; green-thread stacks share a per-heap address-space bound; carriers' native stacks have an explicit size, and Rust recursion is depth-guarded (R33) |
| 8 | The tree-walker stays M:1 and `!Send` | — |
| 9 | Concurrency policy | under `threaded`, state implemented in Rust synchronizes internally (ports, tables, registries, promise forcing, the source map); in the default build it is plain, behind C3's one wrapper (`HeapTable`, [#687]; `patina-gc`'s since 5a.3, re-exported by core at `patina_core::heap::table`) where it is reached outside the heap's borrow. A table reached only under that borrow (`symbol_table`, `core_syntax_table`, and 4c's scope-set table and document tables, [#788], [#791]; `syntax_sources` was one until [#793] deleted it) is a plain field of `Heap`, synchronized with the heap itself (decision 18 on [#782]). Structures built in Scheme (hashtables, records, vectors) do not synchronize; users lock them, as in Chez |
| 10 | The two-mutator lane stays green from stage 9 on | — |

**Memory model** (stated at stage 3): no crash, tearing or uninitialized object; every read returns some written
value; happens-before only through mutexes, condition variables, thread start and join.

### 18.3 Cost

Target: N OS-thread carriers over one heap; SRFI 18 threads scheduled M:N; stop-the-world collection with parallel
marking.

**Like for like**, both itemized with no overrun factor: the redesign is 170–251 weeks (§19), and parallelism after it
38–77 more (29–61.5 with decision 7c's additions). The calibrated planning figure follows the table.

| Item (rows of `itemize.md`) | Why | From today [E] | After stages 0–9, P [E] | Basis |
|---|---|---|---|---|
| Non-moving heap, no `Rc`/`RefCell` payloads, allocation buffers (R1, R2, R14) | racy reads of a growing arena are undefined behaviour | 11–18 | 0.5–1 | 4 `Vec` arenas; 14 `Rc` payload kinds; stage 5 |
| Heap API, collect capability, `VmState` split, `Send`/`Sync` (R10, R11) | a context per carrier; collection stops all | 10–17 | 3–6 | 767 borrow sites; stage 3 |
| Atomic slots, bulk operations, publication (R12, R13) | unzeroed holes make publication a memory-safety matter | 3–6 | 2–5 | the funnel; [M] costs; stage 6 decides placement |
| Rooting windows, time-to-safepoint (R16, R17) | a carrier that cannot stop stalls all | 5–11 | 2.5–6 | `GcDeferGuard::holding` at 4 production sites (the loader's `ParsedLibrary` and 3 in the tree-walker's detached `ApplyContext`), `NoGcScope::enter` at the 2 nested-loop entries, one per backend, and about 35 context crossings outside tests (`NoGcScope::with_cx`, `cross` and `cross_all`), counted at `5b6d2956`; stages 2, 3, 4e |
| Handshake, safe regions, blocking I/O (R15) | one `read(2)` would block every collection | 4–7 | 2–3 | ~35 blocking primitives; stage 9 |
| Shared runtime tables: namespaces, code store, libraries, expander, ports, interner, caches (R3–R9, R22) | every carrier mutates them | 13–23 | 8–15.5 | stages 4a–4e; Racket's tax sits here [A] |
| Parallel GC with carriers as workers; store buffers; weak references (R18–R20) | serial GC caps 8 carriers at 3.2–6.9× (Amdahl) | 5–9 | 2.5–5 | stages P, 7; OCaml [A] |
| Pacing across carriers (R32) | N allocators between collections; floating garbage | 1–2 | 1–2 | a named cause of Jane Street's 2.5-year OCaml 5 adoption (elapsed time, not effort) [A] |
| Continuations across carriers (R21) | SRFI 18 defines them | 3–5 | 1–2 | stages 4e, 9 |
| M:N scheduler (R26) | queues, parking, mutexes | 4–10 | 3–8 | stage 9; Loom (2017–2025), Gambit SMP (opt-in for 9 years) and Ruby's M:N (off by default) are elapsed-time records, not effort data [A] |
| Global state, bundled libraries, tree-walker kept M:1 (R23–R25) | the `thread_local!` statics, each listed at its crate root (`every_thread_local_is_listed_at_its_crate_root`); 3 bundled libraries with shared state (SRFI 128's comparator registry, SRFI 27's default random source, the R6RS hashtables' table of immutable copies) | 2.5–5 | 1.5–2.5 | source counts |
| Debugger, embedding, memory model (R27–R29) | all-stop; host threads attach | 4.5–7 | 2.5–4.5 | stages 2, 3; JNI [A] |
| Native stack depth on carriers (R33): carriers spawned at the main thread's stack size; a depth guard in the expander, compiler and printer; a stack check when a host thread attaches | Rust recursion aborts the process; spawned threads get 2 MiB | 1–2 | 1–2; about 0.5 once [#617]'s guard lands (§19's "now" row), which the totals below do not credit | ~980 nested `let`s at 8 MiB, ~240 at 2 MiB [M] |
| Promise forcing and the source map (R34): racing forcers can see `done = #t` beside the old thunk, so duplicate evaluation with one atomic publish (GHC's choice) or a CAS protocol; the source map locked or owned per document | Rust-implemented state that every carrier changes | 0.5–1.5 | 0.5–1.5 | `force` in a VM stub frame ([#476]); `Rc<RefCell<SourceMap>>`; GHC's thunk updates [A] |
| Tests (R30) | simulation, loom, TSan, arm64 lanes | 6–10 | 4–7 | none exist |
| First-pass tuning and scaling (R31) | contention, false sharing | 6–12 | 3–6 | [M] tax rows |
| **Total** | | **79.5–145.5 (18–34 months)** | **38–77 (9–18 months)** | |
| With the additions of §18.6 | | — | **29–61.5 (7–14 months)**, after 5–8 weeks spent during the redesign | |
| SRFI 18 on M:1, which this presupposes | | 12–19 | 6–11 | stage 9 |
| A multi-carrier JIT, if a JIT exists | | 6–10 to retrofit | 2–4 | §14 contract |

41.5–68.5 of the weeks counted from today (10–16 months) are work the redesign does anyway (the block heap, the `Cx`
codemod, precise rooting, heap continuations, global cells, the thread/carrier split): doing parallelism first would
build them twice, and nothing in the redesign has to be undone.

**Calibration [A, E].** Planning figure = itemized base × overrun factor + recovery. **Base** 38–77 weeks. **Factor**
2–4×, a judgement anchored by one quantified retrofit, Racket's places (share-nothing, message-passing), which took at
least 4× their estimate; Julia ("much longer than expected") and OCaml (8¾ years) give no ratio, and CPython reached
"supported" within the window set at its acceptance, after two years of prototyping. **Build** 1.5–6 engineer-years
(1.1–4.8 with the additions); calendar time is this divided by the staffing. **Recovery** after the first supported
release lasts about as long again in calendar time [A] (OCaml about 2 years restoring dropped features, Jane Street 2.5
years adopting, CPython one release reducing its tax) at a quarter to half the build's intensity [E]: 0.4–3
engineer-years. **Total about 2–9 engineer-years** (1.4–7 with the additions). After stage 9 the redesign's own
measured overrun ([K14](#k14)) replaces the borrowed factor. These figures supersede the design study's earlier
4–9 months after stage 9 and 9–18 months from today (reconciled in `followup/parallelism/ANSWER.md`'s editor notes).

### 18.4 Single-thread tax (the `threaded` build with one carrier)

| Mechanism | Measured [M] | After the redesign [E] |
|---|---|---|
| Relaxed atomic heap words, sub-word stores, poll word, locked block pool | same machine code: 0 | 0 |
| Acquire loads of heap references in Rust, release stores of heap values | **Measured again at stage 5's exit, 2026-12-26 ([#647]): the whole `threaded` build with these added, +5.87% [+5.68, +6.03] in cycles on the VM's GBS, and +3.88% [+3.65, +4.02] with one block-copy routine for a captured stack (the bulk row below); without `ctak` and `fibc`, +3.0%.** Before the redesign: +1.9% geomean on today's interpreter over 11 workloads (−0.1% to +3.6%; code-layout noise ±4%; +2.0% with a twelfth, code-layout outlier). Sites converted: `car`, `cdr`, `vector-ref`, cell reads, closure free variables, code ids | interpreter ≈2–5% if the absolute cost per instruction holds on an interpreter assumed ~30% faster; up to ~7% if load latency is exposed (0.53 dependent loads per instruction × 0.54 ns on nboyer, at about 4 ns per instruction); more if global-cell and record-field loads, not yet converted, lengthen the chains; re-measured at the stage-5 exit, where it held. JIT: 0 with address-dependency loads (3–60% with acquire loads) |
| Publication ordering | after every allocation: +0.4% (interpreter). Microbenchmarks show an intermittent 15–55 ns per ordering point after fresh objects are stored into old holders, unexplained and not reproduced in situ (Chez's fenced `set-car!` of fresh pairs: 1.84 ns per iteration [M, Chez]) | 0–1% on heap-valued stores, judging by Chez (fenced-store loops −1.4% to +4.1% [M, Chez]); stage 6 decides the placement |
| Bulk copy and fill | element-wise atomics 3.2–3.3× slower per word | 0, with one word-atomic routine and one fence per range |
| Port and table locks | +0.7 to +3 ns, uncontended | 1–3% on I/O-bound loops, under `threaded` only |
| Interner lock | +0.7 ns (`parking_lot`) to +5.1 ns (`std`) on a 17 ns lookup; Chez's global mutex +50% on `string->symbol` [M, Chez] | ≈ 0, sharded |
| Context held in `thread_local!` | +0.51 ns per access | 0 (`Cx`, `x21`) |
| Locking today's heap (`RwLock`, `Arc` on code objects) | at least +4.1% at one thread (a lower bound); a shared count costs 97 ns at 4 threads and 370–550 ns at 8 | not used |
| **Total** | | **interpreter ≈2–5% (up to ~7%), JIT 0–4% on arm64; ≈ 0 on x86-64; 0 with a non-threaded build** |

Comparisons: Chez threaded against non-threaded +0.8–3.5% over two measurement sets, the +3.5% including interning
[M, Chez]; OCaml 5 3.5%, CPython 3.14 1–8%, Racket 9 up to 6–8% [A].

### 18.5 Footprint and limits under N carriers

Memory has not been measured. CPython's free-threaded build costs +15–20%, only two of its six documented causes being
reference counting; Jane Street saw +10–20% on some OCaml 5 programs [A]. The steady-state footprint is F(L),
unchanged by N, plus:

| Term | Per | Size |
|---|---|---|
| Allocation-buffer waste | carrier | up to one 32 KiB block |
| Block cache, if R14 adds one | carrier | a few blocks, sized by R14's measurement |
| Store buffer | carrier | 256 MiB of address space, committed up to the soft limit, which is divided among carriers (about 1 MiB in all) |
| Mark-stack segments | GC worker or carrier | 4 KiB segments, while marking |
| OS thread stack | carrier | reserved at the explicit size R33 sets (8 MiB, like main), committed to the deepest Rust recursion |
| `Mutator` block | carrier | under 1 KiB, aligned to 128 B |
| Floating garbage | heap | grows with N carriers' allocation between pacing decisions (R32) |
| Deferred code-memory reuse | heap | replaced bodies kept until every carrier passes a quiescent point (C10) |
| Register stack | green thread | unchanged by N (decision 15) |

The native-stack and stack-address-space rows of §17.3 come from this analysis.

### 18.6 Cheap additions (decision 7c; scheduled in §19)

These serve the decided N-ready interfaces. Adopting them is decision 7c, decided 2026-11-01 in part, as stages 0, 2
and 3 acted on it. C6 is built at 4b ([#830]): `NamespaceView`, a view type over `Environment`, by 4b's start
decision 4 on [#782], the one API through which the VM's global path, the import and definition funnels and the hosts
read and write a top-level environment's own bindings, in four groups (lookups, inserts, re-points, stores). C11 is
built at 4e.6 ([#946]): the load splits a code object into its body, `CodeBody`, which the code store holds, and its
constants and link table, which its descriptor holds; the body's name and register maps are `Arc`s, its unit's escaped
bit an `Arc<AtomicBool>` read relaxed, and a compile-time assertion keeps it `Send + Sync`. The dispatch loop reads the
link table through its cache of the running code, about 1.7 instructions more a switch of code on a probe of 12 M
switches [M]. The additions of stages 5, 6, 9 and P stay undecided (owner, 2026-11-02). §19's stages and totals assume
it.

| Addition | Stage | Cost [E] | Saves [E] |
|---|---|---|---|
| Time-to-safepoint metric beside [K16](#k16) (C12) | 0 | 1 day | makes R17 measurable; 0.5 week |
| Per-heap Rust tables behind one wrapper, those reached outside the heap's borrow (a table reached only under it, such as 4c's scope-set table, is a plain `Heap` field; decision 18 on [#782]); loading entries record their thread (C3, C15) | 2 | 1–2 days | 1.5–2.5 weeks |
| Per-carrier collect capability (C2) | 3 | 2–3 days | 1–2 weeks |
| Reserve `fenced_ap`, a quiescence epoch and a handshake word in `Mutator`, and `publication` in `GcAttrs`; assert 128-byte alignment (C1, C10; §14) | 3 | 1–2 days | an ABI break; 0.5–1 week |
| Bulk-range accessors; `HeapSlot::compare_exchange` (C4, C5) | 3, 5d | 3–4 days | 1–2 weeks, and the 3.2× bulk loss |
| A CI check against new `thread_local!` (that part brought forward by [#622]), `static mut` and heap-side `Rc`/`RefCell`/`Cell` (today's `thread_local!` statics allowlisted, each at its crate root), plus `Send`/`Sync` assertions as each type first satisfies them (C9, C11): `InterruptHandle` and `PrimitiveRegistry` at 3, `CodeBody` at 4e, `GreenThread` at 9; `HeapShared: Sync` waits for decision 7; VM-heap payloads need a separate `Send + Sync` payload trait-object type per heap kind, because tree-walker payloads stay `!Send` | 3, 4e, 9 | 1–2 days | 0.5–1 week |
| The memory model of §18.2 | 3 | 1–2 days | R29, 0.5–1 week |
| One read-mostly namespace API (C6) | 4b | 1–2 days | 1–1.5 weeks |
| Tax re-measurement on the new representation, with global-cell and record-field loads added (a run, not a lane; done 2026-12-26) | 5 exit | 2–3 days | §18.4's figure; start condition 3, which holds once a captured stack is copied as one range |
| Publication spike: placements (`dmb ishst` per allocation group; `stlr` on heap-valued stores; `dmb ishst; str`; C1's filtered fence) × shapes (a tight `cons` loop; a tail-building `set-cdr!` loop; fresh objects into an old vector or hashtable, including Chez's `(set-car! old (cons i i))`; bulk ranges), at least 10 launches each; conformance tests for `BarrierKind::None` under `threaded` and a store into an escaped fresh holder; code publication (`desc.entry` as a release store, `isb` before first entry, rule 4 (h)) | 6 | 3–5 days | decides rule 4's mechanism and where (h)'s synchronization happens |
| A seeded multi-carrier simulation lane, generalizing the two-mutator lane (C8) | 9 | 1–2 weeks | 2–3 weeks |
| Stage P's worker loop callable from any thread, keeping its segment stealing (C7) | P | 2–3 days inside P | 0.5–1 week |
| Threaded lanes run on arm64 (C17) | with the first threaded lane | 0 now | bugs that x86-64 hides |

The additions (decision 7c) total about 5–8 engineer-weeks (about 3–7% on top of the redesign as re-summed on 2026-11-28) and save 9–15.5 weeks after the
trigger, a net saving of 1–10 weeks; C8 and C12 pay for themselves under M:1, and loom models wait for decision 14. C1
is the standalone-fence variant of rule 4 (its watermark is sound only if `fenced_ap` advances at a store-store fence);
if stage 6 chooses release stores, C1 is dropped and its word stays unused. Store-side placement is the candidate to
beat on fence count alone: heap-valued stores run about 5 per 1,000 instructions at the median, against 36–258
allocations [M]. Moved out: C13 (`Owned: Send`) to R28 or isolates; C14 (stacks from one reservation) to the
steady-state work, conditional on stage 9's Linux probe; C16 (the three bundled libraries) to R25.

### 18.7 Decision record

**Decision 7 (proposed 2026-10-01, pending owner review): not now.** SRFI 18 ships as M:1 with N-ready interfaces and,
under decision 7c, the additions above; isolates cover share-nothing parallelism. **Start only when all four hold:** (1)
a named workload needs a multicore speedup over shared mutable data that isolates cannot give; (2) stages 0–9 and SRFI
18 on M:1 have shipped, with the matrix rows for switches, cross-thread continuations and terminate green on both
backends and the simulation lane green; (3) the stage-5 tax re-measurement is within 5% geomean on the GBS (cycles, with
confidence intervals); (4) the planning figure, re-estimated after stage 9, is available.

**Gates of the first step** (the threaded build with one carrier, every lane byte-identical): time within 5% geomean on
the GBS (cycles, with confidence intervals); committed bytes at the end of each steady-state probe's window within 5%
of the default build, geomean; the per-carrier footprint increment measured and stated. Making it run is row R12's
"run the feature and fix what breaks", 1–3 weeks [E].

**A cheaper first step: the token.** N carriers share one mutator token; blocking I/O and FFI calls run in safe regions,
and one carrier runs Scheme at a time. The handover is a mutex release and acquire, which orders every heap word, so
there are no atomic heap words and no publication ordering; under the hand-off mutex the heap's `InterruptCell.mutator`
(§12) is re-pointed to the new holder's `Mutator`, so Ctrl-C and profiler posts reach the carrier running Scheme, not a
parked one. Rust-side state reached from safe regions (port buffers, the `PortTable`, the per-heap tables) still takes
C3's wrapper locks. It costs 9.5–15.5 weeks [E] (19–62 with the factor), counted inside the totals (safe regions,
carrier pool and handoff, locks, `Send` machine state, `exit` and interrupts from a non-main carrier, carrier stacks,
simulation and TSan lanes, handoff latency; breakdown in `followup/parallelism/ANSWER.md`), and needs stages 0–9, the
SRFI 18 row (with the helper pool) and C8.

**Path after the trigger**, each step shipping alone: (1) the token, optional; (2) the threaded build with one carrier,
with its gates; (3) the token released for VM heaps, after the simulation lane covers N carriers, with TSan and arm64
lanes; (4) scaling: carriers as GC workers, parallel minors, contention fixes. **Open until then:** decisions 7a and 7b
(§2). **Stop rules:** a first-step gate still above 5% after re-placing fences and loads → keep two builds and do not
release the token for parallel mutation; a step overrunning its re-estimate twofold → stop at the last step shipped.

**Testing order.** Every lane stays byte-identical on the threaded build with one carrier; several carriers are tested
first as a seeded simulation on one OS thread (protocols, not reordering), then under loom (once decision 14 allows),
ThreadSanitizer (nightly, blind to standalone fences) and arm64 lanes.

**Risks** (owner-facing, from `followup/parallelism/ANSWER.md` Part 1):
- **Deterministic lanes.** Real threads are not byte-identical, so lanes stay byte-identical only with one carrier, and
  the seeded simulation of several carriers checks protocols but cannot see reordering.
- **Dynamic-state transfers.** Cross-thread continuations and `thread-terminate!` inside `dynamic-wind` sit where this
  codebase's defects have clustered ([#157]–[#163]).
- **Embedding and the ecosystem.** Host primitives and payloads become `Send + Sync`, host threads attach as carriers,
  and three bundled libraries keep shared mutable state (SRFI 128's comparator registry, SRFI 27's default random
  source, the R6RS hashtables' table of immutable copies).
- **The native stack.** Rust recursion aborts the process at about 980 nested `let`s with an 8 MiB stack and about 240
  with 2 MiB [M]; carriers need an explicit stack size and the recursion a depth guard (R33, [#617]).
- **A long-lived second build.** Erlang kept two for 12 years; GHC has kept two for about 20.

**Part II, the plan (§19–§22).**

## 19. Stages

**Rules for every stage.**
- A GitHub issue first, filed when the stage starts and carrying the work-item detail: scope, files, numeric
  acceptance and effort (§22). The PR closes it, and this list keeps one line per stage. A defect gets its own issue
  with symptom and repro; the present-day ones are filed and listed in the Issues column.
- `docs/GC_DESIGN.md` is rewritten by each stage to describe the collector as it now stands. Every other repository
  document whose rule a stage supersedes is updated by that stage (listed below the table), and each new test lane
  is added to `docs/TEST_ORGANIZATION.md` when it is created. A stage that changes the contract changes §3–§18 here.
- Behaviour changes are scored against chibi and Gauche (and Gambit for thread semantics) and recorded in
  `DIVERGENCES.tsv`.
- Each semantic change is **its own PR**, never folded into a representation step: port identity ([#608]),
  canonical record types (4g), the main stack's cap and `&stack-exhausted` (4d), a list located by its head identifier
  ([#792], 4c; diagnostics only), the heap limit and `&heap-exhausted` (5e), deep-bound `parameterize`, flonum `eq?` and
  flonum-keyed ephemerons, a symbol's name hash, variant C.
- **No stage removes a safety property before its replacement has landed**: `Rc` code liveness stays until traced
  code liveness (4e); nested-loop deferral stays until the weak continuation tables are gone (gone at 4e.5, [#945]; the
VM's stub-lent load loops opened at 4e.8b, [#948]); dead-slot clearing
  stays for good.
- **No stage moves a collection point before the detectors that would see its failure are in CI.** Stage 1's byte
  trigger waits for [#621] and its release `gc-check` lane; stage 2 opens loading points A, B and D only once every
  loading-path entry on [#622]'s list is rooted, guarded on its data or held in the machine; and 4e lets the loops a
  stub frame's own load instruction starts collect only once every `apply_proc` and `across_reentry` entry on that list stays deferred or holds
  its values in the machine (§11.3).
- Embedding-API changes follow [#601]'s deprecation convention (`docs/README.md`, "Changing the embedding API"), with
  `scripts/check_embedding_features.sh` green at each step, at the stages §11.5 names: 2, 3, 4b, 5e and 5g.
- **In stage 4, each PR runs the lanes it can move** (decision 23 on [#782], from [#774]): a PR that changes what is
  allocated or charged runs `scripts/run_larceny_gc_stress.sh` on the release `gc-check` build, both backends, and
  re-pins in the same PR only the rows that fell, never `flonum`'s tally from a Mac run ([#634]); a PR whose files lie
  outside `gc-zeal.yml`'s path filter runs `scripts/run_gc_zeal.sh` locally on that build, or widens the filter; and a
  sub-stage's PR runs with `--row` the steady-state rows it can move, since CI runs 7 per PR.
- **Every stage ships measured value or stays neutral within its gate.** No geomean regression above 1% unless the
  stage declares a budget; regressions and gains under 2% are judged in instructions or cycles with confidence
  intervals (§16). **No stage turns a green steady-state clause red** without the owner ([K17](#k17)).

Effort is from DESIGN Appendix D except where a row says otherwise; "Value on its own" is what the stage delivers if
the plan stops after it.

| # | Stage | Effort [I] | Limits and steady state | Threading readiness (§18.6 additions) | Gate | Value on its own | Issues |
|---|---|---|---|---|---|---|---|
| now | Ahead of the stages: two present-day defects | about 1–2, outside the totals | keyword aliases deduplicated by target; a Rust-recursion depth guard in the expander, compiler and printer (part of cost row R33, §18.3) | — | `symbols` flat across top-level `guard` forms; 1,000 nested `let`s run on both backends and deeper nesting raises a catchable error | two defects fixed independently of the redesign | [#611], [#617] |
| now | Ahead of the stages: detection on today's collector (§16): stale references panic in the check build, which the release GC lane runs; re-entries into the evaluator under clippy; every traced field named and tested with a sentinel; the deferral protocol and the no-collection windows asserted; `DEAD_SLOT` for retired registers and a zeal lane; more programs under stress | about 2–3, outside the totals | — | — | each detector's positive control fails when the detector is removed; no false positive on either backend; every stress run asserts that it collected | the next premature collection panics where it happens instead of reading as a legal value, so stages 1, 2 and 4e, which move collection points, run with detectors watching | [#621], [#622], [#623], [#624], [#625], [#626] |
| 0 | Ground truth: a `gc` mode for the benchmark runner, the GBS with `large-live`, the pause/MMU log, [K16](#k16)'s counters, the `gc-census` feature, the vendored probes; the measurement table and the off-heap holder inventory on the tracking issue (§22); the rebinding suite file with its `DIVERGENCES.tsv` rows | 3–4 | the steady-state lane and its portable runner; `resident-bytes` and `cpu-us`; the MMU ring buffer; the `def-getter` hygiene maker; the lane's resident-size form and the SS4 gate (SD1) | time-to-safepoint metric (addition C12) | the measurement table's baselines reproduced within their confidence intervals; no behaviour change; every steady-state row runs (red rows capped) | every later claim becomes measurable | [#647] (tracking), [#648], [#649], [#650], [#651], [#652], [#603]; drift: comment on [#597] |
| 1 | Quick wins on today's collector: byte trigger, `(gc)` collects at its call, `EMFILE` collect-and-retry with descriptor pressure, the unread provenance stores deleted | 4–5 | SS1, SS2 and SS5 at forced majors (SD1); environment-specifier namespaces charged as external bytes; expansion chains of shared links, each owned by one form's expansion ([#612]; interned per document at 4c); `(gc-stats)` shows each limit beside its use | — | trigger blindness and descriptor exhaustion fixed; reclamation proofs non-vacuous; GBS ±1% | the measured blow-ups fixed now; `(gc)`'s timing independent of the poll | [#606], [#607], [#612] (part), [#615] (part), [#643] |
| 2 | Root and boundary contract: slot visitor and the `Trace` derive for off-heap structures (§14), `CallFrame.closure` as a value, `Owned` and environment handles on the public paths that yield a value or environment, `backend()` and `evaluator()` documented as the raw layer (§11.5), heap teardown, top-level `import` and `define-library` recognized by binding, rooted loading | 6–8 (Appendix D's 5–7, plus about 1 for the derive) | `define-library` forms reach a collection point; teardown returns each dropped interpreter's memory | per-heap Rust tables behind one wrapper; loading entries record their thread (additions C3, C15) | embedder use-after-free (returned values, global reads, host environments) and teardown leak fixed; the VM evaluates in the environment it is given; no hand-written off-heap trace left; library bodies loaded through `import` collect; GBS ±1% | embedding is sound; library bodies collect; no leak; a new field cannot go untraced silently | [#604], [#605], [#610], [#614] (part), [#620] |
| 3 | `Mutator`, the collect capability, `Cx` and the store funnel; `#![forbid(unsafe_code)]` in the safe crates (§11.3); polls at frame entry; `InterruptHandle`; `Interpreter::call` and host primitives | 10–13 | the `CoreExpr` literal pool scoped to one compilation; the embedders' external-bytes accounter | per-carrier collect capability (addition C2); reserved `Mutator` words, `GcAttrs.publication`, 128-byte alignment (C1, C10); bulk-range accessors (C4); the CI check and the first `Send`/`Sync` assertions (C9, C11); the memory model; the `threaded` feature with accessor bodies only, linted by `--all-features` clippy | ABI, compile-fail doctest, interrupt and embedding tests on both backends; `ephemerons.rs`'s three [#423] tests (§9.5); geomean ≥ 0% in instructions | the JIT ABI object exists; who may collect is a type; hosts can call Scheme and register primitives soundly; Ctrl-C stops a tight loop | — |
| 4a | Ports: one object per port over a per-heap `PortTable`, and the `FinalRegistry`, whose drain finalizes a dead file port after the collection ([#785]); exit flushes through a per-thread registry of the tables ([#786]). Canonical record types are 4g's (decision 1 on [#782]) | 4–5; re-estimated 2026-11-26 at 5–6.5, the figure the Totals count (ruling 9 on [#782]) | the `PortTable` registry prunes dropped heaps; the loader retries after `EMFILE` | — | `(eq? (current-output-port) (current-output-port))` ⇒ `#t`; `a_dropped_output_port_is_written_out_by_the_collection_that_finds_it`, `dropped_ports_do_not_run_out_of_descriptors` and `a_dropped_interpreter_writes_out_the_file_ports_it_left_open`, green before 4a and kept green through it, and the new `one_port_one_object` and `exit_flushes_every_interpreter`, on both backends; [#618]'s repro (two interpreters on one OS thread keep separate current ports) on both backends; I/O workloads ±1%, the `io` set with its two current-port fallback probes, `display-fallback` and `parameterize-port` (decision 6 on [#782]) | port semantics match the oracles; no primitive calls back for `parameterize` | [#783], [#618], [#608], [#784], [#785], [#786], [#817], [#818] |
| 4b | Global cells and binding records (variant R), with [#613]'s indexed lookup ([#822], landed) as its first item; the embedding API's 4b step (§11.5), in two parts as 4b's start decisions 6 and 7 on [#782] set it: before the records, the promise line (4b.3, [#831]) drew [#601]'s promise and deprecated `Environment::with_parent` and the public `hold_environment` of an arbitrary environment, and with it, amending the owner decision of 2026-10-21 on [#707], `Interpreter::heap()` was deprecated for typed replacements, and the loader keeps its borrowed `&SharedHeap` as workspace-internal; after the link tables, S1 (4b.12, [#839]) gave `Backend` handle methods as provided defaults, its old ones deprecated for callers and required of implementors until 5e, and deprecated `Interpreter::global_env` and `raw_environment`. The records (4b.6, [#834]) are built on (a′), records and cells as pairs in the pair arena (§11.6). Until 5e deletes the heap's `RefCell`, each namespace access takes the heap's borrow, the tree-walker's residual cost budgeted on [#782] (the owner's ruling of 2026-11-06 on [#834]), its cycles raised from +2.2% to +2.6% cumulative with 4b.8's kind (the owner's ruling of 2026-11-07 on [#852]), and the figures raised to +1.4% instructions and +2.8% cycles cumulative for 4b.9, against `791b7c5a` until 5e, with a PR whose own aligned tree-walker A/B against its parent clears 0 upward in instructions held until its cost is stated and accepted (the owner's ruling of 2026-11-08 on [#836]'s question 5, option (d): the tree-walker may be slower, never at the price of a soundness requirement), figures that stand, for now, for runs with the `Malloc…` variables out of their environment, with the tree-walker's optimization round [#883] to follow (the owner's ruling of 2026-11-17 on [#837]'s Q3, option (a)); until 4b.9's link tables, an own global read takes the record's hop, budgeted on [#782] until 4b.9 (the owner's ruling of 2026-11-06, [#834]'s question 3), and an imported read takes it in place of its `FORWARDED` hop: on 4b.1's global-read probe the VM reads either in 98 instructions, against 86 own and 137 imported before the records, and the tree-walker an own read in about 261 and an imported one in about 273, against 254 and 320, while its probe loop costs about 101 instructions an iteration more (16,019 against 15,919) [P, [#834]] | 14–21, re-based at 4b's exit with what it took (R4 on [#782]): its twelve items as re-estimated, 4b.9 at 5–7 and [#837]'s second PR at 10.5–13.5 days. Decision 22's checkpoint, read after 4d for 4b and 4d together, reads 4b against 6–9 (Q-4b-1 on [#782], the owner's ruling of 2026-11-26), the figure decision 22 re-based it to from 3–4: the raw layer, about 1–1.5, and [#613]'s index were in no row | namespaces own records and cells, placeholders weak; a variable alias stops being a name (early binding's: met at 4b.10's first PR, [#837], which links the record and mints nothing; relinking's: met at [#837]'s second PR, which installs no alias, a keyword's included); introduced definitions strong with an indexed lookup; environment-specifier namespaces die with their specifier or last unit; redefined libraries released | one read-mostly namespace API (addition C6) | the rebinding tests and decision 3's rows answer as today; `scripts/check_embedding_features.sh` green at each step of [#601]'s convention; the global path neutral or better than `frame_globals` in instructions with confidence intervals, base/branch/base over at least 10 rounds: the GBS against `main` (`nboyer` among it), `fib` through `--set twins`, and a `tak` workload of at least 1 s, read cumulatively at each merge against `40752ee3`, the base of 4b.9's stack (the owner's ruling of 2026-11-08 on [#836]'s question 7), where a move in cycles alone is outside the gate and reported with an aligned check (the owner's ruling of 2026-11-16 on [#836]'s question 12); each A/B also reports libload's `deferral-max-bytes`, and 4b's exit check re-measures [K16](#k16) on all its lanes (decision 10 on [#782]). **Accepted at the exit** (Q-4b-2 on [#782], the owner's ruling of 2026-11-26): since [#850] a collection marks the record and the cell of every live binding, about 84 instructions a pair and 116,000 for the standard libraries, so four collection-heavy probes read past 1% against 4a's base (`vectors-500` +3.67% on the VM and +2.22% on the tree-walker, `io-string` +1.43%, `ctakdeep` +1.32%) while the VM's geomean reads −3.51%; it is the cost of the records' home until sticky marks let a collection skip old records (stage 7), and [#895] stays open for it | no `Rc` clone or `FORWARDED` hop on the global path, and no environment held by closures; the heap's `RefCell` borrow stays on each namespace access, shared for a read and mutable for a store or a define, with the shadow latch's read under it, until 5e deletes the `RefCell` (the owner's ruling of 2026-11-03 on [#782], restating "no … `RefCell` borrow") | [#613] (closed by [#822]), [#614] (its remainder, closed by [#878]), [#823] (its own PR before the link tables, closed by [#848]) |
| 4c | Identifiers as ids, inline provenance | 3–5; re-estimated 2026-11-26 at 5–7.5, the figure the Totals count (ruling 9 on [#782]) | document-owned location tables compacted while streaming; a weak scope-set table that reports which expansion scopes live identifiers carry | — | hygiene matrix 139/139; **memory** (decision 9 on [#782], the owner's ruling of 2026-11-26): at [#793] the point-C probe, `libload-point-c`, peaks at no more than 300 MiB of footprint on the VM (about 530 MiB before 4c), the tree-walker's peak is reported, the default libload peaks no higher than before 4c, and the probe still asserts that its load defers (**missed** at [#793]: 344.8–345.8 MiB on the VM, from about 524 MiB, with provenance down from about 254 to 64 MiB and about 5.7 MiB live after the load's collection; carried at 300 MiB to stage 5's exit gates, judged there or at the PR that ends point C's deferral, whichever comes first, by the owner's ruling of 2026-11-28 on [#782]); this replaces "libload `malloc` peak ≤ 450 MiB", which has been met since stage 2 and measures nothing 4c does; **load CPU** (decision 15, the same ruling): libload at least 10% fewer instructions and `macroprog` at least 5% fewer on the VM, as the sum of 4c's per-PR A/Bs against `main` before [#788] (23.563 G and 14.297 G), reported against DESIGN's −15%, with `tw-libload` beside it; caret tests | the largest load-memory cost removed; syntax becomes `Drop`-free | [#612] (part); [#787], [#788], [#789], [#790], [#791], [#792], [#793], [#794] |
| 4d | Frames and stacks; the `return_into` choke point for every write into a suspended frame (§11.1; it lowers the watermark from stage 7); the two places where today's VM keeps words outside any frame's window, `finish_wind_step` and `scratch_return_reg` (§11.1, invariant 1); the stack cap and its knob | 4–5; itemized 6.5–8.5, or 8–10 with work its items do not carry yet (decision 22 on [#782]). Its plan's nine items sum to 8.5–13 ([#782], 2026-11-22), and 4d counts that sum, as built: Q8, which of the ranges the row takes, was closed as moot by record on 2026-11-28, the owner free to reopen it (ruling 9 on [#782]), since decision 22's checkpoint fired under either reading and `return_into` had merged. They were built in 13 PRs from 2026-11-22 to 2026-11-26, with two follow-ups for the owner's rulings of 2026-11-26 ([#714]'s Q-4d3-1 and [#929]) | B detected; the main-stack default min(8 GiB, 25%·B), fitted under `RLIMIT_AS` (tested on the Linux CI leg, and its fitting logic on both legs under an injected limit, §17.3); register-stack pages returned after 2 observations, and a committed-stack-bytes key beside the cap that reads them, since the steady-state clauses read committed plus external bytes and only `resident-bytes` sees the pages | — | `control_flow_matrix.rs` 64/64 and `escape_from_primitive.rs` on both backends; raise-site tests; `finished_forms_release_code.rs` 12/12; 10 M-deep recursion, its pages given back after two observations, read through that key; the call path at least neutral in instructions; map memory measured on libload | a JIT-ready stack, without changing the interpreter protocol or code lifetime | [#714], [#901], [#903], [#904], [#905], [#906], [#907], [#908], [#909], [#910], [#929] |
| 4e | Continuations as heap objects; traced code liveness; the environment family's loads as `BuiltinStep::LoadLibrary`, rooted through the registry entry, the step that decision 10 on [#782] names as the owner of their deferral window (reported on [#647], outside [K16](#k16)), its reach decided when 4e starts, and its form internal to the built-ins, with the public `Step` frozen at four cases (Q2 on [#782], the owner's ruling of 2026-11-28); the re-entry audit (§11.3), after which a loop a stub frame's own load instruction starts may collect (Q3, the same ruling) | 5–7; re-estimated 2026-11-26 at 9.5–12, the figure the Totals count (ruling 9 on [#782]) | VM captures are heap bytes; the VM's continuation plateau went at stage 1 ([#606]) | `CodeBody: Send + Sync` asserted (addition C11), as built at 4e.6 ([#946]): the link table's `Cell`s and `Rc`s (`CodeObject.links: Rc<LinkTable>`: its `entries`, `Cell<TaggedValue>` words, its `namespace`, an `Rc<Environment>`, and its `compiled_in`) left the body for 4e's descriptors; the unit's escaped bit stayed in it, as `Escaped(Arc<AtomicBool>)` read and written with relaxed ordering (an `Rc<Cell<bool>>` until 4e.6, which 4e.3 put in the body in place of `live_closures: Cell<u32>`, [#943]); and the name (`CodeBody.name: Option<Arc<str>>`) and the register maps' shared table (`RegisterMaps.maps: Arc<[u64]>`) are `Arc`s; 4b's link tables already took the `global_cache` `Cell`s ([#867]) and the names the 24 instruction variants carried, which carry a link index | the matrix; `finished_forms_release_code.rs` 12/12, its three 2,000-form tests releasing each form's code with no collection, asserted outside the stress and zeal lanes; the capture targets of 4e.1 ([#941]), guards against regression rather than improvement targets, each probe judged per operation against a twin pinned beside it, base/branch/base over at least 10 rounds: instructions fail only when a probe's 95% interval lies wholly above 1.02, or the capture set's geomean's wholly above 1.01; charged bytes never above the basis and identical run to run, with an exact `patina-vm` test of the charge formula; retention gated on live bytes per kept capture; cycles and footprint reported, footprint failing only past 2× the basis's highest run (its lowest in the ruling of 2026-11-28, moved by the owner's ruling of 2026-11-29 on [#941]); the basis `main` at 4e.1's merge, before stack D (the owner's ruling of 2026-11-28 on [#782]); a nested driver-level loop churn probe collects during the loop with a bounded heap (`nested-churn`, a library body allocating 2 M vectors loaded through `environment`, in the GBS `probes` set and the steady lane: at 4e.8b ([#948]) the VM from 1 collection and a 304 MB window to 36 collections and a 178 KiB window, peak footprint 313 → 15 MB; the tree-walker's load deferred for good by the owner's ruling of 2026-12-01) | code release no longer depends on sweep; the VM's load at a built-in's call collects with a lent driver (4e.8b, [#948]), and every other nested loop, and the tree-walker's load, stay deferred | — |
| 4f | Tree-walker host payloads: the `HostPayloadTable`, built once, here (decision 26 on [#782]), with `FinalKind::HostPayload` on [#785]'s registry; tree-walker closures and continuations as host payloads; environment-specifier namespaces move into it here ([#992], moved at 4f.7 on Q1 (a), the owner's ruling of 2026-12-04 on [#782]; (c) would have left them to 5c) | 2–3; re-estimated 2026-11-26 at 4–7.5 (ruling 9 on [#782]); re-based at 4f's exit at its items' estimate, 6.5–9.5 (what it took was not measured in engineer-weeks; it is reported as days and PRs below), the figure the Totals count (Q2 (b), the owner's ruling of 2026-12-04 on [#782]): its nine items as estimated when it started on 2026-12-02 (33–47 days), past 4–7.5 by the scope the re-estimate did not itemize, 4f.4's allocation-free creation and 4f.7's specifier move, and by ruling 6's repairs and tests in 4f.6. They were built in nine PRs ([#995], [#996], [#997], [#999], [#1000], [#1001], [#1004], [#1006], [#1007]) from 2026-12-02 to 2026-12-04, beside [#1002]'s declaration of its `(gc-stats)` keys, one of them a follow-up for two defects ([#1003], [#1005]), and 4f.9's documents PR | a tree-walker environment charged to the trigger only when a registered host payload captures it, and counted in L while it lives once captured (reading A, ruling 6 on [#782], 2026-11-28): frames exact, temporaries included, with 208 B of links per level counted at mark, as payload bytes reported as `host-frame-bytes` until 5c, or 5e at the latest, moves them to `external-bytes` (§11.4); a specifier a host builds over a raw frame (`Cx::alloc_environment_specifier`, [#835]), a registered host payload since 4f.7 ([#992]), charges its frame at its maker as a capture does: the one exception 4f.7 left, closed by [#1003] and pinned by `heap::gc::tests::a_raw_frame_specifiers_frame_is_charged_once_and_counted_at_mark` | — | tree-walker lanes; no environment-driven collection on `(fib 25)`, which already holds (0 collections on both backends at `86baed1b` [P]) and stays as a regression guard, with `host-frame-bytes` 0; a wide-frame closure churn bounded, and a frame shared by ten closures charged once ([#637]'s remainder); ruling 6's tests: a frame no payload has captured charges nothing, a 1,000-deep recursion with a `let` per level capturing at the bottom is charged every level, 2,000 captures at the bottom of a 100,000-deep recursion collect at most a handful of times with and without a `let` per level, and a second capture's tail stays in L after the first dies; the `tw` set gains closure-dense, `let`-dense and capturing rows, and the GBS `tw` set a row that recurses deeply with closures and then allocates, before the stage-4 exit baseline is taken | no tree-walker closure, continuation or frame is freed by a sweep's drop, except a frame a macro holds (its body's `definition_env` and `foreign_expansions`), the one exception until 4g (Q1 (a), the owner's ruling of 2026-12-04 on [#782]), closed at 4g.8, which moved the body into the table, where it drops in the drain ([#1026]), and a frame a payload has captured is charged once and counted in L while it lives; from 5e nothing is dropped at a sweep, judged at stage 5's exit on [K9](#k9)'s census of the tree-walker's `tw` set, as a structural claim (decision 25 on [#782]) | [#637] (its remainder, met at 4f.6); [#986], [#987], [#988], [#989], [#990], [#991], [#992], [#993], [#994]; [#1003], [#1005] |
| 4g | Inline payloads; canonical record types in the records item: a canonical `%record-type-of` first, its own semantic PR with a suite row, then `eq?`, `eqv?`, the identity hash and `equal?` comparing words, and the VM's inline `eq?` borrowing no heap (decision 1 on [#782]); the quasiquote constructors' fresh primitive per compilation stays a deferral, since no program can observe it | 2–3; re-estimated 2026-11-26 at 4.5–6.5 (ruling 9 on [#782]); re-based at 4g's exit to about 4.5–7.5, the figure the Totals count (the owner's ruling of 2026-12-05 on [#782], asked at its exit, [4g's exit check]). Its items were estimated at 21.5–35 days (4.3–7 weeks) when it started on 2026-12-04, whose top passes 4.5–6.5 by about a week with the core items already spent; what it took was not measured in engineer-weeks. They were built in twelve PRs ([#1030] to [#1042]) on 2026-12-04 and 2026-12-05, after its core items' two ([#938], [#939]) on 2026-11-26: days and PRs, not engineer-weeks | — | — | per-kind census; each `SHARED_PAYLOADS` entry gone with the sub-stage that takes it out: `Port.0` at 4a ([#785], gone); `VmClosure.globals` at 4b (gone, 4b.9's seventh PR); `Identifier.name` at 4c ([#790], gone); `Continuation.k` at 4f.3 ([#988], gone); `Procedure.0`'s `CpsLambda` arm at 4f.5 ([#990], gone: `Procedure.0` stays for its `Primitive` arm); `EnvironmentSpecifier.env` at 4f.7 ([#992], gone, on Q1 (a), the owner's ruling of 2026-12-04 on [#782]); `Library.0`, with the never-allocated variant, `Parameter.values` and `MutableCell.0` among its core items at the stage's start ([#930], gone); `Ephemeron.0` at 4g.1 ([#1019], gone); `PromptTag.0` at 4g.2 ([#1020], gone); `Promise.0` at 4g.3 ([#1021], gone); `Record.record_type` at 4g.4 ([#1022], gone); `RecordType.0` at 4g.5 ([#1023], gone); `Record.fields` at 4g.6 ([#1024], gone); `Macro.body` and `Macro.relinks` (a macro's carried relinks, two spellings each, [#837]) at 4g.8 ([#1026], gone, into the macro's host payload). Judged last: after stage 4 the list holds only `Symbol.0` and the primitives' `Procedure.0`, both 5c's, and `VmCode.links`, the unit's link table, which stage 5 takes out. The gate is structural (Q1 (a), the owner's ruling of 2026-12-04 on [#782]): `Interior` deleted (4g.6, [#1024]); `SHARED_PAYLOADS` holding only those three; the VM's shared-payload share of allocations on the GBS at or below 0.05%; `DROP_PAYLOADS`, a list in `reentry_lint_control.rs` whose test holds it to the compiler's `needs_drop`, naming each payload field that still needs `Drop` with its stage-5 owner; both `Drop` shares, the VM's and the tree-walker's, reported without a threshold; the baseline the census of 2026-11-26 at `c3ae4ecc` ([#931]). Met at 4g.9 ([#1027]), measured at `5c0af4f8` against that baseline: the VM's shared share 0.013%, from 1.154%; `DROP_PAYLOADS` 17 fields, 5c's and 5d's; the VM's `Drop` share 34.6% by objects and 44.0% by slots, from 33.6% and 43.0%, a rise from outside 4g (a VM continuation owns its words since 4e, 1.02 points, and `VmCode` came in at 4e.2); the tree-walker's, on the baseline's 8 `tw` workloads, 0.09% by objects and 6.8% by slots, from 12.2% and 19.0%, its shared share 0.07% from 12.2%, its closures having left `Procedure` at 4f | the heap is ready to move into blocks | [#930]; [#1019], [#1020], [#1021], [#1022], [#1023], [#1024], [#1025], [#1026], [#1027]; [#957], [#1018] |
| — | Stage-4 exit | ≤ 1, not in the totals | — | — | the exit check posts on [#647] in 4d's format with every [K9](#k9) input (decision 25 on [#782], ruled 2026-11-28): two commits, B0 = `86baed1b` for the stage measured whole and H4, the exit commit after the last 4e–4g PR and before any stage-5 PR, K9's baseline, the whole-stage A/B building both under one SDK; both archived with a manifest (the binaries, `lib/`, `Cargo.toml`, and the build's commands, toolchain, SDK and sha256s), in a durable local directory outside the repository, with no GitHub Release while the project is in alpha (the owner's ruling of 2026-12-05 on [#782]), H4 recorded on [#647] by its commit and the manifest's sha256s and tagged only if the owner asks; deterministic counters lead, and peak RSS, footprint and resident size are posted per GBS workload as every run's value over at least 10 runs; K9's `Drop` gate read on the VM's GBS share, slots counted, with the tree-walker's `tw` share posted beside it. At stage 5's exit H4 is rebuilt under the SDK stage 5's head links against and checked against the archive by an interleaved instruction A/A of at least 5 rounds; then K9 is judged base/branch/base over at least 10 rounds against the rebuilt H4 | stage 5 is judged against what it replaces | [#647] |
| 5 | The new heap, non-moving and whole-heap, kind by kind: 5a the `patina-gc` crate, spaces, `MarkRegion`, `NullGc`, verifier, Miri, the weak contract and its conformance suite (its items landed by 2026-12-18, [#1053]; `MarkRegion` drives every collection since 5a.12c, over the arenas as a foreign space; its exit check on [#647] was posted on 2026-12-18); 5b pairs (landed by 2026-12-19, [#1054]: every pair a 16 B granule of the small-object space, swept lazily, its arena deleted, with the check builds' poisoning sweep, quarantine and granule stamps in place of [#621]'s pair checks; its exit check is on [#647]); 5c procedures and fixed-size kinds (landed by 2026-12-23, [#1055], its identity hash, 5c.7, last: 22 of the object arena's 29 kinds in the blocks, code, symbols, cells, records and record types in the non-moving space, the symbol table weak, introduced definitions reclaimed; its exit check is on [#647]; the tree-walker's captured frames moved from `committed-bytes` to `external-bytes` there, by 5c.11, `host-frame-bytes` keeping its name, §11.4); 5d vectors, strings, bytevectors, bignums, records, values and 4e's continuation objects, the LOS (landed by 2026-12-24, [#1056]: the LOS at 5d.1, vectors at 5d.2, strings and bytevectors at 5d.3, bignums and ratnums at 5d.4, records and values at 5d.5, continuations at 5d.6, `HeapSlot::compare_exchange` at 5d.7; no kind a program can make is left in the object arena; its exit check is on [#647]); 5e the old heap's end ([#1057]; its exit check is on [#647]): the arenas and the old collector deleted (5e.1), the heap's `RefCell` (5e.2) and its arena-shaped statistics (5e.3), pacing at the refill with a bound on how long a posted collection waits while a recursion returns (5e.4, [#1205]), the sweep after the pause and empty blocks returned (5e.5, [#616]), the idle trim (5e.6), `max_heap` (5e.7), collect-and-retry (5e.8), `&heap-exhausted` (5e.9) and the plain `eval_*` names answering handles (5e.10); 5f inline flonum operations, then the final tag map and self-tagged flonums ([#1058]; its exit check is on [#647]); 5g limits ([#1059], the next row); [the stage's exit check](https://github.com/avalonalex/patina/issues/647#issuecomment-8103641584) was posted on 2026-12-26; planned in [#1052], one issue per sub-stage ([#1053]–[#1059]) | about 54–86 [I], re-based on 2026-12-06 on the sub-stage item tables of [#1052], where this row gave 16–21 (T2-3 (a)); the tables sum to about 57–90 with the steady-state and 7c items this table counts elsewhere; a sub-stage past 1.5× its own figure is re-planned | 5a: the `def-getter` maker under zeal-major; 5c: the weak symbol table, name hash and old allocation (SD2), the NMS as mark-region with hole reuse, introduced definitions reclaimed, cells no longer a root region; 5e: the heap ceiling and its `RLIMIT_AS` fitting, idle trim at prompts, `notify_idle` and empty-buffer reads, per-block decommit, boost decay, SS3's counters and the phase-change clause, `memory-budget`; the nightly soak from 5 | `HeapSlot::compare_exchange` (addition C5, 5d); the tax re-measurement at the exit | lanes byte-identical per sub-stage; `large_request_after_garbage` on both backends; exit: [K9](#k9) and [K17](#k17); point C (decision 9's gate, carried from 4c by the owner's ruling of 2026-11-28 on [#782]): `libload-point-c` peaks at no more than 300 MiB of footprint on the VM, judged at stage 5's exit or at the PR that ends point C's deferral ([#826], or decision 17's `ExpansionContext`), whichever comes first, with `deferral-max-bytes`, `document-bytes`, `live-bytes` + `external-bytes` and `committed-bytes` + `external-bytes` reported beside it, since macOS footprint does not count pages a large `realloc` moved until something touches them (the same heap read 161, 303 or 345 MiB at 4c's exit); once the deferral ends the probe retires, and the bare and `eval`'d loads are gated on the default libload's ceiling; `large-live` reported against §9.10's budgets; 5f: [K6](#k6) | the representation win: about 2× fewer bytes, bump allocation, pauses proportional to live data, memory returned | [#1052]; [#609], [#616], [#1205] |
| 5g | Limits (after 5e, independent of 5f) | 3–4 (§17.3; the process budget's week is this file's estimate) | external bytes in `max_heap` (done at 5e.7); the whole-limit request check (done at 5e.8); the condition payload and the handler-room test (5g.3); the `NoGcScope` pre-entry check (5g.6); the limits lane. Left out on 2026-12-26: the soft target ([#1379]), the process budget ([#1376]) and the near-limit and memory-pressure hooks ([#1377]); not built, by measurement: the maximal major and the progress guard ([#1059]). [Its exit check](https://github.com/avalonalex/patina/issues/647#issuecomment-8103575532), 2026-12-26 | — | the limits lane green, outside the byte-identical lanes; [K19](#k19) | a program that grows gets a catchable condition naming what grew, instead of exhausting the machine | [#1059] |
| C | **Put off on 2026-12-28** ([#1483]). *As planned:* Variant C (decision 2; after stage 5 and before the JIT track's first merged stage; its own PR; decision 3 settled first): the records' indirection, the shadow bitsets and `mark_if_*` deleted, but for what sets the word `redefined` (§11.6); per-binding guards on `cell.value == expected` for `CallPrimitive`, the inline operations and `JumpUnlessCellHolds`; JIT globals one load under `WATCHED` | about 2–3 (this file's estimate), outside the totals | — | — | the six define-after-use tests flip, with oracle-scored `DIVERGENCES.tsv` rows; `vm_callprimitive.rs`'s two set-after-use tests stay green; `run_suite_oracles.sh` green; ≤ 1% in instructions | one-load JIT globals; guards that recover when a program restores a procedure | filed when it starts |
| 6 | **Replaced on 2026-12-26** by the JIT plan's probe and trial, which freeze nothing (D6 (b) of [`JIT_PRD.md`](JIT_PRD.md), the owner's decision on [#1397]). The probe ran that day: [K7](#k7) and [K11](#k11) stay quiet, [K6](#k6) passed on arm64 and missed on x86-64, where the owner kept the flonums as they are, and the four facts hold (`JITModule`'s by its source); landing pads must stay off. Where this file says that stage 6 decides, builds or freezes something, the JIT plan's [§7.4](JIT_PRD.md#74-what-gc-stage-6-was-to-do) says who does now. *As it was planned:* JIT ABI spike and freeze, on an unmerged branch; the runtime helper table (`#[helper(class, noalloc)]`, `GcAttrs.helpers`, §11.2) | 3–5 | §11.2's fourth embedded-address case; the code-memory interface (`install_code`, per-unit free) | the publication spike, with code publication (§18.2 rule 4 (h)); the reserved words frozen | the spike answers its questions; [K6](#k6), [K7](#k7) and [K11](#k11) decided; the helper table's call-graph test (§16); `install_code` records each body's `GcAttrs` and refuses a mismatch (§14); against the Cranelift version it pins, the four facts this contract takes from the design review confirmed (prologues never save the pinned register, `Tail` results arrive in `x2`, `JITModule` has no `MAP_JIT` and frees only whole modules, single-bit tests lower to `tbz`/`tbnz`), and BTI landing pads checked | the JIT track can start without touching the GC | — |
| 7 | Sticky generations, behind a switch, with young and old LOS lists. **7a, the write barrier, built and measured on 2026-12-28 ([#1492]): under 1%, so 7b may use it. The owner stopped the stage there that day; 7b, the minors, is not started** | 7–10 | the store buffer's soft limit counted in address-space fitting | — | the barrier-tax experiment ([K2](#k2)); the generational experiment decides the default ([K1](#k1)), set only through `HeapConfig` at a heap's creation (§9); [K8](#k8); per-workload max minor pause within §9.10's formula (constants measured in 7b); minors free dead young LOS runs (zeal-minor lane with an RSS bound); if JIT code is merged, `jit-invalidate` zeal on a generational heap with the verifier on (§13) | minor pauses proportional to survivors | [#1492] |
| 8 | Opportunistic evacuation | 6–9 | the footprint trigger; the sparse return-to-baseline row judged against stage 8's bound | — | move-all lane green for 4 weeks; [K3](#k3) | fragmentation cured; moving proven; the [K4](#k4) nursery becomes possible | — |
| 9 | Threads readiness: the `GreenThread` split; thread, mutex and condition-variable objects with their root rule and `FinalKind::Thread`, on both backends; deep-bound `parameterize`; safe regions | 7–10 | the Linux stack probe, then per-thread or chunked stacks as it decides (§18.1), under the per-heap stack address-space bound; idle trims at thread waits and mid-datum reads; the thread rows of the steady-state lane | the seeded multi-carrier simulation lane (addition C8); `GreenThread` asserted (C11) | two-mutator lane green; thread-lifetime tests on both backends; decision 23 recorded; ≤ 1% in instructions | SRFI 18 (M:1) can start | — |
| SRFI 18 | The SRFI 18 library on M:1, VM first, including the helper pool for blocking I/O (outside this plan) | 6–11 [I] (§18.3), outside the totals | — | — | matrix rows for thread switches, cross-thread continuations and `thread-terminate!` on both backends; if JIT code is merged, Tick-mode counts equal to the interpreter's (§12) | programs get SRFI 18 threads; §18.7's start condition 2 needs it | filed when it starts |
| P | Parallel stop-the-world marking (§14): triggered by measurement, budgeted | 4–6 | — | the worker loop callable from any thread (addition C7) | starts only if `large-live`'s major at 1 GiB live exceeds 100 ms after stage 5, which the estimate (120–320 ms) predicts; then marking ≥ 2.5× faster on 4 workers, with output identical to one worker | majors on large live heaps scale with cores, with no threading decision | — |
| JIT | The JIT track's first merged stage (outside this plan) | outside this plan | the code memory (decision 20), its cap, and the `eval-lambda` and `eval-redefine` rows | — | once the SRFI 18 row has landed, Tick-mode counts equal to the interpreter's (§12); once stage 7 has landed, the eager lanes on a generational heap with the verifier on (`jit-invalidate` was planned here, but nothing is ever invalidated: decision 20); the host-`Leaf` allocation test (§16). Stage 7 and the SRFI 18 row carry the same two gates, so each gates whichever of the two rows lands second | — | — |
| — | *Optional, each on its own trigger:* copying nursery ([K4](#k4)); C′ (decision 18, [K15](#k15)); boot-image static space (its immutable part only, §7); incremental marking (a latency goal, §14's prerequisites); evaluator-owned `StepRoots` for the tree-walker; native call/ret ([K11](#k11)); isolates (decision 7, §18.1) | — | — | — | — | — | filed when triggered |

**Documents each stage updates**, besides `docs/GC_DESIGN.md`, which every stage rewrites (the stage issues carry
the detail):
- **now (detection):** `docs/TEST_ORGANIZATION.md` (the release `gc-check` lane at stress 1, the zeal lane, the per-PR
  stress targets, the nightly Larceny lanes); AGENTS.md's CI table (the GC differential job's build and interval, the
  nightly job); AGENTS.md's "When Adding Features" and `docs/GC_DESIGN.md` §5, §7 and §11 (the checklists and review
  rules of the premature-collection study, [`ANSWER.md`](study/gc/followup/premature/ANSWER.md) §3.3).
- **0:** `docs/TEST_ORGANIZATION.md` (the `gc` benchmark mode, the GBS list, the census feature, the steady-state
  lane); AGENTS.md drift ("NaN-boxed", "24 transfer shapes").
- **1:** `docs/TEST_ORGANIZATION.md` (the rewritten reclamation proofs); README.md (the new `(gc-stats)` keys of
  `(patina debug)`); `PRD/future/TREE_WALKER_HOOK_SYSTEM.md` §6 and `PRD/future/VISUAL_DEBUGGER_DESIGN.md` (the
  `locations` store is gone, so `prune_freed_locations` becomes a deprecated no-op, removed at 5e).
- **2:** `docs/VM_DECISIONS.md` §4 and §5 (the closure as a traced value; the root inventory); `PRD/FFI_DESIGN.md`
  (handles in place of exported `HeapIndex` and `SharedHeap`; pinning, `Foreign` finalization under F7, global handles
  for callbacks, callbacks as driver entries, §11.3; an FFI lane with a callback event-loop probe for [K16](#k16));
  `PRD/future/TREE_WALKER_HOOK_SYSTEM.md` §5.2 and `PRD/future/VISUAL_DEBUGGER_DESIGN.md` (`DebugHook: GcRoots` becomes
  `DebugHook: RootProvider`).
- **3:** AGENTS.md (the `RefCell` borrow rule becomes the `Cx` and collect-capability rule); `docs/VM_DECISIONS.md` §6
  and §8 (the primitive signature; no `SharedHeap`); `PRD/FFI_DESIGN.md` (plugins through `register_primitive`);
  `docs/TEST_ORGANIZATION.md` (zeal-entry lane, compile-fail doctests); `PRD/future/TREE_WALKER_HOOK_SYSTEM.md` §5.2 and
  §10.1 and `PRD/future/VISUAL_DEBUGGER_DESIGN.md` (`GcDeferGuard` and "no GC while paused" become `NoGcScope`,
  counted by [K16](#k16); the tier-policy flag).
- **4a:** `docs/TEST_ORGANIZATION.md` (port-finalization tests kept outside the differential lane); AGENTS.md (the
  callback paragraph: `%parameterize-swap!` calls nothing back); README.md's Known Limitations (the loader's retry
  after `EMFILE`, the `ports` key). No `DIVERGENCES.tsv` row: chibi and Gauche answer the port-identity rows as Patina
  does, and the rows for a parameter-like procedure are Patina's own, with a reported skip (decision 4 on [#782]).
- **4b:** AGENTS.md ("An import installs a binding": records over shared cells replace forwarded slots and `Owner`; and
  the handle rule, "A host keeps a value through a handle": `global_env` and `heap()` deprecated, `OwnedEnvironment` a
  namespace handle, the loader's borrowed heap workspace-internal, `Backend::define`); `docs/VM_DECISIONS.md` §3
  (globals through link tables); `docs/TEST_ORGANIZATION.md` (the import-policy section's mechanism); `docs/README.md`,
  "Changing the embedding API" (what [#601]'s promise counts as the API, and what stays raw); `docs/VM_ISA.md` §4.1 (the
  per-site cache), §4.5 (a set bit routes the call "through `globals[name]`") and §4.7 (`Define` as
  `globals[name] ← reg[src]`); `docs/VM_RUNTIME.md` §2.2 (`with_globals` and `saved_globals`, gone with #823's fix); `docs/VM_COMPILER.md` §5.1
  (`introduced_globals`), §7 and §9.1 (globals "looked up dynamically"); `docs/MACRO_SYSTEM.md` ([#438]'s alias as "an
  ordinary forwarded slot", and the copy "an export `share_binding` cannot share"; the [#408] paragraph's alias to an
  introduced definition and the account of relinking, done with [#837]'s second PR); README.md (the `Backend` raw-layer
  paragraph and the migration note's `global_env()`, both done with S1, [#839]; the `(gc-stats)` keys) and the key list in `primitives/gc.rs`'s module
  doc.
- **4c:** `docs/MACRO_SYSTEM.md` (the stale `ScopeSet` sketch, the `IdentifierData` one, which no type matches, and
  provenance); `PRD/future/TREE_WALKER_HOOK_SYSTEM.md` §6 (provenance keyed by raw value bits).
- **4d:** `docs/VM_DECISIONS.md` §4 (frames in a reserved stack rather than `derive(Clone)` structs in a `Vec`);
  `docs/VM_RUNTIME.md` §2.1 and §4 (frame layout, call and return), and §2.3, §2.5, §2.6, §3.3 and §3.4 (frame-count
  depths, the flat register file); README.md (`--stack-max`, `PATINA_STACK_MAX`, `&stack-exhausted`); `docs/VM_ISA.md`
  §2.1–2.2 (register windows; `derive(Clone)` "non-negotiable"); `docs/VM_COMPILER.md` §10.4 (per-PC bitsets);
  `docs/VM_STEPPER.md` (absolute register indexes); the doc comment on `CallFrame` in `patina-vm`'s `types/mod.rs`, and
  `smoke.rs`'s `call_frame_is_clone`, which the stage removes.
- **4e:** `docs/VM_DECISIONS.md` §4 (no continuation side tables or `VmContinuationRef`) and §5 (the continuation side
  tables as a root); `docs/VM_RUNTIME.md` §2.2 ("weak continuation stores"), §2.6 and §6 (continuation objects, roots);
  `docs/VM_ISA.md` §2.3 and §4.3 (code objects, `MakeClosure`), §7.4 and §8 (the side tables); `docs/VM_COMPILER.md` §2
  and §10.1 (the code store); AGENTS.md ("every nested entry into a loop opens one and has no driver", and the reason
  "the call runs on a nested loop that defers"); `clippy.toml`'s header ("stages 2 and 4e … convert the sites").
- **4f:** `docs/TEST_ORGANIZATION.md` ([#637]'s byte-trigger tests, the new frame and continuation tests); AGENTS.md
  ("New heap object type": the host-payload recipe for a tree-walker kind); `PRD/future/TREE_WALKER_HOOK_SYSTEM.md` §4
  and §5.1 (`Rc<CpsContinuation>`) and `PRD/future/VISUAL_DEBUGGER_DESIGN.md` §4 (`CpsContinuation`, and continuation
  identity by `Rc`); `PRD/FFI_DESIGN.md` §1.1 (the `HostPayloadTable` "which stage 4f builds", described as built, and
  its `FinalKind::Foreign` set beside the `FinalKind::HostPayload` that 4f adds); all done with 4f.9 ([#994]);
  `docs/README.md`'s `Procedure` note (its tree-walker arm gone) and `heap/table.rs`'s list of tables (the `CodeStore`
  and the `HostPayloadTable` as built) were done with 4f.5 and 4f.2.
- **4g:** AGENTS.md's "New heap object type" step 1 (a payload the funnel writes is a plain field, not an `Interior`,
  rewritten item by item at 4g.1, 4g.3, 4g.6 and 4g.8; a payload field that needs `Drop` goes on `DROP_PAYLOADS`, at
  4g.9); `docs/TEST_ORGANIZATION.md`'s census section (the per-kind lines, `DROP_PAYLOADS` and the gate, at 4g.9);
  `docs/GC_DESIGN.md`'s payload rows (item by item from 4g.1 to 4g.8) and C9 (at 4g.9); README.md's `(gc-stats)` keys
  (at 4g.8, [#1026]); `docs/README.md`'s embedding rows (item by item at 4g.2 and 4g.4–4g.6); this document's row 4g
  (at 4g.4, 4g.8 and 4g.9, [#1027], and its exit figures after [4g's exit check]). All done. `docs/GC_DESIGN.md` §3.1,
  on no sub-stage's list, still describes the heap before the redesign ([#1045]).
- **5:** AGENTS.md (the `TaggedValue` description; "New heap object type" becomes a `declare_layouts!` recipe);
  `docs/VM_DECISIONS.md` §2, §3, §5 and §9 (encoding, inline closures, the collector, inline strings);
  `docs/TEST_ORGANIZATION.md` (zeal-major, verifier and poisoning-sweep lanes); at 5e, README.md (`--heap-max`,
  `PATINA_HEAP_MAX`, `(notify-idle)`).
- **5g:** `docs/TEST_ORGANIZATION.md` (the limits lane); README.md (`&heap-exhausted`).
- **C:** AGENTS.md ("An import installs a binding" and "A fast path keys on the binding"); `docs/VM_DECISIONS.md` §3.
- **syntax-case (decision 17, after stage 5), before it starts:** done on 2026-12-27. `PRD/macro/SYNTAX_CASE_DESIGN.md`
  was written anew: syntax objects are heap objects with no `Drop` payload (§6), and transformers run through the
  machine under decision 17's `ExpansionContext`.
- **6:** replaced on 2026-12-26 by the JIT plan's probe; this file and `JIT_PRD.md` have its readings.
- **7:** `docs/TEST_ORGANIZATION.md` (zeal-minor lane). **8:** `docs/TEST_ORGANIZATION.md` (move-all lane).
- **9:** `docs/VM_RUNTIME.md` §5.6 (the `parameterize` rows); `docs/TEST_ORGANIZATION.md` (two-mutator and simulation
  lanes). **P:** `docs/TEST_ORGANIZATION.md` (workers lane).

**Totals.** Stages 0–9 and P total about 159–236 focused engineer-weeks [I] (the stage-4 exit's week is not counted;
stage 2's `Trace` derive adds 1 to DESIGN's figures). Steady state and limits add about 5–7 (5g and the items placed in
named stages), and decision 7c's threading additions 5–8, so about 170–251 in all [I], roughly 39–58 months for one
engineer. The figure is itemized, with no overrun factor; [K14](#k14) is its only calibration, and 5–8 of its weeks
depend on decision 7c. Outside it: the two "now" rows (about 1–2 for the defects, 2–3 for detection), row C (about
2–3), the SRFI 18 row (6–11 [I]) and the JIT track. Stage P is in the total because the pause estimate (§9.10) says
its trigger will fire; if `large-live` measures under 100 ms, the total falls by 4–6 weeks. These figures were
re-summed on 2026-11-28 from the re-estimate of 2026-11-26 (ruling 9 on [#782]), and on 2026-12-04 with row 4f re-based
at its exit (Q2 (b), the owner's ruling of 2026-12-04 on [#782]), and on 2026-12-05 with row 4g re-based at its exit
(the owner's ruling of 2026-12-05 on [#782]): stage 4 counts at about 55–79 weeks (4a 5–6.5, 4b 14–21,
4c 5–7.5, 4d 8.5–13, 4e 9.5–12, 4f 6.5–9.5, 4g 4.5–7.5, and 2–2.5 at the stage's start), where its rows first gave
23–32, the plan below 37.5–53 and the re-estimate 52–76. Parallel work is limited by shared files: stage 4 runs in the
tracks below, stage 6 was to run beside stage 5, and stage P runs beside stages 7–9, so a second engineer shortens the
calendar by about 14–21 weeks [I], a figure estimated before stage 4's tracks. The collector proper is about 4–6 kLOC through stage 7, plus 2–3
kLOC for stage 8 [I]; most of the effort is the common core every candidate design pays for.

**Stage 4's plan** (decisions 13, 20 and 22 on [#782], 2026-11-01). The stage is planned against its itemized 37.5–53
weeks [I]: 4a 5–6.5, 4b 6–9, 4c 5–7.5, 4d 6.5–8.5 (8–10 with work its items do not carry yet; its range is chosen when
4d starts), 4e 7–10 (8–11 with work its items do not carry yet), 4f 3–4, 4g 3–5, and 2–2.5 for the stage-start PRs no
sub-stage counts. About 4–6 weeks of the excess over the rows is limits work that the 5–7 above also count, so the
Totals, which add both in full, may count up to that much twice (about 127–180 netted [I]); the overlap is not
itemized, and 5g alone is 3–4 of the 5–7. Another 1.6–2.5 is scope added since the rows were written (4b's raw layer,
[#613]'s index). Re-estimated on 2026-11-26 at
about 52–76 weeks, the figure the Totals counted from 2026-11-28 (ruling 9 on [#782]) until row 4f's re-base at its
exit made it about 55–78, and row 4g's at its exit about 55–79. It runs in five tracks:
- **A, ports (4a):** landed.
- **B, the VM core:** landed; 4b → 4d → 4e, the critical path, about 19.5–27.5 weeks [I]. 4d's preparatory items (one `depth()`
  accessor, `return_into`, [#714], dense per-pc maps, dead-slot clearing in the scan) run beside 4b, and opening them
  did not start 4d under §2's rule: only the interleaved frame layout waited for decision 8, and only the stack-cap PR
  for 15 (values), SD5 and SD9, all decided 2026-11-24. The
  reserved register stack follows 4b's deletion of `frame_globals` (done, 4b.9's seventh PR) by preference, not as a
  dependency. [#823] lands in its own PR before 4b's link tables.
- **C, syntax (4c):** landed; beside 4b and 4d–4e, since its interning reaches heap identifiers only (decision 13 on [#782]).
  4b's alias item landed before [#790] ([#837]'s second PR, which records on [#790] and [#788] what it leaves them: a
  relinked identifier's spelling is no interned symbol, and their trace normalisers strip it), and 4b's
  `Interpreter::heap()` step before
  [#791].
- **D, the tree-walker (4f):** landed, after 4b's records item and [#785]'s registry, beside 4d; its fixpoint edge after
  4e's continuation objects.
- **E, inline payloads (4g):** landed: its core items ([#930]), then 4g.1–4g.8, its gate met at 4g.9 ([#1027]).

The tracks meet in `heap/gc.rs`'s sweep (4c's [#788], [#791] and [#793], 4e's code release, 4f's host queue) and mark
fixpoint (4e, 4f and 4g's ephemerons); in `heap/mod.rs`'s variants, which every sub-stage but 4d changes, with
`account.rs`, core's `census.rs` (whose `VARIANT_NAMES` indices are fixed), `trace_sentinels.rs` and `debug_format.rs`,
4b's deletion of `VmClosure.globals` having edited `heap/mod.rs`, `gc.rs`, `account.rs` and `trace_sentinels.rs`; in
`vm_state.rs` and `control.rs`, whose arms 4b, 4d and 4e edit apart except `MakeClosure` (4b's `frame_globals`, gone, 4e's
`note_closure_made`), with 4g's inline `eq?`; where 4b meets 4d's preparatory items, in
`code_object.rs`'s adjacent fields, `pass5_codegen.rs`, `gc_roots.rs`, `types/mod.rs` and the `CodeObject` stub
literals, where whichever lands second rebases; and in `environment.rs` (4b, 4f and 4g; not 4c), `desugarer/mod.rs` (4b,
4c and 4g), `SHARED_PAYLOADS` (edited by each PR that removes a payload) and the `(gc-stats)` keys. **The checkpoint:**
after 4b's exit check and after 4d's, 4e–4g are re-planned if the two sub-stages' item estimates, plus the items their
exit checks add, pass 1.5 times their re-based figure; each exit check also reports calendar days and PRs against stage
3's and 4a's rates, as information. **Read on 2026-11-26, it fired:** the items of 4b and 4d as estimated sum to 22.5–34
weeks, against 18.75–26.25 (4b at 6–9 by the owner's ruling on Q-4b-1, 4d at the 6.5–8.5 the stage was planned with), or
21.75–33 with 4d at its plan's 8.5–13. So 4e, 4f and 4g are re-estimated before 4e's plan is posted ([#782]).

## 20. Risks, mitigations and kill criteria

All measurements are interleaved A/B with confidence intervals (§16), on the programs the second table names.

| # | Risk | Mitigation | Kill criterion → change of course |
|---|---|---|---|
| <a id="k1"></a>K1 | Generational collection loses (Wingo on nboyer and splay; Go's rejection of generational barriers; queue3 and deeprec). The counterweight is HotSpot, where every collector family went generational: generational ZGC (JEP 439), whose non-generational mode JEP 490 removed, and generational Shenandoah (JEP 521) | a per-heap switch; bypass with hysteresis; strided watermark | sticky generations become the default only if the GBS geomean in cycles is ≥ 0% (or ≥ −0.5% with the confidence interval excluding −1%), **and** no GBS workload regresses by more than 3% in cycles, **and** the pause benefit holds per workload in max pause and MMU(10 ms). A pause win cannot buy back a throughput loss, and pooled percentiles are never used (with many minors, p95 is a minor pause by construction). Otherwise whole-heap stays the default, generational stays opt-in for one release, then is deleted unless some workload gains ≥ 5% |
| <a id="k2"></a>K2 | Barrier tax | the one-bit filter; static elision; `letrec*` unboxing removes most `WriteCell`s; range entries for bulk stores | the barrier-tax experiment > 1.5% in instructions → profile; > 3%, or JIT field logging > 2× the card cost on vecsort/hashtab → `BarrierKind::Card` with a young filter (invariant W makes card scanning sound). **Read on 2026-12-28** ([#1492]): +0.86% on the barrier programs and +0.49% on the GBS, for the interpreter; the compiled tier makes no code on such a heap yet |
| <a id="k3"></a>K3 | Fragmentation before stage 8 | free reserve, medium overflow, granule holes, livelock rule | fragmentation (§9.4) > 10%, or occupied-block bytes over marked bytes > 1.5, at steady state on any workload, or a `frag-mix` livelock → stage 8 moves ahead of stage 7. (Committed/live is not used: pacing and the reserve keep it above 2 by construction). **First read at 5d's exit (2026-12-24, on [#1056] and [#647]): over a line on 7 of the 18 VM workloads with 1 MiB or more live, with at most 33 MiB unused at any major and no livelock; the owner kept the order on 2026-12-24 (Q-5d-1 (a) on [#647]), to be read again at stage 5's exit.** At 5e's exit (2026-12-25): over a line on 8 of 18, with at most 32 MiB unused and no livelock |
| <a id="k4"></a>K4 | The sticky nursery loses to a copying one | empty blocks freed without a scan; word-parallel sweep | after stage 7, lazy sweep plus refill > 4% of mutator time on any churn workload (deriv, destruc, fibfp, mbrot, generator, ctak, fibc, libload), or a prototype bump nursery reclaims ≥ 2× more bytes per GC-ms → build `NurserySpace` (§14). The prototype is scheduled only if the first condition is close (> 2%) |
| <a id="k5"></a>K5 | Writing `END` at mark time proves bug-prone | verifier; debug start-bitmap | two verifier escapes reach `main`, or mark time +3% → write begin/end metadata at allocation (Whippet; +2 stores in the fast path) |
| <a id="k6"></a>K6 | Self-tagged flonums do not pay | canonical boxes; constant folding; inline flonum operations first | allocation-free share (immediates plus canonical-box hits, with the zero hits reported separately) < 70% on fibfp/mbrot/nucleic; or, **with inline flonum operations in both arms**, bytes allocated on those kernels not at least halved, or their cycles improved by less than half of the allocation-and-GC share their profile shows; or the spike's JIT float microkernel gains < 1.3×; or non-float cost > 1% in instructions → revert to 16 B boxes and keep `010`/`011` reserved. Decided before the stage 6 freeze. The measurement adds an arm with ±0.0 as `001`-class immediates and reports branch mispredictions on fibfp (row 4's ruling of 2026-11-28 on [#782]). **Read at 5f.6 (2026-12-26, [#1058]): every clause but the JIT one passes.** fibfp, mbrot and nucleic allocate no flonum and 99.5%, 56% and 62% fewer bytes; their cycles fall by 8.3%, 5.9% and 3.6%, where half of the share is 1.7%, 4.8% and 2.4%; non-float code costs 0.01% at most. The arm with ±0.0 as immediates gains no cycles. **5f closes on these, with the flonums kept** (Q1 (a), the owner's ruling of 2026-12-26 on [#1058]): the JIT clause was left for stage 6's spike. **That clause was read on 2026-12-26 by the JIT plan's probe ([#1397]; [`measurements.md`](study/jit/measurements.md) §10): 1.39× on the arm64 Mac, and 1.29×, 1.28× and 1.16× on three x86-64 machines,** against boxes that carry their decoded number too, as nobody had measured before; over plain boxes it is 1.4–2.4×. So it passes on arm64 and fires on x86-64. **The owner ruled on 2026-12-26 that the flonums stay in the value word all the same ([#1397]), so K6 is closed and can no longer fire.** The case for it: they gain on average on every machine; the reading leaves out collection, which favours boxes; and the interpreter's gains at 5f.6 stand. The price: on the Intel machine one loop of three gains nothing (0.98×) |
| <a id="k7"></a>K7 | The 2-load call or the limit-fold poll costs too much | spike measurement | spike: 2-load call > 3% slower in cycles than a 1-load entry on fib/tak/nboyer → entry blocks with a branch patched only inside `install_code` (with icache maintenance). Tick mode > 1% over the fold → Tick only in deterministic-scheduler builds. **First half read on 2026-12-26 ([#1397]), without nboyer, which the probe could not run: one reading of eight is over.** fib and tak are within 3% on the Mac and on two of three x86-64 machines; on the third fib is and tak is 3.8% slower, half of it from where the tests stand. The two-load call stays: one reading of eight is 0.8 points over, and the row's remedy would patch installed code (an engineering decision) |
| <a id="k8"></a>K8 | The watermark return barrier breaks transfers or costs | one `return_into` choke point; strided lowering; matrix rows | any matrix row red under zeal-minor for > 1 week, or > 0.5% in instructions on deeprec or `deep-unwind`, where the barrier fires (fib/tak/nqueens at ≥ 1 s inputs are the control, where it should not) → raise the stride, or disable it (minors scan whole stacks; still correct), or enable it only above 10 K frames |
| <a id="k9"></a>K9 | B1 is wrong: representation does not pay | stage 5 is kind by kind and can stop | **Stage 5's exit gates**, every one against the stage-4 exit baseline (§19), never against today's measurement table: GBS geomean ≥ 5% faster (cycles, with CI); on **every** GBS workload GC CPU ≤ stage 4 + 5% and peak RSS ≤ max(stage 4 + 10%, stage 4 + 5 MB); peak RSS ≥ 30% lower on libload, gcold and queue3; gcold (RSS − 11 MB floor)/pacing target ≤ 1.15; queue3 max pause < 15 ms (41 today); the post-load major (a `(gc)` right after libload's imports) at most half its stage-4 baseline, with decommit outside the pause; memory returned after a load visible in resident size and footprint; `Drop`-carrying allocations ≤ 1%, read as the VM's GBS share (the census's share with vector and string arena slots counted, from the key the stage-start census PR adds; the object-variant share is reported beside it, and the tree-walker's `tw` share is posted beside it, decision 25 on [#782]); every class A, B and C steady-state row green ([K17](#k17)). Kill: < 5% geomean **and** < 30% peak-RSS gain, or any per-workload GC-CPU or RSS gate failed without a fix → stop and re-plan around a copying nursery over a mark-in-place old space |
| <a id="k10"></a>K10 | The strangler mixes two heaps badly | one combined marker; per-kind sub-stages | a sub-stage cannot keep lanes byte-identical within two attempts, or mixed-trace pauses > +10% → convert the remaining kinds in one flag-day PR behind a temporary feature, deleted at 5e |
| <a id="k11"></a>K11 | The fragment model's trampolined returns are too slow | none inside this contract | spike: fragments > 8% slower in cycles than a native call/ret estimate on fib/tak/nboyer → open a **separate native call/ret design**, priced and gated on its own: native call/ret only between non-`Leaf` events; every `Transfer` helper, poll or collection abandons the native stack back to the driver through an SP-reset stub written outside Cranelift, and frames resume through their `(code, pc)` resume entries; a native depth cap that falls back to fragments; the watermark check on the driver's resume path; gates: the matrix, 10 M-deep recursion, the two-mutator lane and zeal-minor. This contract does not cover that design. **Read on 2026-12-26 ([#1397]), without nboyer: does not fire.** Fragments run from 14% faster to 3.9% slower, on the Mac and three x86-64 machines |
| <a id="k12"></a>K12 | Tier 2's rule (only tagged values at suspension points) costs too much | re-tagging is 1–6 instructions; out-of-band doubles boxed through a `Leaf` allocation | tier-2 measurements show > 15% loss on call-heavy float code → first more `Leaf` helpers and inlining; native stack maps only through a separately approved deopt-at-capture design that amends §14's exclusions |
| <a id="k13"></a>K13 | VA reservations fail on CI (Linux overcommit, map count, `RLIMIT_AS`) | RW + `MAP_NORESERVE`; one VMA per heap; `MADV_DONTNEED` decommit (no VMA split); reservations fitted under `RLIMIT_AS`; the many-heaps probe | any reservation failure → 4 GiB default with chained reservations and a per-chunk `meta_bias` (+1 load in the barrier) |
| <a id="k14"></a>K14 | Schedule overrun | each stage has standalone value | stage 5 at 2× its estimate (about 54–86 weeks [I], §19, re-based from 16–21 by T2-3 (a) on [#1052]; a sub-stage past 1.5× its item sum is re-planned first) → ship whole-heap `MarkRegion` (still the full representation win); defer 7 and 8. The measured overrun also replaces §18's borrowed factor after stage 9 |
| <a id="k15"></a>K15 | C′, if pursued, regresses | design A first, same frame format | > 10% slower than A on deeprec or generator, or a matrix row unrestored after 4 weeks → stay at A |
| <a id="k16"></a>K16 | B2 is wrong in practice: a window that cannot collect lets garbage grow (one huge form expanded under `NoGcScope` at point C or inside nested tree-walker trampolines; a Rust primitive building a large structure; polls deferred under `NoGcScope`; a C event loop calling Scheme through FFI callbacks) | `NoGcScope` confined to point C, the residual `apply_proc` fallbacks, nested tree-walker trampolines, a paused debugger's evaluation and, until they become driver entries (§11.3), FFI callbacks; overdraft with an emergency reserve; a pre-entry major when headroom is short (§17.3); `GcStats` keeps the high-water of bytes allocated since the last serviced poll and of bytes allocated under one `NoGcScope`, with the site (§15) | measured from stage 0 on the GBS, libload and both Larceny lanes, and, once FFI callbacks exist, on an FFI-callback event-loop probe in the FFI lane that the stage-2/3 `PRD/FFI_DESIGN.md` rewrite defines: any window above the larger of 64 MiB and 25% of the pacing target, or any lane reaching `HEAP_EXHAUSTED` → add a collection point at that site: bring decision 17's `ExpansionContext` (a literal pool and epoch-checked memos) forward for point C, make the primitive resumable so it builds across `Step::Collect`, or root the nested tree-walker trampoline with evaluator-owned `StepRoots`, or make FFI callbacks driver entries (§11.3). Allocation itself never becomes a collection point. The planning probes deferred about 290 MiB in one window through `environment`, a top-level `(begin (import …))`, an `eval`'d or `load`'d `import` and the internal `call-with-port`, and about 101 MiB through the internal comparator `member`, where libload's own largest window is 27.2 MiB [P, `5b6d2956`]. These shapes are reported on [#647] with an owner each ([the report](https://github.com/avalonalex/patina/issues/647#issuecomment-6572590352), 2026-11-01), and stay outside this criterion for now (decision 10 on [#782]): the `environment` family, 4e's `BuiltinStep::LoadLibrary`; point C and the `eval`'d or `load`'d imports, [#826] or decision 17's `ExpansionContext`; the internal `member`, `assoc` and `call-with-port`, reachable only through `(patina internal …)`, deferred for good as stage 4's deferral controls, with 5g's pre-entry major an exhaustion guard only |
| <a id="k17"></a>K17 | Steady state regresses, or a stage makes a leak permanent | the steady-state lane, per PR and nightly, on both backends | the lane is read by clause, each SS5 key a clause of its own (§17.1). No green clause turns red without the owner, and a stage that turns one red is blocked until it is green. A clause that turns red only because retention that already existed becomes counted is relabelled with its measured cost and recorded on the stage's issue as a re-baseline. A red SS1 clause that a sub-stage can move carries a per-cycle pin that only the owner raises, first `hidden-define`'s on both backends, from its re-baseline PR (4b's start decisions 9 and 10 on [#782]): 225 B on the VM and 97 B on the tree-walker, from [#842] ([#833]). 4b.6's records add 32 B a cycle to it on both backends, and the owner re-pinned it from that PR's readings at 257 B and 129 B ([#834], its owner question 2, 2026-11-06). 5c.8 makes the record and the cell 32 B each, 64 B a cycle, and the owner raised the pins to its readings, 289 B and 144 B ([#1055], 2026-12-22), until 5c.9 reclaimed introduced definitions and promoted SS1, `SS5:cells` and `SS5:binding-records`, the pins going with their labels. `library-stream`'s SS1 passes since [#834], and [#838] promoted it, its pin going with its label. `unbound-ref`'s SS1, red for 5c, carries a pin from 4b.9's linking at load ([#867]): 101.55 B a cycle on the VM, the reading on CI's runner, where an Apple M4 Pro reads 84.48 B (the pin stays at the runner's reading by the owner's ruling of 2026-11-16, recorded on [#836]), and 84.35 B on the tree-walker, against 84.5 B and 84.4 B before; its `SS5:binding-records` and `SS5:cells`, unlabelled, read flat, which is what shows placeholders weak (R1). `const-lambda` was added red at birth on the VM for [#866], its tree-walker side green, and promoted at 4e.2 ([#942]), and `env-lambda` runs per PR at N = 1,000. The lane holds a pin at 1.05× (the owner's ruling R9 of 2026-11-02 on [#782]) and at the row's own N, since a namespace charges its buffers at capacity, which steps with N. Stage 5's exit ([K9](#k9)) also needs every class A, B and C row green on the VM, and on the tree-walker except rows allowed to lag (decision 1). Under SD2's alternative, `sym-churn` and the symbol part of `unbound-ref` are class D |
| <a id="k18"></a>K18 | Mortal run-time objects (M1) cost too much | NMS swept only at majors, after the pause | M1 costing over 1% geomean in instructions, or 10% on any major pause → sweep the non-moving space every k-th major (reclamation delayed by up to k majors) |
| <a id="k19"></a>K19 | The limits misfire | the reserve; the pre-entry major (the progress guard is not built, §17.3) | handler room fails → unwind without running handlers. A GBS workload that collects because of its limit under default limits → a collection point ([K16](#k16)) or a corrected charge, never a larger default |

**Programs and metrics for each criterion.**

| Criterion | Programs | Metric |
|---|---|---|
| [K1](#k1) | the GBS, the barrier programs | cycles: geomean and per workload, with CIs; per-workload max pause and MMU(10 ms) |
| [K2](#k2) | vecsort, hashtab, queue, tree, strport, letrec, plus the GBS (barrier-tax experiment); the spike's store microkernels | instructions (interpreter); cycles (JIT) |
| [K3](#k3) | `frag-mix` and the GBS | fragmentation and occupied/marked after marking |
| [K4](#k4) | deriv, destruc, fibfp, mbrot, generator, ctak, fibc, libload | refill and lazy-sweep time over mutator time (GC log) |
| [K5](#k5) | verifier lanes; the mark microbenchmark | escapes; mark ns |
| [K6](#k6) | fibfp, mbrot, nucleic and their fixnum twins; the spike's float microkernel | allocation-free share (immediates plus canonical-box hits; zero hits separately); bytes allocated; collections; cycles; branch mispredictions on fibfp |
| [K7](#k7) | spike: fib, tak, nboyer at ≥ 1 s | cycles |
| [K8](#k8) | deeprec, `deep-unwind`; control: fib, tak, nqueens at ≥ 1 s | instructions; cold-path returns |
| [K9](#k9) | the GBS, the I/O workloads, `small-heap`; the post-load `(gc)`; the stage-4 exit baseline; the steady-state lane | cycles; GC CPU; peak RSS, footprint and resident size per workload; post-load max pause; SS1–SS5 |
| [K10](#k10) | lanes; mixed-trace pauses | byte identity; max pause |
| [K11](#k11) | spike: fib, tak, nboyer | cycles |
| [K12](#k12) | tier-2 float kernels (later) | cycles |
| [K13](#k13) | `many-heaps` on Linux and macOS CI; budget detection under cgroup and `ulimit -v` on Linux CI | reservation failures |
| [K14](#k14) | — | elapsed engineer-weeks |
| [K15](#k15) | deeprec, generator; the matrix | cycles; rows restored |
| [K16](#k16) | the GBS, libload, both Larceny lanes (R7RS and the `--r6rs` emulation), the tree-walker subset; once FFI callbacks exist, an FFI-callback event-loop probe | `GcStats` high-water bytes since the last serviced poll and under one `NoGcScope`, per site; `HEAP_EXHAUSTED` events |
| [K17](#k17) | the steady-state lane (§17.4), both backends | SS1–SS5 at the window ends, each SS5 key on its own; red and green clauses per stage, with their re-baselines and per-cycle pins |
| [K18](#k18) | the GBS; the mark microbenchmark and `large-live` | instructions, geomean; max major pause |
| [K19](#k19) | the limits lane; the GBS under default limits | handler room; collections for the reason `limit` |

**Risks without a numeric threshold:**
- **Hidden references** (Julia's lesson). Mitigation: the off-heap holder inventory; generated traces, the `Trace`
  derive for off-heap structures (§14, stage 2) and `declare_layouts!` for heap kinds (5a), with [#623]'s sentinel
  tests until they land; the poison lanes, and [#621]'s stale-reference checks before them; the verifier; and the
  move-all lane, which covers VM heaps only (§14). A missed edge that a second path masks escapes every dynamic check,
  `VERIFY_ROOTS` included, since it sees only the words a provider reports.
- **Single-mutator shortcuts creeping in.** Mitigation: §18's rules, the two-mutator and simulation lanes, the
  `threaded` feature linted in CI, the CI check against new `thread_local!`s, and review of new heap payloads.
- **Port-finalization and limits flakiness.** Mitigation: those tests are kept out of the byte-identical lane.
- **Raw addresses turning rooting bugs into undefined behaviour.** Mitigation: collection only through the
  driver's capability (§11.3), `#![forbid(unsafe_code)]` in the safe crates, release range checks at trust
  boundaries, the debug-poison sweep and quarantine, `PROT_NONE` from-space, the verifier and Miri.

## 21. Where the stage-5 PRD's items went

`PRD/ARCHIVE/GC_STAGE5_PRD.md` tracked the work its era staged as "5+". Each item now lives here:

| Item there | Status there | Where it lives now |
|---|---|---|
| Priority 1, item 1: weak continuation side tables | done 2026-08-05 | the tables themselves were deleted at 4e.5 ([#945]), when continuations became heap objects (§13) |
| Priority 1, item 2: `code_store` constants never evicted, root tracing growing with session length | open | stage 4e (code descriptors with traced constants, units released per unit, §9.7) and stage 5c (descriptors in the NMS); the "immortal set" it proposed is replaced by M1 (§17.2) |
| Priority 2: nested-loop collection | open | stage 2 (rooted loading at points A and B, top-level imports outside the desugarer) and stage 4e (loops a stub frame's own load instruction starts collect, Q3 on [#782]; built on the VM at 4e.8b, [#948], the tree-walker's load deferred for good); what stays deferred is confined and bounded by [K16](#k16) (§11.3, §12). Its acceptance test (collections during a nested churn loop, with a bounded heap) is stage 4e's gate; `map` has been Scheme since [#471], so the nested-`map` shape now arises only in library bodies (stage 2's gate) and nested tree-walker trampolines ([K16](#k16)) |
| Priority 2b: VM register precision ([#423]) | done 2026-09-28 | its maps generalize at stage 4d: maps at every suspension point, dead-slot clearing in the scan (§11.1) |
| Priority 3: lazy sweep | open | stage 5 (mark-region with a metadata-only lazy sweep, §9.3) |
| Priority 3: non-moving generational | open | stage 7 (sticky generations behind a switch, the barrier-tax and generational experiments, [K1](#k1), [K2](#k2)) |
| Priority 3: weak symbol table | done 2026-12-22 | stage 5c.6 (SD2; §9.5, §17.2; `docs/GC_DESIGN.md` §9.2) |
| Priority 4: residual trigger cost | open, optional | stage 3 (the per-instruction poll is removed; polls at frame entry, §12) |
| Non-goal: moving or compacting collection | ruled out there | reversed: opportunistic evacuation at stage 8 (§9.4), once references are addresses and identity hashes survive moves (§9.8) |
| Non-goal: concurrency | ruled out there | stop-the-world stays; parallel stop-the-world marking at stage P; shared-memory parallelism is decision 7 (§18) |

## 22. Work items

Stage issues are filed when each stage starts, after searching the issues and `PRD/ARCHIVE/`, and each PR closes its
issue; this file keeps one line per stage. Stage 0's issue is the tracking issue: it carries DESIGN Appendix B's
measurement table and E.1's off-heap holder inventory. The PR-level detail drafted during the study (the first PRs of
stages 0–2, scopes, files, numeric acceptance and effort per stage) is in `PRD/study/gc/design/ISSUES_DRAFT.md` and in
DESIGN Appendices B, D, E, F and H; once a stage's issue exists, it, not the draft, is the source of truth. E.7 (the
threading model) and the ST checklist of `PRD/study/gc/followup/parallelism/ANSWER.md` go into the issues of the stages
that implement them: the memory model and rule 9's concurrency policy into stage 3's, the publication checklist into
stage 6's, and the stack probe and the stack address-space bound into stage 9's; the bundled libraries with shared state
stay with cost row R25.

**Where DESIGN.md (including Appendices D, E and H) or ISSUES_DRAFT.md differ from this file, this file holds.** Both
predate the steady-state, parallelism, contract and premature-collection follow-ups, so correct a stage issue drafted
from them on these known points before filing it:
- Symbols, global cells, binding records, record types and code descriptors are mortal and live in the NMS (M1, decision
  11, SD3), not in an immortal or descriptor space, as DESIGN §3, §4, §8.6, Appendix D rows 4b and 5a, E.1 and E.6 and
  ISSUES_DRAFT's S0 holder inventory have it.
- Cells are not a root region, and the epilogue re-arms nothing at step 9 (§9.1, §9.9), unlike DESIGN §6.1, §6.10 and
  H.2.
- Decommit also works per block, data pages only, inside partly occupied runs (§7), not only on whole 4 MiB runs
  (DESIGN §4, H.3).
- JIT code may embed addresses in four cases (§11.2), not DESIGN §8.2's three.
- Green-thread stacks follow §18.1's stack rule, not DESIGN §8.1, §12 and decision 15.
- Limits derive from B, and the heap reservation from the heap ceiling (§7, §17.3); the idle trim and the rest of §17
  have no counterpart in DESIGN, whose decision 15 used RAM.
- Publication follows §18.2 rule 4; DESIGN §12 placed one fence in the funnel.
- Decision 7's cost is §18.3's, which supersedes DESIGN's 4–9 months after stage 9 (its decision 7 and E.7); decision
  7c's additions are new.
- A heap's policy is fixed at creation (§9), where DESIGN §6 has gates flip it, and a host primitive is never `NoAlloc`
  (§11.5), unlike DESIGN §8.5 and F.3's embedding test.
- A boot image's static space holds its immutable objects only, its mutable ones going to the NMS (§7, M1), where
  DESIGN §15 and Appendix D list an unrestricted boot-image static space; isolates also wait for [#1376]'s shared budget
  (§18.1), not only for 5e as Appendix D has it.
- Rules that DESIGN states without the stricter form here: `ticks` counts the bytecode's poll sites in every tier (§12;
  DESIGN §9); invalidation keeps the watermark trampoline (§13; DESIGN §10); a value is written into a host payload
  only through `HostPayloadTable::store`, which `PATINA_GC_VERIFY_ROOTS` checks (§14, §16; DESIGN §11 has `dirty`
  alone); incremental marking needs `GranuleLog` from creation (§10, §14; DESIGN §11); every write of `desc.entry` is a
  release store (§18.2 rule 4 (h); DESIGN §8.2).
- No counterpart there: the process budget (§17.3); F7; FFI callbacks as driver entries, the nested-driver tier rule
  and `NoGcScope`'s type and counter (§11.3); inline caches outside descriptors and the panic rule (§11.2); weak tables
  keyed by fresh symbols as class D (§17.1); `InterruptCell` following the token (§18.7); the stage-6 check of the
  Cranelift facts (§19); the `Trace` derive for off-heap structures (§14, stage 2).
- Stage 2 gives handles to the public paths that yield a value or environment, host-built environments included, and
  documents `backend()` and `evaluator()` as the raw layer ([#605], [#620], §11.5), where DESIGN E.3's stage 2 adds
  handles only for the `eval_*` results and leaves host environments to 4b's namespace handle.
- DESIGN E.3's rows 3 and 4b move `Interpreter::heap()` and the loader's borrowed `&SharedHeap` with the `Backend`
  trait, and replace the trait's words by handles at 4b. Under 4b's start decisions 6 and 7 on [#782], the promise line
  comes before the records, `heap()` is deprecated there for typed replacements, and the loader keeps its borrowed
  `&SharedHeap` as workspace-internal, which amends the 2026-10-21 decision on [#707]; after the link tables, S1 gives
  `Backend` handle methods as provided defaults, its old methods deprecated for callers and required of implementors
  until 5e (§11.5).
- Under variant C, p8 follows chibi and Chez, while Gauche follows the import as R does (decision 3), where DESIGN's
  decision 3 row has every case but p9 follow all the oracles, and ISSUES_DRAFT's #A5 records Gauche's p8 as an error
  and plans a p8 row against Gauche, which `DIVERGENCES.tsv` does not need; E.2's p8 row is corrected in DESIGN.
- Port identity needs no `DIVERGENCES.tsv` row, since chibi and Gauche answer [#608]'s programs as Patina does, where
  DESIGN Appendix D's row 4a updates one and ISSUES_DRAFT's #A3 adds two, `patina-defect` for chibi and Gauche;
  canonical record types are 4g's (decision 1 on [#782]), not 4a's; and three of row 4a's tests go by other names
  (row 4a here).
- Appendix D's row 4b asks for `vm_global_cache.rs` green: its 7 tests assert what programs answer, so they survived the
  cache's deletion as `vm_link_tables.rs` ([#867]), their assertions unchanged. For its "fib, tak and nboyer at ≥ 1 s", row 4b here
  names the GBS, `fib` through `--set twins` and a `tak` workload of at least 1 s: `fib` is in `gbs.json`'s `twins` set,
  not `gbs`, and `workloads.json`'s two `tak` inputs run in about 0.01 s at `86baed1b` [P].
- Appendix D's row 4c gives "(765)", the study's libload `malloc` peak, from before stage 2's rooted loading.
- Appendix D's row 4d names "the verifier's map check": it is the check-build panic at a frame whose pc has no map,
  since the verifier arrives at 5a (§16).
- Appendix D's row 4e gates on "`samedepth1000` RSS ≤ 200 MB", which has held since stage 1 (about 20 MB max RSS,
  16.9 MB peak footprint and 377 collections at `86baed1b` [P]), so it is no gate of 4e's here; Appendix D's row 7
  reuses the bound ("as at 4e"), so stage 7's issue states it.
- H.5's "every program import runs inside `desugar_with_imports`' defer guard" no longer holds: a bare top-level import
  loads outside the desugarer since stage 2 ([#677]), and the guard went at stage 3, when an import met inside a form
  came to run beneath that form's context ([#704]).
- Appendix D's row 4f has a "`HostPayloadTable` with young/old lists": no heap runs minors before stage 7, so 4f builds
  `register`, `trace_payload`, `take` and the fixpoint edge over one list; the young and old lists, `store` and `dirty`
  come with stage 7 (`store` possibly with 5a's contract types), and `PATINA_GC_VERIFY_ROOTS` exists from 5a. Its
  "tree-walker libload garbage freed by the registry" cannot be measured as written. It becomes `tw-libload`'s peak RSS,
  footprint and total pause no worse than `main` (base/branch/base); dead payloads dropped by their finalizers, not
  inside the sweep (a check-build assertion; as built at 4f.2, 4f.5 and 4f.7, [#987], [#990] and [#992], and for a macro at 4g.8,
  [#1026], structural: a capture's, a closure's, a specifier's and a macro's slot holds none of its payload, only its `HostId` beside plain words, so the sweep has nothing of the payload to drop,
  a check build asserts in the sweep that each dead owner's entry was queued, and the CI controls step runs the drain
  tests that find a capture's and a closure's payload alive after the sweep and a specifier's namespace dropped by the
  drain); and finalizer time logged as non-mutator intervals (§9.9 step 11; as built since [#785], the drain's time is
  the collection's `after` phase, inside the pause that the minimum mutator utilisation reads), so that moving drops
  out of the pause cannot pass the gate on its own. Its "no drop-at-sweep left" waits for 5e (row 4f).
- Appendix D's row 4g lists "macro literal vectors", which landed at stage 3 ([#718]); `Macro.body` was the remainder, in
  4g after 4f's table, and moved into the table with the relinks at 4g.8 ([#1026]).
- Appendix D's row 5 gives 5c fewer fixed-size kinds (symbols, cells, record types, identifiers, descriptors,
  parameters) than §6 has; stage 5's issue lists them all, and records, values and 4e's continuation objects go with 5d
  (row 5 here).
- Appendix D's and ISSUES_DRAFT's stage-4 efforts sum to 23–32 [I], which the itemized plan raised to 37.5–53
  (decision 22 on [#782]) and the re-estimate of 2026-11-26 to about 52–76, the figure §19's Totals counted from
  2026-11-28 (ruling 9 on [#782]), row 4f's re-base at its exit to about 55–78, and row 4g's to about 55–79; their 4–5 for 4d is below the
  8.5–13 its items summed, as built. Appendix D's note
  on parallel work serializes 4b, 4f and 4g with 4d–4e because they "edit the same dispatch arms in `vm_state.rs` and
  the same weak seam in `gc.rs`"; the arms are edited apart except `MakeClosure` (4b and 4e), 4f edits none, and stage
  4 runs in §19's tracks (decision 20 on [#782]).

[#38]: https://github.com/avalonalex/patina/pull/38
[#47]: https://github.com/avalonalex/patina/pull/47
[#157]: https://github.com/avalonalex/patina/issues/157
[#163]: https://github.com/avalonalex/patina/issues/163
[#338]: https://github.com/avalonalex/patina/issues/338
[#352]: https://github.com/avalonalex/patina/issues/352
[#406]: https://github.com/avalonalex/patina/issues/406
[#408]: https://github.com/avalonalex/patina/issues/408
[#423]: https://github.com/avalonalex/patina/issues/423
[#438]: https://github.com/avalonalex/patina/issues/438
[#442]: https://github.com/avalonalex/patina/issues/442
[#471]: https://github.com/avalonalex/patina/issues/471
[#476]: https://github.com/avalonalex/patina/issues/476
[#597]: https://github.com/avalonalex/patina/issues/597
[#601]: https://github.com/avalonalex/patina/pull/601
[#603]: https://github.com/avalonalex/patina/issues/603
[#604]: https://github.com/avalonalex/patina/issues/604
[#605]: https://github.com/avalonalex/patina/issues/605
[#606]: https://github.com/avalonalex/patina/issues/606
[#607]: https://github.com/avalonalex/patina/issues/607
[#608]: https://github.com/avalonalex/patina/issues/608
[#609]: https://github.com/avalonalex/patina/issues/609
[#610]: https://github.com/avalonalex/patina/issues/610
[#611]: https://github.com/avalonalex/patina/issues/611
[#612]: https://github.com/avalonalex/patina/issues/612
[#613]: https://github.com/avalonalex/patina/issues/613
[#614]: https://github.com/avalonalex/patina/issues/614
[#615]: https://github.com/avalonalex/patina/issues/615
[#616]: https://github.com/avalonalex/patina/issues/616
[#617]: https://github.com/avalonalex/patina/issues/617
[#618]: https://github.com/avalonalex/patina/issues/618
[#620]: https://github.com/avalonalex/patina/issues/620
[#621]: https://github.com/avalonalex/patina/issues/621
[#622]: https://github.com/avalonalex/patina/issues/622
[#623]: https://github.com/avalonalex/patina/issues/623
[#624]: https://github.com/avalonalex/patina/issues/624
[#625]: https://github.com/avalonalex/patina/issues/625
[#626]: https://github.com/avalonalex/patina/issues/626
[#634]: https://github.com/avalonalex/patina/issues/634
[#636]: https://github.com/avalonalex/patina/pull/636
[#637]: https://github.com/avalonalex/patina/issues/637
[#638]: https://github.com/avalonalex/patina/pull/638
[#643]: https://github.com/avalonalex/patina/issues/643
[#647]: https://github.com/avalonalex/patina/issues/647
[#648]: https://github.com/avalonalex/patina/issues/648
[#649]: https://github.com/avalonalex/patina/issues/649
[#650]: https://github.com/avalonalex/patina/issues/650
[#651]: https://github.com/avalonalex/patina/issues/651
[#652]: https://github.com/avalonalex/patina/issues/652
[#655]: https://github.com/avalonalex/patina/issues/655
[#656]: https://github.com/avalonalex/patina/issues/656
[#677]: https://github.com/avalonalex/patina/issues/677
[#686]: https://github.com/avalonalex/patina/issues/686
[#687]: https://github.com/avalonalex/patina/issues/687
[#697]: https://github.com/avalonalex/patina/issues/697
[#704]: https://github.com/avalonalex/patina/issues/704
[#706]: https://github.com/avalonalex/patina/issues/706
[#707]: https://github.com/avalonalex/patina/issues/707
[#708]: https://github.com/avalonalex/patina/issues/708
[#710]: https://github.com/avalonalex/patina/issues/710
[#714]: https://github.com/avalonalex/patina/issues/714
[#718]: https://github.com/avalonalex/patina/issues/718
[#774]: https://github.com/avalonalex/patina/issues/774
[#776]: https://github.com/avalonalex/patina/issues/776
[#780]: https://github.com/avalonalex/patina/issues/780
[#784]: https://github.com/avalonalex/patina/issues/784
[#782]: https://github.com/avalonalex/patina/issues/782
[#785]: https://github.com/avalonalex/patina/issues/785
[#786]: https://github.com/avalonalex/patina/issues/786
[#783]: https://github.com/avalonalex/patina/issues/783
[#787]: https://github.com/avalonalex/patina/issues/787
[#788]: https://github.com/avalonalex/patina/issues/788
[#789]: https://github.com/avalonalex/patina/issues/789
[#790]: https://github.com/avalonalex/patina/issues/790
[#791]: https://github.com/avalonalex/patina/issues/791
[#792]: https://github.com/avalonalex/patina/issues/792
[#793]: https://github.com/avalonalex/patina/issues/793
[#794]: https://github.com/avalonalex/patina/issues/794
[#817]: https://github.com/avalonalex/patina/issues/817
[#818]: https://github.com/avalonalex/patina/issues/818
[#822]: https://github.com/avalonalex/patina/pull/822
[#823]: https://github.com/avalonalex/patina/issues/823
[#824]: https://github.com/avalonalex/patina/pull/824
[#826]: https://github.com/avalonalex/patina/issues/826
[#830]: https://github.com/avalonalex/patina/issues/830
[#831]: https://github.com/avalonalex/patina/issues/831
[#832]: https://github.com/avalonalex/patina/issues/832
[#833]: https://github.com/avalonalex/patina/issues/833
[#834]: https://github.com/avalonalex/patina/issues/834
[#835]: https://github.com/avalonalex/patina/issues/835
[#836]: https://github.com/avalonalex/patina/issues/836
[#837]: https://github.com/avalonalex/patina/issues/837
[#838]: https://github.com/avalonalex/patina/issues/838
[#839]: https://github.com/avalonalex/patina/issues/839
[#841]: https://github.com/avalonalex/patina/pull/841
[#842]: https://github.com/avalonalex/patina/pull/842
[#848]: https://github.com/avalonalex/patina/pull/848
[#850]: https://github.com/avalonalex/patina/pull/850
[#852]: https://github.com/avalonalex/patina/pull/852
[#853]: https://github.com/avalonalex/patina/issues/853
[#857]: https://github.com/avalonalex/patina/issues/857
[#860]: https://github.com/avalonalex/patina/pull/860
[#866]: https://github.com/avalonalex/patina/issues/866
[#867]: https://github.com/avalonalex/patina/pull/867
[#878]: https://github.com/avalonalex/patina/pull/878
[#883]: https://github.com/avalonalex/patina/issues/883
[#887]: https://github.com/avalonalex/patina/issues/887
[#892]: https://github.com/avalonalex/patina/issues/892
[#895]: https://github.com/avalonalex/patina/issues/895
[#901]: https://github.com/avalonalex/patina/issues/901
[#903]: https://github.com/avalonalex/patina/issues/903
[#904]: https://github.com/avalonalex/patina/issues/904
[#905]: https://github.com/avalonalex/patina/issues/905
[#906]: https://github.com/avalonalex/patina/issues/906
[#907]: https://github.com/avalonalex/patina/issues/907
[#908]: https://github.com/avalonalex/patina/issues/908
[#909]: https://github.com/avalonalex/patina/issues/909
[#910]: https://github.com/avalonalex/patina/issues/910
[#929]: https://github.com/avalonalex/patina/issues/929
[#930]: https://github.com/avalonalex/patina/issues/930
[#941]: https://github.com/avalonalex/patina/issues/941
[#942]: https://github.com/avalonalex/patina/issues/942
[#943]: https://github.com/avalonalex/patina/issues/943
[#944]: https://github.com/avalonalex/patina/issues/944
[#945]: https://github.com/avalonalex/patina/issues/945
[#946]: https://github.com/avalonalex/patina/issues/946
[#948]: https://github.com/avalonalex/patina/issues/948
[#983]: https://github.com/avalonalex/patina/issues/983
[#986]: https://github.com/avalonalex/patina/issues/986
[#987]: https://github.com/avalonalex/patina/issues/987
[#988]: https://github.com/avalonalex/patina/issues/988
[#989]: https://github.com/avalonalex/patina/issues/989
[#990]: https://github.com/avalonalex/patina/issues/990
[#991]: https://github.com/avalonalex/patina/issues/991
[#992]: https://github.com/avalonalex/patina/issues/992
[#993]: https://github.com/avalonalex/patina/issues/993
[#994]: https://github.com/avalonalex/patina/issues/994
[#1002]: https://github.com/avalonalex/patina/pull/1002
[#1003]: https://github.com/avalonalex/patina/issues/1003
[#1005]: https://github.com/avalonalex/patina/issues/1005
[#1022]: https://github.com/avalonalex/patina/issues/1022
[#995]: https://github.com/avalonalex/patina/pull/995
[#996]: https://github.com/avalonalex/patina/pull/996
[#997]: https://github.com/avalonalex/patina/pull/997
[#999]: https://github.com/avalonalex/patina/pull/999
[#1000]: https://github.com/avalonalex/patina/pull/1000
[#1001]: https://github.com/avalonalex/patina/pull/1001
[#1004]: https://github.com/avalonalex/patina/pull/1004
[#1006]: https://github.com/avalonalex/patina/pull/1006
[#1007]: https://github.com/avalonalex/patina/pull/1007
[#1026]: https://github.com/avalonalex/patina/issues/1026
[#957]: https://github.com/avalonalex/patina/issues/957
[#1018]: https://github.com/avalonalex/patina/issues/1018
[#1019]: https://github.com/avalonalex/patina/issues/1019
[#1020]: https://github.com/avalonalex/patina/issues/1020
[#1021]: https://github.com/avalonalex/patina/issues/1021
[#1023]: https://github.com/avalonalex/patina/issues/1023
[#1024]: https://github.com/avalonalex/patina/issues/1024
[#1025]: https://github.com/avalonalex/patina/issues/1025
[#1027]: https://github.com/avalonalex/patina/issues/1027
[#931]: https://github.com/avalonalex/patina/issues/931
[#938]: https://github.com/avalonalex/patina/pull/938
[#939]: https://github.com/avalonalex/patina/pull/939
[#1028]: https://github.com/avalonalex/patina/issues/1028
[#1058]: https://github.com/avalonalex/patina/issues/1058
[#1030]: https://github.com/avalonalex/patina/pull/1030
[#1042]: https://github.com/avalonalex/patina/pull/1042
[4g's exit check]: https://github.com/avalonalex/patina/issues/647#issuecomment-7446627663
[#1045]: https://github.com/avalonalex/patina/issues/1045
[#1052]: https://github.com/avalonalex/patina/issues/1052
[#1053]: https://github.com/avalonalex/patina/issues/1053
[#1054]: https://github.com/avalonalex/patina/issues/1054
[#1055]: https://github.com/avalonalex/patina/issues/1055
[#1113]: https://github.com/avalonalex/patina/issues/1113
[#1059]: https://github.com/avalonalex/patina/issues/1059
[#1056]: https://github.com/avalonalex/patina/issues/1056
[#1057]: https://github.com/avalonalex/patina/issues/1057
[#1354]: https://github.com/avalonalex/patina/issues/1354
[#1376]: https://github.com/avalonalex/patina/issues/1376
[#1377]: https://github.com/avalonalex/patina/issues/1377
[#1379]: https://github.com/avalonalex/patina/issues/1379
[#1382]: https://github.com/avalonalex/patina/issues/1382
[#1397]: https://github.com/avalonalex/patina/issues/1397
[#1134]: https://github.com/avalonalex/patina/pull/1134
[#1143]: https://github.com/avalonalex/patina/pull/1143
[#1205]: https://github.com/avalonalex/patina/issues/1205
[#1441]: https://github.com/avalonalex/patina/issues/1441
[#1482]: https://github.com/avalonalex/patina/issues/1482
[#1483]: https://github.com/avalonalex/patina/issues/1483
[#1492]: https://github.com/avalonalex/patina/issues/1492
[#1472]: https://github.com/avalonalex/patina/issues/1472
