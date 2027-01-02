"""The model of the expander that PRD/macro/SYNTAX_CASE_DESIGN.md plans (#1620), as far as it can be tried without another Scheme.

Comparing it with Chez, chibi, Gauche and Patina is the work of scripts/syntax_case/compare.py. Here every small program gets
the answer that is written beside it, the two ways to run `syntax-rules` agree on random programs, and rules that are wrong on
purpose are noticed: by a small program, and by random programs of the kinds that are meant to meet them."""

import pathlib
import sys
import unittest
from unittest import mock

TOOLS = pathlib.Path(__file__).resolve().parents[1] / "syntax_case"
sys.path.insert(0, str(TOOLS))
import compare    # noqa: E402
import generate   # noqa: E402
import model      # noqa: E402
import objects    # noqa: E402
import walk       # noqa: E402

sys.path.remove(str(TOOLS))


# ---- Wrong rules. Each answers a list of patches.

def fewer_marks(world, x):
    """Racket's way: a binder whose marks are some of the reference's is good enough."""
    for scope, name, marks in model.places(x):
        found = [(len(m), b) for (s, n, m), b in world.binders.items() if s is scope and n == name and set(m) <= set(marks)]
        if found:
            return max(found, key=lambda f: f[0])[1]
    return resolve(world, x)


def no_marks(world, x):
    """No hygiene: the innermost binder of the name."""
    for scope, name, _ in model.places(x):
        for (s, n, _), b in world.binders.items():
            if s is scope and n == name:
                return b
    return resolve(world, x)


def one_mark(scopes, change):
    """One mark for the start and the end of a step, which comes off when it is put on twice."""
    out = list(scopes)
    for s in change:
        s = s.start or s
        if s in out and s.kind == "start":
            out.remove(s)
        elif s not in out:
            out.append(s)
    return tuple(sorted(out, key=model.NUMBER))


class ProgramFirst(model.Namespace):
    """A name that a library's macro wrote means what the program means by it, if the program defines it."""
    def __init__(self, name, *rest, **more):
        super().__init__(name, *rest, **more)
        if name == "program":
            ProgramFirst.program = self

    def find(self, name):
        return self.library and ProgramFirst.program.names.get(name) or super().find(name)


def form_by_form(self, forms, at):
    """A body whose forms are expanded before the definitions below them are known."""
    rib, place, waiting, code = model.Scope("rib"), at.but(definitions="body"), [], []
    mine = set()
    for x in forms:
        for w in self.scan([model.changed(x, rib)], place, mine):
            waiting.append(w)
            code.append(self.finish(*w))
    for w in waiting:
        if w[0]:
            w[0].open = False
    return ("body", [w[0] for w in waiting if w[0]], code + [model.NOTHING] * (not waiting or bool(waiting[-1][0])))


def library_form_by_form(self, forms, at, mine=None):
    """A library as chibi, Gauche and today's Patina take it: a form is expanded and run before the next one is looked at."""
    if at.home.library and at.definitions == "top" and len(forms) > 1:
        return (w for x in forms for w in scan(self, [x], at))
    return scan(self, forms, at, mine)


def public(self, x, at, mine, macro=None):
    """A definition at top level is filed under its bare name, also when a macro introduced it."""
    return file_definition(self, x if at.definitions == "body" else model.Syntax(x.datum, (), x.home), at, mine, macro)


def again_and_again(self, x, at, mine, macro=None):
    """A body may define a name twice."""
    return file_definition(self, x, at, set() if at.definitions == "body" else mine, macro)


def at_once(self, x, at, mine, macro=None):
    """A definition at top level takes effect when it is expanded, whether it runs or not."""
    made = file_definition(self, x, at, mine, macro)
    if isinstance(made, model.Definition):
        made.variable.home.names[made.variable.name] = made.variable
    return made


def run_each(expander, x, at):
    """The parts of a program's `begin` run one by one, each before the next is expanded."""
    d = model.unwrap(x)
    if isinstance(d, model.Pair) and model.is_core(expander.world, d.car, "begin"):
        for y in model.parts(x)[1:]:
            run_each(expander, y, at)
    else:
        run_form(expander, x, at)


class OnceForAll(model.Namespace):
    """The properties belong to the name, and a definition leaves them as they are."""
    def define(self, definition):
        definition.properties = {**self.properties.get(definition.variable.name, {}), **definition.properties}
        super().define(definition)


def in_parts(self, x, at):
    """In an expression the parts of a `begin` are expanded one by one."""
    what, y = self.head(x, at)
    return self.begin(y, at) if what == "begin" else expression(self, y, at)


class Open(model.Namespace):
    """A library whose transformers may use its own variables."""
    def __init__(self, *args, **more):
        super().__init__(*args, **more)
        self.expanding = False


