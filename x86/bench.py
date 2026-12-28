"""Processor time of the 36 programs on several builds of Patina, on Linux. Throwaway.
bench.py time ROUNDS OUT name=binary ...   |  bench.py count OUT name=binary ..."""
import json,os,random,re,resource,statistics as st,subprocess,sys,math
from concurrent.futures import ThreadPoolExecutor
H=os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0,os.path.join(H,'../PRD/study/jit/probes/r7rs'))
from headroom import build,text,W,CWD
MS=json.load(open(H+'/ms.json'))
for b in MS: build(b)
def cpu(x,b,n):
    p=subprocess.Popen([x,f'{W}/{b}.r7.scm'],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,cwd=CWD)
    p.stdin.write(text(b,n).encode('latin-1')); p.stdin.close(); out=p.stdout.read().decode('latin-1')
    _,s,u=os.wait4(p.pid,0); p.returncode=0
    assert s==0 and 'Elapsed' in out and 'ERROR' not in out,(b,x,out[-300:])
    return u.ru_utime+u.ru_stime
def count(a):
    name,x,b,k=a; n=max(1,round(15/MS[b])) if MS[b]<200 else 1
    p=subprocess.run(['valgrind','--tool=cachegrind','--cache-sim=no','--cachegrind-out-file=/dev/null',x,f'{W}/{b}.r7.scm'],input=text(b,n).encode('latin-1'),capture_output=True,cwd=CWD)
    e=p.stderr.decode('latin-1'); m=re.search(r'I\s+refs:\s+([\d,]+)',e)
    assert m and b'Elapsed' in p.stdout,(b,p.stdout[-300:],e[-600:])
    return name,b,k,int(m.group(1).replace(',',''))
def geo(x): return math.exp(sum(map(math.log,x))/len(x))
if sys.argv[1]=='time':
    R=int(sys.argv[2]); S=dict(a.split('=') for a in sys.argv[4:]); rng=random.Random(1); T={s:{b:[] for b in MS} for s in S}
    for r in range(R):
        for b in MS:
            n=max(1,round(120/MS[b])); o=list(S); rng.shuffle(o)
            for s in o: T[s][b].append(cpu(S[s],b,n))
    json.dump(T,open(sys.argv[3],'w'))
    last=list(S)[-1]
    for s in S:
        if s==last: continue
        q={b:[T[s][b][r]/T[last][b][r] for r in range(R)] for b in MS}
        per=[geo([q[b][r] for b in MS]) for r in range(R)]; m=[math.log(x) for x in per]
        se=st.stdev(m)/math.sqrt(R); g=geo(per)
        med={b:st.median(q[b]) for b in MS}; w=sorted(med,key=med.get)
        one=[abs(x-1) for b in MS for x in q[b]]
        print(f'{s} over {last}: mean {g:.4f} [{g*math.exp(-2.3*se):.4f}, {g*math.exp(2.3*se):.4f}], rounds {min(per):.3f}-{max(per):.3f}; medians by program {med[w[0]]:.3f} ({w[0]}) - {med[w[-1]]:.3f} ({w[-1]}); one run off 1 by {100*st.median(one):.1f}% median, {100*sorted(one)[int(.95*len(one))]:.1f}% 95th')
    for s in S:
        cv=[st.stdev(T[s][b])/st.mean(T[s][b]) for b in MS]; print(f'{s}: spread of a program between rounds {100*st.median(cv):.1f}% median, {100*max(cv):.1f}% most')
else:
    S=dict(a.split('=') for a in sys.argv[3:])
    with ThreadPoolExecutor(os.cpu_count()) as ex: rows=list(ex.map(count,[(s,x,b,k) for s,x in S.items() for b in MS for k in (0,1)]))
    json.dump(rows,open(sys.argv[2],'w')); D={}
    for s,b,k,i in rows: D.setdefault((s,b),[]).append(i)
    off=[abs(v[1]/v[0]-1) for v in D.values()]; print(f'the same run counted twice differs by {100*st.median(off):.5f}% median, {100*max(off):.5f}% most')
    a,z=list(S)[0],list(S)[-1]; q=[D[a,b][0]/D[z,b][0] for b in MS]; print(f'{a} over {z}: {geo(q):.4f} in instructions, {min(q):.3f}-{max(q):.3f}')
