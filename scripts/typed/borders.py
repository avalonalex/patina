"""Small random programs that cross a border: several typed forms, and code that nobody has checked.

random-programs.py --borders uses this.  A program is a list of forms, as text, that are evaluated one after
the other.  Each name in it ends with ~, and gets a number there, so that many programs fit into one process.

What nobody has checked keeps to the rules in chapter 17 of docs/TYPED_LIBRARY.md, "The promise, exactly": it
calls what is exported with anything, but the rest only as the types say; what it believes is so; and it does
not give another value to what checked code uses.  So if such a program is accepted and fails, that is a
mistake of the checker."""
import re

# ---- Values that cross a border: for each type how to make one, something else, and what needs it.

ATOMS = {'Integer': (['1', '5', '0', '-2'], '(+ 1 _)'), 'String': (['"ab"', '""'], '(string-length _)'),
         'Symbol': (["'a", "'b"], '(string-length (symbol->string _))'), 'Boolean': (['#t', '#f'], '(if (boolean? _) 1 (car 5))'),
         'Natural': (['0', '3'], '(length (vector->list (make-vector _ 0)))'), 'Char': (['#\\a'], '(char->integer _)'),
         '(i : Integer where (<= 0 i 2))': (['0', '2'], '(vector-ref (vector 1 2 3) _)'),
         '(s : String where (< 0 (string-length s)))': (['"ab"'], '(char->integer (string-ref _ 0))')}
# A procedure among these takes any number of arguments: no guard can see how many somebody else's takes.
OTHERS = ['1', '7', '-1', '1/2', '"s"', "'z", '#f', "'()", '(list 1 "a")', '(vector 1 "a")', '(lambda l "a")', '(lambda l 1/2)',
          '(lambda l (if (pair? l) (car l) 0))', '(cons 1 2)', '(delay "a")', '(make-parameter "a")', '(vector)', '(lambda l l)']

class Type:
    """text: as in a type line.  make, wrong: give an expression.  use(x): an expression, an Integer, that
    fails if x is something else.  abuse(x): what somebody can do with it who does not know the type."""
    def __init__(self, text, make, wrong, use, abuse=lambda x: '0'):
        self.text, self.make, self.wrong, self.use, self.abuse = text, make, wrong, use, abuse

def random_type(r, records, depth=2):
    """records: gets the definition of a record type, if this one needs it."""
    if depth == 0 or r.random() < .25:
        text = r.choice(list(ATOMS))
        values, use = ATOMS[text]
        return Type(text, lambda: r.choice(values), lambda: r.choice(OTHERS), lambda x: use.replace('_', x))
    one = random_type(r, records, depth - 1)
    def others(*inside): return lambda: r.choice(OTHERS) if r.random() < .35 else r.choice(inside)()
    how = r.choice(['list', 'vector', 'pair', 'to', 'to', 'to', 'gives', 'maybe', 'promise', 'parameter', 'test', 'test', 'two', 'two', 'name', 'either', 'record', 'any'])
    if how == 'record' and any('box~' in x for x in records): how = 'list'
    if how == 'list':
        return Type('(Listof %s)' % one.text, lambda: '(list %s)' % one.make(), others(lambda: '(list %s)' % one.wrong(), lambda: '(cons %s 1)' % one.make()),
                    lambda x: '(if (pair? %s) %s 0)' % (x, one.use('(car %s)' % x)), lambda x: '(if (pair? %s) %s)' % (x, one.abuse('(car %s)' % x)))
    if how == 'vector':
        return Type('(Vectorof %s)' % one.text, lambda: '(vector %s)' % one.make(), others(lambda: '(vector %s)' % one.wrong()),
                    lambda x: '(if (< 0 (vector-length %s)) %s 0)' % (x, one.use('(vector-ref %s 0)' % x)))          # who writes into it is not seen: a known gap
    if how == 'pair':
        two = random_type(r, records, 0)
        return Type('(Pairof %s %s)' % (one.text, two.text), lambda: '(cons %s %s)' % (one.make(), two.make()),
                    others(lambda: '(cons %s %s)' % (one.wrong(), two.make()), lambda: '(cons %s %s)' % (one.make(), two.wrong())),
                    lambda x: '(+ %s %s)' % (one.use('(car %s)' % x), two.use('(cdr %s)' % x)), lambda x: one.abuse('(car %s)' % x))
    if how == 'to':
        two = random_type(r, records, depth - 1)
        def body(x): return '(begin %s %s)' % (one.use(x), two.make())
        return Type('(-> %s %s)' % (one.text, two.text), lambda: '(lambda (x) %s)' % body('x'), others(lambda: '(lambda l %s)' % two.wrong()),
                    lambda x: two.use('(%s %s)' % (x, one.make())), lambda x: '(%s %s)' % (x, one.wrong()))
    if how == 'gives':
        return Type('(-> %s)' % one.text, lambda: '(lambda () %s)' % one.make(), others(lambda: '(lambda l %s)' % one.wrong()),
                    lambda x: one.use('(%s)' % x), lambda x: one.abuse('(%s)' % x))
    if how == 'maybe':
        return Type('(U #f %s)' % one.text, lambda: r.choice(['#f', one.make()]), one.wrong,
                    lambda x: '(let ((y %s)) (if y %s 0))' % (x, one.use('y')), lambda x: '(let ((y %s)) (if y %s))' % (x, one.abuse('y')))
    if how == 'promise':
        return Type('(Promiseof %s)' % one.text, lambda: '(delay %s)' % one.make(), others(lambda: '(delay %s)' % one.wrong()),
                    lambda x: one.use('(force %s)' % x), lambda x: one.abuse('(force %s)' % x))
    if how == 'parameter':
        return Type('(Parameterof %s)' % one.text, lambda: '(make-parameter %s)' % one.make(), others(lambda: '(make-parameter %s)' % one.wrong()),
                    lambda x: one.use('(%s)' % x), lambda x: '(parameterize ((%s %s)) (again~))' % (x, one.wrong()))
    if how == 'name':                   # only the name of the type is known
        if any('K~' in x for x in records): return one
        records.append('(define-type K~) (believe peek~ (-> K~ Integer))')
        return Type('K~', lambda: '(make-key~ 1)', others(one.make), lambda x: '(peek~ %s)' % x)
    if how == 'test':
        # A test from outside says yes to something that is no such thing; or it was one, and is changed then.
        ask = lambda x: '(let ((z (ann %s Any))) (if (%s z) %s 0))' % (r.choice(OTHERS[:10]), x, one.use('z'))
        if one.text.startswith('(Vectorof') and r.random() < .7:
            inside = one.text[10:-1]
            ask = lambda x: '(let ((z (ann (vector) %s))) (if (%s z) (begin (if (< 0 (vector-length z)) (vector-set! z 0 "a")) %s) 0))'.replace('(vector)', '(vector "a" 1)' if r.random() < .3 else one.make(), 1) % (
                r.choice(['Any', '(Vectorof (U %s String))' % inside, '(Vectorof Any)']), x, one.use('z'))
        true = {'Integer': 'exact-integer?', 'String': 'string?', 'Symbol': 'symbol?', 'Char': 'char?', 'Boolean': 'boolean?'}.get(one.text)
        if one.text.startswith('(Vectorof'): true = '(lambda (x) (and (vector? x) (< 0 (vector-length x)) (exact-integer? (vector-ref x 0))))'
        return Type('(-> Any Boolean : %s%s)' % (one.text, r.choice(['', '', ' / Nothing'])), lambda: true or '(lambda (x) #f)',
                    others(lambda: '(lambda l #t)', lambda: '(lambda l 5)', lambda: true or '(lambda l #t)'), ask)
    if how == 'two':
        # Two lines for one procedure.  One from outside can keep to the first only.
        two, back = random_type(r, records, depth - 1), random_type(r, records, 0)
        other = r.choice([back, random_type(r, records, 0)])
        if r.random() < .3:             # a call can go by either of them
            one, two, back, other = [Type(t, lambda v=v: v, lambda: '"a"', lambda x: '(vector-ref (make-vector 9 0) %s)' % x if t == 'Natural' else '(+ 1 %s)' % x)
                                     for t, v in r.choice([[('Real', '1/2'), ('Natural', '2')] * 2, [('Integer', '-1'), ('Natural', '2')] * 2])]
        number = '(lambda l 1/2)' if back.text == 'Real' else '(lambda l -1)' if back.text == 'Integer' else '(lambda l %s)' % back.make()
        return Type('(case-> (-> %s %s) (-> %s %s))' % (one.text, back.text, two.text, other.text), lambda: '(lambda l %s)' % other.make(),
                    others(lambda: number, lambda: '(lambda l %s)' % other.make(), lambda: '(lambda l %s)' % back.wrong()),
                    lambda x: r.choice(['(+ %s %s)', '(begin %s %s)', '(begin %s %s)']) % (back.use('(%s %s)' % (x, one.make())), other.use('(%s %s)' % (x, two.make()))),
                    lambda x: '(%s %s)' % (x, r.choice([one.wrong, two.wrong])()))
    if how == 'either':
        two = random_type(r, records, r.choice([0, depth - 1]))
        f, g = '(-> %s Integer)' % one.text, '(-> %s Integer)' % two.text
        of = lambda one: '(lambda (x) %s)' % one.use('x')
        return Type('(U %s %s)' % (f, g), lambda: '(ann %s %s)' % r.choice([(of(one), f), (of(two), g)]), others(lambda: '(lambda l "a")'),
                    lambda x: '(begin %s 1)' % x, lambda x: '(%s %s)' % (x, r.choice([one, two]).make()))
    if how == 'record':
        records.append('(: in~ %s) (define-record-type box~ (box~ in~) box?~ (in~ in~%s))' % (one.text, r.choice([' in!~', ' in!~', ''])))
        return Type('box~', lambda: '(box~ %s)' % one.make(), others(lambda: '(box~ %s)' % one.wrong()), lambda x: one.use('(in~ %s)' % x),
                 lambda x: r.choice(['(in!~ %s %s)' % (x, one.wrong()), one.abuse('(in~ %s)' % x)]))
    return Type('Any', one.make, others(one.make), lambda x: '(begin %s 1)' % x, lambda x: '(if (procedure? %s) (%s %s))' % (x, x, r.choice(OTHERS)))

