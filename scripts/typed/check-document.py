#!/usr/bin/env python3
"""Check the examples of docs/TYPED_LIBRARY.md, the manual of (patina typed) and a course on type checkers.

    check-document.py [--hosts] [--all-hosts] [--update] [--chapter=WORDS] [--document=FILE] [--part]

In the document:

  ```scheme            a session: every form is evaluated in order, as at a prompt.  The
                       blocks of one chapter (one `## ` heading) make one session.
  ```text              right after a scheme block: what that block prints, values included.  A long line may
                       be broken: what is indented by more than the line before goes on it.
  ```text Patina       the same, but the message is Patina's own: other systems are not asked.
  ```text -            text that no block prints, with a reason beside it
  ```scheme FILE       code: this stands in FILE, but for line breaks.  FILE is a path in the
                       repository, or the name of a file in examples/typed/.  "..." alone on a
                       line stands for lines left out.  Lines that are the same are indented in
                       the same way.
  ```scheme + FILE     both: a part of the session, and it stands in FILE
  ```scheme -          code that is only shown, with a reason in the text

A refused (typed ...) ends with an error that says so; that line is left out here.
Links are checked too: to a heading of the document, and to a file of the repository.
The table of the libraries that have types has to give the numbers of lines in their files.
And the checker of chapter 3, which is in a file for the reader, has to be the same in its test.
PATINA is the binary (default: target/release/patina of this checkout).  --hosts also runs the
sessions on Patina's tree-walker, and on chibi and Gauche if they are there; with --all-hosts a
missing one is a mistake.  --update writes what is printed into the text blocks.  --part is for a
piece of the document: its links are not looked at.  JOBS sessions run at a time (default 4).  The
exit status is 1 if anything is not as the document says.
"""
import concurrent.futures, os, pathlib, re, shutil, subprocess, sys, tempfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
PATINA = os.environ.get('PATINA', str(ROOT / 'target/release/patina'))
FORTY_LINES = ('examples/typed/forty-lines.scm', 'crates/patina-tests/tests/scheme/typed/forty-lines.scm')
MARK = '=-=-= block '
OPTIONS = '--hosts --all-hosts --update --chapter --document --part'.split()
QUIET = ''': define define-record-type define-syntax define-values define-type define-lemma believe trust import
           check-file check-files watch-loops! type-rule! set-prover! theorem def
           inductive axiom example check print reduce display newline for-each set! vector-set! begin'''.split()
PROMPT = '(scheme write) (scheme cxr) (scheme case-lambda) (scheme load) (patina typed)' # what the reader imports
HEADER = r'''(import (scheme base) (scheme write) (scheme eval) (scheme repl))
(define libraries '((scheme base) %s))
(define env
  (cond-expand (gauche (apply environment libraries)) (else (interaction-environment))))
(cond-expand (gauche #f) (else (eval (cons 'import libraries) env)))
(define (nothing? v)                    ; what a system returns when there is nothing to say
  (let ((p (open-output-string)))
    (write v p) (let ((s (get-output-string p))) (and (> (string-length s) 1) (string=? "#<" (substring s 0 2))))))
(define (run form show?)
  (call-with-current-continuation
   (lambda (k)
     (with-exception-handler
      (lambda (e)
        (k (let ((message (if (error-object? e) (error-object-message e) e)))
             (if (not (equal? message "typed: this program is refused, and was not run"))
                 (begin
                   (display "error: ") (display message)
                   (for-each (lambda (i) (display " ") (write i))
                             (if (error-object? e) (error-object-irritants e) '()))
                   (newline))))))
      (lambda ()
        (parameterize ((current-error-port (current-output-port)))
          (let ((v (eval form env))) (if (and show? (not (nothing? v))) (begin (write v) (newline))))))))))
'''

class Block:
    def __init__(self, lang, arg, start):
        self.lang, self.arg, self.start, self.lines, self.end, self.text = lang, arg, start, [], None, None
        self.runs = lang == 'scheme' and (not arg or arg.startswith('+ '))
        self.file = arg.removeprefix('+ ') if lang == 'scheme' and arg != '-' else ''

def blocks_of(lines):
    """The fenced blocks, each with its chapter and the text block that belongs to it."""
    chapter = ''; block, out = None, []
    for i, line in enumerate(lines):
        if block is None:
            m = re.match(r'^## (.*)', line)
            if m: chapter = m.group(1)
            m = re.match(r'^```(\S*)\s*(.*)$', line)
            if m: block = Block(m.group(1), m.group(2).strip(), i); block.chapter = chapter
        elif line.startswith('```'): block.end = i; out.append(block); block = None
        else: block.lines.append(line)
    if block is not None: sys.exit('line %d: a block that never ends' % (block.start + 1))
    for a, b in zip([Block('', '', 0), *out], out):
        if b.lang != 'text' or b.arg == '-': continue
        if a.runs and not [l for l in lines[a.end + 1:b.start] if l.strip()]: a.text = b
        else: sys.exit('line %d: no block prints this' % (b.start + 1))
    return out

