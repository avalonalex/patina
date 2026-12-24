#!/usr/bin/env python3
"""Which rule of the kernel of (patina proof) does each theorem of the ladder need?

    scripts/proof/which_rules.py [PATINA] [--check=DOCUMENT]

Runs the suite's ladder.scm, writes down every declaration that it leaves behind, takes the kernel's rules
of equality out one at a time, and asks each such kernel about each declaration.  One that is refused is
believed all the same, so that what comes after it is judged for itself.  The table is the one in
chapter 16 of docs/PROOF_LIBRARY.md.  --check compares it with a document that has these lines, and the
exit status is 1 if they differ.  PATINA is target/release/patina if not given; it takes a few seconds."""
import os, re, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
import mutate, oracle

# The names that weaken.scm has for the rules, and those of the course.
RULES = {'congruence': 'congruence', 'beta': 'beta', 'delta': 'delta', 'recursors-compute': 'iota: recursors compute',
         'proofs-are-equal': 'proof irrelevance', 'quotients-compute': "the quotient's rule", 'eta': 'eta', 'K': 'K',
         'zeta': 'zeta', 'level-laws': 'the laws of levels'}


def refused(patina, rule, declarations):
    """The names of the declarations that a kernel without this rule refuses, and how many there are in all."""
    with tempfile.TemporaryDirectory() as d:
        lib = os.path.join(d, 'lib'); shutil.copytree(mutate.LIB, lib)
        if rule:
            kernel = os.path.join(lib, mutate.KERNEL)
            subprocess.run([patina, os.path.join(mutate.HERE, 'weaken.scm'), rule,
                            os.path.join(mutate.LIB, mutate.KERNEL), kernel], check=True, stdout=subprocess.DEVNULL)
        out = subprocess.run([patina, '-I', lib, os.path.join(mutate.HERE, 'needs.scm'), declarations],
                             check=True, capture_output=True, text=True, timeout=100).stdout
    total, names = oracle.read(out)
    return names, total


def table(patina):
    """The lines of the table."""
    oracle.OPTIONS['--scheme'] = patina
    with tempfile.TemporaryDirectory() as d, ThreadPoolExecutor(6) as pool:
        declarations = os.path.join(d, 'declarations.scm')
        oracle.write_ladder(declarations)
        (wrong, total), *answers = pool.map(lambda rule: refused(patina, rule, declarations), [None, *RULES])
    if wrong:
        raise SystemExit('The kernel as it is refuses ' + ', '.join(wrong))
    lines = ['| Rule taken out | Declarations refused, of %d |' % total, '|---|---|']
    for name, (names, _) in sorted(zip(RULES.values(), answers), key=lambda row: -len(row[1][0])):
        few = ': ' + ', '.join('`%s`' % n for n in names) if 0 < len(names) <= 4 else ''
        lines.append('| %s | %s%s |' % (name, len(names) or 'none', few))
    return lines


def main(arguments):
    options = dict(a[2:].partition('=')[::2] for a in arguments if a.startswith('--'))
    patina = os.path.abspath(([a for a in arguments if not a.startswith('--')]
                              or [os.path.join(mutate.REPOSITORY, 'target', 'release', 'patina')])[0])
    lines = table(patina)
    print('\n'.join(lines))
    if 'check' in options:
        with open(options['check'], encoding='utf-8') as f:
            if '\n'.join(lines) not in f.read():
                print('This is not the table in ' + options['check'])
                return 1
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
