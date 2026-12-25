#!/usr/bin/env python3
"""Make every simple mistake in the kernel of (patina proof), one at a time, and list those that no
test of the suite notices.

    scripts/proof/mutate.py [PATINA] [--all] [--second] [--jobs=N] [--again=FILE] [--out=FILE]

Each condition is replaced by "yes" and by "no", each small number is raised by one, and each step
that is done only for its effect is left out: some 700 mistakes, two minutes with six jobs.  --all
also changes each comparison, puts one of its arguments in the place of each call, and exchanges
the arguments of calls that have two: some 4,000, and about a quarter of an hour.  A mistake that makes a
test run for ever or fill the memory is stopped after 20 seconds or at one gigabyte, and counts as
noticed.  PATINA is target/release/patina if not given.

Most of what no test notices is harmless: a shortcut that saves time and changes no answer, the name
of a variable, a second check of something that is checked already.  But somebody has to say so.
harmless.json has what somebody has read, with the reason, and only the others are printed.  If there
are any the exit status is 1: write a test, or read it and put it into that file.  --out writes them
to a file as harmless.json wants them, and --again tries only those in such a file.

--second makes them in the second kernel, in the part that is its own: second/compute.scm.  There a
mistake is noticed if a test of the suite does not answer as it does on the second kernel as it is, or if
compare_kernels.py finds a difference between it and the first in a few random questions.  What is
harmless there is in second/harmless.json."""
import collections, ctypes, json, os, queue, re, shutil, subprocess, sys, tempfile, threading, time
HERE = os.path.dirname(os.path.abspath(__file__))
REPOSITORY = os.path.dirname(os.path.dirname(HERE))
LIB = os.path.join(REPOSITORY, 'lib')
SUITE = os.path.join(REPOSITORY, 'crates', 'patina-tests', 'tests', 'scheme', 'proof')
KERNEL = 'patina/proof/kernel.scm'
# The tests of the kernel; those that notice most come first.
TESTS = ['check', 'records', 'inductive', 'quotient', 'axioms', 'questions', 'raw', 'door', 'paradox', 'terms', 'levels',
         'environments']
SECONDS, BYTES = 20, 1 << 30


# ---- The mistakes

class Node:
    """A piece of the source from a to b: a list with parts, or something without (parts is None)."""
    def __init__(self, text, a, b, parts, quoted):
        self.a, self.b, self.parts, self.quoted = a, b, parts, quoted
        self.text = text[a:b]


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
            stack[-1].append(Node(text, a, m.end(), parts, quoted))
        elif kind in ('atom', 'string'):
            stack[-1].append(Node(text, begin, m.end(), None, quote is not None)); quote = None
    return stack[0]


SYNTAX = {'define', 'lambda', 'let', 'let*', 'let-values', 'let*-values', 'if', 'cond', 'case', 'and', 'or',
          'begin', 'else', '=>', 'set!', 'values', 'refuse'}
COMPARISONS = {'<': ['<='], '<=': ['<'], '>': ['>='], '>=': ['>'], '=': ['<=', '>='],
               'level<=?': ['level=?'], 'level=?': ['level<=?']}


Mistake = collections.namedtuple('Mistake', 'a b new why place')     # the text from a to b becomes `new`


def mistakes(text, everything):
    """All of them.  A place is [definition, old text, new text], and a number from the second on
    if one definition has several that look the same."""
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

    words = lambda s: re.sub(r'\s+', ' ', re.sub(r';[^\n]*', '', s))[:200]
    result, seen = [], collections.Counter()
    for form in read(text):
        before = len(found)
        walk(form)
        inside = form.parts[1].text.strip('()').split()[0] if form.parts and len(form.parts) > 1 else form.text
        for (a, b, new), why in list(found.items())[before:]:
            place = (inside, words(text[a:b]), words(new))
            seen[place] += 1
            result.append(Mistake(a, b, new, why, [*place] + ([seen[place]] if seen[place] > 1 else [])))
    return result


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


def run(patina, lib, test, cwd):
    """How a test ends and what it prints, on the kernel in lib.  It leaves a log in cwd."""
    return watched([patina, '--stack-max', '512M', '-I', lib, os.path.join(SUITE, test + '.scm')], cwd)


