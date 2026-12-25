#!/usr/bin/env python3
"""Check the examples of docs/PROOF_LIBRARY.md, the course and manual of (patina proof).

    scripts/proof/check_document.py [PATINA] [--hosts] [--all-hosts] [--update] [--document=FILE]
    scripts/proof/check_document.py --lean=OUT.lean

It is run before a pull request that changes the document or lib/patina/proof/; CI runs it too.
PATINA is target/release/patina if not given.  In the document:

  ```scheme            a session: every form is evaluated in order.  The blocks of
                       one chapter (one `## ` heading) make one session.
  ```text              right after a scheme block: what that block prints.  A long
                       line may be broken: what is indented goes on the line
                       before it, in the document and in what is printed.
  ```scheme FILE       code: these lines must stand in FILE, as they are.  FILE is in
                       lib/patina/proof/, in second/ or in the tests of the suite.  "..." alone
                       on a line stands for lines left out.  Where a test has
                       `proved`, a theorem that is a row as well, it is `theorem`.
  ```json FILE         the same for a file that Lean wrote, one of the REPL's tests.
  ```bash              a command.  With a ```text block right after it, this is run
                       from the root of the repository, and prints that.
  ```lean              Lean 4, which this script cannot run.  --lean writes the
                       blocks to a file, one namespace for each chapter, to be
                       pasted into https://live.lean-lang.org/.

--hosts also runs the sessions on Patina's tree-walker, on the second kernel (chapter 22), and on
chibi and Gauche if they are there; with --all-hosts a missing one is an error.  --update writes what is printed into the
text blocks.  The exit status is 1 if anything is not as the document says.
"""
import os, re, shlex, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.realpath(__file__))
REPOSITORY = os.path.dirname(os.path.dirname(HERE))
LIB = os.path.join(REPOSITORY, 'lib')
SOURCES = [os.path.join(LIB, 'patina', 'proof'), os.path.join(HERE, 'second'),
           os.path.join(REPOSITORY, 'crates', 'patina-tests', 'tests', 'scheme', 'proof'),
           os.path.join(REPOSITORY, 'crates', 'patina-repl', 'tests', 'fixtures', 'lean')]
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
        if a.lang in ('scheme', 'lean', 'bash') and not a.arg and b.lang == 'text':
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
    options = dict(a.partition('=')[::2] for a in sys.argv[1:] if a.startswith('--'))
    document = options.get('--document', os.path.join(REPOSITORY, 'docs', 'PROOF_LIBRARY.md'))
    with open(document, encoding='utf-8') as f:
        lines = f.read().split('\n')
    blocks = blocks_of(lines)

    if '--lean' in options:
        out = options['--lean']
        if not out.endswith('.lean'):
            sys.exit('usage: check_document.py --lean=OUT.lean')
        chapters, imports = [], []
        for b in blocks:
            if b.lang == 'lean':
                if not chapters or chapters[-1][0] != b.chapter:
                    chapters.append((b.chapter, []))
                text = '\n'.join(b.lines)
                imports += re.findall(r'^import .*$', text, flags=re.M)
                text = re.sub(r'^import .*\n?', '', text, flags=re.M)
                chapters[-1][1].append('-- line %d\n%s' % (b.start + 1, text))
        with open(out, 'w', encoding='utf-8') as f:
            f.write(''.join(i + '\n' for i in sorted(set(imports))))
            for i, (chapter, texts) in enumerate(chapters):
                f.write('/-! %s -/\nnamespace Chapter%d\n\n%s\n\nend Chapter%d\n\n'
                        % (chapter, i, '\n\n'.join(texts), i))
        print('%d Lean blocks written to %s' % (sum(b.lang == 'lean' for b in blocks), out))
        return

    patina = os.path.realpath(args[0] if args else os.path.join(REPOSITORY, 'target', 'release', 'patina'))
    hosts, own = [('Patina', [patina, '-I', LIB])], tempfile.TemporaryDirectory()
    if '--hosts' in options or '--all-hosts' in options:
        # Only these: chibi and Gauche must not find Patina's other libraries.
        only = os.path.join(own.name, 'lib')
        shutil.copytree(os.path.join(LIB, 'patina', 'proof'), os.path.join(only, 'patina', 'proof'))
        shutil.copy(os.path.join(LIB, 'patina', 'proof.sld'), os.path.join(only, 'patina'))
        hosts.append(('Patina --tree-walker', [patina, '--tree-walker', '-I', LIB]))
        second = os.path.join(own.name, 'second')               # chapter 22 says that all of it runs there
        subprocess.run([sys.executable, os.path.join(HERE, 'second', 'assemble.py'), second], check=True)
        hosts.append(('Patina with the second kernel', [patina, '-I', second]))
        for name, command in (('chibi', ['chibi-scheme', '-I', only]), ('Gauche', ['gosh', '-r7', '-I', only])):
            if shutil.which(command[0]):
                hosts.append((name, command))
            elif '--all-hosts' in options:
                sys.exit('no %s here' % name)
            else:
                print('no %s here: skipped' % name)
    bad, updates = 0, []

    for b in blocks:
        if b.lang in ('scheme', 'json') and b.arg:
            # "..." alone on a line stands for lines left out
            pieces = [p for p in re.split(r'^\s*\.\.\.\n?', '\n'.join(b.lines) + '\n', flags=re.M) if p.strip()]
            for place in SOURCES:
                path = os.path.join(place, b.arg)
                if os.path.exists(path):
                    with open(path, encoding='utf-8') as f:
                        source = f.read().replace('(proved ', '(theorem ')
                    if all(p in source for p in pieces):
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
    for b in blocks:
        if b.lang == 'bash' and b.text:
            command = '\n'.join(b.lines).replace('./target/release/patina', shlex.quote(patina))
            out = subprocess.run(command, shell=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, cwd=REPOSITORY,
                                 timeout=200, encoding='utf-8').stdout.rstrip('\n')
            if unbroken(out) != unbroken('\n'.join(b.text.lines)):
                if '--update' in options:
                    updates.append((b.text, out))
                else:
                    print('line %d prints:\n%s\n' % (b.start + 1, out))
                    bad += 1
    if updates:
        for block, text in sorted(updates, key=lambda u: -u[0].start):
            lines[block.start + 1:block.end] = text.split('\n')
        with open(document, 'w', encoding='utf-8') as f:
            f.write('\n'.join(lines))
        print('%d text blocks updated' % len(updates))
    print('%d scheme sessions on %d hosts, %d excerpts: %s'
          % (len(chapters), len(hosts), sum(b.lang in ('scheme', 'json') and bool(b.arg) for b in blocks),
             'something is wrong' if bad else 'all as printed'))
    sys.exit(1 if bad else 0)


main()
