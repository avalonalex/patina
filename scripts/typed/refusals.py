"""refusals.py [--quick]: every place where the checker of (patina typed) refuses something, and what
happens without it.

refusals.txt says of each place what shows that it is needed.  With --quick this only looks whether
the list is complete, and names no entry of gallery.txt that is gone.  Otherwise it takes out one
place after the other, and gives the weakened checker the programs of the tests that came there: is
one of them accepted now, and does it fail when it runs?  Then the place needs no other reason, and
the list has to say `test`.  This takes some minutes.  JOBS and PATINA are as in gallery.py."""
import collections, concurrent.futures, os, pathlib, re, shutil, sys, tempfile
from programs import here, nodes, programs, replaced, root, scheme

library = root / 'lib'
REFUSING = {'wrong', 'complain', 'mismatch', 'refuse', 'complain-about'}

Place = collections.namedtuple('Place', 'key file start end ways')

def places():
    """All of them.  The key is the file and the first words that are said there.  ways: what to
    change so that nothing is refused there, each a list of (start, end, new)."""
    found, seen = [], collections.Counter()
    for file in sorted((library / 'patina/typed').glob('*.s*')):
        if file.stem == 'arithmetic': continue          # it says no to nobody
        text = file.read_text()
        word = lambda n: text[n[0]:n[1]]
        head = lambda n: word(n[2][0]) if n[2] else ''
        def look(n, above):
            if n[2] is None: return
            h = head(n)
            if h == 'define' and len(n[2]) > 1 and head(n[2][1]) in REFUSING: 
                for part in n[2][2:]: look(part, above + [n])
                return
            if h in REFUSING and not (above and head(above[-1]) in ('let', 'let*') ) and not in_bindings(n, above):
                says = re.search(r'"((?:[^"\\]|\\.)*)"', word(n), re.S)
                about = ' '.join((says[1] if says else word(n)).split())[:60]
                key = '%s: %s' % (file.name, about)
                seen[key] += 1
                if seen[key] > 1: key += ' #%d' % seen[key]
                found.append(Place(key, file.name, n[0], n[1], ways(n, above)))
            for part in n[2]: look(part, above + [n])
        def in_bindings(n, above):              # (wrong (find? ...)) in a let is no call
            return len(above) > 1 and head(above[-2]) in ('let', 'let*') and above[-2][2][1] is above[-1]
        def ways(n, above):
            """The nearest question on the way up gets the other answer."""
            out, inner = [], n
            for up in reversed(above):
                h, parts = head(up), up[2]
                if h == 'if' and inner is not parts[1]:
                    out.append([(*parts[1][:2], '#f' if inner is parts[2] else '#t')])
                    break
                if h in ('or', 'and') and inner is not parts[1]:
                    out.append([(*inner[:2], '#t')])
                    break
                clause = parts and any(up is c for a in above if head(a) == 'cond' for c in a[2][1:])
                if clause and inner is not parts[0]:
                    if word(parts[0]) != 'else': out.append([(*parts[0][:2], '#f')])
                    break
                if h == 'define': break
                inner = up
            # or it says nothing, and something else is the value
            for value in ('#t', '#f', "'any", "(value 'any)", "'()"): out.append([(n[0], n[1], value)])
            return out
        for n in nodes(text): look(n, [])
    return found

def copy_of_the_library(folder, changes):
    """The library with [(file, start, end, new)] put in, and nothing else of patina/."""
    new = pathlib.Path(folder) / 'lib'
    new.mkdir(parents=True)
    for part in library.iterdir():
        if part.name != 'patina': (new / part.name).symlink_to(part)
    (new / 'patina').mkdir()
    for part in (library / 'patina').iterdir():
        if part.name != 'typed': (new / 'patina' / part.name).symlink_to(part)
    shutil.copytree(library / 'patina/typed', new / 'patina/typed')
    by_file = collections.defaultdict(list)
    for file, *change in changes: by_file[file].append(tuple(change))
    for file, some in by_file.items():
        p = new / 'patina/typed' / file
        p.write_text(replaced(p.read_text(), some))
    return new

HEAD = """(import (scheme base) (scheme write) (patina typed check)%s)
(define (try n forms)
  (define yes? (parameterize ((current-output-port (open-output-string))) (check-forms forms)))
  (write (list n yes? %s)) (newline))
"""

def answers(new, some, noting=False, seconds=60):
    """{number: (accepted?, [places that were reached])} for [(number, text)]."""
    text = HEAD % (' (patina typed noting)', '(noted!)') if noting else HEAD % ('', "'()")
    todo, out, lost = list(some), {}, 0
    while todo and lost < 3:           # without a limit against endless work it may never end
        said, _ = scheme(text + '\n'.join("(try %d '(%s\n))" % (n, t) for n, t in todo), new, seconds)
        got = {int(n): (yes == 't', [int(x) for x in l.split()])
               for n, yes, l in re.findall(r'^\((\d+) #([tf]) \(([\d ]*)\)\)$', said, re.M)}
        out.update(got)
        todo = [(n, t) for n, t in todo if n not in out]
        if todo: todo, lost = todo[1:], lost + 1
    return out

