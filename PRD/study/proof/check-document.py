#!/usr/bin/env python3
"""Check the examples of a document about the proof library.

    check-document.py DOCUMENT PATINA-BINARY [--update] [--hosts]
    check-document.py DOCUMENT --lean OUT.lean

In the document:

  ```scheme            a session: every form is evaluated in order.  The blocks of
                       one chapter (one `## ` heading) make one session.
  ```text              right after a scheme block: what that block prints.  A long
                       line may be broken: what is indented goes on the line
                       before it, in the document and in what is printed.
  ```scheme FILE       code of the library: these lines must stand in FILE, as they are.
                       What a stage has moved to Patina's lib/patina/proof/ is
                       found there, the rest here in the prototype.  Lines that
                       are only here although FILE has moved are listed: either
                       their part comes at a later stage, or text and library
                       have come apart.
  ```lean              Lean 4, which this script cannot run.  --lean writes the
                       blocks to a file, one namespace for each chapter, to be
                       pasted into https://live.lean-lang.org/.

--update writes what is printed into the text blocks.  --hosts also runs the
sessions on Patina's tree-walker, chibi and Gauche.
"""
import os, re, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.realpath(__file__))
LIB = os.path.join(HERE, 'lib')
MOVED = os.path.join(HERE, '..', '..', '..', 'lib', 'patina', 'proof')
QUIET = {'def', 'theorem', 'inductive', 'axiom', 'example', 'check', 'reduce', 'print', 'show-proof',
         'define-tactic', 'define', 'define-record-type', 'define-syntax', 'define-values', 'notation!',
         'set!', 'display', 'newline', 'for-each'}
DEFINES = {'define', 'define-record-type', 'define-syntax', 'define-values'}
HEADER = '''(import (scheme base) (scheme write) (patina proof)%s)
(define-syntax attempt*
  (syntax-rules ()
    ((_ form)
     (guard (e ((error-object? e)
                (display (error-object-message e))
                (for-each (lambda (i) (display " ") (write i)) (error-object-irritants e))
                (newline)))
       form))))
(define (show-value v)                  ; nothing, for a form that has no value
  (if (not (eq? v (if #f #f))) (begin (write v) (newline))))
'''
MARK = '=-=-= block '


class Block:
    def __init__(self, lang, arg, start):
        self.lang, self.arg, self.start, self.lines, self.end = lang, arg, start, [], None
        self.text = None


def blocks_of(lines):
    """The fenced blocks, each with its chapter."""
    chapter, block, out, fenced = '0', None, [], False
    for i, line in enumerate(lines):
        if block is None:
            m = re.match(r'^## (.*)', line)
            if m:
                chapter = m.group(1)
            m = re.match(r'^```(\S*)\s*(.*)$', line)
            if m:
                block = Block(m.group(1), m.group(2).strip(), i)
                block.chapter = chapter
        elif line.startswith('```'):
            block.end = i
            out.append(block)
            block = None
        else:
            block.lines.append(line)
    if block is not None:
        sys.exit('line %d: a block that never ends' % (block.start + 1))
    for a, b in zip(out, out[1:]):
        if a.lang in ('scheme', 'lean') and not a.arg and b.lang == 'text':
            between = [l for l in lines[a.end + 1:b.start] if l.strip()]
            if not between:
                a.text = b
    return out


def forms(source):
    """Split Scheme source into its top-level forms."""
    out, i, n = [], 0, len(source)
    while i < n:
        c = source[i]
        if c.isspace():
            i += 1
        elif c == ';':
            while i < n and source[i] != '\n':
                i += 1
        else:
            start, depth = i, 0
            while i < n:
                c = source[i]
                if c == ';':
                    while i < n and source[i] != '\n':
                        i += 1
                    continue
                if c == '"':
                    i += 1
                    while source[i] != '"':
                        i += 2 if source[i] == '\\' else 1
                elif c == '#' and source[i + 1:i + 2] == '\\':
                    i += 2
                elif c in '([':
                    depth += 1
                elif c in ')]':
                    depth -= 1
                    if depth == 0:
                        i += 1
                        break
                elif c.isspace() and depth == 0:
                    break
                i += 1
            if depth:
                sys.exit('unbalanced: ' + source[start:start + 60])
            out.append(source[start:i])
    return out


def head(form):
    m = re.match(r"\(\s*([^\s()']+)", form)
    return m.group(1) if m else ''


def program(blocks):
    imports, body = '', []
    for k, b in enumerate(blocks):
        body.append('(newline) (display "%s%d") (newline)' % (MARK, k))
        for f in forms('\n'.join(b.lines)):
            h = head(f)
            if h == 'import':
                imports += ' ' + ' '.join(forms(f.strip()[len('(import'):-1]))
            elif h in DEFINES:
                body.append(f)
            elif h in QUIET:
                body.append('(attempt* %s\n)' % f)
            else:
                body.append('(attempt* (show-value %s\n))' % f)
    return HEADER % imports + '\n'.join(body) + '\n'