def never_loose(self, **changes):
    """An expression at the top level of a program takes no definition."""
    return but(self, **{k: "body" if v == "loose" else v for k, v in changes.items()})


def one_side_will_do(world, a, b):
    """A literal that is bound in one of the two places matches by its spelling."""
    return free_equal(world, a, b) or a.datum == b.datum and (model.resolve(world, a) is None) != (model.resolve(world, b) is None)


def dots_by_spelling(world, x, *names):
    return "..." in names and model.is_id(x) and model.unwrap(x).datum == "..." or is_core(world, x, *names)


def chosen_by_spelling(self, x):
    return model.is_id(x) and model.unwrap(x).datum == self.chosen.datum if self.chosen else is_dots(self, x)


def wraps_all(self, x):
    return x.changed(*self.pending) if isinstance(x, model.Syntax) else model.Syntax(x, self.scopes, self.home, self.pending)


def keywords_too(code):
    g = model.variable_of(code)
    return g if isinstance(g, model.Macro) else value_of(code)


expression, value_of = model.Expander.expression, model.value_of
resolve, address, run_form, is_core, free_equal = model.resolve, model.address, model.run_form, model.is_core, model.free_equal
is_dots, but = model.Dots.__call__, model.Place.but
scan, file_definition, library = model.Expander.scan, model.Expander.file_definition, model.Expander.library
WRONG = {
    # name: (what is put in the place of what, the kinds of random programs that notice it)
    "a binder with fewer marks will do": ((model, "resolve", fewer_marks), ["procedures"]),
    "marks do not count": ((model, "resolve", no_marks), ["rules", "library"]),
    "one mark for start and end": ((model, "put", one_mark), []),
    "a splicing form keeps its definitions": ((model, "address", lambda x, definition=False: address(x)), ["splicing"]),
    "the program's names for a library's": ((model, "Namespace", ProgramFirst), ["library"]),
    "a body form by form": ((model.Expander, "body", form_by_form), ["bodies"]),
    "a library form by form": ((model.Expander, "scan", library_form_by_form), ["libraries"]),
    "introduced definitions are public": ((model.Expander, "file_definition", public), ["define", "libraries"]),
    "literals are compared by name": ((model, "free_equal", lambda world, a, b: a.datum == b.datum), ["rules"]),
    "a literal bound in one place matches": ((model, "free_equal", one_side_will_do), ["literals"]),
    "a body takes the last of two definitions": ((model.Expander, "file_definition", again_and_again), ["once"]),
    "one start for all steps": ((model.Otherwise, "one_start", True), ["kept"]),
    "the parts of a form in Chez's order": ((model.Otherwise, "other_order", True), ["kept"]),
    "a program's `begin` is taken whole": ((model.Otherwise, "whole_forms", True), ["again"]),
    "a reference keeps to its binding": ((model.Otherwise, "old_imports", True), ["again"]),
    "a keyword is a value": ((model, "value_of", keywords_too), ["again"]),
    "a definition takes effect when it is expanded": ((model.Expander, "file_definition", at_once), ["again"]),
    "no definition in an expression": ((model.Place, "but", never_loose), ["again"]),
    "a program's `begin` runs part by part": ((model, "run_form", run_each), []),
    "a library is expanded before it runs": ((model.Expander, "library", lambda self, forms, at: list(library(self, forms, at))), []),
    "a library's transformers use its variables": ((model, "Namespace", Open), []),
    "an ellipsis by its spelling": ((model, "is_core", dots_by_spelling), ["dots"]),
    "a chosen ellipsis by its spelling": ((model.Dots, "__call__", chosen_by_spelling), ["dots"]),
    "what runs knows what has not run": ((model.World, "execute", lambda self, code: model.run(code)), []),
    "a definition keeps the properties of its name": ((model, "Namespace", OnceForAll), []),
    "a `begin` in an expression goes part by part": ((model.Expander, "expression", in_parts), ["again"]),
    "numbers and () are wrapped": ((model.Syntax, "part", wraps_all), []),
}
SEEDS = range(1, 31)
# The kinds that have errors on purpose, and how many programs answer at least.
ERRORS = {"once": .5}


def answer(text, native=True):
    out, error = model.run_program(text, native)
    return "ERR" if error else compare.normal(out)


class SmallPrograms(unittest.TestCase):
    def test_each_gets_its_answer_in_both_ways(self):
        programs = compare.small_programs()
        self.assertGreaterEqual(len(programs), 230)
        self.assertEqual(len({name for name, _, _ in programs}), len(programs), "two programs of one name")
        for name, fields, text in programs:
            with self.subTest(name):
                self.assertEqual(compare.ask_model(text)[0], fields.get("model", fields["want"]))


