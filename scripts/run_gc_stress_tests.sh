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
# Each target must pass, and must report at least the number of collections
# pinned for it below: a lane that passes without collecting has tested
# nothing, and four have (#5, #164, #200, #201). The count is the record
# PATINA_GC_COUNT_DIR asks for (crates/patina-core/src/heap/gc.rs), one per
# process, which must also say the process ran under this interval. A
# minimum is half the count measured at its interval when it was pinned, or,
# where a target's zeal halves keep its count without stress above that,
# midway between its counts without stress and at its interval (the counts
# are deterministic), so every one is above what the target makes without
# stress, and a run the variable did not reach fails here even if the record
# went missing some other way. Lower a minimum only with a measurement.
#
# Each target must also run all its tests: none filtered out, and at least
# the number pinned below, which is how many it has. A run cut short or
# filtered still passes and can still collect, and a GC lane passed that way
# once, with the chibi suite run two assertions deep (#201). Raise a pin when
# a target gains tests; lower one only with the tests it lost.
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
# Usage: scripts/run_gc_stress_tests.sh [--part suite|targets] [extra cargo test arguments]
# --part runs scheme_suite.rs alone, or every target but it: CI gives each
# part a job, since the suite takes about as long as the rest and the two in
# turn reached the job's limit on a slow runner (#1359). Without it, all run.
# (The arguments are a build's, such as `--release --features patina-tests/gc-check`; a test
# filter fails the tally)
set -euo pipefail

cd "$(dirname "$0")/.."

part=all
if [ "${1:-}" = --part ]; then
    part="${2:-}"
    case "$part" in
        suite|targets) shift 2 ;;
        *) echo "error: --part takes suite or targets, not '$part'" >&2; exit 2 ;;
    esac
fi

# This lane sets the one GC variable it means; one left exported in the
# shell would change what it measures.
unset PATINA_GC PATINA_GC_STRESS PATINA_GC_ZEAL PATINA_GC_COUNT_DIR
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

# target, interval, minimum collections, tests. In the trailing comment, the
# count at that interval and, in parentheses, the count without stress. All
# of them were measured 2026-12-24 for 5e.4 (#1057), which moved stress from
# counting allocations to counting polls and so moved every one; what the
# pins were before, and which change moved each, is in this file's history.
# 5e.10 (#1057) took two tests from host_environments, with the adapter and
# the entries they tested. #887 gave hygiene_matrix a test and
# macro_definition_env six, and #1394 gave the second one more; both were
# measured again (2026-12-26). #1410 gave ephemerons four, and #1422
# vm_callprimitive two, measured 2026-12-27. #981 gave escape_from_primitive
# five and took one from gc_vm; both were measured again (2026-12-28).
# scheme_suite was measured again that day, with the type checker's files as
# #1311 left them and on the VM alone under stress.
# #1066 gave escape_from_primitive four, measured 2026-12-29, and #1503
# three, measured the same day, and scheme_suite one that collects nothing.
# #1517 has seven of its tests ask the tree-walker too (the same day).
# #1447 gave macro_definition_env one, measured that day too.
# #640 gave ephemerons one and has another ask the tree-walker too, measured
# 2026-12-30.
# A minimum is half its count, but gc_tree_walker's, gc_vm's and
# raise_site_matrix's, which are midway between their two.
TARGETS=(
    "callability 3 1866 13"                   # 3733 (0)
    "control_flow_matrix 3 4792 3"            # 9584 (0)
    "cps_features 3 4266 3"                   # 8532 (2)
    "ephemerons 3 14987 39"                   # 29975 (494)
    "escape_from_primitive 3 30792 39"        # 61584 (106)
    "finished_forms_release_code 3 4211 12"   # 8423 (15)
    "gc_tree_walker 101 251861 49"            # 283986 (219736)
    "gc_vm 13 102063 66"                      # 124319 (79808)
    "host_environments 101 59855 34"          # 119711 (762)
    "hygiene_matrix 3 16037 34"               # 32075 (2197)
    "interpreter_api 3 2298 28"               # 4596 (8)
    "library_loading 3 100 9"                 # 201 (0): see the header
    "macro_definition_env 3 20654 70"         # 41308 (68): see the header
    "owned_handles 101 59419 9"               # 118838 (14)
    "raise_site_matrix 3 135495 7"            # 159549 (111441)
    "rooted_loading 3 645 9"                  # 1291 (22)
    "vm_callprimitive 13 12462 25"            # 24925 (3)
    "scheme_suite 32749 43597 12"             # 87195 (12226)
)

OUT=$(mktemp -d)
trap 'rm -rf "$OUT"' EXIT

fail=0
lane_start=$SECONDS
for entry in "${TARGETS[@]}"; do
    read -r target interval minimum tests <<< "$entry"
    case "$part:$target" in
        suite:scheme_suite|all:*) ;;
        suite:*|targets:scheme_suite) continue ;;
    esac
    run="$OUT/$target"
    mkdir -p "$run/count"
    start=$SECONDS
    rc=0
    PATINA_GC_STRESS=$interval PATINA_GC_COUNT_DIR="$run/count" \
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
    fi

    line="$target at $interval: ${result#test result: }, $collections collections (minimum $minimum), ${took}s"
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
