# Drop top-level (import ...) forms from a Scheme source: strings, comments and characters respected.
import sys
s=open(sys.argv[1],encoding='latin-1').read(); out=[]; i=0; n=len(s)
def skip(i):
    d=0
    while i<n:
        c=s[i]
        if c==';':
            while i<n and s[i]!='\n': i+=1
            continue
        if c=='"':
            i+=1
            while i<n and s[i]!='"': i+=2 if s[i]=='\\' else 1
        elif s.startswith('#\\',i): i+=2
        elif c=='(': d+=1
        elif c==')':
            d-=1
            if d==0: return i+1
        i+=1
    return n
while i<n:
    if s.startswith('(import',i) and (i==0 or s[i-1]=='\n'): i=skip(i); continue
    out.append(s[i]); i+=1
open(sys.argv[2],'w',encoding='latin-1').write(''.join(out))
