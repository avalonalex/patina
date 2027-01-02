"""Patina's own tests with the new expander switched on (#1640).

    python3 scripts/syntax_case/walk.py rust                  every Rust test but the suite files, on a debug build
    python3 scripts/syntax_case/walk.py files                 every suite file, on the release build's VM
    python3 scripts/syntax_case/walk.py files --tree-walker   and on its tree-walker, which takes minutes

The new expander stands beside the one in use until it takes its place, and runs
in a process that has PATINA_EXPANDER=walk. Each test has to do what it does
with the one in use, but for those of walk_differences.txt, each with its
reason. One of those that passes is a failure too: take it off the list.

`compare.py walk,walk-tree-walker` asks the model of the expander, which is what
says what is right."""
import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
LIST = os.path.join(HERE, 'walk_differences.txt')
SUITE = os.path.join(ROOT, 'crates/patina-tests/tests/scheme')


def environment(expander='walk', **more):
    kept = {k: v for k, v in os.environ.items() if not k.startswith(('Malloc', 'PATINA_'))}
    return dict(kept, PATINA_EXPANDER=expander, **more)


def expected(text):
    """What the list has: {(kind, name): the rest of its line}. A line without an indent is a reason for those under it."""
    found, reason = {}, None
    for line in text.splitlines():
        if not line.strip() or line.startswith('#'):
            continue
        if not line[0].isspace():
            reason = line
            continue
        kind, name, *rest = line.split()
        if kind not in ('rust', 'file') or reason is None or (kind, name) in found:
            raise ValueError('walk_differences.txt: %r' % line)
        found[kind, name] = rest
    return found


def verdict(wanted, got):
    """The lines that say where `got`, {name: what was seen}, is not `wanted`, {name: what the list says}."""
    lines = ['%s: differs, and is not on the list: %s' % (name, got[name]) for name in sorted(got.keys() - wanted.keys())]
    lines += ['%s: on the list, and does not differ' % name for name in sorted(wanted.keys() - got.keys())]
    return lines + ['%s: the list says %s, and it is %s' % (name, wanted[name], got[name])
                    for name in sorted(got.keys() & wanted.keys()) if wanted[name] not in (None, got[name])]


# ---- The Rust tests.

def test_programs():
    """(the name, the executable, its crate's directory) of each test program."""
    build = ['cargo', 'test', '--workspace', '--lib', '--tests', '--no-run', '--message-format=json']
    done = subprocess.run(build, cwd=ROOT, stdout=subprocess.PIPE, text=True)
    if done.returncode:
        sys.exit('the tests do not build')
    for line in done.stdout.splitlines():
        made = json.loads(line)
        if made.get('reason') == 'compiler-artifact' and made['profile']['test'] and made.get('executable'):
            target = made['target']
            crate = os.path.dirname(made['manifest_path'])
            # A crate of macros has to be run by cargo, which knows where the compiler's library is. It expands no Scheme.
            if target['name'] != 'scheme_suite' and 'proc-macro' not in target['kind']:
                unit = target['kind'][0] != 'test'
                yield os.path.basename(crate) if unit else target['name'], made['executable'], crate


def rust(jobs):
    wanted = {name: None for (kind, name) in expected(open(LIST).read()) if kind == 'rust'}
    programs = list(test_programs())
    threads = str(max(2, (os.cpu_count() or 4) // jobs + 1))
    env = environment(SKIP_CHIBI_TESTS='1', RUST_TEST_THREADS=threads)

    def run(program):
        name, executable, crate = program
        done = subprocess.run([executable], cwd=crate, env=dict(env, CARGO_MANIFEST_DIR=crate), stdin=subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors='replace')
        return name, done.returncode, done.stdout

    failed, passed, output = {}, 0, {}
    with ThreadPoolExecutor(jobs) as pool:
        for name, status, text in pool.map(run, programs):
            # A test that runs its program again in a child prints the child's lines too. Those are of one test, with the same name.
            tests = set(re.findall(r'(?m)^test (\S+) \.\.\. FAILED$', text))
            passed += len(re.findall(r'(?m)^test \S+.* \.\.\. ok$', text))
            if status and not tests:
                tests = {'(the program)'}
            for test in tests:
                failed['%s/%s' % (name, test)] = 'failed'
                output['%s/%s' % (name, test)] = text
    wrong = verdict(wanted, failed)
    for name in sorted(failed.keys() - wanted.keys()):
        found = re.search(r'(?ms)^---- %s stdout ----\n(.*?)(?=^---- |^failures:)' % re.escape(name.split('/')[1]), output[name])
        print('== %s\n%s' % (name, found[1][:3000] if found else output[name][-3000:]))
    print('%d test programs, %d tests passed, %d failed as the list says' % (len(programs), passed, len(failed.keys() & wanted.keys())))
    return wrong


# ---- The suite files.

def files(backend, jobs):
    wanted = {name: int(rest[0]) for (kind, name), rest in expected(open(LIST).read()).items() if kind == 'file'}
    patina = os.environ.get('PATINA', os.path.join(ROOT, 'target/release/patina'))
    command = [patina, *backend, '-k', '-A', os.path.join(ROOT, 'test-lib')]
    names = sorted(os.path.relpath(os.path.join(folder, file), SUITE)[:-len('.scm')]
                   for folder, _, found in os.walk(SUITE) for file in found if file.endswith('.scm'))

    def run(name):
        answers = []
        for expander in 'desugarer', 'walk':
            # SRFI 64 writes a log where it runs.
            with tempfile.TemporaryDirectory() as folder:
                done = subprocess.run([*command, os.path.join(SUITE, name + '.scm')], cwd=folder, env=environment(expander),
                                      stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors='replace')
            answers.append((done.returncode, done.stdout))
        return name, answers

    def failures(text):
        return sum(map(int, re.findall(r'# of failures +(\d+)', text)))

    got = {}
    with ThreadPoolExecutor(jobs) as pool:
        for name, (today, walk) in pool.map(run, names):
            if today != walk:
                # Failed checks, or no number where something else differs.
                more = failures(walk[1]) - failures(today[1])
                got[name] = more or 'another output:\n%s\nand not\n%s' % (walk[1][-1500:], today[1][-1500:])
    print('%d suite files, %d of them with failures that are on the list' % (len(names), len(got.keys() & wanted.keys())))
    return verdict(wanted, got)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument('part', choices=['rust', 'files'])
    p.add_argument('--tree-walker', action='store_true')
    p.add_argument('--jobs', type=int, default=max(1, (os.cpu_count() or 4) // 3))
    args = p.parse_args()
    wrong = rust(args.jobs) if args.part == 'rust' else files(['--tree-walker'] * args.tree_walker, args.jobs)
    print(*wrong, sep='\n', end='\n' if wrong else '')
    sys.exit(bool(wrong))


if __name__ == '__main__':
    main()
