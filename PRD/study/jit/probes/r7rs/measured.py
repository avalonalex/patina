"""The compiled tier over an interpreter that was measured, not modelled: the prototype loop of patches/fast-loop.patch.
Per program: cycles of one iteration and the share of samples outside the dispatch loop, both measured there, and the
bytecodes it executes (bodies.py). A compiled bytecode costs what predict.py assumes. The recommended design: every
result stored at once, a body compiled after 3,000 entries for each of its bytecodes (RULE), 25 us a bytecode, on the
program's own thread, runs of 1 s. A computation, not a measurement.
usage: measured.py HEADROOM.json,... PROFILE.txt,... BODIES.json,... LOOP_AB.json,... LOOP_PROFILE.json [TODAY_AB.json,...]
LOOP_AB.json comes from ab.py: the build with `let` in place and no new loop (0) against the loop (1). TODAY_AB.json is
today's VM (0) against the loop (1). LOOP_PROFILE.json maps a program to its samples: {"in": n, "out": n}."""
import sys, os, io, json, contextlib
extra = sys.argv[4:]; sys.argv = sys.argv[:4]
path = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'tierup.py')
with contextlib.redirect_stdout(io.StringIO()): exec(compile(open(path).read(), path, 'exec'))
ab = {k: v for f in extra[0].split(',') for k, v in json.load(open(f)).items() if v}
prof2 = json.load(open(extra[1]))
over = {k: v['0'][2] / v['1'][2] for f in extra[2].split(',') for k, v in json.load(open(f)).items() if v} if len(extra) > 2 else {}
Q = {}; OLD = {}                                          # OLD: the same programs on the build without the new loop
for b, p in P.items():
    if b not in ab or b not in prof2: continue
    c = ab[b]['1'][2]; o = prof2[b]['out'] / sum(prof2[b].values()); calls = bod[b]['cls']['call'] / sum(bod[b]['cls'].values())
    Q[b] = dict(p, out=c * o, ci=c * (1 - o) / p['tot'], cyc=c, share=o, calls=calls)
    OLD[b] = dict(Q[b], ci=(ab[b]['0'][2] - c * o) / p['tot'], cyc=ab[b]['0'][2])
flat = lambda p: p['out'] + p['tot'] * p['ci']
RULE = 3000                                              # entries for each bytecode of a body, at 25 us; in proportion at other prices
size = lambda us: (lambda l, per, save, K: RULE * l * us / 25)
def gain(p, cost, outside=1, us=25, secs=1, pol=None, run=run):
    q = dict(p, out=p['out'] * outside, cc=cost); return run(q, secs * flat(q) / flat(p), us, pol or size(us))[0]
saves = lambda p, o: flat(p) / (flat(p) - (1 - o) * p['out'])            # the interpreter's own gain from faster runtime operations
def two(f, Q=Q): return tuple(g([f(p) for b, p in Q.items() if b not in s]) for s in ((), KERNELS))
pair = lambda f, Q=Q: ' / '.join(f'{x:.2f}' for x in two(f, Q))
COSTS = (('as assumed', lambda p: p['wt']), ('dearer calls', lambda p: p['dear']), ('twice as dear', lambda p: 2 * p['wt']))
ci = sorted(p['ci'] for p in Q.values()); sh = sorted(p['share'] for p in Q.values())
print(len(Q), 'programs; second figure of a pair: without the call kernels')
print(f'cycles a bytecode in the loop: median {ci[len(ci)//2]:.1f}, {ci[0]:.1f}..{ci[-1]:.1f}; share outside: median {sh[len(sh)//2]:.0%}, mean {sum(sh)/len(sh):.0%}')
if over: print(f'the loop over today\'s VM on these programs: {g([over[b] for b in Q]):.2f}; without it {g([over[b]*Q[b]["cyc"]/OLD[b]["cyc"] for b in Q]):.2f}')
print(f'compiled code that takes no time, and is free to make: {pair(lambda p: flat(p)/p["out"] if p["share"]>.02 else 50)}')
print('\ntime outside    compiled code     tier over the loop' + ('     over today' if over else ''))
for o in (1, .75, .5):
    for n, c in COSTS: print(f'  x{o:<4}         {n:16s}  {pair(lambda p: gain(p, c(p), o))}' + (f'        {g([over[b]*saves(p,o)*gain(p,c(p),o) for b, p in Q.items()]):.1f}' if over else ''))
print('the interpreter itself gains, with a quarter / half less time outside:', *(f'{g([saves(p, o) for p in Q.values()]):.2f}' for o in (.75, .5)))
print('\nover the build without the new loop')
for o in (1, .75):
    for n, c in COSTS[:2]: print(f'  x{o:<4}         {n:16s}  {pair(lambda p: gain(p, c(p), o), OLD)}' + (f'        {g([over[b]*Q[b]["cyc"]/p["cyc"]*saves(p,o)*gain(p,c(p),o) for b, p in OLD.items()]):.1f}' if over else ''))
