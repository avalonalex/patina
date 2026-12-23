"""Bottom-up prediction. For each program: measured opcode counts x an assumed cost per operation, plus the measured
time outside the interpreter. Costs are cycles on an M4 Pro, assumed after model.c; they are not Cranelift output.
usage: predict.py AB_LET.json,...  COUNTS_BASE.json,... COUNTS_LET.json,... PROFILE.txt,...
(the outputs of ab.py with EXP_LET=1, of counts.py twice, and of profile_groups.py)"""
import json,re,math,sys
J=lambda i:{k:v for f in sys.argv[i].split(',') for k,v in json.load(open(f)).items() if v}
ab,base,let=J(1),J(2),J(3)
prof={m.group(1):eval(m.group(2)) for f in sys.argv[4].split(',') for m in map(re.compile(r'(\S+)\s+(\{.*\})').match,open(f)) if m}
cyc={b:r['0'][2] for b,r in ab.items()}; both={b:r['1'][2]/r['0'][2] for b,r in ab.items()}
FLAT={'move/const':3,'global':4,'closure/cell':4,'make-closure':14,'jump':3,'test+branch':4,'call':14,'tail-call':10,'return':7,'inline arith':4,'inline pair/pred':4.5,'inline vector':5,'primitive call':12,'other':14}
T1={'move/const':.3,'global':1,'closure/cell':1.2,'make-closure':8,'jump':.3,'test+branch':.7,'call':4,'tail-call':2.5,'return':2,'inline arith':.8,'inline pair/pred':1.5,'inline vector':2,'primitive call':6,'other':10}
T1F=dict(T1,call=12)
WT={a:b+(0 if a in ('jump','tail-call','return') else .25) for a,b in T1.items()}   # each result also stored at once: 1.6-2.8 cycles a call in model.c, 6-12 stores
DEAR=dict(WT,**{'call':5.5,'return':3,'inline arith':1.1,'primitive call':14})   # the costs of design/cautious.md
def scale(C,k): return {a:b*k for a,b in C.items()}
g=lambda xs:math.exp(sum(map(math.log,xs))/len(xs))
rows=[]
for b in sorted(both):
    if b not in base or not base[b][1] or not let.get(b) or not let[b][1] or b not in cyc or b not in prof: continue
    n0,s0=base[b]; n1,s1=let[b]; c=cyc[b]; out=c*(1-prof[b]['interp']/100)
    t=lambda s,n,C,o=out: c/(o+sum(v*C[k] for k,v in s['cls'].items())/n)
    rows.append((b,1/both[b],t(s1,n1,FLAT),t(s1,n1,T1F),t(s1,n1,T1),t(s1,n1,scale(T1,2)),t(s1,n1,T1,out/2),t(s1,n1,FLAT,out/2),None,1-prof[b]['interp']/100))
print('all relative to today\'s VM (higher is faster)')
print('program    both-now  flat  t1+fill   t1   t1x2cost  t1,out/2  flat,out/2  outside')
for r in rows: print(f'{r[0]:10s} {r[1]:7.2f} {r[2]:6.2f} {r[3]:7.2f} {r[4]:6.2f} {r[5]:7.2f} {r[6]:8.2f} {r[7]:9.2f} {100*r[9]:5.0f}%')
print('geomean', len(rows), [round(g([r[i] for r in rows]),2) for i in range(1,8)])
print('t1 over flat', round(g([r[4]/r[2] for r in rows]),2),' t1+fill over flat',round(g([r[3]/r[2] for r in rows]),2),' t1(2x cost) over flat',round(g([r[5]/r[2] for r in rows]),2),' t1 over both-now',round(g([r[4]/r[1] for r in rows]),2), ' t1,out/2 over flat,out/2',round(g([r[6]/r[7] for r in rows]),2))
q=lambda xs,p: sorted(xs)[int(len(xs)*p)]
left=[1-r[8+1]*r[2] for r in rows]          # share of the compact interpreter's time that is still bytecode
print('share of the compact interpreter\'s time in bytecode: quartiles',[round(q(left,p),2) for p in (.25,.5,.75)],' speed-up if compiled code took no time: quartiles',[round(1/(1-q(left,p)),1) for p in (.25,.5,.75)])
for nm,i in (('t1',4),('t1+fill',3),('t1 at 2x cost',5)): print(f'{nm} over flat: programs under 1.5 times {sum(r[i]/r[2]<1.5 for r in rows)} of {len(rows)}; without the five call kernels',round(g([r[i]/r[2] for r in rows if r[0] not in ('fib','tak','takl','ntakl','sum')]),2))
for nm,C in (('t1 write-through',WT),('t1 with the cautious costs',DEAR)):
    x=[cyc[r[0]]/(cyc[r[0]]*r[9]+sum(v*C[k] for k,v in let[r[0]][1]['cls'].items())/let[r[0]][0])/r[2] for r in rows]
    print(f'{nm} over flat {g(x):.2f}, over today {g([a*r[2] for a,r in zip(x,rows)]):.2f}; under 1.5 times {sum(a<1.5 for a in x)} of {len(x)}; without the five call kernels {g([a for a,r in zip(x,rows) if r[0] not in ("fib","tak","takl","ntakl","sum")]):.2f}')
