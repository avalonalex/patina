#!/usr/bin/env python3
"""random-programs.py SECONDS [--seed=N] [--jobs=N] [--right] [--planted] [--small] [--again] [--types]
                          [--borders] [--library=FOLDER] [--out=FILE] [--keep=FILE] [--ask=FILE [--about=WORDS]]

Looks for programs that the checker accepts and that fail all the same.

It takes the programs in the tests of (patina typed), also those that have to be refused, and changes them at
random.  The checker looks at the changed ones, many in one process.  Each one that it accepts runs,
in a process of its own.  Then its procedures are called with random arguments, as far as type lines
say what they take.  It is a failure
  - if there is an error that the program does not raise itself,
  - if a value is not what a type line promises,
  - if a program comes to its end, although the checker thinks that it never gets there.
A program that goes well runs once more as real typed forms: it exports its procedures, and they are
called from outside with anything, or it is cut in two, and the second part uses the first, and
something is defined again.  Then only the checker or a guard may complain.
What the types of standard Scheme leave open, such as (exact +inf.0), is no failure: see chapter 19 of
docs/TYPED_LIBRARY.md.  A program may stop by itself, run for ever, or need too much room.  That is no
failure.  And a program that changes a constant is left out, because the checker does not look for that.

--seed=N          where the random numbers start (default 1).  The same seed makes the same
                  programs, and the time says how many of them.
--jobs=N          so many Scheme processes run at a time (default 1)
--right           changes only the programs that are right, not those that have to be refused
--planted         makes one change to a right program: a mistake, such as (car 5), before an expression
--small           changes no programs of the tests, but small ones that it makes itself: a value of which the type
                  does not say all, a test of it, and something that needs to know the answer
--again           changes no programs, but makes small ones in which a continuation comes back to a place before
                  some definitions: then a variable has another value, and what was found out about the first one is
                  not true any more
--types           changes no programs, but makes some about types that have no end, and about many types that name
                  each other.  They do nothing of any use.  The question is whether the checker comes to an answer.
                  Give it 45 seconds or more: after 20 seconds of work there is no answer
--borders         changes no programs, but makes small ones of several typed forms, and of code that nobody has checked:
                  what one form has defined another one uses, or defines again, or a value comes in through a
                  guard.  See borders.py.  With --keep it also keeps those that are refused, and fail
--library=FOLDER  the checker is patina/typed.sld in this folder (default: lib of this checkout)
--out=FILE        gets what was found, each time a whole program that can be run again
--keep=FILE       gets programs that this checker refuses and that do fail, a few for each kind of
                  complaint, for --ask with another checker
--ask=FILE        makes no programs: does this checker accept one of those in this file?
--about=WORDS     a complaint of the other checker: programs with one like it are asked about first

PATINA is the binary (default: target/release/patina of this checkout), and PATINA_LIBRARY_PATH says
where the standard libraries are (default: lib of this checkout).  The exit status is 1 if a program
is accepted and fails, or with --types if there is no answer, and 2 if no program was checked.  Each
Scheme process gets a few seconds and 1000 MB, and none is left when this script ends or is interrupted.
"""
import argparse, json, collections, concurrent.futures, itertools, math, os, pathlib, random, re, signal
import subprocess, sys, tempfile, threading, time
import borders
from programs import patina, programs, root

env = dict(os.environ)
env.setdefault('PATINA_LIBRARY_PATH', str(root / 'lib'))

BATCH = 300                             # so many programs are checked in one process
CHECK_SECONDS, RUN_SECONDS, SESSION_SECONDS = 10, .4, 4        # of processor time: for a batch,
                                        # for one program, and for one with real typed forms
SLOW = 3                                # seconds: a check that takes longer is reported
MEGABYTES = 1000                        # a process that has more is stopped

# ---- Forms.  A list is a list, and everything else is a string, as it stands in the text.

TOKEN = re.compile(r'''(?: \s | ;[^\n]* )*
    ( "(?:[^"\\] | \\.)*" | \|[^|]*\| | \#\\.[^\s()";']* | \#u8\([^()]*\) | \#\( | ,@ | [()'`,]
    | [^\s()"';`,]+ )''', re.X | re.S)
SHORT = {"'": 'quote', '`': 'quasiquote', ',': 'unquote', ',@': 'unquote-splicing'}

def read(text):
    """The forms in a text.  '(a) becomes ['quote', ['a']], and #(a) becomes ['#(', 'a']."""
    tokens = TOKEN.findall(text)[::-1]
    def form():
        token = tokens.pop()
        if token in SHORT: return [SHORT[token], form()]
        if token not in ('(', '#('): return token
        parts = [] if token == '(' else ['#(']
        while tokens[-1] != ')': parts.append(form())
        tokens.pop()
        return parts
    forms = []
    while tokens: forms.append(form())
    return forms

def show(form):
    if isinstance(form, str): return form
    if form[:1] == ['quote'] and len(form) == 2: return "'" + show(form[1])
    if form[:1] == ['#(']: return '#(' + ' '.join(map(show, form[1:])) + ')'
    return '(' + ' '.join(map(show, form)) + ')'

def lay_out(form, indent=0):
    """The same, on several lines if it is long."""
    text = show(form)
    if indent + len(text) < 96 or isinstance(form, str) or form[:1] in (['quote'], ['#(']):
        return text
    has_head = isinstance(form[0], str)
    deeper = indent + (2 if has_head else 1)
    together = 2 if has_head and len(show(form[1:2])) < 72 - indent else 1      # on the first line
    lines = [' '.join(lay_out(part, deeper) for part in form[:together])]
    lines += [lay_out(part, deeper) for part in form[together:]]
    return '(' + ('\n' + ' ' * deeper).join(lines) + ')'

def can_be_written(form):
    """Whether dots stand only before the last part of a list."""
    if isinstance(form, str): return form != '.'
    if '.' in form and (form.count('.') > 1 or form.index('.') != len(form) - 2 or len(form) < 3 or form[0] == '#('):
        return False
    return all(can_be_written(part) for part in form if part != '.')

def names_in(form):
    """The names in a form, but not what stands in a quote."""
    if isinstance(form, str):
        return [] if re.match(r'["#.\d]|[-+](\.?\d|inf|nan|i$)', form) else [form]
    if form[:1] == ['quote']: return []
    return [name for part in form for name in names_in(part)]

def variables_in(form):
    """The same without the names at the beginning of a list, which are mostly no variables."""
    if isinstance(form, str) or form[:1] == ['quote']: return names_in(form)
    return [name for i, part in enumerate(form) if i > 0 or isinstance(part, list)
            for name in variables_in(part)]

def places(form, place=()):
    """All places in a form: () is the form itself, and (2, 0) the first part of its third part."""
    yield place
    if isinstance(form, list):
        for i, part in enumerate(form): yield from places(part, place + (i,))

def at(form, place):
    for i in place: form = form[i]
    return form

def with_at(form, place, new):
    """The form with something new at this place."""
    if not place: return new
    i = place[0]
    return form[:i] + [with_at(form[i], place[1:], new)] + form[i + 1:]

def programs_of_the_tests(right):
    """(where it stands, its forms) for each program in the tests, or only for those that are right."""
    for kind, where, text in programs(('good',) if right else ('good', 'bad', 'strict', 'refused', 'says')):
        forms = read(text)
        if {'trust', 'believe'} & set(names_in(forms)): continue        # these may well be wrong
        if '#0=' in text: continue      # the parts of a ring cannot be moved apart
        if '-file' in text or 'environment' in text: continue   # nobody has read these programs, so
                                        # they touch no files, and they load nothing
        if all(isinstance(form, list) and form for form in forms): yield where, forms

# ---- Changes.

# One word of a line can take the place of another.
ALIKE = [line.split() for line in '''
    < <= > >= =
    = eq? eqv? equal?
    + - *
    - quotient remainder modulo
    max min
    0 1 2 -1
    1 1/2 1.0 +nan.0 +inf.0
    #t #f
    car cdr cadr
    cons list append
    and or
    if when unless
    null? pair? list?
    integer? exact-integer? rational? real? number?
    boolean? char? integer? null? number? pair? procedure? string? symbol? vector?
    positive? negative? zero? even? odd?
    exact inexact floor round abs
    length vector-length string-length
    vector-ref list-ref string-ref
    map for-each
    memq memv member
    assq assv assoc
    let let* letrec letrec*
    let-values let*-values
    Integer Natural Rational Float Real Number Any
    Integer String Symbol Boolean Char Null
    Listof Vectorof
    U Pairof
    car cdr cadr cddr caar cdar caddr
    vector list
    vector-set! vector-fill!
    + - * max min quotient
    symbol->string number->string string->symbol
    Integer Natural Real Rational Number Any String Symbol Boolean Null Float Nothing
    A B
    Listof Vectorof Promiseof Parameterof
    U Pairof List
    call/cc force
    delay delay-force
    if and or begin when unless
    cond case
    1 0 -1 5 1/2 1.5 "a" #t #f'''.strip().split('\n')]
CONSTANTS = read('''0 1 -1 1/2 1.0 +nan.0 #t #f "s" 'a '() '(1 2) '("a" b) (list 1) (vector 1 "s") (vector 1 2)
    (lambda (x) x) car''')
SOME_TYPES = read('''Integer String Symbol Any Boolean Null Real Natural (Listof Integer) (Listof Any)
    (Vectorof Integer) (Vectorof Any) (U Integer String) (U Integer #f) (Pairof Any Any) (-> Any Any)
    (-> Integer Integer) (Vectorof Real) Vector Procedure Nothing''')
KINDS = '''boolean? char? exact-integer? list? null? number? pair? procedure? real? string? symbol?
    vector?'''.split()
FAIL = ['5']                    # a call of 5: accepted only where the checker expects nobody
MISTAKES = read('''(car 5) (5) (string-length "a" "b") (vector-ref (vector 1) 1) nobody-defines-this
    (/ 1 0) (letrec ((it (it))) it)''')

# What needs a value of one kind, or almost: a test of `it`, and then one of these.
USES = read('''(car it) (cdr it) (vector-ref it 0) (vector-ref it 1) (+ it 1) (< it 1) (even? it) (exact it)
    (vector-ref (vector 1 2 3) it) (make-vector it 0) (list-ref (list 1 2 3) it) (numerator it) (/ 1 it)
    (string-length it) (string-ref it 0) (symbol->string it) (char-upcase it) (length it) (cadr it) (it) (it 1)
    (vector-set! it 0 'a) (apply + it) (- (car it) 1) (string-append (car it) "s") (+ 1 (vector-ref it 0))''')
MORE_TESTS = read('''(<= 0 it) (< it 3) (= 0 it) (not it) it (eq? it 'a) (eqv? it 5) (equal? it '(1 2)) (memv it '(0 1 a))
    (and (pair? it) (string? (car it))) (and (pair? it) (exact-integer? (car it))) (integer? it) (rational? it)
    (and (vector? it) (< 0 (vector-length it))) (and (exact-integer? it) (<= 0 it 2))''')

