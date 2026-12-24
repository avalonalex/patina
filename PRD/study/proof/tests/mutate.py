#!/usr/bin/env python3
"""Make every simple mistake in kernel.scm, one at a time, and list those that no test notices.

    tests/mutate.py PATINA [--all] [--jobs=N] [--again=FILE] [--out=FILE]

Each condition is replaced by "yes" and by "no", each small number is raised by one, and each step
that is done only for its effect is left out: some 700 mistakes, two minutes with six jobs.  --all
also changes each comparison, puts one of its arguments in the place of each call, and exchanges
the arguments of calls that have two: some 3,800, and eight minutes.  A mistake that makes a test
run for ever or fill the memory is stopped after 20 seconds or at one gigabyte, and counts as
noticed.  --out writes the list to a file, and --again tries only those in such a file.

Most of what is listed is harmless, and somebody has to read it: a shortcut that saves time and
changes no answer, the name of a variable, a second check of something that is checked already."""
import collections, ctypes, json, os, queue, re, shutil, subprocess, sys, tempfile, threading, time
HERE = os.path.dirname(os.path.abspath(__file__))
LIB = os.path.join(os.path.dirname(HERE), 'lib')
KERNEL = 'patina/proof/kernel.scm'
GOOD = 'corpus-good.scm'
TESTS = [('run-bad', [GOOD, 'corpus-bad.scm']), ('raw', []), ('places', []), ('questions', [GOOD]),
         ('fake-eq', []), ('levels', []), ('door', []), ('written', [])]
SECONDS, BYTES = 20, 1 << 30


# ---- The mistakes

class Node:
    """A piece of the source from a to b: a list with parts, or something without (parts is None)."""
    def __init__(self, a, b, parts, quoted):
        self.a, self.b, self.parts, self.quoted = a, b, parts, quoted
        self.text = source[a:b]


def read(text):
    token = re.compile(r'''\s+|;[^\n]*|(?P<open>\()|(?P<close>\))|(?P<quote>['`,])'''
                       r'''|(?P<string>"(\\.|[^"\\])*")|(?P<atom>[^\s()";]+)''')
    stack, starts, quote = [[]], [], None
    for m in token.finditer(text):
        kind = m.lastgroup
        begin = m.start() if quote is None else quote
        if kind == 'quote':
            quote = m.start()
        elif kind == 'open':
            stack.append([]); starts.append((begin, quote is not None)); quote = None
        elif kind == 'close':
            parts = stack.pop(); a, quoted = starts.pop()
            stack[-1].append(Node(a, m.end(), parts, quoted))
        elif kind in ('atom', 'string'):
            stack[-1].append(Node(begin, m.end(), None, quote is not None)); quote = None
    return stack[0]


SYNTAX = {'define', 'lambda', 'let', 'let*', 'let-values', 'let*-values', 'if', 'cond', 'case', 'and', 'or',
          'begin', 'else', '=>', 'set!', 'values', 'refuse'}
COMPARISONS = {'<': ['<='], '<=': ['<'], '>': ['>='], '>=': ['>'], '=': ['<=', '>='],
               'level<=?': ['level=?'], 'level=?': ['level<=?']}


def mistakes(text, everything):
    found = {}

    def change(node, new, why):
        if node.text != new:
            found.setdefault((node.a, node.b, new), why)

    def condition(node):
        change(node, '#t', 'yes'); change(node, '#f', 'no')

    def walk(node):
        if node.quoted or node.text.startswith('"'):
            return
        if node.parts is None:
            if re.fullmatch(r'\d\d?', node.text):
                change(node, str(int(node.text) + 1), 'number')
            return
        if not node.parts:
            return
        head = node.parts[0].text if node.parts[0].parts is None else None
        rest = node.parts[1:]
        if head == 'define-record-type':
            return
        if head == 'if':
            condition(rest[0])
        elif head in ('and', 'or'):
            for part in rest:
                condition(part)
        elif head == 'cond':
            for clause in rest:
                if clause.parts[0].text == 'else':
                    continue
                if len(clause.parts) > 1 and clause.parts[1].text == '=>':
                    change(clause.parts[0], '#f', 'no')
                else:
                    condition(clause.parts[0])
        if head in ('begin', 'let', 'let*', 'define', 'lambda'):
            for step in (rest if head == 'begin' else rest[1:])[:-1]:
                if step.parts and step.parts[0].text not in ('define', 'let', 'let*'):
                    change(step, '#t', 'left out')
        if head in ('cond', 'case'):
            for clause in rest[head == 'case':]:
                for step in clause.parts[1:-1]:
                    if step.parts:
                        change(step, '#t', 'left out')
                last = clause.parts[-1]
                if last.parts and last.parts[0].text in ('walk', 'for-each', 'visit'):
                    change(last, '#t', 'left out')
        if everything and head:
            for other in COMPARISONS.get(head, []):
                change(node.parts[0], other, 'comparison')
            if head not in SYNTAX:
                for part in rest:
                    change(node, part.text, 'argument')
                if len(rest) == 2 and head not in ('+', 'max', 'eq?', 'eqv?', 'equal?', '='):
                    change(node, '(%s %s %s)' % (head, rest[1].text, rest[0].text), 'exchanged')
        for part in rest if head else node.parts:
            walk(part)

    for form in read(text):
        walk(form)
    return [(a, b, new, why) for (a, b, new), why in found.items()]


