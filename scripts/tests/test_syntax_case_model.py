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
        for w in self.scan([x.changed(rib)], place, mine):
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
    return file_definition(self, model.Syntax(x.datum, (), x.home) if at.definitions == "top" else x, at, mine, macro)


resolve, address = model.resolve, model.address
scan, file_definition = model.Expander.scan, model.Expander.file_definition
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
    "one start for all steps": ((model.Otherwise, "one_start", True), ["kept"]),
}
SEEDS = range(1, 31)


def answer(text, native=True):
    out, error = model.run_program(text, native)
    return "ERR" if error else compare.normal(out)


class SmallPrograms(unittest.TestCase):
    def test_each_gets_its_answer_in_both_ways(self):
        programs = compare.small_programs()
        self.assertGreaterEqual(len(programs), 190)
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
                self.assertGreater(len([a for a in answers if a not in ("ERR", "TOO LONG")]), .7 * len(answers))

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

    def test_a_seed_makes_one_program(self):
        for kind in generate.KINDS:
            self.assertEqual(generate.program(kind, 7).text(), generate.program(kind, 7).text())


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


if __name__ == "__main__":
    unittest.main()
