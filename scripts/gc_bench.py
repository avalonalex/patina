"""The `gc` mode of scripts/benchmarks.py (#649): the GC benchmark set.

Runs the workloads of crates/patina-tests/bench_programs/gc/gbs.json, either
one build's absolute measurements or base/branch/base interleaved, and reports
per workload and backend:

- wall and user time, instructions retired and cycles, peak RSS, peak
  footprint and page reclaims (/usr/bin/time -l on macOS; /usr/bin/time -v and
  perf stat on Linux);
- from PATINA_GC_LOG (#648): collections, the maximum and total pause, and the
  minimum mutator utilisation at 1-100 ms windows;
- after a final pair of (gc) calls: live bytes, the footprint and the
  resident size;
- for a comparison, each metric's ratio, branch over the mean of the round's
  two base runs, as a geomean over rounds with a bootstrap 95% interval, and
  the geomean over workloads. Differences under 2% are judged in
  instructions or cycles, never wall time.

The environment's size is drawn at random per round and shared by the
round's runs (#653): the VM's speed on tight loops depends on where the stack
lands, and a fixed size measures each build at one layout.

A comparison runs each side from a copy staged under the run's scratch
directory, at roots of the same depth and length (#763): a binary's startup
walks its root's path in every library lookup, and run from its worktree, four
components deeper than the checkout, a base of the same sources counted
`startup` 1.1% more instructions.

A workload may name the program as written before a feature it uses
(`before`, #1029 Q1 (i)): a side whose binary lacks the feature runs that
one, so that an older binary stays measurable. Each side's binary answers
once whether it has the feature, by running features/<feature>.scm, and
the report notes each workload a side ran the earlier program of.

The Larceny-derived workloads are LGPL and are not vendored: they run from
the Larceny checkout (LARCENY_DIR, by default ~/Project/reference/larceny),
as scripts/run_larceny_tests.sh does, and are reported as skipped without it.
"""
import ctypes
import functools
import hashlib
import json
import math
import os
from pathlib import Path
import random
import re
import resource
import shutil
import signal
import statistics
import struct
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
GC = ROOT / 'crates/patina-tests/bench_programs/gc'
MMU_WINDOWS_MS = (1, 2, 5, 10, 20, 50, 100)
PAD_MAX = 4096
SIDES_ABA = ('base', 'branch', 'base')
# Each side's staged root, one character each, so both roots have the same
# depth and length (#763).
STAGED_ROOTS = {'base': 'a', 'branch': 'b'}

EPILOGUE = """
(import (patina debug))
(gc)
(gc)
(let ((s (gc-stats)))
  (display "GC_FINAL")
  (for-each (lambda (k)
              (let ((p (assq k s)))
                (display " ") (display k) (display "=") (display (if p (cdr p) "none"))))
            '(live-bytes committed-bytes external-bytes resident-bytes
              wait-max-bytes wait-site deferral-max-bytes deferral-site))
  (newline))
"""


class Skip(Exception):
    """A workload that cannot run here, with the reason."""


def larceny_dir():
    return Path(os.environ.get('LARCENY_DIR', Path.home() / 'Project/reference/larceny'))


def load_workloads(sets, names=()):
    """The workloads in any of `sets` (or named in `names`), in table order."""
    table = json.loads((GC / 'gbs.json').read_text())['workloads']
    chosen = [w for w in table if (names and w['name'] in names)
              or (not names and set(w['sets']) & set(sets))]
    if names and len(chosen) != len(set(names)):
        known = {w['name'] for w in table}
        raise ValueError(f'unknown workloads: {sorted(set(names) - known)}')
    for workload in chosen:
        before = workload.get('before')
        if before and not ((GC / before['source']).is_file() and feature_program(before['feature']).is_file()):
            raise ValueError(f'{workload["name"]}: no program {before["source"]} or no check of {before["feature"]}')
    return chosen


def apply_input(spec, checkout_text):
    """A Larceny workload's input: Patina-authored text, or the checkout's
    input with its leading count replaced."""
    if 'text' in spec:
        return spec['text']
    lines = checkout_text.split('\n')
    for i, line in enumerate(lines):
        stripped = line.strip()
        if stripped and not stripped.startswith(';'):
            comment = line[line.index(';'):] if ';' in line else ''
            lines[i] = f'{spec["count"]}{"   " + comment if comment else ""}'
            return '\n'.join(lines)
    raise ValueError('an input with no count')


