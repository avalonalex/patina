# Code memory, platform rules, tools, tests and security of a JIT on macOS and Linux

Record for the JIT design study. It extends `PRD/study/gc/research/cranelift-gc.md` §2.7 and
`PRD/study/gc/followup/contract/jit.md` §3.13, and repeats them only where a fact has changed.

Tags: **[S n]** read by me at source n, listed at the end. **[R n]** reported there, not checked first-hand.
**[I]** my inference. **[P]** my own probe or count.

## Versions and dates read

- Everything was read on 2026-12-23. Cranelift is 0.139.1 (Wasmtime 52.0.1, 2026-12-22). `main` branches read:
  Wasmtime `8e8b5754`, V8 `0ae6acd6`, WebKit `6430dfe1`, Firefox `7126cdcb`, Ruby `97ba7325`, .NET `225d4c52`,
  OpenJDK `1ac29b68`, Chez `d4ee7ad3`, Erlang/OTP `297479a5`, PyPy `412709a8`, LuaJIT `b82d612f`, asmjit
  `c5e044a0`.
- macOS: the 27.2 SDK and manual pages. The newest published kernel source is xnu-12377.121.6, of macOS 26, so
  statements about kernel code hold for 26 [S 3].
- My probes made system calls from Python, in a process without the hardened runtime, on an M4 Pro with macOS
  27.2.1. They time nothing. Nothing was built.

## Summary

1. **A plain command-line binary on macOS needs no entitlement**, and may use `MAP_JIT` or `mprotect`. A
   hardened app needs `MAP_JIT` with `allow-jit`. If it uses `mprotect` it gets no error: it is killed when it
   first runs the code.
2. **Reserve code memory once per process, not per heap.** Apple allows a hardened app one `MAP_JIT` region,
   and V8, JavaScriptCore, SpiderMonkey, HotSpot and Ruby all keep one pool.
3. **W^X is not a speed question.** A write window costs 31–34 ns with `MAP_JIT` and 0.5–3.7 µs with
   `mprotect`. A Cranelift compile costs 100 to 500 µs.
4. **GitHub's hosted Macs do not enforce the per-thread protection.** They are virtual machines on which
   `MAP_JIT` memory is writable and executable at once. Only a real Mac can test that discipline.
5. **Two macOS defects reach a JIT.** On macOS 27 the first switch to writable can kill a new process, and a
   child made by `fork` can be unable to run compiled code.
6. **Cranelift 0.138 is the floor.** Its instruction-cache cleaning is right since 0.137, and BTI works with
   indirect tail calls since 0.138.
7. **On Linux `mprotect` is enough while no two heaps share a page.** A memfd mapped twice is for threads that
   share code. It hides code from perf maps.
8. **Freeing single bodies is worth it here,** because `eval` makes code without bound. Most engines do not do
   it.
9. **The strongest test is the cheapest:** compile everything at its first call and run every suite there is.
   Then come forced exits, injected allocation failures and a program generator.
10. **A miscompile is a memory-safety hole here,** since heap words are raw addresses. The interpreter is no
    sandbox, and the JIT needs off switches at three levels.

## 1. macOS on Apple silicon

### 1.1 What the system allows

| On a `MAP_JIT` region mapped read-write-execute | macOS 27.2.1 [P] |
|---|---|
| Several regions in one process | works: four of 64 MiB here, 4,096 of 256 MiB in the GC study's probe |
| `mprotect` to anything else, `PROT_NONE` included | EACCES |
| `munmap` of a middle part | works, and the neighbours still run |
| Mapping that hole again | `MAP_FIXED` with `MAP_JIT` gives EINVAL; an address hint works |
| Plain pages laid over a part with `MAP_FIXED` | works |
| `madvise(MADV_FREE_REUSABLE)` | gives the memory back; the range can be written and run again |
| `MADV_FREE`, `MADV_DONTNEED` | accepted, footprint unchanged |
| A shared or file mapping, so a second view | EINVAL [S 3] |

- Without `MAP_JIT`, a mapping both writable and executable fails in every process. RW→RX by `mprotect` works
  if the binary is not hardened [P] [S 3]. Another project found the same on 27.0.1 [S 10].
- So code pages are given back only with `MADV_FREE_REUSABLE`; V8 and SpiderMonkey do this [S 17, 20]. Freed
  code cannot be made inaccessible: overwrite it with trap instructions. A guard must be a plain page laid
  over the region [I].
- I found no limit on size: the GC study's probe ran 400 regions of 1 GiB.

