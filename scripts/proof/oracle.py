#!/usr/bin/env python3
"""A second checker for core notation, and a comparison of the kernel with it.

The kernel works by putting terms into terms.  This program never does that.  It runs a term,
with Python's functions for the functions in it, and compares two results by the type they have in
common.  It compares levels by trying numbers, and its recursors are functions too.  So the two
share the rules and nothing else.  The rules are those of Lean 4.38, without what appendix D of
docs/PROOF_LIBRARY.md leaves out.  They were read in src/kernel/*.cpp at v4.38.0-rc2, whose names the
comments give.  No code was taken from there.

  oracle.py [option ...] corpus               all of the three corpora and the ladder
  oracle.py [option ...] changes SEED COUNT   COUNT declarations, each changed at random
  oracle.py [option ...] levels SEED COUNT    COUNT pairs of levels, against trying numbers

Each gives the same input to the kernel, through oracle.scm, and prints the declarations on which the
two differ.  The recursors that the kernel makes are compared as well.  The exit status is 1 if
anything differed.  Options:
  --lib=DIR          another lib/, such as one with a kernel that weaken.scm has damaged
  --scheme=COMMAND   a Scheme that takes -I; patina if not given

The corpora are the lists `good` and `bad` in check.scm and `paradoxes` in paradox.scm, which are
tests of the suite, and the ladder is ladder.scm there.
"""
import itertools, os, random, re, shutil, subprocess, sys, tempfile, threading
from collections import Counter, namedtuple
from functools import lru_cache
from types import SimpleNamespace as Record

HERE = os.path.dirname(os.path.abspath(__file__))
REPOSITORY = os.path.dirname(os.path.dirname(HERE))
SUITE = os.path.join(REPOSITORY, 'crates', 'patina-tests', 'tests', 'scheme', 'proof')
OPTIONS = {'--lib': os.path.join(REPOSITORY, 'lib'), '--scheme': 'patina'}

class Refused(Exception): "The declaration is wrong."
class Slow(Exception): "Too many steps.  That says nothing about the declaration."
def refuse(why): raise Refused(why)

# ---- Data: lists, names, numbers, strings ------------------------------------------------

class Text(str): "A string, which is not a name."
TOKEN = re.compile(r'\s+|;[^\n]*|("(?:[^"\\]|\\.)*"|[()]|\|[^|]*\||[^\s()";]+)')

def read(text):
    lists = [[]]
    for token in filter(None, TOKEN.findall(text)):
        if token == '(': lists.append([])
        elif token == ')': done = lists.pop(); lists[-1].append(done)
        elif token[0] == '"': lists[-1].append(Text(token[1:-1]))
        elif re.fullmatch(r'-?\d+', token): lists[-1].append(int(token))
        else: lists[-1].append({'#t': True, '#f': False}.get(token, token.strip('|')))
    return lists[0]

def write(x):
    if type(x) in (list, tuple): return '(' + ' '.join(map(write, x)) + ')'
    return '"%s"' % x if type(x) is Text else str(x)

# ---- Levels: a number, a name, ('succ', l), ('max', l, l) or ('imax', l, l) --------------

def level(x):
    if type(x) is int and x >= 0 or type(x) is str: return x
    if type(x) is list and x and (write(x[0]), len(x)) in (('succ', 2), ('max', 3), ('imax', 3)):
        l = (x[0], *map(level, x[1:]))
        return 0 if l[0] == 'imax' and l[2] == 0 else l         # as the kernel's reader does
    refuse('not a level')

def number(l, at):
    "What l is when its parameters are the numbers in `at`."
    if type(l) is int: return l
    if type(l) is str: return at[l]
    if l[0] == 'succ': return number(l[1], at) + 1
    a, b = number(l[1], at), number(l[2], at)
    return 0 if l[0] == 'imax' and b == 0 else max(a, b)

def parameters(l):
    return {l} if type(l) is str else set().union(*map(parameters, l[1:])) if type(l) is tuple else set()
def size(l):
    "The greatest number in l, counting each succ as 1.  l adds no more than this to a parameter."
    return l if type(l) is int else 0 if type(l) is str else (l[0] == 'succ') + max(map(size, l[1:]))

@lru_cache(None)
def at_most(a, b):
    """Is a <= b whatever the parameters are?  Once it is known which of them are 0, a level is the
    greatest of a number and some sums `parameter + number`.  So if a is ever greater than b, it is
    so when every parameter is 0 or 1, or when that is true of all but one large one."""
    names = sorted(parameters(a) | parameters(b))
    for small in itertools.product((0, 1), repeat=len(names)):
        for large in [None] + [n for n, s in zip(names, small) if s]:
            at = {n: size(b) + 2 if n == large else s for n, s in zip(names, small)}
            if number(a, at) > number(b, at): return False
    return True
def same_level(a, b): return a == b or at_most(a, b) and at_most(b, a)
def is_zero(l): return at_most(l, 0)

def put(l, values):
    "l with levels for its parameters."
    if not values or type(l) is int: return l
    return values.get(l, l) if type(l) is str else (l[0], *(put(a, values) for a in l[1:]))

# ---- Terms -------------------------------------------------------------------------------
# ('var', i)  ('sort', l)  ('const', name, levels)  ('app', f, x)
# ('fun', A, b)  ('forall', A, B)  ('let', A, x, b)       i counts binders from the inside
# ('lit', number)  ('proj', type's name, which field, t)

UNDER = {'fun': 2, 'forall': 2, 'let': 3}               # which part is under the binder

def term(x, scope=()):
    "The term that x is in core notation.  What is malformed raises ValueError."
    if type(x) is int and x >= 0: x = ['Nat.succ', x - 1] if x else 'Nat.zero'
    if type(x) is str:
        if x in scope: return ('var', scope.index(x))
        return ('sort', ('Prop', 'Type').index(x)) if x in ('Prop', 'Type') else ('const', x, ())
    if type(x) is not list: raise ValueError
    word, *parts = x
    if word == '@': return ('const', parts.pop(0) if parts else term(None), tuple(map(level, parts)))
    if word == 'lit' and [type(p) for p in parts] == [int] and parts[0] >= 0: return ('lit', parts[0])
    if word == 'proj':
        name, i, t = parts
        if type(name) is not str or type(i) is not int or i < 0: raise ValueError
        return ('proj', name, i, term(t, scope))
    if word in ('lit', 'proj'): raise ValueError
    if word in ('Sort', 'Type'): l, = map(level, parts); return ('sort', l if word == 'Sort' else ('succ', l))
    if word == '->':
        first, *more = parts
        return ('forall', term(first, scope), term(['->'] + more, (None,) + scope)) if more else term(first, scope)
    if word in ('fun', 'forall', 'let'):
        binders, body = parts
        if type(binders) is not list or word == 'let' and len(binders) != 1: raise ValueError
        if not binders: return term(body, scope)
        if any(type(b) is not list or len(b) != UNDER[word] for b in binders): raise ValueError
        (name, *first), *more = binders
        return (word, *(term(p, scope) for p in first), term([word, more, body] if more else body, (name,) + scope))
    t = term(word, scope)
    for a in parts: t = ('app', t, term(a, scope))
    return t

