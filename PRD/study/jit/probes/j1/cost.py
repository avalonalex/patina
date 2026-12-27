"""What compiling the hot bodies costs. usage: cost.py FILE..."""
import json,sys,statistics as st,collections
for f in sys.argv[1:]:
    D=collections.defaultdict(list)
    for l in open(f):
        d=json.loads(l)
        if 'ns' in d: D[d['cranelift'],d['alloc'],d['form']].append(d)
        elif 'install_ns' in d: print(d)
        else: print({k:v for k,v in d.items()})
    for k,b in D.items():
        ops=sum(x['ops'] for x in b); warm=[st.median(x['ns'][1:])/1e3 for x in b]; cold=[x['ns'][0]/1e3 for x in b]; per=sorted(w/x['ops'] for w,x in zip(warm,b)); n=len(b)
        mx=st.mean(x['ops'] for x in b); mt=st.mean(warm); s=sum((x['ops']-mx)*(w-mt) for w,x in zip(warm,b))/sum((x['ops']-mx)**2 for x in b)
        fr=sum(x['fragments'] for x in b); pk=sorted(x['peak'] for x in b); by=collections.defaultdict(float)
        for x,w in zip(b,warm): by[x['program']]+=w
        print(*k,f": {sum(warm)/ops:.2f} us a bytecode ({sum(cold)/ops:.2f} the first time); by body: median {per[n//2]:.1f}, tenths {per[n//10]:.1f}–{per[9*n//10]:.1f}; line {mt-s*mx:.0f} us + {s:.2f}; {sum(warm)/fr:.0f} us a fragment ({ops/fr:.1f} bytecodes);",
              f"code {sum(x['bytes'] for x in b)/ops:.0f} B a bytecode; peak {pk[n//2]>>10} KiB, largest {pk[-1]>>10} KiB; whole program: median {st.median(by.values())/1e3:.1f} ms, most {max(by.values())/1e3:.1f} ms ({max(by,key=by.get)})")