# What belongs together: values with a type that says less than they are, tests that tell more about
# them, and what needs to know that.  A number that is almost an integer is of interest here, and `9` is not.
TOGETHER = [[read(line) for line in lines.strip().split('\n')] for lines in '''
    (ann 1.0 Real) (ann 2 Real) (ann 1/2 Real) (ann 0 Integer) (ann -1 Integer) (ann 3 Integer) (ann +nan.0 Real)
        (ann +i Number) (ann 1.0 Any) (ann 0 (U Integer #f)) (ann 0.0 Real) (ann 5 Natural)
    (integer? it) (rational? it) (real? it) (number? it) (exact-integer? it) (exact? it) (<= 0 it) (< it 3) (= 0 it) (= it 1)
        (< 0 it) (eqv? it 0) (eqv? it 1) (equal? it 1) (memv it '(0 1 2)) (zero? it) (positive? it) (and (integer? it) (<= 0 it 2))
        (< 0 it 3) (<= it 2) (> it 0) (<= it it)
    (vector-ref (vector 1 2 3) it) (make-vector it 0) (list-ref (list 1 2 3) it) (numerator it) (/ 1 it) (even? it) (exact it)
        (< it 1) (string-ref "abc" it) (inexact it) (quotient 5 it) (vector-ref (make-vector 3 0) (- it 1)) (exact (floor it))
        (vector-ref (vector 1 2) (* it 1)) (list-tail (list 1 2) it) (integer->char it)

    (ann (list 1 "a") (Listof Any)) (ann '() (Listof Integer)) (ann (list 1 2) (Listof Integer)) (ann (cons 1 2) Any)
        (ann '(1 2) Any) (ann '() Any) (ann (list 1) (U #f (Listof Integer))) (ann (list "a" 1) (Listof (U Integer String)))
        (ann (list #f 1) (Listof (U Integer #f)))
    (pair? it) (null? it) (list? it) (not it) (= 1 (length it)) (= 0 (length it)) (< 1 (length it)) (memv 1 it) (member "a" it)
        (and (pair? it) (pair? (cdr it))) (and (pair? it) (string? (car it))) (and (pair? it) (exact-integer? (car it)))
        (assv 1 (list it)) (equal? it '(1 2)) (eq? it '())
    (car it) (cdr it) (cadr it) (length it) (- (car it) 1) (string-append (car it) "s") (apply + it) (list-ref it 1) (+ 1 (cadr it))
        (for-each car it) (map - it) (list-tail it 1) (string-length (cadr it)) (reverse it) (cddr it) (vector (caar it))

    (ann (vector 1 2) (Vectorof Integer)) (ann (vector) (Vectorof Integer)) (ann (vector 1 "a") Vector) (ann (vector 1) Any)
        (ann "abc" Any) (ann "" String) (ann (vector "a") (Vectorof Any)) (ann "ab" (U String Integer)) (ann 'a (U Symbol String))
        (ann #\\a Any)
    (vector? it) (< 0 (vector-length it)) (= 2 (vector-length it)) (and (vector? it) (< 1 (vector-length it))) (string? it)
        (< 0 (string-length it)) (symbol? it) (char? it) (equal? it "ab") (eq? it 'a) (and (vector? it) (exact-integer? (vector-ref it 0)))
        (string=? it "abc")
    (vector-ref it 0) (vector-ref it 1) (+ 1 (vector-ref it 0)) (vector-set! it 0 'a) (string-ref it 0) (string-length it)
        (symbol->string it) (char-upcase it) (string-append it "s") (vector-length it) (vector-fill! it "a") (substring it 1 2)

    (ann car Any) (ann (lambda (x) x) Procedure) (ann (lambda (x) x) (U #f (-> Integer Integer))) (ann #f (U #f (-> Integer Integer)))
        (ann (lambda () 1) Any) (ann (lambda l l) Any)
    (procedure? it) it (not it) (eq? it car)
    (it) (it 1) (it "a") (it 1 2) (map it '(1)) (+ 1 (it 1))'''.replace('\n        ', ' ').split('\n\n')]
# Something of a wider type, as which one can write into it.
WIDER = {t: read(ts) for t, ts in (line.split(None, 1) for line in '''Integer Any Real (U Integer String) Number
    String Any (U String Integer)
    Symbol Any (U Symbol Integer)
    Any Integer String
    Natural Integer Any'''.split('\n'))}

# How often each kind of change is made: to a program, to a word, to a longer form in a type line,
# and to a longer form elsewhere.
TO_A_PROGRAM = {'at one place': 45, 'a word': 17, 'ask again': 22, 'one more call': 7,
                'another name': 4, 'move a definition': 5}
TO_A_WORD = {'one like it': 75, 'a name': 15, 'a constant': 10}
TO_A_FORM = {'a part of it': 17, 'exchange': 13, 'leave out': 13, 'twice': 8, 'from elsewhere': 24}
TO_CODE = dict(TO_A_FORM, **{'change something first': 10, 'fail': 4, 'detour': 14, 'mistake first': 4,
                               'test and use': 14, 'use': 6, 'together': 16, 'another meaning': 5})

def one_of(rnd, weights): return rnd.choices(list(weights), weights.values())[0]

def another_word(word, rnd):
    groups = [group for group in ALIKE if word in group]
    return rnd.choice([w for w in rnd.choice(groups) if w != word]) if groups else word

def renamed(form, old, new):
    if isinstance(form, str): return new if form == old else form
    return [renamed(part, old, new) for part in form]

