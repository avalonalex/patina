"""A model of the expander that PRD/macro/SYNTAX_CASE_DESIGN.md plans (#1620).

It follows the sections "Hygiene Model" and "Expansion" of that plan and shares
no code with Patina. It is there to ask whether the plan's rules are right, so
it is written to be read beside the plan, and not to be fast.

    python3 scripts/syntax_case/model.py FILE.scm     run a program
    python3 scripts/syntax_case/model.py --procedures FILE.scm
                                                      with `syntax-rules` as a macro
                                                      that writes a procedure

The parts, in order: data and the reader; syntax objects; the binder table with
the two rules, `file` and `resolve`; patterns and templates; the expander; the
evaluator; the standard procedures, to which prelude.scm adds the derived forms.

One point is done in another way than the plan has it, with the same meaning.
The plan keeps program text raw and a context beside it. Here a raw form and its
context make one `Syntax` object, whose parts are wrapped when they are looked at.

One has another meaning. A local variable that is read before its definition has
run is an error here, where the plan gives an unspecified value, as today.

What is left out: `include`, `cond-expand`, `eval`, `load`, records, circular
syntax, continuations that are entered twice, the limits on nesting, and source
positions. A library may import every standard name from any standard library."""
import itertools
import operator
import os
import re
import sys

STEPS = 4000            # macro steps in one program, before it counts as one that never ends
CALLS = 200_000         # and calls of its procedures, its transformers' among them


class Violation(Exception):
    """A syntax error."""


class TooLong(Violation):
    """A program that goes over a limit of the model, so that it has no answer. No handler of the program gets it."""


class SchemeError(Exception):
    """What a program raised."""
    def __init__(self, payload):
        super().__init__(payload)
        self.payload = payload


# ---- Data and the reader. A symbol is a Python string, a vector a Python list.

class Text:
    """A Scheme string."""
    def __init__(self, text):
        self.text = text


class Char(Text):
    pass


class Pair:
    __slots__ = ('car', 'cdr')

    def __init__(self, car, cdr):
        self.car, self.cdr = car, cdr


class Single:
    def __init__(self, text):
        self.text = text


NIL, UNSPECIFIED, EOF = Single('()'), Single('#<unspecified>'), Single('#<eof>')


class Values(tuple):
    """More or fewer values than one."""


def to_list(items, tail=NIL):
    for x in reversed(items):
        tail = Pair(x, tail)
    return tail


def from_list(x):
    out = []
    while isinstance(x, Pair):
        out.append(x.car)
        x = x.cdr
    if x is not NIL:
        raise SchemeError('not a list')
    return out


TOKEN = re.compile(r'''\s+|;[^\n]*|(?P<open>\#?[(\[])|(?P<close>[)\]])|(?P<quote>\#?'|\#?`|\#?,@?)|(?P<text>"(?:[^"\\]|\\.)*")'''
                   r'''|(?P<char>\#\\(?:\w+|.))|(?P<atom>[^\s()\[\]"';]+)''')
QUOTES = {"'": 'quote', '`': 'quasiquote', ',': 'unquote', ',@': 'unquote-splicing',
          "#'": 'syntax', '#`': 'quasisyntax', '#,': 'unsyntax', '#,@': 'unsyntax-splicing'}


def atom(text):
    if text in ('#t', '#true', '#f', '#false'):
        return text[1] == 't'
    return int(text) if re.fullmatch(r'[-+]?\d+', text) else text


def read(text):
    """The data of a text."""
    stack = [['', []]]                      # an open parenthesis or a quote, and the data behind it
    for m in TOKEN.finditer(text):
        kind = m.lastgroup
        if kind is None:
            continue
        if kind in ('open', 'quote'):
            stack.append([m[0], []])
            continue
        if kind == 'close':
            opened, items = stack.pop()
            if opened in QUOTES or not opened:
                raise SyntaxError('a parenthesis too many')
            if opened[0] == '#':
                x = items
            elif len(items) > 2 and items[-2] == '.':
                x = to_list(items[:-2], items[-1])
            else:
                x = to_list(items)
        else:
            x = {'text': lambda: Text(m[0][1:-1]), 'char': lambda: Char(m[0][2:]), 'atom': lambda: atom(m[0])}[kind]()
        while stack[-1][0] in QUOTES:
            x = to_list([QUOTES[stack.pop()[0]], x])
        stack[-1][1].append(x)
    if len(stack) > 1:
        raise SyntaxError('a parenthesis is missing')
    return stack[0][1]


def write(x, display=False):
    if isinstance(x, bool):
        return '#t' if x else '#f'
    if isinstance(x, Pair):
        out = []
        while isinstance(x, Pair):
            out.append(write(x.car, display))
            x = x.cdr
        return '(' + ' '.join(out + ([] if x is NIL else ['.', write(x, display)])) + ')'
    if isinstance(x, list):
        return '#(' + ' '.join(write(y, display) for y in x) + ')'
    if isinstance(x, Single):
        return x.text
    if isinstance(x, Text):
        return x.text if display else ('#\\' if isinstance(x, Char) else '"') + x.text + ('' if isinstance(x, Char) else '"')
    if isinstance(x, Syntax):
        return '#<syntax ' + write(strip(x)) + '>'
    return str(x) if isinstance(x, (str, int)) else '#<macro>' if isinstance(x, Macro) else '#<procedure>'


def same(a, b):
    """`eqv?`"""
    if isinstance(a, (str, int)) and isinstance(b, (str, int)):
        return type(a) is type(b) and a == b
    return a is b or type(a) is Char and type(b) is Char and a.text == b.text


def equal(a, b):
    while isinstance(a, Pair) and isinstance(b, Pair):
        if not equal(a.car, b.car):
            return False
        a, b = a.cdr, b.cdr
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(map(equal, a, b))
    return same(a, b) or type(a) is Text and type(b) is Text and a.text == b.text


# ---- Scopes and syntax objects ("Scopes, marks and ribs", "Syntax Objects").

COUNTER = itertools.count(1)


MARKS = ('start', 'end')
NUMBER = operator.attrgetter('number')


class Scope:
    """A number from one counter. `kind` is start or end, the two marks of a step, or rib, or splice for the rib of a splicing form.
    The end of a step knows its start."""
    __slots__ = ('number', 'kind', 'start')

    def __init__(self, kind, start=None):
        self.number, self.kind, self.start = next(COUNTER), kind, start

    def __repr__(self):
        return f'{self.kind}{self.number}'


class Otherwise:
    """What `compare.py` turns on to see whether it explains an answer of Chez, or of today's Patina."""
    one_start = False           # an end takes off any start, that of another step too; the plan has one start for each step
    other_order = False         # the parts of a call and of a body are expanded in Chez's order, where a body's scan ends at the first expression
    plain_names = False         # a generated identifier is a new name without a mark of its own, which `datum->syntax` shows. Its home is the
                                # program here, where Chez has none
    whole_forms = False         # a `begin` or a splicing form that the program wrote at top level is taken whole, as what a macro made is. Of a
                                # name's definitions in it as a variable and as a keyword the last one counts, and not the one that runs last
    old_imports = False         # a reference keeps to the variable that its name was imported for, and to the program's own behind a keyword. In
                                # its own definition the name of an imported variable has no value
    macros_as_values = False    # Patina: a name that has become a keyword gives the macro as its value, and an assignment makes it a variable
    fixed_calls = False         # Patina's VM: a call of a standard procedure reaches it, until a definition has found it under its name (#1631)
    form_by_form = False        # Patina: a library, what a macro makes at top level, and a `begin` in an expression go part by part, as a program
                                # does. In an expression a keyword stays one until the definition of its name runs


