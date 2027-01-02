# AGENTS.md

Shared project instructions for Codex and Claude Code. Edit this file for rules
that apply to both tools; `CLAUDE.md` imports it. Keep tool-specific configuration
out of this file. See `docs/README.md` for maintenance and handoff guidance.

## Project Overview

Patina is an R7RS-small Scheme interpreter written in Rust, for Linux and macOS: Windows and other non-unix targets are not supported (owner ruling of 2026-12-19 on #1054), and CI builds neither. The default backend is a register-based bytecode VM (`patina-vm`). A CPS tree-walking interpreter (`patina-tree-walker`) is also available via `--tree-walker`. Verify current compliance with the test commands below.

All runtime values are `TaggedValue` — 8-byte `Copy` words whose low three bits say what the word is: `000` a fixnum of 61 bits, `001` another immediate, told by its low byte, `010` and `011` a flonum of magnitude 2^-255 to 2^257, which has no box since 5f.5 (#1058; any other has one), and bit 2 set a heap reference, whose low four bits are its tag. A heap reference is the address of its object in the collector's spaces, every kind's since GC stage 5e.1 (#1057) deleted the last arena: tag `0100` is a pair, `0101` a VM closure, `0110` a vector, `0111` a record, `1100` a string, `1101` a symbol, `1110` a bytevector, and `1111` every other kind, told by its header (5f.3, #1058). A kind is in the small-object space (the vectors, strings, bytevectors, bignums, records, `values` objects and VM continuations over 8 KiB in the large-object space), in the non-moving space (a VM code descriptor, a symbol, a record type, a global cell and a binding record, the last two never a value), or in the immortal space (a primitive, a syntactic keyword's marker) (`docs/GC_DESIGN.md` §3.0, §3.2). No `Value` enum exists (fully removed). Macros and derived forms (`let`, `cond`, `do`, etc.) are implemented in Scheme (`lib/scheme/base/*.scm`), not as special forms.

## Workspace Structure

```
patina/
├── lib/scheme/             # R7RS .sld library files + .scm macro implementations
├── test-lib/               # third-party libraries the test lanes supply with
│                           # `-A`, NOT bundled — see test-lib/README.md
└── crates/
    ├── patina-gc/          # the collector's crate, below core: heap words, slots, host payload ids, reservations, layout tables and `declare_layouts!`, metadata bytes, blocks, the small-object space and the large-object space (5d.1, which core's vectors over 8 KiB are in since 5d.2, and its strings and bytevectors since 5d.3), the marker and `MarkRegion` with an inherent major (5a.6), which drives every production collection since 5a.12c, with every object of core's heap in its spaces since 5d.6, the ephemeron fixpoint, keyed by a bit of the key's metadata (`KEYHINT`; 5e.1, #1057), the weak and finalization registries, the verifier (5a.9), `HeapConfig` with the memory budget, `GcStats`, the `Mutator`'s words with their `event` bits, `GcAttrs`, the visitor contract (`SlotVisitor<M>`, `WalkState`), the provider contract (`RootProvider<M>`, `RootPass`), the root set (`RootSet`, `RootToken`) and `HeapTable`, the collector contract (`Collector<M>`, the `Roots` view, `MutatorSet`, `CollectionKind`, `PinToken`), which only tests implement at 5a's end, and the conformance suite (5a.8); a root provider is an `unsafe impl`, a crate that forbids unsafe code roots what it owns through core's `WeakRoots`, and only the driver reaches `Collector::collect` (GC stage 5a)
    ├── patina-core/        # TaggedValue, Heap, Environment, CoreExpr, CpsExpr, scope sets, SourceMap
    ├── patina-trace-derive/ # #[derive(Trace)] for structures outside the heap
    ├── patina-runtime/     # Backend trait, LibraryRegistry, internal stdlib primitives
    ├── patina-ir/          # ExprVisitor, CPS transform, re-exports CoreExpr types
    ├── patina-frontend/    # Lexer, Parser, Desugarer
    ├── patina-macros/      # syntax-rules with Racket-style scope-set hygiene
    ├── patina-pipeline/    # Legacy tree-walker embedding facade
    ├── patina-primitives/  # Shared backend-agnostic primitive implementations
    ├── patina-vm/          # Register-based bytecode VM (default backend); `src/jit/`, behind the feature `jit`, which the `patina` command turns on, is the compiled tier (#1441, `docs/VM_JIT.md`)
    ├── patina-tree-walker/ # CPS tree-walking backend (--tree-walker)
    ├── patina-interpreter/ # High-level Interpreter<B: Backend> API
    ├── patina-repl/        # rustyline REPL + script runner binary
    ├── patina-tests/       # integration tests, and the tests/scheme suite files
    └── patina-compat/      # third-party compatibility harness over compat/vendor/ (Track L)
```

## Development Commands

The Rust version is pinned in `rust-toolchain.toml` and rustup applies it
automatically inside the repo, so local builds and CI use the same compiler.
Bumping it is a deliberate one-line change — run the full gate below in the
same PR, since a newer clippy usually finds something.

```bash
# Build
cargo build --release

# Run REPL / script
cargo run --release --bin patina
./target/release/patina script.scm

# Routine verification (preferred — fast, covers R7RS compliance)
cargo build --release && ./scripts/run_chibi_tests.sh

# All Rust tests (no doc-tests)
cargo test --all --lib --tests

# Integration tests only
cargo test --package patina-tests

# The suite files under chibi and Gauche, checked against the divergence
# register (crates/patina-tests/tests/scheme/DIVERGENCES.tsv). Run it after
# touching any tests/scheme/*.scm; a missing oracle is skipped loudly.
./scripts/run_suite_oracles.sh
./scripts/run_suite_oracles.sh --list      # what they answer, checking nothing

# Larceny's R7RS suites (second opinion; not vendored — LGPL — so this runs
# from ~/Project/reference/larceny, which the script tells you how to fetch)
./scripts/run_larceny_tests.sh            # R7RS-small + Red edition, VM
./scripts/run_larceny_tests.sh --r6rs     # (r6rs …) emulation libraries
# A change that moves a Larceny tally re-pins that suite's rows in
# scheme_tests/reports/larceny_gc_stress.tsv, on every lane it moves, in the
# same PR: the nightly GC stress lane holds each suite to them. The script
# above warns when they differ; edit the rows' tallies, or re-pin them with
./scripts/run_larceny_gc_stress.sh --update-baseline [--tree-walker] [--r6rs] SUITE...

# Specific crate
cargo test --package patina-frontend

# Miri over patina-gc and core's unsafe code (CI's `miri` job runs it on
# every PR; it pins its own nightly, which the script says how to install).
# Run it after touching an `unsafe` block of patina-gc or patina-core; add
# `--tree-borrows` for the second borrow model.
./scripts/run_miri_core_subset.sh

# Lint / format (the release clippy lints the shipped build, without the
# stale-reference checks that debug and --all-features compile in)
cargo clippy --all-targets --all-features -- -D warnings
cargo clippy --release --all-targets -- -D warnings
cargo fmt --all -- --check
```

### Verification expectations

Use focused tests during iteration. For code changes, run the routine verification
above and the affected Rust tests. For a toolchain bump or a change whose scope
cannot be bounded, run the full Rust test, clippy, and format checks. For documentation-only
changes, check links, paths, and `git diff --check`; a Rust rebuild is unnecessary.
Report commands actually run, failures, and skipped checks. Never treat missing
external oracles as a passing comparison. If chibi is unavailable,
`SKIP_CHIBI_TESTS=1 cargo test --all --lib --tests` matches CI’s Rust lane,
but omits those external comparisons.

`.github/workflows/ci.yml` is the source of truth for the full gate. It skips
pushes and pull requests whose changes are confined to `PRD/`; mixed changes
run the full gate. A pull request in a GitHub stack (`gh stack link`) runs its
jobs only at the stack's bottom and top; one in the middle is covered by the
top's run and by its own local gate. See `docs/TEST_ORGANIZATION.md`, "CI
trigger scope", for GitHub's path-filter limits, the stack rule and
required-check considerations.

| Job | What it runs |
|---|---|
| Test Suite | `cargo test --all --lib --tests` on **ubuntu and macos** (`SKIP_CHIBI_TESTS=1`), among them a 1 M-frame recursion whose stack pages go back (`stack_cap_matrix.rs`, #910); then the embedding examples, and `many_heaps`, 300 interpreters alive at once, which fails where a heap's reservation of address space is short of the memory budget's size or a size was refused (#1053) |
| GC stress | `run_gc_stress_tests.sh` on a debug build, on ubuntu and macos: 17 GC- and control-relevant targets under `PATINA_GC_STRESS=3` (polls, since 5e.4, #1057; 13 or 101 for the five that poll most) and `scheme_suite.rs` at 32749, each with its test count and its collections pinned (#626), so that a target which gains or loses a test has its row in the script changed in the same PR (#877); the suite in two jobs of its own, the typed library's files and the rest (`--part`, #1359, #1584) |
| R7RS Compliance | `run_chibi_tests.sh` **and** `run_chibi_tests_tree_walker.sh`, both again under a heap limit of 16 MiB and the memory budget under a cgroup limit (the limits lane, 5g.8 on #1059), then `patina-compat check-smoke` on both backends, then the steady-state lane's per-PR rows (`run_steady_state.py --quick`, #652), then `retired_registers.rs` and `ephemerons.rs` in the plain release build, the one build that does not fill the window of a call or the one a tail call reuses (#714, #1441) |
| Compiled tier | `run_compiled_tier_tests.sh debug` and `release`, a job each on ubuntu, ubuntu on arm64 and macos: the VM with every body compiled at its first entry (#1441; `docs/TEST_ORGANIZATION.md`, "The compiled tier"). `debug`: `patina-vm`'s tests, the suite files on the VM and the control-flow matrix. `release`: the tier's own tests, the chibi suite, the GC differential and zeal lanes and the steady-state lane's per-PR rows, some of them again with every seventh test of compiled code failing (`PATINA_JIT_EXIT`) |
| New expander | On ubuntu, with `PATINA_EXPANDER=walk` (#1640; `docs/TEST_ORGANIZATION.md`, "The new expander"). `debug`: `scripts/syntax_case/walk.py rust`, every Rust test but the suite files, held to the list of those that do otherwise (`walk_differences.txt`), and the model's programs under zeal-major. `release`: the chibi suite on both backends, `walk.py files`, every suite file under both expanders, `walk.py code`, the VM's code for these files and for the packages of `compat/vendor/` from both, and the model's random programs on both backends |
| GC differential | `run_gc_differential.sh` on release built with `--features patina-core/gc-check` at stress 1 (every poll; every seventh on the tree-walker, #1057), after the positive controls of the stale-reference checks (#621), the GC protocol checks (#624), the retired-register checks (#625), the port table's and finalization registry's checks (#785), the host payload table's checks (#987) beside the drain's drop of a dead capture's, closure's and specifier's payload under F4 (#987, #988, #990, #992), the placeholder list's and namespace slots' checks (#836), the scope-set table's check (#788), the document tables' checks (#791), the code descriptors' poison check (#943), the frame account's recount — a frame measured again at mark and at its growth, the account against the ledger, a frame charged twice — and never-negative settlement (#991), beside its agreement with a raw frame's specifier (#1003), and the block side's poisoning sweep with the marker's and verifier's refusals of its poison, its quarantine of freed holes, its `PROT_NONE` on wholly free runs, and the block-reference stamp's refusals by the marker, the verifier and the accessors' check, on `TestModel` (5b.1, #1054), and core's pairs in the blocks since 5b.5, whose accessors refuse a stale stamp and `GC_POISON` (5b.2) — the defer-balance control, and the pair accessors' range check at the trust boundary, also in the plain release build — **and** on debug at stress 16; in both runs, after the suite files, the lent load (#948), whose values must match across GC off, default and stress, with on the VM at least `LENT_FLOOR` collections in the load, scaled down by the stress interval |
| GC zeal (`gc-zeal.yml`, path-filtered and weekly) | `run_gc_zeal.sh` on the same release `gc-check` build — the control suite files under `PATINA_GC_ZEAL=major` (zeal's trigger with the heap verifier on around every collection, 5a.9), with `PATINA_GC_PROTECT_FREE=1` (`PROT_NONE` on wholly free runs, 5b.1), both backends — then the lent load (#948), whose values must match GC-off, with on the VM at least `LENT_FLOOR` collections in the load, and `finished_forms_release_code` under zeal-major, for changes to the VM's runtime, compiler or types, `patina-gc`, the heap or `TaggedValue`, environments with their binding records, link tables, placeholder stores and namespace view, the literal pool and `CpsExpr`, libraries and import sets, the library loader or registry, either backend's `backend.rs`, the tree-walker's evaluator, the toolchain or the lane itself, and weekly on `main` |
| Rustfmt / Clippy | `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, and `cargo clippy --release --all-targets -- -D warnings` for the plain release build without the checks; `scripts/check_gc_trace_names.py`, that the trace code names every field (#623); `patina-gc`'s unit tests over the `threaded` build's bodies (5d.7, #1056); and the GC census's tests, with its feature (#651) |
| Suite oracles | `run_suite_oracles.sh` under chibi 0.12 and Gauche 0.9.15, pinned and built from source, against `DIVERGENCES.tsv` |
| Proof library | On a release build with the same chibi and Gauche: `scripts/proof/check_document.py --all-hosts`, that every example and excerpt of `docs/PROOF_LIBRARY.md` is what the library does; `which_rules.py`, the manual's table of rules; and `check_kernel.py`, the attacks on the kernel of `(patina proof)` (#1229). In the same job `scripts/typed/check-document.py --all-hosts`, the same for `docs/TYPED_LIBRARY.md` (#1315) |
| Typed library | On a release build: `scripts/typed/libraries.py`, the libraries of `lib/` that have a file of types beside them, with programs that use them, wrong versions of them, and each of their type lines asked with random values (`lines.scm`), since nobody checks those that are only believed (#1315); `refusals.py --quick`, that each place where the checker of `(patina typed)` refuses something has a reason in `refusals.txt`; `gallery.py`, checkers with one rule weakened, each with a program that gets through and fails; and `random-programs.py` and `small-world.scm`, short, with fixed seeds (#1314). A change to a refusing rule changes both lists in the same PR |
| Miri | `run_miri_core_subset.sh` on ubuntu, under the nightly the script pins (Q2 (a) on #1053): `patina-gc`'s unit tests and core's subset, under Stacked Borrows with strict provenance, each part in a job of its own (5d.1) and held to its pinned counts of tests passed and ignored (5a.10) |
| Nightly (`nightly.yml`, daily and when its lanes change) | `run_larceny_gc_stress.sh`, R7RS and `(r6rs ...)`, on each backend: Larceny's suites at the pinned commit under stress in the release `gc-check` build, each tally held to `scheme_tests/reports/larceny_gc_stress.tsv` (#626); and every row of the steady-state lane (`run_steady_state.py`, #652), its `stack-returned` row a 10 M-frame recursion whose stack pages go back, read through `committed-stack-bytes` (#910); and the soak (`run_soak.py`, 5a.13 on #1053), an hour of the REPL on each backend, L after every major slope-tested; and on the VM's compiled tier Larceny's suites, every steady-state row, and the tier's random programs from seeds of the day (#1441); and random programs around a host's primitives, which both backends have to answer alike, the VM interpreted and compiled (#1615) |

For GC/rooting changes, also run `scripts/run_gc_differential.sh` against release
and debug builds, and `scripts/run_gc_stress_tests.sh` after the Rust tests;
debug builds, and release built with
`--features patina-core/gc-check`, compile in the stale-reference checks (#621),
which panic on a use of a freed or reused slot, and fill a register its
liveness map retired with `DEAD_SLOT`, which panics when read (#625). For
changes to register liveness maps, safe points or collection triggers, also
run `scripts/run_gc_zeal.sh` on the release `gc-check` build. For backend semantics,
run both chibi backend scripts. Check CI results when a branch is pushed; a push
alone does not establish that checks passed.

For measured build timings and stale `target/` troubleshooting, see
`docs/TEST_ORGANIZATION.md`, “Local build performance”. Timings are machine-specific.

## Documentation

**Do not create new markdown files without user approval.** A user request to
create or restructure agent instruction files authorizes the files needed for that task.
Prefer updating existing docs for other work.

**PRDs are high level; work items are GitHub issues** (owner decision,
2026-09-19). A PRD says what a track is for, where it stands and which rules it
leaves behind. It does not hold the narrative of an individual defect: the
repro, the measurement against the references, the diagnosis and the notes for
a fix go in an issue, and the PRD carries one line linking to it. This is the
written form of the issue-first habit — file the issue before the fix, and let
the PR close it. `PRD/ARCHIVE/TRACK_L_LEFTOVERS.md` is the model: a short ledger
where the record it replaced, now `PRD/ARCHIVE/TRACK_L_SNOW_LIBRARIES_PRD.md`, had grown
past 2,500 and was carrying entries nobody could find — two defects were
re-diagnosed from scratch in 2026-09 that it had already recorded. **Search the
issues and the archive before filing**, for the same reason.

**Active planning docs:**
- `scheme_tests/reports/larceny_triage.md` — **the open defect queue.** Start here
  for macro/hygiene work: the hygiene queue (families 36 and 38) closed
  2026-08-31 with the matrix at 28 of 28, but the doc still records what each
  step did, the acceptance criteria, and the approaches measured and rejected
  — and the non-hygiene families are still open. Two PRs were closed for
  skipping it.
- `PRD/MILESTONES.md` — project history and achievements
- `PRD/ARCHIVE/phase1_cleanup_2026_03/PHASE1_CLEANUP_PRD.md` — archived Phase 1 cleanup tracker
- `PRD/phase1/DELIMITED_CONTINUATIONS_DESIGN.md`
- `docs/GC_DESIGN.md` — the collector as built today, on both backends (Collector/RootProvider traits, root inventory, staging); GC is always on since 2026-08-03 (#11). Rewritten as the redesign's stages land
- `PRD/GC_PRD.md` — design and plan for the GC redesign: representation, MarkRegion collector, JIT contract, steady state and limits, threading readiness
- `PRD/JIT_PRD.md` — design and plan for what follows the GC redesign: a faster interpreter, then a Cranelift JIT, which is in the VM (#1441) and on by default in the `patina` command since 2026-12-28 (D8; tracking issue #1207; each stage starts on the owner's word)
- `PRD/study/` — research records; `PRD/study/gc/` is the GC redesign study behind `PRD/GC_PRD.md`, `PRD/study/jit/` the one behind `PRD/JIT_PRD.md`
- `PRD/macro/SYNTAX_CASE_DESIGN.md` — syntax-case design, and the
  resolve-once-before-the-backends decision recorded for that rewrite. Its model
  and random programs are in `scripts/syntax_case/`: run `compare.py` there
  before and after a change to what a name in a macro means. Its `objects.py` checks the
  syntax objects of `patina-core` (#1640): `docs/GC_DESIGN.md` §9.11. The new expander that uses them,
  `patina-frontend/src/expander/`, stands beside the one in use until the owner says otherwise, and runs
  with `PATINA_EXPANDER=walk`. A change to what a macro or a name means goes into both, and
  `walk.py` there holds the new one to Patina's tests (`docs/TEST_ORGANIZATION.md`, "The new expander")
- `PRD/PROOF_PRD.md` — plan for `(patina proof)`, a small prover in portable Scheme that works like Lean 4;
  `docs/PROOF_LIBRARY.md` is its manual and a course on how Lean 4 works. Before a change to `lib/patina/proof/`
  read its chapter 19, which names the scripts to run (`scripts/proof/`)
- `PRD/TYPED_PRD.md` — plan for `(patina typed)`, types for Scheme programs as a library;
  `docs/TYPED_LIBRARY.md` is its manual and a course on how type checkers work. Before a change to
  `lib/patina/typed/` read the plan's section 5. Code and chapter change together, and
  `scripts/typed/check-document.py` runs the examples of the course and looks up its excerpts. A library with a
  file of types beside it (`lib/srfi/141.types`) changes together with that file: see `scripts/typed/libraries.py`
- `PRD/ARCHIVE/numeric_research/NUMERIC_SUMMARY.md` — canonical numeric tower guide

**Completed compatibility work:**

- `PRD/ARCHIVE/R7RS_LARGE_STATUS.md` — Red and Tangerine completed 2026-09-30
  with #577 and #578. Preserves dated library coverage and verification
  references; later R7RS-large work belongs in issues and the syntax-case design.
- `PRD/ARCHIVE/TRACK_L_LEFTOVERS.md` — Track L completed 2026-09-29 with #551.
  The final ledger preserves dated corpus and Larceny measurements, standing
  rules and separate follow-ups. The earlier working record is
  `PRD/ARCHIVE/TRACK_L_SNOW_LIBRARIES_PRD.md`; both are historical references,
  not active queues. New findings belong in GitHub issues.

**Feature docs:**
- `docs/README.md#library-bundling-policy` — **the standing bundling policy.**
  R7RS-large libraries (including drafts) and SRFIs are eligible, Patina's own
  extensions remain bundled, and libraries specific to another implementation
  stay external. Eligibility does not require immediate implementation. Check
  it before bundling anything; it also records provenance and test requirements.
- `docs/MACRO_SYSTEM.md` — macro system architecture (scope sets, flip-scope
  algorithm), and the two instruments for hygiene work: `PATINA_SCOPE_TRACE`
  (what scopes a binding actually gets, and how a reference resolved) and
  `crates/patina-tests/tests/hygiene_matrix.rs` (159 shapes in two tables — 28
  use-site binders scored against chibi and Racket, 131 generated and
  library-imported macros scored against chibi and Gauche — the scoreboard a
  hygiene fix is measured by)
- `docs/TEST_ORGANIZATION.md` — test structure and categories
- `docs/reference_impls/` — notes on Chibi, Chez, Gauche reference implementations

**VM backend docs (Phase 2A — complete):**
- `docs/VM_DECISIONS.md` — settled architecture decisions (master reference)
- `docs/VM_ISA.md` — instruction set architecture and semantics
- `docs/VM_COMPILER.md` — 2 pre-passes + 5-pass compiler pipeline
- `docs/VM_RUNTIME.md` — VmState, execution loop, control primitives, and the
  two instruments for control-flow work: §5.6's table of which dynamic state
  each transfer saves, restores or truncates, with the oracle panel (Chez,
  chibi, Gauche, Guile, Racket) that measured it, and its executable
  counterpart `crates/patina-tests/tests/control_flow_matrix.rs` — 92 rows
  (2 extent forms × 2 positions × 23 transfers), each naming the external
  implementations behind its expected answer, except the four
  `resume+outer-handler` rows (#944) and one `resume+handler-tail` row
  (#1200), which rest on documented semantics with no oracle behind them.
  Read both before touching `dynamic-wind`, prompts or continuations: they are
  scoreboards, and a fix that improves one row while breaking another fails
  them, which is how this area's defects have usually arrived
- `docs/VM_JIT.md` — the compiled tier, on by default in the `patina` command: how it works,
  its settings, and how to change, test and debug it. Read it before touching
  `crates/patina-vm/src/jit/`. A change to what an instruction does in the
  interpreter changes it there too
- `docs/VM_TESTING.md` — testing layers and commands

**Reference implementations:** a local chibi-scheme checkout may be at
`~/Project/reference/chibi-scheme`; do not assume it exists on another machine.
- `tests/r7rs-tests.scm` — comprehensive R7RS test suite
- Chibi’s `lib/init-7.scm` (inside that external checkout) — R7RS procedures implemented in Scheme

## Architecture: Critical Rules

**TaggedValue is `Copy`** — 8 bytes, never allocates for fixnum/bool/char/null. Never wrap in `Box` or `Rc`. The old `Value` enum is gone completely.

**The heap is reached through a context, and only a driver collects** (#703, #702) — the safe crates read and allocate through `Cx<'gc>` (`patina_core::Cx`): its methods take `&Cx`, a read, a store and an allocation alike (5e.2, #1057), since nothing beneath a context moves or frees an object; none lends a slice of an object's words, which a store would write under its reader, and a `Value<'gc>` cannot outlive the context it came from. A value written into a heap object goes through the store funnel (`Cx::store`), never through a cloned `Rc` payload. A primitive takes the context the machine makes for it (#706), and a host crosses its words into one (`NoGcScope::cross`). Only the holder of the carrier's `GcDriver` collects, and nothing beneath a context can name it: a loop entered while a context is live is nested, opens a `NoGcScope` and has no driver, so no call made beneath a context collects. Nothing outside the trusted crates (core, the VM, the tree-walker) keeps a `SharedHeap` across calls (#707): a loader borrows the heap for the call, and a `ParsedLibrary` keeps a clone only inside its `GcDeferGuard`'s `NoGcScope`, a core type, until `hand_to` or until it drops; a host reaches the heap through its interpreter's typed methods, and the raw `backend().heap()` beyond them (#831). Inside the trusted crates, which reach the heap's cell directly, `borrow()` is what a read, a store and an allocation take (5e.2, #1057), and there is no `borrow_mut()`: the heap whole is the driver's, at a collection, and a teardown's (`heap/cell.rs`). A collection panics on an outstanding `borrow()`, so never hold one across a safe point or a call that may run the program's code; extract to a `let` first:
```rust
// WRONG — the borrow lives through the if-let body:
if let Some(v) = heap.borrow().method() { run_the_program(v)... }
// CORRECT:
let v = heap.borrow().method();
if let Some(v) = v { run_the_program(v)... }
```

**Unsafe code is confined to four crates** — `patina-gc`, `patina-core`, `patina-vm` and `patina-tree-walker` may hold `unsafe` code, each `unsafe` block with a `// SAFETY:` comment (clippy's `undocumented_unsafe_blocks`, denied in each crate's `Cargo.toml`); every other crate except the test crate `patina-tests` carries `#![forbid(unsafe_code)]` at its root, roots what it owns through core's `WeakRoots`, and turns no raw word into a `Value` (a `pub unsafe fn`). See `docs/GC_DESIGN.md` §7, "Where `unsafe` code may be".

**`SourceLocation::source` is `Arc<str>`** (not `Rc`) — required by `Backend::Error: Send + Sync + 'static`.

**Macros vs special forms** — `let`, `cond`, `case`, `do`, `and`, `or`, `when`, `unless`, `case-lambda`, `define-record-type` are macros in `lib/scheme/base/*.scm` and `.sld` files. The CoreExpr IR has 13 variants: `Literal`, `Var`, `Quote`, `Quasiquote`, `Lambda`, `If`, `Set`, `Begin`, `Define`, `Import`, `Expand`, `App`, `Apply`. `define-syntax` is compiled during desugaring — there is no `DefineSyntax` CoreExpr variant.

**Library primitives** must be registered in both the primitive registry AND the library builder in `patina-runtime/src/stdlib/internal_<name>.rs`.

**An import installs a binding, not a value** — the importer and the library share one location, so what the library assigns later the importer sees (R7RS §5.2, #406). In a namespace each name is a binding record over a cell, and an import is a record over the exporter's cell, which `Library.exports` holds; a frame's import is a marker in its slot beside the cell (`patina-core/src/binding_record.rs`, `docs/GC_DESIGN.md` §4.7, #834). Resolve modifier names with `ImportSet::resolve_bindings` in `crates/patina-runtime/src/import_set.rs`, then install each original export with `Library::import_into` (through `import_export` on the VM, to preserve primitive-shadow invalidation). Program/library imports, `eval`/`load`, and `environment` share that policy; a new path must too. Never use `env.define(name, export_value)`, which freezes a copy. See `docs/TEST_ORGANIZATION.md`, “Import modifier policy and context coverage”, for the policy table. A Rust-built library exports the cell its binding names (`Environment::cell_of`, `Library::export_cell`); `Library::export_value` makes a free cell, which its importers share. Primitives registered from Rust share like everything else: chibi and Gauche agree that a program's `(set! list-copy …)` reaches the libraries that imported it, and copying them left a re-exporting library's importers stale (`BindingCell` in `patina-core/src/binding_record.rs` has the measurement).

**A fast path keys on the binding, never on the spelling** — nothing in Patina decides what a call means from the *name* it was written with: `apply`'s lowering (#443), the tree-walker's `call/cc` (#441) and the VM's `call-with-values` and `dynamic-wind` sequences (#442) each ask what the name is bound to, the last behind a guard that falls back to an ordinary call once the procedure is rebound. So do the machines' control primitives: each picks `call/cc`, `force` and the rest by the qualified name of the binding they came from, so a host's primitive of the same name in a library of its own is an ordinary primitive (#710). So do the backends before they hand a top-level form to the library loader: `define-library` and `library` head a library only while unbound (#610, `patina_frontend::is_define_library_form`), and a bare `import` is loaded by the backend only while its head is bound to the `import` marker (#677, `patina_frontend::top_level_import_sets`). Keep it so. A name that a library's macro writes is looked up in that library, never where the macro is used: the desugarer links such a *reference* where it emits it (#438, #837, #1604, `Desugarer::early_bound`), to the library's binding, or, where the library does not bind the name, to a record that holds nothing, so that it is unbound (#1598): the node keeps its spelling and carries the record, so a recogniser keyed on the spelling reads the wrong binding where the program has defined that spelling since, and one that ignores the binding misses a program's own definition. A reference to a binding the use site does not reach by that spelling — the library's private one, one a macro introduced, or one the program has defined the spelling over since — is *relinked* and linked too (#837, `Desugarer::link_definition_env_refs`): the node carries the spelling its template wrote and the record of its macro's binding, and the VM gives its call a fast path by what the record's cell holds, as it does for a linked one (#1640). A relinked keyword is resolved through the record it travels with, in the form's table (`EarlyBinding::relinked`) and in a generated macro's relinks. In the expansion's syntax a relinked identifier has a spelling of its own, which is bound nowhere and is no name: nothing may read it as one, or compare it as text (but for `%identifier-position`, which tells two fields of one name apart by it, #887); `Desugarer::resolve_reference` and the literal matcher ask the table, and so does every step that turns one into data, where it is the name its template wrote (`Desugarer::identifier_datum`, #887). `patina_core::by_spelling`, which exempted such names from the renaming early binding did until #837, went with the last of them.

**A procedure that calls back into the program is written in Scheme, or runs the procedure as a frame of the machine** — a Rust primitive's frame cannot be part of a continuation. A continuation captured inside a procedure the program passed it (a comparator, `call-with-port`'s procedure) and re-entered after the primitive returned has nothing to return into: the VM answered stray internal values, the tree-walker abandoned the form, where chibi and Gauche resume the call (#471). For a host's primitive that calls back from Rust, both backends let such a continuation resume and raise a catchable error where the callback returns with no primitive to take its value: on the VM the frame under the callback says so (#972, #1048; `callback_stub` in `patina-vm/src/runtime/control.rs`, #1066), and on the tree-walker the end of the callback's continuation (`ContValue::ReturnToRust`, #1517). A delimited one the tree-walker refuses where it is invoked. So `map`, `for-each`, `member`/`assoc` with a comparator, `call-with-port` and the file variants are Scheme (`lib/scheme/base/higher_order.scm`, `lib/scheme/file/`), over primitives for the part that calls nothing back, and a new procedure that takes a procedure argument is too. So are `parameterize`'s install and restore of a procedure a program wrote to act as a parameter: `%parameterize-swap!` calls nothing from Rust, and for a list with one has the machine call `%parameterize-each` (`patina-primitives`' `parameterize_each.scm`, which the swap has the machine evaluate on first use; #784, #817). Where Scheme costs too much, the machine runs the callee: the VM in a stub frame as its control primitives do — `force` (#476): Scheme cost 80% on the VM, the stub 8–9%; the tree-walker's `force` is native CPS — or, for a primitive of either backend, a resumable primitive (`PrimitiveFn::new_resumable`) returns `patina_primitives::Step::Call` and is resumed with the result, the VM running the call in `resume_stub`'s frame and the tree-walker under a `ResumePrimitive` continuation — the parameter converters' `make-parameter`, `%parameter-convert` and `%parameter-set!` (#478), and `(patina internal io)`'s `call-with-input-file` and `call-with-output-file`, made resumable so that their opens collect and retry (#607). `eval` and `load` return `Step::Eval`, a datum for the machine to evaluate: the VM compiles it into a closure the stub frame calls, the tree-walker runs it on the trampoline it is on (#477); so does `%parameterize-swap!` on its first use on a heap, to compile its loop (#817). A library's body is the program's code too, so the environment procedures (`environment`, `null-environment`, `scheme-report-environment`) do not load from Rust: they are built-ins that answer `BuiltinStep::LoadLibrary`, keeping their progress as data (the namespace they build in an environment specifier, the import sets still to import as a list), and the machine runs the load from the stub frame, the VM by `LoadLibraryAtCall` in `load_stub`, a variant of the resume stubs' layout (`resume_step::LOAD`), and the tree-walker at the top of its trampoline (`StepResult::LoadAtCall`), resuming the primitive with the library or the error its load failed with (#947). `BuiltinStep` is the workspace-internal superset of `Step`, which hosts may match and which keeps its four cases (Q2 (b) on #782): a built-in that answers it is registered with `PrimitiveRegistry::register_builtin`, into the registry's side table, not as a new `PrimitiveHandler` case. On the VM each load collects inside its body with the driver `LoadLibraryAtCall` lends (4e.8b, #948); the tree-walker's stays deferred for good (the owner's ruling of 2026-12-01), though its trampoline polls before each load of a call. Every procedure above now runs its callee as Scheme or as a frame of the machine, and no primitive of Patina's that a program can reach calls it back from Rust: the last three, which the internal libraries still exported, went with #1503. A host's primitive can (`ApplyContext::apply_in`, on a nested loop beneath its context, #706), so the machinery for it stays, and its tests call the primitives of `(test from-rust)`, a host's that `patina-tests` registers (`common::with_calls_from_rust`). The cost of the Scheme ones, measured 2026-09-24 on the VM: a loop of nothing but two-argument `member`/`assoc` 19% slower, one of comparator `member` 75%; the chibi suite unchanged.

**A comment that argues "no safe point here" comes with an `AssertNoGc` at the same lines** — a window whose soundness rests on where the GC safe points are, rather than on a root (a value held only in a Rust local until the next write, the extent vectors a capture made, held only in Rust until its continuation object holds them), is asserted, not only argued. Open a `patina_core::AssertNoGc` over it: every poll site panics while one is open, in debug and `gc-check` builds, even in a nested loop that could not have collected (#624). A window that closes partway through a callee is passed to it by value and dropped where it closes, as the VM's `push_wind_step` does before it calls the thunk. Only the holder of the carrier's `GcDriver` collects, and only with no `NoGcScope` open (#702): every nested entry into a loop opens one and has no driver, except the loops of a load that a VM load stub's `LoadLibraryAtCall` starts at dispatch level, to which it lends the driver through a `LentDriver` only it makes (4e.8b, #948; their sites' reasons carry `[stub-lent]`). A Rust scope or value that holds heap values across a call that can evaluate defers with `GcDeferGuard::holding`, a `NoGcScope` whose drop panics if a collection ran inside it. The exception is a primitive: `patina-primitives` has no `GcDeferGuard`, and the values a primitive holds across `ApplyContext::apply_in` (the list a host's `member` walks) are its context's, which the `NoGcScope` of the nested loop that runs the call keeps live, or, on the tree-walker's detached `ApplyContext for Evaluator`, which no loop runs above, the holder's guard each of its methods takes (`docs/GC_DESIGN.md` §7). Review a "no safe point" comment without the scope as a missing assertion. See `docs/GC_DESIGN.md` §7.

**A walk of code grows its stack, and holds the code to a depth** — every stage between the reader and a backend walked code by recursing on it, a native frame or more per level and no check, so code nested about 1,000 deep overflowed the main thread's stack and aborted the process on both backends, from 243 levels of `let` on a 2 MiB thread (#617). A recursive walk of what a program wrote — a datum, a macro's pattern or template, `CoreExpr`, `CpsExpr`, the VM compiler's trees — calls `patina_core::walk::ensure_sufficient_stack` at its recursive entry (`ensure_sufficient_stack_if` where most nodes are leaves), which moves it to a new segment when the stack runs low; a tree type's `Drop` asks `has_stack_room` and hands its children to `drop_deep` when there is none; and a walk up a chain, as an environment's parents, is a loop. Where the walk meets the program's code it also refuses a form nested past `walk::MAX_FORM_DEPTH` with a syntax error a program can catch: the desugarer counts the forms it is inside (`open_forms`), the macro expander what is left of the limit below the use it expands (`Expander::at_depth`), and the macro compiler, the quasiquote derivation, `cond-expand` requirements, import sets and library declarations count their own nesting. A new walk of code does the same. Data a program builds is not code: `quote` keeps a datum of any depth, and only a walk of code is held to the limit. So a walk of data is a loop over a stack of its own, as `write`'s two are (#668). A chain as deep as a recursion, as the tree-walker's continuations are, is walked in a loop, shared by its clones, and dropped by a `Drop` that asks `has_stack_room` too (`SharedCont`, #769). A call that Rust makes into the machine nests on the native stack as a walk does (#1520): each backend asks for stack where it enters one (`across_reentry` on the VM, `CpsEvaluator::run_trampoline` on the tree-walker) and where an import loads a library inside another's load, and past `walk::MAX_REENTRY_DEPTH` such calls the next raises `&stack-exhausted`. A new way into a machine from Rust goes through these.

**A host keeps a value through a handle** — a `TaggedValue` roots nothing once the evaluation that answered it returns, so a later evaluation that collects can free it (#605). The embedding API answers `Owned` handles (the `eval_*` methods, `Interpreter::lookup`), which the heap's handle table (`patina-core/src/heap/handles.rs`) roots until each is dropped; read one with `display_tagged(&value)` or `raw_value(&value)`. A host makes values in `Interpreter::with`, whose context lets one leave only as a handle (`cx.hold`), and calls a procedure with `Interpreter::call`, a driver entry over handles, which applies it as a top-level form without consulting a binding. It registers a primitive of its own with `Interpreter::register_primitive` or `register_resumable`, which export it from a library of the host's for a program to import, and charges what it holds outside the heap for its values through `Interpreter::external_bytes` (#710). An environment the host builds is held the same way, by the `OwnedEnvironment` that `Interpreter::new_environment` answers, which holds a host namespace, a namespace whose parent is the global one (#620, #835); a handle holds no frame (`Heap::hold_namespace` panics on one; `Heap`'s and `Cx`'s `hold_environment`, which held one, went at 5e, #1057), and the workspace builds its frames with `Environment::child_frame`, which nothing roots between calls; a frame reaching the VM's compile of a form that Scheme `eval` or `load` evaluates through an environment specifier a host made over it (`Cx::alloc_environment_specifier`), or of a host primitive's `Step::Eval` or `ApplyContext::eval_expr` in it (#853), answers an error naming its kind, where the tree-walker evaluates one by name (#835). The interpreter's methods are typed (`gc_stats`, `take_interrupt` and `display_notation`, beside `interrupt_handle`, `external_bytes` and `with`, and `lookup`, `define`, the `_in` forms and `backend().global_namespace()` for environments, #831, #839; the teardown tests read the `#[doc(hidden)]` `heap_probe`), and what they do not cover is the raw layer outside #601's promise, which `backend().heap()` reaches; the loader's borrowed `&SharedHeap` is workspace-internal and outside it too. A host binds through the interpreter too: `Interpreter::define` and `define_in` go through `Backend::define_in`, which on the VM marks the primitive a definition rebinds, as the `Define` instruction does; `Environment::define` and `set` write the binding alone: VM code compiled while the name was a primitive's sees the first from the next form on (#1642), and never the second (#673).

**A symbol handed across an untraced boundary is held by a handle or pinned** (ruling 8 on #782) — the heap's intern table is weak since GC stage 5c.6 (#1055, `docs/GC_DESIGN.md` §9.2): an interned symbol lives while something traced holds it, and once a collection takes it, its name interned again is another object. So a Rust structure that outlives a call and names things keys them by a Rust string (`Rc<str>`), or keeps the symbol where a trace reaches it (a root provider, a `HandleTable` field, a host's `Owned` handle); a bare symbol word in an untraced table compares unequal, by `eq?`, to the name's symbol after a collection, and in a debug or check build panics as stale. A program sees none of it: an ephemeron holds an interned key strongly, and a symbol's identity hash is its name's. A new kind of holder joins the test `a_name_interned_again_is_the_symbol_still_held` (`gc_shared_tests!`).

**A scope set kept to resolve with is traced** (5c.9 on #1055, `docs/GC_DESIGN.md` §9.10) — a collection drops a top-level definition a macro introduced once no code links its record and nothing live carries the scope of the expansion that introduced it. So a structure that keeps a `ScopeSet` past a safe point in order to resolve a reference by it later reports the set: `ScopeSet`'s `Trace` does, so its field is derived and never `#[trace(skip)]`, or the set is an identifier's or a macro object's in the heap's table. A binder's own set is not reported (it names nothing), and reporting one would keep every such definition for good.

**Error formatting** — use `format_interpreter_error(&e, &source_map.borrow())` (from `patina-interpreter`) rather than `e.to_string()` to get caret-style source context and macro expansion chain.

## When Adding Features

**New primitive:**
1. Implement shared primitives in `crates/patina-primitives/src/primitives/<category>.rs`. A primitive takes the context (`fn(&mut Cx<'gc>, &[Value<'gc>])`, registered with `PrimitiveFn::new_cx`), and reaches the heap only through it; a store goes through the funnel (`Cx::store`). `docs/VM_DECISIONS.md` §6 has the signatures (#706).
2. Register it after every primitive already registered: at the end of the `register_last()` that `primitives/mod.rs::register_all()` calls last, after `debug::register`, when that function is its category’s (today it is `gc::register_last`), and otherwise in a function of its category’s that `register_all()` calls after it. Never append to a `register_last()` that another one follows: a primitive registered among the others moves every later one’s index, and a shift of one cost `string-ports` about 1% in cycles at the same instructions (#608).
3. Export from the library builder in `crates/patina-runtime/src/stdlib/internal_<name>.rs`. A primitive procedure is immortal since GC stage 5c.5 (#1055): `Heap::alloc_procedure` is for a library as it is built or a host's registration, and code that a running program can reach again and again (a primitive that defines one, a compiler that supplies one) takes the heap's one of the name, `Heap::shared_primitive` or `Cx::define_primitive`; `immortal_primitives.rs` holds both backends to it.
4. For control primitives, check each backend’s dispatch/ApplyContext implementation; test both backends.
5. If it calls a procedure the program passed it, it does not make the call from Rust: write it in Scheme over a primitive, or where that costs too much make it resumable (`PrimitiveFn::new_resumable`), handing each call to the machine as a `Step::Call` (see "A procedure that calls back into the program" above). If it loads a library, it does not call `ApplyContext::load_scheme_library` either (the one exception is `%parameterize-swap!`'s load of `(scheme base)` on its first use, #817): it is a built-in (`PrimitiveRegistry::register_builtin`) that answers `BuiltinStep::LoadLibrary`, keeps what it needs afterwards in the step's `state`, and is resumed with the library or the error its load failed with, as the environment procedures are (#947). Never add a case to the public `Step` or `TaggedStep`, which hosts may match exhaustively (`docs/README.md`): a step only built-ins take goes in `BuiltinStep` and `TaggedBuiltinStep`.
6. If it needs a collection at its own call — `(gc)`, an open retried after `EMFILE` (#607) — it is resumable and answers `Step::Collect`, with what it needs afterwards in the step's `state`; the machine suspends the call and collects where a safe point may, or posts and counts the collection where collection is deferred (#639, `docs/GC_DESIGN.md` §7). `Heap::request_gc` only arms the next safe point.
7. If it makes something as large as the program asks (a vector of a given length, a copy, an append, a list of a vector's elements), it calls `primitives::make_room` with the size before it changes or allocates anything, returns its error as it is, and is registered with `.sized()`: where the heap's limit has no room the machine collects at the call and calls the primitive again from the start (5e.8, #1057; `docs/GC_DESIGN.md` §6.5). A write to a port asks through `before_writing`.
8. If it reads standard input, it calls `before_reading` (`primitives/io/ports.rs`; `before_reading_datum` where it passes over whitespace) before it consumes anything, and is registered with `PrimClass::Transfer`: a read that would wait has an idle collection first and is then called again from the start (5e.6, #1057, `docs/GC_DESIGN.md` §6 and §7).

**New Rust call into the evaluator, or environment built from Rust** (#622) — anything the workspace `clippy.toml` lists under `disallowed-methods`: `ApplyContext::apply_proc` and `eval_expr`, `run_synchronously`, the VM's `execute`, `execute_nested`, `execute_lent` (a lent load's loops, which may collect, #948), `run_loop_until` and `across_reentry`, the tree-walker's trampoline entries and `eval`'s expansion, library loading on either backend, `Backend::eval_in`, `call_owned` and `notify_idle`, `Interpreter::eval_*`, `call` and `notify_idle`, the historical `Pipeline` trait's `eval` and `eval_program`, and the frame constructors: `Environment::child_frame` and `for_temporaries`. A call made beneath a context is not on the list, since the brand covers it: a higher-order primitive's `ApplyContext::apply_in` and `load_scheme_library` take its context, so it holds only values of it across them and no borrow (#709), and nothing beneath a context collects (#707).
1. Prefer not to make one: a primitive hands the call to the machine (`Step::Call`, `Step::Eval`; see "A procedure that calls back into the program" above).
2. Otherwise put `#[expect(clippy::disallowed_methods, reason = "…")]` on the narrowest `let`, match arm or statement around the call, never `allow`. A tail call is bound in a `let` that carries the `expect` and returned (clippy's `let_and_return` skips a `let` with attributes, measured on 1.97.1); only a function whose one statement is the call, a wrapper, takes the `expect` on the function, since there it covers nothing else. The reason says what the frame holds across the call and why that is safe: it holds nothing it reads afterwards; a root reaches it (a library being loaded is rooted by its registry entry, #677); a guard on the data protects it (`GcDeferGuard::holding`, as `ParsedLibrary` takes), or the data are values of a context, beneath which nothing collects (`NoGcScope::cross`, as an expansion's are, #704); the state is in the machine (a pushed frame, `Step::Call`, `resume_stub`); or the call runs on a nested loop that defers. A site that is none of these says so. The reason opens with its tags, from the closed list `REENTRY_TAGS` in `crates/patina-interpreter/src/reentry_lint_control.rs` (`[may-collect][rooted] …`), whose pinned count for each tag the change updates (#948).
3. A function that runs Scheme from Rust goes on the list when a caller can hold heap values across it outside a boundary that already carries a reason; otherwise the `expect` inside it suffices. So `expand_for_eval` and `eval_step` are listed, for `resumable_step`, which holds a primitive's state and the step's stacks across them, while the registry's `apply_*` methods are not (their callers are the dispatch loops and the detached context, each with its reason, and a primitive calls back beneath its context), nor are the constructors (bootstrap on a fresh heap). A listed public entry also goes into `crates/patina-interpreter/src/reentry_lint_control.rs`, whose `expect`s fail clippy when an entry stops matching.
4. A new `thread_local!` goes on its crate root's `#![expect(clippy::disallowed_macros)]` list with what it holds. Clippy takes that lint only at a crate root, so once a crate has one, the lint passes every later one; `every_thread_local_is_listed_at_its_crate_root` in `reentry_lint_control.rs` fails until the static is named there.

Test crates, the REPL and test and example targets are exempt (`clippy.toml`'s header). `docs/GC_DESIGN.md` §7 has the reasoning, and the three sites that were none of these, all closed.

**New Scheme library:**
- Internal Rust primitives: `crates/patina-runtime/src/stdlib/internal_<name>.rs`
- Library definition: `lib/scheme/<name>.sld`
- Scheme implementations: `lib/scheme/<name>/<file>.scm`

**New heap object type** — a kind of a fixed size, or of a length that fits the spaces' 8 KiB, is an object of the collector's blocks since GC stage 5c (#1055; `docs/GC_DESIGN.md` §3.0). There is no other home for one since 5e.1 (#1057) deleted the arenas.

With `heap/block_numbers.rs` as the model, or `heap/block_units.rs` with its three users for one that is a run of units and no reference (5d.3, 5d.4), or `heap/block_values.rs` for a run of values (5d.5), or `heap/block_continuations.rs` for one filled in place from words a crate above core holds (5d.6):
1. Declare the kind in `declare_layouts!` in `crates/patina-core/src/heap/layouts.rs`: tag `0b1111`, the next header code, and each field by its role (`value`, `fixnum`, `raw(T)`, `host` for a host payload's id, `entry` for an entry of one of the heap's tables), with `never_barrier: true` where nothing writes it after it is made. The build checks the structure; it cannot check a role, which the `LayoutPromise` beside the table promises, and a value declared `raw` is a lost edge. No field needs `Drop`. Its row joins the layout table's test in the same file.
2. Give it its header code and its `BlockObject` variant in `heap/block_objects.rs`. `Heap::block_object` ends in a catch-all, so its arm is added by hand; the compiler names the other matches (the type, the reference trace, the size, and `type_name` in `heap/mod.rs`).
3. Put its allocator and typed accessors in a module of its own, `heap/block_<kind>.rs`, with `const` assertions of the offsets they read. `Heap::alloc_words` allocates in the small-object space, in `Lane::Pairs` for what a program keeps and `Lane::Apart` for what mostly dies before the next major; `alloc_old_words` in the non-moving space, for what code or a Rust table names by address; `alloc_immortal_words` only for what the binary bounds (M1), never for what a running program can make again and again. An accessor reads through `headered_as` and `read_object_word` and answers by value. A field written later is written by one function of that module, beneath the funnel (`Cx::store`), as `Heap::write_mutable_cell` is, with `Heap::store_word`, which holds the write barrier, never the slot's own `store`; it joins the test `every_store_into_an_old_object_is_logged` (7a, #1492). Both take a shared heap (`&self`, 5e.2 on #1057): a counter one moves is a `Cell`, and a table one reaches is behind a `HeapTable`, never a plain field.
4. A Rust value it owns (an `Rc` of a host structure) is a host payload behind a `host` field: see below.
5. A major traces it by the table. Its arm in `trace_block_object` is for the reference marking and the verifier, and takes the kind apart by name (`scripts/check_gc_trace_names.py`).
6. Record it in the census (`census_alloc_block`, or `census_alloc_run` for a run of values), display it in `crates/patina-core/src/debug_format.rs`, and add its sentinel to `heap::trace_sentinels`, run once with a field's role declared `raw` or its trace line deleted, to see it fail. Its module joins `SUBSET` in `scripts/run_miri_core_subset.sh`, whose pinned counts move with the tests.
7. If a program can make an object of the kind again as the same object, `eq?` to one a collection could take, an ephemeron must never break for it (PRD §9.5): `block_ephemerons::holds_key` holds an interned symbol so. Add a test beside `a_symbol_only_an_ephemeron_holds_is_made_again` (`ephemerons.rs`).

Two parts of it at length, the second for a structure outside the heap too:
1. **A Rust value an object owns** (an `Rc` of a host structure) is a host payload, as the tree-walker's captures, closures and specifiers' environments and macros' bodies with their relinks are (#987, #990, #992, #1026; `docs/GC_DESIGN.md` §4.6): the object holds a `HostId` (a macro's is in `heap/block_macros.rs`, the other three's 16 B handles in `heap/block_objects.rs`, and a fifth kind's, a name too long for its symbol, in `heap/symbols.rs`; each one's layout declares the id's word `host`), and the value a new arm of `HostPayload` in `crates/patina-core/src/heap/host_payloads.rs`, registered before its object is allocated and told the object's word afterwards (`Heap::alloc_closure`, `HostPayloadTable::set_owner`) and read by a typed accessor on the table that clones its `Rc`s out under the table's guarded access (`HostPayloadTable::environment`; only the closure read, on every tree-walker call, and marking's `HostPayloadTable::clone_out` are unguarded). A major hands the id to `CorePayloads::trace` (`heap/major.rs`), and the reference walks' arm in `Heap::trace_block_object` reports it (`edges.host(id)`) to `trace_host` (`heap/gc.rs`); both trace what the entry holds, cloned out with the table closed, by `trace_payload`, one arm per kind: a new kind adds an arm there, and joins the count of handles in `run_major` (`heap/major.rs`); a major's prune (`CorePayloads::prune`, by `HostPayloadTable::queue_dead`) queues a dead owner's entry as `FinalKind::HostPayload` and the drain drops it, neither keyed on the kind, except that a kind holding an environment must be weighed in `HostPayloadTable::queue_dead`'s specifier bookkeeping and in `last_holder_namespaces`' namespace count (ruling 6 (iv) on #782): the table's matches name every arm, so the compiler lists them; its allocator charges the object's words, and what of the payload is the object's own (a capture's stacks, a macro's relinks) `CorePayloads::trace` counts live by the same figure; the rest is charged elsewhere (a namespace its `NamespaceCharge`, a frame the frame account, the entry the slab, a lambda's shape its `CodeCharge`, #1354). Its tests are a sentinel (`heap::trace_sentinels::closure_shape_and_environment`) and a drain test (`heap::finalize::tests::a_dead_closures_payload_is_dropped_by_the_drain_not_the_sweep`).
2. **Trace it by name** (#623, `docs/GC_DESIGN.md` §5.4): its arm in
   `trace_block_object`, and any trace function it calls, takes every
   field apart with no `..` and no catch-all arm, and a field or payload
   that holds no value is written `field: _` or `Variant(_)` with a comment
   saying what it holds instead.
   `scripts/check_gc_trace_names.py` enforces both and lists the trace
   functions; a new one joins the list. Then add a sentinel test that makes
   the object with a fresh value in each traced field, reachable only through
   it, collects, and checks each survived (`heap::trace_sentinels`) —
   and run it once with the trace line deleted, to see it fail (#164's rule).
   The same two rules hold for a new field in any traced struct or root
   provider (`VmState`, `Environment`, `CpsContinuation`, …): a destructure
   cannot judge whether a field needs tracing, and a sentinel can. A
   structure outside the heap derives `Trace` instead of a hand-written
   trace (`patina_core::Trace`, #686): the derive takes it apart by name, a
   field whose type has no `Trace` does not compile, and a field that holds
   no value is `#[trace(skip, reason = "…")]`. Its sentinel test is the
   same, run once with the field marked `skip`. One field that holds values
   is skipped too, the VM's register stack (#906, #908): a walk of the frames
   traces it, under each frame's map, and its `reason` names the walk,
   which is on the script's list. A field like it needs the same three: a
   hand-written trace on the list, the reason naming it, and a sentinel
   test of what the walk keeps and what it does not.

**New CoreExpr form** (rare — prefer macros):
1. Extend `CoreExprKind` in `patina-core/src/core_expr.rs`
2. Add desugaring in `patina-frontend/src/desugarer/mod.rs`
3. Update visitors/CPS lowering in `patina-ir/src/` and evaluation in `patina-tree-walker/src/eval/cps_eval/`.
4. Update compilation in `patina-vm/src/compiler/` and runtime handling as needed.
5. Test both backends.

## Error Types by Layer

| Layer | Type | Crate |
|-------|------|-------|
| Lexer | `LexError` | patina-frontend |
| Parser | `ParseError` | patina-frontend |
| Desugarer | `DesugarError` | patina-frontend |
| Tree-walker | `EvalError` | patina-tree-walker |
| VM | `VmError` | patina-vm |
| Interpreter | `InterpreterError<E>` | patina-interpreter |

## Working across agents

- Read `git status` before editing; preserve user and other-agent changes.
- Use separate worktrees when Codex and Claude Code work concurrently. Avoid
  sharing a build target when either session may clean it.
- For handoffs, record the task, branch/worktree, changed files, checks run, and
  remaining work in the conversation or an existing planning doc. Tool session
  history and private memory are not a shared project specification.
- Keep durable decisions in the existing design/planning docs linked above.
  Treat dated counts, timing measurements, and archived plans as historical context;
  confirm current behavior in source and tests.