class Change:
    """A random change of a program."""
    def __init__(self, program, rnd, others=()):
        self.program, self.rnd, self.others = program, rnd, others
        all_places = [p for p in places(program) if len(p) > 1 and at(program, p) != '#(']
        def in_a_type(p):               # of a type line, or of an ann
            return (program[p[0]][0] == ':' and p[1] > 1
                    or any(i == 2 and at(program, p[:n])[:1] == ['ann'] for n, i in enumerate(p) if n))
        self.in_types = [p for p in all_places if in_a_type(p)]
        self.in_code = [p for p in all_places if program[p[0]][0] != ':' and not in_a_type(p)]

    def plant(self):
        """A mistake before one expression."""
        place = self.rnd.choice([p for p in self.in_code if (len(p) > 2 or p[-1] > 1)
                                 and at(self.program, p) != '.'])
        return with_at(self.program, place, ['begin', self.rnd.choice(MISTAKES), at(self.program, place)])

    def make(self):
        """The changed program, or None if what was tried does not fit."""
        kind = one_of(self.rnd, TO_A_PROGRAM)
        if kind == 'move a definition': return self.move_a_definition()
        if kind == 'another name': return self.another_name()
        if kind == 'one more call': return self.one_more_call()
        if kind == 'ask again': return self.ask_again()
        in_a_type = self.in_types and (not self.in_code or self.rnd.random() < .25)
        some = self.in_types if in_a_type else self.in_code
        if kind == 'a word': some = [p for p in some if isinstance(at(self.program, p), str)]
        if not some: return None
        place = self.rnd.choice(some)
        old = at(self.program, place)
        new = (self.another_word(old, place) if isinstance(old, str) else
               self.another_form(old, place, in_a_type))
        return None if new is None else with_at(self.program, place, new)

    def move_a_definition(self):
        """A definition or a type line comes earlier or later, or not at all."""
        program = list(self.program)
        moved = program.pop(self.rnd.randrange(len(program)))
        if self.rnd.random() < .7: program.insert(self.rnd.randrange(len(program) + 1), moved)
        return program

    def one_more_call(self):
        """A call of a procedure of the program at the end, with arguments of any type."""
        heads = [form[1] for form in self.program
                 if form[0] == 'define' and isinstance(form[1], list)]
        if not heads: return None
        f, *parameters = self.rnd.choice(heads)
        types = Types(self.program, self.rnd)
        return self.program + [[f] + [types.value('Any', 2) for x in parameters if x != '.']]

    def another_name(self):
        """In one definition, a variable gets another name.  This makes no difference, or the name
        means something else now: do Scheme and the checker agree on what?"""
        i = self.rnd.randrange(len(self.program))
        old, new = self.name_for((i,)), self.name_for((i,))
        return with_at(self.program, (i,), renamed(self.program[i], old, new))

    def another_word(self, word, place):
        kind = one_of(self.rnd, TO_A_WORD)
        if kind == 'one like it': return another_word(word, self.rnd)
        return self.name_for(place) if kind == 'a name' else self.rnd.choice(CONSTANTS)

    def another_form(self, form, place, in_a_type):
        rnd, kind = self.rnd, one_of(self.rnd, TO_A_FORM if in_a_type else TO_CODE)
        if kind == 'from elsewhere':
            if in_a_type and rnd.random() < .5: return rnd.choice(SOME_TYPES)
            if self.others and not in_a_type and rnd.random() < .5:
                other = Change(rnd.choice(self.others)[1], rnd)         # another program
                longer = [p for p in other.in_code if isinstance(at(other.program, p), list)]
                return at(other.program, rnd.choice(longer))
            return at(self.program, rnd.choice(self.in_types if in_a_type else self.in_code))
        if kind == 'change something first': return ['begin', self.something_changes(place), form]
        if kind == 'fail': return FAIL
        if kind == 'mistake first': return ['begin', rnd.choice(MISTAKES), form]
        if kind == 'detour': return self.detour(form)
        if kind == 'another meaning':   # of a name that stands in this form
            here = [name for name in set(names_in(form)) if any(name in group for group in ALIKE)]
            if not here: return None
            name = rnd.choice(sorted(here))
            return ['let', [[name, rnd.choice([another_word(name, rnd), '5', ['lambda', 'l', rnd.choice(CONSTANTS)]])]], form]
        if kind == 'together':
            values, tests, uses = rnd.choice(TOGETHER)
            value, test, use = rnd.choice(values), rnd.choice(tests), rnd.choice(uses)
            if rnd.random() < .3: value = self.detour(value)
            if rnd.random() < .2: test = ['let', [['it2', 'it']], rnd.choice([test, renamed(test, 'it', 'it2')])]
            answers = [use, form] if rnd.random() < .8 else [form, use]
            if rnd.random() < .3: answers = [['begin', self.something_changes(place, ['it']), a] for a in answers]
            return ['let', [['it', value]], ['if', test, *answers]]
        if kind in ('use', 'test and use'):
            value = form if rnd.random() < .5 else self.detour(form)
            if rnd.random() < .3: value = self.detour(rnd.choice(CONSTANTS))
            use = rnd.choice(USES)
            if kind == 'use': return ['let', [['it', value]], use]
            return ['let', [['it', value]], ['if', self.a_test(), *rnd.choice([(use, form), (form, use)])]]
        parts = range(1 if form and isinstance(form[0], str) else 0, len(form))     # not the head
        if not parts: return None
        i, j = rnd.choice(parts), rnd.choice(parts)
        if kind == 'a part of it': return form[i]
        if kind == 'exchange': return with_at(with_at(form, (i,), form[j]), (j,), form[i])
        if kind == 'leave out': return form[:i] + form[i + 1:]
        if kind == 'twice': return form[:i] + [form[i]] + form[i:]

    def name_for(self, place):
        """A variable of the program, mostly from the same definition or type line."""
        near = self.program if self.rnd.random() < .3 else self.program[place[0]]
        return self.rnd.choice(variables_in(near) or ['x'])

    def a_test(self):
        """A test of `it`."""
        if self.rnd.random() < .5: return self.rnd.choice(MORE_TESTS)
        return [self.rnd.choice(KINDS), 'it']

    def detour(self, form):
        """The same value in another way.  Or only if a test says yes, or no; this may be accepted
        only if the checker is right about the value."""
        test = self.a_test()
        constant, some_type = self.rnd.choice(CONSTANTS), self.rnd.choice(SOME_TYPES)
        return self.rnd.choice([
            ['let-values', [[['it'], form], [['it2'], constant]], 'it'],
            ['let-values', [[['it'], constant], [['it2'], 'it']], 'it2'], ['values', form, constant],
            ['let', [['it', form]], ['let', [['get', ['lambda', [], 'it']]],
                                     ['set!', 'it', constant], ['get']]],
            ['let', 'loop', [['i', '0'], ['it', form]],
             ['if', ['<', 'i', '2'], ['loop', ['+', 'i', '1'], constant], 'it']],
            ['let', 'loop', [['i', '0'], ['it', constant]],
             ['if', ['<', 'i', '2'], ['loop', ['+', 'i', '1'], form], 'it']],
            ['let', [['it', ['make-parameter', form]]], ['parameterize', [['it', constant]], ['it']]],
            ['car', ['map', ['lambda', ['it'], 'it'], ['list', form, constant]]],
            ['cadr', ['map', ['lambda', ['it'], 'it'], ['list', form, constant]]],
            ['guard', ['it', [test, 'it']], ['raise', form]],
            ['let', [['l', ['list', form, constant]]], ['set-car!', 'l', constant], ['car', 'l']],
            ['let*', [['it', ['vector', form]], ['it2', 'it']], ['vector-set!', 'it2', '0', constant],
             ['vector-ref', 'it', '0']],
            ['call-with-values', ['lambda', [], ['values', form, constant]], ['lambda', ['it', 'it2'], 'it']],
            ['case', form, [['1', 'a'], constant], ['else', form]],
            ['ann', form, some_type], ['force', ['delay', form]], ['cadr', ['list', '1', form]],
            # through a template: after a comma comes code, also in a vector
            ['car', ['quasiquote', [['unquote', form]]]], ['cdr', ['quasiquote', ['a', '.', ['unquote', form]]]],
            ['vector-ref', ['quasiquote', ['#(', 'a', ['unquote', form]]], '1'],
            ['cadr', ['quasiquote', ['a', ['unquote-splicing', ['list', form, constant]]]]],
            # it comes back, with another value
            ['let*', [['n', '0'], ['k', ['ann', '#f', 'Any']], ['it', ['call/cc', ['lambda', ['c'], ['set!', 'k', 'c'], form]]]],
             ['set!', 'n', ['+', 'n', '1']], ['if', ['and', ['=', 'n', '1'], ['procedure?', 'k']], ['k', constant]], 'it'],
            ['let*', [['n', '0'], ['it2', constant], ['it', ['call/cc', ['lambda', ['c'], ['c', form]]]]],
             ['set!', 'n', ['+', 'n', '1']], ['if', ['=', 'n', '1'], ['set!', 'it2', 'it']], 'it2'],
            ['ann', ['call/cc', ['lambda', ['k'], ['k', form]]], some_type],
            ['let-values', [[['it', 'it2'], ['values', form, constant]]], 'it'],
            ['let', [['it', form]], ['set!', 'it', constant], 'it'],
            ['let', [['it', ['vector', form]]], ['vector-set!', 'it', '0', constant],
             ['vector-ref', 'it', '0']],
            [['make-parameter', form]], ['cond', [form, '=>', ['lambda', ['it'], 'it']], ['else', constant]],
            ['or', form, constant], ['and', form, constant],
            ['guard', ['e', ['#t', form]], ['raise', '1']],
            [['ann', ['lambda', ['it'], 'it'], ['All', ['A'], ['->', 'A', 'A']]], form],
            ['car', ['map', ['lambda', ['it'], 'it'], ['list', form]]],
            ['let', [['it', form]], ['if', test, 'it', FAIL]],
            ['let', [['it', form]], ['if', test, FAIL, 'it']],
            ['let', [['it', form]], 'it'], [['lambda', [], form]], [['lambda', ['it'], 'it'], form],
            ['if', '#t', form, self.rnd.choice(CONSTANTS)], ['car', ['list', form]],
            ['call/cc', ['lambda', ['k'], ['k', form]]], ['vector-ref', ['vector', form], '0'],
            ['apply', ['lambda', 'l', ['car', 'l']], ['list', form]],
            ['guard', ['e', ['#f', '0']], form]])

    def something_changes(self, place, names=()):
        """A form that gives a variable another value, or changes what it stands for: a pair, a
        vector, or a record.  The new value is of the right type, if type lines tell which one."""
        rnd, types = self.rnd, Types(self.program, self.rnd)
        def new(t): return self.name_for(place) if rnd.random() < .2 else types.value(t, 2)
        x = rnd.choice(names or [self.name_for(place)])
        t = types.of_variable(x, self.program[place[0]])
        kind, parts = head_and_parts(t)
        if kind == 'U': kind, parts = head_and_parts(rnd.choice(parts))
        element = parts[0] if parts else 'Any'
        changes = [['set!', x, new(t)]]
        if kind in ('Listof', 'Pairof', 'List', 'Any'):
            changes += [['set-car!', x, new(element)]]
        if kind in ('Vectorof', 'Vector', 'Any'):
            changes += [['vector-set!', x, '0', new(element)], ['vector-fill!', x, new(element)]]
        if types.records and (kind in types.records or kind == 'Any'):
            modifier, t = self.modifier_of_a_field(types, kind)
            changes += [[modifier, x, new(t)]]
        change = rnd.choice(changes)
        # Sometimes a procedure makes the change, or it is made by another name, or it stands in a
        # template.  Or something is written into it as a thing of a wider type.
        if element != 'Any' or rnd.random() < .5:
            wide = rnd.choice(WIDER.get(element if isinstance(element, str) else 'Any') or ['Any'])
            as_t = rnd.choice([['Vectorof', wide], ['Listof', wide]] if kind == 'Any' else
                              [[kind, wide]] if kind in ('Vectorof', 'Listof') else [t])
            if as_t is not t and rnd.random() < .4:
                how = ['vector-set!', 'it', '0'] if as_t[0] == 'Vectorof' else ['set-car!', 'it']
                return ['let', [['it', ['ann', x, as_t]]], how + [new(wide)]]
        return rnd.choice([change, change, change, [['lambda', [], change]],
                           ['quasiquote', rnd.choice([['#(', ['unquote', change]], [['unquote', change], '.', 'a']])],
                           ['let', [['it', x]], with_at(change, (1,), 'it')]])

    def modifier_of_a_field(self, types, record):
        """The modifier of a field, and what type the field has.  If it has none, it gets one."""
        if record not in types.records: record = self.rnd.choice(list(types.records))
        i = next(i for i, form in enumerate(self.program) if form[1:2] == [record])
        j = self.rnd.randrange(4, len(self.program[i]))
        field, reader, modifier, *_ = self.program[i][j] + ['set-%s!' % self.program[i][j][0]]
        self.program = with_at(self.program, (i, j), [field, reader, modifier])
        return modifier, types.fields(record)[1].get(field, 'Any')

    def known_answers(self):
        """(place, test) for each place that depends on the answer to a test."""
        for place in self.in_code:
            form = at(self.program, place)
            if form[:1] in (['if'], ['when'], ['unless']):
                for i in range(2, len(form)): yield place + (i,), form[1]
            if form[:1] in (['and'], ['or']):
                for i in range(2, len(form)): yield place + (i,), form[self.rnd.randrange(1, i)]
            if form[:1] == ['cond']:
                clauses = [i for i, c in enumerate(form) if isinstance(c, list) and len(c) > 1]
                for n, i in enumerate(clauses):         # its own test, or that of one before it
                    test = form[self.rnd.choice(clauses[:n + 1])][0]
                    if test != 'else': yield place + (i, len(form[i]) - 1), test

    def ask_again(self):
        """(if test a b) becomes (if test (if test a (5)) b).  The checker may accept this only
        if the second answer has to be the same.  Sometimes the second test is a bit different, and
        sometimes something changes in between."""
        rnd, known = self.rnd, list(self.known_answers())
        if not known: return None
        place, test = rnd.choice(known)
        while test[:1] in (['and'], ['or'], ['not']) and len(test) > 1 and rnd.random() < .7:
            test = rnd.choice(test[1:])
        if isinstance(test, list) and test and rnd.random() < .5:
            i = 0 if rnd.random() < .7 else rnd.randrange(len(test))
            if isinstance(test[i], str): test = with_at(test, (i,), another_word(test[i], rnd))
        new = ['if', test] + rnd.sample([at(self.program, place), FAIL], 2)
        if variables_in(test) and rnd.random() < .5:
            new = ['begin', self.something_changes(place, variables_in(test)), new]
        return with_at(self.program, place, new)

def small_program(rnd):
    """(what is in it, its forms): a value, a test, and what needs to know the answer."""
    values, tests, uses = rnd.choice(TOGETHER)
    value, test, use, other = rnd.choice(values), rnd.choice(tests), rnd.choice(uses), rnd.choice(uses)
    where = 'small: %s %s' % (show(test), show(use))
    if rnd.random() < .4: test = [rnd.choice(['and', 'and', 'or']), test, rnd.choice(tests)]
    if rnd.random() < .15: test = ['not', test]
    answers = [use, rnd.choice(['0', '0', '"no"', 'it', FAIL, other, ['if', rnd.choice(tests), use, FAIL]])]
    if rnd.random() < .3: answers.reverse()
    body, t, another = ['if', test, *answers], value[2], rnd.choice(values)
    return where, rnd.choice([
        [['let', [['it', value]], body]],
        [[':', 'f', ['->', t, 'Any']], ['define', ['f', 'it'], body], ['f', value[1]]],
        [[':', 'f', ['->', t, t, 'Any']], ['define', ['f', 'it', 'it2'], body], ['f', value[1], value[1]]],
        [['let', 'loop', [['n', '0'], ['it', value]], ['if', ['<', 'n', '2'], ['loop', ['+', 'n', '1'], another], body]]],
        [['let*', [['it', value], ['it2', rnd.choice(['it', another])]], body]],
        [['let', [['it', value]], ['let', [['later', ['lambda', [], body]]], ['set!', 'it', another], ['later']]]],
        [[':', 'ok?', ['->', t, 'Boolean']], ['define', ['ok?', 'it'], ['if', test, '#t', '#f']],
         ['let', [['it', value]], ['if', ['ok?', 'it'], *answers]]],
        [[['ann', ['lambda', ['f'], ['f', value[1]]], ['->', ['->', t, 'Any'], 'Any']], ['lambda', ['it'], body]]],
        [['define-record-type', 'box', ['box', 'in'], 'box?', ['in', 'in', 'in!']], [':', 'in', t],
         [':', 'f', ['->', 'box', 'Any']],
         ['define', ['f', 'b'], ['let', [['it', ['in', 'b']]], ['if', test, *renamed(answers, 'it', ['in', 'b'])]]],
         ['f', ['box', value[1]]]]])

# What gets k, and gives a value.  With all of these somebody can call it later through (back v).
KEEPS = [read(way)[0] for way in """
    (begin (set! back (lambda (v) (k v))) 0)   (let ((j k)) (set! back (lambda (v) (j v))) 0)
    (begin (set! back k) 0)   (let loop ((v 0)) (set! back loop) (if (eqv? v 0) 0 (k v)))
    (begin (define (h v) (k v)) (set! back h) 0)   (begin (for-each (lambda (x) (set! back (lambda (v) (k x)))) '(1)) 0)
    (begin (set! back (car (list k))) 0)   (begin (keep! k) 0)   (do ((i 0 (+ i 1))) ((= i 1) 0) (set! back k))
    (call/cc (lambda (j) (set! back (lambda (v) (k v))) (j 0)))   (guard (e (#t (set! back k) 0)) (raise 1))
    (with-exception-handler (lambda (e) (set! back k) 0) (lambda () (raise-continuable 1)))
    (dynamic-wind (lambda () 0) (lambda () (set! back k) 0) (lambda () 0))
    (let ((p (delay (begin (set! back k) 0)))) (force p))   (call-with-values (lambda () (values k 0)) (lambda (j n) (set! back j) n))
    (parameterize ((p k)) (set! back (p)) 0)   (cond (k => (lambda (j) (set! back j) 0)) (else 0))
    (begin (set! back (vector-ref `#(,k) 0)) 0)   (begin (set! back (cdr `(1 . ,k))) 0)""".strip().replace('   ', '\n').split('\n') if way.strip()]