### 1.2 The per-thread switch and its cost

- `pthread_jit_write_protect_np` changes only the calling thread, which may then write or run JIT memory,
  never both. On Intel it does nothing [S 2]. In an open window a thread can run no compiled code at all. So
  the window holds a copy and nothing else: no callback, lock, system call or unwinding [I]. JavaScriptCore
  and Chez also forbid nesting [S 19, 26].
- A callback form (macOS 11.4) opens the window, runs one function and closes it. The function must not leave
  by a non-local exit, so no Rust panic may cross it. A list of permitted callbacks binds only with the
  entitlement `jit-write-allowlist`, which also disables the plain call [S 2].
- macOS 14.3 added inline switches with a pointer-authentication witness [S 2]. We do not need them [I].
- Then call `sys_icache_invalidate`. The switch flushes nothing: on an M5, rewritten code ran stale without
  it. A program cannot do this by hand from the cache geometry, because reading that register traps on macOS
  [S 31].

| One thread, median of 5 batches, 2026-10-21 [S 10] | `MAP_JIT` pair | `mprotect` pair | Two views | Flush, 16 B |
|---|---|---|---|---|
| Apple M5 Max, macOS 27.0.1 | 31–34 ns | 540–616 ns | – | 78–92 ns |
| GitHub `macos-15`, virtual machine | 8 ns, does nothing | 1,148 ns | – | 112–141 ns |
| GitHub `ubuntu-24.04-arm` | – | 3,680 ns | 11.5 ns | 312 ns |
| GitHub `ubuntu-24.04`, x86-64 | – | 3,604 ns | 12.2 ns | 1.4 ns |

- HotSpot switched 4 million times while `jshell` started, about 100 ms in all, so 25 ns each [P]. Switching
  only where code is written needs about 45,000 (integrated 2026-02-06) [S 7].
- Whole programs: CPython gained 1.4% on Apple silicon from the switch in place of `mprotect` (2024-10)
  [S 24]. .NET pays 5–10% of startup for W^X and nothing afterwards (2022) [S 22].
- One Rust project measured about 0.5 ms for a Cranelift compile of a method [S 9]; the study's
  `alternatives.md` has 0.1–0.3 ms for smaller ones. A window is 4% of that at worst, and mostly far less [P].
  A template compiler that needs only microseconds is another matter: flips doubled the compile time of V8's
  Sparkplug (see `dynamic-jits.md`).

### 1.3 Three traps

- **The first switch to writable can kill a new process on macOS 27.** The library reads its register back,
  finds its write lost, and executes a trap (SIGTRAP). A small C program that maps a region and makes the call
  trapped in 10 of 200,000 fresh processes; Bun sees about one in 100,000 starts. The callback form traps too
  (4 of 200,000), and so does a signed, hardened build. No later switch was seen to trap. Reports cover 27.0
  and 27.0.1 [S 5]. One of 2026-12-14 on 27.2.1 has no symbols, but its address has the same page offset [P].
  A JIT that maps its region at the first tier-up makes the call later, which should lower the odds [I].
- **`fork`.** PyPy found that a child gets the protection its parent thread had at the last context switch,
  not the current one [S 6]. I confirmed it: after a 1 ms sleep in an open window, a close and a `fork`, 83 of
  100 children died with SIGBUS at their first compiled call. With one more protecting call in the child, none
  did [P].
- **Virtual machines do not enforce it.** Where `pthread_jit_write_protect_supported_np()` answers 0,
  `MAP_JIT` pages are writable and executable at once [S 2]. It answers 0 on GitHub's hosts [S 8, 9]. The
  author of HotSpot's switching code: "the Virtual Macs on the GitHub systems don't support JIT protection at
  all" (2025-10-21) [S 7]. PHP then turned its JIT off there [S 8]; two Rust projects fall back to `mprotect`
  [S 9, 10].

### 1.4 Hardened apps and Rosetta

- Apple's guide: a hardened app with `allow-jit` may create one `MAP_JIT` region. Entitlements matter only to
  a hardened binary [S 1]. The macOS 26 kernel refuses a second region only to iOS apps and to holders of a
  separate single-JIT entitlement [S 3], and two regions worked in one hardened test (2025-12) [S 14]. The
  documented rule is still the one to design for [I].
- In a hardened process `mprotect` returns success and the process dies with SIGKILL at its first call into
  the page (27.2.1, real Mac, ad-hoc signature) [S 10]. A notarised app met this through Cranelift's own
  memory provider, in the signed build only. A `MAP_JIT` provider with `allow-jit` alone cured it [S 11].
