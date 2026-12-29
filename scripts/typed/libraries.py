#!/usr/bin/env python3
"""libraries.py [NAME ...]: the libraries of lib/ that have a file of types, as lib/srfi/141.types, and
the code in examples/ that has one.

libraries.txt has an entry for each: a NAME, which is that of a library in lib/, or files of examples/.
It says what the checker of (patina typed) answers, how many of its types are only believed, which of its
lines nobody asks (see below), and which libraries pass its names on.  Then come programs:

  right     together they use every procedure and macro that the library exports.  The checker accepts
            them, and each line gives the value after =>
  wrong     the checker refuses each line, with the words after =>, and it does stop with an error
  strict    the same, but here the system gives a value: only the document of the library, or the
            type, does not allow it
  in FILE   a wrong version: with the lines after + in the place of those after -, the library or
            its right uses are refused with the words after =.  Or all is accepted, and there it
            says why.  The FILE is in lib/, or it begins with examples/

And lines.scm asks each line of a file of types in lib/ with random values whether it is so.  A few it
cannot ask, and says why.

So who changes a library changes its types too, and sees what the types find.  A new file of types
needs an entry.  PATINA is the binary (default: target/release/patina of this checkout); JOBS runs
at a time (default 4)."""
import concurrent.futures, os, pathlib, re, shutil, subprocess, sys, tempfile

here = pathlib.Path(__file__).resolve().parent
root = here.parents[1]
patina = os.environ.get('PATINA', str(root / 'target/release/patina'))
jobs = int(os.environ.get('JOBS', 4))

def place(file): return file if file.startswith('examples/') else 'lib/' + file
class Entry:
    def __init__(self, block):
        self.name, rest = block.split('\n', 1)
        ours = self.name.startswith('examples/')
        self.files = self.name.split() if ours else [place(self.name + '.sld')]
        self.types = [f for f in self.files if f.endswith('.types')] or [self.files[0][:-4] + '.types']
        self.folders = ['examples/typed'] if ours else []
        name = pathlib.PurePath(self.files[0])
        self.library = '(%s)' % (name.stem if ours else self.name.replace('/', ' '))
        self.exports = set()
        if name.suffix == '.sld':
            text = re.sub(r';.*', '', (root / name).read_text())
            found = re.findall(r'\(export\b((?:[^()]|\([^()]*\))*)\)', text)
            if not found: sys.exit('%s: I see no names that it exports' % self.name)
            self.exports = set(re.sub(r'\(\s*rename\s+\S+\s+(\S+?)\s*\)', r'\1', ' '.join(found)).split())
        head, *parts = re.split(r'(?m)^(right|wrong|strict|in .*)\n', rest)
        said = re.fullmatch(r'(accepted.*?)\. +(\d+) believed\.(?: +Not asked: (.*?)\.)?(?: +Passed on by (.*)\.)?',
                            ' '.join(head.split()))
        if not said: sys.exit('%s: it does not say what the checker answers' % self.name)
        self.verdict, self.believed = said[1], int(said[2])
        self.not_asked, self.passed_on = set((said[3] or '').split()), (said[4] or '').split()
        self.right, self.wrong, self.strict, self.versions, self.asked = [], [], [], [], 0
        for kind, text in zip(parts[::2], parts[1::2]):
            if kind[:3] == 'in ':
                part = lambda c: '\n'.join(l[2:] for l in text.split('\n') if l[:1] == c)
                if not part('='): sys.exit('%s: a wrong version without the words after =' % self.name)
                self.versions.append((place(kind[3:]), part('-'), part('+'), part('=')))
            else:                                   # a line that is indented goes on
                uses = [l.strip() for l in re.split(r'\n(?!\s)', text) if l.strip()]
                setattr(self, kind, [re.split(r'\s=>\s+', l) for l in uses])
                for l in getattr(self, kind):
                    if len(l) not in ((1, 2) if kind == 'right' else (2,)):
                        sys.exit('%s: one => is wanted: %s' % (self.name, ' => '.join(l)))
        self.definitions = [l for l in self.right if len(l) == 1]
    def program(self, folder, name, forms):
        file = folder / name
        lines = ['(write %s) (newline)' % f[0] if len(f) == 2 else f[0] for f in forms]
        file.write_text('(import (scheme base) (scheme write) (patina typed notation) %s)\n%s\n' % (
            self.library, '\n'.join(lines)))
        return file

