#!/usr/bin/env bash
# Miri over patina-core's unsafe code (5a.0.4, #1053): the unit tests of the
# modules that hold it, interpreted under Stacked Borrows with strict
# provenance. Local only: a CI lane is 5a.10's, with its run time measured.
#
# The nightly is pinned here and nowhere else. `rust-toolchain.toml` stays the
# one compiler everything is built and gated with; this script names its own
# with `cargo +…`, and nothing it builds is shipped or measured. Install it
# once (the owner approved the install, 2026-12-06):
#
#   rustup toolchain install nightly-2026-12-01 --profile minimal \
#       --component miri --component rust-src
#
# The subset is the modules whose tests reach an `unsafe` block of core, or
# a table's unguarded read, in minutes: the value word and its slices, the
# mutator and its interrupt cell, the heap's tables, handles, host payloads,
# ports and reservation, the context, the tracer and its sentinels, the
# literal pool, the code store, the placeholder stores and the binding
# records. Left out: the modules whose tests run Scheme programs or walk
# structures 100,000 deep (the finalization registry's burst, the
# environments, the continuation levels), which Miri takes hours over; the
# whole crate did 21 tests in half an hour (2026-12-06).
#
# Tests Miri cannot run are marked `#[cfg_attr(miri, ignore = "…")]` where
# they are defined, each with its reason: SIGINT's forwarding (no
# `sigaction`) and the one reservation test left in core (no `sysctlbyname`,
# no `mincore`). The reservation itself moved to `patina-gc` at 5a.2
# (#1053), with its tests: `cargo +nightly-2026-12-01 miri test -p
# patina-gc` runs them, its allocated backing among them, until 5a.10's
# lane does.
# The passed and ignored counts are pinned below, so that a filter that stops
# matching, or one more ignore, does not go unnoticed. Tests that are only
# slow there run smaller under `cfg(miri)`.
#
# A `MIRIFLAGS` in the environment is appended to the script's flags, and the
# summary line prints the flags Miri ran with.
#
# What it found when it first ran is #1072.
#
# Usage: scripts/run_miri_core_subset.sh [--tree-borrows] [FILTER...]
#   --tree-borrows  check under Tree Borrows instead of Stacked Borrows
#   FILTER...       test-name filters in place of the subset
set -euo pipefail

TOOLCHAIN="nightly-2026-12-01"
# The subset's counts on macOS (`#[cfg(unix)]` tests included). Change them
# with the tests that change them; `ignored` with the test's reason.
EXPECTED_PASSED=193
EXPECTED_IGNORED=2

SUBSET=(
    value::tests:: # also tagged_value::tests::
    heap::mutator::tests::
    heap::table::tests::
    heap::cx::tests::
    heap::interrupt::tests::
    heap::handles::tests::
    heap::trace_sentinels::
    heap::trace::tests::
    literal_pool::tests::
    heap::code_store::tests::
    heap::host_payloads::tests::
    heap::port_table::tests::
    heap::reservation::tests::
    placeholder_store::tests::
    binding_record::tests::
)

cd "$(dirname "$0")/.."

flags="-Zmiri-strict-provenance"
filters=()
for arg in "$@"; do
    case "$arg" in
        --tree-borrows) flags="$flags -Zmiri-tree-borrows" ;;
        -*) echo "error: unknown option $arg" >&2; exit 2 ;;
        *) filters+=("$arg") ;;
    esac
done
custom=0
if [[ ${#filters[@]} -gt 0 ]]; then
    SUBSET=("${filters[@]}")
    custom=1
fi
flags="$flags${MIRIFLAGS:+ $MIRIFLAGS}"

if ! cargo "+$TOOLCHAIN" miri --version >/dev/null 2>&1; then
    echo "error: $TOOLCHAIN with its miri component is not installed." >&2
    echo "  rustup toolchain install $TOOLCHAIN --profile minimal --component miri --component rust-src" >&2
    echo "Miri was NOT run." >&2
    exit 2
fi

log="$(mktemp -t patina-miri.XXXXXX)"
trap 'rm -f "$log"' EXIT

start=$SECONDS
status=0
MIRIFLAGS="$flags" \
    cargo "+$TOOLCHAIN" miri test -p patina-core --lib -- "${SUBSET[@]}" 2>&1 | tee "$log" || status=$?
if [[ $status -ne 0 ]]; then
    echo "Miri FAILED (exit $status) after $((SECONDS - start)) s" >&2
    exit "$status"
fi

result="$(grep -E '^test result: ' "$log" | tail -1 || true)"
if [[ -z "$result" ]]; then
    echo "Miri printed no test result line" >&2
    exit 1
fi
passed="$(sed -E 's/.* ([0-9]+) passed.*/\1/' <<<"$result")"
ignored="$(sed -E 's/.* ([0-9]+) ignored.*/\1/' <<<"$result")"
if [[ -z "$passed" || "$passed" -eq 0 ]]; then
    echo "Miri ran no test: the filters match nothing" >&2
    exit 1
fi
if [[ $custom -eq 0 && "$passed" -ne "$EXPECTED_PASSED" ]]; then
    echo "Miri passed $passed tests of the subset, expected $EXPECTED_PASSED" >&2
    exit 1
fi
if [[ $custom -eq 0 && "$ignored" -ne "$EXPECTED_IGNORED" ]]; then
    echo "Miri ignored $ignored tests of the subset, expected $EXPECTED_IGNORED:" >&2
    grep -E '^test .* \.\.\. ignored' "$log" >&2 || true
    exit 1
fi
echo "Miri: $passed tests passed, $ignored ignored, $((SECONDS - start)) s ($flags)"
