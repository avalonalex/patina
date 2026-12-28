#!/usr/bin/env bash
# GC differential lane (docs/GC_DESIGN.md §11): the chibi suite must produce
# identical output with GC opted out (PATINA_GC=0), under the default adaptive
# mode, and under GC stress, on both backends. Any divergence is a
# lost root or a reclamation bug, never an acceptable difference.
#
# Two things are normalised away before comparing, and only two: the ANSI colour
# codes (chibi test) emits, and the wall-clock duration it prints per section.
# The duration is genuinely nondeterministic -- two runs of the *same* binary
# differ -- so leaving it in would make the lane fail always rather than never.
# Everything else, including every pass/fail count and every reported value, is
# compared exactly.
#
# Then the lent load (#948): a library loaded at a running program's call,
# whose body runs on the one nested loop that collects, the VM's, with the
# driver its load stub's `LoadLibraryAtCall` lends; the same values in each
# mode, and on the VM a stress run that collects in the load.
#
# Usage: scripts/run_gc_differential.sh [path-to-patina-binary]
# Default binary: target/release/patina (build it first).
#
# Run against a build with the stale-reference checks (#621) when touching GC
# internals: a debug build, or release built with
# `--features patina-core/gc-check`. A plain release build turns a
# use-after-free into a confusing type error at an unrelated call site, or
# into nothing at all once the slot is reused, while a check build panics at
# the first use of the stale value, or at the next collection that reaches
# it. CI's release lane runs the check build at stress 1, every poll.
set -euo pipefail

# Apply before bootstrap, including the generated reclamation probes below.
export PATINA_ISOLATED_LIBRARIES=1
# Each run sets the one GC variable it means, so clear all three first. Zeal
# wins over stress and stress over PATINA_GC=0 (GcMode::from_env): one left
# exported in the shell would turn the GC-off reference run into a collecting
# one, and the comparison would prove nothing.
unset PATINA_GC PATINA_GC_STRESS PATINA_GC_ZEAL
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

# How often the stress lane collects, in polls (5e.4, #1057; allocations
# until then): the VM's interval. The VM polls at a closure's entry and where
# a call returns through the machine, the tree-walker at every step of its
# trampoline, several to each of those, so its interval is seven times the
# VM's; with the VM's own it takes the lane several times as long.
#
# `1` collects at every poll and is the most thorough setting. CI's release
# lane runs it, on the gc-check build, where it costs a few minutes; the
# default is for a debug build. An odd interval, so that a loop whose turns
# poll an even number of times is collected at more places than one.
STRESS_VM="${PATINA_GC_STRESS_INTERVAL:-5}"
SUITE=scheme_tests/chibi/r7rs-tests.scm
# The suite reports through (chibi test), which Patina supplies from test-lib/
# rather than bundling (see test-lib/README.md).
SUPPLIED=(-A test-lib)
# -k so the suite reaches its tally even if an error escapes to top level; each
# lane's status is captured below and still fails the lane.
RUN_ARGS=(-k "${SUPPLIED[@]}")

# Every lane must show the framework's grand total, and the *expected* total,
# before anything is diffed.
#
# This lane compares runs for *equality*, so it passes hardest when both sides
# fail the same way. Measured: with the -A above removed, patina reports
# `Library (chibi test) not found`, keeps evaluating, emits 4537 deterministic
# lines and exits 0 -- so all three lanes are byte-identical, every diff below
# reports OK, and the job goes green having exercised no GC behaviour at all.
# A missing root is only the cheapest way to reach that state; a suite that
# aborts midway reaches it too, which is why this asserts the tally rather
# than the directory.
#
# And the tally alone is still not enough: (chibi test) honours TEST_FILTER /
# TEST_GROUP_FILTER / TEST_GROUP_REMOVE from the environment, and a truncated
# suite file has the same effect, so a two-assertion run also prints a
# well-formed "2 out of 2 ... tests passed" and diffs clean. Pin the count, as
# run_chibi_tests.sh does with EXPECTED_TOTAL and for the same reason. Update
# both deliberately when the suite grows.
EXPECTED_TOTAL=1226
assert_suite_ran() {
    local label="$1" file="$2" total
    total=$(awk '/^[0-9]+ out of [0-9]+ .*tests passed/ { print $4; exit }' "$file")
    if [ -z "$total" ]; then
        echo "FAIL $label: no suite tally in the output -- the run did not"
        echo "     complete, so comparing it to another lane proves nothing."
        head -3 "$file"
        return 1
    fi
    if [ "$total" -ne "$EXPECTED_TOTAL" ]; then
        echo "FAIL $label: suite reported $total tests, expected $EXPECTED_TOTAL."
        echo "     A filtered or truncated run diffs clean while exercising"
        echo "     almost nothing, so the count is pinned, not just its presence."
        return 1
    fi
    return 0
}
OUT=$(mktemp -d)
trap 'rm -rf "$OUT"' EXIT

