# Alternatives to a Cranelift JIT, judged for a small Rust project

Record of 2026-12-23; everything cited was read that day. Tags: **[S n]** read at source *n* of the list at
the end; **[R n]** reported there, not checked further; **[I]** my inference; **[P]** computed or counted
here. Paths without a link are in this repository (a8469135, or this study's own `PRD/study/jit/`) and were
read. "The contract" is `PRD/GC_PRD.md` §11.2, §13 and §14: fragments joined by tail calls, a pinned register,
Scheme values only in VM frames at suspension points, no native stack walking, our own code memory.

**Versions read.** Rust 1.100.1 (2026-11-27; this repository pins 1.97.1). Cranelift 0.139.1 (2026-12-22) and
0.138.2 (2026-12-17). Wasmtime, Winch and Pulley 52.0.1. Wasmi 2.0.6 (2026-12-11). CPython 3.15 (2026-10-09).
Teramim 1.1.3 (2026-12-23). CapyScheme 4.0.0 (2026-11-29). dynasm-rs 5.1.0 (2026-07-22). weval 0.5.2
(2026-12-17). TPDE at 2026-12-21; PHP IR and MIR at 2026-12-23.

## Summary

1. **The interpreter holds the cheapest speed.** Two small changes already made our VM 1.58 times as fast, and
   a compact encoding is predicted to give 2.7 times ([`measurements.md`](../measurements.md) §2, §6). It is also the JIT's input,
   so it comes first.
2. **Threaded dispatch works on stable Rust but is not guaranteed.** `become` is aimed at 2027. Wasmi 2.0
   relies on LLVM turning calls into jumps, with a loop as fallback.
3. **A baseline JIT gains 1.4 to 2.8 times over its own interpreter** in a dynamic language. This study
   predicts 1.4 to 1.8 for ours.
4. **Cranelift's weak point is compile time:** 10 to 36 µs per bytecode in small Rust VMs, against 0.05 to 0.3
   for templates. The planned spike does not measure it.
5. **The project closest to our design left Cranelift on 2026-12-20.** Teramim, a Guile VM in Rust, now copies
   machine-code templates written in Rust: code 1.18 times slower for about 100 times less compile time. Only
   building the templates needs a nightly compiler.
6. **For tier 1, Cranelift and such templates are level on today's evidence.** Build both in the spike and let
   the numbers decide. If only one can be built, take Cranelift, which can also serve a tier 2.
7. **Of the C and C++ back ends, PHP's IR fits best**, then MIR. TPDE lacks macOS, LLVM and GCC compile too
   slowly, and QBE has no JIT.
8. **No meta-compiler lets a Rust VM keep one definition of its semantics today.** One set of templates can
   produce both the interpreter and the first tier, as one Rust Scheme does.
9. **Native code on disk is a later step.** Start-up is 9 to 11 ms, which a bytecode cache or a boot image
   addresses.

## 1. A faster interpreter

### 1.1 The distance to other Schemes

On an M4 Pro our VM takes 1.89 times as long as Gauche, 25 times as long as Chez and 0.55 times as long as
Chibi ([`measurements.md`](../measurements.md) §1). Gauche has no JIT, so a factor of about two is open to interpretation alone. In
a public run (Intel i3-N305, 2026-02-03, 52 tests), with Gauche at 1, Guile scores 2.9 with a template JIT,
Gambit 6.3 through C, and Chez 7.6 [P from S 1].

### 1.2 Tail calls in Rust

- `become` is still marked incomplete; `extern "rust-preserve-none"` (since 1.95) and `extern "tail"` (1.98)
  are unstable, on x86-64 and aarch64 only [S 2]. The RFC is not accepted: stabilization waits for good LLVM
  support on every target [S 3], and the project-goal lead aims at 2027 [S 4]. rustc's Cranelift back end
  rejects `become` [S 2].
- Known problems on x86-64: an LLVM miscompile, now fixed [S 4]; needless spills [S 5]; and wrong code for an
  indirect call that uses all twelve `preserve_none` argument registers, because rustc drops LLVM's error
  [R 9]. On aarch64 I found only one project that got slower [S 9].
- An LLVM RFC of 2026-10-29 proposes `tail_chaincc`: `preserve_none`'s registers with reliable tail calls, for
  Rust too [S 14].
- **The stable route.** Wasmi's build script selects tail-call dispatch only for listed architectures and
  optimized builds without debug assertions; before that, a debug build overflowed the native stack [S 6].
  Pulley keeps its tail-call loop off by default [S 7].

### 1.3 What others measured

| Project | Change | Result | Machine, date |
|---|---|---|---|
| CPython 3.14 (C) | computed goto to tail calls | 1–5% faster; most of the claimed 10–15% was an LLVM 19 regression | i5-13500 and M1, 2025-03-09 [S 8] |
| CPython 3.15, MSVC | `switch` to tail calls | 15–20% faster, pyperformance | Ryzen 7 5800X, 2026-10 [S 8] |
| Uxn VM (nightly Rust) | `match` to `become` | 1.6–2.0× on M1, about 1.5× on x86-64 [P] | 2026-04-05 [S 5] |
| ethrex EVM (nightly Rust) | loop to `become` with `rust-preserve-none` | 3–6% less time replaying blocks | Ryzen 9 7950X3D, 2026-12-06 [S 10] |
| vibegraph (nightly Rust) | `match` to `become` | 1.5–11% slower; 0–6% on aarch64 with `rust-preserve-none` | Cascade Lake, M3 Max, 2026-09-24 [S 9] |
| Plush (stable Rust, `match`) | 24-byte enum stack code to register code in 64-bit words | 1.55×; 1.94× with fused and immediate forms | M5, 2026-09-02 [S 12] |
| Wasmi 1 to 2 (stable Rust) | new encoding, accumulators, fusion and threading | 2.2× | M2 Pro, 2026-09-01 [S 6] |
| LuaJIT Remake (Deegen, C++) | whole design, six values in registers | 2.8× PUC Lua, 1.3× LuaJIT's assembly interpreter | i7-12700H, 2024-11 [S 13] |

Wasm interpreters lay within about 2× of Wizard's in 2023 [S 15]. Fusion can fail: ethrex's fused pairs won
microbenchmarks and lost slightly on real blocks [S 10]. One inlined `match` beat a loop over handler pointers
by 5–20% in a JavaScript engine on stable Rust (Apple silicon, 2026-12-14) [S 11].

[I] Reshaping the instruction stream gained more, and more reliably, than the dispatch technique. Our own
fusion work agrees: `tak` −28%, `nboyer` −16% in time (M-series Mac, August 2026,
`PRD/TRACK_P_PERFORMANCE_PRD.md`:550).

### 1.4 What it would mean here

- `Instruction` is an enum of up to 40 bytes with 57 variants [P], and call arguments sit in a separate `Vec`
  (`crates/patina-vm/src/types/instruction.rs:771`). A 64-bit word with arguments in consecutive registers
  would save that load and make the code serializable [I].
- Each step is an out-of-line call that returns a `Result` through memory
  (`crates/patina-vm/src/runtime/vm_state.rs:2985`). Inlining it gave 1.35 times; compiling `let` in place as
  well gave 1.58 (36 programs, `measurements.md` §2). Do these first.
- A tail-call loop can follow in Wasmi's way, with at most six integer arguments on x86-64, and the `match`
  loop kept for debug builds, Miri and `gc-check`. In two kernels, C threaded by tail calls took 15 to 25%
  fewer cycles than one `match` loop in Rust (`measurements.md` §3).
- The compiler can undo the work. Rust 1.92 merged two dispatch sites in another VM and cost it 30%. Splitting
  Wasmi's merged sites raised its CoreMark score from about 2,800 to over 4,200 (M2 Pro) [S 6].
- The study predicts 2.7 times from the whole redesign. Wasmi's 2.2 times is the closest precedent: its
  version 1 already addressed slots from a `match` loop, as we do [I].

## 2. Copy-and-patch

**Method.** A compiler builds one function per operation ahead of time. Operands and successor are external
symbols, so relocations mark the bytes to patch. The original needs Clang and the GHC calling convention
[S 16]; CPython needs LLVM 21 to build [S 8].

**CPython.** Its JIT gained 7–8% in 3.15 (x86-64 Linux) and 11–12% (AArch64 macOS, over the tail-calling
interpreter), geometric means [S 8]. On 2026-12-15 the Steering Council decided to remove it from `main`, six
months after asking for a formal proposal. It named no technical fault [S 17].

**Against other compilers.** In 2021 its code was 2.6% slower on CoreMark and 4.6% faster on PolyBenchC than
Cranelift's in Wasmer 1.0 (i7-7700HQ) [S 16]. A 2025 comparison is less kind: against LLVM `-O0` it compiled
18.6 times faster, for code 2.4 times slower and 4.4 times larger (Xeon Gold 6430, SPECint 2017) [S 18].

**From Rust: Teramim** [S 20]. It runs Guile's compiler output on a register VM in Rust, with compiled code on
the VM's own frames, as our contract has it, but non-tail calls nest on the native stack. It is three weeks
old and, by its README, written by AI agents without human code review. It is LGPL-3.0: a method to study, not
code to take.

- **The trade.** On 2026-12-20 templates replaced its Cranelift tier. Over 79 programs on one x86-64 cloud VM,
  code became 1.18 times slower and peak memory fell to 0.76. Compiling the `compiler` benchmark took 25 ms
  instead of 3,075, or about 0.3 instead of 36 µs per bytecode [P]. The JIT is 2.7 times as fast as the
  interpreter (same programs, aarch64 runner).
- **The toolchain.** Since 2026-12-23 the 165 templates are Rust functions that use `become` and
  `rust-preserve-none`. A pinned nightly compiles them for both architectures, the tables (1.7 MB) are
  committed and checked in CI, and the VM builds with stable Rust. Speed equals that of the earlier C
  templates.
- **The size.** About 4,200 lines, against 4,400 for the Cranelift tier [P], for Linux on both architectures
  and Apple silicon.
- **The care it takes.** A seventh pinned register, or a slow path that rejoins the fast one, made LLVM save
  registers on the fast path; avoiding that gave about 20% on aarch64. Machine code is bulky: 9.2 MB for
  `compiler` on x86-64.

The `copypatch` crate (0.2.0-rc.5) does the same in a build script, on nightly [S 19].

**Verdict [I].** Practical, with one young precedent. It leaves room for Cranelift too: `preserve_none` passes
its fourth argument in r15 on x86-64 and its second in x21 on aarch64 [S 14], the registers Cranelift pins.
Code from both could tail-call each other, sharing only the Mutator and the VM frame.

## 3. Assemblers and a template JIT of our own

| Tool | State | Architectures | Remark |
|---|---|---|---|
| dynasm-rs 5.1.0 | MPL-2.0, last commit 2026-12-11 | x86-64, aarch64, riscv | stable Rust; about 8 new crates [P]; `MAP_JIT` support an open issue since 2022 [S 22] |
| onlineasm 0.4.6 | BSD-3-Clause, 2026-11-16, one author | x86-64, aarch64, riscv64 | one portable source, after JavaScriptCore's offlineasm; stable Rust; about 20 crates [P] [S 55] |
| cranelift-assembler-x64 | Apache-2.0 with LLVM exception | x86-64 only | no aarch64 counterpart [S 23] |
| Winch's MacroAssembler | internal to Wasmtime | x86-64, aarch64 | shaped for Wasm; tail calls since 2026-09-22 [S 23] |
| iced-x86 1.22 | MIT, 2026-10-31 | x86 only | |
| AsmJit | Zlib, C++ | x86, aarch64 | suspended 2026-01 for lack of funds; a grant since 2026-08 [S 24] |
| sljit | BSD-2, C, active | many | has tail calls [S 24] |
| Lightening | LGPL-3.0, C, Guile's | x86-64, aarch64 | last commit 2025-01-29 [S 24] |

**Speed.** Baseline tiers over their own interpreters: V8's Sparkplug 1.41 times on Speedometer and 1.45 on
JetStream, without the optimizing tier (2023) [S 25]; LuaJIT Remake 1.65 [P from S 13]; YJIT 3.4, which also
specializes, 1.92 on headline benchmarks (x86-64, 2025-01) [S 26]; JavaScriptCore 2.3 (2020) [P from S 25];
Guile 2.8 on the R7RS benchmarks (2026-10, [`scheme-compilers.md`](scheme-compilers.md) §1).

**Compile speed.** 0.05 µs per bytecode in LuaJIT Remake [P from S 13], and 0.07 in a hand-written x86-64
template JIT for a D VM with 40-byte instructions like ours [P from S 21].

**Effort.** Two Rust projects of 2026 cover both architectures from one source. CapyScheme writes each opcode
once, in `onlineasm`: 12,600 lines of templates, macro-assembler and JIT [P from S 55]. WeavePy, a Python
under Apache-2.0, put a one-pass generator of 7,600 lines behind Cranelift's own builder names. It matched
Cranelift when warm (0.99 of the time), needed 0.86 of the peak memory and compiled at about a quarter of the
cost (33 programs, x86-64 macOS, 2026-11-03) [S 27]. YJIT, which specializes, is 1.4 MB of Rust [P from S 26].
[I] For our 57 instructions expect 4,000 to 8,000 lines, mostly `unsafe`.

**Fit.** Complete: registers, jumps and memory are ours to choose.

## 4. TPDE

TPDE is a C++ framework for single-pass back ends, Apache-2.0 with LLVM exception, active, without a release.
It targets ELF only, on x86-64 and AArch64; a macOS port is in preparation. Its LLVM back end accepts only the
C calling convention [S 28], so neither the tail convention nor a pinned register passes through it. The
paper's Cranelift IR front end, about 4,000 lines [S 18], is not in the public repository that I could find.

Whole functions from Sightglass and PolyBench, no IR optimization, x86-64 Xeon Gold 6430, May 2025
[S 18; P for the ratios]:

| Back end | Compile speed, Cranelift = 1 | Code speed, Cranelift = 1 |
|---|---|---|
| Cranelift, default allocator | 1 | 1 |
| Cranelift, single-pass allocator | 1.6 | 0.47 |
| TPDE | 4.3 | 0.61 |
| Winch | 7.4 | 0.53 |

[I] The second row matters most here. Cranelift's fast allocator saves about 37% of compile time and gives up
half of the code speed. Both effects should shrink in short fragments. It was also out of Wasmtime's fuzzing
from October 2025 to May 2026, and a wrong-value bug has been open since 2026-11-19 [S 29]. The paper's 2026
version puts TPDE at 4.9 and Winch at 7.6 ([`cranelift-project.md`](cranelift-project.md) §4).

## 5. LLVM, GCC, MIR, QBE, PHP's IR

Umbra compiling TPC-DS (scale 10) queries, seconds to compile and to run, 2023 versions [S 30]:

| Back end | x86-64 (Xeon Gold 6338) | aarch64 (M1) |
|---|---|---|
| interpreter | 0.03 / 15.40 | 0.02 / 64.55 |
| own single-pass emitter | 0.06 / 4.83 | none |
| Cranelift | 1.07 / 4.62 | 0.61 / 16.37 |
| LLVM, optimized | 11.36 / 4.12 | 5.86 / 12.88 |
| C through GCC 12 | 48.88 / 4.28 | 41.64 / 13.99 |

- **LLVM** (inkwell 0.11.0, 2026-10-20) has every calling convention the contract needs. But it took 11 times
  Cranelift's compile time for 11% less run time on x86-64 [P], and it brings a C++ toolchain and version
  lock-step. No.
- **libgccjit** skips the parsing but not GCC's passes; the last row is 46 times Cranelift's compile time [P].
  Its Rust crate is GPL-3.0 [S 31], which does not suit an MIT project. No.
- **PHP's IR** (MIT, C) fits best of the non-Rust options: its header has tail calls, a `preserve_none`
  convention, reserved registers, guards, snapshots, perf maps and jitdump. Its author reports code at 0.96 of
  `gcc -O2`, compiled up to 40 times faster. But the API is unstable, and at least four wrong-code fixes
  landed on 2026-12-23 alone [S 32].
- **MIR** (MIT, C, 24,300 lines) compiles a C sieve in 278 µs against 12 ms for `gcc -O2` (Ryzen 9 9900X). Its
  README puts 15 small programs at 0.81 to 0.92 of that compiler's speed. It can bind globals to registers and
  has jumping calls and returns. Its last release is from May 2024 [S 33].
- **QBE** 1.3 (2026-06-01) emits assembly text [S 34], so it can serve only ahead-of-time output.
- **Newcomers of 2025–2026.** Beyond TPDE and WeavePy's generator, one of interest: a single-pass x86-64
  generator in 2,500 lines of Rust, in an experimental rustc back end without a licence file [S 35].

## 6. Meta-compilation: one definition of the semantics?

| System | State | Result | Why not here |
|---|---|---|---|
| yk | alpha, x86-64 only, forked LLVM | Lua about 2× PUC Lua; CPython faster than its JIT on 8 of 13 AWFY programs (EPYC 7773X, 2026-11-12) [S 36] | C interpreters only so far |
| weval 0.5.2 | active | SpiderMonkey 2.5× over its generic interpreter, where the native baseline JIT gives 5.4×; PUC Lua 1.84× after three hours' work [S 37] | ahead of time, Wasm to Wasm |
| PyPy 8.1.1, RPython | alive | | the interpreter must be written in RPython [S 38] |
| Truffle | very active | | a rewrite in Java, and a JVM or native image [S 38] |
| pyre | created 2026-10-15 | 1.2–28× CPython 3.14 on ten small programs [S 39] | a port of RPython's tracer that extracts a Rust interpreter; too young |

[I] The answer is no today, but much of the benefit is available more simply. CapyScheme writes one template
per opcode, generic over where operands come from and where control goes. Instantiated twice, it yields the
template interpreter, generated at start-up, and the baseline JIT [S 55]. Short of that, one table can define
each instruction and generate the encoder, decoder, disassembler and liveness facts. CPython will probably
keep its instruction language as the JIT leaves [S 17].

## 7. Compiling Scheme ahead of time

**Prior art.**

- CapyScheme compiled ahead of time through Cranelift until version 3 (October 2026), then went back to
  bytecode with a template JIT. The R7RS benchmarks ran 1.3 times faster on average and start-up got faster;
  arithmetic loops had been faster ahead of time [S 55].
- Chez ties object files to machine type and version. Racket CS interprets the outer part of forms above
  10,000 terms. Guile caches bytecode only, and misses changes to macros from other files [S 41].
- Chicken's `-block` gains speed by assuming that nothing outside the unit, `eval` included, sets a top-level
  variable [S 41].
- Emacs caches libgccjit output per version, reports 2.5 to 5 times over bytecode as usual, and needs
  trampolines for redefined primitives [S 42].
- Wasmtime loads a precompiled module only from the same version, through an `unsafe` call [S 43].

**Lost or kept double.** `eval`, `load`, the REPL and libraries found at run time need the interpreter or a
JIT anyway. Redefinition needs a JIT's guards. Heap addresses cannot be embedded, and GC attributes must be
checked at load (`PRD/study/gc/followup/contract/other.md` §5).

**Gained.** No warm-up, and native speed where executable memory is refused. But output as C, as in Chicken
and Gambit, or as Rust needs that compiler wherever programs are built [I].

**Start-up.** Ours is 9.1 ms for the REPL (2026-08-16), 11.1 ms for a small program (2026-09-30) and 40.8 ms
with two heavy libraries (2026-08-16) (`PRD/TRACK_P_PERFORMANCE_PRD.md`,
`PRD/study/gc/research/threads-patina-cost.md`). A Rust editor cut its start from 85 to 35 ms by keeping V8's
bytecode on disk, keyed by engine version and source hash (2026-11-30) [S 44]. [I] A cache can remove the
reading, expanding and compiling of libraries, so serialize bytecode first. `cranelift-object` could later
turn a Cranelift lowering into object files.

## 8. Rust crates for code memory and debugging

| Crate | What it gives | Judgement |
|---|---|---|
| `cranelift-jit` | memory provider trait; `mprotect` flips; no `MAP_JIT` on `main` [S 45] | the plan's own allocator stands |
| `cit` 0.1.0 (2026-12-17) | 64 KiB slabs, never writable and executable at once, epoch reclamation, `MAP_JIT`, perf map [S 46] | closest to our plan, but one commit by one author: read it, do not depend on it |
| `jit-allocator2` 0.2.9 | port of AsmJit's allocator; frees single blocks; separate read and write views [S 46] | small, little used |
| `wasmtime-internal-jit-debug`, `-jit-icache-coherence` | GDB interface, jitdump; cache flushing [S 45] | internal and unsupported: copy the idea |
| `samply` 0.13.1 | profiler that reads jitdump and perf maps on Linux and macOS [S 47] | useful on both systems |

One measurement supports our own allocator. An ARM emulator replaced `cranelift-jit`'s memory with one packed
region (`MAP_JIT` on macOS, a memfd mapped twice on Linux). Loading a 3 MB bundle became about 5% faster and
memory fell by 11 MB. Publishing no longer needs `membarrier`, which some sandboxes refuse (2026-10-17)
[S 48].

[I] The contract needs no unwind tables, but a native profiler will see only the running fragment, never its
Scheme callers.

## 9. Scores and ranking

### 9.1 The yardstick: what Cranelift cost small Rust VMs

| Project, date | Compile cost | Outcome |
|---|---|---|
| Teramim, x86-64 cloud VM, 2026-12-20 [S 20] | about 36 µs per bytecode, `opt_level=none` [P] | replaced by templates |
| Catallaxy, Apple arm64, 2026-10 [S 49] | 0.1–0.3 ms per function of 6–25 bytecode words, `opt_level=speed` | integers only: 4–10×; not adopted for now |
| FastEmu, machine not given, 2026-11-30 [S 50] | 25–27 µs per JVM instruction; 11 µs with the fast settings, for code 2.8× larger | fast settings only for long methods |
| pimu, 2026-10 [S 51] | per run of about 5 guest instructions: 0.5 ms on x86, 6 ms on a Cortex-A72 | no faster than its interpreter; left off |

**Break-even** [P]. Our VM needs 5.7 ns per bytecode on an M4 Pro (nboyer,
`PRD/study/gc/followup/parallelism/measure.md` §6.1). The table assumes the predicted gains: 2.7 times for a
compact interpreter, and 1.65 more for tier 1. The compile costs come from other machines. Hot code means
bodies entered at least 1,000 times in a run of about 0.12 s: 181 bytecodes in the median program, 5,480 in
`compiler`, the largest (`measurements.md` §1).

| Generator | Cost per bytecode | Executions to repay it, against today's VM | against a compact interpreter | Hot code, median program | Hot code, `compiler` |
|---|---|---|---|---|---|
| Cranelift | 10–36 µs | 2,300–8,100 | 12,000–43,000 | 2–7 ms | 55–200 ms |
| One-pass generator, a quarter of that | 2.5–9 µs | 570–2,000 | 3,000–11,000 | 0.5–1.6 ms | 14–50 ms |
| Templates, code 1.18 times slower | 0.05–0.3 µs | 12–70 | 80–480 | under 0.1 ms | 0.3–1.6 ms |

So compile time hardly matters to the median program, and dominates a short run with a broad hot set. Our
fragments average 7.5 bytecodes (`measurements.md` §5), so a fixed cost per Cranelift function would weigh
more than in these projects [I].

### 9.2 Scores

From 1 (worst) to 5 (best) [I]. A 1 in fit or platforms rules the option out whatever its sum.

| Option | Compile speed | Code quality | Effort | Dependency risk | Platforms | Fit | Sum |
|---|---|---|---|---|---|---|---|
| Faster interpreter | 5 | 2 | 4 | 5 | 5 | 5 | 26 |
| Own templates, stable Rust | 5 | 3 | 2 | 4 | 5 | 5 | 24 |
| Copy-and-patch, templates in Rust | 5 | 3 | 3 | 3 | 4 | 5 | 23 |
| Cranelift | 2 | 4 | 3 | 3 | 5 | 5 | 22 |
| PHP IR | 4 | 4 | 3 | 2 | 5 | 4 | 22 |
| MIR | 4 | 4 | 2 | 2 | 5 | 3 | 20 |
| LLVM | 1 | 5 | 3 | 1 | 5 | 4 | 19 |
| QBE | 2 | 3 | 3 | 3 | 5 | 1 | 17 |
| TPDE | 5 | 3 | 2 | 2 | 2 | 2 | 16 |
| libgccjit | 1 | 5 | 3 | 1 | 4 | 2 | 16 |
| RPython or Truffle | 3 | 5 | 1 | 2 | 4 | 1 | 16 |
| weval | 1 | 3 | 3 | 3 | 3 | 1 | 14 |
| yk | 3 | 4 | 3 | 1 | 1 | 1 | 13 |

The three rows after the first lie within the error of such scores. Copy-and-patch loses a platform point
because Teramim has not shown it on x86-64 macOS. Ahead-of-time output is an addition to one of these, not a
rival, so it has no row.

### 9.3 Ranking

1. **A faster interpreter**, before any JIT. It helps cold code, both platforms and every later tier.
2. **Tier 1: Cranelift and templates written in Rust, level.** Cranelift is mature, needs only stable Rust,
   makes better code and can also serve a tier 2. Templates compile about 100 times faster, need less memory
   and no crates, and took no more code in the one project that built both. If the spike can build only one,
   take Cranelift, for which the plan is prepared.
3. **Templates or a one-pass generator in stable Rust**, if Cranelift fails its gate and a pinned nightly is
   refused.
4. **PHP's IR**, then MIR, only if these fail and the owner accepts C in the build.
5. **TPDE** after macOS and a public Cranelift IR front end.
6. No: LLVM, libgccjit, QBE as a JIT, and every meta-compiler.

**What would change this.**

- Cranelift above about 20 µs per bytecode on our fragments (150 µs for an average one), verifier off:
  templates take tier 1. Teramim measured 36 on a cloud machine, so this may well happen.
- Cranelift below that, with code at least 1.2 times as fast as templates on our fragments: Cranelift takes
  it. [I] Fragments that store their values at every call leave a register allocator little to gain.
- A firm plan for a tier 2 that unboxes: Cranelift gains, serving both tiers.
- `become` and a `preserve_none` convention stabilized: the nightly pin goes, and templates gain. If Rust
  drops them, new templates need Clang.
- Cranelift dropping `enable_pinned_reg`, or a `tail`-convention bug left unfixed: templates.

## What this means for the design

- **Insert an interpreter stage before the JIT:** first the inlined dispatch and `let` in place, then the
  encoding, then threading. Resume points and liveness maps are named by `(code, pc)`, so the encoding must
  settle before the ABI freezes.
- **Judge tier 1 against the improved interpreter.** The GC study's model assumes a JIT 5 to 10 times faster
  than today's VM (`measure.md` §6.1). This study predicts 3.6 to 4.9 times, of which the interpreter alone
  gives 2.7. The roadmap's 10 to 100 times describes integer loops.
- **Spend first on the call sequence.** Neon's inline arithmetic made a loop 11 times faster but took only 23%
  off `fib` (Apple arm64, 2026-10) [S 40], and Boa's prototype paid about 200 ns for each call through a
  helper (2026-03) [S 52]. Emit call, return and the entry check inline.
- **Extend the stage-6 spike.** Build the same ten or so bytecodes with both generators. Measure µs per
  bytecode and per fragment, code size and speed, with both of Cranelift's allocators, on an M-series Mac and
  an x86-64 machine. Turn the verifier off; it was a third of compile time in one project [S 48]. Before
  giving Cranelift up, try one function for each code object, with a `br_table` on the resume index at its
  entry [I].
- **Derive the tier-up threshold from the measured cost**: thousands of entries for Cranelift, about a hundred
  for templates. Keep the counter's slow path out of line: an inline hook in neon's call path slowed its
  interpreter by 23–31%, an out-of-line one by 2–3% [S 40].
- **Keep the lowering behind a narrow interface.** WeavePy changed the generator under three JITs because the
  new one kept Cranelift's builder names [S 27].
- **Pin Cranelift with care.** 0.139.1 needs Rust 1.98; 0.138.2 needs 1.97 and works with today's pin [S 54].
  It is Apache-2.0 with LLVM exception and brings about 28 new crates ([`cranelift-project.md`](cranelift-project.md) §6). Wasmtime
  ranks its use elsewhere as tier 3, with far less testing and fuzzing [S 23].
- **Interpret when executable memory is refused:** Steel, a Scheme with a Cranelift JIT, panics under SELinux
  [S 53]. Emit jitdump and a perf map from the first version, since samply reads both on our two systems.
- **Serialize bytecode for start-up**, keyed by content, imported libraries and version.

## Not found or not verified

- scheme-rs and CapyScheme 2 used fragments on Cranelift ([`cranelift-languages.md`](cranelift-languages.md)),
  but I found no compile cost for them. All costs above are for whole functions or short traces.
- Our VM on x86-64, and any Cranelift output or template for it. I ran nothing myself.
- The figures of Teramim, WeavePy and the other small projects are their authors' own, some written with AI
  help. I reproduced none. Teramim's bytecode count comes from an older document than its compile times.
- No published measurement separates encoding, fusion and dispatch for a Scheme VM in Rust. This study's own
  covers two kernels.
- TPDE's Cranelift front end, its tail calls, and its macOS date.
- PHP IR's tail calls together with reserved registers: both are in the header, but I found no test of the
  pair.
- Whether macOS needs a signature on cached native code that we load.
- Deegen's journal version, and wasm3's current speed.

## Sources

All read on 2026-12-23. Dates are those of the page, release or last change.

1. https://ecraven.github.io/r7rs-benchmarks/ and `all.csv`; run script in
   https://github.com/ecraven/r7rs-benchmarks. 2026-02-03
2. https://github.com/rust-lang/rust `compiler/rustc_feature/src/unstable.rs`;
   https://github.com/rust-lang/rustc_codegen_cranelift `src/base.rs`. Current source
3. https://github.com/rust-lang/rust/issues/112788, tracking issue with measurements in its comments. To
   2026-11-03
4. https://trifectatech.org/blog/tail-calls-project-goal/. 2026-04-14
5. https://www.mattkeeter.com/blog/2026-04-05-tailcall/. 2026-04-05
6. https://wasmi-labs.github.io/blog/posts/wasmi-v2.0/ (2026-09-01); https://github.com/wasmi-labs/wasmi
   `crates/wasmi/build.rs`; issue 2039 (2026-09-09)
7. https://github.com/bytecodealliance/wasmtime/tree/main/pulley, README and `src/interp/tail_loop.rs`.
   2026-12-22
8. https://blog.nelhage.com/post/cpython-tail-call/ (2025-03-09);
   https://docs.python.org/3.15/whatsnew/3.15.html (2026-10)
9. https://github.com/nsmith-/vibegraph/pull/9, unmerged. 2026-09-24
10. https://github.com/lambdaclass/ethrex/pull/7774, merged 2026-12-06, and pull 7778
11. https://github.com/0x00-Community/j8/pull/159, merged. 2026-12-14
12. https://pointersgonewild.com/2026-09-02-plushs-new-register-based-interpreter/;
    https://github.com/maximecb/plush. 2026-09-02
13. https://arxiv.org/abs/2411.11469, Deegen and LuaJIT Remake. 2024-11
14. https://discourse.llvm.org/t/rfc-tail-chaincc-a-maximum-efficiency-tail-call-convention/92661
    (2026-10-29); https://github.com/llvm/llvm-project `X86CallingConv.td` and `AArch64CallingConvention.td`,
    current source
15. https://arxiv.org/abs/2305.13241v2, Titzer on Wasm baseline compilers. 2023-11-05
16. https://arxiv.org/abs/2011.13127v3, Xu and Kjolstad. 2021-09-15
17. https://discuss.python.org/t/107638 (posts 1 and 45); https://peps.python.org/pep-0836/;
    https://github.com/python/cpython/issues/163777. To 2026-12-23
18. https://arxiv.org/abs/2505.22610, TPDE. 2025-05-28
19. https://github.com/bearcove/weavy `copypatch/`. 2026-08-19
20. https://github.com/ruliana/teramim README, `docs/architecture.md` §9, `docs/memory-plan.md`,
    `rvm/stencils/`, `rvm/src/jit/`; pulls 109, 110 and 132. 2026-12-19 to 2026-12-23
21. https://github.com/atilaneves/snakebite/issues/873, results reported by AI agents. 2026-11-09
22. https://github.com/CensoredUsername/dynasm-rs, issue 73. 2026-12-11
23. https://github.com/bytecodealliance/wasmtime `docs/stability-tiers.md`, `winch/codegen/src/isa`,
    `cranelift/assembler-x64`. 2026-12
24. https://github.com/asmjit/asmjit/issues/507 (2026-01-21); https://nlnet.nl/project/Asmjit/;
    https://github.com/zherczeg/sljit; https://gitlab.com/wingo/lightening
25. https://webkit.org/blog/10308/speculation-in-javascriptcore/ (2020-07-29); https://v8.dev/blog/maglev
    (2023-12-05)
26. https://railsatscale.com/2025-01-10-yjit-3-4-even-faster-and-more-memory-efficient/;
    https://github.com/ruby/ruby. 2025-01-10
27. https://github.com/weavefoundry/weavepy/pull/107, merged 2026-11-12; `docs/PERFORMANCE-PROGRESS.md`,
    `crates/weavepy-codegen`
28. https://github.com/tpde2/tpde, `docs/tpde-llvm/main.md`, pull 55. 2026-12-21
29. https://github.com/bytecodealliance/wasmtime pulls 11864 and 13248, issue 15362. 2025-10-15 to 2026-11-19
30. https://home.cit.tum.de/~engelke/pubs/2403-cgo.pdf, Engelke and Schwarz, CGO. 2024
31. https://crates.io/crates/inkwell, https://crates.io/crates/gccjit (9.0.0). 2026-10-20, 2026-12-17
32. https://github.com/dstogov/ir, README, `ir.h` and commit log. 2026-12-23
33. https://github.com/vnmakarov/mir, README and `mir.h`. 2026-12-23
34. https://c9x.me/compile/, QBE. 2026-06-01
35. https://github.com/haydenflinner/rustc_codegen_pliron `pliron-clif-lower/src/tpde.rs`. 2026-12-23
36. https://tratt.net/laurie/blog/2026/retrofitting_jit_compilers_into_c_interpreters.html (2026-04-15) and
    `adapting_cpython_for_yk.html` (2026-11-12)
37. https://arxiv.org/abs/2411.10559, weval, PLDI 2025; https://crates.io/crates/weval
38. https://pypy.org/blog/ (2026-12-03); https://github.com/oracle/graal changelogs (2026-11)
39. https://github.com/youknowone/pyre. 2026-12
40. https://github.com/patbuc/neon/issues/522 and issue 753. 2026-10-07 to 2026-12-19
41. https://cisco.github.io/ChezScheme/csug10.0/system.html; https://github.com/racket/racket
    `racket/src/cs/README.txt` (2025-07-23);
    https://www.gnu.org/software/guile/manual/html_node/Compilation.html (3.0.11);
    https://wiki.call-cc.org/man/5/Using%20the%20compiler
42. https://www.gnu.org/software/emacs/manual/html_node/elisp/Native-Compilation.html. Current manual
43. https://docs.wasmtime.dev/api/wasmtime/struct.Module.html. Current
44. https://github.com/e8-editor/e8/pull/408, merged. 2026-11-30
45. https://github.com/bytecodealliance/wasmtime `cranelift/jit/src/memory/`, `crates/jit-debug`,
    `crates/jit-icache-coherence`. 2026-12
46. https://github.com/domenukk/cit (2026-12-17); https://github.com/tremwil/jit-allocator2
47. https://github.com/mstange/samply `RELEASES.md`. 0.13.1, 2025-02-01
48. https://github.com/filipecabaco/armless/pull/5, merged. 2026-10-17
49. https://github.com/CodingAnarchy/catallaxy `experiments/jit/README.md`. 2026-10
50. https://github.com/fzn0x/FastEmu/pull/154, merged. 2026-11-30
51. https://github.com/rusty-pi/pimu/issues/209 and pull 210. 2026-10-20 to 2026-11
52. https://github.com/boa-dev/boa/discussions/4487. 2026-03-29
53. https://github.com/mattwparas/steel issues 671, 678, 680 and 722; pull 637. 2026-03-05 to 2026-10-27
54. https://crates.io/crates/cranelift-codegen, minimum Rust versions. 2026-12-22
55. https://github.com/playX18/capyscheme README and `docs/JIT.md` (2026-12-10);
    https://github.com/playX18/offlineasm; https://crates.io/crates/onlineasm (2026-11-16)
