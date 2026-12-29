#!/usr/bin/env bash
# The tests of the VM's compiled tier (#1441, feature `jit`), with every body
# compiled at its first entry: CI's job "Compiled tier" runs both parts, on
# x86-64 Linux, arm64 Linux and macOS (docs/TEST_ORGANIZATION.md, "The compiled
# tier").
#
# Usage: scripts/run_compiled_tier_tests.sh debug|release
#
#   debug    the VM's own tests, the suite files, the control-flow matrix and
#            the escapes and re-entries around primitives, in a build with every
#            check, Cranelift's verifier and its checker of registers among them
#   release  the tier's own tests, the chibi suite, the collector's lanes and
#            the short steady-state rows, in the build that is shipped, whose
#            `cons` is compiled; and the collector's again in a build with its
#            checks, whose `cons` is not
#
# The release part replaces target/release/patina twice, and leaves the build
# with the checks there.
set -euo pipefail
cd "$(dirname "$0")/.."

# What each lane is to run under is said below, and nothing else.
unset PATINA_JIT_EXIT PATINA_JIT_STOP PATINA_GC_STRESS_INTERVAL

lane() {
    local start=$SECONDS
    echo "=== $*"
    env PATINA_JIT=eager "$@"
    echo "=== took $((SECONDS - start)) s"
}

case "${1:-}" in
    debug)
        export SKIP_CHIBI_TESTS=1
        lane cargo test -p patina-vm --features jit
        lane cargo test -p patina-tests --features patina-vm/jit \
            --test scheme_suite --test control_flow_matrix --test escape_from_primitive
        ;;
    release)
        bin=target/release/patina
        lane cargo test --release -p patina-vm --features jit --lib -- compiled_tests
        cargo build --release -p patina-repl --bin patina
        lane ./scripts/run_chibi_tests.sh
        # Every seventh test of compiled code fails.
        lane env PATINA_JIT_EXIT=7 ./scripts/run_chibi_tests.sh
        lane env PATINA_GC_STRESS_INTERVAL=1 ./scripts/run_gc_differential.sh "$bin"
        lane env PATINA_GC_STRESS_INTERVAL=1 PATINA_JIT_EXIT=7 ./scripts/run_gc_differential.sh "$bin"
        lane ./scripts/run_gc_zeal.sh "$bin" entry
        lane python3 scripts/run_steady_state.py --quick --jit eager
        cargo build --release -p patina-repl --bin patina --features patina-core/gc-check
        lane env PATINA_GC_STRESS_INTERVAL=1 ./scripts/run_gc_differential.sh "$bin"
        lane ./scripts/run_gc_zeal.sh "$bin" major
        ;;
    *)
        echo "usage: $0 debug|release" >&2
        exit 2
        ;;
esac
echo "OK   compiled tier: every lane of the $1 part passed"
