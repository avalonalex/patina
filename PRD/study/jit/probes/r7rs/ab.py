"""A/B of two binaries over the R7RS programs: cycles and instructions per iteration, B over A, process start subtracted.
PATINA_LIBRARY_PATH must name a lib/ both binaries can use.
usage: WORK=<directory> ab.py OUT.json THREADS BIN_A BIN_B bench,... [VAR=1,... [VAR=1,...]]
The first variables are set for both, the second for B alone; a binary without the prototype ignores them."""
import sys,os,json,math,re
from concurrent.futures import ThreadPoolExecutor
import headroom as H
out,th,BINS,bs=sys.argv[1],int(sys.argv[2]),sys.argv[3:5],sys.argv[5].split(',')
for b in bs: H.build(b)
V=[[v for v in a.split(',') if v] for a in sys.argv[6:8]]+[[],[]]; SET=[V[0],V[0]+V[1]]
SECS=float(os.environ.get('SECONDS_PER_RUN','0.25')); REPEAT=int(os.environ.get('REPEAT','3'))
def go(b,n,k,limit=30):
    p=H.timed(['/usr/bin/env']+SET[k]+[BINS[k],f'{H.W}/{b}.r7.scm'],H.text(b,n),limit)
    if p is None: return None
    m=re.search(r'Elapsed time: ([\d.e+-]+)',p.stdout_text)
    if 'ERROR' in p.stdout_text or not m: return None
    g=lambda pat:int(re.search(r'(\d+)\s+'+pat,p.stderr_text).group(1))
    return float(m.group(1)),g('instructions retired'),g('cycles elapsed')
def job(b):
    r=go(b,1,0)
    if not r: return b,None
    n=max(3,min(100000,math.ceil(SECS/max(r[0],2e-6))))
    if n>40:
        r2=go(b,n//10,0)
        if r2: n=max(3,min(400000,math.ceil(SECS/(r2[0]/(n//10)))))
    lo={o:[go(b,1,o) for _ in range(2)] for o in (0,1)}; hi={0:[],1:[]}
    for _ in range(REPEAT):
        for o in (0,1): hi[o].append(go(b,n,o))
    if any(None in x for x in (*lo.values(),*hi.values())): return b,None
    return b,{o:[(min(x[k] for x in hi[o])-min(x[k] for x in lo[o]))/(n-1) for k in (0,1,2)] for o in (0,1)}
R={}
with ThreadPoolExecutor(th) as ex:
    for b,r in ex.map(job,bs):
        R[b]=r; print(f'{b:10s}','failed' if not r else f'instr {r[1][1]/r[0][1]:5.2f}  cycles {r[1][2]/r[0][2]:5.2f}',flush=True)
json.dump(R,open(out,'w'))
ok=[r for r in R.values() if r and all(r[o][k]>0 for o in (0,1) for k in (1,2))]
for k,nm in ((1,'instr'),(2,'cycles')): print(nm,'geomean',round(math.exp(sum(math.log(r[1][k]/r[0][k]) for r in ok)/len(ok)),3),'of',len(ok))