def forms(source):
    """Split Scheme source into its top-level forms."""
    out, i, n = [], 0, len(source)
    while i < n:
        if source[i].isspace(): i += 1
        elif source[i] == ';':
            while i < n and source[i] != '\n': i += 1
        else:
            start, depth = i, 0
            while i < n:
                c = source[i]
                if c == ';':
                    while i < n and source[i] != '\n': i += 1
                    continue
                if c == '"':
                    i += 1
                    while source[i] != '"': i += 2 if source[i] == '\\' else 1
                elif c == '#' and source[i + 1:i + 2] == '\\': i += 2
                elif c == '(': depth += 1
                elif c == ')':
                    depth -= 1
                    if depth == 0: i += 1; break
                elif c.isspace() and depth == 0: break
                i += 1
            if depth: sys.exit('unbalanced: ' + source[start:start + 60])
            out.append(source[start:i])
    return out

def has_value(form, head):
    """Is there a value to show?  Of a (typed ...) and the like it is the value of the last form."""
    if head in ('typed', 'begin', 'parameterize'):
        last = forms(form.strip()[len(head) + 1:-1])[-1]
        m = re.match(r"\(\s*([^\s()']+)", last)
        return not m or has_value(last, m.group(1))
    return head not in QUIET

def program(blocks):
    libraries, body = forms(PROMPT), []
    for k, b in enumerate(blocks):
        body.append('(newline) (display "%s%d") (newline)' % (MARK, k))
        for f in forms('\n'.join(b.lines)):
            m = re.match(r"\(\s*([^\s()']+)", f); head = m.group(1) if m else ''
            if head == 'load': body.append("((eval 'load env) %s env)" % f.strip()[5:-1])
            elif head == 'import': libraries += [l for l in forms(f.strip()[7:-1]) if l not in libraries]
            else: body.append("(run '%s\n %s)" % (f, '#t' if has_value(f, head) else '#f'))
    return HEADER % ' '.join(libraries) + '\n'.join(body) + '\n'

def run(command, source):
    with tempfile.NamedTemporaryFile('w', suffix='.scm', delete=False, encoding='utf-8') as f: f.write(source)
    try:
        env = {k: v for k, v in os.environ.items() if k != 'PATINA_LIBRARY_PATH'}
        r = subprocess.run(command + [f.name], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, cwd=ROOT, env=env, timeout=300)
    finally: os.unlink(f.name)
    text = r.stdout.decode('utf-8').replace('(quote ())', "'()")
    parts = re.split('^' + re.escape(MARK) + r'(\d+)\n', text, flags=re.M)
    out = {int(k): v.rstrip('\n') for k, v in zip(parts[1::2], parts[2::2])}
    if r.returncode: out['failed'] = 'exit code %d\n%s' % (r.returncode, text[-1500:])
    return out

def unbroken(text): return re.sub(r'\s+', ' ', text).strip()

def same_layout(piece, text):
    """Are the lines of the piece indented as in the text, all of them moved by the same number?"""
    there = {}
    for l in text.split('\n'): there.setdefault(l.strip(), set()).add(len(l) - len(l.lstrip()))
    moved = [{len(l) - len(l.lstrip()) - i for i in there[l.strip()]} for l in piece.split('\n') if l.strip() in there and l.strip()]
    return not moved or bool(set.intersection(*moved))

def headings(path):
    text = re.sub(r'^```.*?^```', '', path.read_text(encoding='utf-8'), flags=re.S | re.M)
    return {re.sub(r'[^a-z0-9 _-]', '', re.sub(r'\]\([^)]*\)', '', h).lower()).replace(' ', '-') for h in re.findall(r'^#+ (.*)$', text, flags=re.M)}

def bad_links(document, lines):
    text, out = '\n'.join(lines), []
    for m in re.finditer(r'\]\(([^)\s]+)\)', text):
        to = m.group(1)
        if re.match(r'[a-z]+:', to): continue
        name, _, heading = to.partition('#')
        path = (document.parent / name).resolve() if name else document
        if not path.exists(): out.append((m, 'there is no such file'))
        elif heading and heading not in headings(path): out.append((m, 'there is no such heading'))
    return [(text.count('\n', 0, m.start()) + 1, m.group(1), why) for m, why in out]

def wrong_numbers(lines):
    """The rows of the table of libraries that do not say how many lines their files of types have."""
    files = {f.with_suffix(''): [len(re.findall(r'(?m)^\(%s ' % word, f.read_text(encoding='utf-8'))) for word in (':', 'believe')]
             for f in (ROOT / 'lib').rglob('*.types')}
    start = lines.index('| library | what it is for | type lines | believed |') + 2
    for i in range(start, len(lines)):
        cells = [c.strip() for c in lines[i].split('|')[1:-1]]
        if not cells: break
        names = [ROOT / 'lib' / n.replace(' ', '/') for n in re.findall(r'`\(([^()]*)\)`', cells[0])]
        counts = [files.pop(n) for n in names if n in files]
        if [int(c) for c in cells[2:]] != [sum(c) for c in zip(*counts)]: yield i + 1, cells[0]
    for name in files: yield start - 1, '%s is not in the table' % name.relative_to(ROOT / 'lib')