def run(*args):
    env = {k: v for k, v in os.environ.items() if k != 'PATINA_LIBRARY_PATH'}
    r = subprocess.run([patina, *map(str, args)], capture_output=True, text=True, cwd=root, timeout=300, env=env)
    return r.stdout + r.stderr
def check(e, *files, base=root):        # the files, with the checker and the libraries of this base
    return run(base / 'scripts/typed/check.scm', *(x for f in e.folders for x in ('-I', base / f)), *files)
def the_program(e, file): return run(*(x for f in e.folders for x in ('-I', root / f)), file).split('\n')
def copy_of(old, new, changing):
    """A folder like old, of links, where these files are copies."""
    new.mkdir(parents=True)
    for f in old.iterdir():
        within = [c for c in changing if f in [c, *c.parents]]
        if not within: (new / f.name).symlink_to(f)
        elif f.is_dir(): copy_of(f, new / f.name, within)
        else: shutil.copy(f, new / f.name)
def verdict(said, file):
    found = re.findall(r'(?m)^%s(?: \(.*?\))?: ((?:accepted|refused).*)$' % re.escape(str(file)), said)
    return found[-1] if found else 'no answer'
def same(a, b): return ' '.join(a.split()) == ' '.join(b.split())

def the_library(e, folder):
    """What is wrong with the answer for the library itself, and for those that pass it on."""
    files = [root / f for f in e.files]
    said = check(e, *files)
    if verdict(said, files[0]) != e.verdict: yield said
    believed = sum(said.count('%s:' % (root / t)) for t in e.types)
    if believed != e.believed: yield '%d types are believed, and not %d' % (believed, e.believed)
    for other in e.passed_on:
        file = root / place(other + '.sld')
        said = check(e, file)
        if verdict(said, file) != 'accepted': yield said
def the_lines(e, folder):
    """The answer of lines.scm for a copy of the library that exports all that has a line."""
    sld, new = root / e.files[0], folder / 'lib/opened' / pathlib.PurePath(e.files[0]).relative_to('lib')
    copy_of(sld.parent, new.parent, [sld])
    names = re.findall(r'(?m)^\((?::|believe)\s+(\S+)', (root / e.types[0]).read_text())
    head = r'\(define-library \(opened \1) (export %s)' % ' '.join(sorted({*names} - e.exports)).replace('\\', r'\\')
    new.write_text(re.sub(r'\(define-library\s+\((.*?)\)', head.replace(r'\(', '('), sld.read_text(), count=1))
    said = run('-I', folder / 'lib', root / 'scripts/typed/lines.scm', 2, new.with_suffix('.types'))
    asked = re.search(r': (\d+) lines asked', said)
    e.asked = int(asked[1]) if asked else 0
    left_out = set(' '.join(re.findall(r'(?m)^  not asked, .*?:(.*)', said)).split())
    if 'each line says what is so' not in said or left_out != e.not_asked: yield said
def right_uses(e, folder):
    words = set(re.findall(r'[^\s()"\';`,]+', re.sub(r'"[^"]*"', '', '\n'.join(l[0] for l in e.right))))
    if e.exports - words: yield 'nobody uses ' + ' '.join(sorted(e.exports - words))
    file = e.program(folder, 'right.scm', e.right)
    said = check(e, file)
    if not verdict(said, file).startswith('accepted'): yield said
    values = [l for l in e.right if len(l) == 2]
    printed = the_program(e, file)
    for (code, value), got in zip(values, printed + ['nothing'] * len(values)):
        if not same(value, got): yield '%s gives %s, and not %s' % (code, got, value)