def put(scopes, change):
    """`scopes` with a change made: the ribs and marks of `change` are added, and an end takes its own start off. Both are sorted."""
    if not change:
        return scopes
    out = list(scopes)
    for s in change:
        start = s.start
        if Otherwise.one_start and s.kind == 'end':
            start = next((t for t in reversed(out) if t.kind == 'start'), None)
        if start and start in out:
            out.remove(start)
        elif s not in out:
            out.append(s)
    return tuple(sorted(out, key=NUMBER))


def marks(scopes):
    return tuple([s for s in scopes if s.kind in MARKS])


class Syntax:
    """A wrapped object. The raw symbols, pairs and vectors in `datum` have its scopes and home and its pending change, the wrapped parts get
    the change alone, and any other part stays as it is."""
    __slots__ = ('datum', 'scopes', 'home', 'pending')

    def __init__(self, datum, scopes, home, pending=()):
        self.datum, self.scopes, self.home, self.pending = datum, scopes, home, pending

    def changed(self, *change):
        return Syntax(self.datum, put(self.scopes, change), self.home, put(self.pending, change)) if change else self

    def part(self, x):
        return Syntax(x, self.scopes, self.home, self.pending) if isinstance(x, (str, Pair, list)) else changed(x, *self.pending)

    def wrap(self, datum):
        """`datum`, made of parts that are wrapped already, where this object stood."""
        return Syntax(datum, self.scopes, self.home)


def changed(x, *change):
    return x.changed(*change) if isinstance(x, Syntax) else x


class Bare:
    """The home of what a transformer returned raw. No identifier may come from there."""


def unwrap(x):
    """One layer: a pair or vector of syntax objects, an identifier, or another datum."""
    if not isinstance(x, Syntax):
        return x
    d = x.datum
    if isinstance(d, Syntax):
        return unwrap(x.part(d))
    if isinstance(d, str):
        if x.home is Bare:
            raise Violation(f'a symbol that no syntax object holds: {d}')
        return x
    return Pair(x.part(d.car), x.part(d.cdr)) if isinstance(d, Pair) else [x.part(y) for y in d] if isinstance(d, list) else d


def is_id(x):
    return isinstance(x, Syntax) and isinstance(unwrap(x), Syntax)


def need_id(x):
    if not is_id(x):
        raise Violation('an identifier is needed')
    return unwrap(x)


def spine(x):
    """The parts of a list, proper or not, and its tail."""
    out, d = [], unwrap(x)
    while isinstance(d, Pair):
        out.append(d.car)
        x = d.cdr
        d = unwrap(x)
    return out, x


def parts(x, least=0, most=None):
    """The parts of a proper list."""
    out, tail = spine(x)
    if unwrap(tail) is not NIL:
        raise Violation('a list is needed')
    if len(out) < least or most is not None and len(out) > most:
        raise Violation('a form with too few or too many parts')
    return out


def strip(x, bare=False):
    """`syntax->datum`. What holds no syntax object is not copied."""
    if isinstance(x, Syntax):
        return strip(x.datum, x.home is Bare)
    if isinstance(x, str) and bare:
        return unwrap(Syntax(x, (), Bare))  # which is an error
    if isinstance(x, Pair):
        car, cdr = strip(x.car, bare), strip(x.cdr, bare)
        return x if car is x.car and cdr is x.cdr else Pair(car, cdr)
    if isinstance(x, list):
        parts = [strip(y, bare) for y in x]
        return x if all(map(operator.is_, x, parts)) else parts
    return x


# ---- Bindings, namespaces and the binder table ("The rule").

class Core:
    """A form that the expander knows, or a word such as `else` that only means something to a form."""
    def __init__(self, name):
        self.name = name


class Macro:
    def __init__(self, transformer, parameter=False):
        self.transformer, self.parameter = transformer, parameter


class Variable:
    """A local variable, or the value of a pattern variable (`depth`). It is `open` while the form that binds it is expanded."""
    def __init__(self, name, level, depth=None):
        self.name, self.level, self.depth, self.open = name, level, depth, True


class Global:
    """A variable of a namespace. `name` is its key there."""
    def __init__(self, name, home):
        self.name, self.home, self.value = name, home, None


class Definition:
    """A top-level definition of a variable, with the properties that its name is given after it."""
    def __init__(self, variable):
        self.variable, self.properties = variable, {}


class Namespace:
    """The names of a program or of a library. One that a macro introduced is private to its step: its key is the address of its binder, and not
    the bare name. `waiting` has the last definition of each variable that the form being expanded defines. Only the expander and the
    transformers that it calls know of them: for what runs, a definition takes effect when it runs itself."""
    def __init__(self, name, world, base=None, library=False):
        self.name, self.world, self.base, self.library = name, world, base, library
        self.names, self.properties, self.waiting, self.slots, self.imported, self.replaced = {}, {}, {}, {}, {}, set()
        self.expanding, self.used = library, {}     # `used`: what the transformers of a library name that is not its own, so far

    def find(self, name):
        """What a name means to code that runs."""
        return self.names.get(name) or self.base and self.base.find(name)

    def known(self, name):
        """Its definition that has not run, for who may know of it."""
        return self.waiting.get(name) if self.world.expansion is self else None

    def meaning(self, name):
        """What it means to the expander, or to the procedures on identifiers."""
        definition = self.known(name)
        return definition.variable if definition else self.names.get(name) or self.base and self.base.meaning(name)

    def bind(self, name, binding, properties=()):
        """What takes effect at once: a keyword, an import, and a definition that runs."""
        self.waiting.pop(name, None)
        self.names[name], self.properties[name] = binding, dict(properties)

    def define(self, definition):
        """A definition runs. One of the same name that stands below it still waits."""
        variable, later = definition.variable, self.waiting.get(definition.variable.name)
        self.slots[variable.name] = variable
        old = self.find(variable.name)
        if isinstance(old, Global) and old.home is self.base:
            self.replaced.add(variable.name)
        if not (Otherwise.whole_forms and not later and isinstance(self.names.get(variable.name), Macro)):
            self.bind(variable.name, variable, definition.properties)
            if later and later is not definition:
                self.waiting[variable.name] = later

    def properties_of(self, name):
        definition = self.known(name)
        return definition.properties if definition else self.properties.setdefault(name, {})


class World:
    """The binder table, the libraries and the output of one program."""
    def __init__(self, base=None):
        self.base = base                    # the world of the prelude, whose binders stay
        self.running = self                 # the world whose binders count while a macro of this one is used: a program's, for the prelude
        self.expansion = None               # the namespace whose form is being expanded, if the program's code does not run
        self.binders = {}                   # (scope, name, marks) -> binding
        self.introduced = {}                # (scope, name, marks) -> the namespace that has it, for a name that a macro introduced at top level
        self.bound = set(base.bound) if base else set()     # the names in both: most names are in neither
        self.properties = {}                # (scope, name, marks) -> {key's binding: value}
        self.libraries = {}
        self.out = []
        self.steps = 0

    def file(self, place, binding):
        self.binders[place] = binding
        self.bound.add(place[1])
        return binding

    def introduce(self, place, home):
        self.bound.add(place[1])
        return self.introduced.setdefault(place, home)

    def binder(self, place):
        home = self.introduced.get(place)
        return self.binders.get(place) or home and home.meaning(place) or self.base and self.base.binder(place)

    def properties_at(self, place):
        home = self.introduced.get(place)
        return home.properties_of(place) if home else self.properties.get(place, {})

    def execute(self, code):
        """Run a part of the program, which does not know of the definitions that have not run."""
        before, self.expansion = self.expansion, None
        run(code)
        self.expansion = before


def address(x, definition=False):
    """Where a binder is filed: under its newest scope, with its name and its marks. None: in the namespace."""
    scopes = [s for s in x.scopes if not (definition and s.kind == 'splice')]
    return (scopes[-1], x.datum, marks(scopes)) if scopes else None