# ---- Running a test, with an eye on time and memory

if sys.platform == 'darwin':
    class Usage(ctypes.Structure):
        _fields_ = [('uuid', ctypes.c_uint8 * 16), ('values', ctypes.c_uint64 * 40)]
    libproc = ctypes.CDLL('/usr/lib/libproc.dylib')

    def memory(pid):                    # what Activity Monitor shows: compressed pages count
        usage = Usage()
        return usage.values[7] if libproc.proc_pid_rusage(pid, 4, ctypes.byref(usage)) == 0 else 0
else:
    def memory(pid):
        try:
            with open('/proc/%d/status' % pid) as f:
                return sum(int(n) << 10 for n in re.findall(r'^Vm(?:RSS|Swap):\s+(\d+)', f.read(), re.M))
        except OSError:
            return 0


def run(lib, test, arguments):
    p = subprocess.Popen([PATINA, '--stack-max', '512M', '-I', lib, test + '.scm'] + arguments, cwd=HERE,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    stopped = []

    def watch(began=time.time()):
        while p.poll() is None:
            if memory(p.pid) > BYTES or time.time() - began > SECONDS:
                stopped.append(True); p.kill(); return
            time.sleep(0.1)
    watcher = threading.Thread(target=watch); watcher.start()
    text = p.communicate()[0].decode('utf-8', 'replace'); watcher.join()
    text = '\n'.join(re.sub(r', [\d.]* ms', '', line) for line in text.split('\n') if not line.endswith(' ms'))
    return ('stopped' if stopped else p.returncode), text


def notices(lib):
    """The test that notices what is wrong with this kernel, or None."""
    for test, arguments in TESTS:
        status, text = run(lib, test, arguments)
        if status != 0 or test != 'run-bad' and text != healthy[test]:
            return test                 # run-bad exits with an error; other words are no mistake
    return None


# ---- All of them

options = dict(a[2:].partition('=')[::2] for a in sys.argv[1:] if a.startswith('--'))
PATINA, = [os.path.abspath(a) for a in sys.argv[1:] if not a.startswith('--')]
with open(os.path.join(LIB, KERNEL), encoding='utf-8') as f:
    source = f.read()
todo = mistakes(source, 'all' in options)
describe = lambda m: {'line': source.count('\n', 0, m[0]) + 1, 'why': m[3],
                      'old': re.sub(r'\s+', ' ', source[m[0]:m[1]]), 'new': re.sub(r'\s+', ' ', m[2])}
if 'again' in options:
    with open(options['again'], encoding='utf-8') as f:
        before = {(d['old'], d['new']) for d in json.load(f)}
    todo = [m for m in todo if (describe(m)['old'], describe(m)['new']) in before]
healthy = {test: run(LIB, test, arguments)[1] for test, arguments in TESTS}
waiting, verdict = queue.Queue(), {}
for m in todo:
    waiting.put(m)


def worker():
    with tempfile.TemporaryDirectory() as directory:
        lib = os.path.join(directory, 'lib'); shutil.copytree(LIB, lib)
        while True:
            try:
                m = waiting.get_nowait()
            except queue.Empty:
                return
            with open(os.path.join(lib, KERNEL), 'w', encoding='utf-8') as f:
                f.write(source[:m[0]] + m[2] + source[m[1]:])
            verdict[m] = notices(lib)


workers = [threading.Thread(target=worker) for _ in range(int(options.get('jobs', 6)))]
for w in workers: w.start()
for w in workers: w.join()
silent = [describe(m) for m in todo if verdict[m] is None]
for d in silent:
    print('%4d  %-10s %s  ->  %s' % (d['line'], d['why'], d['old'][:90], d['new'][:60]))
print('%d mistakes; noticed first by: %s; by none: %d' % (len(todo), ', '.join(
    '%s %d' % (t, n) for t, n in collections.Counter(v for v in verdict.values() if v).most_common()), len(silent)))
if 'out' in options:
    with open(options['out'], 'w', encoding='utf-8') as f:
        json.dump(silent, f, indent=1, ensure_ascii=False)