def comes_back(rnd):
    """Something is defined, tested and used, and then it is defined once more by a continuation."""
    values, tests, uses = rnd.choice(TOGETHER)
    one, two = rnd.choice(values), rnd.choice(values)
    test, use, how = rnd.choice(tests), rnd.choice(uses), rnd.choice(KEEPS)
    t = one[2] if one[2] == two[2] else ['U', one[2], two[2]]
    take = ['call/cc', ['lambda', ['k'], ['ann', 'k', ['->', 'Any', 'Nothing']], how]]
    if rnd.random() < .1: take = ['let', [['cc', 'call/cc']], ['cc', take[1]]]
    take, at_the_top = ['ann', take, 'Any'], rnd.random() < .4
    line = lambda x, t: [[':', x, t]] if rnd.random() < .8 else []
    before = [[':', 'back', ['->', 'Any', 'Any']], ['define', 'back', ['lambda', ['v'], '0']],
              [':', 'keep!', ['->', ['->', 'Any', 'Any'], 'Any']], ['define', ['keep!', 'f'], ['set!', 'back', 'f']],
              [':', 'p', ['Parameterof', ['->', 'Any', 'Any']]], ['define', 'p', ['make-parameter', ['lambda', ['v'], '0']]],
              [':', 'later', ['->', 'Any']], ['define', 'later', ['lambda', [], '0']],
              [':', 'round', 'Integer'], ['define', 'round', '0']]
    if rnd.random() < .5:
        before += [[':', 'ask', ['->', 'Any']], ['define', ['ask'], take]]
        take = ['ask']
    first = rnd.choice([[[':', 'start', 'Any'], ['define', 'start', take[1] if take[0] == 'ann' else take]],
                        [take] if at_the_top else [['define', 'start', take]],
                        [*line('start', 'Any'), *line('other', 'Any'),
                         ['define-values', ['start', 'other'], ['values', take, '1']]]])
    value = ['if', ['=', 'round', '0'], one[1], two[1]]
    if rnd.random() < .2: first, value = [], ['begin', ['ann', take, 'Any'], value]
    then = [*line('it', t), ['define', 'it', value]]
    if rnd.random() < .2: then = [*line('it', t), *line('it2', t), ['define-values', ['it', 'it2'], ['values', value, value]]]
    used = rnd.choice([
        [['if', test, ['set!', 'later', ['lambda', [], use]]]],
        [*line('f', ['->', 'Any']), ['define', 'f', ['if', test, ['lambda', [], use], ['lambda', [], '0']]],
         ['if', ['=', 'round', '0'], ['set!', 'later', 'f']]],
        [[':', 'ok?', ['->', 'Boolean']], ['define', ['ok?'], ['if', test, '#t', '#f']],
         ['if', ['ok?'], ['set!', 'later', ['lambda', [], use]]]],
        [['let', [['it', 'it']], ['if', test, ['set!', 'later', ['lambda', [], use]]]]]])
    end = [['if', ['=', 'round', '0'], ['begin', ['set!', 'round', '1'], ['back', rnd.choice(['0', '1'])]]], ['later']]
    parts = first + then + used + end
    where = 'again: %s %s %s' % (show(how), show(test), show(use))
    if at_the_top: return where, before + parts
    if rnd.random() < .5: return where, before + [['let', [], *parts]]
    if rnd.random() < .5:               # here nothing says that a continuation is kept, where the body is looked at
        parts = [['define', 'start', ['take']]] + then + used + end
        return where, before[:-2 if take[0] == 'ask' else None] + [
            [':', 'whole', ['->', ['->', 'Any'], 'Any']], ['define', ['whole', 'take'], *parts],
            *(before[-2:] if take[0] == 'ask' else []), ['whole', ['lambda', [], take]]]
    return where, before + [[':', 'whole', ['->', 'Any']], ['define', ['whole'], *parts], ['whole']]

# Types that have no end, or grow, or are just large.
ODD_TYPES = """(define-type T (Pairof 0 T))
    (define-type T (Pairof T 0))
    (define-type T (Pairof T T))
    (define-type T (Pairof Integer (Pairof String T)))
    (define-type T (U (Pairof Integer T) (Pairof String T)))
    (define-type T (x : (Pairof Integer T) where (< (car x) (car (cdr x)))))
    (define-type T (Pairof 0 T2)) (define-type T2 (Pairof (n : Integer where (< 0 n)) T))
    (define-type T (Vectorof T))
    (define-type T (-> T))
    (define-type T (-> T T))
    (define-type T (Listof T))
    (define-type T (Pairof Integer (Promiseof T)))
    (define-type T (U Null (Pairof T T)))
    (define-type T (Pairof (Listof Integer) T))
    (define-type (S A) (Pairof A (S A))) (define-type T (S (S Integer)))
    (define-type (S A) (Pairof A (S (Listof A)))) (define-type T (S Integer))
    (define-type (S A) (U Null (Pairof (-> A A) (S (Listof A))))) (define-type T (S Integer))
    (define-type (S A) (U A (Vectorof (S A)))) (define-type T (Pairof (S Any) (S Integer)))""".split('\n')
# One of many types.  Its name is `me`, those of the next ones are `one` and `two`, and `all` is all of them.
MANY_TYPES = """(define-type me (U 'me (Pairof Integer (Listof (U all)))))
    (define-type me (U 'me (Pairof Integer (U all))))
    (define-type me (U 'me (List 'me one two)))
    (define-type me (U #f (Vectorof (U 'me all))))
    (define-type me (U 'me (-> one (U all))))
    (define-type me (U 'me (Pairof one two)))
    (define-type me (U 'me (Listof one) (Vectorof two)))
    (define-type me (U 'me (x : (List Integer one two) where (< 0 (car x)))))
    (define-type (me A) (U 'me (Pairof A (U (all A)))))
    (define-type (me A) (U 'me (Pairof A (Listof (U (all A))))))
    (define-type (me A) (U 'me (-> A (U (all A)))))
    (define-type (me A) (U 'me A (Vectorof (one A)) (Pairof (one Any) (two A))))
    (define-type (me A) (U 'me (Pairof A (U (one (Listof A)) (two A)))))
    (: make-me (-> Any (U #f one) (U #f all) me)) (define-record-type me (make-me v a b) me? (v me-v) (a me-a me-a!) (b me-b))""".split('\n')
# A program with a type T, and what it can do with a value x of this type.
WITH_T = """(: f (-> T T)) (define (f x) x) (: g (-> T)) (define (g) (error "none"))
    (: same (All (A) (-> A A))) (define (same x) x) (: each (All (A B) (-> (-> A B) (Listof A) (Listof B)))) (define (each f l) (map f l))
    (: ends? (-> T Boolean)) (define (ends? x) (if (pair? x) (ends? (cdr x)) #t)) (: k (-> (x : T where (ends? x)) T)) (define (k x) x)
    (: deep? (-> T Boolean)) (define (deep? x) (if (pair? x) (and (deep? (car x)) (deep? (cdr x))) #t)) (: k (-> (x : T where (deep? x)) T)) (define (k x) x)"""
WITH_THEM = [way.strip() for way in """(if (pair? _) _ _)   (if (null? _) _ _)   (if (equal? _ _) _ _)   (if (= (length _) (length _)) _ _)
    (let ((z _)) (list z z _))   (let loop ((y _) (n 0)) (if (pair? y) (loop (cdr y) (+ n 1)) n))   (let ((z _)) (set! z _) z)
    (do ((y _ (cdr y)) (i 0 (+ i 1))) ((= i 3) y))   (ann _ T)   (ann _ (Listof Any))   (trust _ T)   (assert (pair? _))
    (trust _ (U Null (Pairof (-> Integer Natural) Any)))   (case (car _) ((0) _) (else _))   (lambda (y) _)   ((lambda (y z) _) _ _)
    (let-values (((y z) (values _ _))) (cons y z))   (begin _ _)   (vector _ _)   (force (delay _))   (list-ref _ (length _))
    (map (lambda (y) _) (list _ _))   (map car (list _ _))   (apply f (list _))   (for-each f _)   `(,_ ,_)   (same _)   (each f (list _))
    (each (lambda (y) _) _)   (k _)   (if (ends? _) (k _) _)   0   'a   f   car   x   x   x   (f x)   (f 0)   (g)   (cdr x)   (car x)
    (list x)   (cons 0 x)   (cons x x)   (cdr (cdr x))   (cdr (cdr (cdr (cdr x))))""".replace('\n', '   ').split('   ') if way.strip()]
WITH_ALL = '''car cdr cadr cddr caar cddddr cons list append reverse length list-ref list-tail list-copy memq member assq assoc null? pair? list?
    vector? procedure? number? eq? equal? not vector vector-length vector-ref vector->list list->vector vector-map vector-fill! vector-append
    apply map for-each values + - < = max quotient string-length list->string force make-promise make-list make-vector even? error'''.split()

def odd_types(rnd):
    """(what the types are, a program): the program is nonsense."""
    def expression(depth):
        if depth and rnd.random() < .4:
            return '(%s)' % ' '.join([rnd.choice(WITH_ALL)] + [expression(depth - 1) for _ in range(rnd.choice([1, 1, 2, 2, 3]))])
        ways = WITH_THEM + 3 * ['(t0-a _)', '(t0-b _)', '(t0-a! _ _)', '(make-t0 _ _ _)'] if 'record' in where else WITH_THEM
        return re.sub('_', lambda _: expression(depth - 1), rnd.choice([w for w in ways if depth or '_' not in w]))
    where = types = rnd.choice(ODD_TYPES).strip()
    if rnd.random() < .6:
        n, where = rnd.choice([6, 12, 20]), rnd.choice(MANY_TYPES).strip()
        everybody = lambda form: ' '.join(form.replace('all', 't%d' % i) for i in range(n))
        types = ' '.join(re.sub(r'\b(me|one|two)\b', lambda word: 't%d' % ((i + ['me', 'one', 'two'].index(word[0])) % n),
                                re.sub(r'\(all A\)|\ball\b', lambda word: everybody(word[0]), where)) for i in range(n))
        types += ' (define-type T %s)' % rnd.choice(['(t0 Integer)', '(t0 Any)', '(t0 (t1 String))'] if '(me A)' in where else ['t0', '(U #f t0 t1)'])
    first, *more = WITH_T.split('\n')
    return 'types: ' + where, read('%s %s (: h (-> T %s)) (define (h x) %s) %s' % (
        types, first + rnd.choice(['', more[0], more[1], more[2]]),
        rnd.choice(['T', 'Any', 'Any', 'Integer', '(Listof T)', '(Pairof T Any)']), expression(rnd.choice([1, 2, 2, 3])),
        rnd.choice(['1', '(f 0)', '(list (f 0))', '(cons (f 0) (f 1))', '(list (g))', '(h (g))', '(let ((y (g))) (list y y))'])))

def changed(program, rnd, others=(), planted=False):
    """The program after one, two or three changes.  others: where a form can come from."""
    if planted:
        try: return Change(program, rnd).plant()
        except NO_SENSE: return program
    while True:
        new = program
        for _ in range(rnd.choice([1, 1, 1, 2, 2, 3])):
            try: new = Change(new, rnd, others).make() or new
            except NO_SENSE: pass
        if new != program and can_be_written(new): return new

# ---- Types: random values, tests, and calls.  All of them are expressions.

# A type, a test of x, and some values.
SIMPLE = r'''
    Any         #t
    Nothing     #f
    Integer     (exact-integer? x)              -2 -1 0 1 2 3 4 5 7 100 (expt 10 30)
    Natural     (and (exact-integer? x) (<= 0 x))       0 1 2 3 4 5 8 (expt 10 30)
    Byte        (and (exact-integer? x) (<= 0 x 255))   0 7 255
    Fraction    (and (rational? x) (exact? x) (not (integer? x)))       1/2 -1/3
    Rational    (and (rational? x) (exact? x))  -1 0 2 1/2 -1/3
    Float       (and (real? x) (inexact? x))    0.5 -2.0 1.0 0.0 +inf.0 +nan.0
    Real        (real? x)                       -1 0 2 3 1/2 -1/3 0.5 1.0 2.0 +inf.0 +nan.0
    Complex     (and (complex? x) (not (real? x)))      +i
    Number      (number? x)                     -1 0 2 1/2 1.0 +nan.0 +i
    Boolean     (boolean? x)                    #t #f
    #t          (eq? x #t)                      #t
    #f          (not x)                         #f
    Null        (null? x)                       '()
    Char        (char? x)                       #\a #\space #\9
    String      (string? x)                     "" "a" "ab c" "x y z"
    Symbol      (symbol? x)                     'a 'b 'add 'tea
    Bytevector  (bytevector? x)                 (bytevector) (bytevector 1 2 3)
    Eof         (eof-object? x)                 (eof-object)
    Void        (eq? x (if #f #f))              (if #f #f)
    Procedure   (procedure? x)                  car (lambda more more)
    Vector      (vector? x)                     (vector) (vector 1) (vector 'a "b")
    Port        (port? x)                       (current-output-port)
    Error       (error-object? x)'''.strip().split('\n')
