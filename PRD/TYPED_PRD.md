# Types for Scheme programs, as a library: scope and plan

| | |
|---|---|
| Date | 2026-12-28, repository `main` at `88b361e5` |
| Status | **Built.** All stages up to [L1](#l1) are in `lib/`. A program can import [`(patina typed)`](../lib/patina/typed.sld), and gives a type line to what others use, also with conditions about numbers and sizes, and with tests of its own. A type can be computed at each call, and a theorem of `(patina proof)` can be a fact for the checker. `(typed (export f) ...)` looks at what other code gives to `f`, and [`check.scm`](../scripts/typed/check.scm) checks files. Ten of the libraries that Patina ships have types in files of their own. All decisions are made. One thing is open: no person has read the course as a learner. What could come [later](#later) waits until somebody wants it, and for the owner's word |
| Manual | [`docs/TYPED_LIBRARY.md`](../docs/TYPED_LIBRARY.md) is a course in how type checkers work, up to types that mention values, and the manual of this one. This file says what was to be built, in which order, and what was decided |
| First version | [`PRD/study/typed/`](study/typed/README.md): what came of the prototype, and of three other designs that were tried. The code of the prototype is in the history of this repository |
| Builds on | R7RS-small. No Rust, and no `syntax-case`. Only lemmas need [`(patina proof)`](../docs/PROOF_LIBRARY.md) |
| Work items | [#1304](https://github.com/avalonalex/patina/issues/1304) and its sub-issues, one for each stage |

**Contents.** [1. Summary](#1-summary) · [2. Goals and limits](#2-goals-and-limits) · [3. Decisions for the
owner](#decisions) · [4. Stages](#stages) · [5. Rules for every stage](#5-rules-for-every-stage) · [6. Beside the
collector and the JIT](#6-beside-the-collector-and-the-jit) · [7. Risks](#7-risks) · [8. Not verified](#8-not-verified)
· [9. Documents](#9-documents)

**Ways to read.** *Owner:* [§1](#1-summary) and [§3](#decisions). *Somebody who builds a stage:* its row in
[§4](#stages), its issue, and the chapters of the manual that the row names. "Chapter 7" always means a chapter of the
manual.

## 1. Summary

| Question | Answer | More |
|---|---|---|
| What is it? | A library, `(patina typed)`. You write `typed` around a piece of Scheme, and above a procedure a line with its type. A checker reads the code before it runs, and refuses it if something can go wrong. What it accepts runs as ordinary Scheme, and the types are gone | chapters 1, 5 |
| What is it for? | To find mistakes in Scheme programs before they run. And to understand types, by having a checker that can be read. The manual is the course, and the library its second half | chapters 1–15 |
| Has it dependent types? | Yes, in two steps. A type can mention values: "an index below the length of `v`", "a matrix of `w` by `h`", "a list for which my own `sorted?` says yes". The checker settles such conditions by calculating with inequalities. Where that is not enough, somebody gives a reason: a lemma, which is an ordinary procedure, or a theorem of `(patina proof)`, and there the types are those of Lean | chapters 9, 12, 15 |
| Does Scheme have to change? | No. `typed` is a macro that uses its text twice, once as data for the checker and once as code. `syntax-rules` is enough. The roadmap used to say that types have to wait for `syntax-case`, and they do not | chapters 16, 18 |
| Does it work? | Yes. It runs on Patina's two backends, on chibi and on Gauche, with the same answers. It accepts the sudoku solver of [`examples/`](../examples/sudoku.scm) with a file of eleven lines beside it, and of ten mistakes put into that program it finds nine. Ten libraries that Patina ships, 1,250 lines of code, are accepted with 181 type lines and 35 lines that are only believed. 59 of 69 mistakes that were put into them are refused, and five of nine real ones that these libraries once had. In others that Patina ships, the first version found five mistakes that no test had noticed: three in SRFI 128 ([#1290](https://github.com/avalonalex/patina/issues/1290)), one behind SRFI 146 ([#1291](https://github.com/avalonalex/patina/issues/1291)) and one in SRFI 101, which does no harm on Patina. On seven harder pieces of code it refused between 4 and 38 percent of the definitions. Most of these are right, and to find out why they were refused was most of the work | chapters 17, 19, 20, [README](study/typed/README.md#on-code-that-exists) |
| What can it not do? | It does not know whether a program ends, or whether it does what you meant. Lists that are changed in place are nothing for it, and it cannot remember that a vector is sorted. What it cannot see it refuses, and then you write a test or a reason. And nobody has proved that the checker is right | chapter 17, [appendix C](../docs/TYPED_LIBRARY.md#c-what-is-left-out) |
| What does it cost? | Nothing once the program runs. But a program with `(typed ...)` in it is checked at each start: half a second to load the checker, and up to another one for 100 to 250 lines of code, on the virtual machine. The tree-walker takes two to thirty times as long. If the file checker looks at a program instead, the program itself pays nothing. And there are 8,900 lines of Scheme that somebody has to look after. That was the first decision | chapter 21, [D0](#d0) |
| What is there to decide? | Nothing at the moment. Decided are how much of it is built, which programs get types, how far the types go, what happens in doubt, what is promised at the border with other code, where the library lives, and how one writes a type | [§3](#decisions) |

## 2. Goals and limits

**Goals.**

1. A Scheme program that exists can get types as it is. Only type lines are added, and they can stand in a file of their
   own.
2. What is accepted keeps the [promise](../docs/TYPED_LIBRARY.md#17-how-a-checker-goes-wrong): no call of something that
   is no procedure, no argument of a wrong kind, no index out of range, no division by zero, no variable used before it
   is defined. The tests hunt for programs that break it.
3. The checker always answers, and a Scheme programmer who has read chapters 1, 4 and 19 understands the answer.
4. A reader who knows Scheme and no type theory can say afterwards how a type checker works, what a dependent type is,
   and what Lean's types can do that these cannot.
5. All of it is portable Scheme. Four systems run the same tests.

**What it is not.**

- A way to make Patina faster. The virtual machine keeps all its own tests, whatever this library says about a program
  ([rule 7](#5-rules-for-every-stage)).
- A proof that a program does what it should. It says what a program *cannot do wrong*, and only for the mistakes in
  goal 2. To prove more there is `(patina proof)`.
- A new language. What it refuses is still a Scheme program, and runs without `typed`.
- A machine that finds all types by itself. What others call needs a type line.

**What "accepted" means.** It does not mean "proved". The checker went through everything that it says it has read, and
found a reason for each step. Are its reasons good? They have been attacked, and that is all one can say. While the
first version was built, well over a hundred mistakes were found by which it accepted a wrong program. In `lib/` it was
attacked again in each stage, and in [B1](#b1) five times more. That brought dozens to light, and each round still found
something. All are closed but those in the [list of known gaps](../docs/TYPED_LIBRARY.md#the-promise-exactly). Who looks
for the next one will probably find it.

The promise is about the steps that a program takes, and not that it arrives. It is about standard Scheme, and where one
of the four systems has an answer of its own, the list says so. And it rests on what the program says about itself. An
`assert` that is wrong stops the program there. What `trust` and `believe` say is looked at by nobody. For a file, the
last line of the answer counts them, and names what was not read.

**What earlier plans wanted.** Phase 4 of the [roadmap](README.md#phase-4-gradual-typing) and a [paper of
2025](ARCHIVE/UNIQUE_FEATURES_ANALYSIS.md) hoped for four things: the notation of Typed Racket, types found by the
machine as in ML, guards at the border, and faster code. This plan has the first and the third. It finds types inside of
procedures in another way, because the way of ML does not fit Scheme ([D1](#d1)). And it leaves speed to the
[JIT](JIT_PRD.md). To drop the machine's own tests one would have to believe a checker that nobody has proved right, and
then a mistake in it would no longer be an error message, but a read of somebody else's memory.

<a id="decisions"></a>
## 3. Decisions for the owner

Only what is hard to change later. Everything else is decided in [chapter
18](../docs/TYPED_LIBRARY.md#18-decisions-and-their-reasons), with reasons, and may be changed by whoever builds a stage.
To decide, write "Decided YYYY-MM-DD" and the option in place of the recommendation.

On 2026-12-25 the owner decided [D0](#d0), [D1](#d1), [D3](#d3), [D5](#d5) and [D6](#d6), each as it was recommended.
That is all that the stages up to [T5](#t5) need. [D2](#d2) was decided at the look back after T5, on 2026-12-27, and
[D4](#d4) on the same day, before T7.

| # | Question | Recommended or decided | Needed by |
|---|---|---|---|
| [D0](#d0) | How much of it? | Decided: all stages, one at a time, and a look back after [T5](#t5) | [T0](#t0) |
| [D1](#d1) | Which programs get types? | Decided: Scheme programs as they are | [T0](#t0) |
| [D2](#d2) | How far do the types go? | Decided: conditions about values | [T6](#t6) |
| [D3](#d3) | What happens in doubt? | Decided: the program is refused, and one writes a test | [T1](#t1) |
| [D4](#d4) | What is promised where other code begins? | Decided: nothing, except where one asks for a guard | [T7](#t7) |
| [D5](#d5) | Where does it live, and under what name? | Decided: `(patina typed)`, bundled, and marked as an experiment until [L1](#l1) | [T0](#t0) |
| [D6](#d6) | How does one write a type? | Decided: as a set with a name, and conditions as Scheme tests | [T0](#t0) |

<a id="d0"></a>**D0. How much of it?** It is large: 6,750 lines of code. `(patina proof)` has 4,000, and all of `lib/`
has 44,000. What is large is Scheme, and not the theory: for a language of six forms a checker has forty lines ([chapter
3](../docs/TYPED_LIBRARY.md#3-a-checker-in-forty-lines)). Four designs were built for this plan, apart from one another
([README](study/typed/README.md#other-designs)), and each needed 2,500 lines or more before it could read everyday
programs. When they were compared, the one who asked what can be learned from each put this one last, because of its
size. And nearly every line has to be right, since any of them can let a wrong program through. What that costs is an
error that comes late, or a wrong answer. It never costs more, because the machine goes on testing ([rule
7](#5-rules-for-every-stage)).

- **(a) All stages up to [L1](#l1), one at a time.** From T3 on, each brings something that is useful without the next.
  *For:* only at the end is there what the course is about: types that mention values, and reasons. *Against:* it is the
  most to read, and to keep right. While others attacked the prototype, it grew from 4,700 lines to 6,750.
- **(b) Up to [T5](#t5):** types for everyday Scheme, in programs and in files, without numbers, 4,900 lines. *For:*
  what most languages offer that have types, messages that are easy to read, and no type lines for loops. It has been
  tried, by switching the numbers off in the prototype. Of 316 right test programs without a condition in their types it
  accepts 314, and of 290 wrong ones it refuses 247. *Against:* no dependent types, and `vector-ref` can still fail in
  an accepted program. Of the 44 wrong versions of real programs that the whole prototype refuses, 14 are refused then.
- **(c) Only tests at the border.** A type is a test that Scheme can run, such as `natural?`. A procedure gets a door
  that tests what goes in and what comes out, and says whose fault it is. One of the other designs had this in 300
  lines. And [SRFI 253](https://srfi.schemers.org/srfi-253/srfi-253.html), final since 2024, has such tests for
  arguments, results and the fields of records, without saying whose fault it is. Patina does not have it yet. To bundle
  it would be the smallest version of this option, and it can be done beside any of the others. *For:* so little can
  hardly be wrong, and whatever can be tested can be said. *Against:* a mistake is found when the program runs into it,
  and not before. Every call pays for it, about a quarter of a microsecond, and much more for a test that looks at a
  whole vector. One learns what a contract is, and not how a checker works.
- **(d) What there is now:** the design, the course and the prototype, here in `PRD/`. *For:* no more work, and the
  course is worth having by itself. *Against:* CI does not run it. A weekly run of its tests in the nightly workflow
  would show when it stops working, and then somebody would have to repair it. And a checker that nobody uses finds no
  mistakes.

**Decided 2026-12-25: (a),** with a look back after T5. That look back is decision [D2](#d2). So (a) means: T0 to T5
now, one at a time, and the rest if D2 is (a) then. On the table will be: the lines that it has against those in this
plan, the minutes that its tests add to CI, the mistakes of the checker that were found since T0, and how many of the 68
ordinary programs in its tests are accepted, with how many type lines. Types for all bundled libraries are not part of
it ([P1](#p1)): that would be thousands of type lines for other people's code, some of which changes lists in place.

<a id="d1"></a>**D1. Which programs get types?**

- **(a) Scheme programs as they are.** Lists with different things in them, variables that are `#f` or a string,
  `(if (pair? x) ...)`. *For:* such programs exist, 44,000 lines of them in `lib/` alone. What has been checked is still
  plain Scheme, and runs everywhere. *Against:* the checker has to know all of Scheme, and that is why it is so long. It
  cannot find the types of parameters by itself, so what others call needs a type line. And harder code that is right is
  refused in part: a record whose fields depend on one another, a tree whose leaves can be anything, a procedure for any
  number of lists.
- **(b) A small typed language with parentheses,** as [Coalton](https://coalton-lang.github.io/) is for Common Lisp:
  each expression has one type, and the machine finds all of them. *For:* the theory has been settled since 1982, a
  checker has a few hundred lines, and nobody has to write a type. *Against:* no existing program is written in it. One
  would learn how ML works, and less about Scheme.
- **(c) Programs in the language of `(patina proof)`,** which its `extract` turns into Scheme. *For:* it is there, and
  nothing can be trusted more. *Against:* one writes Lean then, not Scheme. Each procedure must be seen to end, and
  nothing is assigned, read or printed.

**Decided 2026-12-25: (a),** with a bridge to (c) for single facts. It cannot be changed later: everything rests on it.

<a id="d2"></a>**D2. How far do the types go?**

- **(a) Up to conditions about values.** The result of a procedure can depend on its arguments, a vector's length can
  stand in a type, and so can a test of the program itself. What the machine cannot see, a lemma can say. *For:* without
  it an accepted program can still fail at every `vector-ref`. And this is the way from everyday types to those of Lean,
  which is what the course is about. *Against:* a quarter of the code, and more that can be wrong. A complaint about a
  condition is harder to read than one about a string.
- **(b) No values in types,** as in TypeScript. *For:* 1,850 lines less, with guards and lemmas, and simpler messages.
  And one waits less: with the numbers switched off, the sudoku solver with its 5 type lines is checked in 0.9 seconds
  in place of 4.1, and with 22 type lines in 0.6 in place of 1.0, loading included.
  *Against:* no dependent types, and `vector-ref` can still fail in an accepted program. (Numbers in [D0](#d0) (b).)
- **(c) Any program in a type,** as in Lean. *For:* everything can be said. *Against:* then checking can mean proving.
  What computing and searching do not find, somebody has to prove, and that takes hours where an `assert` takes a
  minute. And with programs that may run for ever, an endless loop would prove anything.

**Decided 2026-12-27: (a),** at the look back of [D0](#d0). First only [T6](#t6), the numbers, because of the size. When
that was built, the owner looked at the size again, on the same day. The limit was lifted, and [T7](#t7) could begin.

**What was on the table.** There were 5,201 lines, where 4,900 had been planned. With the lines planned for T6 to T8 it
would be about 7,040, and [rule 8](#5-rules-for-every-stage) said 7,000 then.
Of the 68 ordinary programs with 95 type lines, 54 are accepted, and 61 if the lines say `Integer` where they said
`Natural`. The other numbers are in [#1310](https://github.com/avalonalex/patina/issues/1310).

<a id="d3"></a>**D3. What happens in doubt?** That is, when the checker cannot see that something is right, and it may
be right all the same.

- **(a) The program is refused.** One writes `(assert test)`, a more exact type line, or `(trust e type)`. *For:*
  "accepted" has one meaning. The test stands where the next reader sees it. *Against:* right programs are refused, and
  that is a nuisance.
- **(b) It is a warning, and the program runs.** The compiler of [CHICKEN Scheme](http://wiki.call-cc.org/man/5/Types)
  does this, with type lines that look like ours. *For:* one can begin with any program. *Against:* warnings that are
  often wrong are soon not read, and then the right ones are not read either.
- **(c) The checker puts in a test, and says so:** "not proved, so it is tested: ...". *For:* every program can begin at
  once. And a type can be any test, also one that no checker will ever see through, such as "this vector is sorted".
  *Against:* "accepted" then has two meanings, and one has to read which of them it is. A program can stop where nothing
  stands, and be slow for a reason that one does not see. In the design that does this, a binary search in 1,000 numbers
  took 326 µs in place of 2, because each call looked whether they are sorted. (An `assert` costs the same, but one has
  written it.) What runs is no longer what one wrote.
- **(d) There are three answers:** wrong, right, and not certain. Only what surely fails is refused. The rest is
  reported, and runs. One of the other designs had this, and
  [Dialyzer](https://www.erlang.org/doc/apps/dialyzer/dialyzer_chapter.html) for Erlang speaks only of what surely
  fails. *For:* nearly no right program is refused. *Against:* nothing is promised for a program that runs, unless one
  reads the report, and then it is (b).

**Decided 2026-12-25: (a).** To see what a refused program does, one imports `(patina typed notation)` in place of
`(patina typed)`: the same words, and no checker. For single places (c) can come later, where one asks for it: that is
[C1](#c1).

<a id="d4"></a>**D4. What is promised where other code begins?** Untyped code can call a typed procedure with a wrong
argument.

- **(a) Nothing by itself; guards on request.** With `(typed (export f) ...)` each value that comes in through `f` is
  looked at. *For:* it costs nothing where nobody needs it, and one sees where it is. *Against:* without `export` a
  wrong value gets in. Then the error comes later, somewhere inside, or there is none and the answer is wrong, as
  without types. With `export` a list is walked through at each call, so a loop outside can take *n*² steps for *n*, and
  a value with a ring in it hangs the guard. And some types cannot cross, such as vectors of procedures.
- **(b) Guards everywhere,** as in Typed Racket. *For:* inside, the types are true whatever others do. *Against:* mixed
  programs have become many times slower where this was
  [measured](../docs/TYPED_LIBRARY.md#16-typed-code-meets-other-code). And a procedure or a vector behind a guard is not
  the same object any more.
- **(c) No guards at all,** as in TypeScript. *For:* 290 lines less. *Against:* a library could not protect its door.
- **(d) A look at the outermost layer only,** as in "shallow" Typed Racket: whether it is a list, but not of what.
  *For:* no call gets much slower. *Against:* what lies inside can still be wrong. So typed code would have to look
  again at each `car`, which means that the checker puts tests into the program, and [D3](#d3) (a) is against that.

**Decided 2026-12-27: (a),** as it was recommended. The manual shows the form with `export` wherever untyped code is the
caller. A plain `typed` leaves its names open: what runs is what one wrote, so anybody can define or assign them.

The weak place of a guard is a vector, because it can be changed. The guard looks at it when it crosses. Afterwards the
outside can write something else into it, or hand it in a second time as a vector of something else. There are three
answers. One can say so and leave it, as now. One can hand in a copy, but then a procedure that is to fill the caller's
vector fills the copy. Or one can remember as what each vector has crossed, which needs a table that does not keep its
keys alive, and R7RS has none. Decided with it: say so.

<a id="d5"></a>**D5. Where does it live, and under what name?**

- **(a) `lib/patina/typed/`, with the names `(patina typed)` and `(patina typed …)`,** marked as an experiment. *For:*
  it works in every script without a flag, and CI runs its tests. The [bundling
  policy](../docs/README.md#library-bundling-policy) allows Patina's own libraries. *Against:* `lib/` grows in every
  copy, by a ninth up to the look back and by a seventh in the end. And once people use a name it is hard to take back.
- **(b) A repository of its own.** *For:* it is portable, and people with other Schemes could use it. *Against:* a
  second project to look after. The lemmas come from here, and so do the programs that it is tried on.
- **(c) A directory outside the bundle, at least until the look back after T5.** *For:* no name is taken before it is
  settled, and nobody gets half a library. *Against:* every run needs `-A`, and the tests that walk through `lib/` do
  not see it. For `(patina proof)` the owner decided against this on 2026-12-23.

**Decided 2026-12-25: (a).** The mark was to go with [L1](#l1), as it did for `(patina proof)`, and it is gone.

<a id="d6"></a>**D6. How does one write a type?** Every type line that somebody writes is written in it.

- **(a) A type is a set that has a name,** in the notation of [Typed Racket](https://docs.racket-lang.org/ts-guide/):
  `Integer`, `(Listof A)`, `(U String #f)`. Conditions are tests of Scheme behind the word `where`, and names for
  arguments look as in `(patina proof)`: `(-> (v : Vector) (i : Natural where (< i (vector-length v))) Any)`. *For:*
  short, known from elsewhere, and a condition is code that the reader knows already. *Against:* a second set of words
  beside `integer?` and `list?`.
- **(b) A type is a test,** as in the design with the doors: `(-> vector? natural? any?)`. *For:* nothing new to learn,
  and one's own tests are types at once. *Against:* no test can tell whether something is "a procedure from integers to
  integers", or that two arguments hold "the same A".
- **(c) Lean's notation,** as in `(patina proof)`. *For:* one notation for both libraries. *Against:* its `Nat` and
  `List` are not the numbers and lists of Scheme, so the same word would mean two things. And it has no words for
  strings and vectors.

**Decided 2026-12-25: (a).**

<a id="stages"></a>
## 4. Stages

Each stage took a part of the prototype into `lib/`, with its tests on four systems and its chapters. "Lines" is what
the part had in the prototype, without comments and tests, and then what it had in `lib/` when the stage was done.

| Stage | What | Lines | After | Chapters | Issue; pull requests |
|---|---|---|---|---|---|
| [T0](#t0), built | Types as sets of values, and how one writes them | 740, built with 670 | [D0](#d0), [D1](#d1), [D5](#d5), [D6](#d6) | 2, 19 | [#1305](https://github.com/avalonalex/patina/issues/1305); [#1350](https://github.com/avalonalex/patina/pull/1350) |
| [T1](#t1), built | The checker for everyday types | 2,370, built with 1,820 | T0, [D3](#d3) | 3, 4, 6, 7, most of 5 | [#1306](https://github.com/avalonalex/patina/issues/1306); [#1369](https://github.com/avalonalex/patina/pull/1369), [#1373](https://github.com/avalonalex/patina/pull/1373) |
| [T2](#t2), built | A type for everything in standard Scheme; macros | 610, built with 740 | T1 | 19, part of 20 | [#1307](https://github.com/avalonalex/patina/issues/1307); [#1390](https://github.com/avalonalex/patina/pull/1390) |
| [T3](#t3), built | `typed` and `use` in a program | 370, built with 600 | T2 | part of 16 | [#1308](https://github.com/avalonalex/patina/issues/1308); [#1399](https://github.com/avalonalex/patina/pull/1399) |
| [T4](#t4), built | Loops, and procedures without a type line | 420, built with 410 | T3 | 5, 8 | [#1309](https://github.com/avalonalex/patina/issues/1309); [#1409](https://github.com/avalonalex/patina/pull/1409) |
| [T5](#t5), built | Files and libraries. Then the look back: [D2](#d2) | 400, built with 920 | T4 | 19 | [#1310](https://github.com/avalonalex/patina/issues/1310); [#1417](https://github.com/avalonalex/patina/pull/1417) |
| [T6](#t6), built | Numbers: conditions in types | 1,310, built with 1,448 | T5, [D2](#d2) | 1, 9, 10, 11 | [#1311](https://github.com/avalonalex/patina/issues/1311); [#1429](https://github.com/avalonalex/patina/pull/1429) |
| [T7](#t7), built | Guards at the border | 290, built with 619 | T6, [D4](#d4) | 16 | [#1312](https://github.com/avalonalex/patina/issues/1312); [#1440](https://github.com/avalonalex/patina/pull/1440) |
| [T8](#t8), built | Your own tests in types, computed types, lemmas | 250, built with 940 | T6 | 12, 13, 15 | [#1313](https://github.com/avalonalex/patina/issues/1313); [#1455](https://github.com/avalonalex/patina/pull/1455) |
| [B1](#b1), built | Try to break it | tests | T7, T8 | 17 | [#1314](https://github.com/avalonalex/patina/issues/1314); [#1491](https://github.com/avalonalex/patina/pull/1491), [#1493](https://github.com/avalonalex/patina/pull/1493) |
| [L1](#l1), built | Types for ten of the libraries that Patina ships; the course is in `docs/` | tests, and files of types | B1 | 14, 19, 20, 21 | [#1315](https://github.com/avalonalex/patina/issues/1315); [#1513](https://github.com/avalonalex/patina/pull/1513) |

**How long it has become.** The stages up to T5, types for everyday Scheme in programs and in files, were planned with
4,900 lines and had 5,201. After T6, with types that mention values, there were 6,649, after T7 7,268, after T8 8,208.
The repairs of B1 made it 8,417, what comes back twice ([#1490](https://github.com/avalonalex/patina/issues/1490)) 8,703,
and L1 8,920. Then Patina itself was repaired ([#1508](https://github.com/avalonalex/patina/issues/1508),
[#1447](https://github.com/avalonalex/patina/issues/1447), [#1448](https://github.com/avalonalex/patina/issues/1448),
[#889](https://github.com/avalonalex/patina/issues/889)), so that the checker needs some of its rules about macros no
more: 8,885. With results that are a `Float` ([#1436](https://github.com/avalonalex/patina/issues/1436)) there are 8,896, and since a
variable stays the same one in every form that uses it ([#1438](https://github.com/avalonalex/patina/issues/1438)), 8,906.
Telling apart what a macro writes ([#1434](https://github.com/avalonalex/patina/issues/1434)) made it 9,019,
and telling a variable of a procedure from one outside ([#1435](https://github.com/avalonalex/patina/issues/1435)) 9,042.
Names that a form with `(export ...)` keeps to itself ([#1439](https://github.com/avalonalex/patina/issues/1439)) made it 9,074,
and two tests that no type asks for are two ([#1548](https://github.com/avalonalex/patina/issues/1548)) since 9,075.
More right programs with tests of their own ([#1452](https://github.com/avalonalex/patina/issues/1452)) made it 9,300,
and forms that run again ([#1461](https://github.com/avalonalex/patina/issues/1461),
[#1553](https://github.com/avalonalex/patina/issues/1553)) 9,395,
and the repairs of the sixth round of attacks ([#1314](https://github.com/avalonalex/patina/issues/1314)) 9,462,
and those of the seventh 9,511. With those of the eighth it had 9,593. Since a `parameterize` without parameters has a
body of its own in Patina, the checker needs a rule less ([#1596](https://github.com/avalonalex/patina/issues/1596)):
9,590.

<a id="later"></a>
**Later, each a proposal of its own.** Most of these come from the [other designs](study/typed/README.md#other-designs),
where they have been tried.

| Stage | What | After |
|---|---|---|
| [C1](#c1) | A type that looks: `(cast e T)`, and guards around imports | T7 |
| [W1](#w1) | The checker writes the type lines | L1 |
| [F1](#f1) | A call that fails, in place of numbers for which it would | T6 |
| [M1](#m1) | Laws: theorems about typed procedures | T8 |
| [K1](#k1) | The kernel of `(patina proof)` checks the checker's reasons | L1 |
| [E1](#e1) | `patina --check FILE`, and an editor that shows the complaints | T5 |
| [S1](#s1) | A faster start | L1 |
| [P1](#p1) | Types for more of the bundled libraries | L1 |

<a id="t0"></a>**T0. Types as sets.** What is in both of two types, in one or the other, in the first and not in the
second. Notation in and out, with types that contain themselves. It also lays the ground for all later stages, so that
every test runs on four systems from the first day. It is in `lib/` since 2026-12-25. Every question about types has an
answer now, also where the prototype would have searched for ever: the steps are counted.

<a id="t1"></a>**T1. The checker.** The heart of it: what comes out of an expression, and what a test tells. Records,
unions, `(All (A) ...)`. After this stage `check-forms` finds the mistakes of chapters 2 to 7 that need no number, no
loop and no missing type line. It knows a hundred standard procedures, and in doubt says no. It is in `lib/` since
2026-12-26, in two parts: first expressions, and then definitions, in the order in which they run.

<a id="t2"></a>**T2. All of standard Scheme.** A type for 292 of its 294 procedures, and an expander for `syntax-rules`.
(What `load` and `interaction-environment` do depends on a file, or on the prompt.) A wrong entry in this table is a
hole in everything, so each is compared with what the real procedures do. And a wrong expansion would be one too. So
random programs with macros are run as they are and as the expander makes them, on four systems. It is in `lib/` since
2026-12-26. It refuses a macro about which the systems do not agree.

<a id="t3"></a>**T3. `typed`.** The macro, and what makes it safe: a name in the text means what the program means by
it, not what the checker thinks. From here on a program can use the library, with a type line for each procedure, and
loops written as procedures. It is in `lib/` since 2026-12-26. It is longer than in the prototype, because it remembers
which names checked code relies on, and refuses a later form that would give one of them something else. The prototype
lets nobody change the type of a name, whether somebody relies on it or not.

<a id="t4"></a>**T4. Loops, and what has no type line.** The checker guesses what the variables of a loop hold, and then
checks the guess. A procedure without a type line is read again at each call. This is what makes type lines inside of
procedures unnecessary. It is in `lib/` since 2026-12-26. It differs from the prototype in two things. A procedure
without a type line cannot be used by another typed form, unless it is right for every value. And one that nobody calls
is looked at all the same.

<a id="t5"></a>**T5. Files.** A checker that reads a file without running it, sees its imports, and says line and
column. Type lines can stand in a file next to it, so that other people's code can be checked as it is. The answer lists
what was only believed, each `trust` and `believe` with its place. (The prototype counts them.) After this stage it is
what most languages offer that have types. Then comes the look back. It is in `lib/` since 2026-12-27. It differs from the
prototype in three things. It finds the libraries itself, in the order in which they are needed. Of a library that
nobody has checked it knows the names, and asks for a `believe`. And two libraries can use one name for two types.

<a id="t6"></a>**T6. Numbers.** `(i : Natural where (< i (vector-length v)))`. The method is of 1827: add up
inequalities until a contradiction comes out. Products of two unknowns are there too, for the index in a matrix. Each
answer is recomputed from its certificate. And the loops learn to guess conditions. It is in `lib/` since 2026-12-27.
Two things of the prototype are left out: types that take a number, such as `(Below n)`, and conditions between two
fields of a record. And in a condition there can be no test of the program itself, which is T8. An ordinary
programmer's 156 small programs were tried on it: 126 were accepted as they were first written, and 5 of the others
had a mistake.

<a id="t7"></a>**T7. Guards.** What comes in through an exported procedure is looked at, and an error says who is to
blame. It is in `lib/` since 2026-12-27, and became twice as long as planned. A form with `export` also hides what it
does not export, so the checker has to know which names are seen where, at a prompt and in files. What a guard cannot
look at is refused when the form is checked. What it does not notice is in chapter 16: above all, a vector or a record
that both sides can change.

<a id="t8"></a>**T8. Beyond adding up.** `sorted?` in a type. A type for `format` that depends on the string. And a
theorem of `(patina proof)` that the checker uses as a fact. It is in `lib/` since 2026-12-27, and became almost four times
as long as planned. The prototype has one table of names for all programs. Here each form has its own, a test can come
from another form or another file, and one may define it again. So many of the lines are about the question which test
is meant, and when something that was accepted relies on it.

<a id="b1"></a>**B1. Try to break it.** Checkers with one rule weakened, each with a program that gets through. Programs
changed at random, by the thousand. Every rule asked about every value of a small world. Libraries with a mistake put
in. And days of attacks by somebody who wants to win. All of this exists for the prototype; the stage makes tools of it
that others can run, and begins again when the parts are in their places. They are in
[`scripts/typed/`](../scripts/typed/) now. Five rounds of attacks found about thirty
ways past the checker, and all are repaired. One more, a continuation that goes back into a definition, came after
the stage, with [#1490](https://github.com/avalonalex/patina/issues/1490). A sixth round, on 2026-12-30, found eight,
all where forms meet each other or untyped code ([#1559](https://github.com/avalonalex/patina/issues/1559) to
[#1563](https://github.com/avalonalex/patina/issues/1563)), and they are repaired too. A seventh one, on the same
day, found ten more ([#1573](https://github.com/avalonalex/patina/issues/1573) to
[#1579](https://github.com/avalonalex/patina/issues/1579)), half of them in the repairs of the sixth, and none in the
rules inside of one form. They are repaired. An eighth one, in the night to 2026-12-31, found eight ways in, again
none of them in the rules inside of one form, and two checks that took too long
([#1586](https://github.com/avalonalex/patina/issues/1586) to
[#1595](https://github.com/avalonalex/patina/issues/1595)). They are repaired. What untyped code does with a continuation
stays a gap that [chapter 17](../docs/TYPED_LIBRARY.md#the-promise-exactly) names. Each round still found something, so
nobody should say that there are no more.

<a id="l1"></a>**L1. The library.** Ten of the libraries that Patina ships have a file of types beside them, and
[`libraries.py`](../scripts/typed/libraries.py) asks in CI whether they still fit. 35 of their lines are only
believed: 18 for procedures that are written in Rust, 8 with a type line beside them that says less and is checked,
and 9 for what these types cannot say. Random values ask each line whether it is true
([`lines.scm`](../scripts/typed/lines.scm)). The course is in [`docs/`](../docs/TYPED_LIBRARY.md), its examples run in
CI, and the names are settled. Writing the types brought faults in the libraries for bits to light
([#1495](https://github.com/avalonalex/patina/issues/1495), [#1498](https://github.com/avalonalex/patina/issues/1498),
[#1504](https://github.com/avalonalex/patina/issues/1504)), and others in the checker
([#1499](https://github.com/avalonalex/patina/issues/1499) to
[#1502](https://github.com/avalonalex/patina/issues/1502), [#1506](https://github.com/avalonalex/patina/issues/1506),
[#1509](https://github.com/avalonalex/patina/issues/1509), [#1512](https://github.com/avalonalex/patina/issues/1512)).
With three of these it accepted wrong programs, and for some types it never came to an answer. It also refused right
programs that use these libraries ([#1507](https://github.com/avalonalex/patina/issues/1507)). All are repaired. What
is left is that somebody who has not seen the course reads it and does the exercises.

<a id="c1"></a>**C1. A type that looks.** A guard is a test made from a type. `(cast e T)` would use one inside a
program, for example on what `read` returns. The same for imports: a library without types, with a guard around each
procedure in place of `believe`.

<a id="w1"></a>**W1. The checker writes the type lines.** "`f` needs a type line. This one would be accepted: ...". For
the constructor of a record it does so already. One of the other designs finds nearly all types by itself, by running
the program on sets of values. Used for suggestions, such a machine could be as wrong as it likes, since a suggestion
can be tried.

<a id="f1"></a>**F1. A call that fails.** Where it refuses, the checker gives an example in numbers. It could go on,
make the arguments, and call the procedure: "`(at v 3)` fails". Then one need not think about whether it is right to
complain. One of the other designs does this for nearly every wrong program it was given.

<a id="m1"></a>**M1. Laws.** `(law (sort-of l) (= (length (sort-of l)) (length l)))`: something that is true of a typed
procedure for all arguments. If the procedure visibly always ends, it can be read as a definition of `(patina proof)`,
and many laws are found by an induction that needs no help. With this the two libraries meet from both sides.

<a id="k1"></a>**K1. Reasons.** For each yes the checker writes down why, and the kernel of `(patina proof)` checks it.
Then the parts that search need not be trusted. It was tried as a design of its own, and it worked. But 1,700 lines
still had to be believed there, beside the kernel, and it wanted a type line for everything.

<a id="e1"></a>**E1. `patina --check FILE`.** The checker for files behind a flag of the command line. The first change
in Rust outside the tests.

<a id="s1"></a>**S1. A faster start.** Most of the 0.4 seconds goes into reading and compiling the library itself.

<a id="p1"></a>**P1. More of the bundled libraries.** One type file for each library that a program is likely to import.
Until then a program says with `believe` what it uses of them.

## 5. Rules for every stage

1. **An accepted program that breaks the promise is an issue before it is a fix,** and it joins the tests.
2. **A rule that refuses comes with a program that needs it:** accepted by a checker without the rule, and wrong when it
   runs.
3. **Test programs are run, not only checked.** What must be refused has to fail when it runs, and what must be accepted
   has to give its value.
4. **Everything runs on four systems** and prints the same.
5. **A mistake inside the checker is a refusal,** never a yes, and never a crash.
6. **Code and chapter change together.** A script runs every example of the text and looks up every excerpt.
7. **The runtime believes nothing.** No test in the virtual machine is left out because a program was accepted. A JIT
   may take a type line as a hint that it checks itself.
8. **Each stage says how long it has become** ([§4](#stages)), and somebody looks for what can be shorter. There was a
   limit of 7,000 lines. The owner lifted it on 2026-12-27: every line has to be kept right, but the number is not what
   counts.
9. **Somebody who has not written it tries to break each stage** before it lands, and reads the code to see where. In T0
   that found three serious mistakes which the tests and hundreds of thousands of random questions had not found. In the
   first part of T1 it found five kinds of programs that were accepted and then failed on one of the systems, and some
   that killed the checker itself. In the second part it was three kinds, of which one stands with the [known
   gaps](../docs/TYPED_LIBRARY.md#the-promise-exactly) now, and again some that killed it.
   In T3 there were three rounds. The first one found ten kinds. The second one found nine more, and half of them were
   in a rule that had been put in after the first. That rule is gone. The third one was short, and found two.
   In T4 it was two kinds that had to be closed, and one of them was in the middle of what the stage is about: a
   procedure that is called again by what it was given. Three more stand with the known gaps. A second attack, only
   on the repairs, found two more in them.
   In T5 there were three rounds, the third only on the repairs, and they found 8, 11 and 8 kinds
   ([#1414](https://github.com/avalonalex/patina/issues/1414)). Nearly all had one cause: a system reads another file,
   another name or another number than the checker has read. So where the systems do not agree, the checker refuses.

## 6. Beside the collector and the JIT

**It is library work.** Outside `lib/patina/typed/` the stages add tests and scripts and change a few lists:

| File | What | Who else edits it |
|---|---|---|
| `crates/patina-tests/tests/scheme/typed/` | the test files | nobody |
| `crates/patina-tests/tests/scheme_suite.rs` | a row for each test file | collector, seldom |
| `crates/patina-tests/tests/upstream_srfi_suites.rs` | a row for each library file | collector, seldom |
| a new test file in `crates/patina-repl/tests/` | T5: what the file checker says, in a process of its own | nobody |
| `scripts/run_suite_oracles.sh` | T0: where chibi and Gauche find the library, as for `(patina proof)` | seldom |
| `scripts/typed/` | T5: `check.scm`, which checks files. The tools of B1. In L1 the script that checks the text | nobody |
| `docs/TEST_ORGANIZATION.md`, `AGENTS.md`, `README.md` | a line each | collector, often: keep the change to that line |
| `lib/srfi/`, `lib/r6rs/`, `lib/gleckler/`, `lib/patina/` | L1: a type file next to each library that gets one. A change to such a library changes the file too | seldom |
| `docs/` | L1: the course, as a document of its own | nobody |
| `.github/workflows/ci.yml` | in B1 one job for its tools, in L1 a step in the job of `(patina proof)` | collector, often: do it last |

**What the tests cost.** Each stage measures it, on an Apple M4 Pro, in the build that CI uses. Those of T0 take 40
seconds, one file after the other, and those of T1 take 96. Four fifths of that is the tree-walker. The machines of CI
need about twice as long, and there are four such jobs. So with T1 the program that runs these files takes up to four
of them at once. All the files that Patina has take 140 seconds now, where it was 310. What is slow and needs no debug
build moves to a job with a release build, as the manual of `(patina proof)` has one.

**What the other work means for this one.** Nothing here depends on how the collector works. A faster interpreter
([plan](JIT_PRD.md)) would shorten the start, which is what one notices most.

**`syntax-case`,** when it comes ([design](macro/SYNTAX_CASE_DESIGN.md)), changes one thing: the checker reads
`syntax-rules` with an expander of its own, and cannot run a macro that is a program. Such a macro has to be refused, or
the system asked for its expansion.

**What this one gives back.** A program that calls, compares and allocates, and does little else. And mistakes that it
finds on the way. The prototype found eight. Four are about macros:
[#1285](https://github.com/avalonalex/patina/issues/1285), [#1286](https://github.com/avalonalex/patina/issues/1286),
[#1295](https://github.com/avalonalex/patina/issues/1295) and [#1296](https://github.com/avalonalex/patina/issues/1296).
The second is still there, the others are repaired. Two were about numbers:
[#1289](https://github.com/avalonalex/patina/issues/1289) and
[#1297](https://github.com/avalonalex/patina/issues/1297). And two were in bundled libraries:
[#1290](https://github.com/avalonalex/patina/issues/1290) and [#1291](https://github.com/avalonalex/patina/issues/1291).
T1 has found three more so far: `-I` does not always come first
([#1358](https://github.com/avalonalex/patina/issues/1358), repaired since); in a template that is in another one, Patina does not
evaluate what follows a dot and a comma ([#1364](https://github.com/avalonalex/patina/issues/1364)); and `1+0i` stays
complex when it is read, so that `real?` and `<` do not agree about it
([#1365](https://github.com/avalonalex/patina/issues/1365), repaired since). T2 has found three: `(scheme r5rs)` does not export
`eq?`, `eqv?` and `equal?` ([#1375](https://github.com/avalonalex/patina/issues/1375)); a macro in a body can lose the
words of the language, if there is one with its name outside
([#1380](https://github.com/avalonalex/patina/issues/1380)); and a template's reference is captured by a variable whose
name comes from the use ([#1381](https://github.com/avalonalex/patina/issues/1381)). All three are repaired.
One more thing is no mistake, and may be worth a look: bytes that are no text are an error for `utf8->string` in Patina,
and chibi and Gauche put in a replacement character.

## 7. Risks

| If | Then |
|---|---|
| somebody finds an accepted program that fails | rule 1. The machine still tests for itself. So the error comes late, or the answer is wrong, and nobody reads somebody else's memory |
| such programs are found again and again | then the promise is not true. The words in the README get weaker, or [K1](#k1) is taken up |
| right programs are refused too often | see what the type files of L1 needed: 35 lines with `believe` beside 181 type lines ([L1](#l1)). If those for more libraries are full of them, the owner decides again |
| nobody but its author can keep it right | that is what the size means. [Chapter 20](../docs/TYPED_LIBRARY.md#20-how-it-is-built-and-how-it-is-tested) and the tools of B1 are there for whoever comes next, and [D0](#d0) (b) is the way back |
| loading takes too long for small scripts | check files instead ([T5](#t5)): then a program does not import the checker at all |
| readers do not get through the course | the text is the product, so it is mended before the library grows |
| its tests take too long in CI | the slow ones move to a job with a release build, such as the manual of `(patina proof)` has |
| nobody wants more after T5 | stop there. It is a typed Scheme without numbers, and chapters 2 to 8 |

## 8. Not verified

- Nobody has proved that the checker is right. There are tests, comparisons and attacks, and the last attack still found
  something ([§2](#2-goals-and-limits)).
- No person has read the course as a learner. The reader so far was a language model. So were the authors of the other
  three designs, and those who compared the four.
- Nobody has written a program with it for longer than an hour. What annoys on the third day is not known.
- Typed Racket was asked through a web service that checks and does not run. TypeScript was run in its playground.
- The code of the other three designs was not kept. What is said about them here was measured while it was there.
- All times are from one machine, an Apple M4 Pro.

## 9. Documents

**Changed together with this file:** `AGENTS.md` (list of plans), `PRD/README.md` (phase 4), `PRD/study/README.md`,
[`PROOF_PRD.md`](PROOF_PRD.md), whose bridge this is, and
[`macro/SYNTAX_CASE_DESIGN.md`](macro/SYNTAX_CASE_DESIGN.md#backward-compatibility) (what the checker will need then).

**When a stage lands:** its row in [§4](#stages) gets the pull request, and the manual changes with it.

This file goes to `PRD/ARCHIVE/` when the owner has decided about the later stages.
