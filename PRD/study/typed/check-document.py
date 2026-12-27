#!/usr/bin/env python3
"""Check the examples of PRD/typed/TYPED_DESIGN.md, the course and design of typed Patina.

    check-document.py [--hosts] [--update] [--chapter=WORDS] [--document=FILE] [--part]

In the document:

  ```scheme            a session: every form is evaluated in order, as at a prompt.  The
                       blocks of one chapter (one `## ` heading) make one session.
  ```text              right after a scheme block: what that block prints, values included.  A long line may
                       be broken: what is indented by more than the line before goes on it.
  ```text Patina       the same, but the message is Patina's own: other systems are not asked.
  ```scheme FILE       code: this stands in FILE, but for line breaks.  FILE is a path in the
                       repository, or the name of a file in lib/patina/typed/, of the repository
                       or of the prototype, in tests/ or in tests/files/.  If two of these have
                       the name, it has to be a path.  "..." alone on a line stands for lines
                       left out.  Lines that are the same are indented in the same way.
  ```scheme + FILE     both: a part of the session, and it stands in FILE
  ```scheme -          code that is only shown, with a reason in the text

A refused (typed ...) ends with an error that says so; that line is left out here.
Links are checked too: to a heading of the document, and to a file of the repository.
PATINA is the binary (default: target/release/patina of this checkout).  --hosts also runs the
sessions on Patina's tree-walker, and on chibi and Gauche if they are there.  --update writes what
is printed into the text blocks.  --part is for a piece of the document: its links are not looked at.
The exit status is 1 if anything is not as the document says.
"""
import concurrent.futures, os, pathlib, re, shutil, subprocess, sys, tempfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[2]
PATINA = os.environ.get('PATINA', str(ROOT / 'target/release/patina'))
SOURCES = [ROOT / 'lib/patina/typed', HERE / 'lib/patina/typed', HERE / 'tests', HERE / 'tests/files', HERE]
MARK = '=-=-= block '
# The sessions of these sections use the (patina typed) of lib/.  All others have the one of the prototype.
OF_PATINA = ('Running the examples', 'Without a type line', 'What to do about vectors', 'Does it end?', 'Loops without `let`',
             'From one `typed` to another', 'A checker for files')
QUIET = ''': define define-record-type define-syntax define-values define-type define-lemma believe trust import
           check-file check-files forget-program! forget-files! watch-loops! type-rule! set-prover! theorem def
           inductive axiom example check print reduce display newline for-each set! vector-set! begin'''.split()
PROMPT = '(scheme write) (scheme cxr) (scheme case-lambda) (scheme load)' # what the reader is told to import,
OURS, PATINAS = '(patina typed)', '(patina typed check)'                    # and one of these two checkers
# Chapters 3 to 8 are about what the checker of lib/ can do.  So there (typed ...) asks this one, and prints what it says.
# The prototype, which also runs the program, has to say yes and no in the same places.  But where one of these names is
# mentioned, something is needed that a later stage brings, and only the prototype is asked: conditions (T6).
BUILT = ('3.', '4.', '5.', '6.', '7.', '8.')
LATER = 'squares exp?'
BOTH = r'''
(define accepted '())                   ; the definitions that it has accepted, with their type lines
(define (filtered ok? l) (cond ((null? l) '()) ((ok? (car l)) (cons (car l) (filtered ok? (cdr l)))) (else (filtered ok? (cdr l)))))
(define (defined form)                  ; the name that this is about, or #f
  (and (pair? form) (memq (car form) '(: define define-type define-record-type))
       (let next ((x (cadr form))) (if (pair? x) (next (car x)) x))))
(define (mentioned? names x) (if (pair? x) (or (mentioned? names (car x)) (mentioned? names (cdr x))) (memq x names)))
(define (ask-both form)
  (define (run) (eval form env))
  (let* ((own (filtered (lambda (form) (not (and (pair? form) (eq? 'use (car form))))) (cdr form)))
         (old (filtered (lambda (form) (not (memq (defined form) (map defined own)))) accepted)))
    (cond ((mentioned? '(%s) form) (run))
          ((ask-the-checker (append old own)) (set! accepted (append old (filtered defined own))) (run))
          (else (let ((out (open-output-string)))
                  (parameterize ((current-output-port out) (current-error-port out)) (run))
                  (display "but the prototype accepts this") (newline))))))
''' % LATER
HEADER = r'''(import (scheme base) (scheme write) (scheme eval) (scheme repl)
        (rename (only (patina typed check) check-forms) (check-forms ask-the-checker)))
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
          (let ((v (if (and (pair? form) (eq? 'typed (car form))) (ask-both form) (eval form env)))) (if (and show? (not (nothing? v))) (begin (write v) (newline))))))))))
'''