def places(x):
    """Where a reference looks, from the newest scope to the oldest."""
    for i in range(len(x.scopes), 0, -1):
        yield (x.scopes[i - 1], x.datum, marks(x.scopes[:i]))


def resolve(world, x):
    """The binding that an identifier means, or None."""
    if x.datum in world.bound:
        for place in places(x):
            b = world.binder(place)
            if b:
                return b
    return x.home.meaning(x.datum) if x.home else None


def bound_equal(a, b):
    return a.datum == b.datum and marks(a.scopes) == marks(b.scopes)


def free_equal(world, a, b):
    x, y = resolve(world, a), resolve(world, b)
    return x is y if x or y else a.datum == b.datum


def find_property(world, x, key, default=False):
    """`identifier-property`: the lookup goes as far as the binder of `x`."""
    k = resolve(world, key)
    if not k or not resolve(world, x):
        raise Violation('a property of or for a name that is not bound')
    for place in places(x):
        properties = world.properties_at(place)
        if k in properties:
            return properties[k]
        if world.binder(place):
            return default
    return x.home.properties_of(x.datum).get(k, default)


# ---- Patterns and templates.

class Dots:
    """What counts as an ellipsis: the word `...` by its binding, or each identifier that is `bound-identifier=?` to a chosen one."""
    def __init__(self, world, chosen=None):
        self.world, self.chosen = world, chosen

    def __call__(self, x):
        if not is_id(x):
            return False
        return bound_equal(unwrap(x), self.chosen) if self.chosen else is_core(self.world, x, '...')


def is_core(world, x, *names):
    b = resolve(world, unwrap(x)) if is_id(x) else None
    return isinstance(b, Core) and b.name in names


def read_pattern(world, x, literals, dots, found, depth=0):
    """A pattern as data. `found` gets (identifier, depth) for each pattern variable."""
    literal = lambda y: is_id(y) and any(bound_equal(unwrap(y), z) for z in literals)
    sub = lambda y, more=0: read_pattern(world, y, literals, dots, found, depth + more)
    d = unwrap(x)
    if is_id(x):
        if literal(x):
            return ('literal', d)
        if dots(x):
            raise Violation('an ellipsis in the wrong place')
        if is_core(world, x, '_'):
            return ('any',)
        if any(bound_equal(d, y) for y, _ in found):
            raise Violation(f'the pattern variable {d.datum} stands twice')
        found.append((d, depth))
        return ('variable', len(found) - 1)
    if isinstance(d, list):
        return ('vector', sub(x.wrap(to_list(d))))
    if not isinstance(d, Pair):
        return ('datum', d)
    items, tail = spine(x)
    at = next((i for i, y in enumerate(items) if i and dots(y) and not literal(y)), None)
    before = [sub(y) for y in (items if at is None else items[:at - 1])]
    if at is None:
        end = sub(tail)
    else:
        first = len(found)
        repeated = sub(items[at - 1], 1)
        span = range(first, len(found))
        end = ('ellipsis', repeated, span, [sub(y) for y in items[at + 1:]], sub(tail))
    for y in reversed(before):
        end = ('pair', y, end)
    return end


def match(world, p, x, out):
    """Does `x` match the pattern `p`? `out` gets the value of each pattern variable by its number."""
    kind = p[0]
    if kind == 'any':
        return True
    if kind == 'variable':
        out[p[1]] = x
        return True
    d = unwrap(x)
    if kind == 'literal':
        return isinstance(d, Syntax) and free_equal(world, d, p[1])
    if kind == 'datum':
        return not isinstance(d, (Syntax, Pair, list)) and equal(d, p[1])
    if kind == 'pair':
        return isinstance(d, Pair) and match(world, p[1], d.car, out) and match(world, p[2], d.cdr, out)
    if kind == 'vector':
        return isinstance(d, list) and match(world, p[1], to_list(d), out)
    _, repeated, span, after, tail = p
    items, rest = spine(x)
    n = len(items) - len(after)
    rows = [{} for _ in range(n)]
    if n < 0 or not match(world, tail, rest, out) or not all(match(world, repeated, y, row) for y, row in zip(items, rows)):
        return False
    for i in span:
        out[i] = [row[i] for row in rows]
    return all(match(world, q, y, out) for q, y in zip(after, items[n:]))


class Template:
    """A template as data. `lookup` says which pattern variable an identifier is, (key, depth) or None. With `expression` it is
    one of `quasisyntax`, and `expression` turns what stands in an `unsyntax` into code. Those codes run once, before the filling.

    A variable of depth d that stands under n ellipses, n being d or more, repeats with the inner d of them (decision 5)."""
    def __init__(self, world, x, lookup, dots, expression=None):
        self.world, self.lookup, self.dots, self.expression, self.codes = world, lookup, dots, expression, []
        self.tree = self.read(x, 0, 0, [])

    def read(self, x, over, quasi, seen):
        """`over`: how many ellipses stand over `x`. `seen` gets (key, n - d, n) for each variable in it."""
        d = unwrap(x)
        words = lambda y, *names: self.expression and is_core(self.world, y, *names)
        if is_id(x):
            v = self.lookup(d)
            if v:
                if v[1] > over:
                    raise Violation(f'the pattern variable {d.datum} needs more ellipses')
                seen.append((v[0], over - v[1]))
                return ('variable', v[0], over - v[1])
            if self.dots(x):
                raise Violation('an ellipsis in the wrong place')
            return ('constant', d)
        if isinstance(d, list):
            t = self.read(x.wrap(to_list(d)), over, quasi, seen)
            return ('constant', x) if t[0] == 'constant' else ('vector', t)
        if not isinstance(d, Pair):
            return ('constant', x)
        if self.dots(d.car):                # (... template)
            dots, self.dots = self.dots, lambda y: False
            t = self.read(parts(d.cdr, 1, 1)[0], over, quasi, seen)
            self.dots = dots
            return ('copy', t)
        if words(d.car, 'unsyntax', 'unsyntax-splicing') and not quasi:
            if words(d.car, 'unsyntax-splicing'):
                raise Violation('unsyntax-splicing has to stand in a list')
            return self.code(parts(d.cdr, 1, 1)[0])
        if words(d.car, 'unsyntax', 'unsyntax-splicing', 'quasisyntax'):
            inner = quasi + (1 if words(d.car, 'quasisyntax') else -1)
            return self.join(x, ('constant', d.car), self.read(d.cdr, over, inner, seen))
        head = unwrap(d.car)
        if isinstance(head, Pair) and words(head.car, 'unsyntax', 'unsyntax-splicing') and not quasi:
            codes = [self.code(y) for y in parts(head.cdr)]
            t = self.end(self.read(d.cdr, over, quasi, seen))
            for c in reversed(codes):
                t = ('pair', c, t) if words(head.car, 'unsyntax') else ('splice', c, t)
            return t
        n, rest = 0, d.cdr
        while isinstance(unwrap(rest), Pair) and self.dots(unwrap(rest).car):
            n, rest = n + 1, unwrap(rest).cdr
        mine = []
        t = self.read(d.car, over + n, quasi, mine)
        seen += mine
        for i in range(over + n - 1, over - 1, -1):     # from the innermost of these ellipses outwards
            turning = [(key, skip) for key, skip in mine if skip <= i]
            if not turning:
                raise Violation('an ellipsis after something that does not repeat')
            t = ('repeat', t, i, turning)
        t = self.join(x, t, self.read(rest, over, quasi, seen))
        return ('splice', t[1], t[2]) if n else t

    def code(self, x):
        self.codes.append(self.expression(x))
        return ('value', len(self.codes) - 1)

    def join(self, x, t, u):
        """A list of wrapped objects as far as the last part with a variable. Behind such a part its end is a bare ()."""
        if t[0] == u[0] == 'constant':
            return ('constant', x)
        return ('pair', t, self.end(u))

    def end(self, t):
        return ('constant', NIL) if t[0] == 'constant' and unwrap(t[1]) is NIL else t

    def fill(self, values, made=()):
        """The template with the variables' values put in. What holds no variable stays one wrapped object. `made`: the values of `codes`."""
        at = []                             # which turn each ellipsis is at, from the outside

        def value(key, skip, n):
            v = values[key]
            for i in at[skip:n]:
                v = v[i]
            return v

        def go(t):
            kind = t[0]
            if kind == 'constant':
                return t[1]
            if kind == 'copy':
                return go(t[1])
            if kind == 'variable':
                return value(t[1], t[2], len(at))
            if kind == 'value':
                return made[t[1]]
            if kind == 'pair':
                return Pair(go(t[1]), go(t[2]))
            if kind == 'vector':
                return parts(go(t[1]))
            return to_list(many(t[1]), go(t[2]))

        def many(t):
            if t[0] == 'value':
                return parts(made[t[1]])
            if t[0] != 'repeat':
                return [go(t)]
            _, sub, i, turning = t
            lengths = {len(value(key, skip, i)) for key, skip in turning}
            if len(lengths) > 1:
                raise Violation('sequences of different lengths under one ellipsis')
            out = []
            for k in range(lengths.pop()):
                at.append(k)
                out += many(sub)
                at.pop()
            return out
        return go(self.tree)