- Enforcement has tightened: a sandboxed App Store app that flips V8's pages with `mprotect` ran on macOS 15
  and crashes on 26. Apple's answer was that its guidance has not changed (2026-04) [S 25].
- Without the entitlement the `MAP_JIT` allocation fails cleanly, and the interpreter can go on [S 12, 13].
  That makes `MAP_JIT` the safe default on macOS, hardened or not [I].
- Rosetta translates JITs, but macOS 27 is its last full release [S 4], and macOS 27 runs only on Apple
  silicon [R 4]. An x86-64 JIT for macOS has no future; the interpreter serves there [I].

### 1.5 What others chose

- **`MAP_JIT` with the switch:** V8 (one range), JavaScriptCore (one 512 MiB pool), SpiderMonkey (one
  reservation of 2,044 MiB), HotSpot, .NET, Erlang, PyPy, Chez, Guile [S 6, 7, 17, 19, 20, 22, 26, 27, 28].
- **`mprotect` on plain pages:** Wasmtime and `cranelift-jit`, whose issue for `MAP_JIT` is open since 2025-11
  [S 14]; YJIT and ZJIT, one reservation [S 21]; CPython [S 24]; LuaJIT, unless built for the hardened runtime
  [S 23].

## 2. Linux

### 2.1 Three ways to write code

- **`mprotect` flips** suit stock kernels and every tool. But the change is process-wide: a thread running in
  that page faults. Chez therefore puts new code in a fresh segment on such systems [S 26].
- **Two views of a memfd**, one written and one run: no flips, and no thread is disturbed. .NET and Erlang do
  this [S 22, 27]. The views are not coherent under Rosetta or QEMU's user mode [S 10, 27]. An ARM emulator
  that moved from one Cranelift mapping per function to one packed region loaded a 3 MB bundle about 5% faster
  with 11 MB less memory (M-series Mac, 2026-10) [S 32].
- **One executable view, written with `pwrite`** on the descriptor: no writable mapping ever exists. It cut
  system time from 0.873 to 0.151 s against one mapping per block (8-core VM, 2026-12-07) [S 33].

What policies refuse:

