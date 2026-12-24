#!/usr/bin/env python3
"""Attack the kernel of (patina proof), as far as a program can.  Run it before a pull request that
changes lib/patina/proof/kernel.scm; it takes about a minute.

    scripts/proof/check_kernel.py [PATINA] [--jobs=N] [--seed=N] [--changes=N] [--equations=N] [--levels=N]

1. The gallery: each guard is taken out of a copy of the kernel, and the proofs of False that it is
   there to stop, which are in the suite's paradox.scm, must go through.  Else the suite's test that
   the kernel refuses them would show nothing.  On chibi and Gauche too, if they are there.
2. Every guard, rule and mistake of weaken.scm: some test of the suite must notice.
3. oracle.py: a checker in Python, which shares no code with the kernel, must give the same verdicts on
   the suite's declarations, on 1,000 declarations changed at random, and on 1,000 pairs of levels.
4. The second kernel, second/compute.scm, which computes in another way: the suite's tests of the kernel
   must pass on it, but for the rows in KNOWN, and oracle.py must agree with it as well.  And
   compare_kernels.py puts 1,000 declarations and 1,000 equations, made at random, to both.  A second
   kernel that keeps what it knows about constants from one question to the next must be noticed.

PATINA is target/release/patina if not given.  Not part of it: mutate.py, which makes every simple
mistake by itself and takes longer, and ask_lean.py, which needs a Lean."""
import os, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
import compare_kernels, mutate, oracle
from compare_kernels import KNOWN

PARADOXES = os.path.join(mutate.SUITE, 'paradox.scm')


def weakened(patina, name):
    """The text of the kernel with this guard, rule or mistake of weaken.scm."""
    with tempfile.TemporaryDirectory() as d:
        out = os.path.join(d, 'kernel.scm')
        p = subprocess.run([patina, os.path.join(mutate.HERE, 'weaken.scm'), name,
                            os.path.join(mutate.LIB, mutate.KERNEL), out], capture_output=True, text=True)
        if p.returncode:
            raise SystemExit('weaken.scm %s: %s' % (name, (p.stdout + p.stderr).strip()))
        with open(out, encoding='utf-8') as f:
            return f.read()


def names(patina, what):
    return subprocess.run([patina, os.path.join(mutate.HERE, 'weaken.scm'), what], capture_output=True, text=True,
                          check=True).stdout.split()


def gallery(hosts, guard, text):
    """What gallery.scm says on each host: a list of complaints, and how many proofs of False there were."""
    wrong, proofs = [], 0
    with tempfile.TemporaryDirectory() as d:
        # Only these: chibi and Gauche must not find Patina's other libraries.
        shutil.copytree(os.path.join(mutate.LIB, 'patina', 'proof'), os.path.join(d, 'patina', 'proof'))
        with open(os.path.join(d, mutate.KERNEL), 'w', encoding='utf-8') as f:
            f.write(text)
        for host, command in hosts.items():
            p = subprocess.run(command + [d, os.path.join(mutate.HERE, 'gallery.scm'), PARADOXES, guard],
                               capture_output=True, text=True, timeout=100)
            lines = p.stdout.splitlines()
            proofs += len(lines)
            if p.returncode or not lines or not all(line.startswith('(False ') for line in lines):
                wrong.append('without %s, on %s: %s' % (guard, host, (p.stdout + p.stderr).strip()[:300]))
    return wrong, proofs


def second_kernel(patina, lib, jobs):
    """What the suite's tests of the kernel say about the second one in lib: a list of complaints."""
    def failed(test):
        with tempfile.TemporaryDirectory() as d:
            return {(test, name) for name in mutate.failures(patina, lib, test, d)}
    with ThreadPoolExecutor(jobs) as pool:
        found = set().union(*pool.map(failed, mutate.TESTS))
    return (['on the second kernel, %s.scm: %s' % row for row in sorted(found - KNOWN)]
            + ['the second kernel passes this now, though KNOWN has it: %s.scm: %s' % row for row in sorted(KNOWN - found)])