def through_a_door(r):
    """Values go in and out of a form with (export ...)."""
    records, exports, forms, outside = [], [], [], []
    t = random_type(r, records)
    record = ' '.join(records)
    if 'in!~' in record: exports.append('in!~')
    before = ['(define (make-key~ n) (list n))', '(define (peek~ k) (+ 1 (car k)))'] if 'K~' in record else []
    if 'box~' in record: exports += ['box~', 'in~']
    parts = r.sample(['in', 'in', 'out', 'gives', 'keeps', 'hands on', 'both'], r.choice([1, 1, 2, 3]))
    def value(): return t.wrong() if r.random() < .75 else t.make()
    for part in dict.fromkeys(parts):
        if part == 'in':
            forms.append('(: f~ (-> %s Integer)) (define (f~ x) %s)' % (t.text, t.use('x')))
            exports.append('f~'); outside.append('(f~ %s)' % value())
        if part == 'out':
            forms.append('(: g~ %s) (define g~ %s) (: again~ (-> Integer)) (define (again~) %s)' % (t.text, t.make(), t.use('g~')))
            exports += ['g~', 'again~']; outside += [t.abuse('g~'), '(again~)']
        if part == 'gives':
            forms.append('(: h~ (-> %s)) (define (h~) %s)' % (t.text, t.make()))
            exports.append('h~'); outside.append('(let ((y (h~))) %s)' % t.abuse('y').replace('(again~)', '0'))
        if part == 'keeps':
            forms.append('(: k~ (U #f %s)) (define k~ #f) (: put~ (-> %s Void)) (define (put~ x) (set! k~ x))\n'
                         '(: get~ (-> Integer)) (define (get~) (let ((y k~)) (if y %s 0)))' % (t.text, t.text, t.use('y')))
            exports += ['put~', 'get~']; outside += ['(put~ %s)' % value(), '(get~)']
        if part == 'hands on':          # what the outside gets, it gives back
            forms.append('(: on~ (-> (-> %s Any) Any)) (define (on~ f) (f %s))' % (t.text, t.make()))
            exports.append('on~'); outside.append('(on~ (lambda (y) %s))' % t.abuse('y').replace('(again~)', '0'))
        if part == 'both':
            two = random_type(r, ['box~ K~'], 1)
            forms.append('(: b~ (-> %s %s Integer)) (define (b~ x z) (+ %s %s))' % (t.text, two.text, t.use('x'), two.use('z')))
            exports.append('b~'); outside.append('(b~ %s %s)' % (t.make(), two.wrong()))
    r.shuffle(exports)
    program = ['(typed (export %s) %s\n%s)' % (' '.join(dict.fromkeys(exports)), record, '\n'.join(forms))]
    if 'f~' in exports and r.random() < .3:     # another form has what is behind the door
        program.append('(typed (use f~ %s) (: u~ (-> Integer)) (define (u~) (f~ %s)))' % ('box~ in~' if 'box~' in record else '', t.make()))
        outside.append('(u~)')
    return 'door ' + shape(t.text), before + program + outside

