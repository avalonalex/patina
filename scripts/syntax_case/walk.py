"""Patina's own tests with the new expander switched on (#1640).

    python3 scripts/syntax_case/walk.py rust                  every Rust test but the suite files, on a debug build
    python3 scripts/syntax_case/walk.py files                 every suite file, on the release build's VM
    python3 scripts/syntax_case/walk.py files --tree-walker   and on its tree-walker, which takes minutes
    python3 scripts/syntax_case/walk.py code                  the code that the VM loads for every suite file and every package of compat/

The new expander stands beside the one in use until it takes its place, and runs
in a process that has PATINA_EXPANDER=walk. Each test has to do what it does
with the one in use, but for those of walk_differences.txt, each with its
reason. One of those that passes is a failure too: take it off the list.

`compare.py walk,walk-tree-walker` asks the model of the expander, which is what
says what is right."""
import argparse
import difflib
import json
import os
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ProcessPoolExecutor, ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
LIST = os.path.join(HERE, 'walk_differences.txt')
SUITE = os.path.join(ROOT, 'crates/patina-tests/tests/scheme')
EXPANDERS = 'desugarer', 'walk'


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
        if kind not in ('rust', 'file', 'code') or reason is None or (kind, name) in found:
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

def suite_files():
    return sorted(os.path.relpath(os.path.join(folder, file), SUITE)[:-len('.scm')]
                  for folder, _, found in os.walk(SUITE) for file in found if file.endswith('.scm'))


def files(backend, jobs):
    wanted = {name: int(rest[0]) for (kind, name), rest in expected(open(LIST).read()).items() if kind == 'file'}
    command = [os.environ.get('PATINA', release('patina')), *backend, '-k', '-A', os.path.join(ROOT, 'test-lib')]
    names = suite_files()

    def run(name):
        answers = []
        for expander in EXPANDERS:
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


# ---- The code that the VM loads.
#
# What the two expanders make of a program is compared as the VM's code, where a local variable is a register and a
# global one is its binding, so that the names an expander makes up do not count (#1640).

GLOBAL = re.compile(r'([^\s\[(]*(?: #\d+)?)<([?!]?[0-9a-f]+|byname)>')


def definitions(log):
    """What a log of PATINA_CODE_LOG has: for each process that wrote to it, one definition or expression after the other,
    each of them as (its text, the bindings it names). One expander gives the VM the definitions of a library one by one,
    and the other what each form of the library made, so a unit is taken apart after each definition."""
    runs, units, unit, unbound = [], [], None, {}
    for line in log:
        line = line.rstrip('\n')
        if line.startswith('RUN '):
            units, unbound = [], {}
            runs.append(units)
        elif line == 'UNIT':
            unit = []
            units.append(unit)
        elif line.startswith('CODE '):
            unit.append((line, []))
        elif line.startswith('BINDS '):
            # The name was not bound yet where it was loaded, and has got this cell now.
            _, record, cell = line.split()
            for code, at in unbound.pop(record, ()):
                code[at] = code[at].replace('<?%s>' % record, '<%s>' % cell)
        else:
            code = unit[-1][1]
            code.append(line.strip())
            for record in re.findall(r'<\?([0-9a-f]+)>', line):
                unbound.setdefault(record, []).append((code, len(code) - 1))
    return [[found for unit in units for found in taken_apart(unit)] for units in runs]


NOTHING = re.compile(r'LoadImm +(r\d+) ← TaggedValue::UNSPECIFIED$')
WRITES = re.compile(r'\S+ +(r\d+) ← ')
REGISTER = re.compile(r'\br\d+\b')
JUMP = re.compile(r'(?<=→ )\d+$')
CONSTANT = re.compile(r'const\[\d+\]')
SHARED = re.compile(r'(?<=")@[0-9a-f]+$', re.M)
CLOSURE = re.compile(r'closure\(k\d+(, \[.*\]\)) CODE (\d+)$')


