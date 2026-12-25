"""The tools that attack the kernel of (patina proof), as far as they can be tried without a Scheme.

What they find is not repeated here; scripts/proof/check_kernel.py does that, and needs a release build.
Here is what a change of the kernel can break without anybody noticing: a planted mistake that is not
in the kernel's text any more, and a harmless one that has been changed since somebody read it."""

import importlib.util
import json
import pathlib
import re
import sys
import threading
import unittest

TOOLS = pathlib.Path(__file__).resolve().parents[1] / "proof"


def load(name):
    spec = importlib.util.spec_from_file_location(f"proof_{name}", TOOLS / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


oracle, mutate = load("oracle"), load("mutate")


def changes_of_weaken():
    """{name: [(text, new text), ...]} from the two lists in weaken.scm."""
    text = (TOOLS / "weaken.scm").read_text(encoding="utf-8")
    string = r'"((?:[^"\\]|\\.)*)"'
    plain = lambda s: re.sub(r"\\(.)", lambda m: "\n" if m[1] == "n" else m[1], s)
    pair = re.search(rf"\(define recursor-check\s+'\({string}\s+{string}\)\)", text)
    recursor_check = (plain(pair[1]), plain(pair[2]))
    found = {}
    for part in text.split("(define guards")[1].split("(define (read-text")[0].split("(define mistakes"):
        name = None
        for m in re.finditer(rf";[^\n]*|\(([A-Za-z][\w-]*)\s+(?=\()|\({string}\s+{string}\)|,recursor-check", part):
            if m[1]:
                name = m[1]
                found[name] = []
            elif m[0] == ",recursor-check":
                found[name].append(recursor_check)
            elif not m[0].startswith(";"):
                found[name].append((plain(m[2]), plain(m[3])))
    return found


class ProofTools(unittest.TestCase):
    def test_every_planted_mistake_is_in_the_kernel_once(self):
        kernel, planted = mutate.kernel(), changes_of_weaken()
        self.assertEqual(len(planted), 157)
        for name, changes in planted.items():
            text = kernel
            self.assertTrue(changes, name)
            for old, new in changes:
                self.assertEqual(text.count(old), 1, f"{name}: {old}")
                text = text.replace(old, new)
            self.assertNotEqual(text, kernel, name)

    def test_every_guard_of_the_gallery_can_be_taken_out(self):
        self.assertLessEqual({entry[0] for entry in oracle.listed("paradox.scm", "paradoxes")}, set(changes_of_weaken()))

    def test_what_was_read_is_still_in_the_kernel(self):
        places = {tuple(m.place) for m in mutate.mistakes(mutate.kernel(), True)}
        entries = json.loads((TOOLS / "harmless.json").read_text(encoding="utf-8"))
        listed = [tuple(place) for entry in entries for place in entry["mistakes"]]
        self.assertEqual([place for place in listed if place not in places], [])
        self.assertEqual(len(listed), len(set(listed)))
        self.assertTrue(all(entry["why"] for entry in entries))

    def test_the_second_checker_knows_right_from_wrong(self):
        """Its own verdicts on the suite's declarations, without the kernel."""
        good, bad, paradoxes = oracle.corpora()
        failures, judged = [], []

        def judge():
            checker = oracle.Checker()
            for d in good:
                if checker.judge(d)[0] != "ok":
                    failures.append(d)
                judged.append(d)
            for entry in bad:
                verdicts = [checker.judge(d)[0] for d in entry[1:]]
                if verdicts[-1] == "ok" or set(verdicts[:-1]) - {"ok"}:
                    failures.append(entry)
                judged.append(entry)
            for entry in paradoxes:
                checker = oracle.Checker()
                if all(checker.judge(d)[0] == "ok" for d in entry[2:]):
                    failures.append(entry)
                judged.append(entry)

        limit = sys.getrecursionlimit()
        sys.setrecursionlimit(200000)
        size = threading.stack_size(512 * 1024 * 1024)
        try:
            thread = threading.Thread(target=judge)
            thread.start()
            thread.join()
        finally:
            threading.stack_size(size)
            sys.setrecursionlimit(limit)
        self.assertEqual(failures, [])
        self.assertEqual(len(judged), 178 + 112 + 19)


if __name__ == "__main__":
    unittest.main()