- **MDWE** (`PR_SET_MDWE`, Linux 6.3; systemd's `MemoryDenyWriteExecute`) stops a page from becoming
  executable later, so flips fail. A mapping executable from the start is allowed [S 34], so a memfd should
  pass [I].
- **SELinux** wants `execmem` for anonymous executable memory [S 34]. A shared memfd needs file-execute
  permission instead [I].
- **`vm.memfd_noexec`** at 1 makes `MFD_EXEC` necessary; at 2 executable memfds are refused [S 34].

No way works everywhere, so a failure must turn the JIT off quietly, as in LuaJIT [S 23].

### 2.2 Instruction cache

- On aarch64 the writer cleans the data cache, invalidates the instruction cache and issues barriers. A thread
  on another core needs an instruction barrier of its own before it runs the code: `membarrier` with
  `SYNC_CORE` (Linux 4.16, after registration) [S 34], or an `isb` before the first entry [S 32]. Some
  sandboxes refuse `membarrier`, and Cranelift's code then panics [S 32]. One thread per heap needs neither
  [I].
- **Cranelift got this wrong twice.** Before 0.128 its cache call did nothing on AArch64. From 0.128 to 0.136
  it left out the data-cache clean: on an `a1.xlarge`, 146,886 of 200,000 rewrites ran old code. The fix is in
  0.137.0 (2026-10-20) [S 15]. Cores that need no clean hide such a bug from tests [I].

### 2.3 Range and placement

- A direct branch reaches 128 MiB on aarch64 and 2 GiB on x86-64. Our fragments leave by indirect tail calls,
  so range matters only for calls to helpers [I].
- V8 found calls to targets more than 4 GiB away seemingly always mispredicted on an M1 (2021-05) [S 18]. V8,
  .NET and Ruby all reserve near their own text [S 17, 21, 22]. 64–128 MiB near the binary costs nothing until
  used and keeps both choices open [I].

### 2.4 BTI and shadow stacks

- BTI lets an indirect branch land only on marked instructions, in pages mapped with `PROT_BTI`. Until 0.138
  (2026-11) Cranelift's indirect tail calls trapped with BTI on [S 15], and every transfer of ours is one. I
  found no measured cost.
- Linux supports user shadow stacks on x86-64, but no user IBT [S 34]. Fedora plans them by default for
  release 46, for marked binaries; Firefox and Chrome are not ready because of their JITs [S 35]. Fragments
  that only tail-call and make balanced helper calls should pass [I].

### 2.5 Huge pages

HHVM lost 1.6% on Facebook's production load without them, with several hundred MB of code (2018) [S 36]. At a
few MiB there is nothing to gain [I].

## 3. An allocator that frees single bodies

| Who | Unit and structure | Frees | At the limit |
|---|---|---|---|
| asmjit | 64 KiB blocks, 64 B granules, bitmaps outside code memory [S 29] | single functions | – |
| PyPy | 1 MiB chunks, 32 size lists, joins neighbours [S 6] | single loops, by age | – |
| JavaScriptCore | one pool, 25% kept for code that must exist [S 19] | single bodies | refuses optional code; thresholds rise as it fills |
| SpiderMonkey | bitmap of 64 KiB pages [S 20] | counted pools | stops optimising |
| HotSpot | 240 MB with tiers [S 7] | cold methods, by a GC | compiler off, with a warning |
| YJIT, ZJIT | 128 MiB [S 21] | nothing by default | stops compiling |
| LuaJIT | 2 MiB, 1,000 traces [S 23] | nothing | flushes everything |
| Guile | 256 KiB arenas [S 28] | nothing | maps another |
| Wasmtime | one mapping per module [S 15] | whole module | – |

- **When freeing pays.** YJIT's collector is off since 3.3: it caused sudden slowdowns and spoilt page sharing
  between forked processes [S 21]. But a web server's code is bounded, and a REPL or a loop over `eval` is
  not. The plan's rows `eval-lambda` and `eval-redefine` test exactly that. We need freeing to bound memory,
  not for speed [I].
- **Fragmentation.** I found one statement: PyPy's source says that preferring the oldest free blocks, so that
  they have time to merge, made a big difference on a random test [S 6].
- **Epochs and reentrancy.** With one thread per heap the epoch is simple: the outermost driver frees when no
  compiled frame is beneath it [I]. PyPy had to defer a free that arrived from a finaliser during an update
  [S 6]; ours have one origin [I]. A new Rust crate, `cit`, has 64 KiB slabs with epoch reclamation and
  `MAP_JIT` (0.1.0, 2026-12-17, one commit) [S 30].
- **Profilers.** V8 stops moving code while a profiler interface is on [S 17]. We move none, but must not
  reuse an address while a perf map is written, since the map cannot say that a body is gone [S 37] [I].
- **Failure on purpose.** LuaJIT and JavaScriptCore can make any code allocation fail in tests [S 19, 23].

## 4. Tooling

**Day one, all small [I]:**

1. **A perf map** behind a flag: `/tmp/perf-PID.map`, one line per body with start, size and name [S 37].
   `perf` reads it, and samply does on both systems [S 38]. The name holds procedure, fragment and tier.
2. **Dumps** of CLIF and machine code. Cranelift's `disas` feature brings capstone; keep it out of releases.
3. **Bisection switches.** Guile's `GUILE_JIT_STOP_AFTER=N` stops compiling after N bodies, so halving finds
   the bad one [S 28]. Add a filter by name.
4. **A lookup** from machine pc to body and `(code, pc)`, for crash messages. On macOS the signal names the
   cause: SIGBUS for a forgotten or open window, SIGTRAP inside the switch for the system's defect, SIGKILL
   for code signing.
5. **Counters** in `(gc-stats)`: code bytes, bodies, freed bodies, refusals, compile time.

**Later:** jitdump carries code bytes and timestamps, so reused addresses are safe, but needs `perf inject`
[S 37]. The GDB interface wants an object file per body, and lldb leaves it off on Apple targets [S 39].

**Traps:**

- `perf` uses a map file only for mappings it knows as anonymous. A memfd is not one, so two views lose their
  symbols. .NET has had that problem open since 2022 [S 22, 37]. A way out under `/dev/shm` was merged on
  2026-11-03, after Linux 7.4 [S 37]. Erlang goes back to one view for profiling [S 27].
- Instruments shows no JIT symbols, by two Apple forum threads that I could not open [R 40].
- Scheme frames are not on the native stack, so native profilers see only the running fragment. Call trees
  need a sampler in the VM, at polls [I].
- Hosted runners have no hardware counters: 0 of 14 events on three x86-64 machines (2026-10-29) [S 41].
  Counting instructions needs a real machine.

## 5. Testing

### 5.1 What others run

| Project | Modes that matter |
|---|---|
| V8 | about 50 variants: no JIT, always baseline, stress per tier, an exit every N times, code flushing [S 17] |
| JavaScriptCore | up to 17 configurations per test: tiers at 10–20 calls, an exit at the Nth check, failing code allocation, 80 kB of code memory [S 19] |
| SpiderMonkey | six flag sets, thresholds at 0, and an interpreter-only set for tools that cannot follow generated code [S 20] |
| Ruby | the whole suite at threshold 1; ZJIT also at 2 with the suite run twice, so one run profiles and the next is compiled [S 21] |
| HotSpot | `-Xcomp`, random and every-Nth deoptimisation, random schedules in each phase, injected bailouts [S 7] |
| Wasmtime | generated CLIF against an interpreter; differential, GC-operation and icache fuzzers; address sanitizer [S 15] |
| FastEmu (Rust, Cranelift, interpreter's frames) | every method at its first call, failing if one that should compile does not; 3–5 minutes more per CI job [S 9] |

### 5.2 What differential testing found

- **Racket**, the nearest language. A generator of typed, well-scoped programs compared machine code with
  Racket's own interpreter and found 9 bugs in about two days (2026-11). One waits for us too: the compiler
  allocated the result box of `fl+` before it evaluated an operand. Re-entering a continuation captured in
  that operand overwrote a flonum already returned (#5690) [S 42]. Xsmith found 11 Racket bugs, all wrong
  answers and no crash (2023) [S 43].
- **JavaScript.** JIT-Picker, with the interpreter as oracle, found 32 bugs (2022). Dumpling compares frames
  between tiers and found 8 in V8 (2025) [S 44].
- **CPython.** 26 JIT issues name one fuzzer, lafleur [P] [S 24]. **SBCL** 2.6.11 credits 7 fixed bugs to
  random tests [S 45].

### 5.3 Code that Miri cannot run

- Miri covers the allocator's records, the relocation writer, the helpers, and Rust twins of the inlined
  sequences [I].
- Cranelift's own interpreter knows `return_call_indirect` and the pinned register. But its memory is not host
  memory, and `try_call` and `interrupt_poll` are missing [S 15]. It cannot run a fragment that loads a heap
  word [I].
- Wasmtime runs its runtime under Miri by compiling to its Pulley bytecode, with permissive provenance [S 16].
  Pulley has indirect tail calls but no pinned register [S 15], so our CLIF would need the `Mutator` as an
  argument there. The spike could try it [I].
- Address sanitizer checks helpers, not the JIT's own loads [I]. On x86-64 Valgrind follows anonymous JIT
  memory by default, a memfd only with `--smc-check=all` [S 39] [I].

### 5.4 Hosted runners

- `macos-latest` is macOS 26.7.3 on arm64 (3 cores, 7 GB); an `xcode-27` image has 27.0.1. `ubuntu-latest` is
  26.04 on x86-64; arm64 images are free for public repositories [S 41].
- JIT code and `MAP_JIT` run on the Macs, without the per-thread protection (§1.3). They do not enforce code
  signing either (2026-11) [S 13], so a refusal for lack of an entitlement cannot be tested there.

### 5.5 Lanes for this project

`eager` compiles each unit at its first call, on the calling thread. `strict` makes a unit that should compile
and does not a failure. The names are proposals.

| # | Lane | When, where | Catches |
|---|---|---|---|
| 1 | Rust tests, chibi, compat smoke, scoreboards: `eager`, `strict` | each PR: x86-64 Linux, **arm64 Linux (new)**, arm64 macOS | wrong code |
| 2 | The suite files run twice in one process at threshold 2 | each PR, one host | tier changes, loop entry, mixed frames |
| 3 | GC stress and GC differential with an `eager` column, output equal byte for byte | each PR | unpublished or stale words |
| 4 | Control suite with `jit-invalidate`, and an exit forced at every Nth poll or check | path-filtered, weekly | resume points, freeing |
| 5 | Injected failure: no reservation; Nth or random code allocation; 64 KiB cap | each PR | fallback, the cap |
| 6 | Code memory: 1,000 rewrites of a page that has run; a child dies if it writes published code or runs in an open window | each PR, three hosts, macOS with `mprotect` | cache and W^X faults |
| 7 | Built without the `jit` feature; built with it and switched off | each PR | the off switches |
| 8 | Generated programs: interpreter, `eager`, `eager` with GC stress, tree-walker | nightly, seeds logged | what no suite holds |
| 9 | Larceny in `eager`; soak with `eval` churn on `jit-code-bytes` | nightly | leaks, rare forms |
| 10 | Cranelift's allocation checker; padded blocks for branch ranges; a run under MDWE | weekly | compiler faults, policy |
| 11 | Real Mac: the switch; hardened with and without `allow-jit` | before a release, by hand | what hosted Macs hide |
| 12 | Miri over allocator, relocations, helpers | each PR | undefined behaviour |

The generator belongs to issue #587. It needs re-entered continuations, `dynamic-wind`, prompts, `set!` on
captured variables, flonums, and arithmetic at the 61-bit fixnum edge. Lane 1 should exist before any speed
work. Cranelift's verifier stays on in every test build [I]; it took about a third of compile time in one
project, so releases turn it off [S 32].

## 6. Security

- **The stake.** Compiled Scheme loads through raw addresses after a tag check, so one wrong check reads or
  writes anywhere [I]. In Wasmtime a wrong value inside the sandbox is no vulnerability [S 16]; here it is
  one.
- **JITs carry the risk in engines.** Microsoft counted about 45% of V8's CVEs since 2019 as JIT bugs
  (2021-08) [S 46].
- **For untrusted scripts:** JIT off, and a process sandbox around the interpreter [I]. V8 removed its Spectre
  masking in 2021 and relies on processes [S 18].
- **A trusted-script interpreter can skip** constant blinding, Spectre masking and random placement [I].
  JavaScriptCore blinds 1 eligible constant in 64 [S 19], and constants of 1–2 bytes defeated blinding by 2015
  [S 47]. Cranelift's Spectre settings touch only its heap and table operations, not our loads [S 15] [I].
- **Keep** W^X, since macOS forces it and Linux makes it cheap; trap-filled free space; an inaccessible page
  at each end of the region; and calls only to addresses the runtime wrote [I].
- **Cranelift is trusted code.** Its December 2026 advisories include a jump-offset overflow and a spill-slot
  wrap [S 15]. Someone must watch them for the pinned version.

| Off switch | Prevents | Does not prevent |
|---|---|---|
| Cargo feature `jit` left out | Cranelift in the binary, executable memory, the need for an entitlement | – |
| `PATINA_JIT=off`, read before any mapping | compiled code, for support and bisection | an attacker who sets the environment |
| Embedding API, per interpreter | compiled code for one heap | code of other heaps |
| Embedding API, whole process, irreversible | any later executable mapping of ours; JavaScriptCore does this by using up its region [S 19] | use of code already mapped |

**Platforms that forbid a JIT.** iOS and iPadOS allow one only to approved browser engines, in the EU and
Japan, in a web-content process [S 48]. V8 names smart TVs and game consoles too [S 18]. There the feature
must be left out.

## What this means for the design

All of this is inference from the sections above.

1. **One reservation per process**, 64–128 MiB near the binary's text, made at the first tier-up. Heaps lease
   64 KiB chunks: the 318 heaps that one test process holds would take 20 MiB. The cap stays per heap. No page
   serves two heaps, so an `mprotect` flip never faults another heap's thread.
2. **One function, `install_code`, over two methods.** On macOS `MAP_JIT` always, since it works hardened or
   not and fails cleanly. On Linux `mprotect`. macOS keeps `mprotect` as a test setting: hosted Macs enforce
   only that, and it avoids the first-switch trap. The stage-6 spike needs `mprotect` alone.
3. **The window holds one copy.** Relocate in a buffer first; a guard closes the window; then flush. Batching
   frees matters for `mprotect` only.
4. **Own the flush sequence,** or require Cranelift 0.138. Lane 6 tests it either way.
5. **Allocator:** 64 B granules, bitmaps outside code memory, oldest space first, trap fill on free, one empty
   chunk kept. Others go back with `MADV_FREE_REUSABLE`, or `MADV_DONTNEED` on Linux.
6. **At the cap** stop tiering up and count refusals. Keep a reserve for trampolines. Do not flush.
7. **With no executable memory** run interpreted, and say so in the statistics.
8. **After `fork` on macOS** the child protects again before it runs compiled code.
9. **BTI stays off** until a lane runs on a machine that has it.
10. **Gates to propose.** Tier 1 merges behind its feature with lanes 1, 3, 5, 6 and 7. It becomes the default
    after 30 nights of lane 8 without a new difference, and one pass of lane 11.

### Where the plan should change

- `PRD/GC_PRD.md` line 504 gives each heap its own `MAP_JIT` reservation. Make it one per process; decision 20
  does not say whose it is.
- §18.1 relies on the per-thread switch on macOS. It holds on real Macs, not on hosted ones.
- `PROT_NONE` on freed memory, as `PATINA_GC_PROTECT_FREE` does for blocks, cannot extend to code on macOS.
- §18.1 wants a memfd before OS-thread carriers. Two heaps on two threads already share the effect of
  `mprotect` today; separate pages answer that. Carriers still need the memfd, at the price of perf-map
  symbols.
- K7's fallback patches a branch in a live entry block. Under `mprotect` that faults any other thread in the
  page, so on Linux it needs the second view.
- The earlier record's Cranelift, 0.136.1, has both the stale-code defect and the BTI trap.

## Not found or not verified

- A hardened process with several `MAP_JIT` regions on macOS 27. My probes were not hardened.
- Whether Apple has answered the first-switch trap. The kernel source of macOS 27 is not public.
- A measured cost of BTI, pointer authentication or `membarrier` for a JIT; `mprotect` cost with several
  running threads; a fragmentation figure from any engine.
- Whether `perf record` with a software clock works on hosted runners, and whether the arm64 ones have BTI.
- Code-signing enforcement on the macOS 26 and 27 images: I read others' statements and did not test it.
- Two Apple forum threads and one security firm's post on macOS JIT memory refused my requests.

## Sources

1. https://developer.apple.com/documentation/apple-silicon/porting-just-in-time-compilers-to-apple-silicon.
   Current
2. macOS 27.2 SDK: `pthread_jit_write_protect_np(3)`, `mmap(2)`, `sys_icache_invalidate(3)`, `pthread.h`,
   `BEMemory.h`
3. https://github.com/apple-oss-distributions/xnu `osfmk/vm/vm_map.c`, `vm_map_internal.h`,
   `bsd/kern/kern_mman.c`, `kern_exec.c`. xnu-12377.121.6
4. https://developer.apple.com/documentation/apple-silicon/about-the-rosetta-translation-environment;
   https://developer.apple.com/news/?id=w5ngl9k2. 2026-09-01
5. https://github.com/oven-sh/bun/issues/42687, 2026-09-14 to 2026-12-14;
   https://github.com/oven-sh/WebKit/pull/663
6. https://github.com/pypy/pypy/issues/5875, commit `ad5cd0c4be`, 2026-12-07;
   `rpython/jit/backend/llsupport/asmmemmgr.py`
7. https://github.com/openjdk/jdk/pull/26562, 2025-07-30 to 2026-02-06; code cache and stress flags at
   `1ac29b68`
8. https://github.com/php/php-src/pull/22853, merged. 2026-07-24
9. https://github.com/fzn0x/FastEmu/pull/119, Cranelift 0.137.1, merged. 2026-11-28
10. https://github.com/zero-runtime/ep9 `docs/measurements/2026-10-21-sp-jit-mem.md`,
    `2026-12-03-macos-wx.md`; pull 36
11. https://github.com/LingXia-Dev/Rong/pull/118. 2026-12-02
12. https://github.com/slowchop/rustia/issues/274. 2026-12-06
13. https://github.com/jalatodeguerra/Colibri/pull/239, 2026-12-10; https://github.com/arcboxlabs/qemu/pull/3,
    2026-11-03
14. https://github.com/bytecodealliance/wasmtime/issues/11989, opened 2025-11-06, comment of 2025-12-05
15. https://github.com/bytecodealliance/wasmtime `code_memory.rs`, `cranelift/{jit,interpreter,codegen/meta}`,
    `fuzz`; pulls 12133 (2025-12-12), 14454 (2026-10-05), 15072 (2026-10-30); advisories GHSA-wpp4-fx5c-2pjv,
    GHSA-grwg-pjfq-cww7 (2026-12)
16. https://github.com/bytecodealliance/wasmtime `docs/security.md`, `ci/miri-provenance-test.sh`. 2026-12
17. https://github.com/v8/v8 `src/heap/code-range.cc`, `src/common/code-memory-access*`,
    `src/flags/flag-definitions.h`, `tools/testrunner/local/variants.py`. 2026-12
18. https://v8.dev/blog/short-builtin-calls, 2021-05-06; https://v8.dev/blog/jitless, 2019-03-13;
    https://v8.dev/docs/untrusted-code-mitigations, out of date since V8 commit `4ab70f6b21`, 2021-08-12
19. https://github.com/WebKit/WebKit `Source/JavaScriptCore/jit/ExecutableAllocator.cpp`,
    `runtime/OptionsList.h`, `Tools/Scripts/run-jsc-stress-tests`. 2026-12
20. https://github.com/mozilla-firefox/firefox `js/src/jit/ProcessExecutableMemory.cpp`,
    `js/src/tests/lib/tests.py`. 2026-12
21. https://github.com/ruby/ruby `doc/jit/yjit.md`, `zjit/`, `.github/workflows/`. 2026-12
22. https://github.com/dotnet/runtime `src/coreclr/minipal/Unix/doublemapping.cpp`; pull 69672, 2022-05-24;
    issue 71786, open since 2022-07-07
23. https://github.com/LuaJIT/LuaJIT `src/lj_mcode.c`. 2026-11-28
24. https://github.com/python/cpython/issues/126195, 2024-10-30; `Python/jit.c`; issues that name lafleur,
    counted 2026-12-23
25. https://developer.apple.com/forums/thread/821584. 2026-04
26. https://github.com/cisco/ChezScheme `c/`. 2026-12-22
27. https://github.com/erlang/otp `erts/emulator/beam/jit/beam_jit_main.cpp`, `erl_cmd.md`. 2026-12-21
28. https://codeberg.org/guile/guile `libguile/jit.c`. 2026-11-05
29. https://github.com/asmjit/asmjit `asmjit/core/jit_allocator.h`. 2026-11-25
30. https://github.com/domenukk/cit `crates/cit/README.md`. 2026-12-17
31. https://github.com/scarletnx/xspe/issues/2023, Apple M5, macOS 27.2.1. 2026-12-14
32. https://github.com/filipecabaco/armless/pull/5, Cranelift 0.136.2, merged. 2026-10-17
33. https://github.com/carrick-sh/carrick/pull/3730. 2026-12-07
34. https://github.com/torvalds/linux `mm/vma.h`, `security/selinux/hooks.c`,
    `Documentation/userspace-api/mfd_noexec.rst`, `Documentation/arch/x86/shstk.rst`;
    https://man7.org/linux/man-pages/man2/membarrier.2.html;
    https://man7.org/linux/man-pages/man2/pr_set_mdwe.2const.html. 2026-12
35. https://fedoraproject.org/wiki/Changes/ShadowStack. Updated 2026-09-29
36. https://dl.acm.org/doi/10.1145/3192366.3192374, read in the authors' copy at research.facebook.com. PLDI
    2018
37. https://github.com/torvalds/linux `tools/perf/Documentation/jit-interface.txt`,
    `jitdump-specification.txt`, `tools/perf/util/map.h` (commit `23467a4be7`, 2026-11-03)
38. https://github.com/mstange/samply 0.13.1, 2025-02-01; https://bernsteinbear.com/blog/jit-perf-map/,
    2025-12-18
39. https://sourceware.org/gdb/current/onlinedocs/gdb.html/JIT-Interface.html;
    https://github.com/llvm/llvm-project `JITLoaderGDB.cpp`; https://valgrind.org/docs/manual/manual-core.html
40. https://developer.apple.com/forums/thread/727876; https://developer.apple.com/forums/thread/688658. Seen
    in search results only
41. https://github.com/actions/runner-images readmes of 2026-12-15;
    https://docs.github.com/en/actions/reference/runners/github-hosted-runners;
    https://github.com/lmmx/mibz2/pull/87, 2026-10-29
42. https://github.com/alpaylan/ephyra-racket, 2026-11-26; https://github.com/racket/racket/issues/5690,
    2026-11-25
43. https://willghatch.net/publications/xsmith-gpce-2023-preprint.pdf. GPCE 2023
44. https://cispa.de/en/research/publications/55864-jit-picking-differential-fuzzing-of-javascript-engines,
    CCS 2022;
    https://www.ndss-symposium.org/ndss-paper/dumpling-fine-grained-differential-javascript-engine-fuzzing,
    NDSS 2025
45. https://github.com/sbcl/sbcl `NEWS`, 2.6.11
46. https://microsoftedge.github.io/edgevr/posts/Super-Duper-Secure-Mode/. 2021-08-04
47. https://www.ndss-symposium.org/?p=1795, *The Devil is in the Constants*. NDSS 2015
48. https://developer.apple.com/documentation/browserenginekit/protecting-code-compiled-just-in-time;
    https://developer.apple.com/support/alternative-browser-engines/. Current