def main():
    options = dict(a.partition('=')[::2] for a in sys.argv[1:])
    if set(options) - set(OPTIONS): sys.exit('it knows ' + ' '.join(OPTIONS))
    document = pathlib.Path(options.get('--document', ROOT / 'docs/TYPED_LIBRARY.md'))
    lines = document.read_text(encoding='utf-8').split('\n')
    blocks, bad, updates = blocks_of(lines), 0, []
    if '--part' not in options and '--chapter' not in options:
        for line, to, why in bad_links(document, lines): print('line %d: %s: %s' % (line, to, why)); bad += 1
        first, second = ([unbroken(f) for f in forms((ROOT / file).read_text(encoding='utf-8'))] for file in FORTY_LINES)
        for form in first:
            if form not in second: print('%s has nothing like this: %s' % (FORTY_LINES[1], form[:70])); bad += 1
        if '`(import %s)`' % PROMPT not in unbroken('\n'.join(lines)): print('the reader is told to import something else'); bad += 1
        for line, name in wrong_numbers(lines): print('line %d: %s: these are not the numbers of its lines' % (line, name)); bad += 1
    if '--chapter' in options:
        blocks = [b for b in blocks if options['--chapter'].lower() in b.chapter.lower()]
        if not blocks: sys.exit('no chapter with examples has this in its name: ' + options['--chapter'])
    hosts = [('Patina', [PATINA])]
    with tempfile.TemporaryDirectory() as only:         # what chibi and Gauche find of lib/, and nothing else
        os.mkdir(only + '/patina')
        for name in ('typed.sld', 'typed', 'proof.sld', 'proof'): os.symlink(ROOT / 'lib/patina' / name, only + '/patina/' + name)
        if '--hosts' in options or '--all-hosts' in options:
            hosts.append(('Patina --tree-walker', [PATINA, '--tree-walker']))
            for name, command in (('chibi', ['chibi-scheme', '-I', only]), ('Gauche', ['gosh', '-r7', '-I', only])):
                if shutil.which(command[0]): hosts.append((name, command))
                elif '--all-hosts' in options: print('no %s here' % name); bad += 1
                else: print('no %s here: skipped' % name)
        for b in blocks:
            if b.file:
                pieces = [p for p in re.split(r'^\s*\.\.\.\n?', '\n'.join(b.lines) + '\n', flags=re.M) if p.strip()]
                file = ROOT / ('' if '/' in b.file else 'examples/typed') / b.file
                text = file.read_text(encoding='utf-8') if file.is_file() else ''
                if not all(unbroken(p) in unbroken(text) for p in pieces):
                    print('line %d: this is not what %s says' % (b.start + 1, b.file)); bad += 1
                elif not all(same_layout(p, text) for p in pieces):
                    print('line %d: %s indents this in another way' % (b.start + 1, b.file)); bad += 1
        chapters = []
        for b in blocks:
            if b.runs:
                if not chapters or chapters[-1][0].chapter != b.chapter: chapters.append([])
                chapters[-1].append(b)
        with concurrent.futures.ThreadPoolExecutor(int(os.environ.get('JOBS', 4))) as pool:
            runs = [(c, name, pool.submit(run, command, program(c))) for c in chapters for name, command in hosts]
            for chapter, name, running in runs:
                out = running.result()
                if 'failed' in out:
                    print('%s, chapter "%s": %s' % (name, chapter[0].chapter, out['failed'])); bad += 1; continue
                for k, b in enumerate(chapter):
                    want = '\n'.join(b.text.lines) if b.text else ''
                    if b.text and b.text.arg == 'Patina' and not name.startswith('Patina'): continue
                    if unbroken(out.get(k, '')) != unbroken(want):
                        if '--update' in options and name == 'Patina' and b.text: updates.append((b.text, out[k]))
                        else: print('%s, line %d prints:\n%s\n' % (name, b.start + 1, out.get(k, ''))); bad += 1
    if updates:
        for block, text in sorted(updates, key=lambda u: -u[0].start): lines[block.start + 1:block.end] = text.split('\n')
        document.write_text('\n'.join(lines), encoding='utf-8')
        print('%d text blocks updated' % len(updates))
    print('%d sessions on %d hosts, %d excerpts: %s' % (len(chapters), len(hosts),
          sum(bool(b.file) for b in blocks), 'something is wrong' if bad else 'all as printed'))
    sys.exit(1 if bad else 0)

main()
