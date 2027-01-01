"""Random programs in which the names of a macro meet those of its use (#1620).

    python3 scripts/syntax_case/generate.py KIND SEED      print one

Every name comes from a small pool, so names meet often, and every value is made
of quoted symbols that stand in the program once, so an answer says which binding
each reference reached. Nearly every program ends soon, and the model gives up on
one that does not. What the systems are free to do in their own way is kept out:
the order of operands, and a variable that is read before its definition has run.
A name whose meaning changes while it is in use is only in the kind `again`.

Kinds (`KINDS`):
  rules       `syntax-rules` macros without ellipses, in most binding forms, bodies, macros that write macros, literals
  shapes      the same with ellipses, and in the other binding forms: rest parameters, `case-lambda`, `letrec*`, several values
  library     the same, where the macros and half of the code stand in a library
  define      macros that define several names at top level, before and after the references to them
  libraries   one to three libraries, whose procedures use macros that stand anywhere in them
  bodies      the same inside of procedures: a body that defines things in any order, in a program that has names like them
  splicing    the same, with some of the definitions in `splicing-let-syntax` (SRFI 188)
  again       at top level: names that are defined again, as variables and as keywords, standard ones too, by forms of the program and of
              macros, in a `begin` or a splicing form or an expression, and what procedures that named them before find then
  literals    macros of one to three libraries and of the program that ask whether a name is their literal, where the name is bound in some
              of them, in all or in none, with one value everywhere, and is given by hand, by another library's macro or to a macro it makes
  dots        macros of a library and of the program that have `...`, `_` and `etc` in their patterns, where each can be the standard
              one, not imported, imported under another name, a variable, or the ellipsis that the macro or its maker chooses
  once        bodies and `let-syntax` forms that bind a few names, by themselves and by macros which bring some of the names, where in
              one program in eight two of the names are one, which is an error
  procedures  transformers that are procedures: templates in several parts, some of them written by
              procedures of another library or by a macro that is used inside the transformer
  kept        the same, and transformers keep identifiers of their uses for a later call"""
import random
import re
import sys

POOL = ['a', 'b', 'x', 'tmp', 'temp', 'loop', 't', 'v', 'args', 'atom-key', 'dummy', 'list', 'car', 'result', 'key', 'values', '=>']
HEAD = """(define (seq . thunks) (let next ((l thunks)) (cond ((null? l) '()) (else (let ((first ((cdr (cons 0 (head l)))))) (cons first (next (cdr l))))))))
(define (head l) (let ((v (list->vector l))) (vector-ref v 0)))
(define (norm x) (norm* x 3))
(define (norm* x d)
  (cond ((pair? x) (cons (norm* (head (cons (caar (cons x '())) '())) d) (norm* (cdr x) d)))
        ((procedure? x) 'proc)
        ((vector? x) (cond ((= d 0) 'deep) (else (cons 'late (norm* ((vector-ref x 0)) (- d 1))))))
        (else x)))
"""
DEFINABLE = {'list', 'car', 'values', '=>'}
LONGEST = 5000
KINDS = ['rules', 'shapes', 'library', 'define', 'libraries', 'bodies', 'splicing', 'again', 'literals', 'dots', 'once', 'procedures', 'kept']


class Program:
    """Libraries (as text), the forms of a program (as text), what they import beside the standard names, and the import set of those."""
    def __init__(self, libraries, forms, imports=(), base=None):
        self.libraries, self.forms, self.imports, self.base = libraries, forms, list(imports), base

    def text(self):
        """One file, as the model reads it and as an R7RS system does."""
        own = sorted({n for n in DEFINABLE if any(f.startswith(f'(define {n} ') for f in self.forms)}) if self.libraries else []
        base = self.base or (f'(except (scheme base) {" ".join(own)})' if own else '(scheme base)')
        names = ' '.join([base, '(scheme write)', '(scheme cxr)'] + self.imports)
        return '\n'.join([*self.libraries, f'(import {names})', *self.forms]) + '\n'


def library(name, exports, forms, imports=(), own=()):
    """`own`: standard names that the library defines itself, which not every system accepts beside an import."""
    own = sorted(set(own) & DEFINABLE)
    names = ' '.join([f'(except (scheme base) {" ".join(own)})' if own else '(scheme base)', *imports])
    return f'(define-library {name}\n(export {" ".join(exports)})\n(import {names})\n(begin\n' + '\n'.join(forms) + '))'


class Sort:
    """What a macro takes and gives: `gives` is exp, def, mac (defines its first name as a macro, of the sort `inner`) or ask (says whether a name is its literal)."""
    def __init__(self, gives, names, exprs, inner=None):
        self.gives, self.names, self.exprs, self.inner = gives, names, exprs, inner


class Here:
    """What can stand at a place: `names` may be bound and referred to, `exprs` are the pattern variables for expressions, `macros` may be used."""
    def __init__(self, names, exprs=(), macros=None, template=False):
        self.names, self.exprs, self.macros, self.template = list(names), list(exprs), macros or {}, template

    def plus(self, names=(), exprs=(), macros=None):
        return Here(self.names + list(names), self.exprs + list(exprs), {**self.macros, **(macros or {})}, self.template)