class Rules:
    """What `syntax-rules` evaluates to. The expander applies it directly, without `syntax-case`."""
    def __init__(self, world, x):
        self.world, self.rules = world, []
        _, first, *rest = parts(x, 2)
        chosen = None
        if is_id(first):
            if not rest:
                raise Violation('syntax-rules without literals')
            chosen, first, *rest = unwrap(first), *rest
        dots, literals = Dots(world, chosen), [need_id(y) for y in parts(first)]
        for rule in rest:
            pattern, template = parts(rule, 2, 2)
            pattern = unwrap(pattern)
            if not isinstance(pattern, Pair):
                raise Violation('a rule whose pattern is no list')
            need_id(pattern.car)
            found = []                      # what stands for the macro itself is matched by a name that nothing else has
            p = read_pattern(world, Pair(Syntax(' the macro', (), None), pattern.cdr), literals, dots, found)
            lookup = lambda y, found=found: next(((i, n) for i, (z, n) in enumerate(found) if bound_equal(y, z)), None)
            self.rules.append((p, Template(world, template, lookup, dots)))

    def __call__(self, use):
        d = unwrap(use)
        for p, template in self.rules:
            values = {}
            if isinstance(d, Pair) and match(self.world.running, p, d, values):
                return template.fill(values)
        raise Violation('no rule matches ' + write(strip(use)))


class VariableTransformer:
    def __init__(self, procedure):
        self.procedure = procedure


# ---- The expander ("Expansion"). It answers resolved code: tuples in which each name is a binding.

class Place:
    """Where a form stands: the namespace whose code it is, its level, the map of syntax parameters, and what a definition does there.

    `definitions` is 'top' (into the namespace), 'body' or 'loose' (an expression at the top level of a program, where one is accepted)."""
    def __init__(self, home, level=0, parameters=None, definitions='top'):
        self.home, self.level, self.parameters, self.definitions = home, level, parameters or {}, definitions

    def but(self, **changes):
        return Place(**{**self.__dict__, **changes})


NOTHING = ('constant', UNSPECIFIED)


