#!/usr/bin/env python3
"""Put random questions to both kernels of (patina proof), and stop at the first that they answer differently.

    scripts/proof/compare_kernels.py [PATINA] [--changes=N] [--equations=N] [--seed=N] [--jobs=N]

The first kernel is lib/patina/proof/kernel.scm.  The second is what second/assemble.py makes: it turns
terms into Scheme procedures, and chapter 22 of docs/PROOF_LIBRARY.md explains it.  There are two kinds
of questions:

  changes     a declaration of the corpora or of the ladder, with something changed in it.  Do both
              accept it, and do they make the same recursor?  oracle.py makes the changes.
  equations   two terms of one type with free variables in them.  Are they equal, what are their types,
              and what do they compute to?  second/equations.scm makes them.

One difference is known.  The second kernel believes that a cast which still waits for its proof is the
function that ignores it, as Lean 4.38 does, and the first does not.  So if only the second accepts a
declaration or an equation, the checker of oracle.py decides: it must refuse it, and accept it with
--casts.

50,000 of each if not given, which takes some minutes.  check_kernel.py does it with a few.  PATINA is
target/release/patina if not given.  The exit status is 1 if anything differed."""
import os, shutil, subprocess, sys, tempfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import mutate, oracle

SECOND = os.path.join(mutate.HERE, 'second')
STEPS = 200000
PIECE = 1000                            # questions in one process
SECONDS, BYTES = 600, 2 << 30           # and what it may use


def assemble(directory):
    """A copy of lib/ with the second kernel in the place of the first."""
    lib = os.path.join(directory, 'second-lib')
    subprocess.run([sys.executable, os.path.join(SECOND, 'assemble.py'), lib], check=True)
    return lib


def side_by_side(directory, second):
    """A folder with both kernels: (first proof kernel) and (second proof kernel), each with its (... core)."""
    both = os.path.join(directory, 'both')
    for name, lib in ('first', mutate.LIB), ('second', second):
        os.makedirs(os.path.join(both, name, 'proof'))
        for part in 'kernel', 'core':
            source = os.path.join(lib, 'patina', 'proof', part)
            shutil.copy(source + '.scm', os.path.join(both, name, 'proof'))
            with open(source + '.sld', encoding='utf-8') as f: text = f.read()
            with open(os.path.join(both, name, 'proof', part + '.sld'), 'w', encoding='utf-8') as f:
                f.write(text.replace('(patina proof ', '(%s proof ' % name))
    return both


def pieces(seed, count):
    """The questions in pieces: (seed, how many), each with a seed of its own."""
    return [(1000 * seed + i, min(PIECE, count - at)) for i, at in enumerate(range(0, count, PIECE))]


def equations(patina, both, seed, count, jobs):
    """Complaints, and what to say if there are none."""
    corpus = oracle.listed('check.scm', 'good')
    with tempfile.TemporaryDirectory() as d:
        good = os.path.join(d, 'good.scm')
        with open(good, 'w', encoding='utf-8') as f:
            f.writelines(oracle.write(x) + '\n' for x in corpus)

        def ask(piece):
            status, text = mutate.watched([patina, '-I', both, os.path.join(SECOND, 'equations.scm'), good,
                                           str(piece[0]), str(piece[1]), str(STEPS)], d, SECONDS, BYTES)
            if status: return 'seed %d: %s\n%s' % (piece[0], status, text[:4000]), ()
            (numbers, more, *theorems), = oracle.read(text)
            for t in not_a_cast(corpus + more, theorems):
                return 'seed %d, only the second kernel believes this:\n  %s' % (piece[0], oracle.write(t)), ()
            return None, (*numbers, len(theorems))
        wrong, sums = gather(ask, pieces(seed, count), jobs)
    return wrong, ('%d equations, %d equal for both, %d answers left out because a kernel gave up, '
                   '%d with a cast that waits') % (sums or (0,) * 4)


