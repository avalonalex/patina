# Count every primitive registration in patina-primitives, from the source.
import re, os, sys, collections
root = sys.argv[1]
def strip_comments(s):
    out = []; i = 0; n = len(s); 
    while i < n:
        if s.startswith('//', i):
            j = s.find('\n', i); j = n if j < 0 else j
            out.append(' ' * (j - i)); i = j
        elif s.startswith('/*', i):
            j = s.find('*/', i) + 2; out.append(re.sub(r'[^\n]', ' ', s[i:j])); i = j
        elif s[i] == '"':
            j = i + 1
            while s[j] != '"':
                j += 2 if s[j] == '\\' else 1
            out.append(s[i:j+1]); i = j + 1
        elif s.startswith("'", i) and re.match(r"'(\\.|[^\\'])'", s[i:i+4]):
            m = re.match(r"'(\\.[^']*|[^\\'])'", s[i:]); out.append(m.group(0)); i += len(m.group(0))
        else:
            out.append(s[i]); i += 1
    return ''.join(out)
def args_of(s, i):
    # s[i] is '('; answer the top-level arguments
    depth = 0; cur = ''; res = []; j = i; instr = False
    while True:
        c = s[j]
        if instr:
            cur += c
            if c == '\\': cur += s[j+1]; j += 1
            elif c == '"': instr = False
        elif c == '"': instr = True; cur += c
        elif c in '([{': 
            depth += 1
            if depth > 1: cur += c
        elif c in ')]}':
            depth -= 1
            if depth == 0: 
                if cur.strip(): res.append(cur.strip())
                return res, j
            cur += c
        elif c == ',' and depth == 1: res.append(cur.strip()); cur = ''
        else: cur += c
        j += 1
rows = []
for dp, dn, fn in os.walk(root):
    for f in sorted(fn):
        if not f.endswith('.rs'): continue
        p = os.path.join(dp, f); s = strip_comments(open(p).read())
        k = s.find('#[cfg(test)]\nmod')
        if k >= 0: s = s[:k]
        for m in re.finditer(r'\b(?:PrimitiveFn::|Self::)?(new_cx|new_higher_order|new_resumable|register_builtin)\s*\(', s):
            if re.search(r'fn\s+$', s[max(0, m.start()-4):m.start()]): continue
            a, e = args_of(s, m.end() - 1)
            rows.append((m.group(1), a, os.path.relpath(p, root), s[:m.start()].count('\n') + 1))
kinds = collections.Counter(r[0] for r in rows); print('call sites', kinds, sum(kinds.values()))
odd = [r for r in rows if len(r[1]) < 2 or not (r[1][0].startswith('"') and r[1][1].startswith('"'))]
print('sites whose library or name is not a literal:', len(odd))
for r in odd: print('   ', r[0], r[1][:3], r[2], r[3])
names = collections.Counter((r[1][0], r[1][1]) for r in rows if r not in odd)
print('literal names', len(names), 'repeated', [k for k, v in names.items() if v > 1])
import json; json.dump([(r[0], [x[:90] for x in r[1]], r[2], r[3]) for r in rows], open(sys.argv[2], 'w'), indent=0)
