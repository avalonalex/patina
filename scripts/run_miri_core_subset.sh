#!/usr/bin/env bash
# Miri over the collector's unsafe code (5a.0.4 and 5a.10, #1053): the unit
# tests of `patina-gc`, all of them, and of the `patina-core` modules that
# hold core's, interpreted under Stacked Borrows with strict provenance. The
# CI job `miri` runs it on every pull request and push to main (5a.10, ruling
# Q2 (a) on #1053), on ubuntu-latest.
#
# The nightly is pinned here and nowhere else: the CI job installs the one
# `--print-toolchain` names. `rust-toolchain.toml` stays the one compiler
# everything is built and gated with; this script names its own with
# `cargo +…`, and nothing it builds is shipped or measured. Install it once
# (the owner approved the install, 2026-12-06):
#
#   rustup toolchain install nightly-2026-12-01 --profile minimal \
#       --component miri --component rust-src
#
# Core's subset is the modules whose tests reach an `unsafe` block of core,
# or a table's unguarded read, in minutes: the value word and its slices, the
# carrier and its interrupt cell, the heap's handles, host payloads, ports
# and reservation (the host payload and port tables' unguarded reads), the
# context, the tracer (with its cast of a cell to
# a slot, 5a.3) and its sentinels, the
# literal pool, the code store, the placeholder stores and the binding
# records. Left out: the modules whose tests run Scheme programs or walk
# structures 100,000 deep (the finalization registry's burst, the
# environments, the continuation levels), which Miri takes hours over; the
# whole crate did 21 tests in half an hour (2026-12-06). `patina-gc` runs
# whole: the words and slots, the reservation and its `VirtualMemory`,
# moved there at 5a.2, the layout table and the test model (5a.4), the
# configuration, memory budget and stats, the `Mutator`'s words and event bits,
# the collector attributes, the cast of a cell to a slot, the visitor
# contract with its walk state, the root-provider contract, the root set and
# `HeapTable`, with its unguarded read, which moved there from core (5a.3),
# the collector contract, with its mutator set's registry, the roots view and
# the pin table (5a.3), the metadata byte, the carve, the block pool and
# the small-object space (5a.5), and the marking: the per-object
# validation, the marker with its overflow and rescan, and `MarkRegion`'s
# major (5a.6).
#
# Tests Miri cannot run are marked `#[cfg_attr(miri, ignore = "…")]` where
# they are defined, each with its reason: SIGINT's forwarding (no
# `sigaction`), the reservation tests that need a real mapping, a
# process or `msync`, the one reservation test left in core (no
# `sysctlbyname`, no `mincore`), and the memory budget's and configuration's
# tests that read this machine's limits or a cgroup tree of their own (no
# `sysctlbyname`, and no files under isolation). The passed and ignored counts of each part
# are pinned below, for each system the script runs on, so that a filter
# that stops matching, or one more ignore, does not go unnoticed. Tests that
# are only slow there run smaller under `cfg(miri)`, and so do the ones that
# fill whole runs of blocks, whose length is an eighth there (`RUN_BLOCKS`).
#
# A `MIRIFLAGS` in the environment is appended to the script's flags, and the
# summary line prints the flags Miri ran with.
#
# What it found when it first ran is #1072.
#
# Usage: scripts/run_miri_core_subset.sh [--tree-borrows] [--part PART | FILTER...]
#        scripts/run_miri_core_subset.sh --print-toolchain
#   --tree-borrows     check under Tree Borrows instead of Stacked Borrows
#   --part PART        one of the two parts alone, `core` or `gc`, held to its
#                      counts: CI runs each in a job of its own. `gc` runs as
#                      four processes at once
#   FILTER...          test-name filters for core in place of the subset;
#                      `patina-gc` is not run then
#   --print-toolchain  print the pinned nightly and exit (for the CI job)
set -euo pipefail

TOOLCHAIN="nightly-2026-12-01"