class Generator:
    def __init__(self, seed, procedures=0.0, kept=False, assigns=True):
        self.r, self.count, self.used, self.assigns = random.Random(seed), 0, {}, assigns
        self.procedures, self.kept, self.helpers = procedures, kept, []
        self.pool = self.r.sample(POOL, self.r.choice([2, 2, 3, 3, 4]))

    def new(self, prefix):
        self.count += 1
        return f'{prefix}{self.count}'

    def quoted(self):
        return "'" + self.new('q')

    def chance(self, p):
        return self.r.random() < p

    # -- transformers

    def transformer(self, here, d, gives):
        """-> (text, Sort)"""
        names = [self.new('n') for _ in range(self.r.choice([0, 1, 1, 2]) or gives in ('mac', 'ask'))]
        exprs = [self.new('e') for _ in range(self.r.choice([0, 1, 1]))]
        if gives == 'ask':
            return self.asking(here)
        own = [self.r.choice(self.pool) for _ in range(2)]
        if here.template and here.names and self.chance(.4):
            own.append(self.r.choice(here.names))
        inside = Here(names + own, exprs + (here.exprs if self.chance(.3) else []), here.macros, True)
        sort = Sort(gives, len(names), len(exprs))
        pattern = f'(_ {" ".join(names + exprs)})'

        def result(here):
            if gives == 'exp':
                return self.expr(here, max(d, 2) + self.chance(.3))
            if gives == 'def':
                return self.definitions(here, d)
            text, sort.inner = self.transformer(here, max(d - 1, 0), self.r.choice(['exp', 'exp', 'exp', 'ask']))
            return f'(define-syntax {names[0]} {text})'
        if not self.chance(self.procedures):
            return f'(syntax-rules () ({pattern} {result(inside)}))', sort
        kept, before = (self.new('kept'), '') if self.kept and names and self.chance(.7) else (None, '')
        stx = self.new('s')
        code = self.making(inside, self.r.choice([0, 1, 1, 2, 3]), result, names, kept)
        text = f'(lambda ({stx}) (syntax-case {stx} () ({pattern} {code})))'
        return (f'(let (({kept} #f)) {text})' if kept else text), sort

    def asking(self, here):
        """A macro that says whether a name is its literal."""
        literal, other = self.r.choice(here.names if here.template else self.pool), self.new('n')
        yes, no = self.quoted(), self.quoted()
        if literal.startswith('#'):
            literal = self.r.choice(self.pool)
        if not self.chance(self.procedures):
            return f'(syntax-rules ({literal}) ((_ {literal}) {yes}) ((_ {other}) {no}))', Sort('ask', 1, 0)
        stx = self.new('s')
        test = self.r.choice(['free', 'free', 'bound'])
        return (f"(lambda ({stx}) (syntax-case {stx} () ((_ {other}) (cond (({test}-identifier=? #'{other} #'{literal}) #'{yes}) (else #'{no})))))",
                Sort('ask', 1, 0))

    def making(self, here, d, result, names, kept):
        """An expression of a transformer that makes the syntax `result` writes: whole, or with parts that were made before."""
        r = self.r
        if kept:
            old, name = self.new('o'), r.choice(names)
            inner = self.making(here.plus(names=[f'#,{old}'] * 2), d, result, names, None)
            return f"(let (({old} (or {kept} #'{name}))) (set! {kept} #'{name}) {inner})"
        if d <= 0:
            return '#`' + result(here)
        go = lambda here: self.making(here, d - 1, result, names, None)
        plain = lambda: r.choice([n for n in here.names if not n.startswith('#')])
        kind = r.randrange(9)
        part = self.new('p')
        if kind == 0:                       # a part that is made at another depth of the transformer
            return f"(let (({part} #`{self.expr(here, 1)})) {go(here.plus(exprs=[f'#,{part}']))})"
        if kind == 1:
            return f"(let (({part} #'{plain()})) {go(here.plus(names=[f'#,{part}'] * 2))})"
        if kind == 2:
            return f"(with-syntax (({part} #`{self.expr(here, 1)})) {go(here.plus(exprs=[part]))})"
        if kind == 3:                       # a name that stands where another one stood
            return f"(with-syntax (({part} (datum->syntax #'{plain()} '{r.choice(self.pool)}))) {go(here.plus(names=[part] * 2))})"
        if kind == 4:
            return f"(with-syntax ((({part}) (generate-temporaries '(1)))) {go(here.plus(names=[part] * 2))})"
        if kind == 5:                       # a template that a macro writes, which is used inside the transformer
            maker, z = self.new('w'), self.new('z')
            inner = Here(r.choices(self.pool, k=2) + [z, z], here.exprs, here.macros, True)
            return (f"(let-syntax (({maker} (syntax-rules () ((_ {z}) #`{self.expr(inner, 1)}))))"
                    f" (let (({part} ({maker} {plain()}))) {go(here.plus(exprs=[f'#,{part}']))}))")
        if kind == 6:
            test = r.choice(['free', 'bound'])
            return f"(cond (({test}-identifier=? #'{plain()} #'{plain()}) {go(here)}) (else {go(here)}))"
        if kind == 7 and self.helpers:      # a template in a procedure of another library
            helper, arguments = r.choice(self.helpers)
            values = ' '.join(f"#'{plain()}" for _ in range(arguments))
            return f"(let (({part} ({helper} {values}))) {go(here.plus(exprs=[f'#,{part}'] * 2))})"
        return f"(let ((f (lambda () #'{plain()}))) {go(here.plus(names=['#,(f)']))})"

    def helper_library(self):
        """Procedures that make syntax, for the transformers of a program."""
        forms, names = [], []
        for _ in range(self.r.choice([1, 2])):
            name, arguments = self.new('help'), [self.new('g') for _ in range(self.r.choice([1, 2]))]
            here = Here(self.r.choices(self.pool, k=2) + [f'#,{g}' for g in arguments], template=True)
            forms.append(f"(define ({name} {' '.join(arguments)}) #`{self.expr(here, 2)})")
            names.append((name, len(arguments)))
        self.helpers = names
        return library('(help)', [n for n, _ in names] + ['seq', 'norm'], [HEAD, *variables(self), *forms], own=self.pool)

    # -- definitions and bodies

    def late(self, here, d):
        """What a definition gives: nothing that reads a variable that has no value yet. `norm` calls what waits."""
        return self.quoted() if d <= 0 or self.chance(.45) else f'(vector (lambda () {self.expr(here, d)}))'

    def definitions(self, here, d):
        names = sorted(set(here.names))
        self.r.shuffle(names)
        out = [f'(define {n} {self.late(here, d - 1)})' for n in names[:self.r.choice([1, 1, 2])]]
        return out[0] if len(out) == 1 else f'(begin {" ".join(out)})'

    def use(self, here, d, macro):
        sort = here.macros[macro]
        return f"({' '.join([macro] + [self.r.choice(here.names) for _ in range(sort.names)] + [self.expr(here, d - 1) for _ in range(sort.exprs)])})"

    def body(self, here, d):
        out, free = [], sorted(set(here.names))
        self.r.shuffle(free)
        for _ in range(self.r.choice([0, 1, 1, 2, 3])):
            of = lambda gives: [m for m, s in here.macros.items() if s.gives == gives]
            w = self.r.random()
            if w < .35 and free:
                out.append(f'(define {free.pop()} {self.late(here, d - 1)})')
            elif w < .65 or not of('mac') + of('def'):
                m = self.new('m')
                text, sort = self.transformer(here, d - 1, self.r.choice(['exp', 'exp', 'def', 'mac', 'ask']))
                out.append(f'(define-syntax {m} {text})')
                here = here.plus(macros={m: sort})
            elif w < .85 and of('mac'):
                m, new = self.r.choice(of('mac')), self.new('m')
                sort = here.macros[m]
                out.append(f"({' '.join([m, new] + [self.r.choice(here.names) for _ in range(sort.names - 1)] + [self.expr(here, d - 1) for _ in range(sort.exprs)])})")
                here = here.plus(macros={new: sort.inner})
            elif of('def'):
                m = self.r.choice(of('def'))
                sort = here.macros[m]
                if len(free) >= sort.names and not any('#' in n for n in free):
                    out.append(f"({' '.join([m] + [free.pop() for _ in range(sort.names)] + [self.expr(here, d - 1) for _ in range(sort.exprs)])})")
        if self.assigns and self.chance(.2):
            out.append(f'(set! {self.r.choice(here.names)} {self.expr(here, d - 1)})')
        return ' '.join(out + [self.expr(here, d - 1)])

    # -- expressions

    def leaf(self, here):
        exprs = [x for x in here.exprs if self.used.get(x, 0) < 2]
        x = self.r.choice([self.r.choice(here.names) for _ in range(5)] + [self.quoted()] + exprs * 2)
        if x in exprs:
            self.used[x] = self.used.get(x, 0) + 1
        return x

    def expr(self, here, d):
        r = self.r
        name, e = lambda: r.choice(here.names), lambda: self.expr(here, d - 1)
        if d <= 0 or self.chance(.05 if here.template else .12):
            return self.leaf(here)
        macros = [m for m, s in here.macros.items() if s.gives in ('exp', 'ask')]
        if macros and self.chance(.38 if here.template else .55):
            return self.use(here, d, r.choice(macros))
        kind = r.randrange(24)
        if kind < 4:
            return f'(seq (lambda () {e()}) (lambda () {e()}))'
        if kind < 7:
            return f'(let (({name()} {e()})) {self.body(here, d)})'
        if kind == 7:
            return f'(let* (({name()} {e()}) ({name()} {e()})) {e()})'
        if kind == 8:
            return f'((lambda ({name()}) {self.body(here, d)}) {e()})'
        if kind == 9:
            return f'(let {name()} (({name()} {e()})) {e()})'
        if kind == 10:
            k = self.new('k')
            return f'(do (({name()} {e()} {e()}) ({k} 0 (+ {k} 1))) ((= {k} 1) {e()}))'
        if kind == 11 and self.assigns:
            return f'(begin (set! {name()} {e()}) {e()})'
        if kind in (11, 12, 13, 14):
            return f'(let () {self.body(here, d)})'
        if kind < 18:
            pairs, new = [], {}
            for _ in range(r.choice([1, 1, 2])):
                m = self.new('m')
                text, sort = self.transformer(here, d - 1, r.choice(['exp', 'exp', 'ask']))
                pairs.append(f'({m} {text})')
                new[m] = sort
            return f"({r.choice(['let-syntax', 'letrec-syntax'])} ({' '.join(pairs)}) {self.expr(here.plus(macros=new), d - 1)})"
        if kind == 18:
            return f'(let-values ((({name()}) {e()})) {e()})'
        if kind == 19:
            return f'(case {e()} ((zz) {e()}) (else {e()}))'
        if kind == 20:
            return f'(guard ({name()} (#t {e()})) (raise {e()}))'
        if kind == 21:
            return f'(cond ({e()} => (lambda ({name()}) {e()})) (else {e()}))'
        if kind == 22:
            return f'(or #f (and #t {e()}))'
        return f'(letrec (({name()} {self.late(here, d - 1)})) {e()})'

    def macros(self, here, n):
        """Top-level definitions of macros. -> (forms, what stands after them)"""
        forms = []
        for _ in range(n):
            m = self.new('m')
            text, sort = self.transformer(here, 2, self.r.choice(['exp', 'exp', 'exp', 'mac', 'ask']))
            forms.append(f'(define-syntax {m} {text})')
            here = here.plus(macros={m: sort})
        return forms, here

    def value(self, here):
        return f"(norm (seq {' '.join(f'(lambda () {self.expr(here, self.r.choice([3, 4]))})' for _ in range(2))}))"