# What a fixnum twin's numbers are multiplied by, as shims/fixed-point.scm says.
FIXED_ONE = 1 << 20
FIXED_CALLS = r'\((\*|/|inexact|sqrt|sin|cos|atan)(?=\s)'
# A decimal constant, and not part of a name or of a longer number.
FLONUM = r'(?<![\w.*+/!?<>=-])[+-]?\d+\.\d*(?![\w.])'


def fixed_point(text):
    """The fixnum twin of a float kernel (K6): each flonum constant written
    as the fixnum nearest FIXED_ONE times it, and each call of an operation
    that has to know the scale pointed at shims/fixed-point.scm's."""
    text = re.sub(FIXED_CALLS, r'(fixed-\1', text)
    return re.sub(FLONUM, lambda m: str(round(float(m[0]) * FIXED_ONE)), text)


def macroprog(n=2500):
    """A program of 2,500 top-level definitions through the standard macros,
    each called once (the loading workload of #643)."""
    lines = ['(import (scheme base) (scheme write) (scheme case-lambda))']
    for i in range(n):
        k = i % 5
        if k == 0:
            lines.append(f'(define (f{i} x) (let loop ((j 0) (acc 0)) (cond ((= j x) acc) (else (loop (+ j 1) '
                         f'(case (modulo j 3) ((0) (+ acc 1)) ((1) (+ acc 2)) (else acc)))))))')
        elif k == 1:
            lines.append(f'(define (f{i} x) (let* ((a (* x 2)) (b (+ a 1))) (when (> b 0) (unless (< b 0) '
                         f'(and (> a -1) (or #f (+ a b)))))))')
        elif k == 2:
            lines.append(f'(define (f{i} x) (do ((j 0 (+ j 1)) (s 0 (+ s j))) ((= j x) s)))')
        elif k == 3:
            lines.append(f'(define f{i} (case-lambda ((x) (f{i} x 1)) ((x y) (let-values (((q r) (floor/ (+ x y) 3))) '
                         f'(+ q r)))))')
        else:
            lines.append(f'(define-record-type r{i} (make-r{i} a b) r{i}? (a r{i}-a) (b r{i}-b set-r{i}-b!))\n'
                         f'(define (f{i} x) (let ((r (make-r{i} x 2))) (set-r{i}-b! r 3) (+ (r{i}-a r) (r{i}-b r))))')
    lines.append('(define total 0)')
    lines += [f'(set! total (+ total (f{i} 7)))' for i in range(n)]
    lines.append('(write total) (newline)')
    return '\n'.join(lines) + '\n'


def prepare(workload, scratch, epilogue=EPILOGUE):
    """Write the workload's program into `scratch`, followed by `epilogue`:
    (program path or None, arguments, stdin path or None, working
    directory, check). Raises Skip."""
    name, kind = workload['name'], workload['kind']
    run_dir = scratch / 'run'
    (run_dir / 'outputs').mkdir(parents=True, exist_ok=True)
    args = [a.replace('{scratch}', str(scratch)) for a in workload.get('args', [])]
    if kind in ('larceny-r7rs', 'larceny-gc'):
        root = larceny_dir() / 'test/Benchmarking'
        r7rs = root / 'R7RS'
        if not r7rs.is_dir():
            raise Skip(f'no Larceny checkout at {larceny_dir()} (set LARCENY_DIR)')
        link = run_dir / 'inputs'
        if not link.exists():
            link.symlink_to(r7rs / 'inputs')
        for derived, how in workload.get('derive', {}).items():
            target = run_dir / derived
            target.parent.mkdir(parents=True, exist_ok=True)
            with (run_dir / how['from']).open(errors='replace') as source:
                target.write_text(''.join(line for _, line in zip(range(how['lines']), source)))
        if kind == 'larceny-r7rs':
            text = (r7rs / 'src' / f'{workload["source"]}.scm').read_text()
            if workload.get('fixed_point'):
                text = (GC / 'shims/fixed-point.scm').read_text() + fixed_point(text)
            text += (r7rs / 'src/common.scm').read_text()
            stdin = scratch / f'{name}.input'
            checkout = (r7rs / 'inputs' / f'{workload["source"]}.input')
            stdin.write_text(apply_input(workload['input'], checkout.read_text() if checkout.exists() else ''))
        else:
            text = ((GC / 'shims/larceny-gc-prefix.scm').read_text()
                    + (root / 'GC' / f'{workload["source"]}.sch').read_text() + '\n' + workload['entry'] + '\n')
            stdin = None
        program = scratch / f'{name}.scm'
        program.write_text(text + epilogue)
        return program, args, stdin, run_dir, 'larceny'
    if kind == 'patina':
        program = scratch / f'{name}.scm'
        program.write_text((GC / workload['source']).read_text() + epilogue)
        return program, args, None, run_dir, 'output'
    if kind == 'generated':
        program = scratch / f'{name}.scm'
        program.write_text(macroprog() + epilogue)
        return program, args, None, run_dir, 'output'
    if kind == 'example':
        return None, args, None, run_dir, 'output'
    raise ValueError(f'{name}: unknown kind {kind}')


