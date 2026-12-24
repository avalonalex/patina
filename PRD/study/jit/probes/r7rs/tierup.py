"""What a compile cost and an entry threshold do to a run of a given length. A computation, not a measurement: per-body
counts (bodies.py) x the assumed cost per bytecode of predict.py, plus the measured time outside the interpreter, plus
the compile cost of each body that reaches the threshold. Compilation stops the program, except in the rows for a second
thread, where one spare core compiles in the order the bodies reach the threshold and the program runs on meanwhile.
usage: tierup.py HEADROOM.json,... PROFILE.txt,... BODIES.json,..."""
import sys,json,re,math
sys.argv,A=[sys.argv[0]]+['']*4,sys.argv
FLAT={'move/const':3,'global':4,'closure/cell':4,'make-closure':14,'jump':3,'test+branch':4,'call':14,'tail-call':10,'return':7,'inline arith':4,'inline pair/pred':4.5,'inline vector':5,'primitive call':12,'other':14}
T1={'move/const':.3,'global':1,'closure/cell':1.2,'make-closure':8,'jump':.3,'test+branch':.7,'call':4,'tail-call':2.5,'return':2,'inline arith':.8,'inline pair/pred':1.5,'inline vector':2,'primitive call':6,'other':10}
WT={a:b+(0 if a in ('jump','tail-call','return') else .25) for a,b in T1.items()}   # write-through and DEAR: as in predict.py
DEAR=dict(WT,**{'call':5.5,'return':3,'inline arith':1.1,'primitive call':14})
GHZ=4.0
hall={k:v for f in A[1].split(',') for k,v in json.load(open(f)).items()}
prof={m.group(1):eval(m.group(2)) for f in A[2].split(',') for m in map(re.compile(r'(\S+)\s+(\{.*\})').match,open(f)) if m}
bod={k:v for f in A[3].split(',') for k,v in json.load(open(f)).items() if v}
P={}
for b,r in bod.items():
    h=hall.get(b,{}).get('patina') or {}
    if b not in prof or not h.get('cycles'): continue
    n=r['iterations']; tot=sum(r['cls'].values()); w=lambda C: sum(v*C[k] for k,v in r['cls'].items())/tot
    P[b]=dict(out=h['cycles']*(1-prof[b]['interp']/100),ci=w(FLAT),cc=w(T1),wt=w(WT),dear=w(DEAR),tot=tot/n,bodies=[(l,e/n,x/n) for l,e,x in r['bodies']])
g=lambda xs: math.exp(sum(map(math.log,xs))/len(xs))
def run(p,secs,us,policy,cost=1):
    """Speed over the compact interpreter for a run that takes it `secs` seconds."""
    flat=p['out']+p['tot']*p['ci']; m=secs*GHZ*1e9/flat; t=m*p['out']; K=us*GHZ*1e3; cc=p['cc']*cost; cold=p['tot']-sum(x for _,_,x in p['bodies'])
    t+=m*max(0,cold)*p['ci']; comp=0
    for l,e,x in p['bodies']:
        E,N=m*e,m*x; T=policy(l,x/max(e,1e-9),p['ci']-cc,K)
        if E<=T: t+=N*p['ci']
        else: f=T/E; t+=N*(f*p['ci']+(1-f)*cc)+l*K; comp+=l*K
    return m*flat/t, comp/(GHZ*1e9)*1e3
def behind(p,secs,us,policy,cost=1):
    """The same with a compile thread: work done is a fraction f of the run, spread evenly over it."""
    flat=p['out']+p['tot']*p['ci']; m=secs*GHZ*1e9/flat; K=us*GHZ*1e3; cc=p['cc']*cost
    hot=[]
    for l,e,x in p['bodies']:
        T=policy(l,x/max(e,1e-9),p['ci']-cc,K)
        if m*e>T: hot.append((T/(m*e),l*K,m*x*(p['ci']-cc)))
    hot.sort(); rate=m*flat; t=f=free=0.0; done=[]; i=0; comp=0
    while f<1-1e-9:
        ends=[d[0] for d in done if d[0]>t]; nxt=hot[i][0] if i<len(hot) else 1.0
        to=min([t+(nxt-f)*rate]+ends)                       # next: a body reaches its threshold, or one is compiled
        f+=(to-t)/rate if rate else 0; t=to
        for d in [d for d in done if d[0]<=t and not d[2]]: rate-=d[1]; d[2]=True
        if i<len(hot) and f>=hot[i][0]-1e-9:
            free=max(free,t)+hot[i][1]; comp+=hot[i][1]; done.append([free,hot[i][2],False]); i+=1
    return m*flat/t, comp/(GHZ*1e9)*1e3