class Shapes(Generator):
    """`rules` with ellipses, and with the binding forms that it leaves out. Nothing is assigned, since several operands stand side by side."""
    def __init__(self, seed):
        super().__init__(seed, assigns=False)

    def some(self, here, least, most):
        """Different names, as many as there are."""
        names = sorted(set(here.names))
        return self.r.sample(names, min(len(names), self.r.randint(least, most)))

    def transformer(self, here, d, gives):
        if gives != 'exp' or here.template or self.chance(.3):      # in a template each of these ellipses would have to be escaped
            return super().transformer(here, d, gives)
        n, e, b, r = self.new('n'), self.new('e'), self.new('b'), self.new('r')
        own, other = self.r.choice(self.pool), self.r.choice(self.pool)
        inside = Here([own, own, other, b], here.exprs if self.chance(.3) else [], here.macros, True)
        value, last = self.expr(inside, 1), self.expr(inside, max(d, 1))
        shown = f'(seq (lambda () {n}) ... (lambda () {b}) (lambda () {last}))'
        kind = self.r.randrange(6)
        if kind == 0:
            template = f'((lambda ({n} ... {own}) {shown}) {e} ... {value})'
        elif kind == 1:
            template = f'(let* (({n} {e}) ...) (let (({own} {value})) {shown}))'
        elif kind == 2:
            template = f'(let () (define {n} {e}) ... (define {own} {self.late(inside, 1)}) {shown})'
            return f'(syntax-rules () ((_ {b} ({n} {e}) ...) {template}))', Sort('exp', 'late rows', 1)
        elif kind == 3:                     # a macro with an ellipsis that a macro writes
            z, m = self.new('z'), self.new('m')
            inner = f'(syntax-rules () ((_ {z} (... ...)) (let (({own} {value})) (seq (lambda () {z}) (... ...) (lambda () {n}) ... (lambda () {last})))))'
            template = f'(let (({n} {e}) ...) (let-syntax (({m} {inner})) ({m} {n} ... {b} {own})))'
        elif kind == 4:                     # one variable of one name for each operand, as in the draft's example of a fixed order
            m, t = self.new('m'), self.new('t')
            template = (f'(letrec-syntax (({m} (syntax-rules () ((_ ({t} (... ...)) {r} . more) (let (({own} {r})) ({m} ({t} (... ...) {own}) . more)))'
                        f' ((_ ({t} (... ...))) (seq (lambda () {t}) (... ...) (lambda () {last}))))))'
                        f' (let (({n} {e}) ...) ({m} () {n} ... {b})))')
        else:
            last_clause = f'({own} . {other})' if own != other else own
            template = f'((case-lambda (({n} ...) {shown}) ({last_clause} {last})) {e} ...)'
        return f'(syntax-rules () ((_ {b} ({n} {e}) ...) {template}))', Sort('exp', 'rows', 1)

    def use(self, here, d, macro):
        sort = here.macros[macro]
        if not isinstance(sort.names, str):
            return super().use(here, d, macro)
        value = (lambda: self.late(here, 1)) if sort.names == 'late rows' else lambda: self.expr(here, d - 1)
        rows = [f'({n} {value()})' for n in self.some(here, 0, 3)]
        return f"({' '.join([macro, self.r.choice(here.names), *rows])})"

    def body(self, here, d):
        names = self.some(here, 2, 2)
        if len(names) < 2 or self.chance(.6):
            return super().body(here, d)
        values = f'(both {self.late(here, d - 1)} {self.late(here, d - 1)})'
        return f"(define-values ({names[0]} {self.r.choice(['', '. '])}{names[1]}) {values}) {self.expr(here, d - 1)}"

    def expr(self, here, d):
        if d <= 0 or not self.chance(.3):
            return super().expr(here, d)
        e, names = lambda: self.expr(here, d - 1), self.some(here, 1, 3)
        kind = self.r.randrange(6)
        if kind == 0:
            return f"((lambda {names[0]} {e()}) {e()} {e()})"
        if kind == 1:
            return f"((lambda ({' '.join(names[:-1] or ['ignored'])} . {names[-1]}) {self.body(here, d)}) {' '.join(e() for _ in range(3))})"
        if kind == 2:
            return f"((case-lambda (({names[0]}) {e()}) (({' '.join(names)} . ignored) {e()}) (ignored {e()})) {' '.join(e() for _ in range(self.r.choice([1, 2, 3])))})"
        if kind == 3:
            return f"(letrec* ({' '.join(f'({n} {self.late(here, d - 1)})' for n in names)}) {e()})"
        if kind == 4 and len(names) > 1:
            return f"({self.r.choice(['let-values', 'let*-values'])} ((({names[0]} {names[1]}) (both {e()} {e()})) ((other) {e()})) {e()})"
        return f"(let ({' '.join(f'({n} {e()})' for n in names)}) {self.body(here, d)})"