def declaration(x):
    "The declaration x with its terms read."
    try:
        kind, *parts = x if type(x) is list else ()
        claims = None
        if kind == 'claims': claims, (kind, *parts) = parts
        if type(claims) not in (list, type(None)) or claims is not None and kind != 'inductive': raise ValueError
        if kind == 'inductive':
            name, params, nparams, ty, *constructors = parts
            return [kind, name, params, nparams, term(ty), [(c, term(t)) for c, t in constructors], claims]
        if len(parts) != {'quotient': 0, 'axiom': 3, 'def': 4, 'theorem': 4, 'opaque': 4}[kind]: raise ValueError
        return x[:3] + list(map(term, x[3:]))
    except (ValueError, KeyError, TypeError): refuse('malformed')

def from_file(x, names=()):
    "Core notation for x, a term or a declaration as file.scm writes it, with numbers for variables."
    kind, *parts = x
    if kind == 'claims': return x[:2] + [from_file(x[2])]
    if kind == 'inductive': return x[:4] + [from_file(x[4])] + [[c, from_file(t)] for c, t in x[5:]]
    if kind in ('axiom', 'definition', 'theorem', 'opaque', 'quotient'):
        return ['def' if kind == 'definition' else kind] + x[1:3] + list(map(from_file, x[3:]))
    if kind == 'var': return names[parts[0]]
    if kind == 'sort': return ['Sort', parts[0]]
    if kind == 'lit': return x
    if kind == 'proj': return x[:3] + [from_file(x[3], names)]
    if kind == 'const': return ['@'] + parts if parts[1:] else parts[0]
    if kind == 'app': return [from_file(p, names) for p in parts]
    name = 'v%d' % len(names)
    return [kind, [[name] + [from_file(p, names) for p in parts[1:-1]]], from_file(parts[-1], (name,) + names)]

# ---- Values ------------------------------------------------------------------------------

class Later:
    """A value nobody has asked for yet.  It remembers how it was written: a term, with values for its
    variables and levels for its parameters; or ('call', function, arguments) or ('field', type's name, which,
    record), with values in them."""
    __slots__ = 'term', 'env', 'levels', 'value'
    def __init__(self, term, env=None, levels=None):
        self.term, self.env, self.levels, self.value = term, env, levels, None

Sort = namedtuple('Sort', 'level')
Pi = namedtuple('Pi', 'dom cod uses', defaults=((),))   # cod: from a value to the type that belongs to it
Lam = namedtuple('Lam', 'body uses')                    # uses: the values from which it was made
Number = namedtuple('Number', 'n')
Stuck = namedtuple('Stuck', 'head args more', defaults=(None,))     # head: ('var', number, type), ('const', name, levels)
                                                        # or ('proj', type's name, which field, record)
                                                        # more: what it is when the definition in front is replaced

def lookup(env, i):
    while i: env, i = env[1], i - 1
    return env[0]
def later(t, env, levels=None): return lookup(env, t[1]) if t[0] == 'var' else Later(t, env, levels)
def call(f, *args): return Later(('call', f, args)) if args else f
def field(name, i, v): return Later(('field', name, i, v))
def const(name, levels, *args): return call(Stuck(('const', name, levels), ()), *args)
def telescope(steps, end, xs=()):
    "A function type.  Each step makes the type of an argument from the arguments before it, and `end` the result."
    return Pi(steps[0](xs), lambda v: telescope(steps[1:], end, xs + (v,))) if steps else end(xs)

def written(v):
    "v as it stands, with nothing computed: its head and its arguments."
    args = ()
    while type(v) is Later:
        t, env, levels = v.term, v.env, v.levels
        while t[0] == 'app': args, t = (later(t[2], env, levels),) + args, t[1]
        if t[0] == 'var': v = lookup(env, t[1])
        elif t[0] == 'call': args, v = t[2] + args, t[1]
        elif t[0] == 'const': return Stuck((*t[:2], tuple(put(l, levels) for l in t[2])), args)
        else: return Stuck((t[0], None), args)
    if type(v) is Stuck: return Stuck(v.head, v.args + args)
    return Stuck(('forall' if type(v) is Pi else None, None), args)

def mentions(v, name):
    "Does the constant `name` occur in v as it stands?"
    def walk(t, depth):
        if t[0] == 'const': return t[1] == name
        if t[0] == 'var': return t[1] >= depth and mentions(lookup(v.env, t[1] - depth), name)
        if t[0] == 'lit': return name == 'Nat'
        if t[0] == 'proj': return t[1] == name or walk(t[3], depth)
        return t[0] != 'sort' and any(walk(p, depth + (UNDER.get(t[0]) == i)) for i, p in enumerate(t[1:], 1))
    if type(v) is Number: return name == 'Nat'
    if type(v) is Later and v.term[0] == 'field': return v.term[1] == name or mentions(v.term[3], name)
    if type(v) is Later and v.term[0] != 'call': return walk(v.term, 0)
    if type(v) is Later: return any(mentions(p, name) for p in (v.term[1], *v.term[2]))
    if type(v) is Stuck: return (v.head[1] == name or v.head[0] == 'proj' and mentions(v.head[3], name)
                                     or any(mentions(a, name) for a in v.args))
    return type(v) is not Sort and any(mentions(u, name) for u in v.uses)

def uniform(t, name, own, nparams, depth=0):
    "Is `name` applied to just its own levels and parameters wherever it is written in t?"
    args, head = [], t
    while head[0] == 'app': args, head = [head[2]] + args, head[1]
    if head[:2] == ('const', name):
        return (head[2] == own and args[:nparams] == [('var', depth - 1 - i) for i in range(nparams)] and nparams <= depth
                and all(uniform(a, name, own, nparams, depth) for a in args[nparams:]))
    if t[0] == 'proj': return uniform(t[3], name, own, nparams, depth)
    return t[0] in ('var', 'sort', 'const', 'lit') or all(
        uniform(p, name, own, nparams, depth + (UNDER.get(t[0]) == i)) for i, p in enumerate(t[1:], 1))

# ---- The checker -------------------------------------------------------------------------

QUOTIENT = read('''
(Quot (u) (forall ((A (Sort u))) (-> (-> A A Prop) (Sort (max 1 u)))))
(Quot.mk (u) (forall ((A (Sort u)) (r (-> A A Prop))) (-> A ((@ Quot u) A r))))
(Quot.lift (u v) (forall ((A (Sort u)) (r (-> A A Prop)) (B (Sort v)) (f (-> A B)))
  (-> (forall ((a A) (b A)) (-> (r a b) ((@ Eq v) B (f a) (f b)))) ((@ Quot u) A r) B)))
(Quot.ind (u) (forall ((A (Sort u)) (r (-> A A Prop)) (P (-> ((@ Quot u) A r) Prop)))
  (-> (forall ((a A)) (P ((@ Quot.mk u) A r a))) (forall ((q ((@ Quot u) A r))) (P q)))))''')