class RandomPrograms(unittest.TestCase):
    def test_both_ways_agree_and_most_programs_answer(self):
        for kind in generate.KINDS:
            with self.subTest(kind):
                answers = [compare.ask_model(generate.program(kind, seed).text())[0] for seed in SEEDS]
                self.assertNotIn("MODES DIFFER", answers)
                self.assertGreater(len([a for a in answers if a not in ("ERR", "TOO LONG")]), ERRORS.get(kind, .7) * len(answers))

    def test_a_program_that_never_ends_is_given_up(self):
        for text in ("(define (f) (f) (f)) (f)",
                     "(define (f n) (if (= n 0) 0 (begin (f (- n 1)) (f (- n 1))))) (f 40)",
                     "(define-syntax m (syntax-rules () ((_ x) (begin (m x) (m x))))) (m 1)"):
            with self.subTest(text):
                self.assertEqual(compare.ask_model("(import (scheme base))" + text)[0], "TOO LONG")

    def test_a_faulty_program_is_an_error(self):
        for text in ("(if)", "(car)", "(vector-ref (vector 1) 5)", "(string-append 1)", "(define k #f) (call/cc (lambda (c) (set! k c))) (k 1)"):
            with self.subTest(text):
                self.assertEqual(compare.ask_model("(import (scheme base))" + text)[0], "ERR")

    def test_a_form_that_fails_leaves_the_old_meaning(self):
        """Also for what comes after it, as in a REPL. A program ends with its first error."""
        for form in ("(begin (car 5) (define k 1))", "(define k (car 5))", "(if #t (begin (car 5) (define k 1)))", "(begin (define k 1) (lambda))"):
            with self.subTest(form):
                world = model.World(model.prelude(True))
                world.prelude, world.base.current, world.base.running = world.base.prelude, model.procedures(world), world
                home = world.program = model.Namespace("program", world, world.base.prelude)
                results = []
                for x in model.read(f"(define-syntax k (syntax-rules () ((_) 'old))) {form} (write (k))"):
                    try:
                        model.run_form(model.Expander(world), model.Syntax(x, (), home), model.Place(home))
                        results.append("ran")
                    except (model.Violation, model.SchemeError):
                        results.append("failed")
                self.assertEqual((results, "".join(world.out)), (["ran", "failed", "ran"], "old"))

    def test_a_seed_makes_one_program(self):
        for kind in generate.KINDS:
            self.assertEqual(generate.program(kind, 7).text(), generate.program(kind, 7).text())


class Objects(unittest.TestCase):
    """The random sequences that patina-core's syntax objects are compared on (#1640)."""
    def test_the_file_in_the_crate_has_the_models_answers(self):
        lines = (TOOLS.parents[1] / "crates/patina-core/src/heap/cx/syntax/sequences.txt").read_text().splitlines()
        self.assertEqual(list(objects.check(lines)), [])
        self.assertGreater(lines.count("sequence"), 20)
        wrong = [line for line in lines if line.startswith("means ") and line.endswith("nothing")]
        at = lines.index(wrong[0])
        self.assertEqual(len(list(objects.check(lines[:at] + [wrong[0] + "!"]))), 1)

    def test_a_seed_makes_one_sequence(self):
        self.assertEqual(objects.Writer("1 7").write(90), objects.Writer("1 7").write(90))


class WrongRules(unittest.TestCase):
    def notices(self, patch, texts):
        """Which of the programs get another answer, one after the other."""
        for i, text in enumerate(texts):
            right = answer(text)
            with mock.patch.object(*patch):
                if answer(text) != right:
                    yield i

    def test_small_programs_notice_each(self):
        texts = [text for _, _, text in compare.small_programs()]
        for name, (patch, _) in WRONG.items():
            with self.subTest(name):
                self.assertIsNotNone(next(self.notices(patch, texts), None))

    def test_random_programs_notice_them(self):
        for name, (patch, kinds) in WRONG.items():
            for kind in kinds:
                with self.subTest(name, kind=kind):
                    self.assertIsNotNone(next(self.notices(patch, (generate.program(kind, seed).text() for seed in range(1, 400))), None))


