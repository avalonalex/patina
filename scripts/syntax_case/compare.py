"""Random programs, and the small ones of programs.scm, in the model and in real systems (#1620).

    python3 scripts/syntax_case/compare.py chez rules 1 500       500 programs, from seed 1
    python3 scripts/syntax_case/compare.py patina,tree-walker define 1 500
    python3 scripts/syntax_case/compare.py chez small             those of programs.scm

The first argument names the systems, with commas: chez, chibi, gauche, patina
(the VM) or tree-walker, and walk or walk-tree-walker for the same with the new
expander (#1640). The kinds are those of generate.py; the last two need
`syntax-case`, so only Chez has them. The program exits with 1 if an answer
differs from the model's, and prints the first differences, `--show N` of them.
`--keep DIR` writes each of those programs into a new directory.

Two errors count as the same answer, whatever they say. Where Chez refuses a
program for a reason that is known, nothing more is asked about it.

Both modes of the model run each program and have to agree. No program goes to
another system before the model has ended it: a random program may run for ever,
and one that does can take all the memory of a machine. For the same reason each
runs in a session of its own, under a limit of processor time and of memory.

PATINA, CHEZ, CHIBI and GOSH name other executables. Chez runs a program without
libraries as a script, form by form, and one with libraries as a whole: in a
script, a literal of a library that nothing binds does not match."""
import argparse
import collections
import ctypes
import itertools
import os
import re
import resource
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from multiprocessing import Pool

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import generate                             # noqa: E402
import model                                # noqa: E402

ROOT = os.path.dirname(os.path.dirname(HERE))
SYSTEMS = {
    'chez': ([os.environ.get('CHEZ', 'chez'), '--script'], '.ss'),
    'chibi': ([os.environ.get('CHIBI', 'chibi-scheme')], '.scm'),
    'gauche': ([os.environ.get('GOSH', 'gosh'), '-r7'], '.scm'),
    'patina': ([os.environ.get('PATINA', os.path.join(ROOT, 'target/release/patina'))], '.scm'),
    'tree-walker': ([os.environ.get('PATINA', os.path.join(ROOT, 'target/release/patina')), '--tree-walker'], '.scm')}
# The same with the new expander, which a switch turns on (#1640).
WALK = {'walk': 'patina', 'walk-tree-walker': 'tree-walker'}
SYSTEMS.update({new: (['env', 'PATINA_EXPANDER=walk', *SYSTEMS[old][0]], '.scm') for new, old in WALK.items()})
PATINA = ('patina', 'tree-walker', *WALK)
SECONDS, BYTES = 10, 2 << 30
LONG = 20000                            # as much of an answer is compared

# What a program gets beside Chez's own names: the forms of R7RS-large that Chez lacks, or has under another name. Its `let-syntax` is the splicing one.
# Its optimiser stays off: with it, a `free-identifier=?` in a transformer may be answered before the body's later definitions are known, so that it says #t of
# two names which stand for two different bindings.
CHEZ_HOST = """(run-cp0 (lambda (cp0 x) x))
(library (host)
  (export let-syntax letrec-syntax splicing-let-syntax splicing-letrec-syntax unwrap-syntax generate-identifier)
  (import (rename (chezscheme) (let-syntax splicing-let-syntax) (letrec-syntax splicing-letrec-syntax)))
  (define-syntax let-syntax (syntax-rules () ((_ b e1 e2 ...) (splicing-let-syntax b (let () e1 e2 ...)))))
  (define-syntax letrec-syntax (syntax-rules () ((_ b e1 e2 ...) (splicing-letrec-syntax b (let () e1 e2 ...)))))
  (define (unwrap-syntax x) (syntax-case x () ((a . b) (cons #'a #'b)) (() '()) (_ x)))
  (define (generate-identifier . name) (car (generate-temporaries '(x)))))
"""


NOT_DERIVED = ('syntax-rules', 'let-syntax', 'letrec-syntax', 'syntax-error', 'erroneous-syntax', 'with-syntax', 'identifier-syntax')