TESTS = {name: test for name, test, *_ in map(read, SIMPLE)}
VALUES = {name: values for name, _, *values in map(read, SIMPLE) if values}
FOR_ANY = read('''Integer Integer String Symbol Boolean Null Real Real Char Procedure
    (Listof Integer) (Listof Any) (Vectorof Integer) (Vectorof Any) (Pairof Symbol Integer)''')
FOR_VARIABLES = read('Integer String Symbol Any (Listof Integer)')     # for the A of (All (A) ...)
# A program that gives another meaning to one of these is not called: the calls use them.
USED = set(names_in(list(map(read, SIMPLE))) + '''and apply call-with-values cdr cons delay lambda
    length let let* list make-list make-parameter make-vector max memv not or pair? promise-broken
    promise? quote raise vector vector->list + -'''.split())
WORDS = {':', 'where', '*', '/'}        # these say what the other parts of a type are
CALLED = ['quote', 'called']

class Unknown(Exception):
    """No value of this type can be made here."""

# What comes out where a type is not as it has to be.
NO_SENSE = (Unknown, LookupError, TypeError, ValueError)

def has_name(t): return t[1:2] == [':'] # (x : T) or (x : T where condition ...)
def without_name(t): return t[2] if has_name(t) else t
def head_and_parts(t): return (t[0], t[1:]) if isinstance(t, list) and t else (show(t), [])

def put_in(form, new):
    """The form with other things for some of its names: not for the head of a list, not in a quote,
    and not where such a name means something else."""
    if not WORDS.isdisjoint(new): raise Unknown(show(form))     # a variable with such a name
    if isinstance(form, str): return new.get(form, form)
    if not form or form[0] == 'quote': return form
    if has_name(form): new = without(form[0], new)
    if form[0] == '->':                 # after a parameter with a name, the name means it
        parts = []
        for part in form[1:]:
            parts.append(put_in(part, new))
            if has_name(part): new = without(part[0], new)
        return ['->'] + parts
    head = form[0] if isinstance(form[0], str) else put_in(form[0], new)
    return [head] + [put_in(part, new) for part in form[1:]]
def without(name, new): return {other: x for other, x in new.items() if other != name}

def parts_of_arrow(t):
    """(-> A B * C : D / E) as [A], B, C, (D, E): the parameters, what more there may be, the
    result, and what a yes and a no say of the first argument.  Without / E, a no is about D."""
    items, says = t[1:], None
    if ':' in items:
        i = items.index(':')
        items, says = items[:i], (items[i + 1], items[-1])
    *parameters, result = items
    if '*' in parameters: return parameters[:-2], parameters[-2], result, says
    return parameters, None, result, says

class Types:
    """What a program says about types, and what follows from it."""
    def __init__(self, program, rnd):
        self.rnd, self.numbers, self.taken = rnd, itertools.count(1), {}
        self.types, self.records, self.lines, self.defined = {}, {}, {}, set()
        self.look_through(program)

    def look_through(self, forms):
        for form in forms:
            if form[0] == 'begin': self.look_through(form[1:])
            elif form[0] == ':': self.lines[form[1]] = form[2]
            elif form[0] == 'define-type':
                name, variables = head_and_parts(form[1])
                self.types[name] = [head_and_parts(v)[0] for v in variables], form[2]
            elif form[0] == 'define-record-type': self.records[form[1]] = form[2:]
            elif form[0][:6] == 'define': self.defined.update(names_in(form[1:2])[:1])

    def fresh(self, name): return name + str(next(self.numbers))

    def meaning(self, t):
        """What a type stands for that the program defines."""
        name, arguments = head_and_parts(t)
        variables, meaning = self.types[name]
        return put_in(meaning, dict(zip(variables, arguments)))

    def of_variable(self, x, definition):
        """The type of x in this definition, if a type line tells it, or Any."""
        f, *parameters = definition[1]          # or something else, and then there is no line for f
        line = self.arrow(self.lines.get(f, 'Any')) or ['->']
        t = dict(self.lines, **dict(zip(parameters, map(without_name, line[1:])))).get(x, 'Any')
        return self.meaning(t) if head_and_parts(t)[0] in self.types else t

    def fields(self, t):
        """The maker of a record type, and {field: type}.  The type line of the maker says that."""
        name, arguments = head_and_parts(t)
        maker, *fields = self.records[name][0]
        line, types = self.lines.get(maker, ['->', name]), {}
        if line[0] == 'All': types, line = {variable: 'Integer' for variable in line[1]}, line[2]
        if line[0] != '->' or len(line) != len(fields) + 2 or 'where' in show(line):
            raise Unknown(show(t))
        types.update(zip(head_and_parts(line[-1])[1], arguments))
        return maker, {f: put_in(without_name(part), types) for f, part in zip(fields, line[1:])}

    # Values.

    def value(self, t, depth=4):
        """A random value of the type t.  Its conditions may not hold: a test has to find out."""
        rnd, (name, parts) = self.rnd, head_and_parts(t)
        def inside(part): return self.value(part, depth - 1)
        def some(part):
            return [inside(part) for _ in range(rnd.choice([0, 1, 2, 2, 3, 5]) if depth > 0 else 0)]
        if depth < -5: raise Unknown(show(t))   # it contains itself, and there is no end to it
        if t == []: return ['quote', []]
        if has_name(t): return inside(t[2])
        if name == 'quote': return t
        if name in self.types: return inside(self.meaning(t))
        if name in self.records:
            maker, fields = self.fields(t)
            return [maker] + [inside(part) for part in fields.values()]
        if name == 'Any': return inside(rnd.choice(FOR_ANY + list(self.records)))
        if name in VALUES: return self.simple_value(name)
        if name.isdigit(): return name          # a number is a type, and only itself is in it
        if name == 'U':
            short = [part for part in parts
                     if show(part) in VALUES or show(part).isdigit() or part[:1] == ['quote']]
            return inside(rnd.choice(short if short and depth < 1 else parts))
        if name == 'Listof': return ['list'] + some(parts[0])
        if name == 'Vectorof': return ['vector'] + some(parts[0])
        if name == 'Pairof': return ['cons'] + [inside(part) for part in parts]
        if name == 'List': return ['list'] + [inside(part) for part in parts]
        if name == 'Parameterof': return ['make-parameter', inside(parts[0])]
        if name == 'Promiseof': return ['delay', inside(parts[0])]
        if name == '->': return self.procedure(t, depth)
        raise Unknown(show(t))

    def simple_value(self, name):
        """Often one that this call has already: with two that are equal, more can go wrong."""
        taken = self.taken.setdefault(name, [])
        if not taken or self.rnd.random() < .7: taken.append(self.rnd.choice(VALUES[name]))
        return self.rnd.choice(taken[-2:])

    def procedure(self, t, depth):
        """A procedure of this type, which fails if its arguments are not what they have to be."""
        rnd, (parameters, more, result, says) = self.rnd, parts_of_arrow(t)
        names, looks, same = {}, [], []
        xs = [self.fresh('x') for _ in parameters]
        for x, part in zip(xs, parameters):
            looks += self.has_to_be(put_in(part, names), x)
            if has_name(part): names[part[0]] = x
            if without_name(part) == without_name(result): same.append(x)
        result, stop = put_in(result, names), ['raise', ['quote', 'no-value']]
        if says and xs:
            value = self.fact(says[0], xs[0], '#f')
            if result not in ('Boolean', 'Any'):    # a yes is one of its values, and a no is #f
                no = any(part in ('#f', 'Boolean', 'Any') for part in head_and_parts(result)[1])
                yes = ['or', self.value(result, depth - 1), stop]
                value = ['if', value, yes, '#f' if no else stop]
        else:
            def some(): return self.value(result, depth - 1)
            a, b = (rnd.choice(same) if same and rnd.random() < .3 else some() for _ in 'ab')
            value = ['if', ['memv', xs[0], read("'(0 1 2 a #f)")[0]], a, b] if xs else a
            if self.has_conditions(result):
                r = self.fresh('r')     # if it does not fulfil them, the call stops here
                value = ['let', [[r, value]],
                         ['if', self.test(result, r, '#f'), r, stop]]
        return ['lambda', (xs + ['.', 'more'] if xs else 'more') if more else xs] + looks + [value]

    def argument(self, t, x):
        """A value for the argument x.  What its conditions compare it with is worth a try."""
        rnd = self.rnd
        if has_name(t) and len(t) > 4 and rnd.random() < .6:
            op, sides = head_and_parts(put_in(rnd.choice(t[4:]), {t[0]: x}))
            others = [side for side in sides if x not in names_in(side)]
            other = rnd.choice(others or ['0'])
            if others and op in ('eq?', 'eqv?', 'equal?'): return other
            if op in ('memq', 'memv', 'member') and other[0] == 'quote' and other[1]:
                return ['quote', rnd.choice(other[1])]
            if others and op in ('<', '<=', '=', '>', '>='):
                size, of_what = ['max', '0', other], head_and_parts(t[2])[1]
                if x in sides: return rnd.choice([other, ['-', other, '1'], ['+', other, '1']])
                if ['length', x] in sides and of_what:
                    return ['make-list', size, self.value(of_what[0])]
                if ['vector-length', x] in sides and of_what:
                    return ['make-vector', size, self.value(of_what[0])]
        return self.value(t)

    # Tests.  doubt is the answer where a test cannot tell: '#t' or '#f'.

    def has_conditions(self, t, seen=()):
        words = re.findall(r"[^\s()']+", show(t))
        return 'where' in words or any(self.has_conditions(self.types[w][1], seen + (w,))
                                       for w in words if w in self.types and w not in seen)

    def test(self, t, x, doubt='#t', depth=5):
        """An expression that tells whether the value of the variable x is of the type t."""
        def part_is(t, value, depth=depth - 1):
            y = self.fresh('y')
            test = self.test(t, y, doubt, depth)
            return ['let', [[y, value]], test] if y in names_in(test) else test
        def each_is(t, elements):
            l, loop = self.fresh('l'), self.fresh('loop')
            more = ['and', ['pair?', l], part_is(t, ['car', l]), [loop, ['cdr', l]]]
            return ['let', loop, [[l, elements]], ['or', ['null?', l], more]]
        name, parts = head_and_parts(t)
        if depth < 0: return doubt
        if t == []: return ['null?', x]
        if has_name(t):
            conditions = [self.condition(put_in(c, {name: x}), doubt, depth - 1) for c in t[4:]]
            return ['and', self.test(t[2], x, doubt, depth)] + conditions
        if name == 'quote': return ['eq?', x, t]
        if name in self.types: return self.test(self.meaning(t), x, doubt, depth - 1)
        if name in self.records:
            is_one = [self.records[name][1], x]
            try: types = self.fields(t)[1]
            except Unknown: return is_one
            return ['and', is_one] + [part_is(types[field], [reader, x]) for field, reader, *_
                                      in self.records[name][2:] if field in types]
        if name in TESTS: return put_in(TESTS[name], {'x': x})
        if name.isdigit(): return ['eqv?', x, name]
        if name == 'U': return ['or'] + [self.test(part, x, doubt, depth) for part in parts]
        if name == 'Listof': return each_is(parts[0], x)
        if name == 'Vectorof':
            return ['and', ['vector?', x], each_is(parts[0], ['vector->list', x])]
        if name in ('List', 'Values'):  # several values come as a list
            if not parts: return ['null?', x]
            parts = [parts[0], ['List'] + parts[1:]]
        if name in ('Pairof', 'List', 'Values'):
            return ['and', ['pair?', x], part_is(parts[0], ['car', x]),
                    part_is(parts[1], ['cdr', x], depth)]
        if name in ('->', 'case->', 'All', 'Parameterof'): return ['procedure?', x]
        return ['promise?', x] if name == 'Promiseof' else doubt

    def condition(self, c, doubt, depth=5):
        """A condition in a type as an expression."""
        name, parts = head_and_parts(c)
        if name == ':':
            y = self.fresh('y')
            return ['let', [[y, parts[0]]], self.test(parts[1], y, doubt, depth)]
        if name == 'not':
            return ['not', self.condition(parts[0], '#f' if doubt == '#t' else '#t', depth)]
        if name in ('and', 'or'): return [name] + [self.condition(p, doubt, depth) for p in parts]
        return c

    def fact(self, says, x, doubt, beside=None):
        """What an arrow says after its colon: a condition, or a type of the first argument.
        #t or #f beside a condition is one too: in  : (: x Integer) / #f  a no says nothing."""
        def is_condition(form):
            return form[0] in (':', 'and', 'or', 'not', '<', '<=', '=', '>', '>=')
        if beside and is_condition(beside) and says in ('#t', '#f'): return says
        return self.condition(says, doubt) if is_condition(says) else self.test(says, x, doubt)

    def has_to_be(self, t, x):
        """[a form that fails if x is not of the type t], or [] if there is nothing to test."""
        test, text = self.test(t, x), show(t).replace('\\', '\\\\').replace('"', '\\"')
        fails = ['promise-broken', '"not what its type promises: %s"' % text, x]
        return [['if', ['not', test], fails]] if test != '#t' else []

    # Calls.

    def arrow(self, t):
        """The type of a procedure without All and case->, or None if it is something else."""
        for _ in range(20):
            name, parts = head_and_parts(t)
            if name in self.types: t = self.meaning(t)
            elif name == 'All':
                t = put_in(parts[1], {v: self.rnd.choice(FOR_VARIABLES) for v in parts[0]})
            elif name == 'case->': t = self.rnd.choice(parts)
            else: return t if name == '->' else None

    def call(self, f, t, depth=2):
        """A call of f with random arguments: the variables for them, their conditions, and an
        expression that calls f and fails if something is not as t says."""
        rnd, (parameters, more, result, says) = self.rnd, parts_of_arrow(t)
        names, types, bindings, conditions, afterwards = {}, {}, [], [], []
        for part in parameters:
            x, part = self.fresh('arg'), put_in(part, names)
            types[x] = without_name(part)
            same = [y for y in types if y != x and types[y] == types[x]]
            same += [v for v in self.lines if v in self.defined and self.lines[v] == types[x]]
            bindings.append([x, rnd.choice(same) if same and rnd.random() < .2
                             else self.argument(part, x)])
            if self.has_conditions(part): conditions.append(self.test(part, x, '#f'))
            if has_name(part): names[part[0]] = x
            if 'Vectorof' in show(part): afterwards += self.has_to_be(types[x], x)
        call = [f] + list(types)
        if more: call += [self.value(put_in(more, names)) for _ in range(rnd.randrange(3))]
        r, result = self.fresh('result'), put_in(result, names)
        if 'Values' in show(result): call = ['call-with-values', ['lambda', [], call], 'list']
        looks = self.look_at(r, result, depth)
        if says and types:
            x, (yes, no) = list(types)[0], (put_in(fact, names) for fact in says)
            right = ['if', r, self.fact(yes, x, '#t'), ['not', self.fact(no, x, '#f', yes)]]
            looks.append(['if', ['not', right],
                          ['promise-broken', '"not the answer that its type promises: for"', x]])
        return bindings, conditions, ['let', [[r, call]]] + looks + afterwards + [CALLED]

    def look_at(self, x, t, depth):
        """Forms that fail if x is not of the type t.  If it is a procedure, they call it."""
        looks, arrow = self.has_to_be(t, x), self.arrow(t)
        if arrow and depth:
            try: looks.append(whole_call(self.call(x, arrow, depth - 1)))
            except Unknown: pass
        return looks

    def calls(self):
        """Some calls of each procedure that has a type line, and a look at the other variables."""
        calls, others = [], []
        if USED & (self.defined | set(self.types) | set(self.records)): return []
        for name, t in self.lines.items():
            if name not in self.defined: continue
            if not self.arrow(t):
                others.append(([], [], ['begin'] + self.look_at(name, t, 0) + [CALLED]))
                continue
            for _ in range(40 if self.has_conditions(t) else 20):
                self.taken = {}
                try: calls.append(self.call(name, self.arrow(t)))
                except Unknown: pass
        # A loop up to a very large number does not come to an end.  So these calls come last.
        return sorted(calls, key=lambda call: '(expt' in show(call[0])) + others