def watched(command, cwd, seconds=SECONDS, most=BYTES):
    """How a program ends and what it prints.  It is stopped if it takes too long or fills the memory."""
    p = subprocess.Popen(command, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    stopped, ended = [], threading.Event()

    def watch(began=time.time()):
        while not ended.is_set():
            if memory(p.pid) > most or time.time() - began > seconds:
                stopped.append(True); p.kill(); return
            ended.wait(0.1)
    watcher = threading.Thread(target=watch); watcher.start()
    text = p.communicate()[0].decode('utf-8', 'replace'); ended.set(); watcher.join()
    return ('stopped' if stopped else p.returncode), text


def failures(patina, lib, test, cwd):
    """The rows of a test that fail on the kernel in lib, as a set.  If it does not get to its end, how it ended."""
    for f in os.listdir(cwd):
        if f.endswith('.log'): os.remove(os.path.join(cwd, f))
    status, text = run(patina, lib, test, cwd)
    if status != 0 or not re.search(r'(?m)^# of expected passes +[1-9]', text):
        return {'%s: %s' % (status, text.strip()[-300:])}
    number = re.search(r'(?m)^# of failures +(\d+)', text)
    if not number: return set()
    log, = [os.path.join(cwd, f) for f in os.listdir(cwd) if f.endswith('.log')]
    with open(log, encoding='utf-8') as f:
        rows = f.read().split('\nTest begin:')[1:]
    found = {re.search(r'test-name: "?(.*?)"?\n', row).group(1)
             for row in rows if re.search(r'(?m)^  result-kind: (?!pass)', row)}
    # The log is only for the names: what it does not tell must not pass.
    return found if len(found) == int(number.group(1)) else found | {'the log does not name every failure'}


def notices(patina, lib, cwd, known=()):
    """The test that notices what is wrong with this kernel, or None.  known: the rows (test, name) that
    fail even if nothing is wrong."""
    for test in TESTS:
        if failures(patina, lib, test, cwd) != {name for t, name in known if t == test}: return test
    return None


def try_all(patina, kernels, jobs, notices=notices, library=LIB):
    """Which test notices each of these kernels, given as {name: text}.  Each is put into a copy of the library."""
    waiting, verdict = queue.Queue(), {}
    for name in kernels:
        waiting.put(name)

    def worker():
        with tempfile.TemporaryDirectory() as directory:
            lib = os.path.join(directory, 'lib'); shutil.copytree(library, lib)
            while True:
                try:
                    name = waiting.get_nowait()
                except queue.Empty:
                    return
                with open(os.path.join(lib, KERNEL), 'w', encoding='utf-8') as f:
                    f.write(kernels[name])
                verdict[name] = notices(patina, lib, directory)
    workers = [threading.Thread(target=worker) for _ in range(jobs)]
    for w in workers: w.start()
    for w in workers: w.join()
    return verdict


def kernel():
    with open(os.path.join(LIB, KERNEL), encoding='utf-8') as f:
        return f.read()


def harmless(file):
    """{place: reason} for what somebody has read."""
    with open(os.path.join(HERE, file), encoding='utf-8') as f:
        return {tuple(place): entry['why'] for entry in json.load(f) for place in entry['mistakes']}


# ---- All of them

def main(arguments):
    options = dict(a[2:].partition('=')[::2] for a in arguments if a.startswith('--'))
    patina = os.path.abspath(([a for a in arguments if not a.startswith('--')]
                              or [os.path.join(REPOSITORY, 'target', 'release', 'patina')])[0])
    jobs, source, file, rest = int(options.get('jobs', 6)), kernel(), 'harmless.json', (notices, LIB)
    todo = mistakes(source, 'all' in options)
    if 'second' in options:
        import compare_kernels, oracle
        oracle.OPTIONS['--scheme'] = patina
        directory = tempfile.TemporaryDirectory()
        library, source, own = compare_kernels.second_kernel(directory.name)
        todo = [m for m in mistakes(source, 'all' in options) if m.a in own]
        file, rest = 'second/harmless.json', (compare_kernels.notices, library)
    if 'again' in options:
        with open(options['again'], encoding='utf-8') as f:
            again = {tuple(place) for entry in json.load(f) for place in entry['mistakes']}
        todo = [m for m in todo if tuple(m.place) in again]
    healthy = try_all(patina, {'as it is': source}, 1, *rest)['as it is']
    if healthy:
        print('The kernel as it is does not pass this: %s.' % healthy)
        return 1
    known = harmless(file)
    verdict = try_all(patina, {tuple(m.place): source[:m.a] + m.new + source[m.b:] for m in todo}, jobs, *rest)
    silent = [m for m in todo if verdict[tuple(m.place)] is None]
    new = [m for m in silent if tuple(m.place) not in known]
    for m in new:
        print('%4d  %-10s %s  ->  %s' % (source.count('\n', 0, m.a) + 1, m.why, m.place[1][:90], m.place[2][:60]))
    for m in todo:
        if verdict[tuple(m.place)] and tuple(m.place) in known:
            print('noticed by %s, though %s has it: %s' % (verdict[tuple(m.place)], file, json.dumps(m.place)))
    if 'all' in options and 'again' not in options:
        for place in set(known) - {tuple(m.place) for m in todo}:
            print('no longer in the kernel, though %s has it: %s' % (file, json.dumps(place)))
    print('%d mistakes; noticed first by: %s; by none: %d, of which nobody has read %d' % (len(todo), ', '.join(
        '%s %d' % (t, n) for t, n in collections.Counter(v for v in verdict.values() if v).most_common()),
        len(silent), len(new)))
    if 'out' in options:
        with open(options['out'], 'w', encoding='utf-8') as f:
            f.write(written([{'why': '', 'mistakes': [m.place for m in new]}]))
    return 1 if new else 0


def written(entries):
    """The text of a file like harmless.json, with a line for each mistake."""
    line = lambda x: json.dumps(x, ensure_ascii=False)
    return '[\n' + ',\n'.join('{"why": %s,\n "mistakes": [\n  %s]}' % (line(e['why']), ',\n  '.join(map(line, e['mistakes'])))
                             for e in entries) + '\n]\n'


if __name__ == '__main__':
    import oracle                       # its checker takes part in --second
    oracle.in_a_deep_thread(lambda: main(sys.argv[1:]))