# ---------------------------------------------------------------- metrics

TIME_L = {
    'wall_s': (r'([\d.]+) real', float),
    'user_s': (r'([\d.]+) user', float),
    'max_rss': (r'(\d+)\s+maximum resident set size', int),
    'peak_footprint': (r'(\d+)\s+peak memory footprint', int),
    'instructions': (r'(\d+)\s+instructions retired', int),
    'cycles': (r'(\d+)\s+cycles elapsed', int),
    'page_reclaims': (r'(\d+)\s+page reclaims', int),
}
TIME_V = {
    'wall_s': (r'Elapsed \(wall clock\) time \(h:mm:ss or m:ss\): (\S+)', None),
    'user_s': (r'User time \(seconds\): ([\d.]+)', float),
    'max_rss': (r'Maximum resident set size \(kbytes\): (\d+)', lambda v: int(v) * 1024),
    'page_reclaims': (r'Minor \(reclaiming a frame\) page faults: (\d+)', int),
}


def parse_time(stderr):
    """Metrics from /usr/bin/time -l (macOS) or -v (Linux), and perf stat's
    CSV lines (Linux) when present; a metric the platform lacks is None."""
    metrics = {}
    table = TIME_L if 'maximum resident set size' in stderr else TIME_V
    for key, (pattern, convert) in table.items():
        m = re.search(pattern, stderr)
        if not m:
            metrics[key] = None
        elif key == 'wall_s' and table is TIME_V:
            parts = [float(p) for p in m.group(1).split(':')]
            metrics[key] = sum(p * 60 ** i for i, p in enumerate(reversed(parts)))
        else:
            metrics[key] = convert(m.group(1))
    for event in ('instructions', 'cycles'):
        m = re.search(rf'^(\d+),[^,]*,{event}', stderr, re.M)
        if m:
            metrics[event] = int(m.group(1))
        metrics.setdefault(event, None)
    metrics.setdefault('peak_footprint', None)
    return metrics


def parse_final(stdout):
    m = re.search(r'GC_FINAL((?: [a-z-]+=\S+)*)', stdout)
    if not m:
        return {}
    out = {}
    for pair in m.group(1).split():
        key, _, value = pair.partition('=')
        # A site is a path and line; the rest are counts.
        out[key.replace('-', '_')] = None if value in ('#f', 'none') else int(value) if value.isdigit() else value
    return out


def mmu(intervals, windows_ms=MMU_WINDOWS_MS):
    """The minimum mutator utilisation at each window over (start, end)
    intervals in microseconds: the worst window ends at an interval's end or
    starts at an interval's start (the same rule as heap/telemetry.rs).
    A window that would start before time zero, or end after the last
    interval's end, is not counted."""
    result = {}
    if not intervals:
        return {w: 1.0 for w in windows_ms}
    horizon = max(end for _, end in intervals)
    for w in windows_ms:
        width = w * 1000
        worst = 1.0
        candidates = [end - width for _, end in intervals] + [start for start, _ in intervals]
        for lo in candidates:
            hi = lo + width
            if lo < 0 or hi > horizon:
                continue
            busy = sum(max(0, min(end, hi) - max(start, lo)) for start, end in intervals)
            worst = min(worst, 1.0 - busy / width)
        result[w] = max(0.0, worst)
    return result


