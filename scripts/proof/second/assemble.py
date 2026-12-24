#!/usr/bin/env python3
"""assemble.py OUT: a copy of lib/ in OUT with the second kernel of (patina proof) in the place of the first.

The second kernel has the first one's text, but for three sections: "Computation", "Typing" and
"Definitional equality".  Those come from compute.scm, which never puts a term into a term.  What is
checked before anything is computed is the same text in both: levels, terms and declarations.  To try it:

  python3 scripts/proof/second/assemble.py /tmp/second
  target/release/patina -I /tmp/second
"""
import os, re, shutil, sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPLACED = ['Computation', 'Typing', 'Definitional equality']
CHANGES = {
    'kernel.scm': [
        (';;; The kernel.  Everything that must be right for a theorem to be believed.\n',
         ';;; The second kernel.  It has the rules of the first and shares its text, but it\n'
         ';;; computes in another way: see the sections from "Values" to "Declarations".\n'),
        # the one place outside the three sections that computes
        ('(after (beta (cdr rule) (append fixed fields))))',
         '(after (whnf-core env (apply-term (cdr rule) (append fixed fields)))))'),
        # a question knows nothing from the one before
        ('  (lambda args (set! steps-left step-limit) (apply f args)))\n',
         '  (lambda args\n'
         '    (set! steps-left step-limit)\n'
         '    (set! seen (make-hash-table eq?))\n'
         '    (apply f args)))\n')],
    'kernel.sld': [
        ('(import (scheme base) (scheme cxr) (srfi 69))',
         '(import (scheme base) (scheme cxr) (scheme lazy) (srfi 69))')]}

def read(path):
    with open(path, encoding='utf-8') as f: return f.read()

def main(out):
    if os.path.exists(out): sys.exit(out + ' is there already')
    shutil.copytree(os.path.join(HERE, '..', '..', '..', 'lib'), out)
    kernel = os.path.join(out, 'patina', 'proof')
    for name, changes in CHANGES.items():
        text = read(os.path.join(kernel, name))
        for old, new in changes:
            if text.count(old) != 1: sys.exit('%s has this %d times, not once:\n%s' % (name, text.count(old), old))
            text = text.replace(old, new)
        if name == 'kernel.scm':
            sections = re.split(r'(?m)^(?=;;;; )', text)
            titles = [s.split('\n', 1)[0][5:] for s in sections]
            if [titles.count(t) for t in REPLACED] != [1, 1, 1]: sys.exit('the sections have other names now')
            sections[titles.index(REPLACED[0])] = read(os.path.join(HERE, 'compute.scm'))
            text = ''.join(s for s, t in zip(sections, titles) if t not in REPLACED[1:])
        with open(os.path.join(kernel, name), 'w', encoding='utf-8') as f: f.write(text)

if __name__ == '__main__':
    if len(sys.argv) != 2: sys.exit(__doc__)
    main(sys.argv[1])