BOTH = '(define (both a b) (call-with-current-continuation (lambda (k) (k a b))))'        # two values, where the program may define `values`


def shapes(seed):
    g = Shapes(f'shapes {seed}')
    forms, here = g.macros(Here(g.pool), g.r.choice([1, 2, 3]))
    return Program([], [HEAD, BOTH, *variables(g), *forms, f'(write {g.value(here)})'], ['(scheme case-lambda)'])


def variables(g):
    return [f'(define {v} {g.quoted()})' for v in g.pool]


def rules(seed, procedures=0.0, kept=False):
    g = Generator(f'rules {seed} {procedures} {kept}', procedures, kept)
    libraries = [g.helper_library()] if procedures and g.chance(.6) else []
    forms, here = g.macros(Here(g.pool), g.r.choice([1, 2, 3]))
    forms = ([] if libraries else [HEAD]) + variables(g) + forms + [f'(write {g.value(here)})']
    return Program(libraries, forms, ['(help)'] if libraries else [])


def in_library(seed):
    """A library whose macros are used in it and by the program, where the same names mean other things."""
    g = Generator(f'library {seed}', assigns=False)     # in R6RS a library's variable that is assigned cannot be used by its exported macros
    forms, here = g.macros(Here(g.pool), g.r.choice([1, 2, 3]))
    inner = ['(define (inside) ' + g.value(here) + ')']
    usable = {m: s for m, s in here.macros.items() if s.gives != 'mac'}
    lib = library('(one)', ['inside', 'seq', 'norm', *usable], [HEAD, *variables(g), *forms, *inner], own=g.pool)
    outer = Here(g.pool, macros=usable)
    bound = ' '.join(f'({v} {g.quoted()})' for v in g.pool)
    return Program([lib], [f'(write (inside))', f'(write (let ({bound}) {g.value(outer)}))'], ['(one)'])


NAMES = {'variable': ['x', 'tmp'], 'procedure': ['p', 'loop'], 'macro': ['m', 'k']}


