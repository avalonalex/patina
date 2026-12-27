"""Offline subprocess smoke tests; no compiler, interpreter or timing suite needed."""
import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import platform
import re
import resource
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

SOURCE = Path(__file__).resolve().parents[2]


def recording(name):
    """Source for a fake command: it appends `name` and the allocator
    settings its environment carries to FAKE_ROOT's allocator-settings.jsonl."""
    return f'''import json as _json, os as _os, pathlib as _pathlib
with _pathlib.Path(_os.environ['FAKE_ROOT'], 'allocator-settings.jsonl').open('a') as _log:
    _log.write(_json.dumps([{name!r}, sorted(k for k in _os.environ if k.startswith('Malloc'))]) + '\\n')
'''


class BenchmarkRunners(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        (self.root / 'scripts').mkdir()
        for name in ('benchmarks.py', 'gc_bench.py', 'gc_census.py', 'gc_targets.py', 'bench_compare.sh', 'run_benchmarks.sh',
                     'run_gc_benchmarks.sh', 'run_gc_census.sh'):
            shutil.copy2(SOURCE / 'scripts' / name, self.root / 'scripts' / name)
        shutil.copytree(SOURCE / 'crates/patina-tests/bench_programs', self.root / 'crates/patina-tests/bench_programs')
        self.bin = self.root / 'bin'
        self.bin.mkdir()
        self.env = dict(os.environ, PATH=str(self.bin) + os.pathsep + os.environ['PATH'],
                        FAKE_ROOT=str(self.root), MODE='ok')
        self.env.pop('PATINA_BENCH_BACKEND', None)
        self.command('git', 'import sys\nprint("abc123" if "rev-parse" in sys.argv else "", end="")')
        self.command('rustc', 'print("rustc test")')
        self.command('sysctl', 'print("test CPU")')
        self.command('cargo', '''
import json, os, pathlib, sys
root = pathlib.Path(os.environ['FAKE_ROOT'])
(root / 'cargo-args.json').write_text(json.dumps(sys.argv[1:]))
mode = os.environ['MODE']
if mode == 'cargo-fail':
    print('injected Cargo failure', file=sys.stderr)
    sys.exit(17)
if 'build' in sys.argv:
    print(json.dumps({'reason': 'compiler-artifact', 'target': {'name': 'patina'}, 'executable': str(root / 'bin/patina')}))
    sys.exit(0)
home = pathlib.Path(os.environ['CRITERION_HOME'])
(root / 'criterion-home').write_text(str(home))
if mode == 'empty':
    print('plausible time: [1 us 2 us 3 us]')
    sys.exit(0)
backend = os.environ['PATINA_BENCH_BACKEND']
identity = ('wrong' if mode == 'wrong-backend' else backend) + '/phases/execution/sum_100'
folder = home / 'sample/new'
folder.mkdir(parents=True)
(folder / 'benchmark.json').write_text(json.dumps({'full_id': identity}))
median = float('nan') if mode == 'nan' else 2
(folder / 'estimates.json').write_text(json.dumps({'median': {'point_estimate': median, 'confidence_interval': {'lower_bound': 1, 'upper_bound': 3}}}))
(folder / 'sample.json').write_text(json.dumps({'iters': [1, 2], 'times': [] if mode == 'empty-samples' else [2, 4]}))
if mode != 'missing-check':
    pathlib.Path(os.environ['PATINA_BENCH_CHECKS']).write_text(json.dumps({'id': identity, 'correctness': 'passed', 'parameters': {}}) + '\\n')
if mode == 'fail-after-results':
    print('injected late Cargo failure', file=sys.stderr)
    sys.exit(18)
''')
        self.command('patina', '''
import json, os, pathlib, sys
root = pathlib.Path(os.environ['FAKE_ROOT'])
source = pathlib.Path(sys.argv[-1])
with (root / 'interpreter-calls.jsonl').open('a') as log:
    log.write(json.dumps(sys.argv[1:]) + '\\n')
assert '--isolated-libraries' in sys.argv[:-1]
text = source.read_text()
assert '(scheme write)' in text and '(equal? answer ' in text
mode = os.environ['MODE']
if mode in ('interpreter-fail', 'wrong-answer') or (mode == 'second-backend-fail' and '--tree-walker' not in sys.argv):
    print('incorrect benchmark answer' if mode == 'wrong-answer' else 'injected interpreter failure', file=sys.stderr)
    sys.exit(9)
print({'empty': '', 'nan': 'BENCH_OK nan', 'zero': 'BENCH_OK 0', 'negative': 'BENCH_OK -1', 'garbage': 'BENCH_OK bogus', 'unchecked': '1.25'}.get(mode, 'BENCH_OK 1.25'))
''')

    def command(self, name, body):
        path = self.bin / name
        path.write_text('#!/usr/bin/env python3\n' + recording(name) + body)
        path.chmod(0o755)

    def run_script(self, script='run_benchmarks.sh', *args, mode='ok', env=None):
        return subprocess.run(['bash', str(self.root / 'scripts' / script), *args],
                              cwd=self.temporary.name, env=dict(self.env, MODE=mode, **(env or {})),
                              text=True, capture_output=True)

    def reports(self):
        return list((self.root / 'target/benchmark-runs').glob('*/report.json'))

    def assert_failure(self, result, diagnostic):
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(diagnostic, result.stderr)
        self.assertNotIn('Validated ', result.stdout)
        self.assertEqual(self.reports(), [])

    def test_criterion_success_forwards_args_and_uses_fresh_home(self):
        stale = self.root / 'old-criterion'
        stale.mkdir()
        result = self.run_script('run_benchmarks.sh', '--quick', '--backend', 'tree-walker', '--filter', 'sum 100', env={'CRITERION_HOME': str(stale)})
        self.assertEqual(result.returncode, 0, result.stderr)
        args = json.loads((self.root / 'cargo-args.json').read_text())
        self.assertEqual(args[:6], ['bench', '--package', 'patina-tests', '--bench', 'scheme_benchmarks', '--'])
        self.assertEqual(args[-1], 'sum 100')
        self.assertIn('--warm-up-time', args)
        self.assertNotEqual((self.root / 'criterion-home').read_text(), str(stale))
        report = json.loads(self.reports()[0].read_text())
        self.assertEqual(report['backend'], 'tree-walker')
        self.assertEqual(report['revision'], 'abc123')
        self.assertEqual(report['correctness'], 'passed')
        self.assertEqual(report['measurements'][0]['median_ns'], 2)

    def test_cargo_failure_and_late_failure_do_not_publish(self):
        for mode in ('cargo-fail', 'fail-after-results'):
            with self.subTest(mode=mode):
                self.assert_failure(self.run_script(mode=mode), 'exited')

    def test_criterion_rejects_invalid_or_unchecked_measurements(self):
        for mode, message in [('empty', 'no fresh'), ('nan', 'finite positive'), ('empty-samples', 'empty or inconsistent'), ('wrong-backend', 'wrong backend'), ('missing-check', 'checks disagree')]:
            with self.subTest(mode=mode):
                self.assert_failure(self.run_script(mode=mode), message)

    def test_comparison_checks_both_backends_and_cleans_sources(self):
        result = self.run_script('bench_compare.sh', '--quick', '--filter', 'r7rs/fib/20')
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = [json.loads(line) for line in (self.root / 'interpreter-calls.jsonl').read_text().splitlines()]
        self.assertEqual(len(calls), 2)
        self.assertIn('--tree-walker', calls[0][:-1])
        self.assertNotIn('--tree-walker', calls[1])
        self.assertTrue(all(not Path(call[-1]).exists() for call in calls))
        self.assertEqual(json.loads(self.reports()[0].read_text())['measurements'][0]['vm_ms'], 1.25)

    def test_comparison_rejects_failed_empty_unchecked_and_invalid_results(self):
        for mode in ('cargo-fail', 'interpreter-fail', 'second-backend-fail', 'wrong-answer', 'empty', 'nan', 'zero', 'negative', 'garbage', 'unchecked'):
            with self.subTest(mode=mode):
                self.assert_failure(self.run_script('bench_compare.sh', '--quick', '--filter', 'r7rs/fib/20', mode=mode), 'Benchmark failed:')
                calls = self.root / 'interpreter-calls.jsonl'
                if calls.exists():
                    self.assertTrue(all(not Path(json.loads(line)[-1]).exists() for line in calls.read_text().splitlines()))

    def test_invalid_arguments_fail_before_cargo(self):
        for script in ('bench_compare.sh', 'run_benchmarks.sh', 'run_gc_benchmarks.sh'):
            result = self.run_script(script, '--rounds' if script == 'run_gc_benchmarks.sh' else '--filter')
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('expected one argument', result.stderr)
        self.assert_failure(self.run_script('bench_compare.sh', '--filter', 'no-such-case'), 'no comparison workloads')
        self.assertFalse((self.root / 'cargo-args.json').exists())
        result = self.run_script(env={'PATINA_BENCH_BACKEND': 'typo'})
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('must be vm or tree-walker', result.stderr)

    def test_existing_output_is_never_mistaken_for_new_success(self):
        output = self.root / 'baseline.json'
        output.write_text('old baseline')
        result = self.run_script('run_benchmarks.sh', '--output', str(output))
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(output.read_text(), 'old baseline')
        self.assertFalse((self.root / 'cargo-args.json').exists())

    # ------------------------------------------------------------ gc mode

    def fake_checkout(self, root, answer='42', feature='yes'):
        """A checkout at root: a workspace manifest, a lib/, and a release
        binary at target/release/patina that writes a GC log (two paced
        collections and an idle one, then the epilogue's two forced ones) and the epilogue's
        final readings. The binary logs the checkout it was made in, where it
        ran from, whether a lib/ sat at that root, and its program's first
        line. A feature check it answers with `feature` ('fail': it exits 3),
        logged apart."""
        (root / 'lib/scheme').mkdir(parents=True, exist_ok=True)
        (root / 'lib/scheme/base.sld').write_text('(define-library (scheme base))\n')
        (root / 'Cargo.toml').write_text('[workspace]\n')
        binary = root / 'target/release/patina'
        binary.parent.mkdir(parents=True, exist_ok=True)
        binary.write_text(f'''#!/usr/bin/env python3
{recording('gc run')}import json, os, pathlib, sys
exe = pathlib.Path(__file__).absolute()
{self.feature_answer(root, feature)}
with pathlib.Path(os.environ['FAKE_ROOT'], 'gc-calls.jsonl').open('a') as log:
    log.write(json.dumps({{'root': {str(root)!r}, 'argv': sys.argv[1:], 'pad': len(os.environ['PATINA_BENCH_PAD']),
                          'isolated': os.environ.get('PATINA_ISOLATED_LIBRARIES'), 'exe': str(exe),
                          'lib': (exe.parents[2] / 'lib/scheme/base.sld').is_file(),
                          'head': pathlib.Path(sys.argv[-1]).read_text().splitlines()[0]}}) + '\\n')
assert '(gc-stats)' in pathlib.Path(sys.argv[-1]).read_text()
pathlib.Path(os.environ['PATINA_GC_LOG']).write_text(
    'heap,number,start_us,reason,pause_us,mark_us\\n1,1,1000,bytes,300,200\\n1,2,50000,bytes,700,600\\n'
    '1,3,60000,idle,200,100\\n1,4,90000,call,5000,4000\\n1,5,96000,call,4500,4000\\n')
print({answer!r})
print('GC_FINAL live-bytes=1000 committed-bytes=4096 external-bytes=0 resident-bytes=#f '
      'wait-max-bytes=0 wait-site=#f deferral-max-bytes=854658 deferral-site=crates/x.rs:212:25')
''')
        binary.chmod(0o755)

    @staticmethod
    def feature_answer(root, feature):
        """A fake binary's answer to a feature check: `feature` printed, or
        with 'fail' an exit with status 3. It logs the check, its isolation
        and the root of the checkout it was made in to feature-calls.jsonl."""
        return f'''if '/features/' in sys.argv[-1]:
    with pathlib.Path(os.environ['FAKE_ROOT'], 'feature-calls.jsonl').open('a') as log:
        log.write(json.dumps({{'root': {str(root)!r}, 'program': pathlib.Path(sys.argv[-1]).name,
                              'isolated': os.environ.get('PATINA_ISOLATED_LIBRARIES')}}) + '\\n')
    if {feature!r} == 'fail':
        print('injected feature-check failure', file=sys.stderr)
        sys.exit(3)
    print({feature!r})
    sys.exit(0)'''

    def feature_calls(self):
        path = self.root / 'feature-calls.jsonl'
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

    @staticmethod
    def first_line(program):
        return (SOURCE / 'crates/patina-tests/bench_programs/gc' / program).read_text().splitlines()[0]

    def gc_setup(self):
        # A perf that cannot count, as on GitHub's Ubuntu runners: the mode
        # falls back to time(1) alone wherever perf would be used.
        self.command('perf', 'import sys\nprint("perf_event_paranoid setting is 4", file=sys.stderr)\nsys.exit(255)')
        self.command('time', '''
import subprocess, sys
flag, command = sys.argv[1], sys.argv[2:]
status = subprocess.run(command).returncode
if flag == '-l':
    sys.stderr.write('        1.50 real         1.20 user         0.10 sys\\n'
                     '            23412736  maximum resident set size\\n'
                     '                1903  page reclaims\\n'
                     '         11805187762  instructions retired\\n'
                     '          1949912135  cycles elapsed\\n'
                     '            20513176  peak memory footprint\\n')
else:
    sys.stderr.write('\\tUser time (seconds): 1.20\\n'
                     '\\tElapsed (wall clock) time (h:mm:ss or m:ss): 0:01.50\\n'
                     '\\tMaximum resident set size (kbytes): 22864\\n'
                     '\\tMinor (reclaiming a frame) page faults: 1903\\n')
sys.exit(status)
''')
        self.fake_checkout(self.root)
        self.base = self.root / 'base-checkout'
        self.fake_checkout(self.base)

    def gc_calls(self):
        return [json.loads(line) for line in (self.root / 'gc-calls.jsonl').read_text().splitlines()]

    def test_gc_runs_base_branch_base_under_one_pad_per_round(self):
        self.gc_setup()
        result = self.run_script('run_gc_benchmarks.sh', '--workload', 'escape1000', '--workload', 'deriv',
                                 '--rounds', '3', '--base', str(self.base),
                                 env={'LARCENY_DIR': str(self.root / 'no-larceny')})
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('SKIPPED deriv: no Larceny checkout', result.stdout)
        calls = self.gc_calls()
        self.assertEqual([c['root'] for c in calls], [str(self.base), str(self.root), str(self.base)] * 3)
        self.assertTrue(all(c['isolated'] == '1' for c in calls))
        # Each side ran from a copy with its lib/, at sibling roots of the same
        # length (#763), which the run removed afterwards.
        exes = {c['root']: Path(c['exe']) for c in calls}
        base_exe, branch_exe = exes[str(self.base)], exes[str(self.root)]
        self.assertNotEqual(base_exe, branch_exe)
        self.assertEqual(len(str(base_exe)), len(str(branch_exe)))
        self.assertEqual(base_exe.parents[3], branch_exe.parents[3])
        self.assertEqual(base_exe.parents[3].name, 'roots')
        self.assertTrue(all(c['lib'] for c in calls))
        self.assertEqual(list((self.root / 'target/benchmark-runs').glob('*/scratch/roots')), [])
        pads = [c['pad'] for c in calls]
        self.assertTrue(all(len(set(pads[i:i + 3])) == 1 for i in range(0, 9, 3)), pads)
        report = json.loads(self.reports()[0].read_text())
        self.assertEqual(list(report['skipped']), ['deriv'])
        [row] = report['measurements']
        # The epilogue's forced pair is not counted, and the collection
        # before a wait is, though not as a paced one.
        self.assertEqual((row['branch_collections'], row['branch_pause_max_us'], row['branch_mark_mean_us'],
                          row['branch_forced_pause_us']), (3, 700, 300, 5000))
        self.assertEqual(row['branch_paced'], 2)
        # time -l counts instructions on macOS; on Linux the fake perf
        # cannot count, so the mode records none.
        self.assertEqual(row['branch_instructions'], 11805187762 if sys.platform == 'darwin' else None)
        self.assertEqual(row['branch_live_bytes'], 1000)
        self.assertIsNone(row['branch_resident_bytes'])
        self.assertEqual((row['branch_deferral_max_bytes'], row['branch_deferral_site'], row['branch_wait_site']),
                         (854658, ['crates/x.rs:212:25'], None))
        self.assertEqual(row['wall_s_ratio'], [1.0, 1.0, 1.0])
        self.assertEqual('instructions_ratio' in row, sys.platform == 'darwin')

    def test_gc_without_a_base_runs_the_checkout_s_own_binary(self):
        self.gc_setup()
        result = self.run_script('run_gc_benchmarks.sh', '--workload', 'escape1000', '--rounds', '1')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        [exe] = {Path(c['exe']).resolve() for c in self.gc_calls()}
        self.assertEqual(exe, (self.root / 'target/release/patina').resolve())

    def test_gc_fails_without_a_success_report_when_the_sides_disagree(self):
        self.gc_setup()
        self.fake_checkout(self.base, answer='41')
        result = self.run_script('run_gc_benchmarks.sh', '--workload', 'samedepth1000', '--rounds', '1',
                                 '--base', str(self.base))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('FAILED samedepth1000', result.stdout)
        self.assertIn('the sides printed different answers', result.stdout)
        self.assertEqual(self.reports(), [])
        failed = list((self.root / 'target/benchmark-runs').glob('*/failed-report.json'))
        self.assertEqual(len(failed), 1)

    def test_gc_runs_the_earlier_program_on_a_side_without_its_feature(self):
        # #1029 Q1 (i): a base binary from before the handler protocol runs
        # the workload as written before it; the branch, the current text.
        self.gc_setup()
        self.fake_checkout(self.base, feature='no')
        result = self.run_script('run_gc_benchmarks.sh', '--workload', 'abort100', '--workload', 'escape1000',
                                 '--rounds', '2', '--base', str(self.base))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        heads = {(c['root'], c['head']) for c in self.gc_calls() if 'abort100' in c['argv'][-1]}
        self.assertEqual(heads, {(str(self.base), self.first_line('probes/abort100.before.scm')),
                                 (str(self.root), self.first_line('probes/abort100.scm'))})
        # Asked once per side, isolated as a run is; escape1000 asks nothing.
        self.assertEqual(sorted(c['root'] for c in self.feature_calls()), sorted([str(self.base), str(self.root)]))
        self.assertTrue(all(c['program'] == 'prompt-handler-values.scm' and c['isolated'] == '1'
                            for c in self.feature_calls()))
        report = json.loads(self.reports()[0].read_text())
        self.assertEqual(report['earlier_programs'],
                         {'abort100': {'base': 'probes/abort100.before.scm', 'branch': 'probes/abort100.scm'}})
        self.assertIn('EARLIER PROGRAM abort100: base ran probes/abort100.before.scm, branch ran '
                      'probes/abort100.scm', result.stdout)

    def test_gc_runs_the_current_program_on_a_side_with_its_feature(self):
        self.gc_setup()
        result = self.run_script('run_gc_benchmarks.sh', '--workload', 'compose100', '--rounds', '1',
                                 '--base', str(self.base))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual({c['head'] for c in self.gc_calls()}, {self.first_line('probes/compose100.scm')})
        self.assertEqual(json.loads(self.reports()[0].read_text())['earlier_programs'], {})
        self.assertNotIn('EARLIER PROGRAM', result.stdout)

    def test_gc_fails_when_a_feature_check_fails_or_answers_neither(self):
        for feature, diagnostic in (('fail', 'exited 3: injected feature-check failure'),
                                    ('maybe', "printed 'maybe', neither yes nor no")):
            with self.subTest(feature=feature):
                self.gc_setup()
                self.fake_checkout(self.base, feature=feature)
                result = self.run_script('run_gc_benchmarks.sh', '--workload', 'abort100', '--rounds', '1',
                                         '--base', str(self.base))
                self.assertNotEqual(result.returncode, 0)
                self.assertIn('FAILED abort100: base vm: the check of feature prompt-handler-values on base',
                              result.stdout)
                self.assertIn(diagnostic, result.stdout)
                self.assertEqual(self.reports(), [])
                shutil.rmtree(self.root / 'target/benchmark-runs')

    # ------------------------------------------------------------ targets mode

    def targets_setup(self, factor='1.0', rounds=2, basis=True, probes=('samedepth1000', 'retained-continuations'),
                      base_feature='yes'):
        """The targets mode over two probes, samedepth1000 and the retention
        probe, with a fake checkout whose binary prints each program's
        expected answer and a charge, and a fake time(1) that counts a
        probe's instructions as its twin's plus 1,000 a capture, times
        FAKE_FACTOR on the branch side. The basis, when there is one, is
        archived where the mode looks for it, so nothing is built. The
        basis's binary answers a feature check with `base_feature`, the
        checkout's with yes; each logs its program's first line."""
        targets = self.root / 'crates/patina-tests/bench_programs/gc/targets.json'
        table = json.loads(targets.read_text())
        table['probes'] = [p for p in table['probes'] if p['name'] in probes]
        table['rounds'] = rounds
        cpu = 'test CPU' if sys.platform == 'darwin' else (platform.processor() or platform.machine())
        table['machine'] = cpu
        if basis:
            table['basis'] = {'revision': 'abc123', 'cpu': cpu, 'date': '2026-11-29', 'sdk': 'test', 'rounds': 10,
                              'binary_sha256': 'x'}
            for probe in table['probes']:
                probe['basis'] = {'instructions_per_op': 1000, 'cycles_per_op': 500, 'bytes_per_op': 100.0,
                                  'footprint_min': 20513176, 'footprint_max': 20513176}
            table['retention']['basis'] = {'live_bytes_per_kept': 100.0}
        else:
            table['basis'] = table['retention']['basis'] = None
            for probe in table['probes']:
                probe['basis'] = None
        targets.write_text(json.dumps(table, indent=1) + '\n')
        self.command('perf', 'import sys\nsys.exit(255)')
        self.command('time', f'''
import json, os, pathlib, subprocess, sys
flag, command = sys.argv[1], sys.argv[2:]
status = subprocess.run(command).returncode
table = json.loads(pathlib.Path({str(targets)!r}).read_text())
program = pathlib.Path(command[-1]).name
name, which = program[:-len('.scm')].rsplit('.', 1)
ops = {{p['name']: p['ops'] for p in table['probes']}}[name]
factor = float(os.environ['FAKE_FACTOR']) if '/roots/b/' in command[0] else 1.0
if '/roots/b/' in command[0] and name == os.environ.get('FAKE_CHEAP'):
    factor = -0.1
instructions = 10**9 + (int(1000 * ops * factor) if which == 'probe' else 0)
cycles = instructions // 2
# 10 us of user time a capture.
user = 1.2 + (ops * 1e-5 if which == 'probe' else 0)
if flag == '-l':
    sys.stderr.write(f'        1.50 real         {{user:.2f}} user         0.10 sys\\n'
                     f'            23412736  maximum resident set size\\n'
                     f'         {{instructions}}  instructions retired\\n'
                     f'          {{cycles}}  cycles elapsed\\n'
                     f'            20513176  peak memory footprint\\n')
else:
    sys.stderr.write(f'{{instructions}},,instructions:u,100,100.00,,\\n{{cycles}},,cycles:u,100,100.00,,\\n'
                     f'\\tUser time (seconds): {{user:.2f}}\\n\\tElapsed (wall clock) time (h:mm:ss or m:ss): 0:01.50\\n'
                     '\\tMaximum resident set size (kbytes): 22864\\n')
sys.exit(status)
''')
        spec = importlib.util.spec_from_file_location('gc_targets_sdk', SOURCE / 'scripts/gc_targets.py')
        sys.path.insert(0, str(SOURCE / 'scripts'))
        targets_module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(targets_module)
        for root in (self.root, self.root / 'target/benchmark-runs/basis' / f'abc123-{targets_module.sdk_name()}'):
            (root / 'lib/scheme').mkdir(parents=True, exist_ok=True)
            (root / 'Cargo.toml').write_text('[workspace]\n')
            binary = root / 'target/release/patina'
            binary.parent.mkdir(parents=True, exist_ok=True)
            binary.write_text(f'''#!/usr/bin/env python3
import json, os, pathlib, sys
{self.feature_answer(root, 'yes' if root == self.root else base_feature)}
table = json.loads(pathlib.Path({str(targets)!r}).read_text())
program = pathlib.Path(sys.argv[-1])
name, which = program.name[:-len('.scm')].rsplit('.', 1)
with pathlib.Path(os.environ['FAKE_ROOT'], 'targets-calls.jsonl').open('a') as log:
    log.write(json.dumps({{'exe': sys.argv[0], 'program': program.name,
                          'head': program.read_text().splitlines()[0]}}) + '\\n')
probe = {{p['name']: p for p in table['probes']}}[name]
print(probe['output' if which == 'probe' else 'twin_output'])
if '(gc)' in program.read_text():
    print(f"GC_FINAL live-bytes={{200000 if which == 'probe' else 100000}} committed-bytes=1")
else:
    print(f"GC_FINAL bytes-allocated={{5000 + (100 * probe['ops'] if which == 'probe' else 0)}} collections=0")
''')
            binary.chmod(0o755)
        return dict(FAKE_FACTOR=factor)

    def targets_calls(self):
        return [json.loads(line) for line in (self.root / 'targets-calls.jsonl').read_text().splitlines()]

    def test_targets_run_each_probe_beside_its_twin_against_the_basis(self):
        env = self.targets_setup()
        result = self.run_script('run_gc_benchmarks.sh', 'targets', '--rounds', '2', env=env)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        calls = self.targets_calls()
        sides = ['b' if '/roots/b/' in c['exe'] else 'a' for c in calls]
        programs = [c['program'] for c in calls]
        # Round 1: each probe before its twin, on base, branch, base; then
        # the retention pair after (gc). Round 2: each twin first.
        self.assertEqual(programs[:6], ['samedepth1000.probe.scm', 'samedepth1000.twin.scm'] * 3)
        self.assertEqual(sides[:6], ['a', 'a', 'b', 'b', 'a', 'a'])
        half = len(calls) // 2
        self.assertEqual(programs[half:half + 2], ['samedepth1000.twin.scm', 'samedepth1000.probe.scm'])
        report = json.loads(self.reports()[0].read_text())
        self.assertEqual(report['gates'], {'ratios': True, 'basis': True})
        row = {m['probe']: m for m in report['measurements']}['samedepth1000']
        self.assertEqual(row['branch_instructions_per_op'], 1000)
        self.assertEqual(row['instructions_ratio'], [1.0, 1.0, 1.0])
        self.assertAlmostEqual(row['branch_ns_per_op'], 10000)
        self.assertEqual(row['oracle'], {p['name']: p for p in json.loads(
            (self.root / 'crates/patina-tests/bench_programs/gc/targets.json').read_text())['probes']}
            ['samedepth1000']['oracle'])
        self.assertIn('user 10,000 ns/op, oracles chez', result.stdout)
        self.assertEqual(row['branch_bytes_per_op'], 100)
        # Linux's time(1) gives no peak footprint.
        self.assertEqual(row['verdicts'], {'instructions': 'pass', 'bytes': 'pass',
                                           'footprint': 'pass' if sys.platform == 'darwin' else 'no figure'})
        self.assertEqual(report['retention']['branch_live_bytes_per_kept'], [100.0, 100.0])
        self.assertEqual(report['retention']['verdict'], 'pass')
        self.assertEqual(report['geomean_verdict'], 'pass')

    def test_targets_fail_without_a_success_report_past_the_limit(self):
        env = self.targets_setup(factor='1.05')
        result = self.run_script('run_gc_benchmarks.sh', 'targets', '--rounds', '2', env=env)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.reports(), [])
        [failed] = list((self.root / 'target/benchmark-runs').glob('*/failed-report.json'))
        report = json.loads(failed.read_text())
        self.assertIn('samedepth1000 instructions', report['failed'])
        self.assertIn('geomean instructions', report['failed'])

    def test_targets_judge_the_others_where_a_twin_costs_what_its_probe_does(self):
        env = dict(self.targets_setup(), FAKE_CHEAP='samedepth1000')
        result = self.run_script('run_gc_benchmarks.sh', 'targets', '--rounds', '2', env=env)
        self.assertNotEqual(result.returncode, 0)
        [failed] = list((self.root / 'target/benchmark-runs').glob('*/failed-report.json'))
        report = json.loads(failed.read_text())
        self.assertEqual(list(report['failed']), ['samedepth1000 instructions'])
        self.assertIn('instructions per op is not positive', report['failed']['samedepth1000 instructions'])
        rows = {m['probe']: m for m in report['measurements']}
        self.assertEqual(rows['samedepth1000']['branch_instructions_per_op'], -100)
        self.assertIsNone(rows['samedepth1000']['instructions_ratio'])
        self.assertEqual(rows['samedepth1000']['verdicts']['bytes'], 'pass')
        self.assertEqual(rows['retained-continuations']['verdicts']['instructions'], 'pass')
        self.assertEqual((report['geomean'], report['geomean_verdict']), ([1.0, 1.0, 1.0], 'pass'))
        self.assertIn('(without samedepth1000)', result.stdout)

    def test_targets_report_another_base_without_judging_its_ratios(self):
        env = self.targets_setup(factor='1.05')
        targets = self.root / 'crates/patina-tests/bench_programs/gc/targets.json'
        table = json.loads(targets.read_text())
        table['basis']['revision'] = 'def456'
        targets.write_text(json.dumps(table, indent=1) + '\n')
        # The fake git answers abc123 for any revision, whose build the
        # archive holds: a base that is not the basis.
        result = self.run_script('run_gc_benchmarks.sh', 'targets', '--rounds', '2', '--base', 'HEAD~3', env=env)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        report = json.loads(self.reports()[0].read_text())
        self.assertEqual(report['gates'], {'ratios': 'attribution: the base is not the basis', 'basis': True})
        row = {m['probe']: m for m in report['measurements']}['samedepth1000']
        self.assertAlmostEqual(row['instructions_ratio'][0], 1.05)
        self.assertEqual(row['verdicts']['instructions'], 'attribution: the base is not the basis')
        self.assertEqual(row['verdicts']['bytes'], 'pass')

    def test_targets_update_basis_refuses_too_few_rounds(self):
        env = self.targets_setup(basis=False)
        result = self.run_script('run_gc_benchmarks.sh', 'targets', '--rounds', '1', '--update-basis', env=env)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('a basis is taken over at least 2 rounds', result.stderr)
        table = json.loads((self.root / 'crates/patina-tests/bench_programs/gc/targets.json').read_text())
        self.assertIsNone(table['basis'])

    def test_targets_update_basis_refuses_another_machine(self):
        env = self.targets_setup(basis=False)
        targets = self.root / 'crates/patina-tests/bench_programs/gc/targets.json'
        table = json.loads(targets.read_text())
        table['machine'] = 'other CPU'
        targets.write_text(json.dumps(table, indent=1) + '\n')
        result = self.run_script('run_gc_benchmarks.sh', 'targets', '--rounds', '2', '--update-basis', env=env)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('on other CPU', result.stderr)
        self.assertIsNone(json.loads(targets.read_text())['basis'])

    def test_targets_update_basis_stores_the_checkout_s_figures(self):
        env = self.targets_setup(basis=False)
        result = self.run_script('run_gc_benchmarks.sh', 'targets', '--rounds', '2', '--update-basis', env=env)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        table = json.loads((self.root / 'crates/patina-tests/bench_programs/gc/targets.json').read_text())
        self.assertEqual(table['basis']['revision'], 'abc123')
        self.assertEqual(table['basis']['rounds'], 2)
        probe = {p['name']: p for p in table['probes']}['samedepth1000']
        self.assertEqual((probe['basis']['instructions_per_op'], probe['basis']['bytes_per_op'],
                          probe['basis']['footprint_min']),
                         (1000, 100.0, 20513176 if sys.platform == 'darwin' else None))
        self.assertEqual(table['retention']['basis'], {'live_bytes_per_kept': 100.0})
        # Only the checkout ran, base side or none.
        self.assertTrue(all('/roots/b/' in c['exe'] for c in self.targets_calls()))

    def test_targets_run_the_earlier_probe_on_a_basis_without_its_feature(self):
        # The stored basis predates #1029's handler protocol: it runs the
        # probe as written before it, and both sides run the one twin.
        env = self.targets_setup(probes=('abort100', 'retained-continuations'), base_feature='no')
        result = self.run_script('run_gc_benchmarks.sh', 'targets', '--rounds', '2', env=env)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        heads = {('b' if '/roots/b/' in c['exe'] else 'a', c['program'], c['head']) for c in self.targets_calls()
                 if c['program'].startswith('abort100.')}
        self.assertEqual(heads, {('a', 'abort100.probe.scm', self.first_line('probes/abort100.before.scm')),
                                 ('b', 'abort100.probe.scm', self.first_line('probes/abort100.scm')),
                                 ('a', 'abort100.twin.scm', self.first_line('targets/abort100.twin.scm')),
                                 ('b', 'abort100.twin.scm', self.first_line('targets/abort100.twin.scm'))})
        self.assertEqual(len(self.feature_calls()), 2)
        report = json.loads(self.reports()[0].read_text())
        self.assertEqual(report['earlier_programs'],
                         {'abort100': {'base': ['probes/abort100.before.scm', 'targets/abort100.twin.scm'],
                                       'branch': ['probes/abort100.scm', 'targets/abort100.twin.scm']}})
        self.assertIn('EARLIER PROGRAM abort100: base ran probes/abort100.before.scm and targets/abort100.twin.scm',
                      result.stdout)

    def test_targets_run_an_earlier_twin_where_the_probe_names_one(self):
        # compose100's twin captures as its probe does, so a basis without
        # the feature runs both programs as written before it.
        env = self.targets_setup(probes=('compose100', 'retained-continuations'), base_feature='no')
        result = self.run_script('run_gc_benchmarks.sh', 'targets', '--rounds', '2', env=env)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        heads = {('b' if '/roots/b/' in c['exe'] else 'a', c['program'], c['head']) for c in self.targets_calls()
                 if c['program'].startswith('compose100.')}
        self.assertEqual(heads, {('a', 'compose100.probe.scm', self.first_line('probes/compose100.before.scm')),
                                 ('b', 'compose100.probe.scm', self.first_line('probes/compose100.scm')),
                                 ('a', 'compose100.twin.scm', self.first_line('targets/compose100.twin.before.scm')),
                                 ('b', 'compose100.twin.scm', self.first_line('targets/compose100.twin.scm'))})
        report = json.loads(self.reports()[0].read_text())
        self.assertEqual(report['earlier_programs']['compose100']['base'],
                         ['probes/compose100.before.scm', 'targets/compose100.twin.before.scm'])

    def test_targets_run_the_current_probe_on_a_basis_with_its_feature(self):
        env = self.targets_setup(probes=('compose100', 'retained-continuations'))
        result = self.run_script('run_gc_benchmarks.sh', 'targets', '--rounds', '2', env=env)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual({c['head'] for c in self.targets_calls() if c['program'] == 'compose100.probe.scm'},
                         {self.first_line('probes/compose100.scm')})
        self.assertEqual(json.loads(self.reports()[0].read_text())['earlier_programs'], {})

    def test_targets_fail_when_a_feature_check_fails(self):
        env = self.targets_setup(probes=('compose100', 'retained-continuations'), base_feature='fail')
        result = self.run_script('run_gc_benchmarks.sh', 'targets', '--rounds', '2', env=env)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('FAILED compose100: base probe: the check of feature prompt-handler-values on base',
                      result.stdout)
        self.assertEqual(self.reports(), [])

    def census_binary(self):
        """A fake census binary: it logs its arguments, environment and
        descriptor limit, and writes one small summary and its two logs."""
        binary = self.root / 'target/gc-census/release/patina'
        binary.parent.mkdir(parents=True)
        binary.write_text('#!/usr/bin/env python3\n' + recording('census run') + '''
import json, os, pathlib, resource, sys
with pathlib.Path(os.environ['FAKE_ROOT'], 'census-calls.jsonl').open('a') as log:
    log.write(json.dumps({'stress': os.environ.get('PATINA_GC_CENSUS_NURSERY'), 'census': os.environ['PATINA_GC_CENSUS'],
                          'argv': sys.argv[1:], 'out': os.environ['PATINA_GC_CENSUS_OUT'], 'cwd': os.getcwd(),
                          'nofile': resource.getrlimit(resource.RLIMIT_NOFILE)[0]}) + '\\n')
z = [0] * 14
pathlib.Path(os.environ['PATINA_GC_CENSUS_OUT']).write_text('\\n'.join([
    'collections 1', 'alloc_total 10', 'alloc_by_arena [10, 0, 0, 0]', 'bytes_by_arena [160, 0, 0, 0]',
    'today_bytes_by_arena [160, 0, 0, 0]', f'vec_len {z}', f'str_len {z}', f'obj_variant {[0] * 30}',
    f'closure_fv {z}', f'record_fields {z}', f'size_hist {[10] + [0] * 15}',
    f'young_alloc_class1 {[10] + [0] * 8}', f'young_surv_class1 {[1] + [0] * 8}']) + '\\n')
pathlib.Path(os.environ['PATINA_GC_CENSUS_LOG']).write_text(
    'live_bytes,frames,regs,live_pairs,live_vectors,live_strings,live_objects,arena_pairs,arena_vectors,'
    'arena_strings,arena_objects\\n160,3,30,1,0,0,0,10,0,0,0\\n')
pathlib.Path(os.environ['PATINA_GC_LOG']).write_text(
    'roots_us,mark_us,weak_us,sweep_us\\n1,1,0,1\\n')
# Each workload's own answer, the same on each of its runs; or, for the
# comparison's tests, one that moves with the configuration or the backend,
# or a Larceny workload's timing line.
mode = os.environ['MODE']
program = pathlib.Path(next(a for a in sys.argv if a.endswith('.scm')))
if mode == 'grow-deeprec':
    # Runs of large garbage under a stress configuration: deeprec grows to
    # 250 MiB and waits to be killed; the others, once it grows, hold
    # 150 MiB a while and finish. Neither passes 358 MiB alone; together
    # they do.
    import time
    growing = pathlib.Path(os.environ['FAKE_ROOT'], 'growing')
    if program.stem == 'deeprec':
        growing.write_text('')
        grown = b'\\x01' * (250 * 2**20)
        time.sleep(10)
    else:
        deadline = time.time() + 10
        while not growing.exists() and time.time() < deadline:
            time.sleep(0.01)
        grown = b'\\x01' * (150 * 2**20)
        time.sleep(1.5)
if mode == 'hang' and program.stem == 'deeprec':
    import time
    time.sleep(8)
    pathlib.Path(os.environ['FAKE_ROOT'], 'hang-finished').write_text('')
print({'answer-by-stress': os.environ.get('PATINA_GC_CENSUS_NURSERY', 'default'),
       'answer-by-backend': str('--tree-walker' in sys.argv),
       'larceny-elapsed': 'Elapsed time: ' + os.environ.get('PATINA_GC_CENSUS_NURSERY', 'default')}.get(mode, program.stem))
''')
        binary.chmod(0o755)

    def census_calls(self):
        """The fake census binary's calls, each with the program it ran."""
        calls = [json.loads(line) for line in (self.root / 'census-calls.jsonl').read_text().splitlines()]
        for call in calls:
            call['program'] = next(a for a in call['argv'] if a.endswith('.scm'))
        return calls

    def test_census_runs_each_configuration_with_the_census_on(self):
        self.census_binary()
        result = self.run_script('run_gc_census.sh', '--workload', 'deeprec', '--config', 'default',
                                 '--config', 's64K', '--jobs', '1')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        calls = self.census_calls()
        self.assertEqual(sorted(str(c['stress']) for c in calls), ['65536', 'None'])
        self.assertTrue(all(c['census'] == '1' for c in calls))
        # The census runs the program alone, without the gc mode's epilogue.
        program = Path(calls[0]['program']).read_text()
        self.assertNotIn('gc-stats', program)
        report = json.loads(self.reports()[0].read_text())
        self.assertEqual(report['kind'], 'census')
        self.assertEqual(report['measurements']['vm']['survival']['deeprec']['s64K'], 0.1)
        # Half of the machine's memory, for the runs together.
        sys.path.insert(0, str(SOURCE / 'scripts'))
        import gc_bench
        self.assertEqual(report['memory_budget'], int(0.5 * gc_bench.physical_memory()))
        self.assertIn('live heaps (headered): deeprec 0 MB', result.stdout)

    def test_census_runs_each_workload_on_each_of_its_backends(self):
        # #777: the census ran every workload on the VM, its `tw` rows too.
        self.census_binary()
        result = self.run_script('run_gc_census.sh', '--workload', 'deeprec', '--workload', 'tw-deeprec',
                                 '--workload', 'samedepth1000', '--config', 'default', '--jobs', '1')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        runs = {}
        for call in self.census_calls():
            argv, program = call['argv'], call['program']
            backend = 'tree-walker' if '--tree-walker' in argv else 'vm'
            # The flag before the program, and the workload's arguments
            # after it: tw-deeprec passes its depth.
            args = ['200000'] if Path(program).stem == 'tw-deeprec' else []
            self.assertEqual(argv, (['--tree-walker'] if backend == 'tree-walker' else []) + [program] + args)
            runs.setdefault(Path(program).stem, []).append((backend, Path(call['out']).name))
        self.assertEqual(runs['deeprec'], [('vm', 'deeprec-default.txt')])
        self.assertEqual(runs['tw-deeprec'], [('tree-walker', 'tw-deeprec-tw-default.txt')])
        self.assertEqual(sorted(runs['samedepth1000']), [('tree-walker', 'samedepth1000-tw-default.txt'),
                                                         ('vm', 'samedepth1000-default.txt')])
        report = json.loads(self.reports()[0].read_text())
        self.assertEqual(sorted(report['summaries']),
                         ['deeprec', 'samedepth1000', 'samedepth1000-tw', 'tw-deeprec-tw'])
        # Each backend's rows count its own runs alone.
        measured = report['measurements']
        self.assertEqual(sorted(measured['vm']['survival']), ['deeprec', 'samedepth1000'])
        self.assertEqual(sorted(measured['tree-walker']['survival']), ['samedepth1000', 'tw-deeprec'])
        self.assertEqual(measured['vm']['allocations'], 20)
        self.assertEqual(measured['tree-walker']['allocations'], 20)
        self.assertIn('tree-walker:', result.stdout)

    def test_census_skips_examples_and_keeps_a_workload_s_descriptor_limit(self):
        self.census_binary()
        # A soft limit other than port-churn's, so that an inherited one
        # cannot pass for it.
        soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
        resource.setrlimit(resource.RLIMIT_NOFILE, (512, hard))
        self.addCleanup(resource.setrlimit, resource.RLIMIT_NOFILE, (soft, hard))
        result = self.run_script('run_gc_census.sh', '--workload', 'many-heaps', '--workload', 'port-churn',
                                 '--config', 'default', '--jobs', '1')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('SKIPPED many-heaps', result.stdout)
        [call] = self.census_calls()
        program = call['program']
        self.assertEqual(Path(program).stem, 'port-churn')
        # Its output file, in the run's scratch directory.
        self.assertEqual(call['argv'], [program, str(Path(program).parent / 'port-churn.txt')])
        self.assertEqual(call['nofile'], 1024)

    def test_census_gives_each_run_its_own_scratch_directory(self):
        # #795: a workload's runs shared one, so a file workload's runs
        # wrote over each other's file.
        self.census_binary()
        result = self.run_script('run_gc_census.sh', '--workload', 'port-churn', '--workload', 'samedepth1000',
                                 '--config', 'default', '--config', 's64K', '--jobs', '2')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        calls = self.census_calls()
        self.assertEqual(len(calls), 6)
        programs = [call['program'] for call in calls]
        self.assertEqual(len(set(programs)), 6)
        files = [call['argv'][-1] for call in calls if Path(call['program']).stem == 'port-churn']
        self.assertEqual(len(set(files)), 2)
        for call in calls:
            # Each in its run's own directory, <run>-<config>, and run from
            # its run/ there, where the Larceny io workloads write outputs/.
            run = Path(call['out']).stem
            self.assertEqual(Path(call['program']).parent.name, run)
            self.assertEqual(Path(call['cwd']).resolve(), (Path(call['program']).parent / 'run').resolve())

    def test_census_fails_when_a_workload_s_runs_print_different_answers(self):
        self.census_binary()
        result = self.run_script('run_gc_census.sh', '--workload', 'deeprec', '--config', 'default',
                                 '--config', 's64K', '--jobs', '1', mode='answer-by-stress')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('FAILED deeprec: the runs printed different answers', result.stdout)
        self.assertEqual(self.reports(), [])
        self.assertEqual(len(list((self.root / 'target/benchmark-runs').glob('*/failed-report.json'))), 1)

    def test_census_compares_a_workload_s_answers_across_its_backends(self):
        self.census_binary()
        result = self.run_script('run_gc_census.sh', '--workload', 'samedepth1000', '--config', 'default',
                                 '--jobs', '1', mode='answer-by-backend')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('FAILED samedepth1000: the runs printed different answers', result.stdout)
        self.assertEqual(self.reports(), [])

    def test_census_does_not_compare_a_timing_workload_s_answers(self):
        self.census_binary()
        result = self.run_script('run_gc_census.sh', '--workload', 'ephem-chain-16k-forward', '--config', 'default',
                                 '--config', 's64K', '--jobs', '1', mode='answer-by-stress')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(len(self.census_calls()), 2)

    def test_census_does_not_compare_a_larceny_workload_s_timings(self):
        self.census_binary()
        # A checkout with nboyer's two sources; its input is Patina's text.
        larceny = self.root / 'larceny'
        r7rs = larceny / 'test/Benchmarking/R7RS'
        (r7rs / 'src').mkdir(parents=True)
        (r7rs / 'inputs').mkdir()
        (r7rs / 'src/nboyer.scm').write_text('(define x 1)\n')
        (r7rs / 'src/common.scm').write_text('(define y 2)\n')
        result = self.run_script('run_gc_census.sh', '--workload', 'nboyer', '--config', 'default', '--config', 's64K',
                                 '--jobs', '1', mode='larceny-elapsed', env={'LARCENY_DIR': str(larceny)})
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(len(self.census_calls()), 2)

    def test_census_kills_the_largest_run_past_its_memory_budget(self):
        # #797: four runs of large garbage side by side took a 24 GiB
        # machine to a kernel panic.
        self.census_binary()
        result = self.run_script('run_gc_census.sh', '--workload', 'deeprec', '--workload', 'libload',
                                 '--config', 'default', '--jobs', '2', '--memory-budget', '0.35',
                                 mode='grow-deeprec')
        self.assertNotEqual(result.returncode, 0)
        # The larger of the two runs alive at the reading, and only it.
        self.assertIn('FAILED deeprec default: killed at', result.stdout)
        self.assertIn('past its memory budget of 358 MiB', result.stdout)
        self.assertIn('libload default: done', result.stdout)
        [run] = (self.root / 'target/benchmark-runs').glob('*/')
        report = json.loads((run / 'failed-report.json').read_text())
        self.assertEqual(sorted(report['failed']), ['deeprec default'])
        # Killed, not left to finish its sleep and print.
        self.assertEqual((run / 'census/deeprec-default.stdout').read_text(), '')
        self.assertEqual(report['memory_budget'], int(0.35 * 2**30))
        self.assertGreater(report['peak_footprints']['libload']['default'], 150 * 2**20)
        self.assertGreater(report['memory_peak_total'], int(0.35 * 2**30))

    def test_census_refuses_a_memory_budget_that_is_not_a_positive_number(self):
        for value in ('0', '-1', 'nan', 'inf'):
            result = self.run_script('run_gc_census.sh', '--workload', 'deeprec', '--memory-budget', value)
            self.assertNotEqual(result.returncode, 0, value)
            self.assertIn('--memory-budget must be a positive number of GiB', result.stderr)
        self.assertFalse((self.root / 'cargo-args.json').exists())

    def test_census_stops_a_run_at_its_timeout(self):
        self.census_binary()
        result = self.run_script('run_gc_census.sh', '--workload', 'deeprec', '--config', 'default',
                                 '--timeout', '1', mode='hang')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('FAILED deeprec default: ', result.stdout)
        self.assertIn('timed out after 1', result.stdout)
        self.assertFalse((self.root / 'hang-finished').exists())

    def test_census_refuses_a_workload_named_like_a_tree_walker_run(self):
        self.census_binary()
        path = self.root / 'crates/patina-tests/bench_programs/gc/gbs.json'
        table = json.loads(path.read_text())
        deeprec = next(w for w in table['workloads'] if w['name'] == 'deeprec')
        table['workloads'].append(dict(deeprec, name='deeprec-tw'))
        path.write_text(json.dumps(table))
        result = self.run_script('run_gc_census.sh', '--workload', 'deeprec-tw', '--config', 'default')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('names a tree-walker run', result.stderr)
        self.assertFalse((self.root / 'census-calls.jsonl').exists())

    # ------------------------------------------- the caller's environment

    # Two of macOS's allocator settings, each of which turns off the
    # allocator's per-thread cache there (#862); elsewhere, two variables.
    ALLOCATOR_SETTINGS = {'MallocNanoZone': '0', 'MallocXzoneThreadCaching': '0'}

    def allocator_settings(self, name):
        """What each run of the fake command `name` found of the caller's
        allocator settings."""
        log = (self.root / 'allocator-settings.jsonl').read_text().splitlines()
        return [found for command, found in map(json.loads, log) if command == name]

    def assert_runs_without_allocator_settings(self, script, *args, measured):
        """`script`, started with ALLOCATOR_SETTINGS in its environment, hands
        none of them to a run of the fake commands `measured`."""
        result = self.run_script(script, *args, env=self.ALLOCATOR_SETTINGS)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        # The control: the caller had them. git, which the runner asks for
        # the revision and measures nothing with, inherits them.
        self.assertIn(sorted(self.ALLOCATOR_SETTINGS), self.allocator_settings('git'))
        for name in measured:
            runs = self.allocator_settings(name)
            self.assertTrue(runs, f'{name} never ran')
            self.assertEqual([found for found in runs if found], [], name)

    def test_a_gc_run_gets_none_of_the_caller_s_allocator_settings(self):
        self.gc_setup()
        self.assert_runs_without_allocator_settings(
            'run_gc_benchmarks.sh', '--workload', 'escape1000', '--rounds', '2', '--base', str(self.base),
            measured=['gc run'])
        self.assertEqual(len(self.allocator_settings('gc run')), 6)

    def test_a_census_run_gets_none_of_the_caller_s_allocator_settings(self):
        self.census_binary()
        self.assert_runs_without_allocator_settings(
            'run_gc_census.sh', '--workload', 'deeprec', '--config', 'default', '--jobs', '1',
            measured=['census run'])

    def test_a_timed_run_gets_none_of_the_caller_s_allocator_settings(self):
        # The comparison's interpreter, and Cargo, under which Criterion
        # times its benchmarks.
        self.assert_runs_without_allocator_settings(
            'bench_compare.sh', '--quick', '--filter', 'r7rs/fib/20', measured=['patina', 'cargo'])
        (self.root / 'allocator-settings.jsonl').unlink()
        self.assert_runs_without_allocator_settings('run_benchmarks.sh', '--quick', measured=['cargo'])