# These stop by themselves, or leave something open: see chapter 19.
STOPPING = set('''error raise raise-continuable assert exit emergency-exit expt exact inexact->exact numerator
    denominator integer->char utf8->string eval guard with-exception-handler read-char peek-char read-line
    read-string read-u8 close-port close-input-port close-output-port string-set! string-fill! use export'''.split())

def session(program, rnd, others):
    """[(how, form)]: the definitions of a program as one typed form that exports them, or as two, of
    which the second uses the first.  Then perhaps one of them is defined again, and there are calls:
    of what is exported, with anything."""
    if STOPPING & set(names_in(program)) or ' set-c' in show(program): return None
    forms = [f for f in program if f[0] in (':', 'define', 'define-type', 'define-record-type')]
    types = Types(forms, rnd)
    if USED & (types.defined | set(types.types) | set(types.records)): return None
    procedures = [x for x in types.lines if x in types.defined and types.arrow(types.lines[x])]
    if not procedures: return None
    calls, guarded = [], rnd.random() < .6
    if guarded: session = [('form', ['typed', ['export'] + procedures] + forms)]
    else:
        name = lambda f: head_and_parts(f[1])[0]
        first = set(rnd.sample(sorted({name(f) for f in forms}), rnd.randrange(1, len({name(f) for f in forms}) + 1)))
        one, two = [f for f in forms if name(f) in first], [f for f in forms if name(f) not in first]
        made = {x for f in one if f[0] != ':' for x in names_in(f[1:2] + f[2:3] + f[3:] if f[0] == 'define-record-type'
                                                                 else f[1:2])[:1 if f[0] != 'define-record-type' else None]}
        used = sorted(made & set(names_in(two)))
        session = [('form', ['typed'] + one)]
        if two: session.append(('form', ['typed'] + ([['use'] + used] if used else []) + two))
        if rnd.random() < .6:           # something is defined again
            x = rnd.choice(procedures)
            again = [f for f in forms if f[0] in (':', 'define') and name(f) == x]
            try: again = Change(again, rnd, others).make() or again
            except NO_SENSE: pass
            if can_be_written(again): session.append(('again', ['typed'] + again))
    def content(form):      # car as an argument would fail by itself, and say nothing about the program
        if form == 'car': return ['lambda', 'more', '5']
        return form[:1] + [content(part) for part in form[1:]] if isinstance(form, list) and form else form
    def argument(part, x):
        if guarded and rnd.random() < .3: return content(types.value('Any'))
        return content(types.argument(part, x))
    for x in procedures * (8 if guarded else 4):
        types.taken = {}
        try:
            parameters, more, _, _ = parts_of_arrow(types.arrow(types.lines[x]))
            if not guarded and types.has_conditions(types.lines[x]): continue
            names, bindings = {}, []
            for part in parameters:
                y, part = types.fresh('arg'), put_in(part, names)
                bindings.append([y, argument(part, y)])
                if has_name(part): names[part[0]] = y
        except Unknown: continue
        arguments = [y for y, _ in bindings]
        if guarded and rnd.random() < .05: arguments = arguments[1:]
        call = [x] + arguments
        if guarded: call = ['let', [['r', call]], ['if', ['procedure?', 'r'], ['r', content(types.value('Any'))], 'r']]
        elif rnd.random() < .7: call = ['typed', ['use', x], ['let*', bindings, call]] ; bindings = []
        calls.append(('call', ['let*', bindings, call]))
    if guarded:                         # the calls make records, so the constructors come out, too
        made = {x for f in forms if f[0] == 'define-record-type' for x in names_in(f[2:3])[:1]}
        called = {x for _, call in calls for x in names_in(call)}
        session[0][1][1] += sorted((made & called) - set(procedures))
    return session + calls

def whole_call(call):
    bindings, conditions, body = call
    if conditions: body = ['if', ['and'] + conditions, body]
    return ['let*', bindings, body] if bindings else body

# ---- What Scheme gets to read.

STANDARD = ' '.join('(scheme %s)' % name for name in
                    'case-lambda char complex cxr file inexact lazy read time write'.split())

CHECK = """(import (scheme base) (scheme time) (scheme write) (patina typed check))
(define (accepted? program out)
  (parameterize ((current-output-port out)) (check-forms program)))
(define (check number program)
  (let* ((out (open-output-string)) (start (current-jiffy)) (yes? (accepted? program out))
         (time (quotient (* 1000 (- (current-jiffy) start)) (jiffies-per-second)))
         ;; does it think that this program never gets to its end?
         (never? (and yes? (accepted? (append program '((5))) (open-output-string)))))
    (write (list number yes? never? time (get-output-string out)) (current-error-port))
    (newline (current-error-port))
    (flush-output-port (current-error-port))))
"""
ANSWER = re.compile(r'^\((\d+) #([tf]) #([tf]) (\d+) "((?:[^"\\]|\\.)*)"\)$', re.M | re.S)

