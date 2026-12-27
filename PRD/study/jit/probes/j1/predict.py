"""The plan's prediction (../r7rs/measured.py) at the prices this probe measured, and JK1's limits there.
Run in ../r7rs/inputs:  python3 -B ../../j1/predict.py"""
import sys, io, contextlib
sys.argv = ['../measured.py', 'hall.json', 'p1.txt,p2.txt,p3.txt', 'bod1.json,bod2.json', 'final-step3-S1.json,final-step3-S2.json',
            'prof-s3.json', 'today-step3-S1.json,today-step3-S2.json']
__file__ = '../measured.py'
with contextlib.redirect_stdout(io.StringIO()): exec(compile(open('../measured.py').read(), '../measured.py', 'exec'))
def limit(us, outside, mark=1.5, without=1.35):
    lo, hi = .5, 8
    for _ in range(24):
        m = (lo + hi) / 2; a, b = two(lambda p: gain(p, m * p['wt'], outside, us)); lo, hi = (m, hi) if a >= mark and b >= without else (lo, m)
    return lo
print(len(Q), 'programs, runs of 1 s: all / without the call kernels; time outside the bytecode as today | a quarter less (V4)')
for n, k, us in (('as the plan assumed', 1, 25), ('as measured on the Mac', .922, 6.1), ('the dearest price on a hosted machine', .945, 12.1), ('twice as dear as measured', 1.84, 6.1)):
    print(f'  {n:38} x{k:<5} {us:>4} us   ' + '  |  '.join(pair(lambda p: gain(p, k * p['wt'], o, us)) for o in (1, .75)))
print('how dear before D2 (b) is missed, V4 done:', {us: round(limit(us, .75), 2) for us in (25, 12.1, 8.6, 6.1)})
print('by the length of the run, as measured on the Mac:', {s: round(g([gain(p, .922 * p["wt"], 1, 6.1, s) for p in Q.values()]), 2) for s in LEN})