class GcArithmetic(unittest.TestCase):
    """scripts/gc_bench.py's parsing and statistics, on synthetic input."""

    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location('gc_bench', SOURCE / 'scripts/gc_bench.py')
        cls.gc = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.gc)

    def test_time_reports_of_both_platforms(self):
        mac = self.gc.parse_time('  2.47 real  2.11 user  0.14 sys\n  1069  maximum resident set size\n'
                                 '  7 page reclaims\n  99 instructions retired\n  50 cycles elapsed\n'
                                 '  1000  peak memory footprint\n')
        self.assertEqual((mac['wall_s'], mac['max_rss'], mac['instructions'], mac['peak_footprint']),
                         (2.47, 1069, 99, 1000))
        linux = self.gc.parse_time('99,,instructions:u,100,100.00,,\n50,,cycles:u,100,100.00,,\n'
                                   '\tUser time (seconds): 1.5\n\tElapsed (wall clock) time (h:mm:ss or m:ss): 1:02.50\n'
                                   '\tMaximum resident set size (kbytes): 2\n')
        self.assertEqual((linux['wall_s'], linux['max_rss'], linux['instructions'], linux['cycles']),
                         (62.5, 2048, 99, 50))
        self.assertIsNone(linux['peak_footprint'])

    def test_perf_is_used_only_where_it_can_count(self):
        with tempfile.TemporaryDirectory() as directory:
            perf = Path(directory) / 'perf'
            for status, usable in ((255, False), (0, True)):
                perf.write_text(f'#!/bin/sh\nexit {status}\n')
                perf.chmod(0o755)
                self.gc.perf_usable.cache_clear()
                with mock.patch.dict(os.environ, PATH=directory), contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual(self.gc.perf_usable(), str(perf) if usable else None)
        self.gc.perf_usable.cache_clear()

    def test_mmu_takes_the_worst_window_inside_the_run(self):
        # A 5 ms pause from 10 ms to 15 ms in a run that ends at 100 ms.
        intervals = [(10_000, 15_000), (99_000, 100_000)]
        result = self.gc.mmu(intervals, (1, 5, 10, 50, 95))
        self.assertEqual(result[1], 0.0)
        self.assertEqual(result[5], 0.0)
        self.assertAlmostEqual(result[10], 0.5)
        self.assertAlmostEqual(result[50], 0.9)
        # Only a window this wide holds both pauses.
        self.assertAlmostEqual(result[95], 1 - 6 / 95)
        self.assertEqual(self.gc.mmu([], (10,)), {10: 1.0})

    def test_counted_input_keeps_the_rest_of_the_checkout_s_input(self):
        self.assertEqual(self.gc.apply_input({'count': 7}, '; note\n100   ; runs\n(x y)\n'), '; note\n7   ; runs\n(x y)\n')
        self.assertEqual(self.gc.apply_input({'text': '1\n2\n'}, 'ignored'), '1\n2\n')

    def test_ratios_are_branch_over_the_round_s_base_mean(self):
        runs = []
        for round_number, (a, b, c) in enumerate([(100, 110, 100), (90, 99, 110)]):
            for position, (side, value) in enumerate(zip(('base', 'branch', 'base'), (a, b, c))):
                runs.append({'workload': 'w', 'backend': 'vm', 'side': side, 'round': round_number,
                             'position': position, 'metrics': {'instructions': value, 'mmu': {10: 1.0}}})
        [row] = self.gc.summarize(runs, True)
        center, low, high = row['instructions_ratio']
        self.assertAlmostEqual(center, (1.1 * 0.99) ** 0.5)
        self.assertLessEqual(low, center)
        self.assertGreaterEqual(high, center)
        self.assertEqual(self.gc.bootstrap([1.25] * 10), (1.25, 1.25))

    def test_a_float_kernel_s_fixnum_twin(self):
        # K6 (#1058): constants and the operations that must know the scale,
        # and neither a name nor an exact number.
        self.assertEqual(self.gc.fixed_point('(define (pt*x-1.5 a) (+ (* a -0.5) (- (/ a 2.) (sqrt a)) 16 1.5))'),
                         '(define (pt*x-1.5 a) (+ (fixed-* a -524288) (- (fixed-/ a 2097152) (fixed-sqrt a)) 16 '
                         '1572864))')
        self.assertEqual(self.gc.fixed_point("'#( 0.25\n -1.0) (inexact x) (atan* x) (list * /)"),
                         "'#( 262144\n -1048576) (fixed-inexact x) (atan* x) (list * /)")
        shim = (SOURCE / 'crates/patina-tests/bench_programs/gc/shims/fixed-point.scm').read_text()
        self.assertEqual(set(re.findall(r'\b\d{5,}\b', shim)), {str(self.gc.FIXED_ONE)})
        for call in ('*', '/', 'inexact', 'sqrt', 'sin', 'cos', 'atan'):
            self.assertRegex(shim, r'\(define(-syntax)? \(?fixed-' + re.escape(call) + r'\s')

    def test_the_table_s_workloads(self):
        table = json.loads((self.gc.GC / 'gbs.json').read_text())['workloads']
        names = [w['name'] for w in table]
        self.assertEqual(len(names), len(set(names)))
        # The census names a tree-walker run so (#777).
        self.assertEqual([n for n in names if n.endswith('-tw')], [])
        gbs = [w['name'] for w in table if 'gbs' in w['sets']]
        self.assertEqual(gbs, ['nboyer', 'deriv', 'gcbench', 'destruc', 'quicksort', 'gcold', 'mperm', 'queue3',
                               'fibfp', 'mbrot', 'nucleic', 'ctak', 'fibc', 'generator', 'deeprec', 'libload',
                               'hashtable0', 'eqtable', 'dynamic', 'earley'])
        # The programs with a figure under "Inlined" in
        # PRD/study/jit/measurements.md §6, by which the JIT plan's gates are
        # read (#1403), each on the VM alone.
        study = (SOURCE / 'PRD/study/jit/measurements.md').read_text()
        rows = study.split('| Program | Inlined |', 1)[1].split('\n\n', 1)[0]
        inlined = re.findall(r'^\| (\w+) \| [\d.]+ \|', rows, re.M)
        self.assertEqual(len(inlined), 36)
        r7rs = [w for w in table if 'r7rs' in w['sets']]
        self.assertEqual(sorted(w['name'] for w in r7rs), inlined)
        for w in r7rs:
            self.assertEqual((w['kind'], w['source'], w.get('backends', ['vm'])), ('larceny-r7rs', w['name'], ['vm']))
        # #836's question 1, (ii), the owner's ruling of 2026-11-08: tak not in
        # gbs, run by --workload tak.
        self.assertEqual([w['sets'] for w in table if w['name'] == 'tak'], [['r7rs']])
        self.assertEqual([w['name'] for w in table if not w['sets']], [])
        for w in table:
            if w['kind'] == 'patina':
                self.assertTrue((self.gc.GC / w['source']).exists(), w['name'])
            if w['kind'] == 'larceny-r7rs':
                self.assertTrue('count' in w['input'] or 'text' in w['input'], w['name'])
            if w['kind'] == 'larceny-gc':
                self.assertIn('entry', w)
            for d in w.get('libraries', []):
                self.assertTrue((self.gc.GC / d).is_dir(), w['name'])
            if 'before' in w:
                self.assertEqual(w['kind'], 'patina', w['name'])
                self.assertTrue((self.gc.GC / w['before']['source']).is_file(), w['name'])
                self.assertTrue(self.gc.feature_program(w['before']['feature']).is_file(), w['name'])
        # #1029 Q1 (i): the two probes of the prompt protocol, for a binary
        # before its handler protocol.
        self.assertEqual({w['name']: w['before'] for w in table if 'before' in w},
                         {name: {'feature': 'prompt-handler-values', 'source': f'probes/{name}.before.scm'}
                          for name in ('abort100', 'compose100')})
        with self.assertRaises(ValueError):
            self.gc.load_workloads([], ['no-such-workload'])

    def test_a_workload_s_libraries_are_searched_before_its_program(self):
        # The nested churn probe loads its library at a call, from its own
        # directory, which an isolated run does not search (#948).
        [w] = self.gc.load_workloads([], ['nested-churn'])
        flags = self.gc.library_flags(w)
        self.assertEqual(flags, ['-A', str(self.gc.GC / 'probes/libs')])
        self.assertEqual(self.gc.interpreter_command('patina', 'tree-walker', 'p.scm', ['x'], flags),
                         ['patina', '--tree-walker', '-A', str(self.gc.GC / 'probes/libs'), 'p.scm', 'x'])
        self.assertEqual(self.gc.library_flags({'name': 'w'}), [])


