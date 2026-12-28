"""Processor time of the 36 programs on several builds of Patina, on Linux. Throwaway (#1432).
bench.py ROUNDS MS OUT base=BINARY name=BINARY[@K=V..] ...   MS: how long a run is on the Mac's interpreter"""
import json,os,random,statistics as st,subprocess,sys,math
H=os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0,os.path.join(H,'../PRD/study/jit/probes/r7rs'))
from headroom import build,text,W,CWD
MS=json.load(open(H+'/ms.json')); KERNELS={'fib','tak','takl','ntakl','sum'}
for b in MS: build(b)
def cpu(side,b,n):
    x,*env=side.split('@')
    p=subprocess.Popen([x,f'{W}/{b}.r7.scm'],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,cwd=CWD,env={**os.environ,**dict(e.split('=',1) for e in env)})
    p.stdin.write(text(b,n).encode('latin-1')); p.stdin.close(); out=p.stdout.read().decode('latin-1')
    _,s,u=os.wait4(p.pid,0); p.returncode=0
    assert s==0 and 'Elapsed' in out and 'ERROR' not in out,(b,side,s,out[-600:])
    return u.ru_utime+u.ru_stime,u.ru_maxrss/1024
def geo(x): return math.exp(sum(map(math.log,x))/len(x))
R,TIME=int(sys.argv[1]),float(sys.argv[2]); S=dict(a.split('=',1) for a in sys.argv[4:]); rng=random.Random(1)
T={s:{b:[] for b in MS} for s in S}
for r in range(R):
    for b in MS:
        n=max(1,round(TIME/MS[b])); o=list(S); rng.shuffle(o)
        for s in o: T[s][b].append(cpu(S[s],b,n))
json.dump(T,open(sys.argv[3],'w'))
base,*rest=S; med={s:{b:st.median(t for t,_ in T[s][b]) for b in MS} for s in S}; mem={s:{b:st.median(m for _,m in T[s][b]) for b in MS} for s in S}
print(f'{"":10} {base:>7}  '+' '.join(f'{s:>7}' for s in rest)+'   MB: '+' '.join(f'{s:>6}' for s in S))
for b in sorted(MS,key=lambda b:med[base][b]/med[rest[0]][b]):
    print(f'{b:10} {med[base][b]:6.2f}s  '+' '.join(f'{med[base][b]/med[s][b]:6.2f}x' for s in rest)+'       '+' '.join(f'{mem[s][b]:6.0f}' for s in S))
for s in rest:
    per=[geo([T[base][b][r][0]/T[s][b][r][0] for b in MS]) for r in range(R)]
    print(f'{s}: {geo([med[base][b]/med[s][b] for b in MS]):.3f}, without the call kernels {geo([med[base][b]/med[s][b] for b in MS if b not in KERNELS]):.3f}; rounds {min(per):.3f}-{max(per):.3f}')