def shape(text): return re.sub(r'\b(Integer|String|Symbol|Boolean|Natural|Char)\b|\([is] : .*?\)\)?\)', '.', text)

# ---- One form relies on another one.

def say(form): return form if isinstance(form, str) else '(' + ' '.join(map(say, form)) + ')'

def what_fits(run, check, together):
    """Of each group in TOGETHER: [(type, value, value, test, use)], where the test tells the checker that
    the use is right for this type, it says yes to the first value, and the use fails for the second one.  So
    all is right as long as one form is alone, and a border can make it wrong.  run and check: see below."""
    groups = []
    for values, tests, uses in together:
        values = [(say(v[1]), say(v[2])) for v in values]
        tests, uses = list(map(say, tests)), list(map(say, uses))
        pairs = [(a, b) for a in values for b in values if a != b]
        types = {(a, b): a[1] if a[1] == b[1] else 'Any' if 'Any' in (a[1], b[1]) else '(U %s %s)' % (a[1], b[1]) for a, b in pairs}
        yes = run(['(let ((it %s)) %s)' % (v[0], t) for v in values for t in tests])
        well = run(['(let ((it %s)) %s)' % (v[0], u) for v in values for u in uses])
        yes = {(v, t) for (v, t), said in zip(((v, t) for v in values for t in tests), yes) if said == 'yes'}
        well = {(v, u) for (v, u), said in zip(((v, u) for v in values for u in uses), well) if said != 'fails'}
        asked = sorted({(types[a, b], t, u) for a, b in pairs for t in tests for u in uses
                        if (a, t) in yes and (a, u) in well and (b, u) not in well})
        right = {q for q, ok in zip(asked, check(['(: f (-> %s Any)) (define (f it) (if %s %s 0))' % q for q in asked])) if ok}
        groups.append([(types[a, b], a, b, t, u) for a, b in pairs for t in tests for u in uses if (a, t) in yes
                       and (a, u) in well and (b, u) not in well and (types[a, b], t, u) in right])
    return groups

