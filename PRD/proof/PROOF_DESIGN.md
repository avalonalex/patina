# How Lean 4 works, and a small prover in Scheme that works the same way

| | |
|---|---|
| Date | 2026-12-23 |
| Status | **Proposed.** There is a working prototype, [`PRD/study/proof/`](../study/proof/), and everything shown here runs on it. The library itself is not built yet |
| Plan | [`PRD/PROOF_PRD.md`](../PROOF_PRD.md): scope, stages, decisions for the owner, tracking issues |
| Written for | somebody who knows Scheme and how languages are implemented, has heard of Lean, and knows no type theory |
| Which Lean | the rules of Lean 4.38, a release candidate today. [What is different in 4.37.1](#which-lean), the current release, is said where it matters |

Two things in one document. It is a course in how Lean 4 works, from the first idea down to the kernel, and it is the
design of a library that works like that, small enough to be read in an afternoon. The second serves the first: each
chapter explains one part of Lean and then shows the same part in Scheme, in code that runs.

**In one page.**

| Question | Answer | Where |
|---|---|---|
| What is Lean? | A programming language whose types can say anything that mathematics can say. A program of such a type is a proof | [1](#1-a-proof-is-a-program) |
| Why should one trust it? | Finding a proof is hard, and anything may help. Checking it is easy, and one small program does it: the *kernel* | [2](#2-finding-is-hard-checking-is-easy), [9](#9-how-a-kernel-goes-wrong) |
| What does the kernel do? | It checks types, and for that it has to run programs that contain unknown values | [3](#3-terms)–[8](#8-quotients-and-axioms) |
| What does everything else do? | It fills in what you left out, runs tactics, turns recursion into something the kernel knows, and makes machine code | [10](#10-filling-in-what-you-left-out)–[14](#14-a-program-that-is-proved-right) |
| Can Scheme do that? | Yes. A kernel of 800 lines, 1,700 more for everything around it, and a course of 69 theorems from "p implies p" to "p or not p" by way of `reverse` and Cantor | [16](#16-the-ladder) |
| How sure are we? | The kernel refuses 14 complete proofs of `False`, each of which gets through if one guard is taken out. Of 33 mistakes planted in it the tests find all. Four Scheme systems agree on every answer, and two versions of Lean accept the same theorems | [20](#20-how-it-is-tested) |
| Is it fast enough? | A theorem takes a few milliseconds, loading the library a third of a second | [21](#21-how-fast-it-is) |
| Does it need changes to Patina? | No. It is a library in portable Scheme | [19](#19-what-it-asks-of-patina) |

**Ways to read.** *To learn how Lean works:* chapters 1 to 15 in order, with a REPL open. The first two and the ninth can
be read alone. *To judge the design:* this page, then chapters 16 to 21. *To build a stage:* the [plan](../PROOF_PRD.md#stages)
names the chapters that belong to it.

**Contents.** Lean, and the same in Scheme: [1. A proof is a program](#1-a-proof-is-a-program) · [2. Finding is hard,
checking is easy](#2-finding-is-hard-checking-is-easy) · [3. Terms](#3-terms) · [4. Universes](#4-universes) · [5.
Typing](#5-typing) · [6. Equal by computing](#6-equal-by-computing) · [7. Inductive types and
recursors](#7-inductive-types-and-recursors) · [8. Quotients and axioms](#8-quotients-and-axioms) · [9. How a kernel goes
wrong](#9-how-a-kernel-goes-wrong) · [10. Filling in what you left out](#10-filling-in-what-you-left-out) · [11.
Tactics](#11-tactics) · [12. Recursion](#12-recursion) · [13. Letting the machine search](#13-letting-the-machine-search) ·
[14. A program that is proved right](#14-a-program-that-is-proved-right) · [15. One argument, three
times](#15-one-argument-three-times). The library: [16. The ladder](#16-the-ladder) · [17. Decisions and their
reasons](#17-decisions-and-their-reasons) · [18. The library from outside](#18-the-library-from-outside) · [19. What it
asks of Patina](#19-what-it-asks-of-patina) · [20. How it is tested](#20-how-it-is-tested) · [21. How fast it
is](#21-how-fast-it-is). Appendices: [A. Lean and this library, side by
side](#a-lean-and-this-library-side-by-side) · [B. Often said, and not so](#b-often-said-and-not-so) · [C. What is known
about the theory](#c-what-is-known-about-the-theory) · [D. What is left out](#d-what-is-left-out) · [E. Where to read
on](#e-where-to-read-on) · [F. Words](#f-words)

### Running the examples

From the root of the repository:

```bash
cargo build --release
```

```bash
./target/release/patina -I PRD/study/proof/lib
```

Then `(import (patina proof))`, and type what you read. The Scheme blocks of one chapter belong together, in order. What
a program prints stands below it. The Lean blocks can be pasted into [live.lean-lang.org](https://live.lean-lang.org/).
None of this was typed from memory. A [script](../study/proof/check-document.py) runs every Scheme example on four Scheme
systems and compares the output with the text. The Lean examples were run in Lean 4.37.1 and 4.38.0-rc2, and what Lean
prints is quoted from there. An excerpt with a file's name above it stands word for word in that file.

### Which Lean

In 2026 the kernel of Lean was rebuilt after [eight bugs](#9-how-a-kernel-goes-wrong) had been found in it. The [plan for
that](https://github.com/leanprover/lean4/issues/14977) made its rules simpler, and most of it is in version 4.38, which
is due in January 2027. This document teaches those rules, because they are where Lean is going and because they are
easier. If your Lean is older, or a book tells you something else, look here:

| | Up to 4.37.1 | From 4.38 |
|---|---|---|
| Does the kernel look into the proof of a theorem? | as a last resort | never |
| Can a proof by "this order has no endless descent" (`Acc`) give data? | yes | no, only other proofs |
| Are there rules to compute with a recursor that gives only proofs? | yes | no |
| Where does `Quot r` live, for `A : Sort u`? | in `Sort u` | in `Sort (max 1 u)` |
| Does the kernel find every equality between universe levels? | no | yes |
| Who computes with big numbers in the kernel? | GMP, a library in C | a program in Lean that is proved right |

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
check a type. Nobody ever runs the program.

Here is `swap` in the library, and then in Lean:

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

Suppose `h` refutes "p or not p". The proof calls `h` with the claim "not p", which is a procedure. Whoever uses that
claim must hand it evidence for p, and at that moment the procedure calls `h` a second time, now with the claim "p". `h`
is a continuation, entered twice. This theorem is what "P or not P" becomes in continuation-passing style, and a
language with `call/cc` can prove the original: that is Timothy Griffin's
[discovery of 1990](https://doi.org/10.1145/96709.96714).

**What Scheme does not have.** Three things must be added before a language can be used this way, and most of this
document is about them.

1. *Types that mention values.* `(= (+ n 0) n)` is a type with the program `(+ n 0)` in it. To see whether a proof fits
   its statement the checker must run programs, and programs with unknown values in them ([chapter 6](#6-equal-by-computing)).
2. *Programs that always finish.* `(define (loop x) (loop x))` could be given the type "P implies Q" for any P and Q,
   so with free recursion everything would have a proof ([chapters 7](#7-inductive-types-and-recursors) and
   [12](#12-recursion)).
3. *One language for programs, types and statements*, and with it an answer to the question what the type of a type is
   ([chapters 3](#3-terms) and [4](#4-universes)).

> **Try it.** Prove `(-> p (-> p q) q)`: from p, and from "p implies q", follows q.

## 2. Finding is hard, checking is easy

To find the factors of 8051 takes some work. To check that they are 83 and 97 takes one multiplication, and it does not
matter who found them. Lean is built on that difference:

```text
             ┌────────── finds: may be large, clever and wrong ──────────┐    ┌── checks: small ──┐

  source ──▶ parser ──▶ Syntax ──▶ macros and elaborator ──▶ Expr ───────────▶ kernel ──▶ environment ──▶ .olean file
                                      ▲           │                                           │
                                      └─ tactics ◀┘                                           └──▶ compiler ──▶ C
```

| Stage | In Lean | In this library |
|---|---|---|
| Parser | reads text that users can extend with notation, and answers `Syntax` | Scheme's reader; statements are S-expressions |
| Elaborator | turns `Syntax` into `Expr`, a small explicit language. It fills in everything you left out, expands macros as it goes, and runs tactics | [`elab.scm`](../study/proof/lib/patina/proof/elab.scm), [`tactic.scm`](../study/proof/lib/patina/proof/tactic.scm), [`front.scm`](../study/proof/lib/patina/proof/front.scm) |
| Kernel | checks an `Expr` from the ground up and adds it to the environment. It guesses nothing and fills in nothing | [`kernel.scm`](../study/proof/lib/patina/proof/kernel.scm) |
| Compiler | makes C or LLVM code from definitions; proofs and types are dropped | [`extract.scm`](../study/proof/lib/patina/proof/extract.scm), which makes Scheme |

Only the kernel has to be right for a theorem to be true. Everything to its left may contain any number of mistakes: a
mistake there makes a term that the kernel refuses, or a proof that is not found.

This can be tried. Here is a tactic that lies. It closes any goal by claiming that `True.intro`, the proof of `True`, is
a proof of it:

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

A programmer has met this shape before. A Java compiler may be as buggy as it likes, because the virtual machine
verifies the bytecode it is given. Patina keeps `unsafe` code in four crates, so that there are only four places to look
for a memory error. In proof assistants the rule is called the *de Bruijn criterion*. It is also why proofs may be
written by search programs and language models: the kernel does not ask where a term came from.

**What a small kernel does not promise.** Four things can still go wrong, and [chapter 9](#9-how-a-kernel-goes-wrong)
returns to them.

- You may have proved something other than what you meant. The kernel checks the statement you wrote.
- The proof may rest on an assumption. Lean's `#print axioms` lists them ([chapter 8](#8-quotients-and-axioms)).
- The kernel itself may have a bug. In July and August 2026 eight were found in Lean's, each good for a proof of `False`.
- The program around the kernel may tamper with it. A Lean file can run arbitrary code while it is being checked, and so
  can a Scheme program.

> **Try it.** Change `trust_me` to claim `Nat.zero` instead of `True.intro`. Which theorems can it still "prove"?

## 3. Terms

Everything the kernel sees is a *term*. Numbers, programs, types, statements and proofs are all terms of one language,
and there are eight kinds:

| Kind | Written here | Lean's `Expr` | |
|---|---|---|---|
| Bound variable | `x`, inside `(fun (x) …)` | `bvar` | a number, see below |
| Free variable | | `fvar` | a variable whose binder has been opened |
| Sort | `Prop`, `Type`, `(Sort u)` | `sort` | the type of a type, [chapter 4](#4-universes) |
| Constant | `Nat.add` | `const` | a name in the environment |
| Application | `(f a)` | `app` | one argument at a time: `(f a b)` is `((f a) b)` |
| Function | `(fun ((x : A)) b)` | `lam` | |
| Function type | `(forall ((x : A)) B)` | `forallE` | `(-> A B)` when B does not mention x |
| Local definition | `(let ((x : A v)) b)` | `letE` | |

Lean has four more. `lit` is a number or a string in one piece, where we pile up `Nat.succ`. `proj` takes a field out of
a structure. `mdata` is a note the kernel skips. `mvar` is a hole; only the elaborator uses it, and the kernel refuses a
term with one in it.

There is no kind for "implies" and none for "for every". Both are the function type, as the table in
[chapter 1](#1-a-proof-is-a-program) suggests: a proof of "for every n, P(n)" is a procedure whose result type depends on
its argument.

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
three terms.

**What a variable is.** Patina answers the question which binder an identifier belongs to with scope sets, while it
expands macros. Lean's front end answers it too, in its own way ([chapter 10](#10-filling-in-what-you-left-out)). By the
time a term reaches the kernel the question is settled, and names have no meaning any more. A bound variable is a
number: how many binders to walk out through to reach its own. A compiler writer knows it as a lexical address; here it
is called a *de Bruijn index*.

| With names | With numbers |
|---|---|
| `(fun (x) x)` | `(fun 0)` |
| `(fun (x y) x)` | `(fun (fun 1))` |
| `(fun (x) (x (fun (y) x)))` | `(fun (0 (fun 1)))`: the same x is 0 in one place and 1 in the other |

Two terms that differ only in the names of their variables are now the same term, and a substitution cannot capture
anything. Binders keep their names for printing only.

Numbers have a cost: when a term moves under a binder, its loose indices would have to be shifted. The kernel avoids
that with a second kind of variable. To work under a binder it replaces the index by a fresh *free variable*, an object
with an identity and a type of its own. When it comes back out, it turns the variable into an index again. So nearly
all code sees terms without loose indices, and nothing is ever shifted. This mixture is called *locally nameless*, and
Lean uses it as well.

```scheme kernel.scm
(define (instantiate* t vals)
  (if (null? vals)
      t
      (let ((n (length vals)))
        (let walk ((t t) (depth 0))
          (cond ((<= (term-range t) depth) t)
                ((bvar? t)
                 (let ((i (- (bvar-index t) depth)))
                   (if (< i n) (list-ref vals i) (mk-bvar (- (bvar-index t) n)))))
                (else (map-parts t depth walk)))))))
```

**What a node remembers.** The first test of `walk` deserves a look. Each term stores its *range*: one more than the
largest index that points outside of it, so 0 means there is none. A walk that meets a part without loose indices leaves
it alone, and the part is shared, not copied. For small terms this hardly matters; it saves 4 to 16% of the time on our
corpora. But without it a large closed term is copied once for every binder around it, and six binders around the number
1500 already double the time. A second field says whether a free variable or a universe parameter occurs in the term.

```scheme
(import (patina proof kernel))
(define body (mk-app (mk-bvar 0) (mk-const 'Nat.zero '())))
(define f (mk-lam 'g (mk-pi '_ (mk-const 'Nat '()) (mk-const 'Nat '()) 'explicit) body 'explicit))
(list (term-range body) (term-range f))
```
```text
(1 0)
```

Lean packs the same facts into 64 bits beside each node: a hash, the range, an estimate of the depth and four flags. The
range gets 20 of the bits, and in 2025 that was a way to prove `False`: for a term with more loose variables than fit,
the overflow was read as "none" ([lean4#8554](https://github.com/leanprover/lean4/issues/8554)). It came to light when
the Lean4Lean project, a checker for Lean written in Lean, tried to prove that the field is right. Scheme's integers do
not overflow.

> **Try it.** Write `(fun (f x) (f (f x)))` with numbers. Then instantiate the body of the outer `fun` by hand.

## 4. Universes

`3` has the type `Nat`, and `Nat` has the type `Type`. What is the type of `Type`? The tempting answer is `Type`, and it
is wrong: a language in which `Type : Type` can express a relative of Russell's set of all sets that do not contain
themselves, and from it a proof of `False`. Jean-Yves Girard found the first such proof in 1972. A shorter one, by Tonny
Hurkens, stands in our test corpus, and the kernel accepts it as soon as this one rule is switched off
([chapter 9](#9-how-a-kernel-goes-wrong)).

So types come in levels, without end:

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
`(Sort (+ u 1))`.

**Where does a function type live?** In the larger of its two levels, with one exception: if the *result* is a statement,
the whole is a statement, however large the argument.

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
Statements can afford it because of a restriction that [chapter 7](#7-inductive-types-and-recursors) explains: nothing
but a proof may be made from a proof.

A level is not a set that contains the lower levels: `Nat` is in `Type` and not in `(Type 1)`. Lean says that its
universes are not *cumulative*. In Rocq they are.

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

This gives the kernel a small puzzle of its own. Are `max u (imax u v)` and `max u v` the same level? They are if they
agree for *every* value of u and v. The library decides it by trying, for each parameter, the two cases "it is zero" and
"it is not". Once that is known no `imax` is left, and what remains can be compared directly:

```scheme kernel.scm
(define (level<=? a b)
  (or (level-same? a b)
      (let split ((ps (level-parameters a (level-parameters b '()))) (zeros '()))
        (if (null? ps)
            (normal<=? (level-normal a zeros) (level-normal b zeros))
            (and (split (cdr ps) (cons (car ps) zeros))
                 (split (cdr ps) zeros))))))
```

The time doubles with each parameter, and declarations have one or two. Until 4.37 Lean used a faster test that said no
to some true equations; 4.38 adds a complete one.

> **Try it.** What is the type of `(-> (-> Nat Prop) Prop)`? And of `(forall ((A : Type)) (-> (-> A Prop) A))`?

## 5. Typing

The centre of the kernel is one procedure, `infer`, with one clause for each kind of term. It takes a term and answers
its type. Here are the clauses for functions and function types:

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
type `(forall ((x : A)) B)`. There is no table of variables to pass along, because a free variable carries its type. Lean
keeps a *local context* for this, a map from variables to types.

The clause that matters most is the one for application. If `f` has the type `(forall ((x : A)) B)` and `a` has the type
A, then `(f a)` has the type B *with `a` in place of x*. So the type of a result can depend on the value of an argument,
and a theorem that begins with "for every" is used by calling it:

```scheme
(theorem (add_zero (n : Nat)) (= (+ n 0) n) Eq.refl)
(check add_zero)
(check (add_zero 5))
```
```text
add_zero : (forall ((n : Nat)) (= (+ n 0) n))
(add_zero 5) : (= (+ 5 0) 5)
```

And if `a` does not have the type A? This is the one place where a proof can be *wrong*:

```scheme kernel.scm
(define (check env t type)
  (let ((found (infer env t #t)))
    (if (not (def-eq? env found type))
        (refuse "type mismatch:" t "has type" found "but is expected to have type" type))))
```

Everything the kernel knows about right and wrong passes through these four lines. They ask whether two types are equal,
and the next chapter is about what "equal" means here.

**Two modes.** `check?` says whether the term is still on trial. A term from outside is checked in every part. Terms the
kernel meets while it compares and computes have been through that already, and then `infer` skips to the answer. Lean
does the same and calls it `infer_only`. The danger is a path by which an unchecked term gets into the quick mode, and
several real bugs have been exactly that.

**Adding a declaration.** The environment is a table of declarations that only grows. Before a theorem goes in, the
kernel wants to know, in this order: Is the name free? Is no universe parameter listed twice? Do all variables and
universe parameters belong to something? Is the type a type? Is it a *statement*, that is, does it live in `Prop`? Does
the proof have that type? A definition is the same without the fifth question; an axiom stops after the fourth.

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

Lean words the first one "type of theorem `five` is not a proposition".

> **Try it.** Read the rest of `infer` in [`kernel.scm`](../study/proof/lib/patina/proof/kernel.scm); it is 60 lines.
> Why does the clause for `let` substitute the value before it goes on, where the clause for `fun` makes a variable?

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
`(+ 0 n)` would have to know whether n is zero, so it is stuck. If addition recurred on its first argument, the two would
change places. This experiment is the best way into the subject, because it separates three things that ordinary
language calls equal:

| | Means | Who decides | Example |
|---|---|---|---|
| The same term | the same tree, up to the names of variables | a walk over both | `(+ n 0)` and `(+ n 0)` |
| Equal by computing (*definitionally* equal) | the same after running both | the kernel, on its own | `(+ n 0)` and `n` |
| Equal by proof (*propositionally* equal) | there is a proof of `(= a b)` | you | `(+ 0 n)` and `n` |

The middle one is what `check` asks about. It is why a kernel must contain an evaluator, and why the way a definition is
written matters for what is easy to prove. Once `(= (+ 0 n) n)` is proved, by induction, the two sides are still not
equal by computing. To swap one for the other in a statement you need a tool that uses the proof, and that tool is `rw`
([chapter 11](#11-tactics)).

**The rules.** A step of computing replaces the left form by the right one. Lean names most of them by Greek letters:

| Name | Rule | Needed by, in [the ladder](#16-the-ladder) |
|---|---|---|
| beta | `((fun (x) b) a)` → b with a for x | everything |
| delta | the name of a definition → its value | everything that uses a definition |
| iota | `(Nat.rec z s (Nat.succ n))` → `(s n (Nat.rec z s n))`, and so on for each inductive type | 34 declarations, among them `two_add_two` and `Nat.zero_add` |
| zeta | `(let ((x v)) b)` → b with v for x | |
| quotient | `(Quot.lift f h (Quot.mk r a))` → `(f a)` | `funext` |
| K | `(Eq.rec m h)` → m, for any `h` that proves `a = a` | `cast_eq` |

Four more are not steps, but things the comparison knows about terms that no longer compute:

| Rule | Says | Needed by |
|---|---|---|
| Congruence | `(f a)` equals `(g b)` if f equals g and a equals b | everything |
| Eta | f equals `(fun (x) (f x))` | `funext` |
| Proof irrelevance | two proofs of one statement are equal | `proof_irrel`, `Classical.choose_congr` |
| Level laws | `Sort u` equals `Sort v` if u and v are equal for every value of their parameters | none here; about a quarter of Lean's own prelude |

The right column is an experiment and not a guess: the test runner checks the whole ladder on a kernel without the rule
and lists what is refused. A rule that is missing costs theorems. It never makes a false one.

Lean has three rules that this kernel leaves out: a pair p equals `(mk p.1 p.2)` (eta for structures), any two values of
a type with a single value are equal (`Unit`), and arithmetic on numerals is done by a library for big integers.

**How to compare without computing too much.** Running both sides to the end and comparing the results would be correct,
and hopeless. `(= (* 1000 1000) (* 1000 1000))` is true at a glance, and a million steps by the direct route. So the
kernel computes only as far as it must:

1. *Look first.* The same object, or two functions, or two sorts: decide by the parts.
2. *Is it a proof?* Then only the statements are compared. A proof is never run.
3. *Compute the head.* Do every step except delta, until the outermost form is known: *weak head normal form*. Look
   again.
4. *Unfold one definition*, on one side, and go back to 3. Which side? Each definition has a *height*, one more than the
   highest definition it uses. The higher one goes first, since it was probably defined with the help of the other. If
   both sides have the *same* definition in front, compare the arguments first, and unfold only if they differ.
5. *Nothing computes any more*: compare head and arguments, then try eta. Otherwise the answer is no.

That is Lean's order, from its `is_def_eq`, without the shortcuts. Step 4 is called *lazy delta reduction*:

```scheme kernel.scm
(define (lazy-delta env a b)
  (let ((ha (delta-height env a)) (hb (delta-height env b)))
    (cond ((and (not ha) (not hb)) (stuck-eq? env a b))
          ((or (not hb) (and ha (> ha hb))) (def-eq-again env (unfold env a) b))
          ((or (not ha) (< ha hb)) (def-eq-again env a (unfold env b)))
          ((and (app? a) (app? b) (same-spine? env a b)) #t)
          (else (def-eq-again env (unfold env a) (unfold env b))))))
```

Heights only choose the order. A wrong height makes the kernel slow, never wrong.

*The trap in step 4.* Compare `(* 8 16)` with `(* 16 8)`. Both have the same definition in front, so the arguments are
compared; they differ, but one finds that out only at the bottom. Then both sides are unfolded, and the same thing
happens again one level down. Each round contains two of the next, so the time doubles with every step: 0.5 seconds for
8 and 16, 1.2 for 9 and 18. Yet only a few dozen *different* pairs are ever compared. Lean's kernel keeps a table of the
pairs that failed and asks about none of them twice. Ours has no such table yet
([chapter 17](#17-decisions-and-their-reasons)).

**A yes is safe, a no may be a mistake.** Each yes rests on a chain of legal steps. A no means that this procedure did
not find one. Up to version 4.37 Lean's rules were such that no program could always decide the question. For the
simpler rules of 4.38 nobody has settled it. And Lean's test is not even transitive: a may equal b, and b equal c, while
a against c is answered no. The [reference manual](https://lean-lang.org/doc/reference/latest/The-Type-System/) says so.
This costs convenience and not correctness, as long as nothing in the kernel ever concludes something from a no, or from
two yeses combined. Lean's kernel once did the second, by remembering equal terms in classes. In August 2026 that became
a proof of `False` ([lean4#14806](https://github.com/leanprover/lean4/pull/14806)).

**Nor must it come to an end.** There is a proof, true and complete, whose computation goes round in a circle for ever
([Abel and Coquand](https://arxiv.org/abs/1911.08174)). It is in our corpus of things to accept, and it is accepted at
once, because of step 2: whoever compares two proofs looks at the statements and never runs them.

> **Try it.** Prove `(= (* 1000 1000) (* 1000 1000))` by `Eq.refl`, then `(= (* 10 10) 100)`, then
> `(= (* 30 30) 900)`. Which step of the list answers the first? What does the time of the last two tell you?

## 7. Inductive types and recursors

Where do `Nat`, `And` and `List` come from? They are declared, all by the same mechanism. You say how the values of a
type are built, and you get one operation that takes them apart. For numbers it is a procedure every Schemer has
written:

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
Nat.rec : (forall ((motive : (-> Nat (Sort u)))) (-> (motive 0) (forall ((x : Nat)) (-> (motive x) (motive (Nat.succ x)))) (forall ((t : Nat)) (motive t))))
```

```lean
#check @Nat.rec
```
```text
@Nat.rec : {motive : Nat → Sort u_1} →
  motive Nat.zero → ((n : Nat) → motive n → motive n.succ) → (t : Nat) → motive t
```

Read it from left to right. The *motive* is a function from a number to a type; it says what is to be made for each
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

`ih` is the usual name for the step's second argument, the *induction hypothesis*. `congrArg` turns a proof of
`(= a b)` into one of `(= (f a) (f b))`.

**What a declaration makes.**

```scheme
(inductive Tree Type
  (Tree.leaf Tree)
  (Tree.node (-> Tree Nat Tree Tree)))
(check Tree.rec)
```
```text
Tree.rec : (forall ((motive : (-> Tree (Sort u)))) (-> (motive Tree.leaf) (forall ((x : Tree) (x1 : Nat) (x2 : Tree)) (-> (motive x) (motive x2) (motive (Tree.node x x1 x2)))) (forall ((t : Tree)) (motive t))))
```

The kernel makes four constants out of this: the type, its two constructors and the recursor, with one rule of
computing for each constructor. A recursor always takes its arguments in this order: the parameters of the type; the
motive; one case for each constructor, which gets the constructor's fields and an induction hypothesis for every field
that is a tree itself; the indices (see below); and last the value to take apart. In Lean's sources the cases are called
*minor premises* and the last argument the *major premise*.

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
"From a contradiction everything follows" is not an axiom either.

**And so is equality.**

```scheme prelude.scm
(inductive (Eq (implicit A : (Sort u)) (a : A)) (-> A Prop)
  (Eq.refl (Eq a a)))
```

There is one constructor, and it says that a thing equals itself. (That `(= (+ 2 2) 4)` has a proof is due to
[chapter 6](#6-equal-by-computing): to the kernel, it is the same statement as `(= 4 4)`.) `A` and `a` are *parameters*,
fixed throughout the declaration. The argument that is left in `(-> A Prop)` is an *index*, which every constructor
chooses for itself. So `(Eq a)` is a family of statements, one for each thing that a might be equal to, and only the
member `(Eq a a)` has a proof.

Its recursor says: to show something about x, given that a equals x, it is enough to show it about a. In other words,
*equals may be replaced by equals*. The motive says where. A Schemer's notation for a statement with a gap in it is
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

The kernel does not know that equality is symmetric, or transitive, or that functions respect it. All this is proved, in
Lean as here, from one recursor. The tactic `rw` is a program that finds the motive for you.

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
2. *A type may not take itself as an argument.* A constructor may take a function that returns trees, but not one that
   is given a tree. In Scheme, a record that holds a procedure which takes such a record is an everyday thing, and one
   way to loop without naming anything. The rule is called *strict positivity*.
3. *A constructor makes its own type*, with the type's own parameters.

**Nothing but a proof may be made from a proof.** The fourth rule limits the recursor. All proofs of a statement count as
equal (proof irrelevance, [chapter 6](#6-equal-by-computing)), so nothing may depend on which one it was given. Take
`(or True True)`: it has a proof by the left side and one by the right. A function that answered 0 for the first and 1
for the second would make 0 equal to 1. So the motive of `Or.rec` must lead to a statement, never to data. The same
holds for `Exists`: a proof that there is a number with some property may be used to prove other things, but the number
cannot be taken out.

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
*value* x from one type to an equal one, by the recursor of `Eq`. The exact rule, and why it is what it is, stands in
the comment above `large-elimination?` in [`kernel.scm`](../study/proof/lib/patina/proof/kernel.scm). It is the rule of
Lean 4.38. Up to 4.37 a few more were let through. The one that matters is `Acc`, on which recursion without a structure
used to rest ([chapter 12](#12-recursion)).

**Left out here.** Lean also takes *mutual* types, which refer to each other, and *nested* ones such as
`node : List Tree → Tree`. Its kernel turns a nested type into a mutual one by making a private copy of `List`, and in
that translation sat the best known bug of 2026. *Structures* are inductive types with one constructor, for which Lean
adds fast access to the fields. Our kernel has none of these; no theorem of the ladder misses them.

> **Try it.** Write down the type of `List.rec`, then compare with `(check List.rec)`. Then declare the even numbers as a
> family of statements, and prove that 4 is even:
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
Quot.lift : (forall ((implicit A : (Sort u)) (implicit r : (-> A A Prop)) (implicit B : (Sort v)) (f : (-> A B))) (-> (forall ((a b : A)) (-> (r a b) (= (f a) (f b)))) (Quot r) B))
Quot.sound : (forall ((implicit A : (Sort u)) (implicit r : (-> A A Prop)) (implicit a b : A)) (-> (r a b) (= (Quot.mk r a) (Quot.mk r b))))
```

`Quot.mk` wraps a value. `Quot.lift` is the way out: it applies f to what is inside, and demands a proof that f gives
equal results for related values. `Quot.sound` says that related values are equal once they are wrapped. The kernel
knows `Quot`, `Quot.mk`, `Quot.lift` and `Quot.ind`, which proves things about every wrapped value, and one rule of
computing: `(Quot.lift f h (Quot.mk r a))` is `(f a)`. `Quot.sound` is an axiom.

This is good for more than fractions. Call two functions related when they agree on every argument. In the quotient they
are equal. "Apply it to x" respects the relation, so the equality can be carried out again:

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

Choice is the bold one. It makes a value out of a proof, which the last chapter forbade, and so there is no program
behind it: a definition that uses it cannot be run.

"Every statement is true or false" is not on the list, because the three together prove it. The argument is Radu
Diaconescu's (1975). For a statement p, let U be the predicate "x is True, or p", and V "x is False, or p". Each holds of
something, so choice picks a u for U and a v for V. If p holds, U and V are the same predicate, and then u and v are the
same thing, since choice is a function. So if u and v differ, p fails; and if they do not differ, one of them was picked
because of p. The ladder has this proof, step by step.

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

`sorry` stands for a proof you have not written yet. In Lean and here it is an axiom that proves anything, so it shows up
in the report. This is the first thing to run on a proof that somebody else wrote. It is a *report*: it lists what the
environment says and checks nothing.

> **Try it.** State `propext` as an axiom and use it to prove `(= (and p q) (and q p))` for statements p and q.

## 9. How a kernel goes wrong

A kernel is worthless once it accepts a proof of `False`, because from `False` everything follows. This chapter shows
how that happens and what this library does about it.

**One guard removed.** The second rule of [chapter 7](#7-inductive-types-and-recursors) refuses a type that takes itself
as an argument. Suppose it did not. Then this would pass:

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

**A gallery.** Each guard of the kernel has such a story:

| The guard | What gets in without it |
|---|---|
| `Type` is not in `Type` | Hurkens' short form of Girard's paradox |
| A function into data lives at the larger of its two levels | the same term again, in what is known as System U⁻ |
| A field is no larger than its type | Russell's set of all sets that do not contain themselves |
| The type does not stand left of an arrow | the one above, which is Curry's paradox. Two arrows deep it is no better: Coquand and Paulin, 1988 |
| No data out of a proof | which side of an "or" was proved; the witness of an "exists" |
| Only proofs are irrelevant | `True` and `False` have the same type, so they would be equal |
| The type is not in its own index | a liar: a statement that says of itself that it fails |
| A constructor keeps the type's parameters | a proof of p that claims to be a proof of `False` |
| A constructor makes its own type | a constructor of `False` |
| Universe parameters are declared | a parameter that means whatever is around it |
| A name is declared once | P is true when it is proved, and false when it is used |
| `Eq` is the real equality when quotients are added | a quotient that forgets to keep its promise |

Every row is a test. [`corpus-paradox.scm`](../study/proof/tests/corpus-paradox.scm) has the full proof of `False` for
each, and the test runner tries it twice: on the kernel, which must refuse it, and on a copy of the kernel with that one
guard taken out, which must accept it. Without the second half one would not know that the test tests anything.

**What happened to Lean.** In July and August 2026 eight ways were found to make Lean's kernel accept `False`. Two were
reported from outside. The other six came out of a hunt in which language models attacked the kernel on purpose. Most
needed a program that hands the kernel a declaration which cannot even be written in Lean's own syntax, and all were
repaired. The lessons are the best guide to writing a kernel that we know of:

| Bug | What was wrong | What we take from it |
|---|---|---|
| [#14484](https://github.com/leanprover/lean4/issues/14484) | the value of one kind of declaration was not searched for free variables | one check at the door, for every kind |
| [#14576](https://github.com/leanprover/lean4/issues/14576) | arguments of nested types were dropped before anybody checked them. It was found in a 300-line "proof" of the Collatz conjecture | check what you were given before you rewrite it. No nested types |
| [#14613](https://github.com/leanprover/lean4/pull/14613) | `Sort (imax 1 0)` was not recognised as `Prop` | compare levels by their value |
| [#14616](https://github.com/leanprover/lean4/pull/14616) | a user could take a name that the kernel uses for itself | the kernel makes one name, `T.rec`, and checks that it is free |
| [#14806](https://github.com/leanprover/lean4/pull/14806) | equal terms were remembered in classes | remember only what was asked and answered |
| [#14807](https://github.com/leanprover/lean4/pull/14807) | "is this a statement?" said no to something that was not a type at all | yes, no and nonsense are three answers |
| [#14833](https://github.com/leanprover/lean4/pull/14833) | Linux builds used an old library for big integers, which computes wrongly in a corner case | no built-in arithmetic |
| [#14838](https://github.com/leanprover/lean4/pull/14838) | a reference count overflowed after 18 GB | the runtime is trusted too. Check on a second one |

A kernel that leaves out nested types, built-in arithmetic, fields of fixed width and caches cannot have most of these.
Of the seventeen bugs in Lean 4's history that led to `False`, we count five in rules that this kernel has: one about
levels, three about data out of a proof, and one about a type in its own index.

**One of our own.** The first version of this kernel could be fooled with nothing but `set-car!`. A term such as
`(@ AllEqual 0)` holds a list, here of the one universe level 0, and the kernel kept the list it was handed. So a program
could prove that any two proofs of one statement are equal, which is true; then change the 0 in its own copy of the list
to 1; and now the checked theorem said that any two *numbers* are equal. No rule was wrong. In Lean a term cannot be
changed once it is made. In Scheme whoever holds a pair can change it. The kernel now copies every list on its way in and
on its way out, and [`door.scm`](../study/proof/tests/door.scm) keeps five such attempts. We found the hole by attacking
the kernel on purpose, after all the tests above had passed.

**It must also answer.** Sixty `let` lines, each of which uses the one before it twice, describe a term with 2⁶⁰ parts. A
kernel that sets out to look at all of them is not wrong, but it will never say so. Ours counts its steps and gives up
after five million, which takes a few seconds. Giving up is an error like the others, and says nothing about the truth.
Lean's kernel has such a limit too: the message is `(kernel) deterministic timeout`.

**What you wrote.** A kernel can be right about the wrong statement. An early version of our front end read
`(forall ((p : Prop)) True False)` as "for every p, `True`", dropped the second body without a word, and proved it. So
every reader now refuses a form with a part too many. And no two different statements are printed alike:
[`written.scm`](../study/proof/tests/written.scm) has 40 such cases.

**How the guards are kept.** Besides the gallery there are a corpus of 133 declarations that must be accepted and one of
78 that must be refused, and everything runs on Patina's two backends, on chibi and on Gauche. But who tests the tests?
A script plants mistakes in the kernel, one at a time, and some test has to notice each. This is worth more than it
sounds. The first version of our corpora had been written with care, and it missed ten of the first nineteen mistakes
that were planted, several of which let `False` through. Now there are 33, and none is missed.

**The program around the kernel.** The kernel hands out records, and `define-record-type` hides their constructor by
scope. That is a convenience and no wall. In Patina a program can reach into any record. And `(set! error list)` in a
program changes `error` for the kernel as well, whose refusals then go unheard. R7RS calls such an assignment an error,
but Patina, chibi and Gauche all carry it out. [`forge.scm`](../study/proof/tests/forge.scm) does both. It turns a proved
theorem `True` into a "proved" `False`, and from then on `1 = 2` has a proof that rests on no axioms. Lean is no
different. A Lean file can run any code while it is being checked, and the [reference
manual](https://lean-lang.org/doc/reference/latest/ValidatingProofs/) shows one that adds a false theorem with a
spotless report.

The answer is the same for both: do not believe the process in which the proof was made. Write the declarations to a
file, and check the file in a new one. The test runner does this with what `forge.scm` leaves behind, and the forgery is
found at once.

```scheme
(import (patina proof file) (patina proof kernel))
(theorem (zero_add (n : Nat)) (= (+ 0 n) n)
  (by (induction n (zero (rfl)) ((succ k ih) (rw Nat.add ih)))))
(define file (open-output-string))
(write-declarations (proof-environment) file)
(define checked-again (check-declarations (open-input-string (get-output-string file))))
(declaration-kind (environment-ref checked-again 'zero_add))
```
```text
theorem
```

| Step | What you know then | In Lean | Here |
|---|---|---|---|
| 1 | the front end and the kernel had no objection | no error in the editor | the command returned |
| 2 | what the proof rests on | `#print axioms` | `(print axioms …)` |
| 3 | a fresh process agrees | `lake check` | `check-declarations`, in a new process |
| 4 | other kernels agree | `lake check --paranoid`, with up to four more | open: exchange files with Lean ([stage I1](../PROOF_PRD.md#stages)) |
| — | the statement says what you meant | only you can tell | only you can tell |

**What this library promises.** No mistake outside `kernel.scm` can turn into a false theorem, wherever it is: in a
tactic, in the elaborator, or in the head of the author. It does not promise that the kernel has no mistakes, that
Patina has none, or that a hostile program in the same process can be held off.

> **Try it.** Take the test out of `kernel.scm` that refuses a second declaration of a name, and prove `False`. (Row
> eleven of the gallery has the idea.)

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
(fun ((a Nat) (b Nat) (c Nat) (h ((@ Eq 1) Nat a b)) (k ((@ Eq 1) Nat b c))) ((@ Eq.trans 1) Nat a b c h k))
```

`Eq.trans` has a universe level and six arguments: a type, three values and two proofs. You wrote the proofs. The rest
was found by the *elaborator*, the part between what you write and what the kernel reads. Such arguments are marked in
the type of the constant, in Lean by braces, `{a b c : α}`, and here by the word `implicit`. The levels are never marked,
because nobody writes them.

**Holes.** The elaborator puts a *hole* in every place that was left empty. Lean calls them metavariables and prints
them like `?m.9`. Then it compares what is wanted with what is there, and fills a hole whenever that makes the two equal.
This is *unification*. You know its little sister: when `syntax-rules` matches a pattern against a form, only the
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
   *transparency*: `rfl` tries hard, `simp` looks only through definitions that are marked for it.
2. *A hole can stand for a function.* What is `?f`, if `(?f n)` should be `(= (+ 0 n) n)`? If n is a variable that `?f`
   could not mention in any other way, there is one answer: `(fun (n) (= (+ 0 n) n))`. This easy case, a hole applied to
   different variables, is known as a *pattern* and goes back to Dale Miller. Motives are found like this. For `(?f 0)`
   there are many answers, and the general problem cannot be decided. Lean then guesses, or gives up.
3. *A hole has a place.* If it was made inside `(fun (x) …)`, its value may mention x, and otherwise not. So each hole
   keeps a list of what may occur in it, and filling it checks this.

None of this has to be right. If a hole is filled badly, the term is wrong, and the kernel says so.

**In which order?** From the outside in: the elaborator knows which type is wanted and passes it down. `Eq.refl` alone
does not say what is equal to itself; where a proof of `(= (+ 2 2) 4)` is wanted, it does. What cannot be decided yet is
put off until more is known. `by` blocks come last, when the statement they have to prove is as complete as it will get.

One more thing happens at this point in Lean, and not here. `+` is not one function. It stands for whatever addition the
type at hand has, and the elaborator looks that up in a table of *instances*, as Haskell does for type classes. In
`2 + 2 = 4` four such searches are hidden. In this library `+` is short for `Nat.add`.

**Two answers to the old problem of names.** Lean has macros, and so it needs hygiene. In a Lean quotation, every
identifier that the *macro* writes gets a number attached to its name, a fresh one for each expansion. The `x` in
`` `(fun x => $e) `` becomes something like `x._hyg.7` and can never capture a user's `x`. Schemers know this as explicit
renaming; in Lean the renaming is written for you. Patina, like Racket, uses sets of scopes instead
([MACRO_SYSTEM.md](../../docs/MACRO_SYSTEM.md)), which can also handle macros that are local to an expression. Lean has
none of those, and its designers [say](https://arxiv.org/abs/2001.10490) that this is why they get away with less. Either
way the matter is closed before the kernel: there, variables are numbers.

In this library a statement is quoted. `(theorem …)` is a `syntax-rules` macro that hands over its text as a list, so
the names in it are the proof language's own and have nothing to do with Scheme's bindings.

**How holes are kept.** Lean stores them in immutable tables, so that going back to an earlier state means using the
earlier table. Here a hole is a free variable with a slot, and a list of all slots that were filled, the *trail*, says
what to empty again. Prolog systems do it like that.

> **Try it.** `(unify '?a '(f ?a) '())` succeeds. Why is that a mistake, and which test is missing? Then ask for
> `(check (Eq.symm Eq.refl))` and find out which hole nothing can fill.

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
  := (fun ((n : Nat)) (Nat.rec (fun ((t : Nat)) (= (+ 0 t) t)) Eq.refl (fun ((k : Nat) (ih : (= (+ 0 k) k))) (Eq.mpr (congrArg (fun ((x : Nat)) (= x (Nat.succ k))) (Nat.add.eq_2 0 k)) (Eq.mpr (congrArg (fun ((x : Nat)) (= (Nat.succ x) (Nat.succ k))) ih) Eq.refl))) n))
```

Above `⊢` stands what is known, after it what is wanted. `induction` made one goal for each constructor. `rewrite` with
the name of a definition uses one of its equations, here `(= (+ n (succ k)) (succ (+ n k)))`. After `(rewrite ih)` both
sides are the same.

The term at the end is all that the kernel sees. No trace of the script is left in it, but each step can be recognised:

| Tactic | What it puts into the hole |
|---|---|
| `(intro h)` | `(fun (h) ?new)` |
| `(exact e)` | e |
| `(apply f)` | `(f ?1 ?2 …)`, with as many holes as it takes; those that unification cannot fill become goals |
| `(constructor)`, `(left)`, `(right)`, `(exists w)` | a constructor, applied to new holes |
| `(cases h)`, `(induction n)` | the recursor, with one hole for each constructor. The motive is the goal with h, or n, taken out |
| `(rfl)` | `Eq.refl` |
| `(rewrite h)` | `(Eq.mpr (congrArg (fun (x) …) h) ?new)` |

`rewrite` deserves a second look. For `h : (= a b)` it searches the goal for a, puts a variable in its place, and has
the function `(fun (x) …)`: the goal with a gap, the motive of [chapter 7](#7-inductive-types-and-recursors). `congrArg`
turns h into a proof that the goal with a *equals* the goal with b, as statements, and `Eq.mpr` crosses that bridge from
the new goal to the old. `rw` is the same, followed by an attempt at `rfl`.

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
same hole. `(apply h)` solves the first goal with `(= (f (f a)) (f a))`, which fills the hole with `(f a)`, and the second
goal now says `(= (f a) a)`. Nobody passed on a message. (Lean calls the hole `?b` and lists it as a third goal, which
disappears together with the first.)

**Going back.** `(first t1 t2 …)` tries tactics until one works, and `try` and `repeat` are built on the same idea: if a
tactic fails, everything it did is undone.

**Writing one.** In Lean a tactic is a Lean program, and this is one of its great strengths. Here a tactic is a Scheme
procedure. This one proves statements of plain logic by trying everything that could help, down to a given depth:

```scheme tauto.scm
;; Try `tactic` on each hypothesis until it works.
(define-tactic (some_hypothesis tactic)
  (let ((hypotheses (map cdr (goal-context (car (current-goals))))))
    (run-tactic (cons 'first (map (lambda (h) (list tactic h)) hypotheses)))))

(define-tactic (tauto n)
  (if (= n 0) (error "tauto: too deep"))
  (let ((rest `(all_goals (tauto ,(- n 1)))))
    (run-tactic
     `(first (assumption)
             (contradiction)
             (begin (intro h) (repeat (intro h)) ,rest)
             (begin (some_hypothesis cases) ,rest)
             (begin (constructor) ,rest)
             (begin (left) ,rest)
             (begin (right) ,rest)
             (begin (some_hypothesis apply) ,rest)))))
```

It finds the proof of `(not (not (or p (not p))))` that [chapter 1](#1-a-proof-is-a-program) explained with
continuations. For `(-> (-> (-> p q) p) p)`, Peirce's law, it searches in vain, as it must: that one needs excluded
middle.

**The awkward one.** `(intro h)` has to fill its hole with `(fun (h) ?new)`, a term in which h is an index
([chapter 3](#3-terms)). But the proof that will stand in the place of `?new` does not exist yet, and it will mention h
as a free variable. Lean solves this with *delayed assignments*, the most difficult part of its machinery of holes: the
new hole is noted down as "to be closed over h when it is complete". In Scheme there is a shorter way. The value of a
hole may be a procedure, which is called at the end:

```scheme tactic.scm
      (close-goal! g (lambda ()
                       (let ((v (resolve g2)))
                         (and (null? (holes-in v)) (close-lam (list x) v)))))
```

**What a library cannot offer** is the experience of Lean's editor, which shows the goals wherever you put the cursor.
Here you ask with `trace_state`, and a refusal names the step and the goal it failed on.

> **Try it.** Prove `(-> (or p q) (or q p))` with `intro`, `cases`, `left`, `right` and `exact`. Then write a tactic
> `(swap)` that exchanges the first two goals. `current-goals` and `add-goals!` are in `(patina proof tactic)`; what
> happens to the goals that are there already?

## 12. Recursion

The kernel has no recursion. It has recursors, which take a value apart one constructor at a time and always come to an
end. So a definition that calls itself has to be translated first, and one that cannot be translated is refused.

```scheme
(def (double (n : Nat)) Nat
  (match n
    (zero 0)
    ((succ k) (Nat.succ (Nat.succ (double k))))))
(print double)
```
```text
definition double : (-> Nat Nat)
  := (fun ((n : Nat)) (Nat.rec (fun ((t : Nat)) Nat) 0 (fun ((k ih : Nat)) (Nat.succ (Nat.succ ih))) n))
```

The call `(double k)` has become `ih`, what the recursor has already made for k. That works because k is a part of n. A
call on anything else has no such value to use:

```scheme
(def (spin (n : Nat)) Nat
  (match n (zero 0) ((succ k) (spin n))))
```
```text
def spin is refused
  recursive call on something that is not a part of n n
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
no termination checker in the kernel that could have a bug. There is only nothing to loop with.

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
the front end states each as a theorem and proves it, by computing. `rw double` then tries them in order.

```scheme
(print double.eq_2)
```
```text
theorem double.eq_2 : (forall ((k : Nat)) (= (double (Nat.succ k)) (Nat.succ (Nat.succ (double k)))))
  := (fun ((k : Nat)) Eq.refl)
```

These theorems are also a test: if the translation had got something wrong, they would not hold. Lean makes the same ones
under the same names.

**What Lean does when the argument is not a part.** Consider halving, where `half (n+2)` calls `half n`, or Euclid's
algorithm. Lean has three more ways:

| Definition | Translation |
|---|---|
| recursion on some smaller part, not just the next one | still a recursor, but it makes a *table* of the results for all smaller values, and each call is a look-up (`brecOn`) |
| something gets smaller, by a measure you name | *well-founded recursion*. If the measure is a number, the recursion runs on that number as fuel. Otherwise the function is obtained from the axiom of choice |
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

The proof obligation is that the fuel never runs out. For other measures Lean used to run on the *proof* that the measure
decreases, by the recursor of a statement called `Acc`. Since version 4.37 it does not, because in 4.38 `Acc` can no longer
make data. Older texts describe that way, and it is out of date.

One consequence can surprise. Written the usual way, with three equations, Ackermann's function goes through choice in
Lean, and then it does not compute in the kernel: `ack 2 3 = 9` is true, and `rfl` and `decide` both fail. The equations
still work, so `simp [ack]` proves it. Our version with a function as its result computes in either system, and rests on
no axiom.

This library takes the first step only: recursion on the next smaller part.

**The program you wrote is still there.** Lean's compiler does not see the translation. It gets the definition with its
recursion as written, and so `#eval` runs your loop and not a recursor. The logic and the machine each get the version
that suits them.

> **Try it.** Define `half` with the recursion the library accepts. (A helper that returns a pair, or takes a truth value
> along, will do.) Then prove `(= (half (double n)) n)`.

## 13. Letting the machine search

If anything may propose a proof and the kernel decides, then the proposing can be done by a program as clever as you
like. The powerful tactics of Lean all follow one plan: *search however you want, write down a certificate, and let the
kernel check it.* They differ in the certificate.

**A computation as certificate.** Is 100 even? A direct proof applies the rule "n+2 is even if n is" fifty times. The
other way is to write a test, prove once that the test is right, and from then on let the kernel run it:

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

The proof of `(Even 100)` has a handful of nodes, and so has the one of `(Even 1000)`. `(Claims (even? 100) (Even 100))`
is `(Even 100)` *by computing*, so checking the type runs the test. This is called *proof by reflection*. Lean's `decide`
is the same idea made general. A statement is `Decidable` if it comes with a test and a proof that the test is right, and
`decide` runs the test. `native_decide` runs it as compiled code, which the kernel cannot see, so it adds an axiom that
says what the answer was. From 4.38 on Lean refuses that unless you ask for it in so many words.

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
  := (fun ((a b : Nat)) (Eq.mpr (congrArg (fun ((x : Nat)) (= (+ x (+ 0 (+ 0 b))) (+ a b))) (zero_add a)) (Eq.mpr (congrArg (fun ((x : Nat)) (= (+ a x) (+ a b))) (zero_add (+ 0 b))) (Eq.mpr (congrArg (fun ((x : Nat)) (= (+ a x) (+ a b))) (zero_add b)) Eq.refl))))
```

**A calculation as certificate.** `omega` proves facts about whole numbers with addition and order, such as
`x < y → 2*x + 1 < 2*y`. It assumes the opposite, combines the inequalities until it reaches `0 < 0`, remembers which
combination did it, and builds a proof from that. `grind` keeps classes of terms that are known to be equal, tries lemmas
that match, splits cases and asks special solvers, in the style of an SMT solver; its proof is a term as well.
`bv_decide` hands a statement about machine words to a SAT solver and gets a certificate back. That one is checked by a
program which has been proved right but runs as compiled code, so it too leaves an axiom in the report.

**And language models.** A model that writes a proof is one more untrusted front end, and the arrangement does not
change. This is the reason why Lean is used to train and test them: nobody has to read the proof to know that it is one.
What does have to be read is the *statement*, and, if the author may be trying to deceive, the axiom report and a check
in another process.

> **Try it.** Give `tauto` from [chapter 11](#11-tactics) one more alternative, `(simp only zero_add)`, and find a
> statement that it now proves and did not before.

## 14. A program that is proved right

Definitions are programs, and theorems can be about them. The test corpus has insertion sort,
[`sort.scm`](../study/proof/tests/sort.scm), which goes the whole way in 130 lines. The program:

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

What it should do. The result is in order:

```scheme sort.scm
(theorem (sorted_sort (xs : (List Nat))) (Sorted (sort xs))
  (by (induction xs
        (nil (exact True.intro))
        ((cons h t ih) (rw sort) (exact (sorted_insert h (sort t) ih))))))
```

That is not enough. A procedure that always returns the empty list passes this test. The second theorem says that every
number occurs in the result exactly as often as in the argument:

```scheme sort.scm
(theorem (count_sort (y : Nat) (xs : (List Nat))) (= (count y (sort xs)) (count y xs))
```

Forgetting the second half is the typical way in which a verified program is still wrong. The kernel guarantees that the
theorems follow from the definitions. That `Sorted` and `count` say what you mean, you have to see for yourself.

**Running it.** `(patina proof extract)` turns a checked definition into Scheme. Types and proofs are dropped, because
their work is done; unary numbers become Scheme's integers; and a recursor becomes a loop:

```text
(define (sort xs)
  (let loop ((xs xs))
    (if (null? xs) '() (insert (car xs) (loop (cdr xs))))))
```

Lean's compiler does the same at its beginning. Proofs and types are erased, so a number with a proof that it is less
than n is at run time just a number. After that it is a real compiler: it specialises, inlines, counts references instead
of running a collector, updates an array in place if nobody else holds it, and writes C. It is written in Lean, and
larger by far than the kernel. A mistake in it cannot make a false theorem. It can make a program do something other than
what was proved about it. The same is true of our extraction, which nothing checks.

> **Try it.** Replace `(insert h (sort t))` by `(sort t)` in the definition of `sort`. Which of the two theorems fails?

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

If a stood for that set, "a is in the set of a" would equal its own negation. William Lawvere saw in 1969 that nothing
here is special about "not". Put any function g in its place, and the same lines prove: if A has enough members to stand
for all functions from A to B, then *every* `g : B → B` has a fixed point.

```scheme ladder.scm
(theorem (lawvere (A B : Type) (f : (-> A A B))
                  (onto : (forall ((s : (-> A B))) (exists ((a : A)) (= (f a) s))))
                  (g : (-> B B)))
  (exists ((x : B)) (= (g x) x))
  (match (onto (fun (x) (g (f x x))))
    ((intro a h) (Exists.intro (f a a) (Eq.symm (congrFun h a))))))
```

"Not" has no fixed point, so there is no such A for statements: that is Cantor again. But in Scheme there is one. A
procedure can take any procedure, itself included, so the values of Scheme stand for all functions on them. Take the
proof, `(f a a)` with a for `(fun (x) (g (f x x)))`, and write `(x x)` for `(f x x)`:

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

This is the Y combinator. It finds a fixed point for everything, and so it gives Scheme recursion for free. Now read its
type the way [chapter 1](#1-a-proof-is-a-program) taught: `(-> (-> p p) p)`, for every p. Hand it the identity, and it
proves p, whatever p says. The rule in [chapter 7](#7-inductive-types-and-recursors) that a type must not take itself as
an argument is there to keep exactly this program out: `Bad`, in [chapter 9](#9-how-a-kernel-goes-wrong), is `(x x)` with
types.

So the two languages differ in one place, and each has what the other had to give up. Scheme can express every
computation, and cannot be read as logic. The kernel's language can be read as logic, and each of its functions has a
value for every argument.

## 16. The ladder

A prover is finished when it proves things. The *ladder* is a list of theorems, each a step harder than the last, that
the library must prove. It is the acceptance test of the whole plan, and it can be read as a course.
[`ladder.scm`](../study/proof/tests/ladder.scm) has every theorem. [`ladder.lean`](../study/proof/tests/ladder.lean) has
the same ones in Lean, with the same names and mostly the same proofs. Both are checked, the second by Lean 4.37.1 and by
4.38.0-rc2.

| Rung | Theorems | What is new in the proof | What the kernel needs for it |
|---|---|---|---|
| A. Functions | `id_imp` `const_imp` `comp_imp` `s_imp` | a proof is a `lambda` | types of functions, and nothing else |
| B. Logic | `And.symm` `Or.symm` `ex_falso` `mt` `not_not_em` `not_or` `iff_not_self` | pairs, two cases, refutation | inductive types |
| C. Equality | `two_add_two` `Nat.add_zero` `proof_irrel` `cast_eq` | "compute and compare" | recursors that compute, K, proof irrelevance |
| D. Numbers | `Nat.zero_add` `Nat.succ_add` `Nat.add_comm` `Nat.mul_comm` `Nat.mul_add` `gauss` `Nat.succ.inj` and others | induction, rewriting, lemmas | nothing new |
| E. Lists | `List.append_assoc` `List.length_append` `List.reverse_reverse` `List.map_map` and others | the lemma that nobody told you about | types with parameters |
| F. Families | `Even` `Even.add` `three_works` | induction over a *proof*; a witness | types with indices |
| G. One argument | `cantor` `lawvere` | self-application | nothing new |
| H. Axioms | `funext` `Classical.choose_spec` `Classical.em` `drinker` | a quotient, a choice, "p or not p" | `Quot` with its rule, eta, three axioms |

Rungs A to G rest on no axiom at all. `funext` rests on `Quot.sound`, `Classical.choose_spec` on `Classical.choice`, and
`Classical.em` on all three. Lean's report says the same of each.

**Why "p or not p" is at the top.** It looks like the simplest law of logic, and it is the last to be proved, by the
argument of Diaconescu's that [chapter 8](#8-quotients-and-axioms) told. Every axiom is used once: `propext` and
`Quot.sound` to see that two predicates are one, `Classical.choice` to choose from them, and proof irrelevance to know
that the two choices are the same.

**Which rules earn their keep.** [Chapter 6](#6-equal-by-computing) switched the kernel's rules off one at a time. On the
ladder nearly everything hangs on the recursors, and each of the other rules is needed by one declaration or two. Lean's
own library looks different. We repeated the experiment on `Init.Prelude`, the 2,296 constants with which Lean begins,
with a throwaway checker that reads the files Lean exports:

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

The laws of levels come first here, and on our ladder no theorem needs them. Nearly everything in Lean's library works in
every universe, while our ladder mostly stays in `Type`. So the ladder alone would not notice if those laws were missing.
The corpora do. The second and third row are what this kernel has to learn before it can read Lean's own files.

> **Try it.** Add a step to rung E: `(= (List.length (List.reverse xs)) (List.length xs))`. One lemma of the ladder does
> most of the work.

## 17. Decisions and their reasons

Most of what follows was tried before it was decided. The few decisions that are hard to undo are put to the owner in the
[PRD](../PROOF_PRD.md#decisions). The others can be changed by whoever builds a stage, for a better reason.

| | Decided | Instead of | Because |
|---|---|---|---|
| 1 | A kernel that checks terms, like Lean's | theorems as an abstract type, a core with a few fixed types, a prover of equations | [See below](#the-kind-of-prover) |
| 2 | The rules of Lean 4.38, without the parts in [appendix D](#d-what-is-left-out) | the rules of 4.37; rules of our own | They are simpler: theorems do not unfold, and a proof is never run. Rules of our own could not be compared with anything |
| 3 | Computing by substitution | turning terms into Scheme closures | [See below](#substitution-or-closures) |
| 4 | Nothing is remembered from one question to the next | tables of types and of compared pairs | [See below](#remembering) |
| 5 | A number is a pile of `Nat.succ` | number literals and built-in arithmetic | One kind of number to explain, and no arithmetic to trust. `(* 60 60)` is computed in a third of a second. Beyond a few thousand it gets slow |
| 6 | One record type for all terms | a record type for each kind; vectors | A type for each kind was 16 to 30% slower. Vectors took 0.6 of the time in Patina, but any program could change a term after it was checked |
| 7 | Bound variables are numbers, free ones carry their type | names everywhere; a table of variables passed along | Nothing is ever renamed, and no term needs its surroundings to be understood |
| 8 | An environment only grows, through five procedures. Lists are copied at the border | an environment as a value that is copied | An inductive type is added as a whole or not at all, and nobody holds a part of a checked term |
| 9 | A hole is a free variable with an entry in a side table, and changes are undone from a list | a kind of term of its own; a persistent map, as in Lean | The kernel never hears of holes, and Scheme has no persistent map at hand |
| 10 | Recursion on the next smaller part, turned into a recursor by the front end | recursion as a rule of the kernel; Lean's `brecOn`; well-founded recursion | [See below](#recursion) |
| 11 | Lean's names, in S-expressions | names in Scheme's style; a parser for Lean's syntax | What you learn here can be typed into Lean, and theorems can be compared by name. Scheme's reader is the parser |
| 12 | R7RS-small and SRFI 69, nothing of Patina's own | Patina's extensions | Four engines run every test, and each checks the others |
| 13 | A theorem counts after a second check in a fresh process | relying on hidden constructors | [Chapter 9](#9-how-a-kernel-goes-wrong) |
| 14 | Give up after five million steps | run on | It must answer |

### The kind of prover

| | What is trusted | Best known example | What it would teach |
|---|---|---|---|
| **A checker for terms** | a type checker, 700 to 1,000 lines | Lean, Rocq, Agda | nearly everything about Lean |
| A core with a few fixed types | the same without inductive types, about 500 lines | Pie, in *The Little Typer* | types that mention values. But no `Prop`, one universe, and no types of your own |
| Theorems as an abstract type | about ten procedures that return theorems, 400 lines | HOL Light | why a small kernel matters. But a proof is not a thing one can look at, store or send. And an abstract type is just what Scheme cannot protect |
| A rewriter of equations | the rewriter, about 800 lines | J-Bob in *The Little Prover*, ACL2 | rewriting and induction. It has no "for all" inside a statement and no "there is" |

The aim is to understand Lean, so the first row wins. But something can be taken from each of the others. The second is a
good first milestone: functions and universes, before inductive types. The third has the right interface, in which only the
kernel hands out theorems. The fourth is a tactic, `rw`.

### Substitution or closures

There are two good ways to compute with terms. Lean's kernel substitutes, as in [chapter 3](#3-terms). The other way turns
each term once into a Scheme procedure, and a function of the object language into a closure, so that the host does the
substituting. It is called *normalization by evaluation*. It suits Scheme so well that we built that kernel too and ran
both on everything. At the time of the comparison:

| | Lines of code | the good corpus | ten long computations | two that blow up |
|---|---|---|---|---|
| Substitution | 717 | 34 ms | 219 ms | 386 ms |
| Closures | 799 | 20 ms | 47 ms | 7 ms |

They gave the same verdict on every corpus in four Schemes, on 44,000 random terms and on 8,200 random equations. We keep
the first. It can be read side by side with Lean's, it is shorter, and on proofs like those of the ladder the difference
is a few milliseconds. The second is not wasted. Two kernels that were written differently and agree are worth more than
one, so it is to become the second opinion in the tests ([stage K4](../PROOF_PRD.md#k4)).

### Remembering

While Lean's kernel checks a declaration, it remembers the types it has inferred, how far it has computed, and which pairs
were equal and which were not. Ours remembers nothing. The ladder does not notice. But two kinds of input take twice as
long with every step: a chain of `let` in which each line uses the one before it twice, and two products with their
factors swapped ([chapter 6](#6-equal-by-computing)). The cures are known, and we have tried them:

| Cure | Lines | Before | After |
|---|---|---|---|
| in the body of a `let`, a variable that knows its value, as in Lean since 4.25 | 12 | 16 lines of `let`: 2.3 s. From about 20: gives up | 200 lines: 7 ms |
| the short forms of two terms are compared only once on each way down | 3 | `(* 40 42)` against `(* 42 40)`: 8.8 s | 0.11 s |
| pairs that differed are remembered, for one declaration | 20 | `(* 8 16)` against `(* 16 8)`: 0.45 s | 0.11 s |

They are not in the first version. Each makes the kernel harder to read, and a table is a place where an answer can
outlive its reason: [lean4#14806](https://github.com/leanprover/lean4/pull/14806) was a table of equal terms. So the step
limit catches what explodes, and the cures come later as a stage of their own ([S1](../PROOF_PRD.md#s1)), with a test
that every verdict is the same with and without them.

### Recursion

In Rocq the kernel knows recursion and has to see for itself that it ends. Of the 114 serious kernel bugs in Rocq's own
[catalogue](https://github.com/rocq-prover/rocq/blob/master/dev/doc/critical-bugs.md) 21 are in that one test. Lean's
kernel knows only recursors. A mistake in the translation from recursion to recursors does no harm, because the result is
checked like everything else. We do the same with a simpler translation: a definition may call itself on the next smaller
part, and on nothing else. That is enough for the ladder, for insertion sort, and with a function as its result even for
Ackermann's function ([chapter 12](#12-recursion)). It is not enough for `fib` written as usual or for division, which
need a detour.

## 18. The library from outside

| Library | Lines of code | What is in it | Must it be right? |
|---|---|---|---|
| `(patina proof)` | 300 | the commands, and a prelude: the connectives, equality, numbers, lists | no |
| `(patina proof elab)` | 720 | holes, unification, implicit arguments, `match`; printing | no |
| `(patina proof tactic)` | 350 | goals, the tactics, `define-tactic` | no |
| `(patina proof kernel)` | 790 | levels, terms, typing, equality, inductive types, quotients, the axiom report | **yes** |
| `(patina proof file)` | 90 | writing declarations to a file, and checking such a file | for the second check, yes |
| `(patina proof core)` | 130 | terms with nothing left out, as S-expressions; for tests and messages | no |
| `(patina proof extract)` | 190 | Scheme code from definitions | for the code it makes, yes. For theorems, no |

**The commands.**

| | |
|---|---|
| `(def (f (x : A) …) B body)` | a definition. A `match` in it may call `f` on a smaller part |
| `(theorem (t (x : A) …) statement proof)` | `proof` is a term, or `(by tactic …)` |
| `(inductive (T (A : Type) …) Type (c type) …)` | a type and its constructors |
| `(axiom a type)`, `(example type proof)` | something assumed; something proved and thrown away |
| `(check term)`, `(reduce term)`, `(print name)`, `(print axioms name)`, `(show-proof name)` | questions |
| `(define-tactic (name argument …) body …)` | a tactic, in Scheme |
| `(notation! '+ 'Nat.add)` | `(+ a b)` now means `(Nat.add a b)` |

All but the last are macros that quote their arguments and call a procedure, so a program can make declarations as well.

**The tactics.** `intro` `exact` `refine` `apply` `assumption` `rfl` `constructor` `left` `right` `exists` `exfalso`
`symm` `show` `have` `cases` `induction` `contradiction` `rw` `rewrite` `simp only` `unfold` `first` `try` `repeat`
`all_goals` `begin` `skip` `trace_state` `sorry`. Each does what its namesake in Lean does, or less. (`begin` is Lean's
pair of parentheses around several tactics.)

**The kernel's door.** A front end of your own needs four groups of procedures:

| | |
|---|---|
| make terms | `mk-const` `mk-app` `mk-lam` `mk-pi` `mk-let` `mk-sort`, and the levels |
| ask | `infer`, which checks a term and answers its type, `whnf`, `def-eq?`, `axioms-used` |
| add | `add-axiom!` `add-definition!` `add-theorem!` `add-inductive!` `add-quotient!` |
| look | `environment-ref` `environment-declarations`, and the parts of a declaration |

The third group is the only way into an environment.

**The file format.** One declaration is one datum, with nothing left out:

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
(theorem id_imp () (forall p (sort 0) (forall _ (var 0) (var 1))) (fun p (sort 0) (fun h (var 0) (var 0))))
```

`(var 0)` is the variable of the nearest binder, and the names are there for the reader only. Recursors are not written
down, since the kernel makes them itself.

## 19. What it asks of Patina

**Is this library work? Yes.** The prototype is about 3,000 lines of portable Scheme, and nothing in it needed a change to
the runtime, the compiler or the collector. A pull request that bundles it touches a few files outside `lib/`, and all of
them are lists:

| | Where |
|---|---|
| a row for each test file | [`scheme_suite.rs`](../../crates/patina-tests/tests/scheme_suite.rs) |
| a row for each library file | [`upstream_srfi_suites.rs`](../../crates/patina-tests/tests/upstream_srfi_suites.rs) |
| about three lines, so that the lane which runs our tests under chibi and Gauche finds the library | [`run_suite_oracles.sh`](../../scripts/run_suite_oracles.sh) |
| a line in the lists of documents and of test directories | `AGENTS.md`, `docs/TEST_ORGANIZATION.md` |

**Beside the collector and the JIT.** That work happens in `crates/`, so the only files in common are those lists. No
stage of either plan has to come first, and none is held up. The library may even be useful to them: it is a real program
that does little but call, compare and allocate. The collector takes 1 to 2.5% of its time. Most of the rest is
interpretation: compiled by Chez, the same source runs 38 to 87 times as fast. So it would make a good benchmark for a
JIT.

**What the author of a stage should know.**

- The tree-walker is 8 to 12 times slower than the VM here, and nothing limits its stack. The step limit stands in for
  that. Long proofs belong in tests that run on the VM.
- CI runs the test files in debug builds, and again with a collection every 4,096 allocations. Keep each file's proofs
  small.
- Compare terms with the kernel's own procedures or with `eq?`. A hash table with `equal?` puts all records into one
  bucket, and the default comparator of `(srfi 128)` takes any two records for equal.
- `quote` drops the positions of what it quotes. A message can therefore name the theorem and the tactic and show the
  goal, but it cannot point into the statement. A form that keeps positions belongs to the plan for
  [`syntax-case`](../macro/SYNTAX_CASE_DESIGN.md).
- `write` stops the process on data nested more than about 20,000 deep
  ([#668](https://github.com/avalonalex/patina/issues/668)), so a proof of that depth cannot be written out for the
  second check.

**What Patina could do later, if somebody needs it.** Positions in quoted terms, as said. Keeping `%record-set!` out of
`(scheme base)`, which would close one of the two ways to forge a theorem in memory, and not the other. None of it is
needed for the plan.

## 20. How it is tested

| Question | Answered by |
|---|---|
| Does the kernel accept what is right? | 133 declarations in [`corpus-good.scm`](../study/proof/tests/corpus-good.scm), and the ladder |
| Does it refuse what is wrong? | 78 declarations in [`corpus-bad.scm`](../study/proof/tests/corpus-bad.scm). 14 complete proofs of `False` in [`corpus-paradox.scm`](../study/proof/tests/corpus-paradox.scm). False equalities in [`fake-eq.scm`](../study/proof/tests/fake-eq.scm) |
| Does it refuse what is no term at all? | [`raw.scm`](../study/proof/tests/raw.scm) and [`door.scm`](../study/proof/tests/door.scm): loose variables, numbers for terms, lists that change later |
| Is what you wrote what was checked? | [`written.scm`](../study/proof/tests/written.scm) |
| Would these tests notice a mistake? | [`weaken.scm`](../study/proof/tests/weaken.scm) makes 45 damaged kernels, 12 without a guard and 33 with a mistake, and each has to behave differently on some test. Six more, without a rule of computing, show what the rule is for |
| Is anything believed that a tactic only claims? | [`lying.scm`](../study/proof/tests/lying.scm) |
| Does a fresh process agree? | [`forge.scm`](../study/proof/tests/forge.scm) and [`check-file.scm`](../study/proof/tests/check-file.scm) |
| Do four engines agree? | [`run-all.sh`](../study/proof/run-all.sh) runs everything on Patina's VM, on its tree-walker, on chibi and on Gauche, and compares what they print. It takes 20 seconds |
| Does Lean agree? | [`ladder.lean`](../study/proof/tests/ladder.lean), in two versions of Lean |
| Is this document true? | [`check-document.py`](../study/proof/check-document.py) runs every Scheme example on all four and compares the output with what is printed here |
| Later: does a second kernel agree? | [Stage K4](../PROOF_PRD.md#k4) |
| Later: do Lean's own test cases agree? | [Stage I1](../PROOF_PRD.md#i1). The [Lean Kernel Arena](https://arena.lean-lang.org/) has 138 small cases that lead through a kernel step by step, and 57 made from mistakes in real kernels. 27 of those 57 cannot happen in a kernel without literals, nested types and recursors read from a file |

The fifth question is the one most often forgotten, and the one that taught us most.

Two more things were done once, and are worth doing again before anybody relies on the kernel. A second checker, written
in Python with closures instead of substitution, was compared with this one on 113,000 damaged declarations, and they
never disagreed. And somebody attacked the kernel for an hour and a half with the aim of proving `False`. The rules held.
The changeable lists of [chapter 9](#9-how-a-kernel-goes-wrong) were found that way, and so were the readers that dropped
what they did not expect.

## 21. How fast it is

Medians on one machine (Apple M4 Pro), 2026-12-23:

| | VM | tree-walker | chibi | Gauche |
|---|---|---|---|---|
| start, and load the kernel | 0.07 s | 0.06 s | 0.12 s | 0.05 s |
| start, load everything and check the prelude | 0.30 s | 1.2 s | 0.29 s | 0.12 s |
| the whole ladder, from the start | 0.85 s | 7.8 s | 0.74 s | 0.40 s |
| the ladder's 131 declarations, checked again from a file | 0.26 s | 2.3 s | 1.5 s | 0.16 s |
| the 133 good declarations, without loading | 0.09 s | 1.1 s | 0.10 s | 0.05 s |
| ten long computations | 0.23 s | 2.9 s | 0.19 s | 0.14 s |

A theorem of the ladder costs the kernel one or two milliseconds, and the front end about six. For a person at a keyboard
that is nothing, so speed is no reason to complicate the first version.

**Where the time goes.** On small theorems 23% is substitution, 13% is filling in universe levels and 10% is inferring
types. In long computations filling in levels takes the most, since the same rule of a recursor is copied at every step.

**What would help**, each measured on a copy of this kernel:

| Change | Lines | What it gives |
|---|---|---|
| keep the last copy of a constant's type, value and rules for the levels it was asked at | 19 | a tenth less time on small theorems, a quarter less on long computations |
| a hash of its structure in each term, looked at before anything else | 20 | a fifth less on small theorems |
| open a run of binders at once | 8 | another seventh |
| remember pairs that differed, for one declaration | 20 | some inputs that doubled with each step no longer do |
| **all four** | 82 | a third less time: 1,540 small theorems in a second, up from 920 |
| number literals, with the host's arithmetic | 62 | long computations take 60 ms in place of 147. But these lines are trusted, and so is the host's `*` |

The first four are [stage S1](../PROOF_PRD.md#s1), together with the cures of [chapter 17](#remembering). Some things
that sound as if they should help did not: hash-consing made everything 1.7 times slower, and tables keyed by `eq?` 1.1
to 1.2 times.

**What it will not do.** Once the kernel can read Lean's files, we expect it to need between seconds and a minute for
`Init.Prelude`; a checker in plain Python needs five seconds. Mathlib took Lean's own kernel eleven minutes in December
2026. That is not what this library is for.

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
| `.olean` files, `lake check` | `write-declarations`, `check-declarations` |

## B. Often said, and not so

Lean changes quickly, and much that is written about it was true once.

| Often said | What holds |
|---|---|
| The kernel checks that recursion ends | It knows no recursion. The elaborator turns it into recursors ([chapter 12](#12-recursion)) |
| The kernel decides whether two terms are equal | Its yes is certain. Its no may be a mistake, and "equal" is not even transitive ([chapter 6](#6-equal-by-computing)) |
| Every program in Lean ends | Every function has a value for every argument, but not every way of computing it comes to an end ([appendix C](#c-what-is-known-about-the-theory)) |
| Function extensionality is an axiom | It is a theorem, proved from `Quot.sound` |
| `Quot.sound` is built into the kernel | It is an ordinary axiom. The kernel knows four constants and computes with two of them |
| The kernel may unfold a theorem | Up to 4.37. From 4.38 it does not |
| Well-founded recursion is recursion on the proof that it ends | Up to 4.36. Since 4.37 it goes through `Classical.choice`, and from 4.38 such a proof cannot give data at all |
| A statement with one constructor may give data | Its fields count too. `Exists` has one constructor and may not |
| Any type to the left of an arrow gives a proof of `False` | `(D → False) → D` does. `(D → D) → D` gives only programs that never end. The rule refuses both |
| Each universe contains the ones below | In Rocq. In Lean `Nat` is in `Type` and not in `Type 1` |
| `imax 1 u` is `max 1 u` | It is `u` |
| Choice implies "p or not p" | Together with `propext`. By itself it does not |
| `Decidable` has the constructors `isTrue` and `isFalse` | Since 4.35 it is a record of a `Bool` and a proof |
| `native_decide` rests on the axiom `Lean.ofReduceBool` | Since 4.29 each use adds an axiom of its own |
| The kernel trusts a C library for big numbers | Up to 4.37. From 4.38 the arithmetic is written in Lean and proved right |
| `#print axioms` shows that a proof is right | It shows what the proof assumes |
| Lean's kernel never accepted a proof of `False` | [Chapter 9](#9-how-a-kernel-goes-wrong) |

## C. What is known about the theory

| Question | Answer | Source |
|---|---|---|
| Can `False` be proved by these rules? | Not unless set theory with some very large sets (inaccessible cardinals) contradicts itself. Proved for the rules of 2019; a few have been added since, and 4.38 takes some away | [Carneiro's thesis](https://github.com/digama0/lean-type-theory/releases) |
| Can that be shown without assuming anything? | No. By Gödel's theorem no such system can prove itself free of contradictions, unless it is not | |
| What can be proved in it? | The same as in that set theory, as far as ordinary mathematics goes | [Bresolin and Mamino](https://arxiv.org/abs/2610.30433), of which we read the abstract |
| Has a term only one type? | Probably. The proof in the thesis has a gap | [Lean4Lean](https://arxiv.org/abs/2403.14064), section 2.4 |
| Can a program always decide whether two terms are equal? | Not by the rules up to 4.37. Nobody has settled it for those of 4.38 | the thesis |
| Does computing always end? | No. There is a true theorem whose proof computes for ever. It is in our corpus of things to accept | [Abel and Coquand](https://arxiv.org/abs/1911.08174) |
| Is "p or not p" assumed? | No. It is proved, from all three axioms. With choice but without `propext` it cannot be | [Park](https://arxiv.org/abs/2610.37498), of which we read the abstract |
| Is a kernel proved correct? | One checker is. con-leche is written in Lean and comes with a proof, checked by Lean, that whatever it accepts has a model in set theory. Lean4Lean aims at a proof about Lean's own algorithm | [con-leche](https://github.com/leanprover/con-leche), [Lean4Lean](https://github.com/digama0/lean4lean) |

## D. What is left out

| Left out | What it is for in Lean | What one does here |
|---|---|---|
| Mutual and nested inductive types | `Even` together with `Odd`; a tree with a list of trees | one type with an index that says which is meant |
| `structure`, `p.1`, "a record equals the record of its fields" | records | a type with one constructor, and `match` |
| Number and string literals, built-in arithmetic | `2^64` in one piece | a pile of `Nat.succ` |
| Type classes, coercions | one `+` for all kinds of numbers | `+` is `Nat.add` |
| Patterns more than one level deep, or on several arguments | `match n, m with …` | one `match` inside another |
| Well-founded recursion, `partial` | division, `gcd`, programs that may not end | recursion on a counter |
| A collected list for `simp`; `omega`, `grind`, `bv_decide` | most steps of most proofs | `simp only`, `rw`, tactics of your own |
| Namespaces, sections, modules | large libraries | full names |
| A parser that can be extended | mathematical notation | S-expressions and `notation!` |

## E. Where to read on

In the order in which we would read them:

1. [Natural Number Game](https://adam.math.hhu.de/#/g/leanprover-community/nng4). One evening in the browser. Rung D of
   the ladder covers the same ground.
2. [The Little Typer](https://thelittletyper.com/), by Friedman and Christiansen. Types that mention values, in a language
   with parentheses, by one of the authors of The Little Schemer.
3. [Theorem Proving in Lean 4](https://lean-lang.org/theorem_proving_in_lean4/). The standard introduction, from the
   user's side.
4. [Type Checking in Lean 4](https://ammkrn.github.io/type_checking_in_lean4/), by Chris Bailey. How to write a kernel, by
   the author of one. From before the changes of 4.38.
5. [Logic and Computation Intertwined](https://cs.uwaterloo.ca/~plragde/flaneries/LACI/), by Prabhakar Ragde. A small
   proof assistant built step by step in Racket: the closest relative of this document.
6. The [Lean Kernel Arena](https://arena.lean-lang.org/) and its [tutorial](https://arena.lean-lang.org/tutorial/). Test
   cases for kernels, in an order in which one can write a kernel.
7. [elaboration-zoo](https://github.com/AndrasKovacs/elaboration-zoo), by András Kovács. Six small elaborators, each with
   one more idea.
8. [Metaprogramming in Lean 4](https://leanprover-community.github.io/lean4-metaprogramming-book/). Tactics and
   elaborators in Lean itself.
9. The [Lean reference manual](https://lean-lang.org/doc/reference/latest/), to look things up.
10. [The Type Theory of Lean](https://github.com/digama0/lean-type-theory/releases), Mario Carneiro's thesis, for the rules
    on paper and the proof that they are consistent.

## F. Words

| Word | Meaning |
|---|---|
| axiom | a name with a type and no value. It is believed, and `#print axioms` reports it |
| closed, open | without or with free variables |
| constant | any name in the environment, functions and theorems included |
| constructor | one of the ways to make a value of an inductive type |
| context | the variables in scope, each with its type |
| de Bruijn index | a bound variable written as a number: how many binders to walk out to find its own |
| definitional equality | equal by computing. The kernel decides it alone |
| elaborator | the part of Lean that turns what you write into complete terms |
| environment | everything that has been declared so far |
| eta | a function f and `fun x => f x` are the same |
| goal | a context and a type for which a term is wanted, printed `context ⊢ type` |
| hypothesis | a variable in the context that stands for a proof |
| implicit argument | one that you leave out and unification finds |
| impredicative | a statement about everything in every universe is still in `Prop` |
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
| parameter | an argument of an inductive type that is the same throughout, as `A` in `List A` |
| proof irrelevance | any two proofs of one statement are equal |
| proposition, statement | a term of type `Prop`. It may be false |
| propositional equality | the statement `a = b`, which needs a proof |
| recursor | the function that Lean makes for each inductive type: the one way to take its values apart |
| sort, universe | a type whose values are types: `Prop`, `Type`, `Type 1` and so on |
| tactic | a program that fills holes and leaves new ones |
| unfolding | putting the value of a definition in the place of its name |
| unification | finding values for holes so that two terms become equal |
| weak head normal form | computed until the outermost form is known, and no further |
