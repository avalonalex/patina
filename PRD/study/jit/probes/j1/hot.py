# The hot bodies the plan's figures rest on: over 1% of the bytecodes a program executes (measured.py's rule).
import json,sys
P=sys.argv[1]
for f in ('bod1','bod2'):
    for k,v in json.load(open(f'{P}/r7rs/inputs/{f}.json')).items():
        if not v: continue
        tot=sum(b[2] for b in v['bodies'])
        for l,e,x in v['bodies']:
            if x>.01*tot: print(k,l,e,x)