EQUALITY = read('(forall ((A (Sort u))) (-> A A Prop)) (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))')

class Checker:
    """declared: name -> a record.  Its type and value are functions of the levels; value is None if the
    constant does not unfold.  Its rule is None, or a number of arguments and a function that takes the
    levels and so many arguments, and answers what they compute to or None."""
    def __init__(self): self.declared, self.numbers, self.strict = {}, itertools.count(), False

    def judge(self, x):
        "What the rules say to the declaration x: ok, refused or slow; and why."
        self.steps, before, self.declared = 300000, self.declared, dict(self.declared)
        try: self.add(*declaration(x)); return 'ok', ''
        except Refused as e: answer = 'refused', str(e)
        except (Slow, RecursionError): answer = 'slow', ''
        self.declared = before
        return answer

    # Computing

    def fresh(self, ty): return Stuck(('var', next(self.numbers), ty), ())

    def step(self):
        self.steps -= 1
        if self.steps < 0: raise Slow

    def core(self, v):
        "v, computed until its outermost form is known or a definition stands in front."
        if type(v) is not Later: return v
        if v.value is None:
            self.step()
            v.value = self.run(v.term, v.env, v.levels)
        return v.value

    def force(self, v):
        "v, computed until its outermost form is known."
        v = self.core(v)
        while type(v) is Stuck and v.more: v = self.core(v.more)
        return v

    def run(self, t, env, levels):
        args = []                                               # the first one is at the end
        while True:
            if t[0] == 'app': args.append(later(t[2], env, levels)); t = t[1]
            elif t[0] == 'let': env, t = (later(t[2], env, levels), env), t[3]
            elif t[0] == 'fun' and args: env, t = (args.pop(), env), t[2]
            else: break
        if t[0] == 'var': return self.apply(lookup(env, t[1]), args)
        if t[0] == 'call': return self.apply(t[1], args + list(reversed(t[2])))
        if t[0] == 'sort': return Sort(put(t[1], levels))
        if t[0] == 'lit': return Number(t[1])
        if t[0] in ('proj', 'field'):
            v = self.force(later(t[3], env, levels) if t[0] == 'proj' else t[3])
            fields = self.fields(v)
            return self.apply(Stuck(('proj', *t[1:3], v), ()) if fields is None else fields[t[2]], args)
        if t[0] == 'const':
            d, own = self.declared[t[1]], tuple(put(l, levels) for l in t[2])
            return self.apply(Stuck(('const', t[1], own), (), d.value and d.value(own)), args)
        body, uses = lambda v: later(t[2], (v, env), levels), (Later(t, env, levels),)
        return Lam(body, uses) if t[0] == 'fun' else Pi(later(t[1], env, levels), body, uses)

    def apply(self, f, args):
        f = self.core(f)
        while args:
            if type(f) is Lam: f = self.core(f.body(args.pop())); continue
            if f.more: return Stuck(f.head, f.args + tuple(reversed(args)), call(f.more, *reversed(args)))
            f = Stuck(f.head, f.args + (args.pop(),))
            rule = f.head[0] == 'const' and self.declared[f.head[1]].rule
            result = rule[1](f.head[2], f.args) if rule and rule[0] == len(f.args) else None
            if result is not None: f = self.core(result)
        return f

    # Records and numbers

    def fields(self, v):
        "The fields that stand in v, if it is made by a constructor."
        T = self.declared[v.head[1]].made if type(v) is Stuck and v.head[0] == 'const' else None
        return v.args[T.nparams:] if T else None

    def record(self, ty):
        "What is known of the type ty, if it is the inductive type of something."
        d = self.declared[ty.head[1]] if type(ty) is Stuck and ty.head[0] == 'const' else None
        return d.info if d and d.info and d.info.name == ty.head[1] else None

    def field_type(self, ty, v, i):
        "The type of field number i of v, which has the type ty."
        T = self.record(ty)
        given = ty.args[:T.nparams] + tuple(field(T.name, j, v) for j in range(i))
        return self.behind(self.declared[T.constructors[0][0]].type(ty.head[2]), given).dom

    def opened_number(self, v):
        "A number as its constructor makes it."
        if type(v) is not Number: return v
        return Stuck(('const', 'Nat.succ', ()), (Number(v.n - 1),)) if v.n else Stuck(('const', 'Nat.zero', ()), ())

    # Comparing

    def type_of(self, head):
        if head[0] == 'const': return self.declared[head[1]].type(head[2])
        if head[0] == 'var': return head[2]
        return self.field_type(self.behind(self.type_of(head[3].head), head[3].args), *head[:1:-1])
    def behind(self, ty, args):
        "What is left of the function type ty when these arguments are given."
        for a in args: ty = self.force(ty).cod(a)
        return self.force(ty)

    def level_of(self, ty):
        "The level of the sort in which the type ty lives."
        ty = self.force(ty)
        if type(ty) is Sort: return ('succ', ty.level)
        if type(ty) is Stuck: return self.behind(self.type_of(ty.head), ty.args).level
        l = self.level_of(ty.cod(self.fresh(ty.dom)))
        return 0 if is_zero(l) else ('imax', self.level_of(ty.dom), l)

    def meet(self, a, b):
        """Replace the definitions in front of a and b, the higher one first.  If this comes to one definition with
        equal arguments, the answer is None: they are equal.  This is more than a short cut.  A proof is never run,
        so two calls of f with two proofs are equal, but one may compute to a number and the other to nothing."""
        height = lambda v: self.declared[v.head[1]].height if type(v) is Stuck and v.more else 0
        a, b = self.core(a), self.core(b)
        while height(a) or height(b):
            if height(a) == height(b) and self.same_call(a, b): return None
            a, b = (self.core(v.more) if height(v) >= height(other) else v for v, other in ((a, b), (b, a)))
        return a, b

    def same(self, a, b, ty):
        "Are a and b, two values of type ty, equal by computing?"
        self.step()
        ty = self.force(ty)
        if a is b or type(ty) is not Sort and not self.strict and is_zero(self.level_of(ty)): return True
        T = self.record(ty)
        if T and T.eta:                                         # each is the record of its fields
            a, b = self.meet(a, b) or (None, None)
            return a is b or self.same_call(a, b) or all(
                self.same(field(T.name, i, a), field(T.name, i, b), self.field_type(ty, a, i)) for i in range(T.constructors[0][1]))
        if type(ty) is not Pi: return self.same_type(a, b)
        x, (f, g) = self.fresh(ty.dom), self.meet(a, b) or (None, None)
        if f is g or type(f) is type(g) is Stuck and self.same_call(f, g): return True
        return self.same(call(f, x), call(g, x), ty.cod(x))

    def same_type(self, a, b):
        "The same for two types, and for two values whose type is neither a sort nor a function type."
        self.step()
        a, b = self.meet(a, b) or (None, None)
        if a is b: return True
        if type(a) is type(b) is Number: return a.n == b.n
        a, b = self.opened_number(a), self.opened_number(b)
        if type(a) is not type(b): return False
        if type(a) is Sort: return same_level(a.level, b.level)
        if type(a) is Stuck: return self.same_call(a, b)
        x = self.fresh(a.dom)
        return self.same_type(a.dom, b.dom) and self.same_type(a.cod(x), b.cod(x))

    def same_call(self, a, b):
        "The same variable, constant or field with equal arguments?"
        f, g = a.head, b.head
        if f[:2] != g[:2] or len(a.args) != len(b.args): return False
        if f[0] == 'const' and not all(map(same_level, f[2], g[2])): return False
        if f[0] == 'proj':
            if f[2] != g[2] or not self.same_type(*(self.behind(self.type_of(h[3].head), h[3].args) for h in (f, g))): return False
            if not self.same_call(f[3], g[3]): return False
        return self.same_all(self.type_of(f), a.args, b.args)

    def same_all(self, ty, xs, ys):
        for x, y in zip(xs, ys):
            ty = self.force(ty)
            if not self.same(x, y, ty.dom): return False
            ty = ty.cod(x)
        return True

    # Types of terms.  env has the values of the variables, types has their types.

    def infer(self, t, env, types, check=True):
        "The type of t.  Without `check` it is known that t has one."
        kind = t[0]
        if kind == 'var': return lookup(types, t[1])
        if kind in ('sort', 'const') and check:
            if not set().union(*map(parameters, t[2] if kind == 'const' else t[1:])) <= self.params: refuse('undeclared level')
        if kind == 'sort': return Sort(('succ', t[1]))
        if kind == 'const':
            d = self.declared.get(t[1]) or refuse('unknown constant ' + write(t[1]))
            return d.type(t[2]) if len(d.params) == len(t[2]) else refuse('wrong number of levels')
        if kind == 'app':
            f = self.force(self.infer(t[1], env, types, check))
            if type(f) is not Pi: refuse('not a function')
            if check: self.check(t[2], f.dom, env, types)
            return f.cod(later(t[2], env))
        if kind == 'lit':
            if check and not self.standard_numbers(): refuse('no standard numbers')
            return const('Nat', ())
        if kind == 'proj':
            ty = self.force(self.infer(t[3], env, types, check))
            T = self.record(ty)
            if not T or T.name != t[1] or not T.projections or t[2] >= T.constructors[0][1]: refuse('no such field')
            return self.field_type(ty, later(t[3], env), t[2])
        first = later(t[1], env)
        l = self.sort(t[1], env, types, check) if check or kind == 'forall' else None
        if kind == 'let':
            if check: self.check(t[2], first, env, types)
            return self.infer(t[3], (later(t[2], env), env), (first, types), check)
        inside = (self.fresh(first), env), (first, types)
        if kind == 'forall': return Sort(('imax', l, self.sort(t[2], *inside, check)))
        if check: self.infer(t[2], *inside)
        return Pi(first, lambda v: self.infer(t[2], (v, env), (first, types), False))

    def check(self, t, ty, env, types):
        want = self.force(ty) if t[0] == 'fun' else None
        if type(want) is not Pi: return self.same_type(self.infer(t, env, types), ty) or refuse('type mismatch')
        self.sort(t[1], env, types)
        if not self.same_type(later(t[1], env), want.dom): refuse('type mismatch')
        x = self.fresh(want.dom)
        self.check(t[2], want.cod(x), (x, env), (want.dom, types))

    def sort(self, t, env, types, check=True):
        s = self.force(self.infer(t, env, types, check))
        return s.level if type(s) is Sort else refuse('not a type')

    # Declarations

    def add(self, kind, *parts):
        if kind == 'quotient': return self.quotient()
        if kind == 'inductive': return self.inductive(*parts)
        name, params, ty, *value = parts
        l = self.header(name, params, ty)
        if kind == 'theorem' and not is_zero(l): refuse('not a proposition')
        for v in value: self.check(v, Later(ty), None, None)
        self.declare(name, params, ty, *value[:kind == 'def'])

    def standard_numbers(self):
        "Is Nat what everybody means by it?"
        T, N = self.declared.get('Nat') and self.declared['Nat'].info, const('Nat', ())
        return (T and [c[0] for c in T.constructors] == ['Nat.zero', 'Nat.succ'] and not T.params
                and self.same_type(self.declared['Nat'].type(()), Sort(1)) and self.same_type(self.declared['Nat.zero'].type(()), N)
                and self.same_type(self.declared['Nat.succ'].type(()), Pi(N, lambda v: N)))

    def declare(self, name, params, ty, value=None, rule=None, info=None, made=None):
        at = lambda t: t and lru_cache(None)(lambda levels: Later(t, None, dict(zip(params, levels))))
        used = lambda t: (self.declared[t[1]].height if t[0] == 'const' else
                          max((used(p) for p in t[1:] if type(p) is tuple), default=0) if t[0] != 'sort' else 0)
        self.declared[name] = Record(params=params, type=at(ty), value=at(value), rule=rule, info=info, made=made,
                                     height=1 + used(value) if value else 0)

    def header(self, name, params, ty):
        "What every declaration must pass.  Answers the level of its type."
        if type(name) is not str: refuse('not a name')
        if name in self.declared: refuse('already declared')
        if type(params) is not list or any(type(p) is not str for p in params): refuse('not a list of names')
        if len(set(params)) < len(params): refuse('a level parameter given twice')
        self.params = set(params)
        return self.sort(ty, None, None)

    def opened(self, ty, k=-1):
        "Variables for the first k arguments of the function type ty, or for all of them; and the type behind."
        xs, ty = (), self.force(ty)
        while type(ty) is Pi and len(xs) != k:
            xs += (self.fresh(ty.dom),)
            ty = self.force(ty.cod(xs[-1]))
        return xs, ty

    def inductive(self, name, params, nparams, ty, constructors, claims):
        self.header(name, params, ty)
        if type(nparams) is not int or nparams < 0: refuse('not a number of parameters')
        if name + '.rec' in self.declared: refuse('already declared')
        ps, rest = self.opened(Later(ty), nparams)
        js, result = self.opened(rest)
        if len(ps) < nparams: refuse('fewer arguments than parameters')
        if type(result) is not Sort: refuse('not a type')
        T = Record(name=name, params=params, nparams=nparams, nindices=len(js), level=result.level, constructors=[],
                   projections=False, eta=False)                # nothing is known yet
        self.declare(name, params, ty, info=T)                  # constructors: (name, fields, which are recursive)
        proposition, never, large, seems_recursive = is_zero(T.level), at_most(1, T.level), False, False
        for c, cty in constructors:
            self.header(c, params, cty)
            if c in [name + '.rec'] + [other[0] for other in T.constructors]: refuse('already declared')
            if not uniform(cty, name, tuple(params), nparams): refuse('other parameters')    # check_uniform_ind_occs
            v, recursive, i = Later(cty), [], 0
            for p in ps:
                if written(v).head[0] != 'forall': refuse('hidden parameter')                # check_constructors
                v = self.force(v)
                if type(v) is not Pi or not self.same_type(v.dom, p.head[2]): refuse('not the parameters')
                if mentions(v.dom, name): refuse('other parameters')    # Lean lets some pass: um8 in corpus-bad.scm
                v = v.cod(p)
            while written(v).head[0] == 'forall':
                v = self.force(v)
                if not at_most(self.level_of(v.dom), T.level): large = proposition or refuse('field too large')
                if self.is_recursive(v.dom, T, ps): recursive.append(i)
                seems_recursive = seems_recursive or mentions(v.dom, name)
                v, i = v.cod(self.fresh(v.dom)), i + 1
            if not self.is_own(written(v), T, ps): refuse('does not make its own type')
            T.constructors.append((c, i, recursive))
        for c, cty in constructors: self.declare(c, params, cty, made=T)
        only = T.constructors[0] if len(constructors) == 1 else None
        T.k = bool(only) and proposition and only[1] == 0
        T.features, has = [], lambda feature: feature in T.features
        def may(feature, right, wanted=True):
            if feature in claims if claims is not None else right and wanted:
                T.features.append(feature) if right else refuse('claims too much')
        if large and claims is not None and 'impredicative' not in claims: refuse('field too large')
        may('impredicative', proposition, bool(large))
        may('K', T.k)
        may('projections', bool(only) and not js and not has('impredicative'))
        may('eta', has('projections') and not seems_recursive)                              # is_rec
        may('large-elimination', not has('impredicative') and (never or not constructors or has('K') or has('eta')))
        if not set(claims or ()) <= set(T.features): refuse('no such feature')
        T.k, T.projections, T.eta, T.large = map(has, ('K', 'projections', 'eta', 'large-elimination'))
        self.recursor(T)

    def is_own(self, v, T, ps):
        "Is v the type T with its own levels and parameters, and does T not occur in the indices?"
        own = Stuck(('const', T.name, tuple(T.params)), ps)
        return (len(v.args) == T.nparams + T.nindices and self.same_call(own, Stuck(v.head, v.args[:T.nparams]))
                and not any(mentions(a, T.name) for a in v.args[T.nparams:]))

    def is_recursive(self, ty, T, ps):
        "Is a field of type ty recursive?  Refuse it if T stands where it may not."
        ty = self.force(ty)
        while type(ty) is Pi:
            if mentions(ty.dom, T.name): refuse('the type to the left of an arrow')
            ty = self.force(ty.cod(self.fresh(ty.dom)))
        return mentions(ty, T.name) and (self.is_own(ty, T, ps) or refuse('the type in a wrong place'))

    def recursor(self, T):
        "Declare T's recursor.  Its type and its rule look at the types of the constructors to see what to do."
        n, k, name = T.nparams, T.nparams + 1 + len(T.constructors), T.name + '.rec'    # k: parameters, motive, minors
        own = lambda levels: levels[1:] if T.large else levels
        after = lambda c, levels, args: self.behind(self.declared[c].type(own(levels)), args)
        def under(ty, v, binder, end):
            "For v, a recursive field of type ty: go under its arguments, and end with its indices."
            ty = self.force(ty)
            if type(ty) is not Pi: return end(ty.args[n:], v)
            return binder(ty.dom, lambda x: under(ty.cod(x), call(v, x), binder, end), v)
        def goal(fixed, c, levels, fs):
            "What the motive says about the constructor c with these fields."
            return call(fixed[n], *after(c, levels, fixed[:n] + fs).args[n:], const(c, own(levels), *fixed[:n], *fs))
        def hypothesis(fixed, c, levels, j):
            return lambda fs: under(after(c, levels, fixed[:n] + fs[:j]).dom, fs[j],
                                    lambda dom, cod, _: Pi(dom, cod), lambda js, v: call(fixed[n], *js, v))
        def type_(levels):
            arguments = lambda c, count, skip: [lambda xs: after(c, levels, xs[:n] + xs[skip:]).dom] * count
            major = lambda skip: lambda xs: const(T.name, own(levels), *xs[:n], *xs[skip:])
            motive = lambda ps: telescope([lambda js, s=s: s(ps + js) for s in arguments(T.name, T.nindices, n) + [major(n)]],
                                          lambda _: Sort(levels[0] if T.large else 0))
            minor = lambda c, count, recursive: lambda xs: telescope(
                [lambda fs, s=s: s(xs[:n] + fs) for s in arguments(c, count, n)]
                + [hypothesis(xs, c, levels, j) for j in recursive], lambda fs: goal(xs, c, levels, fs[:count]))
            return telescope(arguments(T.name, n, n) + [motive] + [minor(*c) for c in T.constructors]
                             + arguments(T.name, T.nindices, k) + [major(k)], lambda xs: call(xs[n], *xs[k:]))
        def reduct(fixed, i, levels, fs):
            c, _, recursive = T.constructors[i]
            return call(fixed[n + 1 + i], *fs, *(
                under(after(c, levels, fixed[:n] + fs[:j]).dom, fs[j], lambda dom, body, v: Lam(body, (v, *fixed)),
                      lambda js, v: const(name, levels, *fixed, *js, v)) for j in recursive))
        def rule(levels, args):
            fixed, js, major = args[:k], args[k:-1], args[-1]
            if T.k and self.same_all(self.declared[T.name].type(own(levels)), fixed[:n] + js,
                                     after(T.constructors[0][0], levels, fixed[:n]).args): return reduct(fixed, 0, levels, ())
            if not is_zero(put(T.level, dict(zip(T.params, own(levels))))): major = self.force(major)   # a proof is never run
            if T.eta and written(major).head[:2] != ('const', T.constructors[0][0]):
                return reduct(fixed, 0, levels, tuple(field(T.name, i, major) for i in range(T.constructors[0][1])))
            head, given, _ = written(self.opened_number(major))
            for i, (c, _, _) in enumerate(T.constructors):
                if head[:2] == ('const', c): return reduct(fixed, i, levels, given[n:])
        T.goal, T.reduct, T.after = goal, reduct, after
        self.declared[name] = Record(params=[None] * T.large + T.params, type=lru_cache(None)(type_), value=None, info=T, made=None,
                                     rule=(k + T.nindices + 1, rule) if T.large else None, height=0)

    def quotient(self):
        """Declare the four constants of the quotients.  Lean also wants the types of Eq and of its constructor
        written exactly as above, and lets one ask for the quotients twice.  This checker and the kernel do not."""
        eq = self.declared.get('Eq')
        if not eq or not eq.info or len(eq.info.constructors) != 1 or len(eq.params) != 1: refuse('no standard equality')
        refl, self.params = eq.info.constructors[0][0], {'u'}
        if refl != 'Eq.refl': refuse('no standard equality')    # check_eq_type in quot.cpp takes any name
        for name, ty in zip(('Eq', refl), EQUALITY):
            if not self.same_type(self.declared[name].type(('u',)), Later(term(ty))): refuse('no standard equality')
        def rule(levels, args):
            q = self.force(args[-1])
            return call(args[3], q.args[2]) if q.head[:2] == ('const', 'Quot.mk') else None
        for name, params, ty in QUOTIENT:
            if name in self.declared: refuse('already declared')
            self.declare(name, params, term(ty), rule={'Quot.lift': (6, rule), 'Quot.ind': (5, rule)}.get(name))

    def compare(self, constant):
        """Is this constant, which the kernel made by itself, the one that these rules make?  Answers what
        is different, or None.  Here proofs are compared like everything else."""
        name, params, ty, *more = constant
        d, levels, self.steps, self.strict = self.declared[name], tuple(params), 1000000, True
        try:
            if len(params) != len(d.params) or len(set(params)) < len(params): return 'level parameters'
            if not self.same_type(d.type(levels), Later(term(ty))): return 'type'
            if not more: return None
            T, (numbers, rules, features) = d.info, more
            if numbers != [T.nparams, 1, len(T.constructors), T.nindices, T.k, not at_most(1, T.level),
                           T.eta and T.constructors[0][1]]: return 'numbers'
            if sorted(features) != sorted(T.features): return 'features'
            if [c for c, _ in rules] != [c[0] for c in T.constructors] * T.large: return 'which rules'
            fixed, _ = self.opened(d.type(levels), T.nparams + 1 + len(T.constructors))
            for i, (c, rule) in enumerate(rules):
                fs, _ = self.opened(T.after(c, levels, fixed[:T.nparams]), T.constructors[i][1])
                left, right = call(Later(term(rule)), *fixed, *fs), T.reduct(fixed, i, levels, fs)
                if not self.same(left, right, T.goal(fixed, c, levels, fs)): return 'rule of ' + c
        except (Refused, ValueError) as e: return 'not readable: %s' % e
        except (Slow, RecursionError): return 'too slow to compare'
        finally: self.strict = False

