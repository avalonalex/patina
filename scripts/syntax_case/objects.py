"""Random sequences of what the expander does with syntax objects and binders,
each with the answer of the model beside it (#1640).

    python3 scripts/syntax_case/objects.py COUNT [SEED] > FILE
    PATINA_SYNTAX_SEQUENCES=FILE cargo test -p patina-core --lib syntax_sequences

The second command gives the same lines to the syntax objects of patina-core and
compares. Without the variable it takes the file of a few sequences that is
committed beside that test, which was made by

    python3 scripts/syntax_case/objects.py 24 1 > crates/patina-core/src/heap/cx/syntax/sequences.txt

A line is a request, ` => `, and the answer. Objects, scopes and homes are
numbered in the order they are made, from 0 in each sequence.

    sequence                new tables
    home NAME...            a namespace that defines each NAME, or for NAME=H.N has N of home H under that name
    scope KIND [START]      a rib, splice, start or lone end, or the end of scope START
    wrap HOME DATUM         an object without scopes. HOME is a number, `-` for nowhere, or `bare`
    as OBJECT DATUM         an object with the scopes and the home of OBJECT, and no change to come: `datum->syntax`
    put OBJECT SCOPE        the object with a scope on it
    part OBJECT INDEX       the car or the cdr of a pair, or an element of a vector
    file OBJECT WHERE N [O] a binder for the number N, which holds the object O. WHERE is `binding` or `definition`
    means OBJECT            `binder N`, `home H.NAME` or `nothing`
    bound OBJECT OBJECT     bound-identifier=?
    free OBJECT OBJECT      free-identifier=?
    drop OBJECT             nothing keeps it any more but what holds it
    collect                 a collection, and how many binders are left

An object in a datum is `#N`, and `@NAME` is a name as the reader makes it. An
object is shown as its datum, its scopes, its pending change, and its home."""

import random
import sys

import model
from model import Bare, Pair, Syntax

NAMES = "abc"


class Binding:
    """What a binder is filed for: a number, and an object that it keeps alive."""
    def __init__(self, number, held):
        self.number, self.held = number, held