def derived_forms():
    """The model's own `let`, `cond`, `do` and so on, as a library for Chez. -> (their names, the text)"""
    with open(os.path.join(HERE, 'prelude.scm')) as f:
        forms = [x for x in model.read(f.read()) if x.cdr.car not in NOT_DERIVED]
    every = [x.cdr.car for x in forms]
    names = ' '.join(n for n in every if not n.startswith('guard-'))
    return names, f"""(library (derived)
  (export {' '.join(every)})
  (import (except (chezscheme) {names}))
  (define (%try thunk handler)
    ((call/cc (lambda (k) (with-exception-handler (lambda (e) (k (lambda () (handler e)))) (lambda () (call-with-values thunk (lambda vs (lambda () (apply values vs))))))))))
  {' '.join(map(model.write, forms))})
"""


def chez_text(text, derived=False):
    """A program for Chez. What stands in `define-library` becomes a `library`. With `derived` it gets the model's derived forms and not Chez's."""
    names, more = derived_forms() if derived else ('', '')
    hosts = model.read('(host) (derived)' if derived else '(host)')

    def imported(x):
        if x.car in model.STANDARD:         # Chez has all of them in one library
            return model.read(f'(except (chezscheme) let-syntax letrec-syntax {names})')[0]
        return model.Pair(x.car, model.Pair(imported(x.cdr.car), x.cdr.cdr)) if x.car in ('only', 'except', 'rename', 'prefix') else x
    def imports(xs):
        mine = [x for x in xs if x.car not in model.STANDARD]
        whole = [] if any(x.cdr is not model.NIL and isinstance(x.cdr.car, model.Pair) and x.cdr.car.car in model.STANDARD for x in mine) else xs[:1]
        return model.to_list(['import', *map(imported, whole + [x for x in mine if x not in whole]), *hosts])
    libraries, forms = [], []
    for x in model.read(text):
        if x.car == 'define-library':
            parts = {d.car: model.from_list(d.cdr) for d in model.from_list(x.cdr.cdr)}
            exports = [model.to_list(['rename', e.cdr]) if isinstance(e, model.Pair) else e for e in parts.get('export', [])]
            libraries.append(model.to_list(['library', x.cdr.car, model.to_list(['export', *exports]),
                                            imports(parts.get('import', [])), *parts.get('begin', [])]))
        elif x.car == 'import':
            forms.append(imports(model.from_list(x.cdr)))
        else:
            forms.append(x)
    if libraries:
        forms = [model.to_list(['top-level-program', *forms])]
    return CHEZ_HOST + more + '\n'.join(map(model.write, libraries + forms)) + '\n'


def footprint(pid):
    """The physical memory of a process on macOS, in bytes; elsewhere the limit of processor time has to do."""
    if sys.platform != 'darwin':
        return 0
    info = (ctypes.c_uint64 * 40)()
    return info[9] if ctypes.CDLL('/usr/lib/libproc.dylib').proc_pid_rusage(pid, 4, info) == 0 else 0


def run(system, text, derived=False):
    """What a system answers, which is what it wrote, or ERR, KILLED at a limit or CRASHED, and its message."""
    command, suffix = SYSTEMS[system]
    environment = {k: v for k, v in os.environ.items() if not k.startswith('Malloc')}
    environment['PATINA_HEAP_MAX'] = '512M'
    with tempfile.TemporaryDirectory() as folder:
        name = os.path.join(folder, 'program' + suffix)
        if system == 'chibi':               # it reads a library from a file of its own
            libraries, text = split_program(text)
            for x in model.read(libraries):
                with open(os.path.join(folder, '-'.join(model.from_list(x.cdr.car)) + '.sld'), 'w') as f:
                    f.write(model.write(x))
            command = command + ['-A', folder]
        with open(name, 'w') as f:
            f.write(chez_text(text, derived) if system == 'chez' else text)
        with open(os.path.join(folder, 'out'), 'w+b') as out, open(os.path.join(folder, 'err'), 'w+b') as err:
            p = subprocess.Popen(command + [name], stdin=subprocess.DEVNULL, stdout=out, stderr=err, cwd=folder, env=environment,
                                 start_new_session=True, preexec_fn=lambda: resource.setrlimit(resource.RLIMIT_CPU, (SECONDS, SECONDS)))
            end = time.time() + 3 * SECONDS
            try:
                while True:
                    try:
                        status = p.wait(.1)
                        break
                    except subprocess.TimeoutExpired:
                        if time.time() > end or footprint(p.pid) > BYTES:
                            return 'KILLED', ''
            finally:
                try:
                    os.killpg(p.pid, signal.SIGKILL)
                except (ProcessLookupError, PermissionError):
                    pass
                p.wait()
            out.seek(0)
            err.seek(0)
            written, message = [normal(f.read(LONG).decode(errors='replace')) for f in (out, err)]
            if status < 0 or status == 101 and system in PATINA:     # a signal, or a panic
                return 'KILLED' if -status in (signal.SIGXCPU, signal.SIGKILL) else 'CRASHED', message
            return written if status == 0 else 'ERR', message


