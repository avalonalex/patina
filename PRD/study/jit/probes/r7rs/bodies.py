"""Per-body counts for the tier-up simulation: the size of each body, and its entries and executed bytecodes in one run
of the counting build of about 0.03 s on today's VM. Bodies of a few bytecodes entered a few times are the libraries'
own top-level forms, and are left out.
usage: PATINA=<counting binary> WORK=<directory> bodies.py OUT.json "EXP_LET=1"|"" bench[,bench...]"""
import sys,os,json,math,subprocess,re
from concurrent.futures import ThreadPoolExecutor
import headroom as H
extra=dict(v.split('=') for v in sys.argv[2].split(',')) if sys.argv[2] else {}
def go(b,n,st):
    env=dict(H.ENV,**extra)
    if st: env['XSTATS']='1'
    p=subprocess.run([H.PATINA,f'{H.W}/{b}.r7.scm'],input=H.text(b,n),capture_output=True,text=True,cwd=H.CWD,env=env,timeout=50,encoding='latin-1')
    t=float(re.search(r'Elapsed time: ([\d.e+-]+)',p.stdout).group(1))
    m=re.search(r'XSTATS (\{.*\})',p.stderr)
    return t,(json.loads(m.group(1).replace('(','[').replace(')',']')) if m else None)
def job(b):
    H.build(b)
    try:
        t,_=go(b,1,0); n=max(1,min(20000,math.ceil(0.03/max(t,1e-5))))
        s=go(b,n,1)[1]
        return b,{'iterations':n,'cls':s['cls'],'bodies':[x[1:] for x in s['list'] if not(x[1]<=4 and x[2]<=10)]}
    except Exception as e: return b,None
if __name__=='__main__':
    with ThreadPoolExecutor(5) as ex: R=dict(ex.map(job,sys.argv[3].split(',')))
    json.dump(R,open(sys.argv[1],'w'))
    print(' '.join(b+(' failed' if not r else f":{r['iterations']}x{len(r['bodies'])}") for b,r in R.items()))
