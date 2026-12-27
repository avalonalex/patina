import sys,os,subprocess,json
P=sys.argv[1]; S=sys.argv[2]; sys.path.insert(0,P+'/r7rs'); os.environ['WORK']=S+'/s6work'
import headroom as H
from concurrent.futures import ThreadPoolExecutor
bs=sorted({k for f in ('bod1','bod2') for k,v in json.load(open(f'{P}/r7rs/inputs/{f}.json')).items() if v})
def go(b):
    H.build(b); s=f'{H.W}/{b}.s.scm'; subprocess.run([sys.executable,P+'/callsites/strip.py',f'{H.W}/{b}.r7.scm',s],check=True)
    r=[]
    for d,exe,x in (('let',S+'/wtbod/target/release/patina',{'EXP_LET':'1'}),('now',S+'/wt5e2/target/release/patina',{})):
        p=subprocess.run([exe,'--dump',s],capture_output=True,text=True,timeout=50,env=dict(H.ENV,**x),stdin=subprocess.DEVNULL,encoding='utf-8')
        open(f'dumps/{d}/{b}.txt','w').write(p.stdout); r.append((p.returncode,p.stdout.count('CodeObject'),p.stderr[:80]))
    return b,r
with ThreadPoolExecutor(4) as ex:
    for b,r in ex.map(go,bs): print(b,*r)
