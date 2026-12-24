import csv,math,statistics as st,collections
rows=collections.defaultdict(dict)
for p in csv.reader(open('all.csv')):
    if len(p)<3: continue
    try: rows[p[0]][p[1].split(':')[0]]=float(p[2])
    except ValueError: pass
base=rows['chez-10.3.0+r7rs']
G={'calls':'fib tak takl ack ntakl','floats':'fibfp mbrot nucleic pnpoly ray simplex sumfp fft mbrotZ','closures':'cpstak lattice mazefun conform peval graphs','symbolic':'nboyer sboyer deriv destruc browse paraffins earley matrix dynamic compiler','callcc':'ctak fibc'}
gm=lambda xs: math.exp(sum(map(math.log,xs))/len(xs)) if xs else float('nan')
for s in ['gambitc-v4.9.7','stalin-unknown','loko-0.12.1','bigloo-4.6a','racket-9.0/r7rs+chez','larceny-1.3','guile-3.0.11','chicken-5.4.0','cyclone-0.36.0','mit-12.1','s7-11.3','gauche-0.9.15','chibi-0.11.0']:
    r=rows[s]; c=[t for t in base if t in r]; x=[r[t]/base[t] for t in c]
    print(f'{s:22s} {len(r):3d}/{len(c):3d} geo {gm(x):6.2f} med {st.median(x):6.2f}  '+'  '.join('%s %.2f(%d)'%(g,gm([r[t]/base[t] for t in ts.split() if t in r and t in base]),len([t for t in ts.split() if t in r and t in base])) for g,ts in G.items()))
def pair(a,b,skip=()):
    c=[t for t in rows[a] if t in rows[b] and t not in skip]; x=[rows[a][t]/rows[b][t] for t in c]
    print(a,'/',b,len(c),'geo %.2f med %.2f'%(gm(x),st.median(x)))
pair('gauche-0.9.15','guile-3.0.11'); pair('guile-3.0.11','chez-10.3.0+r7rs',('ctak','fibc'))
print('nboyer guile/chez %.3f sumfp %.2f fibfp %.2f ctak %.1f fibc %.1f'%tuple(rows['guile-3.0.11'][t]/base[t] for t in ('nboyer','sumfp','fibfp','ctak','fibc')))
