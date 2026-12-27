"""Writes `patina --dump` of the study's programs, for cost. Reads them from a Larceny checkout ($R7RS).
usage: R7RS=<.../test/Benchmarking/R7RS> dump.py PROBES WORK OUT PATINA      (PATINA built with patches/interp-steps.patch)"""
import sys,os,subprocess,json
from concurrent.futures import ThreadPoolExecutor
P,W,O,exe=sys.argv[1:5]; sys.path.insert(0,P+'/r7rs'); os.environ['WORK']=W; os.makedirs(O,exist_ok=True)
import headroom as H
def go(b):
    H.build(b); s=f'{H.W}/{b}.s.scm'; subprocess.run([sys.executable,P+'/callsites/strip.py',f'{H.W}/{b}.r7.scm',s],check=True)
    p=subprocess.run([exe,'--dump',s],capture_output=True,text=True,timeout=100,env=dict(H.ENV,EXP_LET='1'),stdin=subprocess.DEVNULL,encoding='utf-8')
    open(f'{O}/{b}.txt','w').write(p.stdout); return b,p.returncode,p.stdout.count('CodeObject')
with ThreadPoolExecutor(4) as ex: print(*ex.map(go,sorted({k for f in ('bod1','bod2') for k,v in json.load(open(f'{P}/r7rs/inputs/{f}.json')).items() if v})))