def forgetful(patina, second):
    """The second kernel empties its table of constants before each question.  Does environments.scm notice
    if it does not?  Else its passing would show nothing.  A list of complaints."""
    path = os.path.join(second, mutate.KERNEL)
    with open(path, encoding='utf-8') as f: text = f.read()
    keeps = text
    for old, new in (('    (set! seen (make-hash-table eq?))\n', ''), ('(define seen #f)', '(define seen (make-hash-table eq?))')):
        if keeps.count(old) != 1: return ['the second kernel no longer has this once: ' + old.strip()]
        keeps = keeps.replace(old, new)
    with tempfile.TemporaryDirectory() as d:
        lib = shutil.copytree(second, os.path.join(d, 'lib'))
        with open(os.path.join(lib, mutate.KERNEL), 'w', encoding='utf-8') as f: f.write(keeps)
        found = mutate.failures(patina, lib, 'environments', d)
    rows = {'foo is 2 there', 'a type that fails, and then one of the same name and another kind'}
    return [] if rows <= found else ['a second kernel that keeps its table is not noticed: %s' % sorted(found)]


def main(arguments):
    options = dict(a[2:].partition('=')[::2] for a in arguments if a.startswith('--'))
    patina = os.path.abspath(([a for a in arguments if not a.startswith('--')]
                              or [os.path.join(mutate.REPOSITORY, 'target', 'release', 'patina')])[0])
    jobs, bad = int(options.get('jobs', 6)), 0
    guards = sorted({entry[0] for entry in oracle.listed('paradox.scm', 'paradoxes')})
    listed, planted = names(patina, 'guards'), names(patina, 'mistakes')
    with ThreadPoolExecutor(jobs) as pool:
        kernels = dict(zip(listed + planted, pool.map(lambda n: weakened(patina, n), listed + planted)))
        hosts = {'the VM': [patina, '-I'], 'the tree-walker': [patina, '--tree-walker', '-I']}
        for name, command in ('chibi', ['chibi-scheme', '-I']), ('Gauche', ['gosh', '-r7', '-I']):
            if shutil.which(command[0]): hosts[name] = command
            else: print('SKIPPED: no %s here' % name)
        results = list(pool.map(lambda g: gallery(hosts, g, kernels[g]), guards))
    for wrong, _ in results:
        bad += len(wrong)
        for line in wrong: print(line)
    print('The gallery: %d guards, %d proofs of False without them, on %s' % (
        len(guards), sum(n for _, n in results) // len(hosts), ', '.join(hosts)))
    verdict = mutate.try_all(patina, {'as it is': mutate.kernel(), **kernels}, jobs)
    if verdict.pop('as it is'):
        print('The kernel as it is does not pass the tests of the suite.')
        return 1
    unnoticed = [name for name, test in verdict.items() if test is None]
    bad += len(unnoticed)
    print('Planted: %d, not noticed: %s' % (len(verdict), ' '.join(unnoticed) or 'none'))

    directory = tempfile.TemporaryDirectory()
    second = os.path.join(directory.name, 'lib')
    subprocess.run([sys.executable, os.path.join(mutate.HERE, 'second', 'assemble.py'), second], check=True)
    wrong = second_kernel(patina, second, jobs) + forgetful(patina, second)
    bad += len(wrong)
    print('The second kernel: %s' % ('the same but for %d known answers' % len(KNOWN) if not wrong else '\n'.join(wrong)))

    def compare(command):
        script, *rest = command
        p = subprocess.run([sys.executable, os.path.join(mutate.HERE, script),
                            '--scheme=' + patina if script == 'oracle.py' else patina, *rest], capture_output=True, text=True)
        return ' '.join(command), p.returncode, p.stdout + p.stderr
    seed = options.get('seed', '1')
    with ThreadPoolExecutor(3) as pool:
        changes, equations, levels = [options.get(name, '1000') for name in ('changes', 'equations', 'levels')]
        first, other = ['oracle.py'], ['oracle.py', '--lib=' + second, '--casts=yes']
        both = ['compare_kernels.py', '--seed=' + seed, '--jobs=1', '--changes=' + changes, '--equations=' + equations]
        for command, status, text in pool.map(compare, [
                [*first, 'corpus'], [*first, 'changes', seed, changes], [*first, 'levels', seed, levels],
                [*other, 'corpus'], [*other, 'changes', seed, changes], both]):
            last = text.strip().splitlines()[-2 if command.startswith('compare') else -1:]
            print('%s: %s' % (command.replace(second, 'the second kernel'), '; '.join(last) or 'nothing'))
            if status:
                bad += 1
                print(text[:3000])
    directory.cleanup()
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
