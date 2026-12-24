"""Instructions and cycles per turn of floats.c. macOS only (/usr/bin/time -l). Differences of a long and a short run,
the three kernels at once on three cores. Takes about ten seconds.
Build first, outside the repository:  clang -O2 -o $WORK/floats floats.c        usage: WORK=<directory> run_floats.py [ROUNDS]"""
import subprocess,re,os,sys
from concurrent.futures import ThreadPoolExecutor
B=os.environ['WORK']+'/floats'; N=1000000; ROUNDS=int((sys.argv+['4'])[1])
def run(k,r,reps):
    p=subprocess.run(['/usr/bin/time','-l',B,k,r.split('/')[0],str(N),str(reps)]+r.split('/')[1:],capture_output=True,text=True,stdin=subprocess.DEVNULL,timeout=20)
    return [int(re.search(r'(\d+)\s+'+w,p.stderr).group(1)) for w in ('instructions retired','cycles elapsed')]
def one(k):
    c={}
    for r in ('box/32','box/8192','self','track','raw'):
        lo=[run(k,r,5) for _ in range(ROUNDS)]; hi=[run(k,r,45) for _ in lo]
        c[r]=[(min(x[i] for x in hi)-min(x[i] for x in lo))/(40*N) for i in (0,1)]
    return f'{k:5s}'+'   '.join(f'{r} {c[r][0]:6.1f} instr {c[r][1]:6.2f} cycles' for r in c)+f'   over box/32: self {c["box/32"][1]/c["self"][1]:.2f}, track {c["box/32"][1]/c["track"][1]:.2f}, raw {c["box/32"][1]/c["raw"][1]:.2f}'
with ThreadPoolExecutor(3) as ex:
    for l in ex.map(one,('ema','mand','sum')): print(l,flush=True)
