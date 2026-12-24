# Of the calls through a global: how many name a top-level procedure the same program defines once and never assigns.
import sys,re,collections,importlib.util
def load(n):
    spec=importlib.util.spec_from_file_location(n,sys.argv[1]+'/'+n+'.py'); m=importlib.util.module_from_spec(spec)
    a=sys.argv; sys.argv=[n]+a[1:2]
    try: spec.loader.exec_module(m)
    except Exception: pass
    sys.argv=a; return m
m=load('classify')
def forms(text):
    cur=[];out=[]
    for line in text.splitlines():
        if line.startswith('┌─') and cur: out.append('\n'.join(cur)); cur=[]
        cur.append(line)
    if cur: out.append('\n'.join(cur))
    return out
def go(label,files):
    tot=0;c=collections.Counter()
    ext=collections.Counter()
    for f in files:
        text=open(f).read()
        d=collections.Counter(re.findall(r'Define\s+globals\[(.+?)\] ←',text)); s=set(re.findall(r'StoreGlobal\s+globals\[(.+?)\] ←',text))
        for t in forms(text):
            if re.search(r'globals\[main\] ←',t): continue
            for o in m.parse(t):
                I=o['ins']
                for k,(pc,op,rest) in enumerate(I):
                    if op not in('Call','TailCall'): continue
                    tot+=1
                    r=re.search(r'(?:←\s*)?(r\d+)\(',rest)
                    if not r: continue
                    for j in range(k-1,-1,-1):
                        if m.dest(I[j][1],I[j][2])==r.group(1):
                            if I[j][1]=='LoadGlobal':
                                g=re.search(r'globals\[(.+?)\]',I[j][2]).group(1)
                                if d[g]==1 and g not in s: c['defined once here']+=1
                                elif d[g]: c['defined here, redefined or assigned']+=1
                                else: c['imported or primitive']+=1; ext[g]+=1
                            break
    print(label,'call sites',tot,{k:f'{v} {100*v/tot:.1f}%' for k,v in c.items()}); print('   top imported:',ext.most_common(14))
F=sys.argv[2:]; go('all',F); go('no compiler',[f for f in F if 'compiler' not in f])