def parse_log(path):
    """Collections, paced collections, pause and mark figures and the MMU
    from a PATINA_GC_LOG file. The epilogue's two forced collections are
    not counted; the first, a (gc) right after the program, is reported
    alone. Without a log (a build before #648), all of it is None."""
    if not path.exists():
        return dict.fromkeys(('collections', 'paced', 'pause_max_us', 'pause_total_us', 'mark_max_us',
                              'mark_mean_us', 'forced_pause_us', 'mmu'))
    rows = []
    lines = path.read_text().splitlines()
    col = {h: i for i, h in enumerate(lines[0].split(','))}
    for line in lines[1:]:
        f = line.split(',')
        rows.append((int(f[col['start_us']]), int(f[col['pause_us']]), f[col['reason']], int(f[col['mark_us']])))
    forced = None
    if len(rows) >= 2 and all(r[2] == 'call' for r in rows[-2:]):
        forced, rows = rows[-2][1], rows[:-2]
    pauses = [r[1] for r in rows]
    marks = [r[3] for r in rows]
    return {
        'collections': len(rows),
        'paced': sum(1 for r in rows if r[2] not in ('call', 'posted', 'idle')),
        'pause_max_us': max(pauses, default=0),
        'pause_total_us': sum(pauses),
        'mark_max_us': max(marks, default=0),
        'mark_mean_us': statistics.mean(marks) if marks else 0,
        'forced_pause_us': forced,
        'mmu': mmu([(r[0], r[0] + r[1]) for r in rows]),
    }


# ---------------------------------------------------------------- running

PERF_EVENTS = ['stat', '-x', ',', '-e', 'instructions,cycles', '--']


@functools.cache
def perf_usable():
    """perf's path when it can count here: installed, and allowed by
    perf_event_paranoid (GitHub's Ubuntu runners have perf at 4, which
    refuses). None otherwise, said once."""
    perf = shutil.which('perf')
    if perf and subprocess.run([perf, *PERF_EVENTS, 'true'], capture_output=True).returncode == 0:
        return perf
    print(f'perf stat {"cannot count here" if perf else "is not installed"}: '
          'instructions and cycles are not recorded', flush=True)
    return None


def timing_command():
    """time(1) with its resource report, and perf stat's counters on Linux."""
    time = shutil.which('time') or '/usr/bin/time'
    if sys.platform == 'darwin':
        return [time, '-l']
    perf = perf_usable()
    return ([perf, *PERF_EVENTS] if perf else []) + [time, '-v']


def physical_memory():
    """The machine's physical memory, in bytes."""
    return os.sysconf('SC_PHYS_PAGES') * os.sysconf('SC_PAGE_SIZE')


@functools.cache
def libproc():
    return ctypes.CDLL('/usr/lib/libproc.dylib')


def footprints(pid):
    """A live process's memory now and its peak so far, in bytes, or None
    once it has exited or where the platform gives none (#797). On macOS its
    physical footprint, which counts compressed pages as /usr/bin/time -l's
    peak does, and the lifetime peak the kernel keeps of it; on Linux its
    resident size and its peak resident size (VmHWM), each with its swap."""
    if sys.platform == 'darwin':
        info = ctypes.create_string_buffer(512)
        # proc_pid_rusage(pid, RUSAGE_INFO_V4, &info): rusage_info_v4 is a
        # 16-byte UUID and then uint64s, ri_phys_footprint the 8th and
        # ri_lifetime_max_phys_footprint the 29th (sys/resource.h).
        if libproc().proc_pid_rusage(ctypes.c_int(pid), ctypes.c_int(4), info) != 0:
            return None
        return (struct.unpack_from('<Q', info.raw, 16 + 7 * 8)[0],
                struct.unpack_from('<Q', info.raw, 16 + 28 * 8)[0])
    try:
        status = Path(f'/proc/{pid}/status').read_text()
    except OSError:
        return None
    kib = {}
    for line in status.splitlines():
        key, _, value = line.partition(':')
        if key in ('VmRSS', 'VmHWM', 'VmSwap'):
            kib[key] = int(value.split()[0])
    swap = kib.get('VmSwap', 0)
    return 1024 * (kib.get('VmRSS', 0) + swap), 1024 * (kib.get('VmHWM', 0) + swap)


def library_flags(workload):
    """The search-path flags for the workload's own library directories
    (`libraries`, relative to the GC benchmark directory), which the program
    loads at a call (#948): a run is isolated, so the script's directory is
    not searched (`PATINA_ISOLATED_LIBRARIES`)."""
    return [flag for d in workload.get('libraries', []) for flag in ('-A', str(GC / d))]