def normal(text):
    return re.sub(r'\s+', ' ', text).strip()


def ask_model(text):
    """The model's answer, and why it is an error. Both of its modes have to agree."""
    (out, error), (out2, error2) = model.run_program(text), model.run_program(text, False)
    if any(isinstance(e, model.TooLong) for e in (error, error2)):
        return 'TOO LONG', f'{error} / {error2}'
    if (out, bool(error)) != (out2, bool(error2)):
        return 'MODES DIFFER', f'{out} {error} / {out2} {error2}'
    return ('ERR', str(error)) if error else (normal(out[:LONG]), '')


# Where Chez answers otherwise for a reason that is known. Nothing else may differ.
REFUSED = [
    ('attempt to (reference|assign) unexported identifier',
     'Chez refuses what a library keeps to itself, if a procedure of the library puts the name into a template and none of its macros does'),
    ('attempt to (reference|assign) unbound identifier',
     'Chez refuses a name that nothing binds, used or not, in a library or whole program, and a generated one in a script too'),
    ('definition not permitted', 'Chez refuses to define in one body an identifier that a transformer kept from another, and in a splicing form the keyword it binds'),
    ('invalid context for definition', 'Chez refuses a definition in an expression'),
    (r'invalid syntax \(syntax-rules [^(]', 'Chez has no `syntax-rules` that chooses its ellipsis'),
    ('multiple definitions for', 'Chez refuses two definitions of one name in a whole program, and one of an imported name')]

# What a system does by another rule, as the model can do it too. Of Chez's, the draft asks for the plan's rule in the first and the third, and leaves the others
# open. The last two are what stage 1 of the plan changes in Patina. Its new expander has changed the last.
OTHERWISE = {
    'one_start': 'Chez has one start for all steps',
    'other_order': 'a transformer keeps something, and Chez expands the parts of a form in another order',
    'plain_names': 'a generated identifier has no mark of its own in Chez',
    'whole_forms': 'Chez takes a `begin` or a splicing form of the program at top level as a whole',
    'old_imports': 'in Chez a procedure keeps to the variable that it named, when the name is defined again after an import or as a keyword',
    'library_forms': 'Patina takes a library form by form',
    'form_by_form': 'Patina takes what a macro makes at top level, and a `begin` in an expression, form by form'}
NEEDS = {                                   # what has to stand in a program before a rule of Chez is tried
    'one_start': r'\(set! kept', 'other_order': r'\(set! kept', 'plain_names': r'\(generate-temporaries', 'whole_forms': r'(?m)^\((begin|splicing)',
    'old_imports': r'\(show '}


def otherwise(text, switches):
    """The model's answer with other rules."""
    for k in switches:
        setattr(model.Otherwise, k, True)
    try:
        out, error = model.run_program(text)
    finally:
        for k in switches:
            setattr(model.Otherwise, k, False)
    return 'ENDLESS' if isinstance(error, model.TooLong) else 'ERR' if error else normal(out[:LONG])


def definitions_first(text):
    """A program with its own plain definitions in front of its other forms."""
    libraries, rest = split_program(text)
    head, *forms = rest.strip().split('\n')
    return '\n'.join([libraries + head, *sorted(forms, key=lambda f: not re.match(r'\(define \w', f))])