class Story:
    """A thing `it` of some kind, a test of it, and something that needs the answer: from TOGETHER.  Mostly one
    that fits together: then only what happens at the border is wrong."""
    def __init__(self, r, together, fitting):
        n = r.randrange(len(together))
        self.r, (values, self.tests, self.uses) = r, together[n]
        self.values = [(say(v[1]), say(v[2])) for v in values]
        self.test, self.use = self.a(self.tests), self.a(self.uses)
        self.one, self.two = r.choice(self.values), r.choice(self.values)
        self.type = self.one[1] if self.one[1] == self.two[1] or r.random() < .5 else '(U %s %s)' % (self.one[1], self.two[1])
        if fitting[n] and r.random() < .8:
            use = r.choice(sorted({f[4] for f in fitting[n]}))          # each use as often as another one
            self.type, self.one, self.two, self.test, self.use = r.choice([f for f in fitting[n] if f[4] == use])
            self.test, self.use = self.a([self.test]), self.a([self.use])
        self.forms, self.where = [], []
    def a(self, among): return re.sub(r"\bit\b", 'it~', say(self.r.choice(among)))
    def chance(self, p): return self.r.random() < p
    def line(self, name, t, p=.8): return '(: %s %s) ' % (name, t) if self.chance(p) else ''
    def of(self, x, text): return text.replace('it~', x)

    def guarded(self, test, use=None, before=''):
        """(if test use 0), with something that happens in between."""
        use = use or self.use
        return '(if %s %s %s)' % (test, '(begin %s %s)' % (before, use) if before else use, self.r.choice(['0', '0', '0', "(car '())"]))

    def variable(self):
        """A form defines it; perhaps a test of it, something that changes it, and something that uses it."""
        r, out, names = self.r, [self.line('it~', self.type) + '(define it~ %s)' % self.one[0]], ['it~']
        if self.chance(.35):
            out.append(self.line('set-it!~', '(-> Void)') + '(define (set-it!~) (set! it~ %s))' % self.two[0]); names.append('set-it!~')
        if self.chance(.45):
            out.append(self.line('ok?~', '(-> Boolean)') + '(define (ok?~) (if %s #t #f))' % self.test); names.append('ok?~')
        if self.chance(.25):
            out.append('(define yes~ (if %s #t #f))' % self.test); names.append('yes~')
        if self.chance(.3):
            out.append(self.line('g~', '(-> Any)') + '(define (g~) %s)' % self.guarded(self.test)); names.append('g~')
        if self.chance(.2): out.append('(define-values all~ (values it~ %s))' % r.choice(['1', 'it~']) if self.chance(.6) else '(define-values all~ it~)') or names.append('all~')
        return out, names

    def later(self, names):
        """A form that uses them."""
        r, used = self.r, [n for n in names if n == 'it~' or self.chance(.75)]
        test = '(ok?~)' if 'ok?~' in used and self.chance(.7) else 'yes~' if 'yes~' in used and self.chance(.8) else self.test
        before = '(set-it!~)' if 'set-it!~' in used and self.chance(.6) else '(change~)' if self.chance(.1) else ''
        if before == '(change~)': used.append('change~')
        what = self.guarded(test, before=before) if self.chance(.85) else self.use
        if before == '(change~)': self.forms.append('(typed (: change~ (-> Void)) (define (change~) (if #f #f)))')
        return used, what

    def tell(self):
        r = self.r
        way = r.choice(['again', 'again', 'again', 'test', 'test', 'belief', 'belief', 'middle', 'order', 'back', 'body', 'record', 'type',
                        'replaced', 'computed', 'constant', 'two names', 'two names', 'size', 'size'])
        getattr(self, 'tell_' + way.replace(' ', '_'))()
        if self.chance(.25) and way != 'two names': self.behind_a_macro()
        return 'forms: %s %s %s' % (way, self.test, self.use), self.forms

    def tell_again(self):
        """Something is defined, used, and defined again: by a typed form, by nobody, or by a macro."""
        r, (out, names) = self.r, self.variable()
        self.forms.append('(typed %s)' % '\n'.join(out))
        if self.chance(.2):             # another name for it
            self.forms.append('(define other~ it~)'); names.append('other~')
        early = self.chance(.7)
        if early:
            used, what = self.later(names)
            if 'other~' in used and self.chance(.8): used.remove('it~'); what = self.of('other~', what)
            self.forms.append(r.choice(['(typed (use %s) (: f~ (-> Any)) (define (f~) %s))', '(typed (use %s) (define (f~) %s))',
                                        '(typed (use %s) (define f~ (if #t (lambda () %s) (lambda () 0))))']) % (' '.join(used), what))
            if self.chance(.3): self.forms.append('(f~)')
        name = r.choice([n for n in names if n not in ('all~', 'other~')] + ['it~'])
        body = {'it~': self.two[0], 'ok?~': '(lambda () #t)', 'yes~': '#t', 'g~': '(lambda () 1)', 'set-it!~': '(lambda () (set! it~ %s))' % self.two[0]}[name]
        t = {'it~': r.choice([self.type, self.two[1]]), 'ok?~': '(-> Boolean)', 'yes~': 'Boolean', 'g~': '(-> Any)', 'set-it!~': '(-> Void)'}[name]
        if name in ('it~', 'yes~') and self.chance(.2): body = '(if #t %s %s)' % (body, body)
        how = r.random()
        if name == 'set-it!~': self.forms.append('(typed (use it~) (: change~ (-> Void)) (define (change~) (set! it~ %s)))' % self.two[0])
        elif how < .65: self.forms.append('(typed %s(define %s %s))' % (self.line(name, t), name, body))
        elif how < .8:
            self.forms.append('(define-syntax def~ (syntax-rules () ((_ x e) (define x e))))')
            self.forms.append('(typed (def~ %s %s))' % (name, body))
        elif not early and len(names) == 1: self.forms.append(r.choice(['(define %s %s)', '(set! %s %s)']) % (name, body))
        if early: self.forms.append('(f~)')
        if self.chance(.5) or not early:
            used, what = self.later(names)
            self.forms.append('(typed (use %s) %s)' % (' '.join(used), what))
        if 'g~' in names and self.chance(.5): self.forms.append('(g~)')

    def tell_test(self):
        """A test is a procedure with a name, a type may ask for it, and it gets another meaning."""
        r, t = self.r, self.type
        test, other = self.test, self.a(self.tests)
        helper = self.chance(.35)
        first = ['(: ok?~ (-> %s Boolean)) (define (ok?~ it~) (if %s #t #f))' % (t, '(low?~ it~)' if helper else test)]
        if helper: first.insert(0, '(: low?~ (-> %s Boolean)) (define (low?~ it~) (if %s #t #f))' % (t, test))
        second = '(: also?~ (-> %s Boolean)) (define (also?~ it~) (if %s #t #f))' % (t, other)
        both = self.chance(.4)
        if both and self.chance(.5): first.append(second); second = None
        self.forms.append('(typed %s)' % '\n'.join(first))
        if both and second: self.forms.append('(typed %s)' % second)
        tests = ['ok?~'] + (['also?~'] if both else [])
        asked = r.choice(tests)
        answer = r.choice([self.use, self.use, "(if (%s it~) 1 (car '()))" % asked, '(if (%s it~) 1 (car 5))' % r.choice(tests)])
        user = '(: f~ (-> (it~ : %s where (%s it~)) Any)) (define (f~ it~) %s)' % (t, asked, answer)
        call = '(: g~ (-> %s Any)) (define (g~ it~) (if (%s it~) (f~ it~) 0))' % (t, r.choice(tests))
        changes = []
        name = 'low?~' if helper and self.chance(.6) else asked
        if self.chance(.75):
            changes.append('(typed %s(define (%s it~) %s))' % (self.line(name, '(-> %s Boolean)' % t, .85), name, r.choice(['#t', '(if %s #t #f)' % other, '#f'])))
        steps = [['(typed (use %s) %s\n%s)' % (' '.join(tests), user, call)]] if self.chance(.5) else [
            ['(typed (use %s) %s)' % (' '.join(tests), user)], ['(typed (use f~ %s) %s)' % (' '.join(tests), call)]]
        if self.chance(.3): steps = [['(typed (use %s) (: g~ (-> %s Any)) (define (g~ it~) (if (%s it~) %s 0)))' % (
            ' '.join(tests), t, tests[0], '(if (%s it~) 1 (car 5))' % r.choice(tests) if self.chance(.5) else self.use)]]
        place = r.randrange(len(steps) + 1)
        for i, step in enumerate(steps):
            if i == place: self.forms += changes
            self.forms += step
        if place == len(steps): self.forms += changes
        for value in (self.one, self.two):
            self.forms.append('(typed (use g~) (g~ %s))' % value[0])

    def tell_belief(self):
        """What nobody has checked is said to be of a type, in one form or in two."""
        r, (value, t) = self.r, self.one
        self.forms.append('(define (h~ . l) %s)' % value if self.chance(.5) else '(define it~ %s)' % value)
        procedure = self.forms[0].startswith('(define (h~')
        name = 'h~' if procedure else 'it~'
        types = ['(-> %s)' % t, '(-> Any)', '(-> %s)' % self.two[1]] if procedure else [t, 'Any', self.two[1]]
        x = '(h~)' if procedure else 'it~'
        what = '(let ((it~ %s)) %s)' % (x, self.guarded(self.test) if self.chance(.6) else self.use)
        kind = r.random()
        if kind < .55:
            one, two = r.sample(types, 2)
            self.forms += ['(typed (believe %s %s))' % (name, one), '(typed (believe %s %s))' % (name, two)]
            if self.chance(.3): self.forms[-2:] = ['(typed (believe %s %s) (believe %s %s))' % (name, one, name, two)]
            self.forms.append('(typed (use %s) %s)' % (name, what))
        elif kind < .8:                 # a typed form gives it another value
            self.forms = ['(typed %s(define it~ %s) (: set-it!~ (-> Void)) (define (set-it!~) (set! it~ %s)))' % (self.line('it~', self.type, 1), value, self.two[0])]
            self.forms.append('(typed (use set-it!~) (believe it~ %s) (: f~ (-> Any)) (define (f~) %s))' % (self.type, self.guarded(self.test, before='(set-it!~)')))
            self.forms.append('(f~)')
        else:
            self.forms.append('(typed (believe %s %s) (: f~ (-> Any)) (define (f~) %s))' % (name, types[0], what))
            self.forms.append('(typed (: %s %s) (define %s %s))' % (name, types[2], name, '(lambda () %s)' % self.two[0] if procedure else self.two[0]))
            self.forms.append('(f~)')

    def tell_middle(self):
        """While a form runs, it calls something that has another form checked, or calls what that one has made."""
        r, (out, names) = self.r, self.variable()
        first = self.chance(.7)
        if first: self.forms.append('(typed %s)' % '\n'.join(out))
        used, what = self.later(names)
        inner = '(typed (use %s) (: f~ (-> Any)) (define (f~) %s))' % (' '.join(used), what)
        self.forms += ['(define keep~ (lambda () 0))', '(define (go~) (let () %s (set! keep~ f~) 0))' % inner]
        define = '%s(define it~ %s)' % (self.line('it~', r.choice([self.type, self.two[1]])), self.two[0])
        call = '(: z~ Integer) (define z~ (go~))'
        parts = [call, define]
        if self.chance(.5): parts.reverse()
        if self.chance(.3): parts.append('(: g~ (-> Any)) (define (g~) %s)' % self.guarded(self.test))
        self.forms.append('(typed (believe go~ (-> Integer)) %s)' % '\n'.join(parts))
        self.forms.append('(keep~)')

    def tell_order(self):
        """Something is defined again, and it needs what comes after a call of somebody who calls it."""
        r = self.r
        n = r.choice(['(-> Integer Integer)', '(-> Any Integer)'])
        self.forms.append('(typed (: f~ %s) (define (f~ x) 1)\n(: g~ (-> Integer Integer)) (define (g~ x) (f~ x)))' % n)
        call = 'g~'
        if self.chance(.3):
            self.forms.append('(typed (use g~) (: h~ (-> Integer Integer)) (define (h~ x) (+ 1 (g~ x))))'); call = 'h~'
        need = r.choice(['(+ 1 w~)', '(if (= w~ 1) 1 2)', '(w~ 1)', '(begin (set! w~ 2) 1)', "(if (eq? x 'never) w~ 1)"])
        w = '(define (w~ x) 1)' if need == '(w~ 1)' else '(define w~ 1)'
        parts = ['%s(define (f~ x) %s)' % (self.line('f~', n, .6), need), '(define v~ (%s 1))' % call, w]
        if self.chance(.3): parts = [parts[0], '(define w~ (%s 1))' % call]
        if self.chance(.3): r.shuffle(parts)
        self.forms.append('(typed (use %s) %s)' % (call, '\n'.join(parts)))
        self.forms.append('(%s 1)' % call)

    def tell_back(self):
        """Code that nobody has checked keeps a continuation, and something is defined for a second time.  Only
        forms that come after that are called."""
        r, t = self.r, self.type
        self.forms += ['(define back~ #f)', '(define round~ 0)', '(define (ask~) (call/cc (lambda (k) (set! back~ k) %s)))' % self.one[0],
                       '(define (after~) 0)', '(typed (believe ask~ (-> %s)) %s(define it~ (ask~)))' % (t, self.line('it~', t, 1)), '(after~)']
        body = r.choice(['(define (f~) %s)' % self.use, '(: f~ (-> Any)) (define (f~) %s)' % self.guarded(self.test),
                         '(: ok?~ (-> %s Boolean)) (define (ok?~ it~) (if %s #t #f)) (define yes~ (ok?~ it~))' % (t, self.test),
                         '(define yes~ (if %s #t #f))' % self.test,
                         '(: f~ (-> (n : Any where %s) Any)) (define (f~ n) %s)' % (self.test, self.use)])
        self.forms.append('(typed (use it~) %s)' % body)
        names = [n for n in ('yes~', 'f~') if '(define (' + n in body or '(define ' + n in body]
        then = '(if yes~ %s 0)' % self.use if 'yes~' in names else self.guarded(self.test, r.choice(['(f~ 1)', self.use])) if '(n :' in body else self.guarded(self.test)
        self.forms.append('(define (after~) (typed (use it~ %s) (define r~ %s)))' % (' '.join(names), then))
        self.forms += ['(set! round~ (+ round~ 1))', '(if (= round~ 1) (back~ %s))' % self.two[0], '(after~)']
        if self.two[1] != t != 'Any' and self.two[1] not in t: self.forms[-2] = '(if (= round~ 1) (back~ %s))' % self.one[0]
        if self.chance(.8): self.forms = ['(begin %s)' % '\n'.join(self.forms)] if self.chance(.3) else self.forms

    def tell_body(self):
        """The forms stand in a procedure that runs more than once, or calls itself."""
        r, (out, names) = self.r, self.variable()
        used, what = self.later(names)
        inside = ['(typed %s)' % '\n'.join(out).replace('(define it~ %s)' % self.one[0], '(define it~ (if (= n 0) %s %s))' % (self.one[0], self.two[0])),
                  '(typed (use %s) (: f~ (-> Any)) (define (f~) %s))' % (' '.join(used), what)]
        if self.chance(.5): inside.insert(r.choice([1, 2]), '(define v~ (if (= n 0) (p~ 1) 0))')
        if self.chance(.4): inside.append('(typed (use f~) (: h~ (-> Any)) (define (h~) (f~)))')
        self.forms += ['(define kept~ (lambda () 0))', '(define (p~ n) %s\n(kept~) (set! kept~ %s) (%s))' % (
            '\n'.join(inside), 'f~', 'h~' if 'h~' in inside[-1] else 'f~'), '(p~ 0)', '(p~ 1)', '(p~ 0)', '(kept~)']
        if self.chance(.3): self.forms.append('(typed (use %s) %s)' % (' '.join(used), what))

    def tell_record(self):
        """The thing lies in a field, and somebody else can write there."""
        r, t = self.r, self.type
        changes = self.chance(.7)
        self.forms.append('(typed (: in~ %s) (define-record-type box~ (box~ in~) box?~ (in~ in~%s)))' % (t, ' in!~' if changes else ''))
        x = '(in~ b)'
        test = self.of(x, self.test)
        used = 'box~ in~' + (' in!~' if changes else '')
        write = '(in!~ b %s)' % self.two[0] if changes and self.chance(.7) else ''
        if self.chance(.5):
            self.forms.append('(typed (use %s) (: ok?~ (-> box~ Boolean)) (define (ok?~ b) (if %s #t #f)))' % (used, test)); test = '(ok?~ b)'; used += ' ok?~'
        if 'ok?~' in used and self.chance(.6):
            self.forms.append("(typed (use %s) (: f~ (-> (b : box~ where (ok?~ b)) Any)) (define (f~ b) %s))" % (used, r.choice([self.of(x, self.use), "(if (ok?~ b) 1 (car '()))"])))
            used += ' f~'; use = '(f~ b)'
        else: use = self.of(x, self.use)
        self.forms.append('(typed (use %s) (: g~ (-> box~ Any)) (define (g~ b) %s))' % (used, self.guarded(test, use, write)))
        for v, _ in (self.one, self.two): self.forms.append('(typed (use g~ box~) (g~ (box~ %s)))' % v)

    def tell_type(self):
        """Types have names, too, and two forms can mean different things by one."""
        r = self.r
        one, two = self.one, self.two
        self.forms.append('(typed (define-type T~ %s) (: f~ (-> T~)) (define (f~) %s))' % (one[1], one[0]))
        middle = '(define-type T~ %s)' % two[1] if self.chance(.7) else ''
        self.forms.append('(typed (use f~%s) %s (: g~ (-> T~ Any)) (define (g~ it~) %s) (g~ %s))' % (
            r.choice(['', ' T~']), middle, self.guarded(self.test) if self.chance(.5) else self.use, r.choice(['(f~)', two[0]])))

    def tell_replaced(self):
        """Code that nobody has checked gives a name to something else, and after that a form uses the name."""
        r, (out, names) = self.r, self.variable()
        self.forms.append('(typed %s)' % '\n'.join(n for n in out if 'g~' not in n))
        names = [n for n in names if n != 'g~']
        if self.chance(.5):             # a procedure
            self.forms, names = ['(typed %s(define (h~ x) %s))' % (self.line('h~', '(-> Any %s)' % self.one[1]), self.one[0])], ['h~']
        name = r.choice(names)
        new = '(lambda l %s)' % self.two[0] if name in ('h~', 'ok?~', 'set-it!~') else self.two[0]
        self.forms.append(r.choice(['(define %s %s)', '(define %s %s)', '(set! %s %s)', '(define-values (%s) %s)']) % (name, new))
        if self.chance(.3): self.forms.append('(typed (define v~ %s))' % self.two[0])
        used, what = self.later(names)
        if name == 'h~':
            used = ['h~']
            what = '(let ((it~ (h~ 1))) %s)' % (self.guarded(self.test) if self.chance(.4) else self.use)
        self.forms.append(r.choice(['(typed (use %s) %s)', '(typed (use %s) (define (f~) %s) (f~))']) % (' '.join(used), what))

    def tell_computed(self):
        """A type is computed, and the program knows by what."""
        r, one, two = self.r, self.one, self.two
        self.forms.append('(define (h~ x) (if (eqv? x 1) %s %s))' % (one[0], two[0]))
        named = self.chance(.4)
        t1 = 'T~' if named else one[1]
        self.forms.append("(type-rule! 'rule~ (lambda (arguments) (if (equal? arguments '(1)) '(-> Any %s) '(-> Any %s))))" % (
            t1, r.choice([two[1], 'Any']) if not named else 'Any'))
        self.forms.append('(typed %s(believe h~ (-> Any Any) by rule~)%s)' % (
            '(define-type T~ %s) ' % one[1] if named else '', ' (define n~ 1)' if self.chance(.7) else ''))
        there = 'n~' in self.forms[-1]
        number = 'n~' if there and self.chance(.7) else r.choice(['1', '1', '2', '(- 2 1)'])
        if self.chance(.2) and there: self.forms.insert(-1, self.forms.pop().replace('(define n~ 1)', '(define n~ 1) (: set-n!~ (-> Void)) (define (set-n!~) (set! n~ 2))'))
        what = '(let ((it~ (h~ %s))) %s)' % (number, self.guarded(self.test) if self.chance(.4) else self.use)
        middle = '(define-type T~ %s) ' % two[1] if named and self.chance(.6) else ''
        uses = 'h~' + (' n~' if number == 'n~' else '')
        self.forms.append('(typed (use %s) %s(: f~ (-> Any)) (define (f~) %s))' % (uses, middle, what))
        if number == 'n~' and self.chance(.6): self.forms.append('(typed (define n~ 2))')
        if self.chance(.3): self.forms.append("(typed (believe h~ (-> Any %s)))" % r.choice([two[1], 'Any']))
        self.forms.append('(f~)')

    def tell_constant(self):
        """A constant says more than its type, and the form that defines it can run once more."""
        r = self.r
        value, test, use = r.choice([('5', '(< 3 c~)', '(vector-ref (make-vector c~ 1) 4)'), ('"abc"', '(< 2 (string-length c~))', '(string-ref c~ 2)'),
                                     ("'(1 2)", '(pair? c~)', '(car c~)'), ("'a", "(eq? c~ 'a)", '(symbol->string c~)'),
                                     ('5', '(= c~ 5)', '(list-ref (list 1 2 3 4 5 6) c~)'), ('(vector 1 2)', '(= 2 (vector-length c~))', '(vector-ref c~ 1)')])
        other = r.choice(['2', '"a"', "'()", "'b", "'(1)", value, '(+ 2 3)', '(vector)'])
        self.forms.append('(typed (define c~ %s)%s)' % (value, r.choice(['', ' (define d~ %s)' % other, ' (: size~ (-> Any)) (define (size~) %s)' % use])))
        both = 'd~' in self.forms[-1]
        name = 'c~'
        if self.chance(.3): self.forms.append('(define %s c~)' % ('d~' if both else 'e~')); name = 'd~' if both else 'e~'
        body = '(if %s %s 0)' % (test, use) if self.chance(.3) else use
        self.forms.append('(typed (use %s) (: f~ (-> Any)) (define (f~) %s))' % (name, body.replace('c~', name)))
        if self.chance(.5): self.forms.append(self.forms[0] if self.chance(.4) else '(typed %s(define %s %s))' % (self.line('c~', r.choice(['Any', 'Integer', 'String']), .2), name, other))
        self.forms.append('(f~)')
        if self.chance(.3): self.forms.append('(size~)') if 'size~' in self.forms[0] else None
        if self.chance(.4):             # all of it twice
            self.forms = ['(define back~ #f)', '(define round~ 0)', '(begin (call/cc (lambda (k) (set! back~ k)))\n(set! round~ (+ round~ 1))\n%s\n(if (< round~ 3) (back~ 1)))' % '\n'.join(self.forms)]

    def tell_size(self):
        """A condition in a type names a variable, and others use both.  Do they mean the same one?"""
        r = self.r
        make, get = r.choice([('(make-vector %s 1)', '(vector-ref v~ i)'), ('(vector->list (make-vector %s 1))', '(list-ref v~ i)'), ('(make-string %s #\\a)', '(string-ref v~ i)')])
        way = r.choice(['number', 'number', 'thing'])
        ask = 'n~' if way == 'number' else {'(vector-ref': '(vector-length v~)', '(list-ref v': '(length v~)', '(string-ref': '(string-length v~)'}[get[:11]]
        small, large = r.sample(['0', '1', '3', '5', '8'], 2)
        first = ['%s(define n~ %s)' % (self.line('n~', 'Natural'), small)] if way == 'number' or self.chance(.5) else []
        named = [n for n in ['n~'] if first] + ['v~', 'get~']
        first.append('(define v~ %s)' % make % ('n~' if first else small))
        first.append('(: get~ (-> (i : Natural where (< i %s)) Any)) (define (get~ i) %s)' % (ask, get))
        what = lambda k, m: '(if (< %s %s) (get~ %s) 0)' % (k, m, k)
        change = r.choice(['again', 'again', 'other name', 'values', 'twice', 'assigned', 'back', 'nothing'])
        used, m = [n for n in named if n != 'v~' or way == 'thing'], ask
        if change == 'assigned' and way == 'number': first.append('(: more~ (-> Void)) (define (more~) (set! n~ %s))' % large)
        if change == 'values': first.append('(define-values (a~ . b~) (values %s %s))' % (ask.replace('(', '(').strip(), large) if self.chance(.5) else '(define-values all~ %s)' % named[0])
        forms = ['(typed %s)' % '\n'.join(first)]
        if self.chance(.4) and way == 'number':          # each in its own form
            forms = ['(typed %s)' % first[0], '(typed (use n~) %s)' % '\n'.join(first[1:])]
        if change in ('again', 'twice'):
            again = '(typed (define n~ %s))' % large if way == 'number' else '(typed (define v~ %s))' % (make % large)
            forms.append(again if change == 'again' else r.choice(forms))
        if change == 'other name':
            forms.append('(define o~ %s)' % r.choice(['n~', large, small]) if way == 'number' else '(define o~ %s)' % r.choice(['v~', make % large]))
            if self.chance(.5): forms.append('(typed (believe o~ %s))' % ('Natural' if way == 'number' else 'Any')) if forms[-1] != '(define o~ v~)' else None
            m = ask.replace('n~', 'o~').replace('v~', 'o~'); used = ['o~', 'get~']
        if change == 'values':
            if 'a~' in first[-1]: m = 'a~'; used = ['a~', 'get~']
            else: m = ask.replace(named[0], 'all~') if named[0] in ask else ask; used = ['all~', 'get~'] + (['v~'] if 'v~' in m else [])
        k = r.choice([large, small, '2', 'k'])
        inner = what(k, m)
        if change == 'assigned' and 'more~' in forms[0]: used.append('more~'); inner = '(begin (more~) %s)' % inner if self.chance(.5) else inner
        user = '(typed (use %s) (: f~ (-> Natural Any)) (define (f~ k) %s))' % (' '.join(dict.fromkeys(used)), inner)
        if self.chance(.3): user = '(typed (use %s) (: f~ (-> Natural Any)) (define (f~ k) %s))' % ('get~', what(k, r.choice(['2', '4'])))
        forms.insert(r.choice([len(forms), len(forms), len(forms) - 1]), user)
        if change == 'back' and way == 'number':
            forms = ['(define back~ #f)', '(define round~ 0)', '(define (ask~) (call/cc (lambda (k) (set! back~ k) %s)))' % small, '(define (after~) 0)',
                     '(typed (believe ask~ (-> Natural)) (: n~ Natural) (define n~ (ask~)))', '(after~)',
                     '(typed (use n~) %s)' % '\n'.join(first[1:]), '(define (after~) (typed (use n~ get~) (define r~ %s)))' % what(r.choice([large, small, '2']), 'n~'),
                     '(set! round~ (+ round~ 1))', '(if (= round~ 1) (back~ %s))' % large, '(after~)']
        else: forms.append('(for-each f~ (list 0 %s 2 4 7))' % small)
        self.forms += [f for f in forms if f]

    def tell_two_names(self):
        """A macro writes a typed form, and brings a thing of its own with a name that its user has, too."""
        r, (value, t), (value2, t2) = self.r, self.one, self.two
        x = r.choice(['it~', 'a'])
        what = lambda name, test, use: re.sub(r'\bit~', name, '(if %s %s 0)' % (test, use) if self.chance(.4) else use)
        mine, theirs = what(x, self.test, self.use), what(x, self.a(self.tests), self.a(self.uses))
        kind = r.choice(['let', 'define', 'use', 'belief', 'quote', 'quote', 'type', 'literal'])
        if kind == 'let':
            template = '(typed (define n (let ((%s %s)) (list %s e))))' % (x, value, mine)
            self.forms.append('(define-syntax m~ (syntax-rules () ((_ n e) %s)))' % template)
            self.forms.append('(m~ v~ (let ((%s %s)) %s))' % (x, value2, theirs))
        elif kind == 'define':
            self.forms.append('(define-syntax m~ (syntax-rules () ((_ n d e) (typed (: %s %s) (define %s %s) d (define n (lambda () (list %s e)))))))' % (x, t, x, value, mine))
            self.forms += ['(m~ v~ (define %s %s) %s)' % (x, value2, theirs), '(v~)']
        elif kind == 'use':
            self.forms.append('(typed (: %s %s) (define %s %s))' % (x, t2, x, value2))
            self.forms.append('(define-syntax m~ (syntax-rules () ((_ n u e) (typed %s (define %s %s) (define n (lambda () (list %s e)))))))' % ('(use u)', x, value, mine))
            self.forms += ['(m~ v~ %s %s)' % (x, theirs), '(v~)']
        elif kind == 'belief':
            self.forms.append('(define (h~) %s)' % value)
            self.forms.append('(define-syntax m~ (syntax-rules () ((_ n d e) (typed (believe h~ (-> %s)) d (define n (let ((it~ (h~))) (list %s e)))))))' % (t, re.sub(r'\ba\b', 'it~', mine) if x == 'it~' else '1'))
            self.forms.append('(m~ v~ (believe h~ (-> %s)) (let ((it~ (h~))) %s))' % (r.choice([t2, 'Any', t]), self.guarded(self.test) if self.chance(.3) else self.use))
        elif kind == 'quote':
            quoted = r.choice(["'%s", "(car '(%s))", "`%s", "(vector-ref #(%s) 0)", "(car (list '%s))"]) % 'x'
            inner = '(define-syntax w~ (syntax-rules () ((_ x) %s)))' % quoted
            given = r.choice(['5', '"s"', 'e', 'b', '(1 2)'])
            need = r.choice(['(symbol->string (w~ %s))', '(+ 1 (w~ %s))', '(string-length (w~ %s))', '(car (w~ %s))']) % given
            if self.chance(.5): self.forms += ['(typed %s)' % inner, '(typed (use w~) %s)' % need.replace('w~ e', 'w~ b')]
            else: self.forms += ['(define-syntax m~ (syntax-rules () ((_ n e) (typed %s (define n (list %s))))))' % (inner, need), '(m~ v~ %s)' % r.choice(['5', 'b', '"s"', "'b"])]
        elif kind == 'type':
            self.forms.append('(define-syntax m~ (syntax-rules () ((_ n T e) (typed (define-type U~ %s) (define-type T %s) (: g~ (-> U~ Any)) (define (g~ it~) %s) (define n (g~ e))))))' % (t2, t, self.use))
            self.forms.append('(m~ v~ %s %s)' % (r.choice(['U~', 'T~']), r.choice([value, value2])))
        else:                           # a macro asks whether a word is the one that it knows
            define = r.choice(['(define k~ 1)', '(define (k~) 1)'])
            macro = '(define-syntax w~ (syntax-rules (k~) ((_ k~) %s) ((_ x) %s)))' % (value, value2)
            need = '(let ((it~ (w~ %s))) %s)' % (r.choice(['k~', 'j~', '5']), self.use)
            first = '(typed %s %s (define j~ 2))' % (define, macro)
            self.forms += [first, '(typed (use w~ %s) %s)' % (' '.join(n for n in ('k~', 'j~') if n in need), need)] if self.chance(.6) else [
                '(typed %s (define j~ 2))' % define, '(typed (use k~ j~) %s %s)' % (macro, need)]
            if self.chance(.3): self.forms.insert(1, '(define j~ k~)')

    def behind_a_macro(self):
        """Some form comes out of a macro, and a part of it from whoever uses that."""
        r = self.r
        places = [i for i, f in enumerate(self.forms) if f.startswith('(typed')]
        if not places: return
        i = r.choice(places)
        form = self.forms[i]
        names = sorted(set(re.findall(r'[\w?!-]+~', form)))
        given = [n for n in names if self.chance(.6)] or names[:1]
        values = [v for v in (self.one[0], self.two[0]) if v in form]
        # a name that the template keeps for itself is another one: so all that the others use has to be given
        after = ' '.join(self.forms[:i] + self.forms[i + 1:])
        if self.chance(.75) or 'believe' in after or any(f.startswith('(set! ') for f in self.forms): given = [n for n in names if n in after or n in given]
        template, arguments = form, []
        if values and self.chance(.5): template = re.sub(r'(?<![^\s()])' + re.escape(values[0]) + r'(?![^\s()])', 'e', template); arguments.append(('e', values[0]))
        for k, n in enumerate(given):
            template = re.sub(r'(?<![\w?!-])' + re.escape(n), 'n%d' % k, template); arguments.append(('n%d' % k, n))
        self.forms[i:i + 1] = ['(define-syntax m~ (syntax-rules () ((_ %s) %s)))' % (' '.join(p for p, _ in arguments), template),
                               '(m~ %s)' % ' '.join(a for _, a in arguments)]

