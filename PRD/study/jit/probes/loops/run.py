"""Instructions and cycles per iteration of the loop programs beside this file: the difference of two lengths.
usage, from a scratch directory (it writes there): run.py BINARY base,let1,... ITERATIONS REPETITIONS"""
import subprocess,re,sys,os
HERE=os.path.dirname(os.path.abspath(__file__))
P=sys.argv[1]; files=sys.argv[2].split(','); N=int(sys.argv[3]); R=int(sys.argv[4])
env={k:v for k,v in os.environ.items() if not k.startswith('Malloc')}
def run(path):
    p=subprocess.run(['/usr/bin/time','-l',P,path],capture_output=True,text=True,env=env)
    e=p.stderr
    g=lambda pat: int(re.search(r'(\d+)\s+'+pat,e).group(1))
    return g('instructions retired'),g('cycles elapsed'),float(re.search(r'([\d.]+) user',e).group(1)),p.stdout.strip()
for f in files:
    src=open(f'{HERE}/{f}.scm').read()
    res=[]
    for n in (N//10,N):
        path=f'{f}.{n}.run.scm'; open(path,'w').write(src.replace('N',str(n)))
        rs=[run(path) for _ in range(R)]
        res.append((n,min(r[0] for r in rs),min(r[1] for r in rs),rs[0][3])); os.unlink(path)
    (n0,i0,c0,_),(n1,i1,c1,o)=res
    print(f'{f:10s} instr/iter {(i1-i0)/(n1-n0):8.1f}  cycles/iter {(c1-c0)/(n1-n0):7.1f}  out={o}')
