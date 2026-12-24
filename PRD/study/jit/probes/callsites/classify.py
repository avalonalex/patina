# Classify call sites in a disassembly: what produced the operator register.
import re,sys,collections
co=re.compile(r'CodeObject #(\d+) "([^"]*)" \((\d+) args')
ins=re.compile(r'^\W*(\d+)\s+(\S+)\s*(.*)$')
def parse(text):
    objs=[];cur=None
    for line in text.splitlines():
        m=co.search(line)
        if m: cur={'id':m.group(1),'args':int(m.group(3)),'ins':[]}; objs.append(cur); continue
        if '└─ end' in line: continue
        m=ins.match(line.replace('│',' '))
        if m and cur is not None:
            cur['ins'].append((int(m.group(1)),m.group(2),m.group(3)))
    return objs
def dest(op,rest):
    m=re.match(r'(r\d+)\s*←',rest)
    return m.group(1) if m else None
def run(text):
    c=collections.Counter(); n=collections.Counter()
    objs=parse(text)
    # map from code id to its text for self/known analysis is left out: only the operator's producer counts
    for o in objs:
        I=o['ins']
        for k,(pc,op,rest) in enumerate(I):
            n[op]+=1
            if op in('Call','TailCall'):
                m=re.search(r'(?:←\s*)?(r\d+)\(',rest)
                if not m: c['?']+=1; continue
                r=m.group(1); src=None
                for j in range(k-1,-1,-1):
                    if dest(I[j][1],I[j][2])==r: src=I[j]; break
                kind=(src[1] if src else 'param')
                if kind=='ReadCell':
                    kind='ReadCell(boxed letrec/define)'
                c[(op,kind)]+=1
    return c,n,len(objs)
if __name__=='__main__':
    tot=collections.Counter();tn=collections.Counter();to=0
    for f in sys.argv[1:]:
        c,n,no=run(open(f).read())
        tot+=c;tn+=n;to+=no
        calls=sum(c.values())
        let=c[('Call','MakeClosure')]+c[('TailCall','MakeClosure')]
        print(f'{f.split("/")[-1]:18s} code objects {no:4d} calls {calls:5d} directly-applied lambda {let:4d} ({100*let/max(calls,1):.0f}%)')
    calls=sum(tot.values())
    print('TOTAL',to,'code objects;',calls,'call sites')
    for k,v in tot.most_common(): print('  ',k,v,f'{100*v/calls:.1f}%')
    print({k:v for k,v in tn.most_common(40)})