class WalkDifferences(unittest.TestCase):
    """walk.py holds Patina's tests with the new expander to a list, from both sides."""

    def test_the_list_is_read(self):
        text = "# A note.\n\nA reason.\n  rust a/b\n  file c/d 3\n"
        self.assertEqual(walk.expected(text), {("rust", "a/b"): [], ("file", "c/d"): ["3"]})
        for wrong in ("  rust a/b\n", "A reason.\n  test a/b\n", "A reason.\n  rust a/b\n  rust a/b\n"):
            with self.assertRaises(ValueError):
                walk.expected(wrong)
        found = walk.expected(pathlib.Path(walk.LIST).read_text())
        self.assertTrue(all(rest[0].isdigit() for (kind, _), rest in found.items() if kind == "file"))

    def test_both_sides_are_held(self):
        self.assertEqual(walk.verdict({"a": None, "b": 3}, {"a": "failed", "b": 3}), [])
        self.assertEqual(len(walk.verdict({"a": None}, {})), 1)
        self.assertEqual(len(walk.verdict({}, {"a": "failed"})), 1)
        self.assertEqual(len(walk.verdict({"b": 3}, {"b": 4})), 1)

    def log(self, *units):
        """A log of PATINA_CODE_LOG with these units, each of them one or more procedures of several lines."""
        lines = ["RUN 1"]
        for unit in units:
            lines.append("UNIT")
            for number, (head, *code) in enumerate(unit):
                lines += ["CODE %d %s" % (number, head), *("  " + line for line in code)]
        return lines

    def differences(self, today, new):
        (one,), (two,) = walk.definitions(today), walk.definitions(new)
        return walk.code_differences(one, two)

    def test_code_is_compared_by_what_it_does(self):
        def defines(name, cell, register, calls, callee="car"):
            return [("\"\" Fixed(0) regs=3", "MakeClosure  r%d ← closure(k0, []) CODE 1" % register,
                     "Define       globals[%s<%s>] ← r%d" % (name, cell, register), "Return       r0"),
                    ("\"\" Fixed(1) regs=3", "LoadGlobal   r1 ← globals[%s<%s>]" % (callee, calls), "TailCall     r1(r0)")]

        today = self.log(defines("f", "a1", 1, "c1"), defines("g", "a2", 1, "c1"))
        # Other addresses and another register, and a definition that a macro introduced, with a made-up name.
        self.assertEqual(self.differences(today, self.log(defines("f", "b1", 2, "d1"), defines("g", "b2", 1, "d1"))), [])
        self.assertEqual(self.differences(self.log(defines("h.7 #12", "a1", 1, "c1")), self.log(defines("h #3", "b1", 1, "d1"))), [])
        # One name for two bindings, two names for one, another name, other code, and a definition too few.
        for other in (self.log(defines("f", "b1", 1, "d1"), defines("g", "b2", 1, "d2")),
                      self.log(defines("f", "b1", 1, "d1"), defines("g", "b1", 1, "d1")),
                      self.log(defines("f", "b1", 1, "d1"), defines("g", "b2", 1, "d1", callee="cdr")),
                      self.log(defines("f", "b1", 1, "d1"), [*defines("g", "b2", 1, "d1")[:1], ("\"\" Fixed(1) regs=1", "Return       r0")]),
                      self.log(defines("f", "b1", 1, "d1"))):
            self.assertTrue(self.differences(today, other))

    def test_code_that_differs_is_counted_by_definitions(self):
        def defines(name, value):
            return [("\"\" Fixed(0) regs=1", "LoadImm      r0 ← TaggedValue::fixnum(%d)" % value, "Define       globals[%s<%s>] ← r0" % (name, name), "Return       r0")]

        one, two = (self.log(*(defines(name, value) for name in "abc")) for value in (1, 2))
        self.assertEqual(sum(number for number, _ in self.differences(one, two)), 3)

    def test_bound_and_unbound_names_differ(self):
        def reads(*bindings):
            return self.log(*[[("\"\" Fixed(0) regs=1", "LoadGlobal   r0 ← globals[f<%s>]" % binding, "Return       r0")] for binding in bindings])

        for one, two in (("a1", "!b1"), ("?a1", "b1"), ("byname", "b1"), ("a1", "byname")):
            self.assertTrue(self.differences(reads(one), reads(two)), (one, two))
        for one, two in (("a1", "b1"), ("!a1", "?b1"), ("byname", "byname")):
            self.assertEqual(self.differences(reads(one), reads(two)), [], (one, two))

    def test_what_was_one_constant_stays_one(self):
        def reads(*constants):
            return self.log(*[[("\"\" Fixed(0) regs=1", "LoadConst    r0 ← const[0] \"(1 2)\"@%s" % constant, "Return       r0")] for constant in constants])

        self.assertEqual(self.differences(reads("a1", "a2"), reads("b1", "b1")), [])
        self.assertTrue(self.differences(reads("a1", "a1"), reads("b1", "b2")))

    def test_a_name_gets_its_cell_later(self):
        reads = [("\"\" Fixed(0) regs=1", "LoadGlobal   r0 ← globals[f<?e1>]", "Return       r0")]
        late = [*self.log(reads), "BINDS e1 a1", *self.log([("\"\" Fixed(0) regs=1", "LoadGlobal   r0 ← globals[f<a1>]", "Return       r0")])[1:]]
        early = self.log(*[[("\"\" Fixed(0) regs=1", "LoadGlobal   r0 ← globals[f<b1>]", "Return       r0")]] * 2)
        self.assertEqual(self.differences(late, early), [])
        self.assertTrue(self.differences([line for line in late if not line.startswith("BINDS")], early))


if __name__ == "__main__":
    unittest.main()