def wrong_uses(e, folder):
    uses = [(code, words, True) for code, words in e.wrong] + [(code, words, False) for code, words in e.strict]
    file = e.program(folder, 'wrong.scm', e.definitions + [['#;"use %d" %s' % (i, u[0])] for i, u in enumerate(uses)])
    lines, found = file.read_text().split('\n'), {}
    for complaint in re.split(r'\n(?=\S)', check(e, file)):    # by the use where it is, or None
        m = re.match(re.escape(str(file)) + r':(\d+):', complaint)
        if m:
            at = [re.match(r'#;"use (\d+)"', l) for l in lines[:int(m[1])]]
            found.setdefault(max([int(a[1]) for a in at if a], default=None), []).append(complaint)
    for complaint in found.get(None, []): yield complaint
    file = e.program(folder, 'run.scm', e.definitions + [
        ['(guard (e (#t (quote an-error))) %s (quote a-value))' % u[0], ''] for u in uses])
    for i, ((code, words, stops), got) in enumerate(zip(uses, the_program(e, file) + ['nothing'] * len(uses))):
        if not any(words in c for c in found.get(i, [])):
            yield '%s has to be refused with "%s": %s' % (code, words, '\n'.join(found.get(i, ['it is accepted'])))
        if got != ('an-error' if stops else 'a-value'): yield '%s gives %s when it runs' % (code, got)
def version(e, folder, v):
    file, old, new, words = v
    changing = [root / f for f in [file, *e.files]]
    for part in ('scripts/typed', 'lib', 'examples'): copy_of(root / part, folder / part, changing)
    text = (folder / file).read_text()
    if old not in text: yield '%s has no %s' % (file, old); return
    (folder / file).write_text(text.replace(old, new, 1))
    uses = [e.program(folder, 'right.scm', e.right)] if e.right else []
    said = check(e, *(folder / f for f in e.files), *uses, base=folder)
    accepted = all(verdict(said, f).startswith('accepted') for f in [folder / e.files[0], *uses])
    if accepted != words.startswith('accepted: ') or not (accepted or words in said):
        yield 'in %s\n+ %s\nhas to be: %s\nand it is: %s' % (file, new, words, said)

def main(names):
    entries = [Entry(b) for b in re.split(r'(?m)^# ', (here / 'libraries.txt').read_text())[1:]]
    if set(names) - {e.name for e in entries}: sys.exit('one of these has no entry: ' + ' '.join(names))
    typed = {str(f.relative_to(root)) for part in ('lib', 'examples') for f in (root / part).rglob('*.types')}
    known = {t for e in entries for t in e.types}
    bad = [(file, 'it has no entry in libraries.txt' if file in typed else 'there is no such file')
           for file in sorted(typed ^ known) if not names]
    entries = [e for e in entries if not names or e.name in names]
    work = [(e, part) for e in entries for part in
            [the_library] + [the_lines] * e.files[0].startswith('lib/') + [right_uses] * bool(e.right or e.exports) +
            [wrong_uses] * bool(e.wrong or e.strict) + [lambda e, folder, v=v: version(e, folder, v) for v in e.versions]]
    def do(job):
        with tempfile.TemporaryDirectory() as folder:
            return [(job[0].name, m) for m in job[1](job[0], pathlib.Path(folder).resolve())]
    with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
        for found in pool.map(do, work): bad += found
    for name, m in bad: print('%s: %s\n' % (name, m))
    count = lambda *kinds: sum(len(getattr(e, k)) for e in entries for k in kinds)
    print('%d entries, %d right uses, %d wrong ones, %d wrong versions, %d lines asked: %s' % (
        len(entries), count('right'), count('wrong', 'strict'), count('versions'), sum(e.asked for e in entries),
        '%d mistakes' % len(bad) if bad else 'all as it says'))
    return 1 if bad else 0
if __name__ == '__main__': sys.exit(main(sys.argv[1:]))
