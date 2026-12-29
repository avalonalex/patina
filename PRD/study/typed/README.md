# Typed Patina: the first version, and three other designs

2026-12-24 to 2026-12-25, on `main` at `5c51ed36`. Before `(patina typed)` was built in `lib/`, there was a prototype
that worked as a whole, and three other designs for the same task. This is the record of what came of them. The library
of today has its manual in [`docs/TYPED_LIBRARY.md`](../../../docs/TYPED_LIBRARY.md), and its plan in
[`PRD/TYPED_PRD.md`](../../TYPED_PRD.md).

**Where the code is.** The prototype, 6,750 lines of Scheme with its 42 test files and its tools, was here until it had
been taken apart for the library, and is in the
[history of this repository](https://github.com/avalonalex/patina/tree/f421635bde19ef36477efda42fe1b6996869e169/PRD/study/typed).
Links to its files below lead there. The code of the other three designs was not kept.

**What is still here.** [`compared.txt`](compared.txt) has the small programs of [appendix
A](../../../docs/TYPED_LIBRARY.md#a-side-by-side-with-typed-racket-and-typescript) for Typed Racket and TypeScript, with
what these say to them.

## What came out

All of this was done with the prototype.

| what was done | how much | what came out |
|---|---|---|
| the programs in [`tests/`][tests], on Patina's two backends, chibi and Gauche | 42 files, 1,390 programs | all four print what is expected |
| checkers with one rule weakened | 61 | each accepts a program that fails, and the library as it is refuses it |
| five mistakes, such as `(car 5)`, each put before every expression of 457 accepted test programs ([`planted.scm`][planted], which takes a few of them at each run) | 39,455 programs | each is refused, or nobody gets to the mistake |
| wrong versions of real code ([`mutants.txt`][mutants]) | 50 | 44 are refused. The other six do something else than they should, and nothing that their types forbid |
| every rule, asked about every value of a small world ([`brute-force.scm`][brute]) | 57 values, 95 types, 75 facts, 300 systems of sums, 255 procedures | no wrong answer in 22,800 calls. With ten times as many random questions (3,000 systems, 54,700 calls, on the virtual machine) there was none either |
| test programs, changed at random | 545,930 | 48,742 are accepted, and none of these fails |
| and what is that worth? Each of the 61 weakened checkers got such programs for one minute | 1,800 to 3,900 programs each | 32 accept one that fails, and 16 if only the right test programs are changed. Some of the wrong ones were written for just these mistakes |
| the examples of the report on Scheme ([`report.scm`][report]) | 288 | 271 are accepted. For the others the file prints the reason |
| wrong programs that were accepted once ([`found.scm`][found]) | 110, and 46 right ones that look like them | the wrong ones are refused now, and the right ones are accepted |
| right programs that were refused once, or got a poor message ([`refused-once.scm`][once]) | 21, and 18 wrong ones that look like them | the right ones are accepted now, and the wrong ones are refused |

[tests]: https://github.com/avalonalex/patina/tree/f421635bde19ef36477efda42fe1b6996869e169/PRD/study/typed/tests
[planted]: https://github.com/avalonalex/patina/blob/f421635bde19ef36477efda42fe1b6996869e169/PRD/study/typed/tests/planted.scm
[mutants]: https://github.com/avalonalex/patina/blob/f421635bde19ef36477efda42fe1b6996869e169/PRD/study/typed/mutants.txt
[brute]: https://github.com/avalonalex/patina/blob/f421635bde19ef36477efda42fe1b6996869e169/PRD/study/typed/tests/brute-force.scm
[report]: https://github.com/avalonalex/patina/blob/f421635bde19ef36477efda42fe1b6996869e169/PRD/study/typed/tests/report.scm
[found]: https://github.com/avalonalex/patina/blob/f421635bde19ef36477efda42fe1b6996869e169/PRD/study/typed/tests/found.scm
[once]: https://github.com/avalonalex/patina/blob/f421635bde19ef36477efda42fe1b6996869e169/PRD/study/typed/tests/refused-once.scm
[holes]: https://github.com/avalonalex/patina/blob/f421635bde19ef36477efda42fe1b6996869e169/PRD/study/typed/tests/holes.scm
[real]: https://github.com/avalonalex/patina/blob/f421635bde19ef36477efda42fe1b6996869e169/PRD/study/typed/tests/real.scm
[files]: https://github.com/avalonalex/patina/blob/f421635bde19ef36477efda42fe1b6996869e169/PRD/study/typed/tests/files.scm

**Attacks.** Twice others tried to get a wrong program through. They were language models, and they got the library and
the course. The first three had half a day each. They tried half a million programs, nearly all of them made by
generators, and their lists had 150 entries, many of them the same mistake seen from different sides. When these were
repaired, three more came, who knew nothing of the first ones, and had an hour each:

| what they tried | programs | accepted | mistakes of the checker behind the accepted ones that fail | right programs that it refused |
|---|---|---|---|---|
| numbers, conditions, loops | 36,603 | 12,565 | 0 | 10 |
| data: records, unions, type variables, vectors | 25,413 | 3,577 | 7 | 7 |
| whole programs, macros, imports, files | 19,142 | 5,976 | 8 | 10 |

Fourteen of the fifteen were repaired. The last one was a program that imports a name such as `car` twice, from the
standard and from a library that nobody has checked. For ten gaps that one can show in a few lines there was a test,
[`tests/holes.scm`][holes]. (The gaps of today are in [chapter
17](../../../docs/TYPED_LIBRARY.md#the-promise-exactly).)

After that the random programs ran once more, and found three mistakes that nobody had seen, two of them made by repairs
([chapter 17](../../../docs/TYPED_LIBRARY.md#and-then-the-machine-once-more)). So the random programs, the planted
mistakes and the small world run again after every repair.

## On code that exists

**As it is.** Code of four libraries was accepted without a change, with type lines in files beside it: two sorts of
SRFI 132 (128 lines of code), the list library of R6RS (124), a bit vector (60) and a vector editor (53), 29 type lines
together. Of the sorts, 63 lines were read, the inner procedures. The procedures that a user calls take optional
arguments out of a rest list. The prototype could not follow that, so they had no type line and were not read. And in
the list library `for-all`, `exists` and the folds were typed for one list at a time. The sudoku solver of
[`examples/`](../../../examples/sudoku.scm) needed five type lines, names for four types, and one `assert`.
[`tests/real.scm`][real] checked all of them, except the bit vector, which was in [`tests/files.scm`][files].

**New programs.** One of the attackers wrote 43 programs of 22 to 60 lines, first without a thought of types, and then
added these. All were accepted in the end. For 28 of them it took nothing but type lines above the procedures, 3 to 15
of them. The others needed one in a loop or a `let` as well, or a small change.

**All of `lib/`, without a single type line.** Of 183 library files 20 were accepted. 78 only pass on what other
libraries export, and nobody has checked those. 82 were told to say types first: of what they export, of the fields of a
record, or of a variable that is assigned. The last three were refused for another reason: `(scheme base)` and
`(scheme lazy)` are written without `(scheme base)`, and SRFI 116 defines a name twice, as a comment there says. None of
them stopped the checker.

**Larger code.** A language model that had not built the checker wrote type lines for libraries that are harder, without
changing the code:

| | lines of code | definitions | with a type line | refused |
|---|---|---|---|---|
| the kernel of `(patina proof)`, as it was with 847 lines (in the end it had 1,050) | 847 | 178 | 148 | 16 |
| its translator (`core`), and its printer, of the same day | 287 | 23 | 23 | 6 |
| SRFI 1 (lists), without the procedures that change them | 765 | 110 | 78 | 4 |
| SRFI 128 (comparators) | 409 | 76 | 76 | 7 |
| SRFI 101 (lists with fast access) | 326 | 73 | 69 | 16 |
| a red-black tree | 346 | 39 | 39 | 11 |
| a hash trie, and three helpers of it | 977 | 84 | 82 | 21, all in the trie |

(What has no type line is read where it is called. In SRFI 1 these are 32 definitions. 6 of them were read, and 26 were
not, since nothing there calls them.)

Five of the complaints were about mistakes that nobody had planted. In SRFI 128 the empty list was smaller than itself,
and two rarer cases stopped with an error that has nothing to do with them
([#1290](https://github.com/avalonalex/patina/issues/1290)). In the red-black tree, which is behind SRFI 146, two trees
that were joined became as deep as a list ([#1291](https://github.com/avalonalex/patina/issues/1291)). And in SRFI 101,
`for-each` with several lists uses the helper of `map`, so it keeps the order only where arguments are evaluated from
left to right. Patina does that, so there is no issue for it. Three more mistakes were seen by reading these texts for
their types. In the kernel of `(patina proof)` one door is open: a constant can get the number 5 as its name. That does
no harm, since such a term has no type, and there is no issue for it either.

Most of the rest that was refused is right, and the checker could not follow it: fields of a record that depend on one
another, a vector that is used as a record, a tree whose leaves can be anything, a procedure that takes any number of
lists. The verdict of the model that did it: to write the lines was the small part, and to find out why something right
was refused was the work. It would be worth it for a library of lists, trees or comparators that one looks after, and
not for a trie of this kind. The kernel took the checker half a minute, its translator and its printer a little longer,
since the kernel is read with them, and the others two to eleven seconds.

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
| lines of code | 3,700 | 2,800 long ones | 4,200 | 6,750, after all repairs |
| of these have to be right | 2,900 | 1,700, and the kernel | 3,500 | nearly all |
| loading, on Patina's virtual machine | 0.3 s | 0.7 to 1 s | 0.3 s | 0.4 s |

Each of them has something that the others do not have. The one with contracts says which call goes wrong:
`(average '()) keeps the contract, and fails`. The one with the kernel proves laws about procedures that are typed
Scheme, by an induction that it finds itself, and twelve mistakes that had been put into its search did no harm. The one
with descriptions needs hardly any lines, and its idea fits into a program of 56 lines. For real Scheme it needed 75
times as many.

**The comparison.** Then three language models got all four, each in one role, with neutral names and the same tasks:
ten small programs to write, ordinary programs, wrong ones, and attacks. Each had a question of its own.

| who asked | what is best for it | and then |
|---|---|---|
| a teacher: what can one learn from it, and can one read it? | on descriptions | contracts, kernel, this one |
| a user: what is it like to write programs with it? | this one | contracts, on descriptions, kernel |
| somebody who wants to break it: what does it promise, and does it keep that? | this one | kernel, on descriptions, contracts |

The teacher put this one last because of its size: twice as much to read as the smallest, and no small model of it. The
second point is not quite fair. The description that the judges got did not say that the course begins with a checker of
forty lines, and that was a mistake of whoever wrote the description. The first point is right, and so it became the
first decision in the [plan](../../TYPED_PRD.md#d0). The user put it first. It reads files as they are, it needed one
line for a program of 54 lines, found all twelve mistakes that were put into that, and said where they were.

The one who wanted to break them put it first as well, just before the kernel. 440 programs written by hand and 11,500
made at random broke none of its rules but one, and that gap was known already. They found four lines in the table of
types that knew too little of `+nan.0`, of an inexact zero, or of bytes that are no text, each on one or two of the
systems. And they found two gaps at the border: plain code hands over one vector twice, under two types, or it defines a
name again on which typed code relies. (What could be repaired was repaired, and the rest stands in [chapter
17](../../../docs/TYPED_LIBRARY.md#17-how-a-checker-goes-wrong).) What was held against this design: nearly everything
in it has to be believed. In the one with the kernel, three rules were taken out of the search, and no wrong program got
through. That is so in no other. And of five wrong lines that were planted in the table of types, the tests here noticed
one. After that `brute-force.scm` asked each line without the checker, too, and they noticed all five.

**What was taken over.** Products of unknowns, such as the index in a matrix: all three others could follow them, and
this one could not. Small numbers in its examples. It proposes the type line that a record's constructor needs. And
chapter 14 has the thought behind the design with the kernel: *a condition is one more argument, and the reason for it
is what is handed over*.

**What is left for later** stands in the [plan](../../TYPED_PRD.md#later): a test that stays where the checker sees
nothing (C1), a call that really fails in place of numbers with which it would (F1), proposals for all type lines (W1),
laws about typed procedures (M1), and reasons that the kernel checks (K1).

## Beside Typed Racket and TypeScript

[Appendix A](../../../docs/TYPED_LIBRARY.md#a-side-by-side-with-typed-racket-and-typescript) of the course has the
table. The programs are in [`compared.txt`](compared.txt) for the two others, each with what was said to it, and in a
[test](../../../crates/patina-tests/tests/scheme/typed/compared.scm) for this library, so that this column is checked at
every run. How it was done, on 24 December 2026 and again on 28 December:

* **Typed Racket**, the nightly version, was asked through Compiler Explorer, which checks a program and does not run
  it. That an accepted program fails follows from what `vector-ref`, `car` and `quotient` do with these arguments.
* **TypeScript 6.0.3** with `strict` was asked in its playground, and the accepted programs were run there: a
  `TypeError` or a `RangeError` each time, and `NaN` for the loop. With `noUncheckedIndexedAccess` it refuses the three
  programs with an index, and also `v[i]` behind `0 <= i && i < v.length`.
* The programs were chosen by the author of this library, so they show where the border was drawn and not who is better.
* Typed Racket has a mistake of the kind that this library had too (chapter 17): a condition that came with one value is
  used for another. [A paper of 2026](https://arxiv.org/abs/2609.16299) describes it, and the program at the end of the
  first part of `compared.txt` was accepted by version 8.6 and by the nightly version.
