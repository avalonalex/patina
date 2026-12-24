# Types for Scheme programs, as a library: scope and plan

| | |
|---|---|
| Date | 2026-12-24, repository `main` at `2df2f26e` |
| Status | **Proposed.** There is a design, and a prototype that runs. Nothing is in `lib/`, and no stage is begun without the owner |
| Design | [`PRD/typed/TYPED_DESIGN.md`](typed/TYPED_DESIGN.md) is a course in how type checkers work, up to types that mention values, and the design of this one. This file says what is to be built, in which order, and what has to be decided |
| Prototype | [`PRD/study/typed/`](study/typed/): the library, its tests, and the other designs that were tried |
| Builds on | R7RS-small. No Rust, and no `syntax-case`. Only lemmas need [`(patina proof)`](../docs/PROOF_LIBRARY.md) |
| Work items | TRACKING and its sub-issues, one for each stage |

**Contents.** [1. Summary](#1-summary) · [2. Goals and limits](#2-goals-and-limits) · [3. Decisions for the
owner](#decisions) · [4. Stages](#stages) · [5. Rules for every stage](#5-rules-for-every-stage) · [6. Beside the
collector and the JIT](#6-beside-the-collector-and-the-jit) · [7. Risks](#7-risks) · [8. Not verified](#8-not-verified)
· [9. Documents](#9-documents)

**Ways to read.** *Owner:* [§1](#1-summary) and [§3](#decisions). *Somebody who builds a stage:* its row in
[§4](#stages), its issue, and the chapters of the design that the row names. "Chapter 7" always means a chapter of the
design.

## 1. Summary

| Question | Answer | More |
|---|---|---|
| What is it? | A library, `(patina typed)`. You write `typed` around a piece of Scheme, and above a procedure a line with its type. A checker reads the code before it runs, and refuses it if something can go wrong. What it accepts runs as ordinary Scheme, and the types are gone | chapters 1, 5 |
| What is it for? | To find mistakes in Scheme programs before they run. And to understand types, by having a checker that can be read. The design is the course, and the library its second half | chapters 1–15 |
| Has it dependent types? | Yes, in two steps. A type can mention values: "an index below the length of `v`", "a list for which my own `sorted?` says yes". The checker settles such conditions by adding up inequalities. Where that is not enough, a theorem of `(patina proof)` does it, and there the types are those of Lean | chapters 9, 12, 15 |
| Does Scheme have to change? | No. `typed` is a macro that uses its text twice, once as data for the checker and once as code. `syntax-rules` is enough. The roadmap used to say that types have to wait for `syntax-case`, and they do not | chapters 16, 18 |
| Does it work? | Yes. The prototype runs on Patina's two backends, on chibi and on Gauche, with the same answers. It accepts four existing libraries as they are: a heap sort, a vector editor, a list library and a bit vector. Their 365 lines of code needed 29 type lines | chapters 17, 20 |
| What can it not do? | It does not know whether a program ends, or whether it does what you meant. What it cannot see it refuses, and then you write a test. And nobody has proved that the checker is right | chapter 17 |
| What does it cost? | Nothing when the program runs. Before that, a third of a second to load the checker | chapter 21 |
| What is there to decide? | Which programs get types, how far the types go, what happens in doubt, what is promised at the border with other code, where the library lives, and where it ends | [§3](#decisions) |

## 2. Goals and limits

**Goals.**

1. A Scheme program that exists can get types as it is. Only type lines are added, and they can stand in a file of their
   own.
2. What is accepted keeps the [promise](typed/TYPED_DESIGN.md#17-how-a-checker-goes-wrong): no call of something that is
   no procedure, no argument of a wrong kind, no index out of range, no division by zero, no variable used before it is
   defined. The tests hunt for programs that break it.
3. The checker always answers, and a Scheme programmer who has read four chapters understands the answer.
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

**What earlier plans wanted.** Phase 4 of the [roadmap](README.md#phase-4-gradual-typing) and a [paper of
2025](ARCHIVE/UNIQUE_FEATURES_ANALYSIS.md) hoped for four things: the notation of Typed Racket, types found by the
machine as in ML, guards at the border, and faster code. This plan has the first and the third. It finds types inside of
procedures in another way, because the way of ML does not fit Scheme ([D1](#d1)). And it leaves speed to the
[JIT](JIT_PRD.md). To drop the machine's own tests one would have to believe a checker that nobody has proved right, and
then a mistake in it would no longer be an error message, but a read of somebody else's memory.

<a id="decisions"></a>
## 3. Decisions for the owner

Only what is hard to change later. Everything else is decided in [chapter
18](typed/TYPED_DESIGN.md#18-decisions-and-their-reasons), with reasons, and may be changed by whoever builds a stage.
To decide, write "Decided YYYY-MM-DD" and the option in place of the recommendation.

| # | Question | Recommended | Needed by |
|---|---|---|---|
| [D1](#d1) | Which programs get types? | Scheme programs as they are | [T0](#t0) |
| [D2](#d2) | How far do the types go? | Conditions about values, with lemmas for the rest | [T4](#t4) |
| [D3](#d3) | What happens in doubt? | The program is refused, and one writes a test | [T1](#t1) |
| [D4](#d4) | What is promised where other code begins? | Nothing, except where one asks for a guard | [T7](#t7) |
| [D5](#d5) | Where does it live, and under what name? | `(patina typed)`, bundled, marked as an experiment | [T0](#t0) |
| [D6](#d6) | Where does it end? | With [L1](#l1) | [T0](#t0), if the answer is (b), otherwise [L1](#l1) |

<a id="d1"></a>**D1. Which programs get types?**

- **(a) Scheme programs as they are.** Lists with different things in them, variables that are `#f` or a string,
  `(if (pair? x) ...)`. *For:* such programs exist, 59,000 lines of them in `lib/` alone. What has been checked is still
  plain Scheme, and runs everywhere. *Against:* the checker has to know all of Scheme, and has 4,700 lines because of
  that. It cannot find the types of parameters by itself, so what others call needs a type line.
- **(b) A small typed language with parentheses,** as [Coalton](https://coalton-lang.github.io/) is for Common Lisp:
  each expression has one type, and the machine finds all of them. *For:* the theory has been settled since 1982, a
  checker has a few hundred lines, and nobody has to write a type. *Against:* no existing program is written in it. One
  would learn how ML works, and less about Scheme.
- **(c) Programs in the language of `(patina proof)`,** which its `extract` turns into Scheme. *For:* it is there, and
  nothing can be trusted more. *Against:* one writes Lean then, not Scheme. Each procedure must be seen to end, and
  nothing is assigned, read or printed.

**Recommended: (a),** with a bridge to (c) for single facts. It cannot be changed later: everything rests on it.

<a id="d2"></a>**D2. How far do the types go?**

- **(a) Up to conditions about values.** The result of a procedure can depend on its arguments, a vector's length can
  stand in a type, and so can a test of the program itself. What the machine cannot see, a lemma can say. *For:* without
  it an accepted program can still fail at every `vector-ref`. And this is the way from everyday types to those of Lean,
  which is what the course is about. *Against:* a fifth of the code, and more that can be wrong. A complaint about a
  condition is harder to read than one about a string.
- **(b) No values in types,** as in TypeScript. *For:* a smaller library, simpler messages. *Against:* no dependent
  types, and `vector-ref` can still fail in an accepted program.
- **(c) Any program in a type,** as in Lean. *For:* everything can be said. *Against:* then checking means proving, and
  each use of a list needs a proof that somebody has to write. And with programs that may run for ever, an endless loop
  would prove anything.

**Recommended: (a).** The stages up to [T3](#t3) are (b), and useful by themselves. So this can be decided when T3 is
there.

<a id="d3"></a>**D3. What happens in doubt?** That is, when the checker cannot see that something is right, and it may
be right all the same.

- **(a) The program is refused.** One writes `(assert test)`, a more exact type line, or `(trust e type)`. *For:*
  "accepted" has one meaning. The test stands where the next reader sees it. *Against:* right programs are refused, and
  that is a nuisance.
- **(b) It is a warning, and the program runs.** *For:* one can begin with any program. *Against:* warnings that are
  often wrong are soon not read, and then the right ones are not read either.
- **(c) The checker puts in a test by itself.** *For:* every program runs, and nothing wrong happens. *Against:* a
  program can stop at a place where nothing stands, and it can be slow for no visible reason. What runs is no longer
  what one wrote.

**Recommended: (a).** To see what a refused program does, one writes `begin` in place of `typed`.

<a id="d4"></a>**D4. What is promised where other code begins?** Untyped code can call a typed procedure with a wrong
argument.

- **(a) Nothing by itself; guards on request.** With `(typed (export f) ...)` each value that comes in through `f` is
  looked at. *For:* it costs nothing where nobody needs it, and one sees where it is. *Against:* without `export` a
  wrong value gets in, and the error comes later, somewhere inside, as it does without types.
- **(b) Guards everywhere,** as in Typed Racket. *For:* inside, the types are true whatever others do. *Against:* mixed
  programs have become many times slower where this was
  [measured](typed/TYPED_DESIGN.md#16-typed-code-meets-other-code). And a procedure or a vector behind a guard is not
  the same object any more.
- **(c) No guards at all,** as in TypeScript. *For:* 230 lines less. *Against:* a library could not protect its door.

**Recommended: (a).**

<a id="d5"></a>**D5. Where does it live, and under what name?**

- **(a) `lib/patina/typed/`, with the names `(patina typed)` and `(patina typed …)`,** marked as an experiment like
  `(patina proof)`. *For:* it works in every script without a flag, and CI runs its tests. The [bundling
  policy](../docs/README.md#library-bundling-policy) allows Patina's own libraries. *Against:* 4,700 more lines in every
  copy, 8% of `lib/`. And once people use a name it is hard to take back.
- **(b) It stays in `PRD/study/typed/`,** as the companion of the course. *For:* nothing to look after, and nothing
  promised. *Against:* CI does not run it, so it will stop working one day, and nobody will notice.
- **(c) A repository of its own.** *For:* it is portable, and people with other Schemes could use it. *Against:* a
  second project to look after. The lemmas come from here, and so do the programs that it is tried on.

**Recommended: (a).**

<a id="d6"></a>**D6. Where does it end?**

- **(a) With [L1](#l1):** the library, the course in `docs/`, and types for a few of Patina's own libraries. What comes
  after are proposals, each to be taken or left. *For:* a clear end, and something that is used. *Against:* most of
  `lib/` stays without types.
- **(b) With what there is now:** the design, the course and the prototype, and no stage. *For:* no more work, and the
  course is worth having by itself. *Against:* as in [D5](#d5) (b). And a checker that nobody runs finds no mistakes.
- **(c) With types for all bundled libraries,** checked in CI. *For:* only then does it find mistakes in what Patina
  ships. *Against:* thousands of type lines for other people's code, much of which changes lists in place, which typed
  code cannot do.

**Recommended: (a).**

<a id="stages"></a>
## 4. Stages

The prototype works as a whole. A stage takes a part of it into `lib/`, with its tests on four systems and its chapters.
"Lines" is what the part has now, without comments and tests. It says how much there is to read.

| Stage | What | Lines | After | Chapters | Issue |
|---|---|---|---|---|---|
| [T0](#t0) | Types as sets of values, and how one writes them | 820 | [D1](#d1), [D5](#d5) | 2, 19 | |
| [T1](#t1) | The checker for everyday types | 1,480 | T0, [D3](#d3) | 3–7 | |
| [T2](#t2) | A type for everything in standard Scheme; macros | 570 | T1 | 4, 19 | |
| [T3](#t3) | `typed` and `use` in a program | 260 | T2 | 1, 16 | |
| [T4](#t4) | Numbers: conditions in types | 560 | T1, [D2](#d2) | 9, 10 | |
| [T5](#t5) | Loops, and procedures without a type line | 290 | T4 | 5, 8, 11 | |
| [T6](#t6) | Files and libraries | 320 | T2 | 19 | |
| [T7](#t7) | Guards at the border | 230 | T3, [D4](#d4) | 16 | |
| [T8](#t8) | Your own tests in types, computed types, lemmas | 170 | T5 | 12, 13, 15 | |
| [B1](#b1) | Try to break it | tests | T8 | 17 | |
| [L1](#l1) | Types for some of Patina's libraries; the course moves to `docs/` | tests | B1, T6, T7 | 14, 20, 21 | |

**Later, each a proposal of its own:**

| Stage | What | After |
|---|---|---|
| [C1](#c1) | A type that looks: `(cast e T)`, and guards around imports | T7 |
| [W1](#w1) | The checker writes the type lines | L1 |
| [K1](#k1) | The kernel of `(patina proof)` checks the checker's reasons | L1 |
| [E1](#e1) | `patina --check FILE`, and an editor that shows the complaints | T6 |
| [S1](#s1) | A faster start | L1 |
| [P1](#p1) | Types for more of the bundled libraries | L1 |

<a id="t0"></a>**T0. Types as sets.** What is in both of two types, in one or the other, in the first and not in the
second. Notation in and out, with types that contain themselves. It also lays the ground for all later stages, so that
every test runs on four systems from the first day.

<a id="t1"></a>**T1. The checker.** The heart of it: what comes out of an expression, and what a test tells. Records,
unions, `(All (A) ...)`. After this stage `check-forms` finds the mistakes of chapters 1 to 7.

<a id="t2"></a>**T2. All of standard Scheme.** A type for each of its 294 procedures and an expander for `syntax-rules`.
A wrong entry in this table is a hole in everything, so each is compared with what the real procedures do.

<a id="t3"></a>**T3. `typed`.** The macro, and what makes it safe: a name in the text means what the program means by
it, not what the checker thinks. From here on a program can use the library. It is what most languages offer that have
types: no numbers yet.

<a id="t4"></a>**T4. Numbers.** `(i : Natural where (< i (vector-length v)))`. The method is of 1826: add up
inequalities until a contradiction comes out. Each answer is recomputed from its certificate.

<a id="t5"></a>**T5. Loops.** The checker guesses what the variables of a loop hold, and then checks the guess. This is
what makes type lines inside of procedures unnecessary.

<a id="t6"></a>**T6. Files.** A checker that reads a file without running it, sees its imports, and says line and
column. Type lines can stand in a file next to it, so that other people's code can be checked as it is.

<a id="t7"></a>**T7. Guards.** What comes in through an exported procedure is looked at, and an error says who is to
blame.

<a id="t8"></a>**T8. Beyond adding up.** `sorted?` in a type. A type for `format` that depends on the string. And a
theorem of `(patina proof)` that the checker uses as a fact.

<a id="b1"></a>**B1. Try to break it.** Checkers with one rule weakened, each with a program that gets through. Programs
changed at random, by the thousand. Every rule asked about every value of a small world. Libraries with a mistake put
in. And days of attacks by somebody who wants to win. All of this exists for the prototype; the stage makes tools of it
that others can run, and begins again when the parts are in their places.

<a id="l1"></a>**L1. The library.** Type files for some of Patina's own libraries, the examples of the course in CI, and
the course in `docs/`, after somebody who had not seen it has read it and done the exercises.

<a id="c1"></a>**C1. A type that looks.** A guard is a test made from a type. `(cast e T)` would use one inside a
program, for example on what `read` returns. The same for imports: a library without types, with a guard around each
procedure in place of `believe`.

<a id="w1"></a>**W1. The checker writes the type lines.** "`f` needs a type line. This one would be accepted: ...". One
of the other designs finds nearly all types by itself, by running the program on sets of values
([study](study/typed/README.md#other-designs)). Used for suggestions, it could be as wrong as it likes.

<a id="k1"></a>**K1. Reasons.** For each yes the checker writes down why, and the kernel of `(patina proof)` checks it.
Then the parts that search need not be trusted. It has been tried as a design of its own
([study](study/typed/README.md#other-designs)), and it works, with 1,500 lines that still have to be believed.

<a id="e1"></a>**E1. `patina --check FILE`.** The checker for files behind a flag of the command line. The first change
outside `lib/`.

<a id="s1"></a>**S1. A faster start.** Most of the third of a second goes into reading and compiling the library itself.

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
8. **The core stays below 5,000 lines.** What makes it longer replaces something, or becomes a library of its own.

## 6. Beside the collector and the JIT

**It is library work.** Outside `lib/patina/typed/` the stages add tests and scripts and change a few lists:

| File | What | Who else edits it |
|---|---|---|
| `crates/patina-tests/tests/scheme/typed/` | the test files | nobody |
| `crates/patina-tests/tests/scheme_suite.rs` | a row for each test file | collector, seldom |
| `crates/patina-tests/tests/upstream_srfi_suites.rs` | a row for each library file | collector, seldom |
| `scripts/typed/` | the tools of B1, and the script that checks the text | nobody |
| `docs/TEST_ORGANIZATION.md`, `AGENTS.md`, `README.md` | a line each | collector, often: keep the change to that line |
| `.github/workflows/ci.yml` | in L1 one job, or a step in the job of `(patina proof)` | collector, often: do it last |

**What the other work means for this one.** Nothing here depends on how the collector works. A faster interpreter
([plan](JIT_PRD.md)) would shorten the start, which is what one notices most.

**`syntax-case`,** when it comes ([design](macro/SYNTAX_CASE_DESIGN.md)), changes one thing: the checker reads
`syntax-rules` with an expander of its own, and cannot run a macro that is a program. Such a macro has to be refused, or
the system asked for its expansion.

**What this one gives back.** A program that calls, compares and allocates, and does little else. And mistakes that it
finds on the way: [#1285](https://github.com/avalonalex/patina/issues/1285) and
[#1286](https://github.com/avalonalex/patina/issues/1286) so far.

## 7. Risks

| If | Then |
|---|---|
| somebody finds an accepted program that fails | rule 1. The machine still tests for itself, so the program stops with an error, and nothing worse happens |
| such programs are found again and again | then the promise is not true. The words in the README get weaker, or [K1](#k1) is taken up |
| right programs are refused too often | see what the type files of L1 needed. If they are full of `believe`, the owner decides again |
| the checker grows past 5,000 lines | something leaves. The first candidates are guards and computed types |
| loading takes too long for small scripts | check files instead ([T6](#t6)): then a program does not import the checker at all |
| readers do not get through the course | the text is the product, so it is mended before the library grows |
| nobody wants more after T3 | stop there. It is a small typed Scheme without numbers, and eight chapters |

## 8. Not verified

- Nobody has proved that the checker is right. There are tests, comparisons and attacks.
- No person has read the course as a learner. The reader so far was a language model.
- Nobody has written a program with it for longer than an hour. What annoys on the third day is not known.
- Typed Racket was asked through a web service that checks and does not run. TypeScript was run in its playground.
- All times are from one machine, an Apple M4 Pro.

## 9. Documents

**Changed together with this file:** `AGENTS.md` (list of plans), `PRD/README.md` (phase 4), `PRD/study/README.md`,
[`PROOF_PRD.md`](PROOF_PRD.md), whose bridge this is, and
[`macro/SYNTAX_CASE_DESIGN.md`](macro/SYNTAX_CASE_DESIGN.md#backward-compatibility) (what the checker will need then).

**When a stage lands:** its row in [§4](#stages) gets the pull request, and its chapters the final names. With L1 the
design moves to `docs/`, and the prototype is removed.

This file goes to `PRD/ARCHIVE/` when the owner has decided about the later stages.