def interpreter_command(binary, backend, program, args, libraries=()):
    """`binary` running `program` on `backend`, with the workload's `args`,
    after `libraries`, its search-path flags (`library_flags`).
    The census mode builds its command here too (#777)."""
    return ([str(binary)] + (['--tree-walker'] if backend == 'tree-walker' else []) + list(libraries)
            + [str(program)] + list(args))


def descriptor_limit(workload):
    """A `preexec_fn` lowering the descriptor limit to the workload's
    `nofile`, or None when it sets none."""
    nofile = workload.get('nofile')
    if not nofile:
        return None

    def limit():
        resource.setrlimit(resource.RLIMIT_NOFILE, (nofile, resource.getrlimit(resource.RLIMIT_NOFILE)[1]))
    return limit


# macOS's allocator takes its settings from the environment, in variables
# named `Malloc...` (malloc(3), ENVIRONMENT), and a caller's reached every run
# (#862). The Claude desktop app starts its sessions with `MallocNanoZone=0`,
# which on macOS 27.2 turns off the allocator's per-thread cache. Under it,
# measured 2026-11-17, the tree-walker's workloads counted 7.5-9.8% more
# instructions (`tw-port-churn` 1%), and each run of a binary landed on one
# of several counts up to 1.3% apart, how often on each changing with the
# binary's code signature, so with every build, whatever it changed. A run
# loses the prefix, not a list of names: `MallocXzoneThreadCaching=0` did
# the same, the manual names neither of the two, and those it names are
# debugging switches (stack logging, scribbling, guard pages, heap checks)
# no measurement is taken under.
ALLOCATOR_SETTINGS = 'Malloc'


def run_environment():
    """The caller's environment as a measured run inherits it: without the
    interpreter's own settings (`PATINA_*`), which the runner then sets, and
    without the allocator's (`ALLOCATOR_SETTINGS`). `PATINA_JIT` stays, so that
    `PATINA_JIT=off` measures the interpreter; without it a run is compiled as
    a user's is."""
    return {k: v for k, v in os.environ.items()
            if k == 'PATINA_JIT' or not k.startswith(('PATINA_', ALLOCATOR_SETTINGS))}


FEATURE_TIMEOUT = 60


def feature_program(feature):
    """The program that prints whether a binary has `feature`."""
    return GC / 'features' / f'{feature}.scm'


def has_feature(side, feature):
    """Whether `side`'s binary has `feature`: its program, run as a
    workload is (isolated, from the side's root), prints `yes` or `no`.
    Asked once per side and kept on the side; a check that fails, or
    prints neither, raises RuntimeError, then and at each later ask."""
    known = side.setdefault('features', {})
    if feature not in known:
        env = run_environment()
        env.update(PATINA_ISOLATED_LIBRARIES='1')
        command = interpreter_command(side['binary'], 'vm', feature_program(feature), [])
        try:
            result = subprocess.run(command, cwd=side['root'], env=env, stdin=subprocess.DEVNULL,
                                    capture_output=True, text=True, timeout=FEATURE_TIMEOUT)
        except subprocess.TimeoutExpired:
            result = None
        answer = result.stdout.strip() if result else None
        if result is None:
            known[feature] = f'timed out after {FEATURE_TIMEOUT} s'
        elif result.returncode != 0:
            known[feature] = f'exited {result.returncode}: {result.stderr.strip()[-300:]}'
        elif answer not in ('yes', 'no'):
            known[feature] = f'printed {answer[-100:]!r}, neither yes nor no'
        else:
            known[feature] = answer == 'yes'
    if isinstance(known[feature], str):
        raise RuntimeError(f'the check of feature {feature} on {side["label"]} ({side["binary"]}) '
                           f'{known[feature]}')
    return known[feature]


def for_side(side, workload):
    """`workload` as `side` runs it: a patina workload whose `before`
    names a feature the side's binary lacks runs the program written
    before the feature; any other, its own."""
    before = workload.get('before')
    if workload['kind'] != 'patina' or not before or has_feature(side, before['feature']):
        return workload
    return dict(workload, source=before['source'])


def earlier_programs(workloads, sides, failed=()):
    """{workload: {side: program}} for each workload a side ran the
    earlier program of (`for_side`), the failed ones left out; and one
    line printed for each, so a reader of the comparison knows which
    spelling each side ran."""
    notes = {}
    for workload in workloads:
        if not workload.get('before') or workload['name'] in failed:
            continue
        ran = {label: for_side(side, workload)['source'] for label, side in sides.items()}
        if workload['before']['source'] in ran.values():
            notes[workload['name']] = ran
            print(f'EARLIER PROGRAM {workload["name"]}: '
                  + ', '.join(f'{label} ran {source}' for label, source in sorted(ran.items()))
                  + f' (a binary without {workload["before"]["feature"]} runs {workload["before"]["source"]})')
    return notes


