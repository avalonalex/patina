"""What the tools in this folder share: a reader for Scheme that knows where everything stands, the
programs in the tests of (patina typed), and running Scheme with limits.  See gallery.py and
random-programs.py."""
import os, pathlib, re, subprocess, tempfile

here = pathlib.Path(__file__).resolve().parent
root = here.parents[1]
tests = root / 'crates/patina-tests/tests/scheme/typed'
patina = os.environ.get('PATINA', str(root / 'target/release/patina'))

# ---- Text with places.  A node is (start, end, parts), and parts is None for a word.

WORD = re.compile(r'"(?:[^"\\]|\\.)*"|#\\.[^\s()";]*|[^\s()";\'`,]+', re.S)

def nodes(text):
    """The nodes of a text.  A ' and its like belong to nothing."""
    top, stack, i = [], [], 0
    while i < len(text):
        c = text[i]
        if c == ';': i = (text.find('\n', i) + 1) or len(text)
        elif c.isspace() or c in "'`,": i += 1
        elif c == '(' or text.startswith('#(', i):
            stack.append((i, []))
            i += 1 if c == '(' else 2
        elif c == ')':
            start, parts = stack.pop()
            i += 1
            (stack[-1][1] if stack else top).append((start, i, parts))
        else:
            word = WORD.match(text, i)
            (stack[-1][1] if stack else top).append((i, word.end(), None))
            i = word.end()
    return top

def replaced(text, changes):
    """The text with [(start, end, new)] put in."""
    for start, end, new in sorted(changes, reverse=True): text = text[:start] + new + text[end:]
    return text

# ---- The programs of the tests.

def programs(kinds=('good', 'bad', 'strict', 'refused', 'says')):
    """(kind, where, text) for each program that a test gives to check-forms.  Those of again.scm,
    guards.scm, files.scm and others are whole typed forms or files, and are not among them."""
    for file in sorted(tests.glob('*.scm')):
        text = file.read_text()
        if 'check-forms forms' not in text: continue
        first = re.search(r"\(append '\((\(: sorted\?.*?)\)\n\s+forms\)\)", text, re.S)
        before = first[1] + '\n' if first else ''
        def look(ns):
            for start, end, parts in ns:
                if not parts: continue
                head = text[parts[0][0]:parts[0][1]]
                if head == 'test-group': look(parts[2:])
                if head == 'program':           # (program "name" (form ...) value change ...)
                    if 'good' in kinds: yield_(('good', file, start, text[parts[2][0] + 1:parts[2][1] - 1]))
                if head not in kinds: continue
                rest, named = parts[1:], text[parts[1][0]] == '"' if len(parts) > 1 else False
                if named: rest = rest[1:]
                if head == 'says': rest = rest[1:]
                if head == 'good' or head == 'strict' and not named: rest = rest[:-1]
                if rest:
                    a, b = rest[0][0], rest[-1][1]
                    while text[a - 1] in "'`,": a -= 1
                    yield_((head, file, start, before + text[a:b]))
        found = []
        yield_ = found.append
        look(nodes(text))
        for kind, file, start, program in found:
            yield kind, '%s:%d' % (file.name, text.count('\n', 0, start) + 1), program

# ---- Running.

def scheme(text, library=root / 'lib', seconds=20, folder=None, options=()):
    """What Patina says to a program, and its exit status, which is None if it had no time."""
    with tempfile.NamedTemporaryFile('w', suffix='.scm', delete=False, dir=folder) as f: f.write(text)
    limits = 'ulimit -t %d; exec "$0" "$@"' % seconds
    env = dict(os.environ, PATINA_LIBRARY_PATH='%s:%s' % (library, root / 'test-lib'))
    env.setdefault('PATINA_HEAP_MAX', '2G')
    try:
        done = subprocess.run(['/bin/bash', '-c', limits, patina, *options, f.name], env=env, cwd=folder,
                              capture_output=True, text=True, errors='replace', timeout=3 * seconds + 5)
        return done.stdout + done.stderr, done.returncode if done.returncode >= 0 else None
    except subprocess.TimeoutExpired: return '', None
    finally: os.unlink(f.name)
