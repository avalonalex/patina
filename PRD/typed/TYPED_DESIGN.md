# How types work, and a type checker for Scheme that is a library

| | |
|---|---|
| Date | 2026-12-24 |
| The library | [`PRD/study/typed/`](../study/typed/), a prototype. Everything shown here runs on it. It is not part of Patina yet |
| Plan | [`PRD/TYPED_PRD.md`](../TYPED_PRD.md): what it is for, what there is to decide, and in which order it could be built |
| Written for | somebody who knows Scheme and how languages are implemented, and knows no type theory |
| Where it runs | on both backends of Patina, on chibi and on Gauche. It asks for nothing that is not in R7RS-small |

Two things in one document. It is a course in how type checkers work, from the first idea to types that mention numbers
and types that rest on theorems. And it is the design of a library that gives Scheme programs such types without
changing Scheme. The second is the example for the first: each chapter explains one idea, shows it at work on a program,
shows the lines of the checker that do it, and says how other languages do the same.

**In one page.**

| Question | Answer | Where |
|---|---|---|
| What is a type? | A set of values. A type checker runs a program with sets in the place of values, and so it sees all runs at once | [1](#1-a-mistake-that-waits), [2](#2-a-type-is-a-set-of-values) |
| How large is a type checker? | The idea fits into forty lines | [3](#3-a-checker-in-forty-lines) |
| Can Scheme programs have types as they are? | Yes, if the checker learns from tests as a reader does: after `(string? x)` it knows what `x` is | [4](#4-what-a-test-tells)–[8](#8-loops) |
| What is a dependent type? | A type that mentions a value, such as "an index below the length of `v`". `vector-ref` needs one, and a machine can check it by adding up inequalities | [9](#9-sizes)–[12](#12-your-own-tests-in-types) |
| And the types of Lean? | There a type can be computed by any program, and be true only by a proof. That is [`(patina proof)`](../../docs/PROOF_LIBRARY.md). The two libraries meet where adding up is not enough | [13](#13-types-that-are-computed)–[15](#15-a-proof-where-the-machine-gives-up) |
| What do I have to write? | One line above each procedure that others may call. Inside, almost nothing | [5](#5-procedures), [8](#8-loops) |
| What does "accepted" promise? | No call of something that is no procedure, no argument of a wrong kind, no index out of range, no division by zero. Not that the program ends, and not that it does what you meant | [17](#17-how-a-checker-goes-wrong) |
| What does it cost? | Nothing when the program runs: types are gone by then | [16](#16-typed-code-meets-other-code), [21](#21-how-fast-it-is) |
| Does Patina have to change? | No. It is a library in portable Scheme | [18](#18-decisions-and-their-reasons) |

**Ways to read.** *To learn how types work:* in order, with a prompt open. Chapters 1 to 8 are about everyday types and
are worth reading alone. Chapters 9 to 12 add numbers, 13 to 15 go to the end of the road. Words that you do not know are
in [appendix E](#e-words). *To use the library:* chapters 1 and 4, then [chapter 19](#19-the-library-from-outside). *To
judge the design:* chapters 16 to 21, and the [plan](../TYPED_PRD.md).

## 1. A mistake that waits

Here are three procedures. Each contains a mistake.

```scheme three-mistakes.scm
(define (largest l)
  (let loop ((l l) (best #f))
    (if (null? l)
        best
        (loop (cdr l) (max best (car l))))))

(define (sum v)
  (let loop ((i 0) (total 0))
    (if (> i (vector-length v))
        total
        (loop (+ i 1) (+ total (vector-ref v i))))))

(define (average l) (quotient (apply + l) (length l)))
```

The first two fail as soon as anybody uses them: `(max #f 3)` is an error, and `sum` reads one element too many. The
third is different. It works for every list that one thinks of trying, and it fails for the empty list. A mistake like
that waits, sometimes for years, until the day when a list is empty that was never empty before.

How did you find it? Not by trying lists. You thought something like: "`l` is a list of numbers. It may be empty. Then
its length is 0, and `quotient` does not like that." You ran the procedure in your head, but not with a value. You ran
it with *all lists of numbers at once*:

| | with one value | with all of them |
|---|---|---|
| `l` | `(1 2 4)` | a list of integers |
| `(apply + l)` | `7` | an integer |
| `(length l)` | `3` | an integer, 0 or more |
| `(quotient (apply + l) (length l))` | `2` | wants a second number that is not 0. Can it be 0? Yes |

The middle column is a test, and the last one is a type check. That is the whole idea. **A type is a set of values, and
a type checker runs a program with types in the place of values.** A test shows what happens in one run. A checker makes
one pass and has seen all of them.

Here is the checker of this library, at the same work. The line with the colon is a *type line*. It says that `average`
takes a list of integers and gives an integer:

```scheme
(typed
  (: average (-> (Listof Integer) Integer))
  (define (average l) (quotient (apply + l) (length l))))
```
```text
average: in (quotient (apply + l) (length l))
   I cannot see that (not (= 0 (length l)))
   it is not so if (= (length l) 0)
```

`(typed form ...)` looks at the forms first. If something is wrong it says so, and nothing is run. If nothing is wrong
the forms are run as if there were no `typed` around them, and the type lines are gone.

It can also look at a whole file, and then it knows where in the file it is. The three procedures from above have no type
lines, so it looks at what the file does with them:

```scheme
(check-file "tests/files/three-mistakes.scm")
```
```text
tests/files/three-mistakes.scm:7:28: in (max best (car l))
   best can be #f and has to be Real
   this is what it does for (largest '(3 1 2))
tests/files/three-mistakes.scm:13:46: in (vector-ref v i)
   I cannot see that (< i (vector-length (vector 1 2 3)))
   it is not so if (= i 3) and (= (vector-length (vector 1 2 3)) 3)
   this is what it does for (sum (vector 1 2 3))
tests/files/three-mistakes.scm:15:43: in (quotient (apply + l) (length l))
   I cannot see that (< 0 0)
   it is never so
   this is what it does for (average '())
tests/files/three-mistakes.scm: refused, 3 complaints; 3 read where they are called
```

What does the program have to say so that the first complaint goes away? What you would tell a colleague: *the list is
not empty.* A type can say that. Or it can be tested, and then something has to happen when it is empty:

```scheme
(typed
  (: average (-> (l : (Listof Integer) where (pair? l)) Integer))
  (define (average l) (quotient (apply + l) (length l)))
  (average '(1 2 4)))
(typed
  (: average-or-0 (-> (Listof Integer) Integer))
  (define (average-or-0 l) (if (pair? l) (average l) 0)))
(typed (average '()))
```
```text
2
in (average '())
   I cannot see that (pair? '())
```

The first `average` moves the question to its callers, and there it is asked again, each time somebody writes `(average
...)`. The second answers it. Which of the two is better is not a question for a checker. That one of them is needed is.

### What it costs

No program can tell, for every program, whether it will fail. (This is Rice's theorem, of 1953.) So a checker that always
answers has to be wrong sometimes, and all that its author can choose is in which direction:

```scheme
(typed (+ 1 (string->number "42")))
```
```text
in (+ 1 (string->number "42"))
   (string->number "42") can be #f and has to be Number
```

This is refused, and it would never fail. What the checker knows about `string->number` is that it gives a number or
`#f`. To know that it gives a number for *this* string, it would have to run it.

| | the program works | the program fails |
|---|---|---|
| **accepted** | what one wants | a hole in the checker, or something that it does not promise ([chapter 17](#17-how-a-checker-goes-wrong)) |
| **refused** | the price | what one pays it for |

This checker keeps the upper right corner empty, as far as it promises something, and takes the lower left into the
bargain. So a refusal does not say "this program is wrong". It says "I cannot see that it is right", and those are the
words in its messages. When you know better you can say so, in one of three ways ([chapter 4](#4-what-a-test-tells)).

How much does a type checker find? For one language somebody has counted. Gao, Bird and Barr took 400 bugs that had been
fixed in public JavaScript projects, wrote type annotations around them, and asked TypeScript and Flow. [About 15 percent
would have been found](https://blog.acolyer.org/2017/09/19/to-type-or-not-to-type-quantifying-detectable-bugs-in-javascript/).
Those are bugs that had survived the projects' own tests, and the types were the simple ones, without anything from
chapters 9 to 15.

**Try it.**

1. `(define (middle v) (vector-ref v (quotient (vector-length v) 2)))` fails for some vectors. Which? Write a type line
   that keeps them out, after the pattern of `average`. `(vector-length v)` can stand after `where`.
2. Write a procedure that is refused although it never fails. Then run it all the same: write `begin` instead of `typed`.
## 2. A type is a set of values

These are the most important types of this library. The notation is that of
[Typed Racket](https://docs.racket-lang.org/ts-guide/), its nearest relative:

| Written | The set |
|---|---|
| `Integer` `Real` `String` `Symbol` `Char` `Boolean` | what the name says |
| `'tea` `#f` `'()` | one value |
| `(U A B)` | everything that is in A or in B: a *union* |
| `(Pairof A D)` | pairs with a car in A and a cdr in D |
| `(Listof A)` | lists of any length with elements in A, the empty one too |
| `(List A B C)` | lists of three elements, the first in A, the second in B, the third in C |
| `(Vectorof A)` | vectors of any length with elements in A |
| `Any` and `Nothing` | every value, and no value |

`(ann e T)` asks the checker whether the value of `e` is in the set `T`. When the program runs it is `e`.

```scheme
(typed (ann 'tea Symbol))
(typed (ann "tea" Symbol))
(typed (ann '(1 2 "x") (Listof Integer)))
(typed (ann 5 (U String Integer #f)))
(typed (ann 3.0 Integer))
```
```text
tea
in (ann "tea" Symbol)
   "tea" has to be Symbol
in '(1 2 "x")
   this is (List Integer Integer "x") and has to be (Listof Integer)
5
in (ann 3.0 Integer)
   3.0 is Float and has to be Integer
```

The question is the same each time: **is this set inside that one?** If it is, a value from the first can stand wherever
one from the second is wanted. Textbooks call the first a *subtype* of the second. `'tea` is a subtype of `Symbol`,
because one symbol is a symbol. `(List Integer Integer)` is a subtype of `(Listof Integer)`. And `Nothing` is a subtype
of everything, since no value is in it that could be in the wrong place.

The last line shows a trap of Scheme. `(integer? 3.0)` is `#t`, but `(vector-ref v 3.0)` is an error, and so are other
places that want a whole number. So `Integer` is what `exact-integer?` says yes to, and `3.0` is a `Float`.

### Your data, as they are

The data of Scheme programs are often lists with a symbol in front. Here is a type for the expressions of a very small
language, and an evaluator for them:

```scheme
(typed
  (define-type Exp (U Integer (List 'add Exp Exp) (List 'if0 Exp Exp Exp)))
  (: evaluate (-> Exp Integer))
  (define (evaluate e)
    (cond ((exact-integer? e) e)
          ((eq? (car e) 'add) (+ (evaluate (cadr e)) (evaluate (caddr e))))
          (else (if (= 0 (evaluate (cadr e)))
                    (evaluate (caddr e))
                    (evaluate (cadddr e)))))))
(evaluate '(if0 (add 1 -1) (add 2 3) 9))
(typed (evaluate '(add 1 (mul 2 3))))
```
```text
5
in (evaluate '(add 1 (mul 2 3)))
   '(add 1 (mul 2 3)) is (List 'add Integer (List 'mul Integer Integer)) and has to be Exp
```

The definition of `Exp` reads like a grammar, and it is one: the set of all S-expressions that belong to this language.
No new data type has come into being. An `Exp` is still a list that you can quote, print and `read`.

What is it good for? Add negation to the language and forget it in the evaluator. Whoever has added a node to the syntax
tree of a compiler knows the search for all the places that must learn about it. Here the checker does the search:

```scheme
(typed
  (define-type Exp2 (U Integer (List 'add Exp2 Exp2) (List 'if0 Exp2 Exp2 Exp2) (List 'neg Exp2)))
  (: evaluate2 (-> Exp2 Integer))
  (define (evaluate2 e)
    (cond ((exact-integer? e) e)
          ((eq? (car e) 'add) (+ (evaluate2 (cadr e)) (evaluate2 (caddr e))))
          (else (if (= 0 (evaluate2 (cadr e)))
                    (evaluate2 (caddr e))
                    (evaluate2 (cadddr e)))))))
```
```text
evaluate2: in (caddr e)
   (cdr (cdr e)) can be '() and has to be (Pairof Any Any)
evaluate2: in (cadddr e)
   (cdr (cdr e)) can be '() and has to be (Pairof Any Any)
```

After the two tests the checker knows that `e` is `(if0 x y z)` or `(neg x)`. In the second case `(caddr e)` takes the
car of an empty list. How it can know so much is the subject of chapter 4.

### Infinite sets

`Exp` contains itself, so it is a set with infinitely many values, and so is `(Listof Integer)`. How does one find out
whether one infinite set is inside another? Here is a type that somebody has defined for themselves, and that is the same
set as `Listof`:

```scheme
(typed
  (define-type (Chain A) (U '() (Pairof A (Chain A))))
  (: from-list (-> (Listof Integer) (Chain Integer)))
  (define (from-list l) l)
  (: to-list (-> (Chain Integer) (Listof Integer)))
  (define (to-list c) c))
```

It is accepted, both ways. The checker asks: is `(Listof Integer)` inside `(Chain Integer)`? The empty list is. And a
pair is, if its car is an `Integer` and its cdr, a `(Listof Integer)`, is in `(Chain Integer)`. But that is the question
we came from. A naive checker would go round for ever. This one remembers which questions it is working on, and when one
of them comes back it says yes:

```scheme inside.scm
(define (once a b o s ask)
  (define (same-types? q) (and (equal? a (first q)) (equal? b (second q))))
  (cond ((member (list a b o) asked) s)
```

`asked` has the open questions, and `s` stands for yes. Why is that right? Suppose the answer were no. Then there would
be a list that is not a chain, and a shortest one among them. It is not empty, and its car is an `Integer`, so its cdr
must be at fault. But the cdr is shorter. So there is no such list. Going round once without finding a reason for "no"
is enough.

### How others do it

| | |
|---|---|
| TypeScript, Flow | As here: unions of values that exist anyway, and types with one value such as `"add"` |
| ML, Haskell, Rust | A data type *makes new values*, each with a constructor in front: `Add (Num 1) (Num 2)`. A quoted list is not one of them. In exchange every value has one type, and most types can be left out, because the checker finds them |
| Java, C# | A class is a subtype of what it says it extends or implements, whatever its objects contain |

In the first group a type is a description that you put on your data. In the others the data are made for the type. For a
language whose programs are full of quoted lists, only the first is possible without rewriting them.

**Try it.**

1. What is in `(Listof Nothing)`? In `(Pairof Integer Nothing)`? In `(U Integer Any)`?
2. Give `Exp` variables: add `Symbol` to the union, and look at the complaints before you change `evaluate`.
3. Write a type for JSON as your favourite library represents it, and `ann` a value with it that has a mistake deep
   inside.
## 3. A checker in forty lines

This chapter builds the smallest checker that can do something useful for Scheme. Type it in, or read it: it is small
enough for that. In it a type is a list of *kinds*, and there are seven of them:

```scheme
(define everything '(integer string symbol false true null pair))
```

A set needs three operations. What is in both? What is in the first and not in the second? What is in one or the other?

```scheme
(define (both t u)
  (cond ((null? t) '())
        ((memq (car t) u) (cons (car t) (both (cdr t) u)))
        (else (both (cdr t) u))))
(define (without t u)
  (cond ((null? t) '())
        ((memq (car t) u) (without (cdr t) u))
        (else (cons (car t) (without (cdr t) u)))))
(define (either t u) (append t (without u t)))
```

The checker knows a few procedures. Some are tests, and for them it knows which kinds they say yes to. For the others it
knows what they need and what they give:

```scheme
(define tests '((integer? integer) (string? string) (symbol? symbol) (null? null) (pair? pair) (not false)))
(define procedures
  '((string-length (string) -> (integer)) (symbol->string (symbol) -> (string))
    (+ (integer) (integer) -> (integer))))
```

And here it is. Put it beside the evaluator that you once wrote for `if`, constants, variables and calls. It has the same
shape: a `cond` with a clause for each kind of expression, and an environment. Only what it returns is a set.

```scheme
(define (type-of e known)               ; known: ((name kind ...) ...)
  (cond ((exact-integer? e) '(integer))
        ((string? e) '(string))
        ((boolean? e) (if e '(true) '(false)))
        ((symbol? e) (cdr (assq e known)))
        ((eq? (car e) 'if)
         (type-of (cadr e) known)
         (either (type-of (caddr e) (learn (cadr e) #t known))
                 (type-of (cadddr e) (learn (cadr e) #f known))))
        ((assq (car e) tests) (type-of (cadr e) known) '(true false))
        (else
         (let next ((needs (cdr (assq (car e) procedures))) (es (cdr e)))
           (if (eq? (car needs) '->)
               (cadr needs)
               (begin (need (car es) (car needs) known) (next (cdr needs) (cdr es))))))))

(define (need e t known)                ; the value of e has to be in t
  (let ((unfit (without (type-of e known) t)))
    (if (pair? unfit)
        (begin (write e) (display " can be ") (write unfit) (newline)))))

(define (learn test yes? known)         ; what is known where the test said yes, or no
  (define (now x kinds yes?)
    (cons (cons x ((if yes? both without) (cdr (assq x known)) kinds)) known))
  (cond ((symbol? test) (now test '(false) (not yes?)))
        ((and (pair? test) (assq (car test) tests) (symbol? (cadr test)))
         (now (cadr test) (cdr (assq (car test) tests)) yes?))
        (else known)))
```

Three places are worth a second look.

**The clause for `if` takes both branches.** An evaluator looks at the value of the test and goes one way. A checker does
not have the value, so it goes both ways, and what comes out can be what comes out of either.

**Each branch has its own `known`.** Where `(string? x)` said yes, `x` is what it was before and a string. Where it said
no, `x` is what it was before, without the strings. This is what makes it a checker for *Scheme*. In Java or C the type of
a variable is the same everywhere. Scheme programs are full of variables that can be several things, and of tests that
tell which.

**`need` is the only place that complains.** It does not ask whether two types are equal. It asks what is left over: which
of the values that may come are not among those that can be used?

Now let `x` be anything at all:

```scheme
(define (check e) (write (type-of e (list (cons 'x everything)))) (newline))
(check '(if (string? x) (string-length x) (if (symbol? x) (string-length (symbol->string x)) 0)))
(check '(if (string? x) (string-length x) (string-length (symbol->string x))))
(check '(if x (if (integer? x) (+ x 1) "?") "nothing"))
(check '(if (not x) x 5))
```
```text
(integer)
x can be (integer false true null pair)
(integer)
(integer string)
(false integer)
```

The second program forgot that something can be neither a string nor a symbol, and the message names what was forgotten.
The last line shows how exact this is. Where `(not x)` said yes, `x` can only be `#f`.

The library of this document is about a hundred times as large. It is the same checker. Its types can say what is *in* a
pair or a vector (chapters 2 and 7), it knows procedures (5 and 6), loops (8) and numbers (9 to 12), and it has a rule for
every form of R7RS. But at its centre there is a procedure that takes an expression and what is known and returns a set,
and a clause for `if` that learns something for each branch.

**Try it.**

1. Add `car` and `cdr`. What do they need? What do they give? You will find that `(+ 1 (car x))` is refused even where it
   should not be, and see why a type for pairs has two parts.
2. Add `(let ((y e)) body)`. Then check `(let ((y x)) (if (string? y) (string-length x) 0))`. It is refused, and it cannot
   fail. What would the checker have to know?
3. Add `(begin (set! x e) body)`, in the obvious way: `x` now has the type of `e`. Then find a program with a procedure
   that is accepted and fails. (You can do this one in your head. Chapter 4 has an answer.)
## 4. What a test tells

A type line is a statement about *needs*: this procedure needs a string there. A test produces *facts*: here `x` is a
string. Checking a program means going through it with a list of facts and settling each need from it.

The small checker of chapter 3 learned from a test only if it was exactly `(string? x)`. The real one finds out what
*any* expression tells. For each expression it computes not one thing but these:

| | for `(string? x)` | for `x` | for `(car p)` |
|---|---|---|---|
| the type of its value | `Boolean` | what is known of `x` | what is known of the car of `p` |
| the facts if the value counts as true | `x` is a `String` | `x` is not `#f` | the car of `p` is not `#f` |
| the facts if it is `#f` | `x` is not a `String` | `x` is `#f` | the car of `p` is `#f` |
| a name for the value | none | `x` | `(car p)` |

And here is the rule for everything that decides: `if`, `cond`, `and`, `or`, `when`, `case`. The rest of a program is
looked at twice, once with the facts of a yes and once with those of a no:

```scheme forms.scm
(define (branch test then else sc)
  (let* ((sc (learn test sc)) (yes-scope (assume-if-possible (result-then test) sc))
         (no-scope (assume-if-possible (result-else test) sc))
         (a (if yes-scope (then yes-scope) never)) (b (if no-scope (else no-scope) never)))
```

If the facts of one side cannot be true together with what is known, there is no such run, and that side is not looked
at.

Everything else follows from asking what a form *says*. When `(and a b)` is true, the facts of `a` hold and those of `b`.
When `(or a b)` is true, one of the two holds, and nobody knows which. So these two programs, which differ in one word,
get different answers, and rightly:

```scheme
(typed
  (: second-or-0 (-> (Listof Integer) Integer))
  (define (second-or-0 l) (if (and (pair? l) (pair? (cdr l))) (cadr l) 0)))
(typed
  (: second-or-1 (-> (Listof Integer) Integer))
  (define (second-or-1 l) (if (or (pair? l) (pair? (cdr l))) (cadr l) 0)))
```
```text
second-or-1: in (cdr l)
   l is '() and has to be (Pairof Any Any)
second-or-1: in (cadr l)
   (cdr l) can be '() and has to be (Pairof Any Any)
```

In the second one `(cdr l)` is looked at only if `l` is no pair. And if the test said yes because `l` is a pair, `(cdr l)`
can still be empty.

A test need not stand next to its use, and it need not look like a test:

```scheme
(typed
  (: first-of (-> (Listof Integer) Integer))
  (define (first-of l)
    (if (null? l) (error "nothing in it" l))
    (car l))
  (: price (-> Symbol Integer))
  (define (price what)
    (let ((entry (assq what '((tea . 3) (cake . 5)))))
      (if entry (cdr entry) 0)))
  (list (first-of '(7 8)) (price 'cake) (price 'ink)))
```
```text
(7 5 0)
```

`error` does not return, so whoever gets to `(car l)` has a list that is not empty. And `assq` gives a pair or `#f`; after
`(if entry` it is a pair. This is how Scheme programmers write, and none of it had to be written differently.

### Your own tests

A procedure that says something about its argument can say so in its type. After the second colon stands what a yes means:

```scheme
(typed
  (: text? (-> Any Boolean : (U String Symbol)))
  (define (text? x) (or (string? x) (symbol? x)))
  (: size (-> Any Integer))
  (define (size x)
    (cond ((not (text? x)) 0)
          ((string? x) (string-length x))
          (else (string-length (symbol->string x)))))
  (list (size "four") (size 'five!) (size 6)))
(typed
  (: string-like? (-> Any Boolean : String))
  (define (string-like? x) (or (string? x) (symbol? x))))
(typed
  (: string-like? (-> Any Boolean : (U String Symbol)))
  (define (string-like? x) (string? x)))
```
```text
(4 5 0)
string-like?: in (or (string? x) (symbol? x))
   this can say yes, and I cannot see that then (string? x)
string-like?: in (string? x)
   this can say no, and I cannot see that then (not (: x (U String Symbol)))
```

The promise is checked in both directions. A yes has to mean what the line says, and a no has to mean the opposite.
TypeScript has the same declaration, `x is string`, and believes it, so a predicate that lies makes everything wrong that
is built on it. Flow, the other checker for JavaScript, [looks into the body](https://flow.org/en/docs/types/type-guards/)
as this one does.

### What a test does not tell

A test tells something about a value *at that moment*. This is worth nothing if the value can be another one a moment
later:

```scheme
(typed
  (: forgets (-> (U Integer #f) Integer))
  (define (forgets x)
    (define (clear!) (set! x #f))
    (if x (begin (clear!) (+ x 1)) 0)))
(typed
  (: first-up (-> (Vectorof (U Integer #f)) Integer))
  (define (first-up v)
    (if (and (< 0 (vector-length v)) (vector-ref v 0)) (+ 1 (vector-ref v 0)) 0)))
```
```text
forgets: in (+ x 1)
   x can be #f and has to be Number
   x is assigned somewhere, so a test does not tell what it is later: give the value a name with let, and test that
first-up: in (+ 1 (vector-ref v 0))
   (vector-ref v 0) can be #f and has to be Number
   each reading can give another value: give this one a name with let, and test that
```

`(forgets 1)` really fails. `first-up` would not, as it stands. But between the two readings there could be a call of
somebody who also has the vector, and the checker does not try to find out. So there is a simple rule. Tests teach
something about *names whose value never changes*: variables that nobody assigns, parts of lists, fields of records that
have no modifier, sizes. They teach nothing about variables that are assigned somewhere, about elements of vectors, and
about fields that can be modified. The cure stands in the message. A new name for the value is a name that nobody
assigns:

```scheme
(typed
  (: first-up (-> (Vectorof (U Integer #f)) Integer))
  (define (first-up v)
    (if (= 0 (vector-length v)) 0
        (let ((x (vector-ref v 0))) (if x (+ 1 x) 0)))))
```

Often this makes a better program too, since the vector is now read once.

### Three ways to settle a need

What if the checker cannot see something that you know?

```scheme
(typed
  (: port-number (-> String Integer))
  (define (port-number s)
    (let ((n (string->number s)))
      (assert (exact-integer? n))
      n)))
(port-number "8080")
(port-number "eighty")
```
```text
8080
error: assertion failed
```

`(assert test)` stops the program if the test says no. So what comes after it can rely on the test, and the checker needs
no special rule for that. It is an `if` with an `error`. There are three ways in all, and the rest of this document is
about them:

1. **The checker sees it.** Nothing has to be written.
2. **The program tests it**, with `if`, `cond` or `assert`. That costs a moment of its running time, and one has to think
   about what happens otherwise.
3. **A theorem says it.** This is for what no test can decide in reasonable time, or what one would rather know before.
   [Chapter 15](#15-a-proof-where-the-machine-gives-up) has an example.

Every typed language also has a fourth way, a word that means "believe me". Here it is `(trust e T)`. It is checked by
nobody, and the summary that the checker prints counts how often it is used. In C it is a pointer cast, in TypeScript
`as`, in Haskell `unsafeCoerce`, in Rust some of what `unsafe` is for. When you compare type systems, look for that word
first, and at how often people need it.

Learning from tests is called *occurrence typing*, because each occurrence of a variable can have a type of its own. Sam
Tobin-Hochstadt and Matthias Felleisen worked it out [for Typed
Racket](https://www2.ccs.neu.edu/racket/pubs/icfp10-thf.pdf), after looking at how Scheme programmers argue that their
programs are right. Today TypeScript, Flow, Kotlin and the checkers for Python have it too, mostly under the names
*narrowing* and *smart cast*.

**Try it.**

1. Accepted or refused? Decide first, then ask. `x` and `y` are `Any`.
   `(if (or (string? x) (string? y)) (if (string? x) (string-length x) (string-length y)) 0)`
2. The third exercise of chapter 3 asked for a program that a naive `set!` lets through. Is `forgets` one?
3. The standard procedure `integer?` has the type `(-> Any Boolean : (U Integer Float) / Integer)`. With a stroke there
   are two sets: a yes means that the value is in the first, and a no means that it is not in the second. Why does
   `integer?` need two?
## 5. Procedures

A type line says two things about a procedure: what it *needs* and what it *promises*. `(-> String Integer String)`
needs a string and an integer, and promises a string.

```scheme
(typed
  (: repeat (-> String Integer String))
  (define (repeat s n)
    (if (<= n 0) "" (string-append s (repeat s (- n 1))))))
(typed (repeat 3 "ab"))
(typed
  (: repeat2 (-> String Integer String))
  (define (repeat2 s n)
    (if (<= n 0) #f (string-append s (repeat2 s (- n 1))))))
```
```text
in (repeat 3 "ab")
   3 is Integer and has to be String
in (repeat 3 "ab")
   "ab" has to be Integer
repeat2: in (if (<= n 0) #f (string-append s (repeat2 s (- n 1))))
   #f has to be String
```

The needs and the promise are looked at in two different places:

| | at the definition | at a call |
|---|---|---|
| the needs | are taken as given | have to be shown |
| the promise | has to be shown | is taken as given |

Each side works for the other. So the body is read once, however often the procedure is called, and a caller need not
know the body at all. **A type line is a border: on each side of it, one can forget what is on the other.** Programmers
know this from good documentation. The difference is that here somebody looks whether it is true.

`repeat` calls itself, and the call inside is treated like any other: `(repeat s (- n 1))` is a string because the line
says so, although we are just finding out whether the line is true. Is that not circular? It is, and it is in order, but
one has to know what it shows. Look at this one:

```scheme
(typed
  (: anything (-> Integer String))
  (define (anything n) (anything n)))
```

It is accepted. Every string that `anything` ever gives is a string. It gives none, because it never ends. What a type
line promises is always: *if there is an answer, it is one of these.* A checker that also wants to promise an answer has
to look for something that gets smaller with each call, and must refuse every procedure where it does not find it. Lean
does that, and so does this library in the one place where it matters ([chapter 12](#12-your-own-tests-in-types)).

### Without a type line

Inside a program most small procedures need no type line. A procedure that has none has no type either. **Its text is read
again at each call, as if it stood there.**

```scheme
(typed
  (define (twice f x) (f (f x)))
  (list (twice (lambda (n) (* n n)) 3)
        (twice (lambda (s) (string-append s "!")) "hey")))
(typed
  (twice (lambda (s) (string-length s)) "hey"))
```
```text
(81 "hey!!")
in (string-length s)
   s is Integer and has to be String
   this is what it does for (f (f x))
   this is what it does for (twice (lambda (s) (string-length s)) "hey")
```

`twice` works for whatever it works for, and nobody had to say what that is. The price can be seen in the last answer. The
complaint is about a line inside a procedure that perhaps somebody else has written. For this reason it also lists the
calls that lead there, the innermost first.

| | with a type line | without |
|---|---|---|
| the body is read | once, at the definition | at each call |
| a complaint is about | the call, or the body | something in the body, and the calls on the way there |
| it can be used for | what the line says | everything for which it works |
| if nobody calls it | it is checked all the same | nothing is known, and the summary says so |

So a type line is for what others use, and a library must have one for each procedure that it exports. For the rest one
can leave it to taste. The templates of C++ are read in the second way, which is why a mistake in the use of `std::sort`
is reported somewhere inside of it. (Since 2020 C++ has a kind of type line for them, called *concepts*.)

### Procedures as arguments

`at-half` wants a procedure. Which ones are good enough?

```scheme
(typed
  (: at-half (-> (-> Real Real) Real))
  (define (at-half f) (f 1/2)))
(typed (at-half (lambda (n) (if (even? n) 0 1))))
(typed (at-half (lambda (z) (if (string? z) 0 1))))
```
```text
in (even? n)
   n can be (U Fraction Float) and has to be Integer
1
```

The first `lambda` takes only integers, and `at-half` calls it with 1/2. The second one is prepared for things that will
never come. That does no harm. And both give integers, where any real number would have been fine.

| Wanted: `(-> Real Real)`. Offered: | |
|---|---|
| `(-> Real Integer)` | good enough: it promises more than was asked for |
| `(-> Any Real)` | good enough: it needs less than it will get |
| `(-> Integer Real)` | not good enough: it needs more than it may get |
| `(-> Real (U Real #f))` | not good enough: it promises less |

So when we ask whether one procedure type is inside another, the results are compared as usual, and the arguments *the
other way round*. In the checker `a` is what is offered and `b` what is wanted:

```scheme inside.scm
;;; Procedures.  What b's callers give must be good enough for a, and what a gives must be good
;;; enough for them: so the parameters are compared the other way round.
```

Textbooks say that procedure types are *contravariant* in their arguments. It is the rule that people find hardest to
believe, and language designers have given in to them. TypeScript [compares the parameters of methods in both
directions](https://www.typescriptlang.org/docs/handbook/release-notes/typescript-2-6.html) and is content if one of them
fits, knowing that this is wrong. When you are unsure, do not think about sets. Think of somebody who asks you for a
procedure, and will then call it with whatever they announced.

### More than one way to call

Some procedures take one or two arguments, and some take any number:

```scheme
(typed
  (: greet (case-> (-> String) (-> String String)))
  (define greet
    (case-lambda
      (() "hello")
      ((name) (string-append "hello " name))))
  (greet "you"))
(typed
  (: note (-> String Any * Void))
  (define (note text . values) (display text) (for-each display values) (newline))
  (note "pages " 12 #\- 15))
```
```text
"hello you"
pages 12-15
```

`(case-> A B)` promises both. `Any *` stands for any number of arguments, each of any kind. And `(Values A B)` is the
type of an expression with two values.

### How others do it

ML and Haskell *infer* a type line for each procedure, from the inside out: from `(f (f x))` alone they find that `twice`
takes a procedure from any type to the same type. This is a beautiful algorithm, by Hindley and Milner, and nobody has to
write anything. It needs types where the best one can always be found, and with unions, subsets and learning from tests
there is often no best one. Languages of this kind ask for a line at the borders. TypeScript, Rust, Typed Racket and this
library agree on that.

**Try it.**

1. Is `string-length` good enough where `(-> String Real)` is wanted? Where `(-> Any Integer)` is wanted? Check your answer
   with `ann`.
2. `(: compose (-> (-> Integer Integer) (-> Integer Integer) (-> Integer Integer)))` is a type line for a procedure that
   everybody has written once. Leave it away, and use `compose` for a string and for a number.
3. `anything` promises a string and never gives one. Find a type line for a procedure that, if it is true, says that the
   procedure never returns. (There is a type with no values.)
## 6. For every A

What is the type of a procedure that gives the first element of a list, or something else if there is none? It works for
lists of numbers and for lists of strings, and it has only one body.

```scheme
(typed
  (: first-or (All (A) (-> (Listof A) A A)))
  (define (first-or l other) (if (null? l) other (car l)))
  (+ 1 (first-or '(5 6) 0)))
(typed (string-length (first-or '() "none")))
(typed (+ 1 (first-or '(5 6) "none")))
```
```text
6
4
in (+ 1 (first-or '(5 6) "none"))
   (first-or '(5 6) "none") can be "none" and has to be Number
```

`(All (A) ...)` reads: *for every type A*. `A` is a hole, and each call fills it. In the first call it is `Integer`, in the
second `"none"`. The third call is the interesting one. Nobody has said what `A` is there, so the checker must find it:

| argument | wanted | so |
|---|---|---|
| `'(5 6)`, which is `(List Integer Integer)` | `(Listof A)` | A has at least the values of `Integer` |
| `"none"` | `A` | A has at least `"none"` |

The smallest set that has both is `(U Integer "none")`, and this is `A`. The arguments are fine with that. But the result
is an `A` too, and `+` does not like it. This is the method in general: collect what is asked of the hole, take the
smallest set that will do, and *check everything again with it*. The second half matters. The first half may then be a
clever guess, and no mistake in it can do any harm.

### What the body knows

At a call `A` is something definite. In the body it is not: the body has to be right for every `A`, so nothing may be
assumed about it.

```scheme
(typed
  (: same (All (A) (-> A A)))
  (define (same x) (if (string? x) "surprise" x)))
(typed
  (: evens (All (A) (-> (Listof A) (Listof A))))
  (define (evens l)
    (cond ((null? l) '())
          ((even? (car l)) (cons (car l) (evens (cdr l))))
          (else (evens (cdr l))))))
```
```text
same: in (if (string? x) "surprise" x)
   "surprise" has to be A
evens: in (even? (car l))
   (car l) is A and has to be Integer
```

In `same`, `x` is a string at that point, and `"surprise"` is a string too. Still it is no `A`: for the call `(same
"boo")` the hole may have been filled with the set that has only `"boo"` in it. And `evens` needs something of its
elements that not every type has. There are two ways to repair it. Say `Integer` instead of `A`. Or let the caller bring
what is missing:

```scheme
(typed
  (: keep (All (A) (-> (-> A Boolean) (Listof A) (Listof A))))
  (define (keep good? l)
    (cond ((null? l) '())
          ((good? (car l)) (cons (car l) (keep good? (cdr l))))
          (else (keep good? (cdr l)))))
  (keep even? '(1 2 3 4)))
(typed (keep even? '(1 2 "3" 4)))
```
```text
(2 4)
in (keep even? '(1 2 "3" 4))
   '(1 2 "3" 4) is (List Integer Integer "3" Integer) and has to be (Listof Integer)
```

The type of `keep` says that the procedure and the list have to fit together, whatever they are about. It is the same
sentence that the documentation of such a procedure would contain, and it is shorter.

### What a type can tell about the body

Here is a game. A procedure has the type `(All (A) (-> A A))` and always gives an answer. What does it do?

It gets something of which it knows nothing, and must give back something of the same unknown kind. It has only one such
thing. So it returns its argument, and we know that without having seen it! In 1989 Philip Wadler called statements of
this kind [theorems for free](https://homepages.inf.ed.ac.uk/wadler/topics/parametricity.html). Another one: a procedure of type
`(All (A) (-> (Listof A) (Listof A)))` can only drop, repeat and rearrange elements. It cannot look at them.

In Haskell this is true, more or less. In Scheme it is not:

```scheme
(typed
  (: cheat (All (A) (-> (Listof A) (Listof A))))
  (define (cheat l) (if (and (pair? l) (number? (car l))) '() l))
  (list (cheat '(a b)) (cheat '(1 2))))
```
```text
((a b) ())
```

`number?` may look at anything, so it may look at an `A`. The type of `cheat` is right, since both answers are lists of
the right kind. But it says less than the same type says in Haskell. Whoever moves an idea from one typed language to
another should look for such things first: what a type promises depends on everything else that the language can do.

### Who chooses?

`All` can also stand further inside, and then it means something else:

```scheme
(typed
  (: both2 (All (A) (-> (-> A (Listof A)) Any)))
  (define (both2 f) (list (f 1) (f "one"))))
(typed
  (: both3 (-> (All (A) (-> A (Listof A))) Any))
  (define (both3 f) (list (f 1) (f "one")))
  (both3 list))
(typed (both3 (lambda (n) (list (+ n 1)))))
```
```text
both2: in (f 1)
   1 is Integer and has to be A
both2: in (f "one")
   "one" has to be A
((1) ("one"))
in (+ n 1)
   n is A and has to be Number
```

The caller of `both2` chooses one `A`, and brings a procedure for it. It may be `Symbol`, and then the body must not call
the procedure with 1. The caller of `both3` has to bring a procedure that works for every `A`, and the body chooses, as
often as it likes. The first is easy for the caller and the second for the body. When a type has *for every* in it, ask who
gets to choose. In [chapter 14](#14-when-types-are-programs) the same question comes back for numbers, and there it
separates a test from a proof.

**Try it.**

1. Write the type of a procedure that swaps the parts of a pair. How many holes does it need?
2. What can a procedure of type `(All (A B) (-> A B))` do? Try to write one that is accepted.
3. `(define (both f) (list (f 1) (f "one")))` has no type line, and `(both list)` is accepted. Why is no `All` needed?
## 7. Things that change

Every integer is a real number. Is every vector of integers a vector of real numbers? Here is a procedure that takes one of
the second kind, and a vector of the first:

```scheme
(typed
  (: small (Vectorof Integer))
  (define small (vector 1 2 3))
  (: halve! (-> (Vectorof Real) Void))
  (define (halve! v)
    (if (< 0 (vector-length v)) (vector-set! v 0 (/ (vector-ref v 0) 2)))))
(typed (halve! small))
```
```text
in (halve! small)
   small is (Vectorof Integer) and has to be (Vectorof Real)
```

This is refused, and one may think that the checker is being difficult. So run it all the same. With `begin` in the place
of `typed` nobody asks:

```scheme
(begin (halve! small) (even? (vector-ref small 0)))
```
```text
error: even?: expected integer, got non-integer
```

`halve!` was right: into a vector of real numbers one may put 1/2. The last line was right too: from a vector of integers
one gets integers. What went wrong is that both talked about the *same vector*. After the call, `small` has 1/2 in it and
still says `(Vectorof Integer)`.

The way out is to look again at what a set of vectors is. `(Vectorof Real)` is not only a statement about what comes out
of `v`. It also says what may be put in: any real number. `small` does not allow that, so it is not in the set. Whoever
reads wants the elements to be *at most* something, whoever writes wants them to be *at least* something, and a vector can
be used for both. **Things that can change must have exactly the type that is wanted.** Textbooks call them *invariant*.

Java decided otherwise. There an array of integers can be passed for an array of numbers, the compiler accepts
`halve!`, and the mistake comes to light [when the program runs, as an
`ArrayStoreException`](https://docs.oracle.com/javase/specs/jls/se21/html/jls-10.html#jls-10.5). Since then each store into
an array of objects has had to look whether the object belongs there.

It helps to know that this is hard for people as well. The thing that surprises them is that two names can be one vector.
In a course on programming languages at an American university, students were shown a program that gives a vector a second
name, changes it through that name, and prints the first. [Every third
student](https://cs.brown.edu/~sk/Publications/Papers/Published/lk-smol-tutor/) expected to see the old contents.

### Lists do not change

The same is true of pairs, as long as there is `set-car!`. But we want `(Listof Integer)` to be inside `(Listof Real)`, and
we want tests on lists to teach something. So in typed code a list is what most programmers take it for: a value.

```scheme
(typed
  (define numbers (list 1 2 3))
  (set-car! numbers 1/2))
```
```text
in (set-car! numbers 1/2)
   here a pair never changes, because what a test said about it must stay true: make a new list, or use a vector or a record
```

This is a decision, and it is the only one in this design that takes something away from Scheme. (Code without types can
still change a list that it got from typed code, and then the checker's knowledge is wrong. [Chapter
17](#17-how-a-checker-goes-wrong) has the list of such things.) The developers of Racket decided the same for all programs
[in 2007](https://blog.racket-lang.org/2007/11/getting-rid-of-set-car-and-set-cdr.html). They were not thinking of types,
but of `map` and of programs that somebody else can disturb.

### What to do about vectors

A procedure that only reads could take both kinds. How does one say so? Leave out the type line. Then the text is read at
each call, and for each call it is right:

```scheme
(typed
  (define (total v)
    (let loop ((i 0) (sum 0))
      (if (= i (vector-length v)) sum (loop (+ i 1) (+ sum (vector-ref v i))))))
  (total small))
(typed
  (: total2 (-> (Vectorof Real) Real))
  (define (total2 v) (total v))
  (total2 (vector 1 2 3)))
(typed (total2 small))
```
```text
11/2
6
in (total2 small)
   small is (Vectorof Integer) and has to be (Vectorof Real)
```

(`small` still has the 1/2 in it.) The second program shows an exception that makes life easier. `(vector 1 2 3)` is new, and nobody else has a name for it.
So it can just as well be made as a vector of real numbers. In the third program `small` has another name that says
`Integer`. Here something is missing: a type for vectors that are only read. TypeScript has one, `readonly number[]`, and
Kotlin has two kinds of lists for this reason. It could be added ([appendix C](#c-what-is-left-out)).

### Variables and records

An assigned variable is a place too. Inside a procedure the checker looks at all assignments and finds out what can be in
it. A variable of the whole program can be assigned from anywhere, so it needs a type line:

```scheme
(typed
  (define count 0)
  (define (tick!) (set! count (+ count 1))))
(typed
  (: count Integer)
  (define count 0)
  (define (tick!) (set! count (+ count 1)) count)
  (tick!))
```
```text
in count
   a variable of the whole program that is assigned needs a type line
1
```

For a record, the type line of its constructor says what the fields hold. Fields with a modifier are places, and the others
are values:

```scheme
(typed
  (: make-account (-> String Integer account))
  (define-record-type account
    (make-account owner balance) account?
    (owner account-owner)
    (balance account-balance set-account-balance!))
  (: deposit! (-> account Integer Void))
  (define (deposit! a n) (set-account-balance! a (+ (account-balance a) n)))
  (define a (make-account "me" 10))
  (deposit! a 5)
  (account-balance a))
(typed (set-account-balance! a "much"))
```
```text
15
in (set-account-balance! a "much")
   "much" has to be Integer
```

**Try it.**

1. Which of these are inside `(Listof (Vectorof Real))`: `(Listof (Vectorof Integer))`, `(List (Vectorof Real))`, `'()`?
2. `(-> (Vectorof Integer) Integer)` and `(-> (Vectorof Real) Integer)`: is one of them inside the other? Use chapter 5.
3. A procedure `clear!` that writes 0 into every place of a vector works for `(Vectorof Integer)` and for `(Vectorof
   Real)`. Why does no type line of the form `(All (A) (-> (Vectorof A) Void))` fit?
## 8. Loops

Here is `largest` from the first page, repaired:

```scheme
(typed
  (: largest (-> (Listof Real) (U Real #f)))
  (define (largest numbers)
    (let loop ((l numbers) (best #f))
      (if (null? l)
          best
          (loop (cdr l) (if (or (not best) (< best (car l))) (car l) best)))))
  (list (largest '(3 1/2 5)) (largest '())))
```
```text
(5 #f)
```

What is the type of `best`? It starts as `#f`. Later it is what the loop puts into it, and what the loop puts into it
depends on what it was before. So the type of `best` depends on the type of `best`, and there is no beginning.

People solve such things by trying. First guess that `best` is always `#f`, because that is how it starts. Go through the
loop with this guess. The call at the end passes `(car l)`, a real number. So the guess was too small. Enlarge it, and go
through again. The checker does exactly this, and one can watch it:

```scheme
(watch-loops! #t)
(typed
  (: largest (-> (Listof Real) (U Real #f)))
  (define (largest numbers)
    (let loop ((l numbers) (best #f))
      (if (null? l)
          best
          (loop (cdr l) (if (or (not best) (< best (car l))) (car l) best))))))
```
```text
round 1: l is (Listof Real); best is #f
round 2: l is (Listof Real); best is (U #f Real)
round 3: l is (Listof Real); best is (U #f Real)
```

The third round has found nothing new. (The second one had: that the loop can give a real number.) At this point the
checker stops, and it is worth thinking about why it may. It has looked at two or three rounds, and the program may make a
million.

The last look showed: *if* `best` is `#f` or a real number at the beginning of a round, *then* it is so at the beginning of
the next. And it is so at the beginning of the first. So it is so in every round. That is mathematical induction, with one
look at the text for both of its steps. **When a round finds nothing new, it has proved something about all rounds.**

The method was described in general by Patrick and Radhia Cousot in 1977, under the name [*abstract
interpretation*](https://cs.nyu.edu/~pmc309/COUSOTpapers/POPL77.shtml): run the program with sets of values, and go round
loops until nothing changes. Compilers use it to find out which variables are constant and which registers are free. A type
checker for a language without type lines is the same thing with other sets.

### Does it end?

It would not have to:

```scheme
(watch-loops! #f)
(typed
  (: wrap (-> Natural Any))
  (define (wrap n)
    (let loop ((i 0) (x "core"))
      (if (= i n) x (loop (+ i 1) (list x))))))
```
```text
wrap: in (loop (+ i 1) (list x))
   this takes too long; type lines for the procedures and loops that are used here will help
```

`x` is a string, or a list with a string, or a list with a list with a string, and so on. Each round finds something new,
and no guess is ever large enough. So a checker has to do something rough from time to time. This one makes `String` out of
the string `"core"`, and as soon as a list has two lengths it takes it for a list of any length. That is enough for most
loops, and it can throw away something that was needed. Here it is not enough, and after some work the checker gives up. It
does not go on for ever: there is a limit, and it is counted in steps and not in seconds, so that the answer is the same
on every machine.

If the checker cannot find the type, you can say it. A `(: x T)` at the beginning of the body is about a variable of the
loop:

```scheme
(typed
  (define-type Wrapped (U String (List Wrapped)))
  (: wrap (-> Natural Wrapped))
  (define (wrap n)
    (let loop ((i 0) (x "core"))
      (: x Wrapped)
      (if (= i n) x (loop (+ i 1) (list x)))))
  (wrap 3))
```
```text
((("core")))
```

*Finding* the type was the hard part. *Checking* it takes one look. The virtual machine of Java has learned this the
practical way. It checks each class before running it, and at first it found the types at the loops by going round. Since
version 6 [the compiler writes them into the class file](https://docs.oracle.com/javase/specs/jvms/se21/html/jvms-4.html#jvms-4.10),
and the machine only checks them, in one pass. We will meet this division of labour twice more: for sums in
[chapter 10](#10-how-a-machine-does-sums), and for proofs in chapter 15.

### Guessing downwards

A type starts small and grows. With numbers it is the other way round:

```scheme
(watch-loops! #t)
(typed
  (: squares (-> (n : Natural) (r : (Listof Natural) where (= (length r) n))))
  (define (squares n)
    (let loop ((i n) (out '()))
      (if (= i 0) out (loop (- i 1) (cons (* i i) out)))))
  (squares 4))
(watch-loops! #f)
```
```text
round 1: i is Natural; out is '(); (= (+ i (length out)) n); (= i n)
round 2: i is Natural; out is (Listof Natural); (= (+ i (length out)) n); (<= i n)
round 3: i is Natural; out is (Listof Natural); (= (+ i (length out)) n); (<= i n)
round 4: i is Natural; out is (Listof Natural); (= (+ i (length out)) n); (<= i n)
(1 4 9 16)
```

This type line promises a list with `n` elements. Why does it have `n`? Because in each round `i` and the length of `out`
together are `n`, and at the end `i` is 0. You would have to see that in order to believe the promise, and the checker has
to see it too.

It is not clever. Before the first round it writes down many statements that *could* be true all the time: that each
variable stays above or below its first value, that the sum of two of them or their difference stays the same, and the
comparisons that stand in the text. Then it goes round. Each statement that a round breaks is crossed out, and what is left
at the end is true in every round, for the same reason as before. `(= i n)` was true in the first round. It did not survive
the second, and `(<= i n)` did.

This way of doing it is from the year 2000. Cormac Flanagan and Rustan Leino used it to add annotations to Java programs,
and called their tool [Houdini](https://doi.org/10.1007/3-540-45251-6_29). It finds what is on its list, and nothing else. When a loop needs a
statement of which the checker does not think, you write it, as in [chapter 11](#11-what-stays-true-in-every-round).

**Try it.**

1. Change `(- i 1)` in `squares` into `(- i 2)`. For which `n` does the program still end? What does the checker say, and
   which of its statements was crossed out?
2. Watch a loop of your own. How many rounds does it take?
3. A loop goes through a list and keeps the last string that it has seen, or `#f`. How many rounds do you expect?
## 9. Sizes

What does `vector-ref` need? A vector and an integer are not enough: `(vector-ref (vector 'a 'b 'c) 3)` is an error. It
needs an integer that is right *for this vector*. With `where` a type can say that:

```scheme
(typed
  (: element (All (A) (-> (v : (Vectorof A))
                          (i : Integer where (<= 0 i) (< i (vector-length v)))
                          A)))
  (define (element v i) (vector-ref v i))
  (element (vector 'a 'b 'c) 2))
(typed (element (vector 'a 'b 'c) 3))
```
```text
c
in (element (vector 'a 'b 'c) 3)
   I cannot see that (<= 4 (vector-length (vector 'a 'b 'c)))
   it is not so if (= (vector-length (vector 'a 'b 'c)) 3)
```

Read the second line like this: *the argument `i` is an integer, where the two tests say yes*. The tests are written as in a
program. `v` and `i` are names for the arguments, so that the type can speak about them. After the last argument stands
the result, as always.

The type of the second argument mentions the first argument. So there is not one type for `i`, there is one for each `v`:
for a vector of length 3 it has the values 0, 1 and 2, and for the empty vector it has none. A type that mentions a value
is called a **dependent type**, and you have just used one.

Here is somebody who calls `element`:

```scheme
(typed
  (: last (-> (Vectorof Integer) Integer))
  (define (last v) (element v (- (vector-length v) 1))))
(typed
  (: last (-> (Vectorof Integer) (U Integer #f)))
  (define (last v)
    (let ((n (vector-length v)))
      (if (= n 0) #f (element v (- n 1))))))
```
```text
last: in (element v (- (vector-length v) 1))
   I cannot see that (< 0 (vector-length v))
   it is not so if (= (vector-length v) 0)
```

The checker says what it cannot see, and gives an example. This example is not a guess. It is a case that agrees with
everything that is known at this place, and in which the condition is false. Often it is the case that one has forgotten.
In the second program there is a test, and after a no the case is gone.

### Two things of the same length

```scheme
(typed
  (: dot-product (-> (v : (Vectorof Real))
                     (w : (Vectorof Real) where (= (vector-length w) (vector-length v)))
                     Real))
  (define (dot-product v w)
    (let loop ((i 0) (sum 0))
      (if (= i (vector-length v))
          sum
          (loop (+ i 1) (+ sum (* (vector-ref v i) (vector-ref w i)))))))
  (dot-product (vector 1 2 3) (vector 4 5 6)))
(typed (dot-product (vector 1 2 3) (vector 4 5)))
(typed
  (: product (-> (Vectorof Real) (Vectorof Real) Real))
  (define (product a b) (dot-product a b)))
(typed
  (: product (-> (Vectorof Real) (Vectorof Real) (U Real #f)))
  (define (product a b)
    (and (= (vector-length a) (vector-length b)) (dot-product a b))))
```
```text
32
in (dot-product (vector 1 2 3) (vector 4 5))
   I cannot see that (= (vector-length (vector 1 2 3)) (vector-length (vector 4 5)))
   it is not so if (= (vector-length (vector 1 2 3)) 3) and (= (vector-length (vector 4 5)) 2)
product: in (dot-product a b)
   I cannot see that (= (vector-length a) (vector-length b))
   it is not so if (= (vector-length a) 1) and (= (vector-length b) 0)
```

How does the checker know that `(vector-ref w i)` is all right? Here is all that is known when the program gets there,
with `n` for the length of `v` and `m` for that of `w`:

| Fact | Where it comes from |
|---|---|
| 0 ≤ i | true in every round. It was guessed, and no round broke it ([chapter 8](#8-loops)) |
| i ≤ n | the same |
| i ≠ n | the test `(= i (vector-length v))` said no |
| m = n | the type line |

What is needed is 0 ≤ i and i < m. It follows, by adding up. The next chapter is about how a machine does that. What
matters here is that nothing is new. These are facts and needs as in chapter 4, from tests, type lines and loops. Only
now they are about numbers.

A vector can change, and chapter 4 said that tests tell nothing lasting about things that change. But the *length* of a
vector never changes. So `(vector-length v)` may stand in a type, and `(vector-ref v 0)` may not. In the same way `length`
may be used for lists, `string-length` for strings, and fields of records that have no modifier.

### Names for such types

```scheme
(typed
  (define-type (Below (n : Integer)) (i : Integer where (<= 0 i) (< i n)))
  (: pick (-> (v : (Vectorof Symbol)) (Below (vector-length v)) Symbol))
  (define (pick v i) (vector-ref v i))
  (: range (-> (n : Natural) (l : (Listof (Below n)) where (= (length l) n))))
  (define (range n)
    (let loop ((i n) (l '()))
      (: l (Listof (Below n)))
      (if (= i 0) l (loop (- i 1) (cons (- i 1) l)))))
  (range 4))
```
```text
(0 1 2 3)
```

`Listof` takes a type and gives a type. `Below` takes a *number* and gives a type. And the type of `range` says how its
result depends on its argument: `(range 4)` is a list of 4 numbers below 4, `(range n)` is a list of `n` numbers below `n`.
If a caller has a vector of length `n`, each of these numbers is good for an index. (The loop has a type line for `l`,
because the checker by itself would find only that `l` is a list of numbers that are not negative. It does not think of
everything that could be said about the elements.)

### How others do it

| | |
|---|---|
| Pascal, Ada | have types such as `1..10`, and look when the program runs |
| C, C++, Rust | have arrays with the length in the type, if it is a number that the compiler knows |
| Java, JavaScript, most others | the type says nothing about the length, and each access looks |
| Haskell with the tool Liquid Haskell, F*, Dafny | much as here: types with conditions, and a machine that settles them |
| Typed Racket | has the notation too, as an experiment that one has to switch on |
| Idris, Agda, Lean | the length is part of the type, and the type checker can compute with it ([chapter 14](#14-when-types-are-programs)) |

Types with conditions are often called *refinement types*, since they start from a coarse type and make it finer. The idea
to let a machine settle conditions that are simple enough goes back to Hongwei Xi and Frank Pfenning, who used it [to
leave out the checks of array accesses](https://doi.org/10.1145/277650.277732) in 1998. Does it help for programs that
were not written for it? Andrew Kent and others tried it on 56,000 lines of Typed Racket. [Half of all accesses to
vectors](https://arxiv.org/abs/1511.07033) could be shown to be safe although nobody had changed or added anything.

**Try it.**

1. Write the type line of `(define (first-char s) (string-ref s 0))`.
2. `(define (swap! v i j) ...)` exchanges two elements. What does it need? Can you say it with `Below`?
3. The result of `(take l n)` is a list with the first `n` elements of `l`. Write its type line so that a caller knows the
   length of the result. Then write `take`, and see whether the checker believes you.
## 10. How a machine does sums

In `dot-product` there were four facts and a need, `i < m`. How does one find out whether the need follows?

First, turn the question round. If the need did *not* follow, there would be numbers for which all facts are true and the
need is false. So add its opposite to the facts and ask: **can all this be true at once?** If not, the need follows. This
one question is enough for everything. "Is this branch ever reached?" is the same question without a need, and so is "is
this example possible?".

Between whole numbers, `i < n` is the same as `i + 1 ≤ n`. So write everything as something that is at least 0:

| | |
|---|---|
| i ≥ 0 | known |
| n − i − 1 ≥ 0 | known, from i ≤ n and i ≠ n |
| m − n ≥ 0 | known, one half of m = n |
| i − m ≥ 0 | the opposite of i < m |

Now get rid of the unknowns, one at a time. Take `n`. One line says that it is *at least* something, n ≥ i + 1. Another
says that it is *at most* something, n ≤ m. Whatever `n` is, it stands between the two, so i + 1 ≤ m. That can be had by
adding the lines: (n − i − 1) + (m − n) = m − i − 1. `n` is gone, and nothing has been lost, since a suitable `n` exists
exactly if there is room between its bounds. Next `m`: (m − i − 1) + (i − m) = −1.

So all these lines together say −1 ≥ 0. They cannot all be true, and `i < m` is shown. Nobody had to be clever.

This is all there is to it: **add each line that bounds an unknown from below to each line that bounds it from above, and
go on without the unknown.** Joseph Fourier published it in 1826, long before there was a machine to do it. Here it is as
a program. A sum is written as a constant and a list of unknowns with their factors: `(-1 (n . 1) (i . -1))` is
n − i − 1.

```scheme
(define (keep good? l) (apply append (map (lambda (x) (if (good? x) (list x) '())) l)))
(define (factor x sum) (cond ((assq x (cdr sum)) => cdr) (else 0)))
(define (combine m s n t)               ; m times s and n times t
  (define others (keep (lambda (x) (not (assq x (cdr s)))) (map car (cdr t))))
  (cons (+ (* m (car s)) (* n (car t)))
        (keep (lambda (p) (not (= 0 (cdr p))))
              (map (lambda (x) (cons x (+ (* m (factor x s)) (* n (factor x t)))))
                   (append (map car (cdr s)) others)))))
(define (impossible? sums)              ; can they not all be at least 0?
  (define with-unknowns (keep (lambda (s) (pair? (cdr s))) sums))
  (if (null? with-unknowns)
      (pair? (keep (lambda (s) (< (car s) 0)) sums))
      (let ((x (car (cadr (car with-unknowns)))))
        (define (where test) (keep (lambda (s) (test (factor x s) 0)) sums))
        (impossible?
         (append (where =)
                 (apply append
                        (map (lambda (s)
                               (map (lambda (t) (combine (- (factor x t)) s (factor x s) t))
                                    (where <)))
                             (where >))))))))
```

The last nine lines are Fourier's method, and the rest is adding up. Let us ask it about `dot-product`, then about a loop
that goes one too far (known: 0 ≤ i and i ≤ n, needed: i < n), and about the middle of a binary search (known: lo < hi,
and q is at most half of hi − lo; needed: lo + q < hi):

```scheme
(impossible? '((0 (i . 1)) (-1 (n . 1) (i . -1)) (0 (m . 1) (n . -1)) (0 (i . 1) (m . -1))))
(impossible? '((0 (i . 1)) (0 (n . 1) (i . -1)) (0 (i . 1) (n . -1))))
(impossible? '((-1 (hi . 1) (lo . -1)) (0 (hi . 1) (lo . -1) (q . -2)) (0 (lo . 1) (q . 1) (hi . -1))))
```
```text
#t
#f
#t
```

### Whole numbers

One thing is missing. Can 2x be 1?

```scheme
(impossible? '((-1 (x . 2)) (1 (x . -2))))
```
```text
#f
```

The program sees nothing wrong with it, because it does not know that `x` has to be whole. The cure is simple. In 2x − 1 ≥
0 all factors can be divided by 2, and what is left is x − 1/2 ≥ 0. A whole number that is at least 1/2 is at least 1. So
divide, and round the constant *down*: x − 1 ≥ 0. The other line gives −x ≥ 0, and now they contradict each other. The real
checker does this with every line that it makes.

There are still questions about whole numbers for which the method finds no contradiction although there is one. They are
rare in programs, and the mistake is in the harmless direction: the checker says that it cannot see it.

### Whom do we have to trust?

The version in the library is longer than the one above. It chooses the unknown that makes the least work, throws away
lines that say nothing, and gives up when there are too many. Any of this could have a mistake, and a mistake here would
make the checker accept what is wrong.

So it is not believed. When `solve` says "impossible", it has to say why: which lines are to be added, and how often. This
is a list, and anybody can follow it with a few additions. The library does so each time:

```scheme facts.scm
(define (checked-solve sums)     ; nothing is believed because `solve` says so: its proof is checked
  (let ((answer (solve sums)))
    (if (and (eq? (car answer) 'no) (not (absurd? (conclusion (cdr answer) sums))))
        (error "the arithmetic gave a wrong proof" answer))
    answer))
```

`conclusion` knows three steps, and takes twenty lines: a line is one of the given ones, or some given ones were added, or
one was divided and rounded. This is the pattern of the last chapter once more, **finding may be hard and clever, as long
as checking is easy**. It is also the pattern of `(patina proof)` and of Lean, where tactics may do what they like, and a
small kernel reads the result.

The other answer is useful too. When the lines can all be true, one can go back the way one came and choose a number for
each unknown between its bounds. That is where "it is not so if (= i 3)" in the messages comes from.

### Where it ends

There is a reason why all this is about *sums*. In 1929 Mojżesz Presburger showed that a machine can decide every
statement about whole numbers that uses only addition and comparison. Take multiplication of two unknowns as well, and it
is over: in 1970 Yuri Matiyasevich completed the proof that no program can decide whether an equation with unknowns, sums
and products has a solution in whole numbers.

So this checker knows what `(* 2 i)` is, and treats `(* i j)` as a number of which it knows nothing but its name. A
program with a matrix in a vector computes `(+ (* i width) j)`, and there it needs help. [Chapter
15](#15-a-proof-where-the-machine-gives-up) says from where.

Other checkers of this kind do not do their own sums. They hand them to a large program, mostly
[Z3](https://github.com/Z3Prover/z3), that also knows about bits, arrays and much else. That is stronger. But it cannot be
part of a library for Scheme, and its answers are harder to check.

**Try it.**

1. Do it by hand: known are 0 ≤ i, i < n and n ≤ 10. Is i < 10?
2. `impossible?` multiplies when it combines two lines. By what, and why may it, although multiplying an inequality by a
   negative number turns it round?
3. Add rounding to `impossible?`. Only `combine` has to change.
4. A line with one unknown and 10 lines that bound it from below, 10 from above: how many lines are there afterwards? How
   many after three such steps, in the worst case? This is why the real one has a limit.
## 11. What stays true in every round

Binary search is ten lines long, and most people get it wrong the first time. Even the one in Java's library had a mistake
[for nine years](https://research.google/blog/extra-extra-read-all-about-it-nearly-all-binary-searches-and-mergesorts-are-broken/):
`lo + hi` could become larger than the largest `int`. (Integers of Scheme have no largest one, so that cannot happen here.
A checker for Java would have to count as Java does.) Here it is:

```scheme
(watch-loops! #t)
(typed
  (: search (-> (Vectorof Integer) Integer (U Natural #f)))
  (define (search v x)
    (let loop ((lo 0) (hi (vector-length v)))
      (if (>= lo hi)
          #f
          (let* ((mid (quotient (+ lo hi) 2)) (y (vector-ref v mid)))
            (cond ((= x y) mid)
                  ((< x y) (loop lo mid))
                  (else (loop (+ mid 1) hi)))))))
  (list (search (vector 1 3 5 7) 5) (search (vector 1 3 5 7) 4)))
(watch-loops! #f)
```
```text
round 1: lo is Natural; hi is Natural; (= hi (vector-length v)); (<= lo 0)
round 2: lo is Natural; hi is Natural; (<= lo hi); (<= hi (vector-length v))
(2 #f)
```

`(vector-ref v mid)` needs `mid` to be below the length of `v`. Nothing in the text says so. To see it, one has to know
what is true at the beginning of *every* round, and the last line of the output has it:

> 0 ≤ lo ≤ hi ≤ (vector-length v)

With this and the test `lo < hi`, the middle is at least `lo` and less than `hi`, so it is a good index. And if it was true
before a round, it is true before the next, whichever way the search goes on.

Such a statement is called a **loop invariant**, and it is the most useful idea in the whole art of being sure about
programs. A loop does different things in each round, and there are too many rounds to think about each. So think about what
is the same in all of them. Robert Floyd and Tony Hoare made this into a method in the late sixties. People who write
loops well do it without words, and when a loop is wrong it is nearly always because the invariant does not hold at the
edges:

```scheme
(typed
  (: search2 (-> (Vectorof Integer) Integer (U Natural #f)))
  (define (search2 v x)
    (let loop ((lo 0) (hi (vector-length v)))
      (if (> lo hi)
          #f
          (let* ((mid (quotient (+ lo hi) 2)) (y (vector-ref v mid)))
            (cond ((= x y) mid)
                  ((< x y) (loop lo mid))
                  (else (loop (+ mid 1) hi))))))))
(typed
  (: sum-by-pairs (-> (Vectorof Real) Real))
  (define (sum-by-pairs v)
    (let loop ((i 0) (sum 0))
      (if (< i (vector-length v))
          (loop (+ i 2) (+ sum (vector-ref v i) (vector-ref v (+ i 1))))
          sum))))
```
```text
search2: in (vector-ref v mid)
   I cannot see that (< mid (vector-length v))
   it is not so if (= mid 0) and (= (vector-length v) 0)
sum-by-pairs: in (vector-ref v (+ i 1))
   I cannot see that (<= (+ i 2) (vector-length v))
   it is not so if (= i 0) and (= (vector-length v) 1)
```

One `=` is missing in the first, and the example says for which vector it matters: the empty one. (It is not the only one.
`lo = hi` can also happen at the right end.) The second is fine for vectors of even length, and the smallest odd one is the
example.

### When the checker does not see it

The checker guesses an invariant as chapter 8 described: from a list of simple statements it crosses out what is not true.
Sometimes the right one is not on the list. Here two vectors, each in order, become one:

```scheme
(typed
  (: merge (-> (a : (Vectorof Real)) (b : (Vectorof Real))
               (r : (Vectorof Real) where (= (vector-length r) (+ (vector-length a) (vector-length b))))))
  (define (merge a b)
    (let ((r (make-vector (+ (vector-length a) (vector-length b)) 0)))
      (: r (Vectorof Real))
      (let loop ((i 0) (j 0) (k 0))
        (cond ((= k (vector-length r)) r)
              ((or (= j (vector-length b))
                   (and (< i (vector-length a)) (< (vector-ref a i) (vector-ref b j))))
               (vector-set! r k (vector-ref a i))
               (loop (+ i 1) j (+ k 1)))
              (else
               (vector-set! r k (vector-ref b j))
               (loop i (+ j 1) (+ k 1))))))))
```
```text
merge: in (vector-ref a i)
   I cannot see that (< i (vector-length a))
   it is not so if (= i 0) and (= (vector-length a) 0)
```

Is `(vector-ref a i)` right? If `b` is used up and there is still room in `r`, then something must be left of `a`. That is
true, because `k` counts all elements that were taken, from `a` and from `b`: `k` is always `i + j`. This is what the author
of the loop had in mind, and the checker does not see it, since it does not try statements about three variables. So say it:

```scheme
(typed
  (: merge (-> (a : (Vectorof Real)) (b : (Vectorof Real))
               (r : (Vectorof Real) where (= (vector-length r) (+ (vector-length a) (vector-length b))))))
  (define (merge a b)
    (let ((r (make-vector (+ (vector-length a) (vector-length b)) 0)))
      (: r (Vectorof Real))
      (let loop ((i 0) (j 0) (k 0))
        (: k (k : Integer where (= k (+ i j))))
        (cond ((= k (vector-length r)) r)
              ((or (= j (vector-length b))
                   (and (< i (vector-length a)) (< (vector-ref a i) (vector-ref b j))))
               (vector-set! r k (vector-ref a i))
               (loop (+ i 1) j (+ k 1)))
              (else
               (vector-set! r k (vector-ref b j))
               (loop i (+ j 1) (+ k 1)))))))
  (vector->list (merge (vector 1 4 6) (vector 2 3))))
```
```text
(1 2 3 4 6)
```

**The type line of a loop variable is the invariant.** It is not believed, it is checked: before the first round 0 is 0 + 0,
and at each call of `loop` the third argument is the sum of the first two again. The rest the checker does alone. It adds up
five or six facts, and none of them would be hard for you. But you would have to do it each time that you change the loop.

### A program from 1998

Olin Shivers wrote a library of sorting procedures that many Scheme systems use, Patina among them. In its heap sort the
index of a child is computed from that of its parent, `(+ 2 (+ k (- k start)))`, and the vector is read there. The
procedures inside check nothing. A comment says that this is all right, because the checks in the exported procedures
"guarantee that there will be no type errors or array-indexing errors".

Is it true? The library is as it was. The type lines are in a file of their own, one for each of four procedures:

```scheme sorts.types
(: really-vector-heap-sort!
   (All (A) (-> (-> A A Any) (v : (Vectorof A)) (start : Natural)
                (end : Natural where (<= start end) (<= end (vector-length v)))
                Void)))
```
```scheme
(check-file "tests/files/sorts.sld")
```
```text
tests/files/sorts.sld (sorts): accepted; 4 procedures with type lines; 9 not read
  not read, because nothing here calls it and it has no type line: vector-copy has-element list-ref-or-default vector-start+end vectors-start+end-2 vector-insert-sort vector-insert-sort! vector-heap-sort! vector-heap-sort
```

It is true. Nothing had to be changed or added inside, and the five loops of the heap sort and the insertion sort have been
given their invariants by the list of simple statements. For the rest of the library nobody has written types, and the
output says so.

**Try it.**

1. In `search`, replace `(loop (+ mid 1) hi)` by `(loop mid hi)`. The checker does not complain, and it is right not to.
   What goes wrong? Which promise would you need that this checker does not give?
2. In `merge`, change the type line of `k` into `(k : Integer where (<= k (+ i j)))`. Is it still an invariant? Is it still
   enough?
3. Write a procedure that reverses a vector in place, with one variable that goes up and one that goes down. Does it need
   help?
## 12. Your own tests in types

Sizes are not the only thing that one wants to say. Here is a test that any program could contain, and a procedure that
needs a list for which it says yes:

```scheme
(typed
  (: sorted? (-> (Listof Integer) Boolean))
  (define (sorted? l)
    (or (null? l) (null? (cdr l))
        (and (<= (car l) (cadr l)) (sorted? (cdr l)))))
  (: least (-> (l : (Listof Integer) where (sorted? l) (pair? l)) Integer))
  (define (least l) (car l))
  (least '(1 2 3)))
(typed (least '(3 1 2)))
(typed
  (: least-of (-> (Listof Integer) (U Integer #f)))
  (define (least-of l) (if (and (pair? l) (sorted? l)) (least l) #f)))
```
```text
1
in (least '(3 1 2))
   I cannot see that (sorted? '(3 1 2))
```

The checker knows nothing about order. `sorted?` is a procedure like any other, and its answer is a fact like any other: in
`least-of` a test has said yes, so it may be used. One can go a long way with this alone. Let some procedure be the only one
that makes a kind of value and tests it, and let all others ask for it in their types. Then it is clear at every place of
the program whether the test has been made, and it is made once.

### What a yes means

But the checker can also read. For `(least '(1 2 3))` it had to find out whether `(sorted? '(1 2 3))` is true, and it looked
at the text of `sorted?` to see what that means. Here it has to do so for lists that it does not know:

```scheme
(typed
  (: insert (-> (x : Integer) (l : (Listof Integer) where (sorted? l))
                (r : (Listof Integer) where (sorted? r))))
  (define (insert x l)
    (cond ((null? l) (list x))
          ((<= x (car l)) (cons x l))
          (else (cons (car l) (insert x (cdr l)))))))
```
```text
insert: in (cons (car l) (insert x (cdr l)))
   I cannot see that (sorted? (cons (car l) (insert x (cdr l))))
```

The first two cases are settled. `(cons x l)` is sorted if `x` is at most the car of `l` and `l` is sorted, says the text,
and both are known. In the last case the checker is stuck, and for a good reason. The result is sorted if `(car l)` is at
most the first element of `(insert x (cdr l))`. What do we know of that? Only what the type line says: it is a sorted list.
Its first element could be anything.

You know that it is `x` or an element of `l`. So the type has said too little:

```scheme
(typed
  (: insert (-> (x : Integer) (l : (Listof Integer) where (sorted? l))
                (r : (Pairof Integer (Listof Integer))
                   where (sorted? r)
                         (or (= (car r) x) (and (pair? l) (= (car r) (car l)))))))
  (define (insert x l)
    (cond ((null? l) (list x))
          ((<= x (car l)) (cons x l))
          (else (cons (car l) (insert x (cdr l))))))
  (: sort (-> (Listof Integer) (r : (Listof Integer) where (sorted? r))))
  (define (sort l)
    (if (null? l) '() (insert (car l) (sort (cdr l)))))
  (sort '(3 1 2)))
```
```text
(1 2 3)
```

This happens all the time when one proves something about a program, and it is the same as with loops. The statement has to
be strong enough to be used one step further down. **To show something about each step, one often has to promise more than
one wants to know in the end.** Mathematicians call it strengthening the induction hypothesis.

So `sort` gives a sorted list, whatever its argument. This was not tested, it was shown.

### It has the type, and it is wrong

```scheme
(typed
  (: sort2 (-> (Listof Integer) (r : (Listof Integer) where (sorted? r))))
  (define (sort2 l) '())
  (: sort3 (-> (l : (Listof Integer))
               (r : (Listof Integer) where (sorted? r) (= (length r) (length l)))))
  (define (sort3 l)
    (if (null? l) '() (let ((r (sort3 (cdr l)))) (if (null? r) '(0) (cons (car r) r)))))
  (list (sort2 '(3 1 2)) (sort3 '(3 1 2))))
```
```text
(() (0 0 0))
```

Both are accepted, and rightly: the lists are sorted, and the second one even has the right length. They are not what
anybody means by sorting. A checker compares two things that you have written, the program and the type. If both are wrong in
the same way, or if the type leaves something out, it cannot know. What is missing here is that the result has the same
elements as the argument. That is a statement about every number *x* (it occurs in both lists equally often), and types like
these cannot say *every*. In `(patina proof)` one can. There [chapter
14](../../docs/PROOF_LIBRARY.md#14-a-program-that-is-proved-right) of the course has a sort with both theorems.

### Which tests may stand in a type?

Two things can go wrong. The first is a test that does not always give the same answer:

```scheme
(typed
  (: full? (-> (Vectorof Boolean) Boolean))
  (define (full? v) (and (< 0 (vector-length v)) (vector-ref v 0)))
  (: use (-> (v : (Vectorof Boolean) where (full? v)) Integer))
  (define (use v) 1))
```
```text
in (full? v)
   I do not see that full? always gives the same answer for the same arguments, so a type cannot speak of it
```

Somebody can write into `v` after the test. So a test in a type has to be *steady*: it only looks at what never changes, and
it calls only procedures that are steady too. The checker finds this out by reading.

The second is stranger. Here is a test that is steady, since it looks at nothing at all:

```scheme
(typed
  (: liar? (-> Integer Boolean))
  (define (liar? n) (not (liar? n)))
  (: nonsense (-> (n : Integer where (liar? n)) Integer))
  (define (nonsense n) (car '())))
```
```text
nonsense: in (car '())
   '() has to be (Pairof Any Any)
```

Suppose the checker had read the text of `liar?` and believed it. Then `(liar? n)` is true exactly if it is false. This
cannot be, so `nonsense` would never be called, and what stands in it would not matter. `(car '())` would be fine. *From one
contradiction everything follows*, and with it a checker accepts every program.

Is the text of `liar?` wrong? No. It calls itself for ever, so `(liar? n)` is neither true nor false. It just never comes to
an answer, and the mistake would be to speak about its answer as if there were one. That is why the library reads the text
of a test only if it can see that the test always ends: at each call to itself, one argument has to be a part of what it was,
or a smaller natural number. `sorted?` is called with `(cdr l)`, and lists do not go on for ever. For the same reason Lean
accepts no definition unless it can see that it ends. There a program that never ends would be a proof of everything.

The idea to use the definitions of a program in its types in this way is quite young. Niki Vazou and others described it for
Haskell [in 2017](https://arxiv.org/abs/1711.03842), and called it *refinement reflection*.

**Try it.**

1. Give `least` a wrong text, `(define (least l) (apply max l))`. What is missing in its type line?
2. Write `(: member? ...)`, a test whether a number is in a list. Then give `insert` a type line that says that `x` is in
   the result. Do you need to promise more?
3. A binary search needs a sorted *vector*. Why can no type here say that? What would have to be different?
## 13. Types that are computed

What is the type of a procedure like this one? It fills a text: `~a` stands for anything, and `~d` for a whole number.

```scheme
(define (format text . arguments)
  (define out (open-output-string))
  (let next ((cs (string->list text)) (as arguments))
    (cond ((null? cs) (get-output-string out))
          ((and (char=? (car cs) #\~) (pair? (cdr cs)))
           (display (car as) out)
           (next (cddr cs) (cdr as)))
          (else (write-char (car cs) out) (next (cdr cs) as)))))
(format "~a is ~d years old" "Tom" 9)
```
```text
"Tom is 9 years old"
```

`(-> String Any * String)` is true and says next to nothing. How many arguments are needed, and of which kind, is in the
text. After `"~a is ~d years old"` two are needed, and the second must be an integer. So the type of the other arguments
depends on the *value* of the first, and no sum or comparison expresses how. One has to go through the text and look.

But that is what programs are for. Here is one that reads a text and gives the types:

```scheme
(define (types-in cs)
  (cond ((or (null? cs) (null? (cdr cs))) '())
        ((not (char=? (car cs) #\~)) (types-in (cdr cs)))
        (else (cons (if (char=? (cadr cs) #\d) 'Integer 'Any)
                    (types-in (cddr cs))))))
(types-in (string->list "~a is ~d years old"))
```
```text
(Any Integer)
```

`type-rule!` gives such a program to the checker. At each call of `format` the checker calls it with the types of the
arguments, and it answers with the type that `format` has *for this call*:

```scheme
(type-rule! 'format
  (lambda (arguments)
    (if (and (pair? arguments) (string? (car arguments)))
        `(-> String ,@(types-in (string->list (car arguments))) String)
        '(-> String String))))
(typed
  (believe format (-> String Any * String))
  (format "~a is ~d years old" "Tom" 9))
(typed (format "~a is ~d years old" "Tom" "nine"))
(typed (format "~a is ~d years old" "Tom"))
(typed
  (: line (-> String Integer String))
  (define (line text n) (format text n)))
```
```text
"Tom is 9 years old"
in (format "~a is ~d years old" "Tom" "nine")
   "nine" has to be Integer
in (format "~a is ~d years old" "Tom")
   this takes 3 arguments and gets 2
line: in (format text n)
   this takes 1 argument and gets 2
```

In Scheme this is little work, because types are lists and symbols, like everything else. `"~a is ~d years old"` can be
read by the rule because a constant has a type of its own that contains it, as `'tea` had in chapter 2. In the last program
the text is not known. The rule sees `String`, and falls back on what is safe for any text without a `~`.

(`believe` gives the type of something that is defined elsewhere, and nobody checks it. The rule is believed as well: if
it says something wrong about `format`, the checker is wrong.)

How is this elsewhere? A C compiler knows `printf`, and warns when the arguments do not fit. That knowledge is built in, for
`printf` and its relatives only. In Zig such a check is an ordinary part of the library, because functions can be run by the
compiler. TypeScript has a small language of its own for computing with types, and people have written an interpreter for a
programming language in it. And in 1998 Lennart Augustsson used exactly this example, `printf`, to show what one can do in a
language where types and programs are [the same thing](https://dl.acm.org/doi/10.1145/289423.289451). That is the next
chapter.

**Try it.**

1. Give `format` a third letter: `~s` for a symbol. What has to be changed, and where would you notice if you forgot one
   of the places?
2. Write a rule for `(pick n x ...)`, which gives its argument number `n`. What does it say if `n` is not a constant?
## 14. When types are programs

In the last chapter a program computed a type, and the checker believed it. Can one also *check* the procedure against such
a type, for all arguments at once? Then the checker has to know what the program that computes the type does, for a text
that nobody knows yet.

There are languages for that. The best known today are Lean, Rocq, Agda and Idris, and `(patina proof)` is a small one of
the same family, as a library for Scheme. [Its course](../../docs/PROOF_LIBRARY.md) explains it from the beginning. This
chapter shows only what is different from everything so far. The first example is a relative of `format`, with a number in
the place of the text:

```scheme
(import (patina proof))
(def (Args (n : Nat)) Type
  (match n
    (zero Nat)
    ((succ k) (-> Nat (Args k)))))
(def (add-up (n : Nat)) (-> Nat (Args n))
  (match n
    (zero (fun (sum) sum))
    ((succ k) (fun (sum x) (add-up k (+ sum x))))))
(check (add-up 3))
(reduce (add-up 3 0 10 20 12))
```
```text
(add-up 3) : (-> Nat (Args 3))
42
```

`Args` is an ordinary recursive definition, and what it gives are types: `(Args 0)` is `Nat`, `(Args 1)` is `(-> Nat Nat)`,
`(Args 2)` is `(-> Nat (-> Nat Nat))`. `add-up` takes a number `n`, then something to start from, and then `n` more numbers.
Its type line says so *for every n*, and `add-up` was checked once. (Procedures take their arguments one by one here, so
`(add-up 3 0 10 20 12)` is short for five calls.) If one of the cases is wrong, this is seen before `add-up` is ever used:

```scheme
(def (add-up2 (n : Nat)) (-> Nat (Args n))
  (match n
    (zero (fun (sum) sum))
    ((succ k) (fun (sum) sum))))
```
```text Patina
error: def add-up2 is refused
  type mismatch sum has type Nat but is expected to have type (Args (Nat.succ k))
```

**Here a type may contain any program, and the checker runs it.** In the case of `succ k`, the type that is wanted is
`(Args (Nat.succ k))`. The checker computes one step, finds `(-> Nat (Args k))`, and sees that a number is no procedure.

### Equal by computing

Here are lists again that know their length. This time the length is a part of the type:

```scheme
(inductive (Vec (A : Type)) (-> Nat Type)
  (Vec.nil (Vec A 0))
  (Vec.cons (forall ((n : Nat)) (-> A (Vec A n) (Vec A (+ n 1))))))
(check (Vec.cons 0 7 Vec.nil))
(example (Vec Nat 1) (Vec.cons 0 7 Vec.nil))
(example (Vec Nat 2) (Vec.cons 0 7 Vec.nil))
```
```text Patina
(Vec.cons 0 7 Vec.nil) : (Vec Nat (+ 0 1))
error: example is refused
  argument mismatch 0 expected 1
```

`Vec.cons` takes a number, an element and a list of that length, and what it gives is one longer. The checker says that the
list with the 7 in it has the type `(Vec Nat (+ 0 1))`. We say that it has the type `(Vec Nat 1)`, and it agrees. Nobody has
added up inequalities: `(+ 0 1)` is a program, the checker ran it, and it gave 1.

What if there is something unknown in it?

```scheme
(example (forall ((A : Type) (n : Nat) (v : (Vec A (+ n 0)))) (Vec A n))
  (fun (A n v) v))
(example (forall ((A : Type) (n : Nat) (v : (Vec A (+ 0 n)))) (Vec A n))
  (fun (A n v) v))
```
```text Patina
error: example is refused
  type mismatch v has type (Vec A (+ 0 n)) but is expected to have type (Vec A n)
```

The first is accepted, and the second is not! Addition is defined by going down the second number: *n + 0 is n, and n + (k + 1)
is (n + k) + 1*. So the machine can compute `(+ n 0)` without knowing `n`. For `(+ 0 n)` it would have to know whether `n` is
zero. That 0 + n is n for every `n` is true all the same, but it is a theorem, and somebody has to prove it. With the proof one
can go on:

```scheme
(theorem (zero_add (n : Nat)) (= (+ 0 n) n)
  (by (induction n
        (zero (rfl))
        ((succ k ih) (exact (congrArg Nat.succ ih))))))
(example (forall ((A : Type) (n : Nat) (v : (Vec A (+ 0 n)))) (Vec A n))
  (by (intro A n v) (rw (<- (zero_add n))) (exact v)))
```

To the checker of chapter 10, `(+ n 0)` and `(+ 0 n)` are the same sum, and it does not even notice that there was a question.

### Two ways

| | types with conditions (chapters 9 to 12) | types that are programs |
|---|---|---|
| a type can say | what tests, sums and comparisons say | everything that mathematics can say |
| who shows it | a machine, or it is refused | a machine as far as computing goes, then you |
| what has to be trusted | a list of rules, and some arithmetic | a small kernel |
| the data | are those of Scheme: a list with a known length is a list | are made for the type: a `Vec` is not a list |
| programs | may run for ever | must end |

The last line is the one that costs most, and it cannot be avoided. The checker runs programs in order to compare types, so
if they did not end, it would not either. There is a deeper reason too, and you have seen it in chapter 12. In this world a
proof is a program, a statement is the type of its proofs, and *for every n* is the type of a procedure that takes `n`. A
procedure that calls itself for ever fits every type, so it would prove everything.

Here is the promised answer to *who chooses?* A test is one `n`, chosen by you. A theorem `(forall ((n : Nat)) ...)` is a
procedure, and it has to be ready for whatever `n` somebody else may choose. That is why it must not look at particular ones,
and that is why it says more than any number of tests.

### Which of the two for Scheme?

One would like to have the right column, since it can say everything. But look at the fourth line. A program in `(patina
proof)` is not a Scheme program. It is translated into one after it has been checked, and it can only do what its language
has: no `set!`, no `call/cc`, no input, no vectors that change. For a type checker that is to be used on programs *as they are*,
the left column is the only choice. This is why this library is built on it. And where the left column ends, one can walk over
to the right one, for a single fact, and come back. The next chapter does that.

**Try it.**

1. What is the type of `(add-up 2 0)`? Ask with `check`, and then ask for `(add-up 2 0 5)`.
2. Declare `Vec.append` with `def`: its type is `(-> (Vec A m) (Vec A n) (Vec A (+ m n)))`, with `m` and `n` before it. You
   will need a theorem about `+` in one of the two cases, or you exchange `m` and `n` in the result. Why?
3. Read chapters 1 and 2 of [the other course](../../docs/PROOF_LIBRARY.md). They fit in here.
## 15. A proof where the machine gives up

A matrix with `w` columns and `h` rows can be kept in one vector, row by row. The element in row `r` and column `c` is at
`w * r + c`:

```scheme
(typed
  (: matrix-ref
     (All (A) (-> (cells : (Vectorof A)) (w : Natural)
                  (h : Natural where (= (vector-length cells) (* w h)))
                  (r : Natural where (< r h))
                  (c : Natural where (< c w))
                  A)))
  (define (matrix-ref cells w h r c)
    (vector-ref cells (+ (* w r) c))))
```
```text
matrix-ref: in (vector-ref cells (+ (* w r) c))
   I cannot see that (< (+ c (* w r)) (vector-length cells))
   it is not so if (= c 0) and (= (* w r) 0) and (= (vector-length cells) 0)
```

The type line has everything that is needed, and `w * r + c` is really below `w * h`. But the example that the checker gives
has `(* w r)` = 0 and a vector of length 0, and here one can see what it does not know. It takes `(* w r)` and `(* w h)` for two
numbers that have nothing to do with each other.

There are the three ways of [chapter 4](#4-what-a-test-tells). The checker does not see it. The program could test it, and an
`(assert (< (+ (* w r) c) (vector-length cells)))` is cheap here. The third way is a theorem. Its advantage is not speed. It is
that one knows now, and not when the program runs.

What is it that the checker does not know? Only that a whole row fits: *if r < h then w · r + w ≤ w · h*. The rest are sums, and
it can do those. This is the first thing to learn about working with such a pair of tools: **cut out the smallest piece that
the machine cannot do, and prove only that.**

In `(patina proof)` it takes two small theorems, and one that says it in the right words. `Nat.succ k` is k + 1. *a < b* is said
as "there is a k with a + (k + 1) = b":

```scheme
(import (patina proof) (patina typed proof))
(theorem (add_assoc (a b c : Nat)) (= (+ (+ a b) c) (+ a (+ b c)))
  (by (induction c
        (zero (rfl))
        ((succ k ih) (exact (congrArg Nat.succ ih))))))
(theorem (rows (w r k : Nat)) (= (+ (+ (* w r) w) (* w k)) (* w (+ r (Nat.succ k))))
  (by (induction k
        (zero (rfl))
        ((succ k ih) (rw Nat.mul (<- add_assoc) ih)))))
(theorem (row_fits (w r h : Nat))
  (-> (exists ((k : Nat)) (= (+ r (Nat.succ k)) h))
      (exists ((k : Nat)) (= (+ (+ (* w r) w) k) (* w h))))
  (by (intro below)
      (cases below ((intro k e) (exists (* w k)) (rw (<- e) rows)))))
```

The middle one has the idea: `k` more rows are `w * k` more cells. It is shown by induction on `k`. The last one only passes from
"there is a k" to "there is a k".

Now the typed program can use it:

```scheme
(typed
  (define-lemma row-fits
    (-> (w : Natural) (r : Natural) (h : Natural where (< r h))
        (p : Void where (<= (+ (* w r) w) (* w h))))
    by row_fits)
  (: matrix-ref
     (All (A) (-> (cells : (Vectorof A)) (w : Natural)
                  (h : Natural where (= (vector-length cells) (* w h)))
                  (r : Natural where (< r h))
                  (c : Natural where (< c w))
                  A)))
  (define (matrix-ref cells w h r c)
    (row-fits w r h)
    (vector-ref cells (+ (* w r) c)))
  (matrix-ref (vector 'a 'b 'c 'd 'e 'f) 3 2 1 1))
```
```text
e
```

`row-fits` is a procedure that does nothing. It takes three numbers and returns nothing of interest, and its type says something
about the three numbers. So a call of it is a way to say: *here I use this fact, for these numbers.* The checker needs no new rule
for that. It asks whether the needs of `row-fits` are met, r < h, and from then on it takes the promise as given, as for every
other call. From w · r + w ≤ w · h and c < w follows w · r + c < w · h, and that is a sum.

### Who guarantees that the lemma is true?

For another procedure the promise is checked against the body. A lemma has no body. Instead its type line is translated into a
statement of `(patina proof)`, and the kernel is asked whether the theorem proves exactly this statement:

```scheme
(statement-of '(-> (w : Natural) (r : Natural) (h : Natural where (< r h))
                   (p : Void where (<= (+ (* w r) w) (* w h)))))
```
```text
(forall ((w : Nat) (r : Nat) (h : Nat)) (-> (exists ((k : Nat)) (= (+ r (Nat.succ k)) h)) (exists ((k : Nat)) (= (+ (+ (* w r) w) k) (* w h)))))
```

If you promise more than was proved, the two do not fit together:

```scheme
(typed
  (define-lemma row-fits
    (-> (w : Natural) (r : Natural) (h : Natural)
        (p : Void where (<= (+ (* w r) w) (* w h))))
    by row_fits))
```
```text Patina
in row-fits
   the theorem row_fits has to prove (forall ((w : Nat) (r : Nat) (h : Nat)) (-> (exists ((k : Nat)) (= (+ (+ (* w r) w) k) (* w h)))))
   type mismatch row_fits has type (forall ((w r h : Nat)) (-> (exists ((k : Nat)) (= (+ r (Nat.succ k)) h)) (exists ((k : Nat)) (= (+ (+ (* w r) w) k) (* w h))))) but is expected to have type (forall ((w r h : Nat)) (exists ((k : Nat)) (= (+ (+ (* w r) w) k) (* w h))))
```

So who believes whom? The checker believes the kernel, and the kernel checks each step of the proof. In between stands the
translation, about fifty lines, and nobody checks it. It is small because it knows only natural numbers, `+`, `*` and
comparisons, and it refuses everything else.

### How others do it

Dafny, F* and Liquid Haskell have lemmas of the same form: procedures that do nothing, are proved in the same language, and are
called where the solver needs a hint. In Lean everything is one language, and the machine for sums is a tactic called `omega`,
which writes a proof that the kernel then reads. There a program can carry its proofs with it: `xs[i]` is accepted if a proof that
`i` is in range can be found or is given. Here the two halves are separate, and that has a reason. The typed half can deal with
Scheme as it is, and the proving half has a kernel that is small enough to read.

**Try it.**

1. Write `matrix-set!`. Do you need another theorem?
2. Write a procedure that gives the sum of row `r`. Its loop goes over `c`. Where do you call the lemma?
3. If the matrix is kept column by column, which theorem do you need? Do you have to prove it again?
