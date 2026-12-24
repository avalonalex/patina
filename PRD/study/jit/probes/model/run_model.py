"""Instructions and cycles per call of model.c's variants, and of interp.rs. macOS only (/usr/bin/time -l).
Build first, outside the repository:  clang -O2 -o $WORK/model model.c;  clang -O2 -DFLOOR -o $WORK/model-floor model.c;
clang -O2 -DONELOAD -o $WORK/model-oneload model.c;
rustc -O -o $WORK/interp interp.rs;  rustc -O -o $WORK/interp_enum interp_enum.rs
usage: WORK=<directory> run_model.py [KERNEL/VARIANT,...]     (a variant ending in +floor or +oneload runs that build,
and enum-same, enum-next and enum-wide are interp_enum.rs's three layouts)"""
import subprocess,re,os,sys
BIN=os.environ['WORK']
from concurrent.futures import ThreadPoolExecutor
def run(k,v,n,reps):
    p=subprocess.run(['/usr/bin/time','-l']+([BIN+'/interp',k] if v=='rust' else [BIN+'/interp_enum',v[5:],k] if v.startswith('enum-') else [BIN+'/model'+('-'+v.split('+')[1] if '+' in v else ''),k,v.split('+')[0]])+[str(n),str(reps)],capture_output=True,text=True)
    g=lambda pat:int(re.search(r'(\d+)\s+'+pat,p.stderr).group(1))
    return g('instructions retired'),g('cycles elapsed')
def fibcalls(n):
    a,b=0,1
    for _ in range(n+1): a,b=b,a+b
    return 2*a-1
E=['enum-same','enum-next','enum-wide']
W=[('fib',27,20,fibcalls(27),E+['rust','interp','interpnf','t0','t0nf','t1fill','t1fillv','wt','t1','t1+oneload','t1+floor','t1k','t1k+floor','nat','natk','ideal']),
   ('tak',18,200,63609,E+['rust','interp','interpnf','t1fill','t1fillv','wt','t1','t1+oneload','t1+floor','t1k','t1k+floor','nat','natk','ideal']),
   ('loop',1000000,40,1000000,E+['rust','interp','t0','wt','wtk','t1','t1k']),('rev',2000,10000,2000,['interp','t1']),('memb',2000,10000,2000,['interp','t1'])]
def one(a):
    k,n,reps,unit,v=a
    lo=[run(k,v,n,reps//5) for _ in range(4)]; hi=[run(k,v,n,reps) for _ in range(4)]
    d=(reps-reps//5)*unit
    return k,v,(min(x[0] for x in hi)-min(x[0] for x in lo))/d,(min(x[1] for x in hi)-min(x[1] for x in lo))/d
only=sys.argv[1].split(',') if len(sys.argv)>1 else None
with ThreadPoolExecutor(3) as ex:
    for k,v,i,c in ex.map(one,[(k,n,r,u,v) for k,n,r,u,vs in W for v in vs if not only or f'{k}/{v}' in only]): print(f'{k:5s} {v:9s} instr {i:7.1f}  cycles {c:6.2f}',flush=True)