def gather(ask, todo, jobs):
    """Ask piece by piece until something is wrong: the first complaint, and the sums of the numbers."""
    sums = None
    with ThreadPoolExecutor(jobs) as pool:
        for complaint, numbers in pool.map(ask, todo):
            if complaint:
                pool.shutdown(wait=False, cancel_futures=True)
                return [complaint], sums
            sums = tuple(map(sum, zip(sums, numbers))) if sums else numbers
    return [], sums


def changes(patina, second, seed, count, jobs):
    """Complaints, and what to say if there are none."""
    (good, bad, paradox), theorems = oracle.corpora(), oracle.ladder()

    def ask(piece):
        cases = list(oracle.Changes(piece[0], good, bad, paradox, theorems).cases(piece[1]))
        first, other = [oracle.ask([[env, *(d for _, d in ds)] for env, ds in cases], lib)
                        for lib in (mutate.LIB, second)]
        counts, declared = Counter(), {}
        for env, ds in cases:
            if env == 'new': declared[env] = []
            before = declared.setdefault(env, [])
            for label, d in ds:
                a, b = next(first, ['nothing']), next(other, ['nothing'])
                verdicts = a[0], b[0]
                if not {*verdicts} <= {'ok', 'refused', 'slow'}: what = None
                elif 'slow' in verdicts: what = 'slow'
                elif verdicts == ('ok', 'ok'): what = 'ok' if a == b else None
                elif verdicts == ('refused', 'refused'): what = 'refused'
                else: what = 'cast' if verdicts == ('refused', 'ok') and not not_a_cast(before, [d]) else None
                if not what: return complain(piece, label, d, a, b), ()
                if 'ok' in verdicts: before.append(d)
                counts[what] += 1
                counts['asked'] += 1
        return None, tuple(counts[k] for k in ('asked', 'ok', 'refused', 'slow', 'cast'))
    wrong, sums = gather(ask, pieces(seed, count), jobs)
    return wrong, ('%d declarations, %d accepted by both and %d refused, %d on which one gave up, '
                   '%d with a cast that waits') % (sums or (0,) * 5)


def complain(piece, label, d, a, b):
    return 'seed %d, %s:\n  %s\n  the first kernel:  %s\n  the second kernel: %s' % (
        piece[0], label, oracle.write(d), oracle.write(a)[:600], oracle.write(b)[:600])


def not_a_cast(before, ds):
    """Those of ds that are no example of the known difference: the checker of oracle.py, after the
    declarations `before`, does not refuse them, or does not accept them with --casts."""
    if not ds: return []
    without, with_casts = oracle.Checker(''), oracle.Checker('yes')
    for x in before: without.judge(x); with_casts.judge(x)
    return [d for d in ds if (without.judge(d)[0], with_casts.judge(d)[0]) != ('refused', 'ok')]


def main(arguments):
    options = dict(a[2:].partition('=')[::2] for a in arguments if a.startswith('--'))
    patina = os.path.abspath(([a for a in arguments if not a.startswith('--')]
                              or [os.path.join(mutate.REPOSITORY, 'target', 'release', 'patina')])[0])
    number = lambda name, default: int(options.get(name, default))
    seed, jobs, bad = number('seed', 1), number('jobs', 6), 0
    oracle.OPTIONS['--scheme'] = patina
    with tempfile.TemporaryDirectory() as directory:
        second = assemble(directory)
        both = side_by_side(directory, second)
        for ask, count in ((lambda n: equations(patina, both, seed, n, jobs), number('equations', 50000)),
                           (lambda n: changes(patina, second, seed, n, jobs), number('changes', 50000))):
            if not count: continue
            wrong, summary = ask(count)
            bad += len(wrong)
            print('\n'.join(['DIFFERENT, ' + w for w in wrong]) or summary + ': no difference')
    return 1 if bad else 0


if __name__ == '__main__':
    oracle.in_a_deep_thread(lambda: main(sys.argv[1:]))
