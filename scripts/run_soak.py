#!/usr/bin/env python3
"""The nightly soak (PRD/GC_PRD.md §17.4, "Soak"; #1053, item 5a.13).

An hour of a REPL-like loop, slope-tested per major. The runner starts the
REPL (`patina -i`) and writes rounds of top-level forms to its standard input
until the time is up, then closes it. Each round is a mix of the shapes the
steady-state lane (scripts/run_steady_state.py) holds green one at a time:
procedures, records and a library defined again, `eval`'d lambdas, `guard`,
escapes through `dynamic-wind`, `parameterize`, string ports, bignums,
bytevectors, SRFI 69 and weak SRFI 125 tables, ephemerons, a macro use, and
a list of strings built and dropped, which paces the collections. It names
no fresh symbol and no unbound variable, whose shapes were red when it was
written (`sym-churn`'s and `unbound-ref`'s, green since 5c.6 on #1055). Since
5c.9 each round also expands a macro that introduces a top-level definition,
`hidden-define`'s shape, whose definitions a collection releases once the
next round's has taken their place.

`PATINA_GC_LOG` gives L (`live_bytes` plus `external_bytes`) after every
collection. The collector is whole-heap, so each collection is a major.
Majors in the first quarter of the run are warm-up and are not tested. Over
the rest, the slope is the Theil–Sen estimate of L against the major's
number, and the growth is the slope times the number of majors tested:

  growth <= max(1 MiB, 5% of the median L)

The lane also fails when a run:

- exits non-zero, or passes the resident-size cap;
- prints an `Error:` line;
- tests fewer than MIN_MAJORS majors, which would make the slope vacuous;
- has a REPL that stopped reading.

`--plant BYTES` adds one form to every round that keeps a string of BYTES
characters. It is a leak with a known size, to show that the lane fails on a
slope. The smallest leak per round the lane can see is the tolerance over the
rounds the tested window spans; the summary prints it.

usage: run_soak.py [--minutes 60] [--backend vm|tree-walker|both]
                   [--binary PATH] [--plant BYTES] [--out DIR]
"""
import argparse
import csv
import os
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MIB = 1 << 20
KIB = 1 << 10
BACKENDS = ('vm', 'tree-walker')
# Majors before this fraction of the run are warm-up.
WARMUP = 0.25
# Fewer tested majors than this make the slope vacuous, and fail.
MIN_MAJORS = 50
# The tolerance on the growth over the tested window.
TOLERANCE_FLOOR = MIB
TOLERANCE_SHARE = 0.05
# Theil–Sen over at most this many points, evenly strided.
SLOPE_POINTS = 1500

PRELUDE = r"""
(import (scheme base) (scheme write) (scheme eval) (scheme repl) (scheme char)
        (srfi 69) (only (srfi 124) make-ephemeron ephemeron-datum)
        (prefix (only (srfi 125) make-hash-table hash-table-set! hash-table-size) weak:))
(define soak-env (interaction-environment))
(define soak-param (make-parameter 1))
(define soak-planted '())
(define-syntax soak-swap!
  (syntax-rules () ((_ a b) (let ((t a)) (set! a b) (set! b t)))))
(define-syntax soak-def-counter
  (syntax-rules () ((_ name) (begin (define state 0) (define (name) (set! state (+ state 1)) state)))))
(define (soak-strings n)
  (let loop ((i 0) (acc '()))
    (if (= i n) (length acc) (loop (+ i 1) (cons (make-string 8 #\a) acc)))))
"""

# One round. `{i}` is the round's number, so the values differ while the
# names stay the same.
ROUND = r"""
(define (soak-f x) (let ((y (* x 2))) (if (> y 10) (- y 1) (+ y 1))))
(define soak-r (soak-f {i}))
(define soak-g (guard (e (#t 0)) (raise 'soak-raised)))
(define-record-type soak-point (make-soak-point x y) soak-point? (x soak-point-x) (y soak-point-y))
(define soak-p (soak-point-x (make-soak-point {i} 2)))
(define soak-h ((eval '(lambda (x) (+ x 1)) soak-env) {i}))
(define soak-k (call/cc (lambda (k) (dynamic-wind (lambda () #f) (lambda () (k {i})) (lambda () #f)))))
(define soak-pv (parameterize ((soak-param {i})) (soak-param)))
(define soak-s (let ((p (open-output-string))) (write (list {i} "a" #\b 2.5) p) (get-output-string p)))
(define soak-big (* (expt 3 200) {i}))
(define soak-bv (make-bytevector 100 {m}))
(define soak-t (let ((t (make-hash-table))) (hash-table-set! t {i} (list {i})) (hash-table-set! t 'soak-key "v") t))
(define soak-w (let ((t (weak:make-hash-table eqv? 'weak-keys))) (weak:hash-table-set! t (list {i}) {i}) (weak:hash-table-size t)))
(define soak-e (ephemeron-datum (make-ephemeron (list {i}) (vector {i}))))
(define soak-m (let ((a {i}) (b 2)) (soak-swap! a b) a))
(soak-def-counter soak-c)
(define soak-cv (soak-c))
(define soak-n (soak-strings 2000))
"""