def run(command, source):
    with tempfile.TemporaryDirectory() as d:
        path = os.path.join(d, 'session.scm')
        with open(path, 'w', encoding='utf-8') as f:
            f.write(source)
        r = subprocess.run(command + [path], stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                           cwd=d, timeout=200)
    text = r.stdout.decode('utf-8').replace('(quote ())', "'()")
    parts = re.split('^' + re.escape(MARK) + r'(\d+)\n', text, flags=re.M)
    out = {int(k): v.rstrip('\n') for k, v in zip(parts[1::2], parts[2::2])}
    if r.returncode:
        out['failed'] = 'exit code %d\n%s' % (r.returncode, text[-1500:])
    return out


def unbroken(text):
    return re.sub(r'\s*\n +', ' ', text)


def main():
    args = [a for a in sys.argv[1:] if not a.startswith('--')]
    options = {a for a in sys.argv[1:] if a.startswith('--')}
    document = args[0]
    with open(document, encoding='utf-8') as f:
        lines = f.read().split('\n')
    blocks = blocks_of(lines)

    if '--lean' in options:
        if len(args) != 2 or not args[1].endswith('.lean'):
            sys.exit('usage: check-document.py DOCUMENT --lean OUT.lean')
        chapters, imports = [], []
        for b in blocks:
            if b.lang == 'lean':
                if not chapters or chapters[-1][0] != b.chapter:
                    chapters.append((b.chapter, []))
                text = '\n'.join(b.lines)
                imports += re.findall(r'^import .*$', text, flags=re.M)
                text = re.sub(r'^import .*\n?', '', text, flags=re.M)
                chapters[-1][1].append('-- line %d\n%s' % (b.start + 1, text))
        with open(args[1], 'w', encoding='utf-8') as f:
            f.write(''.join(i + '\n' for i in sorted(set(imports))))
            for i, (chapter, texts) in enumerate(chapters):
                f.write('/-! %s -/\nnamespace Chapter%d\n\n%s\n\nend Chapter%d\n\n'
                        % (chapter, i, '\n\n'.join(texts), i))
        print('%d Lean blocks written to %s' % (sum(b.lang == 'lean' for b in blocks), args[1]))
        return

    patina = os.path.realpath(args[1])
    hosts = [('Patina', [patina, '-I', LIB])]
    if '--hosts' in options:
        hosts.append(('Patina --tree-walker', [patina, '--tree-walker', '-I', LIB]))
        for name, command in (('chibi', ['chibi-scheme', '-I', LIB]), ('Gauche', ['gosh', '-r7', '-I', LIB])):
            if shutil.which(command[0]):
                hosts.append((name, command))
            else:
                print('no %s here: skipped' % name)
    bad, moved, behind, updates = 0, 0, [], []

    for b in blocks:
        if b.lang == 'scheme' and b.arg:
            # "..." alone on a line stands for lines left out
            pieces = [p for p in re.split(r'^\s*\.\.\.\n?', '\n'.join(b.lines) + '\n', flags=re.M) if p.strip()]
            for place in (MOVED, os.path.join(LIB, 'patina', 'proof'), os.path.join(HERE, 'tests')):
                path = os.path.join(place, b.arg)
                if os.path.exists(path):
                    with open(path, encoding='utf-8') as f:
                        source = f.read()
                    if all(p in source for p in pieces):
                        if place == MOVED:
                            moved += 1
                        elif os.path.exists(os.path.join(MOVED, b.arg)):
                            behind.append('line %d: %s in lib/ does not have this, only the prototype has (%s)'
                                          % (b.start + 1, b.arg, b.chapter))
                        break
            else:
                print('line %d: this is not what %s says' % (b.start + 1, b.arg))
                bad += 1

    chapters = []
    for b in blocks:
        if b.lang == 'scheme' and not b.arg:
            if not chapters or chapters[-1][0].chapter != b.chapter:
                chapters.append([])
            chapters[-1].append(b)
    with ThreadPoolExecutor(max_workers=4) as pool:
        runs = [(chapter, name, pool.submit(run, command, program(chapter)))
                for chapter in chapters for name, command in hosts]
        for chapter, name, running in runs:
            out = running.result()
            if 'failed' in out:
                print('%s, chapter "%s": %s' % (name, chapter[0].chapter, out['failed']))
                bad += 1
                continue
            for k, b in enumerate(chapter):
                want = '\n'.join(b.text.lines) if b.text else ''
                if unbroken(out.get(k, '')) != unbroken(want):
                    if '--update' in options and name == 'Patina' and b.text:
                        updates.append((b.text, out[k]))
                    else:
                        print('%s, line %d prints:\n%s\n' % (name, b.start + 1, out.get(k, '')))
                        bad += 1
    if updates:
        for block, text in sorted(updates, key=lambda u: -u[0].start):
            lines[block.start + 1:block.end] = text.split('\n')
        with open(document, 'w', encoding='utf-8') as f:
            f.write('\n'.join(lines))
        print('%d text blocks updated' % len(updates))
    for line in behind:
        print(line)
    print('%d scheme sessions on %d hosts, %d excerpts%s: %s'
          % (len(chapters), len(hosts), sum(b.lang == 'scheme' and bool(b.arg) for b in blocks),
             ' (%d of them in lib/)' % moved if moved else '',
             'something is wrong' if bad else 'all as printed'))
    sys.exit(1 if bad else 0)


main()
