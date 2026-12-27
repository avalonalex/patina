"""CPU time a call of the study's C model, for a machine that counts no cycles. usage: modelns.py DIR OUT
DIR holds model and model-oneload, built from ../model/model.c. Prints nothing but how many readings it wrote."""
import json,resource,subprocess,sys
D,out=sys.argv[1:]; U=[('fib',27,40,635621,['wt','t1','t1fill','nat']),('tak',18,300,63609,['wt','t1','t1fill','nat']),('loop',1000000,30,1000000,['wt','t1','wtk'])]
def t(*a):
    b=resource.getrusage(resource.RUSAGE_CHILDREN).ru_utime; subprocess.run([D+'/model',*map(str,a)],check=True,stdout=subprocess.DEVNULL); return resource.getrusage(resource.RUSAGE_CHILDREN).ru_utime-b
R=[]
for r in range(8):
    for k,n,reps,u,vs in U:
        for v in vs: R.append(dict(model=v,kernel=k,ns=(t(k,v,n,reps)-t(k,v,n,reps//10))*1e9/((reps-reps//10)*u)))
open(out,'w').write(''.join(json.dumps(x)+'\n' for x in R)); print(len(R),'readings of the C model')
