# Cranelift as a dependency and an embedding API

Read on 2026-12-23. Cranelift's source is read at Wasmtime v52.0.1 (Cranelift 0.139.1, 2026-12-22) unless a
version is given, with checks at v51.0.2 (0.138.2) and v48.0.12 (0.135.12). Cranelift 0.(N+87) ships with
Wasmtime N. This extends `PRD/study/gc/research/cranelift-gc.md` (facts of 2026-09-30, Cranelift 0.136.1).
Nothing was built or run.

Tags: **[S n]** read at source n of the closing list; **[R n]** reported there, not checked at first hand;
**[I]** my inference; **[P]** counted or computed by me. `#N` is an issue or pull request of
bytecodealliance/wasmtime [S 5].

## Summary

1. **Pin 0.138.2 today.** It is the newest line Rust 1.97.1 builds. 0.139.x needs Rust 1.98 and has a known
   miscompile at `opt_level=speed`; the fix is due in 0.140 on 2027-01-20.
2. **Upkeep is steady but small:** a major every month, supported for two. The nearest outside user of all
   four crates changed about 250 lines over twelve upgrades.
3. **We would sit outside the tested core.** aarch64 is Tier 2, without continuous fuzzing; use outside
   Wasmtime is Tier 3.
4. **2026 brought five critical Cranelift advisories.** Four need enormous functions; one hit ordinary
   indexed loads on aarch64. No advisory database ties them to the `cranelift-*` crates.
5. **With every call indirect, compiled code needs no relocation** and can be copied into our own memory.
   Decision 20 stands.
6. **The plan has one error:** on x86-64, tail calls require frame pointers.
7. **Compiling is dear.** Embedders in 2026 report 7 to 50 µs per bytecode instruction and about 1 KB of
   compiler memory per CLIF instruction. Register allocation is the largest part.
8. **Few knobs help.** The verifier costs 16 to 27%. `single_pass` compiles 1.1 to 2.3 times faster, for code
   up to 4 times slower. `speed` seldom repays a first tier.
9. **Code quality is good:** about 1.2 times clang -O2's run time, about 10% behind LLVM on the same Wasm.
10. **Two dynamic-language VMs dropped Cranelift in late 2026 over compile cost.** Keep the lowering
    generator-neutral, and give the PRD a kill criterion on compile time and memory.

## 1. Versions, policy and upkeep

| Line | Cranelift | Newest release | MSRV | Fixes until |
|---|---|---|---|---|
| Wasmtime 52 | 0.139.1 | 2026-12-22 | 1.98 | 2027-02-20 |
| Wasmtime 51 | 0.138.2 | 2026-12-17 | 1.97 | 2027-01-20 |
| Wasmtime 48, LTS | 0.135.12 | 2026-12-17 | 1.95 | 2028-08-20 |
| Wasmtime 36, LTS | 0.123.25 | 2026-12-17 | 1.86 | 2027-08-20 |

[S 1, S 2; the last column is P, from the policy.]

- **Cadence.** A branch is cut on the 5th and ships on the 20th. Versions divisible by 12 are supported for
  24 months, the others for two [S 2]. The next LTS is 0.147, in August 2027 [P]. `cranelift-codegen` had 95
  releases in the last year, twelve of them majors [P, S 1].