class Sequence:
    """One sequence's objects, and the model's answers about them."""
    def __init__(self):
        self.world = model.World()
        self.homes, self.scopes, self.objects = [], [], []

    def read(self, text):
        """A datum: names, numbers, objects, lists with a dotted tail, and vectors."""
        tokens = text.replace("(", " ( ").replace(")", " ) ").split()
        datum = self.datum(tokens)
        assert not tokens, text
        return datum

    def datum(self, tokens):
        token = tokens.pop(0)
        if token == "#" and tokens[0] == "(":
            return self.elements(tokens)[0]
        if token == "(":
            tokens.insert(0, token)
            out, tail = self.elements(tokens)
            for x in reversed(out):
                tail = Pair(x, tail)
            return tail
        if token[0] == "#":
            return self.objects[int(token[1:])]
        return token.lstrip("@") if token[-1].isalpha() else int(token)

    def elements(self, tokens):
        assert tokens.pop(0) == "("
        out, tail = [], model.NIL
        while tokens[0] != ")":
            if tokens[0] == ".":
                tokens.pop(0)
                tail = self.datum(tokens)
            else:
                out.append(self.datum(tokens))
        tokens.pop(0)
        return out, tail

    def show(self, x):
        if not isinstance(x, Syntax):
            return "()" if x is model.NIL else str(x)
        d = x.datum
        what = "pair" if isinstance(d, Pair) else f"vector {len(d)}" if isinstance(d, list) else d
        home = "bare" if x.home is Bare else self.homes.index(x.home) if x.home else "-"
        return f"{what} {self.numbers(x.scopes)} {self.numbers(x.pending)} {home}"

    def numbers(self, scopes):
        return "{" + " ".join(str(self.scopes.index(s)) for s in scopes) + "}"

    def made(self, x):
        # An object around an object is the inner one, with the change.
        while isinstance(x, Syntax) and isinstance(x.datum, Syntax):
            x = x.part(x.datum)
        if isinstance(x, Syntax) and not isinstance(x.datum, (str, Pair, list)):
            x = x.datum         # nothing wraps a number
        self.objects.append(x)
        return self.show(x)

    def answer(self, request):
        word, *rest = request.split(" ", 2 if request.startswith(("wrap", "as")) else -1)
        return getattr(self, "do_" + word)(*rest) or ""

    def do_home(self, *names):
        home = model.Namespace(str(len(self.homes)), self.world)
        for word in names:
            name, _, other = word.partition("=")
            h, _, n = other.partition(".")
            home.names[name] = self.homes[int(h)].names[n] if other else model.Global(name, home)
        self.homes.append(home)

    def do_scope(self, kind, start=None):
        self.scopes.append(model.Scope("end" if kind == "lone" else kind, start and self.scopes[int(start)]))

    def do_wrap(self, home, datum):
        home = Bare if home == "bare" else None if home == "-" else self.homes[int(home)]
        return self.made(Syntax(self.read(datum), (), home))

    def do_as(self, x, datum):
        like = self.objects[int(x)]
        return self.made(Syntax(self.read(datum), like.scopes, like.home))

    def do_put(self, x, scope):
        return self.made(model.changed(self.objects[int(x)], self.scopes[int(scope)]))

    def do_part(self, x, index):
        d = model.unwrap(self.objects[int(x)])
        return self.made((d.car, d.cdr)[int(index)] if isinstance(d, Pair) else d[int(index)])

    def name_of(self, x):
        return model.need_id(self.objects[int(x)])

    def do_file(self, x, where, number, held=None):
        place = model.address(self.name_of(x), where == "definition")
        if not place:
            return "namespace"
        old = self.world.binders.get(place)
        self.world.file(place, Binding(int(number), held and self.objects[int(held)]))
        return f"over {old.number}" if old else "new"

    def do_means(self, x):
        found = model.resolve(self.world, self.name_of(x))
        if isinstance(found, model.Global):
            return f"home {found.home.name}.{found.name}"
        return f"binder {found.number}" if found else "nothing"

    def do_bound(self, x, y):
        return "yes" if model.bound_equal(self.name_of(x), self.name_of(y)) else "no"

    def do_free(self, x, y):
        return "yes" if model.free_equal(self.world, self.name_of(x), self.name_of(y)) else "no"

    def do_drop(self, x):
        self.objects[int(x)] = None

    def do_collect(self):
        carried = self.carried()
        self.world.binders = {place: b for place, b in self.world.binders.items() if place[0] in carried}
        return str(len(self.world.binders))

    def carried(self):
        """The scopes that something live carries. What a binder holds lives if its scope is one of them."""
        carried, seen, todo = set(), set(), [x for x in self.objects if x is not None]
        while todo:
            while todo:
                x = todo.pop()
                if isinstance(x, (Syntax, Pair, list)) and id(x) not in seen:
                    seen.add(id(x))
                    if isinstance(x, Syntax):
                        carried.update(x.scopes, x.pending)
                        todo.append(x.datum)
                    else:
                        todo += x if isinstance(x, list) else (x.car, x.cdr)
            todo = [b.held for (scope, _, _), b in self.world.binders.items() if scope in carried and id(b.held) not in seen and b.held]
        return carried