def run_one(side, workload, backend, scratch, pad, timeout, epilogue=EPILOGUE):
    """One run of `workload` on `side` ({'binary', 'root', 'example'}),
    its program followed by `epilogue`: its metrics, or an exception
    describing the failure. A side whose binary lacks a feature runs the
    program written before it (`for_side`)."""
    workload = for_side(side, workload)
    program, args, stdin, cwd, check = prepare(workload, scratch, epilogue)
    log = scratch / f'gc-{workload["name"]}-{backend}-{side["label"]}.csv'
    if log.exists():
        log.unlink()
    env = run_environment()
    # Isolated, each binary loads its own checkout's lib/.
    env.update(PATINA_GC_LOG=str(log), PATINA_ISOLATED_LIBRARIES='1', PATINA_BENCH_PAD='x' * pad)
    if workload['kind'] == 'example':
        command = [side['example'](workload['source'])] + args
    else:
        command = interpreter_command(side['binary'], backend, program, args, library_flags(workload))

    # Its own session, so that a timeout kills the interpreter under time(1).
    with open(stdin or os.devnull) as input_file:
        process = subprocess.Popen(timing_command() + command, cwd=cwd, env=env, stdin=input_file,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                                   start_new_session=True, preexec_fn=descriptor_limit(workload))
        try:
            stdout, stderr = process.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.communicate()
            raise RuntimeError(f'timed out after {timeout} s') from None
    if process.returncode != 0:
        raise RuntimeError(f'exited {process.returncode}: {stderr.strip()[-400:]}')
    if check == 'larceny' and ('ERROR' in stdout or 'Elapsed time' not in stdout):
        raise RuntimeError(f'wrong result: {stdout.strip()[-300:]}')
    metrics = parse_time(stderr)
    metrics.update(parse_log(log))
    metrics.update(parse_final(stdout))
    metrics['output'] = re.sub(r'GC_FINAL.*', '', stdout).strip() if check == 'output' else None
    return metrics


def build_side(label, root, env):
    """{'label', 'root', 'binary', 'example'} for a checkout at `root`,
    building its release binary (and an example when asked)."""
    def cargo(*args):
        subprocess.run(['cargo', 'build', '--release', *args], cwd=root, env=env, check=True,
                       stdout=subprocess.DEVNULL)
    cargo('-p', 'patina-repl', '--bin', 'patina')

    built = {}

    def example(name):
        if name not in built:
            try:
                cargo('-p', 'patina-interpreter', '--features', 'vm', '--example', name)
            except subprocess.CalledProcessError as error:
                raise RuntimeError(f'{label} has no example {name}') from error
            built[name] = str(Path(root) / 'target/release/examples' / name)
        return built[name]
    return {'label': label, 'root': str(root), 'binary': str(Path(root) / 'target/release/patina'),
            'example': example}


def stage_side(side, scratch):
    """`side`, to run from a copy under scratch/roots/: its binary, its lib/,
    its workspace manifest, by which a binary finds that lib/, and its
    examples as they are asked for (#763)."""
    root = scratch / 'roots' / STAGED_ROOTS[side['label']]
    shutil.rmtree(root, ignore_errors=True)
    checkout = Path(side['root'])
    (root / 'target/release').mkdir(parents=True)
    shutil.copy2(checkout / 'Cargo.toml', root / 'Cargo.toml')
    shutil.copytree(checkout / 'lib', root / 'lib')
    binary = root / 'target/release/patina'
    shutil.copy2(side['binary'], binary)

    def example(name):
        staged = root / 'target/release/examples' / name
        if not staged.exists():
            staged.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(side['example'](name), staged)
        return str(staged)
    return dict(side, binary=str(binary), example=example)


def base_checkout(revision, directory):
    """A detached worktree of `revision` under `directory`, reused when it
    is already at that revision."""
    sha = subprocess.run(['git', 'rev-parse', revision], cwd=ROOT, capture_output=True, text=True,
                         check=True).stdout.strip()
    path = directory / f'base-{sha[:12]}'
    if not path.exists():
        subprocess.run(['git', 'worktree', 'add', '--detach', str(path), sha], cwd=ROOT, check=True,
                       stdout=subprocess.DEVNULL)
    return path, sha


