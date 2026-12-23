# Cranelift at source level, for fragment code

Record for the JIT design study. It extends `PRD/study/gc/research/cranelift-gc.md` (Cranelift 0.136.1, read
2026-09-30) and `PRD/study/gc/followup/contract/jit.md` §2, and repeats them only where something has
changed.

Tags: [S] read at the source listed under Sources. [R] reported there by a change's author or a user, and
not repeated by me. [I] my inference. [P] counted or computed by me.

## Versions and dates

- Read on 2026-12-23. Release: tag **v52.0.1**, commit `f2806c6e` (2026-12-22). It is **Cranelift 0.139.1**
  with regalloc2 0.15.4 [S]. It changes nothing in Cranelift over 52.0.0 [S].
- `main` was read at `02fda6ed` (2026-12-22). The 52 branch left it about 2026-12-05, so later changes ship
  in 53.0.0, Cranelift 0.140, near 2027-01-20 by the release rhythm [I]. #15463, #15674, #15690 and #15717
  are not in v52.0.1; I compared the commits [S].
- Nothing was compiled or run. Instruction counts come from lowering rules, emission code and the project's
  expected-output tests.
- `cg/` stands for `cranelift/codegen/src/` and `ft/` for `cranelift/filetests/filetests/`, at v52.0.1
  unless the text says `main`.

## Summary

1. `Tail` passes six integer arguments in registers on both ISAs (x2–x7; rdi, rsi, rdx, rcx, r8, r9) and
   keeps the platform's callee-saved set. `return_call_indirect` is the epilogue, then `br x9` or `jmp *r10`
   [S].
2. On aarch64 a fragment that only tail-calls has no frame. On x86-64 every fragment pays four frame
   instructions, and a tail call makes the compiler panic unless `preserve_frame_pointers` is on [S].
3. There is no shrink-wrapping: one ordinary call in a cold block puts a frame on the hot path. The
   maintainers' advice is to leave by a tail call to a cold function [S].
4. No prologue saves the pinned register in any convention the plan uses. But each read of it is a register
   move, and no addressing mode uses it directly [S].
5. On aarch64, signed add or subtract with a branch on overflow takes four instructions, not two, in every
   release to 52.0.1. `main` folded it on 2026-12-18; x86-64 did in 51.0.0 [S].
6. Through 52.0.1 every call, a leaf helper included, forgets all that is known about memory. Since
   2026-12-16 `main` lets a signature list the regions its callee reads and writes [S].
7. Dead-store elimination exists (since 48.0.0), but any call, exit or trapping operation keeps a store
   alive. The front end must still write VM registers back lazily itself [S, I].
8. The middle end shares repeated tag computations but keeps the repeated branch, so the front end must
   track known types. `speed_and_size` does the same as `speed` [S].
9. New since 0.136.1: `interrupt_poll` (51.0.0), miscompiled in 52.0.x, and tail calls between C-convention
   functions of one signature (52.0.0). I found nothing for inline caches, side exits or deoptimisation.
10. The stage-6 spike should use Cranelift 0.140 or later. On 0.139.1 it would blame the design for items 5
    and 6 [I].

## 1. Calling conventions

`cg/isa/call_conv.rs` has eight. These matter here [S]:

| | aarch64 `Tail` | aarch64 `SystemV`, `AppleAarch64`, `Fast` | x86-64 `Tail` | x86-64 `SystemV`, `Fast` |
|---|---|---|---|---|
| Integer arguments | x2–x7 | x0–x7 | rdi rsi rdx rcx r8 r9 | the same six |
| Float arguments | v0–v7 | v0–v7 | xmm0–7 | xmm0–7 |
| Integer results | x2–x7 | x0–x7 | rax rcx rdx rsi rdi r8 r9 r10 | rax rdx |
| Callee-saved | x19–x28, low halves of v8–v15 | the same | rbx rbp r12–r15 | the same |
| Stack arguments popped by | callee | caller | callee (at most 65,535 B) | caller |
| May tail-call | any signature | an identical one, since 52.0.0 | any signature | an identical one, since 52.0.0 |

[S: `compute_arg_locs` and `is_reg_saved_in_prologue` in `cg/isa/aarch64/abi.rs`; `get_intreg_for_arg`,
`get_intreg_for_retval` and `is_callee_save_systemv` in `cg/isa/x64/abi.rs`.] x21 or r15 leaves the
callee-saved row when it is pinned. On aarch64 `Tail` skips x0 (kept for a return-area pointer) and x1 (kept
for the address of an indirect call) [S]. The allocator prefers x0–x15, or nine caller-saved registers on
x86-64; a fragment that needs more at once takes callee-saved registers and pays to save them [S, I].

