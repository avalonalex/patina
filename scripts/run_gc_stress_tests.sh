#!/usr/bin/env bash
# The per-PR GC stress lane (#626; docs/TEST_ORGANIZATION.md, "GC lanes"): the
# cargo test targets that exercise the collector, control flow and library
# loading, under PATINA_GC_STRESS=3, or a longer interval where 3 costs too
# much, in a build with the stale-reference checks, and the suite files'
# driver, scheme_suite.rs, at 32749. The interval counts polls since 5e.4
# (#1057), and counted allocations until then. The chibi
# lanes reach the collector only through the CLI and only with the chibi
# suite's programs; these targets drive it through the embedding API
# (Interpreter, Backend::eval, library loading from Rust) and with the shapes
# a GC bug has needed: an ephemeron holding a continuation (#130), an escape
# from a primitive, a continuation re-entered after a collection.
#
# Each target must pass, and must collect about as often as when it was
# measured: a lane that passes without collecting has tested nothing, and
# four have (#5, #164, #200, #201). The count is the record
# PATINA_GC_COUNT_DIR asks for (crates/patina-core/src/heap/gc.rs), one per
# process, which must also say the process ran under this interval. A row
# below holds two measured counts, at its interval and without stress (they
# are deterministic, and the same on macOS and Linux). The least a run may
# report is half the first, or, where a target's zeal halves keep its count
# without stress above that, midway between the two. So the minimum is always
# above what the target makes without stress, and a run the variable did not
# reach fails here even if the record went missing some other way. The most
# is twice the first: a run that makes more has outgrown its row, whose
# minimum would then let most of the collections go. Without that, a row
# lowered by mistake passed (#877).
#
# Each target must also run all its tests: none filtered out, and exactly the
# number pinned below. A run cut short or filtered still passes and can still
# collect, and a GC lane passed that way once, with the chibi suite run two
# assertions deep (#201). It was "at least" until #877, and five pins had
# fallen behind by one or two tests each. So a target that gains or loses a
# test needs its row changed in the same pull request.
#
# To measure a row again, run the lane, whose line for the target has the
# count at its interval; and for the one without stress run the target with
# PATINA_GC_COUNT_DIR=<an empty directory> alone, and read the file it writes.
#
# library_loading and macro_definition_env do nearly all their work inside
# library loads, which deferred collection for as long as a library's
# unevaluated body existed (ParsedLibrary's GcDeferGuard::holding), so
# library_loading's minimum was near zero. Since #677 a load the backend runs
# from outside any loop is rooted by its registry entry and collects inside
# its body and where it ends, so under stress these two collect inside their
# loads, and with rooted_loading they are what catches a root the loading
# entries miss.
#
# Which interval. Three polls is dense enough to collect inside most calls
# and costs these targets a few seconds each. Four poll millions of times, in
# deep recursion, in zeal halves or in long loops, so they run at 13 or 101,
# where each still collects about as often as it did when stress counted
# sixteen allocations (gc_tree_walker's deep recursion had not finished in
# 280 s at 7). scheme_suite.rs runs every tests/scheme file on both backends
# (under stress the type checker's typed/check-*.scm on the VM alone, since
# #1311: the tree-walker took longer for them than for all the others),
# more than a billion polls, most of them one file's,
# srfi/regex-graphemes.scm, which matches a regex with a large live heap of
# character sets. The intervals are odd, and mostly prime, so that a loop
# whose turns poll a round number of times is collected at more places than
# one.
#
# Run it against a check build: a debug build, as here, or release with
# `--features patina-tests/gc-check` passed through. CI's GC stress job
# runs it after `cargo test --all --lib --tests --no-run`, whose build it reuses: it
# names the workspace (`--workspace`), as that command does, so the features
# resolve the same and nothing recompiles.
#
# scheme_suite.rs has two rows, `scheme_suite:typed` for the typed library's
# files and `scheme_suite:rest` for the others: what follows the colon is what
# PATINA_SCHEME_SUITE tells the driver to run. To measure one without stress,
# set that variable too.
#
# Usage: scripts/run_gc_stress_tests.sh [--part targets|suite-typed|suite-rest] [extra cargo test arguments]
# --part runs one of the suite's rows, or every target but the suite: CI gives
# each part a job. In turn they reached the job's limit on a slow runner
# (#1359), and so did the suite's two halves (#1584). Without it, all run.
# (The arguments are a build's, such as `--release --features patina-tests/gc-check`; a test
# filter fails the tally)
set -euo pipefail

cd "$(dirname "$0")/.."

part=all
if [ "${1:-}" = --part ]; then
    part="${2:-}"
    case "$part" in
        targets|suite-typed|suite-rest) shift 2 ;;
        *) echo "error: --part takes targets, suite-typed or suite-rest, not '$part'" >&2; exit 2 ;;
    esac
fi

# This lane sets the one GC variable it means, and the suite's part; one left
# exported in the shell would change what it measures.
unset PATINA_GC PATINA_GC_STRESS PATINA_GC_ZEAL PATINA_GC_COUNT_DIR PATINA_SCHEME_SUITE
# Descriptor pressure posts a collection once min(128, soft RLIMIT_NOFILE / 4)
# file ports opened since the last one are still open (#607), so the soft
# limit decides when those collections come. Pin the threshold at 128, as
# any limit of 512 or more gives it: raise a lower one, such as the 256 a
# macOS shell starts with, to 1024, and leave a higher one as it is.
nofile=$(ulimit -Sn)
if [ "$nofile" != unlimited ] && [ "$nofile" -lt 512 ]; then
    ulimit -Sn 1024 || {
        echo "error: cannot raise the descriptor limit from $nofile to 1024 (hard limit $(ulimit -Hn))" >&2
        exit 1
    }