# Strip colour, and blank the per-section duration -- the only nondeterministic
# field in the output.
normalise() {
    sed -e 's/\x1b\[[0-9;]*m//g' \
        -e 's/ in [0-9][0-9.e-]* seconds\./ in TIME seconds./'
}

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
# collection at each of thousands of polls (22,056, 2026-12-24), against
# the two `(gc)`s of the default mode. At stress 5 the floor is a fifth of it.
LENT_FLOOR=1000

fail=0
for backend_flag in "${LANE_BACKENDS[@]}"; do
    name=${backend_flag:-"vm"}
    name=${name#--}
    STRESS=$STRESS_VM
    if [ "$name" = tree-walker ]; then STRESS=$((STRESS_VM * 7)); fi

    # Each lane's status is captured rather than left to `set -e`: the tally
    # check below says why a run failed, which an abort at this line would not,
    # and a status that is non-zero after a full tally, such as a crash on the
    # way out or an error -k carried on past, still fails the lane after it.
    rc_off=0 rc_default=0 rc_stress=0
    PATINA_GC=0 "$BIN" $backend_flag "${RUN_ARGS[@]}" "$SUITE" 2>&1 | normalise > "$OUT/$name-off.txt" || rc_off=$?
    "$BIN" $backend_flag "${RUN_ARGS[@]}" "$SUITE" 2>&1 | normalise > "$OUT/$name-default.txt" || rc_default=$?
    PATINA_GC_STRESS="$STRESS" "$BIN" $backend_flag "${RUN_ARGS[@]}" "$SUITE" 2>&1 | normalise > "$OUT/$name-stress.txt" || rc_stress=$?

    for lane in off default stress; do
        assert_suite_ran "$name $lane lane" "$OUT/$name-$lane.txt" || fail=1
        rc_var="rc_$lane"
        if [ "${!rc_var}" -ne 0 ]; then
            echo "FAIL $name $lane lane: patina exited ${!rc_var}"
            fail=1
        fi
    done

    for lane in default stress; do
        if diff -u "$OUT/$name-off.txt" "$OUT/$name-$lane.txt" > "$OUT/diff.txt"; then
            echo "OK   $name $lane lane: byte-identical to GC-off"
        else
            echo "FAIL $name $lane lane diverges from GC-off:"
            head -40 "$OUT/diff.txt"
            fail=1
        fi
    done

    # The lanes above prove nothing if collection never ran (a broken env-var
    # path would pass vacuously): assert both the stress lane and the default
    # adaptive mode actually collect and reclaim on churn workloads. Each
    # proof is in bytes (#606), and each requires `bytes-reclaimed` to have
    # grown, which only a collection that freed something does, so none can
    # pass without collecting.
    #
    # The stress proof: 20000 conses, each garbage at once, under stress.
    # What they allocated must have been reclaimed, to within the last
    # interval's worth, by more than a thousand collections: at a debug
    # lane's 5 and 35 it made 4,001 and 6,286 (2026-12-24). Measured as
    # deltas across the churn, both read by one form, so neither the
    # bootstrap's own allocation, which grows whenever lib/scheme grows, nor
    # a form's compiling, which allocates about 100 KB and reaches no poll,
    # is what is being bounded.
    cat > "$OUT/churn-stress.scm" <<'EOF'
(import (scheme base) (scheme write) (scheme process-context) (patina debug))
(define (churn n) (if (> n 0) (begin (cons n n) (churn (- n 1)))))
(define (judge before stats)
  (let* ((delta (lambda (key) (- (cdr (assq key stats)) (cdr (assq key before)))))
         (collections (delta 'collections))
         (allocated (delta 'bytes-allocated))
         (reclaimed (delta 'bytes-reclaimed)))
    (if (and (> collections 1000) (> reclaimed 0) (>= (* 10 reclaimed) (* 9 allocated)))
        (begin (display "stress reclamation ok: ") (write collections)
               (display " collections reclaimed ") (write reclaimed)
               (display " of the ") (write allocated)
               (display " bytes 20000 churned conses allocated") (newline))
        (begin (display "STRESS RECLAMATION BROKEN (reclaimed ") (write reclaimed)
               (display " of ") (write allocated) (display " bytes): ")
               (write stats) (newline)
               (exit 1)))))
(define (prove before) (churn 20000) (judge before (gc-stats)))
(prove (gc-stats))
EOF
    if PATINA_GC_STRESS="$STRESS" "$BIN" $backend_flag "$OUT/churn-stress.scm"; then
        echo "OK   $name stress reclamation proof"
    else
        echo "FAIL $name stress lane did not actually collect"
        fail=1
    fi

    # The default-mode proof: 20000 vectors of 1000 elements, each garbage at
    # once, about 160 MB. The adaptive trigger counts bytes, so the default
    # mode must have collected on its own, reclaimed most of it, and kept
    # what the heap holds (`committed-bytes`) under a quarter of what the
    # churn allocated. A trigger that counted objects would not collect at
    # all: 20000 allocations are under its old floor of 65536 (#606).
    cat > "$OUT/churn-default.scm" <<'EOF'
(import (scheme base) (scheme write) (scheme process-context) (patina debug))
(define before (gc-stats))
(define (churn n) (if (> n 0) (begin (make-vector 1000 n) (churn (- n 1)))))
(churn 20000)
(let* ((stats (gc-stats))
       (delta (lambda (key) (- (cdr (assq key stats)) (cdr (assq key before)))))
       (collections (delta 'collections))
       (allocated (delta 'bytes-allocated))
       (reclaimed (delta 'bytes-reclaimed))
       (committed (cdr (assq 'committed-bytes stats))))
  (if (and (> collections 0) (> reclaimed 0)
           (>= (* 2 reclaimed) allocated) (< (* 4 committed) allocated))
      (begin (display "default-mode reclamation ok: ") (write collections)
             (display " collections reclaimed ") (write reclaimed)
             (display " of ") (write allocated)
             (display " bytes, ") (write committed)
             (display " committed") (newline))
      (begin (display "DEFAULT MODE DID NOT COLLECT: ") (write stats) (newline)
             (exit 1))))
EOF
    if "$BIN" $backend_flag "$OUT/churn-default.scm"; then
        echo "OK   $name default-mode reclamation proof"
    else
        echo "FAIL $name default mode did not collect on its own"
        fail=1
    fi

    # The lent load (#948), in the three modes: the same values in each,
    # and on the VM a stress run that collects in the load.
    run="$OUT/$name-lent-load"
    write_lent_load "$run"
    # The runs are made from the program's directory, so the binary by an
    # absolute path.
    case "$BIN" in
        /*) lent_bin=$BIN ;;
        *) lent_bin=$PWD/$BIN ;;
    esac
    lent_ok=1
    for lane in off default stress; do
        rc=0
        case $lane in
            off) (cd "$run" && PATINA_GC=0 "$lent_bin" $backend_flag -A . lent-load.scm) > "$run/$lane.txt" 2>&1 || rc=$? ;;
            default) (cd "$run" && "$lent_bin" $backend_flag -A . lent-load.scm) > "$run/$lane.txt" 2>&1 || rc=$? ;;
            stress) (cd "$run" && PATINA_GC_STRESS="$STRESS" "$lent_bin" $backend_flag -A . lent-load.scm) \
                        > "$run/$lane.txt" 2>&1 || rc=$? ;;
        esac
        if [ "$rc" -ne 0 ] || [ "$(head -1 "$run/$lane.txt")" != "$LENT_EXPECTED" ]; then
            echo "FAIL $name lent load, $lane lane: exited $rc, wrote '$(head -1 "$run/$lane.txt")'"
            tail -5 "$run/$lane.txt"
            lent_ok=0
        fi
    done
    during=$(sed -n "s/^$LENT_MARK \([0-9][0-9]*\)$/\1/p" "$run/stress.txt")
    floor=$((LENT_FLOOR / STRESS))
    if [ "$name" = vm ] && { [ -z "$during" ] || [ "$during" -lt "$floor" ]; }; then
        echo "FAIL $name lent load: ${during:-no} collections during the load under stress $STRESS," \
             "want at least $floor"
        lent_ok=0
    fi
    if [ "$lent_ok" -eq 1 ]; then
        echo "OK   $name lent load: the same values in the three lanes, ${during:-no} collections" \
             "during the load under stress"
    else
        fail=1
    fi
done

exit $fail
