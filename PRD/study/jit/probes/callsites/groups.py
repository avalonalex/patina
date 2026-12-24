# Static counts over disassemblies, by top-level form, so that a program's `main` harness can be left out.
import sys,re,collections,statistics as st,importlib.util
spec=importlib.util.spec_from_file_location('classify',sys.argv[1]+'/classify.py'); m=importlib.util.module_from_spec(spec); spec.loader.exec_module(m)
def forms(text):
    cur=[];out=[]
    for line in text.splitlines():
        if line.startswith('┌─') and cur: out.append('\n'.join(cur)); cur=[]
        cur.append(line)
    if cur: out.append('\n'.join(cur))
    return out
def report(label,files,skip_main):
    c=collections.Counter();n=collections.Counter();frs=[];bodies=[];kept=0
    for f in files:
        for t in forms(open(f).read()):
            if skip_main and re.search(r'globals\[main\] ←',t): continue
            kept+=1
            a,b,_=m.run(t); c+=a; n+=b
            for o in m.parse(t):
                if any(i[1]=='Define' for i in o['ins']): continue
                bodies.append(len(o['ins'])); cur=0
                for _,op,_r in o['ins']:
                    cur+=1
                    if op in('Call','Apply'): frs.append(cur);cur=0
                if cur: frs.append(cur)
    tot=sum(c.values()); k=lambda s:sum(v for (op,kind),v in c.items() if kind==s)
    g,l,b=k('LoadGlobal'),k('MakeClosure'),k('ReadCell(boxed letrec/define)')
    print(f'{label}: files {len(files)} forms {kept} call sites {tot}; global {g} {100*g/tot:.1f}%; applied lambda {l} {100*l/tot:.1f}%; boxed {b} {100*b/tot:.1f}%; other {tot-g-l-b} {100*(tot-g-l-b)/tot:.1f}%; MakeClosure {n["MakeClosure"]}, {100*l/n["MakeClosure"]:.0f}% applied at once; bodies {len(bodies)} median {st.median(bodies)}; fragments {len(frs)} mean {sum(frs)/len(frs):.1f} median {st.median(frs)} p90 {sorted(frs)[int(.9*len(frs))]}')
F=sys.argv[2:]; N=[f for f in F if 'compiler' not in f]
report('all',F,False); report('all, no main',F,True); report('no compiler',N,False); report('no compiler, no main',N,True)