def explain(system, text, answer, why, got, message):
    """Why a system may differ from the model here, or None."""
    if system in WALK:
        return None
    if system in PATINA:
        rules = ['library_forms', 'form_by_form']
        for n in range(1, len(rules) + 1):
            other = otherwise(text, rules[:n])
            if got == other or other == 'ENDLESS' and got in ('ERR', 'KILLED'):
                return ', and '.join(OTHERWISE[k] for k in rules[:n])
        return None
    if system != 'chez':
        return None
    for pattern, reason in REFUSED:
        if got == 'ERR' and re.search(pattern, message):
            return reason
    if '(define-library' in text and got == ask_model(definitions_first(text))[0]:
        return 'Chez takes a program with libraries as one body, so that a definition counts from the start'
    able = [k for k, needs in NEEDS.items() if re.search(needs, text)]
    for derived in (False, True):           # with the same derived forms both have the same tree to expand, and the order of a call's parts is the same
        if derived:
            got = run(system, text, True)[0]
        for n in range(len(able) + 1):
            for switches in itertools.combinations(able, n):
                if got == otherwise(text, switches):
                    if derived and not switches:
                        return OTHERWISE['other_order'] if 'other_order' in able else "a derived form of Chez's own does otherwise"
                    return ', and '.join(OTHERWISE[k] for k in switches)
    return None


def one(job):
    """-> (seed, text, the model's answer and message, {system: (answer, message, why it may differ)})"""
    systems, kind, seed = job
    text = generate.program(kind, seed).text()
    answer, why = ask_model(text)
    if answer in ('TOO LONG', 'MODES DIFFER'):
        return seed, text, answer, why, {}
    out = {}
    for s in systems:
        got, message = run(s, text)
        out[s] = got, message, None if got == answer else explain(s, text, answer, why, got, message)
    return seed, text, answer, why, out


def smaller(x):
    """Each datum with one part left out, or with a list in the place of the list around it."""
    if isinstance(x, model.Pair) and x.cdr is not model.NIL or isinstance(x, model.Pair) and isinstance(x.car, model.Pair):
        xs, tail = model.spine(x)
        if tail is model.NIL and xs[0] != 'quote':
            for i, y in enumerate(xs):
                yield model.to_list(xs[:i] + xs[i + 1:])
                if isinstance(y, model.Pair):
                    yield y
                for z in smaller(y):
                    yield model.to_list(xs[:i] + [z] + xs[i + 1:])


def answers(job):
    """The model's answer and the system's, or None where the model ends neither way or undefined."""
    system, text = job
    try:
        answer, why = ask_model(text)
        got, message = run(system, text)
        return None if 'undefined' in why else (answer, got, re.sub(r'\(.*| at line .*|[a-z]+\d+', '', (why if answer == 'ERR' else '') + (message if got == 'ERR' else '')))
    except Exception:
        return None                         # no program at all


def shrink(system, text, pool):
    """A shorter program to which the system and the model still give the same two answers."""
    write = lambda x: '\n'.join(map(model.write, model.from_list(x))) + '\n'
    x = model.to_list(model.read(text))
    wanted = answers((system, text))
    if not wanted or wanted[0] == wanted[1]:
        sys.exit('there is nothing to explain')
    while True:
        tries = sorted({write(y) for y in smaller(x)}, key=len)
        for i in range(0, len(tries), 48):
            found = [t for t, got in zip(tries[i:i + 48], pool.map(answers, [(system, t) for t in tries[i:i + 48]], 2)) if got == wanted]
            if found:
                x = model.to_list(model.read(found[0]))
                break
        else:
            return write(x)


PROCEDURAL = re.compile("syntax-case|syntax-parameter|define-property|#'|quote-syntax|identifier-syntax|erroneous-syntax")      # what only the model and Chez have


def small_programs():
    """programs.scm: -> [(name, {field: value}, text)]"""
    with open(os.path.join(HERE, 'programs.scm')) as f:
        parts = re.split(r'^;;; ', f.read(), flags=re.M)[1:]
    out = []
    for part in parts:
        head, *lines = part.split('\n')
        fields, i = {}, 0
        while i < len(lines) and (m := re.match(r';; ([\w-]+): (.*)', lines[i])):
            fields[m[1]] = m[2]
            i += 1
        out.append((head.strip(), fields, '(import (scheme base) (scheme write))\n'.join(split_program('\n'.join(lines[i:])))))
    return out


