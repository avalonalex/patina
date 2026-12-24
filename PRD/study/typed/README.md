# Typed Patina: the prototype

2026-12-24, on `main` at `2df2f26e`. This is the library that [`PRD/typed/TYPED_DESIGN.md`](../../typed/TYPED_DESIGN.md)
explains and [`PRD/TYPED_PRD.md`](../../TYPED_PRD.md) plans to build. This file says what lies where, how to run it,
what came out, and which other designs were tried.

## What is here

| | |
|---|---|
| [`lib/patina/typed.sld`](lib/patina/typed.sld) and [`lib/patina/typed/`](lib/patina/typed/) | the library `(patina typed)`. [Chapter 20](../../typed/TYPED_DESIGN.md#20-how-it-is-built-and-how-it-is-tested) goes through its files |
| [`run-all.sh`](run-all.sh) | runs the programs in `tests/` on every system that is there, and compares what they print with `tests/expected/` |
| [`tests/`](tests/) | the test programs. [`exercises.scm`](tests/exercises.scm) has the answers to the exercises of the course, and [`brute-force.scm`](tests/brute-force.scm) asks every rule about every value of a small world |
| [`gallery.py`](gallery.py), [`gallery.txt`](gallery.txt) | checkers with one rule weakened, each with a program that gets through and fails |
| [`mutants.py`](mutants.py), [`mutants.txt`](mutants.txt) | wrong versions of real libraries |
| [`compared.txt`](compared.txt) | the same small programs for Typed Racket and TypeScript, with what these say to them |
| [`random-programs.py`](random-programs.py) | changes good programs at random, and runs those that are still accepted |
| [`check-document.py`](check-document.py) | runs every example of the course, and looks up its excerpts |

The scripts take `target/release/patina`, or what `PATINA` says. chibi and Gauche are used if they are installed.

```bash
cargo build --release
```

```bash
PRD/study/typed/run-all.sh
```

## What came out

RESULTS

## On code that exists

FOUR

<a id="other-designs"></a>
## Other designs

DESIGNS

## Beside Typed Racket and TypeScript

[Appendix A](../../typed/TYPED_DESIGN.md#a-side-by-side-with-typed-racket-and-typescript) of the course has the table.
The programs are in [`compared.txt`](compared.txt) for the two others, each with what was said to it, and in
[`tests/compared.scm`](tests/compared.scm) for this library, so that this column is checked at every run. How it was
done, on 24 December 2026:

* **Typed Racket**, the nightly version, was asked through Compiler Explorer, which checks a program and does not run it.
  That an accepted program fails follows from what `vector-ref`, `car` and `quotient` do with these arguments.
* **TypeScript 6.0.3** with `strict` was asked in its playground, and the accepted programs were run there: a `TypeError`
  or a `RangeError` each time, and `NaN` for the loop. With `noUncheckedIndexedAccess` it refuses the three programs with
  an index, and also `v[i]` behind `0 <= i && i < v.length`.
* The twelve programs were chosen by the author of this library, so they show where the border was drawn and not who is
  better.
* Typed Racket has a mistake of the kind that this library had too (chapter 17): a condition that came with one value is
  used for another. [A paper of 2026](https://arxiv.org/abs/2609.16299) describes it, and the program at the end of the
  first part of `compared.txt` was accepted by version 8.6 and by the nightly version.