def taken_apart(unit):
    shown = set()

    def body(at):
        """The lines of the procedure number `at`, with those of the procedures it makes, and with jumps by their length."""
        for pc, line in enumerate(unit[at][1]):
            if '→' in line:
                line = JUMP.sub(lambda to: '%+d' % (int(to[0]) - pc), line)
            if 'const[' in line:
                line = CONSTANT.sub('const', line)
            made = 'closure(k' in line and CLOSURE.search(line)
            if not made:
                yield line
                continue
            number = int(made[2])
            yield line[:made.start()] + 'closure(' + made[1]
            if number in shown:
                yield '  the same again'
            else:
                shown.add(number)
                yield '  ' + unit[number][0].split(' ', 2)[2]
                for inner in list(body(number)):
                    yield '  ' + inner

    lines = without_nothing(list(body(0)))
    found = []
    while lines:
        end = next((i + 1 for i, line in enumerate(lines) if line.startswith('Define ')), len(lines))
        part, lines = lines[:end], lines[end:]
        registers, bindings = {}, []

        def written_here(line):
            """The line, with a register of the top level named by the line that wrote it: two units share them out in two
            ways where one has more definitions."""
            if line.startswith('  '):
                return line
            made = WRITES.match(line)
            start = made.end() if made else 0
            line = line[:start] + REGISTER.sub(lambda use: registers.get(use[0], use[0]), line[start:])
            if made:
                registers[made[1]] = 'v%d' % len(registers.setdefault('all', []))
                registers['all'].append(made[1])
                line = line[:made.start(1)] + registers[made[1]] + line[made.end(1):]
            return line

        def binding(use):
            # An expander makes up what follows the written name, for a definition that a macro introduces.
            bindings.append((re.sub(r'(\.\d+)? #\d+$', ' #', use[1]), use[2]))
            return '<>'

        def constant(use):
            bindings.append(('a constant', use[0]))
            return ''

        found.append((SHARED.sub(constant, GLOBAL.sub(binding, '\n'.join(map(written_here, part)))), bindings))
    return found


def without_nothing(lines):
    """A unit's lines without the value of a definition, which is nothing, where no other line reads it."""
    written = {}
    for i, line in enumerate(lines):
        made = WRITES.match(line)
        if made:
            written[made[1]] = i
    while lines and lines[-1].startswith('Return ') and NOTHING.match(lines[written.get(lines[-1].split()[1], -1)]):
        lines.pop()

    def read(register, after):
        for line in lines[after:]:
            if line.startswith('  '):
                continue
            made = WRITES.match(line)
            if re.search(r'\b%s\b' % register, line[made.end():] if made else line):
                return True
            if made and made[1] == register:
                return False
        return False

    return [line for i, line in enumerate(lines) if not ((made := NOTHING.match(line)) and not read(made[1], i + 1))]


def code_differences(today, walk):
    """What is different in two lists of `definitions`: (how many of them, how) for each place."""
    found = []
    texts = [[text for text, _ in side] for side in (today, walk)]
    there, back = {}, {}
    # The matcher is slow on long lists, and nearly all are equal.
    matched = [('equal', 0, len(today), 0, len(walk))]
    if texts[0] != texts[1]:
        matched = difflib.SequenceMatcher(None, *texts, autojunk=False).get_opcodes()
    for kind, i, j, k, l in matched:
        if kind != 'equal':
            differ = difflib.unified_diff('\n'.join(texts[0][i:j]).split('\n'), '\n'.join(texts[1][k:l]).split('\n'), lineterm='')
            found.append((max(j - i, l - k), 'another code:\n' + '\n'.join(list(differ)[3:40])))
            continue
        for (text, ours), (_, theirs) in zip(today[i:j], walk[k:l]):
            for (name, one), (other, two) in zip(ours, theirs):
                if one[0] == '@':
                    # One list for two uses of a macro or one for each: R7RS leaves it open. Today's expander makes a new
                    # one where a macro's text is used again, so there may be fewer, and never more.
                    same = there.setdefault(one, two) == two
                elif one == 'byname' or two == 'byname':
                    same = one == two
                else:
                    # Both are bound, or both are not.
                    same = (one[0] in '?!') == (two[0] in '?!') and there.setdefault(one, two) == two and back.setdefault(two, one) == one
                if name != other or not same:
                    found.append((1, 'another binding: %s %s, and not %s %s, in\n%s' % (other, two, name, one, text[:300])))
    return found


def compared(name, logs):
    """(the name, how many definitions and expressions its log has, and what differs in the two logs, as `code_differences` has it)"""
    found = []
    for log in logs:
        with open(log, encoding='utf-8', errors='replace') as lines:
            found.append(definitions(lines))
    today, walk = found
    differences = [place for pair in zip(today, walk) for place in code_differences(*pair)]
    if len(today) != len(walk):
        differences.append((1, '%d processes, and not %d' % (len(walk), len(today))))
    return name, sum(map(len, today)), differences