SUBSET=(
    value::tests:: # also tagged_value::tests::
    heap::mutator::tests::
    heap::cell:: # the heap's cell: its borrows, reaches and the heap whole (5e.2)
    heap::cx::tests::
    heap::cx::syntax:: # syntax objects: their views' branded words (#1640)
    heap::interrupt::tests::
    heap::handles::tests::
    heap::trace_sentinels::
    heap::trace::tests::
    heap::fixpoint_tests:: # a major against marking by rounds (5a.12b, 5e.1)
    heap::major:: # the heap lent to a root provider in a major (5a.12c)
    literal_pool::tests::
    heap::code_store::tests::
    heap::host_payloads::tests::
    heap::port_table::tests::
    heap::reservation::tests::
    placeholder_store::tests::
    binding_record::tests::
    heap::block_pairs:: # pairs in the blocks: their accessors and funnel slots (5b.2, 5b.5)
    heap::block_vectors:: # vectors, small and large: their initializing stores, views and range stores (5d.2)
    heap::block_strings:: # strings, small and large: theirs (5d.3)
    heap::block_bytevectors:: # bytevectors: theirs (5d.3)
    heap::block_bignums:: # bignums and ratnums: theirs (5d.4)
    heap::block_record_instances:: # a program's records, small and large: theirs (5d.5)
    heap::block_values:: # multiple values: theirs (5d.5)
    heap::block_continuations:: # the VM's continuations: theirs (5d.6)
    heap::block_closures:: # VM closures in the blocks: their initializing stores and accessors (5c.4)
    heap::block_objects:: # the small headered kinds: theirs (5c.5)
    heap::block_boxes:: # cells, promises, tags, placeholders and markers: theirs (5c.10)
    heap::block_numbers:: # flonums and complex numbers: theirs (5c.10)
    heap::block_ephemerons:: # ephemerons: theirs (5c.10)
    heap::block_conditions:: # error objects: theirs (5c.10)
    heap::block_record_types:: # record types: theirs (5c.10)
    heap::block_identifiers:: # identifiers: theirs (5c.10)
    heap::block_syntax:: # syntax objects: theirs (#1640)
    heap::block_ports:: # ports: theirs (5c.10)
    heap::block_macros:: # macros: theirs (5c.10)
    heap::symbols:: # symbols: their stores, and the names lent from them (5c.6)
    heap::block_records:: # cells and records: their initializing stores and accessors (5c.8)
)

# The arguments of the processes `patina-gc`'s tests run in, at once: Miri
# interprets on one core, and in one process they were the longest job of the
# CI by far (43 minutes on 2026-12-25). About equal, and the last takes what
# the others leave; the counts below hold the split to every test, once.
GC_SPLIT=(
    "space::sos::"
    "mark_region:: --skip conformance::" # which has an `on_mark_region::`
    "conformance::"
    "--skip space::sos:: --skip mark_region:: --skip conformance::"
)

cd "$(dirname "$0")/.."

flags="-Zmiri-strict-provenance"
filters=()
part=""
while [[ $# -gt 0 ]]; do
    arg=$1
    shift
    case "$arg" in
        --print-toolchain) echo "$TOOLCHAIN"; exit 0 ;;
        --tree-borrows) flags="$flags -Zmiri-tree-borrows" ;;
        --part)
            part=${1:-}
            case "$part" in
                core | gc) shift ;;
                *) echo "error: --part takes core or gc, not '$part'" >&2; exit 2 ;;
            esac
            ;;
        -*) echo "error: unknown option $arg" >&2; exit 2 ;;
        *) filters+=("$arg") ;;
    esac
done
custom=0
if [[ ${#filters[@]} -gt 0 ]]; then
    if [[ -n "$part" ]]; then
        echo "error: --part runs a whole part; it takes no filters" >&2
        exit 2
    fi
    SUBSET=("${filters[@]}")
    custom=1
fi

# Each part's counts (`#[cfg(unix)]` tests included), read only where the
# subset runs whole. Change them with the tests that change them; `ignored`
# with the test's reason. Linux has one more `patina-gc` test than macOS,
# which Miri ignores: the reservation under a real `RLIMIT_AS`, which macOS
# refuses to set. They are the host's: Miri interprets for the host here, so
# a run for another target (`--target`, `CARGO_BUILD_TARGET`) is refused.
if [[ $custom -eq 0 ]]; then
    if [[ -n "${CARGO_BUILD_TARGET:-}" ]]; then
        echo "error: CARGO_BUILD_TARGET is set; the pinned counts are the host's" >&2
        exit 2
    fi
    case "$(uname -s)" in
        Darwin)
            CORE_PASSED=347 CORE_IGNORED=2
            GC_PASSED=434 GC_IGNORED=28
            ;;
        Linux)
            CORE_PASSED=347 CORE_IGNORED=2
            GC_PASSED=434 GC_IGNORED=29
            ;;
        *)
            echo "error: no pinned counts for $(uname -s); add them to $0," >&2
            echo "  or pass filters, which are not held to counts" >&2
            exit 2
            ;;
    esac
