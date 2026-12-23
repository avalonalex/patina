"""What the plan's figures rest on: the recommended design (every result stored at once, a body compiled after 6,000
entries for each of its bytecodes, 25 us a bytecode, on the program's own thread) in runs of 1 s, with faster runtime
operations, dearer compiled code and slower compiling. A computation on tierup.py's data, not a measurement.
usage: plan.py HEADROOM.json,... PROFILE.txt,... BODIES.json,..."""
import sys, os, io, contextlib
path = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'tierup.py')
with contextlib.redirect_stdout(io.StringIO()): exec(compile(open(path).read(), path, 'exec'))
TODAY = 2.66                                             # the compact interpreter over today's VM (predict.py)
flat = lambda p: p['out'] + p['tot'] * p['ci']           # cycles of one iteration in the compact interpreter
def gain(p, cost, outside=1, us=25, secs=1):
    """The tier over its own interpreter, for the work that takes the compact interpreter `secs` seconds."""
    q = dict(p, out=p['out'] * outside, cc=cost)
    return run(q, secs * flat(q) / flat(p), us, lambda l, per, save, K: 6000 * l * us / 25)[0]
def means(f): return tuple(g([f(p) for b, p in P.items() if b not in skip]) for skip in ((), KERNELS))
COSTS = (('the model, stores included', lambda p: p['wt']), ('dearer calls', lambda p: p['dear']), ('twice the model', lambda p: 2 * p['wt']))
print(len(P), 'programs; second figure of a pair: without the call kernels')
print('\ntime outside bytecode   interpreter over the compact one   tier over its interpreter   over today')
for o in (1, .75, .5):
    up = g([flat(p) / (flat(p) - (1 - o) * p['out']) for p in P.values()])
    for name, cost in COSTS:
        a, b = means(lambda p: gain(p, cost(p), o)); over = g([gain(p, cost(p), o) * flat(p) / (flat(p) - (1 - o) * p['out']) for p in P.values()])
        print(f'  x{o:<4}  {name:27s} {up:.2f}    {a:.2f} / {b:.2f}    {over * TODAY:.1f}')
print('\nevery compiled bytecode dearer by this factor: tier over its interpreter, time outside as today | a quarter less')
for c in (1, 1.1, 1.2, 1.3, 1.4, 1.5, 1.75, 2):
    print(f'  {c:<5}' + '   |   '.join('{:.2f} / {:.2f}'.format(*means(lambda p: gain(p, c * p['wt'], o))) for o in (1, .75)))
print('\ncompile cost, us a bytecode: tier at 0.1 s and 1 s, the model | dearer calls')
for us in (12.5, 25, 50, 100):
    print(f'  {us:<5}' + '   |   '.join(' '.join('{:.2f}'.format(means(lambda p: gain(p, cost(p), 1, us, s))[0]) for s in (.1, 1)) for _, cost in COSTS[:2]))
