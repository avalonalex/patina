#!/bin/sh
# Stands in for `patina` in smoke_gate.rs, which tests the CLI boundary:
# selection, backend forwarding, classified results, artifacts and exit status.
# Real Scheme drivers run in CI on both backends; comments in the drivers here
# supply controlled output.
backend=vm
previous=
for arg do
    if [ "$previous" = --diagnostics-file ]; then
        printf '%s\n' '{"protocol":"patina-diagnostics","version":1}' > "$arg"
    fi
    [ "$arg" != --tree-walker ] || backend=tree-walker
    program=$arg
    previous=$arg
done
[ "$backend" = "$SMOKE_TEST_BACKEND" ] || exit 90
case "$program" in
    *-self-check/probe.scm) exit 0 ;;
    */smoke.scm)
        sed -n 's/^;; stdout: //p' "$program"
        code=$(sed -n 's/^;; exit: //p' "$program")
        exit "${code:-0}"
        ;;
    *) echo 'Error: a non-smoke package was executed' >&2; exit 91 ;;
esac