fi
flags="$flags${MIRIFLAGS:+ $MIRIFLAGS}"

if ! cargo "+$TOOLCHAIN" miri --version >/dev/null 2>&1; then
    echo "error: $TOOLCHAIN with its miri component is not installed." >&2
    echo "  rustup toolchain install $TOOLCHAIN --profile minimal --component miri --component rust-src" >&2
    echo "Miri was NOT run." >&2
    exit 2
fi

logs="$(mktemp -d -t patina-miri.XXXXXX)"
# The process group of each run going, for an interrupt to stop: a script's
# background jobs ignore the terminal's.
running=()
stop_runs() {
    local group
    for group in ${running[@]+"${running[@]}"}; do
        kill -TERM -- "-$group" 2>/dev/null || true
    done
}
trap 'stop_runs; rm -rf "$logs"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# run_part NAME EXPECTED_PASSED EXPECTED_IGNORED CRATE TEST_ARGS...
# Runs a crate's unit tests under Miri, a process for each TEST_ARGS, a
# string of filters, and holds their sum to the counts, which a custom filter
# (EXPECTED_PASSED empty) checks only for a test run at all.
summary=()
run_part() {
    local name=$1 want_passed=$2 want_ignored=$3 crate=$4
    shift 4
    local start=$SECONDS status=0 process=0 args group
    local run=(cargo "+$TOOLCHAIN" miri test -p "$crate" --lib)
    rm -f "$logs"/*
    # Built once, before the processes that would each wait to build it.
    MIRIFLAGS="$flags" "${run[@]}" --no-run || exit
    set -m # a process group for each
    for args in "$@"; do
        # Whole lines, since the processes share the output. A subshell, whose
        # status is the tests' under `pipefail`.
        # shellcheck disable=SC2086 # the filters are words
        (MIRIFLAGS="$flags" "${run[@]}" -- $args 2>&1 |
            grep --line-buffered '' | tee "$logs/$process") &
        running+=($!)
        process=$((process + 1))
    done
    set +m
    for group in "${running[@]}"; do
        wait "$group" || status=$?
    done
    running=()
    if [[ $status -ne 0 ]]; then
        echo "Miri FAILED on $name (exit $status) after $((SECONDS - start)) s:" >&2
        grep -hE '^test .* FAILED|^error|panicked at' "$logs"/* >&2 || true
        exit "$status"
    fi
    local passed=0 ignored=0 log result
    for log in "$logs"/*; do
        result="$(grep -E '^test result: ' "$log" | tail -1 || true)"
        if [[ -z "$result" ]]; then
            echo "Miri printed no test result line for a process of $name" >&2
            exit 1
        fi
        passed=$((passed + $(sed -E 's/.* ([0-9]+) passed.*/\1/' <<<"$result")))
        ignored=$((ignored + $(sed -E 's/.* ([0-9]+) ignored.*/\1/' <<<"$result")))
    done
    if [[ "$passed" -eq 0 ]]; then
        echo "Miri ran no test of $name: the filters match nothing" >&2
        exit 1
    fi
    if [[ -n "$want_passed" && "$passed" -ne "$want_passed" ]]; then
        echo "Miri passed $passed tests of $name, expected $want_passed" >&2
        exit 1
    fi
    if [[ -n "$want_ignored" && "$ignored" -ne "$want_ignored" ]]; then
        echo "Miri ignored $ignored tests of $name, expected $want_ignored:" >&2
        grep -hE '^test .* \.\.\. ignored' "$logs"/* >&2 || true
        exit 1
    fi
    summary+=("$name: $passed passed, $ignored ignored, $((SECONDS - start)) s")
}

if [[ $custom -eq 1 ]]; then
    run_part "patina-core (filtered)" "" "" patina-core "${SUBSET[*]}"
else
    if [[ "$part" != gc ]]; then
        run_part "patina-core's subset" "$CORE_PASSED" "$CORE_IGNORED" \
            patina-core "${SUBSET[*]}"
    fi
    if [[ "$part" != core ]]; then
        run_part "patina-gc" "$GC_PASSED" "$GC_IGNORED" patina-gc "${GC_SPLIT[@]}"
    fi
fi
for line in "${summary[@]}"; do
    echo "Miri: $line ($flags)"
done