- **Patches** keep the API and the MSRV. The policy promises one for any Cranelift miscompile [S 2]. Practice
  is looser: two store-elimination fixes of October 2026 (#14632, #15073) never reached the 48 branch, and
  52.0.1 shipped without #15690, merged eight days earlier [P, S 5].
- **MSRV.** Only the latest three stable Rusts are supported [S 3]: a pinned toolchain pins Cranelift too.
- **Tiers** [S 3]. Tier 1 is x86-64 only; aarch64 Linux and macOS are Tier 2. Cranelift outside Wasmtime is
  Tier 3: types beyond i32 and i64, other calling conventions and limits on relocations are tested far less.
  By policy only Tier 1 bugs are vulnerabilities, though aarch64's of 2026 did get advisories.
- **Project.** The README still calls the APIs unstable [S 3]. Licence: Apache-2.0 with the LLVM exception
  [S 1]. Four people made 48% of the year's 482 commits to `cranelift/` [P, S 5].

**API churn, measured.** rustc's Cranelift backend uses all four crates from outside (690 KB of Rust). Lines
its own sources changed in each upgrade [P, S 7]:

| 0.127–0.129 | 0.130 | 0.131 | 0.132 | 0.133 | 0.134 | 0.135 | 0.137 | 0.138 | 0.139 |
|---|---|---|---|---|---|---|---|---|---|
| 0 | +1 −2 | +1 −7 | +3 −2 | +113 −84 | +119 −99 | +2 −44 | +14 −20 | +1 −1 | 0 |

Two upgrades made 81% of it. Breaking changes in the notes [S 4]:

- 0.131: the proof-carrying `Fact` annotations went. 0.132: `set_segment_section` takes one more argument.
- 0.133: `MemFlags` became `MemFlagsData`, with alias regions held in the function (#13353, #13354); many
  `*_imm` instructions went.
- 0.134: `*_imm` helpers split into signed and unsigned (#13583). `stack_load`, `stack_store` (#13580),
  `global_value` (#13682) and three negated bit operations (#13590) went. `FunctionBuilder::finalize` takes
  the target's configuration. Hosts can implement `JITMemoryProvider` (#13632).
- 0.136: cranelift-jit defaults to position-independent code (#13975).
- 0.138: `tail` refuses struct arguments (#14649).
- 0.139: `StackLimit` became an enum (#15392). Accesses without an alias region now form a region of their
  own (#14373); no compile error reports it.
- On `main`, for 0.140: signatures list the alias regions a callee touches (#15463); safepoint spilling moves
  into codegen (#15753).

**Others lag.** Outside crates released since 2026-06-23 were a median of three majors behind (106 users of
cranelift-jit, 131 of cranelift-codegen); about a fifth were twelve or more behind [P, S 1].

## 2. Security and correctness

Wasmtime published 94 advisories in 2026 and four in 2025, none of those four in Cranelift's code generator
[P, S 8]. Language-model tools found eleven of the twelve in April's batch [S 11]. Cranelift's of 2026 [S 8]:

| Date | Advisory | Severity | ISA | Defect |
|---|---|---|---|---|
| 01-27 | CVE-2026-24116 | medium | x86-64, AVX | `f64.copysign` loads 16 bytes, not 8 |
| 04-09 | CVE-2026-34971 | **critical** | aarch64 | wrong mask when an indexed load absorbs its shift |
| 04-09 | CVE-2026-34944 | medium | x86-64, no SSE3 | `f64x2.splat` loads too much |
| 10-02 | CVE-2026-115379 | medium | all | GC values live across `try_call` not rooted |
| 10-19 | CVE-2026-115889 | **critical** | all, before 0.130 | value numbers overflow in a huge function |
| 10-19 | CVE-2026-115893 | **critical** | aarch64 | `br_table` with over about 256,000 targets |
| 12-04 | CVE-2026-147383 | **critical** | all | spill-slot numbers wrap at 2^24 |
| 12-04 | CVE-2026-147386 | **critical** | several | branch ranges wrong near 2 GiB of code |

- Four of the five critical ones need a function far beyond any capped fragment. The fifth is the shape a
  vector access compiles to [I].
- GHSA-43j2-gcp4-m22g (11-16) was Wasmtime's mistake, and one we could repeat: a heap-base load marked
  movable was hoisted above the code that sets it [S 8].

**The December point releases** 50.0.5, 51.0.2 (12-17) and 52.0.1 (12-22) fixed GC roots missed on another
thread (low), a Winch bug, and the stack limit of nested async fibers (medium). Under `cranelift/` they
changed only version numbers [P, S 5]. Cranelift's own fixes, the last two rows above, came on 12-04 in
0.123.24, 0.135.11, 0.137.4 and 0.138.1, and are in 0.139.0. The expired 49 line got none [S 8].

**How a patch reaches a crates-only user.** Through crates.io the same day, if the user knows. The advisories
name `wasmtime`. GitHub's database has nothing for `cranelift-codegen` since March 2023 and nothing for
-frontend, -jit or regalloc2; RustSec has one entry, of 2021 [P, S 9]. `cargo audit` stays silent. Wasmer
pinned `=0.136.0`, heard of October's fix from a user's issue, and released it 46 days after the advisory, on
a line already expired and in the range of that day's two critical bugs [S 10, P].

**Verification and fuzzing.**

- ISLE rules are proved with an SMT solver, in CI since mid-2026: 1,054 of 1,331 mid-end rule expansions and
  an aarch64 configuration, but one base case on x86-64. Vectors, i128 and narrow floats are out [S 12].
  April's aarch64 bug got through because newer rules had not been modelled [S 11].
- `cranelift-fuzzgen` compares compiled code with a CLIF interpreter. regalloc2 has a symbolic checker that a
  host can switch on (`regalloc_checker`) [S 6]. OSS-Fuzz has no aarch64 machines [S 11].
- CLIR, an outside fuzzer, found 24 bugs in 72 hours (2026-06-25), five each on x86-64 and AArch64; fuzzgen
  found three. Wasm front ends leave many lowering rules unused [S 13]; ours would use others [I].
- `single_pass` was out of fuzzing from 2025-10-15 (#11864) to 2026-05-01 (#13248), and has an open
  wrong-value bug with `try_call` (#15362).

**Bugs near our design:**

- **#15611:** at `speed`, 0.139.0 and 0.139.1 drop a store without an alias region that a later loop reads.
  #14373 introduced it; #15690 fixed it on `main` on 2026-12-14. 0.138.2 treats such stores as touching
  everything and is safe [S 5, P].
- **#15378, open:** on aarch64, compact unwind with the pinned register restores x21 in epilogues.
- **#15606, open:** `speed` merges loads across `interrupt_poll`, which a moving collector cannot allow.
- **#4376, open since 2022:** with the pinned register on, r15 is not preserved, so the plan's entry
  trampoline is needed.
- 109 Cranelift bugs were filed since January 2025; 56 are open [P].

## 3. What a host does to compile a function

1. Build one `TargetIsa` from the flags; `cranelift-native` detects the CPU. It is immutable and shareable.
2. Keep a `FunctionBuilderContext` and a `Context`. `FunctionBuilder` makes blocks and builds SSA from
   `declare_var`, `def_var` and `use_var`. `seal_block` says a block's predecessors are complete. A value
   assigned once needs no `Variable`.
3. `finalize`, then `Context::compile`. At `none` that is the verifier (if on), removal of dead code and
   constant parameters, lowering, allocation and emission. `speed` adds alias analysis, the e-graph and
   dead-store elimination.
4. `CompiledCode` holds the bytes, relocations, traps, call sites, source positions and unwind data.
   Disassembly needs the `disas` feature, which builds Capstone's C code.
5. `Context::clear` keeps its tables and, since 0.135, the allocator's buffers (#13912). Lowered code and the
   machine buffer are new each time (#14300) [S 6 for all five].

Two cautions:

- **Memory.** SSA construction keeps a table indexed by block for every variable, so it grows with their
  product; seal blocks early [S 6]. A kept context holds the buffers of the largest function it saw. FastEmu
  measured 4 to 20 MiB and stopped reusing them [S 22]; Freenet found 85 to 141 MiB [S 38].
- **Failure.** `compile` returns errors for invalid IR, unsupported operations and size limits, but other
  faults panic: four back-end files hold 96 assertions and panics [P, S 6]. Catch the unwind and leave the
  body interpreted.

**`JITModule` against our own memory** [S 6]:

| | `JITModule`, 0.139.1 | cranelift-codegen and our memory |
|---|---|---|
| Memory | a provider: `allocate`, `finalize`, `free_memory` | any |
| Frees | the whole module | one body |
| Grain | at least a page per finalize; sealed segments never refilled | slabs |
| Replace a function | hot swap removed in 0.119 (#10345) | rewrite the descriptor's entry word |
| macOS arm64 | `mprotect`, no `MAP_JIT` | either |
| `unsafe` | 42 blocks, 12 functions [P] | ours |

A maintainer says cranelift-jit mainly serves Cranelift's own tests (#15649). Our own provider could use
`MAP_JIT`, but the module still could not free one body. FastEmu falls back to `mprotect` where macOS refuses
per-thread write protection, as in virtual machines [S 22], GitHub's runners among them [R 22].

**Relocations** come from these alone [S 6]:

- Direct `call` and `return_call`: `Arm64Call`, `X86CallPCRel4`. Call a loaded address instead.
- `func_addr` and `symbol_value`: page and offset pairs or `X86PCRel4` when near, `Abs8` when far, GOT pairs
  under `is_pic`. Use `iconst`, or load from the `Mutator` or the descriptor.
- Thread-local data, and since 0.139 a called stack-limit handler. Use neither.
- Library calls: struct copies, outlined stack probes, and on x86-64 `fma`, rounding and some shuffles on old
  CPUs. Use no struct arguments and no probes, and require SSE4.1, SSSE3 and FMA.

Constants and jump tables use labels resolved inside the function, unless `separate_constant_pool` is on.
With all the sources above avoided, `relocs()` is empty and the bytes run at any address with the alignment the
compiler reports (`min_alignment`: 4 bytes on aarch64, up to 16 once a function has constants) [S, I]; assert it at
install. Deno's FFI compiler ships this way: it loads each address with `iconst`, calls indirectly, and copies
the buffer into its own mapping, without cranelift-jit [S 32].

**Frame pointers.** `contract/jit.md` §2 lists `preserve_frame_pointers` as avoided. The x86-64 emitter
asserts it for every tail call, in 0.135.12, 0.138.2, 0.139.1 and on `main` (`isa/x64/inst/emit.rs`), and
that prologue always sets up rbp: four instructions per fragment. On aarch64 a fragment without native calls,
spills or stack arguments has no frame [S 6].

**The review's five unverified facts** (`contract/jit.md`, open item 9) hold at 0.139.1 [S 6]:

- x21 and r15 are neither saved nor allocated. `Tail` arguments start at x2 and rdi. `JITModule` has no
  `MAP_JIT` and frees only whole modules. Single-bit tests become `tbz` and `tbnz`.
- BTI: `use_bti` is off by default. When on, since 0.138, entries get `bti c` and indirect tail calls go
  through x16 (#15072). Pages mapped without `PROT_BTI` need none of it [I].

**Flags** [S 6]. On: `enable_pinned_reg`, and `preserve_frame_pointers` on x86-64 only. Off, against the
default: `unwind_info`, and `enable_verifier` in release builds. Left off: probes, compact unwind, `is_pic`,
`separate_constant_pool`.

## 4. Compile speed

The project publishes no time per function or per CLIF instruction. Ratios are P where I derived them.

**Controlled comparisons**

- **TPDE, CGO 2026** [S 14]: Wasm on a Xeon Gold 6430 and an Apple M1, Wasmtime of 2025-02-19, no IR
  optimisation. Against Cranelift's default allocator, `single_pass` compiles 1.6× faster for code 2.2×
  slower; TPDE 4.9× faster for 1.6× slower; Winch 7.6× faster for 1.9× slower. On SPECint 2017 TPDE compiles
  14 to 18× faster than LLVM 20 at -O0, and copy-and-patch 20×.
- **onepass README, 2026-12-13** [S 16]: SQLite as 1.12 MB of Wasm, one thread of an M5 Pro. Cranelift
  (Wasmtime 51.0.1) 467 ms or 2.4 MB/s; Winch 58 ms, 19 MB/s; V8 Liftoff 23 ms, 48 MB/s; onepass 9 ms,
  122 MB/s.
- **CGO 2024** [S 15]: 6,678 database-query functions, Cranelift of 2023. 160 µs a function on a Xeon 6338,
  91 µs on an M1: a third and a sixth less than LLVM's cheap mode, 18× a direct emitter's on the Xeon.
- **Cranelift's author, 2026-04-09** [S 17]: on Sightglass (machine not given; read off a plot) the default
  pipeline takes 1.28× the compile time of no optimisation, for 0.85× the run time.
- **are-we-fast-yet, run of 2026-12-23** [S 18]: callgrind, x86-64, `speed`. Small modules cost 6,000 to
  18,000 host instructions per byte of Wasm [P].

**Embedders in 2026,** by their own accounts:

- **Teramim,** Guile's VM [S 19]: 0.138, `none`, `Tail`, r15 pinned, frames on the VM's stack; the nearest to
  our design. 25 to 50 µs per bytecode instruction, each 33 CLIF instructions; so 0.8 to 1.5 µs [P] and 650
  to 930 bytes per CLIF instruction. `speed` gained nothing; `single_pass` crashed.
- **FastEmu,** a JVM [S 22]: 0.137.1, `speed`. 25 µs per bytecode instruction, half of it in register
  allocation. With `none` and `single_pass` 11 µs, for code 2.8× larger and loops 2 to 4× slower.
- **catallaxy** [S 21]: 0.136, `speed`, M-series. 7 to 16 µs per bytecode word [P].
- **weavepy,** Python [S 20]: `none`. 11,000 host instructions and about 1.2 KB per CLIF instruction.
- **mutsu,** Raku [S 25]: `speed`, callgrind. 120,000 host instructions per bytecode operation: 39% register
  allocation, 24% e-graph.
- **temen** [S 26]: 640,000 IR instructions, one thread. 23 µs each at first; about 8 µs without the verifier
  and needless block parameters [P].
- **velt** [S 24]: debug builds, x86-64. The verifier took 20 to 24%; `single_pass` saved 12 to 14% more, for
  programs 1.2 to 1.7× slower.
- **paludarium** [S 23]: `none`, EPYC 7763. `single_pass` compiled 27 to 50% faster, for code twice as large
  and programs up to 41% slower. `speed` made short programs up to 12% slower.

**Cost follows the IR you build.** Sharing slow paths later cut Teramim's CLIF per bytecode instruction by 42%
on its test set. In temen 99% of 3.2 million block parameters only forwarded a value; dropping them took a
compile from 14.6 to 9.8 s. Paludarium compiled three times faster with guest registers in memory rather than
in `Variable`s, but FastEmu found that reloading locals after each helper call compiled 24% slower.

**Size needs a cap.** Several quadratic cases were fixed only in late 2026 (#15264, #15266, #15633). Teramim
needed 470 MB and 1.5 s for one body of 12,891 instructions [S 19].

**Other anchors.** Copy-and-patch compiled 4.9 to 6.5× faster than Liftoff in 2021 (i7-7700HQ) [S 29]. In
2023 V8 put Maglev at ten times Sparkplug's compile time and a tenth of TurboFan's [S 30]. rustc's team aims
to double its Cranelift backend's speed in 2026 [S 31].

**Break-even** [P]. At 10 to 50 µs per bytecode instruction and 1 to 2 ns saved per execution, an instruction
must run 5,000 to 50,000 times. FastEmu waits for 10,000 calls or 8,192 back-edges, and a compile thread cut
its main thread's wait for 44 methods from 361 to 28 ms [S 22].

## 5. Code quality

- **libsodium,** 96 tests, Ryzen 7700, 2026-12-18 [S 27]: Wasmtime 48.0.11, Wasmer with Cranelift and wasm2c
  lie within 2% of each other, just under 2× native. Wasmer with LLVM is at 1.8×, about 10% ahead [P].
- **onepass,** 14 programs, M5 Pro, December 2026 [S 16]: against clang -O2, Cranelift 1.21×, onepass 1.52×,
  Liftoff 2.57×, Winch 3.12×.
- **Database queries,** 2024 [S 15]: 12% (Xeon) and 27% (M1) slower than optimising LLVM [P].
- **SPEC CPU 2017 subset and PolyBench/C,** 2022, Xeon Gold 6230R and ThunderX2 [S 28]: WAVM (LLVM) first,
  then Wasmtime, V8's TurboFan close behind. The README's 2% behind TurboFan and 14% behind WAVM date from
  2020 [S 3].
- **Dynamic languages.** pyre runs the same traces through Cranelift and its own assembler backend: Cranelift
  is 1.37× slower on nbody, 0.94× on nested loops (Apple Silicon, 2026-08-27) [S 40]. Neon's spike (Apple
  arm64, 2026-10-07) sped a call-heavy `fib` by 23% with inline arithmetic on VM-stack values, and 8× with
  native calls on raw integers [S 39]. The call sequence matters more than the generator [I].

## 6. Dependency footprint

- **Crates** [P, S 1]: codegen, frontend and native 0.139.1 need 32 crates on aarch64 macOS and 31 on x86-64
  Linux (0.138.2: 32), about 28 of them new to our lock file. With module and jit: 41 and 39.
  - Cranelift's: codegen, frontend, native, entity, bforest, bitset, control, codegen-shared, assembler-x64;
    for the build, codegen-meta, isle, srcgen, assembler-x64-meta.
  - Others: regalloc2, target-lexicon, gimli, wasmtime-internal-core, hashbrown (twice), indexmap,
    equivalent, foldhash, allocator-api2, fnv, libm, log, rustc-hash, smallvec, bumpalo, arbitrary, heck,
    mach2.
  - module and jit add themselves, wasmtime-internal-jit-icache-coherence, region, memmap2, libc, anyhow,
    bitflags 1 and a second mach2.
- **Size:** 3.2 MB compressed, 267,000 lines of Rust [P].
- **Features:** `std`, `unwind`, `host-arch` and `timing` by default; `all-arch`, `disas` and `trace-log` on
  request. The sister crates ask for `unwind`, so gimli stays. A build script compiles the ISLE rules [S 1].
- **Cost, as reported:** catallaxy's clean release build went from 21 to 41 s, its code by 1.1 MB (M-series)
  [S 21]. Fission's removal saved 17% of build CPU (595 to 495 s), 2.7 MB and 29 packages [S 37]. FastEmu
  gained 5.3 MB (Windows) [S 22].
- **`unsafe`** [P, S 6]: cranelift-codegen has 88,409 lines with two blocks and two functions; frontend,
  module and entity have none. cranelift-jit has 42 blocks in 1,284 lines.
- **`no_std`, aborting:** codegen, frontend and module are `no_std` with a `std` feature; cranelift-jit is
  not [S 6]. Under `panic=abort` a compiler panic ends the process; our profiles unwind.

## 7. Who uses it, and who left

**In use, December 2026** [S 41 unless noted]:

- Wasmer 7.6.0 (default compiler), Deno 2.9.10 (FFI, on 0.117) [S 32], rustc's nightly backend, and Roto in
  NLnet Labs' BGP engine. RustPython and rbpf have it behind options.
- Lisps: Steel, on 0.119, on in its command since March 2026 (first release in August), with two open bugs, an
  AArch64 crash that goes away
  with the JIT off and an SELinux refusal of executable heap memory [S 33]; Elle; and scheme-rs, which left
  LLVM for it in August 2025 and starts about 60% faster [S 34].

**Left:**

- **Teramim** (Guile's VM, 2026-12-19) [S 19]: copy-and-patch stencils. Over 79 programs 1.18× slower on
  geometric mean, peak memory 0.76×, compiling about 100× cheaper (25 ms against 3,075 on one program).
- **weavepy** (Python, 2026-11-12) [S 20]: a one-pass emitter behind Cranelift's builder names. Compile cost
  about a quarter, threshold 2,000 to 500, run time 0.99× warm and 0.94× cold, peak memory 0.86×, binary 6 MB
  smaller (33 programs, x86-64 macOS).
- **rsdag** (2026-09) [S 36]: its own emitter, 25 to 97× faster to compile, equal run time on straight-line
  floating point.
- **Fission** (2026-12-02) [S 37]: back to the interpreter; the JIT was not worth its build cost and bugs.
- **SpiderMonkey** (removed 2022-07-28) [S 35]: both teams found the integration the wrong shape, and a stale
  copy blocked upgrades. In 2021 a team member had cited performance and churn.
- **revmc, svod, pleon** (2026) and **DataFusion** (2023) chose LLVM or no JIT, for i256, vector maths, speed
  or lack of use [S 41].

## What this means for the design

1. **Version.** Start on `=0.138.2`. Move to 0.140 after 2027-01-20, with Rust 1.98 or later: it brings
   #15690 and effect sets on signatures. Skip 0.139 at `speed`. The fallback is 0.135, to August 2028, with
   little beyond security fixes. Never stay on an expired line.
2. **Watch by hand.** Check Wasmtime's advisories weekly. Budget about 250 changed lines a year.
3. **Depend on codegen, frontend and native only.** Own the code memory, make every call indirect, assert
   that `relocs()` is empty, and never use heap memory for code. Keep an `mprotect` path for macOS virtual
   machines, and test `MAP_JIT` on a real Mac.
4. **Correct `contract/jit.md`:** frame pointers on for x86-64, off for aarch64; four instructions per x86-64
   fragment.
5. **Tag every memory access with an alias region,** or stay at `none`: from 0.139 regions are not optional.
6. **Tier 1 at `none` with the default allocator first.** Measure `speed` and `single_pass` on our own
   fragments.
7. **Shrink the IR.** Cap body size, share slow paths and exits, seal blocks early, and give `Variable`s only
   to registers live inside a fragment.
8. **Thresholds** start in the thousands, scaled by size, or compile on a second thread. Drop a `Context`
   after an unusually large body.
9. **Tests.** In one lane compile every body on first call and compare with the interpreter, on real aarch64
   too, with the verifier and `regalloc_checker` on.
10. **Hedge.** Put the lowering behind a small builder interface. Suggested kill criterion: fragments that
    cost over 25 µs per bytecode instruction, or compiling that adds a quarter to peak memory, send the plan
    to stencils [I; the numbers are the owner's to set].

**Updates to the older records**

- A poll that is a safepoint is now expressible: `interrupt_poll` (#14579, 0.138), in `tail` functions only.
  `GC_PRD.md` §3 and `cranelift-gc.md` §2.1 say it is not. With #15606 open, keep the planned polls.
- Hosts can implement `JITMemoryProvider` since 0.134. That weakens the `MAP_JIT` half of decision 20's case,
  not the freeing half.

## Not found or not verified

- Any official time or memory figure per CLIF instruction or function.
- Build time and binary size on this project's own machine: builds were out of bounds.
- A 2025–2026 comparison with TurboFan, or an absolute compile speed for Sparkplug.
- Whether #15690 will be backported to 52.
- The machines behind Teramim's, mutsu's and weavepy's compile costs.
- A 00f.net post of 2026-12-23 on JavaScript in Wasm: the site did not resolve and no archive had it.
- Teramim's per-program results page would not open.

## Sources

All read on 2026-12-23; the date given is the source's own.

1. https://crates.io/api/v1/crates/cranelift-codegen, and the other crates: versions, MSRV, dependencies.
2. https://docs.wasmtime.dev/stability-release.html: release process (undated).
3. https://github.com/bytecodealliance/wasmtime/tree/v52.0.1/docs: `stability-tiers.md`, the coding
   guidelines and the vulnerability policy; and `cranelift/README.md` (2026-12-22).
4. https://github.com/bytecodealliance/wasmtime/releases: 40.0.0 to 52.0.1 (2025-12-22 to 2026-12-22).
5. https://github.com/bytecodealliance/wasmtime/issues: each `#N`, and the release branches' commits.
6. https://github.com/bytecodealliance/wasmtime/tree/v52.0.1/cranelift: source and file tests (2026-12-22).
7. https://github.com/rust-lang/rustc_codegen_cranelift: upgrade commits (2025-12 to 2026-12).
8. https://github.com/bytecodealliance/wasmtime/security/advisories (to 2026-12-22).
9. https://github.com/advisories and https://github.com/rustsec/advisory-db: entries per crate.
10. https://github.com/wasmerio/wasmer/issues/7117 (2026-10-26), and the 7.6.0 release (2026-12-04).
11. https://bytecodealliance.org/articles/wasmtime-security-advisories (2026-04-09).
12. https://github.com/bytecodealliance/wasmtime/blob/v52.0.1/cranelift/isle/veri/README.md (2026-12-22).
13. https://arxiv.org/abs/2606.26977: CLIR (2026-06-25).
14. https://home.cit.tum.de/~engelke/pubs/2602-cgo1.pdf: TPDE (CGO 2026).
15. https://home.cit.tum.de/~engelke/pubs/2403-cgo.pdf: compile-time back ends for queries (CGO 2024).
16. https://github.com/ivasmigins/onepass: README (2026-12-13).
17. https://cfallin.org/blog/2026/04/09/aegraph/ (2026-04-09).
18. https://github.com/bytecodealliance/are-we-fast-yet: run 00298 (2026-12-23).
19. https://github.com/ruliana/Teramim: `docs/architecture.md`, `docs/memory-plan.md` at e24c6f967; pull
    requests 92 and 109 (2026-12-19).
20. https://github.com/weavefoundry/weavepy: `docs/PERFORMANCE-PROGRESS.md`; pull request 107 (2026-11-12).
21. https://github.com/CodingAnarchy/catallaxy/blob/main/experiments/jit/README.md (2026-10).
22. https://github.com/fzn0x/FastEmu/blob/main/docs/architecture/jvm.md (2026-12-02); pull request 119
    (2026-11-28).
23. https://github.com/aletheia-works/paludarium/blob/main/docs/design/decisions.md (2026-12).
24. https://github.com/velt-lang/velt/pull/2799 (2026-11-11).
25. https://github.com/tokuhirom/mutsu/issues/19631 (2026-11-29).
26. https://github.com/theSherwood/temen/issues/2448, 2449, 2450 and 2482 (2026-10).
27. https://00f.net/2026/12/15/clever-wasm-libsodium-benchmark/, at web.archive.org (updated 2026-12-18).
28. https://www.pure.ed.ac.uk/ws/portalfiles/portal/296056934/Leaps_and_bounds_SZEWCZYK_DOA02092022_AFV.pdf
    (IISWC 2022).
29. https://arxiv.org/abs/2011.13127: copy-and-patch (OOPSLA 2021).
30. https://v8.dev/blog/sparkplug (2021-05-27) and https://v8.dev/blog/maglev (2023-12).
31. https://goals.rust-lang.org/2026/improve-cg_clif-performance.html (2026).
32. https://github.com/denoland/deno/blob/v2.9.10/ext/ffi/turbocall.rs (2026-12-22).
33. https://github.com/mattwparas/steel: pull request 637, issues 671 and 722 (2026-03 to 2026-10).
34. https://github.com/maplant/scheme-rs/pull/152 (2025-08-21).
35. https://bugzilla.mozilla.org/show_bug.cgi?id=1781425 (2022-07-26);
    https://news.ycombinator.com/item?id=25851259 (2021-01-20).
36. https://github.com/milanofthe/rsdag/issues/44 (2026-09).
37. https://github.com/fission-systems/Fission/pull/1607 (2026-12-02).
38. https://github.com/freenet/freenet-core/pull/6873 (2026-12-20).
39. https://github.com/patbuc/neon/issues/522 (2026-10-07, rewritten 2026-12-19).
40. https://github.com/pyre-lang/pyre/issues/245 (2026-08-27).
41. Manifests and issues on github.com: wasmerio/wasmer, NLnetLabs/roto and rotonda, RustPython/RustPython,
    qmonnet/rbpf, elle-lisp/elle (pull request 1409), paradigmxyz/revmc (issue 170), npatsakula/svod (24),
    dak2/pleon (14), apache/datafusion (6164).