# ---- The kernel, and the comparison ------------------------------------------------------

def run_scheme(lib, *arguments):
    command = OPTIONS['--scheme'].split() + ['-I', lib, *arguments]
    return subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout.decode()

def ask(cases):
    "What the kernel answers to these cases."
    with tempfile.NamedTemporaryFile('w', suffix='.scm') as f:
        f.writelines(write(case) + '\n' for case in cases)
        f.flush()
        out = run_scheme(OPTIONS['--lib'], os.path.join(HERE, 'oracle.scm'), f.name)
    return iter(read(out[:out.rfind('\n') + 1]))

def compare(cases):
    "Print what differs, and count.  A case: (environment, [(label, declaration), ...])."
    cases, checkers, counts, numbers, wrong = list(cases), {}, {}, Counter(), 0
    answers = ask([env, *(d for _, d in ds)] for env, ds in cases)
    for env, ds in cases:
        if env == 'new' or env not in checkers: checkers[env] = Checker()
        for label, d in ds:
            (verdict, why), (said, *more) = checkers[env].judge(d), next(answers, ['nothing'])
            count, different = counts.setdefault(label, Counter()), []
            numbers[label] += 1
            if said == verdict == 'ok':
                different = [checkers[env].compare(constant) for constant in more]
                count['recursors'] += sum(len(constant) > 3 for constant in more)
            elif said != verdict and not ('slow' in (said, verdict) and said in ('ok', 'refused', 'slow')):
                different = ['the kernel says %s, the oracle %s' % (write([said] + more[:said != 'ok']), write([verdict, why]))]
            count[said if said == verdict else 'different' if different else 'slow for one of them'] += 1
            for what in filter(None, different):
                wrong += 1
                print('DIFFERENT, %s, number %d, in %s: %s\n  %s' % (label, numbers[label], env, what, write(d)))
    for label, count in counts.items():
        print(label + ': ' + ', '.join('%d %s' % (n, what) for what, n in sorted(count.items()) if n))
    print('%d differences' % wrong)
    return wrong

