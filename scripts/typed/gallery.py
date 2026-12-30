#!/usr/bin/env python3
"""gallery.py [--random=SECONDS [--right]] [NAME ...]: what goes wrong when a rule is weakened.

Each entry of gallery.txt changes one place, or a few, of a copy of the checker of (patina typed).
Then the program below it has to be refused by the checker as it is (or stopped by one of its
guards), accepted by the weakened one, and has to raise an error when it runs.  So the entry shows
what the rule is for, and that this program would notice if the rule were lost.  If the text that an
entry wants to change is gone, that is an error too: nobody edits a rule without looking at its
program.

With --random nobody asks about the programs of the gallery.  random-programs.py makes changed test
programs for so many seconds, small ones, and some of several forms (see borders.py), and the checker as it is may
accept none that fails.  It keeps some of those that the checker refuses and that do fail, a few for each kind of
complaint.  Then each weakened checker is asked about 15,000 of these, and 4,000 of several forms, and is caught if
it accepts one.  (First about those where the
complaint is most like the one about the program of the gallery.)  --right changes only the right
programs.  So this says what the random programs are worth.

PATINA is the binary (default: target/release/patina of this checkout); JOBS runs at a time
(default 4).  See docs/TYPED_LIBRARY.md, chapter 17."""
import concurrent.futures, json, os, re, subprocess, sys, tempfile
from programs import here, nodes, root, scheme
from refusals import copy_of_the_library, library

def entries():
    """The file gallery.txt: "# name", what the weakened checker believes, then patches ("in FILE",
    lines that start with "- " (as it is) and "+ " (weakened)), and the program: its forms; or a
    whole program that begins with an import; or several files, each after a line "== NAME", of
    which the last is the program."""
    for block in re.split(r'(?m)^# ', (here / 'gallery.txt').read_text())[1:]:
        lines = block.split('\n')
        about, patches, program = [], [], []
        for line in lines[1:]:
            if line.startswith('in '): patches.append([line[3:].strip(), [], []])
            elif patches and not program and line.startswith('- '): patches[-1][1].append(line[2:])
            elif patches and not program and line.startswith('+ '): patches[-1][2].append(line[2:])
            elif patches: program.append(line)
            else: about.append(line)
        yield lines[0].strip(), ' '.join(' '.join(about).split()), patches, '\n'.join(program).strip()

FORMS = """(import (scheme base) (scheme write) (scheme eval) (patina typed check))
(define forms '(%s))
(define env (environment '(scheme base) '(scheme char) '(scheme cxr) '(scheme inexact) '(scheme write)
                         '(scheme lazy) '(scheme case-lambda) '(patina typed words)))
(define ok? (check-forms forms))
(display (if ok? "ACCEPTED " "REFUSED "))
(display (guard (e (#t "CRASHES")) (eval (cons 'let (cons '() forms)) env) "RUNS"))
"""
FILES = """(import (scheme base) (scheme write) (patina typed files))
(display (if (check-file "%s") "ACCEPTED " "REFUSED "))
"""

def run(library, program):
    """What the checker says to it, and what it does when it is run without a checker."""
    if program.startswith('== '):
        files = re.split(r'(?m)^== (.*)\n', program)[1:]
        with tempfile.TemporaryDirectory() as d:
            for name, text in zip(files[::2], files[1::2]):
                os.makedirs(os.path.dirname(os.path.join(d, name)), exist_ok=True)
                with open(os.path.join(d, name), 'w') as f: f.write(text)
            said, _ = scheme(FILES % files[-2], library, folder=d)
            alone, status = scheme(files[-1].replace('(patina typed)', '(patina typed notation)'), library, folder=d,
                                   options=('-I', d))
        return said + ('CRASHES' if status != 0 else 'RUNS')
    if not program.startswith('(import'): return scheme(FORMS % program, library)[0]
    said, status = scheme(program, library)
    refused = 'typed: ' in said         # by the checker, or by a guard
    alone, unchecked = scheme(program.replace('(patina typed)', '(patina typed notation)'), library)
    crashes = unchecked != 0 if refused else status != 0
    return said + ('REFUSED ' if refused else 'ACCEPTED ') + ('CRASHES' if crashes else 'RUNS')

