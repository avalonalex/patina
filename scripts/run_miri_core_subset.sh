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
# The subset is the modules whose tests reach an `unsafe` block of core
# without running a Scheme program, which Miri is too slow for: the value
# word, the mutator and its interrupt cell, the heap's tables and handles,
# the context, the tracer and its sentinels, the literal pool and the code
# store. Tests Miri cannot run are marked `#[cfg_attr(miri, ignore = "…")]`
# where they are defined, each with its reason, and are counted below so that
# one more does not go unnoticed.
#
# What it found when it first ran is #1072.
#
# Usage: scripts/run_miri_core_subset.sh [--tree-borrows] [FILTER...]
#   --tree-borrows  check under Tree Borrows instead of Stacked Borrows
#   FILTER...       test-name filters in place of the subset
set -euo pipefail

TOOLCHAIN="nightly-2026-12-01"
# The tests of the subset marked `ignore` under Miri. Raise it with the
# test's reason in the same change.
EXPECTED_IGNORED=1

SUBSET=(
    tagged_value::tests::
    heap::mutator::tests::
    heap::table::tests::
    heap::cx::tests::
    heap::interrupt::tests::
    heap::handles::tests::
    heap::trace_sentinels::
    heap::trace::tests::
    literal_pool::tests::
    heap::code_store::tests::
)

cd "$(dirname "$0")/.."

flags="-Zmiri-strict-provenance"
if [[ "${1:-}" == "--tree-borrows" ]]; then
    flags="$flags -Zmiri-tree-borrows"
    shift
fi
custom=0
if [[ $# -gt 0 ]]; then
    SUBSET=("$@")
    custom=1
fi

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
MIRIFLAGS="$flags${MIRIFLAGS:+ $MIRIFLAGS}" \
    cargo "+$TOOLCHAIN" miri test -p patina-core --lib -- "${SUBSET[@]}" 2>&1 | tee "$log" || status=$?
if [[ $status -ne 0 ]]; then
    echo "Miri FAILED (exit $status) after $((SECONDS - start)) s" >&2
    exit "$status"
fi

result="$(grep -E '^test result: ' "$log" | tail -1)"
passed="$(sed -E 's/.* ([0-9]+) passed.*/\1/' <<<"$result")"
ignored="$(sed -E 's/.* ([0-9]+) ignored.*/\1/' <<<"$result")"
if [[ -z "$passed" || "$passed" -eq 0 ]]; then
    echo "Miri ran no test: the filters match nothing" >&2
    exit 1
fi
if [[ $custom -eq 0 && "$ignored" -ne "$EXPECTED_IGNORED" ]]; then
    echo "Miri ignored $ignored tests of the subset, expected $EXPECTED_IGNORED:" >&2
    grep -E '^test .* \.\.\. ignored' "$log" >&2 || true
    exit 1
fi
echo "Miri: $passed tests passed, $ignored ignored, $((SECONDS - start)) s ($flags)"