**What `return_call_indirect` becomes** (`cg/isa/*/inst/emit.rs`) [S]. On aarch64: restore saved registers,
drop the frame if there is one, adjust sp if the stack-argument areas differ, `br x9`. The target has been
fixed to x9 since #15470. On x86-64: restore, `mov rsp,rbp`, `pop rbp`, `jmp *r10`. A direct `return_call`
to a `colocated` function is one `b` or `jmp rel32`; without `colocated`, aarch64 loads the address from a
literal in the code.

**Who may call whom** [S]. An ordinary `call` or `call_indirect` may cross conventions, because argument
registers, clobbers and stack cleanup come from the callee's signature (`gen_call_info`,
`cg/machinst/abi.rs`). So a `Tail` fragment calls a Rust `extern "C"` helper with no adapter, through a
`SystemV` signature, or `AppleAarch64` on Apple silicon. A tail call must keep the caller's convention
(`typecheck_tail_call`, `cg/verifier/mod.rs`), so a `Tail` fragment cannot tail-call a Rust function.

**`PreserveAll`** is still the only convention whose callee saves everything; it has no successor. It is
meant for instrumentation points, and its functions return nothing and make no tail calls. A callee that
calls ordinary code stores x0–x17 and all 32 vector registers and reloads them
(`ft/isa/aarch64/preserve-all.clif`). The caller still counts it as an ordinary call, so it still gets a
frame [S]. The callee would have to be a stub compiled by Cranelift [I]. Open PR #15507 (2026-12-02) uses it
for Wasmtime's fuel slow path. Its author reports that overhead against a build without fuel fell from 10%
to 4% of cycles (Zen 5) and from 18% to 5% (Apple M3), on libjpeg-turbo entropy decoding with a Wasmtime 51
equivalent; much of that came from marking the check block cold (#15537), he added [R].

**Two alternatives to `Tail`.**

- *One signature in the C convention.* Since 52.0.0 (#15470), `SystemV`, `Fast` and `AppleAarch64` functions
  may tail-call a function with identical parameters and results [S]. Fragments that all share one would get
  eight integer arguments on aarch64, and could tail-call Rust `extern "C"` functions directly [I]. The
  price: one fixed signature, no `interrupt_poll`, and no run-time test of `AppleAarch64` upstream [S].
- *More argument registers.* PR #13913 (open since 2026-07-21, from the author of another Scheme compiler in
  Rust) adds GHC's convention: many argument registers, none callee-saved. He reports about 18% smaller code
  and 5–15% more speed than `Tail` (2026-07-22), naming neither benchmark nor machine [R]. Maintainers would
  rather widen an existing convention and drop unneeded frames [S].

## 2. Prologues and epilogues

The frame is decided once per function. `compute_clobbers_and_function_calls` (`cg/machinst/vcode.rs`) scans
every instruction, cold blocks included, and classes the function as making no calls, only tail calls, or
ordinary calls. The prologue goes at the entry and nowhere else [S].

| `Tail` fragment | aarch64, `preserve_frame_pointers` off | x86-64 |
|---|---|---|
| (a) one final `return_call_indirect` | 0 | 4: `push rbp; mov rbp,rsp`, then `mov rsp,rbp; pop rbp` |
| (b) and an ordinary call in a cold block | 3 on the hot path: `stp fp,lr; mov fp,sp`, then `ldp fp,lr` | the same 4 |
| (c) and spills or callee-saved registers | (b), `sub sp`/`add sp`, an `stp` and an `ldp` per two saved registers | the 4, `sub`/`add rsp`, two moves per saved register |

[S for the code, P for the counts: `compute_frame_layout` in each `abi.rs`;
`ft/isa/aarch64/tail-call-frame-optimization.clif`, #11608.]

- aarch64 saves the fp/lr pair if the setting is on, or the function has an ordinary call anywhere, spill or
  stack slots, saved registers, stack arguments in or out, or a tail call that needs more stack-argument
  space than it received [S].
- x86-64 always sets up rbp. A Scheme call and its return, which are two exits and two entries, therefore
  cost eight frame instructions [P]. `main` drops the `add rsp` (#15674, 2026-12-11): 2.8% fewer
  instructions on `fib(42)` on an EPYC 9V74 CI runner, by its author [R].

**No shrink-wrapping.** The request (#14142) was closed on 2026-08-19 as too large a change. The advice
given: tail-call a separate function for the cold path, and if it must rejoin, make the shared remainder a
function too [S]. The reporter, whose event simulator uses `Tail`, said that working around the limit made
his code more than twice as fast (2026-08-15; no machine given) [R].

**Dropping x86-64 frames** has been an open request since 2020 (#2073). The one patch (#8516) was closed
unmerged on 2026-06-29. At the 2026-07-22 meeting maintainers favoured leaving out unneeded frames [S].

**Settings** (`cranelift/codegen/meta/src/shared/settings.rs`, `.../src/isa/arm64.rs`) [S]:

- `preserve_frame_pointers`, default off: on aarch64 it makes every fragment pay (b). On x86-64 tail calls
  assert it (`emit_return_call_common_sequence`), at no further cost.
- `enable_probestack`, off: acts only on frames of at least the guard size, 4 KiB by default.
- `sign_return_address`, off: a sign and an authenticate instruction where a frame is set up; the `_all`
  form, always.
- `use_bti`, off: a `bti c` at each entry, and an extra `mov x16,x9` before each indirect tail call.
- `unwind_info`, **on**: metadata only. `enable_verifier` is **on** too.

## 3. The pinned register

- It is x21 or r15 (`cg/isa/*/inst/regs.rs`), one per ISA. No setting pins a second [S].
- With `enable_pinned_reg` it leaves the allocator's set and the prologue's save list in `Tail`, `SystemV`,
  `Fast` and `AppleAarch64`; every function treats it as an implicit input and output (#4176) [S]. Rust
  callees preserve it, because both platform ABIs call it callee-saved. The entry trampoline must save
  Rust's value by hand, as the GC plan says [S].
- **Each read costs a move.** `get_pinned_reg` and `set_pinned_reg` lower to a move from or to an ordinary
  register (`lower.isle` and `ft/isa/*/pinned-reg.clif`, both ISAs), and no load or store rule takes the
  pinned register as its base [S]. The plan's `ldr x9,[x21,#0x30]` becomes `mov xN,x21; ldr x9,[xN,#0x30]`:
  one more instruction per fragment and a second register held [P]. Repeated reads are not merged [S], so
  read it once per fragment.
- Values pass down a chain of tail calls in fixed registers only as `Tail` arguments [I]. The context could
  be the first argument: no move while it stays in x2 or rdi, but one of six argument registers gone, and a
  save around each ordinary call [I].
- Open bug #15378 (2026-11-19): with `enable_compact_unwind_abi`, off by default, an `AppleAarch64` function
  restores x21 and so loses a new pinned value [S]. The macOS entry trampoline is what that would hit [I].
  Wasmtime does not use the pinned register (#3312, open) [S], so it gets little production use [I].

## 4. Code quality for a Scheme tier

64-bit operations at 52.0.1, from each ISA's `inst.isle` and `lower.isle` and the filetests [S]; counts [P].

| Operation | aarch64 | x86-64 |
|---|---|---|
| Low tag bits all zero, branch | `and; cbz` (2) | `test; jcc` (2) |
| One bit, branch | `tbz` or `tbnz` (1) | `test; jcc` (2) |
| Tag equals a nonzero constant, branch | `and; cmp; b.eq` (3) | `mov; and; cmp; jcc` (4) |
| Signed add or subtract, branch on overflow | `adds; cset; tst; b.ne` (4); `main`: `adds; b.vs` (2) | `add; jo` (2) |
| The same with a constant | one more: it needs a register | no more |
| Signed multiply, branch on overflow | `mul; smulh; cmp; b.ne` (4) | `imul; jo` (2), in rax and rdx |
| Load or store, displacement −256 to 255 | 1 | 1 |
| Load or store, larger misaligned displacement | 2 | 1 (signed 32-bit) |
| Compare with a constant, branch | 2 for 0–4095 or a multiple of 4096 below 2^24 | 2 for signed 32-bit |
| `select` on a compare | `cmp; csel` | `cmp; cmov` |
| `br_table` | 7, table in the code | 7, table in the code |
| 64-bit constant | 1 to 4 | 1 (10 bytes) |
| `bitcast` i64 to or from f64; rotate by a constant | 1 each | 1 each |
| Store a constant | a register first, even for zero | 1 (32-bit immediate) |

- **Overflow on aarch64.** Unsigned add and both multiplies have folded since 49.0.0 (#14228, #14254).
  Signed add, signed subtract and unsigned subtract do only since #15717, on `main` [S]. A whole fixnum `+`
  with tag 000, tag test included, is 7 instructions at 52.0.1 and 5 on `main` [P]; the GC design notes
  count 5.
- **Overflow on x86-64** folded in 51.0.0 (#14717). Its author saw 2.3% fewer instructions over 11
  benchmarks of his own overflow-checked compiler [R].
- The fold needs the branch in the same block and the sum used only after it; otherwise the add is emitted
  twice. `trapnz` on the overflow bit follows the same rules, and the only combined trapping form is
  `uadd_overflow_trap` [S].
- Overflow operations have two results, so the e-graph never shares, hoists or folds them
  (`is_pure_for_egraph`, `cg/inst_predicates.rs`) [S]. Constant fixnum arithmetic is the front end's to fold
  [I].
- Test tags at 64 bits: an 8-bit condition adds `tst #255` on aarch64 [S].
- Two neighbouring words take two accesses: `ldp` and `stp` appear only in prologues and for `i128`. A
  peephole pass is an open request (#8520) [S].
- With the tag folded into the displacement, about the first 32 words of an object take one instruction on
  aarch64 [P].
- A float compare and branch is 2 instructions, or 3 where two flags are tested: `one` and `ueq` on aarch64,
  `eq` and `ne` on x86-64 [S]. On aarch64 a float live across an ordinary call is always spilled, to a
  16-byte slot (#15262, closed 2026-11-17 in favour of allocator work) [S]. x86-64 has no callee-saved float
  register. Both weigh on tier 2 [I].

## 5. Memory model for optimisation

One pass inside the e-graph pass (`cg/alias_analysis.rs`) removes redundant loads, forwards stores to loads,
and removes stores that write what is already there and stores that are overwritten unseen (#13806,
2026-07-23) [S].

- **Flags** (`cg/ir/memflags.rs`) [S]. `trusted` is `notrap` plus `aligned`. `notrap` lets an unused load or
  a dead store go. `readonly` lets a repeated load go even across a call. `readonly`, `notrap` and
  `can_move` together make a load a pure node, which is shared and hoisted; without `notrap` it is not
  hoisted. `volatile` (51.0.0) opts out of all of it.
- **Regions** [S]. The embedder creates as many as it likes, each with its own number, and promises that no
  two overlap. **Since 52.0.0, accesses without a region are a separate bucket that no named region
  overlaps** (#14373). Tagged and untagged accesses to one word are therefore a miscompile [I].
- **Calls through 52.0.1**: each is a full fence, as are atomics and volatile accesses. What was known
  before is forgotten, and earlier stores are kept [S].
- **Calls on `main`** (#15463) [S]. A `Signature` says whether the callee may trap or throw and which
  regions it reads and writes; the default is everything. Loads are forwarded across a call that does not
  write their region. A store can die across a call that neither traps, throws nor reads it
  (`ft/alias/call-*.clif`). Calls are never merged or removed. The PR also made compilation 1.11–1.13 times
  as fast as `main` before it (Sightglass, 29 programs, cycles, 2026-12-16, its author) [R].
- **What a dead store needs**: the same region, address value, offset, type and trap code; a later store on
  every path; and no observer between. Observers are returns, tail calls, fencing calls, anything that can
  trap, loop back edges and loads of the region that were not forwarded [S]. So two writes of one VM
  register in straight-line `notrap` code become one, but a value written before a possible exit stays [I].
- Forwarding crosses into blocks with one predecessor, and joins whose inputs agree (#14425, #14797) [S].
- **Maturity.** At least five changes since July 2026 fixed wrong code or a panic in this pass (#14004,
  #14162, #14632, #15073, #15690) [S]. `enable_alias_analysis` no longer turns the pass off: at 52.0.1
  nothing in the compiler reads it [P].

## 6. Middle end, allocation, and what is in flight

- **Levels** (`Context::optimize`, `cg/context.rs`) [S]. At `none` only unreachable code and constant block
  parameters are cleaned up; instruction selection still folds [I]. At `speed` the e-graph pass adds value
  numbering, rewrites, hoisting out of loops, alias analysis and folding of constant branches.
  `speed_and_size` takes the same path.
- **Not done.** Knowledge from a dominating branch is not used (#9049, open since 2024-07-31), so a second
  `brif` on the same tag test stays, although a second identical `trapz` goes [S]. Stores are not moved, and
  partly redundant loads stay [I].
- **Layout** (`cg/machinst/blockorder.rs`) [S]. Cold blocks sink to the end; since 52.0.0 the blocks of a
  loop stay together (#15161). There are no branch weights.
- **Register allocation.** `backtracking` is the default. `single_pass` compiles faster and spills more, and
  has an open wrong-value bug with `try_call` (#15362) [S]. regalloc2 0.15.3 splits the cold part off a live
  range: two Wasmtime builtin benchmarks ran 17% and 14% faster, by its author (regalloc2 #279, 2026-11-16)
  [R]. Allocation is about 70% of compile time (meeting notes, 2026-08-26) [R].
- **Inliner** (`cg/inline.rs`, `Context::inline`) [S]. Any embedder can use it: it asks, for each direct
  call, whether to keep it or which CLIF body to splice in. It has no heuristics and never sees indirect
  calls. It could inline small helpers written in CLIF, not Rust ones [I].
- **Patchable calls** (`ExtFuncData::patchable`) [S]: direct, colocated, without results. The compiler
  reports each one's place and length, so it can be turned into no-ops and back. No jump, tail call or
  constant is patchable, so inline caches must be data [I], as the GC plan has them.
- **Traps as deoptimisation points.** A trap record is a code offset and a trap code. Memory is exact at a
  trap, but nothing maps live SSA values; debug tags attach only to calls and `sequence_point` [S]. A trap
  serves only where every live VM register has already been written [I].
- **`interrupt_poll`** (#14579, 51.0.0) [S]: one load from a page the runtime can protect, in `Tail`
  functions only, and it counts as a stack-map safepoint. In 52.0.0 and 52.0.1, at `speed`, loads are
  wrongly merged across it (#15606); #14373 caused that and #15463 fixed it on `main`.
- **Proposals.** I found no issue, pull request or RFC on deoptimisation, side exits, inline caches or
  tiering for dynamic languages. Relevant and open: #13913, #15507, #15764 (small switches as compares) and
  #12990, page-based epochs in Wasmtime: 2.8% overhead against 14.4% for counters (Sightglass, one small
  run, 2025-11-27) [R].

## What this means for the design

All [I], from the facts above.

1. **Name the Cranelift version in each gate.** Run the stage-6 spike on 0.140 or later, or carry #15717 and
   #15463.
2. **Keep ordinary calls out of short hot fragments on aarch64.** The plan's cold `Leaf` calls (the refill,
   bignum promotion, flonum boxing) are exactly case (b), and values live across them add case (c). Instead,
   the cold block writes back dirty VM registers and tail-calls a shared exit stub. The stub owns the frame,
   calls Rust, and resumes at a fragment entry or in the interpreter at `(code, pc)`. A fragment whose hot
   path calls a helper pays anyway.
3. **Judge K11 per ISA.** x86-64 pays eight frame instructions for each Scheme call and return; a native
   function that keeps a frame pointer pays four. aarch64 can pay none.
4. **Measure two homes for the `Mutator`**: pinned, and first `Tail` argument.
5. **Build signatures and conventions in one place**, so the spike can swap `Tail` for the one-signature C
   form.
6. **Let the front end own VM registers**: known types, dropped checks, lazy write-back, reloads. Give frame
   registers, frame headers, `Mutator` fields, cells and each heap kind's mutable fields a region each, and
   tag every access. Mark frame accesses `notrap`, and immutable descriptor fields `readonly notrap
   can_move`. Give `Leaf` helpers effect sets from 0.140.
7. **Settings**: `opt_level=speed`; verifier on in tests, off in release; `regalloc_checker` on in a nightly
   run; `unwind_info`, compact unwind and probestack off; `preserve_frame_pointers` off on aarch64 and on
   for x86-64; functions `colocated`, in one reservation under 128 MiB so that `b` reaches.
8. **Encodings to freeze**: immediates below 4096, hot fields within 255 bytes of the tagged pointer,
   single-bit tests where possible.
9. **Exit through explicit cold blocks, not traps**, in both tiers.
10. **Test `none` against `speed`.** Alias analysis is young and has no switch of its own, so run the suites
    at both levels and on both ISAs.
11. **Upstream candidates**: immediates for aarch64 flag-setting add, zero stores from xzr, the pinned
    register as an address base, more `Tail` argument registers, x86-64 frame elision. Raise them early:
    since 2026-11-20 a bot closes new contributors' pull requests until a maintainer vouches [S].

### Corrections to the existing records

- `cranelift-gc.md` §2.1 and §4, `jit.md` §2 and `GC_PRD.md` §3 say a trap-based poll cannot be a safepoint.
  `interrupt_poll` is one since 51.0.0. The plan's polls can stay; it is a fallback under K7.
- `jit.md` §2 avoids `preserve_frame_pointers`. x86-64 tail calls require it.
- `jit.md` §2 and `cranelift-gc.md` §2.4 tie tail calls to the `Tail` convention. Since 52.0.0 the C
  conventions allow them for identical signatures.
- `cranelift-gc.md` §6.1 calls a runtime call a full memory clobber. True to 52.0.1; from 53.0.0 only the
  default.
- `GC_PRD.md` §5 and `DESIGN.md` count on `adds`/`b.vs` for fixnums. On aarch64 no release to 52.0.1 emits
  it.
- `GC_PRD.md` §12 loads straight off x21 at frame entry and back-edge. Add one move per fragment.
- `GC_PRD.md` §10 has stage 6 try a `PreserveAll` barrier stub. It keeps registers alive but gives its
  caller a frame, which the call-free cold block does not.
- `cranelift-gc.md` does not mention dead-store elimination or the region-less bucket.
- Still true: results in x2 and rdi, x21 and r15 never saved, `stack_switch` on x86-64 only.

## Not found or not verified

- The x86-64 row for a nonzero tag is read from the rules alone; I found no filetest of it.
- I found no published benchmark of `Tail` fragments against native call and return. K11 must be measured.
- I found no public source for the experimental region-based allocator in the October 2026 meeting notes.
- Zulip threads were not read; `jit-readiness.md` and `proposal-jitfirst.md` were only searched.

## Sources

Source files: `https://github.com/bytecodealliance/wasmtime/blob/v52.0.1/<path>` (2026-12-22), with the path
given in the text; for `main`, commit `486939298e0acb17e71a9784b3ca3b59c057e006` (2026-12-16) or later.
Issues and pull requests: `https://github.com/bytecodealliance/wasmtime/issues/<number>`.

| Number | What it is | Date |
|---|---|---|
| 4176 | pinned register as input and output of every function | merged 2022-05-23 |
| 11608 | aarch64 frame layout for tail-call-only functions | merged 2026-04-10 |
| 13806, 14373, 14425, 14797, 15690 | alias analysis: dead stores, region-less bucket, joins | merged 2026-07-23 to 2026-12-14 |
| 14004, 14162, 14632, 15073 | alias analysis: fixes | merged 2026-07-30 to 2026-10-30 |
| 14228, 14254, 14717, 15717 | overflow and branch folding | merged 2026-09-01, 09-01, 10-15, 12-18 |
| 14579, 15606 | `interrupt_poll`; loads merged across it | merged 2026-10-14; opened 2026-12-07 |
| 15161, 15537, 15674 | loop layout; cold out-of-gas block; x86-64 epilogue | merged 2026-11-05, 12-03, 12-11 |
| 15463 | region effects on `Signature` | merged 2026-12-16 |
| 15470 | tail calls with matching signatures | merged 2026-12-04 |
| 14142, 8516, 15262 | shrink-wrapping; x86-64 frame omission; float spills | closed 2026-08-19, 06-29, 11-17 |
| 2073, 3312, 8520, 9049 | long-standing requests | opened 2020-07-27 to 2024-07-31, open |
| 13913, 15507, 12990, 15764 | GHC convention; cheap slow paths; page epochs; small switches | open pull requests |
| 15362, 15378 | open bugs: `single_pass` with `try_call`; pinned register with compact unwind | opened 2026-11-19 |

- `https://github.com/bytecodealliance/wasmtime/blob/v52.0.1/RELEASES.md`: release notes, 49.0.0
  (2026-09-21) to 52.0.1 (2026-12-22).
- `https://github.com/bytecodealliance/regalloc2/pull/279`: cold bundle splitting, merged 2026-11-17.
- `https://github.com/bytecodealliance/meetings/tree/main/cranelift/2026`: notes of 07-22, 08-26, 10-07,
  10-14, 11-25 and 12-02.
