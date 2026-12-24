# Checked claims B1–B12: languages on Cranelift, templates, compile cost

Checked on 2026-12-23. I went to each claim's primary source, not to the research record it came from.
All figures are the projects' own. I built and ran none of these projects. Where I recomputed something, it was
from figures they publish.

Tags: [S] read at the source named. [P] computed or counted by me. [I] my inference.

Words used here:
- *Template*: machine code prepared in advance, copied and filled in at run time (copy-and-patch).
- *Fragment*: a piece of a procedure, from its entry or a return point to the next call, compiled as a
  function of its own and left by a tail call.
- *IR instruction*: one instruction of Cranelift's own intermediate code.
- *Geometric mean*: the average used for ratios.

**Result: 6 confirmed (B2, B3, B6, B9, B10, B11), 6 partly right (B1, B4, B5, B7, B8, B12), none refuted.**

| id | verdict | exact statement | source |
|---|---|---|---|
| B1 | partly | Teramim is a Rust VM for Guile **Scheme**, not for Guile's bytecode. Guile's own front end produces CPS (Guile's intermediate form), and Teramim compiles that to a register bytecode of its own. Its frames are on the VM's own stack, and compiled code uses them there. The Cranelift tier was merged on 2026-12-07 (PR 6). PR 109, opened 2026-12-19 23:39 UTC and merged 2026-12-20 04:15 UTC, replaced it with templates on x86-64 only. AArch64 ran the interpreter until PR 110, merged the same day at 15:41 UTC. | [S] github.com/ruliana/Teramim: PRs 6, 109, 110; `docs/architecture.md` at `e24c6f967`, lines 9–14 and §9; README at `586fe9be7` |
| B2 | confirmed | As claimed. It is the project's own report: 79 programs, templates 1.18 times slower (geometric mean), peak memory 0.76, `compiler` 25 ms against 3,075 ms of compile time. | [S] text of PR 109, 2026-12-20 |
| B3 | confirmed | As claimed, for mid-December 2026, Cranelift 0.138 with its default register allocator. | [S] `docs/architecture.md` at `e24c6f967`, lines 863–871 (time, 650 bytes) and 1344–1348 (`opt_level` none); `docs/memory-plan.md`, line 84 (650 to 930 bytes); `rvm/src/jit/codegen.rs`, line 79 (the default) |
| B4 | partly | The commit of 2026-10-17 (`147cfbacc`) deleted the Cranelift back end and added a bytecode compiler. The templates and the author's own assembler came a day later (`4db4bcec1`, 2026-10-18), and that commit dropped the `cranelift` and `cranelift-codegen` dependencies. `cranelift-entity`, which only holds data structures, is still used. The README says version 3 and later are on average 1.3 times as fast as version 2 on the R7RS benchmarks, **and that loop-heavy maths is still faster on the old Cranelift back end**. | [S] github.com/playX18/capyscheme: the two commits, `Cargo.toml` at each, README line 46, releases (v3.0.2, 2026-10-21) |
| B5 | partly | scheme-rs gives a function of its own, in Cranelift's `Tail` convention, to each procedure and to each continuation **that escapes**. A continuation that stays local is a block inside its function. PR 392, merged 2026-12-20, wrote the fast paths of three stack operations inline (pop the return address, pop and push the saved environment). `fib` went from 23.23 s to 11.73 s. | [S] github.com/maplant/scheme-rs PR 392; `src/cps/codegen.rs` at `4d7234f5f`, lines 1548–1646 (returns), 1870–1947 (which continuations get a function), 2211–2226 (signatures) |
| B6 | confirmed | As claimed. The conditions differ between the two; see the notes. | [S] github.com/CodingAnarchy/catallaxy `experiments/jit/README.md` (2026-10-13), lines 76 and 104–107; github.com/fzn0x/FastEmu PR 154 (merged 2026-11-30) and `docs/architecture/jvm.md`, lines 1325–1341 |
| B7 | partly | The authors published two sets. arXiv, May 2025: TPDE compiles 4.27 times faster than default Cranelift, for code at 0.61 of its speed. CGO 2026: 4.94 times faster, for code at **0.63**. In both, Cranelift's single-pass allocator works out at 1.59 times faster compilation for code at 0.46 to 0.47 of the default's speed. | [S] arXiv 2505.22610v1 §6.2; CGO 2026 paper §VI.B (home.cit.tum.de/~engelke/pubs/2602-cgo1.pdf). [P] The single-pass figures: the papers give each compiler's ratio to TPDE, and I divided them |
| B8 | partly | The JIT was turned on in Steel's main branch on 2026-03-05. The first **release** with it is 0.8.3, of 2026-08-20. It is on for the `steel` command. The library `steel-core` leaves it out by default. It uses Cranelift 0.119. The open aarch64 issue is a crash (#722, Raspberry Pi 5, gone with `STEEL_JIT=false`). Two open wrong-result issues (#678, #680) name no processor. | [S] github.com/mattwparas/steel: PR 637, commits `980a8cff3` and `77d171a98`, `Cargo.toml` files at `b4c8eb61d`, issues 722, 678, 680 (all open today); crates.io version list of `steel-core` |
| B9 | confirmed | As claimed: compile cost about a quarter, warm time 0.992, peak memory 0.855, against the build with Cranelift. | [S] github.com/weavefoundry/weavepy PR 107 (merged 2026-11-12); `docs/PERFORMANCE-PROGRESS.md`, lines 205–224 and 2602–2618 |
| B10 | confirmed | As claimed. Apple documents the first half. The second half rests on what five projects saw on GitHub's runners. I found no statement of it by GitHub or Apple. | [S] Apple, "Porting just-in-time compilers to Apple silicon"; the manual page `pthread_jit_write_protect_np(3)`, macOS 27.2; GitHub's reference for hosted runners; php/php-src PR 22853 (comment of 2026-07-23); fzn0x/FastEmu PR 119; carrick-sh/carrick PR 42; unicorn-engine/unicorn PR 2227; openjdk/jdk PR 26562 |
| B11 | confirmed | As claimed: 1,117,663 bytes of Wasm, one thread, best of 7: Cranelift 466.7 ms, Winch 58.4 ms. | [S] github.com/ivasmigins/onepass README at `1cf8fe900` (2026-12-13), table "Compile throughput"; `bench/results/compile.json` holds the same figures |
| B12 | partly | An absence cannot be proved. The exact statement is: **a search on 2026-12-23 found no published comparison, on one system under Cranelift, of tail-called fragments with plain native call and return.** Three near ones exist: scheme-rs PR 338, fz PR 585, and Teramim's notes, which name this measurement as still to be made. | see "B12 in detail" |

## Conditions that matter

**B2.**
- The machine was one x86-64 cloud VM with 4 virtual CPUs. Cranelift compiled on two background threads
  while the interpreter ran. The templates compile on the running thread [S].
- 13 of the 79 programs ran faster with templates. Six ran more than 1.5 times slower [S].
- The result files in the repository do not give the same figures. From the Cranelift run of 2026-12-17 and
  the template run of 2026-12-20, each corrected by its own Guile run, I get 1.14 times slower and 0.70 of
  the memory [P]. The page with the detailed table did not open for me.
- PR 126 (2026-12-22) found that the harness had added about 15 MB of its own to small peak-memory
  readings [S]. The ratio of the two builds changes little [I]. Teramim's older ratios against Guile were
  too good.

**B3.**
- Both memory figures come from one function: 715,217 IR instructions, with peaks of 470 and 666 MB.
  That is 657 and 931 bytes each [P].
- Its average was 33 IR instructions per bytecode instruction. A change of 2026-12-17 cut the count by 42% on
  the project's own measure (26.1 to 15.0) [S].
- 3,075 ms over the 85,381 bytecode instructions of `compiler` is about 36 µs each. The templates took about
  0.3 µs [P].
- `opt_level=speed` gave no faster code there. The single-pass allocator crashed, and so did turning frame
  pointers off [S].

**B4.** Version 2 compiled ahead of time. Version 3 also changed the port system, the inline caches and the
start-up. So 1.3 compares two versions, not two code generators [I]. The README names no machine and gives no
table.

**B5.**
- The return point of a call to another procedure is handed to that procedure. So it counts as escaping and gets
  a function of its own: the fragment model holds there. Blocks are for join points, and for local procedures that
  the compiler has turned into continuations [S].
- `tak` went from 11.85 to 5.92 s and `ack` from 13.86 to 8.74 s. The PR names no machine. scheme-rs has no
  interpreter and uses Cranelift 0.135 [S].

**B6.**
- catallaxy: Cranelift 0.136, integer-only functions, 200 to 480 bytes of code each, plus 0.1 ms once per
  process. Its author decided not to build the JIT [S].
- FastEmu: Cranelift 0.137.1 **with the verifier on**, an x86-64 Windows machine, methods of one game. The fast
  settings (single-pass allocator, no optimisation) give code 2.8 times larger, and loops 2 to 4 times
  slower [S].

**B7.** No optimisation of the IR in either case. Wasmtime of February 2025. Compile time includes turning Wasm
into IR, and linking. Machines: Xeon Gold 6430 and Apple M1; the text does not say which one the figure
shows [S].

**B8.** The setting was reverted on 2026-03-06 and put back ten minutes later [S]. The research record has it
back only by 2026-03-31. Steel's own CI runs with `STEEL_JIT` set to false [S].

**B9.** The change also cut the compile threshold to a quarter (from 2,000 to 500), so more code gets compiled.
Part of the cold-start gain can come from that [I]. The "quarter" is stated in the text, with no table. The
measurements are from macOS on x86-64, 2026-11-03 [S].

**B10.** Where the function returns 0, `MAP_JIT` memory is writable and executable at once, and the switch does
nothing (the manual page) [S]. So a hosted runner cannot catch a missing switch [I].

**B11.** Wasmtime 51.0.1 at its default level, `speed` (`crates/wasmtime/src/config.rs` at v51.0.1, line 1614;
the benchmark script passes no level) [S]. The time is the whole `wasmtime compile` process, less the same run
on an empty module.

## B12 in detail

Where I looked: GitHub issues, pull requests and Markdown files, Wasmtime's tracker among them (about 60
queries that answered); the topic list of Cranelift's chat archive; and four web searches [P].