def compare_levels(seed, count):
    r, equal, wrong = random.Random(seed), 0, 0
    def some(n):
        if n < 2: return r.choice(('u', 'v', 'w', 0, 1, 2))
        kind, left = r.choice(('succ', 'max', 'imax', 'imax')), r.randint(1, n - 1)
        return (kind, some(n - 1)) if kind == 'succ' else (kind, some(left), some(n - left))
    def pair(a, b):
        near = ('max', a, b), ('max', b, a), ('imax', b, a), ('succ', a), ('imax', a, a), put(a, {'u': 'v'})
        return a, r.choice((b, b) + near)
    def below(a, b):
        "Is a <= b for every choice of numbers up to one that is large enough?"
        names = sorted(parameters(a) | parameters(b))
        choices = itertools.product(range(size(a) + size(b) + 3), repeat=len(names))
        return all(number(a, at) <= number(b, at) for at in (dict(zip(names, numbers)) for numbers in choices))
    pairs = [pair(some(r.randint(1, 7)), some(r.randint(1, 7))) for _ in range(count)]
    for (a, b), said in itertools.zip_longest(pairs, ask(('levels', a, b) for a, b in pairs)):
        truth, mine = [below(a, b), below(b, a)], [at_most(a, b), at_most(b, a)]
        equal += all(truth)
        if said != truth + [all(truth)] or mine != truth:
            wrong += 1
            print('DIFFERENT: %s %s\n  by trying: %s, the kernel: %s, the oracle: %s' % (write(a), write(b), truth, said, mine))
    print('%d pairs of levels, %d of them equal\n%d differences' % (count, equal, wrong))
    return wrong

