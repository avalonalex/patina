"""K7: the design's two-load call over an entry one load away. The mean over random placements, since `fib` has two
speeds by where its code lands; the median beside it. usage: k7.py DIR [--ns]"""
import json,glob,statistics as st,collections,random,sys
k=2 if '--ns' in sys.argv else 1; D=collections.defaultdict(dict); random.seed(1)
for f in sorted(glob.glob(sys.argv[1]+'/*.jsonl')):
    for l in open(f):
        d=json.loads(l); D[d['cranelift'],d['kernel'],f][d['form']]=[r[k] for r in d['rounds']]
def trim(x): x=sorted(x); n=len(x)//100; return st.mean(x[n:len(x)-n])   # a round the system interrupted is no placement
for v,n in sorted({a[:2] for a in D}):
    X=[x for a,x in D.items() if a[:2]==(v,n)]
    for a,b in (('design','oneload'),('callee','oneload')):
        if a not in X[0]: continue
        r=lambda s,g: g(sum((x[a] for x in s),[]))/g(sum((x[b] for x in s),[])); q=sorted(r(random.choices(X,k=len(X)),trim) for _ in range(1000))
        print(f'{v} {n} {a:6} over {b}: mean {r(X,trim):.3f} ({q[25]:.3f}–{q[975]:.3f}), median {r(X,st.median):.3f}, fastest tenth {r(X,lambda x: sorted(x)[len(x)//10]):.3f}; {len(X)} processes')