def split_program(text):
    """The libraries of a text, and the rest."""
    at = [m.start() for m in re.finditer(r'^\(define-library', text, flags=re.M)]
    if not at:
        return '', text
    depth, i = 0, at[-1]
    for m in re.finditer(r'[()]', text[i:]):
        depth += 1 if m[0] == '(' else -1
        if not depth:
            return text[:i + m.end()] + '\n', text[i + m.end():]


def small(job):
    systems, (name, fields, text) = job
    if PROCEDURAL.search(text):
        systems = [s for s in systems if s == 'chez']
    answer, why = ask_model(text)
    if 'splicing-' in text:                 # SRFI 188, which chibi and Gauche lack
        systems, others = [s for s in systems if s not in ('chibi', 'gauche')], '(import (srfi 188))\n' + text
    return name, fields, text, answer, why, {s: run(s, others if 'splicing-' in text and s != 'chez' else text)[0] for s in systems}


def compare_small(systems, jobs):
    """Each program has the answer it should get; `chez: ...` and the like say what a system answers otherwise, and the text says why."""
    wrong = 0
    with Pool(jobs) as pool:
        for name, fields, _, answer, why, others in pool.imap(small, [(systems, p) for p in small_programs()]):
            for system, got in {'model': answer, **others}.items():
                # The tree-walker answers what the VM does where nothing else is said, and with the new expander too.
                vm = {'tree-walker': 'patina', 'walk-tree-walker': 'walk'}.get(system, system)
                known = fields.get(system.replace('walk-', '') if vm == 'walk' else system, fields.get(vm, fields['want']))
                if got != known:
                    wrong += 1
                    print(f'{name}: {system} answers {got} {why if system == "model" else ""}, and not {known}')
    print(f'{len(small_programs())} small programs, {wrong} unexpected answers')
    return wrong


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument('systems')
    p.add_argument('kind', choices=generate.KINDS + ['small'])
    p.add_argument('first', nargs='?', type=int, default=1)
    p.add_argument('count', nargs='?', type=int, default=200)
    p.add_argument('--jobs', type=int, default=6)
    p.add_argument('--show', type=int, default=3)
    p.add_argument('--keep')
    p.add_argument('--shrink', action='store_true', help='make the program of seed FIRST as short as it goes')
    a = p.parse_args()
    systems = [s for s in a.systems.split(',') if s]
    for s in systems:
        if s not in SYSTEMS or not shutil.which(SYSTEMS[s][0][0]):
            sys.exit(f'{s} is not here')
    if a.kind == 'small':
        return 1 if compare_small(systems, a.jobs) else 0
    if a.shrink:
        with Pool(a.jobs) as pool:
            print(shrink(systems[0], generate.program(a.kind, a.first).text(), pool), end='')
        return 0
    if a.keep:
        os.mkdir(a.keep)
    tally, differ, started = collections.Counter(), [], time.time()
    with Pool(a.jobs) as pool:
        for seed, text, answer, why, others in pool.imap(one, [(systems, a.kind, n) for n in range(a.first, a.first + a.count)], 4):
            tally['model', answer if answer in ('ERR', 'TOO LONG', 'MODES DIFFER') else 'answers'] += 1
            for s, (got, _, reason) in others.items():
                tally[s, 'the same' if got == answer else reason or 'ANOTHER ANSWER'] += 1
            if answer == 'MODES DIFFER' or any(got != answer and not reason for got, _, reason in others.values()):
                differ.append((len(text), seed, text, {'model': f'{answer} {why}', **{s: f'{got} {m}' for s, (got, m, _) in others.items()}}))
    print(f'{a.kind} {a.first}-{a.first + a.count - 1}, {time.time() - started:.0f} s')
    for (s, what), n in sorted(tally.items()):
        print(f'   {s:12}{n:6}  {what}')
    for n, (_, seed, text, answers) in enumerate(sorted(differ)):
        if a.keep:
            with open(os.path.join(a.keep, f'{a.kind}-{seed}.scm'), 'w') as f:
                f.write(''.join(f'; {s}: {x}\n' for s, x in answers.items()) + text)
        if n < a.show:
            print(f'-- seed {seed}\n' + '\n'.join(f'   {s:12}{x[:300]}' for s, x in answers.items()))
    return 1 if differ else 0


if __name__ == '__main__':
    sys.exit(main())
