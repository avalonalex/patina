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

**What a node remembers.** The first test of `walk` is the most useful line of the kernel. Each term stores its
*range*: one more than the largest index that points outside of it, so 0 means there is none. A walk that meets a part
without loose indices leaves it alone, and the part is shared, not copied. On our corpora this saves between 70 and 85%
of the copying. A second field says whether a free variable or a universe parameter occurs in the term.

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

| Name | Rule | Needed by, in [the ladder](#the-ladder) |
|---|---|---|
| beta | `((fun (x) b) a)` → b with a for x | everything |
| delta | the name of a definition → its value | everything that uses a definition |
| iota | `(Nat.rec z s (Nat.succ n))` → `(s n (Nat.rec z s n))`, and so on for each inductive type | 33 theorems, among them `two_add_two` and `Nat.zero_add` |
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

**A yes is safe, a no may be a mistake.** Each yes rests on a chain of legal steps. A no means that this procedure did
not find one. In Lean's theory as a whole the question cannot be decided by any program, and in practice Lean's test is
not even transitive: a may equal b, and b equal c, while a against c is answered no. The [reference
manual](https://lean-lang.org/doc/reference/latest/The-Type-System/) says so. This costs convenience and not
correctness, as long as nothing in the kernel ever concludes something from a no, or from two yeses combined. Lean's
kernel once did the second, by remembering equal terms in classes. In August 2026 that became a proof of `False`
([lean4#14806](https://github.com/leanprover/lean4/pull/14806)).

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
```

Some statements have nothing to tell, and their recursors may make data. `False` has no proof at all. A proof of `And`
is only a parcel of other proofs. `Eq` has one constructor without fields. Programs need this: `(Eq.mp h x)` moves a
*value* x from one type to an equal one, by the recursor of `Eq`. The exact rule, and why it is what it is, stands in
the comment above `large-elimination?` in [`kernel.scm`](../study/proof/lib/patina/proof/kernel.scm). It is the rule of
Lean 4.38. Up to 4.37 one more statement was let through, `Acc`, on which recursion without a structure rests
([chapter 12](#12-recursion)).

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
reported from outside. The other six came out of a hunt in which language models attacked the kernel on purpose. None
could be reached by writing ordinary Lean, and all were repaired. The lessons are the best guide to writing a kernel
that I know of:

| Bug | What was wrong | What we take from it |
|---|---|---|
| [#14484](https://github.com/leanprover/lean4/issues/14484) | the value of one kind of declaration was not searched for free variables | one check at the door, for every kind |
| [#14576](https://github.com/leanprover/lean4/issues/14576) | arguments of nested types were dropped before anybody checked them. A "disproof" of the Collatz conjecture used it | check what you were given before you rewrite it. No nested types |
| [#14613](https://github.com/leanprover/lean4/pull/14613) | `Sort (imax 1 0)` was not recognised as `Prop` | compare levels by their value |
| [#14616](https://github.com/leanprover/lean4/pull/14616) | a user could take a name that the kernel uses for itself | the kernel makes one name, `T.rec`, and checks that it is free |
| [#14806](https://github.com/leanprover/lean4/pull/14806) | equal terms were remembered in classes | remember only what was asked and answered |
| [#14807](https://github.com/leanprover/lean4/pull/14807) | "is this a statement?" said no to something that was not a type at all | yes, no and nonsense are three answers |
| [#14833](https://github.com/leanprover/lean4/pull/14833) | an old library for big integers had a bug | no built-in arithmetic |
| [#14838](https://github.com/leanprover/lean4/pull/14838) | a reference count overflowed after 18 GB | the runtime is trusted too. Check on a second one |

A kernel that leaves out nested types, built-in arithmetic, fields of fixed width and caches cannot have most of these.
Of the seventeen bugs in Lean 4's history that led to `False`, we count five in rules that this kernel has: one about
levels, three about data out of a proof, and one about a type in its own index.

**How the guards are kept.** Besides the gallery there are a corpus of declarations that must be accepted and one of
declarations that must be refused, and everything runs on Patina's two backends, on chibi and on Gauche. A script
removes each of the kernel's refusals in turn and looks for a test that notices.

**The program around the kernel.** The kernel hands out records, and `define-record-type` hides their constructor by
scope. That is a convenience and no wall. In Patina a program can reach into any record, and
[`forge.scm`](../study/proof/tests/forge.scm) uses it to turn a proved theorem `True` into a "proved" `False`; from then
on `1 = 2` has a proof that rests on no axioms. Lean is no different. A Lean file can run any code while it is being
checked, and the [reference manual](https://lean-lang.org/doc/reference/latest/ValidatingProofs/) shows one that adds a
false theorem with a spotless report.

The answer is the same for both: do not believe the process in which the proof was made. Write the declarations to a
file, and check the file somewhere else.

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