class Definer:
    """Macros that define variables, procedures and keywords, each of them under its template's own names and under names that it is given."""
    def __init__(self, seed):
        self.r, self.count, self.rank = random.Random(seed), 0, {}

    def new(self, prefix):
        self.count += 1
        return f'{prefix}{self.count}'

    def refer(self, names, limit):
        """A list of references to things of a lower rank than `limit`, so that every call ends."""
        below = [(n, k) for n, k, rank in names if rank < limit]
        picked = self.r.sample(below, min(len(below), self.r.choice([1, 2, 3])))
        return f"(list {' '.join([chr(39) + self.new('q')] + [n if k == 'variable' else f'({n})' for n, k in picked])})"

    def define(self, name, kind, names, rank):
        if kind == 'variable':
            return f"(define {name} '{self.new('q')})"
        if kind == 'procedure':
            return f'(define ({name}) {self.refer(names, rank)})'
        return f'(define-syntax {name} (syntax-rules () ((_) {self.refer(names, rank)})))'

    def group(self, outside, given):
        """Definitions that refer to each other, in any order. `given`: [(name, kind)] to define, beside names of their own. -> (forms, [(name, kind, rank)])"""
        own = [(n, k) for k, ns in NAMES.items() for n in ns if self.r.random() < .6]
        ranks = list(range(100, 100 + len(own) + len(given)))
        self.r.shuffle(ranks)
        mine = [(n, k, rank) for (n, k), rank in zip(own + list(given), ranks)]
        names = mine + [o for o in outside if o[0] not in {n for n, _ in own}]
        forms = [self.define(n, k, names, rank) for n, k, rank in mine]
        self.r.shuffle(forms)
        return forms, mine


def define(seed):
    """At top level, form by form: definers, their uses, and references by what they have defined."""
    g = Definer(f'define {seed}')
    forms, outside = g.group([], [])
    program, known = forms_in_order(forms), [(n, k, 0) for n, k, _ in outside]
    for _ in range(g.r.choice([2, 3])):
        definer, given = g.new('def'), [(g.new('g'), k) for k in g.r.choices(['variable', 'procedure', 'macro'], k=g.r.choice([1, 2, 3]))]
        parts, _ = g.group(known, [(f'n{i}', k) for i, (_, k) in enumerate(given)])
        program.append(f"(define-syntax {definer} (syntax-rules () ((_ {' '.join(f'n{i}' for i in range(len(given)))}) (begin {' '.join(parts)}))))")
        for _ in range(g.r.choice([1, 2])):
            names = [(g.new('g'), k) for _, k in given]
            program.append(f"({definer} {' '.join(n for n, _ in names)})")
            program.append(f"(write {g.refer([(n, k, 0) for n, k in names] * 2 + known, 1)})")
            if g.r.random() < .5:
                known += [(n, k, 0) for n, k in names]
    return Program([], program + [f'(write {g.refer(known, 1)})'])


def forms_in_order(forms):
    """Keywords first, since a program is taken form by form."""
    return sorted(forms, key=lambda f: not f.startswith('(define-syntax'))


def one_body(g, known):
    """Definers, and definitions in any order with the definers' uses among them. -> (definers, the rest, all that is given a name, the names of `NAMES` in it)"""
    plans, uses, given_all = [], [], []
    for _ in range(g.r.choice([0, 1, 2])):
        definer, kinds = g.new('def'), g.r.choices(['variable', 'procedure', 'macro'], k=g.r.choice([1, 2]))
        plans.append((definer, kinds))
        for _ in range(g.r.choice([1, 2])):
            given = [(g.new('g'), k) for k in kinds]
            uses.append(f"({definer} {' '.join(n for n, _ in given)})")
            given_all += [(n, k, 0) for n, k in given]
    forms, mine = g.group(known + given_all, [(g.new('g'), k) for k in g.r.choices(['variable', 'procedure', 'macro'], k=2)])
    forms += uses
    g.r.shuffle(forms)
    own, definers = {n for n, _, _ in mine}, []
    for definer, kinds in plans:            # what a definer names is none of the body's own things, or a call might never end
        parts, _ = g.group([o for o in known if o[0] not in own], [(f'n{j}', k) for j, k in enumerate(kinds)])
        definers.append(f"(define-syntax {definer} (syntax-rules () ((_ {' '.join(f'n{j}' for j in range(len(kinds)))}) (begin {' '.join(parts)}))))")
    return definers, forms, given_all + [m for m in mine if m[0][0] == 'g'], [m for m in mine if m[0][0] != 'g']


def libraries(seed):
    """One to three libraries, each one body: a macro may stand below the procedures that use it."""
    g = Definer(f'libraries {seed}')
    made, imports, known = [], [], []
    for i in range(g.r.choice([1, 2, 3])):
        definers, forms, exported, _ = one_body(g, known)
        name = f'(lib{i})'
        made.append(library(name, [n for n, _, _ in exported], definers + forms, imports))
        imports = imports + [name]
        known = known + [(n, k, 0) for n, k, _ in exported]
    return Program(made, [f'(write {g.refer([(n, k, 0)], 1)})' for n, k, _ in known], imports)


def bodies(seed, splicing=False):
    """One to three bodies, each inside the one before, in a program that defines some of their names too."""
    g = Definer(f'bodies {seed}')
    forms, outside = g.group([], [])
    program, known = forms_in_order(forms), [(n, k, 0) for n, k, _ in outside]

    def body(known, depth):
        definers, forms, given, own = one_body(g, known)
        if splicing:                        # some forms in a row, under a keyword that none of them defines
            i, name = g.r.randrange(len(forms)), g.r.choice(NAMES['procedure'] + NAMES['macro'])
            j = g.r.randrange(i, len(forms)) + 1
            if not any(re.match(rf'\(define(-syntax)? \(?{name}[ )]', f) for f in forms[i:j]):
                inside = ' '.join(forms[i:j])
                forms[i:j] = [f"(splicing-let-syntax (({name} (syntax-rules () ((_) '{g.new('q')})))) {inside})"]
        names = [(n, k, 0) for n, k, _ in given + own]
        known = [o for o in known if o[0] not in {n for n, _, _ in names}] + names
        result = [g.refer(names, 1), g.refer(known, 1)] + ([body(known, depth - 1)] if depth else [])
        return f"(let () {' '.join(definers + forms)} (list {' '.join(result)}))"
    return Program([], program + [f'(write {body(known, g.r.choice([0, 1, 2]))})'], ['(srfi 188)'] if splicing else [])


