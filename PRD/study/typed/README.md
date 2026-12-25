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

Before the plan was written, three more designs were made for the same task, by language models that did not see this
one. Each had to be a library in plain Scheme, to run on the four systems, and to show what it says to the same 16
programs that are right and 20 that are wrong. The ideas:

* **Contracts first.** A type is a test that Scheme can run, such as `natural?`. A procedure with a contract gets a door
  that tests what goes in and what comes out. Then a checker runs the procedure once on unknown values. Where it finds a
  proof, the tests are taken away, and where it finds none, they stay.
* **Kernel first.** The program is translated into a term of the kernel of `(patina proof)`, with a proof of every
  condition in it. The kernel checks the term. Then all proofs are crossed out again, and what is left must be the
  program as it was written.
* **Running on descriptions.** The checker is an evaluator, and where an evaluator has values it has descriptions, such
  as "an integer above 0". So it finds nearly all types by itself. It has a third answer: *that is not certain*.
* **This one** goes through the text with a list of facts, and asks of each need whether it follows from them.

| | contracts first | kernel first | on descriptions | this one |
|---|---|---|---|---|
| in doubt | the test stays, and the program runs | it is refused | it is refused, or *not certain* | it is refused |
| the 16 that are right: accepted | 16, with 36 lines added | 16, with 35 | 16, with 5 | 16, with 6 |
| the 20 that are wrong: refused | 20 | 19 | 20 | 18 without a line, 19 with |
| lines of code | 3,700 | 2,800 long ones | 4,200 | 6,500 |
| of these have to be right | 2,900 | 1,700, and the kernel | 3,500 | nearly all |
| loading, on Patina's virtual machine | 0.3 s | 0.7 to 1 s | 0.3 s | 0.3 s |

Each of them has something that the others do not have. The one with contracts says which call goes wrong:
`(average '()) keeps the contract, and fails`. The one with the kernel proves laws about procedures that are typed
Scheme, by an induction that it finds itself, and twelve mistakes that had been put into its search did no harm. The one
with descriptions needs hardly any lines, and its idea fits into a program of 56 lines. For real Scheme it needed 75
times as many.

**The comparison.** Then three others got all four, with neutral names and the same tasks for each: ten small programs
to write, ordinary programs, wrong ones, and attacks. Each had a question of its own.

| who asked | what is best for it | and then |
|---|---|---|
| a teacher: what can one learn from it, and can one read it? | on descriptions | contracts, kernel, this one |
| a user: what is it like to write programs with it? | this one | contracts, on descriptions, kernel |
| somebody who wants to break it: what does it promise, and does it keep that? | this one | kernel, on descriptions, contracts |

The teacher put this one last because of its size: twice as much to read as the smallest, and no small model of it. The
second point is not quite fair. The description that the judges got did not say that the course begins with a checker of
forty lines, and that was a mistake of whoever wrote the description. The first point is right, and so it is now the
first decision in the [plan](../../TYPED_PRD.md#d0). The user put it first. It reads files as they are, it needed one
line for a program of 54 lines, found all twelve mistakes that were put into that, and said where they were.

The one who wanted to break them put it first as well, just before the kernel. 440 programs written by hand and 11,500
made at random broke none of its rules. They found four lines in the table of types that knew too little of `+nan.0`, of
an inexact zero, or of bytes that are no text, each on one or two of the systems. And they found two gaps at the border:
plain code hands over one vector twice, under two types, or it defines a name again on which typed code relies. (What
could be repaired is repaired, and the rest stands in [chapter
17](../../typed/TYPED_DESIGN.md#17-how-a-checker-goes-wrong).) What was held against this design: nearly everything in
it has to be believed. In the one with the kernel, three rules were taken out of the search, and no wrong program got
through. That is so in no other. And of five wrong lines that were planted in the table of types, the tests here noticed
one. Now `brute-force.scm` asks each line without the checker, too, and they notice all five.

**What was taken over.** Products of unknowns, such as the index in a matrix: all three others could follow them, and
this one could not. Small numbers in its examples. It proposes the type line that a record's constructor needs. And
chapter 14 has the thought behind the design with the kernel: *a condition is one more argument, and the reason for it
is what is handed over*.

**What is left for later** stands in the [plan](../../TYPED_PRD.md#stages): a test that stays where the checker sees
nothing (C1), a call that really fails in place of numbers with which it would (F1), proposals for all type lines (W1),
laws about typed procedures (M1), and reasons that the kernel checks (K1).

## Beside Typed Racket and TypeScript

[Appendix A](../../typed/TYPED_DESIGN.md#a-side-by-side-with-typed-racket-and-typescript) of the course has the table.
The programs are in [`compared.txt`](compared.txt) for the two others, each with what was said to it, and in
[`tests/compared.scm`](tests/compared.scm) for this library, so that this column is checked at every run. How it was
done, on 24 December 2026:

* **Typed Racket**, the nightly version, was asked through Compiler Explorer, which checks a program and does not run
  it. That an accepted program fails follows from what `vector-ref`, `car` and `quotient` do with these arguments.
* **TypeScript 6.0.3** with `strict` was asked in its playground, and the accepted programs were run there: a
  `TypeError` or a `RangeError` each time, and `NaN` for the loop. With `noUncheckedIndexedAccess` it refuses the three
  programs with an index, and also `v[i]` behind `0 <= i && i < v.length`.
* The twelve programs were chosen by the author of this library, so they show where the border was drawn and not who is
  better.
* Typed Racket has a mistake of the kind that this library had too (chapter 17): a condition that came with one value is
  used for another. [A paper of 2026](https://arxiv.org/abs/2609.16299) describes it, and the program at the end of the
  first part of `compared.txt` was accepted by version 8.6 and by the nightly version.