# ---- Declarations changed at random ------------------------------------------------------
# This part works on core notation, where a variable has a name.

BINDERS = 'fun', 'forall', 'let'
FEATURES = 'impredicative', 'K', 'projections', 'eta', 'large-elimination'

def put_names(x, new):
    "x with other terms or levels for some of the names in it."
    if type(x) is not list: return new.get(x, x) if type(x) is str else x
    if x and x[0] in BINDERS: new = {n: y for n, y in new.items() if n not in [b[0] for b in x[1]]}
    return [put_names(y, new) for y in x]

def places(x, scope={}, path=()):
    "Every term in the term x, the variables around it with their types, and the way to it."
    yield x, scope, path
    if type(x) is not list or x[0] in ('@', 'Sort', 'Type', 'lit'): return
    if x[0] in BINDERS:
        for i, b in enumerate(x[1]):
            for j in range(1, len(b)): yield from places(b[j], scope, path + (1, i, j))
            scope = {**scope, b[0]: b[1]}
    for i in range(2 if x[0] in BINDERS else 3 if x[0] == 'proj' else x[0] == '->', len(x)): yield from places(x[i], scope, path + (i,))

def replace(x, path, new):
    return x[:path[0]] + [replace(x[path[0]], path[1:], new)] + x[path[0] + 1:] if path else new

