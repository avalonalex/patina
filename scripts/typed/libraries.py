#!/usr/bin/env python3
"""libraries.py [NAME ...]: the libraries of lib/ that have a file of types, as lib/srfi/141.types.

libraries.txt says of each what the checker of (patina typed) answers, and how many of its types
are only believed.  Then there are programs that use it:

  right     every procedure and macro that the library exports is used.  The checker accepts that,
            and each line gives the value after =>
  wrong     each line is refused, with the words after =>.  They are not run
  in FILE   a wrong version of the library: with the lines after + in the place of those after -,
            it is refused with the words after =.  Or it is accepted, and there it says why

So who changes a library changes its types too, and sees what the types find.  A new file of types
needs an entry.  PATINA is the binary (default: target/release/patina of this checkout); JOBS runs
at a time (default 4)."""
import concurrent.futures, os, pathlib, re, shutil, subprocess, sys, tempfile

here = pathlib.Path(__file__).resolve().parent
root = here.parents[1]
lib = root / 'lib'
patina = os.environ.get('PATINA', str(root / 'target/release/patina'))
jobs = int(os.environ.get('JOBS', 4))

class Entry:
    """One library: "# NAME", what the checker says, and the parts named above."""
    def __init__(self, block):
        self.name, rest = block.split('\n', 1)
        head, *parts = re.split(r'(?m)^(right|wrong|in .*)\n', rest)
        said = re.fullmatch(r'(accepted.*?)\. +(\d+) believed\.(?: +Passed on by (.*))?', ' '.join(head.split()))
        if not said: sys.exit('%s: it does not say what the checker answers' % self.name)
        self.verdict, self.believed, self.passed_on = said[1], int(said[2]), (said[3] or '').split()
        self.right, self.wrong, self.versions = [], [], []
        for kind, text in zip(parts[::2], parts[1::2]):
            if kind in ('right', 'wrong'):          # a line that is indented goes on
                setattr(self, kind, [re.split(r'\s+=>\s+', l.strip()) for l in re.split(r'\n(?!\s)', text) if l.strip()])
            else:
                part = lambda c: '\n'.join(l[2:] for l in text.split('\n') if l[:1] == c)
                self.versions.append((kind[3:], part('-'), part('+'), part('=')))
    @property
    def library(self): return '(%s)' % self.name.replace('/', ' ')
    def exports(self):
        text = re.sub(r';.*', '', (lib / (self.name + '.sld')).read_text())
        return {n for names in re.findall(r'\(export\b([^()]*)\)', text) for n in names.split()}

def run(*args, folders=()):
    r = subprocess.run([patina, *map(str, args)], capture_output=True, text=True, cwd=root, timeout=300,
                       env={k: v for k, v in os.environ.items() if k != 'PATINA_LIBRARY_PATH'})
    return r.stdout + r.stderr
def check(*files): return run(here / 'check.scm', *files)
def verdict(said, file):
    lines = [l for l in said.split('\n') if l.startswith(str(file)) and re.match(r'( \(.*?\))?: (accepted|refused)', l[len(str(file)):])]
    return re.sub(r'^( \(.*?\))?: ', '', lines[-1][len(str(file)):]) if lines else 'no answer: ' + said
def tokens(text): return set(re.findall(r'[^\s()"\';`,]+', re.sub(r'"[^"]*"', '', text)))

def the_library(e, folder):
    """What is wrong with the answer for the library itself, and for those that pass it on."""
    said = check(lib / (e.name + '.sld'))
    if verdict(said, lib / (e.name + '.sld')) != e.verdict: yield said
    n = said.count('%s.types:' % (lib / e.name))
    if n != e.believed: yield '%d types are believed, and not %d' % (n, e.believed)
    for other in e.passed_on:
        said = check(lib / (other + '.sld'))
        if verdict(said, lib / (other + '.sld')) != 'accepted': yield said