class Expander:
    def __init__(self, world):
        self.world, self.fixed = world, []

    # -- macro uses

    def head(self, x, at):
        """Expand a form until its head is a core form. -> (what it is, the form): a core form's name, 'name', 'datum' or 'call'."""
        while True:
            d = unwrap(x)
            if isinstance(d, Syntax):
                b = resolve(self.world, d)
                if not isinstance(b, Macro):
                    return 'name', d
            elif not isinstance(d, Pair):
                return 'datum', x
            else:
                b = resolve(self.world, unwrap(d.car)) if is_id(d.car) else None
                if isinstance(b, Core):
                    target = parts(x, 3, 3)[1] if b.name == 'set!' else None
                    t = resolve(self.world, need_id(target)) if target else None
                    if not isinstance(t, Macro):
                        return b.name, x
                    if not isinstance(self.transformer_of(t, at), VariableTransformer):
                        raise Violation('set! of a keyword')
                    b = t
                elif not isinstance(b, Macro):
                    return 'call', x
            x = self.step(self.transformer_of(b, at), x)

    def transformer_of(self, b, at):
        t = at.parameters.get(b, b.transformer)
        if t is None:
            raise Violation('a keyword that has no transformer yet')
        return t

    def step(self, t, x):
        """One macro step: the start goes on the whole use, the end on the whole result."""
        self.world.steps += 1
        if self.world.steps > STEPS:
            raise TooLong('too many macro steps')
        start = Scope('start')
        result = (t.procedure if isinstance(t, VariableTransformer) else t)(x.changed(start))
        if not isinstance(result, Syntax):
            result = Syntax(result, (), Bare)
        return result.changed(Scope('end', start))

    def evaluate(self, x, at):
        """The value of an expression one level up."""
        return run(self.expression(x, at.but(level=at.level + 1, definitions='body')))

    def transformer(self, x, at):
        t = self.evaluate(x, at)
        if not (callable(t) or isinstance(t, VariableTransformer)):
            raise Violation('the value of a right side is no transformer')
        return t

    # -- bodies, libraries and programs

    def scan(self, forms, at, mine=None):
        """Step 2 of "A body": file the definitions from left to right. -> what waits: [(what it defines or None, form or None, place)]"""
        waiting, todo = [], [(x, at) for x in reversed(forms)]
        mine = set() if mine is None else mine
        while todo:
            x, at = todo.pop()
            what, x = self.head(x, at)
            if what == 'begin':
                inner = parts(x)[1:]
                todo += [(y, at) for y in reversed(inner)]
                if not inner:
                    waiting.append((None, None, at))
            elif what in ('splicing-let-syntax', 'splicing-letrec-syntax') and at.definitions != 'loose':
                inner = self.splice(x, at, what == 'splicing-letrec-syntax')
                todo += [(y, at) for y in reversed(inner)]
                if not inner:
                    waiting.append((None, None, at))
            elif what == 'define':
                _, target, *rest = parts(x, 2)
                if is_id(target):
                    value = parts(x, 3, 3)[2]
                else:
                    target, value = unwrap(unwrap(target).car), (unwrap(target).cdr, rest)
                waiting.append((self.file_definition(need_id(target), at, mine), value, at))
            elif what in ('define-syntax', 'define-syntax-parameter'):
                _, name, value = parts(x, 3, 3)
                macro = Macro(None, what == 'define-syntax-parameter')
                self.file_definition(need_id(name), at, mine, macro)
                macro.transformer = self.transformer(value, at)
                waiting.append((None, None, at))
            elif what == 'define-property':
                _, name, key, value = parts(x, 4, 4)
                self.file_property(need_id(name), need_id(key), self.evaluate(value, at), at)
                waiting.append((None, None, at))
            elif what == 'import' and at.definitions == 'top':
                for y in parts(x)[1:]:
                    self.world.bring(at.home, strip(y))
            else:
                waiting.append((None, x, at))
                if Otherwise.other_order and at.definitions == 'body':
                    waiting += [(None, y, place) for y, place in reversed(todo)]
                    break
        return waiting

    def file_definition(self, x, at, mine, macro=None):
        """File the name of a definition; "Filing" of the rule. -> a `Variable` in a body, a `Definition` at top level, or the macro"""
        world, home, place = self.world, at.home, address(x, definition=True)
        if at.definitions == 'body':
            if place in mine:
                raise Violation(f'{x.datum} is defined twice')
            mine.add(place)
            return world.file(place, macro or Variable(x.datum, at.level))
        if home.expanding and any(place in places(y) if place else y.home is home for y in home.used.get(x.datum, ())):
            raise Violation(f'a transformer of this library uses {x.datum}, which the library defines')
        key = place or x.datum
        if place:                           # a name that a macro introduced is private to its step
            home = world.introduce(place, home)
        if macro:
            home.bind(key, macro)
            return macro
        old = home.waiting[key].variable if key in home.waiting else home.names.get(key)
        definition = Definition(old if isinstance(old, Global) and old.home is home else Global(key, home))
        if not (Otherwise.form_by_form and at.definitions == 'loose' and isinstance(home.meaning(key), (Macro, Core))):
            home.waiting[key] = definition
        return definition

    def file_property(self, x, key, value, at):
        """Where a definition of the name would go, but no further out than the name's own binder."""
        world, k = self.world, resolve(self.world, key)
        if not k or not resolve(world, x):
            raise Violation('a property of or for a name that is not bound')
        binder = next((p for p in places(x) if world.binder(p)), None)
        place = max((p for p in (binder, address(x, definition=True)) if p), key=lambda p: p[0].number, default=None)
        if place and (at.definitions == 'body' or place in world.binders):
            world.properties.setdefault(place, {})[k] = value
        else:
            (world.introduce(place, at.home) if place else at.home).properties_of(place or x.datum)[k] = value

    def file_all(self, names, rib, make):
        """File the binders of one form under its rib. -> the bindings"""
        seen, out = set(), []
        for x in names:
            place = address(need_id(x).changed(rib))
            if place in seen:
                raise Violation(f'{place[1]} is bound twice')
            seen.add(place)
            out.append(self.world.file(place, make(place[1])))
        return out

    def splice(self, x, at, recursive):
        """A splicing form: file its keywords and evaluate their right sides. -> the forms that take its place"""
        _, bindings, *forms = parts(x, 2)
        rib, pairs = Scope('splice'), [parts(y, 2, 2) for y in parts(bindings)]
        values = [] if recursive else [self.transformer(y, at) for _, y in pairs]
        macros = self.file_all([name for name, _ in pairs], rib, lambda name: Macro(None))
        for i, m in enumerate(macros):
            m.transformer = self.transformer(changed(pairs[i][1], rib), at) if recursive else values[i]
        return [changed(y, rib) for y in forms]

    def finish(self, variable, x, at):
        """Step 3 of "A body", for one form that waited."""
        if x is None:
            return NOTHING
        inside = at.but(definitions='body' if at.definitions == 'body' or at.home.library else 'loose')
        if not variable:
            return self.expression(x, inside)
        code = self.function(*x, inside) if isinstance(x, tuple) else self.expression(x, inside)
        return ('define', variable, code)

    def body(self, forms, at):
        """A body, steps 1 to 3."""
        if not forms:
            raise Violation('an empty body')
        rib = Scope('rib')
        waiting = self.scan([changed(x, rib) for x in forms], at.but(definitions='body'))
        variables, code = [w[0] for w in waiting if w[0]], [None] * len(waiting)
        for i in sorted(range(len(waiting)), key=lambda i: Otherwise.other_order and waiting[i][0] is not None):
            code[i] = self.finish(*waiting[i])
        for v in variables:
            v.open = False
        if not waiting or waiting[-1][0]:
            code.append(NOTHING)
        return ('body', variables, code)

    def library(self, forms, at):
        """The forms of a library: one body, without the rib of step 1. -> codes, each of which runs before the next form is expanded"""
        for w in self.scan(forms, at):
            yield self.finish(*w)

    def ahead(self, x, at):
        """Patina: the variables that one macro defines are known to all that it makes, but for names that mean a keyword so far."""
        for y in parts(x)[1:]:
            if isinstance(unwrap(y), Pair) and is_core(self.world, unwrap(y).car, 'define'):
                name = unwrap(y).cdr
                while not is_id(name):
                    name = unwrap(name).car
                if not isinstance(resolve(self.world, unwrap(name)), (Macro, Core)):
                    self.file_definition(unwrap(name), at, set())

    def program(self, x, at):
        """A form of a program. What the program wrote goes part by part; what a macro made is taken whole. -> codes, which run afterwards"""
        if Otherwise.form_by_form:
            written = x
            what, x = self.head(x, at)
            if x is not written and what == 'begin':
                self.ahead(x, at)
        d = unwrap(x)
        if isinstance(d, Pair) and not Otherwise.whole_forms:
            if is_core(self.world, d.car, 'begin'):
                return [c for y in parts(x)[1:] for c in self.program(y, at)]
            if is_core(self.world, d.car, 'splicing-let-syntax', 'splicing-letrec-syntax'):
                forms = self.splice(x, at, is_core(self.world, d.car, 'splicing-letrec-syntax'))
                return [c for y in forms for c in self.program(y, at)]
        return [self.finish(*w) for w in self.scan([x], at)]

    # -- expressions

    def expression(self, x, at):
        written = x
        what, x = self.head(x, at)
        form = FORMS.get(what)
        if what == 'begin' and at.definitions == 'loose':
            if not Otherwise.form_by_form:
                form = Expander.definition      # it is taken whole here
            elif x is not written:
                self.ahead(x, at)
        if not form:
            raise Violation(f'{what} is no expression')
        return form(self, x, at)

    def name(self, x, at):
        b = resolve(self.world, x)
        if isinstance(b, Variable):
            if b.depth is not None:
                raise Violation(f'the pattern variable {x.datum} outside a template')
            if b.level != at.level or not b.open:
                raise Violation(f'{x.datum} is a variable of another level or of another form')
            return ('local', b)
        if b and not isinstance(b, Global):
            raise Violation(f'the keyword {x.datum} as an expression')
        if at.level and at.home.expanding:  # a library's transformers may not use its own variables
            if b and b.home is at.home:
                raise Violation(f'a transformer uses {x.datum}, a variable of its own library')
            at.home.used.setdefault(x.datum, []).append(x)
        if b and Otherwise.old_imports and b.home is not x.home:
            return ('cell', b)
        return ('global', b.name, b.home) if b and isinstance(b.name, tuple) else ('global', x.datum, x.home)

    def datum(self, x, at):
        if unwrap(x) is NIL:
            raise Violation('an empty combination')
        return ('constant', strip(x))

    def call(self, x, at):
        operator, *operands = parts(x)
        n = len(operands)
        order = [i for k in range(n - n % 2, -1, -2) for i in (k, k + 1) if i < n] if Otherwise.other_order else range(n)
        code = [self.expression(operator, at)] + [None] * n
        if Otherwise.fixed_calls and code[0][0] == 'global' and code[0][2]:
            code[0] = ['fixed', None, *code[0][1:]]
            self.fixed.append(code[0])
        for i in order:
            code[i + 1] = self.expression(operands[i], at)
        return ('call', code)

    def quote(self, x, at):
        return ('constant', strip(parts(x, 2, 2)[1]))

    def quote_syntax(self, x, at):
        return ('constant', parts(x, 2, 2)[1])

    def quasiquote(self, x, at):
        def go(x, n):
            d = unwrap(x)
            if isinstance(d, list):
                return ('primitive', list_to_vector, [go(x.wrap(to_list(d)), n)])
            if not isinstance(d, Pair):
                return ('constant', strip(x))
            if is_core(self.world, d.car, 'unquote') and not n:
                return self.expression(parts(x, 2, 2)[1], at)
            inner = unwrap(d.car)
            if isinstance(inner, Pair) and is_core(self.world, inner.car, 'unquote-splicing') and not n:
                return ('primitive', append, [self.expression(parts(d.car, 2, 2)[1], at), go(d.cdr, n)])
            n += is_core(self.world, d.car, 'quasiquote') - is_core(self.world, d.car, 'unquote', 'unquote-splicing')
            return ('primitive', Pair, [go(d.car, n), go(d.cdr, n)])
        return go(parts(x, 2, 2)[1], 0)

    def function(self, formals, body, at):
        rib = Scope('rib')
        names, tail = spine(formals)
        rest = unwrap(tail) is not NIL
        variables = self.file_all(names + [tail] * rest, rib, lambda name: Variable(name, at.level))
        code = self.body([changed(y, rib) for y in body], at)
        for v in variables:
            v.open = False
        return ('lambda', variables, rest, code)

    def lambda_(self, x, at):
        _, formals, *body = parts(x, 3)
        return self.function(formals, body, at)

    def case_lambda(self, x, at):
        return ('case-lambda', [self.function(unwrap(y).car, parts(y, 2)[1:], at) for y in parts(x)[1:]])

    def if_(self, x, at):
        _, *rest = [self.expression(y, at) if i else None for i, y in enumerate(parts(x, 3, 4))]
        return ('if', *rest, *[NOTHING] * (3 - len(rest)))

    def set_(self, x, at):
        _, target, value = parts(x, 3, 3)
        code = self.name(need_id(target), at)
        return ('set!', code, self.expression(value, at))

    def begin(self, x, at):
        return ('begin', [self.expression(y, at) for y in parts(x)[1:]] or [NOTHING])

    def splicing(self, x, at):
        return self.body(self.splice(x, at, is_core(self.world, unwrap(x).car, 'splicing-letrec-syntax')), at)

    def syntax_parameterize(self, x, at):
        _, bindings, *body = parts(x, 3)
        new = {}
        for y in parts(bindings):
            name, value = parts(y, 2, 2)
            b = resolve(self.world, need_id(name))
            if not (isinstance(b, Macro) and b.parameter):
                raise Violation(f'{strip(name)} is no syntax parameter')
            new[b] = self.transformer(value, at)
        return self.body(body, at.but(parameters={**at.parameters, **new}))

    def definition(self, x, at):
        if at.definitions != 'loose':
            raise Violation('a definition where an expression has to stand')
        return ('begin', [self.finish(*w) for w in self.scan([x], at)] or [NOTHING])

    def custom(self, rest):
        """An optional `(custom-ellipsis name)` in front. -> (what is an ellipsis, the rest)"""
        d = unwrap(rest[0]) if rest else None
        if isinstance(d, Pair) and is_core(self.world, d.car, 'custom-ellipsis'):
            return Dots(self.world, need_id(parts(d.cdr, 1, 1)[0])), rest[1:]
        return Dots(self.world), rest

    def pattern_variable(self, at):
        def lookup(x):
            b = resolve(self.world, x)
            return (b, b.depth) if isinstance(b, Variable) and b.depth is not None and b.level == at.level and b.open else None
        return lookup

    def syntax_case(self, x, at):
        dots, rest = self.custom(parts(x, 3)[1:])
        if len(rest) < 2:
            raise Violation('syntax-case without literals')
        subject, literals, *clauses = rest
        subject, literals, out = self.expression(subject, at), [need_id(y) for y in parts(literals)], []
        for clause in clauses:
            pattern, *codes = parts(clause, 2, 3)
            rib, found = Scope('rib'), []
            p = read_pattern(self.world, pattern, literals, dots, found)
            depths = iter([n for _, n in found])
            variables = self.file_all([y for y, _ in found], rib, lambda name: Variable(name, at.level, next(depths)))
            codes = [self.expression(changed(y, rib), at) for y in codes]
            for v in variables:
                v.open = False
            out.append((p, variables, codes))
        return ('syntax-case', subject, out, self.world)

    def syntax(self, x, at):
        quasi = is_core(self.world, unwrap(x).car, 'quasisyntax')
        dots, rest = self.custom(parts(x, 2, 3)[1:])
        if len(rest) != 1:
            raise Violation('syntax with more than one template')
        expression = (lambda y: self.expression(y, at)) if quasi else None
        return ('syntax', Template(self.world, rest[0], self.pattern_variable(at), dots, expression))

    def syntax_rules(self, x, at):
        return ('constant', Rules(self.world, x))


