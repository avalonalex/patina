# Languages and interpreters that generate code with Cranelift

Read on 2026-12-23. Tags: [S] read at the source listed at the end; [R] reported, not checked first-hand; [I]
inference; [P] counted or computed here. Speeds are each project's own measurements unless tagged [P]. None
was reproduced.

## Versions read

| Project | Revision and date | Cranelift | What becomes CLIF |
|---|---|---|---|
| Steel | b4c8eb61d, 2026-11-20 | 0.119 | stack bytecode, per lambda |
| scheme-rs | 4d7234f5f, 2026-12-20 | 0.135 | CPS, per procedure and per escaping continuation |
| CapyScheme | 85b077bc7, 2026-12-10 | 0.134.2, removed 2026-10-17 | CPS, ahead of time |
| Teramim | c43105be2, 2026-12-23; Cranelift tier read at e24c6f967, 2026-12-19 | 0.138, removed 2026-12-20 | register bytecode, per function |
| CrabScheme | 8c39168c8, 2026-07-16 | 0.131 | bytecode, through an SSA form |
| Elle | f7b370936, 2026-12-23 | 0.138 | low-level IR, per function |
| Ristretto | 978463455, 2026-12-23 | 0.138.1 | JVM bytecode, per method |
| RustPython | cb6a58401, 2026-12-23 | 0.138.0 | Python bytecode, per function |
| Roto | 062bd921b, 2026-12-22 | 0.136.0 | typed low-level IR, per script |
| Wasmtime | main 8e8b57543, 2026-12-23; releases to 52.0.1 | 0.140-dev; 0.139 | Wasm |

Platforms [S]: Steel's JIT covers x86-64 and aarch64, except Windows on aarch64. scheme-rs covers x86-64,
aarch64, s390x and riscv64. CapyScheme and Teramim cover Linux on both architectures and macOS on arm64.

## Summary

- **The two Schemes closest to the planned contract both dropped Cranelift** for copied machine-code
  templates: CapyScheme on 2026-10-17, Teramim on 2026-12-20 [S].
- **Teramim published the trade:** template code ran 1.18x slower, compiled about 100x faster and used 0.76x
  the peak memory over 79 programs [S]. Both projects are young and mostly one author's work.
- **Cranelift's price is compile time and memory:** 25–50 µs per bytecode instruction and 650–930 bytes per IR
  instruction, at `opt_level=none` [S].
- **Cranelift's advantage is closed loops and numbers.** Ristretto reaches 64.9% of HotSpot C2 with it, at a
  cost of 65,607 lines [S][P].
- **Tier-1 gains came from the translator, not the optimizer:** inline tag tests, calls, returns and
  allocation, and slow paths that leave the hot code's registers alone [S].
- **Fragments have two precedents on Cranelift** (scheme-rs, CapyScheme 2). Native nesting has four: Teramim,
  Elle and Steel check the depth, and I found no check in CrabScheme. Nobody has published a direct
  comparison.
- **On x86-64, Cranelift's tail calls require frame pointers** [S]. The contract rules frame pointers out,
  which cannot hold there.
- **A JIT without fast calls loses on call-heavy code:** two projects measured 0.82x to 0.91x on such programs
  [S][P].
- **Almost nobody frees Cranelift code while running.** clojurust frees superseded modules at a stop-the-world
  pause; RustPython and Roto free a module with its owner. Steel, scheme-rs, Teramim and CrabScheme keep
  theirs until exit [S].
- **Every Scheme here has had JIT correctness bugs.** The commonest defence is to run each test with the JIT
  off, eager and synchronous [S].

## 1. Steel

**Design [S].** One Cranelift function per lambda, in the platform's C convention, taking only a pointer to
the VM context. The translator is 5,500 lines and its helpers 5,629, against 8,165 for the interpreter [P].
Values are 16-byte enums carried as `i128`, so nearly every operation calls a helper.

- **Trigger:** when a closure is first created. A threshold constant of 100 exists but is unused. Functions
  with several arities are skipped, and a compile error leaves the bytecode in place.