LIBRARY = """;;; For programs that run without the checker: it tells on the error port how it goes.
(define-library (random-programs)
  (export error raise raise-continuable assert exit emergency-exit expt promise-broken run
          exact inexact->exact numerator denominator integer->char utf8->string)
  (import (rename (scheme base) (error r:error) (raise r:raise) (expt r:expt) (exact r:exact)
                  (numerator r:numerator) (denominator r:denominator) (utf8->string r:utf8->string)
                  (integer->char r:integer->char) (raise-continuable r:raise-continuable))
          (scheme eval) (scheme repl) (scheme write))
  (begin
    ;; A program may stop by itself: what it raises is remembered, and is no failure.
    (define raised '())
    (define (remember x) (set! raised (cons x raised)) x)
    (define (raise x) (r:raise (remember x)))
    (define (raise-continuable x) (r:raise-continuable (remember x)))
    (define (error message . about) (raise (guard (e (#t e)) (apply r:error message about))))
    (define (assert ok) (if (not ok) (error "assertion failed")))
    (define (exit . status) (raise 'exit))
    (define (emergency-exit . status) (raise 'exit))
    (define (expt x n)                  ; for a number that is too large, Patina gives +inf.0
      (if (and (exact? x) (exact? n) (< 10000 (abs n)) (not (memv x '(-1 0 1)))) (raise 'too-large)
          (r:expt x n)))
    ;; What the types leave open, and chapter 19 says so: then the program stops, too.
    (define-syntax left-open
      (syntax-rules ()
        ((_ (name original fine?) ...)
         (begin (define (name x . more) (if (fine? x) (apply original x more) (raise 'left-open))) ...))))
    (define (may-be-exact? x) (or (exact? x) (= 0 (* 0 x))))
    (define (text? b) (guard (e (#t #f)) (r:utf8->string b) #t))
    (left-open (exact r:exact may-be-exact?) (inexact->exact r:exact may-be-exact?)
               (numerator r:numerator may-be-exact?) (denominator r:denominator may-be-exact?)
               (utf8->string r:utf8->string text?)
               (integer->char r:integer->char (lambda (n) (not (<= 55296 n 57343)))))
    (define (promise-broken . what) (apply r:error what))

    (define (tell number what . more)
      (parameterize ((current-output-port (current-error-port)))
        (newline) (display "@") (display number) (display " ") (display what)
        (for-each (lambda (x) (display " ") (write x)) more)
        (newline) (flush-output-port)))
    (define (copy x)
      (cond ((pair? x) (cons (copy (car x)) (copy (cdr x)))) ((vector? x) (vector-map copy x))
            ((string? x) (string-copy x)) (else x)))
    ;; A call is an expression that gives a procedure, which makes the call; or #f, if the arguments
    ;; are not what they have to be.
    (define (run program calls)
      (define here (interaction-environment))
      (define before (copy program))
      (define (goes-well? number thunk)
        (guard (e ((memv e raised) (tell number "stops") #f)
                  ((not (equal? before program)) (tell number "changes a constant") #f)
                  ((error-object? e)
                   (apply tell number "fails:" (error-object-message e) (error-object-irritants e))
                   #f)
                  (else (tell number "fails:" e) #f))
          (thunk)
          (tell number "goes well")
          #t))
      (if (goes-well? 0 (lambda () (for-each (lambda (form) (eval form here)) program)))
          (let next ((calls calls) (number 1))
            (if (pair? calls)
                (let ((thunk (guard (e (#t #f)) (eval (car calls) here))))
                  (if thunk (goes-well? number thunk))
                  (next (cdr calls) (+ number 1)))))))))
"""
RUN = """(import (except (scheme base) error raise raise-continuable expt exact numerator denominator
                utf8->string integer->char) %s
        (except (patina typed notation) assert) (random-programs))
(run '%%s '%%s)
""" % STANDARD
SEPARATOR = '\n;;;;\n'
SESSION = """(import (scheme base) (scheme char) (scheme cxr) (scheme inexact) (scheme lazy) (scheme case-lambda)
        (scheme write) (scheme eval) (scheme repl) (patina typed) (random-sessions))
(define (promise-broken . l) (error "typed: an argument is not content"))    ; it can have a type of its own
(run-session (interaction-environment) '(%s))
"""
SESSIONS = """;;; For a program as typed forms.  In a library, or a program that defines a string-length changes it.
(define-library (random-sessions)
  (export run-session say)
  (import (scheme base) (scheme write) (scheme eval))
  (begin
(define going? #t)
(define here #f)
(define waiting '())
(define (say . l) (parameterize ((current-output-port (current-error-port)))
                    (newline) (for-each display l) (newline)))
(define (go form k)                     ; k gets the message, or #f if all went well
  (k (guard (e ((error-object? e) (list (error-object-message e) (error-object-irritants e))) (else (list "" e)))
       (parameterize ((current-output-port (open-output-string))) (eval form here)) #f)))
(define (starts? s m) (let ((n (string-length s))) (and (<= n (string-length m)) (string=? s (string-copy m 0 n)))))
(define (by-the-checker? m) (and (stopped? m) (begin (say "@stopped " m) #t)))
(define (stopped? m)                    ; or by a guard, or before the checker, if it is no program
  (or (starts? "eval: desugar error" (car m)) (starts? "eval: macro error" (car m)) (equal? (cadr m) 'no-value) (starts? "typed:" (car m))))
(define (fails m form) (set! going? #f) (say "@fails " m " in " form))
(define (form f) (if going? (go f (lambda (m) (cond ((not m) #t) ((by-the-checker? m) (set! going? #f)) (else (fails m f)))))))
(define (again f) (if going? (go f (lambda (m) (if (and m (not (by-the-checker? m))) (fails m f))))))
(define (call f)                        ; f: (let* (argument ...) call); if an argument fails, nobody is called
  (if going? (go (list 'let* (cadr f) #t) (lambda (m) (if (not m) (begin (say "@called") (again f)))))))
(define (run-session environment steps) ; a step is (form f), (again f) or (call f)
  (set! here environment)
  (set! going? #t)
  ;; As in a file: if a continuation comes back, then it goes on with the first step that has not begun.
  (set! waiting steps)
  (let next ()
    (if (pair? waiting)
        (let ((step (car waiting)))
          (set! waiting (cdr waiting))
          ((case (car step) ((form) form) ((again) again) (else call)) (cadr step))
          (next))))
  (say "@end"))))
"""
EVENT = re.compile(r'^@(\d+) (.*)$', re.M)
NO_ROOM = re.compile(r'stack exhausted|address-space reservation|exceeds the supported maximum'
                     r'|make-\w+[^"]* too large')
STOPS = re.compile(NO_ROOM.pattern + '|exception handler returned')     # after a raise

# ---- Processes.

live, lock, over = set(), threading.Lock(), threading.Event()
file_numbers = itertools.count(1)

class Over(Exception):
    """This script comes to its end, and no process may start any more."""

def scheme(folder, libraries, text, seconds):
    """Runs a program in a session of its own.  What it writes to the error port, and why it was
    stopped: 'memory', 'time', or None."""
    file = folder / ('%d.scm' % next(file_numbers))
    file.write_text(text)
    limit = 'ulimit -t %d; exec "$0" "$@"' % math.ceil(seconds)
    command = ['/bin/bash', '-c', limit, patina]
    for library in libraries: command += ['-I', str(library)]
    with lock:
        if over.is_set(): raise Over
        process = subprocess.Popen(command + [str(file)], env=env, cwd=folder,
                                   stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                   stderr=subprocess.PIPE, start_new_session=True)
        live.add(process)
    said, why, end = None, None, time.monotonic() + 3 * seconds + 2
    while said is None:
        try: said = process.communicate(timeout=.05)[1].decode(errors='replace')
        except subprocess.TimeoutExpired:
            why = too_much(process, seconds, end)
            if why: stop(process)
    with lock: live.discard(process)
    if over.is_set(): raise Over        # it may not have ended by itself
    file.unlink()
    return said, why or ('time' if process.returncode == -signal.SIGXCPU else None)

def too_much(process, seconds, end):
    """'memory' or 'time', if a process has taken more than it may.  It may wait too long, too."""
    line = subprocess.run(['ps', '-o', 'rss=,time=', '-p', str(process.pid)],
                          capture_output=True, text=True).stdout.split() or ['0', '0']
    used = sum(float(part) * 60 ** i for i, part in enumerate(reversed(line[1].split(':'))))
    if int(line[0]) > MEGABYTES * 1024: return 'memory'
    if used > seconds or time.monotonic() > end: return 'time'

def stop(process):
    if process.poll() is None:
        try: os.killpg(process.pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError): pass      # it has just ended

def stop_all():
    with lock:
        over.set()
        for process in live: stop(process)

# ---- The search.

Finding = collections.namedtuple('Finding', 'kind number where program call message')