class Writer(Sequence):
    """Makes requests up."""
    def __init__(self, seed):
        super().__init__()
        self.random, self.lines, self.numbers_used = random.Random(seed), ["sequence"], 0
        self.usable = []        # scopes that may be put on something: after a collection, those that something carries
        self.strict = self.random.random() < .7     # a start goes on before its end is made, as in an expansion
        self.ended = set()

    def ask(self, request):
        answer = self.answer(request)
        self.lines.append(f"{request} => {answer}" if answer else request)
        return answer

    def object(self, test=lambda x: isinstance(x, Syntax)):
        found = [i for i, x in enumerate(self.objects) if x is not None and test(x)]
        # The newest are the likeliest, so that one thing goes through many changes.
        return self.random.choice(found[-6:] if self.random.random() < .6 else found) if found else None

    def name(self):
        return self.object(lambda x: isinstance(x, Syntax) and isinstance(x.datum, str) and x.home is not Bare)

    def scope(self, kind):
        self.ask(f"scope {kind}")
        self.usable.append(len(self.scopes) - 1)
        if kind.startswith("end"):
            self.ended.add(self.scopes[-1].start)
        return len(self.scopes) - 1

    def make_datum(self, depth=0):
        r, objects = self.random, [i for i, x in enumerate(self.objects) if isinstance(x, Syntax)]
        kind = r.random()
        if objects and kind < .35:
            return f"#{r.choice(objects[-8:])}"
        if kind < .6 or depth > 2:
            return r.choice(["", "", "@"]) + r.choice(NAMES)
        if kind < .68:
            return str(r.randrange(9))
        parts = " ".join(self.make_datum(depth + 1) for _ in range(r.randrange(4)))
        if kind < .78:
            return f"#({parts})"
        return f"({parts} . {self.make_datum(depth + 1)})" if parts and kind < .84 else f"({parts})"

    def wrap(self, home=None):
        home = home or self.random.choice(["0", "1", "1", "2", "-", "bare"])
        self.ask(f"wrap {home} {self.make_datum()}")
        return len(self.objects) - 1

    def wrap_as(self, like=None):
        like = self.object() if like is None else like
        if like is not None:
            self.ask(f"as {like} {self.make_datum()}")
            return len(self.objects) - 1

    def put(self, x, scope):
        self.ask(f"put {x} {scope}")
        return len(self.objects) - 1

    def open(self, x):
        """All parts of an object, and now and then their parts."""
        d = self.objects[x].datum if isinstance(self.objects[x], Syntax) else None
        if not isinstance(d, (Pair, list)):
            return [x]
        out = []
        for i in range(2 if isinstance(d, Pair) else len(d)):
            self.ask(f"part {x} {i}")
            part = len(self.objects) - 1
            deeper = isinstance(self.objects[part], Syntax) and self.random.random() < .7
            out += self.open(part) if deeper else [part]
        return out

    def file(self):
        x = self.name()
        if x is None:
            return
        self.numbers_used += 1
        held = self.object() if self.random.random() < .5 else None
        where = self.random.choice(["binding", "definition"])
        self.ask(f"file {x} {where} {self.numbers_used}" + (f" {held}" if held is not None else ""))

    def questions(self):
        x, y = self.name(), self.name()
        if x is not None:
            self.ask(f"means {x}")
            self.ask(f"bound {x} {y}")
            self.ask(f"free {x} {y}")

    def step(self):
        """A use of a macro: a start on it, its parts in something new, and the end on that. Then often a rib on a part, and a binder."""
        x = self.object()
        if x is None:
            return
        start = self.scope("start")
        used = self.put(x, start)
        self.open(used)
        kind = self.random.random()
        if kind < .5:
            self.wrap(self.random.choice("12"))
        elif kind < .8:
            self.wrap_as(used)
        # What a transformer returned, or a template with the macro's own scopes.
        result = self.wrap_as() if self.random.random() < .5 else self.wrap("bare")
        result = self.put(result, self.scope(f"end {start}"))
        if self.random.random() < .7:
            result = self.put(result, self.scope(self.random.choice(["rib", "rib", "splice"])))
        self.open(result)
        self.file()

    def change(self):
        x, kind = self.object(), self.random.random()
        if x is None:
            return
        starts = [i for i in range(len(self.scopes)) if self.scopes[i].kind == "start" and self.scopes[i] not in self.ended]
        if kind < .4:
            old = [i for i in self.usable if not (self.strict and self.scopes[i] in self.ended)]
            self.put(x, self.random.choice(old) if old else self.scope("rib"))
        elif kind < .6 and starts:
            self.put(x, self.scope(f"end {self.random.choice(starts)}"))
        else:
            self.put(x, self.scope(self.random.choice(["rib", "rib", "splice", "start", "lone"])))

    def collect(self):
        for i, x in enumerate(self.objects):
            if x is not None and self.random.random() < .5:
                self.ask(f"drop {i}")
        self.ask("collect")
        carried = self.carried()
        self.usable = [i for i in self.usable if self.scopes[i] in carried]

    def write(self, length):
        self.ask("home a b")
        self.ask("home a b=0.a c")
        self.ask("home b=1.b c=1.c")
        doing = [(self.wrap, 3), (self.wrap_as, 2), (self.change, 5), (self.step, 3), (self.file, 4), (self.questions, 5), (self.collect, 1),
                 (lambda: self.open(self.object() or 0), 2)]
        self.wrap("1")
        while len(self.lines) < length:
            self.random.choices([f for f, _ in doing], [n for _, n in doing])[0]()
        for i, x in enumerate(self.objects):
            if x is not None and isinstance(x, Syntax) and isinstance(x.datum, str) and x.home is not Bare:
                self.ask(f"means {i}")
        self.collect()
        return self.lines


def check(lines):
    """The lines of a file whose answer is not the model's, with what the model says."""
    sequence = None
    for line in lines:
        request, _, answer = line.rstrip("\n").partition(" => ")
        if request == "sequence":
            sequence = Sequence()
        elif sequence.answer(request) != answer:
            yield line, sequence.answer(request)


def main(count, seed=1):
    for n in range(int(count)):
        print("\n".join(Writer(f"{seed} {n}").write(random.Random(n).randrange(20, 160))))


if __name__ == "__main__":
    main(*sys.argv[1:])
