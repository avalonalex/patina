#!/usr/bin/env bash
# GC zeal lane (#625, docs/GC_DESIGN.md §11): the control-flow suite files must
# produce identical output with GC off (PATINA_GC=0) and under zeal
# (PATINA_GC_ZEAL=entry), which collects at every outermost safe point,
# allocation or not, on both backends.
#
# Zeal collects at every poll a collection may run at: on the VM every
# frame's entry and generic call's return (#700), on the tree-walker every
# trampoline step. So every pc a collection can run at has its liveness map
# checked. Stress collects there too at an interval of 1, since it counts
# polls (5e.4, #1057), and the differential's release lane runs the chibi
# suite so on the VM; `major`, CI's mode here, adds the heap verifier around
# every collection. Run it against a check build, where retirement fills each
# register a map calls dead with DEAD_SLOT and the VM panics on reading one:
# a debug build, or release built with `--features patina-core/gc-check`.
# CI's zeal job runs the release check build.
#
# The verifier walks the heap twice a collection, so the lane runs on a
# subset, never the whole chibi suite: the files of
# crates/patina-tests/tests/scheme/control/ except tail-recursion.scm, whose
# long loops that allocate little collect on every iteration (277 s on the VM
# and 627 s on the tree-walker by itself, against 176 s and 275 s for the
# other ten files together, measured while the VM still polled before every
# instruction).
#
# Before the lane, a probe checks that the binary honours zeal at all: the
# loop of `crates/patina-repl/tests/gc_zeal.rs`, 1000 iterations that
# allocate nothing, must collect at least 1000 times under zeal and fewer
# than 100 times with no GC variable set, on both backends, or the script
# fails before the lane starts. The lane's own check cannot tell: each run
# must have collected (the script appends a form to each file that writes the
# run's collection count, checks it is non-zero under zeal, and removes that
# line before comparing), but every file collects at least once under the
# default GC too, while it loads SRFI 64, so a binary that ignored
# PATINA_GC_ZEAL would pass it. The probe also fails a zeal mode that had
# decayed into stress, which collects only after allocations. gc_zeal.rs runs
# the same loop in ci.yml's Test Suite, against that job's binary rather than
# the one this lane tests; keep the two programs the same.
#
# After the suite files, the lent load (#948): a library loaded at a running
# program's call, whose body runs on the one nested loop that collects, the
# VM's, with the driver its load stub's `LoadLibraryAtCall` lends. GC-off and
# zeal must write the same values, and on the VM zeal must collect in the
# load at least LENT_FLOOR times.
#
# The mode is `entry` unless the second argument says `major`
# (PATINA_GC_ZEAL=major, 5a.9 on #1053): the same trigger, with the verifier
# walking the heap before and after every collection (Q-Z1 (b), the owner's
# ruling of 2026-12-15; crates/patina-core/src/heap/verify.rs), which panics,
# and so fails the run, on a reference to a freed or reused slot. Its walks
# read the stale-reference checks, so it needs the check build too.
#
# The zeal runs of the suite files and of the lent load also set
# PATINA_GC_PROTECT_FREE=1 (5b.1, #1054; PRD/GC_PRD.md §16): at the end of
# each major the collector protects PROT_NONE every 4 MiB run of blocks that
# are all free, so a stale reference into one faults where it is read. It is
# a single-interpreter lane's detector: each run here is one interpreter in
# one process. The check build is needed for it too. Core's pairs are in the
# blocks since 5b.5 (#1054), so a run of blocks the pairs left protects.
#
# Under `major` the VM runs each file once more, on a generational heap
# (PATINA_GC_GENERATIONAL=1, GC stage 7a, #1492) with the verifier on around a
# collection at every 64th poll: a store of a young object into an old one that
# the write barrier did not log fails the run. No shipped heap is generational,
# so nothing else in CI runs whole programs through the barrier.
#
# Usage: scripts/run_gc_zeal.sh [path-to-patina-binary] [entry|major]
# Default binary: target/release/patina (build it first).
set -euo pipefail

export PATINA_ISOLATED_LIBRARIES=1
# Each run sets the one GC variable it means, so clear all three first. Zeal
# wins over stress and stress over PATINA_GC=0 (GcMode::from_env): one left
# exported in the shell would turn the GC-off reference run into a collecting
# one, and the comparison would prove nothing.
unset PATINA_GC PATINA_GC_STRESS PATINA_GC_ZEAL PATINA_GC_VERIFY PATINA_GC_VERIFY_ROOTS PATINA_GC_PROTECT_FREE
unset PATINA_GC_GENERATIONAL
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