- **Calls:** direct while fewer than 100 VM frames are live. Deeper calls, built-ins and continuations return
  all native frames to the interpreter. So do general tail calls; self tail calls loop.
- **Errors and exits:** a failing helper stores the resume address and clears a flag. Compiled code tests the
  flag after each fallible call and returns, and the interpreter resumes there. There are no type guards and
  no inline caches.
- **Memory:** reference counts plus a cycle collector; values are spilled to the VM stack before calls. One
  `JITModule` sits behind a lock and is never freed.

**Status.** On in the main branch since 2026-03-05 for the `steel` command, not for the library. The first release
with it is 0.8.3, of 2026-08-20 [S].
Four issues are open: wrong arguments, with a helper panic that aborts the process (#678); a wrong result
(#680); a crash on aarch64 Linux (#722); and SELinux refusing executable memory (#671) [S]. No speedup is
published. The unmerged #643 (last updated 2026-05-30) moves to `Tail`, `return_call_indirect`, an inline
depth check and inline type tests [S].

## 2. scheme-rs

**Design [S].** Source becomes CPS, then CLIF. There is no interpreter and no tiering, so everything is
compiled before it runs. Each procedure and each escaping continuation is its own `Tail` function: this is the
fragment model. CPS passes and code generation are 5,859 lines [P].

- **Convention:** closure, four arguments and a rest list. The runtime pointer moved to the pinned register on
  2026-11-22 (#383).
- **Return:** pop a tagged address from the project's own stack, then `return_call_indirect`.
- **call/cc:** heap frames until 2026-07-25, then a fully copied stack, then segments since 2026-10-14 (#357).
  It is multi-shot, and a reinstatement copies at most 1,024 slots.
- **Values:** 64-bit tagged words with 62-bit fixnums, and immediate flonums since 2026-12-17. Fixnum and
  flonum arithmetic is inline; `car`, `cdr` and `cons` are helper calls.
- **Collector:** reference counts and cycle collection. Polls (#370) and a write barrier (#373) are still
  open.
- **Errors:** a helper returns an undefined value plus a condition, which compiled code tests. There are no
  inline caches.
- **Return cost** (#338, 2026-07-31, a contributor's proposal, superseded by #339): returns used to nest
  native calls and overflowed an 8 MB stack near 12,000 levels. Sending them through a trampoline reached 100
  M levels in 4.0 GB. It cost nothing measurable at depth 10 (0.61 against 0.62 s) and was 19–30% faster from
  depth 100 to 10,000 [S][P].

Author's measurements on the R7RS benchmarks, in seconds, machine not stated [S]:

| Change | Results |
|---|---|
| #339, 2026-09-21: fixed four-argument convention, direct tail calls | fib 70.88 → 46.22; tak 32.41 → 25.69; sum 22.88 → 11.84 |
| #389, 2026-12-17: immediate flonums | mbrot 82.07 → 5.33; fibfp 38.88 → 5.82; nucleic 60.52 → 31.23 |
| #392, 2026-12-20: return-frame push and pop inline | fib 23.23 → 11.73; tak 11.85 → 5.92; ack 13.86 → 8.74 |

- **LLVM to Cranelift** (#152, 2025-08-21): no loss in benchmarks and about 60% faster cold start.
- **Specialization prototype** (#368, open): after 1,000 calls it samples 64 calls, then recompiles with
  guards on the arguments only. A failed guard tail-calls the baseline with the same arguments; five failures
  switch the entry back. fib(32) went from 227 to 142 ms, and a 10 M tail loop from 254 to 76 ms. Guards on
  returned values are unsolved.
- **Problems:** 58 `extern "C"` helpers abort the host if Rust panics (#342). Uncounted pointers in JIT frames
  caused a use after free (#326).

## 3. CapyScheme

**Version 2, on Cranelift [S].** CPS compiled ahead of time or at load: `Tail` functions, context in the
pinned register, inline bump allocation, a yield point at entry, every call a `return_call_indirect` with a
heap-allocated continuation. It bypassed `cranelift-jit`: about 190 lines call `Context::compile`, copy the
code and apply the relocations. That is a working precedent for a private code allocator.

**Version 3 onward [S].** Commit 147cfbacc removed 16,628 lines of Cranelift code [P]. The replacement is
bytecode, a template interpreter, a template JIT on worker threads, and since 2026-11-28 an optimizing tier,
all emitted by the author's own assembler. The README reports:

- version 3 averages 1.3x faster than version 2 on the R7RS benchmarks, and starts faster;
- loop-heavy arithmetic is still faster on the old Cranelift backend;
- lazy deoptimization added 20–30% on call-heavy programs.

**Worth copying [S]:** a null stack limit doubles as the yield request; test switches force eager thresholds,
no worker threads, and a deoptimization every n guards.

**A warning [S].** Escape analysis kept an object virtual across a call that captured a continuation, and
49,998 of 50,000 iterations were wrong (#31, filed 2026-12-08). It is one of 12 correctness issues the author
filed that day.

## 4. Teramim: the closest match, and a before-and-after

Teramim runs Guile 3's CPS on a register bytecode VM in Rust. Compiled code uses the interpreter's own stack,
frames and stack maps, as the planned contract does. The repository was created on 2026-12-04, and its README
says AI agents wrote it without human code review [S].

**Cranelift tier, 2026-12-07 to 12-20 [S].**

- **Size:** 4,364 lines [P].
- **Convention:** `Tail`, with the thread in the pinned register. A body returns status, frame address, value
  count and first value in registers.
- **Calls:** non-tail calls nest natively behind a machine-stack check, and exhaustion raises an error. Known
  tail calls jump; unknown ones return a status to the caller's dispatcher.
- **call/cc:** reinstatement returns an unwind status down to the interpreter activation that owns the target
  frame. No deoptimization data is needed, because either tier can resume any frame.
- **Trigger:** 1,000 entries or loop iterations, two compiler threads, entry at loop heads.

**First results, 2026-12-07, best of 3, seconds [S]:**

| | Interpreter | First cut, mostly helpers | Second pass | Guile JIT |
|---|---|---|---|---|
| fib | 0.47 | 0.16 | 0.13 | 0.17 |
| tak | 1.22 | 0.28 | 0.23 | 0.35 |
| nqueens | 0.73 | 0.35 | 0.21 | 0.29 |
| fpsum | 1.49 | 1.11 | 0.21 | 0.37 |
| sieve | 1.94 | 1.76 | 1.01 | 1.33 |

The second pass inlined fast paths, kept slots in registers and made known tail calls direct. It gave 1.9x of
the 3.9x geometric mean over the interpreter [P].

**What it took to get good code from Cranelift [S].**

- `opt_level=speed` hoisted constants into the entry block and spilled them. Switching to `none` took tak from
  0.57 to 0.42 s and left the other programs unchanged.
- One Cranelift variable per slot was not enough: a counting loop's sum lived in a spill slot. Cold paths
  reloaded every slot, and cold calls had fixed argument registers.
- The cure was saving slots lazily, only where something can observe the frame, plus `PreserveAll` trampolines
  for cold calls. A fixnum loop went from 2.29 to 0.33 s (this also inlined 40 operations).
- Pinning the thread and returning the frame address let call-only functions save no registers: takl 6.28 →
  3.93 s.
- One shared slow-path shape cut IR per bytecode instruction from 26.1 to 15.0; CI holds that figure.
- The fast register allocator crashed, and so did turning frame pointers off.

**What it cost [S].** A 6,932-instruction function took 341 ms while others queued behind it. The `compiler`
benchmark's largest function (12,891 bytecodes, 715,217 IR instructions) peaked at 666 MB before the slow-path
change.

**The replacement (#109, 79 programs, one 4-vCPU cloud VM) [S].**

| Templates against Cranelift | Result |
|---|---|
| Speed | 1.18x slower; 13 programs faster, 6 more than 1.5x slower |
| Peak memory | 0.76x |
| Compile time, `compiler` | 25 ms against 3,075 ms |
| Peak memory, `compiler` | 45 MB against 344 MB |

I recomputed this from the raw result files of 12-17 (Cranelift) and 12-20 (templates), correcting for machine
drift with the Guile runs in each. Templates were 1.18x slower on the 56 R7RS programs and 1.03x on the other
23, with 0.66x and 0.83x the memory [P]. The second file has one run per program.

- **Size:** the template JIT is no smaller: 4,673 lines without its new second tier [P].
- **Build:** templates are Rust functions compiled ahead by a pinned nightly: 6,049 variants on x86-64, 938 on
  aarch64. The machine code is committed, so normal builds use stable [S].
- **Speed on aarch64:** 2.7x over the interpreter, geometric mean of 79 programs, on GitHub's arm64 runner
  [S].
- **Second tier:** it rewrites bytecode to inline observed callees behind guards, then reuses the same
  templates [S].

## 5. Other Lisps

**CrabScheme (R6RS, last commit on main 2026-07-16) [S].**

- About 20,700 lines of JIT and AOT code [P], over a reference-counted heap with NaN-boxed values.
- It compiles after 1,024 calls. A failed guard restarts the function in the VM; three failures end JIT use.
- Mutual tail calls overflowed the native stack and aborted the process until a trampoline was added.
- On an Apple M-series Mac (2026-06-03, cold process): fib 41 ms (Chez 10.3: 62), nqueens 355 (34), allocation
  360 (44). A later profile put only 7.7–16.6% of allocation-benchmark time in JIT code.
- Its records blame most JIT correctness bugs on two Cranelift backends for one IR. Keep one per tier.

**Elle (very active) [S].**

- 15,393 JIT lines [P]; one `JITModule` per function; compiles after 10 calls on a worker thread.
- Every call goes through a dispatch helper.
- Calls nest natively until less than 512 KiB of stack remains. Callees then run in the interpreter, so
  100,000-deep recursion completes.
- Compiled callees must count calls too, or promotion stops one level down.

**clojurust (Cranelift 0.129.1; partly read) [S].** Each compiled module has an epoch. Redefinition marks it
stale, and a stop-the-world pause frees it if no live frame runs it. A module is pinned for good once a
closure holds a raw pointer into it.

**Smaller ones [S].** rscl (Clojure, 0.137.1) pairs precise Cranelift stack maps with a non-moving
generational collector. fusevm (0.130), which has an Emacs Lisp frontend, runs three Cranelift tiers, one
tracing.

## 6. Ristretto, RustPython and Roto

**Ristretto** is the best evidence for Cranelift as an optimizing tier.

- **Result [S]:** 64.9% of C2 and 132.1% of C1, geometric mean of 19 benchmarks, i9-14900, OpenJDK 25,
  December 2026.
- **Path [S]:** 2.3% of C2 at the start, 20.6% after removing helper calls from hot paths, 24.7% after tier-1
  polish, 32.4% with speculation, escape analysis and deoptimization, 64.9% after a last round of loop and
  interprocedural work. The first step, with no speculation, was the largest (8.9x).
- **Cost [P, from its table]:** 1.42 ms and 4.1 KiB of code per method over 1,313 methods. DeltaBlue's first
  iteration takes 537 ms against C2's 21 ms [S].
- **Code memory [S]:** one module per method was replaced by a shared module over growing arenas (#1301). Code
  is freed only at shutdown.

**RustPython [S].** Experimental and off by default: 2,052 lines [P], scalar types only, one module per
function freed with it. A wrong argument type returns to the interpreter.

**Roto [S].** Statically typed, compiled whole at load, no garbage collector. A reference count on the module
frees its code.

## 7. weval and the portable baseline interpreter

weval (6,221 lines [P]) specializes an interpreter ahead of time by partial evaluation of a Wasm snapshot. It
does not use Cranelift, and it neither speculates nor deoptimizes [S].

- **SpiderMonkey on Wasm:** 2.77x over the generic interpreter on Octane (August 2024 post); 2.17x over the
  interpreter tier in the paper of November 2024 [S].
- **Lua:** 1.84x, for a few hours of work [S].
- **Inline caches everywhere hurt.** They made simple operations such as addition about twice as slow, so the
  portable baseline interpreter keeps them for property access and built-in calls [S].

It suits platforms that forbid run-time code generation, which this VM does not target [I].

## 8. Wasmtime and Cranelift since 2026-09-30

- **Tail calls and frame pointers.** The x86-64 emitter asserts `preserve_frame_pointers` for every
  `return_call`. aarch64 has no such assertion, and a simple function there needs no frame [S].
- **Callee-saved registers.** `Tail` functions still save the ones they use and restore them before each tail
  call. CapyScheme's author measured a GHC-style convention at about 18% less code and 5–15% more speed on his
  own system. It was not merged (#13917) [S].
- **Overflow checks.** Signed add, subtract and unsigned subtract with overflow fold into one branch since
  51.0.0, Cranelift 0.138 [S].
- **`cranelift-jit` has improved.** Quadratic finalization went in 0.134 (#13710), the ±2 GiB x86-64 panic in
  0.136 (#13975), and panics on refused memory in 0.140, unreleased (#15678) [S].
- **It still has no `MAP_JIT` and frees only whole modules.** Each finalization also abandons the rest of its
  page, 16 KiB on Apple silicon [S][I].
- **WasmGC** had two memory-safety advisories: stale heap base (2026-11-16) and missed stack roots on another
  thread (2026-12-17) [S].

## 9. Newcomers

| Project | Finding |
|---|---|
| Boa, JavaScript prototype, 2026-03-29 | V8 suite against its interpreter: NavierStokes 2.16x, Richards 1.45x, EarleyBoyer 0.91x, RayTrace 0.86x [S]. Dispatch was only about 13% of the time. Not merged |
| ry, R, merged 2026-11-01 | Loops 44–159x faster [P]; closures 1.853 → 2.263 s and fib 0.254 → 0.260 s, both slower [S]. A failed guard returns a pc to the interpreter's own loop |
| tis, Python research VM, October 2026 | One IR, two backends: Cranelift took 31–39x longer to compile [P]. It won nbody 4.6x; 88 short programs tied at 0.999 [S] |
| luna, Lua | On aarch64, reused code memory ran a dead function's instructions until 3.2.2 (2026-09-29) invalidated the instruction cache [S] |
| pon, Python | No interpreter; a boxed Cranelift tier, then a typed one. No speeds in its README [S] |

## 10. Problems reported with Cranelift

| Problem | Who | Status |
|---|---|---|
| Compile time and memory grow with IR size | Teramim, tis | inherent; reduce IR, cap function size |
| Fast register allocator crashes | Teramim | cause not given; not checked upstream |
| `opt_level=speed` spills hoisted constants | Teramim | use `none` in tier 1 |
| Frames larger than estimated (#1064) | Ristretto | check the real size before entry |
| Rust panics cannot unwind through compiled frames | Steel, scheme-rs | catch in every helper |
| Calls beyond ±2 GiB | scheme-rs, clojurust, Ristretto | fixed in 0.136 |
| Each finalization re-sorted all functions | ppc-rs, on 0.132 | fixed in 0.134 |
| API churn | versions here span 0.119 to 0.138 | pin one version, budget upgrades |
| Miscompilation at extreme sizes (GHSA-wpp4-fx5c-2pjv, critical, 2026-12-04) | upstream | patched; another reason for a size cap |

## What this means for the design

1. **Make the tier-1 code generator a gate, not an assumption.** Build the same bytecode slice twice, on
   Cranelift and on templates. Suggested rule [I]: templates win tier 1 if their code is within 1.25x of
   Cranelift's and Cranelift adds more than 10% to peak memory. Cranelift then stays the candidate for tier 2.
   The price is committed machine code per architecture and two generators to maintain.
2. **Keep fragments, and measure the return path first.** scheme-rs halved fib by inlining return-frame push
   and pop, so a helper there would settle kill criterion K11 wrongly. #338 suggests a trampolined return need
   not lose, though it did not test native call and return. If K11 fires, Teramim's status return is simpler
   than an SP-reset stub, but its deep recursion ends in an error. Elle's fallback to the interpreter fits the
   VM's 10 M-deep recursion better.
3. **Correct the contract on frame pointers.** They are mandatory on x86-64 and optional on aarch64. Charge
   them, with callee-saved registers, to the per-fragment prologue measurement.
4. **Budget compile cost.** At 25–50 µs per bytecode, a 1,000-instruction function costs 25–50 ms [I]. Compile
   in the background, cap function size, and hold IR per bytecode in CI.
5. **Do the optimizing in the translator:** lazy saves, type facts, one slow-path shape, register-preserving
   cold calls. Keeping values in SSA between suspension points is not enough alone.
6. **Gate tier 1 on call-heavy programs,** such as fib, tak and closures. Loops flatter every JIT here. Expect
   a mean of about 3x over a good interpreter [I]: Teramim measured 2.7x on 79 programs and 3.9x on five small
   ones.

| Choice | Who does what | For this VM | Why |
|---|---|---|---|
| Scheme frames | VM frames: Teramim, Elle's exits. Own stack: scheme-rs | copy VM frames | no deoptimization data; call/cc unchanged |
| Non-tail calls | fragments: scheme-rs, CapyScheme 2. Nested: Teramim, Elle, Steel, CrabScheme | fragments; nesting only if K11 fires | constant depth; nesting needs a limit and an unwind path |
| Context pointer | pinned: scheme-rs, CapyScheme, Teramim | copy | three projects converged on it |
| Operations | a helper each: Steel, Boa. Inline: Teramim, Ristretto | inline | largest measured gain |
| Slow paths | clobber registers; `PreserveAll` in Teramim | copy `PreserveAll` | keeps loops out of spill slots |
| Exits | return to the interpreter at a bytecode pc: Steel, ry, Teramim | copy | matches `(code, pc)` |
| Resuming inside the compiled frame | Ristretto; ry's first version | avoid | ry overflowed the native stack |
| First speculation | entry guards: scheme-rs prototype. Bytecode inlining: Teramim | either, in tier 2 | both reuse the baseline as fallback |
| Escape analysis across calls | CapyScheme | avoid | wrong with multi-shot continuations |
| Trigger | closure creation: Steel. 10 calls: Elle. About 1,000: Teramim, CrabScheme | about 1,000, counted in compiled code too | Elle's promotion bug |
| Compile thread | background: Teramim's Cranelift tier, Elle, Ristretto | background for Cranelift; none for templates | milliseconds against microseconds |
| Inline caches | none: Steel, scheme-rs. Data cells: CapyScheme 3. Up to 4 targets: Ristretto | data cells, for calls and globals | code stays unpatched; caches slowed simple arithmetic in SpiderMonkey |
| Code memory | whole module: most. Epochs: clojurust. Own allocator: CapyScheme | own allocator with epochs; invalidate the instruction cache on every write | closures name a descriptor and captured frames hold no `ret`, so clojurust's pins are not needed; luna ran stale code |
| Tests | JIT off, eager, synchronous; forced deoptimization | copy all | eager mode exposed a wrong conversion in Teramim |

## Not found or not verified

- **Fragments against native call and return on one system.** A search on 2026-12-23 found no published
  comparison under Cranelift. The nearest are scheme-rs #338 and fz #585 (another Rust compiler that uses
  fragments), and Teramim's notes, which name this measurement as still to be made.
- **Why CapyScheme removed Cranelift,** beyond its README's results. Neither it nor scheme-rs names its
  machine.
- **Teramim's numbers.** I recomputed them from its files but did not run it. The results page linked from
  #109 was not opened.
- **clojurust, rscl, fusevm and pon** were read only in part.
- **The single-pass allocator:** Teramim cites a Wasmtime figure of 23% less compile time and 67% slower fib
  [R].
- **Search coverage:** GitHub and web searches in English.

## Sources

- Steel: https://github.com/mattwparas/steel (`crates/steel-core/src/jit2/cgen.rs`, `src/steel_vm/vm/jit.rs`,
  b4c8eb61d); pulls 570, 637, 643; issues 671, 678, 680, 722 (2026-07 to 2026-10)
- scheme-rs: https://github.com/maplant/scheme-rs (`src/cps/codegen.rs`, 4d7234f5f); pulls 152, 330, 338, 339,
  357, 368, 383, 389, 392; issues 326, 342, 370, 373 (2025-08 to 2026-12)
- CapyScheme: https://github.com/playX18/capyscheme (README; commit 147cfbacc, 2026-10-17; issue 31,
  2026-12-08)
- Its assembler: https://github.com/playX18/asmkit (BSD-3-Clause, pushed 2026-11-16)
- Teramim: https://github.com/ruliana/teramim (`docs/architecture.md` §9, `docs/memory-plan.md`,
  `rvm/src/jit/`, `bench/baselines/`); pulls 6, 7, 20, 54–57, 59, 92, 98, 109, 110, 114, 115, 132 (2026-12-07
  to 12-23)
- CrabScheme: https://github.com/crab-scheme/crab-scheme (`docs/adr/0007`, `0019`, `0020`;
  `docs/measurements`, 2026-05 to 2026-07)
- Elle: https://github.com/elle-lisp/elle (`docs/impl/jit.md`, `src/jit/`, 2026-12-23)
- clojurust: https://github.com/csm/clojurust (`crates/cljrs-compiler/src/jit/code_cache.rs`,
  `jit_compiler.rs`)
- rscl: https://github.com/ccdavis/rscl (2026-11-12); fusevm: https://github.com/MenkeTechnologies/fusevm
  (2026-12-09)
- Ristretto: https://github.com/theseus-rs/ristretto (`benchmarks/standard/PERFORMANCE.md`,
  `OPTIMIZATION_ROADMAP.md`); pulls 1064, 1301, 1327, 1328, 1332, 1357 (2026-11-21 to 12-23)
- RustPython: https://github.com/RustPython/RustPython (`crates/jit`, 2026-12-23)
- Roto: https://github.com/NLnetLabs/roto (`src/codegen/mod.rs`, 2026-12-22)
- weval: https://github.com/bytecodealliance/weval (v0.5.2, 2026-12-17);
  https://cfallin.org/blog/2024/08/28/weval/ and https://cfallin.org/blog/2024/08/27/aot-js/;
  https://arxiv.org/abs/2411.10559 (2024-11-15)
- Portable baseline interpreter: https://cfallin.org/blog/2023/10/11/spidermonkey-pbl/
- Cranelift: https://github.com/bytecodealliance/wasmtime (`cranelift/codegen/src/isa/x64/inst/emit.rs`,
  `isa/aarch64/abi.rs`, `cranelift/jit/src/`, `RELEASES.md`, 8e8b57543); pulls 13710, 13917, 13975, 14717,
  15649, 15678; advisories GHSA-wpp4-fx5c-2pjv, GHSA-43j2-gcp4-m22g, GHSA-2fwf-9c8x-wc25
- Boa: https://github.com/boa-dev/boa/discussions/4487 (prototype post 2026-03-29)
- ry: https://github.com/felix-andreas/ry/pull/117 (2026-11-01)
- tis: https://github.com/jaheba/tis (`docs/lessons-learned.md`, `benchmarks/results/`, 2026-10)
- luna: https://github.com/goliajp/luna (`CHANGELOG.md`); ppc-rs:
  https://github.com/benletchford/ppc-rs/pull/131 (2026-12-16); pon: https://github.com/can1357/pon (pushed
  2026-10-16)