def unclaimed(d): return d[2] if type(d) is list and len(d) == 3 and d[0] == 'claims' and type(d[2]) is list and d[2] else d

def known(ds):
    "What these declarations declare: name -> (parameters, type, value or None)."
    table = {}
    for d in map(unclaimed, ds):
        try: readable = declaration(d) != ['quotient'] and type(d[1]) is str and type(d[2]) is list
        except Refused: readable = False
        if readable and d[0] != 'inductive': table[d[1]] = d[2], d[3], d[4] if d[0] == 'def' else None
        elif readable: table.update({c: (d[2], t, None) for c, t in [[d[1], d[4]]] + d[5:] if type(c) is str})
    return table

def records(ds):
    "Those that may be types of records: name -> (constructor, parameters, how many fields)."
    def arguments(t):
        if type(t) is not list or t[:1] not in (['->'], ['forall']): return 0
        return len(t) - 2 if t[0] == '->' else len(t[1]) + arguments(t[2])
    return {d[1]: (d[5][0], d[3], arguments(d[5][1]) - d[3]) for d in map(unclaimed, ds) if known([d]) and d[0] == 'inductive' and len(d) == 6}

class Changes:
    def __init__(self, seed, good, bad, paradox, ladder):
        self.random, self.start = random.Random(seed), {'good': good, 'ladder': ladder}
        self.pick, self.tables = self.random.choice, {'good': known(good), 'ladder': known(ladder), 'new': {}}
        single = lambda ds: [[d] for d in ds if d != ['quotient']]
        self.groups = (('good', single(good)), ('good', [e[1:] for e in bad]), ('ladder', single(ladder)),
                       ('new', [e[2:] for e in paradox]))

    def cases(self, count):
        "Two corpora as they are, and then so many cases with a change in one declaration."
        for env, ds in self.start.items(): yield env, [('not changed', d) for d in ds]
        for i in range(count):
            (env, group), = self.random.choices(self.groups, (50, 20, 15, 15))
            ds = self.pick(group)
            for name in known(ds) if env != 'new' and self.random.random() < .97 else ():       # they stand there already
                if name.endswith('.rec'): continue              # this goes with the type
                ds = read(re.sub(r'(?<=[ (])%s(?=[ .)])' % re.escape(name), '%s%d' % (name, i), write(ds)))[0]
            self.known, self.records = {**self.tables[env], **known(ds)}, {**records(self.start.get(env, ())), **records(ds)}
            at = max(self.random.randrange(len(ds)), self.random.randrange(len(ds)))
            d = ds[at]
            for _ in range(self.pick((1, 1, 1, 2, 3))): d = self.change(d) if known([d]) else d
            yield env, [('next to it', x) for x in ds[:at]] + [('changed', d)] + [('next to it', x) for x in ds[at + 1:]]

    def change(self, d):
        "The declaration d with one thing changed."
        if d[0] == 'claims':
            if self.random.random() < .7: return d[:2] + [self.change(d[2])]
            return [d[0], [f for f in FEATURES if (f in d[1]) != (self.random.random() < .2)], d[2]]
        if d[0] == 'inductive' and self.random.random() < .15:
            return ['claims', self.random.sample(FEATURES, self.random.randrange(6)), d]
        self.params, inductive = [p for p in d[2] if type(p) is str], d[0] == 'inductive'
        at = self.pick([(4,)] + [(i, 1) for i in range(5, len(d))] if inductive else [(i,) for i in range(3, len(d))])
        self.parts = list(places(d[at[0]][1] if inductive and at[1:] else d[at[0]]))
        x, scope, path = self.pick(self.parts)
        chance = self.random.random()
        special = [p for p in self.parts if type(p[0]) is int or self.record_of(p[0], p[1])] if chance > .75 else []
        if special:
            x, scope, path = self.pick(special)
            return replace(d, at + path, self.equal(x, scope))
        if chance < .1: return self.frame(d, x)
        return replace(d, at + path, self.equal(x, scope) if chance < .64 else self.other(x, scope))

    def frame(self, d, x):
        "d with a change in something that is not a term.  x is one of its terms."
        kind, name, params, *rest = d
        another = self.pick(list(self.known))
        changes = [[kind, another, params] + rest]
        changes += [[kind, name, ps] + rest for ps in (params + ['w'], params[1:], params + params[:1])]
        if kind != 'inductive':
            changes += [[k, name, params] + (rest + [x])[:2 - (k == 'axiom')] for k in ('axiom', 'def', 'theorem')]
            return self.pick(changes)
        nparams, ty, *cs = rest
        changes += [[kind, name, params, n] + rest[1:] for n in (nparams + 1, nparams - 1)]
        for c, t in cs[-1:]:
            for new in [], [[c, t]], [[c + '2', t]], [[another, t]], [[name + '.rec', t]]:
                changes += [d[:-1] + new, d + new]
            changes.append(d[:5] + cs[::-1])
        return self.pick(changes)

    def type_of(self, x, scope):
        "The type of a variable or constant."
        name, *ls = x[1:] if type(x) is list and x[0] == '@' else [x]
        if type(name) is not str: return None
        params, ty, _ = self.known.get(name, ((), None, None)) if name not in scope else ((), scope[name], None)
        return put_names(ty, dict(zip(params, ls))) if len(params) == len(ls) else None

    def record_of(self, x, scope):
        "If x is a variable or constant whose type may be a type of records: that type's name, levels and arguments."
        ty = self.type_of(x, scope)
        head, *given = ty if type(ty) is list and ty else [ty]
        T, *levels = head[1:] if type(head) is list and head[:1] == ['@'] else [head]
        return (T, levels, given) if type(T) is str and T in self.records else None

    def level(self):
        return self.pick([0, 0, 1, 1, 2] + 3 * self.params + [[kind, 1, p] for p in self.params for kind in ('max', 'imax')])

    def atom(self, scope, ty=None):
        "A variable, of this type if there is one; or a constant, or a sort."
        near = [y for y, _, _ in self.parts if type(y) is str or type(y) is list and y[0] == '@']
        if self.random.random() < .1: return ['lit', self.random.randrange(4)]
        if scope and self.random.random() < .5: return self.pick([v for v in scope if scope[v] == ty] or list(scope))
        if near and self.random.random() < .6: return self.pick(near)
        name = self.pick(list(self.known))
        return self.pick(3 * [['@', name] + [self.level() for _ in self.known[name][0]]] + [['Sort', self.level()]])

    def equal(self, x, scope):
        "Another term, which ought to be equal to x by computing."
        z, ty, y = 'z%d' % self.random.randrange(100), self.type_of(x, scope), self.atom(scope)
        if type(x) is int or type(x) is list and x[0] == 'lit':
            n = x if type(x) is int else x[1]
            return self.pick([['lit', n], ['Nat.succ', ['lit', n - 1]] if n else 'Nat.zero', n])
        record = self.record_of(x, scope)
        if record and self.random.random() < .7:                # it is the record of its fields
            T, levels, given = record
            c, nparams, nfields = self.records[T]
            fields = [['proj', T, i, x] for i in range(nfields)]
            made = [['@', c] + levels] + given[:nparams] + fields
            z = 'z%d' % self.random.randrange(100)
            return self.pick([made, made, made[:-1] + [self.equal(made[-1], scope)] if fields else made,
                              ['let', [[z, ty, x]], made[:1] + given[:nparams] + [f[:3] + [z] for f in fields]]])
        A, a, body = self.pick([(ty, x, z), (self.type_of(y, scope), y, x), (None, None, None)])
        if A: return self.pick([[['fun', [[z, A]], body], a], ['let', [[z, A, a]], body]])
        if type(ty) is list and ty[0] in ('forall', '->'):
            return ['fun', [[z, ty[1] if ty[0] == '->' else ty[1][0][1]]], [x, z]] if ty[1:] and ty[1] else x
        name, *ls = x[1:] if type(x) is list and x[0] == '@' else [x]
        if type(name) is str and name not in scope and name in self.known and self.known[name][2]:
            return put_names(self.known[name][2], dict(zip(self.known[name][0], ls)))
        return self.other_level(x, lambda l: [['max', l, l], ['max', 0, l], ['imax', 1, l], ['imax', l, l],
                                              ['max', l, ['imax', 1, l]]])

    def other_level(self, x, choices):
        if x in ('Prop', 'Type'): x = ['Sort', int(x == 'Type')]
        at = range(1 + (x[0] == '@'), len(x)) if type(x) is list and x[0] in ('Sort', 'Type', '@') else ()
        i = self.pick(at) if at else 0
        return x[:i] + [self.pick(choices(x[i]))] + x[i + 1:] if at else x

    def other(self, x, scope):
        "Another term in the place of x."
        what, (y, there, _) = self.random.randrange(7), self.pick(self.parts)
        if type(x) is list and x[0] == 'proj' and self.random.random() < .5:
            return self.pick([x[:2] + [x[2] + 1, x[3]], x[:2] + [max(0, x[2] - 1), x[3]], ['proj', self.pick(list(self.known))] + x[2:], x[3]])
        if what == 6 and self.records: return ['proj', self.pick(list(self.records)), self.random.randrange(3), self.pick([x, self.atom(scope)])]
        if what == 0: return self.atom(scope, self.type_of(x, scope))
        if what == 1: return put_names(y, {v: self.pick(list(scope)) for v in there if v not in scope}) if scope else y
        if what == 2: return ['->', self.pick([x, self.atom(scope)]), x]
        if type(x) is not list or x[0] in ('Sort', 'Type', '@') and what < 5:
            m = self.level()
            return self.other_level(x, lambda l: [['succ', l], m, ['max', l, m], ['imax', m, l]])
        if x[0] in ('fun', 'forall'):
            other = 'forall' if x[0] == 'fun' else 'fun'
            return self.pick([[other] + x[1:], [x[0], x[1][::-1], x[2]], [x[0], x[1][:-1], x[2]]])
        return self.pick([x[:1] + x[:0:-1], x[:1] + x[2:] + x[1:2], x[:-1], x + [x[-1]]])

