# Sourced by the lanes that can run on the VM's compiled tier (#1441;
# docs/TEST_ORGANIZATION.md, "The compiled tier"). They do where PATINA_JIT is
# set to anything but `off`:
#
#   PATINA_JIT=eager ./scripts/run_gc_zeal.sh
#
# LANE_BACKENDS is the backends that a lane runs, as flags: then the VM alone,
# since the tree-walker compiles nothing.
LANE_BACKENDS=("" "--tree-walker")
case "${PATINA_JIT:-}" in "" | off) ;; *) LANE_BACKENDS=("") ;; esac

# Fail unless what $1 runs is compiled, where PATINA_JIT asks for it. A lane
# that ran interpreted would pass, and so would one where only what a procedure
# does before its first call is compiled. So a recursion of 1,973 calls, each of
# which returns, has to leave compiled code under 100 times. PATINA_JIT_EXIT is
# left out of it, and has to be seen to make that code leave.
require_compiled_tier() {
    [ "${PATINA_JIT:-}" = eager ] || return 0
    local program want got
    program=$(mktemp)
    cat > "$program" <<'SCHEME'
(import (scheme base) (scheme write) (patina debug))
(define (fib n) (if (< n 2) n (+ (fib (- n 1)) (fib (- n 2)))))
(define (exits)
  (let ((s (jit-stats)))
    (apply + (map (lambda (k) (cond ((assq k s) => cdr) (else 0)))
                  '(call-exits return-exits other-exits)))))
(define before (exits))
(define answer (fib 15))
(define left (- (exits) before))
(write (list (cdr (assq 'tier (jit-stats))) answer
             (cond ((< left 100) 'stays) ((> left 1000) 'leaves) (else left))))
SCHEME
    for want in stays ${PATINA_JIT_EXIT:+leaves}; do
        got=$(
            [ "$want" = leaves ] || unset PATINA_JIT_EXIT
            unset PATINA_GC PATINA_GC_STRESS PATINA_GC_ZEAL
            "$1" "$program" 2>&1
        ) || true
        if [ "$got" != "(eager 610 $want)" ]; then
            echo "FAIL compiled tier: the probe wrote '$got', not '(eager 610 $want)'"
            rm -f "$program"
            return 1
        fi
    done
    rm -f "$program"
    echo "OK   compiled tier: calls and returns stay in compiled code${PATINA_JIT_EXIT:+, and leave when told to}"
}