SHOW = """(define (show f) (guard (e (#t 'none)) (let ((x (f))) (cond ((procedure? x) 'proc) (else x)))))
(define-syntax def (syntax-rules () ((_ n x) (define n x))))
(define-syntax def-syntax (syntax-rules () ((_ n x) (define-syntax n (syntax-rules () ((_) x))))))
(define-syntax defs (syntax-rules () ((_ get n x) (begin (define (get) (vector (show (lambda () n)))) (define n x)))))
(define-syntax defs-syntax (syntax-rules ()
  ((_ get n x) (begin (define (get) (vector (show (lambda () (n))))) (define-syntax n (syntax-rules () ((_) x)))))))"""


class Again:
    """A program whose names change. `kinds` says what each name is to the expander at the place that is being written."""
    def __init__(self, seed):
        self.r, self.count, self.readers, self.writers = random.Random(seed), 0, [], []
        self.kinds = {'x': 'unbound', 'y': 'unbound', 'car': 'variable', 'list': 'variable', 'when': 'standard keyword'}
        self.valued = {'car', 'list'}       # the names whose value can be read at that place
        self.loose = self.r.random() < .25  # definitions in expressions, which Chez refuses

    def new(self, prefix):
        self.count += 1
        return f'{prefix}{self.count}'

    def reference(self, name):
        kind = self.kinds[name]
        if kind == 'variable' and name in ('car', 'list') and self.r.random() < .5:
            return f"({name} '({self.new('q')}))"
        return f'({name})' if kind == 'keyword' else f"({name} #t '{self.new('q')})" if kind == 'standard keyword' else name

    def shown(self):
        return f'(show (lambda () {self.reference(self.r.choice(sorted(self.kinds)))}))'

    def form(self, depth):
        kind, name = self.r.randrange(16 if depth else 10), self.r.choice(sorted(self.kinds))
        value = f"'{self.new('q')}"
        if kind < 4:
            if name in self.valued and self.r.random() < .3:    # the right side still finds the old value
                value = f'(vector {value} (show (lambda () {name})))'
            self.kinds[name] = 'variable'
            self.valued.add(name)
            return f"({self.r.choice(['define', 'define', 'def'])} {name} {value})"
        if kind < 7:
            self.kinds[name] = 'keyword'
            self.valued.discard(name)
            return self.r.choice([f'(define-syntax {name} (syntax-rules () ((_) {value})))', f'(def-syntax {name} {value})'])
        if kind < 9:
            self.readers.append(self.new('reader'))
            return f'(define ({self.readers[-1]}) (vector {self.shown()} {self.shown()}))'
        if kind == 9:
            return f'(write {self.shown()})'
        if kind == 12 and self.loose:
            if self.r.random() < .5:        # it does not run, and the name keeps its meaning
                return f'(if #f (define {name} {value}))'
            self.kinds[name] = 'variable'
            self.valued.add(name)
            return f'(if #t (define {name} {value}))'
        if kind == 13:                      # a macro makes a procedure, and below it the name that the procedure uses
            self.readers.append(self.new('reader'))
            variable = self.r.random() < .5
            self.kinds[name] = 'variable' if variable else 'keyword'
            (self.valued.add if variable else self.valued.discard)(name)
            form = f"({'defs' if variable else 'defs-syntax'} {self.readers[-1]} {name} {value})"
            return f'(if #t {form})' if self.loose and self.r.random() < .5 else form
        if kind == 14:
            own = sorted({'x', 'y'} & self.valued)
            if own:
                self.writers.append(self.new('writer'))
                return f"(define ({self.writers[-1]}) (set! {self.r.choice(own)} {value}) 'wrote)"
        if kind == 15 and self.writers:
            return f'(write (show (lambda () ({self.r.choice(self.writers)}))))'
        parts = ' '.join(self.form(0) for _ in range(self.r.choice([2, 3, 4])))
        if kind % 2 == 0 and self.loose and self.r.random() < .3:
            return f'(if #t (begin {parts}))'
        return f'(begin {parts})' if kind % 2 == 0 else f"(splicing-let-syntax ((here (syntax-rules () ((_) {value})))) {parts})"


def again(seed):
    g = Again(f'again {seed}')
    forms = [g.form(1) for _ in range(g.r.choice([3, 4, 5, 6, 7]))]
    last = [f'({r})' for r in g.readers] + [f'(show (lambda () {g.reference(n)}))' for n in sorted(g.kinds)]
    return Program([], [SHOW, *forms, f"(write (vector {' '.join(last)}))"], ['(srfi 188)'] if any('splicing' in f for f in forms) else [])