# ---------------------------------------------------------------- analysis

def geomean(xs):
    return math.exp(sum(math.log(x) for x in xs) / len(xs))


def bootstrap(xs, draws=2000, seed=649):
    """The 95% interval of the geomean of `xs` by resampling."""
    rng = random.Random(seed)
    samples = sorted(geomean([rng.choice(xs) for _ in xs]) for _ in range(draws))
    return samples[int(0.025 * draws)], samples[int(0.975 * draws) - 1]


INTERVALS = ('wall_s', 'max_rss', 'peak_footprint', 'pause_max_us', 'mark_mean_us', 'forced_pause_us')


def median_interval(xs, draws=2000, seed=649):
    """The 95% interval of the median of `xs` by resampling."""
    rng = random.Random(seed)
    samples = sorted(statistics.median([rng.choice(xs) for _ in xs]) for _ in range(draws))
    return samples[int(0.025 * draws)], samples[int(0.975 * draws) - 1]


def summarize(rows, comparing):
    """Per (workload, backend): medians per side; for a comparison, ratios
    with intervals for instructions, cycles and wall time."""
    by = {}
    for row in rows:
        by.setdefault((row['workload'], row['backend']), []).append(row)
    summary = []
    for (name, backend), group in by.items():
        entry = {'workload': name, 'backend': backend}
        sides = ('base', 'branch') if comparing else ('branch',)
        for side in sides:
            runs = [r['metrics'] for r in group if r['side'] == side]
            for key in ('wall_s', 'user_s', 'instructions', 'cycles', 'max_rss', 'peak_footprint',
                        'page_reclaims', 'collections', 'paced', 'pause_max_us', 'pause_total_us',
                        'mark_max_us', 'mark_mean_us', 'forced_pause_us', 'live_bytes', 'committed_bytes',
                        'resident_bytes', 'wait_max_bytes', 'deferral_max_bytes'):
                values = [r[key] for r in runs if r.get(key) is not None]
                entry[f'{side}_{key}'] = statistics.median(values) if values else None
                if key in INTERVALS and len(values) > 1:
                    entry[f'{side}_{key}_ci'] = median_interval(values)
            for key in ('wait_site', 'deferral_site'):
                sites = sorted({r[key] for r in runs if r.get(key)})
                entry[f'{side}_{key}'] = sites or None
            for w in MMU_WINDOWS_MS:
                values = [r['mmu'][w] for r in runs if r.get('mmu') and w in r['mmu']]
                entry[f'{side}_mmu_{w}ms'] = statistics.median(values) if values else None
        if comparing:
            rounds = {}
            for r in group:
                rounds.setdefault(r['round'], {}).setdefault(r['side'], []).append(r['metrics'])
            for key in ('instructions', 'cycles', 'wall_s'):
                ratios = []
                for sides_of in rounds.values():
                    base = [m[key] for m in sides_of.get('base', []) if m.get(key)]
                    branch = [m[key] for m in sides_of.get('branch', []) if m.get(key)]
                    if base and branch:
                        ratios.append(branch[0] / statistics.mean(base))
                if ratios:
                    low, high = bootstrap(ratios)
                    entry[f'{key}_ratio'] = (geomean(ratios), low, high)
        summary.append(entry)
    return summary


def overall(summary, backend, key):
    """The geomean of the workloads' ratios, with its interval by
    resampling workloads."""
    centers = [s[f'{key}_ratio'][0] for s in summary if s['backend'] == backend and s.get(f'{key}_ratio')]
    if not centers:
        return None
    return (geomean(centers), *bootstrap(centers))


