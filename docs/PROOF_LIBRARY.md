# How Lean 4 works, and a small prover in Scheme that works the same way

| | |
|---|---|
| Date | 2026-12-24 |
| The library | [`lib/patina/proof/`](../lib/patina/proof/). `(import (patina proof))` is all it needs, and everything shown here runs on it |
| Plan | [`PRD/PROOF_PRD.md`](../PRD/PROOF_PRD.md): what it is for, how it was built, and what could come next |
| Written for | somebody who knows Scheme and how languages are implemented, has heard of Lean, and knows no type theory |
| Which Lean | the rules of Lean 4.38, a release candidate today. [What is different in 4.37.1](#what-changed-in-438), the current release, is said where it matters |

Two things in one document. It is a course in how Lean 4 works, from the first idea down to the kernel, and it is the
manual of a library that works like that, with a kernel small enough to be read in an afternoon. The second serves the
first: each chapter explains one part of Lean and then shows the same part in Scheme, in code that runs.

**In one page.**

| Question | Answer | Where |
|---|---|---|
| What is Lean? | A programming language whose types can say anything that mathematics can say. A program of such a type is a proof | [1](#1-a-proof-is-a-program) |
| Why should one trust it? | Finding a proof is hard, and anything may help. Checking it is easy, and one small program does it: the *kernel* | [2](#2-finding-is-hard-checking-is-easy), [9](#9-how-a-kernel-goes-wrong) |
| What does the kernel do? | It checks types, and for that it has to run programs that contain unknown values | [3](#3-terms)–[8](#8-quotients-and-axioms) |
| What does everything else do? | It fills in what you left out, runs tactics, turns recursion into something the kernel knows, and makes machine code | [10](#10-filling-in-what-you-left-out)–[14](#14-a-program-that-is-proved-right) |
| Can Scheme do that? | Yes. A kernel of 1,050 lines, 2,900 more for everything around it, and a ladder of 48 theorems from "p implies p" to "p or not p" by way of `reverse` and Cantor | [16](#16-the-ladder) |
| How sure are we? | Lean's own kernel was given the same declarations. It gives the same verdicts, but for a few that are marked, makes the same recursors, and accepts the whole ladder as this library wrote it. Our kernel refuses 19 complete proofs of `False`, and each of them gets through on a copy that lacks the guard against it. A second kernel, which computes in another way, and a checker in Python agree with it. The tests find all 125 mistakes that we planted in the kernel, and of the 5,329 that a script made by itself they miss only harmless ones | [20](#20-how-it-is-tested) |
| Can it check what Lean has proved? | Yes. Lean writes `Nat.add_comm`, `Nat.gcd_comm` or `Classical.em` to a file, with everything they rest on, and our kernel checks it. Of the test cases that the makers of Lean kernels share it gets none wrong, and says "I do not know" to some | [23](#23-reading-leans-own-proofs) |
| Is it fast enough? | A theorem takes a few milliseconds, loading the library a third of a second | [21](#21-how-fast-it-is) |
| Does it need changes to Patina? | No. It is a library in portable Scheme | [19](#19-what-it-asks-of-patina) |

**Ways to read.** *To learn how Lean works:* chapters 1 to 15 in order, with a REPL open. The first two can be read
alone, and so can the ninth, except for its tables. Words you do not know are in [appendix F](#f-words). *To use the
library:* [chapter 18](#18-the-library-from-outside) and [appendix A](#a-lean-and-this-library-side-by-side). *To judge
or change it:* chapters 16 to 21. *If you like interpreters:* [chapter 22](#22-a-second-kernel), after chapter 6. *If
you use Lean:* [chapter 23](#23-reading-leans-own-proofs), after chapter 9.

**Contents.** Lean, and the same in Scheme: [1. A proof is a program](#1-a-proof-is-a-program) · [2. Finding is hard,
checking is easy](#2-finding-is-hard-checking-is-easy) · [3. Terms](#3-terms) · [4. Universes](#4-universes) · [5.
Typing](#5-typing) · [6. Equal by computing](#6-equal-by-computing) · [7. Inductive types and
recursors](#7-inductive-types-and-recursors) · [8. Quotients and axioms](#8-quotients-and-axioms) · [9. How a kernel
goes wrong](#9-how-a-kernel-goes-wrong) · [10. Filling in what you left out](#10-filling-in-what-you-left-out) · [11.
Tactics](#11-tactics) · [12. Recursion](#12-recursion) · [13. Letting the machine
search](#13-letting-the-machine-search) · [14. A program that is proved right](#14-a-program-that-is-proved-right) ·
[15. One argument, three times](#15-one-argument-three-times). The library: [16. The ladder](#16-the-ladder) · [17.
Decisions and their reasons](#17-decisions-and-their-reasons) · [18. The library from
outside](#18-the-library-from-outside) · [19. What it asks of Patina](#19-what-it-asks-of-patina) · [20. How it is
tested](#20-how-it-is-tested) · [21. How fast it is](#21-how-fast-it-is) · [22. A second kernel](#22-a-second-kernel) ·
[23. Reading Lean's own proofs](#23-reading-leans-own-proofs). Appendices: [A. Lean and this library, side by
side](#a-lean-and-this-library-side-by-side) · [B. Often said, and not so](#b-often-said-and-not-so) · [C. What is known
about the theory](#c-what-is-known-about-the-theory) · [D. What is left out](#d-what-is-left-out) · [E. Where to read
on](#e-where-to-read-on) · [F. Words](#f-words)

### Running the examples

From the root of the repository:

```bash
cargo build --release
```

```bash
./target/release/patina
```

Then `(import (scheme write) (patina proof))`, and type what you read. A declaration that is accepted answers with its
name, and an `example`, which has none, with `ok`. A refusal is a Scheme error, and the REPL prints a few words more
around the message that stands here. The Scheme blocks of one chapter belong together, in order. Start a new REPL for
the next chapter, because a name can be declared only once. What a program prints stands below it, with long lines
broken like Scheme code. The Lean blocks can be pasted into [live.lean-lang.org](https://live.lean-lang.org/), which
today opens with Lean 4.38.0-rc2; the menu at its top has 4.37.1 as "Stable Release". The exercises, **Try it**, have
[answers](../crates/patina-tests/tests/scheme/proof/exercises.scm).

Some blocks are excerpts, and those are for reading, not for typing. Chapters 3 to 6 quote `kernel.scm`, chapter 7
`prelude.scm`, chapter 11 `tactic.scm`, chapter 13 `reflection.scm`, chapter 14 `sort.scm`, chapter 22 `compute.scm` and
chapter 23 `kernel.scm` again. Some need what stands before them in their file, some are in the library already, and one
would put the kernel's `check` in the place of the command.

None of this was typed from memory. A [script](../scripts/proof/check_document.py) runs every Scheme example on Patina's
two backends, on chibi and on Gauche, and compares the output with the text. The Lean examples were run in Lean 4.37.1
and 4.38.0-rc2, and what Lean prints is quoted from there. Excerpts from the library's own files stand in those files
word for word, which the script checks as well.

### Which Lean

In 2026 Lean's kernel was reworked after [eight bugs](#9-how-a-kernel-goes-wrong) had been found, six in the kernel
itself and two in what it runs on. The [plan for that](https://github.com/leanprover/lean4/issues/14977) made its rules
simpler, and most of it is in version 4.38, which should be out in January 2027. This document teaches those rules,
because they are where Lean is going and because they are easier. Where 4.37.1 differs the text says so, and [appendix
B](#what-changed-in-438) has the list.

## 1. A proof is a program

Here is a Scheme procedure that swaps a pair:

```scheme
(define (swap h) (cons (cdr h) (car h)))
(swap '(rain . wet))
```
```text
(wet . rain)
```

Give it a pair of a P and a Q and it returns a pair of a Q and a P, whatever P and Q are. A type for it would read
"P and Q → Q and P". Now read that type as a sentence: *if P and Q, then Q and P*. The procedure is the reason why the
sentence is true: it turns any evidence for the first half into evidence for the second.

That is the whole idea. **A statement is a type, and a proof of it is a program of that type.** To check a proof is to
check a type. Nobody ever runs the proof.

Here is `swap` in the library, and then in Lean. `theorem` takes a name with its parameters, the statement and the
proof. `(-> A B C)` is the type of a procedure that takes an A and a B and returns a C.

```scheme
(theorem (and_swap (p q : Prop)) (-> (and p q) (and q p))
  (fun (h) (And.intro (And.right h) (And.left h))))
```

```lean
theorem and_swap (p q : Prop) : p ∧ q → q ∧ p :=
  fun h => And.intro (And.right h) (And.left h)
```

`Prop` is the type of statements. `fun` is `lambda`, `And.intro` is `cons`, `And.left` and `And.right` are `car` and
`cdr`. The other connectives work the same way:

| A statement | What counts as evidence for it |
|---|---|
| P and Q | a pair of evidence for P and evidence for Q |
| P or Q | evidence for one of them, with a tag that says which |
| P implies Q | a procedure that turns evidence for P into evidence for Q |
| false | nothing: it is a type without values |
| not P | a procedure that turns evidence for P into evidence for false |
| for every x, P(x) | a procedure that takes an x and returns evidence for P of that x |
| there is an x with P(x) | such an x, together with evidence for P(x) |

The idea is older than Lean by decades and goes by the names *propositions as types* and *Curry–Howard*. Philip Wadler
tells its story in [Propositions as Types](https://doi.org/10.1145/2699407).

One more, because a Schemer will recognise it. "P or not P" has no proof of this kind in general, since evidence would
have to say *which* of the two holds. But nobody can refute it either:

```scheme
(theorem (not_not_em (p : Prop)) (not (not (or p (not p))))
  (fun (h) (h (Or.inr (fun (hp) (h (Or.inl hp)))))))
```

`Or.inl` and `Or.inr` are the two tags, left and right. Suppose `h` refutes "p or not p". The proof calls `h` with the
claim "not p", which is a procedure. Whoever uses that claim must hand it evidence for p, and at that moment the
procedure calls `h` a second time, now with the claim "p". `h` is a continuation, entered twice. This theorem is what "P
or not P" becomes in continuation-passing style, and a language with `call/cc` can prove the original: that is Timothy
Griffin's [discovery of 1990](https://doi.org/10.1145/96709.96714).

**What Scheme does not have.** Three things must be added before a language can be used this way, and most of this
document is about them.

1. *Types that mention values.* `(= (+ n 0) n)` is a type with the program `(+ n 0)` in it. (`=` is no test here, and
   never answers `#f`. `(= 1 2)` is a statement as well. It only has no proof.) To see whether a proof fits its
   statement the checker must run programs, and programs with unknown values in them ([chapter
   6](#6-equal-by-computing)).
2. *Programs that always finish.* `(define (loop x) (loop x))` could be given the type "P implies Q" for any P and Q,
   so with free recursion everything would have a proof ([chapters 7](#7-inductive-types-and-recursors) and
   [12](#12-recursion)).
3. *One language for programs, types and statements*, and with it an answer to the question what the type of a type is
   ([chapters 3](#3-terms) and [4](#4-universes)).

> **Try it.** Prove `(-> p (-> p q) q)` for statements p and q: from p, and from "p implies q", follows q. The theorem
> takes p and q as parameters, like `And.symm` above.

## 2. Finding is hard, checking is easy

To find the factors of 8051 takes some work. To check that they are 83 and 97 takes one multiplication, and it does not
matter who found them. Lean is built on that difference:

```text
  finds: may be large, clever and wrong
  ─────────────────────────────────────
  source ──▶ parser ──▶ Syntax ──▶ macros and elaborator ──▶ Expr
                                      ▲           │            │
                                      └─ tactics ◀┘            │
                                                               │
  checks: small                                                │
  ─────────────                                                │
  kernel ◀─────────────────────────────────────────────────────┘
    │
    └──▶ environment ──▶ .olean file
              │
              └──▶ compiler ──▶ C
```

| Stage | In Lean | In this library |
|---|---|---|
| Parser | reads text that users can extend with notation, and answers `Syntax` | Scheme's reader; statements are S-expressions |
| Elaborator | turns `Syntax` into `Expr`, a small explicit language. It fills in everything you left out, expands macros as it goes, and runs tactics | [`elab.scm`](../lib/patina/proof/elab.scm), [`tactic.scm`](../lib/patina/proof/tactic.scm), [`front.scm`](../lib/patina/proof/front.scm) |
| Kernel | checks an `Expr` from the ground up and adds it to the environment. It guesses nothing and fills in nothing | [`kernel.scm`](../lib/patina/proof/kernel.scm) |
| Compiler | makes C code from definitions; proofs and types are dropped | [`extract.scm`](../lib/patina/proof/extract.scm), which makes Scheme |

(An `.olean` file keeps the declarations of one source file after they were checked, so that other files can load them.)

Only the kernel has to be right for a theorem to be true. Everything above it may contain any number of mistakes. A
mistake there makes a term that the kernel refuses, or a proof that is not found, or a true theorem that is not the one
you meant.

This can be tried. A *tactic* is a program that writes a piece of a proof, and a *goal* is a statement that still has to
be proved ([chapter 11](#11-tactics)). Here is a tactic that lies. It closes any goal by claiming that `True.intro`, the
proof of `True`, is a proof of it:

```scheme
(import (patina proof tactic) (patina proof kernel))
(define-tactic (trust_me)
  (close-goal! (car (current-goals)) (mk-const 'True.intro '())))
(theorem fine True (by (trust_me)))
(theorem wrong (= 1 2) (by (trust_me)))
```
```text
theorem wrong is refused
  at (trust_me)
  (kernel) type mismatch: True.intro has type True but is expected to have type (= 1 2)
  the goal was: (= 1 2)
```

(The `'()` says that `True.intro` takes no universe levels, [chapter 4](#4-universes).)

The same in Lean:

```lean
import Lean.Elab.Tactic
open Lean Elab Tactic in
elab "trust_me" : tactic => do (← getMainGoal).assign (.const ``True.intro [])
theorem fine : True := by trust_me
theorem wrong : 1 = 2 := by trust_me
```
```text
(kernel) declaration type mismatch, 'wrong' has type
  True
but it is expected to have type
  1 = 2
```

In both, the front end was satisfied: no goals were left. The word `(kernel)` in the message says who objected.

A programmer has met this shape before. A buggy Java compiler cannot break the virtual machine, because the machine
verifies the bytecode it is given. Patina keeps nearly all its `unsafe` code in four crates, so that there are few
places to look for a memory error. In proof assistants the rule is called the *de Bruijn criterion*. It is also why
proofs may be written by search programs and language models: the kernel does not ask where a term came from.

**What a small kernel does not promise.** Four things can still go wrong, and [chapter 9](#9-how-a-kernel-goes-wrong)
returns to them.

- You may have proved something other than what you meant. The kernel checks the statement you wrote.
- The proof may rest on an assumption. Lean's `#print axioms` lists them ([chapter 8](#8-quotients-and-axioms)).
- The kernel itself may have a bug, or what it runs on. In July and August 2026 six were found in Lean's kernel and two
  below it, each good for a proof of `False`.
- The program around the kernel may tamper with it. A Lean file can run arbitrary code while it is being checked, and so
  can a Scheme program.

> **Try it.** Change `trust_me` to claim `Nat.zero`, the number 0, instead of `True.intro`. Can it still "prove" a
> theorem? Try `True`, `(= 1 2)`, and `Nat` itself.

## 3. Terms

Everything the kernel sees is a *term*. Numbers, programs, types, statements and proofs are all terms of one language,
and there are ten kinds. Eight are enough for nearly all of this course:

| Kind | Written here | Lean's `Expr` | |
|---|---|---|---|
| Bound variable | `x`, inside `(fun (x) …)` | `bvar` | a number, see below |
| Free variable | | `fvar` | a variable whose binder has been opened |
| Sort | `Prop`, `Type`, `(Sort u)` | `sort` | the type of a type, [chapter 4](#4-universes) |
| Constant | `Nat.add` | `const` | a name in the environment |
| Application | `(f a)` | `app` | one argument at a time: `(f a b)` is `((f a) b)` |
| Function | `(fun ((x : A)) b)` | `lam` | |
| Function type | `(forall ((x : A)) B)` | `forallE` | `(-> A B)` when B does not mention x |
| Local definition | `(let ((x v)) b)` | `letE` | our front end puts v in for x at once |

The other two are `lit`, a number in one piece, and `proj`, which takes a field out of a record. Our front end makes
neither: it piles up `Nat.succ`, and takes values apart with `match`. The kernel knows them because Lean's own proofs
are full of them, and [chapter 23](#23-reading-leans-own-proofs) is about that. Lean's `lit` can also be a string or,
from 4.38, an array of bytes. And Lean has two more kinds. `mdata` is a note the kernel skips. `mvar` is a hole; only
the elaborator uses it, and the kernel refuses a term with one in it.

There is no kind for "implies" and none for "for every". Both are the function type, as the table in [chapter
1](#1-a-proof-is-a-program) suggests: a proof of "for every n, P(n)" is a procedure whose result type depends on its
argument.

```scheme
(check (fun ((n : Nat)) (+ n 1)))
(check (forall ((n : Nat)) (= (+ n 0) n)))
(check And.left)
```
```text
(fun ((n : Nat)) (+ n 1)) : (-> Nat Nat)
(forall ((n : Nat)) (= (+ n 0) n)) : Prop
And.left : (forall ((implicit a b : Prop)) (-> (and a b) a))
```

The first is a program, the second a statement, the third a proof that comes with the library. To the kernel they are
three terms. (`implicit` marks what one does not write, [chapter 10](#10-filling-in-what-you-left-out).)

**What a variable is.** When a term reaches the kernel it is settled which binder each name belongs to ([chapter
10](#10-filling-in-what-you-left-out) says how), and names have no meaning any more. A bound variable is a number: how
many binders to walk out through to reach its own. A compiler writer knows it as a lexical address; here it is called a
*de Bruijn index*.

| With names | With numbers |
|---|---|
| `(fun (x) x)` | `(fun 0)` |
| `(fun (x y) x)` | `(fun (fun 1))` |
| `(fun (x) (x (fun (y) x)))` | `(fun (0 (fun 1)))`: the same x is 0 in one place and 1 in the other |

Two terms that differ only in the names of their variables are now the same term, and a substitution cannot capture
anything. Binders keep their names for printing only.

Numbers have a cost: when a term moves under a binder, its *loose* indices, those that point outside of it, would have
to be shifted. The kernel avoids that with a second kind of variable. To work under a binder it puts a fresh *free
variable* in the place of the index, an object with an identity and a type of its own. When it comes back out, it turns
the variable into an index again. Putting a term in the place of an index, here a variable and in other places an
argument or a value, is called *instantiating*, and the way back *abstracting*. So nearly all code sees terms without
loose indices, and hardly anything is ever shifted. This mixture is known as *locally nameless*, and Lean uses it as
well.

Here is the first of the two. `vals` are the terms for index 0, 1 and so on, `depth` counts the binders on the way down,
and `map-parts` applies `walk` to the parts of a term. The first line of `walk` saves work: a part that no index points
out of can stay as it is ([chapter 21](#what-a-node-remembers)).

```scheme kernel.scm
(define (instantiate* t vals)
  (if (null? vals)
      t
      (let walk ((t t) (depth 0))
        (cond ((<= (term-range t) depth) t)
              ((bvar? t)
               (let loop ((vs vals) (i (- (bvar-index t) depth)))
                 (step!)
                 (cond ((null? vs) (mk-bvar (+ depth i)))
                       ((= i 0) (car vs))
                       (else (loop (cdr vs) (- i 1))))))
              (else (map-parts t depth walk))))))
```

> **Try it.** With pencil and paper: write `(fun (f x) (f (f x)))` with numbers. Then open the outer `fun`: put a free
> variable g in the place of f. What is left is another `fun`. Write that one down.

## 4. Universes

`3` has the type `Nat`, and `Nat` has the type `Type`. What is the type of `Type`? The tempting answer is `Type`, and it
is wrong: a language with `Type : Type` can express a relative of Russell's set of all sets that do not contain
themselves, and from it a proof of `False`. Jean-Yves Girard found the first such proof in 1972. A shorter one, by Tonny
Hurkens, stands in our test corpus, and the kernel accepts it as soon as this one rule is switched off
([chapter 9](#9-how-a-kernel-goes-wrong)).

So types come in levels, called *universes*, without end:

```scheme
(check 3)
(check Nat)
(check Type)
(check (Type 1))
(check Prop)
```
```text
3 : Nat
Nat : Type
Type : (Type 1)
(Type 1) : (Type 2)
Prop : Type
```

`Prop` is the bottom level, `Type` the next, `(Type 1)` the one after. The kernel has one notation for all of them,
`(Sort l)`, where `l` is a natural number: `Prop` is `(Sort 0)`, `Type` is `(Sort 1)` and `(Type u)` is
`(Sort (succ u))`.

**Where does a function type live?** Each of its two sides lives at some level, and the whole lives at the larger of the
two, with one exception: if the right side *is* a statement, such as `(= n n)`, the whole is a statement, however large
the left side. (`Prop` itself is no statement. It is the type of statements, and it lives in `Type`.)

```scheme
(check (-> Nat Nat))
(check (forall ((A : Type)) (-> A A)))
(check (forall ((n : Nat)) (= n n)))
(check (forall ((p : Prop)) (-> p p)))
(check (forall ((A : Type) (p : (-> A Prop)) (x : A)) (p x)))
```
```text
(-> Nat Nat) : Type
(forall ((A : Type)) (-> A A)) : (Type 1)
(forall ((n : Nat)) (= n n)) : Prop
(forall ((p : Prop)) (-> p p)) : Prop
(forall ((A : Type) (p : (-> A Prop)) (x : A)) (p x)) : Prop
```

The rule is written `imax u v`: 0 if v is 0, and otherwise the larger of the two. Because of the exception, "for every
statement p, p implies p" is itself a statement, one of those it talks about. `Prop` is called *impredicative* for this.
Statements can afford it because of a restriction that [chapter 7](#7-inductive-types-and-recursors) explains: with a
few harmless exceptions, nothing but a proof may be made from a proof.

What lives in one level does not live in the next one as well: `Nat` is in `Type` and not in `(Type 1)`. Lean says that
its universes are not *cumulative*. In Rocq, the prover that used to be called Coq, they are.

**Levels can be variables.** `List` should work for types of every level, so its definition has a *universe parameter*,
and each use of the constant says which level it stands for. The front end finds the level, so one rarely sees it.

```scheme
(check List)
(check Eq)
```
```text
List : (-> (Type u) (Type u))
Eq : (forall ((implicit A : (Sort u))) (-> A A Prop))
```

(`(= a b)` is another way to write `(Eq a b)`, as `(and p q)` is for `(And p q)`.)

This gives the kernel a small puzzle of its own. Are `max u (imax u v)` and `max u v` the same level? They are if they
agree for *every* value of u and v. The library asks whether each is at most the other. It decides that by trying, for
each parameter, the two cases "it is zero" and "it is not". Once that is known no `imax` is left, and what remains can
be compared directly:

```scheme kernel.scm
(define (level<=? a b)
  (or (level-same? a b)
      (let split ((ps (level-parameters a (level-parameters b '()))) (zeros '()))
        (if (null? ps)
            (normal<=? (level-normal a zeros) (level-normal b zeros))
            (and (split (cdr ps) (cons (car ps) zeros))
                 (split (cdr ps) zeros))))))
```

The time doubles with each parameter, but declarations seldom have more than two. Up to 4.37 Lean used a faster test
that said no to some true equations; 4.38 adds a complete one.

> **Try it.** What is the type of `(-> (-> Nat Prop) Prop)`? And of `(forall ((A : Type)) (-> (-> A Prop) A))`?

## 5. Typing

The centre of the kernel is one procedure, `infer`, with one clause for each kind of term. It takes a term and answers
its type. Here are the clauses for functions, `lam`, and for function types, `pi`, which is an older word for `forall`:

```scheme kernel.scm
    ((lam)
     (if check? (infer-sort env (binder-type t) #t))
     (let* ((x (fresh-fvar (binder-name t) (binder-type t)))
            (body (infer env (instantiate (binder-body t) x) check?)))
       (mk-pi (binder-name t) (binder-type t) (abstract body x) (binder-info t))))
    ((pi)
     (let* ((l1 (infer-sort env (binder-type t) check?))
            (x (fresh-fvar (binder-name t) (binder-type t)))
            (l2 (infer-sort env (instantiate (binder-body t) x) check?)))
       (mk-sort (level-imax l1 l2))))
```

To type `(fun ((x : A)) b)`, open the binder, type `b`, and close it again: if `b` has the type B, the function has the
type `(forall ((x : A)) B)`. There is no table of variables to pass along, because a free variable carries its type.
Lean keeps a *local context* for this, a map from variables to types.

The clause that matters most is the one for application. If `f` has the type `(forall ((x : A)) B)` and `a` has the type
A, then `(f a)` has the type B *with `a` in place of x*. So the type of a result can depend on the value of an argument,
and a theorem that begins with "for every" is used by calling it. (`Eq.refl` is the proof that a thing equals itself.
Why it is enough here is the subject of the next chapter.)

```scheme
(theorem (add_zero (n : Nat)) (= (+ n 0) n) Eq.refl)
(check add_zero)
(check (add_zero 5))
```
```text
add_zero : (forall ((n : Nat)) (= (+ n 0) n))
(add_zero 5) : (= (+ 5 0) 5)
```

And if `a` does not have the type A? Most wrong proofs are caught here:

```scheme kernel.scm
(define (check env t type)
  (let ((found (infer env t #t)))
    (if (def-eq? env found type)
        found
        (refuse "type mismatch:" t "has type" found "but is expected to have type" type))))
```

Most of what the kernel knows about right and wrong passes through these five lines. (The rest is about names, levels
and [inductive types](#7-inductive-types-and-recursors).) They ask whether two types are equal, and the next chapter is
about what "equal" means here.

**Two modes.** `check?` says whether the term is still on trial. A term from outside is checked in every part. Terms the
kernel meets while it compares and computes have been through that already, and then `infer` skips to the answer. Lean
does the same and calls it `infer_only`. The danger is a path by which an unchecked term gets into the quick mode, and
several real bugs have been exactly that.

**A value that stands in many places.** To type a `let`, the kernel puts the value where the variable is, and types what
comes out. But if the variable stands there twice, so does the value, and on trial it would be checked twice. With sixty
such lines, each of which uses the one before it twice, the work doubles sixty times. (The quick mode is in no danger.
It does not look at arguments.) So the kernel writes down which values it has checked, and the type that it found for
each:

```scheme kernel.scm
(define checked #f)                     ; a table, once there is something in it
(define (infer env t check?)
  (step!)
  (or (and check? checked (hash-table-ref/default checked t #f))
      (infer-anew env t check?)))
    ...
    ((let)
     (if check?
         (let ((value (let-value t)))
           (infer-sort env (let-type t) #t)
           (if (not checked) (set! checked (make-hash-table eq?)))
           (hash-table-set! checked value (check env value (let-type t)))))
     (infer env (instantiate (let-body t) (let-value t)) check?))
```

`infer-anew` is the procedure with one clause for each kind of term. `instantiate` does not copy the value. It puts the
same object in every place, so `eq?` is enough to know it again, and a hash table finds it at once. Nothing is taken on
trust here: the type in the table is the one that `check` found for the same term a moment ago. When the next question
begins, the table is gone.

Lean's kernel does this in another way. There the body gets a variable that *knows its value*, and the types of all
terms go into a table. We tried that first, and [chapter 17](#remembering) tells what came of it.

**Adding a declaration.** The environment is a table of declarations that only grows. Before a theorem goes in, the
kernel wants to know, in this order: Is the name still unused? Is no universe parameter listed twice? Do all variables
and universe parameters belong to something? Is the type a type? Is it a *statement*, that is, does it live in `Prop`?
Do the variables of the proof belong to something too, and does it have that type? A definition is the same without the
fifth question; an axiom stops after the fourth. One difference shows only later. The name of a definition can be
replaced by its value ([chapter 6](#6-equal-by-computing)), the name of a theorem never: what was proved matters, and
not how.

```scheme
(theorem five Nat 5)
(theorem (bad (n : Nat)) (= n 0) Eq.refl)
```
```text
theorem five is refused
  (kernel) the type of a theorem must be a proposition five Nat
theorem bad is refused
  type mismatch Eq.refl has type (= ?m11 ?m11) but is expected to have type (= n 0)
```

The first was refused by the kernel, the second already by the front end, which asks the last question as well. (`?m11`
is a *hole*, a part that was left out and is not known yet: [chapter 10](#10-filling-in-what-you-left-out).) Lean words
the first one "type of theorem `five` is not a proposition".

> **Try it.** Read the rest of `infer` in [`kernel.scm`](../lib/patina/proof/kernel.scm); with its helpers
> it is 55 lines. Why does the clause for `let` substitute the value before it goes on, where the clause for `fun` makes
> a variable?

## 6. Equal by computing

Addition is defined by recursion on its second argument, as in Lean: `(+ n 0)` is n, and `(+ n (succ k))` is
`(succ (+ n k))`. Now try to prove two obvious facts with the proof that says "both sides are the same":

```scheme
(example (forall ((n : Nat)) (= (+ n 0) n)) (fun (n) Eq.refl))
(example (forall ((n : Nat)) (= (+ 0 n) n)) (fun (n) Eq.refl))
```
```text
example is refused
  type mismatch Eq.refl has type (= ?m14 ?m14) but is expected to have type (= (+ 0 n) n)
```

```lean
example (n : Nat) : n + 0 = n := rfl
example (n : Nat) : 0 + n = n := rfl
```
```text
Type mismatch
  rfl
has type
  ?m.9 = ?m.9
but is expected to have type
  0 + n = n
```

Both facts are true. The first holds *by computing*: run `(+ n 0)` with n unknown and n comes out. The second does not:
`(+ 0 n)` would have to know whether n is zero, so it is stuck. If addition recurred on its first argument, the two
would change places. This experiment is the best way into the subject, because it separates three things that ordinary
language calls equal:

| | Means | Who decides | Example |
|---|---|---|---|
| The same term | the same tree, up to the names of variables | a walk over both | `(+ n 0)` and `(+ n 0)` |
| Equal by computing (*definitionally* equal) | the same after running both | the kernel, on its own | `(+ n 0)` and `n` |
| Equal by proof (*propositionally* equal) | there is a proof of `(= a b)` | you | `(+ 0 n)` and `n` |

The middle one is what the kernel asks about when it compares two types. It is why a kernel must contain an evaluator,
and why the way a definition is written matters for what is easy to prove. Once `(= (+ 0 n) n)` is proved, by induction,
the two sides are still not equal by computing. To swap one for the other in a statement you need a tool that uses the
proof, and that tool is `rw` ([chapter 11](#11-tactics)).

**The rules.** A step of computing replaces the left form by the right one. Lean names most of them by Greek letters.
(Iota, quotient and K belong to the next two chapters; come back to them then. The motive is left out here.)

| Name | Rule |
|---|---|
| beta | `((fun (x) b) a)` → b with a for x |
| delta | the name of a definition → its value |
| iota | `(Nat.rec z s (Nat.succ n))` → `(s n (Nat.rec z s n))`, and so on for each inductive type |
| zeta | `(let ((x v)) b)` → b with v for x |
| quotient | `(Quot.lift f h (Quot.mk r a))` → `(f a)` |
| K | `(Eq.rec m h)` → m, for any `h` that proves `a = a` |

Four more are not steps, but things the comparison knows about two terms as they stand:

| Rule | Says |
|---|---|
| Congruence | `(f a)` equals `(g b)` if f equals g and a equals b |
| Eta | f equals `(fun (x) (f x))` |
| Proof irrelevance | two proofs of one statement are equal |
| Level laws | `Sort u` equals `Sort v` if u and v are equal for every value of their parameters |

A rule that is missing costs theorems, and [chapter 16](#16-the-ladder) counts how many. It lets something false in only
where the kernel concludes something from a "not equal" of its own, and [that has happened](#9-how-a-kernel-goes-wrong).

A few more rules are left for [chapter 23](#23-reading-leans-own-proofs), since nothing before it needs them. Most of
them are about *structures*, types with one constructor ([chapter 7](#7-inductive-types-and-recursors)). A field taken
out of a structure computes: `(mk a b).1` is a. A pair p equals `(mk p.1 p.2)`, which is called *eta for structures*.
Any two values of a structure are equal if nothing can tell them apart, that is, if each field is a proof or again a
value of such a type. `Unit`, which has no fields, is the simplest one. And a number written in one piece is what it
would be as a pile of `Nat.succ`. One more is new in 4.38 and seldom needed: a cast that still waits for its proof,
`(Eq.rec m)`, is the function that gives m whatever proof it gets
([lean4#12520](https://github.com/leanprover/lean4/issues/12520)). Only one of Lean's rules is missing here: it does
arithmetic with such numbers at once, and our kernel counts.

**How to compare without computing too much.** Running both sides to the end and comparing the results lets nothing
false through, and is hopeless. `(= (* 1000 1000) (* 1000 1000))` is true at a glance, and a million steps by the direct
route. So the kernel computes only as far as it must:

1. *Look first.* The same term on both sides: yes. (Mostly one glance is enough to see that they differ, [chapter
   21](#what-a-node-remembers).) Two functions, or two sorts: decide by the parts.
2. *Is it a proof?* Then only the statements are compared. A proof is never run.
3. *Compute the head*: every step except delta, at the front of the term, until no more is possible there. (If a
   recursor stands in front, a constant like `Nat.rec` that takes a value apart ([chapter
   7](#7-inductive-types-and-recursors)), then this value is computed as well, with delta, until a constructor shows.)
   Look again. When delta takes part in all of this, the result is the *weak head normal form*.
4. *Unfold the definition in front*, and go back to 3. On which side? Each definition has a *height*, one more than the
   highest definition it uses. The higher one goes first, since it was probably defined with the help of the other. At
   the same height both go. But if both sides have the *same* definition in front, compare the arguments first, and
   unfold only if they differ.
5. *Nothing computes any more*: compare head and arguments, then try eta. Otherwise the answer is no.

That is Lean's order, from its `is_def_eq`, without the shortcuts. Step 4 is called *lazy delta reduction*:

```scheme kernel.scm
(define (lazy-delta env a b)
  (let ((ha (delta-height env a)) (hb (delta-height env b)))
    (cond ((and (not ha) (not hb)) (stuck-eq? env a b))
          ((or (not hb) (and ha (> ha hb))) (def-eq-again env (unfold env a) b))
          ((or (not ha) (< ha hb)) (def-eq-again env a (unfold env b)))
          ((and (app? a) (app? b) (not (failed-before? a b))
                (or (same-spine? env a b) (remember-failure! a b)))
           #t)
          (else (def-eq-again env (unfold env a) (unfold env b))))))
```

Heights only choose the order, so a wrong one never lets anything false through. It costs time, and with bad luck so
much that the kernel gives up.

*The trap in step 4.* Compare `(* 8 16)` with `(* 16 8)`. Both have the same definition in front, so the arguments are
compared; they differ, but one finds that out only at the bottom. Then both sides are unfolded, and the same thing
happens again one level down. Each round contains two of the next. So 8 and 16 make 2⁸ rounds, and 9 and 18 make 2⁹. The
first version of this kernel took half a second for 8 and 16, and gave up from 11 and 22 on. Yet only 37 of the first
256 rounds are *different*. So the kernel now keeps a table of the pairs whose arguments differed, until the question is
answered, and does not compare the arguments of such a pair a second time. That is what `failed-before?` and
`remember-failure!` do. Now 8 and 16 take 0.15 seconds, and 12 and 24 take 0.7. Lean's kernel has such a table too. It
can do no harm here, because after a no both sides are unfolded, as they would be without this look at the arguments.
([Chapter 17](#remembering) has more on what a kernel may remember.)

(8 and 17 make only 9 rounds: one for the products, and eight for sums, each inside the last, because the first argument
of such a sum is a sum again. The second look, after the unfolding, finds the same definition in front on both sides
only when both have come down by a common multiple of the factors. On the way to the product there are as many of those
as the greatest common divisor says.)

**A yes is safe, a no may be a mistake.** Each yes rests on a chain of legal steps. A no means that this procedure did
not find one. Up to version 4.37 Lean's rules were such that no program could always decide the question. By the simpler
rules of 4.38 a program can. The proof of that was finished in December 2026, and it is written in Lean itself
([metalean](https://github.com/intgrah/metalean)). But Lean's kernel is not that program, and its test is not even
transitive: a may equal b, and b equal c, while a against c is answered no. The [reference
manual](https://lean-lang.org/doc/reference/latest/The-Type-System/) says so. This costs convenience and not
correctness, as long as nothing in the kernel relies on a no. Lean's kernel remembered equal terms in classes, so a
question could be answered no at first and yes later. The part that makes recursors asks some questions twice, and
relied on getting the same answer. In August 2026 that became a proof of `False`
([lean4#14806](https://github.com/leanprover/lean4/pull/14806)).

**Running a proof need not come to an end.** There is a proof, complete and with no more behind it than the axiom
`propext` ([chapter 8](#8-quotients-and-axioms)), whose computation goes round in a circle for ever ([Abel and
Coquand](https://arxiv.org/abs/1911.08174)). It is in our corpus of things to accept, and it is accepted at once,
because of step 2: whoever compares two proofs looks at the statements and never runs them. Take step 2 away, and the
kernel runs this one until it gives up.

> **Try it.** Prove `(= (* 1000 1000) (* 1000 1000))` by `Eq.refl`, then `(= (* 10 10) 100)`, then `(= (* 30 30) 900)`.
> Which step of the list answers the first? (The two sides are equal, but they are not the same object. Nothing is
> multiplied, and yet it is not the quickest of the three: each 1000 is a pile of a thousand `Nat.succ`, and the piles
> are compared layer by layer.) What does the time of the last two tell you? `current-jiffy` from `(scheme time)`
> measures it.

## 7. Inductive types and recursors

Where do `Nat`, `And` and `List` come from? They are declared, all by the same mechanism. You say how the values of a
type are built, and you get one operation that takes them apart. The numbers take one line:

```scheme prelude.scm
(inductive Nat Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
```

So a number is `Nat.zero` or `Nat.succ` of a number, and 3 is short for `(Nat.succ (Nat.succ (Nat.succ Nat.zero)))`. The
operation that takes a number apart is a procedure every Schemer has written:

```scheme
(define (nat-rec base step n)
  (if (= n 0)
      base
      (step (- n 1) (nat-rec base step (- n 1)))))
(define (plus m n) (nat-rec m (lambda (k sum) (+ sum 1)) n))
(plus 3 4)
```
```text
7
```

It is the fold over a number that also shows `step` the smaller number. The kernel calls it the *recursor*, `Nat.rec`,
and it is the only thing that can be done with a number. The kernel has no recursion, no pattern matching and no `if`.
Those belong to the front end, which turns them into recursors ([chapter 12](#12-recursion)).

What the kernel's version has, and Scheme's has not, is a type:

```scheme
(check Nat.rec)
```
```text
Nat.rec : (forall ((motive : (-> Nat (Sort u))))
            (-> (motive 0)
                (forall ((x : Nat)) (-> (motive x) (motive (Nat.succ x))))
                (forall ((t : Nat)) (motive t))))
```

```lean
#check @Nat.rec
```
```text
@Nat.rec : {motive : Nat → Sort u_1} →
  motive Nat.zero → ((n : Nat) → motive n → motive n.succ) → (t : Nat) → motive t
```

Read it from top to bottom. The *motive* is a function from a number to a type; it says what is to be made for each
number. Then come the thing for 0, a step that makes the thing for x+1 out of the thing for x, and the number t. The
result is the thing for t.

With the motive `(fun (_) Nat)` the thing is always a number, and this is the recursion above. With the motive
`(fun (n) (= (+ 0 n) n))` the thing is *a proof about n*: from a proof for 0, and a way to get from a proof for x to one
for x+1, comes a proof for every number. **That is induction.** It is not one more principle of the logic. It is the
type of `Nat.rec`.

```scheme
(def (plus (m n : Nat)) Nat
  (Nat.rec (fun (_) Nat) m (fun (k sum) (Nat.succ sum)) n))
(reduce (plus 3 4))
(theorem (zero_add (n : Nat)) (= (+ 0 n) n)
  (Nat.rec (fun (n) (= (+ 0 n) n)) Eq.refl (fun (k ih) (congrArg Nat.succ ih)) n))
```
```text
7
```

`ih` is the usual name for the step's second argument, the *induction hypothesis*. `congrArg` turns a proof of `(= a b)`
into one of `(= (f a) (f b))`, so `(congrArg Nat.succ ih)` proves `(= (Nat.succ (+ 0 k)) (Nat.succ k))`. Wanted is
`(= (+ 0 (Nat.succ k)) (Nat.succ k))`. By computing, that is the same.

**What a declaration makes.**

```scheme
(inductive Tree Type
  (Tree.leaf Tree)
  (Tree.node (-> Tree Nat Tree Tree)))
(check Tree.rec)
```
```text
Tree.rec : (forall ((motive : (-> Tree (Sort u))))
             (-> (motive Tree.leaf)
                 (forall ((x : Tree) (x1 : Nat) (x2 : Tree))
                   (-> (motive x) (motive x2) (motive (Tree.node x x1 x2))))
                 (forall ((t : Tree)) (motive t))))
```

The kernel makes four constants out of this: the type, its two constructors and the recursor, with one rule of computing
for each constructor. A recursor always takes its arguments in this order: the parameters of the type; the motive; one
case for each constructor, which gets the constructor's fields and an induction hypothesis for every field that is a
tree, or a function that answers trees; the indices (see below); and last the value to take apart. In Lean's sources the
cases are called *minor premises* and the last argument the *major premise*.

Nobody hands a recursor to the kernel. It derives it from the constructors, and then checks what it derived. Checkers
that read recursors from a file and believed them have accepted false ones.

**Logic is declared the same way.** The connectives of [chapter 1](#1-a-proof-is-a-program) are types that live in
`Prop`:

```scheme prelude.scm
(inductive True Prop (True.intro True))
(inductive False Prop)
(inductive (And (a b : Prop)) Prop (And.intro (-> a b (And a b))))
(inductive (Or (a b : Prop)) Prop (Or.inl (-> a (Or a b))) (Or.inr (-> b (Or a b))))
```

`False` has no constructors, so its recursor has no cases: hand it a proof of `False` and it makes anything you like.
"From a contradiction everything follows" is not an axiom either. The library has it as `False.elim`: `(False.elim h)`
proves whatever is wanted, if h is a proof of `False`.

**And so is equality.**

```scheme prelude.scm
(inductive (Eq (implicit A : (Sort u)) (a : A)) (-> A Prop)
  (Eq.refl (Eq a a)))
```

There is one constructor, and it says that a thing equals itself. (That `(= (+ 2 2) 4)` has a proof is due to [chapter
6](#6-equal-by-computing): to the kernel, it is the same statement as `(= 4 4)`.) `A` and `a` are *parameters*, fixed
throughout the declaration. The argument that is left in `(-> A Prop)` is an *index*, which every constructor chooses
for itself. (It has nothing to do with the indices of [chapter 3](#3-terms).) So `(Eq a)` is a family of statements, one
for each thing that a might be equal to, and the constructor proves only the member `(Eq a a)`.

Its recursor says: to show something about x, given that a equals x, it is enough to show it about a. In other words,
*equals may be replaced by equals*:

```scheme
(check Eq.rec)
```
```text
Eq.rec : (forall ((implicit A : (Sort u)) (implicit a : A) (motive : (forall ((x : A)) (-> (= a x) (Sort u_1)))))
           (-> (motive a Eq.refl) (forall ((implicit x : A) (t : (= a x))) (motive x t))))
```

(`implicit` marks what is left out in a call. So one writes three arguments, `(Eq.rec motive case h)`.) The motive says
where to replace. A Schemer's notation for a statement with a gap in it is
quasiquote:

```scheme
(define (move motive a b) (list 'from (motive a) 'to (motive b)))
(move (lambda (x) `(= (+ ,x 1) y)) 'a 'b)
(move (lambda (x) `(= ,x a)) 'a 'b)
```
```text
(from (= (+ a 1) y) to (= (+ b 1) y))
(from (= a a) to (= b a))
```

The second line is the proof that equality is symmetric. `(= a a)` holds by `Eq.refl`; knowing that a equals b, move it
to `(= b a)`:

```scheme
(theorem (symm (A : Type) (a b : A) (h : (= a b))) (= b a)
  (Eq.rec (fun (x _) (= x a)) Eq.refl h))
```

The motive is given x, and also the proof that a equals x. It has no use for the proof, hence the `_`.

**The rule K.** A recursor computes when it sees a constructor, and so this one should wait for `Eq.refl` itself. The
kernel goes a step further. All proofs of a statement count as equal, so every proof h of `(= a a)` is as good as
`Eq.refl`, and `(Eq.rec m h)` is m. This is the rule K of [chapter 6](#6-equal-by-computing). It says that a cast from a
type to itself does nothing, whatever the proof behind it may be. (`(Eq.mp h x)` is x, moved to another type by a proof
h that the two types are equal.)

```scheme
(theorem (cast_eq (A : Type) (h : (= A A)) (x : A)) (= (Eq.mp h x) x) Eq.refl)
```

Lean's library has the same theorem under this name, and proves it by `rfl`.

The kernel does not know that equality is symmetric, or transitive, or that functions respect it. All this is proved, in
Lean as here, from one recursor. The tactic `rw` is a program that finds the motive for you.

> **Try it.** Prove with `Eq.rec` that equality is transitive: `(= a c)` from `(= a b)` and `(= b c)`.

**What a declaration may not do.** Three rules keep declarations harmless. Behind each stands a contradiction, and
[chapter 9](#9-how-a-kernel-goes-wrong) shows it.

```scheme
(inductive Big Type (Big.mk (-> Type Big)))
(inductive Bad Type (Bad.mk (-> (-> Bad False) Bad)))
(inductive Wrong Type (Wrong.mk (-> Nat Nat)))
```
```text
inductive Big is refused
  (kernel) constructor field is in too large a universe Big.mk _
inductive Bad is refused
  (kernel) the type occurs to the left of an arrow Bad.mk _
inductive Wrong is refused
  (kernel) constructor does not make its own type Wrong.mk Nat
```

```lean
inductive Big : Type
  | mk : Type → Big
inductive Bad : Type
  | mk : (Bad → False) → Bad
```
```text
Invalid universe level in constructor `Big.mk`: Parameter has type
  Type
at universe level
  2
which is not less than or equal to the inductive type's resulting universe level
  1

(kernel) arg #1 of 'Bad.mk' has a non positive occurrence of the datatypes being declared
```

1. *A type may not hold something larger than itself.* A field must live in a universe no higher than the type's own.
   Statements are exempt, and pay for it below.
2. *No field may be a function that is given a value of the type.* A constructor may take trees, and functions that
   answer trees, but not a function to which one hands a tree. In Scheme, a record that holds a procedure which takes
   such a record is an everyday thing, and one way to loop without naming anything. The rule is called *strict
   positivity*.
3. *A constructor makes its own type*, with the type's own parameters, and the type may not stand in its own index.
   Wherever else a constructor mentions the type, the parameters must be the same ones. The kernel looks for that in the
   text, before it computes anything, because computing can make a mention disappear.

**Nothing but a proof may be made from a proof.** The fourth rule limits the recursor. All proofs of a statement count
as equal (proof irrelevance, [chapter 6](#6-equal-by-computing)), so nothing may depend on which one it was given. Take
`(or True True)`: it has a proof by the left side and one by the right. A function that answered 0 for the first and 1
for the second would make 0 equal to 1. So the motive of `Or.rec` must lead to a statement, never to data. The same
holds for `Exists`: a proof that there is a number with some property may be used to prove other things, but the number
cannot be taken out. (`match` takes a value apart, with a clause for each constructor; `inl` is short for `Or.inl`.)

```scheme
(def (side (h : (or True True))) Nat
  (match h ((inl _) 0) ((inr _) 1)))
```
```text
def side is refused
  a proof may only be taken apart to make another proof, and this is not one: Nat
```

```lean
def side (h : True ∨ True) : Nat :=
  match h with
  | .inl _ => 0
  | .inr _ => 1
```
```text
Tactic `cases` failed with a nested error:
Tactic `induction` failed: recursor `Or.casesOn` can only eliminate into `Prop`
```

Some statements have nothing to tell, and their recursors may make data. `False` has no proof at all. A proof of `And`
is only a parcel of other proofs. `Eq` has one constructor without fields. Programs need this: `(Eq.mp h x)` moves a
*value* x from one type to an equal one, by the recursor of `Eq`. The exact rule is `large-elimination?` in
[`kernel.scm`](../lib/patina/proof/kernel.scm), and the comment above it says why it is what it is. It is
the rule of Lean 4.38. Up to 4.37 a few more were let through ([chapter 12](#12-recursion)).

**And not equal?** That the kernel refuses a proof of `(= 0 1)` does not prove the opposite. For that a recursor makes a
*statement* for each number. If 0 were 1, then `(isZero 0)`, which is `True`, would be `(isZero 1)`, which is `False`:

```scheme
(def (isZero (n : Nat)) Prop
  (match n (zero True) ((succ k) False)))
(theorem zero_ne_one (not (= 0 1))
  (fun (h) (Eq.mp (congrArg isZero h) True.intro)))
```

**Left out here.** Lean also takes *mutual* types, which refer to each other, and *nested* ones such as `node : List
Tree → Tree`. Its kernel turns a nested type into a mutual one by making a private copy of `List`, and in that
translation sat the best known bug of 2026. Our kernel has neither, and no theorem of the ladder misses them.
*Structures* are inductive types with one constructor, for which Lean adds direct access to the fields. The kernel has
that ([chapter 23](#23-reading-leans-own-proofs)), the front end has not.

> **Try it.** Write down the type of `List.rec`, then compare with `(check List.rec)`. (The constructors are `List.nil`
> and `List.cons`.) Then declare the even numbers as a family of statements, and prove that 4 is even:
> `(inductive Even (-> Nat Prop) (Even.zero (Even 0)) (Even.step (forall ((n : Nat)) (-> (Even n) (Even (+ n 2))))))`

## 8. Quotients and axioms

**Quotients.** Write fractions as pairs, and 1/2 and 2/4 are different pairs for one number. You would like a type in
which they are *equal*. In Scheme the best you can do is to keep every pair in lowest terms, or to promise that nobody
looks inside. A quotient turns the promise into a type. For a type A and a relation r on it, `(Quot r)` is A as seen by
somebody who cannot tell related things apart.

```scheme
(check Quot.mk)
(check Quot.lift)
(check Quot.sound)
```
```text
Quot.mk : (forall ((implicit A : (Sort u)) (r : (-> A A Prop))) (-> A (Quot r)))
Quot.lift : (forall ((implicit A : (Sort u)) (implicit r : (-> A A Prop))
                     (implicit B : (Sort v)) (f : (-> A B)))
              (-> (forall ((a b : A)) (-> (r a b) (= (f a) (f b)))) (Quot r) B))
Quot.sound : (forall ((implicit A : (Sort u)) (implicit r : (-> A A Prop))
                      (implicit a b : A))
               (-> (r a b) (= (Quot.mk r a) (Quot.mk r b))))
```

`Quot.mk` wraps a value. `Quot.lift` is the way out: it applies f to what is inside, and demands a proof that f gives
equal results for related values. `Quot.sound` says that related values are equal once they are wrapped. The kernel
knows `Quot`, `Quot.mk`, `Quot.lift` and `Quot.ind`, which proves things about every wrapped value. The last two
compute: `(Quot.lift f h (Quot.mk r a))` is `(f a)`, and `Quot.ind` does the same with a proof. `Quot.sound` is an
axiom.

This is good for more than fractions. Call two functions related when they agree on every argument. In the quotient they
are equal. "Apply it to x" respects the relation, so the equality can be brought back out of the quotient:

```scheme
(def (Agree (A B : Type) (f g : (-> A B))) Prop
  (forall ((x : A)) (= (f x) (g x))))
(def (call (A B : Type) (q : (Quot (Agree A B))) (x : A)) B
  (Quot.lift (fun (f) (f x)) (fun (f g h) (h x)) q))
(theorem (funext (A B : Type) (f g : (-> A B)) (h : (Agree A B f g))) (= f g)
  (congrArg (call A B) (Quot.sound h)))
(print axioms funext)
```
```text
'funext' depends on axioms: (Quot.sound)
```

*Functions that agree everywhere are equal.* In Lean this is a theorem too, with the same proof. The last step is done
by eta: `(call A B (Quot.mk _ f))` computes to `(fun (x) (f x))`, and that is f.

**Axioms.** An axiom is a declaration without a value. The kernel checks that its type is a type and believes the rest.
Lean's library has three, and all of Mathlib rests on them:

| Axiom | Says |
|---|---|
| `propext` | statements that imply each other are equal |
| `Quot.sound` | related values are equal in the quotient |
| `Classical.choice` | given a proof that a type is not empty, here is a value of it |

Choice is the bold one. It makes a value out of a proof, which [chapter 7](#7-inductive-types-and-recursors) forbade,
and so there is no program behind it: a program that asks it for a value cannot be run. Proofs inside a program may use
it.

"Every statement is true or false" is not on the list, because the three together prove it. The argument is Radu
Diaconescu's (1975). Take a statement p. Let U be the predicate "x is `True`, or p", for statements x, and V the
predicate "x is `False`, or p". Each holds of something, so choice picks a u for U and a v for V, and we know why each
of them fits. If the reason is p in one of the two cases, then p holds. Otherwise u is `True` and v is `False`, and then
p cannot hold. For p would make U and V the same predicate, and from the same predicate choice picks the same thing, but
`True` is not `False`. The ladder has this proof, step by step.

**The report.** Since anything can be assumed, a proof should say what it assumed:

```scheme
(axiom (em (p : Prop)) (or p (not p)))
(theorem (not_not (p : Prop)) (-> (not (not p)) p)
  (fun (h) (match (em p) ((inl hp) hp) ((inr np) (False.elim (h np))))))
(print axioms not_not)
(theorem (cheat (n : Nat)) (= n 0) sorry)
(print axioms cheat)
(print axioms Nat.add)
```
```text
'not_not' depends on axioms: (em)
'cheat' depends on axioms: (sorry)
'Nat.add' does not depend on any axioms
```

```lean
theorem not_not' (p : Prop) : ¬¬p → p := fun h =>
  match Classical.em p with
  | .inl hp => hp
  | .inr np => False.elim (h np)
#print axioms not_not'
theorem cheat (n : Nat) : n = 0 := sorry
#print axioms cheat
```
```text
'not_not'' depends on axioms: [propext, Classical.choice, Quot.sound]
declaration uses `sorry`
'cheat' depends on axioms: [sorryAx]
```

`sorry` stands for a proof you have not written yet. In Lean and here it is an axiom that proves anything, so it shows
up in the report. The report is the first thing to ask for when somebody else wrote the proof. It lists what the
environment says, and checks nothing.

> **Try it.** State `propext` as an axiom and use it to prove `(= (and p q) (and q p))` for statements p and q.

## 9. How a kernel goes wrong

A kernel is worthless once it accepts a proof of `False`, because from `False` everything follows. This chapter shows
how that happens and what this library does about it.

**One guard removed.** The second rule of [chapter 7](#7-inductive-types-and-recursors) refuses a field that is a
function on the type itself. Suppose it did not. Then this would pass:

```text
(inductive Bad Type (Bad.mk (-> (-> Bad False) Bad)))
(theorem (no_bad (b : Bad)) False
  (match b ((mk f) (f b))))
(theorem paradox False
  (no_bad (Bad.mk no_bad)))
```

`no_bad` opens a `Bad`, finds inside a function that refutes every `Bad`, and applies it to the one at hand. So there is
no `Bad`. But `no_bad` is itself a function that refutes every `Bad`, and `(Bad.mk no_bad)` wraps it up as one. Take
away the types and what is left is `((lambda (x) (x x)) (lambda (x) (x x)))`.

**A gallery.** The guards that matter most each have such a story:

| The guard | What gets in without it |
|---|---|
| `Type` is not in `Type` | Hurkens' short form of Girard's paradox |
| A function into data lives at the larger of its two levels | the same term again, in what is known as System U⁻ |
| A field is no larger than its type | Russell's set of all sets that do not contain themselves |
| The type does not stand left of an arrow | the one above, which is Curry's paradox. Functions from the type to itself will do too, by their induction hypothesis. And two arrows deep it is no better: Coquand and Paulin, 1988 |
| No data out of a proof | which side of an "or" was proved; the witness of an "exists" |
| Only proofs are irrelevant | `True` and `False` have the same type, so they would be equal |
| The type is not in its own index | a liar: a statement that says of itself that it fails |
| A constructor keeps the type's parameters | a proof of p that claims to be a proof of `False` |
| A constructor makes its own type | a constructor of `False` |
| Universe parameters are declared | a parameter that means whatever is around it |
| A name is declared once | P is true when it is proved, and false when it is used |
| `Eq` is the real equality when quotients are added | a quotient that forgets to keep its promise |
| `Nat` is the real one when a number is written in one piece | whatever is called `Nat` has the element 0, and `False` can be called `Nat` |
| A field may be taken out of a proof only if it is a proof | which proposition an "exists" was about, as in row five |
| Any two values of a type are equal only if nothing tells them apart | `True` and `False`, each in a box |
| A type may not claim that it can do more than it can | the other half of row five: which side of an "or" was proved |

Every row is a test. [`paradox.scm`](../crates/patina-tests/tests/scheme/proof/paradox.scm) has the full proof of
`False` for each, and it is tried twice: on the kernel, which must refuse it, and by
[`check_kernel.py`](../scripts/proof/check_kernel.py) on a copy of the kernel with that one guard taken out, which must
accept it. (For two rows the check of the recursor has to go too, since it would refuse them a second time.) Without the
second half one would not know that the test tests anything.

**What happened to Lean.** In July and August 2026 eight ways were found to make Lean's kernel accept `False`. Two were
reported from outside. The other six came out of a hunt in which language models attacked the kernel on purpose. Most
needed a program that hands the kernel a declaration which cannot even be written in Lean's own syntax, and all were
repaired. The lessons are the best guide to writing a kernel that we know of:

| Bug | What was wrong | What we take from it |
|---|---|---|
| [#14484](https://github.com/leanprover/lean4/issues/14484) | the value of one kind of declaration was not searched for free variables | one check at the door, for every kind |
| [#14576](https://github.com/leanprover/lean4/issues/14576) | arguments of nested types were dropped before anybody checked them. It was found in a 300-line "disproof" of the Collatz conjecture | check what you were given before you rewrite it. No nested types |
| [#14613](https://github.com/leanprover/lean4/pull/14613) | `Sort (imax 1 0)` was not recognised as `Prop` | compare levels by their value |
| [#14616](https://github.com/leanprover/lean4/pull/14616) | a declaration could name a helper type that the kernel makes for itself while it works | the kernel makes one name, `T.rec`, and checks that it is free |
| [#14806](https://github.com/leanprover/lean4/pull/14806) | equal terms were remembered in classes | remember only what was asked and answered |
| [#14807](https://github.com/leanprover/lean4/pull/14807) | "is this a statement?" said no to something that was not a type at all | yes, no and nonsense are three answers |
| [#14833](https://github.com/leanprover/lean4/pull/14833) | Linux builds used an old library for big integers, which computes wrongly in a corner case | no built-in arithmetic |
| [#14838](https://github.com/leanprover/lean4/pull/14838) | a reference count overflowed after 18 GB | the runtime is trusted too. Check on a second one |

A kernel without nested types, built-in arithmetic and fields of fixed width cannot have most of these, and ours
remembers little, and never that two things are equal ([chapter 17](#remembering)). Of the seventeen bugs in Lean 4's
history that led to `False`, we count six behind guards that this kernel needs too: one about levels, three about data
out of a proof, one about a type in its own index, and one about a free variable.

**One of our own.** The first version of this kernel could be fooled with nothing but `set-car!`. A term such as `(@
AllEqual 0)` holds a list, and the kernel kept the list it was handed. (This is the kernel's own notation: the constant
`AllEqual`, taken at the universe level 0. The list is that of the levels. `(AllEqual p)` was defined there as "any two
values of p are equal".) So a program could prove that any two proofs of one statement are equal, which is true; then
change the 0 in its own copy of the list to 1; and now the checked theorem said that any two *numbers* are equal. No
rule was wrong. In Lean a term cannot be changed once it is made. In Scheme whoever holds a pair can change it. The
kernel now copies every list on its way in and on its way out, and
[`door.scm`](../crates/patina-tests/tests/scheme/proof/door.scm) keeps six such attempts. We found the hole by attacking
the kernel on purpose, after all the tests above had passed.

**It must also answer.** Sixty `let` lines, each of which uses the one before it twice, describe a term with 2⁶⁰ parts.
That alone is no trouble. The kernel checks them line by line and is done at once ([chapter 5](#5-typing)). But a type
may speak about the last line, for instance that of a proof that it equals itself. Then the kernel has to look through
all the parts, to see where a variable stands. A kernel that sets out to do so is not wrong, but it will never say so.
Ours counts its steps and gives up after five million, which takes some seconds on Patina's VM and more than a minute on
its tree-walker; `set-step-limit!` allows fewer. Giving up is an error like the others, and says nothing about the
truth. Lean's kernel has such a limit too: the message is `(kernel) deterministic timeout`. It is easy to forget a place
where steps have to be counted. Ours did not count its walks over universe levels, until somebody wrote forty short
definitions, each at a level that holds the one before it twice. Nor did it count its search for the new type in a
constructor's fields, which was found by reading, long after all tests had passed
([#1240](https://github.com/avalonalex/patina/issues/1240)). And then one step turned out to be as long as you like: a
function with 1,000 arguments was taken apart and put together again for the price of one. With 2,000 arguments, `gave
up` was still not there after 100 seconds ([#1244](https://github.com/avalonalex/patina/issues/1244)). A step is now one
place in a term or one element of a list.

**What you read.** A name helps only the reader, so the kernel took any value for the name of a variable. Then somebody
proved that not every number is 1, and called the variable `1`. It was printed as
`(-> (forall ((1 Nat)) ((@ Eq 1) Nat 1 1)) False)`: if 1 = 1, then `False`. The kernel had proved something true and
showed something false ([#1245](https://github.com/avalonalex/patina/issues/1245)). A name must be a symbol now, and the
printer changes one that could be taken for something else. A symbol can be called `+0`, too. An axiom about every
universe level was shown as one about level 0, because its parameter had that name
([#1255](https://github.com/avalonalex/patina/issues/1255)). The second check now prints it as `|+0|`.
Then `print` turned out to be just as easy to fool. A definition can be called `|(= 1 2)|`, and a sign like `=` can be
given another meaning after a statement was made. On Gauche a file could even hold a name with the letters of `False`
that is another symbol ([#1261](https://github.com/avalonalex/patina/issues/1261)).

**What you wrote.** A kernel can be right about the wrong statement. An early version of our front end read `(forall ((p
: Prop)) True False)` as "for every p, `True`", dropped the second body without a word, and proved it. Later somebody
left out the name in `(forall ((x : False)) False)` and wrote `(forall ((: False)) False)`. That was read as `False`,
and so a statement which is false as it stands was proved. And in a `match`, `((succ zero) …)` looks like the number 1,
but it was read as "every number above 0", with `zero` as a new name for the number before. (Lean reads `.succ zero` in
the same way, and warns you that the "local variable 'zero' resembles constructor 'Nat.zero'".) In a type with the
constructors `a` and `T.a`, `match` took the clause for `a` in both cases, and never read the other
([#1260](https://github.com/avalonalex/patina/issues/1260)). Now a full name comes first. A statement could even be
changed by its own proof ([chapter 10](#10-filling-in-what-you-left-out)). The rest is refused now, and so is every
term, command and tactic with a part too many or too few. The tests have more than 250 such texts, most of them in
[`front.scm`](../crates/patina-tests/tests/scheme/proof/front.scm) and
[`tactics.scm`](../crates/patina-tests/tests/scheme/proof/tactics.scm). (On chibi some of them crashed at first in place
of being refused. The test of a shape stood beside the code that took the shape apart, as two operands of one call, and
in Scheme either may come first.) The same can happen on the way out. Like Lean, `print` leaves out implicit arguments,
so two statements can look alike of which one is true and one is false. Where it matters, `term->core` leaves nothing
out. (In Lean, `set_option pp.all true` does that. For a very long statement `pp.maxSteps` has to go up as well.)

**How the guards are kept.** Besides the gallery there is
[`check.scm`](../crates/patina-tests/tests/scheme/proof/check.scm), a corpus of 178 declarations that must be accepted
and one of 112 that must be refused, and everything runs on Patina's two backends, on chibi and on Gauche. But who tests
the tests? A script plants mistakes in the kernel, one at a time, and some test has to notice each. This is worth more
than it sounds. The first version of our corpora had been written with care, and it missed ten of the first nineteen
mistakes that were planted, several of which let `False` through. So we mended the corpora, until they found every
mistake we could think of. Then somebody else planted 23 others, and five that let `False` through went unnoticed again.

So in the end we left it to nobody's imagination. A second script, [`mutate.py`](../scripts/proof/mutate.py), makes
every simple mistake there is. It replaces each condition in the kernel by "yes" and by "no", changes each comparison
and each number, puts one of its arguments in the place of each call, exchanges two arguments, and leaves out a step. At
that time all 57 mistakes that anybody had thought of were noticed. Of the script's first 734, 159 were not. Most of
these did no harm, because they only took away a shortcut, changed a name, or removed the second of two checks. But one
of them was to forget the search for free variables in the proof of a theorem. That is the first bug in the table above,
and with it `False` is proved by a variable that nobody introduced. The guard had been there from the start. But if
somebody had taken it out, no test would have told us.

Now the script makes 5,329 mistakes, and no test notices 350 of them. We have read these one by one, and
[`harmless.json`](../scripts/proof/harmless.json) says of each why it is harmless. Writing the reason down is the point.
At first it was 221, and "a shortcut, no doubt" would have passed for all of them. But for some no reason could be
found, because they did harm: with one, the kernel compared two large types without counting its steps, and might never
have come back; with another it refused types that are right. So the tests got more rows. Now they find each single slip
that anybody could name. What they cannot find is a rule that was misunderstood from the start, for then the tests are
wrong as well. For that one needs another judge ([chapter 20](#20-how-it-is-tested)).

Nor can they find what nobody thought of. So before the rest was built on the kernel, somebody who had not written it
got the task to break it. They tried lists that change, error handlers that return, variables numbered 1/2 and types
that hide in themselves behind a `let`, and they built 130,000 terms at random. No proof of `False` came out of it. But
the two stories above did, the step without a length and the variable called `1`. Neither is a wrong rule, and no test
had asked about them.

**The program around the kernel.** The kernel hands out records, and `define-record-type` hides their constructor by
scope. That is a convenience and no wall. In Patina a program can reach into any record. And `(set! error list)` in a
program changes `error` for the kernel as well, whose refusals then go unheard. R7RS calls such an assignment an error,
but Patina, chibi and Gauche all carry it out. A [test](../crates/patina-repl/tests/proof_file.rs) does both. It turns a
proved theorem `True` into a "proved" `False`, and from then on `1 = 2` has a proof that rests on no axioms. Lean is no
different. A Lean file can run any code while it is being checked, and the [reference
manual](https://lean-lang.org/doc/reference/latest/ValidatingProofs/) shows one that adds a false theorem with a
spotless report.

The answer is the same for both: do not believe the process in which the proof was made. Write the declarations to a
file, and check the file in a new one. The test does this with what the forger leaves behind, and the forgery is found
at once. At the end of the program that has the proof one writes the file:

```text
(import (scheme file) (patina proof file))
(call-with-output-file "theorems.txt"
  (lambda (port) (write-declarations (proof-environment) port)))
```

For the new process two lines are enough, here in a file `check.scm`. It loads the kernel and nothing that was needed to
find the proof. If anything is refused, or if there is no theorem of that name, it ends with an error:

```text
(import (patina proof file))
(check-file "theorems.txt" 'zero_add)
```

It must also load the right kernel. A directory called `lib` in the place where Patina is started comes before the
libraries that are built in, so whoever wrote the proof could have put another kernel there. The option
`--isolated-libraries` prevents that: `patina --isolated-libraries check.scm`.

This is what it prints. (`check-port` does the same for a port. Here it runs in the old process, so it proves nothing.)

```scheme
(import (patina proof file))
(theorem (zero_add (n : Nat)) (= (+ 0 n) n)
  (Nat.rec (fun (n) (= (+ 0 n) n)) Eq.refl (fun (k ih) (congrArg Nat.succ ih)) n))
(define file (open-output-string))
(write-declarations (proof-environment) file)
(check-port (open-input-string (get-output-string file)) 'zero_add)
```
```text
Checked: 54 declarations, 14 of them theorems.
Theorem zero_add
  (forall ((n Nat)) ((@ Eq 1) Nat (Nat.add Nat.zero n) n))
  It does not depend on any axioms.
#t
```

| Step | What you know then | In Lean | Here |
|---|---|---|---|
| 1 | the front end and the kernel had no objection | no error in the editor | the command returned |
| 2 | what the proof rests on | `#print axioms` | `(print axioms …)` |
| 3 | a fresh process agrees | `lake check` | `patina --isolated-libraries check.scm`, with `check-file` in it |
| 4 | another kernel agrees | `lake check --paranoid`, with two more kernels (four in 4.37.1) | a second kernel, and Lean's own ([chapter 20](#20-how-it-is-tested)) |
| — | the statement says what you meant | only you can tell | only you can tell |

The third step says that the theorems follow from the definitions *in the file*. It does not say that these are the
definitions you know. A file may declare a `Nat.add` that always answers 5. Then `2 + 2 = 5` is a theorem in it, and
every kernel accepts that. So `check-file` compares with the prelude, and says that this `Nat.add` is not the one you
know. Of the other names in the statement and in the axioms it says which ones you have to read. If the author may be
trying to cheat, compare those with a version that you wrote yourself. In Lean, `lake comparator` does this.

**What this library promises.** No mistake outside the library `(patina proof kernel)`, which is `kernel.scm` and the
list of exports in `kernel.sld`, can turn into a false theorem, wherever it is: in a tactic, in the elaborator, or in
the head of the author. It does not promise that the kernel has no mistakes, that Patina has none, or that a hostile
program in the same process can be held off.

> **Try it.** Make a copy of the directory `lib`, outside of the repository. In its `patina/proof/kernel.scm`, take the
> line out of `check-header` that refuses a second declaration of a name. Start the REPL with `-I` and the copy, and
> prove `False`. (Row eleven of the gallery has the idea.)

## 10. Filling in what you left out

The kernel needs every detail, and nobody would want to write them. Here is a proof of one line, and below it what the
kernel was given:

```scheme
(import (patina proof kernel) (patina proof core))
(theorem (chain (a b c : Nat) (h : (= a b)) (k : (= b c))) (= a c)
  (Eq.trans h k))
(display (term->core (declaration-value (environment-ref (proof-environment) 'chain))))
```
```text
(fun ((a Nat) (b Nat) (c Nat) (h ((@ Eq 1) Nat a b)) (k ((@ Eq 1) Nat b c)))
  ((@ Eq.trans 1) Nat a b c h k))
```

(In this notation of the kernel's, `(@ Eq.trans 1)` is `Eq.trans` at the universe level 1. In what you type, `@` says
that no argument is left out, as in Lean: `(@ Eq Nat a b)`.)

`Eq.trans` has a universe level and six arguments: a type, three values and two proofs. You wrote the proofs. The rest
was found by the *elaborator*, the part between what you write and what the kernel reads. Such arguments are marked in
the type of the constant, in Lean by braces, `{a b c : α}`, and here by the word `implicit`. The levels are not marked,
because they are hardly ever written.

**Holes.** The elaborator puts a *hole* in every place that was left empty. Lean calls them metavariables and prints
them like `?m.9`. Then it compares what is wanted with what is there, and fills a hole whenever that makes the two
equal. This is *unification*. You know its little sister: when `syntax-rules` matches a pattern against a form, only the
pattern has holes. In unification both sides may.

```scheme
(define (hole? x) (and (symbol? x) (char=? #\? (string-ref (symbol->string x) 0))))
(define (look x known)
  (let ((p (and (hole? x) (assq x known)))) (if p (look (cdr p) known) x)))
(define (unify a b known)               ; known: ((hole . value) ...), or #f
  (let ((a (look a known)) (b (look b known)))
    (cond ((eqv? a b) known)
          ((hole? a) (cons (cons a b) known))
          ((hole? b) (cons (cons b a) known))
          ((and (pair? a) (pair? b))
           (let ((known (unify (car a) (car b) known)))
             (and known (unify (cdr a) (cdr b) known))))
          (else #f))))
(unify '(= ?a ?b) '(= (f (f x)) y) '())
(unify '((= ?a ?b) (= ?b ?c)) '((= x (g ?d)) (= (g y) z)) '())
```
```text
((?b . y) (?a f (f x)))
((?c . z) (?d . y) (?b g ?d) (?a . x))
```

In the first, `Eq.trans` wants a proof of `(= ?a ?b)`, was given one of `(= (f (f x)) y)`, and two holes are filled. In
the second, `?b` got a value on the way, `(g ?d)`, and meeting `(g y)` then filled `?d`, a hole of the other side.

**What makes the real thing harder.** Three things.

1. *Terms compute.* `(+ n 0)` and n look different and are equal. When two shapes do not fit, the unifier has to compute
   a step and look again, much as the kernel does. How eagerly it unfolds definitions is a setting in Lean, called
   *transparency*: `rfl` tries hard, and `simp`, which rewrites with a list of equations ([chapter
   13](#13-letting-the-machine-search)), looks only through definitions that are marked for it. All this has a price,
   and sometimes it doubles with every step ([chapter 6](#6-equal-by-computing)). The kernel gives up after five million
   steps, and the unifier after 100,000 comparisons. No proof in our tests needs more than 1,300.
2. *A hole can stand for a function.* What is `?f`, if `(?f n)` should be `(= (+ 0 n) n)`? If n is a variable, and one
   that the value of `?f` may not mention by itself (see 3), there is one answer: `(fun (n) (= (+ 0 n) n))`. This easy
   case, a hole applied to different variables, is known as a *pattern* and goes back to Dale Miller. For `(?f 0)` there
   are many answers, and the general problem cannot be decided. Lean then guesses, or gives up. Motives are found more
   directly: the value that is taken apart is replaced by a variable wherever it stands in the goal.
3. *A hole has a place.* If it was made inside `(fun (x) …)`, its value may mention x, and otherwise not. So each hole
   keeps a list of what may occur in it, and filling it checks this.

In a proof none of this has to be right. If a hole is filled badly, the term is wrong, and the kernel says so. In a
*statement* it does have to be right. Lean accepts `theorem half : 1 / 2 = 0 := rfl`, because it fills the hole for the
type of the numbers with `Nat`, and there division rounds down.

**In which order?** From the outside in: the elaborator knows which type is wanted and passes it down. `Eq.refl` alone
does not say what is equal to itself; where a proof of `(= (+ 2 2) 4)` is wanted, it does. What cannot be decided yet is
put off until more is known. `by` blocks come last, when the statement they have to prove is as complete as it will get.

**Who may fill a hole?** Universe levels are left out so often that one forgets them:

```scheme
(theorem (irrel (p : Prop) (a b : p)) (= a b) Eq.refl)
(theorem (all-equal A (a b : A)) (= a b) (irrel A a b))
```
```text
theorem all-equal is refused
  type mismatch A has type (Sort u_1) but is expected to have type Prop
```

The first is right: two proofs of one statement are equal. The second says that any two values of any type are equal,
and that is wrong. But nothing was written about A, so its level is a hole. Our front end once left it open until the
proof had been read. The proof wanted a statement there, the hole became 0, and what was declared was the first theorem
again, under the name of the second ([#1256](https://github.com/avalonalex/patina/issues/1256)). The kernel had no
reason to object, since what it was given is true. Lean does better, and now this library does the same: when the
statement has been read, each level that is still open becomes a parameter, `u_1` and so on, and only then does the
proof get its turn. A definition of data may still choose, because there the value is what one is interested in.

Between "written" and "open" there is a third case, a level about which something is known that does not decide it:

```scheme
(theorem (any-eq A B C D (a b : A) (h : (= (-> A B) (-> C D)))) (= a b) Eq.refl)
```
```text
theorem any-eq is refused
  stuck at solving universe constraint (imax ?u20 ?u21) = (imax ?u17 ?u18)
```

The two arrows are said to be equal, so they live in the same universe, and there are many ways to arrange that. One of
them is that A to D are statements. The front end took that one, and declared a truth about statements where a falsehood
about types had been written ([#1267](https://github.com/avalonalex/patina/issues/1267)). It may guess in a proof, since
the kernel checks the outcome, but in a statement the outcome is all there is. Lean refuses with these words. In two
cases it does choose, and we follow it: from `(max u 1) = (max v 1)` it takes u = v, and from `u = (max u 1)` that u is
the larger of 1 and something.

One more thing happens at this point in Lean, and not here. `+` is not one function. It stands for whatever addition the
type at hand has, and the elaborator looks that up in a table of *instances*, as Haskell does for type classes. In
`2 + 2 = 4` four such searches are hidden, one for `+` and one for each number. In this library `+` is short for
`Nat.add`.

**Two answers to the old problem of names.** Lean has macros, and so it needs hygiene. In a Lean quotation, every
identifier that the *macro* writes gets a number attached to its name, a fresh one for each expansion. The `x` in ``
`(fun x => $e) `` becomes something like `x._hyg.7` and can never capture a user's `x`. Schemers know this as explicit
renaming; in Lean the renaming is written for you. Patina, like Racket, uses sets of scopes instead
([MACRO_SYSTEM.md](MACRO_SYSTEM.md)), which can also handle macros that are local to an expression. Lean has none of
those, so what a macro refers to is always [at the top level](https://arxiv.org/abs/2001.10490), and less is enough.
This library has `notation!`, which makes `or` stand for the constant `Or`, and needs a little hygiene too: what a
notation stands for is looked up among the constants and never among the variables, and no declaration may take the name
of a notation, nor a notation the name of a constant. That holds for names that the library makes as well, such as
`T.rec` for a type `T`. The words of the language, such as `fun`, are no names at all. And if a variable is called
`False`, then `_root_.False` is still the constant, in Lean and here, and a goal that has both shows it that way. What
a tactic writes itself, as `rfl` writes `Eq.refl`, is always the constant. `print` and `print axioms` read a name as a
proof does, so `(print axioms +)` answers for `Nat.add`. Either way the matter is closed before the kernel: there,
variables are numbers.

In this library a statement is quoted. `(theorem …)` is a `syntax-rules` macro that hands over its text as a list, so
the names in it are the proof language's own and have nothing to do with Scheme's bindings.

**How holes are kept.** Lean stores them in immutable tables, so that going back to an earlier state means using the
earlier table. Here a hole is a free variable with a slot, and a list of all slots that were filled, the *trail*, says
what to empty again. Prolog systems do it like that.

> **Try it.** `(unify '?a '(f ?a) '())` succeeds. Why is that a mistake, and which test is missing? Then ask for
> `(check (Eq.symm Eq.refl))` and find out which holes nothing can fill. (`(check Eq.symm)` shows what was left out.)

## 11. Tactics

With `by`, a proof becomes a script for a small machine. Its state is a list of *goals*, and a goal is a hole that you
fill: what is to be proved, and what may be used. A tactic fills the first hole with a term that may have new holes in
it. `trace_state` shows the state:

```scheme
(theorem (zero_add (n : Nat)) (= (+ 0 n) n)
  (by (induction n
        (zero (rfl))
        ((succ k ih)
          (trace_state)
          (rewrite Nat.add)
          (trace_state)
          (rewrite ih)
          (trace_state)
          (rfl)))))
(print zero_add)
```
```text
k : Nat
ih : (= (+ 0 k) k)
⊢ (= (+ 0 (Nat.succ k)) (Nat.succ k))
k : Nat
ih : (= (+ 0 k) k)
⊢ (= (Nat.succ (+ 0 k)) (Nat.succ k))
k : Nat
ih : (= (+ 0 k) k)
⊢ (= (Nat.succ k) (Nat.succ k))
theorem zero_add : (forall ((n : Nat)) (= (+ 0 n) n))
  := (fun ((n : Nat))
       (Nat.rec (fun ((t : Nat)) (= (+ 0 t) t))
                Eq.refl
                (fun ((k : Nat) (ih : (= (+ 0 k) k)))
                  (Eq.mpr (congrArg (fun ((x : Nat)) (= x (Nat.succ k))) (Nat.add.eq_2 0 k))
                    (Eq.mpr (congrArg (fun ((x : Nat)) (= (Nat.succ x) (Nat.succ k))) ih)
                      Eq.refl)))
                n))
```

Above `⊢` stands what is known, after it what is wanted. `induction` made one goal for each constructor. `rewrite` with
the name of a definition uses one of its equations, here `(= (+ n (succ k)) (succ (+ n k)))`. After `(rewrite ih)` both
sides are the same.

The term at the end is all that the kernel sees. No trace of the script is left in it, but each step can be recognised:

| Tactic | What it puts into the hole |
|---|---|
| `(intro h)` | `(fun (h) ?new)` |
| `(exact e)` | e |
| `(apply f)` | `(f ?1 ?2 …)`, with as many holes as it takes; those that unification cannot fill become goals (here only if no other goal mentions them) |
| `(constructor)`, `(left)`, `(right)`, `(exists w)` | a constructor, applied to new holes |
| `(cases h …)`, `(induction n …)` | the recursor, with one hole for each constructor. The motive is the goal with h, or n, taken out, together with the hypotheses that mention it |
| `(rfl)` | `Eq.refl` |
| `(rewrite h)` | `(Eq.mpr (congrArg (fun (x) …) h) ?new)` |

`cases` and `induction` take a clause for each constructor, with names for its fields and the steps for its goal. Here
`(inl hp)` calls the proof of p that was put into the "or" `hp`:

```scheme
(theorem (or_self (p : Prop)) (-> (or p p) p)
  (by (intro h)
      (cases h
        ((inl hp) (exact hp))
        ((inr hp) (exact hp)))))
```

Without clauses, as in `(cases h)`, the goals are left for the next steps, but the new hypotheses have no names. They
are printed as `_`, and only a tactic that looks for itself, such as `(assumption)`, can use them. A variable whose name
now means another one is shown as `n✝`, as in Lean.

`rewrite` deserves a second look. For `h : (= a b)` it searches the goal for a, puts a variable in its place, and so
gets the function `(fun (x) …)`: the goal with a gap, the motive of [chapter 7](#7-inductive-types-and-recursors).
`congrArg` turns h into a proof that the goal with a *equals* the goal with b, as statements, and `Eq.mpr` crosses that
bridge from the new goal to the old. `rw` is the same, followed by an attempt at `rfl`.

Lean builds the same term from the same script. Compare it with the one above, part by part:

```lean
theorem zero_add' (n : Nat) : 0 + n = n := by
  induction n with
  | zero => rfl
  | succ k ih => rw [Nat.add_succ, ih]
#print zero_add'
```
```text
theorem zero_add' : ∀ (n : Nat), 0 + n = n :=
fun n =>
  Nat.recAux (Eq.refl (0 + 0))
    (fun k ih =>
      Eq.mpr (id (congrArg (fun _a => _a = k + 1) (Nat.add_succ 0 k)))
        (Eq.mpr (id (congrArg (fun _a => _a.succ = k + 1) ih)) (Eq.refl k.succ)))
    n
```

`Nat.recAux` is `Nat.rec`, stated with `0` and `n + 1`. `id` is a note on what the type should look like.

**One hole, two goals.** f is a function that changes nothing. Then it changes nothing if applied twice:

```scheme
(theorem (twice (A : Type) (f : (-> A A)) (h : (forall ((a : A)) (= (f a) a))) (a : A))
  (= (f (f a)) a)
  (by (apply Eq.trans) (trace_state) (apply h) (trace_state) (apply h)))
```
```text
A : Type
f : (-> A A)
h : (forall ((a : A)) (= (f a) a))
a : A
⊢ (= (f (f a)) ?m45)
A : Type
f : (-> A A)
h : (forall ((a : A)) (= (f a) a))
a : A
⊢ (= ?m45 a)
A : Type
f : (-> A A)
h : (forall ((a : A)) (= (f a) a))
a : A
⊢ (= (f a) a)
```

`(apply Eq.trans)` wants to go through some value in the middle, and does not know which. Both goals mention it, as the
same hole. `(apply h)` solves the first goal with `(= (f (f a)) (f a))`, which fills the hole with `(f a)`, and the
second goal now says `(= (f a) a)`. Nobody passed on a message. (Lean calls the hole `?b` and lists it as a third goal,
which disappears together with the first.)

**Going back.** `(first t1 t2 …)` tries tactics until one works, and `try` and `repeat` are built on the same idea: if a
tactic fails, everything it did is undone.

**What `cases` knows about equations.** Lean's `cases h` also understands `h : (= a 0)`: a is a variable, so it can
become 0 everywhere. This library does that too, with the variable on either side, unless the other side contains the
variable. Neither does Lean take `(= a (f a))` apart, since a would still be there afterwards. (It does so with `(= a
a)` and `(= a (+ a 0))`, where nothing is left to replace. Here these are refused as well.) But with `(= 0 1)`, or a
proof of `(Even 3)`, Lean goes on. It compares 0 with 1, sees that no constructor could have made such a proof, and the
goal is gone. Here `cases` refuses, because all it could do is to forget what h says, and that would leave a goal that
is harder than before. ([Chapter 7](#7-inductive-types-and-recursors) shows by hand what Lean does in this case: a
function that is `True` for one constructor and `False` for the other.)

**Writing one.** In Lean a tactic is a Lean program, and this is one of its great strengths. Here a tactic is a Scheme
procedure. This one looks for proofs in plain logic by trying one thing after another, down to a given depth.
(`assumption` uses a hypothesis that says just what is wanted, `contradiction` looks for hypotheses that contradict each
other, `begin` runs tactics in a row, and `all_goals` runs one on every goal. In a REPL say
`(import (patina proof tactic))` first. Without it every alternative fails, and `first` does not say why.)

```scheme tauto.scm
;; Try `tactic` on each hypothesis, until the rest of the proof works too.
(define-tactic (some_hypothesis tactic rest)
  (let ((hypotheses (map cdr (goal-context (car (current-goals))))))
    (run-tactic (cons 'first (map (lambda (h) `(begin (,tactic ,h) ,rest)) hypotheses)))))

(define-tactic (tauto n)
  (if (= n 0) (error "tauto: too deep"))
  (let ((rest `(all_goals (tauto ,(- n 1)))))
    (run-tactic
     `(first (assumption)
             (contradiction)
             (begin (intro h) (repeat (intro h)) ,rest)
             (some_hypothesis cases ,rest)
             (begin (constructor) ,rest)
             (begin (left) ,rest)
             (begin (right) ,rest)
             (some_hypothesis apply ,rest)))))
```

`(by (tauto 9))` finds the proof of `(not (not (or p (not p))))` that [chapter 1](#1-a-proof-is-a-program) explained
with continuations. Look where `rest` stands: `some_hypothesis` gets it along, so it is inside of what `first` tries. If
the first hypothesis that fits leads nowhere, the search comes back and takes the next. For `(-> (-> (-> p q) p) p)`,
Peirce's law, it searches in vain, as it must: that one needs excluded middle. But a refusal does not always mean that
there is no proof. It may also lie deeper.

**The awkward one.** `(intro h)` has to fill its hole with `(fun (h) ?new)`, a term in which h is an index ([chapter
3](#3-terms)). But the proof that will stand in the place of `?new` does not exist yet, and it will mention h as a free
variable. Lean solves this with *delayed assignments*, the most difficult part of its machinery of holes: the new hole
is noted down as "to be closed over h when it is complete". In Scheme there is a shorter way. The value of a hole may be
a procedure, which is called at the end. (`g` is the goal, `x` the free variable for h, and `g2` the new goal. `finish`
gets `(fun (h) v)`. For `intro` that is the proof already, and `have` still applies it to the proof it was given.)

```scheme tactic.scm
    (close-goal! g (lambda ()
                     (let ((v (resolve g2)))
                       (and (null? (holes-in v)) (finish (close-lam (list x) v))))))
```

**What a library cannot offer** is the experience of Lean's editor, which shows the goals wherever you put the cursor.
Here you ask with `trace_state`, and a refusal usually names the step and the goal it failed on.

> **Try it.** Prove `(-> (or p q) (or q p))` with `intro`, `cases`, `left`, `right` and `exact`. Then write a tactic
> `(swap)` that exchanges the first two goals. `(current-goals)` answers the list, and `(add-goals! list)` puts goals in
> front of it; both are in `(patina proof tactic)`. Afterwards the two goals are in the list twice. Why does that do no
> harm?

## 12. Recursion

The kernel has no recursion. It has recursors, which take a value apart one constructor at a time and have an answer for
every value. So a definition that calls itself has to be translated first, and one that cannot be translated is refused.

```scheme
(def (double (n : Nat)) Nat
  (match n
    (zero 0)
    ((succ k) (Nat.succ (Nat.succ (double k))))))
(print double)
```
```text
definition double : (-> Nat Nat)
  := (fun ((n : Nat))
       (Nat.rec (fun ((t : Nat)) Nat) 0 (fun ((k ih : Nat)) (Nat.succ (Nat.succ ih))) n))
```

The call `(double k)` has become `ih`, what the recursor has already made for k. That works because k is the next
smaller part of n. A call on anything else has no such value to use:

```scheme
(def (spin (n : Nat)) Nat
  (match n (zero 0) ((succ k) (spin n))))
```
```text
def spin is refused
  recursive call on something that is not the next smaller part of n n
```

```lean
def spin (n : Nat) : Nat := spin n
```
```text
fail to show termination for
  spin
with errors
failed to infer structural recursion:
Not considering parameter n of spin:
  it is unchanged in the recursive calls
no parameters suitable for structural recursion

well-founded recursion cannot be used, `spin` does not take any (non-fixed) arguments
```

This is where the second demand of [chapter 1](#1-a-proof-is-a-program), that programs always finish, is met. There is
no termination checker in the kernel that could have a bug. There is simply nothing to loop with, apart from the strange
proof in [chapter 6](#6-equal-by-computing).

It takes you further than one might think. Ackermann's function grows faster than any function made of simple loops, but
it is structural once its result is a *function*:

```scheme
(def (ack (m : Nat)) (-> Nat Nat)
  (match m
    (zero Nat.succ)
    ((succ k) (fun (n) (Nat.rec (fun (_) Nat) (ack k 1) (fun (_ r) (ack k r)) n)))))
(reduce (ack 2 3))
```
```text
9
```

**The equations come back.** You wrote two equations for `double`, and want to reason with them, not with `Nat.rec`. So
the front end states each as a theorem and proves it, by computing. `rw double` then tries them in order. (A definition
that does not call itself gets no equations here. For such a one `rw`, like `unfold`, puts the value in the place of the
name.)

```scheme
(print double.eq_2)
```
```text
theorem double.eq_2 : (forall ((k : Nat))
                        (= (double (Nat.succ k)) (Nat.succ (Nat.succ (double k)))))
  := (fun ((k : Nat)) Eq.refl)
```

These theorems are also a test: if the translation had got something wrong, they would not hold. That happened. A
function of two arguments called itself with `(Nat.succ m)` in the place of m, and because it answered another function,
the call had a third argument. Our front end only looked for changed arguments in calls with two, and made a function
that keeps m as it is. The kernel accepted it, since nothing is wrong with that function, except that nobody had written
it. The equation did not hold, and so the mistake was found. A second one was about a clause that mentions the variable
which is matched, such as `((succ k) (+ n (tri k)))`: there n is `(succ k)`, but the function kept adding the n of the
first call, and `(tri 4)` was 16 in place of 10. Now the equations are tried before anything is declared. (If one of
them then needs more steps than the kernel allows, the function stays and the equation is left out, and a line says so.)
Lean makes such theorems too, with names of the same form.

**What Lean does when the argument is not the next smaller part.** Consider halving, where `half (n+2)` calls `half n`,
or Euclid's algorithm. Lean has more ways. These are the usual ones, and the first is how it translates `double` as
well:

| Definition | Translation |
|---|---|
| recursion on some smaller part, not just the next one | still a recursor, but it makes a *table* of the results for all smaller values, and each call is a look-up (`brecOn`) |
| something gets smaller, by a measure that you name or Lean guesses | *well-founded recursion*. If the measure is a number, the recursion runs on that number as fuel. Otherwise the function is obtained from the axiom of choice |
| `partial def` | none. The logic learns that a function of this type exists, and nothing else. Lean checks that there is one, or `partial def f (n : Nat) : False := f n` would be a proof |

Fuel is an old trick: a loop that may take n steps becomes a structural recursion on n that also does the work.

```scheme
(define (gcd-with fuel a b)
  (cond ((= fuel 0) 'out-of-fuel)
        ((= b 0) a)
        (else (gcd-with (- fuel 1) b (remainder a b)))))
(gcd-with 60 48 36)
```
```text
12
```

The proof obligation is that the fuel never runs out. For other measures Lean used to run on the *proof* that the
measure decreases, by the recursor of a statement called `Acc`. Since version 4.37 it does not, because in 4.38 `Acc`
can no longer make data. Older texts describe that way, and it is out of date.

One consequence can surprise. Written the usual way, with three equations, Ackermann's function goes through choice in
Lean, and then it does not compute in the kernel: `ack 2 3 = 9` is true, and `rfl`, `decide` and even `decide +kernel`
fail. (The first two fail for Euclid's algorithm as well, because Lean does not unfold such definitions by itself. The
third works there.) The equations still work, so `simp [ack]` proves it. Our version with a function as its result
computes in either system, and rests on no axiom.

This library has none of the three. A definition may call itself on the next smaller part, and on nothing else.

**The program you wrote is still there.** Lean's compiler does not see the translation. It gets the definition with its
recursion as written, and so `#eval` runs your loop and not a recursor. The logic and the machine each get the version
that suits them.

> **Try it.** Define `half` with the recursion the library accepts, and prove `(= (half (double n)) n)`. A helper that
> takes a truth value along will do, or one that answers a pair; declare that type first. With a pair, let each clause
> answer `(Pair.mk … …)` at once and take the old pair apart inside of it, with functions `fst` and `snd`. A clause that
> opens the old pair with `match` first computes the same numbers, but the kernel cannot see the new pair before it has
> seen the old one, and the proof gets stuck. It gets stuck in the same way on a `Nat.succ` that stands inside of a
> `match`, so put it outside: `(Nat.succ (fst …))`.

## 13. Letting the machine search

If anything may propose a proof and the kernel decides, then the proposing can be done by a program as clever as you
like. Most of the powerful tactics of Lean follow one plan: *search however you want, write down a certificate, and let
the kernel check it.* They differ in the certificate.

**A computation as certificate.** Is 100 even? A direct proof applies the rule "n+2 is even if n is" fifty times. The
other way is to write a test, prove once that the test is right, and from then on let the kernel run it. This is from
[`reflection.scm`](../crates/patina-tests/tests/scheme/proof/reflection.scm), which first declares `Bool` and `Even`:

```scheme reflection.scm
(def (flip (b : Bool)) Bool (match b (false Bool.true) (true Bool.false)))
(def (even? (n : Nat)) Bool (match n (zero Bool.true) ((succ k) (flip (even? k)))))

;; (Claims b p) is p if b is true, and says nothing otherwise.
(def (Claims (b : Bool) (p : Prop)) Prop (match b (false True) (true p)))
...
(theorem (even?_is_right (n : Nat))
  (and (Claims (even? n) (Even n)) (Claims (flip (even? n)) (Even (Nat.succ n))))
...
(theorem even_100 (Even 100) (And.left (even?_is_right 100)))
```

The theorem says two things at once: the test is right for n, and it is right for the number after n. One wants only the
first. But the rules of `Even` go in steps of two and an induction in steps of one, so the first half alone does not
carry from one number to the next. *To prove more than you want* is a common trick, since what an induction proves is
also what it may use on the way.

The proof of `(Even 100)` is one line, and so is the one of `(Even 1000)`. `(Claims (even? 100) (Even 100))` is
`(Even 100)` *by computing*, so checking the type runs the test. This is called *proof by reflection*. Lean's `decide`
is the same idea made general. A statement is `Decidable` if it comes with a test and a proof that the test is right,
and `decide` runs the test. `native_decide` runs it as compiled code, which the kernel cannot see, so it adds an axiom
that says what the answer was. From 4.38 on Lean refuses that unless the option `trustEvalAsAxioms` is set.

**Rewriting as certificate.** `simp` holds a list of equations, rewrites with any that fits until none does, and joins
the steps into one proof. In Lean the list has thousands of entries, collected from the whole library. Here you pass it:

```scheme
(theorem (zero_add (n : Nat)) (= (+ 0 n) n)
  (by (induction n (zero (rfl)) ((succ k ih) (simp only Nat.add ih)))))
(theorem (example_1 (a b : Nat)) (= (+ (+ 0 a) (+ 0 (+ 0 b))) (+ a b))
  (by (simp only zero_add)))
(print example_1)
```
```text
theorem example_1 : (forall ((a b : Nat)) (= (+ (+ 0 a) (+ 0 (+ 0 b))) (+ a b)))
  := (fun ((a b : Nat))
       (Eq.mpr (congrArg (fun ((x : Nat)) (= (+ x (+ 0 (+ 0 b))) (+ a b))) (zero_add a))
         (Eq.mpr (congrArg (fun ((x : Nat)) (= (+ a x) (+ a b))) (zero_add (+ 0 b)))
           (Eq.mpr (congrArg (fun ((x : Nat)) (= (+ a x) (+ a b))) (zero_add b))
             Eq.refl))))
```

**A calculation as certificate.** `omega` proves facts about whole numbers with addition and order, such as
`x < y → 2*x + 1 < 2*y`. It assumes the opposite, combines the inequalities until it reaches `0 < 0`, remembers which
combination did it, and builds a proof from that. `grind` keeps classes of terms that are known to be equal, tries
lemmas that match, splits cases and asks special solvers, in the style of an SMT solver; its proof is a term as well.
`bv_decide` hands a statement about machine words to a SAT solver and gets a certificate back. That one is checked by a
program which has been proved right but runs as compiled code, so it too leaves an axiom in the report.

**And language models.** A model that writes a proof is one more untrusted front end, and the arrangement does not
change. This is the reason why Lean is used to train and test them: nobody has to read the proof to know that it is one.
What does have to be read is the *statement*, with the definitions in it, and the axiom report, which also shows a gap
that was left in some lemma. If the author may be trying to deceive, add a check in another process.

> **Try it.** Give `tauto` from [chapter 11](#11-tactics) one more alternative, `(begin (simp only zero_add) ,rest)`,
> and find a statement that it now proves and did not before. Then take the `,rest` away again, and try a goal that
> `simp only` changes but does not finish, such as `(-> (p n) (p (+ 0 n)))`. What goes wrong?

## 14. A program that is proved right

Definitions are programs, and theorems can be about them. One of the tests is insertion sort,
[`sort.scm`](../crates/patina-tests/tests/scheme/proof/sort.scm), which goes the whole way in 165 lines. The program, in
which `Nat.ble` answers whether x is at most h:

```scheme sort.scm
(def (insert (x : Nat) (xs : (List Nat))) (List Nat)
  (match xs
    (nil (List.cons x List.nil))
    ((cons h t)
     (match (Nat.ble x h)
       (true (List.cons x (List.cons h t)))
       (false (List.cons h (insert x t)))))))
(def (sort (xs : (List Nat))) (List Nat)
  (match xs (nil List.nil) ((cons h t) (insert h (sort t)))))
```

What it should do. First the word: `(Below x xs)` says that x is at most the first number of xs, and `(Sorted xs)` that
this is so all along the list. Then the theorem, that the result is in order:

```scheme sort.scm
(def (Below (x : Nat) (xs : (List Nat))) Prop
  (match xs (nil True) ((cons h t) (= (Nat.ble x h) Bool.true))))
(def (Sorted (xs : (List Nat))) Prop
  (match xs (nil True) ((cons h t) (and (Below h t) (Sorted t)))))
...
(theorem (sorted_sort (xs : (List Nat))) (Sorted (sort xs))
  (by (induction xs
        (nil (exact True.intro))
        ((cons h t ih) (rw sort) (exact (sorted_insert h (sort t) ih))))))
```

That is not enough. A procedure that always returns the empty list passes this test. The second theorem says that every
number occurs in the result exactly as often as in the argument:

```scheme sort.scm
(theorem (count_sort (y : Nat) (xs : (List Nat))) (= (count y (sort xs)) (count y xs))
...
```

Forget the second half, and a verified program can still be wrong. The kernel guarantees that the theorems follow from
the definitions. That `Sorted` and `count` say what you mean, you have to see for yourself.

**Running it.** `(extract-definitions (proof-environment) 'sort)`, from `(patina proof extract)`, turns a checked
definition, and those it uses, into Scheme. Types and proofs are dropped, because their work is done; unary numbers
become Scheme's integers; and a recursor becomes a loop:

```text
(define (sort xs)
  (let loop ((xs xs))
    (if (null? xs) '() (insert (car xs) (loop (cdr xs))))))
```

Lean's compiler drops the same things, proofs first and types later, so a number with a proof that it is less than n is
at run time just a number. For the rest it is a real compiler: it specialises, inlines, counts references instead of
running a collector, updates an array in place if nobody else holds it, and writes C. It is written in Lean, and larger
by far than the kernel.

Can a mistake in the compiler make a false theorem? It is not supposed to, but it can. `native_decide` trusts it, and
parts of the kernel are Lean code that it compiled, among them the look-up of names and, from 4.38, the arithmetic with
big numbers. More often it would make a program do something other than what was proved about it. The same is true of
our extraction, which the kernel does not check.

**What has no program.** `Classical.choice` says that there is something, and not which. So no program can come out of
it. Lean refuses to compile such a definition, and every one that uses it, unless you mark it as `noncomputable`: then
it is something to prove theorems about, and nothing to run. Here the mark is not needed, and `extract-definitions`
refuses:

```scheme
(import (patina proof extract))
(inductive (Nonempty (A : (Sort u))) Prop (Nonempty.intro (-> A (Nonempty A))))
(axiom (Classical.choice (implicit A : (Sort u)) (h : (Nonempty A))) A)
(def (chosen (n : Nat)) Nat (+ n (Classical.choice (Nonempty.intro 3))))
(extract-definitions (proof-environment) 'chosen)
```
```text
rests on an axiom, so there is nothing to run Classical.choice
```

An axiom about statements, such as `propext`, is no obstacle. It can only be used in a proof, and the proofs are gone.

**What you still have to believe.** The kernel vouches for the theorem about `sort`. Between it and the sorted list
stand four things that it does not see:

- *The translation*, 240 lines. Its first version made mistakes: a loop took the name of a variable that was needed
  inside of it, so that a function which should have squared a number did not. The proofs about the function were
  right, and the program was wrong. That is why the tests compare: each function of the ladder on random numbers and
  lists, and a thousand random programs, with what the kernel computes.
- *That Scheme's integers are the natural numbers.* They are, from 0 up. Nothing stops you from giving the program −1,
  and then its loop counts down for ever. The theorem says nothing about −1, because there is no such `Nat`. The same
  goes for a list that is not one, and for an argument that needed a proof which you did not have.
- *That a proof which was dropped was not needed.* With an axiom that says `Nat` and `(List Unit)` are the same type,
  which does not contradict anything, a number can be cast to a list. In the program it is still a number.
- *The Scheme system*, and that there is enough time and memory. The kernel computes only what it needs, and Scheme
  computes each argument first.

> **Try it.** In a copy of `sort.scm`, replace `(insert h (sort t))` by `(sort t)` in the definition of `sort`. The
> proof of `sorted_sort` is refused, and the program stops there. (`count_sort`, further down, would be refused as
> well.) Which of the two theorems is still true? Prove it.

## 15. One argument, three times

Cantor proved that there are more sets of numbers than numbers. Suppose each a in A stands for a set `(f a)` of members
of A, written as a predicate. Then some set is missing: the set of those x that are *not* in their own.

```scheme ladder.scm
(theorem (cantor (A : Type) (f : (-> A A Prop)))
  (not (forall ((p : (-> A Prop))) (exists ((a : A)) (= (f a) p))))
  (fun (onto)
    (match (onto (fun (x) (not (f x x)))) ((intro a h)
      (have (key : (= (f a a) (not (f a a)))) (congrFun h a)
        (have (no : (not (f a a))) (fun (y) (Eq.mp key y y))
          (no (Eq.mpr key no))))))))
```

(`have` gives an intermediate result a name. `congrFun` turns a proof of `(= f g)` into one of `(= (f a) (g a))`.) If a
stood for that set, "a is in the set of a" would equal its own negation. William Lawvere saw in 1969 that nothing here
is special about "not". Put any function g in its place, and the same lines prove: if A has enough members to stand for
all functions from A to B, then *every* `g : B → B` has a fixed point.

```scheme ladder.scm
(theorem (lawvere (A B : Type) (f : (-> A A B))
                  (onto : (forall ((s : (-> A B))) (exists ((a : A)) (= (f a) s))))
                  (g : (-> B B)))
  (exists ((x : B)) (= (g x) x))
  (match (onto (fun (x) (g (f x x))))
    ((intro a h) (Exists.intro (f a a) (Eq.symm (congrFun h a))))))
```

"Not" has no fixed point, so there is no such A for statements: that is Cantor again. But in Scheme there is one. A
procedure can take any procedure, itself included, so the values of Scheme stand for all functions on them that Scheme
can express. Take the proof, `(f a a)` with a for `(fun (x) (g (f x x)))`, and write `(x x)` for `(f x x)`, inside a
`lambda`, since Scheme would otherwise run it at once and for ever:

```scheme
(define (fixed-point g)
  (let ((row (lambda (x) (g (lambda (n) ((x x) n))))))
    (row row)))
((fixed-point (lambda (fact) (lambda (n) (if (= n 0) 1 (* n (fact (- n 1)))))))
 10)
```
```text
3628800
```

This is the Y combinator. It finds a fixed point for every g that makes a procedure from a procedure, and so it gives
Scheme recursion for free. Now read its type the way [chapter 1](#1-a-proof-is-a-program) taught: `(-> (-> p p) p)`, for
every p that is an arrow. Hand it the identity, and it proves p, whatever p says. The rule of strict positivity in
[chapter 7](#7-inductive-types-and-recursors) is there to keep exactly this program out: `Bad`, in [chapter
9](#9-how-a-kernel-goes-wrong), is `(x x)` with types.

This is where the two languages part, and each has what the other had to give up. Scheme can express every computation,
and cannot be read as logic. The kernel's language can be read as logic, and each of its functions has a value for every
argument.

> **Try it.** Suppose somebody added such a combinator to the kernel's language. Prove what would follow:
> `(-> (forall ((p : Prop)) (-> (-> p p) p)) False)`.

## 16. The ladder

A prover is finished when it proves things. The *ladder* is a list of theorems, each a step harder than the last, that
the library must prove. It is the acceptance test of the whole plan, and it can be read as a course.
[`ladder.scm`](../crates/patina-tests/tests/scheme/proof/ladder.scm) has every theorem.
[`ladder.lean`](../scripts/proof/ladder.lean) has the same ones in Lean, with mostly the same names and proofs. Both are
checked, the second by Lean 4.37.1 and by 4.38.0-rc2. The first proves each theorem of rungs A to C and G twice, by a
term and by tactics.

| Rung | Theorems | What is new in the proof | What the kernel needs for it |
|---|---|---|---|
| A. Functions | `id_imp` `const_imp` `comp_imp` `s_imp` | a proof is a `lambda` | types of functions, and nothing else |
| B. Logic | `And.symm` `Or.symm` `ex_falso` `mt` `not_not_em` `not_or` `iff_not_self` | pairs, two cases, refutation | inductive types |
| C. Equality | `two_add_two` `Nat.add_zero` `proof_irrel` `cast_eq` | "compute and compare" | recursors that compute, K, proof irrelevance |
| D. Numbers | `Nat.zero_add` `Nat.succ_add` `Nat.add_comm` `Nat.mul_comm` `Nat.mul_add` `gauss` `Nat.succ.inj` and others | induction, rewriting, lemmas | nothing new |
| E. Lists | `List.append_assoc` `List.length_append` `List.reverse_reverse` `List.map_map` and others | the lemma that nobody told you about | nothing new |
| F. There is | `three_works` `Even.add` | a witness, given and taken out again | nothing new |
| G. One argument | `cantor` `lawvere` | self-application | nothing new |
| H. Axioms | `funext` `Classical.choose_spec` `Classical.em` `drinker` and others | a quotient, a choice, "p or not p" | `Quot` with its rule, eta, three axioms |

After rung C the proofs get harder, and the kernel needs nothing more until the quotients. Rungs A to G rest on no axiom
at all. `funext` rests on `Quot.sound`, `Classical.choose_spec` on `Classical.choice`, and `Classical.em` on all three.
Lean's report says the same of each.

**Why "p or not p" is at the top.** It looks like the simplest law of logic, and it is among the last to be proved, by
the argument of Diaconescu's that [chapter 8](#8-quotients-and-axioms) told. All three axioms are used: `propext` and
`Quot.sound` to see that two predicates are one, `Classical.choice` to choose from each. That the two choices are then
the same needs proof irrelevance, a rule of the kernel.

**Which rules earn their keep.** [Chapter 6](#6-equal-by-computing) listed the kernel's ten rules of equality.
[`which_rules.py`](../scripts/proof/which_rules.py) takes them out one at a time, and checks the ladder again on what is
left. That is 123 declarations, since the prelude, definitions and their equations count too:

| Rule taken out | Declarations refused, of 123 |
|---|---|
| beta | 88 |
| delta | 57 |
| congruence | 52 |
| iota: recursors compute | 37 |
| proof irrelevance | 3: `proof_irrel`, `proof_irrel.by`, `Classical.choose_congr` |
| K | 2: `cast_eq`, `cast_eq.by` |
| the quotient's rule | 1: `funext` |
| eta | 1: `funext` |
| zeta | none |
| the laws of levels | none |

The recursors are what `two_add_two` and `Nat.zero_add` need. No proof of the ladder uses `let`, so nothing misses zeta.
Beta, delta and congruence carry nearly everything, and that is no surprise: they say what it means to use a function or
a name. (Congruence counts only where two arguments are equal after some computing. That a term equals itself is seen
without it.) Of the others only the recursors matter to more than three declarations. Lean's own library looks
different. We repeated the experiment on `Init.Prelude`, the 2,296 constants with which Lean begins, with a throwaway
checker that reads the files Lean exports:

| Rule switched off | Constants of `Init.Prelude` lost |
|---|---|
| the laws of universe levels | 581 |
| computing with `proj`, a field of a record | 150 |
| a number literal is the successor of another | 52 |
| K | 25 |
| a record equals the record of its fields | 9 |
| built-in arithmetic | 5, and only because they take too long |
| proof irrelevance | 4 |
| eta for functions | 1: `funext` |

Three of the numbers depend on how the checker is written. A second one lost 705 without the laws of levels, 78 without
the rule for literals and 9 without arithmetic; the others came out the same, and so did the order. The laws of levels
come first here, and on our ladder no theorem needs them. Two thirds of the constants in `Init.Prelude` have universe
parameters, while our ladder mostly stays in `Type`. So the ladder alone would not notice if those laws were missing.
The corpora do. Fields and literals were the first things this kernel had to learn before it could read Lean's own files
([chapter 23](#23-reading-leans-own-proofs)). For all of `Init.Prelude` it would need arithmetic, strings and one nested
type as well.

> **Try it.** Add a step to rung E: `(= (List.length (List.reverse xs)) (List.length xs))`. One lemma of the ladder does
> most of the work.

## 17. Decisions and their reasons

Most of what follows was tried before it was decided. The few decisions that are hard to undo stand in the
[plan](../PRD/PROOF_PRD.md#decisions), with what speaks for and against each. The others can be changed for a better
reason.

| | Decided | Instead of | Because |
|---|---|---|---|
| 1 | A kernel that checks terms, like Lean's | theorems as an abstract type, a core with a few fixed types, a prover of equations | [See below](#the-kind-of-prover) |
| 2 | The rules of Lean 4.38, without the parts in [appendix D](#d-what-is-left-out) | the rules of 4.37; rules of our own | They are simpler: theorems do not unfold, and only statements without anything to tell give data. Rules of our own could not be compared with anything |
| 3 | Computing by substitution | turning terms into Scheme closures | [See below](#substitution-or-closures) |
| 4 | Little is remembered, and nothing from one question to the next | nothing at all; tables of all types and of equal pairs | [See below](#remembering) |
| 5 | A number is a pile of `Nat.succ`, also where Lean writes it in one piece | built-in arithmetic | One kind of number to explain, and no arithmetic to trust. `(* 60 60)` is computed in a quarter of a second. Beyond a few thousand it gets slow |
| 6 | One record type for all terms | a record type for each kind; vectors | A type for each kind was 16 to 30% slower. Vectors took 0.6 of the time in Patina, but any program could change a term after it was checked |
| 7 | Bound variables are numbers, free ones carry their type | names everywhere; a table of variables passed along | Nothing is ever renamed, and no term needs its surroundings to be understood |
| 8 | An environment only grows, through five procedures. Lists are copied at the border | an environment as a value that is copied | An inductive type is added as a whole or not at all, and nobody outside holds a list that belongs to a checked term |
| 9 | A hole is a free variable with an entry in a side table, and changes are undone from a list | a kind of term of its own; a persistent map, as in Lean | The kernel never hears of holes, and R7RS-small has no persistent map |
| 10 | Recursion on the next smaller part, turned into a recursor by the front end | recursion as a rule of the kernel; Lean's `brecOn`; well-founded recursion | [See below](#recursion) |
| 11 | Lean's names, in S-expressions | names in Scheme's style; a parser for Lean's syntax | What you learn here can be typed into Lean, and theorems can be compared by name. Scheme's reader is the parser |
| 12 | R7RS-small and SRFI 69, nothing of Patina's own | Patina's extensions | Four engines run the tests, and each checks the others |
| 13 | A theorem counts after a second check in a fresh process | relying on hidden constructors | [Chapter 9](#9-how-a-kernel-goes-wrong) |
| 14 | Give up after five million steps | run on | It must answer |

### The kind of prover

| | What one would have to trust here | Best known example | What it would teach |
|---|---|---|---|
| **A checker for terms** | a type checker, about 1,000 lines. Lean's own has 6,400 of C++, for the reasons in [appendix D](#d-what-is-left-out) and for speed | Lean, Rocq, Agda | nearly everything about Lean |
| A core with a few fixed types | the same without inductive types, about 500 lines | Pie, in *The Little Typer* | types that mention values. But no `Prop`, one universe, and no types of your own |
| Theorems as an abstract type | about ten procedures that return theorems, 400 lines | HOL Light | why a small kernel matters. But a proof is not a thing one can look at, store or send. And an abstract type is just what Scheme cannot protect |
| A rewriter of equations | the rewriter, about 800 lines | J-Bob in *The Little Prover*; ACL2 on a grand scale | rewriting and induction. The one in the book has no "for all" inside a statement and no "there is" |

The aim is to understand Lean, so the first row wins. But something can be taken from each of the others. The second is
a good first milestone: functions and universes, before inductive types. The third has the right interface, in which
only the kernel hands out theorems. The fourth is a tactic, `rw`.

### Substitution or closures

There are two good ways to compute with terms. Lean's kernel substitutes, as in [chapter 3](#3-terms). The other way
turns each term once into a Scheme procedure, and a function of the object language into a closure, so that the host
does the substituting. It is called *normalization by evaluation*. It suits Scheme so well that there is such a kernel
too. [`second/compute.scm`](../scripts/proof/second/compute.scm) takes the place of the parts that type, compute
and compare:

| | Lines of code | 164 good declarations | six long computations | three swapped products |
|---|---|---|---|---|
| Substitution | 924 | 78 ms | 178 ms | 286 ms |
| Closures | 1,014 | 101 ms | 74 ms | 26 ms |

This was before the rules of [chapter 23](#23-reading-leans-own-proofs). With them the kernels have 1,050 and 1,165
lines, and the first has 1% more to do for the good declarations and the long computations, and 8% more for the swapped
products.

They give the same verdicts, but for a few questions that [chapter 22](#22-a-second-kernel) lists. We keep the first. It
can be read side by side with Lean's, it is shorter, and on small theorems it is even a little quicker. The second is
not wasted. Two kernels that were written differently and agree are worth more than one, so it is the second opinion in
the tests. Chapter 22 explains it.

### Remembering

While Lean's kernel checks a declaration, it remembers the types it has inferred, how far it has computed, and which
pairs were equal and which were not. The first version of ours remembered nothing. The ladder did not notice. But there
were inputs that took twice as long with every step: a chain of `let` in which each line uses the one before it twice
([chapter 5](#5-typing)), and some products with their factors swapped ([chapter 6](#6-equal-by-computing)). Both have a
cure now:

| Cure | Lines | Before | After |
|---|---|---|---|
| the type that was found for the value of a `let` is remembered | 8 | 16 lines of `let`: 1.3 s. From 19 on: gives up | 200 lines: 9 ms |
| pairs that differed are remembered, as in Lean | 15, and 41 for a hash of each term | `(* 8 16)` against `(* 16 8)`: 0.54 s | 0.15 s |
| | | `(* 12 24)` against `(* 24 12)`: gives up | 0.7 s |

But a table is a place where an answer can outlive its reason.
[lean4#14806](https://github.com/leanprover/lean4/pull/14806) was a table of equal terms. This kernel keeps three kinds
of things. The third are copies of the parts of a declaration, its type, its value and its rules, with universe levels
filled in ([chapter 21](#what-made-it-faster)). Of each we asked:

| | Pairs that differed | The type of a `let`'s value | Copies of a declaration's parts |
|---|---|---|---|
| Is it a judgement, which can be wrong? | It is always a no, and after a no both sides are unfolded, as if nobody had looked | Yes. It is the one that `check` has just made | No. It is the declaration with certain levels filled in, and comes out the same every time |
| Can it reach a place where it is not true? | No. The table is emptied before each question, so it never sees a second environment, or the same one after it has grown | No. That table is thrown away before each question | No. That table is emptied too |
| Can it be taken for the answer to another question? | A hash says only where to look. Then the terms themselves are compared | It must be the same object, and not only one like it | It must be the same object, with the same levels and the same list of parameters. One term can be the value of two definitions, one with the parameters `(u v)` and one with `(v u)` |

[`environments.scm`](../crates/patina-tests/tests/scheme/proof/environments.scm) and
[`questions.scm`](../crates/patina-tests/tests/scheme/proof/questions.scm) ask just such questions, and some of them
fail if one of these precautions is taken out. Types are not remembered otherwise, and equal pairs never. What explodes
without them, the step limit catches.

**Two cures that we took back.** For `let` we first did what Lean does: a variable that knows its value. All tests
passed, and 100,000 questions made at random were answered as before. Then a language model that had not seen our
reasons was asked to attack the new kernel. It proved nothing false. But it found a right definition that the new kernel
refused. The variable now had the type that is written beside it, and before it had had the type of the value. The two
are equal, but two types can both be equal to a third while the kernel does not see that they are equal to each other
([chapter 6](#6-equal-by-computing)). It also found a declaration that was accepted by itself and given up after another
question, because of a copy that was still there.

We began again and had the second version attacked too. This time it was about time. `(fun (a b c) body)` was opened at
one go, as in Lean, so that the body is copied once and not three times. That saved 9% on our good declarations. But
each use of the first variable then had to look for it in a list, behind all the others. A statement about 3,500
variables, which had been accepted in 0.02 seconds, was given up. (Lean keeps the variables in an array, where each is
found at once.) So the variables are opened one by one again. And whoever looked for a shortcut could do so for 10,000
steps in each question, for nothing. Three hundred small theorems took seventy times as long as before. Now it is 1,000
steps ([chapter 21](#what-a-node-remembers)).

Two rules came out of this. The answers have to be the old ones for a reason that one can see, and not only in tests.
And whoever looks for a shortcut has to pay for it. Random questions find a wrong answer. They seldom find a slow one,
or one that needs three unusual things at once.

**A cure that is none.** Why not compare the arguments of `(f a)` and `(f b)` only as they stand, and never again after
f was unfolded? It takes eight lines, and `(* 12 24)` is done in 0.03 seconds. We had written it down as the best cure
of the three. But now let f be the cube, and compare `(f (+ 10 10))` with `(f 20)`. Whoever adds 10 and 10 first is done
at once. This shortcut looks, sees that `(+ 10 10)` and `20` are not the same as they stand, and computes two cubes: 1.1
seconds, where it was 1.5 milliseconds. Such statements are far more common than swapped factors. At that time it also
turned a yes into a no, for a call with two proofs of one statement: they are equal, but not as they stand. A shortcut
has to be tried on what was fast and on what was accepted before, not only on what it is meant to make faster.

### Recursion

In Rocq the kernel knows recursion and has to see for itself that it ends. Rocq's own [catalogue of critical
bugs](https://github.com/rocq-prover/rocq/blob/master/dev/doc/critical-bugs.md) has 114 entries, and 21 of them are
about that one test. Lean's kernel knows only recursors. A mistake in the translation from recursion to recursors does
no harm, because the result is checked like everything else. We do the same with a simpler translation: a definition may
call itself on the next smaller part, and on nothing else. That is enough for the ladder, for insertion sort, and with a
function as its result even for Ackermann's function ([chapter 12](#12-recursion)). It is not enough for `fib` written
as usual or for division, which need a detour.

## 18. The library from outside

| Library | Lines of code | What is in it | Must it be right? |
|---|---|---|---|
| `(patina proof)` | 440 | the commands, and a prelude: the connectives, equality, numbers, lists | no |
| `(patina proof elab)` | 940 | holes, unification, implicit arguments, `match`; printing | no |
| `(patina proof tactic)` | 400 | goals, the tactics, `define-tactic` | no |
| `(patina proof kernel)` | 1,050 | levels, terms, typing, equality, inductive types, records, quotients, the axiom report | **yes** |
| `(patina proof file)` | 290 | writing declarations to a file, and checking such a file | for the second check, yes |
| `(patina proof core)` | 170 | terms with nothing left out, as S-expressions | for what the second check shows, yes |
| `(patina proof extract)` | 260 | Scheme code from definitions | for the code it makes, yes. For theorems, no |
| `(patina proof lean)` | 380 | reading a file that Lean wrote, and checking it ([chapter 23](#23-reading-leans-own-proofs)) | for what such a check shows, yes |

The names in these libraries are settled, except in `(patina proof elab)`. That one is the inside of the front end,
exported for the others, and may change.

**The commands.**

| | |
|---|---|
| `(def (f (x : A) …) B body)` | a definition. If `body` is a `match` on an argument, its clauses may call `f` on the next smaller part |
| `(theorem (t (x : A) …) statement proof)` | `proof` is a term, or `(by tactic …)` |
| `(inductive (T (A : Type) …) Type (c type) …)` | a type and its constructors |
| `(axiom a type)`, `(example type proof)` | something assumed; something proved and thrown away |
| `(check term)`, `(reduce term)`, `(print name)`, `(print axioms name)` | questions |
| `(show-proof statement proof)` | an `example` that prints the goals after each tactic |
| `(define-tactic (name argument …) body …)` | a tactic, in Scheme |
| `(notation! '+ 'Nat.add)` | `(+ a b)` now means `(Nat.add a b)` |

All but the last two are macros that quote their arguments and call a procedure, so a program can make declarations as
well. They all work in one environment, and `(proof-environment)` answers it. (`reduce` is also the name of a procedure
in `(srfi 1)`. A program that wants both gives one another name: `(rename (patina proof) (reduce reduce-term))`.) It
gives up on an answer of more than 20,000 parts, and a number n has n of them.

**The tactics.** `intro` `exact` `refine` `apply` `assumption` `rfl` `constructor` `left` `right` `exists` `exfalso`
`symm` `show` `have` `cases` `induction` `contradiction` `rw` `rewrite` `simp only` `unfold` `first` `try` `repeat`
`all_goals` `begin` `skip` `trace_state` `sorry`. Each does what its namesake in Lean does, and most do less. `rw` and
`simp only` do a little more: they end with a full `rfl`, where Lean tries a cheap one. `simp only` gives up after 200
steps and `repeat` after 1,000 rounds, and both say so. (`begin` is Lean's pair of parentheses around several tactics.)

**The kernel's door.** A front end of your own needs four groups of procedures:

| | |
|---|---|
| make terms | `mk-bvar` `fresh-fvar` `mk-const` `mk-app` `mk-lam` `mk-pi` `mk-let` `mk-sort`, and the levels |
| ask | `infer`, which checks a term and answers its type, `whnf`, `def-eq?`, `axioms-used` |
| add | `add-axiom!` `add-definition!` `add-theorem!` `add-inductive!` `add-quotient!` |
| look | `environment-ref` `environment-declarations`, and the parts of a declaration |

The third group is the only way into an environment. Of the second, only `infer` finds out whether a term has a type.
The others take that for granted, so what they say about a term without one means nothing.

**The file format.** The first line is `(patina-proof 1)`, the version of the format. Then one declaration is one datum,
with every term complete:

```scheme
(import (patina proof kernel) (patina proof file))
(theorem (id_imp (p : Prop)) (-> p p) (fun (h) h))
(define file (open-output-string))
(write-declarations (proof-environment) file)
(define (last-line text)
  (let loop ((line "") (port (open-input-string text)))
    (let ((next (read-line port))) (if (eof-object? next) line (loop next port)))))
(display (last-line (get-output-string file)))
```
```text
(theorem id_imp () (forall p (sort 0) (forall _ (var 0) (var 1)))
  (fun p (sort 0) (fun h (var 0) (var 0))))
```

`(var 0)` is the variable of the nearest binder, and the names are there for the reader only. Two things are not written
down: the recursors, since the kernel makes them itself, and which arguments are implicit, since that matters to the
front end alone. A declaration of more than 100,000 parts, or one nested more than 5,000 deep, is refused by the writer
as well as by the reader. (`set-parts-limit!` allows more parts.) Such a file could be a trap: with datum labels a line
of forty characters describes a term without end.

## 19. What it asks of Patina

**Nothing but a library.** It is 3,930 lines of portable Scheme, and nothing in it needed a change to the runtime, the
compiler or the collector. Outside `lib/patina/proof/` it has:

| | Where |
|---|---|
| its tests | [`tests/scheme/proof/`](../crates/patina-tests/tests/scheme/proof/), with a row for each file in [`scheme_suite.rs`](../crates/patina-tests/tests/scheme_suite.rs); and the test that starts two processes, [`proof_file.rs`](../crates/patina-repl/tests/proof_file.rs) |
| a row for each library file | [`upstream_srfi_suites.rs`](../crates/patina-tests/tests/upstream_srfi_suites.rs) |
| a few lines, so that the lane which runs our tests under chibi and Gauche finds the library | [`run_suite_oracles.sh`](../scripts/run_suite_oracles.sh) |
| the tools that attack the kernel, the second kernel, and the script that runs the examples of this document | [`scripts/proof/`](../scripts/proof/) |
| a job that runs these examples and the attacks on the kernel | [`ci.yml`](../.github/workflows/ci.yml) |

**What it gives back.** A real program that does little but call, compare and allocate. The
[collector](GC_DESIGN.md) takes about 1% of its time. Most of the rest is interpretation: compiled by Chez, the same
source runs 70 to 130 times as fast. So it would make a good benchmark for a [JIT](../PRD/JIT_PRD.md).

**Before a pull request** that touches the library, these are worth their time:

| | What it does | Time |
|---|---|---|
| `scripts/proof/check_document.py --hosts` | every example of this document, on four engines and on the second kernel | 15 s |
| `scripts/proof/check_kernel.py` | the gallery, 157 damaged kernels, the second kernel, and the checker in Python | 2 min |
| `scripts/proof/which_rules.py` | the table in [chapter 16](#16-the-ladder) | 3 s |
| `scripts/proof/mutate.py --all` | every simple mistake in the kernel | 25 min |
| `scripts/proof/compare_kernels.py` | 50,000 changed declarations and 50,000 random equations, put to both kernels | 2 min |
| `scripts/proof/mutate.py --all --second` | every simple mistake in the second kernel | 20 min |

**What somebody who changes it should know.**

- The tree-walker is 8 to 12 times slower than the VM here, and nothing limits its stack. The step limit stands in for
  that. Long proofs belong in tests that run on the VM.
- CI runs the test files on both backends in a build with all checks on, and again with a collection every 4,096
  allocations. There, a file that loads the whole library takes 0.50 seconds on the VM and 1.5 on the tree-walker, and
  the ladder 2.1 and 9.8. A plain `cargo build` optimizes nothing and is about ten times slower again.
- Compare terms with the kernel's own procedures or with `eq?`. A hash table with `equal?` puts all records into one
  bucket. The default comparator of `(srfi 128)` compares records field by field, and has no order for two records of
  one type.
- `quote` drops the positions of what it quotes. A message can therefore name the theorem and the tactic and show the
  goal, but it cannot point into the statement. A form that keeps positions belongs to the plan for
  [`syntax-case`](../PRD/macro/SYNTAX_CASE_DESIGN.md).

**What Patina could do later, if somebody needs it.** Positions in quoted terms, as said. Keeping programs away from the
`%record…` procedures, which `(scheme base)` and `(patina internal records)` hand out. It would have to be all of them:
with `%record-ref`, which only reads, a program gets at the table of an environment, and can put in a theorem from
another one. That would close one of the two ways to forge a theorem in memory, and not the other. None of it is needed
here.

## 20. How it is tested

| Question | Answered by |
|---|---|
| Does the kernel accept what is right? | 178 declarations in [`check.scm`](../crates/patina-tests/tests/scheme/proof/check.scm), and the ladder |
| Does it refuse what is wrong? | 112 declarations in [`check.scm`](../crates/patina-tests/tests/scheme/proof/check.scm), each for a stated reason. 19 complete proofs of `False` in [`paradox.scm`](../crates/patina-tests/tests/scheme/proof/paradox.scm). Counterfeits of `Eq` in [`quotient.scm`](../crates/patina-tests/tests/scheme/proof/quotient.scm) |
| Does it refuse what is no term at all? | [`raw.scm`](../crates/patina-tests/tests/scheme/proof/raw.scm) and [`door.scm`](../crates/patina-tests/tests/scheme/proof/door.scm): loose variables, numbers for terms, lists that change later |
| Do records and numbers behave as in Lean? | [`records.scm`](../crates/patina-tests/tests/scheme/proof/records.scm) |
| Is no part of a term overlooked? | [`terms.scm`](../crates/patina-tests/tests/scheme/proof/terms.scm) puts a variable or a level into each place that a term has, and into each place within a place. Then it asks whether the variable is noticed, and fills it in |
| Are universe levels compared by what they mean? | [`levels.scm`](../crates/patina-tests/tests/scheme/proof/levels.scm) makes levels at random and tries numbers for their parameters |
| Are the kernel's answers right, and not only its verdicts? | [`questions.scm`](../crates/patina-tests/tests/scheme/proof/questions.scm): what does this compute to, are these two equal, what does it rest on, is a term that was printed read back as the same one |
| Is what you wrote what was checked? | [`front.scm`](../crates/patina-tests/tests/scheme/proof/front.scm), [`elaborate.scm`](../crates/patina-tests/tests/scheme/proof/elaborate.scm) and [`terms.scm`](../crates/patina-tests/tests/scheme/proof/terms.scm) |
| Would these tests notice a mistake? | [`weaken.scm`](../scripts/proof/weaken.scm) makes 141 damaged kernels, 16 without a guard and 125 with a mistake, and each has to behave differently on some test. 16 more, each without one rule of [chapter 6](#6-equal-by-computing) or [chapter 23](#23-reading-leans-own-proofs), show what the rule is for. [`mutate.py`](../scripts/proof/mutate.py) makes every simple mistake, 5,329 of them, and lists those that no test notices and nobody has read ([chapter 9](#9-how-a-kernel-goes-wrong)) |
| Is anything believed that a tactic only claims? | the last group of [`tactics.scm`](../crates/patina-tests/tests/scheme/proof/tactics.scm) |
| Does a fresh process agree? | [`proof_file.rs`](../crates/patina-repl/tests/proof_file.rs), and [`file.scm`](../crates/patina-tests/tests/scheme/proof/file.scm) |
| Do four engines agree? | [`scheme_suite.rs`](../crates/patina-tests/tests/scheme_suite.rs) runs the tests on Patina's VM and on its tree-walker, and [`run_suite_oracles.sh`](../scripts/run_suite_oracles.sh) on chibi and on Gauche. The damaged kernels run on the VM only |
| Does a kernel that computes differently agree? | [`check_kernel.py`](../scripts/proof/check_kernel.py) runs the tests of the kernel a second time with the one of [chapter 22](#22-a-second-kernel), and [`compare_kernels.py`](../scripts/proof/compare_kernels.py) puts random questions to both. See below |
| Does a program that shares no code with it agree? | [`oracle.py`](../scripts/proof/oracle.py), in Python. See below |
| Does Lean prove the same? | [`ladder.lean`](../scripts/proof/ladder.lean), in two versions of Lean |
| Does Lean's kernel agree with ours? | [`ask_lean.py`](../scripts/proof/ask_lean.py). See below |
| Is this document true? | [`check_document.py`](../scripts/proof/check_document.py) `--hosts` runs every Scheme example on all four, and on the second kernel, and compares the output with what is printed here. CI does that too. [`exercises.scm`](../crates/patina-tests/tests/scheme/proof/exercises.scm) does every exercise |
| Do proofs that Lean found pass here, and only if nobody changed them? | [`lean.scm`](../crates/patina-tests/tests/scheme/proof/lean.scm), and two files that Lean wrote in [`proof_file.rs`](../crates/patina-repl/tests/proof_file.rs) |
| Do the test cases agree that the makers of kernels share? | The [Lean Kernel Arena](https://arena.lean-lang.org/), by hand: [chapter 23](#23-reading-leans-own-proofs) |

Whether the tests would notice a mistake is the question most often forgotten, and the one that taught us most.

**Lean's kernel as the judge.** That Lean proves the same theorem shows that the theorem is right. It does not show that
*our* proof is one. So `ask_lean.py` writes our declarations into a Lean file as they are, and that file hands them to
Lean's kernel, one after the other, in an environment that is empty at the start. Nothing of Lean's front end takes
part. What Lean 4.38.0-rc2 says:

| | |
|---|---|
| The good corpus, 178 declarations | accepts all |
| The recursors that belong to it, 44 | makes the same ones: the same types, the same rules |
| The bad corpus, 112 declarations | refuses 109. Two it accepts: a nested type, and one of the trifles in [appendix D](#d-what-is-left-out). One cannot be put to it, a name that is not a symbol |
| The proofs of `False`, 19 | refuses 18, each at the same declaration as our kernel. One it accepts, the number that is an element of a false `Nat` ([chapter 23](#23-reading-leans-own-proofs)) |
| 46 equations about records, numbers and types with one element | says yes to 35 and no to 11, and so does our kernel |
| The ladder with the prelude, as our front end wrote them, 123 declarations | accepts all |

Lean 4.37.1 answers differently only where [the table in appendix B](#what-changed-in-438) says so. It accepts five of
the bad declarations more, all of which take data out of a statement that may have some to tell. Of the good ones it
refuses eight: `Quot.sound` as we state it and two that rest on it, two that need an equality between universe levels
which it does not find, and three that need what is new in 4.38 about types with one element and about casts.

**Two more judges.** The second kernel shares with the first how levels are compared, how recursors are made and what is
checked at the door, so a mistake there would be in both. Typing, computing and comparing are its own. In all our tests
four rows come out differently. In two it is stricter: asked to compute with a constant that is not declared, or that
has too few levels, it refuses, where the first leaves the constant alone. And in two it gives up, because it writes out
a type in which a number stands 2⁶⁰ times, or looks at each of 2⁶⁰ equal parts of a proof. 108,963 declarations, changed
at random or built on a changed one, and 50,000 equations between open terms brought no other difference ([chapter
22](#22-a-second-kernel)).

The checker in Python shares no code with either, and one method with both: of two definitions the higher one is
unfolded first, and two calls of one definition are compared by their arguments before that. For the rest it goes its
own ways. It runs a term as a Python function, compares two results by the type they have in common, and decides about
universe levels by trying numbers. (We read the sources of Lean's kernel for the rules, for this checker as for the
other two. No code was taken over from them.) `check_kernel.py` gives it the corpora, the ladder and some declarations
changed at random. We also gave it 80,000 of these at one time, and it answered differently twice. Both were the same
oddity, a type mentioned in the type of its own parameter. Lean's kernel accepts it by an accident of counting, the
program had followed Lean, and our kernel is stricter ([appendix D](#d-what-is-left-out)). An earlier run had shown one
difference in some 480,000: two calls of one function with two proofs of one statement. There the program had run both
sides to the end, and it was wrong. The other way round, it and the questions to Lean showed three places where our
kernel was more generous than Lean's. None of them proved anything false, and all three are mended.

**Attacks.** Four times, before [chapter 23](#23-reading-leans-own-proofs) was there, a language model that had not
written this kernel tried to prove `False` with it. The rules held each time. What was found lay around them, and
[chapter 9](#9-how-a-kernel-goes-wrong) tells of it: lists that could be changed after they were checked, walks that
nobody counted, texts that the front end read as something else, and names that were printed like something else. The
last one also tried more than 40,000 random proofs and functions, and found a proof on which the front end ran for ever
([#1266](https://github.com/avalonalex/patina/issues/1266)). All of that is mended, and has its tests. When the kernel
had been made faster, it was attacked again, by programs that ran on the old one and on the new one. Those attacks
proved nothing false either, but they found a right definition that was refused and statements that took much longer
than before. Both are repaired, and [chapter 17](#remembering) tells of them.

The rules of [chapter 23](#23-reading-leans-own-proofs) were attacked in the same way, with well-typed terms made at
random, with 21,000 inductive types, and by hand. Again nothing false was proved. But a file of 200 lines kept the
checker busy for ever, after it had accepted it. In such a file every part of a term has one line, however often it
stands there, and here one part stood 2⁶⁰ times. The kernel did not mind. The walk that looks for axioms did, and so did
the printer. Now the walk remembers where it has been, and a statement that is too large to be printed is declined.

## 21. How fast it is

The best of many runs on one machine (Apple M4 Pro), 2026-12-24:

| | VM | tree-walker | chibi | Gauche |
|---|---|---|---|---|
| start, and load the kernel | 0.08 s | 0.08 s | 0.12 s | 0.06 s |
| start, load everything and check the prelude | 0.36 s | 1.6 s | 0.53 s | 0.15 s |
| the whole ladder with its tests, from the start | 1.3 s | 13 s | 2.1 s | 0.63 s |
| the ladder's 123 declarations, checked again from a file | 0.26 s | 1.9 s | 1.5 s | 0.16 s |
| the 178 good declarations, without loading | 0.08 s | 1.0 s | 0.11 s | 0.05 s |
| six long computations | 0.18 s | 2.3 s | 0.16 s | 0.09 s |

A theorem of the ladder takes ten milliseconds on average, and half of the theorems take less than five. The kernel has
little part in that. For a person at a keyboard it is nothing, so speed was no reason to complicate the first version.

**Where the time went.** In the first version a quarter of the time for the good declarations was substitution, a fifth
was inferring types and a sixth was comparing terms. About as much went into universe levels, which are filled in and
compared. In long computations filling in levels alone took a quarter, since the same rule of a recursor was copied at
every step. That is where the changes [below](#what-made-it-faster) set in.

### What a node remembers

Each term stores its *range*: one more than the largest index that points outside of it, counted from its edge, so 0
means there is none. A walk that meets a part without loose indices leaves it alone, and the part is shared, not copied
([chapter 3](#3-terms)). For small terms this hardly matters; it saves 4 to 16% of the time on our corpora. But without
it a large closed term is copied once for every binder around it, and six binders around the number 1500 already double
the time. A second field says whether a free variable or a universe parameter occurs in the term, and a third is a hash.

```scheme
(import (patina proof kernel))
(define body (mk-app (mk-bvar 0) (mk-const 'Nat.zero '())))
(define Nat->Nat (mk-pi '_ (mk-const 'Nat '()) (mk-const 'Nat '()) 'explicit))
(define f (mk-lam 'g Nat->Nat body 'explicit))
(list (term-range body) (term-range f))
```
```text
(1 0)
```

**The hash** is a number below 2²⁴, made from the hashes of the parts. Two terms that are the same have the same hash.
So if the hashes differ, the terms differ, and nobody has to walk through both to find out. If the hashes are the same,
that says nothing yet, for `glad` and `curie` have the same hash too, and a small program finds as many such pairs as
you like. Then the kernel compares the terms themselves. Nothing is ever called equal because of a hash.

**Who looks for a shortcut may look in vain.** A term can hold another one twice, that one a third twice, and so on, and
forty such terms describe a tree with 2⁴⁰ leaves. Two of them may go to a function that throws its argument away. Then
the question is settled in one step, if only nobody compares the arguments first. So all searches for a shortcut
together may take a quarter of the steps of the rest of the work, and 1,000 more:

```scheme kernel.scm
(define looks 0)
(define (may-look?)
  (and (< (* 4 looks) (+ 4000 (- step-limit steps-left)))
       (begin (set! looks (+ looks 1)) #t)))
(define (recall fits? known)            ; the first entry that fits
  (and (pair? known) (may-look?)
       (if (fits? (car known)) (car known) (recall fits? (cdr known)))))
```

If there are none left, the question is answered without. That is allowed because a shortcut is only that: without it
the answer takes longer, but it is found by the same rules. And whoever looks in vain loses about a millisecond, or a
part of the time that the work itself takes. These steps do not count for the limit of five million, or a question could
be given up only because the kernel tried to be quick.

Lean packs the same facts into 64 bits beside each node: a hash, the range, an estimate of the depth and four flags. The
range gets 20 of the bits, and until 2025 an index too large for them was read as "none". The same slip in the field
beside a universe *level* was a way to prove `False` ([lean4#8554](https://github.com/leanprover/lean4/issues/8554)). It
came to light when the Lean4Lean project, a checker for Lean written in Lean, tried to prove that such fields are right.
Scheme's integers do not overflow.

### What made it faster

Four changes to the first version, each on top of the ones before it, and all of them older than [chapter
23](#23-reading-leans-own-proofs). The first figure is for the good corpus as it was then, the second for six long
computations, the third for three products with their factors swapped:

| Change | More lines | 164 good declarations | six long computations | three swapped products |
|---|---|---|---|---|
| the first version | (847) | 96 ms | 235 ms | 468 ms |
| a hash of its structure in each term, looked at first | 41 | 81 ms | 235 ms | 509 ms |
| pairs that differed are remembered for one question | 15 | 79 ms | 237 ms | 415 ms |
| the type of a `let`'s value is remembered for one question | 8 | 81 ms | 245 ms | 411 ms |
| the last copy of a constant's type, value and rules is kept for one question, with the levels it was asked at | 13 | 78 ms | 178 ms | 286 ms |

The second and the third are there for the inputs that took twice as long with every step ([chapter 17](#remembering)).
The second needs the hash to find its pairs. Alone the hash makes swapped products slower, because every term that is
made costs a little more.

**What else was tried,** on an earlier copy. Numbers in one piece, with the host's arithmetic, brought the long
computations from 217 ms down to 77. But their 60 lines are trusted, and so is the host's `*`. Some things that sound as
if they should help did not: hash-consing made everything 1.7 times slower, and tables keyed by `eq?` 1.1 to 1.2 times.

**What it will not do.** The kernel can read Lean's files ([chapter 23](#23-reading-leans-own-proofs)), and a theorem
with everything it rests on takes it a second or so. A whole library is something else. Mathlib took Lean's own kernel
eleven minutes in December 2026. That is not what this library is for.

## 22. A second kernel

[Chapter 6](#6-equal-by-computing) computes as one does on paper. To call a function, copy its body and put the argument
in the place of the variable. Lean's kernel works like that, and ours follows it. But whoever has written an interpreter
for Scheme would do it differently. There a call copies nothing. The body runs in an environment that knows what the
variable stands for. This chapter builds an evaluator for terms in that way, out of Scheme's own procedures. A second
kernel rests on it, [`second/compute.scm`](../scripts/proof/second/compute.scm), and the tests set it against the first.

**An evaluator.** The terms are those of [chapter 3](#3-terms), without types: a number is a bound variable, `(fun b)` a
function, `(f a)` a call, and a name is a constant. `vals` has the values of the bound variables, innermost first.

```scheme
(define (evaluate t vals)
  (cond ((number? t) (list-ref vals t))
        ((symbol? t) t)
        ((eq? (car t) 'fun) (lambda (x) (evaluate (cadr t) (cons x vals))))
        (else (apply-value (evaluate (car t) vals) (evaluate (cadr t) vals)))))

(define (apply-value f a) (if (procedure? f) (f a) (list f a)))

(evaluate '(((fun (fun 1)) a) b) '())
(evaluate '((fun (g 0)) ((fun 0) a)) '())
```
```text
a
(g a)
```

A `fun` of the term becomes a `lambda` of Scheme. `(cons x vals)` is all that is left of substitution: no term is put
into another, and no number ever has to change.

`apply-value` is there because sometimes nothing can be run. An interpreter for programs never meets that, but a kernel
works with constants that have no definition, and inside of functions that nobody has called. Then the call stands as it
is, and `(g a)` is a value too. Such a value is called *stuck*, or *neutral*.

**Back to a term.** A Scheme procedure is a closed box. But one can call it. Call it with a new variable, and out comes
its body, computed. So values can be turned into terms again:

```scheme
(define (read-back v depth)
  (cond ((procedure? v) (list 'fun (read-back (v (vector depth)) (+ depth 1))))
        ((vector? v) (- depth (vector-ref v 0) 1))
        ((pair? v) (list (read-back (car v) depth) (read-back (cadr v) depth)))
        (else v)))
(define (normal t) (read-back (evaluate t '()) 0))
```

`depth` counts the binders around the place where we are. A new variable is a vector that holds this count, so it is
numbered from the outside, and more binders inside do not change it. The second line makes it an index, which is counted
from the inside.

To evaluate and then to read back brings a term into its normal form. That is *normalization by evaluation*. The idea
stood in [a paper by Berger and Schwichtenberg](https://doi.org/10.1109/LICS.1991.151645) in 1991. Here is 2 + 2, where
the number 2 is the function that calls f twice:

```scheme
(define two '(fun (fun (1 (1 0)))))
(define plus '(fun (fun (fun (fun ((3 1) ((2 1) 0)))))))
(normal `((,plus ,two) ,two))
```
```text
(fun (fun (1 (1 (1 (1 0))))))
```

Nobody called the result with an f and an x. `read-back` did, with two variables, and so the sum was computed inside of
a function.

**Comparing.** A kernel seldom needs a normal form. It asks whether two terms are equal, and for that their values will
do:

```scheme
(define (same? v w depth)
  (cond ((or (procedure? v) (procedure? w))
         (let ((x (vector depth)))
           (same? (apply-value v x) (apply-value w x) (+ depth 1))))
        ((and (pair? v) (pair? w))
         (and (same? (car v) (car w) depth) (same? (cadr v) (cadr w) depth)))
        (else (equal? v w))))
(define (equal-terms? a b) (same? (evaluate a '()) (evaluate b '()) 0))

(equal-terms? `((,plus ,two) ,two) '(fun (fun (1 (1 (1 (1 0)))))))
(equal-terms? '(fun (f 0)) 'f)
(equal-terms? '(fun 0) 'f)
```
```text
#t
#t
#f
```

Look at the `or`. If only one of the two is a function, the other one gets the variable as well, and stays stuck. So `f`
equals `(fun (f 0))`. This is the rule that chapter 6 calls eta, and nothing in the program is about it.

**Types make it simpler.** Above, the values say what is to be done. In a language with types the type can say it. This
is the heart of the second kernel. (`t` is the type, computed until its outermost form is known, and `vpi?` asks whether
it is a function type.)

```scheme compute.scm
(define (equal-at? type a b)
  (or (eq? a b)
      (proposition? type)
      (let loop ((type type) (a a) (b b))
        (let ((t (head-normal type)))
          (if (vpi? t)
              (let ((x (list (variable-for t))))
                (loop ((closure-body t) (car x)) (apply-value a x) (apply-value b x)))
              (or (same? a b)
                  (and (can? 'eta (info-of t)) (same-record? t a b))))))))
```

Two values are compared *at their type*. If that is a statement, the answer is yes, and nobody looks at the two proofs:
that is proof irrelevance. If it is a function type, both are called with one new variable: that is eta. Otherwise their
heads are compared, and if those are of no help and the type is a record, the fields are ([chapter
23](#23-reading-leans-own-proofs)). The first kernel has a step of its own for proofs and for eta. Here both follow from
the question.

**What the real one does besides.**

| In this chapter | In `compute.scm` | Why |
|---|---|---|
| `evaluate` looks at the term each time | `compile` looks at it once and answers a procedure that takes `vals` | the rule of a recursor runs thousands of times |
| an argument is computed before the call | it waits until somebody asks for it, and is computed once at most | hardly anybody asks for a proof, and running one [need not come to an end](#6-equal-by-computing) |
| no constant has a definition | the value of a definition is two things: the call as it was written, and a promise of what comes out | the short ones are compared first, and messages show them. Kovács calls it *glued evaluation* in [smalltt](https://github.com/AndrasKovacs/smalltt) |
| a variable is a number | it knows its type | the type of a stuck value follows from the type of its head |
| | recursors and `Quot.lift` are procedures that look at one of their arguments | that is iota and K |

The first line of this table is a small compiler, and worth seeing:

```scheme
(define (compile t)
  (cond ((number? t) (lambda (vals) (list-ref vals t)))
        ((symbol? t) (lambda (vals) t))
        ((eq? (car t) 'fun)
         (let ((body (compile (cadr t)))) (lambda (vals) (lambda (x) (body (cons x vals))))))
        (else
         (let ((f (compile (car t))) (a (compile (cadr t))))
           (lambda (vals) (apply-value (f vals) (a vals)))))))
(read-back ((compile `((,plus ,two) ,two)) '()) 0)
```
```text
(fun (fun (1 (1 (1 (1 0))))))
```

`cond` has done its work before anything runs. What is left are procedures that call each other. "Checking a proof is
running a program" is more than a way of speaking here. The proof has become a Scheme program, and Scheme runs it.

**What it may remember.** The first kernel remembers nothing from one question to the next. The second keeps the value
of each constant that it meets, or it would compile the same definition over and over. That is dangerous. A term does
not say which environment it belongs to, and `foo` may be 1 in one and 2 in another. A type can fail at its second
constructor and then be declared in another form. So the table is emptied before each question. The tests in
[`environments.scm`](../crates/patina-tests/tests/scheme/proof/environments.scm) ask about just these cases, and they
fail if the table is kept.

**Where the two differ.** In four rows of the tests of the kernel:

| Question | The first | The second |
|---|---|---|
| What is the type of `(c 0)`, if it is a statement in which 0 stands 2⁶⁰ times? | puts the 0 in place, and need not look at it | writes the type out, and gives up |
| Is this a proof, if one part of it stands there 2⁶⁰ times? | remembers what it has found out about that part | looks at each of them, and gives up |
| What does a constant compute to that is not declared, or has too few levels? (two rows) | to itself | refuses |

**What it is good for.** Speed is not the reason to have it, though it is faster on long computations ([chapter
17](#substitution-or-closures)). Two programs that were written differently seldom have the same mistake in the same
place. So [`compare_kernels.py`](../scripts/proof/compare_kernels.py) asks both the same questions, made at random, and
stops at the first that they answer differently. Half of them are declarations with something changed. The others are
pairs of terms with free variables: is `(F (fun (v) (fst (f v) n)))` equal to `(F f)`? A third of the pairs are equal by
the way they were made, so that a no is wrong even if both say it. On 24 December 2026 it asked about 108,963
declarations and 50,000 equations. Both kernels accepted 57,327 of the declarations and refused 51,636. Both believed
36,804 of the equations, and neither believed 13,196. Every tenth equation goes to the checker in Python as well, and it
agreed with them.

Would it notice a mistake? [`mutate.py`](../scripts/proof/mutate.py) `--second` plants them in `compute.scm`, as it does
in the first kernel, and asks the tests and then a thousand random questions of each kind. The first time it made 1,574
mistakes, and 182 of them went unnoticed. Most did no harm, but some did. With one of them you could prove `x = y` for
any two numbers, if only you said it inside of a function. While the kernel checked the body, x and y both had the same
value, namely their type. With another, `fst x` was the same as `fst y`, because the short form of a call had lost its
first argument. With a third, sixty small functions that each call the last one twice kept the kernel busy for ever.

The kernel had none of these mistakes, but if it had, nobody would have told us. The tests were written for the first
kernel, and there the same slip, the type in the place of the variable, makes more than a hundred of them fail. A second
kernel can go wrong in ways of its own. Random questions did not help with this one, for they are well-typed terms, and
the mistake lets in what is not. So the tests got more rows. Now 151 of 2,043 are left, and
[`harmless.json`](../scripts/proof/second/harmless.json) says why each does no harm. The random questions have their use
as well: ten mistakes were noticed by nothing else.

What the two share is not tested by this: how levels are compared, how recursors are made, and what is checked at the
door. The checker in Python shares nothing with either, and there is Lean's own kernel ([chapter
20](#20-how-it-is-tested)).

**Who else does it.** On 24 December 2026 the [Lean Kernel Arena](https://arena.lean-lang.org/) had 28 checkers for
Lean, and six say in their [descriptions](https://github.com/leanprover/lean-kernel-arena/tree/master/checkers) that
they work by normalization by evaluation. A [tutorial by David Christiansen](https://davidchristiansen.dk/tutorials/nbe/)
starts with an evaluator like the one above, in Racket, and goes on to a small language with types that mention values.

**To try it,** put the second kernel in the place of the first. Every example in this document prints the same on it,
and `check_document.py --hosts` checks that.

```bash
python3 scripts/proof/second/assemble.py /tmp/second
```

```bash
./target/release/patina -I /tmp/second
```

> **Try it.** Give `evaluate` a third form, `(let v b)`, in which 0 stands for v inside of b. Which line of the kernel
> did you just write? Then ask for `(normal '(((fun (fun 1)) a) ((fun (0 0)) (fun (0 0)))))`, but be ready to press
> Ctrl-C. The answer ought to be `a`. Which argument does nobody need? Change `evaluate` so that it finds that out by
> itself. `delay-force` or `delay` from `(scheme lazy)` will help, and so will the second line of the table above.

## 23. Reading Lean's own proofs

So far our kernel has checked what our own front end wrote. But a proof in Lean is a term as well, and Lean can write
its terms to a file. So the halves can be exchanged: Lean finds the proof, and the kernel of chapters 3 to 8 checks it.
Here is `n + m = m + n` as it stands in Lean's library:

```bash
./target/release/patina --isolated-libraries scripts/proof/check_lean.scm \
  crates/patina-repl/tests/fixtures/lean/Nat.add_comm.ndjson Nat.add_comm
```
```text
Checked: 52 declarations, 5 of them theorems.
Not what the prelude has under these names: Nat.add
Theorem Nat.add_comm
  (forall ((n Nat) (m Nat)) ((@ Eq 1) Nat ((@ HAdd.hAdd 0 0 0) Nat Nat Nat ((@ instHAdd 0) Nat instAddNat) n m)
    ((@ HAdd.hAdd 0 0 0) Nat Nat Nat ((@ instHAdd 0) Nat instAddNat) m n)))
  It does not depend on any axioms.
  To know what this says, read also: HAdd.hAdd outParam HAdd instHAdd Add Add.add instAddNat Nat.add Nat.brecOn
    Nat.below PUnit PProd Nat.brecOn.go Nat.add._f Nat.add.match_1 Nat.casesOn
```

**A theorem of your own.** Open [live.lean-lang.org](https://live.lean-lang.org/), and paste
[`export.lean`](../scripts/proof/export.lean) into it. Write your theorem above the last line, and its name into the
last line. Copy what appears on the right into a file, and check that as above. The program `lean4export` does the same
for whole libraries. (This wants Lean 4.38. Earlier versions do not write down all that the kernel asks for.)

**What is in such a file.** One line for each thing, and each thing has a number:

```json Nat.add_comm.ndjson
{"in":1,"str":{"pre":0,"str":"Nat"}}
{"in":2,"str":{"pre":1,"str":"zero"}}
{"const":{"name":1,"us":[]},"ie":0}
{"in":3,"str":{"pre":1,"str":"succ"}}
{"in":4,"str":{"pre":0,"str":"n"}}
{"forallE":{"binderInfo":"default","body":0,"name":4,"type":0},"ie":1}
```

`in` is the number of a name, `ie` that of a term, and `il` that of a level. Name 1 is `Nat`, and name 2 is name 1 with
`zero` behind it. Term 0 is the constant called name 1. Term 1 is a function type from term 0 to term 0, `(-> Nat Nat)`,
whose variable is called n. A line speaks only of lines above it. Whatever occurs often is written once: the file has
840 lines for terms, and its definitions and theorems alone would have 3,173 nodes if they were written out. At the end
stands the theorem, a name, a type and a value:

```json Nat.add_comm.ndjson
{"thm":{"all":[239],"levelParams":[],"name":239,"type":832,"value":839}}
```

The reader, [`lean.scm`](../lib/patina/proof/lean.scm), has 380 lines, and most of them say no: to a number that is not
there yet, to one that is given twice, to a word that nobody knows. Names are lists of parts, so that `«a.b»`, one part
with a dot in it, does not become `a.b`. (That is an old trap. Whoever joins the parts with dots has two names that look
alike and may mean different things.)

**What had to be added.** `Nat.add_comm` needs more than our own proof of it. In Lean `n + m` is not `(Nat.add n m)`. It
is `HAdd.hAdd n m`, "the addition that belongs to these types", and which addition that is stands in a record that Lean
finds by itself. To see that it is `Nat.add` in the end, the kernel has to take fields out of records. Even the numbers
come from a record, and are written in one piece. So there are two new kinds of terms and five new rules:

| | In Lean | In core notation |
|---|---|---|
| A number is what it would be as a pile | `3` is `Nat.succ 2` | `(lit 3)` equals `(Nat.succ (lit 2))` |
| A field of a record computes | `(a, b).2` is `b` | `(proj Pair 1 (Pair.mk a b))` computes to b |
| A record equals the record of its fields | `p` is `(p.1, p.2)` | p equals `(Pair.mk (proj Pair 0 p) (proj Pair 1 p))` |
| Two values of a type are equal if nothing can tell them apart | any two `u v : Unit` | the same |
| A cast that waits for its proof is a function | `Eq.rec m` is `fun _ => m` | the same |

All of them in one session:

```scheme
(import (patina proof kernel) (patina proof core))
(define env (proof-environment))
(define (same? a b) (def-eq? env (core->term a) (core->term b)))
(define (declare! . ds) (for-each (lambda (d) (run-core env d)) ds) 'declared)
(declare! '(inductive Pair () 0 Type (Pair.mk (-> Nat Nat Pair)))
          '(inductive Unit () 0 Type (Unit.mk Unit))
          '(axiom p () Pair)
          '(axiom F () (-> Unit Nat)))

(term->core (whnf env (core->term '(proj Pair 1 (Pair.mk 1 2)))))
(same? '(lit 3) '(Nat.succ (Nat.succ (Nat.succ Nat.zero))))
(same? 'p '(Pair.mk (proj Pair 0 p) (proj Pair 1 p)))
(same? '(fun ((u Unit)) (F u)) '(fun ((u Unit)) (F Unit.mk)))
(same? '(fun ((u Nat)) u) '(fun ((u Nat)) 0))
```
```text
declared
(Nat.succ (Nat.succ Nat.zero))
#t
#t
#t
#f
```

The first two rules are as short as they sound. Here a number is opened, and there a field is taken out. (`and` answers
`#f` if s does not turn out to be a record that somebody made, and then the field stays where it is.)

```scheme kernel.scm
(define (open-number t)
  (cond ((not (lit? t)) t)
        ((= (lit-value t) 0) (mk-const 'Nat.zero '()))
        (else (mk-app (mk-const 'Nat.succ '()) (mk-lit (- (lit-value t) 1))))))
    ...
(define (reduce-proj env t)
  (let* ((s (whnf env (proj-struct t))) (c (head-data env s)) (args (term-args s)))
    (and (constructor-info? c) (eq? (constructor-inductive c) (proj-of t))
         (let ((at (+ (constructor-nparams c) (proj-index t))))
           (and (< at (length args)) (list-ref args at))))))
```

The other three are of another sort. Up to now the kernel looked at two terms, and their form said whether they are
equal. `p` and `(Pair.mk …)`, or two variables u and v, look as different as can be. Only their *type* says that they
are equal. So when the terms themselves have nothing more to say, the kernel asks for their type. If it is a type of
functions, both get a new variable and the question is asked again; if it is a record, the fields are compared; if it is
a record in which nothing can differ, the answer is yes. The kernel of [chapter 22](#22-a-second-kernel) had it easier.
It asked for the type from the start.

**Who may do what.** Each rule holds for some types and not for others, and this is where such a kernel goes wrong. If
one could take a field out of every record, one could take the witness out of an "exists", and `False` would be proved.
So the kernel notes five facts about each inductive type:

| Fact | True of | So that |
|---|---|---|
| `impredicative` | a statement with a field that is not a proof, such as `Exists` | no data is ever made from its proofs |
| `K` | a statement with one constructor that has no fields, such as `Eq` | its recursor computes on any proof that fits, without looking at it |
| `projections` | a type with one constructor and without index, that is not impredicative | its fields can be taken out |
| `eta` | the same, if the type does not occur in its own fields | a value equals the record of its fields |
| `large-elimination` | a type that is never a statement; and of the others, those with K or eta, or without a constructor | its recursor may make data |

```scheme
(define (facts name) (inductive-features (declaration-data (environment-ref env name))))
(map (lambda (name) (list name (facts name))) '(Nat Pair And Or Exists Eq False))
```
```text
((Nat (large-elimination)) (Pair (large-elimination eta projections)) (And (large-elimination eta projections))
  (Or ()) (Exists (impredicative)) (Eq (large-elimination K)) (False (large-elimination)))
```

`And` has projections: a field of a proof of `(and p q)` is a proof, and nobody can tell which. `Or` has two
constructors, and `Exists` a field that is no proof. Since 4.38 Lean's kernel works with the same five facts, and Lean's
files have them. We do not take them from the file. The kernel works out which ones a type may have, and refuses the
file if it claims another. If it claims less than it might, then the type gets less. That is Lean's rule, and it is
harmless: a kernel that knows fewer rules proves fewer theorems.

In the [gallery](#9-how-a-kernel-goes-wrong) the last four rows belong to this chapter. Each is a proof of `False` that
gets through if one condition is left out. The shortest is this one:

```text
(inductive False () 0 Prop)
(def Nat () Prop False)
(theorem paradox () False (lit 0))
```

A number is an element of `Nat`. If somebody else took that name, it is an element of whatever they made of it. So the
kernel looks whether `Nat` is the real one before it believes in a number. Lean's own kernel does not look. We asked it,
in an empty environment, and it accepted this theorem. That is no danger in daily life, where `Nat` is there from the
first file on. But whoever checks a file from a stranger has to look, and the arena below has a group of test cases for
it.

**Three answers.** To "accept" and "reject" comes a third one, "decline": *I do not know*. There are things in Lean that
this kernel does not have. If a file uses one of them, "reject" would be a lie, for the theorem may well be right.

| Answer | Status for the shell | When |
|---|---|---|
| accept | 0 | every declaration is right |
| reject | 1 | one of them is wrong, or the file is not what the format allows |
| decline | 2 | something is unknown here, took more than five million steps, or is a statement too large to be printed |
| none | 3 | there is no such file, or the program itself failed |

**What is believed, and what is not.** The file has more in it than one needs. For each inductive type Lean writes down
its recursor, with type and rules. We do not use it. The kernel makes its own ([chapter
7](#7-inductive-types-and-recursors)), and then the two must be the same. The heights of definitions ([chapter
6](#6-equal-by-computing)) are worked out here too. The names of variables are only for the reader.

Would it notice if something were wrong? We changed each line of the file above, one at a time and all but the first,
which names the format: a number at random went up or down by one, or "true" became "false". 950 of the files were
rejected and one declined. 187 were accepted, and they are right to be. In 175 of them only a name is different, of a
variable or of a definition wherever it occurs. In 10 it is a note that is not used. And in the last two a term was
replaced by another that computes to the same.

**Lean's own test cases.** The [Lean Kernel Arena](https://arena.lean-lang.org/) collects files with a known answer, for
everybody who writes a kernel. Some are small and lead through the rules one by one. Some are about what is new in 4.38.
Some come from mistakes that real kernels made. On 24 December 2026 this kernel did this with them:

| Cases | Right ones: accepted | rejected | declined | Wrong ones: accepted | rejected | declined |
|---|---|---|---|---|---|---|
| The tutorial, 138 | 91 | 0 | 0 | 0 | 45 | 2 |
| What is new in 4.38, 168 | 79 | 0 | 19 | 0 | 54 | 16 |
| Mistakes of real kernels, 60 | 1 | 0 | 3 | 0 | 41 | 15 |
| A counterfeit `Nat`, and the like, 27 | none | | | 0 | 22 | 5 |
| Others, 46 | 7 | 0 | 13 | 0 | 11 | 15 |
| `Init.Prelude`, the beginning of Lean's library | 0 | 0 | 1 | none | | |
| Whatever takes long, 52 | 17 | 0 | 27 | 0 | 3 | 5 |

Nothing wrong was accepted, and nothing right was rejected. Of the 121 that were declined, 57 took more steps than this
kernel allows, many of them because they compute with large numbers. 59 need something else from the list below. The
other five are files that Lean 4.38 would not write, in an older format or with a declaration that has no name.

Without the five new rules, by the way, the kernel accepts 85 of the 91 right files of the tutorial. It comes further
than one would think with functions, inductive types and proof irrelevance alone.

**What do real proofs need?** In [chapter 16](#16-the-ladder) we took the rules out one at a time, and looked which
theorems of the ladder were lost. Here is the same for Lean's proofs. We took `Nat.gcd_comm`, `List.reverse_reverse`,
`Classical.em` and 13 others, with everything they rest on. `Nat.add_comm` is among that.

| Rule taken out | Declarations refused, of 535 |
|---|---|
| beta | 385 |
| delta | 295 |
| congruence | 178 |
| a field of a record computes | 161 |
| iota: recursors compute | 146 |
| the laws of levels | 141 |
| a number literal is the successor of another | 106 |
| proof irrelevance | 5 |
| zeta | 2, one of them `Classical.em` |
| the quotient's rule | 1: `funext` |
| eta | 1: `funext` |
| K | 1: `eq_of_heq` |
| a record equals the record of its fields | none |
| two values of a type of one element are equal | none |
| a cast that waits for its proof is a function | none |

The order is nearly that of the ladder. But now the laws of levels are needed, and the two new rules about numbers and
fields. The other three are not needed at all here. They matter to those who write Lean's library, who leave out a proof
when the kernel sees by itself that two things are equal. In all of `Init.Prelude` that happens nine times.

**What it takes.**

| Theorem | Lines in the file | Declarations | Theorems among them | Time |
|---|---|---|---|---|
| `funext` | 340 | 12 | 2 | 0.17 s |
| `Nat.add_comm` | 1,139 | 52 | 5 | 0.23 s |
| `List.reverse_reverse` | 1,069 | 41 | 10 | 0.21 s |
| `Classical.em` | 3,123 | 127 | 34 | 0.34 s |
| `Int.mul_comm` | 2,954 | 112 | 20 | 0.49 s |
| `Nat.dvd_antisymm` | 6,510 | 175 | 43 | 0.75 s |
| `Nat.gcd_comm` | 21,954 | 520 | 183 | 2.8 s |

The time is that of the whole process on Patina's VM, and a tenth of a second of it is for starting. Lean needs 183
theorems to say that the greatest common divisor of n and m is that of m and n, and all of them were checked here. But
most of Lean's library is out of reach. The proof in Mathlib that there are infinitely many primes takes a file of 13 MB
with strings and nested types in it.

**What it cannot read.**

| Declined | Why |
|---|---|
| Strings, and arrays of bytes, in one piece | they stand for lists of characters, and those for numbers of fixed width, and the kernel would have to know what each of them means |
| Types that are defined together, or nested | [chapter 7](#7-inductive-types-and-recursors) says why |
| `unsafe` definitions | they are programs, not mathematics, and no theorem may use them |
| Proofs that compute with large numbers | `2^64 = 18446744073709551616` is a glance for Lean's kernel, which has built-in arithmetic. Ours would have to count. That is the one rule of Lean's that we left out on purpose: it is a second definition of `Nat.add`, `Nat.mul` and a dozen others, in the host's arithmetic, and one would have to trust it |

With small numbers it can count. We asked Lean for a theorem like `Nat.gcd 12 8 = 4` about each of the 15 functions that
its kernel computes itself. Twelve are accepted here, because the definitions compute too, only slower. For the three
that work bit by bit, "and", "or" and "exclusive or", five million steps are not enough, and the answer is "declined".

**What you know afterwards.** That the theorem follows from the definitions *in the file*. The checker prints the
statement, and it says which names in it you have to know. For `Nat.add_comm` these are 16, from `HAdd.hAdd` on, because
of the record that `+` hides in. It also says that this `Nat.add` is not written like the one in our prelude, and that
is true. Lean's is made by its own translation of recursion ([chapter 12](#12-recursion)).

> **Try it.** For which of these types does the kernel say that any two values are equal: `Unit`, `(-> Nat Unit)`,
> `False`, `(-> False Nat)`, a record with two fields of type `Unit`? For which is it true? Ask `same?` about two axioms
> of that type.

## A. Lean and this library, side by side

| In Lean | Here |
|---|---|
| `fun x => b`, `fun (x : A) => b` | `(fun (x) b)`, `(fun ((x : A)) b)` |
| `∀ x : A, B`, `A → B` | `(forall ((x : A)) B)`, `(-> A B)` |
| `f a b`, `@f A a` | `(f a b)`, `(@ f A a)` |
| `{x : A}`, an implicit argument | `(implicit x : A)` |
| `_` | `_` |
| `Prop`, `Type u`, `Sort u` | `Prop`, `(Type u)`, `(Sort u)` |
| `a = b`, `p ∧ q`, `p ∨ q`, `¬p`, `p ↔ q` | `(= a b)`, `(and p q)`, `(or p q)`, `(not p)`, `(iff p q)`. The signs themselves work too: `(∧ p q)` |
| `∃ x : A, p` | `(exists ((x : A)) p)` |
| `match n with \| 0 => a \| k+1 => b` | `(match n (zero a) ((succ k) b))` |
| `have h : p := proof` | `(have (h : p) proof body)` |
| `def`, `theorem`, `inductive`, `axiom`, `example` | the same words |
| `#check`, `#reduce`, `#print`, `#print axioms` | `(check …)`, `(reduce …)`, `(print …)`, `(print axioms …)` |
| `by` and a block of tactics | `(by tactic …)` |
| `elab "name" : tactic => …` | `(define-tactic (name …) …)` |
| `Expr`, `Level`, `Name` | a `<term>` record, a `<level>` record, a symbol |
| `infer_type`, `whnf`, `is_def_eq` in the kernel | `infer`, `whnf`, `def-eq?` |
| `addDecl` | `add-definition!`, `add-theorem!` and three more |
| metavariable `?m`, `MetavarContext` | hole, a free variable with an entry in a table |
| `isDefEq` in the elaborator | `unify` |
| `.olean` files, `lake check` | `write-declarations`, `check-file` |

## B. Often said, and not so

Lean changes quickly, and much that is written about it was true once.

| Often said | What holds |
|---|---|
| The kernel checks that recursion ends | It knows no recursion. The elaborator turns it into recursors ([chapter 12](#12-recursion)) |
| The kernel decides whether two terms are equal | Its yes is certain. Its no may be a mistake, and "equal" is not even transitive ([chapter 6](#6-equal-by-computing)) |
| Every program in Lean ends | Every function has a value for every argument. But a `partial def` may run for ever, and so may the computation of a proof ([appendix C](#c-what-is-known-about-the-theory)) |
| Function extensionality is an axiom | It is a theorem, proved from `Quot.sound` |
| `Quot.sound` is built into the kernel | It is an ordinary axiom. The kernel knows four constants and computes with two of them |
| Well-founded recursion is recursion on the proof that it ends | It was. Since 4.27 it counts down fuel if the measure is a number, and since 4.37 it goes through `Classical.choice` if it is not ([chapter 12](#12-recursion)) |
| A statement with one constructor may give data | Its fields count too. `Exists` has one constructor and may not |
| Any type to the left of an arrow gives a proof of `False` | `(D → False) → D` does, and so does `(D → D) → D`, by its induction hypothesis. `(D → True) → D` would do no harm. The rule refuses all three |
| Each universe contains the ones below | In Rocq. In Lean `Nat` is in `Type` and not in `Type 1` |
| `imax 1 u` is `max 1 u` | It is `u` |
| Choice implies "p or not p" | Together with `propext`. By itself it does not, as far as we know ([appendix C](#c-what-is-known-about-the-theory)) |
| `Decidable` has the constructors `isTrue` and `isFalse` | Since 4.35 it is a record of a `Bool` and a proof |
| `native_decide` rests on the axiom `Lean.ofReduceBool` | Since 4.29 each use adds an axiom of its own |
| `#print axioms` shows that a proof is right | It shows what the proof assumes |
| Lean's kernel never accepted a proof of `False` | [Chapter 9](#9-how-a-kernel-goes-wrong) |

### What changed in 4.38

| | Up to 4.37.1 | From 4.38 |
|---|---|---|
| Does the kernel compute with the proof of an earlier theorem? | up to 4.36 it does when a recursor waits for it, in 4.37 hardly ever | never |
| When does a proof give data? (At most one constructor, in either case) | if each field is a proof or stands in the index. So a proof that no endless descent starts at x (`Acc`) does | if there is no field, or if there is no index and each field is a proof. `Acc` gives only other proofs, like everything that mentions itself |
| And a box `Sort u → Sort u`, which is a statement only for u = 0? | only proofs | data too |
| Who says whether a type gives data, and which of the rules in [chapter 6](#6-equal-by-computing) hold for it? | the kernel works it out | the front end says so, and the kernel checks that it may |
| Are there rules to compute with a recursor that gives only proofs? | yes | no |
| Can the kernel take a proof out of a statement that also holds data, as in `h.2`? | yes, if that proof does not mention the data | no. (`h.2` still works, because the front end writes a recursor in its place) |
| Where does `Quot r` live, for `A : Sort u`? | in `Sort u` | in `Sort (max 1 u)` |
| Does the kernel find every equality between universe levels? | no | yes |
| When are any two values of a type equal, without a proof? | if it has one constructor and no fields | also if each field is a proof or again of such a type, and any two functions into such a type |
| Does a cast that still waits for its proof equal the function that ignores it? | no | yes |
| Who computes with big numbers in the kernel? | GMP, a library in C | a program in Lean that is proved right |

## C. What is known about the theory

| Question | Answer | Source |
|---|---|---|
| Can `False` be proved by these rules? | Not unless set theory with some very large sets (inaccessible cardinals) contradicts itself. Proved on paper for the rules of 2019, and in Lean for those of 4.38 | [Carneiro's thesis](https://github.com/digama0/lean-type-theory/releases), [metalean](https://github.com/intgrah/metalean) |
| Can that be shown without assuming anything? | No. By Gödel's theorem, a system of this kind that proves itself free of contradictions has one | |
| What can be proved in it? | About numbers and sets of numbers, the same as in that set theory | [Bresolin and Mamino](https://arxiv.org/abs/2610.30433), of which we read the abstract |
| Has a term only one type? | Yes, if equal types count as one. Proved in Lean in 2026, for the rules of 4.38. The proof in the thesis, for the older rules, has a gap | [metalean](https://github.com/intgrah/metalean); [Lean4Lean](https://arxiv.org/abs/2403.14064), section 2.4 |
| Can a program always decide whether two terms are equal? | Not by the rules up to 4.37. By those of 4.38 yes, proved in Lean in December 2026 | the thesis; [metalean](https://github.com/intgrah/metalean) |
| Does computing always end? | Not for proofs. There is a true theorem whose proof computes for ever, and it is in our corpus of things to accept. For everything else yes, by the rules of 4.38 | [Abel and Coquand](https://arxiv.org/abs/1911.08174); [metalean](https://github.com/intgrah/metalean) |
| Is "p or not p" assumed? | No. It is proved, from all three axioms. Choice without `propext` is not enough for it, at least not together with the large part of Lean's rules that Park's model covers | [Park](https://arxiv.org/abs/2610.37498), of which we read the abstract |
| Is a kernel proved correct? | Six of the checkers in the arena are listed as verified. Two examples: con-leche, written in Lean, and leap-kernel, written in Rust, each come with a proof, checked by Lean, that what they accept has a model in set theory. Lean4Lean aims at a proof about Lean's own algorithm. And there is an experiment to put a kernel written in Lean, with con-leche's proof, in the place of the one in C++ ([lean4#16353](https://github.com/leanprover/lean4/pull/16353)) | [Lean Kernel Arena](https://arena.lean-lang.org/), [con-leche](https://github.com/leanprover/con-leche), [leap](https://github.com/zksecurity/leap), [Lean4Lean](https://github.com/digama0/lean4lean) |

metalean is a program with its proof, not yet a paper. We have read what it states and not checked how it proves it;
Lean does that.

## D. What is left out

| Left out | What it is for in Lean | What one does here |
|---|---|---|
| Mutual and nested inductive types | `Even` together with `Odd`; a tree with a list of trees | one type with an index that says which is meant |
| `structure` and `p.1` in the front end. The kernel has both ([chapter 23](#23-reading-leans-own-proofs)) | records | a type with one constructor, and `match` |
| Built-in arithmetic. And `2^64` in one piece in the front end; the kernel knows it | computing with large numbers | a pile of `Nat.succ` |
| Strings, and arrays of bytes, in one piece | texts; and trees of syntax, which hold names | a list of numbers |
| Type classes, coercions | one `+` for all kinds of numbers | `+` is `Nat.add` |
| Patterns more than one level deep, or on several arguments | `match n, m with …` | one `match` inside another. A variable with the name of a constructor, as in `((succ zero) …)`, is refused |
| Well-founded recursion, `partial` | `gcd`, programs that may not end | recursion on a counter, as Lean itself does for division |
| A collected list for `simp`; `omega`, `grind`, `bv_decide` | most steps of most proofs | `simp only`, `rw`, tactics of your own |
| Namespaces, sections, modules | large libraries | full names |
| A parser that can be extended | mathematical notation | S-expressions and `notation!` |

Four more differences are trifles, and nothing false comes of them. Ours reads `(imax u 0)` as 0 before anybody asks
whether u was declared. The quotients ask that the constructor of `Eq` be called `Eq.refl`, but take the type of `Eq` in
any form that computes to the right one; Lean does it the other way round. They can be declared only once. And a type
may not be mentioned in the type of its own parameter. Lean says so too, but it finds the parameters by counting
binders, and lets a mention through at a variable that happens to have the right number (`um8` in
[`check.scm`](../crates/patina-tests/tests/scheme/proof/check.scm)).

## E. Where to read on

In the order in which we would read them:

1. [Natural Number Game](https://adam.math.hhu.de/#/g/leanprover-community/nng4). One evening in the browser. Rung D of
   the ladder covers its worlds of addition and multiplication.
2. [The Little Typer](https://thelittletyper.com/), by Friedman and Christiansen. Types that mention values, in a
   language with parentheses, by one of the authors of The Little Schemer.
3. [Theorem Proving in Lean 4](https://lean-lang.org/theorem_proving_in_lean4/). The standard introduction, from the
   user's side.
4. [Type Checking in Lean 4](https://ammkrn.github.io/type_checking_in_lean4/), by Chris Bailey. How to write a kernel,
   by the author of one. From before the changes of 4.38.
5. [Logic and Computation Intertwined](https://cs.uwaterloo.ca/~plragde/flaneries/LACI/), by Prabhakar Ragde. A small
   proof assistant built step by step in Racket: the closest relative of this document.
6. The [Lean Kernel Arena](https://arena.lean-lang.org/) and its [tutorial](https://arena.lean-lang.org/tutorial/). Test
   cases for kernels, in an order in which one can write a kernel.
7. [elaboration-zoo](https://github.com/AndrasKovacs/elaboration-zoo), by András Kovács. Six small programs in Haskell,
   from an evaluator to an elaborator with implicit arguments, each with one more idea.
8. [Metaprogramming in Lean 4](https://leanprover-community.github.io/lean4-metaprogramming-book/). Tactics and
   elaborators in Lean itself.
9. The [Lean reference manual](https://lean-lang.org/doc/reference/latest/), to look things up.
10. [The Type Theory of Lean](https://github.com/digama0/lean-type-theory/releases), Mario Carneiro's thesis, for the
    rules on paper and the proof that they are consistent.

## F. Words

| Word | Meaning |
|---|---|
| axiom | a name with a type and no value. It is believed, and `#print axioms` reports it |
| closed, open | without or with free variables |
| constant | any name in the environment, functions and theorems included |
| constructor | one of the ways to make a value of an inductive type |
| context | the variables in scope, each with its type |
| de Bruijn index | a bound variable written as a number: how many binders to walk out to find its own |
| definitional equality | equal by computing. The kernel tests it by itself, without a proof |
| elaborator | the part of Lean that turns what you write into complete terms |
| environment | everything that has been declared so far |
| eta | a function f and `fun x => f x` are the same |
| goal | a context and a type for which a term is wanted, printed `context ⊢ type` |
| hypothesis | a variable in the context that stands for a proof |
| implicit argument | one that you leave out and unification finds |
| impredicative | a statement about all statements, `∀ p : Prop, …`, is itself in `Prop` |
| index | an argument of an inductive type that may differ between constructors, as b in `a = b` |
| inductive type | a type given by a list of its constructors |
| K | the recursor of `Eq` computes on any proof of `a = a`, without looking at it |
| kernel | the part that checks finished declarations. Only this part has to be right |
| large elimination | making data, and not only another proof, out of a proof |
| level | the number, or expression with variables, after `Sort` or `Type` |
| major premise | the value that a recursor takes apart |
| metavariable, hole | a part of a term that is not known yet, printed `?m` |
| minor premise | one case of a recursor. There is one for each constructor |
| motive | what a recursor is to prove or make, as a function of the value it takes apart |
| normalization by evaluation | running a term as a program of the host language, and turning the result into a term again |
| parameter | an argument of an inductive type that is the same throughout, as `A` in `List A` |
| predicate | a function whose answers are statements, as in `(-> A Prop)`. In Scheme it is one that answers `#t` or `#f` |
| proof irrelevance | any two proofs of one statement are equal |
| proposition, statement | a term of type `Prop`. It may be false |
| propositional equality | the statement `a = b`, which needs a proof |
| recursor | the function that Lean makes for each inductive type, with which its values are taken apart |
| sort, universe | a type whose values are types: `Prop`, `Type`, `Type 1` and so on |
| stuck, neutral | what cannot be computed any further because a variable or a constant stands in front |
| tactic | a program that fills holes and leaves new ones |
| unfolding | putting the value of a definition in the place of its name |
| unification | finding values for holes so that two terms become equal |
| weak head normal form | computed until the outermost form is known, and no further |