The nearest under Cranelift:

| source | what it compares | result | why it is not the comparison |
|---|---|---|---|
| scheme-rs PR 338 (2026-07-31, closed unmerged) [S] | continuation returns that nest native frames, against returns through a loop (a trampoline) | depth 10: 0.61 against 0.62 s; depth 10,000: 0.74 against 0.52 s | a trampoline is not a tail-called fragment |
| fz PR 585 (github.com/jallum/fz, merged 2026-11-15, Cranelift 0.131) [S] | non-tail calls as native `call` then `return`, with the saved values in the machine frame, against tail calls with heap frames | 4.17 against 2.77 s and 286 against 253 MB, one program | in the first form a callee still resumes its caller by a tail call, so native frames pile up; the PR also replaced runtime calls with inline code |
| Teramim, `docs/chez-optimization-candidates.md` §3 (main, 2026-12-23) [S] | proposes exactly this split for its Cranelift tier | a guess of 10 to 25% gain on `fib` and `tak` | never measured; it asks for a small benchmark first, because return prediction is lost |

The nearest under other code generators:
- **LLVM 9, Xeon Gold 6142** (Farvardin and Reppy, PLDI 2020, §5.1.2 and §5.2.2) [S]. One compiler, six ways to
  hold frames. The four contiguous or segmented stacks beat heap frames with tail calls by 1.38 to 1.46 times
  on recursive programs. Taking away the processor's return prediction alone cost 2 to 7% on average there,
  15 to 30% on `fib` and `motzkin`, and 2% over all their sequential programs.