FORMS = {
    'name': Expander.name, 'datum': Expander.datum, 'call': Expander.call, 'quote': Expander.quote, 'quasiquote': Expander.quasiquote,
    'lambda': Expander.lambda_, 'case-lambda': Expander.case_lambda, 'if': Expander.if_, 'set!': Expander.set_, 'begin': Expander.begin,
    'splicing-let-syntax': Expander.splicing, 'splicing-letrec-syntax': Expander.splicing, 'syntax-parameterize': Expander.syntax_parameterize,
    'define': Expander.definition, 'define-syntax': Expander.definition, 'define-syntax-parameter': Expander.definition,
    'define-property': Expander.definition, 'import': None, 'quote-syntax': Expander.quote_syntax, 'syntax-case': Expander.syntax_case,
    'syntax': Expander.syntax, 'quasisyntax': Expander.syntax, 'syntax-rules': Expander.syntax_rules}
WORDS = ['else', '=>', '...', '_', 'unquote', 'unquote-splicing', 'unsyntax', 'unsyntax-splicing', 'custom-ellipsis']


# ---- The evaluator. Code becomes Python functions of an environment: a dictionary and the one around it.

def find(env, v):
    while v not in env[0]:
        env = env[1]
    return env[0]


class Turn:
    """The values of pattern variables, for `Template.fill`."""
    def __init__(self, env):
        self.env = env

    def __getitem__(self, v):
        return find(self.env, v)[v]


def variable_of(code):
    """The variable that a reference to a global reaches when it runs, by its name and home."""
    if code[0] == 'cell':
        return code[1]
    _, name, home = code
    return home and (home.slots.get(name) if Otherwise.old_imports else home.find(name))


def value_of(code):
    g = variable_of(code)
    if Otherwise.macros_as_values and isinstance(g, Macro):
        return g
    if not isinstance(g, Global) or g.value is None:
        raise SchemeError('a keyword where a variable was' if isinstance(g, (Macro, Core)) else 'a variable without a value')
    return g.value


def truth(x):
    return x is not False


def call(f, args):
    if not callable(f) or isinstance(f, VariableTransformer):
        raise SchemeError('a call of something that is no procedure')
    return f(*args)


class Running:
    calls = 0               # of the program that runs


def closure(code, env):
    _, variables, rest, body = code
    body, n = compile_code(body), len(variables) - rest

    def procedure(*args):
        if len(args) < n or len(args) > n and not rest:
            raise SchemeError('a wrong number of arguments')
        Running.calls += 1
        if Running.calls > CALLS:
            raise TooLong('too many calls')
        values = list(args[:n]) + [to_list(args[n:])] * rest
        return body((dict(zip(variables, values)), env))
    procedure.accepts = lambda k: k == n or k > n and rest
    return procedure