class CaptureTargets(unittest.TestCase):
    """scripts/gc_targets.py's table, arithmetic and verdicts (#941)."""

    @classmethod
    def setUpClass(cls):
        sys.path.insert(0, str(SOURCE / 'scripts'))
        spec = importlib.util.spec_from_file_location('gc_targets', SOURCE / 'scripts/gc_targets.py')
        cls.t = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.t)

    def table(self, **basis):
        return {'rounds': 10, 'limits': {'instructions': 1.02, 'geomean': 1.01, 'footprint': 2.0},
                'resolution': {'bytes_per_op': 0.1, 'live_bytes_per_kept': 1.0},
                'machine': 'c', 'basis': {'revision': 'r', 'cpu': 'c'},
                'probes': [{'name': 'p', 'ops': 10, 'basis': dict({'bytes_per_op': 100.0, 'footprint_min': 50,
                                                                   'footprint_max': 100},
                                                                   **basis)}],
                'retention': {'probe': 'p', 'kept': 10, 'basis': {'live_bytes_per_kept': 50}}}

    @staticmethod
    def rows(per_round, probe='p', ops=10, twin=1000, bytes_delta=1000, footprint=150):
        """Rows for base/branch/base rounds whose probe's instructions per op
        are (base, branch, base) as given, with a fixed twin."""
        rows = []
        for round_number, values in enumerate(per_round):
            for position, (side, value) in enumerate(zip(('base', 'branch', 'base'), values)):
                for which, instructions in (('probe', twin + value * ops), ('twin', twin)):
                    rows.append({'probe': probe, 'kind': 'ops', 'which': which, 'side': side, 'round': round_number,
                                 'position': position, 'metrics': {
                                     'instructions': instructions, 'cycles': instructions,
                                     'bytes_allocated': 5000 + (bytes_delta if which == 'probe' else 0),
                                     'peak_footprint': footprint}})
                for which, live in (('probe', 1500), ('twin', 1000)):
                    rows.append({'probe': probe, 'kind': 'retention', 'which': which, 'side': side,
                                 'round': round_number, 'position': position, 'metrics': {'live_bytes': live}})
        return rows

    def verdicts(self, rows, table=None, gates=None):
        table = table or self.table()
        summary, geomean, retention = self.t.summarize(rows, table, ('base', 'branch', 'base'))
        verdict, failures = self.t.judge(summary, geomean, retention, table,
                                         gates or {'ratios': True, 'basis': True})
        return summary[0], verdict, retention, failures

    def test_a_non_positive_cycle_reading_drops_its_round_not_the_run(self):
        # #969: a short probe's cycles per op are noise-sized, and one
        # negative reading in a reported column used to fail the report.
        rows = self.rows([(100, 100, 100)] * 10)
        for row in rows:
            if row['round'] == 3 and row['side'] == 'base' and row['which'] == 'probe' and row['kind'] == 'ops':
                row['metrics']['cycles'] = 0
        entry, verdict, _, failures = self.verdicts(rows)
        self.assertEqual(entry['cycles_dropped_rounds'], [3])
        self.assertIsNotNone(entry['cycles_ratio'])
        self.assertFalse(failures)

    def test_a_non_positive_instruction_reading_still_fails_the_run(self):
        rows = self.rows([(100, 100, 100)] * 10)
        for row in rows:
            if row['round'] == 3 and row['side'] == 'branch' and row['which'] == 'probe' and row['kind'] == 'ops':
                row['metrics']['instructions'] = 0
        entry, verdict, _, failures = self.verdicts(rows)
        self.assertIsNone(entry['instructions_ratio'])
        self.assertEqual(entry['verdicts']['instructions'], 'FAIL')
        self.assertIn('instructions per op is not positive', failures['p instructions'])
        self.assertEqual(verdict, 'no ratio')
        # Nor does a run that judges no ratio pass it.
        _, _, _, failures = self.verdicts(rows, gates={'ratios': 'attribution', 'basis': True})
        self.assertIn('p instructions', failures)

    def test_the_targets_table(self):
        table = self.t.load_targets()
        names = [p['name'] for p in table['probes']]
        # Ruling 5's set: the seven probes, the three new ones, and ctak and
        # fibc through twins of their own; not generator.
        self.assertEqual(names, ['samedepth1000', 'escape1000', 'pingpong1000', 'ctakdeep', 'abort100',
                                 'retained-continuations', 'poll-callcc', 'reenter1000', 'compose100',
                                 'capture-extents1000', 'ctak-capture', 'fibc-capture'])
        self.assertEqual((table['limits'], table['rounds']),
                         ({'instructions': 1.02, 'geomean': 1.01, 'footprint': 2.0}, 10))
        gbs = {w['name'] for w in json.loads((self.t.GC / 'gbs.json').read_text())['workloads']
               if 'probes' in w['sets']}
        for probe in table['probes']:
            if probe['probe'].startswith('probes/'):
                self.assertIn(probe['name'], gbs)
            self.assertTrue(probe['twin'].startswith('targets/'), probe['name'])
            if 'before' in probe:
                for key in ('probe', 'twin'):
                    if key in probe['before']:
                        self.assertTrue((self.t.GC / probe['before'][key]).is_file(), probe['name'])
                self.assertTrue(self.t.gc_bench.feature_program(probe['before']['feature']).is_file())
        self.assertEqual({p['name']: p['before'] for p in table['probes'] if 'before' in p},
                         {'abort100': {'feature': 'prompt-handler-values', 'probe': 'probes/abort100.before.scm'},
                          'compose100': {'feature': 'prompt-handler-values', 'probe': 'probes/compose100.before.scm',
                                         'twin': 'targets/compose100.twin.before.scm'}})

    def test_a_probe_fails_only_when_its_whole_interval_clears_the_limit(self):
        # About +3%, every round: the interval clears 1.02.
        probe, verdict, _, failures = self.verdicts(self.rows([(100, 103, 100)] * 10))
        self.assertAlmostEqual(probe['instructions_ratio'][0], 1.03)
        self.assertEqual(probe['verdicts']['instructions'], 'FAIL')
        self.assertEqual(verdict, 'FAIL')
        self.assertIn('p instructions', failures)
        # +3% in half the rounds and +0% in the rest: the interval straddles.
        probe, verdict, _, failures = self.verdicts(self.rows([(100, 103, 100), (100, 100, 100)] * 5))
        self.assertLessEqual(probe['instructions_ratio'][1], 1.02)
        self.assertEqual(probe['verdicts']['instructions'], 'pass')
        self.assertNotIn('p instructions', failures)

    def test_the_geomean_has_its_own_tighter_limit(self):
        # +1.5% every round passes a probe and fails the geomean.
        probe, verdict, _, failures = self.verdicts(self.rows([(200, 203, 200)] * 10))
        self.assertEqual(probe['verdicts']['instructions'], 'pass')
        self.assertEqual(verdict, 'FAIL')
        self.assertEqual(list(failures), ['geomean instructions'])

    def test_ratios_are_branch_over_the_round_s_base_mean(self):
        probe, _, _, _ = self.verdicts(self.rows([(100, 105, 110)] * 10))
        self.assertAlmostEqual(probe['instructions_ratio'][0], 1.0)
        self.assertEqual((probe['base_instructions_per_op'], probe['branch_instructions_per_op']), (105, 105))

    def test_charged_bytes_are_identical_and_never_above_the_basis_to_the_resolution(self):
        probe, _, _, failures = self.verdicts(self.rows([(100, 100, 100)] * 10))
        self.assertEqual((probe['branch_bytes_per_op'], probe['verdicts']['bytes']), (100, 'pass'))
        # 0.1 B per op above the basis is within the resolution; 0.2 is not.
        probe, _, _, _ = self.verdicts(self.rows([(100, 100, 100)] * 10, bytes_delta=1001))
        self.assertEqual(probe['verdicts']['bytes'], 'pass')
        probe, _, _, failures = self.verdicts(self.rows([(100, 100, 100)] * 10, bytes_delta=1002))
        self.assertEqual(probe['verdicts']['bytes'], 'FAIL')
        self.assertIn('over the basis', failures['p bytes'])
        # One run 0.2 B per op off the others.
        rows = self.rows([(100, 100, 100)] * 10)
        next(r for r in rows if r['side'] == 'branch' and r['which'] == 'probe')['metrics']['bytes_allocated'] -= 2
        probe, _, _, failures = self.verdicts(rows)
        self.assertEqual(probe['verdicts']['bytes'], 'FAIL')
        self.assertIn('differ between runs', failures['p bytes'])

    def test_footprint_fails_only_past_twice_the_basis_s_highest_run(self):
        probe, _, _, _ = self.verdicts(self.rows([(100, 100, 100)] * 10, footprint=200))
        self.assertEqual(probe['verdicts']['footprint'], 'pass')
        probe, _, _, _ = self.verdicts(self.rows([(100, 100, 100)] * 10, footprint=201))
        self.assertEqual(probe['verdicts']['footprint'], 'FAIL')
        self.assertEqual(self.t.modes([16, 16.1, 27.5, 27.6, 15.9]), 2)
        self.assertEqual(self.t.modes([]), 0)

    def test_retention_is_live_bytes_per_kept_capture_against_the_basis(self):
        _, _, retention, _ = self.verdicts(self.rows([(100, 100, 100)] * 10))
        self.assertEqual((retention['branch_live_bytes_per_kept'], retention['verdict']), ([50.0] * 10, 'pass'))
        # The median of the runs, not of their distinct values: one run
        # 3 B per kept capture high leaves it at the basis.
        rows = self.rows([(100, 100, 100)] * 10)
        next(r for r in rows if r['kind'] == 'retention' and r['side'] == 'branch'
             and r['which'] == 'probe')['metrics']['live_bytes'] += 30
        _, _, retention, _ = self.verdicts(rows)
        self.assertEqual(retention['verdict'], 'pass')
        table = self.table()
        table['retention']['basis']['live_bytes_per_kept'] = 49.5
        _, _, retention, _ = self.verdicts(self.rows([(100, 100, 100)] * 10), table)
        self.assertEqual(retention['verdict'], 'pass')
        table['retention']['basis']['live_bytes_per_kept'] = 48.9
        _, _, retention, failures = self.verdicts(self.rows([(100, 100, 100)] * 10), table)
        self.assertEqual(retention['verdict'], 'FAIL')
        self.assertIn('retention', failures)

    def test_what_a_run_can_judge(self):
        table = self.table()
        self.assertEqual(self.t.gates_for(table, 'r', 'c', 10), {'ratios': True, 'basis': True})
        self.assertEqual(self.t.gates_for(table, 'r', 'c', 9)['ratios'], 'not judged: fewer than 10 rounds')
        self.assertEqual(self.t.gates_for(table, 'q', 'c', 10)['ratios'], 'attribution: the base is not the basis')
        self.assertEqual(self.t.gates_for(table, None, 'c', 10), {'ratios': 'no base side', 'basis': True})
        other = self.t.gates_for(table, 'r', 'd', 10)
        self.assertEqual(other['ratios'], other['basis'])
        self.assertTrue(other['basis'].startswith('not judged'))
        # A basis taken anywhere but the named machine judges nothing.
        elsewhere = dict(table, basis={'revision': 'r', 'cpu': 'd'})
        self.assertTrue(self.t.gates_for(elsewhere, 'r', 'c', 10)['basis'].startswith('not judged'))
        self.assertEqual(self.t.gates_for(dict(table, basis=None), 'r', 'c', 10),
                         {'ratios': 'no basis', 'basis': 'no basis'})
        # A gate not judged is reported as such, and fails nothing.
        probe, verdict, retention, failures = self.verdicts(
            self.rows([(100, 103, 100)] * 10), gates={'ratios': 'no basis', 'basis': 'no basis'})
        self.assertEqual((probe['verdicts']['instructions'], verdict, retention['verdict'], failures),
                         ('no basis', 'no basis', 'no basis', {}))

    def test_the_reported_columns(self):
        self.assertEqual(self.t.oracles({'chez': -4, 'chibi': None, 'gauche': 1200, 'measured': 'd'}),
                         'chez -4, chibi -, gauche 1,200')
        self.assertEqual(self.t.oracles(None), '-')
        # 10 ms over 20,000 ops is a 500 ns step: 6,000 ns is shown, 4,000 is not.
        self.assertEqual(self.t.user_time({'ops': 20000, 'branch_ns_per_op': 6000}, 'branch'), 'user 6,000 ns/op')
        self.assertEqual(self.t.user_time({'ops': 20000, 'branch_ns_per_op': 4000}, 'branch'),
                         'user - ns/op (step 500)')
        self.assertEqual(self.t.user_time({'ops': 20000, 'branch_ns_per_op': None}, 'branch'),
                         'user - ns/op (step 500)')

    def test_a_basis_needs_identical_bytes_at_the_resolution(self):
        rows = self.rows([(100, 100, 100)] * 3)
        summary, _, retention = self.t.summarize(rows, self.table(), ('base', 'branch', 'base'))
        probes, kept = self.t.basis_figures(summary, retention, 'branch', 0.1)
        self.assertEqual(probes['p'], {'instructions_per_op': 100, 'cycles_per_op': 100, 'bytes_per_op': 100.0,
                                       'footprint_min': 150, 'footprint_max': 150})
        self.assertEqual(kept, {'live_bytes_per_kept': 50.0})
        next(r for r in rows if r['side'] == 'branch' and r['which'] == 'probe')['metrics']['bytes_allocated'] += 8
        summary, _, retention = self.t.summarize(rows, self.table(), ('base', 'branch', 'base'))
        with self.assertRaises(self.t.TargetsError):
            self.t.basis_figures(summary, retention, 'branch', 0.1)


