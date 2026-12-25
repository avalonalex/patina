# A small prover that works like Lean 4: scope and plan

| | |
|---|---|
| Date | 2026-12-23, repository `main` at `2f1bf52c` |
| Status | **Built,** up to stage [L1](#l1), on 2026-12-24, and [K4](#k4) on the same day. The two stages that are left are [proposals](#stages), and none is begun without the owner |
| Manual | [`docs/PROOF_LIBRARY.md`](../docs/PROOF_LIBRARY.md) explains how Lean 4 works and how the library does the same. This file says what was to be built, in which order, and what had to be decided |
| Builds on | R7RS-small and SRFI 69. No Rust |
| Work items | [#1219](https://github.com/avalonalex/patina/issues/1219) and its sub-issues, one for each stage |

**Contents.** [1. Summary](#1-summary) · [2. Goals and limits](#2-goals-and-limits) · [3. Decisions for the
owner](#decisions) · [4. Stages](#stages) · [5. Rules for every stage](#5-rules-for-every-stage) · [6. Beside the
collector and the JIT](#6-beside-the-collector-and-the-jit) · [7. Risks](#7-risks) · [8. Not verified](#8-not-verified)
· [9. Documents](#9-documents)

**Ways to read.** *Owner:* [§1](#1-summary) and [§3](#decisions). *Somebody who builds a stage:* its row in
[§4](#stages), its issue, and the chapters of the design that the row names. "Chapter 7" always means a chapter of the
manual.

## 1. Summary

| Question | Answer | More |
|---|---|---|
| What is it? | A library, `(patina proof)`. You state a theorem and prove it, with a term or with tactics, and a small program checks the proof by the rules of Lean 4 | chapters 1, 2 |
| What is it for? | To understand Lean 4 by having one that can be read in an afternoon. The manual is the course and the library its second half | chapters 1–15 |
| What can it prove? | 48 theorems, from "p implies p" by way of `reverse (reverse xs) = xs` and Cantor's theorem to "p or not p". And a sorting procedure that is proved right and then runs as Scheme | chapters 14, 16 |
| Does it work? | Yes, in 3,900 lines of code. Patina's two backends, chibi and Gauche agree on every answer. Lean proves the same theorems, and Lean's own kernel accepts every declaration that our front end wrote for them. The other way round, our kernel checks theorems that Lean proved. A second kernel, which computes in another way, and a checker in Python give the same verdicts, but for a few answers that chapter 20 names | chapters 20, 23 |
| Is it library work? | Yes. It needs no change to the runtime, the compiler or the collector. Outside `lib/` it adds tests, scripts, one CI job and rows in lists | [§6](#6-beside-the-collector-and-the-jit) |
| What is left to do? | Nothing. The three stages that were proposed for later, S1, K4 and I1, are done as well | [§4](#stages) |
| What did the owner have to decide? | Which rules, which name, what it may be built on, what "proved" promises, and where it ends | [§3](#decisions) |

## 2. Goals and limits

**Goals.**

1. A reader who knows Scheme and no type theory can say afterwards what Lean's kernel, its elaborator and its tactics
   do, and why one may believe a theorem.
2. The part that must be right, the *kernel*, stays small enough to be read in an afternoon, beside Lean's. (Up to I1
   that meant 1,000 lines of code. See rule 6.)
3. Every theorem of the [ladder](../docs/PROOF_LIBRARY.md#16-the-ladder) is checked on four Scheme systems, and stands
   there in Lean as well.
4. A mistake in the kernel is noticed by the tests. That is itself tested, with mistakes that somebody thought of and
   with all the simple ones that a script can make.
5. Where this library and Lean 4.38 are given the same declaration, they give the same answer, apart from what appendix
   D lists.

**What it is not.**

- A tool for real mathematics. For that there is Lean.
- A way to prove things about Patina, or about Scheme programs that exist already. It goes the other way: from a
  function that is proved right to Scheme code. Proving Patina's macro hygiene is [another
  plan](macro/SYNTAX_CASE_DESIGN.md#deferred-mechanization-at-the-syntax-case-boundary-h5), and stays there. Types for
  Scheme programs as they are written are [a third one](TYPED_PRD.md). It can use a theorem from here as a fact.
- A guard against a program that wants to cheat in the same process ([D4](#d4)).

[Appendix D](../docs/PROOF_LIBRARY.md#d-what-is-left-out) lists what is missing compared with Lean.

<a id="decisions"></a>
## 3. Decisions for the owner

Only what is hard to change later. Everything else is decided in [chapter
17](../docs/PROOF_LIBRARY.md#17-decisions-and-their-reasons), with reasons, and may be changed by whoever builds a
stage. To decide, write "Decided YYYY-MM-DD" and the option in place of the recommendation.

On 2026-12-23 the owner decided [D2](#d2) and [D3](#d3) and gave the word to build the stages up to [L1](#l1). The other
three were not taken up one by one, so work went ahead on what was recommended. On 2026-12-24 the owner decided
[D5](#d5) as well.

| # | Question | Recommended or decided | Needed by |
|---|---|---|---|
| [D1](#d1) | Whose rules? | Lean 4.38's, a part of them | [K1](#k1) |
| [D2](#d2) | Where does it live, and under what name? | Decided: `(patina proof)`, bundled, marked as an experiment | [K0](#k0) |
| [D3](#d3) | What may it be built on? | Decided: portable Scheme only | [K0](#k0) |
| [D4](#d4) | What does "proved" promise? | What a fresh process has checked | [C1](#c1) |
| [D5](#d5) | Where does it end? | Decided: with [I1](#i1) | [E1](#e1), if the answer is (c), otherwise [L1](#l1) |

<a id="d1"></a>**D1. Whose rules?**

- **(a) The rules of Lean 4.38, without the parts in appendix D.** *For:* it is where Lean is going, and it is simpler
  than before: the kernel never looks into the proof of a theorem and never runs a proof. Every theorem, and nearly
  every refusal, can be compared with the real thing. *Against:* 4.38 is a release candidate, expected in January 2027.
  Books and most installed Leans still follow the older rules, so the text has to say where they differ. And Lean will
  change again. Then this library stays with the rules of 4.38, and whether it follows is decided in an issue.
- **(b) The rules of 4.37.1, the current release.** *For:* what the reader's own Lean does today. *Against:* old in a
  month, and the parts that go away are the hard ones to explain.
- **(c) A smaller theory:** one universe, a few fixed types, like the language of *The Little Typer*. *For:* a kernel of
  500 lines, and the gentlest course. *Against:* no `Prop`, no types of one's own, no quotients. One would learn
  something, but not how Lean works, and no theorem could be compared.

**Recommended: (a).** A change after [K1](#k1) means new proofs, new tests and new chapters.

<a id="d2"></a>**D2. Where does it live, and under what name?**

- **(a) `lib/patina/proof/`, with the names `(patina proof)` and `(patina proof …)`.** *For:* it works in every script
  without a flag. The tests that walk through `lib/` cover it. The [bundling
  policy](../docs/README.md#library-bundling-policy) allows Patina's own libraries. *Against:* once people use a name it
  is hard to take back, and every copy of Patina gets 3,000 more lines, 5% of `lib/`.
- **(b) A directory outside the bundle, at least until [L1](#l1).** *For:* no name is taken before it is settled, and
  nobody gets half a library. *Against:* until then every run needs `-A`, and one of the tests over `lib/` does not see
  it. `test-lib/`, where it would go, is meant for other people's libraries. And moving it later is one more pull
  request.
- **(c) A repository of its own.** *For:* it is portable, so other Schemes could use it. *Against:* a second project to
  look after, and Patina's CI would not run it.

**Decided 2026-12-23: (a)**, with a sentence in the library's header and in the README that names may change until
[L1](#l1) is finished. The kernel's file format gets a version number for the same reason.

<a id="d3"></a>**D3. What may it be built on?**

- **(a) R7RS-small and SRFI 69, nothing else.** *For:* four engines run every test and check each other, and there is
  nothing else to trust. That has already found mistakes. *Against:* it leaves speed unused: nothing in Rust, and
  nothing of Patina's own, not even `stack-exhausted?`.
- **(b) Patina's extensions where they exist, with a detour for other systems.** *For:* `stack-exhausted?` and, later,
  `heap-exhausted?` would stop a runaway check more gently than a count of steps. *Against:* two paths through the
  code, and what the other systems test is not what runs here.
- **(c) The slow parts in Rust.** *For:* much faster. By how much was not measured. (Compiled by Chez, the same Scheme
  source runs 70 to 130 times as fast.) *Against:* the code that must be right would move to where a reader of the
  library does not see it, and into the crates that the collector and the JIT are changing.

**Decided 2026-12-23: (a).** It leaves the other two open. A theorem of the ladder costs the kernel three milliseconds
on average today ([chapter 21](../docs/PROOF_LIBRARY.md#21-how-fast-it-is)).

<a id="d4"></a>**D4. What does "proved" promise?** In Patina, as in chibi, Gauche and Lean itself, a program can reach
around a library and put a false theorem into memory ([chapter 9](../docs/PROOF_LIBRARY.md#9-how-a-kernel-goes-wrong)).

- **(a) A theorem counts when a fresh process has checked its file.** In one process the library protects from mistakes,
  and from programs that keep to the Scheme report. *For:* it is true, it is what Lean's own project says about Lean,
  and it needs nothing from Patina. *Against:* one more step, and the answer in the REPL is not the last word. And it
  says only that the theorem follows from the definitions in its file. Whether the `Nat.add` in there is the usual one,
  a person has to see.
- **(b) No promise: a toy to learn from.** *For:* nothing to defend. *Against:* that promise is the interesting part of
  Lean.
- **(c) Make it hold in memory.** Keep programs away from every procedure behind `define-record-type` that
  `(scheme base)` and `(patina internal records)` hand out (`%record-set!`, `%make-record` and the others, also
  `%record-ref`, which only reads), and forbid assigning to imported names. *For:* more than Lean can say. *Against:*
  the last goes against a decision about R7RS §5.2 ([#406](https://github.com/avalonalex/patina/issues/406)), and it
  would hold in Patina only.

**Recommended: (a).**

<a id="d5"></a>**D5. Where does it end?**

- **(a) With [L1](#l1):** the library, the ladder, the course and the second check. The later stages are proposals, each
  to be taken or left. *For:* a clear end. *Against:* the library never sees a real theorem of Lean. Lean's kernel can
  check what ours has checked, and not the other way round.
- **(b) With [I1](#i1):** the kernel reads what Lean exports, checks `Nat.add_comm` as it stands in Lean, and takes part
  in the [Lean Kernel Arena](https://arena.lean-lang.org/). *For:* the strongest evidence there is, and something to
  show. *Against:* number literals, projections and "a record equals the record of its fields" become part of the
  kernel. For the first and the last we measured about 150 lines, all of them trusted. The kernel had 924 lines
  before, so it would pass the 1,000 of rule 6, and the owner would have to agree to a larger one.
- **(c) With [K3](#k3):** a kernel, and proofs written out in full. *For:* half the work, and all of the part that must
  be right. *Against:* nobody writes proofs like that, and tactics are the part of Lean that people see.

**Recommended: (a)**, and a look at (b) when L1 is done. **Decided 2026-12-24: (b)**, by the owner, with a kernel of
more than 1,000 lines. It has 1,050 now.

<a id="stages"></a>
## 4. Stages

"Lines" is what the stage brought, without comments and tests. It says how much there is to read.

| Stage | What | Lines | After | Chapters | Issue |
|---|---|---|---|---|---|
| [K0](#k0) ✓ | Universe levels, terms, and a place where four engines run the tests | 360 | [D2](#d2), [D3](#d3) | 3, 4 | [#1220](https://github.com/avalonalex/patina/issues/1220) |
| [K1](#k1) ✓ | The checker: typing, computing, comparing | 240 | K0, [D1](#d1) | 5, 6 | [#1221](https://github.com/avalonalex/patina/issues/1221) |
| [K2](#k2) ✓ | Inductive types | 260 | K1 | 7 | [#1222](https://github.com/avalonalex/patina/issues/1222) |
| [K3](#k3) ✓ | Quotients, axioms, and the report on them | 90 | K2 | 8 | [#1223](https://github.com/avalonalex/patina/issues/1223) |
| [G1](#g1) ✓ | Try to break it | tests | K3 | 9 | [#1224](https://github.com/avalonalex/patina/issues/1224) |
| [C1](#c1) ✓ | The second check, in a fresh process | 100 | K3, [D4](#d4) | 2, 9 | [#1225](https://github.com/avalonalex/patina/issues/1225) |
| [E1](#e1) ✓ | What you may leave out: the elaborator, `match`, recursion, the commands; the prelude | 1,070 | K3 | 1, 10, 12 | [#1226](https://github.com/avalonalex/patina/issues/1226) |
| [T1](#t1) ✓ | Tactics | 370 | E1 | 11, 13 | [#1227](https://github.com/avalonalex/patina/issues/1227) |
| [X1](#x1) ✓ | From a definition to Scheme code | 240 | E1, T1 | 14 | [#1228](https://github.com/avalonalex/patina/issues/1228) |
| [L1](#l1) ✓ | The ladder; the course moves to `docs/` | tests | T1, X1, G1, C1 | 15, 16, 18 | [#1229](https://github.com/avalonalex/patina/issues/1229) |

**Later, each a proposal of its own:**

| Stage | What | After | Issue |
|---|---|---|---|
| [S1](#s1) ✓ | Speed, and the inputs that explode. Built, with changes to chapters 5, 6, 17 and 21 | G1 | [#1230](https://github.com/avalonalex/patina/issues/1230) |
| [K4](#k4) ✓ | A second kernel, written differently. Built, with chapter 22 | G1 | [#1231](https://github.com/avalonalex/patina/issues/1231) |
| [I1](#i1) ✓ | Read real Lean proofs. Built, with chapter 23 | L1, [D5](#d5) | [#1232](https://github.com/avalonalex/patina/issues/1232) |

K0 to K3 are the trusted part and go one after the other. Then G1, C1 and E1 do not depend on each other. For the other
gaps in appendix D, such as type classes or nested types, no stage is planned. Each would need a theorem that somebody
wants to prove.

Each issue says what was taken from the prototype, what one knows about Lean afterwards, and when the stage is done.

<a id="k0"></a>**K0. Levels and terms.** The data of the kernel, and the one hard question about universe levels: are
these two always equal? It also lays the ground for all later stages, so that every test runs on four engines from the
first day. **Done:** `(patina proof kernel)` and `(patina proof core)` are in `lib/patina/proof/`, their tests in
`crates/patina-tests/tests/scheme/proof/`.

<a id="k1"></a>**K1. The checker.** The heart of it: typing, computing, comparing. After this stage one can check a
proof of "p implies p". Data types are still axioms, and nothing computes with them. **Done.**

<a id="k2"></a>**K2. Inductive types.** From the declaration of a type the kernel makes its recursor, which is recursion
and induction in one. Most ways to prove `False` begin here, so each guard comes with a proof of `False` that gets
through without it. **Done:** the tests are 152 declarations to accept, 113 to refuse for a stated reason, 14 proofs of
`False`, and the recursors of ten types.

<a id="k3"></a>**K3. Quotients and axioms.** Four constants that Lean's kernel knows, and the report on what a theorem
rests on. Then the trusted part is complete, and "p or not p" can be proved from Lean's three axioms. **Done:** the
trusted part is complete, and so are its tests: 164 declarations to accept, 116 to refuse, and 15
proofs of `False`.

<a id="g1"></a>**G1. Try to break it.** Before anybody relies on the kernel, somebody tries to prove `False` with it:
with damaged copies, with declarations changed at random, with a checker in another language, with Lean's own kernel as
the judge, and with a day of attacks. **Done:** the tools are in `scripts/proof/`, and what was tried is in
[#1224](https://github.com/avalonalex/patina/issues/1224).

<a id="c1"></a>**C1. The second check.** A theorem goes into a file, and a fresh process checks it with the kernel and
nothing else. That is what "proved" means ([D4](#d4)), so the stage also makes the program with which a user does it.
**Done:** the program is `check-file` in `(patina proof file)`. It also names the definitions of the prelude that a file
has in another form.

<a id="e1"></a>**E1. What you may leave out.** Proofs that one would want to write: implicit arguments, `match`,
recursion, the commands, and a prelude. None of it has to be right, because the kernel checks what comes out.
**Done:** `(patina proof)` and `(patina proof elab)`.

<a id="t1"></a>**T1. Tactics.** The part of Lean that people see. A tactic is a Scheme procedure, so a user can write
one. **Done:** `(patina proof tactic)`, with the ladder of 48 theorems as its test.

<a id="x1"></a>**X1. From a definition to Scheme code.** Types and proofs disappear, and a program is left. A sorting
procedure is proved right and then sorts. **Done:** `(patina proof extract)`. The kernel does not check this step, so
its tests compare the programs with what the kernel computes.

<a id="l1"></a>**L1. The library.** The ladder of theorems, the answers to the exercises, and the examples of the design
document in CI. The document moves to `docs/` as manual and course, after somebody who had not seen it has read it and
done the exercises. **Done.** The reader was a language model that knew nothing of the work before. It did all the
exercises, was stopped in nine places, and those are mended. The prototype is gone, since the library has replaced it.

<a id="s1"></a>**S1. Speed, and the inputs that explode.** Two cures for inputs that took twice as long with each step,
a chain of `let` and products with their factors swapped, and two changes that make the rest faster. **Done** at the
owner's word of 2026-12-24. The good declarations take 19% less time than before and long computations 24%, for 77 more
lines in the kernel. No verdict has changed, except that some things are accepted now on which the kernel gave up
before. Two earlier versions passed every test and were taken back, after attacks on them had found a right definition
that the first refused and a long statement on which the second gave up. [Chapter
17](../docs/PROOF_LIBRARY.md#remembering) tells of that, and says what the kernel remembers and why it is safe. [Chapter
21](../docs/PROOF_LIBRARY.md#what-made-it-faster) says what each change brought.

<a id="k4"></a>**K4. A second kernel.** It computes with Scheme closures in place of substitution, and it is the
second opinion in the tests. **Done** at the owner's word of 2026-12-24: the kernel is in
[`scripts/proof/second/`](../scripts/proof/second/), `compare_kernels.py` puts random questions to both kernels,
`mutate.py --second` plants mistakes in this one, and [chapter 22](../docs/PROOF_LIBRARY.md#22-a-second-kernel)
explains it.

<a id="i1"></a>**I1. Real Lean proofs.** The other direction, from our kernel to Lean's, exists already. This stage
reads what Lean exports, so that `Nat.add_comm` is checked as it stands in Lean, and Lean's own test cases with it.
**Done** at the owner's word of 2026-12-24. The kernel learned number literals, projections, "a record equals the record
of its fields", types with one element, and casts that wait for their proof: 126 lines. `lean.scm` reads the files,
[`export.lean`](../scripts/proof/export.lean) writes them, and [chapter
23](../docs/PROOF_LIBRARY.md#23-reading-leans-own-proofs) explains both. Left out on purpose: built-in arithmetic,
strings, and types that are mutual or nested. Where a file needs one of these, the answer is "I do not know".

## 5. Rules for every stage

1. **What Lean does is looked up,** by running it or in its source at a named version. Not from memory, and not from a
   blog.
2. **A rule that refuses comes with a test that fails when the rule is taken out.** For a guard of the kernel that is a
   complete proof of `False`, where one is known.
3. **Everything runs on four engines** and prints the same.
4. **Code and chapter change together.** `scripts/proof/check_document.py` runs every example of the text and looks up
   every excerpt, and CI runs it.
5. **Lean's names,** so that what is learned here can be typed there.
6. **The kernel gets a line only for a reason that is written down.** The limit was 1,000 lines of code, and the owner
   agreed to more for I1. It has 1,050. Whoever wants to add to that takes something out, or asks.
7. **A mistake in the kernel is an issue before it is a fix,** and its proof of `False` joins the gallery.

**Tests outside `lib/`.** The corpora and the ladder become SRFI 64 files in `crates/patina-tests/tests/scheme/proof/`,
so that the existing lanes run them. CI runs those through `cargo test`, which compiles with all checks on and little
optimization (measured 2026-12-23, whole process):

| | release, VM | CI's test build, VM | CI's test build, tree-walker |
|---|---|---|---|
| load the library and check the prelude | 0.29 s | 0.50 s | 1.5 s |
| good corpus, 164 declarations | 0.17 s | 0.37 s | 1.5 s |
| the whole ladder | 0.84 s | 2.1 s | 9.8 s |

The stress lane runs the suite a second time. The examples of the manual have a job of their own, which has a release
build, chibi and Gauche together. (A plain `cargo build` leaves the VM without optimization. There the ladder takes half
a minute on each backend, but no lane runs these files with it.) The same job runs `scripts/proof/check_kernel.py`: the
gallery, the planted mistakes, the second kernel and the Python checker. Before a pull request that touches the kernel
one command is run by hand, `scripts/proof/mutate.py --all`, a quarter of an hour, for every simple mistake.

## 6. Beside the collector and the JIT

**It is library work.** Outside `lib/patina/proof/` the stages add tests and scripts and change a few lists:

| File | What | Who else edits it |
|---|---|---|
| `crates/patina-tests/tests/scheme/proof/` | the test files | nobody |
| `crates/patina-repl/tests/` | in C1, one new Rust test, which starts two processes | nobody |
| `crates/patina-tests/tests/scheme_suite.rs` | a row for each test file | collector, seldom |
| `crates/patina-tests/tests/upstream_srfi_suites.rs` | a row for each library file | collector, seldom |
| `scripts/run_suite_oracles.sh` | four lines, once, so that chibi and Gauche find the library | seldom |
| `scripts/` | in G1 the tools that attack the kernel, in L1 `check_document.py` and the second kernel | nobody |
| `docs/TEST_ORGANIZATION.md`, `AGENTS.md` | a line each | collector, often: keep the change to that line |
| `README.md`, `docs/` | a sentence in K0 and in L1; in L1 the design document | seldom |
| `.github/workflows/ci.yml` | one job, in L1 | collector, often: do it last |

Not touched: `PRD/GC_PRD.md`, the collector's scripts, its benchmark set, and every existing file in `crates/` apart
from the two tables.

**What the other work means for this one.** Records became smaller objects on the day this was written, with the
collector's stage 5d.5 ([#1209](https://github.com/avalonalex/patina/pull/1209)). The times in the design were measured
with it, and the kernel is as fast as before. The [plan for the JIT](JIT_PRD.md) begins with a faster interpreter, in
which `let` is compiled in place. That should help, and it changes nothing in what the kernel does. A pull request that
touches `lib/` waits 20 to 40 minutes for CI, most of it for Miri, which has nothing to do with it.

**What this one could give back.** A program that does nothing but call, compare and allocate, and that somebody would
like to be faster. It is offered as a benchmark when the collector's stages no longer pin their figures.

## 7. Risks

| If | Then |
|---|---|
| Lean 4.38 comes out with a rule changed | the kernel follows ([D1](#d1)). G1 compares it with 4.38.0 itself, so no stage has to wait |
| somebody proves `False` | everything stops until it is understood. That is what G1 is for, and why the kernel is small |
| the second kernel or the Python checker disagrees with the first in a new place | find out which is right by Lean's rules before anything is merged |
| the kernel grows past its 1,050 lines | take something out. If that is not possible, the idea of the afternoon has failed, and the owner decides again |
| readers do not get through | the text is the product, so it is mended before the library grows |
| nobody wants more after K3 | stop there. The kernel and nine chapters are worth having by themselves |
| Patina changes and breaks it | then a portable program found a mistake in Patina, which is worth an issue |

## 8. Not verified

- No person has read the document as a learner yet. The reader of L1 was a language model.
- The cases of the Lean Kernel Arena were run by hand on 2026-12-24, and are not in the repository. If Lean's format or
  its rules change, nobody notices until somebody runs them again.
- Nobody has proved this kernel right. Tests and comparisons are all there is.
- What `Quot`, `PUnit` and `PProd` look like in the final 4.38.0. The text follows release candidate 2.
- All times are from one machine, an Apple M4 Pro.

## 9. Documents

**Changed together with this file:** `AGENTS.md` (list of plans), `PRD/README.md` (phase 7), `PRD/study/README.md`, and
a sentence in `PRD/macro/SYNTAX_CASE_DESIGN.md` that tells the two plans apart.

**When a stage lands:** its row in [§4](#stages) gets the pull request, and its chapter the final names.

This file goes to `PRD/ARCHIVE/` when the owner has decided about the later stages.
