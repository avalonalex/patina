"""JK1: how dear compiled code is against what the study assumed. Not to be run before D2 is settled.
usage: jk1.py mac OUT          cycles of fib, tak and the loop that reads its procedure from a box, over 11, 10 and 9.5
       jk1.py x64 OUT MODEL    the probe's time over the C model's (model.jsonl), divided by 1.6"""
import collections,glob,json,math,statistics as st,sys
what,out=sys.argv[1:3]; k=1 if what=='mac' else 2; D=collections.defaultdict(list)
for f in glob.glob(out+'/*.jsonl'):
    for l in open(f):
        d=json.loads(l)
        if d.get('form')=='design' and d['kernel'] in ('fib','tak','loop'): D[d['cranelift'],d['kernel']]+=[r[k] for r in d['rounds']]
if what=='mac': base=dict(fib=11,tak=10,loop=9.5)
else:
    M=collections.defaultdict(list)
    for l in open(sys.argv[3]):
        d=json.loads(l)
        if d['model']=='wt': M[d['kernel']].append(d['ns'])
    base={n:1.6*st.median(v) for n,v in M.items()}
for v in sorted({a for a,_ in D}):
    for name,stat in (('median',st.median),('mean',st.mean)):
        x={n:stat(D[v,n]) for n in base}; r={n:x[n]/base[n] for n in base}
        print(v,name,' '.join(f'{n} {x[n]:.2f} ({r[n]:.2f})' for n in base),'how dear: %.3f'%math.exp(sum(map(math.log,r.values()))/3))