def right_uses(e, folder):
    values = [l for l in e.right if len(l) == 2]
    unused = e.exports() - tokens('\n'.join(l[0] for l in e.right))
    if unused: yield 'nobody uses ' + ' '.join(sorted(unused))
    file = folder / 'right.scm'
    file.write_text('(import (scheme base) (scheme write) (patina typed notation) %s)\n' % e.library +
                    '\n'.join('(write %s) (newline)' % l[0] if len(l) == 2 else l[0] for l in e.right) + '\n')
    said = check(file)
    if not verdict(said, file).startswith('accepted'): yield said
    out = run(file).rstrip('\n').split('\n')
    for (code, value), printed in zip(values, out + ['nothing'] * len(values)):
        if ' '.join(value.split()) != printed: yield '%s gives %s, and not %s' % (code, printed, value)
def wrong_uses(e, folder):
    before = [l[0] for l in e.right if len(l) == 1]         # its definitions
    file, lines, at = folder / 'wrong.scm', ['(import (scheme base) (patina typed notation) %s)' % e.library], {}
    for code in before: lines += code.split('\n')
    for code, words in e.wrong:
        at[len(lines) + 1] = (code, words)
        lines += code.split('\n')
    file.write_text('\n'.join(lines) + '\n')
    said, found = check(file), {}
    for complaint in re.split(r'\n(?=\S)', said):
        m = re.match(re.escape(str(file)) + r':(\d+):', complaint)
        if m: found.setdefault(max([n for n in at if n <= int(m[1])], default=0), []).append(complaint)
    for n, (code, words) in at.items():
        if not any(words in c for c in found.get(n, [])):
            yield '%s has to be refused with "%s": %s' % (code, words, '\n'.join(found.get(n, ['it is not'])))
    for complaint in found.get(0, []): yield complaint
def version(e, folder, v):
    file, old, new, words = v
    names = [e.name + '.sld', e.name + '.types']
    names += [str(pathlib.Path(e.name).parent / f) for f in re.findall(r'"([^"]*\.scm)"', (lib / names[0]).read_text())]
    for name in names:                      # a copy of its files, and the change
        (folder / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(lib / name, folder / name)
    text = (folder / file).read_text()
    if text.count(old) < 1: yield '%s has no %s' % (file, old); return
    (folder / file).write_text(text.replace(old, new, 1))
    said = check(folder / names[0])
    accepted = verdict(said, folder / names[0]).startswith('accepted')
    if accepted != words.startswith('accepted: ') or not (accepted or words in said):
        yield 'in %s\n+ %s\nis not %s: %s' % (file, new, words, said)

def main(names):
    entries = [Entry(b) for b in re.split(r'(?m)^# ', (here / 'libraries.txt').read_text())[1:]]
    typed = {str(f.relative_to(lib))[:-6] for f in lib.rglob('*.types')}
    known = {e.name for e in entries}
    for name in sorted(typed ^ known): print('%s: %s' % (name, 'it has no entry' if name in typed else 'it has no file of types'))
    unknown = set(names) - known
    if unknown: sys.exit('no such library: ' + ' '.join(sorted(unknown)))
    entries = [e for e in entries if not names or e.name in names]
    work = [(e, what) for e in entries for what in [the_library, right_uses, wrong_uses] + [
                lambda e, folder, v=v: version(e, folder, v) for v in e.versions]]
    def do(job):
        with tempfile.TemporaryDirectory() as folder: return job[0].name, list(job[1](job[0], pathlib.Path(folder).resolve()))
    with concurrent.futures.ThreadPoolExecutor(jobs) as pool: found = list(pool.map(do, work))
    bad = [(name, m) for name, ms in found for m in ms]
    for name, m in bad: print('%s: %s\n' % (name, m))
    print('%d libraries, %d right uses, %d wrong ones, %d wrong versions: %s' % (
        len(entries), *(sum(len(getattr(e, k)) for e in entries) for k in ('right', 'wrong', 'versions')),
        '%d mistakes' % len(bad) if bad else 'all as it says'))
    return 1 if bad or typed != known else 0
if __name__ == '__main__': sys.exit(main(sys.argv[1:]))