def border_program(r, together, fitting):
    """(what is in it, its forms)."""
    if r.random() < .4: return through_a_door(r)
    return Story(r, together, fitting).tell()

# ---- Running them.

PROGRAM = """(import (scheme base) (scheme char) (scheme cxr) (scheme inexact) (scheme lazy) (scheme case-lambda)
        (scheme write) (scheme eval) (scheme repl) (patina typed%s) (random-sessions))
(define env (interaction-environment))
"""
SECONDS, TOGETHER_IN_ONE = 12, 160
# These come from what the types of standard Scheme leave open: chapter 19.
LEFT_OPEN = re.compile(r'no exact representation|too large|out of memory')

def text_of(number, forms):
    return "(say \"@session %d\")\n(run-session env '(%s))\n" % (
        number, '\n'.join('(form %s)' % f for f in forms).replace('~', '-%d' % number))

def alone(forms):
    """The text of a program that can be run by itself."""
    return (PROGRAM % '').replace(' (random-sessions)', '').replace('(define env (interaction-environment))\n', '') + '\n'.join(forms).replace('~', '') + '\n'

def outcomes(run, programs, checked=True):
    """programs: {number: forms}.  For each its number, how it goes, and what is said: `well`, `fails`, `stopped` (by
    the checker or a guard, or the system takes it for no program), or `no end`.  run(text, seconds) gives what a
    process says."""
    waiting = dict(programs)
    while waiting:
        now = list(waiting)[:TOGETHER_IN_ONE]
        said = run(PROGRAM % ('' if checked else ' notation') + ''.join(text_of(n, waiting[n]) for n in now), SECONDS)
        parts = re.split(r'(?m)^@session (\d+)$', said)
        for number, words in zip(map(int, parts[1::2]), parts[2::2]):
            if number not in waiting: continue
            del waiting[number]
            if LEFT_OPEN.search(words): words = '@stopped ' + words.replace('@fails', '')
            words = words.replace('@fails ( ', '@stopped ( ')     # it says (raise 'stop) itself
            missing = re.search(r"@fails \(Undefined variable: (\S+) .* in (.*)", words)      # by whom?
            if missing and missing[2].startswith('(typed') < (missing[1] in re.split(r'[()\s]+', missing[2])):
                words = '@end'          # code that nobody has checked says a name that is not there, or that a macro has hidden
            how = [h for h in ('fails', 'stopped') if '@' + h in words] or ['well' if '@end' in words else 'no end']
            yield number, how[0], words.strip()
        if len(parts) < 3:              # not even the first one has begun
            for number in now: del waiting[number]
            yield now[0], 'no end', said[-400:]