- **V8** (github.com/Lomchat/orthros, `docs/jit-code-shape.md`, 2026-11-12) [S]. In an x86-to-Wasm translator,
  native call and return was 23% slower than tail calls in a small test, and 7.8% slower in play.

[I] The result can go either way. It seems to depend on how much each call saves and restores.

## Other facts that bear on the design

1. [S] fz is one more Rust compiler that uses fragments on Cranelift. The research records do not list it. Since
   PR 1005 (merged 2026-11-27) a call that cannot suspend is a native call there. Before, the callee's body was
   copied into the caller. Compiling 100 chained functions fell from 69.7 to 2.12 billion instructions, and run
   time did not change.
2. [S] Cranelift saves callee-saved registers at entry, even for a call on a rare path. fz moved such a path
   into a stub reached by a tail call, and its programs ran 4 to 5% fewer instructions (PR 887).
3. [S] CapyScheme's author compared `Tail` with a convention that saves nothing and passes more in registers.
   He reports about 18% less code and 5 to 15% more speed (wasmtime PR 13913, comment of 2026-07-22). That PR
   is still open.
4. [S] In BAML's compiler, moving internal calls from the C convention to `Tail` with a pinned register left
   `fib(36)` as it was, 133.9 against 136.5 ms (BoundaryML/baml PR 5842, open, arm64 macOS).
5. [S] Apple's `jit-write-allowlist` entitlement stops a macOS app from calling
   `pthread_jit_write_protect_np`.
6. [S] Teramim's template build gave 2.7 times the interpreter's speed on AArch64 over the same 79 programs
   (PR 110, on a hosted GitHub Linux runner). Since 2026-12-23 its templates are written in Rust (PR 132).

## What I could not check

- The page with Teramim's per-program table (B2). It answered "not found".
- The machine behind the figures of scheme-rs (B5), CapyScheme (B4) and fz PR 585 (B12). None is named.
- An official statement from GitHub or Apple about the second half of B10.
- B12 as an absolute statement.