fi

# target, interval, collections at that interval, collections without
# stress, tests. All measured 2026-12-30 (#877, #1584), but for interpreter_api,
# macro_definition_env and vm_callprimitive, 2027-01-02 (#1640); what moved each count
# before that is in this file's history. No run checks the count without stress,
# which decides the minimum of gc_tree_walker, gc_vm and raise_site_matrix.
TARGETS=(
    "callability 3 5063 0 13"
    "control_flow_matrix 3 14092 0 3"
    "cps_features 3 9125 2 3"
    "ephemerons 3 31449 1018 44"
    "escape_from_primitive 3 63655 106 39"
    "finished_forms_release_code 3 8812 15 12"
    "gc_tree_walker 101 313342 246927 51"
    "gc_vm 13 124732 80182 66"
    "host_environments 101 120007 992 36"
    "hygiene_matrix 3 51795 3442 36"
    "interpreter_api 3 6756 8 30"
    "library_loading 3 285 0 9"
    "macro_definition_env 3 42966 65 73"
    "owned_handles 101 118852 14 9"
    "raise_site_matrix 3 168060 117312 7"
    "rooted_loading 3 2031 22 9"
    "vm_callprimitive 13 31935 3 32"
    "scheme_suite:rest 32749 45488 3684 13"
    "scheme_suite:typed 32749 78977 10361 13"
)

# The least that a run may report, from a row's two counts (the header).
minimum_of() {
    local stressed=$1 without=$2
    if [ $((stressed / 2)) -gt "$without" ]; then
        echo $((stressed / 2))
    else
        echo $(((stressed + without) / 2))
    fi
}

OUT=$(mktemp -d)
trap 'rm -rf "$OUT"' EXIT

fail=0
lane_start=$SECONDS
for entry in "${TARGETS[@]}"; do
    read -r row interval stressed without tests <<< "$entry"
    minimum=$(minimum_of "$stressed" "$without")
    target=${row%%:*}
    files=
    its_part=targets
    if [ "$row" != "$target" ]; then
        files=${row#*:}
        its_part=suite-$files
    fi
    [ "$part" = all ] || [ "$part" = "$its_part" ] || continue
    run="$OUT/$row"
    mkdir -p "$run/count"
    start=$SECONDS
    rc=0
    PATINA_GC_STRESS=$interval PATINA_GC_COUNT_DIR="$run/count" PATINA_SCHEME_SUITE=$files \
        cargo test --workspace --test "$target" "$@" > "$run/output.txt" 2>&1 || rc=$?
    took=$((SECONDS - start))
    problems=()

    if [ "$rc" -ne 0 ]; then
        problems+=("cargo test exited $rc")
    fi
    result=$(grep -E '^test result: ' "$run/output.txt" | tail -1 || true)
    if [ -z "$result" ]; then
        problems+=("no test result line")
    else
        passed=$(sed -n 's/^test result: [A-Za-z]*\. \([0-9]*\) passed;.*/\1/p' <<< "$result")
        filtered=$(sed -n 's/.*; \([0-9]*\) filtered out.*/\1/p' <<< "$result")
        if [ "${filtered:-x}" != 0 ]; then
            problems+=("${filtered:-an unknown number of} test(s) filtered out")
        fi
        if [ "${passed:-0}" -lt "$tests" ]; then
            problems+=("${passed:-no} test(s) passed, pinned $tests")
        elif [ "$passed" -gt "$tests" ]; then
            problems+=("$passed test(s) passed, pinned $tests: raise the pin in $0")
        fi
    fi

    # The test binary's own record, and any from processes it started; each
    # must have run under this interval.
    collections=0
    own=0
    for record in "$run"/count/gc-count.*; do
        [ -e "$record" ] || continue
        case "$(cat "$record")" in
            *" exe=$target-"*) own=1 ;;
        esac
        if ! grep -q " env=PATINA_GC_STRESS=$interval " "$record"; then
            problems+=("a process ran under another mode: $(cat "$record")")
        fi
        n=$(sed -n 's/.* collections=0*\([0-9][0-9]*\)$/\1/p' "$record")
        collections=$((collections + ${n:-0}))
    done
    if [ "$own" -eq 0 ]; then
        problems+=("no collection record from the test binary: PATINA_GC_COUNT_DIR never reached it")
    fi
    if [ "$collections" -lt "$minimum" ]; then
        problems+=("$collections collections, pinned minimum $minimum")
    elif [ "$collections" -gt $((2 * stressed)) ]; then
        problems+=("$collections collections, more than twice the $stressed pinned: measure its row in $0 again")
    fi

    line="$row at $interval: ${result#test result: }, $collections collections (minimum $minimum), ${took}s"
    if [ ${#problems[@]} -eq 0 ]; then
        echo "OK   $line"
    else
        echo "FAIL $line"
        for p in "${problems[@]}"; do echo "       $p"; done
        echo "       output (failures and panics):"
        grep -E 'panicked at|^test .* FAILED$|^failures:|^error' "$run/output.txt" | head -20 \
            | sed 's/^/         /' || true
        fail=1
    fi
done

echo ""
echo "GC stress lane, $part: $((SECONDS - lane_start))s"
exit $fail
