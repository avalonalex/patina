"""Top-of-stack shares by group, from macOS's /usr/bin/sample, for the VM on R7RS programs.
usage: PATINA=<binary> WORK=<directory> profile_groups.py HEADROOM.json[,HEADROOM.json...] bench,... [show]"""
import subprocess,re,sys,json,time,os
from concurrent.futures import ThreadPoolExecutor
from headroom import *
h={}
for f in sys.argv[1].split(','): h.update(json.load(open(f)))
G=[('gc',r'mark_|::mark|sweep|collect|trace_|visit_|Marker|gc::|MarkRegion|drain|finaliz'),
   ('alloc',r'alloc|list_from_iter|refill|malloc|free|nanov2|szone|tiny_|xzm|RawVec|realloc'),
   ('prims',r'patina_primitives|exec_call_primitive|call_primitive|registry|numeric|bigint|num_|PrimitiveFn|fmt|String|equal|FnOnce|VmApplyContext|patina_core::heap|dec2flt|ryu|rational'),
   ('interp',r'dispatch|run_loop|call_closure|tail_call|self_tail|push_closure_frame|push_frame|pop_|poll|load_global|LinkTable|CodeRef|call_value|call_any|control::|VmState|execution_state|frame_stack|memset|memmove|memcpy|bzero|patina_vm')]
def prof(b):
    per=h[b]['patina']['ms']/1e3; n=max(1,int(6/per))
    p=subprocess.Popen([PATINA,f'{W}/{b}.r7.scm'],stdin=subprocess.PIPE,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,cwd=CWD,env=ENV)
    p.stdin.write(text(b,n).encode('latin-1')); p.stdin.close(); time.sleep(0.8)
    out=f'{W}/{b}.sample.txt'
    subprocess.run(['/usr/bin/sample',str(p.pid),'3','1','-mayDie','-file',out],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    p.kill(); p.wait()
    s=open(out,errors='replace').read()
    m=re.search(r'Sort by top of stack, same collapsed.*?\n(.*?)\n\n',s,re.S)
    c={g:0 for g,_ in G}; c['other']=0; top=[]
    for line in (m.group(1).splitlines() if m else []):
        k=re.match(r'\s*(.*?)\s+\(in [^)]*\).*?(\d+)\s*$',line) or re.match(r'\s*(.*?)\s{2,}(\d+)\s*$',line)
        if not k: continue
        name,cnt=k.group(1),int(k.group(2)); top.append((cnt,name))
        for g,rx in G:
            if re.search(rx,name): c[g]+=cnt; break
        else: c['other']+=cnt
    t=sum(c.values()) or 1
    return b,{g:round(100*v/t,1) for g,v in c.items()},sorted(top,reverse=True)[:9]
if __name__=='__main__':
    bs=sys.argv[2].split(',')
    for b in bs: build(b)
    with ThreadPoolExecutor(4) as ex:
        for b,c,top in ex.map(prof,bs):
            print(f"{b:9s} {c}"); 
            if len(sys.argv)>3: print('     ',[(n,x[:70]) for n,x in top])