class Block:
    def __init__(self, lang, arg, start):
        self.lang, self.arg, self.start, self.lines, self.end, self.text = lang, arg, start, [], None, None
        self.runs = lang == 'scheme' and (not arg or arg.startswith('+ '))
        self.file = arg.removeprefix('+ ') if lang == 'scheme' and arg != '-' else ''

def blocks_of(lines):
    """The fenced blocks, each with its chapter and the text block that belongs to it."""
    chapter = whole = ''; block, out = None, []
    for i, line in enumerate(lines):
        if block is None:
            m = re.match(r'^##(#?) (.*)', line)
            if m and not m.group(1): chapter = whole = m.group(2)
            elif m: chapter = '%s: %s' % (whole, m.group(2)) if m.group(2) in OF_PATINA else whole
            m = re.match(r'^```(\S*)\s*(.*)$', line)
            if m: block = Block(m.group(1), m.group(2).strip(), i); block.chapter = chapter
        elif line.startswith('```'): block.end = i; out.append(block); block = None
        else: block.lines.append(line)
    if block is not None: sys.exit('line %d: a block that never ends' % (block.start + 1))
    for a, b in zip(out, out[1:]):
        if a.runs and b.lang == 'text':
            if not [l for l in lines[a.end + 1:b.start] if l.strip()]: a.text = b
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
    """Is there a value to show?  Of a (typed ...) or a (begin ...) it is the value of the last form."""
    if head in ('typed', 'begin'):
        last = forms(form.strip()[len(head) + 1:-1])[-1]
        m = re.match(r"\(\s*([^\s()']+)", last)
        return not m or has_value(last, m.group(1))
    return head not in QUIET

def of_patina(blocks): return blocks[0].chapter.endswith(OF_PATINA)

def program(blocks):
    libraries, body = forms(PROMPT), []
    if not any(PATINAS in line for b in blocks for line in b.lines): libraries.append(OURS)
    for k, b in enumerate(blocks):
        body.append('(newline) (display "%s%d") (newline)' % (MARK, k))
        for f in forms('\n'.join(b.lines)):
            m = re.match(r"\(\s*([^\s()']+)", f); head = m.group(1) if m else ''
            if head == 'load': body.append("((eval 'load env) %s env)" % f.strip()[5:-1])
            elif head == 'import': libraries += [l for l in forms(f.strip()[7:-1]) if l not in libraries]
            else: body.append("(run '%s\n %s)" % (f, '#t' if has_value(f, head) else '#f'))
    both = BOTH if blocks[0].chapter.startswith(BUILT) and not of_patina(blocks) else '(define (ask-both form) (eval form env))\n'
    return HEADER % ' '.join(libraries) + both + '\n'.join(body) + '\n'

def run(command, source, ours):
    with tempfile.NamedTemporaryFile('w', suffix='.scm', delete=False, encoding='utf-8') as f: f.write(source)
    try:
        # The prototype comes first.  An -I would not do that here, because it is ./lib too (#1358).
        env = dict(os.environ, PATINA_LIBRARY_PATH=str(ROOT / 'lib') if ours else '%s:%s' % (HERE / 'lib', ROOT / 'lib'))
        r = subprocess.run(command + [f.name], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, cwd=HERE, env=env, timeout=120)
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

