import json,statistics as st,sys
k=0 if '--ns' not in sys.argv else 1
for f in [a for a in sys.argv[1:] if a[0]!='-']:
    for l in open(f):
        d=json.loads(l); c=sorted(r[1+k] for r in d['rounds']); i=[r[0] for r in d['rounds']]; q=st.quantiles(c,n=4)
        print(f"{d['cranelift']} {d['kernel']:8}{d['form']:14}{d['kib']:5} KiB  {st.median(c):7.2f}  [{q[0]:.2f} {q[2]:.2f}]  {c[0]:.2f}–{c[-1]:.2f}  instr {st.median(i):.1f}")