print('\nnew windows filled: a call takes 4.6 or 8 cycles more')
for o in (1, .75): print(f'  x{o:<4}         ' + '   '.join(f'{n}, +{x}: {pair(lambda p: gain(p, c(p) + x * p["calls"], o))}' for n, c in COSTS[:2] for x in (4.6, 8)))
print('\nby the length of the run             ' + '  '.join(f'{s:>5} s' for s in LEN))
LINES = [(f'{n}, own thread', lambda p, s, c=c: gain(p, c(p), 1, 25, s)) for n, c in COSTS]
LINES += [(f'{n}, second thread', lambda p, s, c=c: gain(p, c(p), 1, 25, s, fixed(1000), behind)) for n, c in COSTS]
LINES += [(f'as assumed, own thread, {t}', lambda p, s, us=us, pol=pol: gain(p, p['wt'], 1, us, s, pol)) for t, us, pol in (('free', 0, free), ('at 1,000', 25, fixed(1000)), ('at break-even', 25, even), ('at 1,000 a bytecode', 25, lambda l, *_: 1000 * l), ('at 6,000 a bytecode', 25, lambda l, *_: 6000 * l), ('50 us', 50, None), ('50 us, at break-even', 50, even))]
LINES += [('as assumed, second thread, 50 us', lambda p, s: gain(p, p['wt'], 1, 50, s, fixed(1000), behind))]
LINES += [(f'{n}, templates', lambda p, s, c=c: gain(p, 1.18 * c(p), 1, .3, s, even)) for n, c in COSTS[:2]]
for n, f in LINES: print(f'  {n:34s} ' + '  '.join(f'{g([f(p, s) for p in Q.values()]):7.2f}' for s in LEN) + f'   worst at 0.03 s: {min((f(p, .03), b) for b, p in Q.items())[0]:.2f}')
print('\nevery compiled bytecode dearer than assumed, time outside as today | a quarter less')
for k in (1, 1.25, 1.5, 1.75, 2, 2.5, 3): print(f'  x{k:<5} ' + '  |  '.join(pair(lambda p: gain(p, k * p['wt'], o)) for o in (1, .75)))
print('\nhow dear before the mean falls under 1.5, or under 1.35 without the call kernels')
for o in (1, .75):
    for us in (25, 50, 100):
        def passes(k): a, b = two(lambda p: gain(p, k * p['wt'], o, us)); return a >= 1.5 and b >= 1.35
        lo, hi = .5, 8
        for _ in range(24): lo, hi = ((lo + hi) / 2, hi) if passes((lo + hi) / 2) else (lo, (lo + hi) / 2)
        print(f'  time outside x{o:<4} {us:>4} us a bytecode: x{lo:.2f}   (at x1: {pair(lambda p: gain(p, p["wt"], o, us))})')
be = sorted(even(l, x / e, p['ci'] - p['wt'], 25 * GHZ * 1e3) for p in Q.values() for l, e, x in p['bodies'] if x > .01 * p['tot'])
print(f'\nbreak-even entries at 25 us, quartiles: {[round(be[int(len(be)*q)]) for q in (.25,.5,.75)]}; the rule: {[round(RULE*l) for l in sorted(l for p in Q.values() for l, e, x in p["bodies"] if x > .01*p["tot"])[::max(1,len(be)//4)][1:4]]}')
ms = sorted(run(dict(p, cc=p['wt']), 1, 25, size(25))[1] for p in Q.values()); print(f'compiling in a run of 1 s: median {ms[len(ms)//2]:.1f} ms, most {ms[-1]:.0f} ms')
print('worst program at 1 s:', *min((round(gain(p, p['wt']), 2), b) for b, p in Q.items()), '  under 1.2 / 1.5:', *(sum(gain(p, p['wt']) < x for p in Q.values()) for x in (1.2, 1.5)), ' with dearer calls:', *(sum(gain(p, p['dear']) < x for p in Q.values()) for x in (1.2, 1.5)))
KINDS = ('prims', 'alloc', 'other', 'gc')                # the kinds of time outside, as today's profile divides it
split = {b: {k: p['share'] * prof[b][k] / (sum(prof[b][x] for x in KINDS) or 1) for k in KINDS} for b, p in Q.items()}
print('time outside the bytecode, mean share:', ', '.join(f'{k} {sum(x[k] for x in split.values())/len(split):.1%}' for k in KINDS), '; largest:', ', '.join(f'{b} {p["share"]:.0%}' for b, p in sorted(Q.items(), key=lambda x: -x[1]['share'])[:6]))
kern = [b for b in KERNELS if b in Q]; print('the call kernels', *kern, f'gain {g([gain(Q[b], Q[b]["wt"]) for b in kern]):.1f}, with dearer calls {g([gain(Q[b], Q[b]["dear"]) for b in kern]):.1f}')
print('\nprogram    loop c/bc  outside  tier over the loop' + ('   over today: loop, tier' if over else ''))
for b, p in sorted(Q.items()): print(f'{b:10s} {p["ci"]:8.1f} {p["share"]:8.0%} {gain(p, p["wt"]):12.2f}' + (f' {over[b]:16.1f} {over[b]*gain(p, p["wt"]):6.1f}' if over else ''))