def compile_code(code):
    kind, go = code[0], compile_code
    if kind == 'constant':
        return lambda env: code[1]
    if kind == 'local':
        def local(env):
            x = find(env, code[1])[code[1]]
            if x is None:
                raise SchemeError('a variable without a value')
            return x
        return local
    if kind in ('global', 'cell'):
        return lambda env: value_of(code)
    if kind == 'fixed':
        _, g, name, home = code
        return lambda env: g.value if g and name not in home.replaced else value_of(('global', name, home))
    if kind == 'call':
        codes = [go(c) for c in code[1]]

        def combination(env):
            f, *args = [c(env) for c in codes]
            return call(f, args)
        return combination
    if kind == 'primitive':
        codes = [go(c) for c in code[2]]
        return lambda env: code[1](*[c(env) for c in codes])
    if kind == 'if':
        a, b, c = map(go, code[1:])
        return lambda env: b(env) if truth(a(env)) else c(env)
    if kind in ('set!', 'define'):
        target, value = code[1], go(code[2])

        def assign(env):
            x = value(env)
            if isinstance(target, Variable) or target[0] == 'local':
                v = target if kind == 'define' else target[1]
                find(env, v)[v] = x
                return UNSPECIFIED
            if isinstance(value_of(target), Macro):     # only as Patina has it: the name is a variable again
                _, name, home = target
                home.bind(name, Global(name, home))
                home.names[name].value = x
            variable_of(target).value = x   # an assignment to a name without a value is an error
            return UNSPECIFIED

        def define(env):
            target.variable.value = value(env)
            target.variable.home.define(target)
            return UNSPECIFIED
        return define if isinstance(target, Definition) else assign
    if kind in ('begin', 'body'):
        codes, variables = [go(c) for c in code[-1]], code[1] if kind == 'body' else []

        def sequence(env):
            if variables:
                env = (dict.fromkeys(variables), env)
            for c in codes:
                x = c(env)
            return x
        return sequence
    if kind == 'lambda':
        return lambda env: closure(code, env)
    if kind == 'case-lambda':
        def several(env):
            choices = [closure(c, env) for c in code[1]]

            def procedure(*args):
                for f in choices:
                    if f.accepts(len(args)):
                        return f(*args)
                raise SchemeError('a wrong number of arguments')
            return procedure
        return several
    if kind == 'syntax':
        codes = [go(c) for c in code[1].codes]
        return lambda env: code[1].fill(Turn(env), [c(env) for c in codes])
    if kind == 'syntax-case':
        subject, clauses = go(code[1]), [(p, vs, [go(c) for c in codes]) for p, vs, codes in code[2]]

        def choose(env):
            x = subject(env)
            for p, variables, codes in clauses:
                values = {}
                if match(code[3].running, p, x, values):
                    inner = ({v: values[i] for i, v in enumerate(variables)}, env)
                    if len(codes) == 1 or truth(codes[0](inner)):
                        return codes[-1](inner)
            raise Violation('no clause matches ' + write(strip(x)))
        return choose
    raise AssertionError(kind)


def run(code, env=None):
    return compile_code(code)(env)


# ---- The standard procedures.

def list_to_vector(x):
    return from_list(x)


def append(*lists):
    out = lists[-1] if lists else NIL
    for x in reversed(lists[:-1]):
        out = to_list(from_list(x), out)
    return out


def integer(x):
    if type(x) is not int:
        raise SchemeError('a number is needed')
    return x


def pair(x):
    if not isinstance(x, Pair):
        raise SchemeError('a pair is needed')
    return x


def number(x):
    return type(x) is int


def compare(test):
    return lambda *xs: all(test(integer(a), integer(b)) for a, b in zip(xs, xs[1:]))


def map_(f, *lists):
    return to_list([call(f, xs) for xs in zip(*map(from_list, lists))])


class Leave(Exception):
    """A call of a continuation."""


def call_cc(f):
    """Only for leaving: a continuation that has been left cannot be entered again."""
    leave = Leave()

    def k(*values):
        leave.value = values[0] if len(values) == 1 else Values(values)
        raise leave
    try:
        return call(f, [k])
    except Leave as e:
        if e is leave:
            return e.value
        raise


def try_(thunk, handler):
    try:
        return call(thunk, [])
    except TooLong:
        raise
    except SchemeError as e:
        payload = Text(e.payload) if isinstance(e.payload, str) and ' ' in e.payload else e.payload
    except Violation as e:
        payload = Text(str(e))
    return call(handler, [payload])


def raise_(x):
    raise SchemeError(x)


def violation(who, message, *forms):
    raise Violation(' '.join([write(message, True)] + [write(strip(x)) for x in forms]))


def dynamic_wind(before, thunk, after):
    call(before, [])
    try:
        return call(thunk, [])
    finally:
        call(after, [])


def dynamic_id(world, name):
    """A generated identifier has the end of a step that nobody made, and no home."""
    return Syntax(name, (), world.program) if Otherwise.plain_names else Syntax(name, (Scope('end'),), None)


FRESH = itertools.count(1)


def wrapped_id(x):
    """An argument that has to be an identifier."""
    if not is_id(x):
        raise SchemeError('an identifier is needed')
    return unwrap(x)


def procedures(world):
    """What the standard libraries export beside the forms. `world` is the running program's, for what asks the binder table."""
    i, ident = integer, wrapped_id
    return {
        'car': lambda x: pair(x).car, 'cdr': lambda x: pair(x).cdr, 'cons': Pair, 'list': lambda *xs: to_list(xs), 'append': append,
        'cadr': lambda x: pair(pair(x).cdr).car, 'cddr': lambda x: pair(pair(x).cdr).cdr, 'caar': lambda x: pair(pair(x).car).car,
        'list-ref': lambda x, n: from_list(x)[n],
        'length': lambda x: len(from_list(x)), 'reverse': lambda x: to_list(from_list(x)[::-1]), 'map': map_,
        'for-each': lambda f, *xs: [map_(f, *xs), UNSPECIFIED][1], 'apply': lambda f, *xs: call(f, [*xs[:-1], *from_list(xs[-1])]),
        'pair?': lambda x: isinstance(x, Pair), 'null?': lambda x: x is NIL, 'symbol?': lambda x: isinstance(x, str), 'number?': number,
        'string?': lambda x: type(x) is Text, 'vector?': lambda x: isinstance(x, list), 'boolean?': lambda x: isinstance(x, bool),
        'procedure?': callable, 'eq?': same, 'eqv?': same, 'equal?': equal, 'not': lambda x: x is False,
        '+': lambda *xs: sum(map(i, xs)), '*': lambda *xs: eval('*'.join(map(str, map(i, xs))) or '1'),
        '-': lambda x, *xs: i(x) - sum(map(i, xs)) if xs else -i(x), '=': compare(lambda a, b: a == b), '<': compare(lambda a, b: a < b),
        '>': compare(lambda a, b: a > b), 'zero?': lambda x: i(x) == 0, 'even?': lambda x: i(x) % 2 == 0, 'odd?': lambda x: i(x) % 2 == 1,
        'vector': lambda *xs: list(xs), 'vector-ref': lambda v, k: v[k], 'vector-length': len, 'list->vector': from_list, 'vector->list': to_list,
        'vector-set!': lambda v, k, x: [v.__setitem__(k, x), UNSPECIFIED][1], 'set-car!': lambda p, x: [setattr(p, 'car', x), UNSPECIFIED][1],
        'memv': lambda x, l: next((p for p in tails(l) if same(p.car, x)), False), 'assq': lambda x, l: next((y for y in from_list(l) if same(y.car, x)), False),
        'symbol->string': Text, 'string->symbol': lambda x: x.text, 'string-append': lambda *xs: Text(''.join(x.text for x in xs)),
        'number->string': lambda x: Text(str(i(x))), 'values': lambda *xs: xs[0] if len(xs) == 1 else Values(xs),
        'call-with-values': lambda f, g: (lambda v: call(g, v if isinstance(v, Values) else [v]))(call(f, [])),
        'call/cc': call_cc, 'call-with-current-continuation': call_cc, 'dynamic-wind': dynamic_wind, '%try': try_, 'raise': raise_,
        'error': lambda message, *irritants: raise_(to_list([message, *irritants])), 'void': lambda: UNSPECIFIED,
        'write': lambda x: [world.out.append(write(x)), UNSPECIFIED][1], 'display': lambda x: [world.out.append(write(x, True)), UNSPECIFIED][1],
        'newline': lambda: [world.out.append('\n'), UNSPECIFIED][1],
        'identifier?': is_id, 'bound-identifier=?': lambda a, b: bound_equal(ident(a), ident(b)),
        'free-identifier=?': lambda a, b: free_equal(world, ident(a), ident(b)), 'symbolic-identifier=?': lambda a, b: ident(a).datum == ident(b).datum,
        'identifier-defined?': lambda x: resolve(world, ident(x)) is not None, 'unwrap-syntax': unwrap, 'syntax->datum': strip,
        'datum->syntax': lambda x, d: Syntax(d, ident(x).scopes, ident(x).home), 'make-variable-transformer': VariableTransformer,
        'generate-identifier': lambda name=None: dynamic_id(world, name or f'id.{next(FRESH)}'),
        'generate-temporaries': lambda x: to_list([dynamic_id(world, f'id.{next(FRESH)}') for _ in parts(x)]),
        'identifier-property': lambda x, key, default=False: find_property(world, ident(x), ident(key), default), 'syntax-violation': violation}


