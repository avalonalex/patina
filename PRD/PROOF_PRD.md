# A small prover that works like Lean 4: scope and plan

| | |
|---|---|
| Date | 2026-12-23, repository `main` at `7a519b49` |
| Status | **Proposed.** The five decisions in [§3](#decisions) are open. A [prototype](study/proof/) does everything up to stage [L1](#l1) |
| When | Any time. Nothing here waits for the collector or the JIT, and nothing there waits for this |
| Design | [`PRD/proof/PROOF_DESIGN.md`](proof/PROOF_DESIGN.md) explains how Lean 4 works and how the library does the same. This file says what is to be built, in which order, and what has to be decided |
| Builds on | R7RS-small and SRFI 69. No Rust |
| Work items | [TRACKING] and its sub-issues, one for each stage |

**Contents.** [1. Summary](#1-summary) · [2. Goals and limits](#2-goals-and-limits) · [3. Decisions for the
owner](#decisions) · [4. Stages](#stages) · [5. Rules for every stage](#5-rules-for-every-stage) · [6. Beside the
collector and the JIT](#6-beside-the-collector-and-the-jit) · [7. Risks](#7-risks) · [8. Not verified](#8-not-verified)
· [9. Documents](#9-documents)

**Ways to read.** *Owner:* [§1](#1-summary) and [§3](#decisions). *Somebody who builds a stage:* its row in
[§4](#stages), its issue, and the chapters of the design that the row names. "Chapter 7" always means a chapter of the
design document.

## 1. Summary

| Question | Answer | More |
|---|---|---|
| What is it? | A library, `(patina proof)`. You state a theorem and prove it, with a term or with tactics, and a small program checks the proof by the rules of Lean 4 | chapters 1, 2 |
| What is it for? | To understand Lean 4 by having one that can be read in an afternoon. The design document is the course and the library its second half | chapters 1–15 |
| What can it prove? | 48 theorems, from "p implies p" by way of `reverse (reverse xs) = xs` and Cantor's theorem to "p or not p". And a sorting procedure that is proved right and then runs as Scheme | chapters 14, 16 |
| Is that a plan or does it work? | It works, in a prototype of 2,700 lines of code. Patina's two backends, chibi and Gauche agree on every answer. Lean proves the same theorems, and Lean's own kernel accepts every declaration that our front end wrote for them. A second kernel, which computes in another way, and a checker in Python give the same verdicts, but for a few answers that chapter 20 names | chapter 20 |
| Is it library work? | Yes. It needs no change to the runtime, the compiler or the collector. Outside `lib/` it adds tests and rows in lists | [§6](#6-beside-the-collector-and-the-jit) |
| What is left to do? | To bring the prototype into `lib/` in parts small enough to be read, each with its tests and its chapter | [§4](#stages) |
| What must the owner decide? | Which rules, which name, what it may be built on, what "proved" promises, and where it ends | [§3](#decisions) |

## 2. Goals and limits

**Goals.**

1. A reader who knows Scheme and no type theory can say afterwards what Lean's kernel, its elaborator and its tactics
   do, and why one may believe a theorem.
2. The part that must be right, the *kernel*, stays under 1,000 lines of code and can be read beside Lean's.
3. Every theorem of the [ladder](proof/PROOF_DESIGN.md#16-the-ladder) is checked on four Scheme systems, and stands
   there in Lean as well.
4. A mistake in the kernel is noticed by the tests. That is itself tested, with mistakes that somebody thought of and
   with all the simple ones that a script can make.
5. Where this library and Lean 4.38 are given the same declaration, they give the same answer, apart from what appendix
   D lists.

**What it is not.**

- A tool for real mathematics. For that there is Lean.
- A way to prove things about Patina, or about Scheme programs that exist already. It goes the other way: from a
  function that is proved right to Scheme code. Proving Patina's macro hygiene is [another
  plan](macro/SYNTAX_CASE_DESIGN.md#deferred-mechanization-at-the-syntax-case-boundary-h5), and stays there.
- A guard against a program that wants to cheat in the same process ([D4](#d4)).

[Appendix D](proof/PROOF_DESIGN.md#d-what-is-left-out) lists what is missing compared with Lean.

<a id="decisions"></a>
## 3. Decisions for the owner

Only what is hard to change later. Everything else is decided in
[chapter 17](proof/PROOF_DESIGN.md#17-decisions-and-their-reasons), with reasons, and may be changed by whoever builds a
stage. To decide, write "Decided YYYY-MM-DD" and the option in place of the recommendation.

| # | Question | Recommended | Needed by |
|---|---|---|---|
| [D1](#d1) | Whose rules? | Lean 4.38's, a part of them | [K1](#k1) |
| [D2](#d2) | Where does it live, and under what name? | `(patina proof)`, bundled, marked as an experiment | [K0](#k0) |
| [D3](#d3) | What may it be built on? | Portable Scheme only | [K0](#k0) |
| [D4](#d4) | What does "proved" promise? | What a fresh process has checked | [C1](#c1) |
| [D5](#d5) | Where does it end? | With [L1](#l1) | [L1](#l1) |

<a id="d1"></a>**D1. Whose rules?**

- **(a) The rules of Lean 4.38, without the parts in appendix D.** *For:* it is where Lean is going, and it is simpler
  than before: the kernel never looks into the proof of a theorem and never runs a proof. Every theorem, and nearly
  every refusal, can be compared with the real thing. *Against:* 4.38 is a release candidate, expected in January 2027.
  Books and most installed Leans still follow the older rules, so the text has to say where they differ.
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
- **(b) A directory outside the bundle.** *For:* it can change or go without notice. *Against:* every run needs `-A`,
  and the tests over `lib/` do not see it.
- **(c) A repository of its own.** *For:* it is portable, so other Schemes could use it. *Against:* a second project to
  look after, and Patina's CI would not run it.

**Recommended: (a)**, with a sentence in the library's header and in the README that names may change until [L1](#l1) is
finished. The kernel's file format gets a version number for the same reason.

<a id="d3"></a>**D3. What may it be built on?**

- **(a) R7RS-small and SRFI 69, nothing else.** *For:* four engines run every test and check each other, and there is
  nothing else to trust. That has already found mistakes. *Against:* it leaves speed unused: nothing in Rust, and
  nothing of Patina's own, not even `stack-exhausted?`.
- **(b) Patina's extensions where they exist, with a detour for other systems.** *For:* `stack-exhausted?` and, later,
  `heap-exhausted?` would stop a runaway check more gently than a count of steps. *Against:* two paths through the
  code, and what the other systems test is not what runs here.
- **(c) The slow parts in Rust.** *For:* perhaps ten times as fast. *Against:* the code that must be right would move to
  where a reader of the library does not see it, and into the crates that the collector and the JIT are changing.

**Recommended: (a).** It leaves the other two open. A theorem costs the kernel one or two milliseconds today
([chapter 21](proof/PROOF_DESIGN.md#21-how-fast-it-is)).

<a id="d4"></a>**D4. What does "proved" promise?** In Patina, as in chibi, Gauche and Lean itself, a program can reach
around a library and put a false theorem into memory ([chapter 9](proof/PROOF_DESIGN.md#9-how-a-kernel-goes-wrong)).

- **(a) A theorem counts when a fresh process has checked its file.** In one process the library protects from mistakes,
  and from programs that keep to the Scheme report. *For:* it is true, it is what Lean's own project says about Lean,
  and it needs nothing from Patina. *Against:* one more step, and the answer in the REPL is not the last word.
- **(b) No promise: a toy to learn from.** *For:* nothing to defend. *Against:* that promise is the interesting part of
  Lean.
- **(c) Make it hold in memory.** Take `%record-set!` out of `(scheme base)`, keep programs from importing it and
  `%record-field-set!` out of `(patina internal records)`, and forbid assigning to imported names. *For:* more than Lean
  can say. *Against:* the last goes against a decision about R7RS §5.2
  ([#406](https://github.com/avalonalex/patina/issues/406)), and it would hold in Patina only.

**Recommended: (a).**

<a id="d5"></a>**D5. Where does it end?**

- **(a) With [L1](#l1):** the library, the ladder, the course and the second check. The later stages are proposals, each
  to be taken or left. *For:* a clear end. *Against:* the library never sees a real theorem of Lean. Lean's kernel can
  check what ours has checked, and not the other way round.
- **(b) With [I1](#i1):** the kernel reads what Lean exports, checks `Nat.add_comm` as it stands in Lean, and takes part
  in the [Lean Kernel Arena](https://arena.lean-lang.org/). *For:* the strongest evidence there is, and something to
  show. *Against:* number literals, projections and "a record equals the record of its fields" become part of the
  kernel. For the first and the last we measured about 150 lines, all of them trusted. With the 80 of [S1](#s1) the
  kernel would pass the 1,000 lines of rule 6, so the owner would have to agree to a larger one.
- **(c) With [K3](#k3):** a kernel, and proofs written out in full. *For:* half the work, and all of the part that must
  be right. *Against:* nobody writes proofs like that, and tactics are the part of Lean that people see.

**Recommended: (a)**, and a look at (b) when L1 is done.

<a id="stages"></a>
## 4. Stages

"Lines" is what the stage takes over from the prototype, without comments and tests. It says how much there is to read.

| Stage | What | Lines | After | Chapters | Issue |
|---|---|---|---|---|---|
| [K0](#k0) | Universe levels, terms, and a place where four engines run the tests | 360 | [D2](#d2), [D3](#d3) | 3, 4 | |
| [K1](#k1) | The checker: typing, computing, comparing | 240 | K0, [D1](#d1) | 5, 6 | |
| [K2](#k2) | Inductive types | 260 | K1 | 7 | |
| [K3](#k3) | Quotients, axioms, and the report on them | 90 | K2 | 8 | |
| [G1](#g1) | Try to break it | tests | K3 | 9 | |
| [C1](#c1) | The second check, in a fresh process | 100 | K3, [D4](#d4) | 2, 9 | |
| [E1](#e1) | What you may leave out: the elaborator, `match`, recursion, the commands; the prelude | 1,060 | K3 | 1, 10, 12 | |
| [T1](#t1) | Tactics | 360 | E1 | 11, 13 | |
| [X1](#x1) | From a definition to Scheme code | 200 | E1, T1 | 14 | |
| [L1](#l1) | The ladder; the course moves to `docs/` | tests | T1, X1, G1, C1 | 15, 16, 18 | |

**Later, each a proposal of its own:**

| Stage | What | After | Issue |
|---|---|---|---|
| [S1](#s1) | Speed, and the inputs that explode | G1 | |
| [K4](#k4) | A second kernel, written differently | G1 | |
| [I1](#i1) | Read real Lean proofs | L1, [D5](#d5) | |

K0 to K3 are the trusted part and go one after the other. Then G1, C1 and E1 do not depend on each other. For the other
gaps in appendix D, such as type classes or nested types, no stage is planned. Each would need a theorem that somebody
wants to prove.

<a id="k0"></a>**K0. Levels and terms.** The data structures, the comparison of universe levels, terms as S-expressions
with nothing left out, and the two operations on variables. And the groundwork for all later stages: the directory, the
rows in the test tables, and three lines in `run_suite_oracles.sh` so that chibi and Gauche find the library. *Done
when* the level comparison agrees with trying out numbers on 50,000 random pairs, on all four engines, and every
operation on terms is known to reach every part of a term.

<a id="k1"></a>**K1. The checker.** Environments, definitions and theorems; computing, typing, comparing; lists copied
at the border; the step limit. After this stage one can check proofs of "p implies p". *Done when* those declarations of
the two corpora that need no inductive types give the right verdicts, or can do with axioms in their place, and
`Type : Type` is refused, with Hurkens' paradox as the test of what happens otherwise.

<a id="k2"></a>**K2. Inductive types.** The checks on a declaration, and the recursor made from it. *Done when* the good
and the bad corpus are complete but for what needs quotients, Lean's kernel gives the same verdicts on them, apart from
the entries that are marked, and makes the same recursors, and each of the six guards on inductive types has a proof of
`False` that gets through without it.

<a id="k3"></a>**K3. Quotients and axioms.** Four constants, two of which compute, and `axioms-used`. *Done when*
function extensionality is proved from `Quot.sound`, "p or not p" from all three axioms, the report names them, and both
corpora are complete.

<a id="g1"></a>**G1. Try to break it.** Before the library is called finished, somebody tries to prove `False` with its
kernel. The gallery of paradoxes, the planted mistakes, the script that makes all simple mistakes, the checker in Python
with its random changes, and the questions to Lean's kernel exist in the prototype, and become scripts that anybody can
run. *Done when* every damaged kernel is noticed, of the simple mistakes only those pass that are harmless, 50,000
changed declarations bring no disagreement, and a day of attacks has found nothing new. What is found gets an issue
first.

<a id="c1"></a>**C1. The second check.** Everything that was declared can be written to a file, and a fresh process
reads and checks it, with the kernel and nothing else. *Done when* a theorem forged in memory passes in the first
process and is refused in the second, on every engine that can forge.

<a id="e1"></a>**E1. What you may leave out.** Holes, unification, implicit arguments, universe levels, `match`,
recursion on a smaller part, the commands `def`, `theorem`, `inductive`, `check`, `reduce`, `print`, and the prelude,
with the types and lemmas that every program starts with. *Done when* the programs of chapters 1, 10 and 12 run, and a
program that tells the kernel lies from the elaborator's place gets nothing past it.

<a id="t1"></a>**T1. Tactics.** Goals, 29 tactics, and `define-tactic`. *Done when* rungs A to G of the ladder have
proofs with them, rungs D to F the same ones as in Lean, and `tauto` is written as a user would write it.

<a id="x1"></a>**X1. From a definition to Scheme code.** Types and proofs disappear, numbers become numbers and lists
lists. *Done when* insertion sort, proved to answer a sorted list with the same elements, sorts a Scheme list, and code
that rests on an axiom about data is refused.

<a id="l1"></a>**L1. The library.** The ladder of 48 theorems in Scheme and in Lean; the answers to the exercises; the
README says that the names are settled. The design document loses what is only planning and moves to `docs/` as the
library's manual and as the course. *Done when* somebody who has not seen it before has read chapters 1 to 15 and done
the exercises, and what stopped them is mended. The document's examples run in CI, in a step of their own, because that
needs a release build and all four engines.

<a id="s1"></a>**S1. Speed, and the inputs that explode.** Two cures for inputs that take twice as long with each step,
and three changes that together take a third off the time of everything else: 77 lines in all, tried and measured
([chapter 21](proof/PROOF_DESIGN.md#21-how-fast-it-is)). *Done when* every verdict is the same with and without them. A
part that does not earn its lines is left out.

<a id="k4"></a>**K4. A second kernel.** It computes with Scheme closures in place of substitution. The prototype has
one, in [`second/`](study/proof/second/), and every test runs with it as well. It shares the first one's checks on
levels and declarations, so it finds mistakes in typing, computing and comparing, and no others. *Done when* it has
tests of its own, both kernels give the same verdict on the corpora, the ladder and 50,000 changed declarations, but for
the answers that chapter 20 names, and the text has a chapter on normalization by evaluation.

<a id="i1"></a>**I1. Real Lean proofs.** The other direction, from our kernel to Lean's, exists already. This stage adds
a reader for Lean's export format, with number literals, projections and eta for structures in the kernel. *Done when*
`Nat.add_comm` is checked as Lean 4.38 exports it, 37 declarations, and the arena's tutorial cases that need no nested
types give the expected verdicts.

## 5. Rules for every stage

1. **What Lean does is looked up,** by running it or in its source at a named version. Not from memory, and not from a
   blog.
2. **A rule that refuses comes with a test that fails when the rule is taken out.** For a guard of the kernel that is a
   complete proof of `False`, where one is known.
3. **Everything runs on four engines** and prints the same.
4. **Code and chapter change together.** `check-document.py` runs every example of the text and looks up every excerpt.
5. **Lean's names,** so that what is learned here can be typed there.
6. **The kernel gets a line only for a reason that is written down.** Over 1,000 lines something has to leave.
7. **A mistake in the kernel is an issue before it is a fix,** and its proof of `False` joins the gallery.

**Tests outside `lib/`.** The corpora and the ladder become SRFI 64 files in `crates/patina-tests/tests/scheme/proof/`,
so that the existing lanes run them. CI runs those through `cargo test`, which compiles with all checks on and little
optimization (measured 2026-12-23, whole process):

| | release, VM | CI's test build, VM | CI's test build, tree-walker |
|---|---|---|---|
| load the library and check the prelude | 0.29 s | 0.50 s | 1.5 s |
| good corpus, 164 declarations | 0.17 s | 0.40 s | 1.5 s |
| the whole ladder | 0.84 s | 2.0 s | 10 s |

The stress lane runs the suite a second time. Only `check-document.py` needs a step of its own ([L1](#l1)). (A plain
`cargo build` leaves the VM without optimization. There the ladder takes half a minute on each backend, but no lane runs
these files with it.) The planted mistakes are run by hand before a pull request that touches the kernel, like the
collector's own lanes.

## 6. Beside the collector and the JIT

**It is library work.** Outside `lib/patina/proof/` a stage adds tests and changes a few lists:

| File | What | Who else edits it |
|---|---|---|
| `crates/patina-tests/tests/scheme/proof/` | the test files; and beside them, in C1, one Rust test that starts two processes | nobody |
| `crates/patina-tests/tests/scheme_suite.rs` | a row for each test file | collector, seldom |
| `crates/patina-tests/tests/upstream_srfi_suites.rs` | a row for each library file | nobody |
| `scripts/run_suite_oracles.sh` | a library directory for chibi and Gauche, once | seldom |
| `scripts/` | in G1, the script that plants mistakes in the kernel | nobody |
| `docs/TEST_ORGANIZATION.md`, `AGENTS.md` | a line each | collector, often: keep the change to that line |
| `README.md`, `docs/` | a sentence in K0 and in L1; in L1 the design document | seldom |
| `.github/workflows/ci.yml` | one step, in L1 | collector, often: do it last |

Not touched: `PRD/GC_PRD.md`, the collector's scripts, its benchmark set, and every existing file in `crates/` apart
from the two tables.

**What the other work means for this one.** Records become smaller objects in the collector's stage 5d.5, and the [plan
for the JIT](JIT_PRD.md) begins with a faster interpreter, in which `let` is compiled in place. Both should make the
kernel faster, and neither changes what it does. A pull request that touches `lib/` waits 20 to 40 minutes for CI, most
of it for Miri, which has nothing to do with it.

**What this one could give back.** A program that does nothing but call, compare and allocate, and that somebody would
like to be faster. It is offered as a benchmark when the collector's stages no longer pin their figures.

## 7. Risks

| If | Then |
|---|---|
| Lean 4.38 comes out with a rule changed | follow it. K1 is not finished before 4.38.0 is out or has been compared with the candidate |
| somebody proves `False` | everything stops until it is understood. That is what G1 is for, and why the kernel is small |
| the second kernel or the Python checker disagrees with the first in a new place | find out which is right by Lean's rules before anything is merged |
| the kernel grows past 1,000 lines | take something out, or move it to I1. If that is not possible, the idea of the afternoon has failed, and the owner decides again |
| readers do not get through | the text is the product, so it is mended before the library grows |
| nobody wants more after K3 | stop there. The kernel and nine chapters are worth having by themselves |
| Patina changes and breaks it | then a portable program found a mistake in Patina, which is worth an issue |

## 8. Not verified

- No person has read the document as a learner yet. L1 asks for one.
- The kernel has not run Lean's own test cases. That is I1.
- Nobody has proved this kernel right. Tests and comparisons are all there is.
- What `Quot`, `PUnit` and `PProd` look like in the final 4.38.0. The text follows release candidate 2.
- All times are from one machine, an Apple M4 Pro.

## 9. Documents

**Changed together with this file:** `AGENTS.md` (list of plans), `PRD/README.md` (phase 7), `PRD/study/README.md`, and
a sentence in `PRD/macro/SYNTAX_CASE_DESIGN.md` that tells the two plans apart.

**When a stage lands:** its row in [§4](#stages) gets the pull request, and its chapter the final names.

**When L1 lands:** the design document moves to `docs/`, and the prototype in `PRD/study/proof/` is deleted, since the
library has replaced it. Its second kernel stays as long as [K4](#k4) is open. This file goes to `PRD/ARCHIVE/` when the
owner has decided about the later stages.