class Literals:
    """Each place, a library or the program, has macros of six sorts, and of its names some are bound and hold 1."""
    NAMES = ['by', 'to', 'else']

    def __init__(self, seed):
        self.r, self.count = random.Random(seed), 0

    def new(self, prefix):
        self.count += 1
        return f'{prefix}{self.count}'

    def name(self):
        return self.r.choice(self.NAMES)

    def ask(self):
        """A transformer that says whether a name is its literal."""
        name, yes = self.name(), self.new('q')
        return f"(syntax-rules ({name}) ((_ {name}) '{yes}) ((_ other) 'no))"

    def macro(self, asks, makers):
        """-> (its definition, its name, its sort)"""
        sort = self.r.choice(['ask', 'ask', 'give', 'pass', 'local', 'make', 'remake']) if asks else 'ask'
        name, ask = self.new(sort), self.r.choice(asks) if asks else None
        text = {'ask': self.ask,
                'give': lambda: f'(syntax-rules () ((_) ({ask} {self.name()})))',
                'pass': lambda: f'(syntax-rules () ((_ x) (let ((tmp 1)) ({ask} x))))',
                'local': lambda: f'(syntax-rules () ((_) (let (({self.name()} 1)) ({ask} {self.name()}))))',
                'make': lambda: f'(syntax-rules () ((_ m) (define-syntax m {self.ask()})))',
                'remake': lambda: f'(syntax-rules () ((_ m) (define-syntax m (syntax-rules () ((_ x) (list ({ask} x) ({ask} {self.name()})))))))'}[sort]()
        return f'(define-syntax {name} {text})', name, {'pass': 'ask', 'local': 'give', 'remake': 'make'}.get(sort, sort)

    def library(self, n, outer):
        """`outer` has the macros of the libraries before, and what each of them exports of the names."""
        known, forms, macros, imports = {}, [], {k: list(v) for k, v in outer['macros'].items()}, [f'(lib{i})' for i in range(n)]
        for name in self.NAMES:
            kind, source = self.r.randrange(5), self.r.choice(outer['names'][name] or [None])
            if kind == 0 and source is not None:
                imports[source] = imports[source].replace(f'(lib{source})', f'(lib{source} {name})')
            elif kind < 3 and name != 'else':
                forms.append(f'(define {name} 1)')
                known[name] = True
        text = [f'(only (lib{i}) {" ".join(outer["exports"][i] + re.findall(r"[a-z]+", x[4 + len(str(i)):]))})' for i, x in enumerate(imports)]
        own = [self.macro(macros['ask'], macros['make']) for _ in range(self.r.choice([2, 3]))]
        for form, name, sort in own:
            forms.append(form)
            macros[sort].append(name)
        for _ in range(self.r.choice([0, 1])):
            forms.append(f'(define ({self.new("proc")}) {self.use(macros)})')
            macros['give'].append(f'proc{self.count}')
        new = [m for sort in macros for m in macros[sort] if m not in outer['macros'][sort]]
        outer['macros'] = macros
        outer['exports'].append(new)
        for name in known:
            outer['names'][name].append(n)
        base = '(except (scheme base) else)' if self.r.random() < .4 else '(scheme base)'
        return f'(define-library (lib{n})\n(export {" ".join(new + sorted(known))})\n(import {" ".join([base, *text])})\n(begin\n' + '\n'.join(forms) + '))'

    def use(self, macros):
        if macros['give'] and (self.r.random() < .5 or not macros['ask']):
            return f"({self.r.choice(macros['give'])})"
        return f"({self.r.choice(macros['ask'])} {self.name()})" if macros['ask'] else "'none"


def literals(seed):
    g, outer = Literals(f'literals {seed}'), {'macros': {'ask': [], 'give': [], 'make': []}, 'exports': [], 'names': {n: [] for n in Literals.NAMES}}
    texts = [g.library(n, outer) for n in range(g.r.choice([1, 2, 3]))]
    macros, forms, imports = {k: list(v) for k, v in outer['macros'].items()}, [], []
    for i, names in enumerate(outer['exports']):
        own = [n for n in g.NAMES if i in outer['names'][n]]
        taken = [n for n in own if g.r.random() < .3 and not any(f' {n})' in x or f' {n} ' in x for x in imports)]
        imports.append(f'(only (lib{i}) {" ".join(names + taken)} )')
    for _ in range(g.r.choice([4, 6, 8])):
        kind = g.r.randrange(8)
        if kind == 0:
            forms.append(f'(define {g.r.choice(["by", "to"])} 1)')
        elif kind == 1:
            form, name, sort = g.macro(macros['ask'], macros['make'])
            forms.append(form)
            macros[sort].append(name)
        elif kind < 4 and macros['make']:
            macros['ask'].append(g.new('made'))
            forms.append(f"({g.r.choice(macros['make'])} {macros['ask'][-1]})")
        else:
            forms.append(f'(write {g.use(macros)})')
    return Program(texts, [*forms, *[f'(write {g.use(macros)})' for _ in range(4)]], imports)


class Dots:
    """The rules are right, and give another answer, whether a name in them is an ellipsis, any form or a variable."""
    NAMES = ['...', '_', 'etc']

    def __init__(self, seed):
        self.r, self.count = random.Random(seed), 0
        self.chooses = self.r.random() < .7     # the rest is for Chez, where a macro cannot choose its ellipsis

    def new(self, prefix):
        self.count += 1
        return f'{prefix}{self.count}'

    def rules(self, given=()):
        a, b = self.r.sample(self.NAMES, 2)
        if given and self.r.random() < .6:
            a = given[0]
        chosen = self.r.choice([a, b, *given]) + ' ' if self.chooses and self.r.random() < .35 else ''
        if a == '_':
            a, b = b, a     # `_ ...` repeats nothing in a template
        pattern = self.r.choice([f'x {a}', f'x y {a}', f'x {a} {b}', f'(x {a}) {b}', f'x {a} y'])
        if self.r.random() < .05:           # which is an error, if it is an ellipsis
            pattern = self.r.choice([f'({a} x)', f'#({a} x)', f'x ({a})', f'x {a} {a}', f'x . {a}'])
        return f"(syntax-rules {chosen}() ((k {pattern}) '({pattern})) ((k . rest) 'none))"

    def maker(self):
        return f'(syntax-rules ::: () ((k0 name given) (define-syntax name {self.rules(["given"])})))'

    def use(self, name):
        args = [self.new('q') for _ in range(self.r.choice([1, 2, 3, 3, 4]))]
        if len(args) > 1 and self.r.random() < .3:
            args = [f'({" ".join(args[:-1])})', args[-1]]
        return f'({name} {" ".join(args)})'

    def place(self, macros, makers, library):
        """-> the import set of the standard names, and the forms. A program has the standard names also where it does not import them."""
        out, forms = [n for n in ('...', '_') if library and self.r.random() < .25], []
        base = f'(except (scheme base) {" ".join(out)})' if out else '(scheme base)'
        if self.r.random() < .3:
            name = self.r.choice([n for n in ('...', '_') if n not in out] or ['car'])
            base = f'(rename {base} ({name} etc))' if library else f'{base} (rename (only (scheme base) {name}) ({name} etc))'
        for _ in range(self.r.choice([2, 3])):
            kind, name = self.r.randrange(6) if self.chooses else 2, self.new('m')
            if kind == 0:
                makers.append(name)
                forms.append(f'(define-syntax {name} {self.maker()})')
            elif kind == 1 and makers:
                forms.append(f'({self.r.choice(makers)} {name} {self.r.choice(self.NAMES)})')
                macros.append(name)
            elif kind < 4:
                forms.append(f'(define-syntax {name} {self.rules()})')
                macros.append(name)
            else:
                forms.append(f'(define-syntax {name} (syntax-rules ::: () ((k0 arg :::) {self.inside(["arg :::"])})))')
                macros.append(name)
        return base, forms

    def inside(self, args=()):
        """A macro in a form that binds one of the names."""
        name = self.new('n')
        use = f'({name} {args[0]})' if args else self.use(name)
        return f"(let (({self.r.choice(self.NAMES)} 'bound)) (let-syntax (({name} {self.rules()})) {use}))"


