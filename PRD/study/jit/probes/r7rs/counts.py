"""Dispatch statistics over the R7RS programs, from a binary built with patches/dispatch-counter.patch.
usage: PATINA=<counting binary> WORK=<directory> counts.py OUT.json "EXP_LET=1"|"" [bench,...]"""
import sys,os,json,math,subprocess,re
from concurrent.futures import ThreadPoolExecutor
import headroom as H
C=H.PATINA
extra=dict(v.split('=') for v in sys.argv[2].split(',')) if len(sys.argv)>2 and sys.argv[2] else {}
ALL=(sys.argv[3] if len(sys.argv)>3 else 'array1,browse,conform,cpstak,ctak,deriv,destruc,diviter,divrec,dynamic,fft,fib,fibfp,matrix,maze,mazefun,mbrot,nboyer,nucleic,parsing,peval,pnpoly,puzzle,quicksort,scheme,simplex,sumfp,takl,compiler').split(',')
def go(b,n,st):
    env=dict(H.ENV,**extra)
    if st: env['XSTATS']='1'
    p=subprocess.run([C,f'{H.W}/{b}.r7.scm'],input=H.text(b,n),capture_output=True,text=True,cwd=H.CWD,env=env,timeout=100,encoding='latin-1')
    t=float(re.search(r'Elapsed time: ([\d.e+-]+)',p.stdout).group(1))
    m=re.search(r'XSTATS (\{.*\})',p.stderr)
    return t,(json.loads(m.group(1).replace('(','[').replace(')',']')) if m else None)
def job(b):
    H.build(b)
    try:
        t,_=go(b,1,0); n=max(1,min(20000,math.ceil(0.12/max(t,1e-5)))) if t<0.12 else 1
        return b,n,go(b,n,1)[1]
    except Exception as e: return b,0,None
R={}
with ThreadPoolExecutor(6) as ex:
    for b,n,s in ex.map(job,ALL): R[b]=(n,s)
json.dump(R,open(sys.argv[1],'w'))
print(f"{'program':10s} {'Minstr':>7s} {'per call':>8s} {'run':>4s} {'c90':>9s} {'c99':>10s} {'>=1000 entries':>22s} {'mono%':>6s} {'miss%':>6s} {'fix%':>5s} {'flo%':>5s} {'mix%':>5s} regs")
for b,(n,s) in R.items():
    if not s: print(b,'failed'); continue
    T=s['total']; cc=max(1,s['closure_calls']); ar=max(1,s['fix']+s['flo']+s['oth'])
    print(f"{b:10s} {T/1e6:7.1f} {T/s['entries']:8.1f} {s['bodies_run']:4d} {str(s['c90']):>9s} {str(s['c99']):>10s} {str([s['t1000'][0],s['t1000'][1],round(s['t1000'][2],3)]):>22s} {100*s['mono_calls']/cc:6.1f} {100*s['site_miss']/cc:6.2f} {100*s['fix']/ar:5.1f} {100*s['flo']/ar:5.1f} {100*s['mixed']/ar:5.1f} {s['regs']}")
tot={}
for b,(n,s) in R.items():
    if s:
        for k,v in s['cls'].items(): tot.setdefault(k,[]).append(v/s['total'])
print({k:round(100*sum(v)/len(v),1) for k,v in tot.items()})
kinds=['let','cell','global','free variable','parameter','result','other']
print('share of executed closure calls by origin of the callee: calls, always the same callee, calls to the running procedure itself; last column calls of other things')
sh={k:[[],[],[]] for k in kinds}; nonc=[]
for b,(n,s) in R.items():
    if not s: continue
    f=s['from']; T=max(1,sum(f[k][0] for k in kinds)); nc=sum(f[k][3] for k in kinds)
    for k in kinds:
        for j in range(3): sh[k][j].append(f[k][j]/T)
    nonc.append(nc/(T+nc))
    print(f"{b:10s} "+'  '.join(f"{k} {100*f[k][0]/T:5.1f}" for k in kinds)+f"  | non-closures {100*nc/(T+nc):4.1f}")
print('mean      '+'  '.join(f"{k} {100*sum(sh[k][0])/len(nonc):5.1f} ({100*sum(sh[k][1])/len(nonc):.1f}, self {100*sum(sh[k][2])/len(nonc):.1f})" for k in kinds)+f"  | {100*sum(nonc)/len(nonc):4.1f}")