RUN = """(import (scheme base) (scheme write) (scheme eval) (patina typed words))
(define env (environment '(scheme base) '(scheme char) '(scheme cxr) '(scheme lazy) '(scheme inexact)
                         '(scheme case-lambda) '(scheme write) '(patina typed words)))
(define result (guard (e (#t (display "@FAILS ") (if (error-object? e) (display (error-object-message e))) "")) (eval '(let () %s
) env) "@RUNS"))
(display result)
"""

def runs(program):
    """'runs', 'fails', or 'does not end', without a checker."""
    said, status = scheme(RUN % program, seconds=3)
    return 'does not end' if status is None else 'runs' if '@RUNS' in said else 'fails'

def noted(all_places, corpus):
    """{number of a place: [numbers of the programs that come there]}"""
    with tempfile.TemporaryDirectory() as d:
        changes = []
        for i, p in enumerate(all_places):
            changes += [(p.file, p.start, p.start, '(begin (note! %d) ' % i), (p.file, p.end, p.end, ')')]
        new = copy_of_the_library(d, changes)
        (new / 'patina/typed/noting.sld').write_text("""(define-library (patina typed noting)
  (import (scheme base)) (export note! noted!)
  (begin (define notes '())
         (define (note! n) (if (not (memv n notes)) (set! notes (cons n notes))))
         (define (noted!) (let ((l notes)) (set! notes '()) l))))""")
        for file in (new / 'patina/typed').glob('*.sld'):
            if file.name == 'noting.sld': continue
            text = file.read_text()
            file.write_text(re.sub(r'\n  \(import ', '\n  (import (patina typed noting) ', text, count=1))
        there = collections.defaultdict(list)
        parts = [list(enumerate(corpus))[i::8] for i in range(8)]
        with concurrent.futures.ThreadPoolExecutor(int(os.environ.get('JOBS', 4))) as pool:
            for got in pool.map(lambda part: answers(new, [(n, c[2]) for n, c in part], True), parts):
                for n, (_, l) in got.items():
                    for i in l: there[i].append(n)
        return there

def witness(place, some, corpus):
    """A program that is accepted without this place, and fails: (way, number, how it runs), or what
    comes nearest to it."""
    best = None
    for w, way in enumerate(place.ways):
        with tempfile.TemporaryDirectory() as d:
            new = copy_of_the_library(d, [(place.file, *change) for change in way])
            got = answers(new, [(n, corpus[n][2]) for n in some], seconds=8)
        for n in some:
            if not got.get(n, (False,))[0]: continue
            how = runs(corpus[n][2])
            if how == 'fails': return w, n, how
            best = best or (w, n, how)
    return best

def reasons():
    """{key: reason} as in refusals.txt"""
    text = (here / 'refusals.txt').read_text().split('\n\n', 2)[2]
    lines = text.rstrip('\n').split('\n')
    return dict(zip(lines[::2], (l.strip() for l in lines[1::2])))

def complaints(all_places):
    """What is wrong with the list."""
    said, there = reasons(), {p.key.rstrip() for p in all_places}
    entries = set(re.findall(r'(?m)^# (.*)', (here / 'gallery.txt').read_text()))
    for key in sorted(there - set(said)): yield 'refusals.txt does not have ' + key
    for key in sorted(set(said) - there): yield 'refusals.txt has a place that is gone: ' + key
    for key, why in said.items():
        word, _, name = why.partition(' ')
        if word not in ('test', 'gallery', 'systems', 'form', 'limit', 'twice', 'unknown', 'careful') \
           or (word == 'gallery') != bool(name): yield 'refusals.txt: %s: what is "%s"?' % (key, why)
        if name and name not in entries: yield 'refusals.txt: gallery.txt has no ' + name

if __name__ == '__main__':
    wrong = list(complaints(places()))
    for w in wrong: print(w)
    if wrong or '--quick' in sys.argv:
        print(len(places()), 'places,', len(wrong), 'complaints')
        sys.exit(bool(wrong))
    said = reasons()
    corpus = list(programs(('bad', 'refused', 'says', 'strict')))
    all_places = places()
    print(len(all_places), 'places,', len(corpus), 'programs', flush=True)
    there = noted(all_places, corpus)
    print(sum(bool(there[i]) for i in range(len(all_places))), 'are reached', flush=True)
    order = {'bad': 0, 'refused': 1, 'says': 1, 'strict': 2}
    def one(i):
        some = sorted(there[i], key=lambda n: (order[corpus[n][0]], len(corpus[n][2])))[:80]
        return all_places[i], len(there[i]), witness(all_places[i], some, corpus) if some else None
    count = collections.Counter()
    with concurrent.futures.ThreadPoolExecutor(int(os.environ.get('JOBS', 4))) as pool:
        for place, n, found in pool.map(one, range(len(all_places))):
            how = 'not reached' if not n else 'refused anyway' if not found else found[2]
            count[how] += 1
            print('%-14s %3d %s%s' % (how, n, place.key, '   <- way %d, %s' % (found[0], corpus[found[1]][1]) if found else ''), flush=True)
            if (how == 'fails') != (said[place.key.rstrip()] == 'test') and not (
                    how == 'fails' and said[place.key.rstrip()].startswith('gallery ')):
                count['WRONG'] += 1
                print('WRONG: refusals.txt says of it:', said[place.key.rstrip()], flush=True)
    print(dict(count))
    sys.exit(count['WRONG'] > 0)
