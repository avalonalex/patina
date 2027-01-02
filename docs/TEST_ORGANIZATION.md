# Test Organization Strategy

## Overview (Updated 2025-12-12)

The Patina test suite has grown significantly (~1,500 tests) and follows a clear organizational pattern:

1. **Unit Tests** - Component-level tests inline with source code
2. **Integration Tests** - Full-stack tests in dedicated `patina-tests` crate

## CI trigger scope

[`ci.yml`](../.github/workflows/ci.yml) skips the full workflow when all changed
paths are under `PRD/`, using `paths-ignore: ['PRD/**']` on both main-branch
pushes and the existing pull-request targets. A change outside that tree
triggers every job as before, including changes to other documentation,
fixtures, tests, scripts, or the workflow itself. PRD-only reviews still need
local link/path checks and `git diff --check`.

This uses [GitHub's native path filtering](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#git-diff-comparisons):
pull requests compare against the merge base; pushes compare before and after.
Diff timeouts or pushes of more than 1,000 commits run the workflow anyway;
filtering considers only the first 3,000 changed files, so split unusually
large mixed changes into smaller reviews.

Main has no required status checks as of 2026-09-30. Before requiring these
checks, revisit this opt-out: [GitHub leaves required checks pending when a
whole workflow is filtered out](https://docs.github.com/en/pull-requests/how-tos/merge-and-close-pull-requests/troubleshooting-required-status-checks#handling-skipped-but-required-checks).
Such a policy needs a check that runs for every PR and accounts for skipped jobs.

[`gc-zeal.yml`](../.github/workflows/gc-zeal.yml) is filtered the other way:
it runs when a change touches what its lane checks most directly (see "GC
lanes" below), weekly on `main` for whatever the filter misses, and by hand
(`workflow_dispatch`). [`nightly.yml`](../.github/workflows/nightly.yml)
runs daily on `main`, by hand, and on a pull request that changes one of its
lanes' own inputs (the scripts, the pinned baseline, the workflow). The same
caveat applies to both.

**Stacked pull requests** (owner's ruling, 2026-11-16, which replaces the
2026-11-08 one that kept stacked pull requests on local gates until they were
retargeted). A chain of pull requests linked as a
[GitHub stack](https://docs.github.com/en/pull-requests/get-started/about-stacked-prs)
(`gh stack link`, bottom to top) triggers the three workflows as if each
targeted the stack's base, so a stacked pull request no longer waits to be
retargeted to `main`. Every job in them carries one `if:`, which runs it for a
pull request in a stack only at two places:

- the **top** (`stack.position == stack.size`), whose diff against the stack's
  base holds every change below it, so its path filters and its checkout cover
  the whole stack;
- the **bottom**, the lowest unmerged one (`stack.base.ref` equal to the pull
  request's own base), which is what a partial merge lands next.

A pull request in the middle shows its jobs as skipped. It is covered by the
top's run and by its own local gate, recorded in its description; it gets a
run of its own when the ones below it merge and it becomes the bottom. A
pull request outside a stack, a push and a schedule have no `stack` in their
event, and run every job as before
([the metadata](https://docs.github.com/en/pull-requests/how-tos/merge-and-close-pull-requests/optimizing-ci-for-stacked-pull-requests)).
Merging the top merges every pull request below it, each as its own squash;
after a partial merge GitHub rebases the branches that remain. A skipped job
satisfies no required check that a later policy might add: the caveat above
holds here too.

**The compiled tier's lanes** have a job of their own since 2026-12-28 (#1441), two parts on three systems. Their steps
in the Test Suite and R7RS Compliance jobs, of 12 to 15 minutes and 2, went with it.

**Lanes that were off pull requests** (2026-12-22 to 2026-12-23, #1178, undone
at GC stage 5c's exit check, #1055). Miri, GC zeal and the macOS halves of the
Test Suite and of GC stress ran only on the push to `main` while 5c's last
pull requests landed: over the 54 pull-request runs before, the CI took 22
minutes in the median and 41 at most, and those lanes set it (Miri 21 minutes
in the median, zeal 19, the Test Suite on macOS 19). They run on every pull
request again.

The GC stress lane left the Test Suite job for one of its own on 2026-12-22,
which stays: on ubuntu the tests took 8.5 to 10 minutes and the lane after them
5 to 6. It became two jobs an OS on 2026-12-26, `scheme_suite.rs` and the
other seventeen targets (#1359): in turn
they took 15 to 25 minutes on ubuntu by then, by the runner, and reached the
limit once. The suite's job reached it again on 2026-12-27, with the type
checker's tests for conditions (#1311): the checker is one large Scheme program
that every test runs again, and under stress the tree-walker needed longer for
its files than for all the others. So under stress the VM alone runs
`typed/check-*.scm`, `exercises.scm` and `report.scm`; without stress, in the
Test Suite, both backends do.

It reached the limit a third time on 2026-12-31 (#1584), so the suite is two
jobs too: the typed library's files and the rest (`--part suite-typed` and
`--part suite-rest`, beside `--part targets`). That alone would have gained
about a fifth. `typed/again.scm` took 372 of the suite's 479 s on an M4 Pro,
since one thread ran it on both backends, most of that on the tree-walker. So
the two backends of a file are now two pieces of work, which different threads
take, and the longer part takes 308 s there. No part can be shorter than its
longest piece: when one gets near the limit again, look for a file to split
first.

## Test Structure

```
workspace/
├── crates/
│   ├── patina-core/
│   │   └── src/
│   │       └── *.rs          # ~138 unit tests inline
│   │
│   ├── patina-macros/
│   │   └── src/
│   │       ├── compiler/tests.rs    # Extracted test module
│   │       ├── expander/tests.rs    # Extracted test module
│   │       └── *.rs          # ~183 unit tests inline
│   │
│   ├── patina-frontend/
│   │   └── src/
│   │       └── *.rs          # ~100 unit tests inline
│   │
│   ├── patina-ir/
│   │   └── src/
│   │       └── *.rs          # ~22 unit tests inline
│   │
│   ├── patina-runtime/
│   │   └── src/
│   │       └── *.rs          # ~9 unit tests inline
│   │
│   ├── patina-tree-walker/
│   │   └── src/
│   │       └── *.rs          # ~15 unit tests inline
│   │
│   ├── patina-pipeline/
│   │   └── src/
│   │       └── *.rs          # ~13 unit tests inline
│   │
│   ├── patina-interpreter/
│   │   └── src/
│   │       └── *.rs          # ~3 unit tests inline
│   │
│   └── patina-tests/         # Integration test crate
│       ├── Cargo.toml
│       └── tests/
│           ├── common/       # Test utilities
│           ├── integration/  # Chibi comparison tests
│           ├── scheme/       # *.scm test files, run by scheme_suite.rs
│           │   ├── control/  #   evaluation order, tail calls, wind, parameters
│           │   ├── reader/   #   identifier syntax
│           │   ├── expansion/#   macros, include, core syntactic bindings
│           │   ├── data/     #   values and conversions
│           │   ├── stdlib/   #   the (scheme …) libraries
│           │   ├── srfi/     #   bundled SRFI behaviour
│           │   ├── proof/    #   (patina proof), all tests of one library
│           │   ├── typed/    #   (patina typed), likewise
│           │   └── libraries/#   import/export machinery visible from Scheme
│           └── *.rs          # Feature-specific tests
```

### Reader properties and fuzzing (#366)

`patina-frontend/tests/reader_properties.rs` generates arbitrary Unicode and
combinations of Scheme syntax, and checks every split in representative inputs.
Its shared `tests/support/reader_checks.rs` compares `Parser::parse_all`,
successive whole-text parses, chunk-fed `Reader`, and repeated port reads. It
compares the successful prefix **and** accept/reject outcome, exercises trial
EOF and consumed-buffer compaction, and compares cyclic graphs iteratively.
This is agreement between entry points, not an external conformance oracle.

`patina-primitives/src/primitives/io/datum_writer_properties.rs` constructs
data independently of the reader, writes it, reads it and checks the runtime's
`equal?`. It extends #368's symbol property to strings, characters, booleans,
fixnums/bignums/rationals/reals/complexes, bytevectors, proper/improper lists and
vectors. Trees use depth 5 and a target of 64 nodes; separate 1–8-node pair/vector
graphs exercise cycles and sharing. `write`, `write-shared`, and (for trees)
`write-simple` are covered. Generated NaNs have the canonical payload because
Scheme text does not encode NaN payloads; signed zero and exactness are checked.
Writer output also goes through the shared reader comparison.

These properties run in the normal Rust CI lane with seed 366, 256 cases per
property and a 4096-step shrink limit (1024 symbol cases). Increase the
ordinary sampling budget with `PROPTEST_CASES`; failures print minimized inputs.
Keep discovered defects as named regressions and fuzz seeds. #565 is the first:
`#0=#0#` must not expose an internal label placeholder.

```bash
cargo test -p patina-frontend --test reader_properties
cargo test -p patina-primitives datum_writer
cargo test -p patina-repl --test reader_robustness
PROPTEST_CASES=10000 cargo test -p patina-frontend --test reader_properties
```

`patina-repl/tests/diagnostics.rs` also checks source spans (#367) through both
backends: repeated identifiers, reordered macro arguments, Unicode and mixed
line endings, and deferred calls into included, loaded and library files.
Core tests check document identity across same-named inputs, retained excerpts,
stream compaction and GC slot reuse. `script_running.rs` runs one program twice
on each backend and compares the identity hashes it prints (5c.7, #1055), which
two placements of the heap must not change. Parser tests distinguish program identifier
occurrences from ordinary interned read data; quoted pair/vector cycles check
that annotations do not escape into Scheme values.

`patina-frontend/tests/number_literals.rs` checks the shared number scanner
(#369) through whole-text parsing, token replay, ports and `string->number`:
prefix ordering, radices, SRFI 169 separators, exact decimal conversion limits,
float rounding and error positions in the original spelling. The numeric Scheme
suite checks complex exponent signs, polar exactness, non-decimal infinity/NaN
and zero-denominator read errors on both backends; external differences are in
`DIVERGENCES.tsv`. CLI diagnostic snapshots pin the single-character carets.

`reader_robustness.rs` runs child processes with deadlines on both backends:
million-element lists, million-level nesting, million-directive sequences and
million-character strings with Unicode, escapes and an unterminated variant.
This keeps stack aborts and hangs observable without taking down the test runner.

Code nested deeply has its own pair (#617). `patina-tests/tests/deep_nesting.rs`
generates its programs and runs them on both backends on a thread with a 2 MiB
stack, in a test binary of their own: shapes nested past the depth the old walks
aborted at run, one just short of `patina_core::walk::MAX_FORM_DEPTH` compiles,
runs and is dropped, and code nested past it is refused with an error a `guard`
around `eval` catches. `patina-repl/tests/deep_code.rs` runs the binary on its
main thread's stack, where an uncaught refusal is reported and fails the run.
The macro shapes run 400 deep, not 1,000: expanding a macro copies what it
substitutes, so their cost grows with the square of their depth. Unit tests in
`patina-core`, `patina-ir` and `patina-vm` hold each walk and each tree's `Drop`
to the same on a smaller stack.

`deep_nesting.rs` holds what runs nested to it too (#1520), on the same 2 MiB
stack: calls that a host's primitive makes back into the program, and code it
evaluates, nest to `walk::MAX_REENTRY_DEPTH` and are refused past it with an
error the program catches; and 1,000 libraries, each importing the next, load by
a program's `import` and by `environment`. A recursion through `dynamic-wind`,
`call-with-values`, `with-exception-handler` or `force` goes 300,000 deep
(#769), a body has 50,000 expressions (#1413), and data nested 1,000,000 deep is
written by each of the four procedures (#668).

The separate `fuzz/` workspace uses libFuzzer and the same reader comparison.
It does not format arbitrary-depth data. Invalid UTF-8 is discarded at the
`&str` API boundary; byte-decoding tests remain in `patina-core`. The target
checks both varying chunk lengths derived from the input and single-character
feeds. The checked-in seeds and dictionary cover directives, escapes, numbers,
comments, labels and incomplete input. Generated corpus and failure artifacts
are ignored, while `fuzz/Cargo.lock` pins the fuzz dependencies.

Run this short smoke test from the repository root (nightly is used only for
fuzz instrumentation; the normal toolchain stays pinned):

```bash
rustup toolchain install nightly --profile minimal
cargo install cargo-fuzz --locked
mkdir -p fuzz/corpus/reader
cargo +nightly fuzz run reader fuzz/corpus/reader fuzz/seeds/reader -- \
  -max_total_time=60 -max_len=4096 -timeout=5 -rss_limit_mb=1024 \
  -seed=366 -dict=fuzz/reader.dict
```

The first corpus directory receives discoveries; tracked seeds stay unchanged.
The timeout, input-length and RSS limits bound a run and expose pathological
inputs; a passing smoke run does not prove an asymptotic resource bound. For a
failure, use the artifact path reported by libFuzzer:

```bash
cargo +nightly fuzz tmin reader fuzz/artifacts/reader/<artifact> -- -max_total_time=30
cargo +nightly fuzz run reader fuzz/artifacts/reader/<artifact>
```

See the [cargo-fuzz tutorial](https://rust-fuzz.github.io/book/cargo-fuzz/tutorial.html)
for running and reducing targets. There is no scheduled fuzz CI job; ordinary
properties run in CI and this command is the bounded fuzz smoke lane.

### The collector conformance suite (5a.8, #1053)

`crates/patina-gc/src/conformance/` is `PRD/GC_PRD.md` §14's conformance
suite: nine entries, each instantiated for `MarkRegion<TestModel>`,
`NullGc<TestModel>` and a reference collector over `TestModel` (its
`suite!` macro), in two placements, every object in the small-object space
and objects in the non-moving and immortal spaces too (5c.1, #1055), so 54
tests, plus a tenth entry per collector, a young
value surviving a minor, written and ignored until stage 7. `large_objects`
is 5d.1's (#1056), and the random graphs hold large vectors since.
`canonical_keys` is 5c.12's (#1055): PRD §9.5's canonicality over the
model. Core's three cases of it are
`a_symbol_only_an_ephemeron_holds_is_made_again` and
`a_type_only_its_record_leads_to_is_the_key_still` in
`crates/patina-tests/tests/ephemerons.rs`, on both backends, and
`heap::trace_sentinels::an_ephemerons_marker_is_its_forms_marker_again`,
since no program holds a syntax marker as a value. Each entry
judges soundness on every collector and completeness on a collector that
reports a collection complete (`docs/GC_DESIGN.md` §11 item 10). It runs
with `patina-gc`'s unit tests (`cargo test -p patina-gc`), in the Test
Suite job and under Miri. The production `MarkRegion<CoreModel>`
is not one of its collectors; `heap::fixpoint_tests` in `patina-core`
holds the production path to core's own marking and sweep.

### Poison under lazy sweep (5b.1, #1054)

Check builds run a poisoning sweep at the end of every major's pause, which
fills each granule a major leaves free with `GC_POISON`, and the marker and
the verifier refuse the poison (`docs/GC_DESIGN.md` §11 item 13). It runs
on core's pairs since they moved into blocks at 5b.5, whose controls are
#621's pair controls restated for a granule (`heap::check::`,
`heap::block_pairs::`); `patina-gc`'s own run on `TestModel`. Its positive
controls, in CI's "Positive controls for the checks" step on the release
`gc-check` build (`cargo test --release -p patina-gc --features gc-check
--lib -- --include-ignored …`, 5 tests):

- `mark_region::tests::the_poisoning_sweep_poisons_the_dead_and_spares_the_live`:
  a dead pair's and a dead vector's words read poison after a major, a
  live object's do not, and a block nothing lives in is poisoned whole;
- `mark_region::tests::a_stale_pair_reference_reads_poison_and_is_refused`:
  a stale pair validates by its tag, and the marker refuses its poisoned
  fields;
- `mark_region::tests::a_stale_vector_reference_names_poison_and_is_refused`:
  a stale vector's poisoned header makes validation refuse it, which a
  check build turns into a panic;
- `verify::tests::a_stale_reference_after_the_poisoning_sweep_is_reported`
  and `verify::tests::a_poison_or_dead_slot_word_is_reported`: the
  verifier's `Violation::Poison` and `NotAnObject` for both, and for a
  poison or `DEAD_SLOT` word in a field or a root.

Each was run with its detector deleted, and failed (#164's rule): the
sweep's call or its fill (the first three and the verifier's stale control),
the marker's field check (the pair control), its refused-target check (the
vector control) and the verifier's check (both verifier controls). In a
plain release build the four that need the sweep are ignored.

The second pull request of 5b.1 adds two detectors (`docs/GC_DESIGN.md`
§11 item 13). The quarantine holds every granule a major frees out of reuse
for the next two majors, in every check build. `PROT_NONE` on runs of
blocks that are all free is a heap's choice, which core makes from
`PATINA_GC_PROTECT_FREE=1`, refused outside a check build. The zeal lane
(`scripts/run_gc_zeal.sh`) sets it on its zeal runs, both modes, each one
interpreter in one process; no cargo test lane does, since a test process
holds many heaps and a fault ends every test in it. Their controls join the
same CI line, whose `mark_region::tests::a_stale_` filter takes them (7 tests
with PR 1's):

- `mark_region::tests::a_stale_pair_reference_is_not_allocated_over_in_quarantine`:
  a pair that died is not allocated over in the two majors after, so a stale
  reference still reads poison at the third, and the marker refuses it;
- `mark_region::tests::a_stale_reference_into_a_protected_run_faults`: a
  stale reference into a protected run faults where it is read. The read is
  made in a child process, the `#[ignore]`d `protected_run_child`, which
  does nothing unless `PATINA_GC_PROTECT_CHILD` is set; the control asserts
  the child died by `SIGSEGV` or `SIGBUS`. Unix only, and not under Miri.

Each was run with its detector deleted, and failed: the quarantine's call,
its release of a granule one major early, or the lazy sweep's test for a
held granule (the quarantine control, with the behaviour test
`a_freed_granule_is_held_for_two_majors_then_handed_out`); classification's
count of held granules (`a_block_of_garbage_is_free_once_its_quarantine_has_passed`);
and the protection's call (the `PROT_NONE` control). With the lift of the
protection at a block's take deleted, the test binary dies by `SIGBUS`.
Tests that counted on a freed granule's reuse after one major run the
quarantine's two majors first in a check build (`QUARANTINE` in
`mark_region::tests`).

The third pull request of 5b.1 adds the block-reference stamp (ruling
T2-1 (a) on #1052; `docs/GC_DESIGN.md` §11 item 13): in every check build a
block reference carries its granule's generation in bits 48–63, and a
granule moves to its next generation where it enters the quarantine. Its
controls join the same CI line, through `mark_region::tests::a_stale_`,
`verify::tests::a_stale_reference_` and `space::marker::tests::a_stale_`
(12 tests with PRs 1 and 2's):

- `mark_region::tests::a_stale_reference_to_a_reused_granule_is_refused_by_the_marker`:
  a stale reference to a pair whose granule holds another pair after the
  quarantine, which no poison sees, is refused where the marker meets it
  as a root;
- `mark_region::tests::a_stale_reference_to_a_reused_granule_fails_its_accessor_check`:
  `Regions::check_stamp`, which core's accessors call, passes the live words and refuses the stale one;
- `space::marker::tests::a_stale_ephemeron_key_is_refused`: the
  marker's same refusal on an ephemeron's key, the stale word made by moving
  its granule's generation directly;
- `verify::tests::a_stale_reference_to_a_reused_granule_is_reported`: the
  verifier's `Violation::Stale`, the object there not walked from it.

Each was run with its detector deleted, and failed: the generation's move
at the quarantine's entry (the marker's and accessor's mark-region
controls, the verifier's, and the behaviour test
`a_freed_granule_moves_one_generation_and_a_survivor_none`); the marker's
check at each of its sites, each failing its own control; the
assertion they share (every marker control); the accessor check's
panic; and the verifier's report. Tests that fabricate a stale word to
exercise validation or the rescan stamp it as its granule is
(`Regions::stamped`), so the stamp passes it to what they test, and tests
that tell a granule handed out again compare addresses
(`Address::of_word`), not words. In a plain release build the stamp's tests
are ignored, but for `a_word_is_stamped_with_its_granule_s_generation_in_a_check_build`,
which shows that build stamps nothing.

The large-object space's freed runs (5d.1, #1056) have the same detectors,
and their controls join the same CI line by the same filters:

- `mark_region::tests::the_poisoning_sweep_fills_a_freed_run_and_holds_it_for_two_majors`:
  a freed run reads poison to its last word, and is handed out after the
  third major and not before;
- `mark_region::tests::a_stale_reference_to_a_freed_run_is_refused`: the
  marker refuses a reference to it on its poison;
- `mark_region::tests::a_stale_reference_to_a_reused_run_is_refused_by_its_stamp`
  and `…_fails_its_accessor_check`: the run another object holds now, by the
  stamp, at the marker and at an accessor;
- `mark_region::tests::a_stale_reference_into_the_middle_of_a_run_is_refused`:
  a reference to a dead object whose pages a longer run has joined, which
  names no run's start;
- `verify::tests::a_stale_reference_to_a_freed_run_is_reported`: the
  verifier's report of a freed run.

Each was run with its detector deleted, and failed: the fill, the hold
shortened by a major, the generation's move, the marker's stamp check and
its refusal of a page where no run starts. So was each step of the space
that a test here is for (`space::los::tests`, `space::marker::tests`,
`space::blocks::tests`): 31 mutations in all, each failing at least one
test.

### Vectors in the blocks (5d.2, #1056)

`heap::block_vectors::tests` makes vectors of the lengths at which something
changes: a granule's rounding, the inline bump's last size, the small-object
space's last, 1,023 elements, a page of the large-object space, and more than
a block of it. It reads each through every accessor, copies and appends them,
and stores through the funnel's element and its ranges, in debug, release `gc-check` and plain
release, and under Miri. `heap::trace_sentinels::vector_elements` holds the
first, middle and last element of a short vector, of one longer than a line,
and of a large one whose last is past the marker's first range entry.
#621's vector controls are restated for a granule's stamp (`heap::check`,
`heap::gc::tests::marking_a_free_vector_panics`), and two are new:

- `a_vector_word_outside_the_reservation_is_refused_in_every_build`, in the
  plain release build too, beside the pair's;
- `an_element_read_refuses_gc_poison`, a check build's, of an element read
  alone and through the view.

A compile-fail doctest on `VectorElements` holds the rule that the view lends
no slice of a vector's elements, and one on `Cx::vector_elements` the
context's. `heap::cx::tests::a_borrow_of_the_context_stands_beside_a_store_and_an_allocation`
pins what a view and a lent name answer across both (5e.2, #1057). One on
`Heap::vm_continuation_words` holds the same of a continuation's words (5d.6),
which it answers through the view.

### Strings and bytevectors in the blocks (5d.3, #1056)

`heap::block_strings::tests` and `heap::block_bytevectors::tests` do the same
for strings and bytevectors, at the lengths that change something: a
granule's rounding, a line, the small-object space's last (2,046 characters,
8,184 bytes), a page of the large-object space, and more than a block of it.
Each checks its constructors against one another, copies and concatenations,
a copy within one object in both directions of overlap, a store beside its
neighbours, a range past the end, which is refused before anything is
written, and the bytes the account is charged. #621's string and bytevector
controls are restated for a granule's stamp (`heap::check`,
`heap::gc::tests::marking_a_free_string_panics`), with
`string_char_of_a_freed_string`, `string_copy_from_a_freed_string` and
`bytevector_u8_ref_of_a_freed_bytevector` beside them, and these are new:

- `a_string_word_outside_the_reservation_is_refused_in_every_build` and
  `a_bytevector_word_outside_the_reservation_is_refused_in_every_build`, in
  the plain release build too;
- `a_read_refuses_gc_poison_and_what_is_no_character` and
  `a_read_refuses_gc_poison`, a check build's. Half of a `GC_POISON` word is
  a legal character, so a poisoned string is refused by its header, and the
  check of a unit refuses what is no character at all;
- `an_accessor_refuses_another_kind_in_every_build`, for strings, vectors and
  pairs (#1196): the kind was a `debug_assert!`, so a release build read a
  pair's words as characters. In the plain release build too.

Compile-fail doctests on `StringChars` and `Heap::get_bytevector_bytes` hold the rule
that nothing lends a slice of either, and one on `Cx::string_chars` the
context's.

### Bignums and ratnums in the blocks (5d.4, #1056)

`heap::block_bignums::tests` checks a bignum of each sign at the lengths that
change something (none, each way the limbs are copied out, the small-object
space's last, 1,023 limbs, and the large-object space's first), with
`GC_POISON`'s bits, a reference's and 0 among its limbs; the order, `eqv?`,
`equal?` and hash of integers read in place, against `num-bigint`'s, over
pairs about the fixnum and `i64` edges; sums, differences and products by one
limb computed in place, against `num-bigint`'s, with carries and borrows
through every limb; and a ratnum's parts. The sentinel is
`heap::trace_sentinels::ratnum_parts`. The arithmetic itself is held to
`num-bigint` by `heap::numeric::tests` (#1197, #1198).

### Records and multiple values in the blocks (5d.5, #1056)

`heap::block_record_instances::tests` and `heap::block_values::tests` check
an object of each length that changes something (none, either side of a
granule, the small-object space's last, 1,023 words, and the large-object
space's first), before and after a major that only the object is rooted
through; a record's word, on its own tag; a field's write; the refusal, in
every build, of a record of another count than its type's; and `equal?` and
its hash through records, a cycle among them. The sentinels are
`heap::trace_sentinels::record_type_and_fields` and `values_elements`, and
the two markings are held together by
`heap::fixpoint_tests::records_and_values_mark_the_same`.

### The address form of a pair (5b.2, #1054)

`heap::block_pairs::tests` reads and writes a pair through every accessor
and through both funnel slots, in debug, release `gc-check` and plain
release, and under Miri (`scripts/run_miri_core_subset.sh`'s subset). The
accessors were twins of an arena pair's until 5b.5. Its controls:

- `a_word_outside_the_reservation_is_refused_in_every_build`: a pair word
  whose address is outside the reservation's data panics at the accessor, in the
  plain release build too, where CI runs it beside the defer-balance
  control, and beside the same refusal of a VM closure's word (5c.4) and of
  a small headered object's (`an_object_word_outside_the_data_is_refused_in_every_build`,
  5c.5);
- `a_stale_pair_is_refused_by_its_accessors` and
  `an_accessor_refuses_to_read_gc_poison`: a check build's refusals of a
  stale stamp and of a `GC_POISON` word, in CI's core `gc-check` controls
  line.

Each was run with its detector deleted, and failed: the accessors' stamp
check, their poison check, and `Regions::slot`'s range check.

### Miri over the collector's unsafe code (5a.0.4 and 5a.10, #1053)

`scripts/run_miri_core_subset.sh` interprets under Miri, with strict
provenance, in Stacked Borrows or, with `--tree-borrows`, Tree Borrows, the
unit tests of `patina-gc`, all of them, and of the `patina-core` modules
that hold `unsafe` code. It pins its own nightly, which its header says how
to install, and holds each part to pinned counts of tests passed and
ignored, for each system it runs on (Linux has one more ignored
`patina-gc` test than macOS). Since 5a.3's PR 4c, `HeapTable` and its
unguarded read are `patina-gc`'s, so their tests run in that part, with the
root set's and, since PR 5, the collector contract's (`MutatorSet`'s
registry, `PinTable`, `Roots`), and since 5a.6 the marking's (the
per-object validation, the marker, `MarkRegion`); core's subset keeps the host payload and
port tables, whose tests reach the unguarded read through core's calls. Run it after touching
an `unsafe` block of either crate, and when `rust-toolchain.toml` is bumped
(raise its nightly to the same release). Core's modules whose tests run Scheme programs or deep
structures are left out, as too slow there; the header lists them, and each
test Miri cannot run carries its reason in an `ignore`. Its first run found
#1072.

**CI's `miri` job** runs the script on ubuntu-latest for every pull request
and push to `main` (5a.10; ruling Q2 (a) on #1053: a nightly pinned by date,
for this job alone). The job installs the nightly the script prints with
`--print-toolchain`, so the date has one copy, and caches Miri's standard
library under that name. Locally, on the M4 Pro (2026-12-08, with 5a.5's
spaces), core's subset took 127 s and `patina-gc` 29 s; on 2026-12-11, with
5a.6's marker and `MarkRegion`, 152 s and 525 s under Stacked Borrows and
181 s and 622 s under Tree Borrows; on 2026-12-14, with the budget sweeps
cut (#1116), 184 s and 251 s under Stacked Borrows. The job's limit is 45
minutes. On 2026-12-23 the two parts in one job took 20 to 43 minutes, by
the runner it drew, so each runs in a job of its own since 5d.1 (#1056),
`--part core` and `--part gc`, which also run one part alone locally. By
5e.6 (#1057, 2026-12-25) `patina-gc`'s part took 30 to 45 minutes alone and
passed the limit three times in a day. It runs as four processes at once
since (`GC_SPLIT` in the script), whose counts are added up and held to the
pinned ones, so that a test the split leaves out or runs twice fails it; and a
run of blocks, which several of its tests fill, is 16 blocks under
`cfg(miri)` where it is 128 (`RUN_BLOCKS`). The
large objects' conformance entry walks fewer and smaller objects under
`cfg(miri)`, and in one placement. Two of
`patina-gc`'s tests write and read back every byte of up to sixteen pages,
which took Miri nearly four minutes; under `cfg(miri)` they check the bytes
near each page's edge and the range's ends, and every 97th. Two more,
`budget`'s sweeps of the stack cap and the heap reservation, try every
combination of 56 sizes for three readings, arithmetic with no unsafe code,
which took Miri 9 and 5 minutes; under `cfg(miri)` they try only the special
sizes and each power of two exactly (`sweep_sizes`), and take 10 s and 6 s. A provenance
error fails the script: a scratch test in `patina-gc` that read through a
pointer made from an integer failed a local run with Miri's
strict-provenance error (shown once, on macOS, in 5a.10's pull request).

### The compiled tier (feature `jit`, #1441)

The VM's compiled tier ([VM_JIT.md](VM_JIT.md)) is in `crates/patina-vm/src/jit/`, behind the feature `jit`, which
the `patina` command turns on. Cargo builds a crate once for all that need it, so `cargo test --all` has the tier in every
test, compiling what is hot, as a user's build does; `cargo test -p patina-vm` and `-p patina-tests` alone have none. CI
has a job of its own besides, **Compiled tier**, on x86-64 Linux, arm64 Linux and macOS, which runs a script with every body
compiled at its first entry:

```bash
./scripts/run_compiled_tier_tests.sh debug      # about 5 minutes on an M-series Mac
./scripts/run_compiled_tier_tests.sh release    # about 7
```

| Part | Build | Runs |
|---|---|---|
| `debug` | debug, with every check, Cranelift's verifier and its register-allocation checker among them | `patina-vm`'s tests, the suite files on the VM alone, the control-flow matrix |
| `release` | the plain release build, where compiled code makes pairs itself | the tier's own tests; the chibi suite, and again with every seventh test of compiled code failing; the GC differential lane with a collection at every poll, and again with those exits; zeal at every entry; the steady-state lane's short rows |
| | release with the heap's checks | the GC differential lane with a collection at every poll; zeal with a major at each |

By night `nightly.yml` adds Larceny's suites under stress, held to the interpreter's tallies; every row of the
steady-state lane; and the random programs below, eight times as many as in a pull request, from seeds of the day, on both
processors (`PATINA_RANDOM=<n>x<times>`), with those around a host's primitives (`host_panics.rs`).

**The interpreter keeps its lanes** (`PATINA_JIT=off`): the GC differential lanes and zeal, Larceny's suites under stress by
night, and one run of the chibi suite. So nothing it was tested on before the tier came on by default is lost, and those
lanes' counts stay what they were. The benchmarks' capture targets run interpreted too, since their basis is the
interpreter's, and a census build compiles nothing. The benchmark set runs as a user's build does; `PATINA_JIT=off` before
its script measures the interpreter.

**Any lane's script can run on the tier,** with `PATINA_JIT=eager`: `run_chibi_tests.sh`,
`run_gc_differential.sh`, `run_gc_zeal.sh` and `run_larceny_gc_stress.sh`. The last three source
`scripts/compiled_tier.sh`: they then leave the tree-walker out, and fail unless a recursion's calls and returns stay in
compiled code, so that no lane passes interpreted. A build without the feature refuses the variable too.
`run_steady_state.py` drops every `PATINA_` variable and takes `--jit eager` instead. It takes the blocks of machine code
off L for SS1 and holds their growth on its own, to three blocks: which block has room changes from form to form, and one
block is most of what SS1 allows a short row.

Two variables are for tests alone. `PATINA_JIT_EXIT=n` has every `n`th test of compiled code fail, so that code leaves
where it hardly ever does. `PATINA_JIT_STOP=n` compiles `n` bodies and prints the last, to find one that is compiled
wrongly. VM_JIT.md §9 shows how to use both.

The tier's own tests are of two kinds. `jit/translate/tests.rs` runs fragments made by hand: what the entry function
passes and answers, ten million jumps from one fragment to another, code added to a page whose code has run, memory that
is full, and a compiler that goes on after Cranelift failed or panicked. `runtime/vm_state/compiled_tests.rs` runs
bodies: 3,000 random ones, whose answers must be the interpreter's; where compiled code leaves, and what the frame holds
by then; and when a body is compiled. `compiled_tests/operations.rs` does the same for the operations: 6,000 random
bodies over values at every edge (the ends of the fixnums, both zeros, boxed floats, the ends of vectors), a table of
the operands each operation exits for, and a program that redefines each primitive in turn. `compiled_tests/calls.rs`
has the calls: the frames they push, word for word; 480 random programs in Scheme whose procedures call each other,
escape, come back, raise and wind, each run interpreted, compiled, compiled with a collection at every few polls, and
compiled with exits forced
(2,400 in a release build); a stack that fills up at the same call; and loops that an interrupt must end.
`compiled_tests/helpers.rs` has what goes to a helper: a table of the calls and objects that stay in compiled code and of
those that are the interpreter's, from a record of the instructions that compiled code left at; the errors, with their
place in the text; a host's primitives, by their class, one of which allocates under the verifier; a primitive that
needs a collection first; and a collection that waits while a recursion returns. `compiled_tests/memory.rs` has the
memory: machine code that goes with its unit, at a form's end and at a collection; a memory that is full, and compiles
again once some of it goes; its charge to the heap and its limits; and what `(jit-stats)` counts.
`compiled_tests/tools.rs` has the two variables above, and holds ten small procedures to their number of machine
instructions: slower code would show nowhere else. Those are read on arm64 and in a plain release build. A debug build
runs Cranelift's verifier and its register-allocation checker on all of it. On an Intel Mac, which the tier is not for,
the tests pass without running any code.

### The new expander (#1640)

The expander that `PRD/macro/SYNTAX_CASE_DESIGN.md` plans is in `crates/patina-frontend/src/expander/`, beside the one in
use. It runs in a process that is started with `PATINA_EXPANDER=walk`, and both give the backends the same kind of code. So
every test that Patina has can be asked of it:

```bash
python3 scripts/syntax_case/walk.py rust       # every Rust test but the suite files, on a debug build: 2 minutes on an M4 Pro
python3 scripts/syntax_case/walk.py files      # every suite file under both, on the release build's VM: 20 seconds
python3 scripts/syntax_case/walk.py code       # the VM's code for these and for compat/vendor, from both: 30 seconds
python3 scripts/syntax_case/compare.py walk,walk-tree-walker rules 1 500     # the model's random programs
PATINA_EXPANDER=walk ./scripts/run_chibi_tests.sh                            # and any other script
```

What does otherwise is in `scripts/syntax_case/walk_differences.txt`, each with its reason. A test that fails and is not
on the list fails the run, and so does one on the list that passes. The tests on it are about the spellings that today's
expander gives to names, and go with it. A test that expects something else of the new one for a good reason is not on the
list: it has both answers, and asks `common::new_expander()`.

`walk.py code` compares what the two make of a program without running into the names they make up: it has the VM write the
code of every unit that it loads to a file (`PATINA_CODE_LOG`, whose format is in `patina-core/src/code_log.rs`), libraries
too, and compares it definition by definition. A local variable is a register there, and a global one is its binding, which
has to be one binding wherever it is one for the other expander, and bound or not as there. A list that the code quotes may
be one object where today's expander has several, since it copies what a template quotes at each use, and not the other way
round. It runs with the collector off, so that an address means one thing for the whole run; the largest file takes 1.3 GB
then. On 2027-01-02 it had 152 suite files and 161 packages with 222,012 definitions and expressions, and 33 differ, 23 of
them in one library. They are on the list.

CI's job **New expander** runs these on ubuntu. In its debug half the model's programs run with a verified collection at
every safe point (`PATINA_GC_ZEAL=major`), since only the scopes on syntax objects hold what a macro introduced.

### Scheme test files (`tests/scheme/`, driven by `scheme_suite.rs`)

**Prefer these for new tests of the language.** They are ordinary, portable
SRFI 64 programs — `(import (scheme base) (srfi 64))`, `test-begin`,
`test-equal`, `test-end` — and one Rust driver runs every one of them on every
backend. Adding a backend touches the driver, not the files; adding a row
touches neither, and adding a file adds one line to the driver's `SUITE`.

The driver runs up to four files at once, each with interpreters of its own. So
a file must not count on being alone in the process: one that writes a file
gives it a name that no other uses.

**`scheme_suite.rs`'s `SUITE` table is the enumeration of these files** — the
list below covers `tests/*.rs` only, and does not carry notes about files that
have migrated out of it. `the_suite_table_and_the_directory_agree` keeps `SUITE`
and the directory in step, which no prose list can do.

Two reasons to reach for a `.scm` file first:

- **Every backend runs it.** A file asks which backend it is on through
  `cond-expand` (see "A row where the two backends differ" below), so a new
  backend needs no change to the files. The driver would change: its
  comparison is written for exactly two backends today
  (`run_on_both_backends`, `backends_ran_the_same_rows`), so a third means
  generalizing those, not only adding an entry.
- **Portability.** The same file runs under chibi and Gauche unchanged, which
  makes it an oracle and not only a suite. Differences are real findings — for
  `callability.scm`, Gauche's three disagreements are the deliberate
  divergences its own comments already document.

  Not every file gets *both* oracles, and which ones it gets belongs **in the
  file**, measured, not restated here where the two copies drift apart. The
  control-flow files are the case in point: chibi cannot survive some deep
  `dynamic-wind`/continuation shapes, so each says which rows it corroborates
  and which it dies on.

  **A `.scm` row can keep printed-form coverage, and should where the row is
  about it.** `assert_program_eval_to` compared the datum writer's *printed*
  output; `test-equal` compares with `equal?`, so a bare migration stops
  noticing a printing regression that leaves `equal?` intact — the class #187
  and #189 were about. Where that is the point of the row, put the writer back
  under test with this exact three-line helper, copied verbatim:

  ```scheme
  (define (written x)
    (let ((p (open-output-string))) (write x p) (get-output-string p)))
  ```

  Two siblings exist for the other procedures that share the writer's passes,
  recorded here for the same reason and subject to the same rule — a `shared`
  that quietly used `write` would change what a whole file asserts, and the
  three differ by exactly one procedure name:

  ```scheme
  (define (shared x)
    (let ((p (open-output-string))) (write-shared x p) (get-output-string p)))
  (define (displayed x)
    (let ((p (open-output-string))) (display x p) (get-output-string p)))
  ```

  It needs `(scheme write)` in the import set — which resolves without one on
  Patina (issue #211), so an omission is invisible here and fails on both
  oracles. `reader/vertical-bar-identifiers.scm` is the worked example: it could
  not migrate at all until this existed, and the round-trip row it enabled found
  a live writer bug. Copies must stay identical; one using `display` would
  change what a whole file asserts. Where printing is *incidental* to the row,
  the loss is real and that coverage belongs in `data/external-representation.scm`,
  which asserts on rendering deliberately. Where printing *is* the row, keep it
  rather than relocating it: `data/circular-data.scm` is the worked example at
  scale — 20 of its 27 rows assert an exact printed form, and it says in its own
  header why `equal?` cannot see any of them.

  A file that disclaims a property should say where the property is checked
  instead. `tail-recursion.scm` is the case in point: its rows pin that each
  special form evaluates correctly when its last expression recurses, not that
  the call is a *tail* call in constant space — that one is
  `vm_callprimitive.rs::tail_deopt_runs_deep_mutual_recursion` at 100 000 deep,
  with the space measurement itself recorded out-of-band in PRD TRACK_P §P8.2
  (5.49 MB against 109 MB before the fix).

  Two things follow for a new file. **Order a row an oracle cannot survive
  last**, because SRFI 64 stops the file where it dies — in
  `internal-escape-boundaries.scm` that one move took chibi from 6 rows to 10.
  And **do not generalise one bad row to the file**: the first draft of that
  file claimed chibi could not arbitrate it at all, which threw away ten rows of
  corroboration that were there for the asking.

**Build cost is not a reason either way.** It used to head the list above —
adding a `.scm` file rebuilds in 0.098 s, a `.rs` file in 8.96 s, because
each `.rs` file is its own crate and link — and both numbers came from a
rotted `target/` (CLAUDE.md's build-cost section says how it rots and how
to tell). On a healthy target, measured 2026-09-11: a row in an existing
`.scm` file needs no rebuild (0.1 s); a new `.scm` file needs a `SUITE`
entry, which recompiles the driver (1.0 s); a new `.rs` file compiles and
links in 0.4 s; and each test binary adds about 0.05 s to a full rebuild.
#193 took the workspace from 87 test binaries to 51, which saves about 2 s
a rebuild.

#### The oracle lane (`scripts/run_suite_oracles.sh`, #193 Phase 3)

Running these files under chibi and Gauche is what makes them an oracle rather
than only a suite, and until Phase 3 it happened *by hand*: every file header
recorded tallies that nothing re-measured, and stale ones were caught only by
someone re-running four interpreters.

The lane checks **the classified set of differing rows**, not the tallies.
That distinction is the design, not a shortcut:

- Gating on an oracle's numbers makes its *bugfix* break our build, and the
  natural repair is to edit a number — which trains mechanical updating and
  says nothing about which side moved. It also promotes "chibi says X" from
  commentary to constraint.
- Gating on the divergence set asks the useful question: did a difference
  appear that nobody has explained, or did an explained one go away?

`crates/patina-tests/tests/scheme/DIVERGENCES.tsv` is the register: one row per
file, oracle and differing test, each with a class — `latitude` (R7RS permits
both), `spec-silent`, `oracle-defect`, `patina-defect`, `needs-investigation`,
or `incomplete` for a file an oracle cannot finish. **The class is the point.**
A count says "3 rows differ" and gives no signal about who should change; an
`oracle-defect` row is a record that someone investigated and concluded the
*oracle* is wrong, so nobody later "fixes" Patina to match it. Reach for that
class only with evidence — the register carries one, and its note states what
R7RS does *and does not* require, so anyone reporting it upstream argues the
accurate case.

**The rule the lane cannot enforce, and the one that matters most:** a row's
expected value comes from the specification or from intended behaviour, never
from asking an oracle what it prints. Oracles are consulted afterwards, to
explain a difference. That polarity is what keeps their bugs out of our tests,
and no check here can substitute for it.

`every_registered_divergence_names_a_real_row` in `scheme_suite.rs` keeps the
register honest without needing either interpreter installed: it pins the class
vocabulary, requires a note, and checks that every registered row still names a
test that exists — a rename would otherwise leave the lane reporting one edit
as two mismatches.

**When an oracle hangs or crashes on one row, opt that row out of that oracle,
and say why beside it.** SRFI 64 stops a file where its interpreter dies, so
one troublesome row costs the oracle every row after it; a skip in front of the
row costs only the row:

```scheme
;; Gauche 0.9.15 allocates without bound compiling this template (measured
;; 2026-09-13 inside a procedure that is never called), so it is skipped there.
(cond-expand (gauche (test-skip 1)) (else))
(test-error "a circular operand list is refused" #t ...)
```

One skip per row, even for adjacent rows: `(test-skip 2)` binds to whichever
two rows follow it, and an edit between them moves the skip onto a row nobody
chose. The comment carries the measurement, as a register note would, so the
opt-out can be re-checked against a new oracle version instead of inherited.
`rg -B1 '\((gauche|chibi|\(or chibi gauche\)) \(test-skip' crates/patina-tests/tests/scheme`
lists every opt-out with its row.

The lane reports such a file as "did not complete", ending with the watchdog's
`killed after 60s` or the oracle's own out-of-memory message. Neither names the
row, and Gauche's output is buffered when it is not writing to a terminal, so
an abort loses even the `FAIL` lines before it. To find the row by hand, give
Gauche a line-buffered port and a runner that announces each test:

```sh
gosh -r7 -u srfi.64 \
  -e '(set! (port-buffering (current-output-port)) :line)' \
  -e '(test-runner-factory (let ((make (test-runner-factory))) (lambda () (let* ((r (make)) (begin! (test-runner-on-test-begin r))) (test-runner-on-test-begin! r (lambda (r) (display "%%%% begin ") (write (test-runner-test-name r)) (newline) (begin! r))) r))))' \
  crates/patina-tests/tests/scheme/<file>.scm
```

The last `%%%% begin` line before the failure is the row. chibi needs nothing
extra when it errors, and leaves nothing to read when it is killed.

Opt a row out only when the oracle cannot run it; a row whose answer merely
differs belongs in the register. And keep the `*` for a file where the
trouble precedes every row, as in `control/prompts.scm`, whose note records
why importing Gauche's own prompt procedures would not rescue it.

The lane trusts this because it checks its guards first. Beside the smoke test,
it runs a program that never returns under a two-second timeout and requires
it to be killed rather than scored, and it requires Gauche to stop at a 16M
heap ceiling. The first guards the failure #317 hid: an in-process alarm that
Gauche caught let a spinning `test-error` row pass.

**Where a new `.scm` file goes: directory by kind, filename by concern.** The
directory is one of the nine above and says what *sort* of thing the file is
about (`proof/` and `typed/` are the exceptions: each holds all tests of one
library, `(patina proof)`, #1219, and `(patina typed)`, #1304, whose checker for
files has a test with real files and exit statuses beside them, in
`crates/patina-repl/tests/typed_check.rs`; what the libraries of `lib/` with a
file of types accept and refuse is in `scripts/typed/libraries.txt`, for
`libraries.py` beside it, #1315); the filename
keeps the concern name the test has always had
(`tail-recursion.scm`, `wind-thunk-exceptions.scm`), because several of these
files are named after defect classes rather than spec sections and the name is
the documentation. Deliberately *not* by R7RS section: a concern often spans several — `data/`
holds conversions from §6.2 today and would hold §6.6, 6.7 and 6.8's
(`char->integer`, `string->list`, `vector->list`) beside them — and a section
number would delete why the file exists.

#### A file organised by provenance gets redistributed, not migrated

`larceny_families.rs` was the one place the suite departed from the rule above,
and **it is gone** — the redistribution finished on 2026-09-09, and this section
is what it left behind. It held Patina's own MIT-licensed reproduction of every
defect family Larceny's R7RS suites surfaced (the suites are LGPL and are not
vendored), organised by **where a defect was found** rather than what it is
about. So `equal?` on circular structures sat in a Larceny file while
`data/circular-data.scm` argued about `equal?` on circular structures two
directories away.

**Those rows are Patina's own work, and that has to keep being findable.**
Larceny's suites are LGPL and are not vendored — nothing from them is quoted
anywhere in this repo. Every program is written from scratch to exhibit the
same *family* of defect, which is what makes it MIT like the rest of the
codebase, and the durable statement of that is
`PRD/ARCHIVE/TRACK_L_SNOW_LIBRARIES_PRD.md` §6. It used to be the deleted file's
header, which is why it is restated here: seventeen suite files still say
"Moved from `larceny_families.rs`", and a licence claim must not depend on a
file that no longer exists or on a triage doc marked for deletion.

Sixty-four rows went, ten slices at a time, each carrying a `Larceny family N`
line so `scheme_tests/reports/larceny_triage.md` still maps — better than
before, since the triage doc names a file and a row rather than a 1497-line
haystack, and `every_triage_pointer_names_something_that_exists` now checks that
those pointers resolve. Six rows stayed in Rust at the time: family 40's three
backend divergences, which followed once a `.scm` row could tell the backends
apart (they are the last section of `expansion/hygiene.scm` now — see "A row
where the two backends differ" below), and the two families that need real
files on disk (`include_syntax.rs`, and `standard_ports.rs`, whose file row
later moved to `vfs_file_io.rs`), which stay.

**What the move was actually worth** is not the binary it saved. Rows that had
only ever run on Patina were suddenly arbitrated by two other implementations,
and that found things: a Gauche defect (a template-generated `let-syntax`
capturing its own sibling), a chibi one (`only` resolving against a library's
internal names), a row that had been *relying* on our own family-40 defect to
pass, and a quarantine whose note had outlived its own fix by two weeks. None of
those was reachable from a file only Patina ran.

Lessons that came out of doing it, worth knowing before the next one:

- **Putting a row beside its subject is what makes it worth reading.**
  `circular-data.scm`'s header already argued that `equal?` must terminate on
  cycles, measured on the *easy* shape. Family 2 is the hard one — two distinct
  cycles with the same unrolling — and it now sits under the claim it
  substantiates. Neither file said anything new; the adjacency did.
- **The move is where import bugs surface.** Family 2's program used `cdddr`,
  which is `(scheme cxr)` and not `(scheme base)`. Patina resolves it anyway
  (issue #211), so in Rust it was invisible; as a `.scm` file it failed on both
  oracles at once.
- **A row can be too expensive for the lane.** `(string->number "#e1e1000000")`
  is `#f` here in no time, and chibi *computes* it — 189 s and a million-digit
  integer, which timed the oracle lane out and cost chibi the arbitration of
  every other row in that file. Scoping it to Patina returned them, because
  `test-skip` prevents evaluation rather than discarding a result.
- **One top level is not the same as many empty ones, and that is a gain.**
  Each Rust test ran in a fresh interpreter, so its program had the top level
  to itself; a suite file gives fifteen rows one shared top level, and names
  can collide. Renaming to avoid that is usually right — but not always, and
  `expansion/let-syntax.scm` is the case. Two of its rows are there because
  Larceny's `base` suite defines its own `f`: they passed in isolation and
  failed inside a real program, and the Rust file could only note it in a
  comment. In one file with a top-level `f`, the condition that found the bug
  is *restored*, not lost. Read the comments before renaming a colliding
  identifier — sometimes the collision is the test.

Two migration rules learned the hard way in #193 Phase 1, both from rows that
passed while asserting something else:

- **Keep top-level `define`s at top level.** A top-level self-reference
  resolves through the global environment at call time; an internal `define` is
  `letrec*` and compiles to a local slot. Wrapping a recursive row in
  `(let () (define …) …)` silently moves it off the path it was written for.
- **Sequence side effects with `let*`, never argument positions.** R7RS leaves
  argument evaluation order unspecified and chibi evaluates right to left, so
  `(list (c) (c 5) (c 3) (c))` answers differently there — reporting a
  difference between implementations that is not one.
- **Write `test-error` with three arguments: `(test-error "name" #t expr)`.**
  SRFI 64's specifiers are `(test-error [[name] error-type] expr)`, so the
  two-argument `(test-error "name" expr)` puts the string in the *error-type*
  position and leaves the row's name `#f`. Measured 2026-09-09: chibi and
  Gauche then print a bare `FAIL` with no name, which no `DIVERGENCES.tsv` line
  can match and no reader can trace. Every row in the suite passes `#t`.

  That `#t` is not a placeholder to be improved on later. SRFI 64's reference
  implementation ignores the error type entirely on an R7RS host — its
  `(or srfi-34 r7rs)` branch is `(guard (ex (else #t)) expr #f)` — so a
  `test-error` row asserts only that *something* was raised, on every
  implementation the lane runs. A row that needs to say *which* error belongs
  in Rust, where `ErrorClass` can say it. (Patina's bundled copy calls
  `error-matches?` and discards the result, which is the same behaviour and is
  deliberate: matching upstream is what keeps a file's answer the same here and
  on the oracles. The call earns its keep by warning on a type that is neither
  `#t` nor a predicate — which is how the two-argument slip above announces
  itself in the log.)

**What still belongs in a `.rs` file**, because a `.scm` file cannot express
it: a divergence whose wrong answer is not *delivered to the row* (see "A row
where the two backends differ" below); that an error escapes an *unguarded*
program (observable only from outside it); and anything asserting *which stage* rejected a program, or
touching `Heap`, `VmState`, `Instruction`, `SourceMap`, GC counters or the
library registry. The rule of thumb #193 uses: what is about the **language**
goes to Scheme, what is about the **implementation** stays in Rust.

The unguarded rows have **one** home: `callability.rs`, whatever feature they
came from. A file of their own would split the class across two places and,
since `callability.rs` exists regardless, would give back the binary the
migration just saved.

**A row whose *premise* is Patina-specific** — as opposed to one whose answer
differs between our two backends — can stay in Scheme, scoped with the
`cond-expand` identifier #208 added:

```scheme
(cond-expand (patina) (else (test-skip 1)))
(test-equal "the row's name" ...)
```

The `test-skip` is not decoration. `cond-expand` alone deletes the row on other
implementations with nothing anywhere saying so, and a row that can vanish
quietly is what the skip and floor checks exist to prevent; with it, chibi and
Gauche *report* a skip. Use this only where the premise genuinely is ours (a
Patina-specific validation, say), never to paper over a difference in an
answer between our two backends — that is a divergence, and it has a spelling
of its own.

**A row where the two backends differ** is a suite row too, since #193's
divergence slice. Each backend advertises its own feature identifier
(`patina-vm`, `patina-tree-walker` — `Heap::add_feature`, at construction),
so a file can say which one is known to get a row wrong:

```scheme
(cond-expand (patina-tree-walker (test-expect-fail 1)) (else))
(test-equal "the row's name" <the right answer> <the program>)
```

The row asserts the *right* answer, on every implementation — chibi and Gauche
take the `else` and arbitrate it like any other row, which the Rust
quarantines never had — and the line above says who is expected to fail it.
`scheme_suite.rs` holds the two backends to the same rows and to exactly the
expected-failure difference the file declares (`backends_ran_the_same_rows`),
and fails the run on the `xpass` the day the wrong backend starts passing:
delete the line, and the row is an ordinary assertion. That is what
`assert_divergence` did in Rust, with one thing traded away — the stage pin,
since a `test-expect-fail` says only "does not pass" and not "fails at run
time".

The test for whether a divergence can be a row is whether the wrong backend's
answer is **delivered to the row**: a wrong value, or an error a `guard` in
the row can catch. When it is not — the failure escapes every handler in the
program, or a continuation is invoked that runs the rest of the file from
where it was captured — the row takes every row after it down with it, and
the pin stays in Rust, as per-backend assertions. No such pin exists today:
the one family that needed it, the tree-walker's nested trampoline, closed on
2026-09-10, and the `assert_divergence` helper that spelled it went with the
last caller (`git log -S assert_divergence` has it). The inventory of what is
knowingly wrong is `rg 'patina-(vm|tree-walker) \(test-expect-fail'
crates/patina-tests/tests/scheme`, plus the two matrix files.

**Where an oracle refuses to *compile* a row, neither form works.**
`test-skip` suppresses evaluation, so a row it guards is still read and
compiled, which is enough to lose the whole file when an implementation rejects
the program while compiling the form around it. Gauche does exactly that to
three rows of `expansion/ellipsis.scm`: R7RS §4.3.2 makes a `syntax-rules`
written where `...` is bound an ordinary three-variable pattern, and Gauche
reports `Pattern variable b is used in wrong level` and stops.

A `cond-expand` clause that is not selected is never compiled, so the row goes
inside one:

```scheme
(cond-expand
  (gauche)   ; cannot compile the rows below — see the header
  (else (test-equal "the row's name" ...)))
```

**Which leaves a real choice, and it turns on ownership.** The alternative is to
let the file die on that oracle and register it `*` / `incomplete`, so the lane
holds the claim and reports it if the oracle ever starts completing. Use that
when the oracle's behaviour is a finding you intend to act on. Use the omission
when it is not — and for a *compile-time refusal* it usually is not, because
there is no Patina behaviour in question and nothing of ours that could drift
to match it. Whether Gauche compiles a program is Gauche's conformance; file it
upstream if it is worth filing, and do not pay for the record with that
oracle's arbitration of every other row in the file.

**The omission is not always available**, and when it is not, the `*` row is
right. `expansion/template-references.scm` is the case: chibi cannot define a
library in a script and every row in that file needs one, so there is no subset
to scope past. Ask first whether the oracle fails on *some* rows or on the
file's whole premise.

And when the oracle *hangs*, *aborts* or blows its stack rather than refusing to
compile, the cheapest shape of all works — `test-skip` prevents evaluation, so
the program never runs and the file completes. Measured 2026-09-09 across the
three files that carried a chibi `*`:

| file | skips needed | chibi now answers |
|---|---|---|
| `control/callability.scm` | 1 | 25 of 26 — 22 agreeing, 3 registered |
| `control/internal-escape-boundaries.scm` | 1 | 10 of 11, all agreeing |
| `control/wind-thunk-exceptions.scm` | 6+, still failing | none — `*` kept |

*Answers*, not passes: the three differences chibi is now registered for are
arbitration too, and the most useful kind — a difference the register explains
beats a row that agrees. Count rows with
`grep -cE '^\(test-(equal|assert|error)'`; the obvious `grep -c '^(test-'`
counts `test-begin` and `test-end` too, which is how the first draft of this
table said 28.

Two of the three were one row each, costing thirty-five rows of arbitration
between them for want of two lines. The third really is the file: chibi dies on
row 1, then 2, 4, 5, 6 and 7 in turn, and at that point the `*` is cheaper
than the skips and says more.

**That is the bisection worth doing before accepting a `*`** — instrument the
file so each row announces itself to `(current-error-port)`, see where the
oracle stops, scope that row, repeat. If it takes more than two or three, the
premise really is the file.

Use `write-string` for the marker, not `display`: these files import
`(scheme base)` and `(srfi 64)` only, so `display` is unbound and the
instrumented run dies before the first marker, which reads exactly like the
oracle failing at row 0.

That reasoning does **not** extend to a difference in an *answer*. Those stay
unscoped and classified in `DIVERGENCES.tsv`, because there the oracle is
telling you something about a claim your own rows make — and scoping them away
is how you would never learn it. Two Gauche bugs (shirok/Gauche#1326, #1327)
were filed because rows that disagreed were left to disagree in the open, and
both were fixed upstream within days (2026-09-13 and -14). Their register rows
stay until the lane's pinned Gauche is a release that carries the fixes.

The omission costs nothing on our side: the driver's floor for the file fails if
a row stops running on Patina, which is the direction that matters, and the
`test-skip` rules below exist for the same reason. It costs the day the oracle
changes — nothing notices — so the file's header must say which rows are
omitted and why. That header is then the only record.

**Skip the count, not the name, and put it immediately above its row.** SRFI
64's `test-skip` takes a count, a name or a predicate; in this suite the count
is **required**, not merely preferred, because it is the one form a check can
verify. `(test-skip "the row's name")` keeps a second copy of the title that
has to stay character-identical to the `test-equal` beneath it; `(test-skip 1)`
has no second copy to keep in step. The same goes for `test-expect-fail`, which
takes the same specifiers through the same code in `lib/srfi/64.scm`.

Zero is barred too, and for a sharper reason than the others: `(test-skip 0)`
is `(test-match-nth 1 0)`, a predicate that is never true, so it reads as a
count while guarding nothing at all.

Neither form is immune, and they rot in opposite directions. A desynced *name*
matches nothing, so the row runs on chibi and Gauche after all — the guard is
gone, but any real disagreement still surfaces there. A desynced *count* skips
a **different** row, which can turn a genuine oracle failure green; that is the
worse outcome, and it is why the count has to sit directly above what it
guards. "The next row" is also loose: the count binds to the next test the
runner *reaches*, and a `test-group` counts as one, so anything test-shaped in
between takes the skip instead.

Both ways of rotting are invisible from a normal run for the same reason —
Patina takes the `(patina)` branch and never evaluates the `else` at all. Two
tests in `scheme_suite.rs` take back as much of that as they can, and it is
worth knowing which half is airtight:

- `every_scoped_row_skips_by_count_and_sits_above_its_row` reads each file's
  text, for both `test-skip` and `test-expect-fail`. It **pins** the positive
  count form, because the text says which form was written. Adjacency it can
  only approximate: it requires a test form directly beneath the specifier, but
  cannot tell *which* one, so slipping another assertion in still passes there.
  Treat adjacency as a rule you keep, not one you are caught breaking.
- `the_count_form_skips_exactly_the_next_row` pins that `(test-skip 1)` still
  means what this paragraph says on our own SRFI 64. Nothing else covers it: no
  file in `tests/scheme/` ever evaluates a `test-skip` on Patina, and upstream's
  suite uses the integer shorthand nowhere.

What would close the gap properly is running each file a second time with the
`patina` feature absent, so the `else` branches actually execute and the skip
count can be checked against the number of scoped rows. That needs a mutation
path through `Heap`'s feature registry, which is closed on first read by design.

Every file is listed in `scheme_suite.rs`'s `SUITE` table with a minimum
assertion count. That floor is not bookkeeping — a file that stops running
reports no failures, so without it a truncated or skipped file passes. Skips
are rejected outright for the same reason.

## Test Categories

### 1. Unit Tests (In Component Crates)

**Location:** Inline with `#[cfg(test)]` in source files

**Purpose:** Test component internals and edge cases in isolation

**Current Distribution:**

| Crate | Unit Tests | Notes |
|-------|-----------|-------|
| patina-core | 138 | Value operations, CoreExpr |
| patina-macros | 183 | Pattern matching, hygiene |
| patina-frontend | 100 | Lexer, parser, desugarer |
| patina-ir | 22 | CPS transformation |
| patina-tree-walker | 15 | Evaluator internals |
| patina-pipeline | — | Compatibility facade; tested by the isolated embedding consumer |
| patina-runtime | 9 | Environment, library system |
| patina-interpreter | 3 | High-level API |
| **Total** | **~483** | |

**Run with:**
```bash
# Run unit tests for a specific crate
cargo test --package patina-frontend
cargo test --package patina-macros
cargo test --package patina-core
```

### 2. Integration Tests (patina-tests Crate)

**Location:** `crates/patina-tests/tests/`

**Purpose:** Test the complete interpreter working end-to-end

**Categories:**

#### **Compliance Tests** — migrated

`tests/compliance/` held 406 tests of R7RS behaviour, organized by report
section and compiled into one binary through `compliance.rs`. #193 moved all
of them to suite files — lists, strings, vectors, predicates and numbers to
`tests/scheme/data/`, control features to `tests/scheme/control/`, and core
forms, derived forms, quasiquote and macros to `tests/scheme/expansion/` —
and deleted the directory with `compliance.rs`. Each suite file's header
names the module its rows came from.

#### **Feature Tests** (top-level `tests/`)

Named by role, not by count: every per-file number this list used to carry had
rotted by the time anyone checked — `numeric_operations.rs` had migrated to
`data/numeric-operations.scm` and was still listed, `hygiene.rs` was down from
"~108" to 49 and is now deleted, `cps_features.rs` from 31 to 11 and then to 1. For a current count,
`grep -c '^#\[test\]'` the file; for the suite files, `SUITE` in
`scheme_suite.rs` carries a floor per file and a test keeps it honest.

- `hygiene_matrix.rs` — macro hygiene as a *scoreboard*: 28 use-site-binder
  shapes against chibi and Racket, and 131 generated / library-imported macro
  shapes against chibi and Gauche, read as a table when a fix moves a row.
  `every_shape_answers_the_same_in_a_host_namespace` runs every row again in
  a host namespace, on both backends, and holds it to the answer the row
  records, but for a row `HOST_EXEMPT` lists with its issue (none since
  #835's fix of #851 took out its eight `redefined` rows).
  Its ignored `dump_programs` writes every program out for re-measuring.
  Stays Rust.
  `hygiene.rs` is gone, migrated into `tests/scheme/expansion/`
  (`hygiene.scm`, `syntax-rules-literals.scm`, `let-syntax.scm`,
  `ellipsis.scm`); add a portable hygiene row there
- `hygiene_metamorphic.rs` — Track H1's normal binding-aware generated gate.
  H3's larger four-implementation sweep is explicitly ignored in `cargo test`;
  run `./scripts/run_hygiene_differential.sh` manually with Chibi and Racket's
  `r7rs-lib` installed. It fails if a required oracle is unavailable and keeps
  sources, versions, per-axis counts and minimized findings under the printed
  `target/hygiene-h3/` directory. Use `--seed N --case INDEX` to replay one case
  or `--historical` for seed 285's capture witness. See the supported grammar,
  budgets and measured results in
  [Track H's archived PRD](../PRD/ARCHIVE/completed_planning/TRACK_H_HYGIENE_ASSURANCE_PRD.md#h3--differential-generation-and-shrinking-manual-or-scheduled-lane).
- `scripts/syntax_case/` (not a Rust target) — a model in Python of the expander
  that `PRD/macro/SYNTAX_CASE_DESIGN.md` plans, with random programs of ten
  kinds and some 250 small ones (#1620). `compare.py patina,tree-walker rules 1 500`
  compares Patina with it, `compare.py chez,patina small` runs the small ones,
  and a difference without a known reason fails. That is run by hand. CI runs
  the model alone, in `scripts/tests/test_syntax_case_model.py`, and the new expander
  beside it ([The new expander](#the-new-expander-1640)). `objects.py` writes random
  sequences of changes to syntax objects with the model's answers (#1640), which
  core's `syntax_sequences_get_the_models_answers` replays from the file that
  `PATINA_SYNTAX_SEQUENCES` names, or a few that are committed beside it
- `escape_from_primitive.rs` — escaping out of a Rust primitive's callback,
  on both backends, and re-entering continuations captured around an open
  that ran out of descriptors, collected and retried (#607), or in a
  library's body form, after its load, through both of the VM's loaders
  (#779), where `environment`, `eval` and `load` return again (#981). It
  also holds what a library's body sees as the interaction environment while
  it loads: the program's, through a top-level `import`,
  `environment` and an `eval`'d `import`, and the one-argument `load`'s
  environment with it; and a program form resumed during an `import`, which
  reads the program's bindings, a regression pin where the oracles split
  (#823).
  `backend_divergence.rs` is gone: its rows are in
  `control/cps-features.scm`, `control/callability.scm`, `control/prompts.scm`
  and `expansion/hygiene.scm`, the open ones as backend-scoped expectations
- `crates/patina-repl/tests/uncaught_error_unwinds.rs` — an error that nothing
  handles runs the after thunks of the extents it was raised in before the next
  form (#776): in a file and from standard input under `-k`, and in a session,
  on both backends, with the table of what chibi, Gauche and Chez answer. An
  after thunk that raises, escapes or exits, a `parameterize`, a redirected port
  and a file are among its rows. Interrupts are `interrupts.rs`'s, a host's
  evaluations `interpreter_api.rs`'s and `host_calls.rs`'s, and `exit`'s own
  travel `exit_unwinds.rs`'s
- `control_flow_matrix.rs` — the 92-row transfer matrix behind
  `docs/VM_RUNTIME.md` §5.6; the prompt rows it does not cover are
  `control/prompts.scm`. `cps_features.rs` holds three tests: one needs a
  thread with a sized stack, one a `define-library` form in a program, which
  chibi rejects (a library's own `v_1`, #680), and one `(patina debug)`'s
  `gc` (what a closure keeps alive, #680)
- `raise_site_matrix.rs` — GC stage 4d's raise-site tests (#901): 52 rows,
  each a collection or a re-entered capture while a VM frame is suspended at
  a raise site (`(car 5)`, `(vector-ref v 99)`, an unbound global) or at a
  shadowed `+`'s inline opcode, under `guard` and `with-exception-handler`,
  with the site called from a tail position, its frame reusing the thunk's
  window, and from a non-tail one, its frame pushed fresh (#714), on both
  backends, on default and zeal interpreters, each row naming the oracles
  behind its answer (chibi, Gauche, Chez)
- `stack_cap_matrix.rs` — the VM's stack cap and `&stack-exhausted` (#907):
  eighteen rows, fifteen of them a recursion of 20,000 frames, run on the VM under a
  2 MiB cap, on the VM with room and on the tree-walker, which keeps no cap.
  A row records the capped answer and the free one, which is also what
  chibi, Gauche and Chez answer, none of which stops at that depth. The
  rows: the condition caught by `guard`, its message and irritant, caught by
  an escaping handler and by one that returns; uncaught; the handler's room;
  the hard cap; a second catch in the same form, which a re-arming margin
  would lose; a clause that crosses the limit again; a handler that aborts
  to a prompt, twice, and to a prompt of its own inside the reserve,
  directly and through a wind; a `guard` that declines, which raises the
  same condition again; an after thunk on the escape; a delimited continuation's
  re-entry; and 20,000 aborts whose handler makes the next prompt, with one
  value, two and three, which fit because the handler is called in tail
  position (#1029). Eleven more tests: three rows under zeal; the depth the limit is
  met at against the bytes; the interpreter going on after the hard cap; the
  after thunks on that path, with room to run (#776); a re-entry that would not fit, and one
  refused under the soft limit, which leaves it armed; the condition
  reaching a handler outside a nested loop, and the hard cap met inside
  one; the predicate's `#f` for everything else, on both backends;
  `stack-limit`; and a 10 M-frame recursion under the default cap. Three
  more read `(gc-stats)`'s `committed-stack-bytes` (#909, 4d.8): a
  300,000-frame recursion's 36 MB held after it returns and after one
  `(gc)`, and the first MiB after two; the same bytes after each of ten
  cycles of a recursion and a `(gc)`; and the stack a caught
  `&stack-exhausted` leaves, with 0 on the tree-walker. One more is row
  4d's gate per PR (#910, 4d.9): 1 M frames under the default cap, 120 MB
  of stack, held after one `(gc)` and the first MiB after two, with
  `stack-limit` reading that cap; the nightly's `stack-returned` row holds
  the same at 10 M frames (the steady-state lane, below). And one holds a
  cap above the memory budget to the budget (#929): `stack-limit` reads B
  for a cap of `u64::MAX`, a cap under B is held as asked, and 100
  machines each asking for `u64::MAX` are alive at once, where the 42nd
  found no address space. The
  limit a continuation's arrival sets, and the one an abort's landing
  keeps, are unit tests beside the machine
  (`patina-vm/src/runtime/vm_state.rs`): they hold the rule for a snapshot
  no program in the suites makes, one captured above the soft limit with
  the limit armed. A third holds an abort's landing to the cap (#908's
  7c): one whose stub would end past it is refused with nothing cut, as
  the catchable condition and then as the hard cap, and one that ends at
  the cap is made. A fourth holds the cap to the stack's reservation: a
  cap past what the reservation holds is armed as the reservation's size,
  in the machine, in `(gc-stats)`'s `stack-limit` and in the poll word,
  and a cap the reservation holds is armed as asked. A fifth holds that a
  collection is an observation of the stack (#909): what the machine does
  after one gives back the pages of frames that have returned, at the
  second and not at the first.
  The register stack itself (#908, frames and registers in one buffer of
  words) has unit tests beside it, in
  `patina-vm/src/types/frame_stack.rs`: a header word keeps its fields,
  the run flag is the last of `link`'s, and the pc is the low half of
  `meta`; frames are walked from the top with the top frame's pc; a pop
  takes up the caller's pc; the dispatch prologue follows the top frame's
  code; a cut, and the copies below and above a depth; appended frames are
  walked through to the frame they sit above, on a stack whose top frame is
  another size and on an empty one; a tail call's reuse and growth of a
  window; frames that share code share one reference, through a split run,
  a tail call out of a run and an arrival into a stack that held other
  frames;
  a run that ends is spent and taken back by the same code with no
  reference counted, replaced by other code, left out of every copy and
  dropped where the store asks; tail calls between two procedures count
  none; a copy cut inside a run starts the run again; and the census's
  shape is walked only in a census build. Each of the tests of runs pins
  `Rc::strong_count` of its code objects at every step. Three more hold
  the live stack's reservation (4d.7c), in one page: its words are where
  it starts however many there are, and a frame that would end past it is
  refused with nothing written, while one that ends at it is pushed; a
  tail call whose window cannot grow is refused with the frame as it was;
  and an append or an arrival the reservation cannot hold is refused with
  the stack as it was. Four hold the pages it gives back (4d.8, #909), each
  reading a word of the reservation where it lies, which is zero on a page
  that has gone: the stack is granted room in steps of 256 KiB and
  publishes what it holds; an observation gives back what the stack did
  not reach since the one before, so a recursion's pages go at the second,
  with the frames still on the stack untouched; a stack that goes as deep
  in every period keeps its pages; and the first MiB never goes.
  `gc_roots.rs`'s `the_walk_reports_each_frames_code_closure_and_registers`
  holds a collection's walk to a frame's code, closure and registers and
  nothing else of its header.
  `crates/patina-repl/tests/stack_max_cli.rs` holds the runner's side:
  `--stack-max` and `PATINA_STACK_MAX`, their precedence, the size grammar
  and its floor, a size above the memory budget held to it (#929), a
  malformed size refused before anything runs, the exit
  status of an uncaught exhaustion, `-k` after the hard cap, and, on Linux,
  the default cap under `ulimit -v`
- `crates/patina-repl/tests/heap_max_cli.rs` — the heap's limit (5e.7,
  #1057) through the command line, on both backends: `--heap-max` and
  `PATINA_HEAP_MAX`, their precedence, floor and budget, a malformed size
  refused before anything runs, garbage many times a limit of 32 MiB that
  stays within it, a program that keeps most of its limit, and, on Linux, the
  default under `ulimit -v`; 5e.8's: that a large request, a port's growth and
  a capture have the room a dropped table held; and 5e.9's: how an uncaught
  `&heap-exhausted` ends a program, that a large request is refused where
  nothing may collect for it, that a program that catches on and on is raised
  a few conditions and then stopped, and what else is stopped (one call that
  makes too many small objects, and a list with the collector off), its files
  written out; and most rows of the limits lane (5g.8). The limit's own rules are unit tests of `patina-core`'s
  `heap/limit.rs`, and its sizes on any machine `patina-gc`'s `budget.rs`'s
- `heap_exhausted.rs` — `&heap-exhausted` (5e.9, #1057), in rows run on both
  backends under a limit of 32 MiB: the condition at a call and at a safe
  point, its message and irritants, what it says grew most (5g.3), every kind
  of large object refused, that a refused call has changed nothing, a program that lets go and carries on, the
  handler's room, a handler that is raised another, a `guard` that declines,
  after thunks, a port's text, a procedure Rust calls, what is not the
  condition, and a heap whose room is in pieces (#1345); then an interpreter
  that outlives a form that filled its heap, a form abandoned where its
  handler fills it too, whose after thunks run (#776), a load that has a
  collection first where there may be no room (5g.6), and the VM's
  captures refused. No
  oracle: chibi and Gauche raise nothing at their limits

#### **Library Tests**
- `sld_file_loading.rs` — library loading from `.sld` files
- `r7rs_libraries.rs` — R7RS library compliance
- `scheme_base.rs` — `(scheme base)`
- `bundled_provenance.rs` — pins every third-party file claimed byte-identical
  to an upstream release, so an unrecorded edit fails; and holds
  `lib/srfi/README.md`'s table to the libraries beside it (#597).
  `scripts/tests/test_documents.py` does the like for README.md's and
  AGENTS.md's lists of the crates, the Rust version and the `cargo run`
  commands

#### Import modifier policy and context coverage (#592)

`ImportSet::resolve_bindings` in `crates/patina-runtime/src/import_set.rs` is the shared
name-selection policy for program imports, library imports, `eval`/`load`, and
`environment` on both backends. It maps each importing name to its original
library export. Loading and evaluating the library stay with the backend (or
`ApplyContext`); installation uses `Library::import_into`, with the VM's
`import_export` wrapper preserving primitive-shadow invalidation.
`import_into` makes the importing name a binding record over the export's
cell, the cell the library's own binding names (#834), so the importer and
the library share one location. The selector
holds strings, not Scheme values or temporary environments. A program's bare
top-level `import` reaches the same backend functions from the backend's top
level rather than from the expansion (#677), and so shares the policy.

| Import-set case | Policy |
|---|---|
| `only` | Select the named bindings; an unknown name is an error (#485). Repeated names are accepted; an empty list imports nothing. |
| `except` | Remove the named bindings; unknown or repeated names are harmless. An empty list changes nothing (#489, #592). |
| `prefix` | Prefix every name in the immediately enclosed set. Bare names are not additionally imported. |
| `rename` | Require each source name to exist (#489); rename simultaneously so swaps work. Keep unmentioned exports. An empty list changes nothing. |
| Nested modifiers | Work from the library outward. Validation sees the names produced by the enclosed set, not the library's original spellings. |
| Syntax exports | Macros and core syntax participate in selection and renaming exactly like variables. Macro references keep their definition-site bindings. |
| Exported binding identity | Every alias still denotes the original exported location (#406), the export's cell (#834), including a library's renamed exports. Later assignments by the library remain visible. |
| Failure effects | Loading/initialization is not rolled back. Preserve the existing final-`only` behavior: names before the first missing name are installed; an inner modifier failure installs nothing in the outer destination. |

This preserves Patina's established policy, not a claim that every Scheme must
reject the same invalid import. In particular, Chibi 0.12 and Gauche 0.9.15
both accept an unknown `except` name in `environment`; measured on 2026-10-01 (UTC),
the corrected `stdlib/eval.scm` row returns 42 on both. The existing divergence
register describes the separate `rename` disagreement with Chibi. This work
does not introduce a new validation policy for conflicting rename destinations.

`import_modifiers.rs` runs the same 18 selection/validation cases through five
contexts on both backends, plus primitive-cache rebinding and partial-failure
regressions (190 backend executions). These are fixed seeds for
[#589](https://github.com/avalonalex/patina/issues/589) in testing master plan
[#584](https://github.com/avalonalex/patina/issues/584), not a new generator.
Existing `library-bindings.scm`, `spliced_imports.rs`, `sld_file_loading.rs`,
`hygiene_matrix.rs` and the control/rooting tests remain separate guardrails.

```bash
cargo test -p patina-tests --test import_modifiers
./scripts/run_suite_oracles.sh stdlib/eval.scm
```

#### **Integration Tests** (`tests/integration/`)
- Compare Patina output with chibi-scheme
- Test full program execution
- Verify compatibility

**Run with:**
```bash
# Run all integration tests
cargo test --package patina-tests

# Run specific test file
cargo test --package patina-tests --test hygiene_matrix
cargo test --package patina-tests --test cps_features

# Run every suite file (tests/scheme/*.scm) on both backends
cargo test --package patina-tests --test scheme_suite
```

### 3. Compile-time refusals (`compile_fail` doctests)

**Location:** doc comments beside the API each refusal is about.
`Interpreter::backend` carries twins alone: the `Backend` trait's methods
called through a generic bound and through `dyn Backend`, and a host's
backend that implements the three required ones (#839, #1057).

**Purpose:** pin what the compiler must refuse. That covers the brand of
`PRD/GC_PRD.md` §11.3 (#703, #709), the views that lend no slice of an
object's words (5d, #1056), the
`Trace` derive's checks (#686), `declare_layouts!`'s (§6, 5a.4), the
visitor contract's unsafe impl and lent heap, the provider contract's
unsafe impl, and the collector contract's unsafe impl, exclusive `collect`
and unsafe registration (5a.3), the
carrier's pin (#1096), and the carrier's balance protocol (D8 (b), 5a.3).
- **Each case** is a `compile_fail` doctest with its error code pinned,
  beside a positive twin: the same code with the violation removed, which
  compiles.
- **An error with no code,** such as a lifetime error, is a plain
  `compile_fail`. Its twin is what shows that it fails for its reason.
- **A deprecation** pinned so is refused under `#![deny(deprecated)]`, on
  the doctest's first line, so that rustdoc moves it to the crate root: a
  call of the deprecated item is then a lint error, with no code. Its twin
  carries the same attribute. None is today: stage 5e took the items that
  had such pins (#1057), and 5g the `_owned` aliases, which were pinned by a
  call under `#[expect(deprecated)]` in `reentry_lint_control.rs` (#1059).
- **Doctests rather than trybuild,** which would be a new dependency
  (decision 1 on #697, 2026-10-13).

| Crate | Item | Case | Error |
|-------|------|------|-------|
| gc | `declare_layouts!` | a kind whose structure needs `Drop`, by a raw field's type (5a.4, #1053); the twin's type has no `Drop` | E0080 |
| gc | `declare_layouts!` | a raw field that may hold a value: a `HeapSlot` is not `RawBits` (5a.4); the twin's is a `u64` | E0277 |
| gc | `declare_layouts!` | a table that breaks a rule of `LayoutTable::new`'s, a raw word beside a value, in a module nothing uses (5a.4); the twin marks the kind never barriered | E0080 |
| gc | `declare_layouts!` | a raw field that names no type (5a.4): it guards against a catch-all arm, which made it a `HeapSlot` the table called raw, coming back; the twin is the `raw(u64)` above | a `compile_error!`, no code |
| gc | `declare_layouts!` | a raw field that is not one word, a `raw(u32)` (5a.4); the twin is the `raw(u64)` above | E0080 |
| gc | `declare_layouts!` | a tail of `Word` units, not `RawBits` (5a.4) | E0277 |
| gc | `declare_layouts!` | a tail whose unit needs `Drop` (5a.4) | E0080 |
| gc | `declare_layouts!` | a tail unit of 257 bytes, which a `u8` would read as 1 (5a.4); one twin, a tail of one-byte `RawBits` units, serves the last three, each of which changes it in one place | E0080 |
| gc | `declare_layouts!` | a `walks:` type that is not a `WalkState` of the model (5a.3, #1053); the twin implements it | E0277 |
| gc | `SlotVisitor<M>` | a visitor implemented without `unsafe` (D3b (a), 5a.3); the twin is the same `unsafe impl` | E0200 |
| gc | `SlotVisitor<M>` | the heap a visitor lends kept in a `'static` past the visitor's borrow (Q1 (d), 5a.3), which would widen `heap()`; the twin answers it for the borrow | E0521 |
| gc | `RootProvider<M>` | a root provider implemented without `unsafe` (D3b (a), 5a.3's PR 4c); the twin is the same `unsafe impl` | E0200 |
| gc | `Collector<M>` | a collector implemented without `unsafe` (5a.3's PR 5); the twin is the same `unsafe impl` | E0200 |
| gc | `Collector<M>` | `collect` called through a shared reference, which T2-13a (a) refuses (5a.3's PR 5); the twin calls it through `&mut` | E0596 |
| gc | `MutatorSet` | `register` called outside `unsafe` (D7 (a), 5a.3's PR 5); the twin calls it in an `unsafe` block | E0133 |
| core | `value` module | a value in a `static` (its twin is a `const`) | E0277 |
| core | `heap::cx` module | a value leaving the call that made it | a lifetime error, no code |
| core | `heap::cx` module | a value used after a call that may collect: a safe point while a context lives | E0499 |
| core | `Cx::vector_elements` | a slice of a vector's elements, which a store through the same `&Cx` would write under its reader (5e.2, #1057); the twin reads the view, one element after a store into it | E0308 |
| core | `Cx::string_chars` | a slice of a string's characters, for the same reason (5e.2) | E0308 |
| core | `Heap::vector_elements`, `Heap::string_chars`, `Heap::get_bytevector_bytes`, `Heap::vm_continuation_words` | a slice lent of an object's words or units, which a store writes in place (5d.2, 5d.3 and 5d.6, #1056); each twin reads the view or the copy | E0308 |
| core | `Carrier` | moving the carrier out of its pinned `Rc` (`Pin::into_inner`), which compiles only if it is `Unpin` (#1096); the twin takes a handle, drops the carrier and posts | E0277 |
| core | `Carrier` | giving the driver back (`return_driver`) or closing a scope (`exit_no_gc`) from outside core, the two calls that lower a word of the carrier's `pub(crate)` protocol (D8 (b), 5a.3, #1053); one twin, which reads `no_gc_depth` through the same carrier | E0624 |
| core | `Trace` | a field whose type has no `Trace` (#686) | not pinned |
| core | `Trace` | a `skip` without its reason (#686) | a derive error, no code |
| primitives | `ApplyContext::apply_in` | a slice held across the call | E0502 |
| primitives | `ApplyContext::load_scheme_library` | a slice held across the load | E0502 |
| primitives | `CxHandler` | a primitive keeping its argument in a thread-local | a lifetime error, no code |
| primitives | `CxHandler` | a primitive asking its context for the heap | E0599 |
| frontend | `Parser::parse` | a parsed datum leaving its context | a lifetime error, no code |
| frontend | `Parser::parse` | a slice held across a parse | E0502 |
| macros | `Compiler` | a compiler made outside the context it compiles in | E0521 |
| macros | `Compiler` | a slice held across a compilation | E0502 |
| interpreter | `Interpreter::with` | a value leaving `with` (#710) | a lifetime error, no code |
| interpreter | `Interpreter::call` | a call made inside `with`, so a value from `with` passed to `call` there (#710) | E0499 |
| interpreter | `PrimSpec` | a host primitive keeping its argument in a `static` (#710) | E0277 |
| interpreter | `Interpreter::backend` | none: the trait's methods through a generic bound and through `&dyn Backend` compile, so one that is not dyn-compatible fails here (#839), and so does a host's backend that implements `heap`, `eval_in` and `global_namespace` alone (#1057) | — |
| interpreter | `AsValue` | none: `&dyn AsValue` compiles, so a method added without `where Self: Sized` that is not dyn-compatible fails here (#839) | — |

`patina-compat` has none of its own. It reads in words inside its own context
(`sexp::parse_all`), and none of its API takes or answers a value.

**Run with** (CI runs the same, as "Compile-time checks", and the
interpreter's in "Embedding examples and feature combinations"):
```bash
cargo test -p patina-gc -p patina-core -p patina-macros -p patina-primitives -p patina-frontend --doc
cargo test -p patina-interpreter --doc
```

## Test Utilities

**Common Helpers** (`crates/patina-tests/tests/common/mod.rs`):
```rust
// Primary assertion helpers
assert_eval_to(expr, expected)           // Evaluate and compare result
assert_eval_error(expr)                  // Verify error is raised
assert_program_eval_to(code, expected)   // Multi-expression programs
```

## Test Counts (as of 2025-12-12)

| Category | Tests | Notes |
|----------|-------|-------|
| Unit tests (all crates) | ~483 | Inline with production code |
| Integration tests | ~1,000+ | In patina-tests crate |
| **Total** | **~1,500** | 3 ignored, measured 2026-09-09 |

**By test file (largest).** These are the numbers as last written down, and
several are known stale — the counts above them say why a prose list of this
kind does not survive contact with a migration. Re-measure before quoting:
`grep -c '^#\[test\]' crates/patina-tests/tests/<file>.rs`.

| File | Tests | Lines |
|------|-------|-------|
| expansion/hygiene.scm | 63 rows | measured 2026-12-29 |
| scheme_base.rs | ~50 | |
| sld_file_loading.rs | 40 | measured 2026-09-09 |
| data/record-types.scm | 35 rows (41 Rust tests before #193 Phase 2) | measured 2026-12-29 |
| tail-recursion.scm | 38 | measured 2026-09-11 |
| control/prompts.scm | 58 rows | measured 2026-09-11 |

## Running Tests

### Run Everything
```bash
# All tests (unit + integration) - ~1,500 tests
cargo test --workspace

# Only integration tests (most comprehensive)
cargo test --package patina-tests
```

### Run Specific Categories
```bash
# Only unit tests for a crate
cargo test --package patina-frontend
cargo test --package patina-macros

# Only the suite files (tests/scheme/*.scm)
cargo test --package patina-tests --test scheme_suite

# Only CPS features
cargo test --package patina-tests --test cps_features

# Only the macro hygiene scoreboard
cargo test --package patina-tests --test hygiene_matrix
```

### Embedding API and feature coverage (#595)

`Interpreter<B>` supplies the one program loop and source tracking used by the
VM/tree-walker aliases. The runnable examples and the
[migration guide](../README.md#embedding-from-rust) make backend selection
explicit. `patina-pipeline` only re-exports compatibility types from the
interpreter; the interpreter never depends on that facade.

```bash
cargo test -p patina-interpreter -p patina-pipeline --lib --tests
cargo test -p patina-tests --test interpreter_api
./scripts/check_embedding_features.sh
```

The script creates a consumer outside the workspace and tests no features
(host-supplied backend), VM, tree-walker, both, legacy-only, and actual defaults.
It checks the normal dependency graph as well as execution: a VM-only host must
not include the tree-walker or pipeline, and a tree-walker-only host must not
include the VM. Workspace dev-dependency feature unification cannot supply a
missing feature. It uses cached dependencies (`--offline`; run a workspace
build first) and `target/embedding-features`, separate from the CLI artifacts.
Both CI platform test jobs run it.

The consumer covers malformed input (#329), library/macro imports, macro and
runtime diagnostics with source positions, multiple/cyclic result formatting,
host command lines, the handle forms (#605), a host's definition over a
primitive's name and `Backend::define_in`'s default on the host-supplied backend
(#673), `Backend`'s handle methods (#839), old pipeline module paths with a
child environment, whose heap value is read back after a collection outside
it (#620), and `heap()`'s
replacements (`gc_stats()`, `take_interrupt()`, `display_notation()` and the
teardown probe) on each backend and on the host-supplied one (#831).
The host-supplied `LiteralBackend` implements only what `Backend` requires,
`heap`, `eval_in` and `global_namespace`, takes both defaults, and runs every
entry of the interpreter (#839, #1057). `handle_methods`, under
`#[deny(deprecated)]`, calls the trait's four on it, with a fresh name for
`define_in`, and
`scheme_handle_methods` on each Patina backend the features build, with
data read in the interpreter's context. The script runs the consumer with no
`-D warnings`, so only these `deny` scopes make a deprecation fatal there.
`patina-tests/tests/host_calls.rs` holds `Interpreter::call`, which reaches
`Backend::call_owned`, on both backends (#839).
`patina-tests/tests/host_panics.rs` holds what a panic of a host's primitive leaves
behind, which is nothing (#1459), and what a primitive that goes on after its
callback's error or panic finds (#1607): the callback's extents left, as by `guard`
(#1608), whether it was called, evaluated or loaded. Each row is a session on both
backends, whose later forms answer as if the panic had not been. An `exit` ends the
process, so one of the tests runs itself again in a process of its own.

`host_panics/random.rs` writes such sessions at random (#1615): extents, handlers,
parameters, prompts, and continuations kept for a later form, in calls that a primitive
makes from Rust. Both backends have to give the same values, the same errors, and the
host's own panics, and to run the effects in the same order. That is no evidence against
a fault that both have. Each kind of form has to come up in each kind of call, or the
test fails. It was tried on seven faults, six of them once real: the fixed set finds six,
and a night's programs the seventh, #1614's.

- **How many:** 600 in a debug build, as in a pull request, and 3,000 in release. By
  night eight times 3,000 from seeds of the day, interpreted and then compiled.
- **A failure** prints its seed and two programs: the one written, and one cut down to
  what still fails. One that does not end is not cut down. Put the small one into
  `host_panics.rs` as a row, after the module's `DEFINITIONS`.
- **The same again:** set `PATINA_RANDOM` to what the night's job printed, and run
  `cargo test --release -p patina-tests --test host_panics -- random::`. For the compiled
  half add `-p patina-vm --features patina-vm/jit`, with `PATINA_JIT=eager`.
- **What it leaves out** is in #1615: composable continuations, libraries loaded from
  Rust, and runs under GC stress.

`include_syntax.rs`'s `a_programs_relative_include_resolves_beside_the_program`
holds the source map an entry passes to `Backend::eval_in`: it alone names
the program's file, so a relative `include` that resolves beside the program
fails on either backend if `eval_in` drops it (#839).
`legacy_embedding.rs` pins the three corrected convenience-API discrepancies
and effects before a read error, on both interpreters since the adapters went
(5e, #1057), and the conversion of an interpreter's error to `PipelineError`'s
categories. These are fixed
embedding cases for [#589](https://github.com/avalonalex/patina/issues/589),
not a separate equivalence generator. Both backend examples and the rustdoc
examples should also run when this API changes.

`patina-tests/tests/heap_teardown.rs` holds dropping an interpreter to freeing
its heap on both backends (#604), and exit to writing out the file ports of
the interpreters it does not drop (#786). It checks seven things:

- the heap is gone after a program that leaves every kind of value holding an
  environment;
- a file port a global keeps is written out when the interpreter drops;
- a value read after the drop is reported as a use after free;
- two interpreters on one thread each leave an open file output port, one
  stays alive, and the other's `(exit 0)` or `(emergency-exit)` writes out
  both (`exit_flushes_every_interpreter`), on the VM, on the tree-walker and
  with one of each;
- the thread's registry of `PortTable`s holds at most 16 entries while 300
  interpreters on each backend are made, given an open file port and
  dropped, two alive at a time
  (`the_registry_of_port_tables_prunes_dropped_interpreters`; core's
  `the_registry_prunes_dropped_heaps` does the same over bare heaps);
- an interpreter a host keeps in a thread-local, with a file port the host
  holds too, is torn down at the thread's exit, after the registry's own
  thread-local is destroyed, without aborting, and the port is written out
  (`an_interpreter_kept_in_a_thread_local_is_torn_down_at_the_thread_s_exit`);
- a thread that posts to each interpreter's interrupt handle while the
  interpreter is dropped never reaches its carrier after the drop
  (`interpreters_are_torn_down_safely_while_a_thread_posts_to_them`, #701),
  which the release GC lane's "Teardown under posting" step runs again in
  the `gc-check` build.

The drop and exit cases run the test binary again as the embedding host, in a
child process, so that nothing but the drop, or the exit, can write the port:
a host that returns does not go through the CLI's exit path, which writes out
every open port, and in the exit case neither interpreter is dropped.
`crates/patina-repl/tests/unclosed_output_ports.rs` runs the CLI to every way
a program ends, holding each to keeping what it left in an open file port
(#343), and to writing such ports out in the order they were opened, as
chibi does, after eight dropped ports freed entries of the heap's `PortTable`
that the later ports reuse (#786). Exit's writes are observable, so none of
these is in the byte-identical differential lane.

`patina-tests/tests/heap_reservation_teardown.rs` holds dropping an
interpreter to unmapping its heap's reservation of address space (GC stage
5a.2, #1053). It makes 64 interpreters of each backend, checks each heap's
range is the memory budget's full size and mapped, drops them all, and checks
that the process's count of live reservations is back where it was and that
each range's first and last pages are unmapped (`msync`), and on Linux that
`/proc/self/maps` lists nothing over them. It is the binary's one test, so
that no mapping made in parallel can take a freed range.

`patina-tests/tests/current_ports.rs` holds each interpreter to current ports
of its own (#618), in the same shape: the test binary runs again as the host,
with `(from stdin)` on its standard input and `--nocapture`, since a standard
output port writes through `print!`, which libtest captures otherwise. On
four pairs of interpreters (both on the VM, both on the tree-walker, and the
two mixed), when A redirects or closes its current ports:

- B's `display` reaches standard output, and A's string port stays empty;
- B's `(read)` reads standard input, not A's string port;
- C, made after A's redirection, writes to standard output;
- B still writes to standard output after A's `parameterize` is left by an
  uncaught error, or after A closes its current output port;
- a file port A left current is written out when A is dropped, read back on
  the same thread while the host still holds A's heap, so that only
  teardown's reset of the current ports can have let go of it.

Each redirection is also checked in A: its own `read` and `display` use the
port it installed, so a case cannot pass because the redirection did
nothing. Two checks hold within one interpreter: two
`(current-output-port)` reads are `eq?`, one port being one object since
#608, and a port-less `flush-output-port` flushes the current output port.

The standard ports as parameter objects (#608) are held in four places.
`stdlib/ports.scm`'s standard-ports section and `stdlib/hash-tables.scm`
hold two reads of a standard port to one object, inside and after
`parameterize` too, and an `eq?` table keyed by one to find it, as chibi and
Gauche answer. `with_file_redirection.rs`'s `one_port_one_object` runs #608's
program with file ports, which a suite file cannot open, and
`a_raw_install_into_a_standard_port_is_checked` holds `%parameterize-swap!`
and `%parameter-install!`, which install past the converter, to the port
check, and the swap to installing nothing when one binding is refused. And
`gc_shared_tests!`'s
`a_current_port_whose_slot_was_reused_gets_its_own_writes`, under the stress
lane on both backends, holds the port-less fallback's cache to the port its
parameter holds across 300 rounds of redirecting into a port, dropping it
and collecting, so that the next port can take the freed slot. A check build
stamps a slot's generation into its words, which would hide a cache keyed on
the word, so only a plain release run could catch that mistake; no lane runs
one, and #608's PR ran it once.

`patina-tests/tests/owned_handles.rs` holds the handles a host keeps values
through to rooting them, on both backends (#605):

- a value kept across a later program that collects;
- the last value of a program that carries on past a failing form that
  collects, through the handle form and the deprecated bare one;
- a global read by `lookup`, after the program rebinds it;
- a clone, after its original is dropped;
- no handle left behind by any entry point, whether the program finished,
  failed or carried on;
- `gc_stats()`, read against `(gc-stats)` just before it with safe points
  off, after a program that collects and opens a string port and a host's
  1 MiB charge: each field with a key equals that key, and `handles` follows
  the handles the host holds (#831);
- a handle refused by another interpreter;
- a handle kept past its interpreter, which keeps nothing alive;
- the converse, a value the host did not keep, freed by the next
  evaluation's collection in its first form (#680): the tree-walker kept
  each top-level form's value bound in the global environment under the name
  its CPS transform made for it.

Each test that collects checks that its program did, and the four that keep
a value across the collection fail with the handle table's trace removed.
The table's own sentinel test is
`heap::handles::tests::handle_table_fields` in `patina-core`. The file runs in
the per-PR stress lane.

`patina-tests/tests/host_environments.rs` holds a host environment, a host
namespace since #835, to rooting what is bound in it, on both backends
(#620):

- a value the host binds, across a program that collects outside the
  environment;
- a definition the program makes in the environment through
  `Backend::eval_in` (#839);
- #620's table through `Backend::eval_in`, with no source map and with one
  (#839): a
  read, a closure and a definition in the environment, which the VM ran in
  the global environment until it ran the code as a closure over the one it
  was given, and now runs as a top-level frame whose unit is linked in it
  (#836);
- #857's program on `Backend`'s handle methods
  (`a_held_raw_namespace_keeps_its_bindings_across_a_collection`, #839): a
  namespace made with `Environment::with_heap` and held with
  `Heap::hold_namespace`, bound in through `define_in` and read through
  `eval_in` after a program that collects, with its handle kept throughout.
  It shows that a namespace's handle roots its bindings across a collection;
  dropping the handle and holding the same `Rc` again after the collection
  reads freed slots on both backends, which `with_heap`'s documentation
  forbids, so it is not #857's acceptance test (question 3 (a) on #839,
  ruled 2026-11-16);
- a tree-walker whose `Evaluator::global_env`, a pub field, is a frame
  (`a_tree_walker_whose_global_is_a_frame_is_refused`): a handle holds a
  namespace, so its first evaluation panics and says so (question 4 (b) on
  #839, ruled 2026-11-16, from 5e on);
- `eval_str_in` and `eval_program_in`: a definition kept across a collection
  while the environment's code runs, an import bound in it alone, an error,
  and a continuation's escape;
- a primitive's name redefined in the environment, which reaches the code
  compiled there and leaves the global binding alone;
- a definition a global macro's expansion introduced, which code in the
  environment reaches through that macro, and which a host binding of the
  same spelling does not capture;
- a host namespace's meaning, which is what a frame of the global one meant: a
  global defined later is seen, and a definition stays in the host
  namespace;
- a value bound only in a dropped environment, which the next collection
  frees (in a check build);
- a handle refused by another interpreter;
- a handle kept past its interpreter, which keeps neither the heap nor its
  interpreter alive (#704);
- a host namespace charged as a namespace (the owner's ruling (a) of
  2026-11-07 on #835's question 2): counted among the heap's namespaces
  while it lives, its charge growing with its tables, and both given back
  when its handle drops;
- a library macro used in a host namespace that imports the binding its
  template names, which keeps that binding past a later host definition of
  the name, as at top level, while the global environment imports nothing
  of it (#851; the owner's ruling (c) of 2026-11-07 on #835's question 3
  has the desugarer ask the host namespace whether it imports the binding
  before the global environment);
- the same macro used in a host namespace that imports nothing, after the
  global environment imports it and the binding its template names, which
  keeps the global environment's import: the desugarer asks the global
  environment once the host namespace holds no import of the binding;
- a host's primitive that evaluates in a host namespace, by its `Step::Eval`
  and by `ApplyContext::eval_expr`, which reads and defines there and leaves
  the program's binding of the same name alone: on the VM each route's
  frame says nothing of where its code reads, and the unit's link table,
  linked in the namespace by `eval_closure` or `vm_eval_expr`, is what does
  (#836).

#835's tests pin what host code reads and writes, what its closures keep and
what its macros introduce, from before 4b.6's binding records (#834) changed
how it is linked. Each held on both backends at its base and holds under the
records, and 4b.8's host namespaces keep it:

- a `set!` of a name only the global environment binds, which writes the
  global binding and binds nothing in the host environment, and one of a
  name neither binds, which is an error;
- a global definition over an import, and a global import over a definition
  or of a name not yet bound, each seen by code compiled in the environment
  before it, the library keeping its own binding;
- a definition the environment makes after its code ran, by a program or by
  `define_in`, seen by that code, the global binding left as it was;
- a closure made in the environment, called after the handle is dropped and a
  collection;
- a procedure defined in a dropped environment, which the next collection
  frees (in a check build), and on the VM the code it ran let go with it: as
  many code objects are loaded after 100 dropped environments as after 10;
- a macro defined, expanded and used in the environment, whose expansion
  introduces a definition that the macro it defines reaches, from the
  environment and from a body's frame inside it (the use the desugarer
  resolves through the root-only `has_introduced_definition` and
  `introduced_definition`), with nothing of the expansion filed in the global
  environment: no binding by name, no introduced definition and no renamed
  global;
- an import into the environment, which shares the library's location: the
  library's later assignment is seen there, and a definition there gives the
  environment a binding of its own, leaving the library's alone (#834).

The binding records add two more (#834), on both backends: `lookup` and
`lookup_in` of an own name, an imported name and a host namespace's import
each answer the value, never a record (`no_namespace_read_answers_a_record`,
whose core half reads nine kinds of binding through every read path); and a
read makes no record: an unbound name evaluated bare, from compiled code and
through `lookup_in`, and a host's `lookup_in` of a name only the global
environment binds, which makes no read-through record (#835), leave
`binding-records`, and the names the host namespace and the global
environment list, as they were (`a_read_makes_no_record`), which fails on
either backend when its miss path makes one. Its second half counts what the
VM's linking makes (#836): a held procedure that reads a fresh unbound name
is one record more on the VM, its placeholder, and none on the tree-walker; a
caught call of it that misses adds none; and once it is let go two
collections give the count back. `keep` is defined and a `guard` expanded
before the baseline, since a definition's operand is linked at load. (An
expansion of `guard` leaves nothing behind since #837: its imported
procedures are linked and its private helpers relinked, each to a record
its library already has. Until then each was an alias, a record or a
table entry more in the global namespace, which the baseline waited for.)
`a_host_namespace_s_placeholders_are_dropped_with_their_code` does the same
in a host namespace, on both backends: a held host procedure reading an
unbound name is two records on the VM, a weak read-through record and the
global namespace's placeholder under it, and one namespace more on both;
after a thousand more such procedures, each dropped, the held one and the
handle are let go, and one collection gives `binding-records` and
`namespaces` back, the pass dropping each child with the placeholder it read
through; a second leaves them there.

A handle holds no frame since 5e (#1057), so none reaches a backend's top
level. Scheme `eval` and `load` through an environment specifier over a frame
still reach the VM's compile, which refuses it where the tree-walker evaluates
in it by name (#835, #853): `a_specifier_over_a_raw_frame_is_refused_by_the_vm`.
The host makes an immutable and a mutable specifier over each of three kinds
of frame, a raw frame of the global namespace, one of a host namespace and a
frame of temporaries, a fresh frame for each specifier, with
`Cx::alloc_environment_specifier`, and calls `eval` through
`Interpreter::call` with a `let` and an `import`; through the mutable
specifier also with a `define`, and `load` with a file that defines. A
procedure defined at top level evaluates `(+ 1 2)` through each specifier
under a `guard` that answers `caught`, and another under a `guard` that
answers the message `error-object-message` reads, which is compared whole.
On the VM each
`eval` and `load` answers the error naming the frame's kind, which the
`guard` catches, and nothing
binds, neither in the frame nor in the global namespace; after each the
next form evaluates. The tree-walker evaluates through each frame by name,
its `eval` and `load` answers pinned at those both backends gave before #853
(recorded on #854's head; the tree-walker's code is as at e392fe3d), except
over the frame of temporaries, where it binds the `define`'s and the loaded
file's definitions in the global namespace above it (#680) and the VM bound
them in the frame; the message rows and the host-primitive test were added
after that recording. A specifier over a host namespace
and the global namespace's mutable specifier still evaluate and define on
both backends. A host's primitive reaches the same refusal without a
specifier: `a_host_primitive_evaluating_in_a_raw_frame_is_refused_by_the_vm`
registers a resumable primitive whose `Step::Eval` names each of the three
frames, and one that calls `ApplyContext::eval_expr` in it, and gives each a
`let`, a `define` and the guarded `(+ 1 2)`, with the same answers on each
backend. The two tests fail when the VM's `compile_for_eval` asks no kind,
when it asks only after the expansion (the `import` binds `iota` in the
frame), when the refusal is an error no `guard` can catch (a `Compile`
error), when it refuses a host namespace, when only one of its two callers
asks (`eval_closure`, for `eval`, `load` and `Step::Eval`, or
`vm_eval_expr`, for `eval_expr`), and when the message drifts from the one
the test spells.

4b.9's forward references add one more (#836), on both backends:
`a_host_forward_reference_reads_the_global_definition_made_after_a_collection`.
A host namespace compiles reads of `h`, `forward-value` and `x` while
nothing binds them, as `lookup_in` checks; after two collections the global
namespace defines `h` and imports `(host4b forward)`, and the host namespace
defines `x`. The reads answer `9`, `imported` and `local`, each name reads
by name where it was bound, and the global namespace binds no `x`. It runs
on each backend's interpreter and on a zeal one, which must have collected
beyond the two collections the host asks for. It was pinned while such a
read went by name, and holds now that the VM links each name at load to a
read-through record over a placeholder, which the collections keep while the
host's closures live, and which the definitions adopt; its mutation check
(2026-11-07) failed it when a host
namespace's `define` bound the global namespace, when a host namespace read
through its parent only what the parent bound at the last collection (the
plain runs), when a collection let go of the code of a live closure, when
one let go of a just-loaded host unit at its frame's entry, before its
closures were made, and when the zeal interpreter collected only when asked
(the zeal runs).

With either of the table's environment traces removed, the tests of that
trace fail, and so does its sentinel test. Without the VM's alpha-renaming
walking the environment's parents for introduced definitions, the global
macro's case fails on the VM, with the macro's `count` unbound. The file runs
in the per-PR stress lane.

`patina-tests/tests/vm_callprimitive.rs` holds a host's definitions to a
program's, on both backends (#673). Through `Interpreter::define`, code the VM
compiled while `car` or `call-with-values` was the primitive calls the new
value, as on the tree-walker, and a name the program defined still answers its
new value; through `define_in`, the same holds in a host environment that
imports `(scheme base)` itself, and in one that reaches `car` through its
parent, and the global `car` stays the primitive; and the same through a
`define` form evaluated in the host environment, a compiled `Define` on the
VM, which adopts the read-through record the code compiled there links, and
never writes through it into the global binding (#836, #852).
`Interpreter::define` and `define_in` reach the backend through
`Backend::define_in` (#839), which the VM overrides with the same marking.
Without the VM's `define_in` the VM's code calls the
primitive, which is what a write to
the environment itself still does. A definition marks the primitive by the
environment's own binding only, so a host environment's `car` leaves the
global `car`'s fast path alone:
`runtime::vm_state::tests::a_definition_marks_only_the_environments_own_binding`
in `patina-vm`, which fails if the mark follows the parent, and whose host
namespace's arm defines a name only the global namespace binds (#835). A
`set!` in a host namespace of a name only the global namespace binds stores
into the global binding and marks the primitive it replaces, so code the VM
compiled while it was the primitive calls the new value, and the host binds
nothing (`a_set_through_a_host_namespace_marks_the_primitive_it_replaces`,
#835).

`patina-tests/tests/rooted_loading.rs` holds a library's load to collecting,
on both backends (#677):

- a run of `define-library` forms with no body, which only point B can
  collect, collects during the run (#614's program 2);
- a library body that collects partway through, at a `(gc)`, keeps the
  binding it made before, the body form it had not yet run, and a global the
  program bound, which the machine's globals hold while the body runs, on
  the VM as after it (#823);
- a library whose dependency collects while it loads keeps both libraries'
  bindings;
- a library file a program's bare `import` loads collects at its `(gc)`,
  where an `import` inside a `begin` still posts and counts it (point C);
- a program's own `import`, a macro or a procedure, is expanded or called as
  before: the backends recognize the form by its binding.

Before #677 each of the first four reported no collection during the load,
on both backends. With the loading entry's body untraced the second, third
and fourth fail with a use-after-free; with `saved_globals` untraced the
second failed on the VM, until #823 removed the swap that needed it; without
either backend's point B the first fails on
that backend; and without either backend's processing of a bare `import` the
fourth fails on that backend. While
the body runs, the entry's environment is also the running globals or the
running step's environment, so its trace is held by the sentinel test
`a_library_being_loaded_is_a_root` in `patina-runtime`. The file runs in the
per-PR stress lane.

### GC lanes (`docs/GC_DESIGN.md` §11)

The collector is held to output equality: a program prints the same with
collection off as with it on, however often it collects. The lanes run against
a check build — debug, or release with `--features patina-core/gc-check` —
where a stale heap reference, a broken deferral rule or a register its
liveness map wrongly retired panics where it is used, rather than surfacing
later as a wrong answer or not at all (#621, #624, #625).

| Lane | Script | What it runs | Interval | Budget | In CI |
|---|---|---|---|---|---|
| Differential | `scripts/run_gc_differential.sh [binary]` | the chibi suite under GC off, the adaptive default and stress, on both backends, with the tally pinned; plus two reclamation proofs per backend, in bytes (below); and the zeal lane's lent load (#948) in the three modes, the same values in each, and on the VM collections during the load under stress | `PATINA_GC_STRESS_INTERVAL`, in polls, default 5; 1 in the release lane; the tree-walker, which polls at each step of its trampoline, at seven times it | the release lane's step took 4.6 min on the runner and the debug lane's 39 s before stress counted polls (2026-12-24); the debug lane took 60 s here after | `ci.yml`, every change: release `gc-check` at 1, and debug at 5 |
| Zeal | `scripts/run_gc_zeal.sh [binary] [entry\|major]` | `tests/scheme/control/*.scm` except `tail-recursion.scm` under GC off and zeal, on both backends; each file must match, exit 0, print its SRFI 64 summary and have collected, and the binary must first pass a probe that it honours zeal (below); then the lent load (#948), a library loaded through `environment` whose body captures and re-enters, escapes a `dynamic-wind`, raises into a `guard`, calls `(gc)`, loads another library and churns, the same values under both, and on the VM at least 1,000 collections during the load under zeal | `PATINA_GC_ZEAL=entry`: every outermost safe point, which on the VM is a frame's entry or a generic call's return (#700); CI runs `major` since 5a.9 (#1053), the same trigger with the heap verifier walking before and after every collection (`heap/verify.rs`, `docs/GC_DESIGN.md` §11 item 7), whose panic on a freed or reused slot fails the run; there the VM also runs each file on a generational heap with the verifier on, a collection at every 64th poll, which fails on a store the write barrier missed (7a, #1492) | 10 min on the runner under `entry` (2026-10-03); under `major` 716 s locally against `entry`'s 309 s on the same build (2026-12-16), about 2.3×, so about 23 min projected on the runner, within the job's 60 | `gc-zeal.yml`, release `gc-check`, when a change touches the VM's runtime, compiler or types, `patina-gc`, `patina-core`'s heap, `tagged_value.rs`, `environment.rs`, `library.rs`, `link_table.rs`, `placeholder_store.rs`, `literal_pool.rs` or `cps_expr.rs` (whose linked nodes hold binding records, #837), the library loader or registry, the runtime's `import_set.rs`, either backend's `backend.rs`, the tree-walker's evaluator, the toolchain, or the lane's own files, and weekly on `main`; it also runs `finished_forms_release_code` under zeal-major |
| Stress, per PR | `scripts/run_gc_stress_tests.sh` | 17 `cargo test` targets that drive the collector, control flow and library loading through the embedding API (`callability`, `control_flow_matrix`, `cps_features`, `ephemerons`, `escape_from_primitive`, `finished_forms_release_code`, `gc_tree_walker`, `gc_vm`, `host_environments`, `hygiene_matrix`, `interpreter_api`, `library_loading`, `macro_definition_env`, `owned_handles`, `raise_site_matrix`, `rooted_loading`, `vm_callprimitive`), and `scheme_suite.rs`, on both backends but for the type checker's `typed/check-*.scm`, which the VM alone runs here; each must run exactly its pinned number of tests, none filtered out, pass, and report about its pinned number of collections: at least the minimum that follows from its row, and at most twice the count there (#877) | `PATINA_GC_STRESS=3`, in polls (5e.4, #1057); 13 for `gc_vm` and `vm_callprimitive`, 101 for `gc_tree_walker`, `host_environments` and `owned_handles`, 32749 for `scheme_suite.rs` | 10.5 min here on a busy M-series Mac (2026-12-24), 380 s of it `scheme_suite.rs` and 136 s `gc_tree_walker`; each part's limit is 25 min | `ci.yml`'s three GC stress jobs, `--part targets`, `--part suite-typed` and `--part suite-rest` (#1584; two jobs until 2026-12-31, #1359, one until 2026-12-26, a step of the Test Suite until 2026-12-22), every change, on ubuntu and macOS, in a debug build |
| Stress, nightly | `scripts/run_larceny_gc_stress.sh [--tree-walker] [--r6rs]` | Larceny's R7RS and `(r6rs ...)` suites at the pinned commit, on both backends; each suite's tally must be its row in `scheme_tests/reports/larceny_gc_stress.tsv`, its exit status the one its tally implies, with no panic, no timeout, at least the row's pinned number of collections, and only the job's backend in its process | in polls (5e.4, #1057): 5 on the VM and 37 on the tree-walker; the eight suites that poll millions of times (`char`, `ephemeron`, `flonum`, `lazy`, `sort`, `stream`, `text`, `time`) each at an interval of its own, in the script's `interval_for` | a job per backend, each limited to 75 min; on the runner (2026-12-24) the VM's R7RS lane took 384 s and its `(r6rs ...)` lane 91 s, and the tree-walker's 1438 s and 144 s; a suite may take 600 s on the VM and 1500 s on the tree-walker, whose slowest, `stream`, took 363 s | `nightly.yml`, release `gc-check`, daily on `main`, and on a pull request that changes the lane |

Zeal walks the heap with the verifier around every collection, so it never
runs the whole suite: even without the verifier the chibi suite under zeal
took 882–920 s on the VM alone (2026-10-01), and `tail-recursion.scm` alone
277 s on the VM and 627 s on the tree-walker. Stress at 1 collects at the same
polls since 5e.4 (#1057), so the differential's release lane now does that
for the whole chibi suite on the VM; 70 s on an
M-series Mac (2026-12-24).

Each check has a positive control, a test that must panic with the check's
message, and the release GC lane runs them in its `gc-check` build:
`stale_references.rs`, `gc_protocol.rs` (a poll inside a window on each
backend; on the VM one inside the instruction that opened the window,
which only the poll's own check sees, #864; and the check made at the last
point each of the VM's load windows covers, which patina-vm's test-only
switch `test_support::PollInWindow` adds, #836) and `retired_registers.rs` in
`patina-tests` (its wrong-map controls, #625, and a collection over a frame
at a pc whose code has no register map, #905); `gc_vm.rs`'s
`a_check_build_refuses_a_placeholder_the_pass_dropped_while_linked` (#836):
a read through a placeholder a kept unit's table links that the collection
dropped and freed, which patina-vm's test-only switch
`test_support::SkipLinkEntries` makes by having the collector pass over
every unit's link table (`patina_core::test_switches`, #943), and the read
is refused as a use after free or a stale reference (its two siblings, the
controls of the check that every kept unit's table was traced, went at 4e.3
with the check, since a unit's descriptors now trace its table); the poison
check's (#943): a released code descriptor, whose unit never escaped, that
marking reaches, refused by a check build's marker, in
`patina-core`'s `heap::trace_sentinels::a_check_build_refuses_a_released_descriptor_marking_reaches`
and on the VM by `vm_state::tests::a_check_build_refuses_a_released_unit_a_root_still_names`,
which a plain release build passes over; and `patina-core`'s `heap::check::`,
`heap::gc::tests::protocol::` (F4's two among them: a finalizer that
allocates, and one that reaches a poll, #785), the port table's owner checks
(`heap::port_table::tests::a_check_build_refuses_…`, #785): an id read
through another object, at the table and through `Heap::get_port`, and a
dead plain port's entry the sweep's pass left in the table (#818); and the
finalization registry's (`heap::finalize::tests::a_check_build_refuses_…`):
a dead entry whose object's slot was freed under it, and a port object a
sweep frees whose entry is the registry's but was never queued, as a
constructor that did not register it would leave; and the host payload
table's (`heap::host_payloads::tests::a_check_build_refuses_…`, #987): a
capture object a sweep frees whose payload classification left unqueued,
its entry owned by another slot, and a closure object, a specifier
object and a macro object likewise
(`a_check_build_refuses_a_closure_left_unqueued`, #990;
`a_check_build_refuses_a_specifier_left_unqueued`, #992;
`a_check_build_refuses_a_macro_left_unqueued`, #1026), a dead entry whose
owner slot holds an object of another kind, and an id read after the drain
took its entry and another registration took the slot (in every build, a
payload read as another kind panics too:
`a_closure_read_as_a_capture_panics`, `a_capture_read_as_a_closure_panics`,
#990; `an_environment_read_as_a_closure_panics`,
`a_closure_read_as_an_environment_panics`, #992;
`a_macro_read_as_a_closure_panics`, #1026); beside them four
drain tests the step runs in the check build,
whose `finalizing` asserts F4:
`heap::finalize::tests::a_dead_captures_payload_is_dropped_by_the_drain_not_the_sweep`,
a dead capture's payload alive after the sweep and dropped by the drain,
its closure twin `…::a_dead_closures_payload_is_dropped_by_the_drain_not_the_sweep`
(#990), `…::the_drain_drops_a_payload_whose_namespace_holds_rare_tables`, and
its specifier twin `…::the_drain_drops_a_specifiers_namespace_that_holds_rare_tables`
(#992), whose namespace gives its charge up at classification and stays
listed, its store emptied and walked by `check_swept`, until the drain
(its twin with an entry the pass keeps, which `check_swept` reads while the
namespace waits,
`heap::gc::tests::a_dead_specifiers_namespace_keeps_a_marked_placeholder_until_the_drain`,
and the give-up's guard, that a namespace whose charge was given up does
not grow, `environment::namespace_charge_tests::a_namespace_that_grows_after_its_give_up_panics_in_debug`,
run in the debug lane; the guard's release twin checks that such a growth
changes nothing); and
the placeholder list's
(`placeholder_store::tests::a_check_build_refuses_…`, #836): a namespace's
store entry over a pair a sweep freed, which only a sweep's pass that left it
would leave, and a bound entry left in a store, a placeholder or a weak
read-through record, which the sweep's own check refuses; beside it, a kept
entry over a cell or a parent that marks made by hand left unmarked
(`heap::gc::tests::a_check_build_refuses_…`), and a namespace slot handed a
placeholder (`environment::placeholder_tests::a_check_build_refuses_…`); and
the link table's (`link_table::tests::a_check_build_refuses_…`, #836): a
placeholder a table links read cold after it left its namespace's store,
which only a pass that dropped a placeholder a traced table links would
leave; the scope-set table's
(`heap::trace_sentinels::a_check_build_refuses_a_free_scope_set`, #788): a
read of an entry the sweep freed; and the document tables'
(`heap::documents::tests::a_check_build_refuses_…`, #791): a read of a freed
location entry, and a renumbering that reaches one; and the frame
account's recount (`heap::gc::tests::frame_recount::`, #991): a captured
frame grown with nothing charged or booked, which marking measures at
more than the ledger holds (F); a growth booked in the ledger and not
charged, a negative settlement (N); a capture stamped and booked in the
ledger and not charged, an account short of the ledger (R); a frame grown
uncharged and then grown by an ordinary define, which the growth's own
measurement refuses (G); and a frame charged twice in one epoch; beside
them two tests of agreement (#1003): a frame a host's specifier over a raw
frame charged, grown and carried across two collections, of either
mutability, and a raw frame's mutable specifier, which makes the frame's
rare tables in the call that charges it, on a frame uncharged and on one a
closure charged. The release test of the charge itself is
`heap::gc::tests::a_raw_frame_specifiers_frame_is_charged_once_and_counted_at_mark`
(either mutability, the closure or the specifier first, either surviving),
beside it a wrap of the epoch with a specifier as the frame's one holder
and a raw frame's mutable specifier forgotten when it dies
(`…_is_forgotten_when_it_dies`). (M), that
every byte marking counted was booked frame by frame, has no control: both
sides are written from one figure at each counting site, so only a
counting site that skips the ledger fails it, which a test cannot build;
deleting the level links' booking fails it (4f.6b's review round). A
build without the checks reports them ignored, except the frame
recount's, which sit in a module compiled only in a check build, and the
marking pair's, compiled the same way
(`heap::gc::tests::a_check_build_refuses_a_sweep_after_another_marking`,
#991: a sweep of mark bits after another marking began, which re-stamped
frames for its own epoch), so a plain release build does not list them. `crates/patina-repl/tests/gc_zeal.rs` is the control for zeal
itself, in every build: a loop that allocates nothing collects at every
iteration under zeal and never by the default trigger. It runs in `ci.yml`'s Test
Suite, not against the zeal lane's binary, so the lane runs the same loop on
that binary before it starts, on both backends: at least 1000 collections
under zeal and fewer than 100 with no GC variable set, or it fails there. Its
per-file check that a run collected cannot stand in for this: a control file
can collect under the default GC too (`cps-features.scm` does, once; before
the byte trigger, #606, every one did, while it loaded SRFI 64).

**One lane runs two test files in the plain release build (#714).** A plain
release build is the one build that does not fill the window of a call or the
one a tail call reuses (the owner's rulings: D5 (c) of `PRD/JIT_PRD.md`,
2026-12-27, and #714's Q-4d3-1, 2026-11-26): there a register the activation
has not written keeps the word the stack had at its place
until a collection or a capture clears it. Every lane above runs its tests in
a check build, which fills the window, so `ci.yml`'s R7RS Compliance job,
which builds the shipped binary, ends with
`cargo test --release -p patina-tests --test retired_registers --test ephemerons`.
`retired_registers.rs` pins what a plain build reads in a register its
activation never wrote: the earlier occupant's word after a call, a tail call
or a self tail call, zero after a collection and a call, since the collection
clears the stack past its top, and the fill after a stub's next round.
`ephemerons.rs`'s tail-call tests hold that what a tail call leaves in its
window does not outlive a collection.

**Every GC lane pins descriptor pressure's threshold (#607).** Descriptor
pressure posts a collection once `min(128, soft RLIMIT_NOFILE / 4)` file
ports opened since the last one are still open, so the soft descriptor limit
decides when those collections come, and with them when a dropped output
port's buffer is written out, which a program can see. The four lane scripts
raise a soft limit under 512, such as the 256 a macOS shell starts with, to
1024 before they run anything, so the threshold is 128 on every host, as any
limit of 512 or more gives it; a higher limit is left as it is, and one the
hard limit keeps under 1024 fails the lane.

**The reclamation proofs are in bytes, and none can pass without collecting
(#606).** `(gc-stats)` reports `bytes-reclaimed`, every byte of the heap's own
a collection has freed, which grows only at a collection (the tree-walker's
captured frames are external bytes since 5c.11, #1055, and in no reclaimed
total); each proof requires it to grow across its workload. In `run_gc_differential.sh`, the
stress proof churns 20,000 conses at the lane's interval and requires more
than 1000 collections and at least 90% of the bytes the churn allocated
(`bytes-allocated`) reclaimed; the default-mode proof churns 20,000 vectors of
1000 elements, about 160 MB, with no GC variable, and requires a collection,
half of those bytes reclaimed and `committed-bytes` under a quarter of them
(an object-count trigger collected nothing there: 20,000 allocations were
under its floor of 65,536). In the shared GC tests (`gc_shared_tests!` in
`crates/patina-tests/tests/common/mod.rs`, run by `gc_vm` and
`gc_tree_walker`), the pair, cycle and plateau proofs measure
`bytes-reclaimed` across their churn, after a `(gc)` that takes the garbage
the libraries left (the default mode does not collect while they load, and
the 940 KB it frees would satisfy a bound of thousands of pairs on its own);
the cycle proof also requires `live-bytes` not to grow by the cycles' pairs,
since each iteration's other garbage outweighs its pair, and the plateau
proof `committed-bytes` and `live-bytes` to grow by less than a round's
pairs; `collecting_commits_less_than_not_collecting` requires the run with
its `(gc)`s to commit less than the same workload without them by half the
extra pairs' bytes, `bytes-reclaimed` to grow in it and not in the other.
Since 5a.0.8a (#1053) none of them reads an arena's slot counts. One
of them pins identity rather than bytes: `closure_identity_survives_a_collection`
holds `eq?`, `eqv?`, `equal?` and an `eq?` table's answers for closures
unchanged across a collection that frees 2,000 garbage closures, whose places
the next ones reuse (#990, where the tree-walker's closures became heap
objects compared by their word).
`crates/patina-repl/tests/gc_byte_trigger.rs`, in the Test Suite, runs #606's,
#637's and #656's shapes through the CLI with no GC variable, each bound on the
growth of a key across the workload, after the same `(gc)`, so that the
bootstrap counts against none of them: 200 garbage vectors of 100,000
elements and 1,000 VM captures 1,000 frames deep each collect about every
8 MiB and grow the heap by a few MB, and 600 kept captures collect three
times, because L counts their snapshots (with them left out of L it collects
eleven times, and the test fails). On the tree-walker, 200,000 garbage
closures, each made in a call's frame, must allocate more than 500 bytes a
closure, collect at least once per 8 MiB of that (eleven times), reclaim nine
tenths of what they allocated and grow the heap by under 32 MiB, because
each is charged the frame it captures, once an epoch at what the frame holds
(#991; #637's estimate of one frame until then); charged their
72-byte slots alone, as before #637, they allocated about 7 MB and did not
collect. 100,000 until #990, whose closures, 88 bytes lighter, left 6.8 MB
after their seventh collection, 89.6% reclaimed: what the last interval
makes is never reclaimed in the reading, so the loop runs over ten
intervals, and the share holds wherever the last collection falls; and
since the host payload table's slab keeps the room the last interval
spanned, its growth is charged once, not again after every drain.
Tree-walker captures are charged the continuation levels each is the first
to hold in an epoch, each level's frames at what they hold and its two
continuation entries (#991; #656's estimate of a level until then): 200 made
and dropped at the bottom
of a 1,000-deep recursion must allocate more than 900 bytes a level, collect
at least once per 16 MiB of that, reclaim nine tenths and grow the heap by
under 32 MiB, where charged their slots alone they allocated about 200 KB
and did not collect; 100 kept ones, about 98 MB, collect three times,
because L counts them; and 20,000 made over one 1,000-deep tail,
`samedepth1000`'s shape, allocate between 1,130 and 8,000 bytes a capture and
collect fewer than ten times, because each is charged its own level and the
tail is charged to the first of them: about 1,225 bytes a capture measured,
where with the level's links left out the loop allocates about 1,033, and
with no level charged 994.
Ruling 6's acceptance tests (#991, 4f.6b) read the frame account's own
figure, `host-frame-bytes`, a part of `external-bytes` since 5c.11 (#1055):
`(fib 25)` makes 0 collections and charges 0
frame bytes on both backends, which replaces #995's test; a `let`-free
100,000-deep recursion charges 0; 1,000 levels with a `let` each, capturing
at the bottom, are charged between 870 and 940 bytes a level above the same
recursion without the capture (900 measured), and the chain the capture keeps
is held after a collection and leaves once it is dropped; 2,000 captures at
the bottom of a 100,000-deep recursion collect between one and six times,
with and without a `let` a level (1 and 3 measured); a second capture's
tail stays in L after the first dies; and a body's defines that grow a frame
its first definition's closure captured are charged at the define, the
frame held at what it holds after a collection. #637's remainder: 100,000 closures over
ten-parameter frames, 1,376 bytes each, allocate more than 1,300 bytes a call
and stay bounded, and ten closures over one frame are charged it once.
`crates/patina-repl/tests/gc_namespace_bytes.rs` does the same
for #615's namespaces on both backends: loops of `environment`, of it with
an `eval`, of `scheme-report-environment` and of `null-environment`, at a
size and four times it, each collect about every 8 MiB of namespaces, hold
under 16 MiB of external bytes between collections at either size, and leave
`external-bytes` where it started after a `(gc)`; `interaction-environment`
answers one specifier, and 1,000,000 calls of it collect no more often and
allocate no more than 1,000,000 of `(cons 1 2)`, which collect; 2,200 kept
environments, about 80 MB, collect three times, not nine; and the global
environment's growth under `eval` is charged, while frames charge nothing,
read while they are alive. Those readings, and the ones below that hold the
charge to the byte, read `external-bytes` less `host-payload-bytes`, from
one `(gc-stats)`: on the tree-walker every `let` makes a closure, whose slab
entry the host payload table charges to `external-bytes` (#990), as is a
specifier's since #992. The difference also holds the live macros' bodies,
which each macro's payload charges as external bytes since #1026; the
imports make the libraries' macros before the first reading and the loops
define none, so the differences between readings leave them out. A dead specifier's namespace that nothing else holds
gives its charge up at the classification of the collection that finds it
dead (ruling 6 (iv) on #782, #992), one a unit or a live closure also holds
at its last `Rc`'s drop. 200 closures, each `eval`'d in a fresh specifier
the program drops, keep their namespaces charged and counted (`namespaces`)
— on the VM through their units' link tables, since a closure holds no
environment (#836) —
each at least 95% of one specifier's charge, about 32 KB, calibrated in the
test from one environment made and dropped first, while they live, and give
every charge and count back once they are collected (decision 26 on #782,
#834). A replaced library's namespace (#614's path) drops with the
replacement, since an importer holds the library's cell and not its
namespace (#834): the importer reads the old binding through the cell, a
collection rooted at it alone included, and the external bytes and the
`namespaces` count fall at the replacement (`library_registry.rs`). Through
the CLI, a library whose procedure refers to itself, redefined and imported
again, is counted and charged after two `(gc)`s as it was before the
redefinition, on both backends
(`a_replaced_library_with_a_procedure_is_released`, the steady-state lane's
`library-stream` shape).

Beneath these readings, unit tests in `patina-core` and `patina-tree-walker`
hold 4f's pieces one at a time. The frame account's (#991), in
`heap::gc::tests`: a frame ten closures share charged once, and closures of one lambda sharing its shape, each
charged its 16 bytes (`HANDLE_BYTES`) whatever its parameters (#989); a captured frame's
growth charged at the define, through spilled slots, scoped bindings and
imports (`growth_into_a_frame_charged_this_epoch_is_charged_at_the_define`,
`scoped_growth_is_charged_exactly`, `a_frame_import_into_a_captured_frame_is_charged`),
and an uncaptured or stale frame's charged nothing; the frames only dead
payloads reach, and a dead capture's level links, leaving L at the
settlement; the epoch's forced wrap, with a closure, a level or a raw
frame's specifier holding the frame (`the_frame_epoch_wraps_…`); release's
booking of a settlement shortfall as allocated, the one a check build's
recount refuses; `the_byte_account_balances`; and a closure under a
100,000-deep frame chain stamped and counted in a loop on a 2 MiB thread.
The continuation levels', in `cont_value`'s tests: a non-tail level
measured at 900 bytes (#656 estimated 980), a later epoch
charging again only what marking did not reach, a second capture's tail
kept in L after the first dies, and a capture under a 100,000-deep level
chain charged and counted in a loop; `environment`'s tests pin a
ten-parameter frame at 1,376 bytes (`frame_bytes_of_a_ten_parameter_frame`)
and charge a stale stamp afresh
(`a_stale_stamp_is_charged_afresh_and_loses_its_level_flag`). The host payload
table's (#987, #988, #990, #992, #1026), in `heap::host_payloads::tests`: each
kind's entry registered, queued, drained and its slot reused (a macro's,
`a_macro_entry_registers_drains_and_is_reused`, with its definition frame
dropped by the drain's caller), with
classification moving nothing; a payload only an ephemeron's datum reaches
traced, and an ephemeron's key only a payload reaches kept, inside the one
fixpoint; the slab's capacity charged and given back, and a slot four words
in release; classification's per-namespace count
(`last_holder_namespaces_counts_per_namespace`); marking's read of any kind
answering each kind's own `Rc`s (`clone_out_answers_each_kind`), the Miri
witness of its unguarded access; and a check build refusing an object that
reports another object's entry
(`a_check_build_refuses_a_payload_reported_by_another_object`). In `heap::finalize::tests`:
ports and payloads taken in one drain, teardown draining every payload, a
capture 300,000 levels deep dropped under F4
(`the_drain_drops_a_recursion_deep_payload_under_f4`), a burst of a million
dead captures whose slab charge comes back at the collection after, a churn
that charges the slab's growth once, and the namespace give-up's cases
(ruling 6 (iv) on #782, #992): two dead specifiers over one namespace, a
dead specifier and a dead closure, a namespace a live closure keeps, which
gives nothing up, one only dead closures hold, given back in the drain, and
one another holder keeps, given back once whichever lets go last.
`heap::trace_sentinels` has a closure's payload sentinel
(`closure_shape_and_environment`) and a shape two closures share, and
`a_foreign_expansion_environment_dies_with_its_macro` finds a dead macro's
`foreign_expansions` environment alive after the sweep and dropped by the
drain (`finalize_queued`, #1026). In
`patina-tree-walker`, `backend.rs`'s tests drop a dead capture's
continuation in a `(gc)`'s drain and give a burst's slab charge back through `(gc)`, and
`cps_eval`'s hold that closures of one lambda node share its shape (#989).

#614's gate (#838, start decision 12 on #782) is three tests in
`gc_shared_tests!`, on both backends and under zeal.
`a_redefined_library_is_released` redefines #614's program 1 and its
macro variant 800 times each and reads, at 200 and at 800, every count of
what lives (`live-objects`, the objects of every kind the reading's
`(gc)` found live, which sees a record or cell that outlived its
namespace, `namespaces`, `cells`, `binding-records`, `code-units`,
`symbols` and `scope-sets` (#788)), each exactly where it was, and
`external-bytes` within 16 KiB, where one kept namespace a cycle would
read 600 more namespaces; each reading also has every key but
`code-units` and `scope-sets` above 0 (after its `(gc)`s nothing in the
heap carries a scope, so `scope-sets` reads 0, but for `introducedk` on the
tree-walker, whose live code keeps the last cycle's keyword: 1),
at least two collections between the cycles and it, since `live-objects`
moves only at a collection, and `bytes-allocated` grow by at least
600 × 16 KiB between them, so a reading that lost a key, read an older
collection's counts, or two that do not straddle the redefinitions, fails
rather than reading every delta 0; under zeal it also asserts more
collections than one a cycle. The last two cycles before each reading
follow a `(gc) (gc)` of their own (#1176): the host payload slab and the
scope-set table keep a live entry where it was made and the room below it,
up to about 20 KB each by where the last collection fell, and a cycle made
just after a collection is held at their bottom, so that `external-bytes`
reads what lives. Until 5a.0.8b (#1053) it read the pair,
vector, string and object arenas' slot counts in place of `live-objects`;
mutation-checked when it moved, a pair kept each cycle reads
`live-objects` 600 more on both backends, and readings with their `(gc)`s
removed fail the collection count. `a_value_from_a_replaced_library_still_runs` keeps the old
`f` and a procedure that expanded the old macro across a redefinition and
two `(gc)`s: both run the old code, in the debug-poison build where a
freed record, cell or closure panics; the namespace is counted while they
are held and goes when they are dropped.
`a_replaced_library_lives_only_as_long_as_its_holders` is the holder
audit's table (`docs/GC_DESIGN.md` §8), one program a row reading the
namespaces held after the redefinition and after the holder is dropped: a
kept environment specifier, in which the old macro still expands, and
one over a library exporting only a macro whose template reads a private
variable, which only the macro's `definition_env` keeps; a
continuation running the old code, and one holding only the program's
frame; an importing library not yet redefined; a macro-introduced
definition over a plain value; a macro the old library's generator
defined, whose `foreign_expansions` keeps the old namespace while the
macro lives (counted, by the owner's ruling of 2026-11-16 on #837's first
PR; the alternative, keeping only binding locations, would read `held` 0);
a macro-introduced definition linking an old procedure, held while the
program reaches it and gone after, the one residual row until 5c.9 (#1055);
and the rows #837's second PR flipped or added, once relinking
installed no alias: a relinked variable, held by the code that expanded
it and by nothing once that is dropped (a residual row until then); a
relinked keyword, its own library's and an imported one, no holder at
all; and a generated macro over a private procedure, in its template and
as a pattern literal alone, a holder while the program binds it. R-D, a
replaced library whose body keeps code quoting its own procedure, which
the VM's loaded units' constants kept for good until #942 made them its
code descriptors' (#866), is released on both backends and pinned by a
test in each backend's file: `gc_vm`'s
`a_library_body_s_code_quoting_its_own_procedure_lets_it_go` and
`gc_tree_walker`'s `a_library_body_s_code_quoting_its_own_procedure_is_released`.
Each test was shown failing under a build that keeps the replaced library
or one that releases it at the replacement: the build that keeps it fails
the three shared tests on both backends (`a_redefined_library_is_released`
by 600 namespaces, the others at `dropped`) and the tree-walker's R-D pin;
the one that releases it fails `a_value_from_a_replaced_library_still_runs`
and the table on both backends at the old value's first call, and on the
VM the R-D pin, which reads `(3 -1 -1)` in the release `gc-check` build.
In a debug build the VM's R-D pin and `a_redefined_library_is_released`
panicked first, on a `debug_assert!` that a freed closure's code still
counted a live closure, which went with the counts at 4e.3 (#943);
`gc-check` compiled that out, and `a_redefined_library_is_released` passed
there. The macro half of
`a_redefined_library_is_released`, which the plain half's failure hides
under the build that keeps the library, fails on
`main` before #872 (`3c4aa637`) by 600 namespaces on both backends, and
`a_value_from_a_replaced_library_still_runs` there at `dropped`: both rest
on #872's early links, and on the tree-walker on #837's question 1 (a),
pending. The mutation matrix run on the PR's final tree added the
macro-only specifier row, which a build that stops tracing
`CompiledMacro.definition_env` fails on both backends, where every other
test passed, and the reading's two checks, which a helper that slices the
same reading twice, takes the second reading before the redefinitions or
runs none of them would otherwise pass even in the build that keeps the
replaced library.

The heap's list of placeholder stores holds no
namespace (#836): 200 procedures `eval`'d in fresh specifiers, each reading
a name nothing binds, which the VM links to a placeholder in that
namespace's store, leave `namespaces` and `external-bytes` where they were
once they are dead and two collections have run
(`the_placeholder_list_holds_no_namespace`).

The VM's placeholders (#836) are held to their lifetimes in
`gc_shared_tests!`, on both backends and under zeal: a procedure that reads
a name nothing binds, made and dropped a thousand times (a hundred under
zeal), leaves `binding-records` and `cells` where they were after two
collections, and a second batch of the same names leaves `external-bytes`
where the first did (`a_placeholder_no_live_code_links_is_dropped`); a read
that missed, caught, then two collections and a definition, reads the
definition through the same closure
(`a_read_that_missed_is_not_remembered_across_collections`); and the
forward-reference tests above. `gc_vm.rs`'s
`a_bound_placeholder_is_never_dropped` holds a procedure that links two
placeholders across a definition and an import that adopt them, and counts
no record more across them or once the procedure is gone. Its two
`…_leaves_the_namespaces_its_code_release_drops_out_of_l` tests hold the
settle a collection's finish makes (`docs/GC_DESIGN.md` §6.2): a namespace
`environment` made, with a procedure compiled in it, drops at the code
release after the sweep, and the sweep's L counted it. One runs a thousand
such cycles in one form on an interpreter that collects at the adaptive
threshold in every lane (`vm_interpreter_adaptive`), and requires at least
three paced collections, each leaving L within 1 MiB of the L before the
loop and the threshold at the 8 MiB floor, where the sweep's L put the
first 7 MiB above and the threshold at 14 MiB. The other drops fifty held
procedures and requires the L one `(gc)` leaves to be the L a second
leaves, to the byte, each read in a form of the same shape, since the form
being evaluated keeps its datum (#839, where the second form's shorter
datum read 208 bytes less), collecting only at `(gc)`, at the adaptive
threshold and in the environment's mode; all three fail without the settle, under
the stress lane's variable too, since nothing allocates between the drop
and the `(gc)`, and only under zeal, which collects before the `(gc)`
does, the third holds the settled readings either way. Those two cover the
VM's collections at a poll and at a call. The other two places it collects
each have a test as well, so that no path can stop finishing its
collection unseen. `a_collection_where_a_load_ends_…` holds the one where
a library's load ends at the top level (point B), and the other shape of
namespace: a library that exports a procedure is redefined fifty times,
then a run of `define-library` forms with no body, which run no code,
brings a collection where one of them ends, whose code release must give
back over 1 MB and whose L must be within a quarter of a megabyte of the L
a `(gc)` leaves next; it reads the heap from Rust between the forms, on
the adaptive interpreter. `loader_descriptors.rs`'s
`the_loader_s_collection_leaves_…` holds the loader's retry (#783): fifty
held procedures are dropped under `GcMode::Off`, an import's read fails
once, and the L that one collection leaves must be under the L a `(gc)`
leaves after the load, on both backends.
`gc_vm.rs`'s
`a_specifier_namespace_a_unit_also_holds_is_given_back_once_whichever_lets_go_last`
(#992) holds the order of the drain against code release: a namespace a
dead specifier and a unit both hold, in three orders (they die in one
collection; the unit released first by an `eval` that made no closure; the
unit released by an earlier collection), reads the namespace count back
where it started and the external bytes less the slab's within 4 KB of it
after two `(gc)`s, where a namespace weighs about 32 KB, under zeal too; and
a fourth case holds the "only when": the specifier dies while a procedure
compiled in its namespace lives, and the namespace and its charge stay
until the procedure dies (classification's give-up with `>=` for `==`
fails it). `gc_tree_walker.rs`'s
`a_specifier_namespace_is_given_back_once_whatever_else_holds_it` is its
tree-walker twin, where the other holders are host payload entries: a
closure dying with the specifier, alone after it, or before it, and a
capture made in the namespace, a holder the count does not see. Neither
can see the give-up itself, which a `(gc)` follows with its drain: that is
core's (`heap::finalize`'s and `heap::gc`'s tests, between the collection
and `finalize_queued`).
`finished_forms_release_code.rs`'s
`a_redefined_library_s_recursive_procedures_let_their_units_go` is 4b's
start decision 3's gate: a library whose procedures call themselves and each
other, redefined a hundred times, loads as many code objects after the
hundredth as after the tenth, which a unit's link table traced from the code
store would not (its procedures' own records hold them). Its three
2,000-form loops run each on an interpreter in the environment's mode and
on an adaptive one, on which they assert that no collection ran (decision
D11 on #782, #943): a finished form whose unit never escaped is released by
its own end, with no collection, so the code they let go is let go there,
in the stress and zeal lanes too.

`crates/patina-repl/tests/file_descriptors.rs`, in the Test Suite, runs
#607's programs through the CLI in a shell that lowers `RLIMIT_NOFILE`
(`ulimit -n`), on both backends, in the default mode and under
`PATINA_GC=0`: 100,000 dropped `open-input-file`s at 1024 and 5,000 of each
open primitive at 128 finish, as chibi's do; 10,000 opens each closed post
no descriptor-pressure collection, while 10,000 dropped post one every 128
opens (`(gc-stats)`'s `descriptor-collections`), and none under
`PATINA_GC=0`; an open port holds 8 KiB of `external-bytes` and one place in
`descriptors-since-gc` until it is closed; a dropped output port's file is
empty before a collection and holds its output after one, `(gc)`'s and an
allocation-triggered one, as in chibi and Gauche; in a library body that an
`import` inside a `begin` loads, under the expansion's guard, where
collection is deferred, the first `EMFILE` raises, the documented limit,
while the same body loaded by a bare `import` collects at the open and opens
the file (#677). At `ulimit -n 64`, the library loader collects and reads
again too (#783): a bare `import` of a library that includes its body, a
library another loads after its own imports filled the table, and a
top-level `define-library` that imports one or includes a file each load.
Where a load cannot collect, an `import` inside a `begin` and, on the
tree-walker, `environment` (deferred for good, the owner's ruling of
2026-12-01 on #977's Q3), the loader's first `EMFILE` raises with one
deferred collection counted, and an `include` form, in a program or in a
library's body, raises. The VM's `environment` collects with its load stub's
lent driver and loads (4e.8b, #948); that the backends differ there is a known
limitation, accepted on 2026-12-01. `(gc-stats)`'s `ports` and
`open-file-ports`, read after a `(gc)`, read the same again after 1,000 string
ports and 100 file ports are opened and dropped and a later form collects: the
heap's `PortTable` keeps no
entry a dead port object named (#785). GC-time flushing is
observable, so these stay out of the byte-identical differential lane.
`crates/patina-tests/tests/loader_descriptors.rs` fails one loader call at a
time in process, over a filesystem that answers `EMFILE` or
`PermissionDenied` once: the `.sld` read, and an `include` or
`include-library-declarations` file's path resolution and read, under
`GcMode::Off` so that the counts are exact. Each `EMFILE` costs one
collection and the library loads; a second failure after it raises, with
that one collection; a refused read raises at once.
`escape_from_primitive.rs` re-enters continuations captured around an open
that collected and retried, over a filesystem whose descriptor table it caps
(`ScarceFs`), so that the stress lane runs it without a limit on its process.
It also watches where a dead file port is written out (#785): over a
filesystem whose writers note, as they drop, whether the heap is borrowed,
how many collections it has run and whether the interpreter is being
dropped (`WatchFs`), each file port nothing reaches is written out after the
collection that found it and before the interpreter is dropped, with the
heap's borrow released and the collection already counted: at a safe
point's collection under `GcMode::Stress(4096)` and at `(gc)`'s under
`GcMode::Off`, on both backends. A port a global keeps is written out when
the interpreter is dropped, with no borrow either. Core's `heap::finalize::tests` hold the
`FinalRegistry` itself (`docs/GC_DESIGN.md` §4.6): a dead file port queued
and a rooted one not, one an ephemeron holds queued once its key dies, L
and the external bytes leaving out the queued ports before the drain, a
port a host keeps staying open and charged, the drain's id order, and
teardown finalizing every entry once; `heap::gc::tests::protocol` holds both
collection entries to draining before they return.

The lanes see a missed trace edge only when no other path reaches the value,
so the trace code has checks of its own (#623, `docs/GC_DESIGN.md` §5.4).
`scripts/check_gc_trace_names.py`, in the Clippy job, requires every trace
function to take its struct apart by name. Sentinel tests, in the Test Suite,
put a fresh value in each traced field of each traced struct, root the struct
alone, collect, and check each value survived (`heap::sentinels`); each fails
with its field's trace line deleted. They live beside the code they test:
`patina-core`'s `heap::trace_sentinels`, `environment::gc_edge_tests`,
`library::gc_edge_tests`, `link_table::tests::link_table_fields` and
`heap::handles::tests::handle_table_fields` (the handle table's, the heap's
by-name record among them, #836),
`patina-vm`'s `trace_sentinel_tests`, the
tree-walker's `gc_roots::sentinel_tests` and `patina-runtime`'s
`gc_root_tests`, which lend the registry through core's `WeakRoots`, the
provider `register_roots` registers (5a.3, Q3 (a) on #1053), so they pin
the production path; the adapter's own tests are core's
`heap::weak_roots::tests`, and the root set's and the provider and visitor
contracts' are `patina-gc`'s `roots::tests` and `visit::tests`, and the
collector contract's are `collector::tests`, `pin::tests` and
`roots::tests`. Each arm of the marker's host payload edge
(`trace_host`) has a payload sentinel in `heap::trace_sentinels`
that fails with the arm deleted. Core's walks of the structures shared off
the heap (`heap/walks.rs`, D1 (b) on #1053) have theirs there too:
`a_visitors_walks_queue_into_its_own_state`, that a visitor that marks
nothing records each shared structure in its own walk state and is shown
nothing behind it but code's literals, which every visitor is shown at
once, and
`a_root_environment_reported_thrice_is_walked_once`, that a frame reported
by several paths is walked and counted once, read over two collections;
`heap::walks::tests::a_cont_env_nest_is_walked_once_per_entry` drains a
26-deep continuation environment nest through a visitor of its own, and
`heap::gc::tests`' `a_capture_alone_counts_its_levels_links` and
`a_cont_env_entrys_level_counts_its_links` hold the drain to walking a
level's frame before counting its links.

Stretches with no poll site are out of every lane's reach, so the windows a
form's literal pool roots (#869, `docs/GC_DESIGN.md` §7) each have a test
that collects inside the window by hand, with the machine's own roots and
the heap's registered ones, then runs the form and reads the pair it quoted,
which a debug or release `gc-check` build panics on once swept:
`patina-vm`'s `a_forms_pool_keeps_its_literals_until_its_code_is_loaded`
(compile to load), and the tree-walker's
`a_forms_pool_keeps_its_literals_until_its_run_returns` (transform to run)
and `a_step_evals_pool_outlives_the_step_it_makes` (a `Step::Eval`'s tree
before its trampoline holds it), with `step_evals_retire_at_most_one_pool`
holding a run of `eval`s that never collects to one retired pool. The
first two hand their pools to `load_unit` and `eval_in_env_with`, which
every site that compiles and runs a form goes through, and which take the
pool by value, so that no site can drop it in the window; a test of each
site would see nothing, since no poll site lies there. `literal_pools.rs`
holds every path to releasing its pool by the time the evaluation returns,
and, in `an_evald_datum_is_let_go_of_by_the_next_collection`, an `eval`'d
datum's pair to being let go of by the next `(gc)` within its run, and in
`an_evald_datum_is_let_go_of_by_the_next_safe_point_collection` by the next
collection the driver runs at a safe point, which the run reaches by
allocating.

**A template reference's link (#837, 4b.10).** An early-bound template
reference is bound to a binding record, a `Link` in its form's pool,
rather than renamed to an alias spelling. The first step, inert, adds the
link to core, `CoreExpr` and the VM, and tests each part with links built by
hand: core's `early_link_tests` (only an import is linked early, a location
under two names, one record per name, the link outliving a definition over
the use site's import and following a re-point of the definition
environment's record, the frame-import fallback),
`binding_hit_finds_what_binding_location_locates`, which checks each
shape's location against one computed without the walk, and
`binding_location_checks_the_heap_it_borrows`; the pool's
`a_collection_keeps_a_pooled_links_record` sentinel and
`a_link_read_through_another_pool_panics`, whose other pool has an entry
at the link's index; `core_expr.rs`'s size pin (`CoreExprKind` stays 112
bytes), its rebuild test and `an_unquoted_link_survives_a_rebuild`
(`map_unquoted` carries the link); `patina-ir`'s
`the_walk_hands_each_visit_its_link` (`ExprVisitor`); `link_table.rs`'s
pinned-entry tests (`link_in` skips one, on a relink too; `read_cold`
never reads one by name; `assignee_never_resolves_a_pinned_read_through_record`,
a table made by hand around the check build's refusal, for the release
build's path; its sentinel; and
`a_check_build_refuses_a_pinned_record_of_the_wrong_kind`, which CI's
controls line picks up by its prefix); `alpha_rename`'s
`a_linked_reference_is_passed_through_unresolved`; pass 5's three tests of
`OperandKey` and pinned indices; `primitive_calls`'
`a_linked_callee_is_keyed_and_judged_by_its_record`; `vm_state`'s
`a_linked_operand_reads_and_writes_its_record_not_its_spelling`, which also
collects between compile and load with the library's namespace dropped,
and `a_pinned_operand_over_an_unbound_cell_never_falls_back_to_its_spelling`,
which reaches `store_global_cold`'s refusal through a record over an
`UNBOUND` cell, as `Cx::unbound_link` makes it for a name that a library's
macro writes and the library does not bind (#1598); and `backend.rs`'s `compile_for_inspection` test and
`each_form_is_handed_over_before_a_later_form_fails` (`--dump` prints the
forms before one that fails). What programs answer
through a template's references across forms is pinned before the switch,
on both backends: `macro_definition_env.rs`'s
`a_generated_macros_private_reference_survives_a_collection_and_a_program_definition`,
`a_template_reference_reads_the_library_inside_a_frame_binding_of_its_spelling`,
`an_unquoted_template_reference_stays_linked` (the unquote's emission and
`quasiquote_lower`'s copy),
`an_unquoted_template_reference_in_a_form_settling_rebuilds_stays_linked`
(settling's rebuild through `QuasiTemplate::map_unquoted`) and
`an_early_link_keeps_the_old_library_binding_across_a_redefinition`, and
`vm_callprimitive.rs`'s `a_linked_and_an_own_operand_of_one_spelling_stay_apart`
and `an_early_bound_primitive_keeps_its_fast_path`, which also asserts the
template's inline `Car` on the code `compile_for_inspection` answers. Both
targets' stress counts were re-pinned for them.

The second step carries the link into the tree-walker and switches the
desugarer to it. The tree-walker's half is tested by hand-built nodes:
`cps_expr.rs`'s size pin (`CpsExprKind` stays 112 bytes, each linked
variant one `Rc` of its payload) and
`a_linked_node_displays_and_needs_scopes` (a linked reference or
assignment without scopes panics); the sentinel
`expression_links_under_var_and_set`, a `LinkedVar`'s and `LinkedSet`'s
record reachable only through the node and its payload's `Rc`, and
`expression_literals_under_every_node`, which holds both variants' other fields; `patina-ir`'s
`the_transform_carries_each_link_into_its_node`; the tree-walker's
`a_linked_node_reads_and_writes_its_record_not_its_spelling`, whose
program binds the spelling to something else, and whose link to an
`UNBOUND` cell answers an undefined variable named by the spelling; and
`binding_record.rs`'s `a_links_write_stores_into_its_records_cell_unless_unbound`;
and `gc_census.rs`'s `a_linked_assignment_names_its_records_cell`, which
holds a linked `set!`'s store to the funnel on both backends: logged at
`env_set_slot_value` with a holder. The mutation matrix found a store that
bypassed the funnel caught by nothing else.
The switch's own tests failed before it and pass after, on both backends:
`macro_definition_env.rs`'s `an_early_bound_reference_mints_no_spelling`
(no `f.k`, `k` below 100,000, is a name of the program's namespace),
`an_early_bound_expansion_leaves_the_programs_names_alone` (its names
three ways, its placeholders and the count of binding records, before and
after an expansion; the enumerations hid the alias before, so the count is
what failed) and
`a_minted_spelling_defined_by_the_program_leaves_earlier_code_alone`; the
operand checks of `vm_callprimitive.rs`'s two tests, `car@linked` where the
base had `car.N`; and `expansion/template-references.scm`'s last two rows,
which pass under Gauche and under chibi with the library as a `.sld`, and
which can pass vacuously in a process that has minted many aliases first, so
they were shown failing with the file run alone. `scope_trace.rs`'s grammar
tests hold the `via=early-link` record, and
`relink_alias_tests::minting_skips_a_name_already_bound` kept the one
property of the deleted `import_alias_tests` no other test had, until the
second PR's last part deleted it with the alias tables, and
`hygiene_matrix.rs`'s `the_trace_says_how_an_early_bound_reference_ended`
holds both outcomes the scope trace records for one. The stress counts of
`macro_definition_env`, `vm_callprimitive`, `hygiene_matrix` and
`scheme_suite` were re-pinned.

The third step has a keyword's relink alias hold its target's record
(R6) where the target namespace binds the keyword in its own tables.
`environment.rs`'s `alias_home_tests` take one test per arm of that rule,
read through `Environment::alias_homes_for_tests` (`test-support`), which
names each alias's home and counts the environments its entry's trace
reports: a keyword in the target's slot and one at exactly the alias's
scopes are held by their records, each read, written and located against
the namespace's own read across a redefinition (and, for the slot, an
import over it); a keyword reached through a host namespace's parent, a
name-visible scoped keyword, a keyword reached through the target's alias
and a keyword a frame binds keep their environment; a variable keeps its
environment and a target in the holder is the holder; and a keyword target
asked for repeatedly gets one alias (`remembered_relink`'s `Keyword` arm).
`gc_edge_tests::environment_edges` holds the record as a sentinel, shown
failing with the record `#[trace(skip)]`.
`a_keyword_alias_names_no_environment_directly`, in core and, until the
second PR's switch, in `macro_definition_env.rs` on both backends, failed
with every alias read by name, as before R6; and
`macro_definition_env.rs` pinned what R6 left
(`a_keyword_aliass_record_still_keeps_its_macros_definition_namespace`:
after a redefinition and two collections the old library's namespace was
alive when an expansion had left an alias to its private macro, through
the macro's `definition_env`, and gone when none had; with the record
`#[trace(skip)]` the namespace went, so it was also an end-to-end
sentinel for the record's trace) and what R6 released
(`a_keyword_alias_to_an_imported_keyword_releases_the_replaced_library`:
where the library imports the keyword, the old namespace went while the
alias stayed). The switch flipped all three, by #837's question 4, ruled
(a) on 2026-11-16: keyword aliases travel with the syntax, so no alias is
left and both namespaces go (`a_relinked_keyword_leaves_no_alias`,
`a_relinked_keyword_keeps_no_definition_namespace`,
`a_relinked_imported_keyword_leaves_nothing_of_the_replaced_library`,
below). Core's alias tests, `environment.rs`'s
`an_alias_entrys_size_is_watched` (the alias entry at 80 bytes) among
them, went with the alias tables in the second PR's last part (below).
`macro_definition_env`'s stress count was re-pinned.

S1's tests (#839) re-pinned `host_environments`'s stress count: two tests
more, and the `eval_in` routes its #620 tests and raw frames gained. The
other targets' counts stayed where they were, a handle allocating no heap
object.

The second PR (#837) starts with a scoreboard: the relinking shapes no
lane held, each a row that passed before the PR, on both backends, and
must pass after it. `expansion/relinked-names.scm` began with thirty-eight (a
generated macro over a private variable or keyword, in the form that made
it and in later ones, through one level and two; a reference beside the
program's definition of its spelling, in one form and across forms; a
relinked assignment; a definer of introduced state; a template's own
binder of the spelling; a keyword an expansion introduces under a relinked
spelling, in one expansion, through a generated macro, run twice, compiled
first, of a private variable's spelling and across a second library; a
definition an expansion produces into a body beside a reference to it, and
at top level; a generated macro's relinked literal; and a template that
itself writes forty names spelled like a relinked one). Gauche answers
every row as asserted; chibi, run by hand with the libraries as files,
all but seven, and the file's header and its `*` row in `DIVERGENCES.tsv`
record the seven. `expansion/splicing-libraries.scm` gains the row for a keyword
a splice binds at its scopes in its library's namespace, read in a
procedure compiled later. The shapes no
oracle can stage are Rust tests: `macro_definition_env.rs`'s
`a_macro_generated_through_three_levels_reaches_the_private_variable`,
`a_macro_generated_across_two_libraries_reaches_the_first` and
`generated_macros_keep_the_library_they_were_made_from_across_a_redefinition`,
and `gc_shared_tests!`'s
`a_generated_macros_literal_survives_its_librarys_redefinition`, on both
backends and under zeal, a macro whose only mention of its library's
private binding is a pattern literal. The stress counts of
`macro_definition_env`, `gc_vm`, `gc_tree_walker` and `scheme_suite` were
re-pinned.

A second batch followed the plumbing and precedes the switch, since a
mutation run over the first found two kinds of relink target each held by
one row: with relinking to a scoped keyword off, only
`splicing-libraries.scm` failed, and with relinking to an introduced
definition off, only `relinked-names.scm`. Each kind is now held in more
than one test target. An introduced definition:
`macro_definition_env.rs`'s
`a_definers_introduced_state_is_read_and_assigned_from_procedures_compiled_later`.
A scoped keyword: a second row of `splicing-libraries.scm` (a recursive
keyword under `splicing-letrec-syntax` that a generated macro carries into
later forms), `macro_definition_env.rs`'s
`a_splices_private_keywords_are_expanded_from_later_forms`, and
`gc_shared_tests!`'s
`a_generated_macro_keeps_a_splices_keyword_across_its_librarys_redefinition`,
on both backends and under zeal. Every target a program's relinking
reaches is a namespace's record: instrumented over every suite file, the
workspace's tests, chibi's suite and the compat corpus on both backends,
the desugarer asks for a slot's or an import's record by name, a scoped
keyword's entry and an introduced definition's, each in a namespace, and
never for a frame's keyword or a frame's import, which only the core
tests of `Environment::relink_record` build. `relinked-names.scm` gains
four rows, forty-two in all, of which chibi by hand answers thirty-five: a
template's own internal definitions of the private spellings; a template's
`apply` past the program's definition of `apply`; a relinked assignment
beside calls of one binding bound early and late; and a private name for
`call-with-values` or `dynamic-wind`, which the library re-points. The
same four stress counts were re-pinned.

The same PR's plumbing made no relinked link in any program when it
landed, and its tests build each part by hand. Part of it was on every
program's path from the start: the VM compiler reads each link's kind,
and a macro object is allocated with no relinks, which the collector's
arm then loops over. The desugarer makes a relinked link for every mention
an expansion relinks since the switch's first step, and stores a relink
in each generated macro that keeps a relinked identifier since its second
(both below).
The pool's
`a_link_keeps_its_kind_through_the_pool` (an early and a relinked link of
one record are two links, each read from its own entry, and neither kind
shows in what a link prints). `environment.rs`'s `relink_link_tests`, one
case per kind of relink target (`Environment::relink_record`): a
namespace's slot, one record however often it is asked for; an import; a
definition over the import, which the link follows; a name reached through
a host namespace's parent, where the next ask after a host definition
links the host's record and the earlier link is the parent's still; a
frame's import, a fresh record at each ask; a frame's keyword by name, a
snapshot record, and a frame's variable, nothing; a keyword at scopes, in
a namespace's table and in a frame's; the VM's renamed global, `None`
until its `Define` has run and never the bare spelling's; the
tree-walker's scoped entry, the one at exactly the scopes among two runs'
and a plain binding, and an identity nobody holds; and the context's
`relink_link`, `linkable`, `linked_value` and `linked_location`. Each
record is asked `Record::refused_as_a_link` and pinned in a link table,
whose `link_in` refuses a placeholder, a read-through record or the
by-name record in a check build. The macro object's carried relinks:
`trace_sentinels.rs`'s `compiled_macro_fields` gains a carried record in no
slot, reachable only through the object, shown failing with the trace
arm's `relinks` line deleted and again with `CarriedRelink::link` marked
`skip` (since 4g.8 the relinks are the macro's host payload's,
`MacroPayload.relinks`, which the arm traces whole, and the sentinel
reaches the record through it, #1026); `a_macros_relinks_die_with_the_macro` (the record, its cell and
its value are kept while the macro is rooted and swept with it);
`a_macros_relinks_cross_a_context_and_a_collection` (the same edge as a
safe crate stores and reads it: a frame keyword's snapshot and a library's
slot record go in through `Cx::alloc_macro_with_relinks`, and after two
collections with the macro as the only root come back through
`Cx::macro_relinks` with their keys, relinked, each reading what it
held); `link_table.rs`'s `a_check_build_refuses_a_carried_placeholder`,
`a_check_build_refuses_a_carried_read_through_record`,
`a_check_build_refuses_the_carried_by_name_record` and
`a_check_build_refuses_a_carried_early_link`, which CI's controls line
picks up by their prefix, each held to having allocated nothing, wherever
the refused relink stands among the object's; `heap/check.rs`'s
`a_macro_literal_that_is_a_retired_register_panics`, the control of the
literals' check (#718) that the same allocator makes; and
`account.rs`'s `a_carried_relinks_size_is_watched` (48 bytes) and `a_macros_relinks_are_charged_and_counted_live`
(those bytes a relink at allocation, and live with the macro).
The VM: `primitive_calls.rs`'s `a_relinked_callee_has_the_fast_paths_of_an_early_one`
(over one record, an early-bound and a relinked `car` are one operand with
one pinned entry and one inline opcode, and so is `length` with its
`CallPrimitive` and are `call-with-values` and `dynamic-wind` with their
sequences; until #1640 a relinked callee was a call) and
`an_assignment_and_a_call_of_one_record_share_its_entry`. No stress count
moved for them: they are unit tests of crates the stress lane does not run.

The switch's first step makes the desugarer link what relinking renames:
each relinked mention's record goes in a table of the form, and a
reference the table answers is emitted as a link under the spelling its
template wrote, while the alias is still installed beside it.
`hygiene_matrix.rs`'s `the_trace_says_how_a_relinked_reference_ended`
(a read and an assignment end `via=relink` under the written spelling and
no backend resolves them after; one beside a definition its own expansion
produces into a body is settled, and the backend's record follows under
the spelling the definition has) and
`every_relinking_writes_a_record_of_its_target` (a `RELINK` record for a
library's private variable, a definer's introduced state and a splice's
keyword, which is never emitted as a reference; and `record=none` for a
raw frame's own variable, a target with no record that only the frame API
makes, so that a lane read for `record=none` is known to write it).
`vm_callprimitive.rs`'s
`a_relinked_operand_is_printed_as_its_template_wrote_it` (`car@linked`
loaded and called by an ordinary `Call`, `secret@linked` stored and read).
`macro_definition_env.rs`'s
`a_definition_of_a_relinked_spelling_captures_nothing` (a procedure
compiled before a program's definition of the spelling relinking gave a
template's `secret` reads and assigns the library's still; the spelling is
read from what a generated macro carries, never computed) and
`a_relinked_keyword_used_as_a_value_is_named_as_written`.
`host_environments.rs`'s
`code_compiled_before_a_hosts_nearer_definition_keeps_the_record_it_linked`
and core's
`a_visible_scoped_definition_links_its_entry_until_a_slot_is_defined` pin
the two places a linked record departs from a read by name, a name
reached through a host namespace's parent and a name-visible scoped
definition, each of which later gains a nearer binding: no program
without the host API reaches either. The stress counts of
`hygiene_matrix`, `vm_callprimitive`, `macro_definition_env` and
`host_environments` were re-pinned for the tests; the step itself moved
none.

Its second step carries the records across forms: a macro compiled in a
form takes the table's entries for the relinked identifiers among its
literals into its object, and each later expansion of it puts them back
in its form's table before matching. With the alias still installed a
carried identifier the table does not answer is read by name, so the
across-forms tests that existed pass without the step, and these are the
ones that fail without it. `hygiene_matrix.rs`'s
`the_trace_says_how_a_relinked_reference_ended` gains a generated macro
expanded in a later form, whose reference ends `via=relink`.
`vm_callprimitive.rs`'s
`a_generated_macros_carried_reference_is_a_linked_operand`
(`secret@linked` in the later form's code). `macro_definition_env.rs`'s
`a_definition_of_a_carried_spelling_captures_no_later_expansion` (a
program's definition of the spelling a generated macro carries moves no
expansion of it, before or after), `a_generated_definer_run_twice_keeps_two_keywords`
(a carried binder is bound at its scopes in each run, where the second run
redefined the first's keyword; Gauche's answer, and no longer chibi's:
`relinked-names.scm` has the row, the first of that file's rows that
failed before the switch, and the register's note chibi's answer) and
`a_generated_macro_carries_a_relink_of_each_kind` (a namespace's slot, an
introduced definition and a splice's keyword in one macro object, read
back through `Cx::macro_relinks`; a check build refuses a record no link
may name at each of the three). `host_environments.rs`'s
`a_generated_macro_keeps_the_keyword_it_carried_past_a_hosts_nearer_definition`
is the keyword half of the host-namespace pin: a macro generated before
the host's definition expands the global keyword still, and one generated
after it the host's. The same four stress counts and `scheme_suite`'s
were re-pinned.

Its third step gives the two readers that still went by a name the form's
table: the literal matcher, which compares a relinked identifier by the
location of its record's cell, or by one keyword (any one heap object
until #1285) where the two sides are spelled differently or both
relinked, after local bindings and before any name; and the scan of a body
for the names it defines, whose table was empty and read the enclosing form's
beneath it (#889 took the scan out). With the
alias installed the end-to-end literal and scan rows answered through it,
so the step's own tests are unit tests: `matcher/literal.rs`'s
`relinked_tests`, one case for each row of the rule over a hand-made
table (two relinked identifiers by location under one spelling and two,
by one keyword in two cells, and two cells that hold one bytevector or
both hold `0` apart; a relinked identifier against a name at the record's
location, a program's own binding of the spelling and an unbound name, on
either side, for one spelling and for two; a local binding of the
relinked spelling compared first; identifiers the table does not answer
compared as before; and, since #1285, two names neither of which is
relinked, spelled differently, by the same rule), and one of the
desugarer's on the scan's table, which went with the scan. No stress count
moved: they are unit tests of crates the stress lane does not run.

The switch itself: relinking installs no alias and itself interns nothing
(until #887 a relinked identifier that reached a quote was interned as data
under its spelling). The spelling it gives a mention is a function of the
macro's environment, the name and the mention, kept clear of the names
the macro's own templates write, and is bound nowhere; the identifier
means its record in the form's table, and in the relinks of a generated
macro that keeps it. The desugarer's `a_relinked_spelling_is_a_function_of_its_mention_clear_of_what_is_taken`
and `a_spelling_is_taken_by_the_macros_own_names_and_by_the_expansions`
are the function's unit tests. Every test that needs the spelling reads
it and none computes it: until #887 from a quoting macro of the library's,
since then from what a generated macro carries (below).
`expansion/relinked-names.scm` gained six rows, which #887 took out again:
they read the spelling from a quoting macro, and that answers the written
name now. What they said is held by
`macro_definition_env.rs`'s
`a_relinked_spelling_is_no_name_in_the_programs_text` (a spelling the
program writes is unbound; an assignment to it is refused and the library's
variable is what it was; an assignment to a private keyword's is an error
about an undefined name and no longer one about a macro; a form headed by it
is no macro use, #873), by `a_definition_of_a_relinked_spelling_captures_nothing`,
and by `hygiene_matrix.rs`'s literal test, below;
`a_template_that_writes_the_relinked_spelling_unbound_reads_nothing`
writes a template that names its private `secret` beside four hundred
unbound `secret.k` around a spelling it has read, checks from the
library's own spelling that the range met it, and wants the private one to
read 42 and every other to be unbound (it runs alone in a child process:
the numbers come from counters the process shares, and the file's other
tests take thousands between two of its forms); and the three keyword
tests of the first PR are flipped, as it said they would be:
`a_relinked_keyword_leaves_no_alias` (the spelling is nothing `get`
answers and no slot, and the namespace's names and records are as they
were), `a_relinked_keyword_keeps_no_definition_namespace` (a replaced
library whose own keyword an expansion relinked is released, with the
expansion or without) and
`a_relinked_imported_keyword_leaves_nothing_of_the_replaced_library`.
`a_definition_over_an_alias_does_not_capture_the_next_expansion`, which
scanned the namespace for the alias, went; its successor landed with the
first step. `hygiene_matrix.rs`'s
`a_program_identifier_spelled_as_a_relinked_literal_does_not_match`
writes the spelling as a generated macro's argument and as a literal of the
program's own macro, in one namespace, which no oracle's `eval` can stage,
and `every_relinking_writes_a_record_of_its_target`'s raw frame reads its
own `x` now: a mention with no record is left as written, where the alias
read the macro's frame. The holder audit's `relink-variable` row reads
`((old 1) 1 0)`: the code that expanded the macro is what holds the old
library, and nothing does once it is dropped.
`script_running.rs`'s `a_library_cannot_export_a_relinked_spelling`
replaces #846's test: the spelling, read from a run, and `secret.0` to
`secret.15` are each refused as not defined. The stress counts of
`macro_definition_env`, `hygiene_matrix` and `scheme_suite` were
re-pinned for the tests; the switch moved no count of a target whose
tests it left alone.

The rest of the switch's tests pin what it leaves, and rewrite what still
passes under names that say what is tested now. **Nothing is left in a
namespace**: `macro_definition_env.rs`'s
`a_relinked_reference_mints_no_spelling` (after expansions at top level
and in a procedure the spelling given a private variable or keyword is
nothing `get` answers and no slot, and the namespace lists no name that
starts as one would), `a_relinked_expansion_leaves_the_programs_names_alone`
(its names three ways, its placeholders, the binding records and what it
has charged for its tables, before the first expansions and after),
`a_body_leaves_no_relinked_name_behind`, and `host_environments.rs`'s
`a_relinked_expansion_in_a_host_namespace_leaves_the_global_names_alone`.
**Only an identifier of the expansion is the relinked one**:
`only_an_identifier_of_the_expansion_is_the_relinked_one` (a macro of the
program's whose template writes the very spelling, used in the same form
as the library's, reads the program's own or nothing);
`a_template_that_writes_the_relinked_spelling_reads_its_own`, the bound
twins of the range test, with the names shared with the program and with
them private to the library, where relinking must also keep the spellings
of one expansion apart; and the middle-library case of
`a_macro_generated_across_two_libraries_reaches_the_first`, whose middle
library itself defines the spelling the generated macro carries. **The
shapes that pass before and after**: the relinked twins of the four
early-link tests (`a_relinked_reference_reads_the_library_inside_a_frame_binding_of_its_spelling`,
`an_unquoted_relinked_reference_stays_linked`,
`an_unquoted_relinked_reference_in_a_form_settling_rebuilds_stays_linked`,
`a_relinked_link_keeps_the_old_library_binding_across_a_redefinition`);
`a_relinked_reference_beside_a_definition_its_expansion_produces_into_a_body`
(beside a reference, a forward reference, in a `lambda` body, and two
expansions' mentions of one written name of which settling takes back
only its own) and its top-level twin, where settling has nothing to do;
`a_body_reads_the_enclosing_expansions_relinked_keywords`; and
`hygiene_matrix.rs`'s `a_generated_macros_relinked_literal_still_matches`,
`a_relinked_else_is_conds_else` and
`relinked_literals_from_two_libraries_are_one_binding`, each answered the
same by chibi and Gauche. **The code**: `vm_callprimitive.rs`'s
`a_re_pointed_private_binding_is_followed_on_its_fast_path` (#837's own
program: a library's private names for `car` and `call-with-values`,
re-pointed by the library, in place of the test that installed an alias by
hand) and
`a_template_reference_keeps_its_call_path_past_the_programs_definition` (a
relinked `apply` is a `Call`, a relinked `call-with-values` has its
sequence, and calls and an assignment of one binding are one pinned
entry); `vm_link_tables.rs`'s
`a_relinked_store_marks_the_primitive_it_replaces`, in place of the store
through an alias, and `a_store_writes_the_namespace_its_unit_was_linked_in`,
renamed. **Release** (`gc_shared_tests!`, both backends, under zeal too):
`a_redefined_library_is_released` gains #614's `relinkv`, `relinkk` and
`relinkki`, every count flat across 600 redefinitions, `symbols` among
them; the holder audit gains `relink-keyword` and
`relink-keyword-imported` (no holder at either reading),
`generated-macro-private` and `generated-macro-literal` (the generated
macro holds the old library while the program binds it, the second
through its carried relink alone), thirteen rows in all, each taking its
holder in a top-level form of its own;
`a_relinked_procedure_from_a_replaced_library_still_runs` is the relinked
twin of `a_value_from_a_replaced_library_still_runs`; and
`a_replaced_library_s_procedure_reads_a_relinked_private_after_a_collection`
is the test of a store and a read by name through an alias, renamed for
the link it now goes through. `nested_expansions_sharing_a_spelling_do_not_capture_each_other`
is renamed too. Each test that says "before the switch" was run against
the desugarer of the commit before it. The stress counts of
`macro_definition_env`, `hygiene_matrix`, `host_environments`,
`vm_callprimitive`, `gc_vm` and `gc_tree_walker` were re-pinned, the last
two with their minimums, which the release variants moved.

The switch's review added tests for what it found.
`macro_definition_env.rs`'s
`a_definer_run_twice_in_an_expression_keeps_two_bindings`: a library
definer of its private name, run twice in a `when` at top level, keeps
two bindings, `(a b lib-hidden)` on both backends as Gauche answers (chibi
refuses a definition there), and the spelling its runs share is no name.
The switch gives the two runs one spelling,
which the VM bound by name in that position until #884, below the switch,
bound such a definition at its scopes. Two answers the switch moves that
its own list missed are pinned as well. `expansion/relinked-names.scm`
gains a row, "a definer's keyword captures no macro generated
before it": a macro the library's generator made, then a definer of a
keyword spelled as the library's private one run at top level, and the
generated macro expands the library's keyword, `((lib-kc-priv 1) (kc-tag
2) (lib-kc-priv 3))`, where before the switch it expanded the definer's.
That is the second answer the switch moves from chibi's to Gauche's,
beside the generated definer's: chibi by hand answers forty-one of the
fifty rows it then had, the nine it does not recorded in the file's header
and the register's note. `macro_definition_env.rs`'s
`an_expansions_own_definition_reached_before_it_runs_is_not_the_librarys`:
a template's reference to the private name its own expansion defines in a
body, and an assignment to it, run before that definition, leave the
library's binding as it was. The VM reads and writes the body's variable,
`#<unspecified>`, and the tree-walker raises its own undefined-variable
error, as for a body nothing expanded, where before the switch the
tree-walker reached the library's binding by the alias's name, and
assigned it. And `an_ambiguous_relinked_reference_is_named_as_written`
held the rewrite of the ambiguous-reference error's name, which no test
had reached: a program hands a library's generator the spelling the test
read for the library's private `x`, so the generated macro defines that
spelling at its own scopes beside the generator's definition at its own,
and the template's `x` carries both. Since #1447 no reference is ambiguous,
and the test, now
`a_definition_of_a_relinked_spelling_does_not_capture_the_templates_name`,
holds that this `x` is the generator's. The stress count of
`macro_definition_env` was re-pinned for each test; the new row left
`scheme_suite`'s counts as they were.

The switch's mutation stage added tests for the slips of its code that
every test passed in a build, each run failing under its mutation in a
debug and a release `gc-check` build. `macro_definition_env.rs`'s
`a_macro_a_library_makes_is_expanded_in_its_later_forms`: a library runs
another library's generator and expands the macro it made in its own
later forms, which one desugarer desugars one after another (a program's
forms each get a desugarer of their own), so a form that left its table of
relinked identifiers to the next passed every other test in a release
build. `a_body_reads_the_enclosing_expansions_relinked_keywords` now
also defines `when` and `unless` in such a body, and
`a_body_puts_back_a_generated_macros_carried_keywords` does so with a
generated macro's carried definer: a body that cannot expand the private
definer refuses the reads as syntax used as a value, where the defined
names the control had used were bound by the backends whatever the body's
reading saw. `a_generators_written_name_spelled_as_a_relinked_one_reads_nothing`,
alone in a process like the range tests, reaches the second clause of
`relink_spelling`'s `taken`, which the switch's record said no program
reaches: a generator whose template writes the names around the number
of the library that runs it. `a_templates_quote_that_is_its_librarys_own_macro_stays_that_macro`
holds a relinked `quote` head renamed with its scopes;
`a_generated_macro_carries_two_expansions_relinks_of_one_spelling` holds
the carried relinks kept apart by guard as well as spelling; and
`a_splice_an_expansion_wrote_carries_its_keywords_relinks` holds the
relinks a splice's keyword carries into later forms.
`a_relinked_reference_beside_a_definition_its_expansion_produces_into_a_body`
gains two mentions of one written name in one expansion under two
spellings, which settling tells apart by the scopes each carries;
`vm_callprimitive.rs`'s `a_re_pointed_private_binding_is_never_a_fast_path`
gains a generated macro's carried call, which is no fast path; and
`patina-macros`' `a_relinked_identifier_and_a_name_of_its_spelling_match_by_location`
a binding of the spelling that holds the record's object, which the rule
of one held object, for two spellings only, does not match (since #1285
the rule is of one keyword, and the test has a keyword too). The stress
count of `macro_definition_env` was re-pinned, and `vm_callprimitive`'s
count at 16 recorded.

The second PR's last part deletes the alias surface the switch left with
no caller, and the tests of it with it, each with its successor named.
`environment.rs`'s `relink_alias_tests` (one alias per target, per
identity and per mention, the mint skipping a bound name, a placeholder's
or a weak read-through record's, a remembered alias defined over, and a
frame reusing its root's) and `alias_home_tests` (each arm of what a
keyword's alias held) went, with `an_alias_entrys_size_is_watched`:
`relink_link_tests` holds what a relinked mention links, one record
however often asked, a keyword's slot or scoped entry, a parent-reached
keyword, a frame's keyword by a snapshot;
`a_template_that_writes_the_relinked_spelling_reads_its_own` and the
scoreboard's collision row hold the one hazard of a spelling left; and
`macro_definition_env.rs`'s `a_relinked_keyword_leaves_no_alias` and
`a_body_leaves_no_relinked_name_behind` hold that nothing is left.
`a_bare_alias_is_the_introduced_global_it_was_installed_for` went with the
shape it named, which nothing had made since #427. The tests that read a
scoped definition through a scoped alias read it through a relinked
mention's link instead (`an_indexed_spelling_is_found_by_its_exact_readers`,
`a_scoped_relink_reads_writes_and_locates_that_definition`,
`an_identity_the_library_does_not_hold_links_nothing`);
`the_walk_is_gets_walk`, `binding_hit_finds_what_binding_location_locates`,
`no_namespace_read_answers_a_record`, `a_frame_charges_nothing` and
`captured_frame_bytes_is_a_one_parameter_frame` lost their alias
paragraphs, and `gc_edge_tests::environment_edges` its two alias
sentinels; and the tests of the heap's by-name record reach it through
the route that remains, a name-visible scoped definition (`link_table.rs`'s
`link_in_links_the_by_name_record_for_a_visible_scoped_definition_and_makes_no_placeholder`,
`link_record_leaves_a_host_scoped_definition_to_be_read_by_name`, the
parent's arm of
`a_host_links_a_weak_child_over_the_parents_placeholder_and_promotes_it`,
and the VM's
`a_shadowed_primitives_site_reads_a_visible_scoped_operand_by_name`).
The host-alias tails of `read_cold_reads_a_read_through_record_s_parent`
and `assignee_resolves_the_cell_a_store_writes` went with no successor:
after the alias only a visible scoped definition makes a host namespace
read a linked name by name, and `insert_scoped_record` refuses one over a
read-through record in a debug build, so no test builds that shape.
`Environment`'s two fields left behind padding of their size for one
commit, so that rule (d) could read the code's removal apart from the
layout's;
then `environment_size_is_watched` was re-pinned at 184 bytes (224
before) and `captured_frame_bytes_is_a_one_parameter_frame` at 572 (612;
the test went with the estimate at 4f.6a, #991),
`a_namespace_charges_its_tables_as_they_grow_and_gives_them_back` pins a
fresh namespace's charge exactly, and `gc_edge_tests::environment_edges`
builds the struct with neither padding field, shown failing with a traced
field's trace removed. The stress lane's counts stayed as they were but
`scheme_suite`'s without stress, 368 where it was 385: the byte trigger
counts what a tree-walker closure is charged for its frame, which fell
with the frame, and with that estimate alone put back the count is 385
again.

**A template's name used as data (#887).** A relinked identifier that is
data is the name its template wrote, so a quoting macro no longer tells the
spelling relinking gave it, and the tests that need one read it another way.
`common::carried_spelling` reads it from what a generated macro carries
(`Cx::macro_relinks`), and `hygiene_matrix.rs`'s
`a_generated_macro_carries_the_spelling_every_expansion_gives` holds it to
the scope trace's `RELINK` records in a child process; `script_running.rs`'s
`a_library_cannot_export_a_relinked_spelling`, which runs the binary, reads
it from the trace. `expansion/relinked-names.scm` has eleven rows on names
as data in place of the six on the spelling, each of which failed before the
fix on both backends. One more keeps what two of the six staged beside the
spelling, a generated macro's literal in a library that imports another
binding of the name.
`macro_definition_env.rs` holds what the two references answer differently
(`a_templates_name_is_data_past_what_the_references_agree_on`:
a vector literal, the name of a definition that a second library's
expansion introduced, a compound `cond-expand` requirement and a library's
own names for its operators, a template's import set), two fields of a
record that have one spelling, a library's and the program's
(`a_records_fields_are_told_apart_by_identifier_not_by_name`), a
constructor's field that is another identifier than each field
(`a_constructors_field_is_the_one_most_like_it_where_two_have_its_name`,
`a_constructors_field_is_found_by_name_where_no_field_is_that_identifier`),
what `syntax-error` prints
(`a_syntax_error_prints_a_templates_name_as_written`), and that a library
defined again and again leaves no symbol for each definition
(`a_private_name_quoted_by_a_library_defined_again_makes_no_symbol`, with
nothing collected, since a collection lets such symbols go).
`data/record-types.scm` has the shape of two fields of one name that needs
no library, two rows on definitions that were refused before and have to
stay so, and one on what `%record-type-field-index` answers for an index.
`core_syntax_bindings.rs`'s
`a_records_accessor_can_have_a_keywords_name` holds `define-record-type` to a
macro use for each field: a version that defined all fields in one step
passed every other test, and refused a record at top level whose first
field's accessor is named `begin`. It also has a record form that two hundred
steps of expansion lead to: until #889 a body's definitions were looked for
through 64.
`sld_file_loading.rs`'s
`test_scheme_base_does_not_export_an_internal_keyword` keeps
`%identifier-position` out of `(scheme base)`. In a debug
build `Heap::identifier_datum` panics on a relinked identifier asked of it
past the desugarer's table, which the desugarer's
`stripping_a_relinked_identifier_past_its_table_panics` shows, so a new step
that asks it past the table fails in the first test that reaches it. A step
that reads an identifier's name by itself meets no assertion, and needs a
test of what it answers. Each step that asks the table was taken back
alone, and each time a test or a row failed. The stress counts of
`macro_definition_env` and `hygiene_matrix` were re-pinned for the tests.

**A name inside a quote that a template writes (#1394).** Relinking skipped
such a name. `expansion/relinked-names.scm` has ten rows on what it can be
other than data: a pattern variable or the ellipsis of a macro that the
expansion makes, a name that another macro takes out of its quote and reads,
binds, defines, assigns or matches as a literal, what a library's own `quote`
is given, and the name of the variable in a binding `(quote e)`. Each failed
before, on both backends. The file has seventy-seven rows in all, of which
chibi by hand answers sixty-eight. `macro_definition_env.rs`'s
`a_librarys_macro_takes_deep_shared_and_circular_data` holds the walk, which
now enters a quote, to data nested 20,000 deep, shared 40 levels deep and
circular; before, a deep vector literal overflowed the native stack and a
shared one did not end. The stress count of `macro_definition_env` was
re-pinned for that test.

**The order in which a body is read (#889, #1515, #1389).**
`expansion/bodies.scm` is new, with twenty-two rows on what a body defines and
who sees it: a definition under a name of the template, a use above the
definition of its macro, what is expanded where it stands, how a body may end,
and a definition that comes too late. Four of them passed before. chibi
answers twenty-one (`DIVERGENCES.tsv` has the other), Gauche all, and Chez by
hand seventeen, since it refuses the programs of the other five. What the
oracles do not agree about is in Rust: an expression above a definition, which
R7RS has nowhere and Gauche refuses, in `core_syntax_bindings.rs`'s
`a_body_can_have_a_definition_below_an_expression`, beside
`an_expression_means_a_macro_that_its_body_defines_below_it` and
`a_definition_by_a_macro_defined_below_its_use_is_refused`; and a body without
any form in `callability.rs`'s
`a_body_with_no_form_is_rejected_before_the_program_runs`. A form waits until
its body has been read, so it has to keep the file it came from, for which
`include_syntax.rs` has
`a_form_kept_from_an_included_file_includes_relative_to_that_file`. And
`deep_nesting.rs`'s `procedures_defined_in_one_another_run_on_a_small_stack`
holds the walk to growing its stack at a definition: 3,000 procedures, each the
only form of the next, ended the process in a version that grew it at
expressions only.

**A name that a library's macro writes (#1598, #1604).**
`expansion/names-of-another-library.scm` was new, with twenty-one rows: a name that
the library does not bind, which is unbound whatever the program has under it,
and a macro that a library's macro made, which keeps the library's names past
the program's own definitions. Thirteen failed before, the others are controls.
Gauche answers all, and so does chibi with the libraries as files.
`host_environments.rs`'s
`a_name_a_librarys_macro_does_not_bind_is_unbound_in_a_host_namespace` has the
same for a host's namespace, and that a macro of the global program finds there
what the program defines later. `hygiene_matrix.rs`'s
`the_trace_says_how_an_early_bound_reference_ended` has the trace's `nowhere`.

**Where a definition may stand (#855, #885).** In a body and in a library, not
in an expression; in an immutable environment, nowhere. `expansion/bodies.scm`
has six procedures with one in an expression, which chibi refuses as well, and
Gauche and Chez by hand, beside places that only look like one. What the oracles
do not agree about is in Rust: in `core_syntax_bindings.rs`,
`a_definition_in_an_expression_of_a_body_is_refused`,
`a_definition_in_an_expression_of_a_library_is_refused` and
`a_definition_in_an_expression_at_top_level_is_the_programs`, which is Gauche's
answer and not chibi's or Chez's. For immutable environments `stdlib/eval.scm`
has a row on five forms and on what is bound after them, and `scheme_load.rs`
the same for `load`, `test_load_defines_nothing_in_an_immutable_environment`.
`host_environments.rs` has a host's specifiers, through which an `import` is
refused too.

**Every stress run must have collected (#626).** A lane that passes
without collecting has tested nothing, and four have (#5, #164, #200, #201):
the variable that sets the mode did not reach the process, or the program
allocated too little to cross the interval, and neither shows in the output.
`PATINA_GC_COUNT_DIR=<dir>` makes each process write `gc-count.<pid>` there:
one line with the mode its environment selects, the backends it has made and
the collections it has run, rewritten at every collection
(`crates/patina-core/src/heap/gc.rs`), and written with a count of zero as
soon as it makes a collector, so a process that never collects says so. Both
stress lanes require a record from every run, under the run's interval, with
at least the pinned minimum: half the count measured when it was pinned,
or, for a per-PR target whose zeal halves keep its count without stress
above that half, midway between its counts without stress and at its
interval (`gc_tree_walker` since #838), which is deterministic for a
program at an interval, never below 1, and above what the run makes without
stress. The nightly lane also requires the
record to name its job's backend and no other: a tree-walker job that ran the
VM would pass nearly every row, since the two backends' tallies differ only
in `time`. Two per-PR targets, `library_loading` and `macro_definition_env`,
do nearly all their work inside library loads. A load deferred collection for
as long as its unevaluated body existed, and `library_loading`'s minimum was
near zero, until #677 rooted a load by its registry entry; since then both
collect inside their loads, and with `rooted_loading` they are what catches a
root the loading entries miss.

**What each collection cost (#648).** `PATINA_GC_LOG=<path>` writes one CSV
line per collection, for every heap in the process, under a header naming
the columns: `heap` (the heap's number in the process), `number` (its
collection count), `start_us` (since the process's first heap), `reason`
(`bytes`, `stress`, `zeal`, `descriptors`, `limit`, `posted`, `call`, `idle`;
`docs/GC_DESIGN.md` §6.2), `pause_us` and its phases `roots_us`, `mark_us`, `weak_us`,
`sweep_us` (classification of the finalizable objects
included) and `after_us` (the drain of the finalizers and the backend's
work after it, #785; each rounded down, so their sum is
within 5 µs below the pause; a `prune_us` column, the VM's weak
continuation tables' prune, went with the tables in 4e.5, #945), `wait_us` and `wait_bytes` (from the
collection being posted to its start; zero at a call), `allocated_bytes`
(since the collection before), `live_bytes`, `freed_bytes`,
`external_bytes` (without the tree-walker's captured frames, which
`(gc-stats)`'s `external-bytes` holds since 5c.11, #1055), and
`live_objects`, of every kind (eight columns by the arenas' groups until
5e.3, #1057, and a `freed_objects` until 5e.4, when allocations stopped being
counted), then what the collection did in its pause, in counts
(`docs/GC_DESIGN.md` §6.2; 5e.5): `marked_bytes`, `root_words` and
`pause_blocks`. `(gc-stats)`
reports the pause and MMU figures, K16's two high-water marks with their
sites, and the process's `resident-bytes` and `cpu-us`.
`crates/patina-repl/tests/gc_log.rs` pins the log and the keys on both
backends, and `heap::gc::tests::deferral_windows_and_waits_report_their_guard`
the sites.

**The collection at a wait** (5e.6, #1057; `docs/GC_DESIGN.md` §6) comes only
where standard input is a pipe or a terminal with nothing to read, or at a
session's prompt, so `crates/patina-repl/tests/idle_collection.rs` and
`terminal_session.rs` run the binary and write a read's input once the log
shows an `idle` line. Or it comes where the program or its host says that it
waits: `(notify-idle)`, in the same file, and `Interpreter::notify_idle`, in
`crates/patina-tests/tests/host_calls.rs`. `PATINA_DETERMINISTIC=1` turns the reads' off, for a
run whose collections must not depend on when its input arrives. The lanes
need none: they give a program a file or nothing for its input, neither of
which waits. The scripts that sort collections by reason count `idle` as
`call`, not as paced.

**The steady-state lane (#652).** `scripts/run_steady_state.py` runs the rows
of `crates/patina-tests/bench_programs/gc/steady/`, each a program that repeats
one cycle 4N times through `driver.scm`, which reads the heap at N, 2N, 3N
and 4N: at N and 4N after two `(gc)` calls, which collect at their call, and
5,000 steps in which the heap gives back what the second found empty again
(`steady-settle`; 5e.5, #1057), so the readings are deterministic. Every row runs three times on each backend,
under a heap limit of 4 GiB (`--heap-max`, 5e.7; `--cap` sets another) and a
watchdog of the same resident size, for what the limit does not count,
and is held to the clauses it declares (`PRD/GC_PRD.md` §17.1): **SS1**,
L(4N) − L(N) ≤ 3N·8 B + 64 KiB, which also sets the smallest leak per cycle
the row can see; **SS2**, footprint (`committed-bytes` plus `external-bytes`)
≤ F(L) at both readings, with at least two paced collections in each of
[N, 2N) and [3N, 4N), or the clause is vacuous and fails, and with
`sparse-bytes` added to F(L) on a row whose peak leaves survivors
(`Row.sparse`, `peak-then-sparse`); **SS3** (5e.5, #1057), what a collection
does in its pause: each of the log's `marked_bytes`, `root_words` and
`pause_blocks` at most twice in the second half what it was in the first, or
under a floor of its own (64 KiB, 1,024 words, 64 blocks), the halves being
the paced collections of the same two segments, two at least in each. A
program that drops a peak between them, as `pause-after-peak` does, collects
once at the drop, and the second half starts with that collection. Where no
slice of the sweep runs after a collection, that row fails on both backends
(2,936 blocks on the VM and 5,854 on the tree-walker, against 0), and
`peak-then-drop`, whose peak is before both halves, does not. **SS4**, mutator CPU
per cycle (`cpu-us` less `pause-total-us`) over [3N, 4N) ≤ 1.5× that over
[N, 2N), each segment the minimum of the three runs; **SS5**, each per-owner
count of `(gc-stats)` at 4N within max(16, 5%) of N, one clause per key:
`SS5:symbols` and `SS5:ports` since #832, `SS5:namespaces`, `SS5:cells`
and `SS5:binding-records` since #834, `SS5:code-units`, the VM's loaded
code units, which the tree-walker reads as 0, since #836's second PR, ahead
of 4b.9's link tables so that the PRs that build them hold it, and
`SS5:scope-sets`, the sets the heap's scope-set table holds, since #788,
and `SS5:documents`, the slots of the heap's document tables, since #791.
The runner's `PER_OWNER_KEYS` and
`driver.scm`'s `steady-per-owner-keys` are that list, a test keeps them equal,
and a key joins both in the PR that adds it to `(gc-stats)`. A row that
drops a peak also requires L below a
ceiling (`peak`), and the class-D row `eval-fresh-names` holds its cost per
fresh name to 1.2× the pinned bytes (`D`). A row whose SS1 is red for
retention a sub-stage can move gets a **pin**, its cost per cycle,
(L(4N) − L(N))/3N, as the PR that pins it measured it on each backend, held
to 1.05× (`pin`, beside SS1; K17, and the owner's ruling R9 on #782):
`hidden-define`'s from its re-baseline, 225 bytes on the VM and 97 on the
tree-walker since #833, re-pinned by the owner at 257 and 129 for the
binding records' 32 bytes a cycle (#834, its question 2); the
tree-walker's, raised to 151 on 2026-12-04 for the host-payload slab's
capacity stepping inside the window (#1009), set back to 129 the same day
once #1015's slab, which after two `(gc)`s keeps at most twice its span,
read 119.16; and both raised by the owner to 289 and 144 on 2026-12-22,
since 5c.8 made the record and the cell 32 bytes each (#1055), until 5c.9
reclaimed introduced definitions the same day and promoted its SS1,
`SS5:cells` and `SS5:binding-records`: its records and cells read level;
`unbound-ref` had one from #836 (R9), 84.35 bytes on the tree-walker and
101.55 on the VM, until 5c.6 made the symbol table weak (#1055) and
promoted its SS1, with `sym-churn`'s: both read 0 bytes a cycle. No mark may name a
pin, so a cost past it fails the lane until the owner raises it, and a
pinned row that reaches the resident-size cap fails too. A pin holds at the
row's own N only, and is not held under `--scale`: a namespace charges its
buffers at capacity, which steps with N.
A row may also hold a key of `(gc-stats)` to a **bound** (`bound:<key>`,
#910): its program reads the key with the driver's `steady-bound-reading`,
after two `(gc)`s at the point the bound is to hold, and every run's reading
must lie between the two values the row gives for the backend. No mark may
name a bound, which is a gate, and a row whose program did not make the
reading fails. `stack-returned` is the row with bounds, and row 4d's gate
(`PRD/GC_PRD.md` §19, and §17.4's limits row): a 10 M-frame recursion on
the VM under the default cap, 0.96 GB of register stack, and 1 M frames on
the tree-walker, which a row's arguments may now give per backend. After
it returns and two `(gc)`s, `committed-stack-bytes` reads at most 1 MiB,
and above 0 on the VM, so that a key no longer published does not pass for
a stack given back (#909); and `stack-limit` reads the default cap, between
what the recursion needs and its 8 GiB ceiling. Both read 0 on the
tree-walker. Its SS2 was red on the VM for #616, as `deep-then-steady`'s
was, at the same reading, until 5c.4 promoted both (below). Three runs take
1.8 s on the VM and 6.2 s on the tree-walker here (2026-11-25, before the
VM's N rose), at 1,308 and 924 MiB of peak resident size.
`peak-then-idle` (5e.6, #1057) drops its peak and says that it waits, and
declares `idle`: in every run one `(notify-idle)`, with no `(gc)` before the
reading, takes a footprint that was over F(L) + `sparse-bytes` to within it,
by one collection. It is a gate as a bound is, and a run that was within it
before shows nothing and fails.
A row runs on both backends unless its `backends` says otherwise: the one
that does is `nested-churn` (#948, row 4e's gate), the driver run in the
body of a library a program loads through `environment`, one 16-element
vector a cycle, on the VM only, where the load runs with the driver its
load stub's `LoadLibraryAtCall` lends; the tree-walker's load at a call
stays deferred for good by the owner's ruling (#977's Q3), which is no
defect a red mark could name a fixer for, and the GBS probe `nested-churn`
holds it instead. Its N, pins, bounds and marks name only its backends.
The REPL rows declare SS1, SS4 and SS5,
since their growth shows in L and the counts; the server and churn rows declare
SS2 and SS3 as well. A clause a row fails today is marked red in the runner's table
with the issue or stage that fixes it, of which none is left since 5e.5
(#1057), and is reported, not failed; a red clause that passes is called out for
promotion. A mark names one clause, or one clause on one backend
(`SS1/vm`), and SS5's by its key (`SS5:symbols`), so that it silences no
other key: the runner refuses a bare `SS5`, or a mark naming no clause the
row declares. (#611's four rows, `macro-eval-guard` and the three
`guard-stream` rows, were promoted when it was fixed; the tree-walker's
`peak` clauses in `peak-then-drop` and `peak-then-sparse` when #681 fixed
#655, and their SS2 clauses, with `pause-after-peak`'s, once a dropped peak's
blocks went back to the system (#616; 5e.5, #1057); and
`hidden-define`'s SS4 on both backends when #613's index made its time per
expansion flat. Its SS1 is stage 5c's on both backends: red on the VM since
the lane began, and on the tree-walker since #833 counted the retention it
already had, a re-baseline under its pins; so are its `SS5:cells` and
`SS5:binding-records`, which grow one a cycle on both backends since #834
counted each expansion's record and cell, a re-baseline under R1 on #782.
The VM's SS2 of `steady-alloc`, `deep-then-steady` and `stack-returned`,
red for #616, passed once 5c.4 (#1055) moved closures out of the object
arena, whose high-water held them; it was promoted in that PR, with the VM's
N of the server rows raised so that each segment still holds four paced
collections: a closure is charged less in the blocks, and at the old N the
peak and deep rows held one.
`library-stream`'s SS1, red for #614 until #834 released it, an importer
holding the library's cell and not its namespace, was promoted by #838, its
pin with it: a green SS1 holds the row at its bound per cycle, which the
pin's 1.05× equalled at its N.) Every run is
watched: a timeout, a non-zero exit or a missing reading fails the row,
whatever its marks, and the resident-size cap fails it too, except on a row
with a clause marked red on that backend, where a cap hit is reported red,
unless the row's pin is held at that N. A
reading is missing when the driver did not print it, or when a key one of the
row's clauses reads, a per-owner key among them, reads `none`, which the
driver prints for a key `(gc-stats)` lacks or one that answers `#f`. The rows marked `pr` run in
CI's R7RS Compliance job (`--quick`, 46 s here for both backends,
2026-11-11); the
whole lane runs nightly (`nightly.yml`, about 5 minutes here). `env-lambda`
is among them since #836's linking at load, 0.7 s a backend: a unit's link
table holds its namespace, and when L counted the namespaces a collection's
code release drops, each collection of this row came about 1.76 times
further off than the one before, so its SS2 went vacuous on the VM (one
paced collection in a segment) while its resident size grew with the run
(`docs/GC_DESIGN.md` §6.2). An interval that grows so leaves at most one
collection in [3N, 4N) at any N, so the row's N is chosen for its margin
on a build that paces right: at 1,000 each segment holds four paced
collections on each backend, where SS2 takes two, and a cycle must
allocate under half of today's before the clause goes vacuous for that
reason. At 500 a segment held two, and N = 450 failed with the defect's own
message on the fixed build. `const-lambda`, nightly, holds the lag that
settle did not reach: until #942 a dead unit's constants were roots for
one more collection, so L counted a vector its cycle's code quotes, the
VM's collections came nearly twice as far apart each time, and its SS2 was
red there for #866. Since #942 a unit's constants are its descriptors',
and the row holds SS2 on both backends, promoted in #942's PR.
Peak RSS is
printed beside each row as a signal, never a gate. The lane does not yet have
`interp-churn` (an interpreter made and dropped per cycle, #604's shape),
which stage 2's teardown work adds, nor the thread rows of stage 9.
`scripts/tests/test_steady_state.py` checks the runner's arithmetic, and
`hygiene_matrix.rs`'s `an_introduced_definition_only_templates_reach_survives`
is the `def-getter` shape the reclaiming of macro-introduced definitions
(5c.9, #1055) must keep: 7 on both backends, as on chibi and Gauche. Its
`_a_collection` twin runs a `(gc)` between the forms, as chibi and Gauche
answer 7 with their own collection calls (#834). Beside them,
`an_introduced_definitions_record_carries_its_identity_and_scope` holds each
introduced definition's binding record (#834) to the scope trace
(`PATINA_SCOPE_TRACE`), on both backends, each shape in a child process: its
identity is the one the definition was bound at, and its scope that
identity's largest, the expansion's that introduced it, in six shapes, among
them a generated macro's, where the largest scope and the smallest differ.
Five more hold what a collection drops of them (5c.9, #1055) and the
live-scope report (`Heap::scope_is_carried`, #789; `docs/GC_DESIGN.md`
§9.10), on both backends, each reading the definitions a namespace holds
(`Environment::introduced_records`) after a `(gc)`:
`an_introduced_definitions_scope_is_carried_while_its_templates_live` (the
`def-getter` shape's there while its getter and setter live, and gone once
both are rebound and collected), the closest shape to a scope that only a
compiled template holds (`(user 42)`, through `(srfi 188)`'s
`splicing-let-syntax`), `tree_walker_code_keeps_the_definition_it_reaches`
(both macros rebound, a procedure that reads the definition kept: it is
there, `(peek)` answers 7, and it goes with the procedure),
`the_three_cases_of_relinked_definitions_are_released` (#837's three, a
collection after each redefinition), and
`a_definition_run_again_after_a_collection_is_the_binding_its_code_reads` (a
form's `define` run twice through a continuation, a collection between).
The rule's own cases, each holder in either order, a chain, and what is given
back, are unit tests of `patina-core/src/introduced.rs`.

**The soak (#1053, 5a.13).** `scripts/run_soak.py` is `PRD/GC_PRD.md`
§17.4's soak: an hour of the REPL (`patina -i`) reading rounds of top-level
forms from its standard input, on each backend. A round mixes the shapes
the steady-state lane holds green one row at a time: a procedure, a record
type and every tenth round a library defined again (and the library
imported), an `eval`'d lambda, `guard`, an escape through `dynamic-wind`,
`parameterize`, a string port, a bignum, a bytevector, an SRFI 69 table and
a weak SRFI 125 one, an ephemeron, a macro use, and 2,000 strings built and
dropped, which pace the collections. It names no fresh symbol or unbound
variable, `sym-churn`'s and `unbound-ref`'s shapes, red until 5c.6; since
5c.9 a round also expands a macro that introduces a top-level definition,
`hidden-define`'s. `PATINA_GC_LOG` gives L (`live_bytes` plus `external_bytes`)
after every collection, each a major, since the collector is whole-heap.
The first quarter of the run is warm-up. Over the rest the runner takes
the Theil–Sen slope of L against the major's number, and fails when the
growth it gives over the tested majors passes max(1 MiB, 5% of the median
L). It also fails on a non-zero exit, an `Error:` line, the resident-size
cap (2 GiB), a REPL that stops reading, or fewer than 50 tested majors. It
reports the resident size where the window starts and at its end, without
gating it, and the smallest leak a round that the window can see.
`--plant BYTES` keeps a string of that many characters each round, a leak
of known size: at 64 bytes a one-minute run fails on both backends (VM
L 3.0 → 10.2 MiB over 787 majors, tree-walker 2.6 → 4.7 MiB over 456;
2026-12-17), where without it both read flat. The first hour here (2026-12-17, an
Apple M1 Max) passed on both backends: on the VM 1,924,534 rounds and
85,535 majors, L between 1,413 and 1,524 KiB over the window, slope 0 B a
major (the median of the window's last quarter 22 KiB above its first's,
2% of the tolerance), so that a leak of 0.7 B a round would show; on the
tree-walker 602,398 rounds and 36,145 majors, L at 1,904–1,905 KiB, slope
0, a floor of 2.3 B a round. Resident size stayed at 22–29 MiB on both.
`nightly.yml` runs it as one job per backend, ten minutes on a pull request
that changes the lane; `scripts/tests/test_soak.py` holds its arithmetic.

**GC benchmarks (#649).** `scripts/run_gc_benchmarks.sh` (the `gc` mode of
`scripts/benchmarks.py`, in `scripts/gc_bench.py`) runs the workloads of
`crates/patina-tests/bench_programs/gc/gbs.json`, the measurements each GC
stage is judged by (`PRD/GC_PRD.md` §16). The sets:

- **gbs**, the GC benchmark set, 20 workloads: nboyer, deriv, gcbench,
  destruc, quicksort, gcold, mperm, queue3, fibfp, mbrot, nucleic, ctak,
  fibc, generator, deeprec, libload, hashtable0, eqtable, dynamic and
  earley. Each runs 1.0–4.7 s on the VM here.
- **probes**: continuations at depth (`samedepth1000`, `escape1000`,
  `pingpong1000`, `ctakdeep`, `abort100`, `retained-continuations`, and
  from #941 `reenter1000`, `compose100` and `capture-extents1000`), deep
  stacks (`deep-unwind`, `deep-descent`, a 10 M-deep recursion),
  fragmentation, small heaps, ports, `parameterize`, the two loops that must
  poll every iteration under stress, #606's 500 large vectors, promises in
  bulk (`promises`, #1043), exact integers past the fixnums and ratnums
  (`bignums`, 5d.4 on #1056), records and multiple values (`records`,
  5d.5), #609's
  ephemeron chain in both orders, and `many-heaps`, 300 interpreters in one
  process (the `many_heaps` example of `patina-interpreter`). And
  `libload-point-c`, on both backends: libload's libraries imported inside a
  top-level `begin`, a load met inside a form, which defers its collection
  to the form's end (point C, #658). It is the load decision 9 on #782
  holds GC stage 4c's memory gate to (the owner's ruling of 2026-11-26: at
  most 300 MiB on the VM at #793), at about 524 MiB of
  footprint on the VM and 916 MiB on the tree-walker before 4c, in one deferral
  window of 275.5 MiB and 617.7 MiB (#787). It checks its own premise under
  the default trigger, one collection and a window of at least 200 MiB, and
  fails once the load stops deferring, so a change to loading shows as a
  failure, not a smaller number. A PR that shrinks the window while the load
  still defers re-pins that floor, as 5c.10 did from 250 MiB (#1055: the
  VM's window went from 325 MiB to 229 as the load's objects got smaller).
  And `nested-churn`, on both backends
  (#948, row 4e's gate in `PRD/GC_PRD.md` §19, K16): a library body that
  allocates 2 M 16-element vectors, loaded through `environment` from the
  workload's own library directory (`libraries` in `gbs.json`, searched
  with `-A` before the program, since a GBS run is isolated). On the VM the
  load runs with the driver its load stub's `LoadLibraryAtCall` lends, and
  the probe holds its premise, at least 10 collections and a window under
  K16's 64 MiB (36 and 178 KiB at 4e.8b, peak footprint 15 MB, where the
  base read 1 collection, a 304 MB window and 313 MB); on the tree-walker,
  whose load at a call stays deferred for good (the owner's ruling of
  2026-12-01 on #977's Q3), one collection and a window of 250 MiB or more.
  Both premises are checked as `libload-point-c`'s are, so a `--base` run
  against a base before 4e.8b reports `nested-churn` failed on the VM
  rather than comparing it, and a census of it runs under the default
  trigger only (`run_gc_census.sh --workload nested-churn --config
  default`): the premises are the default trigger's, and under
  `PATINA_GC_STRESS` the program collects before the load too, so the
  tree-walker's count of one fails (as `libload-point-c`'s does, #799).
- **barrier**: the six barrier programs.
- **io**: #642's workloads, and two probes of the current-port fallback
  (decision 6 on #782): `display-fallback`, `display`, `write-char` and
  `write` with no port argument under a `parameterize` of the current
  output port, and `parameterize-port`, `parameterize` over
  `current-output-port` around a one-character write.
- **load**: #644's workloads, among them a generated program of 2,500
  definitions.
- **tw**: a tree-walker subset. Five of its rows are 4f's (#986), for
  what the tree-walker's frames, closures and captures cost, the shapes
  4f's host payloads and exact frame charging were measured on (ruling 6
  on #782):
  - `tw-let-dense`: three nested `let`s per loop iteration;
  - `tw-closures`: two closures over one frame per iteration, the latest
    64 pairs kept alive;
  - `tw-captures`: `call/cc` captures at the bottom of a 10,000-deep
    recursion with a `let` per level, the latest 64 kept;
  - `tw-deep-let`: a 400,000-deep recursion with a `let` per level, whose
    collections each marked the whole chain so far, so its pause grew with
    the square of the depth until 4f.6 counted captured frames in L;
  - `tw-deep-closures`: a 100,000-deep recursion with a closure per level
    held on the stack, then 5 million short-lived vectors at the bottom.
- **twins**: the fixnum twins of the three float kernels, for K6 (#1058).
  fibfp's is Larceny's `fib`. `mbrot-twin` and `nucleic-twin` are the
  kernels themselves in fixed point: the harness writes each flonum constant
  as the fixnum nearest 2^20 times it, and points each call of `*`, `/`,
  `sqrt` and the like at `shims/fixed-point.scm`. They take the kernels'
  path: `mbrot-twin` allocates what `mbrot` does besides flonums to 0.04%,
  and `nucleic-twin` makes `nucleic`'s vectors but for two. Neither says what
  a kernel would cost with free flonums: each multiplication has a `quotient`
  beside it, an ordinary primitive call. `nucleic-twin` still makes 1.2 M
  flonums, where `nucleic` makes 13.9 M, in its sines, cosines and
  arctangents.
- **micro**: four loops of about 0.5 s each, run only when named with
  `--set micro`, for 4e.2's descriptor spike (#942):
  - `call-self`: self calls;
  - `call-pingpong`: calls between two procedures, so every call and
    return switches code;
  - `loadconst`: eight constants loaded per call;
  - `makeclosure`: closure creation.
- **large-live**: 10 and 20 million objects live, run only with
  `--large-live`.
- **r7rs**: 36 of Larceny's R7RS benchmark programs, run only when named
  with `--set r7rs`. They are the programs of the study behind
  `PRD/JIT_PRD.md` that have a figure under "Inlined" in its
  `measurements.md` §6, and the gates of that plan's stages are their
  geometric mean in cycles on the VM (#1403). Twelve are workloads of other
  sets too, with one input for both. The other 24 have counts that took about
  a second each on `main` at `41a4a38f`, so a round of all 36 takes about a
  minute a side; they get shorter as the VM gets faster.

`tak`, Larceny's `tak` at count 500 on 18, 12, 6, is in `r7rs` alone: it is the
global-path workload of at least 1 s that row 4b's gate names (#836),
1.24–1.34 s wall on the VM here in single runs (2026-11-07; #836 measured
1.07–1.09 s), run with `--workload tak`, by the owner's ruling of
2026-11-08 on #836's question 1: in no set through stage 4b, and it never
joined `gbs`. Names
given with `--workload` replace the sets, silently: `--set gbs --workload
tak` runs only `tak`. So a gate that names it runs two A/Bs, the sets and
then `--workload tak`.

The Larceny-derived workloads are LGPL and are not vendored. They run from
the checkout that `run_larceny_tests.sh` uses (`LARCENY_DIR`, by default
`~/Project/reference/larceny`). Without it they are reported as `SKIPPED`
and the run completes. Their inputs are kept in `gbs.json` as a replacement
count or as a Patina-authored input, never as copied input files. Larceny's
GC programs run behind `shims/larceny-gc-prefix.scm`.

A probe reads its arguments once, before its loop (#802). `(command-line)`
makes a new list of new strings at every call, the program's path among
them (#593), so a loop that calls it also measures the path the run starts
from. Four probes read their count in their loop test, and spent 16–54% of
their instructions there. Against one pair of builds, `string-ports` read
anywhere from −0.21% to +0.85% as the run's directory grew by up to 32
characters.

Every program ends with an epilogue of two `(gc)` calls and a reading of
`(gc-stats)`. Each run records:

- wall and user time, instructions retired, cycles, peak RSS, peak footprint
  and page reclaims, from `/usr/bin/time -l` on macOS, or `/usr/bin/time -v`
  and `perf stat` on Linux. Where `perf_event_paranoid` stops perf from
  counting, as on GitHub's Ubuntu runners, instructions and cycles are not
  recorded, and the run says so;
- from #648's `PATINA_GC_LOG`: the collections, the paced ones, the maximum
  and total pause, the mean and maximum mark time, and the MMU at 1–100 ms
  windows over the run's own pauses. The epilogue's collections are left
  out, and the first of them is reported alone (a `(gc)` right after the
  program);
- after the epilogue: live, committed and resident bytes.

Run alone, each workload gets medians with bootstrap 95% intervals. With
`--base REV` (a revision, built in a worktree under
`target/benchmark-runs/worktrees/` that is removed afterwards unless
`--keep-base`) or `--base DIR` (a checkout), every round runs base, branch,
base. Each side's binary runs over its own `lib/`, and a run whose sides
print different answers fails. Each side runs from a copy, staged with its
`lib/`, its examples and its workspace manifest under the run's scratch
directory, at roots of the same depth and length, removed when the run ends.
A binary's startup walks its root's path in every library lookup. Run from
its worktree, four components deeper than the checkout, a base of the same
sources counted `startup` 1.1% and `libload3` 0.3% more instructions (#763). A ratio is the branch over the mean of its
round's two base runs, taken as a geomean over rounds, with a bootstrap 95%
interval per workload and on the geomean over workloads. A difference under
2% is judged in instructions or cycles, never in wall time. Each round draws
the environment's size at random, the same for all its runs (#653): the
VM's cycles depend on where the stack lands. Ten rounds is the default.
The whole default set, 78 measurements, takes about 2 minutes a round on
one build here; a comparison takes three times that.

A workload can name the program as it was written before a feature it
uses, so that a binary older than the feature stays measurable (the
owner's ruling on #1029, Q1 (i)). Its `before` entry in `gbs.json` names
the feature and that program (`source`); in `targets.json` it names the
feature, the earlier probe (`probe`) and, where the twin uses the feature
too, the earlier twin (`twin`). Each
side's binary is asked once whether it has the feature, by running
`features/<feature>.scm`, which prints `yes` or `no`; a side without it
runs the earlier program. A check that fails or prints anything else fails
the workload. The choice follows the binary, not the side, so a `--base`
run against a build after the change gives both sides the current text.
The report's `earlier_programs` and an `EARLIER PROGRAM` line name each
workload that a side ran the earlier program of. Today `abort100` and
`compose100` have one, for the prompt handler that receives the abort's
values alone (#1029): the archived stage-4 exit build predates it, and so
did the targets basis until 2026-12-27. Both probes now capture with
`call-with-composable-continuation` and carry the continuation out with the
abort, the work the earlier abort did itself, so a side does the same work
in either spelling; `compose100`'s twin captures once as its probe does, so
it has an earlier program too. A `before` entry and its program are deleted once
no compared binary predates the feature, for example when the targets
basis is taken again at or after the change.

A run inherits the caller's environment without `PATINA_*` and without
macOS's allocator settings, every variable named `Malloc…` (#862); the
comparison, Criterion, census and steady-state runners drop the same. The
Claude desktop app starts its sessions with `MallocNanoZone=0`, which on
macOS 27.2 turns off the system allocator's per-thread cache. Measured
2026-11-17, the tree-walker's workloads then count 7.5–9.8% more
instructions (`tw-port-churn` 1%), and each run of a binary lands on one of
several counts up to 1.3% apart, how often on each changing with the
binary's code signature: copies of one build that differ in nothing else
read a workload up to 0.7% apart. The harness's readings recorded before
that date for #837's stack (#875, #878, #881), its baseline at 791b7c5a
among them, were taken under the variable, and none is comparable with a
reading taken since.

**A PR that changes marking, the collector or what lives in the heap runs
the `probes` set in its A/B** (the owner's ruling of 2026-11-26 on #782's
Q-4b-2). A cost paid once per collection shows only where a program collects
often for little work, and those programs are in `probes`: #850 made every
collection mark each live binding's record and cell, 116,000 instructions
for the standard libraries, and `vectors-500`, `io-string` and `ctakdeep`
rose 1.3–3.7% (#895), which the A/Bs of 4b's PRs did not see, since they
ran `gbs`, `twins`, `load` and `tw`. With no `--set` the harness runs every
set but `r7rs`, `micro` and `large-live`, `probes` among them.

```bash
./scripts/run_gc_benchmarks.sh --rounds 3                    # this build, every set
./scripts/run_gc_benchmarks.sh --base main --set gbs         # main/branch/main
./scripts/run_gc_benchmarks.sh --workload queue3 --workload libload --rounds 5
./scripts/run_gc_benchmarks.sh --base main --workload tak    # row 4b's tak, apart from the sets
./scripts/run_gc_benchmarks.sh --base main --set r7rs        # a gate of the JIT plan's stages
```

The report goes to `target/benchmark-runs/<stamp>/report.json`, with every
run's metrics and its pad. A run in which any workload failed writes
`failed-report.json` instead and exits non-zero. The mode's own tests are
in `scripts/tests/test_benchmarks.py`. It does not yet have
`blocked-threads` (stage 9).

**Capture targets (#941).** `scripts/run_gc_benchmarks.sh targets` (the
`targets` mode, in `scripts/gc_targets.py`) holds GC stage 4e's capture
probes to the targets the owner ruled on #782 (ruling 5, 2026-11-28),
which guard against regression and are not improvement targets.
`crates/patina-tests/bench_programs/gc/targets.json` names twelve probes:
the seven continuation probes of the `probes` set, `reenter1000`,
`compose100` and `capture-extents1000`, and Patina-written copies of
`ctak` and `fibc`. Each has a twin under `targets/`, the same program with
every capture replaced by a call that captures nothing, and is judged per
operation: (probe − twin) / ops, where ops counts its captures, re-entries
or applications. Its basis is `main` at `cc139023`, the merge of the
interpreter's last stage (V4, #1425), taken on the owner's word of 2026-12-27
and kept in the file. Until then it was `main` at 4e.1's merge, before stack D,
against which that merge took 35% fewer instructions per op (the probes'
geomean). A twin must charge
what its probe charges once, since the figure divides that by ops too:
`reenter1000`'s twin had a named `let` that its probe lacks, whose expansion
read as −17 B per re-entry, and lost it on 2026-12-23, when that probe's basis
was taken again from the same revision (#1188). And a twin must cost less
than its probe: `poll-callcc`'s looped once an op, and since 5d.5 a re-entry
costs less than that call, which left a figure below zero. It has ten ops to
a turn of its loop since 2026-12-24, and its basis was taken again, on the
owner's word (#1213).

- Each round runs every probe and its twin back to back on each side,
  base, branch, base, under one environment size, probe first in even
  rounds and twin first in odd ones. Then the retention probe and its twin
  run once more on each side, ending with two `(gc)`s.
- The other runs end with an epilogue that reads `bytes-allocated` and
  forces no collection. The `gc` mode's two `(gc)`s would charge a probe
  for tracing what it keeps and its twin does not: +4.9% on
  `retained-continuations` (measured 2026-11-28).
- The base side is the revision the basis names, built once per SDK into
  `target/benchmark-runs/basis/<sha>-<sdk>/` and run from there.
  `--base REV` compares against another revision instead, for attribution
  (4e's second ratio, against the commit before stack K). Its ratios are
  reported, not judged.

Judged, where the run and the basis are on the machine the file names; the
instruction ratios also need ten rounds and a base that is the basis, and
a basis is taken only that way:

- **Instructions per op:** a probe fails when the 95% interval of its
  ratio, branch over the mean of its round's two base runs, lies wholly
  above 1.02. The probes' geomean, taken per round, fails when its interval
  lies wholly above 1.01. A probe whose figure is not positive has no ratio:
  it fails, the geomean leaves it out, and the others are judged (#1213).
  A figure can rise though the program is no slower, where the twin gained
  more: `abort100`'s did with the interpreter's new loop (#1422), which took
  34% of the probe's instructions and 50% of the twin's, whose returns through
  the frames the probe cuts are cheaper now. The owner accepted that, and the
  basis of all twelve was taken again once the interpreter was done.
- **Charged bytes per op:** identical in every run, and never above the
  basis, to 0.1 B, the file's `resolution`: a probe's charge moves by tens of
  bytes between runs of one binary, under 0.01 B per op (measured
  2026-11-29). `patina-vm`'s `capture_charge_tests` pins the charge to the
  byte: since 5d.6 (#1056) the continuation's object, a header and 8 bytes a
  word (its eight-word head, a full one's re-entry boundary ids and the words
  of the stack it copied), rounded up to a granule of 16, + the extent
  objects' charge. Since 4e.5 (#945) a capture is one object, 56 B less than
  the snapshot in a side table behind a ref object that 4e.4 charged.
- **Retention:** `retained-continuations`' live bytes per kept capture,
  probe less twin, never above the basis by more than 1 B, which is above
  what it moves by between runs.
- **Footprint:** no run's peak past twice the basis's highest run. A probe's
  footprint steps by about 12 MiB between runs of one binary (measured
  2026-11-28), so it is reported as every run's value with its count of
  modes. Ruling 5 measured from the basis's lowest run; `ctakdeep`'s runs of
  the first basis spanned 19.8 to 43.4 MiB, 2.19×, so an unchanged build
  could fail that, and the owner moved it to the highest run (#941,
  2026-11-29). A capture that is never freed (#606) still fails it.

Reported only:

- cycles per op. Until the basis moved on 2026-12-27, the range of A/T in
  `scripts/gc_probes/continuation_toy.rs` stood beside them: what 4e was
  expected to make of the frames the first basis had;
- user time per op, beside the oracle column: chez's, chibi's and Gauche's
  time per op for the same probe less its twin, measured by hand and kept
  in the file with its date. None of them runs the two probes of
  continuation prompts;
- each twin's own instruction ratio. This one reads `abort100`, whose twin
  returns through the 100 frames the probe cuts.

`--update-basis` measures one side, the checkout or `--base`'s revision, and
writes its figures into `targets.json`. Nothing else changes them, and the
charged bytes must be identical across its runs to the resolution. A run whose gate fails
writes `failed-report.json` and exits non-zero, as the `gc` mode does.

```bash
./scripts/run_gc_benchmarks.sh targets                        # this build against the basis, 10 rounds
./scripts/run_gc_benchmarks.sh targets --base <before-stack-K> # attribution, not judged
./scripts/run_gc_benchmarks.sh targets --update-basis --base <rev>
```

**The GC census (#651).** `patina-core`'s `gc-census` feature compiles in
`crates/patina-core/src/census.rs` (the core and the hook API) and
`heap/census.rs` (the heap's side). This is the study's demographics patch,
ported to today's heap. A run is measured when `PATINA_GC_CENSUS` is set,
and it records:

- **Allocations**, by kind and length. Each is sized twice: as the byte
  account charges it today, and in the headered layout of
  `PRD/GC_PRD.md` §6.
- **Survival**, between marking and sweeping: the share of what was
  allocated since the previous collection that this one marks. Under
  `PATINA_GC_CENSUS_NURSERY=N`, which only a census build reads, that is the
  survival of an N-allocation nursery. (`PATINA_GC_STRESS` gave it until it
  left counting allocations for polls, 5e.4 on #1057.)
- **Stores**, per site. Each store records whether its value is an
  immediate, and whether its holder and its value are young. "Young" is
  judged in the actual heap and in virtual nurseries of 16 K to 4 M
  allocations, which also gives old-to-young edges and their distinct
  holders per interval.
- **Provenance**, until #793: at each collection the keys of the heap's
  table of locations keyed by raw bits (#787). At point C
  (`run_gc_census.sh --workload libload-point-c --config default`, on
  #787's branch), 4,555,543 keys shared 1,557,999 entries, the 2,184,313
  identifier keys 635,605 of them, and the prune kept about 2,500. GC stage
  4c replaced the table with per-document ones (#791), located a list by its
  head (#792) and deleted the table and these columns (#793); `(gc-stats)`'s
  `documents` and `document-bytes` read the tables that replaced it.
- **Flonums**, by the form `PRD/GC_PRD.md` §5's encoding would give each,
  for K6 (#1058): a word with no box, the box every zero of its sign or every
  infinity and NaN shares, or a box of its own. The first three are K6's
  allocation-free share, which the report gives for each workload whose
  flonums are at least 1% of what it allocates.
- **Type tests**, by the kind asked for: how many the program makes, how many
  of them a header had to answer, and how many answered yes (5f.1, #1058).
  A test is a call of a predicate or a typed accessor, so an operation that
  checks its operand twice counts twice. The kinds are those a word's tag
  tells (`census::tag_test`), those a header does (`header_test`), and
  `AnyNumber` and `AnyObject` for a test of several kinds at once. The
  collector asks by its layout table, and is not counted.
- **Other counts:** identity- and `equal-hash`, continuation copies, and
  the VM's stack at each safe point.
- **The payloads' `Drop` and sharing, until 5e.1 (#1057).** The census told
  each object-arena variant whose payload needed `Drop` (#931), and the
  runner read `SHARED_PAYLOADS` and `DROP_PAYLOADS` (#1027) beside it for the
  shares of allocations that did, or that shared state. All were 0 since
  5d.6 (#1056), and nothing in the collector's blocks can need `Drop`: a kind
  that did would not compile (`declare_layouts!`). GC stage 4g's gate (Q1 (a),
  the owner's ruling of 2026-12-04 on
  #782) was read from these: the VM's shared share at or below 0.05% on the
  GBS, and both `Drop` shares, the VM's and the tree-walker's, reported
  without a threshold, against the census of 2026-11-26 at `c3ae4ecc`. At 4g.9 the VM's shared share was 0.013%, from 1.154%
  (`PRD/GC_PRD.md` §19, row 4g).

The output goes to three places:

- `PATINA_GC_CENSUS_OUT` gets the summary at exit (standard error when
  unset).
- `PATINA_GC_CENSUS_LOG` gets one CSV line per collection.
- `PATINA_GC_CENSUS_HEAPS` gets the line `exe total=… max_live=…
  live_at_exit=…` appended, the heaps one process made. It is written even
  without `PATINA_GC_CENSUS`. With it, `cargo test -p patina-tests` gives
  heaps per test binary.

Only the process's first heap is measured. Without the feature, every hook
is an empty inline function, and the shipped build is unchanged.

`scripts/run_gc_census.sh` (the `census` mode of `scripts/benchmarks.py`,
in `scripts/gc_census.py`) builds that binary into `target/gc-census`, away
from the main build. It runs each workload of the sets it is given (the GBS
by default) on each backend `gbs.json` lists for it, under the default
trigger and at each nursery size, with #648's log beside the census. A
tree-walker run's files carry `-tw` after the workload's name
(`samedepth1000-tw-default.txt`). It applies a workload's `nofile` as the
`gc` mode does, and skips the `example` workloads, whose binaries it does
not build (#777). Each run has a scratch directory of its own, and a
workload's runs, on each backend and configuration, must print the same
answer, as the `gc` mode's sides must, unless its output holds timings
(`timing_output`) (#795). For each backend apart, it prints the rows of
#647's measurement table that the census answers:

- bytes against the headered layout;
- object sizes and the allocation mix;
- survival at 64 K allocations;
- the store mix;
- the payload shares (#931);
- each float workload's allocation-free share (K6, #1058);
- the kinds most tested for, by tag and by header (5f.1, #1058);
- live peaks, and the VM's deepest stack (the tree-walker gives the census
  no stack shape);
- the collector's rates.

`libload-postload`, in the `load` set, is libload's imports and nothing
after them, so its `forced_pause_us` in the `gc` mode is the post-load major,
a `(gc)` right after the load, which the stage-4 exit baseline reports
beside libload's, which follows its churn (decision 25 on #782, #931).

The census takes a lock per allocation and per store, about doubling run
time, so it answers counts and shapes, and the `gc` mode answers times. The
whole GBS at six configurations takes about 6 minutes here with four runs
side by side.

**The memory budget (#797).** A stress configuration collects every N
allocations, whatever their size, so a workload of large objects holds all
it allocates between collections. At `s4M`, run alone, `ctak` peaks at 5.1
GiB of footprint, `fibc` at 4.5, `gcold` at 3.0 and `pingpong1000` at 6.2,
where under the default trigger each peaks at 72 MiB or less. `io-string`
passes 3 GiB in under half a second at `s64K`, and four `io-string` runs
side by side once took a 24 GiB machine to a kernel panic. So the runner
reads each live run's footprint every 20 ms: macOS's physical footprint,
which counts compressed pages, or Linux's resident size and swap. While the
runs hold more than the budget in all, it kills the largest until the rest
fit. A killed run fails the census, with its size and the total, and an
interrupted census kills the runs it started. The report gives each
finished run's peak, the most the kernel saw it hold (`peak_footprints`),
and the most the runs held together at one reading (`memory_peak_total`).
The budget is one total, half of physical memory, and `--memory-budget GIB`
sets another: a share per run would be below the default census's own `s4M`
peaks, while its runs together held at most 6.1 GiB here, four side by
side. A smaller `--jobs` helps only a run that fails for its neighbours. A
run that passes the budget alone fails at any `--jobs`: `io-string` from
`s64K`, whose 39 GiB come in 196 K allocations, so three collections at
most, and `ctakdeep` at `s1M` and `s4M`, 18 GiB with no collection. Those
runs cannot finish on this machine until #797's second step decides what a
stress configuration means for large garbage; the census fails them rather
than taking the machine down.

```bash
./scripts/run_gc_census.sh                                    # the GBS, every configuration
./scripts/run_gc_census.sh --workload deeprec --config default --config s64K
./scripts/run_gc_census.sh --set tw --config default          # the tree-walker workloads
cargo test -p patina-repl --test gc_census --features patina-core/gc-census
```

`crates/patina-repl/tests/gc_census.rs` pins the census on both backends:
counts by kind and site, survival by interval, and heaps per process. CI's
Clippy job runs it with the feature. Without the feature, its one test
checks that the variables change nothing. The arithmetic behind the rows is tested in
`scripts/tests/test_benchmarks.py`.

**The GC probes (#650).** `scripts/gc_probes/` holds the small programs
behind the design's decommit, reservation and continuation choices:

- `madv.c`: each way of handing memory back, read in resident size and
  footprint;
- `cycle.c`: what decommitting one cycle's memory costs the next;
- `decommit.c`: 464 MiB given back in 32 KiB pieces against 4 MiB runs;
- `mapjit.c`: `MAP_JIT` regions with per-thread write protection (macOS
  arm64);
- `placement.c`: where anonymous maps land, whether a 2⁴⁰ hint is
  honoured, and how many 16 GiB reservations one process holds;
- `continuation_toy.rs`: today's capture, re-modelled on #908's frames at
  4e.1 (#941), against design A as 4e.5 builds it, on the shapes of the
  capture probes, each less a twin; with `k15`, the 2026-10-07 model with
  design C′ (`continuation_toy_k15.rs`), kept for K15.

Each file's header says what it measures, how to build and run it with
`cc` or `rustc` alone, and its result on the development machine with the
date. They are not part of the build or of CI; a stage that depends on one
re-runs it and updates its header (5e for decommit, 4e for continuations,
6 for `MAP_JIT`).

**A change that moves a Larceny tally re-pins its stress rows in the same
pull request.** The nightly lane holds each suite on each lane to its row in
`scheme_tests/reports/larceny_gc_stress.tsv`, so a fix from the defect queue
(`scheme_tests/reports/larceny_triage.md`) that changes a suite's status,
passed or total count fails the nightly the morning after it merges unless
the rows move with it, on every lane it moves. Edit their status, passed and
total to the regenerated reports', or re-pin them with
`run_larceny_gc_stress.sh --update-baseline`; `run_larceny_tests.sh` warns
when a fresh tally differs from its row. Where the nightly finds a tally
that differs, it runs the suite again without stress and says which it is:
the same tally without stress is a stale baseline, a different one is the
collector changing what a program computes. The baseline was measured on
macOS and checked on the nightly's ubuntu x86_64 runner, whose tallies it
holds, and which arm64's match since #634. A row that differs
on the runner for the platform's sake (a libm result, the clock) is
re-pinned from it, with `nightly.yml`'s `update-baseline` input, which
uploads the rewritten rows rather than committing them.

The positive controls, run when the lanes landed (#626): with the stress
variable misspelled in the per-PR script, every target passed its tests and
failed the lane on its record's mode, and all but `macro_definition_env`,
whose minimum was then zero, on its count too; the per-PR lane run with a test
filter failed every target on its test count (#201's lesson, a run cut
short); a nightly suite run by a binary wrapped to drop the variable failed
on its mode and its count; one tally edited in the baseline failed its
suite; and a library load without its deferral, #6's shape, failed both.
Without `ParsedLibrary`'s `GcDeferGuard::holding`, nine of the 13 targets
failed with a use-after-free (`callability`, `control_flow_matrix`,
`ephemerons`, `escape_from_primitive`, `gc_tree_walker`, `hygiene_matrix`,
`interpreter_api`, `library_loading` and `macro_definition_env`), and so did
`scheme_suite.rs`; the VM's Larceny suites did not, because a VM library
body also ran inside `VmState::with_globals`' guard (which #823 removed), and with that one gone
too every suite panicked at bootstrap. The tree-walker's bootstrap panics
without the first alone. Three more were run when review found holes, each
failing the lane where the lane before it passed: a tree-walker job whose
runner dropped `--tree-walker` failed every suite on its record's backend;
a binary that printed its whole tally and then died of SIGSEGV failed every
suite on its exit status; and with stress never firing,
`macro_definition_env` now fails on its count like the rest.
`scripts/tests/test_gc_stress_lanes.py`, in the Test Suite's offline script
tests, keeps each failure path of both scripts under test against fake
binaries.

Until #877 the per-PR lane held each target to at least its pinned tests and
minimum, so a row lowered by mistake passed, and five rows had fallen behind
their targets. Now it fails a target that runs more tests than its row says or
collects more than twice as often, for every target in turn in the script's
own tests: change the row in the pull request that gives the target its tests.

Since #677 a library load is rooted rather than deferred, so #6's shape is
now a load whose registry entry roots nothing. With
`LibraryRegistry::trace_roots` (the registry's provider then, its derived
trace through core's `WeakRoots` since 5a.3) skipping the loading stack, every per-PR
target failed, `scheme_suite.rs` included, most of them at bootstrap, where
`(scheme base)`'s own load now collects under stress (measured 2026-10-10).

`scheme_suite.rs` runs at 32749 because of one file.
`srfi/regex-graphemes.scm` compiles SRFI 115's grapheme regex, a large live
heap of character sets, and matches it against 400 syllables, which is most
of the target's 1.15 billion polls. It collected 17,537 times in 284 s at
65521 and 35,121 times in 380 s at 32749, on a busy M-series Mac (2026-12-24).

Four tests compare collecting with not collecting, and under a stress lane's
variable a backend made from the environment collects on the side that must
not. They name their mode instead: `gc_shared_tests!`'s
`collecting_commits_less_than_not_collecting` and
`unreachable_cycles_are_reclaimed`, on each backend, use
`vm_interpreter_gc_off` and `tree_walker_interpreter_gc_off`, where only
`(gc)` collects. #626 named a fifth,
`a_form_whose_continuation_has_died_lets_its_code_go_at_a_collection`, which
since #629 keeps every continuation it captures and passes in every mode, so
it still reads the environment, and the zeal lane still runs it under zeal.
The zeal helpers name theirs too, to collect at every outermost safe point in
every lane: `vm_interpreter_zeal` and `tree_walker_interpreter_zeal`, which
`gc_shared_tests!`'s `$eval_zeal` and #836's host test run on. A zeal
interpreter collects whatever the lane's variable says, and its collections
land in the stress lane's record, so `gc_vm` and `gc_tree_walker` collect
without stress too (5047 and 17796 times, 2026-11-09, since #836's
placeholder tests, whose drop test's zeal half runs 100 `eval`s; `gc_vm`
5072 times since 2026-11-11, with the tests of the settled L; 5844 and
20510 times since later that day, with #836's tests of code that runs
after its namespace's other holders have died; 6142 and 21510 times since
that PR's review added two more; 6264 and 21898 times since 2026-11-12,
with its test of a procedure that drops itself and tail-calls; 17266 and
54236 times since 2026-11-16, with #838's three shared tests of a redefined
library's release and each file's test of R-D, the zeal halves of
`a_redefined_library_is_released` redefining a library 800 times for each
variant, so the stress lane's minimum rule takes the tree-walker's minimum
midway between its two counts; 17464 and 55000 times since that PR's
mutation matrix added a holder row and the release reading's checks), which their minimums must stay above.
`vm_interpreter_adaptive` names the adaptive threshold the same way, for a
test of the pacing itself, which stress and zeal replace.

The nightly lane's `time` suite measures wall-clock time: one assertion
requires a one-second loop to stop within 100 ms of its deadline. It passes
on the VM and fails on the tree-walker here, with or without stress, as the
tracked reports also record, and a slower or busier runner could move it
either way, so its rows hold only its total and that it reached a tally
(`-` for its status and passed count).

```bash
cargo build --release -p patina-repl --bin patina --features patina-core/gc-check
PATINA_GC_STRESS_INTERVAL=1 ./scripts/run_gc_differential.sh target/release/patina
./scripts/run_gc_zeal.sh target/release/patina
./scripts/run_larceny_gc_stress.sh                 # and --tree-walker, --r6rs
cargo build && ./scripts/run_gc_differential.sh target/debug/patina
cargo test --all --lib --tests && ./scripts/run_gc_stress_tests.sh
```

### The limits lane (`docs/GC_DESIGN.md` §6.5)

What a heap does near its limit (5g.8, #1059; `PRD/GC_PRD.md` §17.4). It is
no script of its own: its rows are tests of the Test Suite, on both systems,
and two steps of the R7RS Compliance job.

| Row | Where |
|---|---|
| Live data at each tenth of the limit up to eight and back: nothing raised, never over the limit, and what is let go of goes back | `heap_max_cli.rs`, `live_data_steps_up_to_its_limit_and_back` |
| Spikes of small, medium and large objects, twice, go back; a spike of which an object in every MiB is kept, but for the blocks those are in | `heap_max_cli.rs`, `a_spike_gives_back_what_it_took` and `…_all_but_the_blocks_of_what_is_kept` |
| A dropped peak goes back during a blocking read | `idle_collection.rs`, `a_dropped_peak_goes_back_at_a_wait` |
| A full heap is told in a few collections, and one that collects by hand is not | `heap_max_cli.rs`, `a_full_heap_is_told_from_one_that_collects_for_nothing` |
| A table of most of a GiB is dropped and another made | `heap_max_cli.rs`, `a_table_of_most_of_a_gibibyte_makes_room_for_another` |
| The chibi suite under a limit of 16 MiB | `ci.yml`, R7RS Compliance: both backends pass it in full under every limit from 1 GiB down to 16 MiB (2026-12-26), so the floor is the least limit that can be set; a run takes half a second here |
| A handler's room | `heap_exhausted.rs` |
| Dropped ports do not use up the descriptors | `file_descriptors.rs` |
| Deep recursion at the default cap | `stack_cap_matrix.rs`, 1 M frames, and 10 M in the nightly steady-state lane |
| The memory budget: `ulimit -v` and a cgroup's `memory.max` | `heap_max_cli.rs` on Linux; `ci.yml`, R7RS Compliance, under `systemd-run -p MemoryMax=2G`; `patina-gc`'s and `patina-core`'s `budget.rs` with limits of their own |
| Two runs of a program collect alike: the same reasons, and the same bytes live after each | `heap_max_cli.rs`, `two_runs_have_the_same_collections` (#1382) |

The spikes' tests wait for as many as 72 collections: memory that a program
took again soon after it went back is kept for up to 64 more
(`docs/GC_DESIGN.md` §4.5).

### Development Workflow
```bash
# During development: test the component you're working on
cargo test --package patina-frontend  # If working on parser
cargo test --package patina-macros    # If working on macros

# Before commit: run all tests
cargo test --workspace

# Quick sanity check
cargo test --package patina-tests --test interpreter_api
```

For the chibi R7RS gate, run `cargo build --release` followed by
`./scripts/run_chibi_tests.sh` and `./scripts/run_chibi_tests_tree_walker.sh`.
Both scripts print the suite output, including durations, to the console.
The committed `scheme_tests/reports/results*.txt` omit only tally durations,
and `compatibility*.md` omit generation timestamps, so identical outcomes
produce identical reports. Counts, skipped tests and failure details remain
in the saved output.

### Third-party corpus measurements

Build the binary under test with `cargo build --release`, then run
`cargo run --release -p patina-compat -- run`. It writes the measured results
to `compat/reports/results.scm` and their rendering to
`compat/reports/report.md`. Use `--tree-walker` for that backend, with explicit
`--results` and `--report` paths to preserve the canonical VM artifacts.

The harness requests `patina --diagnostics-file <path>` for every child
(#382). This opt-in mode writes a separate JSON-lines file alongside ordinary
stderr, for scripts, stdin programs and `-p`; interactive and dump modes reject
it. The first line is `{"protocol":"patina-diagnostics","version":1}`, even
on success. Subsequent records have a `kind` and human-readable `message`,
with `path`, `library` (an array of name components), `identifier` or
`extension` where relevant. Names and paths are JSON strings, including
whitespace, quotes and Unicode; they are never recovered from printed prose.
An error whose after thunks raised others lists their messages in
`while_leaving` (#776).
Only uncaught, reported errors produce records. Under `-k` each reported error
gets one, and a later `(exit 0)` cannot erase the failed status.

Kinds are `parse`, `syntax`, `missing-library`, `unbound-identifier`, `load`,
`native-extension`, `runtime`, `io` and `interrupt`, an interrupt nothing
handled (#701). The corpus groups `parse` and `syntax`
into its existing `parse-error` bucket. An initialization or export failure
is `load-error`; a nested missing library or reader failure retains its more
specific cause. This makes SRFI 179's missing `u1vector-ref` a `load-error` on
both backends, without changing why it is excluded. Classification uses tags
and payloads; `message` supplies readable histogram detail only.

The empty-package self-check requires the protocol header, so an old binary
cannot silently fall back to prose classification. Missing, malformed or
unsupported streams fail classification. Timeout and suite-tally precedence
remain enforced. Third-party test frameworks still report their own tallies
as text, and the deliberately emitted Scheme FFI-stub marker
`requires FFI, unavailable in Patina:` remains an explicit protocol of
`test-lib/chibi/filesystem.sld`; it is not an interpreter error-message match.

`wrong-result` snapshots retain a `(failures ...)` list with suite tallies,
failure excerpts and, for SRFI 64, failed test records from the announced log
inside the run's scratch directory. Logs are read before scratch cleanup;
each log scan is limited to 1 MiB. `runtime-error` retains `(errors ...)` with
diagnostic messages and paths, exit status and fallback output when no typed
diagnostic is available. Smoke completion failures identify the missing, duplicate,
malformed or mismatched tally. Evidence is capped at 32 lines and 8 KiB per
package, with at most 512 bytes per line and an explicit truncation marker.
The report displays it for excluded packages too. Older snapshots without
these fields remain readable and show “Not recorded in this snapshot”.
Evidence collection does not change classification precedence or the score.

The pass headline splits successful packages into **upstream test suites**,
**maintained smoke checks**, and **import-only probes**. All three counts come
from the snapshot's per-package `mode` and `status`; failed packages do not
contribute. A smoke pass establishes only the assertions its driver makes;
a probe pass establishes loading without calling exported procedures.

`compat/smoke/manifest.scm` registers smoke drivers by package slug and expected
assertion count. The 106 drivers cover binary-record read/write round trips;
PFDS queues, heaps, deques, difference lists, fectors, lazy lists, sequences
and sets, HAMTs, bounded-balance trees, finger trees and priority search
queues, and their alist, bitwise, vector and list helpers; SLIB formatting,
string search, string casing, string ports, line I/O, generic writing,
printf, alists, queues, trees, common list functions and topological sorting;
SLIB integer and real math, modular arithmetic, rational approximation,
factorization, matrix operations, array iteration, interpolation and subarrays;
SLIB byte arrays, byte/number encodings, coercions, chapter ordering, filename
matching, soundex, formatted input, pretty printing and URI processing;
SLIB color spaces, palette dictionaries, daylight models, character plotting,
Fourier transforms, minimization and random sampling;
SLIB calendar arithmetic, TZ rules and binary timezone records, POSIX and
Common Lisp time APIs, common helpers, dynamic bindings and substring moves;
SRFI 63 arrays, SRFI 95 sorting, SRFI 43
vectors, SRFI 37 argument parsing; SRFI 2, 11, 16, 26, 31 and 227 syntax;
SRFI 28 formatting, SRFI 29 localization, SRFI 38 shared-structure I/O,
SRFI 39 parameters, SRFI 51 rest arguments and checks, SRFI 145 assumptions;
SRFI 25 shared arrays, SRFI 42 comprehensions and SRFI 78 lightweight testing;
SRFI 19 times and dates, all five SRFI 166 formatter modules;
and SRFI 180 and MacDuffie JSON.
The PFDS checks exercise branching updates that preserve older versions,
deque rebalancing, lazy-tail memoization, sequence splits and set operations.
All 16 PFDS packages now run smoke checks. The finger-tree driver checks
every split boundary of a 64-element tree, cumulative value measures,
order-sensitive measures, deep append and removal from both ends. The
priority-search-queue driver checks priority ties, reordering after updates,
inclusive range queries, custom orderings and deletion after 64 insertions.
The map checks cover hash collisions, sparse and deep branches, tree ranks
and indexed lookups, callback counts, ordered folds and map combinations.
The HAMT driver gates the upstream correction in `compat/patches/` (#508),
including 480 mixed operations checked against an alist model with five
hash functions. Its correctness overlay is recorded alongside the
SRFI corrections in `compat/patches/README.md`.
The text checks exercise search boundaries, mutation, callback results, port
state, formatting and bounded output.
The SRFI procedure checks cover stable keyed sorting and destructive operations,
indexed vector callbacks and slices, argument-parser callback seeds, JSON
round trips and error records. The SRFI 95 and 180 drivers also gate the
two-element sortedness and JSON number grammar corrections in
`compat/patches/`; their correctness overlays are recorded in
`compat/patches/README.md` (#504, #505).
The syntax drivers exercise short-circuit evaluation, parallel and sequential
multiple-value bindings, arity dispatch, `cut` versus `cute` evaluation timing,
recursive bindings, and optional-argument defaults and rest arguments. They
also check that generated bindings do not capture user variables. Prefixed
imports keep the corpus macros distinct from similarly named bundled forms.
The six utility drivers check formatting directives and errors, locale fallback
and bundle replacement, shared identity and cycles, parameter converters and
continuation reentry, rest-argument modes and short-circuit checks, and lazy
assumption diagnostics. The SRFI 145 failure checks measure the pinned
implementation's explicit error path; the SRFI permits implementations not to
signal false assumptions. The SRFI 38 driver gates the string-escape correction
in `compat/patches/srfi-38.patch` (#511): the portable reader delegates string
decoding to the host reader and copies the result to preserve mutable strings,
including through shared labels. Its correctness overlay is recorded in
`compat/patches/README.md`.
The SRFI 25 driver checks nonzero bounds, rank-zero and empty arrays, all index
forms, shape independence, and shared mutation through transposes, diagonals
and composed affine views. SRFI 42 covers nested and parallel generators,
indices, empty inputs, reductions, short-circuiting and evaluation counts.
Its indexed multi-vector regression gates `compat/patches/srfi-42.patch`
(#513), also exercised through SRFI 78's `check-ec`. SRFI 78 captures deliberate
failures and reports to assert evaluation order, accumulated counts, reporting
modes, disabled checks and the first counterexample. It tests the four exports
of the pinned library; `check-reset!` and `check-passed?` are not exported there.
The time and formatting batch adds 131 assertions across seven packages:
SRFI 19 (31), SRFI 166 (45), SLIB alist (14), queue (11), tree (11), common
list functions (10) and topological sort (9). Dates use fixed instants and
explicit zones; one clock check temporarily replaces and restores the shared
`current-second` binding. No timing thresholds or sleeps are used. These
checks gate the arithmetic, calendar and clock-adapter overlay (#515), but
do not establish process/thread CPU-clock accuracy: the pinned library still
uses a wall-clock surrogate for those sources.
Formatter checks cover state restoration, numeric output, joining, padding,
trimming, row/column tracking, shared and cyclic writing, Unicode display
width, colors, wrapping and columnar output. The #516 overlay repairs word
and character wrapping and cursor boundaries; two assertions temporarily
install checked cursor movement so both Patina backends detect the invalid
movement that Gauche rejects. All temporary bindings are restored with
`dynamic-wind`. SLIB checks cover supplied equality, mutations, callback
arguments, copying and sharing, fold direction and graph ordering constraints.
The alist overlay (#517) makes numeric `=` lookup honor exact/inexact
equivalence instead of substituting `eqv?`.
The numeric and array batch adds 153 assertions across nine SLIB packages:
math-integer (18), math-real (20), modular (17), rationalize (12), factor (16),
determinant (17), array-for-each (18), array-interpolate (16) and subarray (19).
Checks cover exact arithmetic and domain errors, signed modular operations,
integer numerator/denominator pairs, factor reconstruction, matrix inversion,
scalar and empty arrays, source-sized copying, interpolation boundaries and
mutation through shared views. Prime checks use deterministic small cases and
a known large prime; no composite is expected to pass a probabilistic test.
The numeric overlays (#519) repair negative unit powers, optional `atan`
arguments, signed gcds, zero powers, singleton ratios, zero prime counts and
singleton matrix inverses. The array overlays (#520) repair scalar traversal,
copy bounds, low-edge interpolation and empty trimmed views.
The byte/text batch adds 172 assertions across ten SLIB drivers: byte (25),
byte-number (23), coerce (17), chapter-order (12), filename (19), soundex (10),
scanf (24), pretty-print (10), pprint-file (8) and URI (24). Five more assertions
extend the existing SRFI 63 driver from 6 to 11, for 177 new assertions total.
Checks cover independent copies, byte order, short reads and consumed counts,
integer and IEEE encodings, numeric collation, type conversions, chapter
carries, glob captures, parsing, printed-data round trips and comments.
Byte I/O uses ASCII string ports because the pinned adapter calls `read-char`
and `write-char`; it does not establish binary-port or non-ASCII fidelity.
Filename callbacks request zero temporary names, so they exercise return
values without creating or deleting files. The file formatter is exercised
with caller-owned string ports. SLIB scanf's explicit-whitespace rule is
intentional: input whitespace is skipped only when the format contains it,
as documented in the [SLIB manual](https://people.csail.mit.edu/jaffer/slib/Standard-Formatted-Input.html).
The #522 overlays repair byte copies, offset counts, reverse-read EOF loops,
single-precision infinity encoding and SRFI 63's empty/deep list conversion.
The #523 overlays repair vector coercions, standalone and width-limited zero
fields, URI authority markers and absent ports, and callback return values.
The [patch policy](../compat/patches/README.md#correctness-patches-during-429)
authorized upstream correctness repairs during the now-completed #429 work
without further per-patch approval, with issue evidence, reference comparisons
and CI regression assertions required. It records the rules for changes
outside that scope as well.

The color/scientific batch adds 155 assertions across ten SLIB drivers:
color-space (43), color (27), daylight (15), nbs-iscc (8), resene (8),
saturate (8), charplot (10), fourier-transform (13), minimize (10) and
random-inexact (13). Checks cover color conversions and serialization,
whitepoints, weighted color differences, spectral boundaries and integration,
palette lookup and enumeration, fixed solar geometry and sky-model identities,
plotted dimensions/labels/markers, transform signs and multidimensional round
trips, minimum locations and evaluation counts, and sampling transformations.
Floating comparisons use explicit tolerances. Plot checks set dimensions and
capture string ports; callback sample sets are checked without imposing an
evaluation order. Random checks inject equal samples within each Box-Muller
pair to permit either `let` initializer order, restore the shared binding,
and compare state replay only within a host. No statistical thresholds or
cross-host PRNG sequences are asserted. File-backed illuminant readers and
full physical/colorimetric conformance are outside this smoke scope.
The #525 overlays repair folded parser tags, hexadecimal string lengths,
whitepoint construction, scalar metric factors, squared CIE94 scales, the
last spectral table row, descending spectrum traversal and the solid-sphere
sampler's documented squared-norm return value.

The SLIB time/helper batch adds 140 assertions across eight drivers:
time-core (31), tzfile (12), time-zone (23), posix-time (17), common-lisp-time
(14), common (18), dynamic (13) and rev2-procedures (12). Fixed Gregorian
dates cover pre-epoch leap years and century exceptions; zone cases exercise
northern/southern DST boundaries, Julian versus ordinal rules, exact binary
transition lookup, repeated local hours and historical offset changes.
Calendar seconds are compared numerically without requiring exactness.
The test-only `(patina compat time-fixtures)` helper creates and removes
small binary files in the runner's per-package scratch directory. They cover
signed TZif v1 fields, mode abbreviations, optional flags and leap records,
plus binary/text file opening. These checks do not claim TZif v2/v3 support,
leap-second application, or a policy for nonexistent spring-forward times.
Clock-dependent Common Lisp entry points temporarily replace and restore the
shared Scheme clock and zone-resolver bindings; no expected result depends
on the host clock, environment or timezone database.
The helper checks also exercise port closure after normal return, all callback
result arities, symbol uniqueness, dynamic binding restoration on exceptions
and continuation exit/reentry, overlapping string moves and bounded fills.
The six correctness overlays are tracked in #527 (calendar, timezone and
time conversion) and #528 (common helper uniqueness and value forwarding).

The text/parsing batch adds 97 assertions across six drivers: Chibi char-set
(19), char-set-boundary (11), html-parser (17), irregex (17), sxml (15), and
SLIB xml-parse (18). They cover set algebra and mutation, all 11,172 Hangul
syllables' LV/LVT partition, grapheme matching, HTML callback/recovery behavior,
SXML escaping/rendering, regex capture/replacement/folding, XML namespaces and
duplicate attributes. Four-host results are 88/97 before and 97/97 after the
#530/#531 corrections. Tests retain the pinned Unicode 6.3 data version.
#530 also repairs the bundled SRFI 115 copy, with six public-API regressions
in `tests/scheme/srfi/regex-graphemes.scm`. Native Chibi passes two and Gauche
five; the four missing-data/LV cases and Gauche's merged-LV case are classified
in `DIVERGENCES.tsv`. Both Patina backends pass all six.

The utility batch adds 126 assertions across Chibi config (30), environment
monad (10), generators (35), association unpacking (18), trivial tar writer
(15), Chris Oei test (8), and lightweight-testing (10). These cover config
precedence, persistence, schemas and file includes; monad binding/restoration;
generator construction, coroutine traversal, consumers and exhaustion;
unpack validation; tar headers, checksum and block alignment; and both
successful and deliberately failing test-helper calls. All 126 pass on both
backends, Chibi and Gauche. Three overlays fix the upstream defects in #534.
The tar writer also exposed #533: Patina binary I/O now honors the current
port when the optional port is omitted. Ten added public Scheme port rows
pass on both backends. Chibi's bytevector `u8-ready?` limitation is recorded
in the oracle register; the other new rows agree with both references.

The final wrapper batch adds 58 assertions: SLIB directory (11), Chibi
temporary directories (8), Chibi line editor (16), and rebottled PSTk (23).
They cover filesystem traversal/globs and cleanup, bounded history and text
editing with string ports, and Tcl command serialization/widget caching.
All pass on both Patina backends, Chibi and Gauche with the reference setup
below. Three overlays repair #536. The corpus now has **37 upstream suites,
106 smoke packages and zero passing import-only probes**. The Rust guard
`every_in_scope_package_has_execution_coverage` prevents an in-scope package
from losing both its driver and manifest entry and silently reverting to a
probe; the existing registration and execution-count guards remain active.

All 1522 assertions were compared against both Patina backends, Chibi 0.12
and Gauche 0.9.15 using the pinned corpus libraries with their patch overlays.
The six-driver PFDS maps batch adds 72 assertions: all pass on both Patina
backends and Gauche, while Chibi passes 71. Its one difference is the known
SRFI 151 defect returning 0 for `(arithmetic-shift -1 -100)`; the PFDS bitwise
driver keeps the expected -1. This is already classified as `oracle-defect`
in `crates/patina-tests/tests/scheme/DIVERGENCES.tsv`, under `srfi/bitwise.scm`
and "a negative operand fills to -1". It is not a passing comparison or a
reason to change Patina's answer.
The final two PFDS drivers add 44 assertions, all passing on both backends
and both references with the pinned libraries and no additional patches.
The six SRFI utility drivers add 76 assertions, all passing on both backends
and both references with the SRFI 38 overlay.
The SRFI 25/42/78 batch adds 63 assertions (20/28/15), all passing on both
backends and both references with the SRFI 42 overlay.
The seven-package time/formatting/collections batch passes all 131 assertions
on both Patina backends. Each reference passes 130/131; the topological-sort
case-insensitive-key assertion is classified here as an **oracle defect**.
Both references can select an incompatible default hash for the R7RS
`string-ci=?` predicate: inserting `"B"` into `(make-hash-table string-ci=?)`
and querying `"b"` can miss, while explicitly passing `string-ci-hash` succeeds.
Gauche's failures depend on hash collisions, so an occasional passing run is
not evidence of correctness. [SRFI 69](https://srfi.schemers.org/srfi-69/srfi-69.html#make-hash-table)
explicitly guarantees an appropriate default for `string-ci=?`; Patina passes
and the assertion is retained.
This compatibility driver is outside the `tests/scheme` oracle lane, so its
divergence is recorded here rather than adding an unexecuted register row.
The nine-package numeric/array batch passes 130/153 assertions on each of
the four implementations before repair, and 153/153 with the overlays.
The byte/text batch passes all 177 new assertions on both Patina backends and
Gauche. Chibi passes 176/177: its native `(magnitude (expt 2.0 -1074))` returns
zero although both the input and `abs` of the input are nonzero. The pinned
double encoder uses `magnitude`, so Chibi loses the smallest subnormal. This
is an **oracle defect**, not a passing comparison; the expected byte encoding
is retained. Like the other compatibility-driver differences above, this is
outside the `tests/scheme` oracle lane and is recorded here and in #522.
Before repair, byte reverse reads at EOF time out on all four implementations;
no complete before-repair assertion total is claimed. Gauche alone loses
zero/multiple callback results in `call-with-tmpnam`: the original captures
them in a single-value `let`, whose result arity is unspecified by R7RS.
The overlay uses `call-with-values` and preserves every result on all four.
The color/scientific batch passes 137/155 before repair and 155/155 afterward
on both Patina backends and Gauche. Chibi passes 136/155 before and 154/155
afterward. Its remaining automatic Fourier round-trip failure is an **oracle
defect**: evaluating a later real-minus-complex subtraction changes the
imaginary component of an earlier sum. The primitive-only reproduction is:

```scheme
(import (scheme base) (scheme inexact) (scheme write))
(let* ((t (* (exp (* 0-2i (atan 1))) -2))
       (u -2) (sum (+ u t)) (difference (- u t)))
  (write (list sum difference t)))
```

Chibi prints `sum` with imaginary part -2, although it was +2 before the
subtraction; both Patina backends and Gauche preserve +2. The correct Fourier
expectation remains in the driver. This difference is recorded here and in
#525, outside the `tests/scheme` oracle lane; it is not a passing comparison.
Drivers and their test-only `(patina compat smoke)` helper live outside `compat/vendor/`;
nothing is bundled or added to the upstream extractions.
For the SRFI comparisons, temporary library declarations and imports
were renamed into `(patina-corpus srfi ...)`, with implementation bodies
identical to the patched corpus: search paths alone let preloaded reference
libraries interfere.
For SRFI 38, the staged declarations also select the portable `38.scm` branch
on Chibi, so all four comparisons exercise the same implementation. The
separate `38.chibi.scm` branch is unchanged and was not tested by this batch.
SRFI 42's staged `.sld` also replaces its inert `(else #f)` library declaration
with `(else)` because Gauche rejects that declaration. This staging-only
adaptation also applies to the dependency used by SRFI 78; the `.scm`
implementation bodies remain identical to the patched corpus.
For SRFI 166, all five sublibraries and the included `(chibi show shared)`
helper are isolated as well. Staged declarations select the portable
optional-argument branches, and all four comparisons stage isolated copies
of `lib/srfi/165` and `test-lib/chibi/optional`. Gauche lacks SRFI 165 and cannot
initialize the formatter's 21 defaults with its multiple-value limit. The
staged SRFI 165 macro therefore collects defaults in a vector and binds each
temporary by index, preserving simultaneous evaluation; the SRFI 166
implementation bodies remain identical. The normal Patina corpus runs use
the existing dependencies without this reference adaptation.
Chibi lacks SRFI 60, so its JSON and PFDS runs used the portable `lib/srfi/60.sld`
facade over its native SRFI 151; Gauche used its native SRFI 60.
The SLIB numeric/array comparisons isolate the selected SLIB libraries and
`(slib common)`, plus the pinned SRFI 63 declaration and all its imports to
preserve array-record identity. All four comparisons use the same isolated
portable SRFI 60 facade over native SRFI 151. Only library declarations and
imports are renamed; the implementation bodies match the patched corpus.
The byte/text comparisons use the same SRFI isolation and also rename every
transitive SLIB dependency. The common/directory adapters retain their native
conditional branches; URI's absolute-path test performs no filesystem calls.
Patina receives `test-lib` and the corpus Chibi pathname dependency, while the
references use their native directory support. No implementation body is
adapted for these reference comparisons beyond the documented overlays.

The color/scientific comparisons also isolate pinned SRFI 95, including its
`.scm` implementation and SRFI 63 imports. They stage `lib/srfi/27.sld` and
`27.scm` unchanged apart from renaming the declaration/imports to
`(patina-corpus srfi 27)` on all four hosts. Chibi's native C aliases and state
behavior otherwise interfere with replacing `random-real`; these comparisons
measure the SLIB transformations over the same portable SRFI 27 dependency
used by Patina. All SLIB implementation bodies match the corpus with its
named overlays. Before-repair measurements retain previously merged dependency
overlays and omit only the three #525 overlays.

The SLIB time/helper comparisons isolate all transitive SLIB dependencies and
pinned SRFI 63, using the same portable SRFI 60 facade over native SRFI 151
as the earlier SLIB batches. Native common/directory conditional branches
remain selected without launching processes. Only declarations/imports are
renamed; implementation bodies match the corpus overlays. Before-repair runs
retain prior dependency repairs and omit only the six #527/#528 overlays.
The eight drivers pass 107/140 assertions before repair on both Patina
backends and Chibi, and 105/140 on Gauche; all four pass 140/140 afterward.
Gauche alone exposes the single-value binding in `call-with-open-ports`;
the other hosts tolerate it. The repaired wrapper forwards every value on
all four while retaining the upstream normal-return port closure contract.

The text/parsing reference runs rename all transitive pinned libraries into
`(patina-corpus ...)`, including off-path irregex and the Chibi iset/char-set
record types. Chibi's native full/ascii support tables are copied under the
same namespace with imports renamed so their records share that identity;
these support tables are unchanged. Native conditional branches remain
selected. Boundary consumers choose Chibi char-sets on Chibi and SRFI 14
elsewhere, preserving #431. Before-repair runs retain all previously merged
overlays, including #431 and the regexp suite's missing-data guard, and omit
only the new #530/#531 corrections. The pinned implementation bodies match
the normal corpus runs.

The utility reference runs use the same renamed corpus namespace. The
`chrisoei-test` and `lightweight-testing` drivers additionally stage the pinned
`test-lib/chibi` test framework with diff, optional and terminal-color support
under its ordinary names on all hosts; only reporter output is captured,
while real assertion evaluation and failure accounting remain active.
Before overlays, config reaches 22/26, generators 31/35, and tar 12/15 on
all four hosts; the other four drivers pass unchanged. The config cascade
raises on Patina/Gauche but loses outer precedence on Chibi. Tar was measured
on Patina after #533's runtime repair, independently of its padding overlay.
Four further config regression assertions bring its final count to 30.
No vendor file or reference interpreter was modified.

The final wrapper references retain native host branches. Directory's
initial 11-row driver passes nine rows on Patina/Chibi; Gauche reaches one
pass and three failures before failed directory creation prevents the rest.
The line editor's portable library declaration fails on Gauche and is warned
and ignored on Patina; Chibi passes its initial 15 rows. PSTk reproduces a
false-widget result and then cannot construct a second widget on all four
hosts. The repaired drivers pass 11/16/23 rows respectively. The final editor
row exercises the portable no-op terminal setup on Patina/Gauche and bypasses
native Chibi stty explicitly; no actual terminal mode is changed.

The temporary-directory driver passes eight rows unchanged on Patina and
Chibi. Gauche lacks `(chibi filesystem)`, so its separate reference staging
maps only directory creation, directory predicates and recursive removal to
Gauche's `sys-mkdir`, `file-is-directory?` and `remove-directory*`, and stages
the pinned `test-lib/chibi/string` dependency. The pinned temp-file body and
pathname dependency remain unchanged; descriptor entry points in that adapter
raise and are never called. All eight directory rows then pass on Gauche.
This adapter is a reference-only comparison of the directory wrapper, not a
claim that Gauche natively supplies the Chibi library.

**Coverage boundaries after #429:** `call-with-temp-file` still needs raw
POSIX descriptors unavailable in Patina; temporary-directory tests cover
normal-return cleanup and preservation, not cleanup on arbitrary escapes.
Filesystem mode arguments are accepted but Patina's VFS does not implement
permissions. The line editor runs with string ports and an explicit width;
live tty behavior remains unmeasured. PSTk's driver temporarily replaces its
exported `tk-eval` transport binding, restores it afterward, and measures real
command builders/cache behavior; it does not launch Tcl/Tk, exercise pipes,
or claim GUI integration. These packages' smoke passes are deliberately
narrower than full API support.

**Optional Chibi-suite audit (2026-09-28):** the pinned corpus already holds
29 Chibi `*-test.sld` modules: 22 run and pass as package suites; seven are
covered by the existing exclusions (assert, voting, mecab, DNS, SMTP, SSL and
XGBoost). Separately, four version-matched Chibi suites (string, optional,
diff and terminal ANSI) run in `upstream_srfi_suites.rs`; the fifth staged
suite, filesystem, is explicitly disabled because it opens a raw descriptor
before reaching its portable directory assertions. Its existing rationale
is in `scheme_tests/upstream/README.md`.

The external Chibi checkout at `bb9b3215e52bd29cecdfa3ce37cd97721f0c2cc0`
contains 43 `*-test.sld` modules (excluding `(chibi test)`, the framework),
rather than treating the old roughly-50 estimate as a current count. Nineteen
match corpus suite names, five match the separately staged suites, and 19
are additional: binary-record, csv, doc, generic, io, json, log, loop, memoize,
numeric, process, pty, shell, show/c, sxml, syntax-case, system, text and weak.
Those additional files are not version-matched tests from the pinned
snowballs. This audit does not import a moving external checkout into CI.
Future conformance expansion can pin and evaluate them separately, starting
with overlapping smoke subjects such as binary-record and sxml. #429 closes
the current corpus's import-only coverage gap; it does not assert complete
conformance or remove the existing FFI/licence/upstream exclusions.

CI runs all active smoke drivers on both backends, using the release build
from the R7RS compliance job. The tree-walker gets twice the default
per-package budget of 30 s (`--timeout 60`): `chibi-char-set-boundary` takes
about 29 s of it on `ubuntu-latest`, and timed out at 30 s once (#672). The
same gates can be run locally:

```bash
./target/release/patina-compat check-smoke
./target/release/patina-compat check-smoke --tree-walker --timeout 60
```

`check-smoke` discovers its selection from the manifest, keeps the full
corpus available for dependency resolution, and requires every selected
package to finish in smoke mode with a passing result. It exits 0 on success,
1 for a failed or incomplete driver, and 2 for setup errors (including no
active drivers, invalid registrations, or failed artifact writes). It rejects
filters and exclusions. `run` remains a measurement command: package failures
are recorded in its results without making its exit status fail.

The smoke gate prints its report but writes artifacts only when `--results`
and/or `--report` explicitly names a destination. CI supplies separate paths
under `$RUNNER_TEMP` for each backend; these subset measurements never replace
the committed full-corpus reports by default.

Execution prefers the package's own test program, then a registered smoke
driver, then the import probe. Smoke mode retains the probe's imports of every
provided library under unused prefixes before evaluating the driver's own
forms. It uses the same patched/off-path package staging, dependency closure,
isolated library paths, scratch working directory and timeout as other modes.
Driver imports contribute test-only dependencies. The smoke directory is an
explicit library root for the assertion helper.

Each driver imports `(patina compat smoke)`, calls `check-equal` or
`check-error` with a label, and ends with `(smoke-finish)`. The helper emits
`(patina-compat-smoke PASSED FAILED)`. A run passes only if it exits cleanly,
reports no interpreter errors, and emits exactly one tally with zero failures
and the manifest's positive assertion count. Missing, duplicate or truncated
tallies fail, including an early successful exit. An assertion mismatch is
`wrong-result`; an incomplete run is `runtime-error`.

To add coverage, add `<slug>.scm` and its count to the manifest, compare the
assertions with the reference implementations against the same package
version, and run both Patina backends with `--filter <slug>` and explicit
output paths. Then remeasure the corpus. A custom `--vendor` directory uses
its sibling `smoke/` directory when present, just as patches live in its
sibling `patches/`; once present, the smoke manifest and registered drivers
must be valid. Missing drivers, duplicate or stale slugs, and nonpositive
counts stop discovery rather than silently dropping to probe mode.

New snapshots carry `(measured-at "2026-09-19T08:09:10Z")`: the UTC start time
of the corpus run, in RFC 3339 format at second precision. The report prints
that same value as **Measured**. `cargo run --release -p patina-compat -- report`
only re-renders saved results; it preserves their measurement time. Legacy
snapshots without this optional version-1 field remain readable and report
their measurement time as unknown. Re-run the corpus to date them; do not
stamp an old snapshot with today's date.

The timestamp identifies when the run happened, not the tested binary's
source revision or the corpus revision. Those are not recorded by the
snapshot format. A corpus number should carry its measurement date, and a
change to any `(scheme …)` export list is a reason to re-measure.

## Inline Test Guidelines

### When to Use Inline Tests

**Good for inline tests:**
- Testing private functions not accessible from outside
- Testing internal invariants
- Unit testing helper functions
- Tests tightly coupled to implementation details

**Move to patina-tests when:**
- Testing public API behavior
- Testing feature integration across modules
- Tests become >100 lines in a single module
- Tests could apply to multiple backends

### Current Inline Test Distribution

The macro system has the highest inline test density due to the complexity of pattern matching and hygiene:

| Module | Prod Lines | Test Lines | Ratio |
|--------|-----------|-----------|-------|
| patina-macros/interface.rs | 207 | 500 | 2.4x |
| patina-macros/matcher/mod.rs | 244 | 316 | 1.3x |
| patina-frontend/library_parser.rs | 577 | 683 | 1.2x |
| patina-frontend/parser/mod.rs | 941 | 885 | 0.9x |
| patina-frontend/desugarer/mod.rs | 1,340 | 727 | 0.5x |

**Note:** High test ratios in macro code are acceptable given the domain complexity.

## Benefits of This Organization

### Clear Separation
- Unit tests live with their components
- Integration tests in dedicated crate
- Feature tests grouped by functionality

### Scalable for Multi-Backend
Backend crates:
```
crates/
├── patina-vm/             # Register-based bytecode VM (default)
├── patina-tree-walker/    # CPS tree-walking backend (--tree-walker)
└── patina-tests/          # Tests ALL backends
    └── tests/
        ├── scheme/        # *.scm suite files, run against each backend
        └── integration/   # Compare all backends vs chibi
```

### Fast Iteration
- Test only what you're working on
- Unit tests run in milliseconds
- Integration tests run when needed

### Clear Dependencies
```
patina-tests depends on:
  └─ patina-interpreter
      ├─ patina-frontend
      ├─ patina-primitives (shared datum writer)
      ├─ patina-vm (optional)
      ├─ patina-tree-walker (optional)
      └─ patina-runtime

patina-pipeline → patina-interpreter (legacy-pipeline feature, no defaults)
```

## Known Issues and Future Work

### Documented Bugs (via ignored tests)
The test suite documents known bugs by marking tests as `#[ignore]`:
- Some tests are marked ignored to document implementation differences with chibi-scheme

### Future Enhancements

**When Adding VM Backend:**
1. Create `patina-vm` crate
2. Integration tests will automatically test it via `Backend` trait
3. Add VM-specific unit tests in `patina-vm/src/`

**Benchmarks:** the A/B harness is `scripts/benchmarks.py`. The mark
microbenchmark (GC stage 5a.11, #1053) times `MarkRegion`'s major on
`patina-gc`'s `TestModel`, for PRD §9.10's constants a, b and c (#1113):
```bash
cargo bench -p patina-gc --features test-model --bench mark
cargo bench -p patina-gc --features test-model --bench mark -- --quick
```

## Summary

**Current Organization:**
- ~483 unit tests inline with component crates
- ~1,000+ integration tests in `patina-tests` crate
- Clear separation by purpose and scope
- Scales well for multiple backends
- Fast, targeted testing during development

**Key Principle:**
> Unit tests verify component correctness in isolation.
> Integration tests verify the full interpreter works end-to-end.
> Compliance tests verify R7RS spec adherence across all backends.

## Local build performance (measured 2026-09-11)

Historical measurements from the agent instructions, retained for troubleshooting.
These timings describe one machine and checkout; diagnose current slow builds
before cleaning artifacts, and avoid cleaning a target directory another session uses.

**Locally, the whole Rust gate costs well under a minute — when `target/` is
healthy.** Measured 2026-09-11 on 10-core Apple silicon, 51 test binaries,
after touching `patina-vm/src/runtime/vm_state.rs`, which every test binary
links, so this is the worst realistic case:

| Command | Time |
|---|---|
| `cargo build --release` — the repro, the chibi lanes, the benchmarks | **3.2 s** |
| `cargo test -p patina-tests --test <one file> --no-run` | **0.5–5.5 s** |
| `cargo test --all --lib --tests` | **2.5 s** to build, **29 s** to run |
| `cargo clippy --all-targets --all-features` | **1.3 s** |
| any of them again with no edit in between | 0.1 s |
| from `cargo clean`: release, all tests, clippy | 11 s, 28 s, 6 s |

So run the full local gate whenever you want the answer before CI has it —
writing a PR description that states a result, bumping `rust-toolchain.toml`,
or a change whose blast radius you cannot bound. Clippy and `cargo test` do not
evict each other's artifacts, and the workspace's only non-default feature
(`patina-tree-walker/verbose-tracing`) gates no code, so neither is a reason
to rebuild (measured 2026-09-06).

**When those numbers are 100× worse, `target/` has rotted: run `cargo clean`.**
On macOS, cargo's default `split-debuginfo = "unpacked"` leaves each test
binary's debug info in its object files beside it in `target/debug/deps`, and
nothing deletes the old ones, so every full test build leaves about 1,100
`*.rcgu.o` files behind. By 2026-09-11 the main checkout held 1.9 million of
them (69 GB on disk). rustc scans that directory on every invocation, so a
full test rebuild took **220 s** and clippy **220 s** where a healthy tree
takes 2.5 s and 1.3 s. Deleting `target/debug/incremental` alone did not help.

That rot, not the number of test binaries, is what this section used to
measure — 493 s for `cargo test`, 580 s for clippy, explained as "87 binaries
× ~6 s". An A/B on one machine settled it: in fresh target directories the
tree before #193 rebuilt its 87 test binaries in 4 s and today's tree its 51 in
2 s, while today's tree took 220 s in the rotted directory. A test binary costs
about 0.05 s per full rebuild.

Check with `find target/debug/deps -name '*.o' | wc -l`: thousands are
normal, a million is the state above. `cargo clean` took 256 s to delete 1.9
million files, and everything rebuilds from scratch in about 45 s. The root
fix would be `split-debuginfo = "packed"` in `[profile.test]`, which leaves no
object files, but `dsymutil` then runs for every binary and a full test
rebuild takes 9.8 s instead of 2.5 s — measured, not adopted.

**#193's outcome, corrected.** It took the workspace from 87 test binaries to
**51** (`find crates -path '*/tests/*.rs' -not -path '*/tests/*/*' | wc -l`),
across 56 suite files and 1757 rows. Its build-time case was the rotted
directory, so the binaries it removed saved about 2 s a rebuild, not minutes.
On a healthy target a test is cheap to add in either form: a row in an
existing `.scm` file needs no rebuild (0.1 s), a new `.scm` file needs a
`SUITE` entry and so recompiles the driver (1.0 s), and a new `.rs` file
compiles and links in 0.4 s. What #193 bought is the rest of its case: one
suite that every backend runs, and chibi and Gauche arbitrating every row
through `crates/patina-tests/tests/scheme/DIVERGENCES.tsv`.