class GcCensusArithmetic(unittest.TestCase):
    """scripts/gc_census.py's parsing and #647's rows, on synthetic summaries."""

    @classmethod
    def setUpClass(cls):
        sys.path.insert(0, str(SOURCE / 'scripts'))
        spec = importlib.util.spec_from_file_location('gc_census', SOURCE / 'scripts/gc_census.py')
        cls.census = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.census)

    @staticmethod
    def summary(pairs=600, closures=300, flonums=100, survive=(0, 0), stores=((100, 60, 95),)):
        """A census summary: `pairs` pairs (16 B), `closures` closures of two
        free variables (32 B headered), `flonums` flonums (16 B); class-1
        survival (pairs survived, pairs allocated); and vector stores as
        (total, immediates, to young holders at 64 K)."""
        variants = [0] * 30
        variants[23], variants[2] = closures, flonums
        zeros = flonums // 10
        total = pairs + closures + flonums
        fv = [0] * 14
        fv[2] = closures
        size = [0] * 16
        size[0], size[2] = pairs + flonums, closures
        lines = [
            'heaps_total 1 heaps_max_live 1', 'collections 3', 'max_frames 7 max_regs 70',
            f'alloc_total {total}', 'vm_instrs 1000',
            f'alloc_by_arena {[pairs, 0, 0, closures + flonums]}',
            f'bytes_by_arena {[16 * pairs, 0, 0, 32 * closures + 16 * flonums]}',
            f'today_bytes_by_arena {[16 * pairs, 0, 0, 88 * closures + 72 * flonums]}',
            f'vec_len {[0] * 14}', f'str_len {[0] * 14}', f'obj_variant {variants}',
            f'flonum_class {[flonums - 2 * zeros, zeros, 0, zeros]}',
            f'closure_fv {fv}', f'record_fields {[0] * 14}', f'size_hist {size}',
            f'young_alloc_class1 {[survive[1]] + [0] * 8}', f'young_surv_class1 {[survive[0]] + [0] * 8}',
            'rs_sum [1, 2, 3, 4, 5, 6] rs_max [1, 1, 1, 1, 1, 1] rs_nonempty [1, 2, 3, 4, 5, 6]',
            'cap_full 2 frames 10 regs 40 max_regs 30 restore 1 rframes 5 rregs 20 cap_delim 0 dframes 0 dregs 0',
            'variant_names BigInt,Rational,Real',
            'type_test Pair asked 300 headers 0 yes 200',
            'type_test Closure asked 100 headers 0 yes 100',
            'type_test Symbol asked 90 headers 30 yes 10',
            'type_test MutableCell asked 70 headers 70 yes 70',
        ]
        for t, imm, young in stores:
            lines.append(f'site vector_set total {t} imm {imm} heapval {t - imm} target_unknown 0 '
                         f'young_target {[young] * 6} young_target_heapval {[0] * 6} young_value {[0] * 6} '
                         f'old_to_young {[0, 0, 5, 0, 0, 0]} old_target_heapval {[0] * 6}')
        return '\n'.join(lines) + '\n'

    def test_summaries_parse_into_numbers_lists_and_sites(self):
        d = self.census.parse_summary(self.summary())
        self.assertEqual((d['alloc_total'], d['max_frames'], d['max_regs']), (1000, 7, 70))
        self.assertEqual(d['alloc_by_arena'], [600, 0, 0, 400])
        self.assertEqual(d['rs_sum'], [1, 2, 3, 4, 5, 6])
        self.assertEqual(d['continuations'], {'cap_full': 2, 'frames': 10, 'regs': 40, 'max_regs': 30,
                                              'restore': 1, 'rframes': 5, 'rregs': 20, 'cap_delim': 0,
                                              'dframes': 0, 'dregs': 0})
        self.assertEqual(d['variant_names'], ['BigInt', 'Rational', 'Real'])
        self.assertEqual(d['type_tests']['Symbol'], {'asked': 90, 'headers': 30, 'yes': 10})
        site = d['sites']['vector_set']
        self.assertEqual((site['total'], site['imm'], site['old_to_young'][2]), (100, 60, 5))

    def test_the_rows(self):
        parse = self.census.parse_summary
        # One large collection, and one too small to count in the rates.
        log = [{'live_bytes': 5 << 20, 'frames': 200_000, 'regs': 2_000_000, 'live_pairs': 100_000,
                'live_vectors': 0, 'live_strings': 0, 'live_objects': 0, 'arena_pairs': 200_000,
                'arena_vectors': 0, 'arena_strings': 0, 'arena_objects': 0},
               {'live_bytes': 1, 'frames': 1, 'regs': 1, 'live_pairs': 10, 'live_vectors': 0, 'live_strings': 0,
                'live_objects': 0, 'arena_pairs': 20, 'arena_vectors': 0, 'arena_strings': 0, 'arena_objects': 0}]
        gclog = [{'roots_us': 1, 'mark_us': 300, 'weak_us': 1, 'sweep_us': 400},
                 {'roots_us': 50, 'mark_us': 50, 'weak_us': 0, 'sweep_us': 50}]
        results = {
            'a': {'default': {'summary': parse(self.summary(stores=((100, 60, 95),))), 'log': log, 'gclog': gclog},
                  's64K': {'summary': parse(self.summary(survive=(1, 100))), 'log': [], 'gclog': []}},
            'deeprec': {'default': {'summary': parse(self.summary(stores=((300, 0, 30),))), 'log': log,
                                    'gclog': gclog},
                        's64K': {'summary': parse(self.summary(survive=(100, 100))), 'log': [], 'gclog': []}},
        }
        r = self.census.rows(results)
        # Headered: 600*16 + 300*32 + 100*16 = 20,800 per workload; the
        # account charges 600*16 + 300*88 + 100*72 = 43,200.
        self.assertAlmostEqual(r['bytes_ratio_account'], 43_200 / 20_800)
        self.assertAlmostEqual(r['size_16'], 0.7)
        self.assertEqual(r['size_over_8k'], 0)
        self.assertAlmostEqual(r['mix_closures'], 0.3)
        self.assertAlmostEqual(r['mix_pairs'], 0.6)
        self.assertEqual((r['survival']['a']['s64K'], r['survival']['deeprec']['s64K']), (0.01, 1.0))
        self.assertEqual(r['survival_64k_at_most_1_5'], 1)
        # 60 immediates of 400 stores; young holders 95% and 10%.
        self.assertAlmostEqual(r['store_immediate'], 60 / 400)
        self.assertAlmostEqual(r['store_young_holder_median_64k'], (0.95 + 0.1) / 2)
        self.assertEqual(r['live_peak']['a'], 5 << 20)
        self.assertEqual(r['stack']['deeprec'], (200_000, 2_000_000))
        rates = r['rates']['deeprec']
        self.assertEqual((rates['sweep_ns_per_slot'], rates['mark_ns_per_live'], rates['deep_mark_mean_us']),
                         (2.0, 3.0, 302))
        self.assertTrue(any('deeprec 200,000 frames' in line for line in self.census.report_lines(r)))
        # Of 100 flonums, 80 in a word, 10 zeros and 10 with a box each (K6).
        self.assertEqual(r['flonums'], {'a': [80, 10, 0, 10], 'deeprec': [80, 10, 0, 10]})
        self.assertTrue(any('flonums of a, 0.0 M: 90.00% allocate nothing (80.00% in a word, 10.00% zeros, '
                            '0.00% infinities and NaNs)' in line for line in self.census.report_lines(r)))
        few = {'b': {'default': {'summary': parse(self.summary(pairs=100_000)), 'log': [], 'gclog': []}}}
        self.assertEqual(self.census.rows(few)['flonums'], {}, 'under 1% of what it allocates')
        # Type tests summed over the workloads, most header reads first.
        self.assertEqual(list(r['type_tests']), ['MutableCell', 'Symbol', 'Pair', 'Closure'])
        self.assertEqual(r['type_tests']['Symbol'],
                         {k: len(results) * n for k, n in {'asked': 90, 'headers': 30, 'yes': 10}.items()})
        lines = self.census.report_lines(r)
        self.assertTrue(any(line.startswith('type tests told by the word') and
                            line.endswith('Pair 75.0%, Closure 25.0%') for line in lines), lines)
        self.assertTrue(any(line.startswith('type tests that read a header') and
                            line.endswith('MutableCell 70.0%, Symbol 30.0%') for line in lines), lines)

    def test_each_backend_s_rows_count_its_own_runs(self):
        parse = self.census.parse_summary
        vm = parse(self.summary(pairs=600, closures=300, flonums=100))
        tw = parse(self.summary(pairs=600, closures=0, flonums=100))
        tw['obj_variant'][self.census.V_TW_CLOSURE] = 300
        tw['alloc_total'] += 300
        run = lambda d: {'default': {'summary': d, 'log': [], 'gclog': []}}
        # `tw-fib`, unsuffixed, is a run from before #777: it ran on the VM.
        r = self.census.rows_by_backend({'a-tw': run(tw), 'a': run(vm), 'tw-fib': run(vm)})
        self.assertEqual(list(r), ['vm', 'tree-walker'])
        self.assertEqual(sorted(r['vm']['survival']), ['a', 'tw-fib'])
        self.assertEqual(sorted(r['tree-walker']['survival']), ['a'])
        self.assertEqual((r['vm']['allocations'], r['tree-walker']['allocations']), (2000, 1000))
        # A tree-walker closure is a `Closure` (#990); the VM's a `VmClosure`.
        self.assertAlmostEqual(r['vm']['mix_closures'], 0.3)
        self.assertAlmostEqual(r['tree-walker']['mix_closures'], 0.3)
        # Only the VM's census log has a stack shape.
        log = [{'live_bytes': 1, 'frames': 0, 'regs': 0}]
        for backend, stack in (('vm', {'a': (0, 0)}), ('tree-walker', {})):
            r = self.census.rows({'a': {'default': {'summary': tw, 'log': log, 'gclog': []}}}, backend)
            self.assertEqual((r['stack'], r['live_peak']), (stack, {'a': 1}))
        # A backend without a default run, its own failed, has no rows.
        self.assertEqual(list(self.census.rows_by_backend({'a': run(vm), 'a-tw': {'s64K': run(tw)['default']}})),
                         ['vm'])
        self.assertEqual(self.census.rows_by_backend({'a': {'s64K': run(vm)['default']}}), {})
        self.assertEqual(self.census.rows_by_backend({}), {})

    def test_a_finished_run_reloads_by_run_name(self):
        with tempfile.TemporaryDirectory() as out:
            out = Path(out)
            for stem in ('a-default', 'a-tw-default', 'a-tw-s64K', 'tw-fib-tw-default'):
                (out / f'{stem}.txt').write_text(self.summary())
            (out / 'a-tw-default.stdout').write_text('')
            results = self.census.load(out)
        self.assertEqual(sorted(results), ['a', 'a-tw', 'tw-fib-tw'])
        self.assertEqual(sorted(results['a-tw']), ['default', 's64K'])
        self.assertEqual(self.census.split_run_name('tw-fib-tw'), ('tw-fib', 'tree-walker'))
        self.assertEqual(self.census.split_run_name('a'), ('a', 'vm'))
        self.assertEqual(self.census.run_name('a', 'tree-walker'), 'a-tw')

    class Run:
        def __init__(self, pid):
            self.pid = pid

    @staticmethod
    def reader(sizes, peaks=None):
        """A footprint reader over `sizes` (now) and `peaks` (peak so far)."""
        peaks = peaks if peaks is not None else {}
        return lambda pid: None if sizes.get(pid) is None else (sizes[pid], peaks.get(pid, sizes[pid]))

    def budget(self, limit, sizes, peaks=None):
        killed = []
        budget = self.census.MemoryBudget(limit, read=self.reader(sizes, peaks), kill=lambda r: killed.append(r.pid))
        runs = {pid: self.Run(pid) for pid in sizes}
        for run in runs.values():
            budget.register(run, f'run {run.pid}')
        return budget, runs, killed

    def test_the_memory_budget_kills_the_largest_run_once(self):
        sizes = {1: 300, 2: 500, 3: 100}
        budget, runs, killed = self.budget(800, sizes)
        budget.check()
        # 900 in all, past 800: the largest goes.
        self.assertEqual(killed, [2])
        self.assertEqual(budget.peak_total, 900)
        # It is no longer counted while it dies: 400 in all.
        budget.check()
        self.assertEqual(killed, [2])
        self.assertEqual(budget.finish(runs[1]), (300, None))
        peak, reason = budget.finish(runs[2])
        self.assertEqual(peak, 500)
        self.assertIn('held 900 B in all', reason)
        # A run whose size cannot be read is never killed for it.
        sizes[3] = None
        budget.check()
        self.assertEqual(budget.finish(runs[3]), (100, None))

    def test_one_reading_kills_as_many_runs_as_the_budget_needs(self):
        budget, runs, killed = self.budget(500, {1: 300, 2: 500, 3: 400})
        budget.check()
        # 1,200 in all: the largest leaves 700, still past 500, so the next.
        self.assertEqual(killed, [2, 3])

    def test_a_run_s_peak_is_the_most_it_held(self):
        sizes, peaks = {1: 300}, {1: 350}
        budget, runs, killed = self.budget(1000, sizes, peaks)
        budget.check()
        sizes[1], peaks[1] = 100, 120
        budget.check()
        self.assertEqual(budget.finish(runs[1]), (350, None))

    def test_the_monitor_keeps_killing_while_the_runs_stay_past_the_budget(self):
        import time
        sizes = {1: 600, 2: 300}
        killed = []
        with self.census.MemoryBudget(800, read=self.reader(sizes), kill=lambda r: killed.append(r.pid)) as budget:
            for pid in sizes:
                budget.register(self.Run(pid), f'run {pid}')
            # A reading kills 1 and leaves 300; then 2 grows past the
            # budget alone, for a later reading.
            deadline = time.monotonic() + 5
            while not killed and time.monotonic() < deadline:
                time.sleep(0.005)
            self.assertEqual(killed, [1])
            sizes[2] = 900
            while len(killed) < 2 and time.monotonic() < deadline:
                time.sleep(0.005)
            self.assertEqual(killed, [1, 2])

    def test_no_run_outlives_the_budget(self):
        killed = []
        budget = self.census.MemoryBudget(1000, read=self.reader({1: 10, 2: 10}), kill=lambda r: killed.append(r.pid))
        run = self.Run(1)
        with budget:
            budget.register(run, 'run 1')
        # Its exit kills a run still registered, after an interrupt.
        self.assertEqual(killed, [1])
        self.assertIn('the census stopped', budget.finish(run)[1])
        # And one registered after is killed at once.
        budget.register(self.Run(2), 'run 2')
        self.assertEqual(killed, [1, 2])

    def test_a_failed_monitor_kills_its_runs_and_fails_the_census(self):
        import time
        def read(pid):
            raise OSError('no reading')
        killed = []
        with self.assertRaises(OSError):
            with self.census.MemoryBudget(1000, read=read, kill=lambda r: killed.append(r.pid)) as budget:
                budget.register(self.Run(1), 'run 1')
                deadline = time.monotonic() + 2
                while not killed and time.monotonic() < deadline:
                    time.sleep(0.005)
                # Killed when the monitor fails, not only at the census's end.
                self.assertEqual(killed, [1])
        self.assertEqual(killed, [1])

    def test_a_live_process_s_footprint_and_the_machine_s_memory(self):
        sys.path.insert(0, str(SOURCE / 'scripts'))
        import gc_bench
        now, peak = gc_bench.footprints(os.getpid())
        self.assertGreater(now, 1 << 20)
        self.assertGreaterEqual(peak, now)
        child = subprocess.Popen([sys.executable, '-c', 'pass'])
        child.wait()
        self.assertIsNone(gc_bench.footprints(child.pid))
        self.assertGreater(gc_bench.physical_memory(), 1 << 30)
        self.assertEqual(self.census.default_memory_budget(), int(0.5 * gc_bench.physical_memory()))

    @unittest.skipUnless(sys.platform == 'darwin', 'the physical footprint is macOS\'s')
    def test_the_footprint_is_not_the_resident_size(self):
        # A file mapping read in is resident but no part of the footprint,
        # which counts what the process owns, compressed pages included.
        import mmap
        sys.path.insert(0, str(SOURCE / 'scripts'))
        import gc_bench
        with tempfile.TemporaryFile() as f:
            f.write(b'\x02' * (64 << 20))
            f.flush()
            before, _ = gc_bench.footprints(os.getpid())
            with mmap.mmap(f.fileno(), 64 << 20, prot=mmap.PROT_READ) as mapping:
                self.assertEqual(sum(mapping[i] for i in range(0, 64 << 20, 4096)), 2 * (64 << 20) // 4096)
                after, _ = gc_bench.footprints(os.getpid())
        self.assertLess(after - before, 16 << 20)

    def test_the_study_s_estimate_of_today_s_bytes(self):
        d = self.census.parse_summary(self.summary(pairs=10, closures=1, flonums=0))
        # 10 pairs at 16 B, one object slot of 72 B and its two free
        # variables' 16 B buffer.
        self.assertEqual(self.census.today_estimate(d), 160 + 72 + 16)


if __name__ == '__main__':
    unittest.main()