def main():
    options = dict(a.partition('=')[::2] for a in sys.argv[1:])
    document = pathlib.Path(options.get('--document', ROOT / 'PRD/typed/TYPED_DESIGN.md'))
    lines = document.read_text(encoding='utf-8').split('\n')
    blocks, bad, updates = blocks_of(lines), 0, []
    if '--part' not in options and '--chapter' not in options:
        for line, to, why in bad_links(document, lines): print('line %d: %s: %s' % (line, to, why)); bad += 1
        if '`(import %s %s)`' % (PROMPT, OURS) not in unbroken('\n'.join(lines)): print('the reader is told to import something else'); bad += 1
    if '--chapter' in options: blocks = [b for b in blocks if options['--chapter'].lower() in b.chapter.lower()]
    lib = HERE / 'lib'
    hosts = [('Patina', [PATINA])]
    with tempfile.TemporaryDirectory() as only:         # what chibi and Gauche find of lib/, and nothing else
        os.makedirs(only + '/patina/typed'); os.symlink(ROOT / 'lib/patina', only + '/there')
        os.makedirs(only + '/own/patina')
        for name in ('typed.sld', 'typed'): os.symlink(ROOT / 'lib/patina' / name, only + '/own/patina/' + name)
        for name in ('proof.sld', 'proof'): os.symlink(ROOT / 'lib/patina' / name, only + '/patina/' + name)
        # chibi looks for "types.scm" in every place, and would take the one of the prototype
        for library in (ROOT / 'lib/patina/typed').glob('*.sld'):
            if (lib / 'patina/typed' / library.name).exists(): continue     # (patina typed words) is that of the prototype
            text = re.sub(r'"([\w-]+\.scm)"', r'"../../there/typed/\1"', library.read_text(encoding='utf-8'))
            pathlib.Path(only, 'patina/typed', library.name).write_text(text, encoding='utf-8')
        if '--hosts' in options:
            hosts.append(('Patina --tree-walker', [PATINA, '--tree-walker']))
            for name, command in (('chibi', ['chibi-scheme']), ('Gauche', ['gosh', '-r7'])):
                if shutil.which(command[0]): hosts.append((name, command))
                else: print('no %s here: skipped' % name)
        for b in blocks:
            if b.file:
                pieces = [p for p in re.split(r'^\s*\.\.\.\n?', '\n'.join(b.lines) + '\n', flags=re.M) if p.strip()]
                places = [ROOT] if '/' in b.file else SOURCES
                texts = [(place / b.file).read_text() for place in places if (place / b.file).is_file()]
                if len(texts) > 1: print('line %d: there are %d files %s: say which' % (b.start + 1, len(texts), b.file)); bad += 1
                texts = [t for t in texts if all(unbroken(p) in unbroken(t) for p in pieces)]
                if not texts: print('line %d: this is not what %s says' % (b.start + 1, b.file)); bad += 1
                elif not any(all(same_layout(p, t) for p in pieces) for t in texts):
                    print('line %d: %s indents this in another way' % (b.start + 1, b.file)); bad += 1
        chapters = []
        for b in blocks:
            if b.runs:
                if not chapters or chapters[-1][0].chapter != b.chapter: chapters.append([])
                chapters[-1].append(b)
        with concurrent.futures.ThreadPoolExecutor(int(os.environ.get('JOBS', 4))) as pool:
            def where(name, c):
                if name.startswith('Patina'): return []
                return ['-I', only + '/own'] if of_patina(c) else ['-I', str(lib), '-I', only]
            runs = [(c, name, pool.submit(run, command + where(name, c), program(c), of_patina(c))) for c in chapters for name, command in hosts]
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