class Search:
    def __init__(self, seed, library, folder, right, planted=False, small=False, again=False, types=False, borders=False):
        self.small, self.again, self.types, self.borders = small, again, types, borders
        self.check_seconds = CHECK_SECONDS * (2 if types else 1)        # a slow answer is an answer too
        self.planted, self.seed, self.library, self.folder, self.lock = planted, seed, library, folder, threading.Lock()
        self.starts, self.seen, self.made = list(programs_of_the_tests(right)), set(), 0
        # The longer a program is, the more time it takes, and the less often it comes.
        self.weights = [len(show(program)) ** -.5 for _, program in self.starts]
        self.counts, self.findings = collections.Counter(), []
        self.kept, self.keep = collections.defaultdict(list), False
        (folder / 'random-programs.sld').write_text(LIBRARY)
        (folder / 'random-sessions.sld').write_text(SESSIONS)

    def go_on(self, jobs, seconds):
        """Looks for programs until the time is over."""
        said, _ = scheme(self.folder, [self.library], CHECK + "(check 0 '((+ 1 2)))", CHECK_SECONDS)
        if not ANSWER.search(said):
            sys.exit('%s does not run the checker in %s:\n%s' % (patina, self.library, said))
        if self.borders:
            self.fitting = borders.what_fits(self.each, self.each_right, TOGETHER)
        with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
            workers = [pool.submit(self.work) for _ in range(jobs)]
            try: concurrent.futures.wait(workers, seconds, concurrent.futures.FIRST_EXCEPTION)
            finally: stop_all()
        for worker in workers: worker.result()          # a mistake in this script comes out here

    def work(self):
        try:
            while self.borders: self.look_at_borders()
            while True:
                with self.lock: batch = self.next_batch()
                for i, answer in self.answers([program for _, _, program in batch]):
                    self.look_at(*batch[i], *(answer or (False, False, None, '')))
        except Over: pass

    def each(self, expressions):
        """What becomes of each without the checker: `yes` if it gives something else than #f, `no`, or `fails`."""
        text = (borders.PROGRAM % ' notation').replace('assert', '') + ''.join(
            "(say (guard (e (#t \"@fails\")) (if (eval '%s env) \"@yes\" \"@no\")))\n" % x for x in expressions)
        return re.findall(r'(?m)^@(yes|no|fails)$', scheme(self.folder, [self.library, self.folder], text, 20)[0])

    def each_right(self, programs):
        """Does the checker accept it?"""
        answers = []
        for i in range(0, len(programs), 400): answers += self.check([read(p) for p in programs[i:i + 400]])
        return [bool(answer and answer[0]) for answer in answers]

    def look_at_borders(self):
        """The next programs that cross a border."""
        with self.lock:
            numbers = range(self.made + 1, self.made + 1 + borders.TOGETHER_IN_ONE)
            self.made = numbers[-1]
        programs = {n: borders.border_program(random.Random('%d, border %d' % (self.seed, n)), TOGETHER, self.fitting)
                    for n in numbers}
        refused, run = {}, lambda text, seconds: scheme(self.folder, [self.library, self.folder], text, seconds)[0]
        for n, how, words in borders.outcomes(run, {n: forms for n, (_, forms) in programs.items()}):
            where, forms = programs[n]
            if how == 'stopped': refused[n] = words
            if how == 'fails' or 'this is a mistake of the checker' in words:
                self.findings.append(Finding(how if how == 'fails' else 'stumble', n, where, [], None, words + SEPARATOR + borders.alone(forms)))
            with self.lock: self.counts.update({'checked': 1, {'stopped': 'refused', 'well': 'goes well'}.get(how, how): 1})
        if not self.keep: return
        for n, how, words in borders.outcomes(run, {n: programs[n][1] for n in refused}, checked=False):
            where, forms = programs[n]
            if how != 'fails': continue
            with self.lock:
                kept = self.kept['border: ' + what_it_says(refused[n]) + ' in ' + where]
                if len(kept) < KEPT: kept.append((n, 'border', json.dumps(forms), refused[n][-600:]))

    def next_batch(self):
        """The next programs: (number, where the first version stands, forms)."""
        batch = []
        while len(batch) < BATCH:
            self.made += 1
            rnd = random.Random('%d, program %d' % (self.seed, self.made))
            where, program = (odd_types(rnd) if self.types else comes_back(rnd) if self.again
                              else small_program(rnd) if self.small else rnd.choices(self.starts, self.weights)[0])
            if not self.again and not self.types and (not self.small or rnd.random() < .7):
                program = changed(program, rnd, self.starts, self.planted)
            if show(program) not in self.seen: batch.append((self.made, where, program))
            self.seen.add(show(program))
        return batch

    def check(self, programs): return [answer for _, answer in sorted(self.answers(programs), key=lambda a: a[0])]

    def answers(self, programs):
        """For each program, as soon as it is known: its number here, and (is it accepted?, does it never get
        to its end?, milliseconds, what the checker says), or None if the checker gives no answer."""
        waiting = dict(enumerate(programs))
        while waiting:
            text = CHECK + ''.join("(check %d '%s)\n" % (i, show(p)) for i, p in waiting.items())
            said, _ = scheme(self.folder, [self.library], text, self.check_seconds)
            found = {int(i): (yes == 't', never == 't', int(time), words)
                     for i, yes, never, time, words in ANSWER.findall(said)}
            for i, answer in (found or {min(waiting): None}).items():   # it has stopped at the first one
                del waiting[i]
                yield i, answer

    def look_at(self, number, where, program, accepted, never, milliseconds, words):
        """Runs a program if it is accepted, and keeps what is found."""
        def found(kind, message, call=None):
            self.findings.append(Finding(kind, number, where, program, call, message))
        if milliseconds is None: found('slow', 'no answer within %d seconds' % self.check_seconds)
        elif milliseconds > SLOW * 1000: found('slow', '%.1f seconds' % (milliseconds / 1000))
        if 'this is a mistake of the checker' in words: found('stumble', words)
        how, calls = 'refused', 0
        if not accepted and self.keep and len(re.findall(r'^(?=\S)', words, re.M)) == 1:
            kept = self.kept[what_it_says(words) + ' in ' + where]
            if len(kept) < KEPT and self.run(program, number)[0] == 'fails': kept.append((number, 'program', show(program), words))
        if accepted:
            how, calls, message, call = self.run(program, number)
            if never and how == 'goes well':
                how, message, program = 'fails', 'the end is reached after all', program + [FAIL]
            if how in ('fails', 'syntax'): found(how, message, call)
            if how == 'goes well':
                failed = self.session(program, number, where)
                if failed: how, _ = 'fails', self.findings.append(
                    Finding('fails', number, where, program, None, 'in a session: ' + failed[0] + SEPARATOR + failed[1]))
        with self.lock: self.counts.update({'checked': 1, how: 1, 'calls': calls})

    def run(self, program, number):
        """Runs an accepted program and calls its procedures: what happens, how many calls there
        are, and if something fails, a message and the call."""
        rnd = random.Random('%d, calls %d' % (self.seed, number))
        try: calls = [] if self.again or self.types else Types(program, rnd).calls()
        except NO_SENSE: calls = []
        thunks = [['let*', bindings, ['and'] + conditions + [['lambda', [], body]]]
                  for bindings, conditions, body in calls]
        said, why = self.run_text(RUN % (show(program), show(thunks)))
        events = [(int(i), what) for i, what in EVENT.findall(said)]
        made = sum(i > 0 for i, _ in events)
        for i, what in events:
            if what.startswith('fails:') and not STOPS.search(what):
                kind = 'syntax' if 'desugar error' in what else 'fails'
                return kind, made, what[7:], whole_call(calls[i - 1]) if i else None
        if why or NO_ROOM.search(said): return 'no end', made, '', None
        if not said: return 'no end', made, '', None
        if not events: return 'fails', made, 'Patina ends with ' + said[:300], None
        return events[0][1], made, '', None

    def run_text(self, text, seconds=RUN_SECONDS):
        """What it says.  On a computer that has too much to do a process can end without a word, so
        then it is asked again."""
        for _ in range(3):
            said, why = scheme(self.folder, [self.library, self.folder], text, seconds)
            if said or why: break
        return said, why

    def session(self, program, number, where):
        """Runs an accepted program as typed forms: (message, text) if something fails."""
        rnd = random.Random('%d, session %d' % (self.seed, number))
        if self.again or self.types: return None
        if rnd.random() < .5 and not self.keep: return None     # a session takes as long as ten other programs
        try: forms = session(program, rnd, self.starts)
        except NO_SENSE: forms = None
        if not forms: return None
        text = SESSION % ' '.join('(%s %s)' % (how, show(form)) for how, form in forms)
        said, why = self.run_text(text, SESSION_SECONDS)
        with self.lock: self.counts.update({'sessions': 1, 'calls in sessions': said.count('@called')})
        failed = re.search(r'@fails (.*)', said)
        stopped = re.search(r'@stopped (.*)', said)
        if stopped and not failed and self.keep:
            kept = self.kept['session: ' + what_it_says(said) + ' in ' + where]
            if len(kept) < KEPT: kept.append((number, 'session', text, said[-600:]))
        if failed and not STOPS.search(said): return failed[1], text

    def ask(self, kept):
        """Which of the programs that another run has kept does this checker let through?"""
        programs = [(number, read(text)[0]) for _, number, kind, text, _ in kept if kind == 'program']
        through = []
        for i in range(0, len(programs), BATCH):
            batch = programs[i:i + BATCH]
            for (number, program), answer in zip(batch, self.check([p for _, p in batch])):
                if answer and answer[0]: through.append((number, show(program)))
            if through: return through
        for _, number, kind, text, _ in kept:
            if kind == 'session':
                failed = re.search(r'@fails (.*)', self.run_text(text, SESSION_SECONDS)[0])
                if failed and not STOPS.search(failed[1]): return [(number, failed[1])]
        programs = {i: json.loads(text) for i, (_, _, kind, text, _) in enumerate(kept) if kind == 'border'}
        run = lambda text, seconds: scheme(self.folder, [self.library, self.folder], text, seconds)[0]
        for i, how, _ in borders.outcomes(run, programs):       # and once more alone
            if how == 'fails' and [how for _, how, _ in borders.outcomes(run, {1: programs[i]})] == ['fails']:
                return [(kept[i][1], '\n'.join(programs[i]))]
        return through

KEPT = 2        # so many programs are kept for each complaint and each program of the tests that they come from
ASKED = {'program': 15000, 'session': 200, 'border': 4000}       # and another checker is asked about so many
def nearest_first(kept, about):
    """(complaint, number, kind, text, its words) for each.  First come those where the complaint has
    the same words as `about`, above all the rare ones; and of these the short programs."""
    def words_of(text): return set(re.findall(r"""[^\s()'"]+""", text))
    all_words = [words_of(k[4]) for k in kept]
    often = collections.Counter(w for words in all_words for w in words)
    wanted = words_of(about)
    def weight(words): return sum(math.log(1 + len(kept) / (1 + often[w])) for w in words)
    def likeness(words): return round(weight(wanted & words) / (weight(wanted | words) or 1), 2)
    order = sorted((-likeness(words), len(k[3]), n) for n, (k, words) in enumerate(zip(kept, all_words)))
    return [k for kind, most in ASKED.items() for k in [kept[n] for *_, n in order if kept[n][2] == kind][:most]]

def what_it_says(words):
    """A complaint without what is special in this program: the texts of the library that are in it."""
    global texts_of_the_library
    if not texts_of_the_library:
        texts_of_the_library = {s for file in (root / 'lib/patina/typed').glob('*.scm')
                                for s in re.findall(r'"([^"\\\n]{6,})"', file.read_text())}
    return ' ... '.join(sorted(s for s in texts_of_the_library if s in words)) or 'nothing'
texts_of_the_library = set()

def as_program(finding):
    """The text of a program that can be run again, with a comment that says what is wrong."""
    kinds = {'fails': 'It is accepted, and it fails', 'stumble': 'The checker stumbles',
             'slow': 'The checker is slow', 'syntax': 'It is accepted, and Patina refuses it'}
    message, _, text = finding.message.partition(SEPARATOR)
    if text: return ';;; Program %d, made from %s: %s\n%s' % (finding.number, finding.where, message, text)
    parts = [';;; Program %d, made from %s.' % (finding.number, finding.where),
             ';;; %s: %s' % (kinds[finding.kind], finding.message.replace('\n', ' ')),
             '(import (scheme base) %s\n        (patina typed))' % STANDARD,
             lay_out(['typed'] + finding.program)]
    if finding.call: parts.append(lay_out(finding.call).replace('(promise-broken', '(error'))
    return '\n'.join(parts) + '\n'

def summary(counts, findings):
    """What came out, in words."""
    kinds = collections.Counter(finding.kind for finding in findings)
    failing = [finding for finding in findings if finding.kind == 'fails']
    lines = ['%d programs were checked.  %d of them were accepted, and ran with %d calls:'
             % (counts['checked'], counts['checked'] - counts['refused'], counts['calls']),
             '%6d went well' % counts['goes well'],
             '%6d stopped by themselves' % counts['stops'],
             '%6d took too long or too much room' % counts['no end'],
             '%6d changed a constant' % counts['changes a constant'],
             '%6d have a form that Patina does not know' % kinds['syntax'],
             '%6d were run once more as typed forms, with %d calls from outside'
             % (counts['sessions'], counts['calls in sessions']),
             '%6d failed' % len(failing)]
    if failing: lines[-1] += '; the first one is program %d' % min(f.number for f in failing)
    # The messages without what comes after a colon, except where that comes after one word.
    ways = collections.Counter(re.match(r'"?((\S+: )?[^:"]*)', f.message)[1] for f in failing)
    lines += ['%12d x %s' % (n, way) for way, n in ways.most_common()]
    lines += ['Programs that the checker stumbles over: %d' % kinds['stumble'],
              'Programs that take it more than %d seconds: %d' % (SLOW, kinds['slow'])]
    return '\n'.join(lines)

def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('seconds', type=float)
    parser.add_argument('--seed', type=int, default=1)
    parser.add_argument('--jobs', type=int, default=1)
    parser.add_argument('--right', action='store_true')
    parser.add_argument('--planted', action='store_true')
    parser.add_argument('--small', action='store_true')
    parser.add_argument('--again', action='store_true')
    parser.add_argument('--types', action='store_true')
    parser.add_argument('--borders', action='store_true')
    parser.add_argument('--library', type=pathlib.Path, default=root / 'lib')
    parser.add_argument('--out', type=pathlib.Path)
    parser.add_argument('--keep', type=pathlib.Path)
    parser.add_argument('--ask', type=pathlib.Path)
    parser.add_argument('--about', default='')
    options = parser.parse_args()
    for number in (signal.SIGTERM, signal.SIGHUP): signal.signal(number, signal.default_int_handler)
    interrupted = False
    with tempfile.TemporaryDirectory() as folder:
        search = Search(options.seed, options.library.resolve(), pathlib.Path(folder).resolve(),
                        options.right or options.planted, options.planted, options.small, options.again,
                        options.types, options.borders)
        search.keep = bool(options.keep)
        if options.ask:
            kept = nearest_first(json.loads(options.ask.read_text()), options.about)
            try: through = search.ask(kept)
            finally: stop_all()
            print('%d programs were asked about, and %d of the first ones got through' % (len(kept), len(through)))
            for number, text in through[:3]: print('   program %d: %s' % (number, text[:300]))
            sys.exit(bool(through))
        try: search.go_on(options.jobs, options.seconds)
        except KeyboardInterrupt: interrupted = True
        finally: stop_all()
    if options.keep:
        kept = [(says, *l) for says, ls in sorted(search.kept.items()) for l in ls]
        options.keep.write_text(json.dumps(kept))
        print('%d programs were kept, %d kinds' % (len(kept), len(search.kept)))
    # What fails comes first, and small programs come before large ones.
    kinds = ['fails', 'stumble', 'slow', 'syntax']
    findings = sorted(search.findings, key=lambda f: (kinds.index(f.kind), len(show(f.program))))
    print(('This was interrupted.\n' if interrupted else '') + summary(search.counts, findings))
    if options.out: options.out.write_text('\n'.join(map(as_program, findings)))
    elif findings: print('The first finding:\n' + as_program(findings[0]))
    bad = lambda f: f.kind == 'fails' or options.types and f.message.startswith('no answer')
    sys.exit(1 if any(map(bad, findings)) else 2 if interrupted or not search.counts['checked'] else 0)

if __name__ == '__main__': main()