fixed=lambda T: lambda l,per,save,K: T
even=lambda l,per,save,K: l*K/(per*save)          # entries whose saving repays the compile: wait that long, then compile
free=lambda l,per,save,K: 0
LEN=(.03,.1,.3,1,10)
print(len(P),'programs:',' '.join(sorted(P)))
print('geometric mean of speed over the compact interpreter (worst program), by the time the run takes there; last: ms spent compiling in the 1 s run, median and largest')
def row(name,us,cost,pol,run=run):
    R=[[run(p,s,us,pol,cost) for p in P.values()] for s in LEN]
    print(f'{name:44s}'+'  '.join(f'{g([x[0] for x in r]):4.2f} ({min(x[0] for x in r):4.2f})' for r in R)+f'   {sorted(x[1] for x in R[3])[len(R[3])//2]:.1f}, {max(x[1] for x in R[3]):.0f}')
print(' '*44+'  '.join(f'{s:>9} s' for s in LEN))
row('compiling free',0,1,free)
for us in (10,25,50):
    for name,pol in [('at 1,000 entries',fixed(1000)),('at 10,000',fixed(10000)),('at 100,000',fixed(100000)),('at break-even',even)]: row(f'{us} us a bytecode, {name}',us,1,pol)
for us in (25,50):
    for T in (100,1000,10000): row(f'{us} us, second thread, at {T:,} entries',us,1,fixed(T),behind)
    row(f'{us} us, second thread, at break-even',us,1,even,behind)
row('0.3 us, code 1.18x slower, at break-even',.3,1.18,even)
row('0.3 us, code 1.5x slower, at break-even',.3,1.5,even)
row('25 us, code 2x dearer, at break-even',25,2,even)
row('0.3 us, code 2x1.18x dearer, at break-even',.3,2.36,even)
for us in (25,.3):
    be=sorted(even(l,x/e,p['ci']-p['cc'],us*GHZ*1e3) for p in P.values() for l,e,x in p['bodies'] if x>.01*p['tot'])
    print(f'break-even entries at {us} us, {len(be)} bodies with over 1% of their program\'s bytecodes: quartiles',[round(be[int(len(be)*q)]) for q in (.25,.5,.75)])
print('cycles saved per bytecode, median',round(sorted(p['ci']-p['cc'] for p in P.values())[len(P)//2],1))
KERNELS=('fib','tak','takl','ntakl','sum')
size=lambda l,per,save,K: 6000*l                 # a threshold known in advance: 6,000 entries for each bytecode of the body
for nm,k in (('write-through','wt'),('write-through, the dearer costs of design/proposal-cautious.md','dear'),('write-through, twice as dear','wt2')):
    for p in P.values(): p['cc']=p['wt']*2 if k=='wt2' else p[k]
    print(); print(nm)
    row('compiling free',0,1,free)
    row('25 us, at break-even',25,1,even)
    row('25 us, at 6,000 entries a bytecode',25,1,size)
    row('25 us, second thread, at 1,000 entries',25,1,fixed(1000),behind)
    for t,f in (('25 us, at break-even',lambda p,x: run(p,x,25,even)),('25 us, second thread',lambda p,x: behind(p,x,25,fixed(1000)))):
        R=[[(f(p,x)[0],b) for b,p in P.items()] for x in LEN]
        print(f'  {t}: without the call kernels',[round(g([v for v,b in r if b not in KERNELS]),2) for r in R],' programs under 1.2, 1.5 at 1 s:',sum(v<1.2 for v,b in R[3]),sum(v<1.5 for v,b in R[3]),'of',len(P))