def dots(seed):
    g, macros, makers, texts, imports = Dots(f'dots {seed}'), [], [], [], []
    if g.r.random() < .7:
        base, forms = g.place(macros, makers, True)
        texts.append(f'(define-library (lib0)\n(export {" ".join(macros + makers)})\n(import {base})\n(begin\n' + '\n'.join(forms) + '))')
        imports.append('(lib0)')
    base, forms = g.place(macros, makers, False)
    if g.r.random() < .3:
        forms.insert(g.r.randrange(len(forms) + 1), f"(define {g.r.choice(g.NAMES)} 'defined)")
    shown = [g.use(g.r.choice(macros)) if macros and g.r.random() < .8 else g.inside() for _ in range(4)]
    return Program(texts, [*forms, *[f'(write {x})' for x in shown]], imports, base)


ONCE = """(define-syntax def (syntax-rules () ((_ n v) (define n v))))
(define-syntax key (syntax-rules () ((_ n v) (define-syntax n (syntax-rules () ((_) v))))))
(define-syntax own (syntax-rules () ((_ get v) (begin (define x v) (define (get) x)))))
(define-syntax own-key (syntax-rules () ((_ get v) (begin (define-syntax x (syntax-rules () ((_) v))) (define (get) (x))))))
(define-syntax both (syntax-rules () ((_ get n v) (begin (define x v) (define n v) (define (get) (list x n))))))
(define-syntax two (syntax-rules () ((_ n m v) (begin (define n v) (define (m) n)))))
(define-syntax whole (syntax-rules () ((_ n v) (let () (define n v) (define x 'inner) (list n x)))))
(define-syntax keys (syntax-rules () ((_ n m v) (let-syntax ((n (syntax-rules () ((_) v))) (x (syntax-rules () ((_) 'x))) (m (syntax-rules () ((_) 'm)))) (list (n) (x) (m))))))
(define-syntax wrong (syntax-rules () ((_ v) (begin (define y v) (define y v)))))"""


def once(seed):
    r, count = random.Random(f'once {seed}'), [0]

    def new(prefix):
        count[0] += 1
        return f'{prefix}{count[0]}'

    def body(depth):
        free, shown = ['x', 'y', 'z', 'u', 'v', 'w'], []

        def name():                         # mostly one that the body has not got
            n = r.choice(free if r.random() < .93 else ['x', 'y', 'z'])
            if n in free and len(free) > 1:
                free.remove(n)
            return n

        def form(depth):
            kind, v = r.randrange(11 if depth else 7), f"'{new('q')}"
            if kind < 2:
                shown.append(name())
                return f"({r.choice(['define', 'def'])} {shown[-1]} {v})"
            if kind == 2:
                n = name()
                shown.append(f'({n})')
                return r.choice([f'(key {n} {v})', f'(define-syntax {n} (syntax-rules () ((_) {v})))', f'(define ({n}) {v})'])
            if kind in (3, 4):
                get = new('get')
                shown.append(f'({get})')
                return f"({r.choice(['own', 'own-key'])} {get} {v})"
            if kind == 5:
                get, n = new('get'), name()
                shown.extend([f'({get})', n])
                return f'(both {get} {n} {v})'
            if kind == 6:
                n, m = name(), name()
                shown.extend([n, f'({m})'])
                return f'(two {n} {m} {v})' if r.random() < .9 else f'(wrong {v})'
            parts = ' '.join(form(0) for _ in range(r.choice([1, 2])))
            return f'(begin {parts})' if kind < 9 else f"(splicing-let-syntax (({r.choice(['k', 'x', 'y'])} (syntax-rules () ((_) {v})))) {parts})"
        forms = ' '.join(form(1) for _ in range(r.choice([1, 2, 3])))
        last = r.choice([f"(whole {r.choice(['x', 'y'])} '{new('q')})", f"(keys {' '.join(r.sample(['x', 'y', 'z'], 2))} '{new('q')})",
                         f"(keys y y '{new('q')})" if r.random() < .15 else "'end", body(depth - 1) if depth else "'end"])
        return f"({r.choice(['let ()', 'let ((x 1))', 'let-syntax ()'])} {forms} (list {' '.join([*shown, last])}))"
    return Program([], [ONCE, f'(write {body(r.choice([0, 1]))})'], ['(srfi 188)'])


def program(kind, seed):
    """The first of the seed's programs that is not too long."""
    for turn in range(1000):
        name = f'{seed}.{turn}'
        if kind in ('procedures', 'kept'):
            p = rules(name, .75, kind == 'kept')
        else:
            p = {'rules': rules, 'shapes': shapes, 'again': again, 'literals': literals, 'dots': dots, 'once': once, 'library': in_library, 'define': define, 'libraries': libraries, 'bodies': bodies,
                 'splicing': lambda name: bodies(name, True)}[kind](name)
        if len(p.text()) < LONGEST:
            return p


if __name__ == '__main__':
    print(program(sys.argv[1], int(sys.argv[2])).text(), end='')
