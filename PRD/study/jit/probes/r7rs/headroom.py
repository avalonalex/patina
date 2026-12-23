"""Per-iteration time of the R7RS benchmark programs on several Schemes.

The programs are read in place from a local Larceny checkout; the adapted copies go to $WORK, outside the repository.
usage: PATINA=<binary> WORK=<directory> headroom.py OUT.json THREADS bench[,bench...] [patina,chez-open,...]
"""
import sys,os,re,json,subprocess,math,signal
from concurrent.futures import ThreadPoolExecutor
HERE=os.path.dirname(os.path.abspath(__file__))
B=os.path.expanduser(os.environ.get('R7RS','~/Project/reference/larceny/test/Benchmarking/R7RS'))
PATINA=os.environ.get('PATINA','patina')
W=os.environ['WORK']+'/programs'; CWD=os.environ['WORK']+'/cwd'; os.makedirs(W,exist_ok=True); os.makedirs(CWD+'/outputs',exist_ok=True)
if not os.path.lexists(CWD+'/inputs'): os.symlink(B+'/inputs',CWD+'/inputs')
ENV={k:v for k,v in os.environ.items() if not k.startswith('Malloc')}
OVERRIDE={
 'tak':'1\n18\n12\n6\n7\n','ctak':'1\n18\n12\n6\n7\n','cpstak':'1\n18\n12\n6\n7\n',
 'nboyer':'1\n1\n591777\n','sboyer':'1\n1\n591777\n','fib':'1\n27\n196418\n',
 'takl':'1\n(18 17 16 15 14 13 12 11 10 9 8 7 6 5 4 3 2 1)\n(12 11 10 9 8 7 6 5 4 3 2 1)\n(6 5 4 3 2 1)\n7\n',
 'ntakl':'1\n(18 17 16 15 14 13 12 11 10 9 8 7 6 5 4 3 2 1)\n(12 11 10 9 8 7 6 5 4 3 2 1)\n(6 5 4 3 2 1)\n7\n',
 'gcbench':'1\n16\n0\n','fibfp':'1\n27.0\n196418.0\n',
}
PRE=open(HERE+'/chez-prelude.ss').read()
def strip_import(src):
    while '(import' in src:
        i=src.index('(import'); d=0
        for j in range(i,len(src)):
            if src[j]=='(' : d+=1
            elif src[j]==')':
                d-=1
                if d==0: break
        src=src[:i]+src[j+1:]
    return src
def build(b):
    s=open(f'{B}/src/{b}.scm',encoding='latin-1').read(); c=open(f'{B}/src/common.scm').read()
    open(f'{W}/{b}.r7.scm','w').write(s+c)
    body=strip_import(s)
    open(f'{W}/{b}.open.ss','w').write(PRE+body+c)
    open(f'{W}/{b}.closed.ss','w').write('(import (chezscheme))\n'+PRE+body+c)
def text(b,n):
    t=OVERRIDE.get(b) or open(f'{B}/inputs/{b}.input',encoding='latin-1').read()
    return re.sub(r'^\s*\d+',str(n),t,count=1)
IMPL={
 'patina':lambda b:[PATINA,f'{W}/{b}.r7.scm'],
 'chibi':lambda b:['chibi-scheme',f'{W}/{b}.r7.scm'],
 'gauche':lambda b:['gosh','-r7',f'{W}/{b}.r7.scm'],
 'chez-open':lambda b:['chez','--script',f'{W}/{b}.open.ss'],
 'chez-closed':lambda b:['chez','--program',f'{W}/{b}.closed.ss'],
}
def timed(cmd,stdin,limit):
    """Run cmd under time -l. At the limit kill its process group: killing the wrapper alone leaves the program running."""
    p=subprocess.Popen(['/usr/bin/time','-l']+cmd,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,cwd=CWD,env=ENV,encoding='latin-1',start_new_session=True)
    try: p.stdout_text,p.stderr_text=p.communicate(stdin,timeout=limit)
    except subprocess.TimeoutExpired:
        os.killpg(p.pid,signal.SIGKILL); p.communicate(); return None
    return p
def once(b,impl,n,limit=25):
    p=timed(IMPL[impl](b),text(b,n),limit)
    if p is None: return None,'timeout'
    m=re.search(r'Elapsed time: ([\d.e+-]+)',p.stdout_text)
    if 'ERROR' in p.stdout_text or not m: return None,(p.stdout_text[-160:]+p.stderr_text[:160]).replace('\n',' ')
    g=lambda pat: int(re.search(r'(\d+)\s+'+pat,p.stderr_text).group(1))
    return (float(m.group(1)),g('instructions retired'),g('cycles elapsed')),None
def job(a):
    b,impl=a
    r,e=once(b,impl,1)
    if r is None: return b,impl,None,e
    base=r; n=max(1,min(200000,math.ceil(0.35/max(r[0],2e-6))))
    if n>1:
        r2,e=once(b,impl,max(2,n//8))
        if r2: n=max(2,min(400000,math.ceil(0.35/max(r2[0]/max(2,n//8),1e-7))))
    best=None
    for _ in range(3):
        r,e=once(b,impl,n)
        if r is None: return b,impl,None,e
        if best is None or r[0]<best[0]: best=r
    di,dc=(best[1]-base[1])/(n-1) if n>1 else None,(best[2]-base[2])/(n-1) if n>1 else None
    return b,impl,{'n':n,'ms':best[0]/n*1e3,'instr':di,'cycles':dc},None
if __name__=='__main__':
    out,th,bs=sys.argv[1],int(sys.argv[2]),sys.argv[3].split(',')
    impls=(sys.argv[4].split(',') if len(sys.argv)>4 else list(IMPL))
    for b in bs: build(b)
    res={}
    with ThreadPoolExecutor(th) as ex:
        for b,i,r,e in ex.map(job,[(b,i) for b in bs for i in impls]):
            res.setdefault(b,{})[i]=r if r else {'error':e}
            print(b,i,r or e,flush=True)
    json.dump(res,open(out,'w'),indent=1)