# Every tenth round also defines a library again and imports it.
LIBRARY = r"""
(define-library (soak lib) (export soak-lf soak-lg) (import (scheme base))
  (begin (define (soak-lf x) (+ x 1)) (define soak-lg (list 1 2 3))))
(import (soak lib))
(define soak-l (soak-lf {i}))
"""

PLANT = '(set! soak-planted (cons (make-string {bytes} #\\p) soak-planted))\n'


def round_text(i, plant):
    text = ROUND.format(i=i, m=i % 256)
    if i % 10 == 0:
        text += LIBRARY.format(i=i)
    if plant:
        text += PLANT.format(bytes=plant)
    return text


def theil_sen(xs, ys):
    """The median of the pairwise slopes, over at most SLOPE_POINTS points."""
    stride = max(1, len(xs) // SLOPE_POINTS)
    xs, ys = xs[::stride], ys[::stride]
    slopes = [(ys[j] - ys[i]) / (xs[j] - xs[i])
              for i in range(len(xs)) for j in range(i + 1, len(xs)) if xs[j] != xs[i]]
    return statistics.median(slopes)


def resident_kib(pid):
    out = subprocess.run(['ps', '-o', 'rss=', '-p', str(pid)], capture_output=True, text=True).stdout
    return int(out.strip()) if out.strip() else 0


def run(binary, backend, seconds, plant, cap_mib, out_dir):
    """One soak: a dict of what it measured, with 'failure' set or None."""
    log = out_dir / f'gc-{backend}.csv'
    log.unlink(missing_ok=True)
    cmd = [str(binary)] + (['--tree-walker'] if backend == 'tree-walker' else []) + ['-i']
    env = {k: v for k, v in os.environ.items() if not k.startswith(('PATINA_', 'Malloc'))}
    env['PATINA_GC_LOG'] = str(log)
    child = subprocess.Popen(cmd, cwd=ROOT, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, text=True)
    state = {'rounds': 0, 'errors': [], 'stdout_bytes': 0, 'tail': '', 'write_error': None}

    def feed():
        # The writes block while the REPL is busy, so the rounds written are
        # the rounds read, give or take the pipe's buffer.
        try:
            child.stdin.write(PRELUDE)
            deadline = time.monotonic() + seconds
            i = 0
            while time.monotonic() < deadline:
                i += 1
                child.stdin.write(round_text(i, plant))
                state['rounds'] = i
            child.stdin.write('(exit)\n')
            child.stdin.close()
        except (BrokenPipeError, OSError) as e:
            state['write_error'] = str(e)

    def drain_stdout():
        for line in child.stdout:
            state['stdout_bytes'] += len(line)
            state['tail'] = (state['tail'] + line)[-2000:]
            if 'Error:' in line and len(state['errors']) < 5:
                state['errors'].append(line.strip())

    def drain_stderr():
        state['stderr'] = child.stderr.read()

    threads = [threading.Thread(target=f) for f in (feed, drain_stdout, drain_stderr)]
    for t in threads:
        t.start()
    start = time.monotonic()
    failure = None
    maxrss = 0
    rss_samples = []
    while True:
        pid, status, usage = os.wait4(child.pid, os.WNOHANG)
        if pid == child.pid:
            break
        if time.monotonic() - start > seconds + 300:
            child.kill()
            failure = 'did not exit within 5 minutes of its input ending'
        rss = resident_kib(child.pid)
        maxrss = max(maxrss, rss)
        if rss:
            rss_samples.append((time.monotonic() - start, rss))
        if failure is None and rss > cap_mib * 1024:
            child.kill()
            failure = f'resident size passed the {cap_mib} MiB cap'
        time.sleep(1)
    code = os.waitstatus_to_exitcode(status)
    for t in threads:
        t.join()
    # ru_maxrss is in bytes on macOS and in KiB on Linux.
    rusage_kib = usage.ru_maxrss // (KIB if sys.platform == 'darwin' else 1)
    result = {'backend': backend, 'rounds': state['rounds'], 'seconds': time.monotonic() - start,
              'maxrss_mib': max(maxrss, rusage_kib) / 1024}
    if failure is None and code != 0:
        failure = f'exited {code}: {state.get("stderr", "").strip()[-300:]}'
    if failure is None and state['write_error']:
        failure = f'the REPL stopped reading: {state["write_error"]}'
    if failure is None and state['errors']:
        failure = f'printed an error: {state["errors"][0]}'
    # Resident size where the tested window starts and at the end: reported,
    # not gated, since it moves with the allocator; the cap bounds it.
    window = [kib for t, kib in rss_samples if t >= WARMUP * seconds]
    if window:
        result['rss_window_mib'] = (window[0] / 1024, window[-1] / 1024)
    majors = read_log(log)
    result['majors'] = len(majors)
    result.update(slope_verdict(majors, result['rounds']))
    result['failure'] = failure or result.pop('slope_failure', None)
    result.pop('slope_failure', None)
    return result


def read_log(log):
    """(number, L) for each collection of the REPL's heap, the first."""
    if not log.exists():
        return []
    with log.open() as f:
        rows = [r for r in csv.DictReader(f) if r['heap'] == '1']
    return [(int(r['number']), int(r['live_bytes']) + int(r['external_bytes'])) for r in rows]


def slope_verdict(majors, rounds):
    if len(majors) < 2:
        return {'slope_failure': f'{len(majors)} majors in the log'}
    first = majors[0][0]
    span = majors[-1][0] - first
    tested = [(n, live) for n, live in majors if n - first >= WARMUP * span]
    lives = [live for _, live in tested]
    median = statistics.median(lives)
    tolerance = max(TOLERANCE_FLOOR, TOLERANCE_SHARE * median)
    verdict = {'tested': len(tested), 'median_live': median, 'tolerance': tolerance,
               'first_live': lives[0], 'last_live': lives[-1]}
    if len(tested) < MIN_MAJORS:
        verdict['slope_failure'] = f'vacuous: {len(tested)} majors tested, fewer than {MIN_MAJORS}'
        return verdict
    slope = theil_sen([n for n, _ in tested], lives)
    growth = slope * (tested[-1][0] - tested[0][0])
    # The rounds the tested window spans, at the run's mean rate.
    window_rounds = rounds * (1 - WARMUP)
    verdict.update(slope=slope, growth=growth,
                   floor_per_round=tolerance / window_rounds if window_rounds else None)
    if growth > tolerance:
        verdict['slope_failure'] = (f'L grew {growth / KIB:.0f} KiB over {len(tested)} majors '
                                    f'({slope:.0f} B a major), past {tolerance / KIB:.0f} KiB')
    return verdict


def describe(r):
    parts = [f"{r['backend']}: {r['rounds']} rounds in {r['seconds']:.0f} s, {r['majors']} majors"]
    if 'tested' in r:
        parts.append(f"{r['tested']} tested, median L {r['median_live'] / KIB:.0f} KiB "
                     f"({r['first_live'] / KIB:.0f} -> {r['last_live'] / KIB:.0f})")
    if 'slope' in r:
        parts.append(f"slope {r['slope']:.1f} B a major, growth {r['growth'] / KIB:.1f} KiB "
                     f"of {r['tolerance'] / KIB:.0f} KiB allowed")
        if r.get('floor_per_round'):
            parts.append(f"smallest leak seen {r['floor_per_round']:.1f} B a round")
    if 'rss_window_mib' in r:
        parts.append('RSS {:.0f} -> {:.0f} MiB over the window'.format(*r['rss_window_mib']))
    parts.append(f"max RSS {r['maxrss_mib']:.0f} MiB")
    return '; '.join(parts)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    parser.add_argument('--minutes', type=float, default=60)
    parser.add_argument('--backend', choices=('vm', 'tree-walker', 'both'), default='both')
    parser.add_argument('--binary', type=Path, default=ROOT / 'target/release/patina')
    parser.add_argument('--plant', type=int, default=0, help='bytes kept per round, a planted leak')
    parser.add_argument('--cap', type=int, default=2048, help='resident-size cap, MiB')
    parser.add_argument('--out', type=Path, help='where the GC logs and results go')
    args = parser.parse_args(argv)
    if not args.binary.exists():
        sys.exit(f'no binary at {args.binary}; build it with cargo build --release')
    out_dir = args.out or Path(tempfile.mkdtemp(prefix='soak-'))
    out_dir.mkdir(parents=True, exist_ok=True)
    backends = BACKENDS if args.backend == 'both' else (args.backend,)
    results = []
    # The backends run side by side: each is an hour on its own.
    threads = []
    for backend in backends:
        t = threading.Thread(target=lambda b=backend: results.append(
            run(args.binary, b, args.minutes * 60, args.plant, args.cap, out_dir)))
        t.start()
        threads.append(t)
    for t in threads:
        t.join()
    failed = False
    with (out_dir / 'results.tsv').open('w') as f:
        f.write('backend\trounds\tseconds\tmajors\ttested\tmedian_live\tslope\tgrowth\ttolerance\tverdict\n')
        for r in sorted(results, key=lambda r: BACKENDS.index(r['backend'])):
            verdict = r['failure'] or 'ok'
            print(('FAIL ' if r['failure'] else 'ok   ') + describe(r))
            if r['failure']:
                print(f"     {r['failure']}")
                failed = True
            f.write('\t'.join(str(r.get(k, '')) for k in
                              ('backend', 'rounds', 'seconds', 'majors', 'tested', 'median_live',
                               'slope', 'growth', 'tolerance')) + f'\t{verdict}\n')
    print(f'logs and results.tsv in {out_dir}')
    return 1 if failed else 0


if __name__ == '__main__':
    sys.exit(main())