# ---- Commands ----------------------------------------------------------------------------

def listed(file, name):
    "The list that a test of the suite defines under this name."
    with open(os.path.join(SUITE, file), encoding='utf-8') as f:
        form, = [x for x in read(f.read()) if x[:2] == ['define', name]]
    return form[-1]

def corpora():
    """What must be accepted, what must be refused, and the proofs of False.  An entry of the second
    is [what is wrong, declaration ...], one of the third [guard, what goes wrong, declaration ...]."""
    paradoxes, first = listed('paradox.scm', 'paradoxes'), {}
    for guard, what, _, *ds in paradoxes:
        if ds[0] != '.': first.setdefault(guard, ds)            # `. guard`: the declarations of that one
    return (listed('check.scm', 'good'), [[e[0]] + e[2:] for e in listed('check.scm', 'bad')],
            [[guard, what] + (first[ds[1]] if ds[0] == '.' else ds) for guard, what, _, *ds in paradoxes])

def in_file(file):
    "The declarations of a file that write-declarations wrote, without its first line."
    with open(file, encoding='utf-8') as f: header, *declarations = read(f.read())
    if header != ['patina-proof', 1]: raise ValueError('not a file of declarations, version 1: ' + file)
    return declarations

def write_ladder(file):
    "Run the ladder of the suite, and write every declaration that it leaves behind to this file."
    with open(os.path.join(SUITE, 'ladder.scm'), encoding='utf-8') as f: text = f.read()
    text, found = re.subn(r'\(srfi 64\)\)', '(srfi 64) (scheme file) (patina proof file))', text, count=1)
    if not found: raise ValueError('ladder.scm does not import (srfi 64) last')
    scheme, *options = OPTIONS['--scheme'].split()
    scheme = os.path.abspath(shutil.which(scheme) or scheme)
    with tempfile.TemporaryDirectory() as tmp:
        program = os.path.join(tmp, 'ladder.scm')
        with open(program, 'w', encoding='utf-8') as f:
            f.write(text + '(call-with-output-file "%s" (lambda (p) (write-declarations (proof-environment) p)))\n'
                    % os.path.abspath(file))
        # It runs in this folder, since SRFI 64 deletes the log of the run before and writes a new one:
        # two runs at once in one folder can stop each other (#1328).
        subprocess.run([scheme, *options, '-I', os.path.join(REPOSITORY, 'lib'), program],
                       cwd=tmp, stdout=subprocess.DEVNULL, check=True)

def ladder():
    "The declarations of the ladder of theorems."
    with tempfile.TemporaryDirectory() as tmp:
        file = os.path.join(tmp, 'declarations.scm')
        write_ladder(file)
        return list(map(from_file, in_file(file)))

def main(arguments):
    while arguments[0].startswith('--'):
        name, _, OPTIONS[name] = arguments.pop(0).partition('=')
    command, *numbers = arguments
    if command == 'levels': return compare_levels(*map(int, numbers))
    (good, bad, paradox), theorems = corpora(), ladder()
    if command == 'changes':
        seed, count = map(int, numbers)
        return compare(Changes(seed, good, bad, paradox, theorems).cases(count))
    return compare([('good', [('good', d) for d in good]), ('ladder', [('ladder', d) for d in theorems])]
                   + [('good', [('bad, before the last', d) for d in e[1:-1]] + [('bad, the last', e[-1])]) for e in bad]
                   + [('new', [('paradox', d) for d in e[2:]]) for e in paradox])

def in_a_deep_thread(main):
    "Run it where Python can call itself often enough, and exit with 1 if it answers something or fails."
    sys.setrecursionlimit(200000)
    threading.stack_size(512 * 1024 * 1024)
    result = []
    thread = threading.Thread(target=lambda: result.append(main()))
    thread.start(); thread.join()
    sys.exit(1 if not result or result[0] else 0)

if __name__ == '__main__':
    in_a_deep_thread(lambda: main(sys.argv[1:] or ['corpus']))
