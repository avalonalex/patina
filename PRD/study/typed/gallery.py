#!/usr/bin/env python3
"""gallery.py [NAME ...]: what goes wrong when a rule of the checker is weakened.

Each entry changes one place of a copy of the library.  Then the program below it has to be refused by the
checker as it is, accepted by the weakened one, and has to raise an error when it runs.  So the entry shows
what the rule is for, and that this program would notice if the rule were lost.
PATINA is the binary (default: target/release/patina of this checkout); JOBS runs at a time (default 4)."""
import concurrent.futures, os, pathlib, re, shutil, subprocess, sys, tempfile

here = pathlib.Path(__file__).resolve().parent
root = here.parents[2]
patina = os.environ.get('PATINA', str(root / 'target/release/patina'))
env = dict(os.environ, PATINA_LIBRARY_PATH=str(root / 'lib'))

def entries():
    """The file gallery.txt: "# name", what the weakened checker believes, then patches and the program:
    "in FILE", lines that start with "- " (as it is) and "+ " (weakened), and the forms of the program."""
    name = None
    for block in re.split(r'(?m)^# ', (here / 'gallery.txt').read_text())[1:]:
        lines = block.split('\n')
        about, patches, program, file = [], [], [], None
        for line in lines[1:]:
            if line.startswith('in '): file = line[3:].strip(); patches.append([file, [], []])
            elif patches and not program and line.startswith('- '): patches[-1][1].append(line[2:])
            elif patches and not program and line.startswith('+ '): patches[-1][2].append(line[2:])
            elif patches: program.append(line)
            else: about.append(line)
        yield lines[0].strip(), ' '.join(' '.join(about).split()), patches, '\n'.join(program).strip()

def run(library, program):
    with tempfile.NamedTemporaryFile('w', suffix='.scm', delete=False) as f:
        f.write(f"""(import (scheme base) (scheme write) (scheme eval) (patina typed))
(define forms '({program}))
(define env (environment '(scheme base) '(scheme char) '(scheme cxr) '(scheme inexact) '(scheme lazy) '(scheme case-lambda) '(patina typed)))
(define ok? (check-forms forms))
(display (if ok? "ACCEPTED " "REFUSED "))
(display (guard (e (#t "CRASHES")) (eval (cons 'let (cons '() forms)) env) "RUNS"))
""")
    try:
        done = subprocess.run([patina, '-I', str(library), f.name], env=env, capture_output=True, text=True, timeout=30)
        out = done.stdout + done.stderr
    except subprocess.TimeoutExpired: out = 'TIMEOUT'
    finally: os.unlink(f.name)
    return out

def examine(entry):
    name, about, patches, program = entry
    with tempfile.TemporaryDirectory() as d:
        library = pathlib.Path(d) / 'lib'
        shutil.copytree(here / 'lib', library)
        for file, old, new in patches:
            p = library / 'patina/typed' / file
            text, old, new = p.read_text(), '\n'.join(old), '\n'.join(new)
            places = list(re.finditer(r'\s+'.join(re.escape(w) for w in old.split()), text))      # line breaks do not count
            if len(places) != 1: return name, about, [f'the text to change is there {len(places)} times: {old[:80]}'], ''
            p.write_text(text[:places[0].start()] + new + text[places[0].end():])
        true, weak = run(here / 'lib', program), run(library, program)
    wrong = []
    if 'REFUSED CRASHES' not in true: wrong.append('the checker as it is says: ' + true.strip()[-400:])
    if 'ACCEPTED CRASHES' not in weak: wrong.append('the weakened checker says: ' + weak.strip()[-400:])
    return name, about, wrong, true

chosen = [e for e in entries() if not sys.argv[1:] or e[0] in sys.argv[1:]]
bad = 0
with concurrent.futures.ThreadPoolExecutor(int(os.environ.get('JOBS', 4))) as pool:
    for name, about, wrong, said in pool.map(examine, chosen):
        bad += bool(wrong)
        print(('WRONG ' if wrong else 'ok    ') + name + (': ' + about if not wrong else ''))
        for w in wrong: print('      ' + w.replace('\n', '\n      '))
        if '-v' in os.environ.get('GALLERY', ''): print(said)
print(f'{len(chosen)} weakened checkers, {bad} not as expected')
sys.exit(bool(bad))
