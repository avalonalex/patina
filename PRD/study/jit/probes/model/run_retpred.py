"""Return prediction: a fragment's indirect return against native call and return (retpred.c).
Build first:  clang -O2 -o $WORK/retpred retpred.c     usage: WORK=<directory> run_retpred.py"""
import subprocess,re,os
def run(*a):
    p=subprocess.run(['/usr/bin/time','-l',os.environ['WORK']+'/retpred',*map(str,a)],capture_output=True,text=True)
    g=lambda pat:int(re.search(r'(\d+)\s+'+pat,p.stderr).group(1)); return g('cycles elapsed')
N=20000000
print('sites inner random   frag  nat  (cycles per call, loop included)')
for sites,inner,rnd in [(1,0,1),(8,0,1),(64,0,1),(1,4,1),(8,2,1),(8,4,1),(64,4,1),(8,8,1),(8,4,0)]:
    r=[]
    for k in('frag','nat'):
        r.append((min(run(k,sites,inner,N,rnd) for _ in range(3))-min(run(k,sites,inner,N//10,rnd) for _ in range(3)))/(N*0.9))
    print(f'{sites:5d} {inner:5d} {rnd:6d} {r[0]:6.2f} {r[1]:6.2f}',flush=True)
