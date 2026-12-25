#!/usr/bin/env python3
"""gallery.py [--random=SECONDS [--right]] [NAME ...]: what goes wrong when a rule is weakened.

Each entry of gallery.txt changes one place, or a few, of a copy of the library.  Then the program
below it has to be refused by the checker as it is (or stopped by one of its guards), accepted by
the weakened one, and has to raise an error when it runs.  So the entry shows what the rule is for,
and that this program would notice if the rule were lost.

With --random the programs of the gallery are not used.  Each weakened checker gets changed test
programs for so many seconds (random-programs.py), and is caught if it accepts one that fails.
--right changes only the right ones.  So this says what the random programs are worth.

PATINA is the binary (default: target/release/patina of this checkout); JOBS runs at a time
(default 4)."""
import concurrent.futures, os, pathlib, re, shutil, subprocess, sys, tempfile

here = pathlib.Path(__file__).resolve().parent
root = here.parents[2]
patina = os.environ.get('PATINA', str(root / 'target/release/patina'))
env = dict(os.environ, PATINA_LIBRARY_PATH=str(root / 'lib'))

def entries():
    """The file gallery.txt: "# name", what the weakened checker believes, then patches ("in FILE",
    lines that start with "- " (as it is) and "+ " (weakened)), and the program: its forms, or a
    whole program that begins with an import."""
    for block in re.split(r'(?m)^# ', (here / 'gallery.txt').read_text())[1:]:
        lines = block.split('\n')
        about, patches, program = [], [], []
        for line in lines[1:]:
            if line.startswith('in '): patches.append([line[3:].strip(), [], []])
            elif patches and not program and line.startswith('- '): patches[-1][1].append(line[2:])
            elif patches and not program and line.startswith('+ '): patches[-1][2].append(line[2:])
            elif patches: program.append(line)
            else: about.append(line)
        about = ' '.join(' '.join(about).split())
        yield lines[0].strip(), about, patches, '\n'.join(program).strip()

FORMS = """(import (scheme base) (scheme write) (scheme eval) (patina typed))
(define forms '(%s))
(define env (environment '(scheme base) '(scheme char) '(scheme cxr) '(scheme inexact)
                         '(scheme lazy) '(scheme case-lambda) '(patina typed)))
(define ok? (check-forms forms))
(display (if ok? "ACCEPTED " "REFUSED "))
(display (guard (e (#t "CRASHES")) (eval (cons 'let (cons '() forms)) env) "RUNS"))
"""

def scheme(library, text):
    with tempfile.NamedTemporaryFile('w', suffix='.scm', delete=False) as f: f.write(text)
    try:
        done = subprocess.run([patina, '-I', str(library), f.name], env=env, capture_output=True,
                              text=True, timeout=30)
        return done.stdout + done.stderr, done.returncode
    except subprocess.TimeoutExpired: return 'TIMEOUT', 1
    finally: os.unlink(f.name)

def run(library, program):
    """What the checker says to it, and what it does when it is run without a checker."""
    if not program.startswith('(import'): return scheme(library, FORMS % program)[0]
    said, status = scheme(library, program)
    refused = 'typed: ' in said         # by the checker, or by a guard
    _, alone = scheme(library, program.replace('(patina typed)', '(patina typed notation)'))
    crashes = alone != 0 and (refused or status != 0)
    return said + ('REFUSED ' if refused else 'ACCEPTED ') + ('CRASHES' if crashes else 'RUNS')

def weakened(patches, folder):
    """A copy of the library with these changes, or None and what does not fit."""
    library = pathlib.Path(folder) / 'lib'
    shutil.copytree(here / 'lib', library)
    for file, old, new in patches:
        p = library / 'patina/typed' / file
        text, old, new = p.read_text(), '\n'.join(old), '\n'.join(new)
        # line breaks do not count
        places = list(re.finditer(r'\s+'.join(re.escape(w) for w in old.split()), text))
        if len(places) != 1: return None, f'to change, {len(places)} times there: {old[:80]}'
        p.write_text(text[:places[0].start()] + new + text[places[0].end():])
    return library, None

def examine(entry):
    name, about, patches, program = entry
    with tempfile.TemporaryDirectory() as d:
        library, misfit = weakened(patches, d)
        if misfit: return name, about, [misfit], ''
        true, weak = run(here / 'lib', program), run(library, program)
    wrong = []
    if 'REFUSED CRASHES' not in true: wrong.append('the checker as it is: ' + true.strip()[-400:])
    if 'ACCEPTED CRASHES' not in weak: wrong.append('the weakened checker: ' + weak.strip()[-400:])
    return name, about, wrong, true

def hunt(entry):
    """How many changed programs fail that this weakened checker accepts, or what is wrong."""
    with tempfile.TemporaryDirectory() as d:
        library, misfit = weakened(entry[2], d)
        if misfit: return entry[0], misfit, None
        search = [sys.executable, str(here / 'random-programs.py'), seconds[0], '--seed=7']
        done = subprocess.run(search + [f'--library={library}'] + right, env=env,
                              capture_output=True, text=True)
        checked = re.search(r'(\d+) programs were checked', done.stdout)
        failed = re.search(r'(\d+) failed', done.stdout)
    if not failed: return entry[0], (done.stdout + done.stderr)[-400:], None
    return entry[0], f'{failed[1]} of {checked[1]} programs', int(failed[1])

names = [a for a in sys.argv[1:] if not a.startswith('--')]
seconds = [a[9:] for a in sys.argv[1:] if a.startswith('--random=')]
right = [a for a in sys.argv[1:] if a == '--right']
chosen = [e for e in entries() if not names or e[0] in names]
unknown = set(names) - {e[0] for e in chosen}
if unknown: sys.exit('not in gallery.txt: ' + ', '.join(sorted(unknown)))
if seconds:
    with concurrent.futures.ThreadPoolExecutor(int(os.environ.get('JOBS', 4))) as pool:
        found = []
        for name, said, failed in pool.map(hunt, chosen):
            found.append(failed)
            how = 'WRONG ' if failed is None else 'caught' if failed else 'missed'
            print(f'{how} {name}: {said}', flush=True)
    print(f'{len(chosen)} weakened checkers, {sum(bool(n) for n in found)} caught')
    sys.exit(None in found)
bad = 0
with concurrent.futures.ThreadPoolExecutor(int(os.environ.get('JOBS', 4))) as pool:
    for name, about, wrong, said in pool.map(examine, chosen):
        bad += bool(wrong)
        print(('WRONG ' if wrong else 'ok    ') + name + (': ' + about if not wrong else ''))
        for w in wrong: print('      ' + w.replace('\n', '\n      '))
        if '-v' in os.environ.get('GALLERY', ''): print(said)
print(f'{len(chosen)} weakened checkers, {bad} not as expected')
sys.exit(bool(bad))
