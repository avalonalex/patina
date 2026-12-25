#!/usr/bin/env python3
"""mutants.py: wrong versions of real code, and what the checker says to each (mutants.txt).

PATINA is the binary (default: target/release/patina of this checkout); JOBS runs at a time (default 4)."""
import concurrent.futures, os, pathlib, re, subprocess, sys, tempfile

here = pathlib.Path(__file__).resolve().parent
root = here.parents[2]
patina = os.environ.get('PATINA', str(root / 'target/release/patina'))
env = dict(os.environ, PATINA_LIBRARY_PATH=str(root / 'lib'))

def entries():
    for block in re.split(r'(?m)^in ', (here / 'mutants.txt').read_text())[1:]:
        head, *lines = block.rstrip('\n').split('\n')
        library, file = head.split()
        part = lambda mark: '\n'.join(l[2:] for l in lines if l[:2] == mark or l + ' ' == mark)
        yield library, file, part('- '), part('+ '), part('= ')

def examine(entry):
    library, file, old, new, says = entry
    files = here / 'tests/files'
    with tempfile.TemporaryDirectory() as d:
        d, name = pathlib.Path(d), library + ('.sld' if (files / (library + '.sld')).exists() else '.scm')
        types = files / (library + '.types')
        texts = {types.name: types.read_text()} if types.exists() else {}
        def local(m): name = m.group(1); texts[name] = (root / 'lib' / name).read_text(); return '"' + name.replace('/', '-') + '"'
        texts[name] = re.sub(r'"(?:\.\./)+lib/([^"]*)"', local, (files / name).read_text())
        if old not in texts[file]: return entry, 'the text to change is not there', ''
        texts[file] = texts[file].replace(old, new, 1)
        for f, text in texts.items(): (d / f.replace('/', '-')).write_text(text)
        (d / 'check.scm').write_text('(import (scheme base) (patina typed))\n(check-file "%s/%s")\n' % (d, name))
        try: out = subprocess.run([patina, '-I', str(here / 'lib'), str(d / 'check.scm')], env=env, capture_output=True, text=True, timeout=60)
        except subprocess.TimeoutExpired: return entry, 'no answer in a minute', ''
    text = (out.stdout + out.stderr).replace(str(d) + '/', '')
    answer = 'refused' if ': refused, ' in text else 'accepted' if ': accepted' in text else 'nothing'
    return entry, '' if answer == says.split(':')[0] else 'the checker says ' + answer, text

if __name__ == '__main__':
    wrong = refused = 0
    with concurrent.futures.ThreadPoolExecutor(int(os.environ.get('JOBS', 4))) as pool:
        for (library, file, old, new, says), problem, text in pool.map(examine, entries()):
            wrong += bool(problem); refused += says == 'refused'
            short = lambda s: ' '.join(s.split())[:56]
            print('%-3s %-11s %s  ->  %s' % ('***' if problem else 'ok', library, short(old), short(new)))
            if problem: print('    ' + problem + '\n    ' + text.strip()[:600].replace('\n', '\n    '))
            elif '-v' in sys.argv: print('    ' + '\n    '.join(text.split('\n')[:3]))
    print(f'{refused} refused; {wrong} not as expected')
    sys.exit(1 if wrong else 0)