def tails(x):
    while isinstance(x, Pair):
        yield x
        x = x.cdr


# ---- Libraries and programs ("Libraries, programs and `eval`").

STANDARD = ('scheme', 'srfi', 'rnrs', 'chezscheme', 'r7rs-drafts', 'patina')


def exports_of(world, x):
    """An import set: {name: (binding, its properties)}"""
    kind, rest = x.car, x.cdr
    if kind in ('only', 'except', 'prefix', 'rename') and isinstance(rest.car, Pair):
        found, names = exports_of(world, rest.car), from_list(rest.cdr)
        if kind == 'prefix':
            return {names[0] + n: b for n, b in found.items()}
        wanted = [from_list(n)[0] if kind == 'rename' else n for n in names]
        if any(n not in found for n in wanted):
            raise Violation('an import of a name that the library does not export')
        if kind == 'only':
            return {n: found[n] for n in names}
        new = {} if kind == 'except' else {from_list(n)[1]: found[from_list(n)[0]] for n in names}
        return {**{n: b for n, b in found.items() if n not in wanted}, **new}
    if kind in STANDARD:
        return {n: (b, {}) for n, b in world.prelude.names.items()}
    library = world.libraries.get(write(x))
    if library is None:
        raise Violation(f'there is no library {write(x)}')
    if isinstance(library, Pair):
        library = world.libraries[write(x)] = load_library(world, library)
    return library


def load_library(world, form):
    """Its declarations, and then its forms. -> what it exports, as `exports_of` has it"""
    home, forms, exports = Namespace(write(form.car), world, library=True), [], []
    for d in from_list(form.cdr):
        if d.car == 'import':
            for x in from_list(d.cdr):
                world.bring(home, x)
        elif d.car == 'export':
            exports += from_list(d.cdr)
        elif d.car == 'begin':
            forms += from_list(d.cdr)
        else:
            raise Violation(f'no declaration: {write(d)}')
    expander, at, before, world.expansion = Expander(world), Place(home), world.expansion, home
    forms = [Syntax(x, (), home) for x in forms]
    if Otherwise.form_by_form:
        for x in forms:
            run_form(expander, x, at)
    else:
        for code in expander.library(forms, at):
            world.execute(code)
    home.expanding, world.expansion, out = False, before, {}
    for e in exports:
        inner, outer = from_list(e)[1:] if isinstance(e, Pair) else (e, e)
        if inner not in home.names:
            raise Violation(f'{home.name} exports {inner}, which it does not bind')
        out[outer] = (home.names[inner], dict(home.properties.get(inner, {})))
    return out


def bring(world, home, x):
    """An import. It copies the properties, and two imports may not have two values for one of them."""
    for name, (binding, properties) in exports_of(world, x).items():
        earlier, given = home.imported.get(name, (None, {}))
        given = given if earlier is binding else {}
        if any(k in given and not same(given[k], v) for k, v in properties.items()):
            raise Violation(f'two values for one property of {name}')
        home.imported[name] = binding, {**given, **properties}
        home.bind(name, binding, {**(home.properties.get(name, {}) if home.find(name) is binding else {}), **properties})


World.bring = bring


def run_form(expander, x, at):
    """A form of a program: all of it is expanded, and then it runs. A definition that did not run leaves nothing behind, also if the form fails."""
    expander.world.expansion = at.home
    try:
        codes = expander.program(x, at)
        for call in expander.fixed:             # `Otherwise.fixed_calls`
            g = call[3].find(call[2])
            call[1] = g if isinstance(g, Global) and g.home is call[3].base else None
        expander.fixed.clear()
        for code in codes:
            expander.world.execute(code)
    finally:
        at.home.waiting.clear()


PRELUDES = {}


def primitive(world, name):
    """A standard procedure, which asks the program that is running. What it cannot take is the program's error and not the model's."""
    def procedure(*args):
        f = world.current[name]
        try:
            return f(*args)
        except (TypeError, AttributeError, IndexError, ValueError) as e:
            at = e.__traceback__.tb_next
            while at:                       # raised in the procedure's own line below, and not further inside of the model
                if not at.tb_frame.f_code.co_name.startswith('<'):
                    raise
                at = at.tb_next
            raise SchemeError(f'{name} cannot take these arguments')
    return procedure


def prelude(native):
    """The world of the standard names, made once. The procedures that ask the binder table ask that of the program that is running."""
    if native not in PRELUDES:
        world = World()
        home = world.prelude = Namespace('prelude', world)
        for name in [*FORMS, *WORDS]:
            if name not in ('name', 'datum', 'call') and (native or name != 'syntax-rules'):
                home.names[name] = Core(name)
        for name in procedures(world):
            g = home.names[name] = Global(name, home)
            g.value, home.slots[name] = primitive(world, name), g
        world.current = procedures(world)
        path = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'prelude.scm')
        with open(path) as f:
            forms = read(f.read())
        expander = Expander(world)
        for x in forms[native:]:            # the first form is `syntax-rules`
            run_form(expander, Syntax(x, (), home), Place(home))
        world.values = [(g, g.value) for g in home.names.values() if isinstance(g, Global)]
        PRELUDES[native] = world
    for g, value in PRELUDES[native].values:   # an earlier program may have assigned one
        g.value = value
    return PRELUDES[native]


def run_program(text, native=True):
    """Run libraries and a program. -> (what it wrote, None or the error that ended it)"""
    base = prelude(native)
    world = World(base)
    world.prelude, base.current, base.running = base.prelude, procedures(world), world
    home = world.program = Namespace('program', world, base.prelude)
    Running.calls = 0
    try:
        for x in read(text):
            if isinstance(x, Pair) and x.car == 'define-library':
                world.libraries[write(x.cdr.car)] = x.cdr
            else:
                run_form(Expander(world), Syntax(x, (), home), Place(home))
    except (Violation, SchemeError) as e:
        return ''.join(world.out), e
    except Leave:
        return ''.join(world.out), SchemeError('a continuation that has been left is entered again')
    except RecursionError:
        return ''.join(world.out), TooLong('too deep')
    return ''.join(world.out), None


def main(args):
    native = '--procedures' not in args
    for name in args:
        if not name.startswith('--'):
            with open(name) as f:
                out, error = run_program(f.read(), native)
            sys.stdout.write(out)
            if error:
                sys.exit(f'{type(error).__name__}: {error.payload if isinstance(error, SchemeError) else error}')


sys.setrecursionlimit(9000)
if __name__ == '__main__':
    main(sys.argv[1:])