def release(program):
    return os.path.join(ROOT, 'target/release', program)


def code_of_file(name):
    with tempfile.TemporaryDirectory() as folder:
        logs = [os.path.join(folder, expander) for expander in EXPANDERS]
        for expander, log in zip(EXPANDERS, logs):
            # With no collection an address is one binding's for the whole run. The largest file needs 1.3 GB then.
            subprocess.run([os.environ.get('PATINA', release('patina')), '-k', '-A', os.path.join(ROOT, 'test-lib'), os.path.join(SUITE, name + '.scm')], cwd=folder,
                           env=environment(expander, PATINA_CODE_LOG=log, PATINA_GC='0'), stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return compared(name, logs)


def corpus(folder, jobs):
    """Runs the third-party libraries of compat/vendor with each expander, and gives (the package, its two logs) for each.
    Their harness runs each package in a folder of its own, whose name ends with the package's."""
    shim = os.path.join(folder, 'patina')
    with open(shim, 'w') as out:
        out.write('#!/bin/sh\nname=$(basename "$PWD")\nPATINA_CODE_LOG="$CODE_LOGS/${name#patina-compat-*-}" exec "$PATINA_TO_RUN" "$@"\n')
    os.chmod(shim, 0o755)
    for expander in EXPANDERS:
        logs = os.path.join(folder, expander)
        os.mkdir(logs)
        harness = [release('patina-compat'), 'run', '--patina', shim, '--jobs', str(jobs),
                   '--results', os.path.join(folder, 'results'), '--report', os.path.join(folder, 'report')]
        more = dict(PATINA_GC='0', CODE_LOGS=logs, PATINA_TO_RUN=os.environ.get('PATINA', release('patina')))
        subprocess.run(harness, cwd=ROOT, env=environment(expander, **more), stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    names = [sorted(os.listdir(os.path.join(folder, expander))) for expander in EXPANDERS]
    if names[0] != names[1] or len(names[0]) < 100:
        sys.exit('the packages of compat/vendor did not run: %s and %s' % tuple(map(len, names)))
    # The harness tries Patina on a program of its own first.
    return [(name, [os.path.join(folder, expander, name) for expander in EXPANDERS]) for name in names[0] if name != 'self-check']


def code(jobs, pattern):
    wanted = {name: int(rest[0]) for (kind, name), rest in expected(open(LIST).read()).items() if kind == 'code' and re.search(pattern, name)}
    got, count, shown = {}, 0, []
    with ProcessPoolExecutor(jobs) as pool, tempfile.TemporaryDirectory() as folder:
        names = [name for name in suite_files() if re.search(pattern, name)]
        files = pool.map(code_of_file, names)
        packages = [('compat/' + name, logs) for name, logs in corpus(folder, jobs) if re.search(pattern, 'compat/' + name)]
        for name, number, differences in [*files, *pool.map(compared, *zip(*packages))] if packages else files:
            count += number
            if differences:
                got[name] = sum(number for number, _ in differences)
            if wanted.get(name) != got.get(name):
                shown.append('== %s\n%s' % (name, '\n'.join(how for _, how in differences)[:5000]))
    print('%d suite files and %d packages, %d definitions and expressions, %d that the list has as different' % (len(names), len(packages), count, sum(wanted.values())))
    print(*shown, sep='\n', end='\n' if shown else '')
    return verdict(wanted, got)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument('part', choices=['rust', 'files', 'code'])
    p.add_argument('pattern', nargs='?', default='', help='code: only what has this in its name')
    p.add_argument('--tree-walker', action='store_true')
    p.add_argument('--jobs', type=int, default=max(1, (os.cpu_count() or 4) // 3))
    args = p.parse_args()
    if args.part == 'rust':
        wrong = rust(args.jobs)
    elif args.part == 'files':
        wrong = files(['--tree-walker'] * args.tree_walker, args.jobs)
    else:
        wrong = code(args.jobs, args.pattern)
    print(*wrong, sep='\n', end='\n' if wrong else '')
    sys.exit(bool(wrong))


if __name__ == '__main__':
    main()
