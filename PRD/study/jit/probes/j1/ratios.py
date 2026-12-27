"""The verdicts as ratios of medians: K6, K7 and K11. Prints no figure for a call kernel but a ratio.
usage: ratios.py OUT [--ns]"""
import random,json,statistics as st,sys,glob,collections,math
k=2 if '--ns' in sys.argv else 1; D=collections.defaultdict(list)
for f in sorted(glob.glob(sys.argv[1]+'/*.jsonl')):
    for l in open(f):
        d=json.loads(l)
        if 'rounds' in d: D[d['cranelift'],d['kernel'],d['form'],d['kib']].append([r[k] for r in d['rounds']])
def m(*a): return st.median(sum(D[a],[]))
random.seed(1)
def runs(a,b):  # 95% interval, processes drawn again
    n=len(D[a]); q=sorted((lambda s: st.median(sum((D[a][i] for i in s),[]))/st.median(sum((D[b][i] for i in s),[])))(random.choices(range(n),k=n)) for _ in range(400)); return '%.3f–%.3f'%(q[10],q[389])
def geo(x): return math.exp(sum(map(math.log,x))/len(x))
for v in sorted({x[0] for x in D}):
    print(f'== Cranelift {v}')
    for kib in (32,8192):
        if (v,'ema','track+known',kib) not in D: continue
        print(f' K6, buffer {kib} KiB'); g=[]
        for n in ('ema','mand','sum'):
            t,c,b,s=[m(v,n,f+'+known',kib) for f in ('track','boxc','box','self')]; g.append(min(c,b)/t)
            print(f'   {n:5} immediates carried {t:6.2f}  boxes carried {c:6.2f}  boxes {b:6.2f}  immediates {s:6.2f}   gain {g[-1]:.3f}  (over plain boxes {b/t:.2f})')
        print(f'   geometric mean of the gains {geo(g):.3f}')
    for what,a,b in (('K7: two loads over one','design','oneload'),('    the same tests on both sides','callee','oneload'),('K11: fragments over native calls','design','nat'),('    without the added costs','lean','nat+lean'),('    with the tests in the callee','callee','nat+callee'),('tests in the callee over in the caller','callee','design'),('windows filled','fill','design')):
        print(f' {what:36}'+'   '.join(f'{n} {m(v,n,a,32)/m(v,n,b,32):.3f} [{runs((v,n,a,32),(v,n,b,32))}]' for n in ('fib','tak')))
    print(' fragments over the platform\'s own convention: fib %.3f, without the added costs %.3f'%(m(v,'fib','design',32)/m(v,'fib','nathost',32),m(v,'fib','lean',32)/m(v,'fib','nathost+lean',32)))
    for n in ('sites64','sites1'): print(f' {n}: fragments {m(v,n,"design",0):.1f}, native {m(v,n,"nat",0):.1f}')