def weakened(patches, folder):
    """A copy of the library with these changes, or None and what does not fit."""
    changes = []
    for file, old, new in patches:
        text, old, new = (library / 'patina/typed' / file).read_text(), '\n'.join(old), '\n'.join(new)
        # line breaks do not count
        places = list(re.finditer(r'\s+'.join(re.escape(w) for w in old.split()), text))
        if len(places) != 1: return None, f'to change, {len(places)} times in {file}: {old[:80]}'
        changes.append((file, places[0].start(), places[0].end(), new))
    return copy_of_the_library(folder, changes), None

def examine(entry):
    name, about, patches, program = entry
    with tempfile.TemporaryDirectory() as d:
        weak_library, misfit = weakened(patches, d)
        if misfit: return name, about, [misfit], ''
        true, weak = run(library, program), run(weak_library, program)
    wrong = []
    # some go wrong only behind a guard, and without the checker there is none
    if 'REFUSED ' + ('' if '(export ' in program else 'CRASHES') not in true: wrong.append('the checker as it is: ' + true.strip()[-400:])
    if 'ACCEPTED CRASHES' not in weak: wrong.append('the weakened checker: ' + weak.strip()[-600:])
    return name, about, wrong, true

def random_programs(*options):
    command = [sys.executable, '-B', str(here / 'random-programs.py'), *options]
    done = subprocess.run(command, capture_output=True, text=True)
    return done.stdout + done.stderr

def hunt(entry):
    """How many of the programs that are kept this weakened checker accepts, or what is wrong."""
    with tempfile.TemporaryDirectory() as d:
        weak_library, misfit = weakened(entry[2], d)
        if misfit: return entry[0], misfit, None
        # This is asked in the same way about its own program first, and that has to get through.
        if not entry[3].startswith('=='):
            own, kind, text = os.path.join(d, 'own'), 'program', f'({entry[3]})'
            if entry[3].startswith('(import'):
                kind, text = 'border', json.dumps([entry[3][start:end] for start, end, _ in nodes(entry[3])])
            with open(own, 'w') as f: json.dump([['', 0, kind, text, '']], f)
            said = random_programs('0', f'--ask={own}', f'--library={weak_library}')
            if ' and 1 of the first' not in said: return entry[0], 'its own program is not found: ' + said[-400:], None
        said = random_programs('0', f'--ask={kept}', f'--library={weak_library}', '--about=' + run(library, entry[3]))
    through = re.search(r'(\d+) programs were asked about, and (\d+) of the first ones got through', said)
    if not through: return entry[0], said[-400:], None
    return entry[0], f'{through[2]} of {through[1]} programs' + ''.join(said.split('\n')[1:2]), int(through[2])

names = [a for a in sys.argv[1:] if not a.startswith('--')]
seconds = [a[9:] for a in sys.argv[1:] if a.startswith('--random=')]
right = [a for a in sys.argv[1:] if a == '--right']
chosen = [e for e in entries() if not names or e[0] in names]
unknown = set(names) - {e[0] for e in chosen}
if unknown: sys.exit('not in gallery.txt: ' + ', '.join(sorted(unknown)))
if seconds:
    folder = tempfile.TemporaryDirectory()
    kept, all_kept = os.path.join(folder.name, 'kept'), []
    for part, *options in (.3, *right), (.15, '--planted'), (.3, '--small'), (.25, '--borders'):
        said = random_programs(str(float(seconds[0]) * part), '--seed=7', f'--jobs={os.environ.get("JOBS", 4)}',
                               f'--keep={kept}', *options)
        print(f'the checker as it is: {said}', flush=True)
        if not re.search(r'(?m)^ *0 failed', said): sys.exit('so this says nothing about the others')
        with open(kept) as f: all_kept += json.load(f)
    with open(kept, 'w') as f: json.dump(all_kept, f)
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