cd "$(dirname "$0")/.."
BIN="${1:-target/release/patina}"
. scripts/compiled_tier.sh
require_compiled_tier "$BIN"
MODE="${2:-entry}"
case "$MODE" in
    entry | major) ;;
    *)
        echo "error: the zeal lane runs \`entry\` or \`major\`, not '$MODE'" >&2
        exit 2 ;;
esac
# The files run from a scratch directory, since SRFI 64 writes its log into
# the working directory.
case "$BIN" in
    /*) ;;
    *) BIN="$PWD/$BIN" ;;
esac
SUBSET=crates/patina-tests/tests/scheme/control
EXCLUDE=tail-recursion.scm
MARK="gc-zeal-lane collections:"

# What a check build alone takes: `PROT_NONE` on wholly free runs (5b.1).
PROTECT=()
case "$("$BIN" --version)" in
    *"(gc-check)") PROTECT=(PATINA_GC_PROTECT_FREE=1) ;;
    *) echo "warning: $BIN is not a check build: a retired register read by mistake"
       echo "         reads as a legal value there instead of panicking." ;;
esac

OUT=$(mktemp -d)
trap 'rm -rf "$OUT"' EXIT

# The probe: gc_zeal.rs's loop, which allocates nothing, writing the
# collections it ran through, measured by `gc-stats` before and after it.
PROBE_ITERATIONS=1000
PROBE_DEFAULT_MAX=100
PROBE="(import (scheme base) (scheme write) (patina debug))
(define (spin n) (if (> n 0) (spin (- n 1))))
(define (collections) (cdr (assq 'collections (gc-stats))))
(define before (collections))
(spin $PROBE_ITERATIONS)
(define after (collections))
(write (- after before))
(newline)"
mkdir -p "$OUT/probe"
printf '%s\n' "$PROBE" > "$OUT/probe/spin.scm"

# Run the probe on the backend that $1 selects ("" for the VM), with the GC
# variables given in the remaining arguments (none for the default GC).
run_probe() {
    local backend_flag=$1
    shift
    (cd "$OUT/probe" && env "$@" "$BIN" $backend_flag spin.scm) \
        2> "$OUT/probe/stderr.txt"
}

probe_fail=0
for backend_flag in "${LANE_BACKENDS[@]}"; do
    name=${backend_flag:-"vm"}
    name=${name#--}
    ok=1 zeal="" default=""
    for mode in zeal default; do
        rc=0
        if [ "$mode" = zeal ]; then
            count=$(run_probe "$backend_flag" PATINA_GC_ZEAL="$MODE") || rc=$?
            vars="PATINA_GC_ZEAL=$MODE"
        else
            count=$(run_probe "$backend_flag") || rc=$?
            vars="no GC variable"
        fi
        if [ "$rc" -ne 0 ]; then
            echo "FAIL zeal probe, $name: the run under $vars exited $rc"
            tail -5 "$OUT/probe/stderr.txt"
            ok=0
            continue
        fi
        case "$count" in
            "" | *[!0-9]*)
                echo "FAIL zeal probe, $name: the run under $vars printed '$count', not a count"
                ok=0
                continue ;;
        esac
        if [ "$mode" = zeal ]; then
            zeal=$count
            if [ "$count" -lt "$PROBE_ITERATIONS" ]; then
                echo "FAIL zeal probe, $name: $count collections under $vars across" \
                     "$PROBE_ITERATIONS iterations that allocate nothing, want at least" \
                     "$PROBE_ITERATIONS; $BIN is not honouring zeal, and the lane would" \
                     "test some other mode"
                ok=0
            fi
        else
            default=$count
            if [ "$count" -ge "$PROBE_DEFAULT_MAX" ]; then
                echo "FAIL zeal probe, $name: $count collections with $vars, want fewer" \
                     "than $PROBE_DEFAULT_MAX; the loop allocates, or the default GC" \
                     "collects without allocations, and the probe cannot tell zeal from it"
                ok=0
            fi
        fi
    done
    if [ "$ok" -eq 1 ]; then
        echo "OK   zeal probe, $name: $zeal collections under zeal, $default with no GC variable"
    else
        probe_fail=1
    fi
done
if [ "$probe_fail" -ne 0 ]; then
    echo "FAIL the zeal probe failed, so the lane would not be testing zeal; not running it"
    exit 1
fi

# The lent load (#948): a program whose `environment` call loads a library
# whose body captures and re-enters a continuation, escapes a `dynamic-wind`,
# raises into a `guard`, calls `(gc)`, loads another library through a
# nested `environment`, and churns vectors. On the VM the load runs with the
# driver its load stub's `LoadLibraryAtCall` lends, so it collects; the
# tree-walker's load at a call stays deferred for good. The program writes
# what the body computed, compared across the runs, and the collections
# during the load, which the lane holds to its floor on the VM.
LENT_MARK="lent-load collections during the load:"
write_lent_load() {
    local dir=$1
    mkdir -p "$dir/lent"
    cat > "$dir/lent/inner.sld" <<'SCHEME'
(define-library (lent inner)
  (export inner)
  (import (scheme base))
  (begin
    (define inner
      (let loop ((i 0) (kept '()))
        (if (= i 2000)
            (length kept)
            (loop (+ i 1) (if (= 0 (modulo i 100)) (cons (make-vector 4 i) kept) kept)))))))
SCHEME
    cat > "$dir/lent/body.sld" <<'SCHEME'
(define-library (lent body)
  (export results during)
  (import (scheme base) (scheme eval) (patina debug))
  (begin
    (define (collections) (cdr (assq 'collections (gc-stats))))
    (define at-start (collections))
    (define reentered
      (let ((n 0) (k #f) (acc '()))
        (let ((v (call/cc (lambda (c) (set! k c) 0))))
          (set! acc (cons (vector v (make-vector 8 v)) acc))
          (set! n (+ n 1))
          (if (< n 5) (k n) (map (lambda (p) (vector-ref p 0)) acc)))))
    (define wound
      (let ((trail '()))
        (call/cc
         (lambda (out)
           (dynamic-wind (lambda () (set! trail (cons 'in trail)))
                         (lambda () (gc) (out 'escaped))
                         (lambda () (set! trail (cons 'out trail))))))
        (reverse trail)))
    (define caught
      (guard (e ((symbol? e) (list 'caught e)))
        (let ((v (make-vector 10 0))) (gc) (raise 'boom))))
    (define nested (eval 'inner (environment '(lent inner))))
    (define churned
      (let loop ((i 0) (last #f))
        (if (= i 20000) (vector-ref last 0) (loop (+ i 1) (make-vector 16 i)))))
    (define results (list reentered wound caught nested churned))
    (define during (- (collections) at-start))))
SCHEME
    cat > "$dir/lent-load.scm" <<SCHEME
(import (scheme base) (scheme eval) (scheme write) (patina debug))
(define e (environment '(lent body)))
(write (eval 'results e))
(newline)
(display "$LENT_MARK ")
(write (eval 'during e))
(newline)
SCHEME
}
LENT_EXPECTED="((4 3 2 1 0) (in out) (caught boom) 20 19999)"
# The fewest collections the VM's lent load runs under zeal or stress 1: a
# collection at each of thousands of polls (22,056, 2026-12-24), against the
# two `(gc)`s of the default mode.
LENT_FLOOR=1000

# The suffix that reports the run's collections, after the file's own forms.
FOOTER="(import (scheme base) (scheme write) (patina debug))
(display \"$MARK \")
(write (cdr (assq 'collections (gc-stats))))
(newline)"

files=()
for file in "$SUBSET"/*.scm; do
    [ "$(basename "$file")" = "$EXCLUDE" ] && continue
    files+=("$file")
done
if [ "${#files[@]}" -eq 0 ]; then
    echo "FAIL no suite files under $SUBSET"
    exit 1
fi

fail=0
for backend_flag in "${LANE_BACKENDS[@]}"; do
    name=${backend_flag:-"vm"}
    name=${name#--}
    for file in "${files[@]}"; do
        base=$(basename "$file" .scm)
        run="$OUT/$name-$base"
        mkdir -p "$run"
        { cat "$file"; printf '\n%s\n' "$FOOTER"; } > "$run/$base.scm"

        rc_off=0 rc_zeal=0
        (cd "$run" && PATINA_GC=0 "$BIN" $backend_flag "$base.scm") \
            > "$run/off.txt" 2>&1 || rc_off=$?
        start=$SECONDS
        (cd "$run" && env PATINA_GC_ZEAL="$MODE" "${PROTECT[@]+"${PROTECT[@]}"}" "$BIN" $backend_flag "$base.scm") \
            > "$run/zeal.txt" 2>&1 || rc_zeal=$?
        took=$((SECONDS - start))
        lanes=(off zeal)
        if [ "$MODE" = major ] && [ "$name" = vm ]; then
            lanes+=(barrier)
            rc_barrier=0
            (cd "$run" && PATINA_GC_STRESS=64 PATINA_GC_VERIFY=1 PATINA_GC_GENERATIONAL=1 "$BIN" "$base.scm") \
                > "$run/barrier.txt" 2>&1 || rc_barrier=$?
        fi

        label="$name $base"
        ok=1
        for lane in "${lanes[@]}"; do
            rc_var="rc_$lane"
            if [ "${!rc_var}" -ne 0 ]; then
                echo "FAIL $label: the $lane run exited ${!rc_var}"
                tail -5 "$run/$lane.txt"
                ok=0
            fi
            # The SRFI 64 summary: the runner ran and reached its end. Not
            # anchored: a file's own output may leave a line unfinished.
            if ! grep -q '# of expected passes' "$run/$lane.txt"; then
                echo "FAIL $label: the $lane run printed no SRFI 64 summary"
                ok=0
            fi
        done
        grep -v "^$MARK " "$run/off.txt" > "$run/off.cmp" || true
        for lane in "${lanes[@]:1}"; do
            count=$(sed -n "s/^$MARK \([0-9][0-9]*\)$/\1/p" "$run/$lane.txt")
            if [ -z "$count" ] || [ "$count" -eq 0 ]; then
                echo "FAIL $label: the $lane run reported ${count:-no} collections"
                ok=0
            fi
            [ "$lane" = zeal ] && collections=$count
            grep -v "^$MARK " "$run/$lane.txt" > "$run/$lane.cmp" || true
            if ! diff -u "$run/off.cmp" "$run/$lane.cmp" > "$run/diff.txt"; then
                echo "FAIL $label: the $lane run diverges from GC-off:"
                head -40 "$run/diff.txt"
                ok=0
            fi
        done
        if [ "$ok" -eq 1 ]; then
            echo "OK   $label: byte-identical to GC-off, $collections collections, ${took}s"
        else
            fail=1
        fi
    done

    # The lent load, GC-off against zeal.
    run="$OUT/$name-lent-load"
    write_lent_load "$run"
    rc_off=0 rc_zeal=0
    (cd "$run" && PATINA_GC=0 "$BIN" $backend_flag -A . lent-load.scm) > "$run/off.txt" 2>&1 || rc_off=$?
    (cd "$run" && env PATINA_GC_ZEAL="$MODE" "${PROTECT[@]+"${PROTECT[@]}"}" "$BIN" $backend_flag -A . lent-load.scm) > "$run/zeal.txt" 2>&1 || rc_zeal=$?
    label="$name lent-load"
    ok=1
    for lane in off zeal; do
        rc_var="rc_$lane"
        if [ "${!rc_var}" -ne 0 ]; then
            echo "FAIL $label: the $lane run exited ${!rc_var}"
            tail -5 "$run/$lane.txt"
            ok=0
        fi
        if [ "$(head -1 "$run/$lane.txt")" != "$LENT_EXPECTED" ]; then
            echo "FAIL $label: the $lane run wrote '$(head -1 "$run/$lane.txt")', not '$LENT_EXPECTED'"
            ok=0
        fi
    done
    during=$(sed -n "s/^$LENT_MARK \([0-9][0-9]*\)$/\1/p" "$run/zeal.txt")
    if [ "$name" = vm ] && { [ -z "$during" ] || [ "$during" -lt "$LENT_FLOOR" ]; }; then
        echo "FAIL $label: ${during:-no} collections during the load under zeal, want at least" \
             "$LENT_FLOOR: the lent load is not collecting"
        ok=0
    fi
    if [ "$ok" -eq 1 ]; then
        echo "OK   $label: the values GC-off wrote, ${during:-no} collections during the load"
    else
        fail=1
    fi
done

exit $fail
