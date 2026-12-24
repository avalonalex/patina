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

COMPARED