def print_table(summary, comparing):
    def pct(r):
        return f'{100 * (r[0] - 1):+.2f}% [{100 * (r[1] - 1):+.2f}, {100 * (r[2] - 1):+.2f}]' if r else '-'

    def mib(v):
        return f'{v / 2**20:.0f}' if v else '-'
    for s in summary:
        side = 'branch'
        line = (f'{s["workload"]:26} {s["backend"]:11} {s[f"{side}_wall_s"] or 0:6.2f}s '
                f'rss {mib(s[f"{side}_max_rss"]):>5} MiB, footprint {mib(s[f"{side}_peak_footprint"]):>5} MiB, '
                f'{s[f"{side}_collections"] or 0:>5g} GCs, max pause {(s[f"{side}_pause_max_us"] or 0) / 1000:7.2f} ms, '
                f'MMU(10 ms) {s[f"{side}_mmu_10ms"] if s[f"{side}_mmu_10ms"] is not None else 1:.2f}')
        if comparing:
            line += f' | instructions {pct(s.get("instructions_ratio"))}, cycles {pct(s.get("cycles_ratio"))}'
        print(line)
    if comparing:
        for backend in ('vm', 'tree-walker'):
            for key in ('instructions', 'cycles', 'wall_s'):
                g = overall(summary, backend, key)
                if g:
                    print(f'{backend} geomean {key}: {pct(g)}')


def measure(args, workloads, sides, scratch):
    """The runs: per round, each workload and backend on each side in turn,
    under one environment size drawn for the round."""
    order = SIDES_ABA if 'base' in sides else ('branch',)
    rng = random.Random(args.seed)
    rows, skipped, failed = [], {}, {}
    for round_number in range(args.rounds):
        for workload in workloads:
            name = workload['name']
            for backend in workload.get('backends', ['vm']):
                if name in skipped or name in failed:
                    continue
                pad = rng.randrange(PAD_MAX)
                outputs = []
                for position, side in enumerate(order):
                    try:
                        metrics = run_one(sides[side], workload, backend, scratch, pad, args.timeout)
                    except Skip as reason:
                        skipped[name] = str(reason)
                        break
                    except RuntimeError as error:
                        failed[name] = f'{side} {backend}: {error}'
                        break
                    outputs.append(metrics.pop('output'))
                    rows.append({'workload': name, 'backend': backend, 'side': side, 'round': round_number,
                                 'position': position, 'pad': pad, 'metrics': metrics})
                if len({o for o in outputs if o is not None}) > 1 and not workload.get('timing_output'):
                    failed[name] = f'{backend}: the sides printed different answers: {outputs}'
        print(f'round {round_number + 1} of {args.rounds} done', flush=True)
    return rows, skipped, failed


def gc_mode(args, directory, env):
    """benchmarks.py gc: build each side, measure, print the table; the
    report's fields and whether any workload failed."""
    sets = args.set or ['gbs', 'probes', 'barrier', 'io', 'load', 'tw', 'twins']
    if args.large_live:
        sets = list(sets) + ['large-live']
    workloads = load_workloads(sets, args.workload)
    scratch = directory / 'scratch'
    scratch.mkdir(parents=True, exist_ok=True)
    worktree, base_sha = None, None
    try:
        sides = {'branch': build_side('branch', ROOT, env)}
        if args.base:
            if Path(args.base).is_dir():
                root = Path(args.base).resolve()
            else:
                root, base_sha = base_checkout(args.base, ROOT / 'target/benchmark-runs/worktrees')
                worktree = None if args.keep_base else root
            sides['base'] = build_side('base', root, env)
            sides = {label: stage_side(side, scratch) for label, side in sides.items()}
        rows, skipped, failed = measure(args, workloads, sides, scratch)
        # Asked while the staged binaries are there; each side has answered.
        programs = earlier_programs(workloads, sides, failed)
    finally:
        shutil.rmtree(scratch / 'roots', ignore_errors=True)
        # A base worktree builds its own target/, a gigabyte or more.
        if worktree:
            subprocess.run(['git', 'worktree', 'remove', '--force', str(worktree)], cwd=ROOT, check=False)
    for name, reason in skipped.items():
        print(f'SKIPPED {name}: {reason}')
    for name, reason in failed.items():
        print(f'FAILED {name}: {reason}')
    comparing = bool(args.base)
    summary = summarize(rows, comparing)
    print_table(summary, comparing)
    overall_rows = {f'{backend} {key}': overall(summary, backend, key)
                    for backend in ('vm', 'tree-walker') for key in ('instructions', 'cycles', 'wall_s')
                    if comparing and overall(summary, backend, key)}
    report = dict(kind='gc', base=base_sha or args.base, sets=sets, rounds=args.rounds, seed=args.seed,
                  gbs_sha256=hashlib.sha256((GC / 'gbs.json').read_bytes()).hexdigest(),
                  larceny=str(larceny_dir()), skipped=skipped, failed=failed, earlier_programs=programs,
                  geomeans=overall_rows,
                  measurements=summary, runs=rows)
    return report, bool(failed)
