# How types work, and a type checker for Scheme that is a library

| | |
|---|---|
| The library | [`(patina typed)`](../lib/patina/typed.sld), a part of Patina. Everything shown here runs on it |
| Written for | somebody who knows Scheme and how languages are implemented, and knows no type theory |
| Where it runs | on both backends of Patina, on chibi and on Gauche. It asks for nothing that is not in R7RS-small |
| What comes next | the [plan](../PRD/TYPED_PRD.md) has what was decided, and what could still be built |

Two things in one document. It is a course in how type checkers work, from the first idea to types that mention
numbers and types that rest on theorems. And it is the manual of a library that gives Scheme programs such types
without changing Scheme. The second is the example for the first: each chapter explains one idea, shows it at work on
a program, and says how other languages do the same. Some show the lines of the checker that do it.

**In one page.**

| Question | Answer | Where |
|---|---|---|
| What is a type? | A set of values. A type checker runs a program with sets in the place of values, and so it sees all runs at once | [1](#1-a-mistake-that-waits), [2](#2-a-type-is-a-set-of-values) |
| How large is a type checker? | The idea fits into forty lines | [3](#3-a-checker-in-forty-lines) |
| Can Scheme programs have types as they are? | Yes, if the checker learns from tests as a reader does: after `(string? x)` it knows what `x` is | [4](#4-what-a-test-tells)–[8](#8-loops) |
| What is a dependent type? | A type that mentions a value, such as "an index below the length of `v`". `vector-ref` needs one, and a machine can check it by adding up inequalities | [9](#9-sizes)–[12](#12-your-own-tests-in-types) |
| And the types of Lean? | There a type can be computed by any program, and be true only by a proof. That is [`(patina proof)`](PROOF_LIBRARY.md). The two libraries meet where adding up is not enough | [13](#13-types-that-are-computed)–[15](#15-a-proof-where-the-machine-gives-up) |
| What do I have to write? | One line above each procedure that others may call. Inside, almost nothing | [5](#5-procedures), [8](#8-loops) |
| What does "accepted" promise? | No call of something that is no procedure, no argument of a wrong kind, no index out of range, no division by zero. Not that the program ends, and not that it does what you meant | [17](#17-how-a-checker-goes-wrong) |
| Who uses it? | Ten libraries that Patina ships have types, in files of their own. In their code hardly anything had to change for that | [19](#libraries-that-have-types) |
| What does it cost? | Nothing inside of checked code: types are gone when it runs. Where other code calls it, a guard looks at what comes in | [16](#16-typed-code-meets-other-code), [21](#21-how-fast-it-is) |
| Does Patina have to change? | No. It is a library in portable Scheme | [18](#18-decisions-and-their-reasons) |

**Ways to read.** *To learn how types work:* in order, with a prompt open. Chapters 1 to 8 are about everyday types
and are worth reading alone. Chapters 9 to 12 add numbers, 13 to 15 go to the end of the road. Words that you do not
know are in [appendix E](#e-words). *To use the library:* chapters 1 and 4, then [chapter
19](#19-the-library-from-outside). *To judge the design:* chapters 16 to 21.

**Contents.** Types: [1. A mistake that waits](#1-a-mistake-that-waits) · [2. A type is a set of
values](#2-a-type-is-a-set-of-values) · [3. A checker in forty lines](#3-a-checker-in-forty-lines) · [4. What a test
tells](#4-what-a-test-tells) · [5. Procedures](#5-procedures) · [6. For every A](#6-for-every-a) · [7. Things that
change](#7-things-that-change) · [8. Loops](#8-loops). Numbers: [9. Sizes](#9-sizes) · [10. How a machine does
sums](#10-how-a-machine-does-sums) · [11. What stays true in every round](#11-what-stays-true-in-every-round) · [12.
Your own tests in types](#12-your-own-tests-in-types). To the end of the road: [13. Types that are
computed](#13-types-that-are-computed) · [14. When types are programs](#14-when-types-are-programs) · [15. A proof
where the machine gives up](#15-a-proof-where-the-machine-gives-up). The library: [16. Typed code meets other
code](#16-typed-code-meets-other-code) · [17. How a checker goes wrong](#17-how-a-checker-goes-wrong) · [18. Decisions
and their reasons](#18-decisions-and-their-reasons) · [19. The library from outside](#19-the-library-from-outside) ·
[20. How it is built, and how it is tested](#20-how-it-is-built-and-how-it-is-tested) · [21. How fast it
is](#21-how-fast-it-is). Appendices: [A. Side by side with Typed Racket and
TypeScript](#a-side-by-side-with-typed-racket-and-typescript) · [B. Often said, and not so](#b-often-said-and-not-so)
· [C. What is left out](#c-what-is-left-out) · [D. Where to read on](#d-where-to-read-on) · [E. Words](#e-words).

### Running the examples

From the root of the repository:

```bash
cargo build --release
```

Then start `target/release/patina`, and type:

```scheme
(import (patina typed))
(typed
  (: twice (-> Integer Integer))
  (define (twice n) (* 2 n))
  (twice 5))
(typed (use twice) (string-append "a" (twice 5)))
```
```text
10
in (string-append "a" (twice 5))
   (twice 5) is Integer and has to be String
```

`typed` looks at what stands in it. The first form is accepted, so it runs, as if `typed` was not there. The second
one is refused. It says what is wrong and ends with an error, and nothing in it has run. (`use` is about the first
form, [chapter 16](#from-one-typed-to-another).)

The checker is there alone, too, for a program that is data. It gives `#t` or `#f`, and does not run it:

```scheme
(check-forms
 '((: half (-> Integer Integer))
   (define (half n) (quotient n "2"))))
```
```text
half: in (quotient n "2")
   "2" has to be Integer
#f
```

If you import `(patina typed notation)` in place of `(patina typed)`, there is no checker. The words stay, and a
program runs without waiting for anything.

For the other examples there is a little more to import:

`(import (scheme write) (scheme cxr) (scheme case-lambda) (scheme load) (patina typed))`

The Scheme blocks of one chapter belong together, in order. Start Patina again for the next chapter: some use a name
that an earlier one has used. And if you change an example, give the procedure another name, or start again: once
other checked code uses a name, it keeps its type for the whole session. Some examples open files that are in
[`examples/typed/`](../examples/typed/), so start Patina at the root of the repository.

What a program prints, and what its expressions give, stands below it. Some things are left out: the error "this
program is refused, and was not run", which follows when a `(typed ...)` is refused; the `#t` or `#f` that
`check-file` gives after its messages; the place that Patina shows with an error, and the lines around it; and in
chapters 14 and 15 the names that `def` and `theorem` print. Long lines may be broken. The exercises, **Try it**, have
[answers](../crates/patina-tests/tests/scheme/typed/exercises.scm).

Some blocks are excerpts from the library, and those are for reading. The text says so.

None of this was typed from memory. A [script](../scripts/typed/check-document.py) runs every example on both backends
of Patina, on chibi and on Gauche, and compares what they print with what stands here. It also looks whether the
excerpts stand in their files, word for word. What is said about other languages was tried there or read in their
documents, and the links lead to those.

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

The first two fail as soon as anybody uses them. `(max #f 3)` is an error, so `largest` works only for the empty list,
and `sum` always reads one element too many. The third is different. It works for every list that one thinks of
trying, and it fails for the empty list. A mistake like that waits, sometimes for years, until the day when a list is
empty that was never empty before.

How did you find it? Not by trying lists. You thought something like: "`l` is a list of numbers. It may be empty. Then
its length is 0, and `quotient` does not like that." You ran the procedure in your head, but not with a value. You ran
it with *all lists of numbers at once*:

| | with one value | with all of them |
|---|---|---|
| `l` | `(1 2 4)` | a list of integers |
| `(apply + l)` | `7` | an integer |
| `(length l)` | `3` | an integer, 0 or more |
| `(quotient (apply + l) (length l))` | `2` | wants a second number that is not 0. Can it be 0? Yes |

The middle column is a test, and the last one is a type check. That is the whole idea. **A type is a set of values,
and a type checker runs a program with types in the place of values.** A test shows what happens in one run. A checker
makes one pass and has seen all of them.

Here is the checker of this library, at the same work. The line with the colon is a *type line*. It says that
`average` takes a list of integers and gives an integer:

```scheme
(typed
  (: average (-> (Listof Integer) Integer))
  (define (average l) (quotient (apply + l) (length l))))
```
```text
average: in (quotient (apply + l) (length l))
   I cannot see that (not (= (length l) 0))
   it is not so if (= (length l) 0)
```

`(typed form ...)` looks at the forms first. If something is wrong it says so, and nothing is run. If nothing is wrong
the forms are run as if there were no `typed` around them, and the type lines are gone.

It can also look at a whole file, and then it knows where in the file it is. The three procedures from above stand in
a file, and at the end of it they are called: `(largest '(3 1 2))`, `(sum (vector 1 2 3))` and `(average '())`. They
have no type lines, so the checker reads them where they are called. (`check-file` is in `(patina typed files)`.)

```scheme
(import (patina typed files))
(check-file "examples/typed/three-mistakes.scm")
```
```text
examples/typed/three-mistakes.scm:7:23: largest: in (max best (car l))
   best is #f and has to be Real
   this is what it does for (largest '(3 1 2))
examples/typed/three-mistakes.scm:13:32: sum: in (vector-ref v i)
   I cannot see that (< i (vector-length v))
   it is not so if (= (vector-length v) 3) and (= i 3)
   this is what it does for (sum (vector 1 2 3))
examples/typed/three-mistakes.scm:15:21: average: in (quotient (apply + l) (length l))
   I cannot see that (not (= (length l) 0))
   it is not so if (= (length l) 0)
   this is what it does for (average '())
examples/typed/three-mistakes.scm: refused, 3 complaints; 3 procedures without type lines
```

What does `average` have to say so that its complaint goes away? What you would tell a colleague: *the list is not
empty.* A type can say that. Or it can be tested, and then something has to happen when it is empty:

```scheme
(typed
  (: average (-> (l : (Listof Integer) where (pair? l)) Integer))
  (define (average l) (quotient (apply + l) (length l)))
  (average '(1 2 4)))
(typed (use average)
  (: average-or-0 (-> (Listof Integer) Integer))
  (define (average-or-0 l) (if (pair? l) (average l) 0)))
(typed (use average) (average '()))
```
```text
2
in (average '())
   '() has to be (Pairof Integer (Listof Integer))
```

The first `average` moves the question to its callers, and there it is asked again, each time somebody writes
`(average ...)`. The second answers it. Which of the two is better is not a question for a checker. That one of them
is needed is.

(What does `(use average)` do? Each `(typed ...)` is an island. It knows Scheme and what stands in it, and what it
takes from another `typed` it has to name. [Chapter 16](#16-typed-code-meets-other-code) says why.)

### What it costs

No program can tell, for every program, whether it will fail. (This follows from [Rice's
theorem](https://en.wikipedia.org/wiki/Rice%27s_theorem), of 1953, which says the same of every question about what
programs compute.) So a checker that always answers has to be wrong sometimes, and all that its author can choose is
in which direction:

```scheme
(typed (+ 1 (string->number "42")))
```
```text
in (+ 1 (string->number "42"))
   (string->number "42") can be #f and has to be Number
   each call can give another value: give this one a name with let, and test that
```

This is refused, and it would never fail. What the checker knows about `string->number` is that it gives a number or
`#f`. To know that it gives a number for *this* string, it would have to run it.

| | the program works | the program fails |
|---|---|---|
| **accepted** | what one wants | a hole in the checker, or something that it does not promise ([chapter 17](#17-how-a-checker-goes-wrong)) |
| **refused** | the price | what one pays it for |

This checker keeps the upper right corner empty, as far as it promises something, and it accepts that the lower left
one is not empty. So a refusal does not say "this program is wrong". It says "I cannot see that it is right", and
those are the words in its messages. When you know better you can show it, with a test or with a proof ([chapter
4](#4-what-a-test-tells)).

How much does a type checker find? For two languages somebody has counted. Gao, Bird and Barr took 400 bugs that had
been fixed in public JavaScript projects. With the repair in front of them they wrote type annotations around each
bug, and asked TypeScript and Flow. [Each of the two would have found 60 of
them](https://earlbarr.com/publications/typestudy.pdf), and that is 15 percent. A [study of Python
programs](https://swag.uwaterloo.ca/publications/an-empirical-study-of-type-related-defects-in-python-projects.html)
found about the same. Those were bugs that had been checked in, where others could see them, and such bugs have
usually been tested and reviewed before. And the types were the simple ones, without anything from chapters 9 to 15.

**Try it.**

1. `(define (middle v) (vector-ref v (quotient (vector-length v) 2)))` fails for some vectors. Which? Write a type
   line that keeps them out, after the pattern of `average`. A vector of integers is a `(Vectorof Integer)`, and
   `(vector-length v)` can stand after `where`.
2. Write a procedure, with a type line, that is refused although it never fails. Then run it all the same: write
   `begin` instead of `typed`.

## 2. A type is a set of values

These are the most important types of this library. The notation is that of [Typed
Racket](https://docs.racket-lang.org/ts-guide/), its nearest relative:

| Written | The set |
|---|---|
| `Integer` `Real` `Number` `String` `Symbol` `Char` `Boolean` | what the name says |
| `Natural` | the whole numbers from 0 on |
| `'tea` `#f` `'()` `7` | one value |
| `(U A B)` | everything that is in A or in B: a *union* |
| `(Pairof A D)` | pairs with a car in A and a cdr in D |
| `(Listof A)` | lists of any length with elements in A, the empty one too |
| `(List A B C)` | lists of three elements, the first in A, the second in B, the third in C |
| `(Vectorof A)` | vectors of any length with elements in A |
| `Any` and `Nothing` | every value, and no value |
| `Void` | what `set!` and `display` give: nothing that a program should look at |

Symbols, booleans, whole numbers and `'()` can be written as types. A string cannot, but the checker thinks of `"tea"`
as a set too, and its messages say so.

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
in (ann '(1 2 "x") (Listof Integer))
   '(1 2 "x") is (List 1 2 "x") and has to be (Listof Integer)
5
in (ann 3.0 Integer)
   3.0 is Float and has to be Integer
```

The question is the same each time: **is this set inside that one?** If it is, a value from the first can stand
wherever one from the second is wanted. Textbooks call the first a *subtype* of the second. `'tea` is a subtype of
`Symbol`, because one symbol is a symbol. `(List Integer Integer)` is a subtype of `(Listof Integer)`. And `Nothing`
is a subtype of everything, since no value is in it that could be in the wrong place.

The last line shows a trap of Scheme. `(integer? 3.0)` is `#t`, but `(vector-ref v 3.0)` is an error, and so are other
places that want a whole number. So `Integer` is what `exact-integer?` says yes to, and `3.0` is a `Float`. An exact
number that is not whole, such as `1/2`, is a `Fraction`.

### Four questions

"Is this set inside that one?" is one question about two sets. A checker needs three more. Suppose the value of `x` is
an `Integer`, a `String` or `#f`:

| where in the program | the checker asks | here | its name |
|---|---|---|---|
| `x` stands where a number is wanted | is every value of the first also in the second? | no | `fits?` |
| `(string? x)` has said yes | what is in both? | `String` | `meet` |
| `(string? x)` has said no | what is in the first and not in the second? | `(U Integer #f)` | `minus` |
| `(if test x 0.5)` is over | what is in the one or in the other? | `(U Integer String #f Float)` | `join` |

One can ask them at the prompt, without a checker. `parse` reads a type, and `show` writes one:

```scheme
(import (patina typed types))
(define (type t) (parse t standard-types))
(define T (type '(U Integer String #f)))
(fits? T (type 'Number))
(show (meet T (type 'String)))
(show (minus T (type 'String)))
(show (join T (type 'Float)))
(fits? (type '(Pairof Boolean Integer))
       (type '(U (Pairof #t Integer) (Pairof #f Integer))))
```
```text
#f
String
(U Integer #f)
(U Integer String #f Float)
#t
```

Look at the last question. `(Pairof Boolean Integer)` is not inside the first of the two types, nor inside the second.
But each single pair is in one of them, and that is what counts. A type is the values that are in it, and not the way
it is written.

`x` needs no mark that says which of the three it is. An integer in `(U Integer String #f)` is the same integer as
everywhere else, and `string?` can ask it, because in Scheme every value knows what kind of thing it is. Unions cost
nothing, and they need nothing that is not there already.

Some of these sets cannot be written as a type. What is an `Integer` and not 7? The library says: an `Integer`. That
is too much. And sometimes there is an exact answer, and the library does not look for it. What is in `(Pairof Boolean
Boolean)` and not in `(Pairof #t #t)`? It says `(Pairof Boolean Boolean)`. (The exact answer is a union. Can you find
it? With `(Pairof #t #t)` it has nothing in common, so `meet` gives `Nothing`, and the two together are the whole.)

But these answers are wrong in the right direction. **`meet` and `minus` may answer with too much, and never with too
little. `fits?` may say no where a yes would be right, and never the other way round.** A checker that relies on such
answers refuses a right program now and then. It never accepts a wrong one because of them.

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
(typed (use evaluate) (evaluate '(add 1 (mul 2 3))))
```
```text
5
in (evaluate '(add 1 (mul 2 3)))
   '(add 1 (mul 2 3)) is (List 'add 1 (List 'mul 2 3)) and has to be Exp
```

The definition of `Exp` reads like a grammar, and it is one: the set of all S-expressions that belong to this
language. No new data type has come into being. An `Exp` is still a list that you can quote and print.

What is it good for? Add negation to the language and forget it in the evaluator. Whoever has added a node to the
syntax tree of a compiler knows the search for all the places that must learn about it. Here the checker does the
search:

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

There was some luck in it. `(neg x)` was found because it is shorter than what the `else` expects. A new node with
three parts would have been taken for an `if0`. So write a clause for each node, and no `else`. Then the checker names
the one that is missing:

```scheme
(typed
  (define-type Exp3 (U Integer (List 'add Exp3 Exp3) (List 'mul Exp3 Exp3)))
  (: evaluate3 (-> Exp3 Integer))
  (define (evaluate3 e)
    (cond ((exact-integer? e) e)
          ((eq? (car e) 'add) (+ (evaluate3 (cadr e)) (evaluate3 (caddr e)))))))
```
```text
evaluate3: in (cond ((exact-integer? e) e) ((eq? (car e) 'add) (+ (evaluate3 ...) ...)))
   it can be that no clause applies, and the value has to be Integer
   then e is (List 'mul Exp3 Exp3)
```

And where do such data come from? Often from `read`. What `read` gives can be everything, so its type is `Any`, and a
program has to look before it can say `Exp`:

```scheme
(typed (use Exp)
  (: to-exp (-> Any Exp))
  (define (to-exp x)
    (cond ((exact-integer? x) x)
          ((and (list? x) (= (length x) 3) (eq? (car x) 'add))
           (list 'add (to-exp (cadr x)) (to-exp (caddr x))))
          ((and (list? x) (= (length x) 4) (eq? (car x) 'if0))
           (list 'if0 (to-exp (cadr x)) (to-exp (caddr x)) (to-exp (cadddr x))))
          (else (error "not an expression:" x)))))
(to-exp '(add 1 (mul 2 3)))
```
```text
error: not an expression: (mul 2 3)
```

### Types that contain themselves

`Exp` contains itself, and so does `(Listof Integer)`: the cdr of such a list is one again. How does one find out
whether one such set is inside another? Here is a type that somebody has defined for themselves, and it is the same set
as `(Listof Integer)`:

```scheme
(typed
  (define-type Numbers (U '() (Pairof Integer Numbers)))
  (: from-list (-> (Listof Integer) Numbers))
  (define (from-list l) l)
  (: to-list (-> Numbers (Listof Integer)))
  (define (to-list n) n))
```

It is accepted, both ways. The checker asks: is `(Listof Integer)` inside `Numbers`? The empty list is. And a pair is,
if its car is an `Integer` and its cdr, a `(Listof Integer)`, is in `Numbers`. But that is the question we came from.
A naive checker would go round for ever. This one remembers which questions it is working on, and when one of them
comes back it says yes.

Why is that right? Suppose the answer were no. Then there are lists of integers that are not in `Numbers`. Take the
shortest of them. It is not the empty list, for there the checker has looked. So it is a pair. Its car is an integer,
and there the checker has looked too. So it must be the cdr that is not in `Numbers`. But the cdr is a list of
integers as well, and it is shorter, and ours was the shortest. So there is none at all. Going round once without
finding a reason for "no" is enough.

And if no question ever comes back? Somebody can define a type that grows while one looks into it. First comes an
integer, then a list of integers, then a list of lists of integers, and so on. Then each question leads to one about a
larger type. So the checker counts its steps, and after 30,000 of them it says no. **Every question about types is
answered.** Such a no is wrong in the right direction again: a right program may be refused because of it, and no
wrong one is accepted.

### How others do it

| | |
|---|---|
| TypeScript, Flow | As here: [unions](https://www.typescriptlang.org/docs/handbook/2/everyday-types.html#union-types) of values that exist anyway, and types with one value such as `"add"` |
| ML, Haskell, Rust | A data type *makes new values*, each with a constructor in front, in Haskell for example `Add (Num 1) (Num 2)`. A quoted list is not one of them. In exchange it is always clear which data type a value belongs to, and most types can be left out, because the checker finds them (in Rust only [inside a procedure](https://doc.rust-lang.org/book/ch03-03-how-functions-work.html)) |
| Java, C# | A class is a subtype of [what it says it extends or implements](https://docs.oracle.com/javase/specs/jls/se25/html/jls-4.html#jls-4.10.2), whatever its objects contain |

In the first group a type is a description that you put on your data. In the others the data are made for the type.
For a language whose programs are full of quoted lists, only the first is possible without rewriting them.

**Try it.**

1. What is in `(Listof Nothing)`? In `(Pairof Integer Nothing)`? In `(U Integer Any)`?
2. Give `Exp` variables: add `Symbol` to the union, and look at the complaints before you change `evaluate`.
3. Write a type for JSON as your favourite library represents it, and `ann` a quoted value with it that has a mistake
   deep inside.

## 3. A checker in forty lines

This chapter builds the smallest checker that can do something useful for Scheme. Type it in, or read it: it is small
enough for that. (It is also in `examples/typed/forty-lines.scm`, and [chapter 17](#17-how-a-checker-goes-wrong) comes
back to it.) In it a type is a list of *kinds*, and there are seven of them:

```scheme + forty-lines.scm
(define everything '(integer string symbol false true null pair))
```

A set needs three operations. What is in both? What is in the first and not in the second? What is in one or the
other?

```scheme + forty-lines.scm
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

The checker knows a few procedures. Some are tests, and for them it knows which kinds they say yes to. For the others
it knows what they need and what they give:

```scheme + forty-lines.scm
(define tests '((integer? integer) (string? string) (symbol? symbol) (null? null) (pair? pair) (not false)))
(define procedures
  '((string-length (string) -> (integer)) (symbol->string (symbol) -> (string))
    (+ (integer) (integer) -> (integer))))
```

And here it is. It has the shape of an evaluator, a procedure that runs such expressions, as `evaluate` does in
chapter 2: a `cond` with a clause for each kind of expression. What an evaluator keeps in its environment, the values
of the variables, are sets here, in `known`. And what it returns is a set.

```scheme + forty-lines.scm
(define (type-of e known)               ; known: ((name kind ...) ...)
  (cond ((exact-integer? e) '(integer))
        ((string? e) '(string))
        ((boolean? e) (if e '(true) '(false)))
        ((symbol? e) (cdr (assq e known)))
        ((eq? (car e) 'if)
         (type-of (cadr e) known)       ; only for its complaints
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
  (define (now x kinds in?)
    (cons (cons x ((if in? both without) (cdr (assq x known)) kinds)) known))
  (cond ((symbol? test) (now test '(false) (not yes?)))
        ((and (pair? test) (assq (car test) tests) (symbol? (cadr test)))
         (now (cadr test) (cdr (assq (car test) tests)) yes?))
        (else known)))
```

Three places are worth a second look.

**The clause for `if` takes both branches.** An evaluator looks at the value of the test and goes one way. A checker
does not have the value, so it goes both ways, and what comes out can be what comes out of either.

**Each branch has its own `known`.** Where `(string? x)` said yes, `x` is what it was before and a string. Where it
said no, `x` is what it was before, without the strings. This is what makes it a checker for *Scheme*. In Java or C
the type of a variable is the same everywhere. (Java can [name the value anew](https://openjdk.org/jeps/394) where a
test said yes.) Scheme programs are full of variables that can be several things, and of tests that tell which.

**`need` is the only place that complains.** It does not ask whether two types are equal. It asks what is left over:
which of the values that may come are not among those that can be used?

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

The second program forgot that something can be neither a string nor a symbol, and the message names what was
forgotten. The last line shows how exact this is. Where `(not x)` said yes, `x` can only be `#f`.

The library of this document is more than a hundred and fifty times as large. It is the same checker. Its types can
say what is *in* a pair or a vector (chapters 2 and 7), it knows procedures (5 and 6), loops (8) and numbers (9 to
12), and it has a rule for every form of R7RS, except for two that hardly anybody uses ([appendix
C](#c-what-is-left-out)). But at its centre there is a procedure that takes an expression and what is known and
returns a set, and a clause for `if` that learns something for each branch.

### When is a clause right?

There is one sentence that tells, and every clause has to keep it:

> If the value of each variable is in its set, and the checker does not complain, then no procedure gets a value that
> it does not take, and what comes out, if anything does, is in the set that the checker gives.

Put a clause beside the same clause of an evaluator, and look. Take `(if a b c)`, and suppose that the three parts
keep the sentence. For `b` the checker has a smaller set for a variable that was tested. That is right, since `b` runs
only after a yes. The value of the whole is that of `b` or that of `c`. Its set is the union of the two, so the value
is in it. And nothing is called here that is not called in one of the parts. So `if` keeps the sentence too.

If every clause does, then so does every program: it is made of parts, and the parts are made of smaller ones, down to
constants and variables. (This is an induction, along the text of the program. For loops, and for procedures that call
themselves, it goes along the steps of the run: that is in chapters 5 and 8.) Such a checker is called **sound**.
Nearly each time that this library accepted a wrong program, one clause did not keep the sentence, and you can use it
to look for more. The third exercise has a clause that does not keep it.

**Try it.**

1. Add `car` and `cdr`. What do they need? What do they give? You will find that `(+ 1 (car x))` is refused even where
   it should not be, and see why a type for pairs has two parts.
2. Add `(let ((y e)) body)`. Then check `(let ((y x)) (if (string? y) (string-length x) 0))`. It is refused, and it
   cannot fail. What would the checker have to know?
3. Add `(begin (set! x e) body)`, in the obvious way: `x` now has the type of `e`. Then find a program that is
   accepted and fails. (There is one in which the `set!` stands in the test of an `if`. And if procedures come in,
   there are many more: chapter 4 has one.)

## 4. What a test tells

A type line is a statement about *needs*: this procedure needs a string there. A test produces *facts*: here `x` is a
string. Checking a program means going through it with a list of facts and settling each need from it.

The small checker of chapter 3 learned from a test only if it was exactly `(string? x)`. The real one finds out what
*any* expression tells. For each expression it computes not one thing but five:

| | for `(string? x)` | for `x` | for `(car p)` |
|---|---|---|---|
| the type of its value | `Boolean` | what is known of `x` | what is known of the car of `p` |
| the facts if the value counts as true | `x` is a `String` | `x` is not `#f` | the car of `p` is not `#f` |
| the facts if it is `#f` | `x` is not a `String` | `x` is `#f` | the car of `p` is `#f` |
| a name for the value | none | `x` | `(car p)` |
| what is so as soon as there is a value | nothing new | nothing new | nothing new |

The last one looks useless in these three. But take `(assert (pair? l))`, which stops the program if the test says no.
It has a value only if `l` is a pair. So whatever comes after it in the program can rely on that.

And here is the rule for everything that decides: `if`, `cond`, `and`, `or`, `when`, `case`. The two sides are looked
at one after the other, the first with the facts of a yes and the second with those of a no. If the facts of one side
cannot be true together with what is known, there is no such run, and that side is not looked at.

Everything else follows from asking what a form *says*. When `(and a b)` is true, the facts of `a` hold and those of
`b`. When `(or a b)` is true, one of the two holds, and nobody knows which. So these two programs, which differ in one
word, get different answers, and rightly:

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

In the second one `(cdr l)` is looked at only if `l` is no pair. And if the test said yes because `l` is a pair,
`(cdr l)` can still be empty.

Simple sums and sizes of constants are computed: `(ann (string-length "abc") 3)` is accepted. And a test of a size
tells something too. After `(if (= (length l) 2)` the checker knows that `l` has two elements.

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

`error` does not return, so whoever gets to `(car l)` has a list that is not empty. And `assq` gives a pair or `#f`;
after `(if entry` it is a pair. This is how Scheme programmers write, and none of it had to be written differently.

### Your own tests

A procedure that tests something can say so in its type. After the second colon stands what a yes means for its
argument, or for the first one if it takes several:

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
   this can say yes, and I cannot see that x is String then
string-like?: in (string? x)
   this can say no, and I cannot see that x is not (U String Symbol) then
   if a no is to say nothing, write / Nothing at the end of the type
```

The promise is checked in both directions. A yes has to mean what the line says, and a no has to mean the opposite. If
a no says nothing, write `/ Nothing` at the end: with `(-> Any Boolean : String / Nothing)` a yes means a string, and
after a no nothing is known. (Behind the `/` stands what the value is *not* after a no. And no value is in `Nothing`,
so this says nothing.)

This works for whole grammars. The test for the expressions of chapter 2 is what anybody would write:

```scheme
(typed
  (define-type Exp (U Integer (List 'add Exp Exp)))
  (: exp? (-> Any Boolean : Exp))
  (define (exp? x)
    (or (exact-integer? x)
        (and (list? x) (= (length x) 3) (eq? (car x) 'add) (exp? (cadr x)) (exp? (caddr x)))))
  (list (exp? '(add 1 (add 2 3))) (exp? '(add 1))))
```
```text
(#t #f)
```

TypeScript has the same declaration,
[`x is string`](https://www.typescriptlang.org/docs/handbook/2/narrowing.html#using-type-predicates), and believes it,
so a predicate that lies makes everything wrong that is built on it. Flow, another checker for JavaScript, [looks into
the body](https://flow.org/en/docs/types/type-guards/) as this one does.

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
something about *names whose value never changes*: variables that nobody assigns, parts of lists as `car`, `cadr` and
the like take them, fields of records that have no modifier, sizes. They teach nothing about variables that are
assigned somewhere (it does not matter where, or whether the program ever gets there), about elements of vectors, and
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

`(assert test)` stops the program if the test says no. So what comes after it can rely on the test, and the checker
needs no special rule for that. It is an `if` with an `error`. There are three ways in all, and the rest of this
document is about them:

1. **The checker sees it.** Nothing has to be written.
2. **The program tests it**, with `if`, `cond` or `assert`. That costs a moment of its running time, and one has to
   think about what happens otherwise.
3. **Somebody gives a reason**, that is, a proof. This is for what no test can decide in reasonable time, or what one
   would rather know before. [Chapter 15](#15-a-proof-where-the-machine-gives-up) has an example.

The second way is easy, and that is its danger. An `assert` says where the program stops, and not that it will not
stop. If you put one wherever the checker complains, the complaints are gone and the mistakes are still there. They
only come up later. So first ask whether the checker is right.

Most typed languages also have a fourth way, a word that means "believe me". Here it is `(trust e T)`. It is checked
by nobody, and the summary of `check-file` counts how often it is used. In C it is a pointer cast, in TypeScript
[`as`](https://www.typescriptlang.org/docs/handbook/2/everyday-types.html#type-assertions), in Haskell
[`unsafeCoerce`](https://hackage.haskell.org/package/base/docs/Unsafe-Coerce.html), in Rust some of what
[`unsafe`](https://doc.rust-lang.org/book/ch20-01-unsafe-rust.html) is for. When you compare type systems, look for
that word first, and at how often people need it.

(If you know TypeScript: its `any` is such a word too, and it is not our `Any`. A value of type `any` may be used for
everything, and nobody looks. Our `Any` is what TypeScript calls `unknown`. Everything fits into it, and one can do
little with it before a test.)

Learning from tests is called *occurrence typing*, because each occurrence of a variable can have a type of its own.
Sam Tobin-Hochstadt and Matthias Felleisen worked it out [for Typed
Racket](https://www2.ccs.neu.edu/racket/pubs/icfp10-thf.pdf), after looking at how Scheme programmers argue that their
programs are right. Today TypeScript, Flow, [Kotlin](https://kotlinlang.org/docs/typecasts.html) and the checkers for
[Python](https://typing.python.org/en/latest/spec/narrowing.html) have it too, mostly under the names *narrowing* and
*smart cast*.

**Try it.**

1. Accepted or refused? Decide first, then ask. `x` and `y` are `Any`.
   `(if (or (string? x) (string? y)) (if (string? x) (string-length x) (string-length y)) 0)`
2. The third exercise of chapter 3 asked for a program that a naive `set!` lets through. Is `forgets` one?
3. The standard procedure `integer?` has the type `(-> Any Boolean : (U Integer Float) / Integer)`. With a `/` there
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
(typed (use repeat) (repeat 3 "ab"))
(typed
  (: repeat2 (-> String Integer String))
  (define (repeat2 s n)
    (if (<= n 0) #f (string-append s (repeat2 s (- n 1))))))
```
```text
in (repeat 3 "ab")
   3 has to be String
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
know the body at all. **A type line is a border: on each side of it, one can forget what is on the other.**
Programmers know this from good documentation. The difference is that here somebody looks whether it is true.

`repeat` calls itself, and the call inside is treated like any other: `(repeat s (- n 1))` is a string because the
line says so, although we are just finding out whether the line is true. Is that not circular? It is, and that does no
harm, but one has to know what it shows. Look at this one:

```scheme
(typed
  (: anything (-> Integer String))
  (define (anything n) (anything n)))
```

It is accepted. Everything that `anything` ever gives is a string. It gives none, because it never ends. What a type
line promises is always: *if there is an answer, it is one of these.* A checker that also wants to promise an answer
has to look for something that gets smaller with each call, and must refuse every procedure where it does not find it.
Lean does that, and so does this library in the one place where it matters ([chapter
12](#12-your-own-tests-in-types)).

### Without a type line

Inside a program most small procedures need no type line. A procedure that has none has no type either. **Its text is
read again at each call, as if it stood there.** (And if it calls itself? Then it is read in rounds, as a loop is.
That is [chapter 8](#8-loops).)

```scheme
(typed
  (define (twice f x) (f (f x)))
  (list (twice (lambda (n) (* n n)) 3)
        (twice (lambda (s) (string-append s "!")) "hey")))
(typed
  (define (two-times f x) (f (f x)))
  (two-times (lambda (s) (string-length s)) "hey"))
```
```text
(81 "hey!!")
in (string-length s)
   s is Natural and has to be String
   this is what it does for (f (f x))
   this is what it does for (two-times (lambda (s) (string-length s)) "hey")
```

`twice` works for whatever it works for, and nobody had to say what that is. The price can be seen in the last answer.
The complaint is about a line inside a procedure that perhaps somebody else has written. For this reason it also lists
the calls that lead there, the innermost first.

A procedure can also be handed on, and then the call stands somewhere else. In this case the place that takes it says
what it will be given. And if that place says nothing either?

```scheme
(typed
  (define (add-one x) (+ x 1))
  (map add-one '(1 2 3)))
(typed
  (define (add-two x) (+ x 2))
  (define steps (list add-two))
  ((car steps) 1))
```
```text
(2 3 4)
add-two: in (+ x 2)
   x is Any and has to be Number
   nobody has said what x is: add-two needs a type line, such as (: add-two (-> ...))
```

`map` says that `add-one` will get the elements of the list, and so it is read for an integer. `list` takes anything,
and what somebody does later with the list cannot be seen here. So `add-two` is read as if it could get *any* value,
and that is not good enough. The same is done, at the end, with a procedure that nobody has called: it is read for
arguments of which nothing is known. If that finds a mistake, then either there is one, or a type line is missing. And
it is done with a procedure that is handed on as an `Any`. Typed code can never call that, but code that nobody checks
may, and with anything.

A complaint inside a procedure without a type line can be puzzling. It speaks of types that nobody has written, and if
the procedure calls itself, they are the guess of some round. Then the best answer is a type line for this procedure.
Either the complaint goes away, because now it is said what was meant, or it comes back in words that you know.

There is one thing that cannot be had without a type line. No other `(typed ...)` can use the procedure, unless it is
right for every value:

```scheme
(typed (use twice) (twice abs -5))
(typed (define (both x) (list x x)))
(typed (use both) (both 1))
```
```text
in (use twice)
   nobody has said what twice takes and gives, and without that only its own form can call it: it needs a type line, such as (: twice (-> ...))
(1 1)
```

`use` brings the type of a thing ([chapter 16](#16-typed-code-meets-other-code)), and `twice` has none. The checker
could keep its text. But then a change in the body, by somebody who sees nothing but this body, could break a program
elsewhere, and nobody would have promised anything.

| | with a type line | without |
|---|---|---|
| the body is read | once, at the definition | at each call |
| a complaint is about | the call, or the body | something in the body, and the calls on the way there |
| it can be used for | what the line says | everything for which it works |
| if nobody calls it | it is checked all the same | it is read for arguments of which nothing is known |
| another `(typed ...)` | can use it | cannot, unless it is right for everything |

So a type line is for what others use, and a library must have one for each procedure that it exports. For the rest
one can leave it to taste. The templates of C++ are read in nearly this second way, once more for each new combination
of types. That is why a mistake in the use of `std::sort` is reported somewhere inside of it. (Since 2020 a template
can say what it needs, with *concepts*. That is [half a type line](https://www.stroustrup.com/good_concepts.pdf): each
call is checked against it, but the body is not.)

### Procedures as arguments

`at-half` wants a procedure. Which ones are good enough?

```scheme
(typed
  (: at-half (-> (-> Real Real) Real))
  (define (at-half f) (f 1/2)))
(typed (use at-half) (at-half (lambda (n) (if (even? n) 0 1))))
(typed (use at-half) (at-half (lambda (z) (if (string? z) 0 1))))
```
```text
in (even? n)
   n can be (U Fraction Float) and has to be Integer
1
```

The first `lambda` takes only integers, and `at-half` calls it with 1/2. (Scheme has `(even? 4.0)` too. This library
does not allow it: whoever asks whether 4.0 is even has rarely meant to.) The second one is prepared for things that
will never come. That does no harm. And both give integers, where any real number would have been fine.

| Wanted: `(-> Real Real)`. Offered: | |
|---|---|
| `(-> Real Integer)` | good enough: it promises more than was asked for |
| `(-> Any Real)` | good enough: it needs less than it will get |
| `(-> Integer Real)` | not good enough: it needs more than it may get |
| `(-> Real (U Real #f))` | not good enough: it promises less |

So when we ask whether one procedure type is inside another, the results are compared as usual, and the arguments *the
other way round*: what the procedure will be given has to be inside what it takes.

Textbooks say that procedure types are *contravariant* in their arguments. Many find this rule hard to believe, and
not every language keeps it. TypeScript [compares the parameters of methods in both
directions](https://www.typescriptlang.org/docs/handbook/release-notes/typescript-2-6.html) and is content if one of
them fits. Its handbook [says itself that this is
unsound](https://www.typescriptlang.org/docs/handbook/type-compatibility.html#function-parameter-bivariance). The
reason is arrays: an array of dogs should pass where an array of animals is wanted, although somebody may put a cat
into it. ([Chapter 7](#7-things-that-change) is about that.) When you are unsure, do not think about sets. Think of
somebody who asks you for a procedure, and will then call it with whatever they announced.

### Types also go in

In `(at-half (lambda (n) ...))` nobody said what `n` is, and the checker knew it all the same. How?

A type does not only come out of an expression. One also goes in, namely *what is wanted*. The first argument of
`at-half` is looked at with the words "wanted is a `(-> Real Real)`", and so the `lambda` learns that its `n` is a
`Real` and that its body has to give one. An `if` hands the wish on to both sides, a `let` to its body, a procedure
with a type line takes it from there. What has no use for a wish gives the type that it has, and the two are compared.

Textbooks call this *bidirectional* checking. It is why one type line at the top of a procedure saves so many inside
of it.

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
type of an expression with two values:

```scheme
(typed
  (: smallest+largest (-> Real Real * (Values Real Real)))
  (define (smallest+largest x . more)
    (values (apply min x more) (apply max x more)))
  (let-values (((low high) (smallest+largest 3 1 2)))
    (- high low)))
```
```text
2
```

### What never returns

`Nothing` is the set without values, and a procedure with `Nothing` as its result says that it never gives one.
`error` is such a procedure, and one can write others. The best example is a continuation. If you call it, your own
computation is gone:

```scheme
(typed
  (: place-of (-> Integer (Listof Integer) (U Integer #f)))
  (define (place-of x l)
    (call-with-current-continuation
      (lambda (return)
        (let loop ((l l) (i 0))
          (if (null? l) (return #f))
          (if (= x (car l)) (return i))
          (loop (cdr l) (+ i 1))))))
  (list (place-of 7 '(5 6 7)) (place-of 1 '())))
```
```text
(2 #f)
```

After `(if (null? l) (return #f))` the checker knows that `l` is not empty, for the same reason as after an `error`.

### How others do it

ML and Haskell *infer* a type line for each procedure, from the inside out: from `(f (f x))` alone they find that
`twice` takes a procedure from any type to the same type. This is a beautiful algorithm. Hindley published it in 1969,
and [Milner](https://homepages.inf.ed.ac.uk/wadler/papers/papers-we-love/milner-type-polymorphism.pdf), who had not
known of it, again in 1978. With it one seldom has to write a type line. It needs types where the best one can always
be found, and with unions, subsets and learning from tests there is [often no best
one](https://arxiv.org/abs/2311.10426). Languages of this kind ask for a line at the borders. TypeScript (for the
arguments), Typed Racket and this library agree on that. Rust asks for one too, although it is of the other kind: what
a procedure promises should not change because somebody changes its body.

**Try it.**

1. Is `string-length` good enough where `(-> String Real)` is wanted? Where `(-> Any Integer)` is wanted? Check your
   answer with `ann`.
2. `(: compose (-> (-> Integer Integer) (-> Integer Integer) (-> Integer Integer)))` is a type line for a procedure
   that everybody has written once. Leave it away, and use `compose` for a string and for a number.
3. `anything` promises a string and never gives one. Find a type line for a procedure that, if it is true, says that
   the procedure never returns. (There is a type with no values.)

## 6. For every A

What is the type of a procedure that gives the first element of a list, or something else if there is none? It works
for lists of numbers and for lists of strings, and it has only one body.

```scheme
(typed
  (: first-or (All (A) (-> (Listof A) A A)))
  (define (first-or l other) (if (null? l) other (car l)))
  (+ 1 (first-or '(5 6) 0)))
(typed (use first-or) (string-length (first-or '() "none")))
(typed (use first-or) (+ 1 (first-or '(5 6) "none")))
```
```text
6
4
in (+ 1 (first-or '(5 6) "none"))
   (first-or '(5 6) "none") can be "none" and has to be Number
```

`(All (A) ...)` reads: *for every type A*. `A` is a blank, and each call fills it in. In the first call it is
`Integer`, in the second `"none"`. The third call is the interesting one. Nobody has said what `A` is there, so the
checker must find it:

| argument | wanted | so |
|---|---|---|
| `'(5 6)`, a list of integers | `(Listof A)` | A has at least the values of `Integer` |
| `"none"` | `A` | A has at least `"none"` |

The smallest set that has both is `(U Integer "none")`, and this is `A`. The arguments are fine with that. But the
result is an `A` too, and `+` does not like it.

### Guess, and then check

It is not always so simple. Here a procedure is among the arguments, and what it gives comes back to it:

```scheme
(typed
  (: times (All (A) (-> Integer (-> A A) A A)))
  (define (times n f x) (if (= n 0) x (times (- n 1) f (f x))))
  (times 3 (lambda (x) (* 2 x)) 1))
(typed (use times) (times 3 (lambda (x) (number->string (+ x 1))) 1))
```
```text
8
in (+ x 1)
   x can be String and has to be Number
```

In the second call `A` has to hold the 1. With that the `lambda` gives a string. So `A` has to hold strings as well.
With that `(+ x 1)` is wrong. The method in general has three steps:

1. Go through the arguments and collect what the blank has to hold. Values come first, and procedures after them,
   since what they give depends on what they are given.
2. Do it again with the larger set, until nothing is added.
3. *Now check every argument with the set that was found*, as if somebody had written it there.

Only the third step counts. The first two may be a clever guess, and no mistake in them can do any harm. (This library
had to learn that. An earlier version read the `lambda` once, and accepted the program above.) But then the third step
may not believe anything just because it was found out during the first two. That is easily said, and [chapter
17](#17-how-a-checker-goes-wrong) has a mistake of this kind.

**Inference is a guess, and then it is checked.** You will meet this again for loops in chapter 8, and in chapter 14
for proofs.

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

In `same`, `x` is a string at that point, and `"surprise"` is a string too. Still it is no `A`: for the call
`(same "boo")` the blank may have been filled in with the set that has only `"boo"` in it. And `evens` needs something
of its elements that not every type has. There are two ways to repair it. Say `Integer` instead of `A`. Or let the
caller bring what is missing:

```scheme
(typed
  (: keep (All (A) (-> (-> A Boolean) (Listof A) (Listof A))))
  (define (keep good? l)
    (cond ((null? l) '())
          ((good? (car l)) (cons (car l) (keep good? (cdr l))))
          (else (keep good? (cdr l)))))
  (keep even? '(1 2 3 4)))
(typed (use keep) (keep even? '(1 2 "3" 4)))
```
```text
(2 4)
in (keep even? '(1 2 "3" 4))
   even? is (-> Integer Boolean) and has to be (-> (U 1 2 "3" 4) Boolean)
   it takes Integer and may be given "3"
```

The type of `keep` says that the procedure and the list have to fit together, whatever they are about. It is the same
sentence that the documentation of such a procedure would contain, and it is shorter. (The name `A` is known in the
whole body. A type line for a procedure inside of `keep` can use it.)

### A test as an argument

`keep` gives back a `(Listof A)`. If it was given `string?`, one knows more than that: what is left are strings. The
type can say so, with a second blank for what the test finds out:

```scheme
(typed
  (: keep-if (All (A B) (-> (-> A Any : B / Nothing) (Listof A) (Listof B))))
  (define (keep-if good? l)
    (cond ((null? l) '())
          ((good? (car l)) (cons (car l) (keep-if good? (cdr l))))
          (else (keep-if good? (cdr l)))))
  (: lengths (-> (Listof Any) (Listof Natural)))
  (define (lengths l) (map string-length (keep-if string? l)))
  (list (lengths '("one" 2 three "four")) (keep-if even? '(1 2 3 4))))
```
```text
((3 4) (2 4))
```

`(-> A Any : B / Nothing)` is a procedure that takes an `A`, and what it says yes to is a `B`. For `string?` this `B`
is `String`, so `string-length` can be called with every element of the new list. `even?` promises nothing about
kinds, and then `B` is what was in the list before. (The `/ Nothing` says that a no may mean anything. Without it,
only tests such as `string?` fit, for which a no means the opposite of a yes.)

In the body there is one place where `(car l)` is known to be a `B`: behind the yes of `good?`. If you exchange the
last two clauses, so that it keeps the wrong ones, the program is refused.

### What a type can tell about the body

Here is a game. A procedure has the type `(All (A) (-> A A))` and always gives an answer. What does it do?

It gets something of which it knows nothing, and must give back something of the same unknown kind. It has only one
such thing. So it returns its argument, and we know that without having seen it! In 1989 Philip Wadler called
statements of this kind [theorems for free](https://homepages.inf.ed.ac.uk/wadler/topics/parametricity.html). Another
one: a procedure of type `(All (A) (-> (Listof A) (Listof A)))` can only drop, repeat and rearrange elements. It
cannot look at them.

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

`number?` may look at anything, so it may look at an `A`. The type of `cheat` is right, since both answers are lists
of the right kind. But it says less than the same type says in Haskell. Whoever moves an idea from one typed language
to another should look for such things first: what a type promises depends on everything else that the language can
do.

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
(typed (use both3) (both3 (lambda (n) (list (+ n 1)))))
```
```text
both2: in (f 1)
   1 has to be A
both2: in (f "one")
   "one" has to be A
((1) ("one"))
in (+ n 1)
   n is A and has to be Number
```

The caller of `both2` chooses one `A`, and brings a procedure for it. It may be `Symbol`, and then the body must not
call the procedure with 1. The caller of `both3` has to bring a procedure that works for every `A`, and the body
chooses, as often as it likes. The first is easy for the caller and the second for the body. When a type has *for
every* in it, ask who gets to choose. In [chapter 14](#14-when-types-are-programs) the same question comes back for
numbers, and there it separates a test from a proof.

**Try it.**

1. Write the type of a procedure that swaps the parts of a pair. How many blanks does it need?
2. What can a procedure of type `(All (A B) (-> A B))` do? Try to write one that is accepted.
3. `(define (both f) (list (f 1) (f "one")))` has no type line, and `(both list)` is accepted. Why is no `All` needed?
4. Write `all?`, which tells whether a test says yes to every element of a list, with a type for which
   `(if (all? l string?) (map string-length l) '())` is accepted. Why does the list have to come first?

## 7. Things that change

Every integer is a real number. Is every vector of integers a vector of real numbers? Here is a procedure that takes
one of the second kind, and a vector of the first:

```scheme
(typed
  (: small (Vectorof Integer))
  (define small (vector 1 2 3))
  (: halve! (-> (Vectorof Real) Void))
  (define (halve! v)
    (if (< 0 (vector-length v)) (vector-set! v 0 (/ (vector-ref v 0) 2)))))
(typed (use halve! small) (halve! small))
```
```text
in (halve! small)
   small is (Vectorof Integer) and has to be (Vectorof Real)
   who gets it can write into it, so say what it may hold, in the type line that it comes from or where it is made: (ann ... (Vectorof Real))
```

This is refused, and one may think that the checker is being difficult. So run it all the same. With `begin` in the
place of `typed` nobody asks:

```scheme
(begin (halve! small) (even? (vector-ref small 0)))
```
```text Patina
error: even?: expected integer, got non-integer
```

`halve!` was right: into a vector of real numbers one may put 1/2. The last line was right too: from a vector of
integers one gets integers. What went wrong is that both talked about the *same vector*. After the call, `small` has
1/2 in it and still says `(Vectorof Integer)`.

The way out is to look again at what a set of vectors is. `(Vectorof Real)` is not only a statement about what comes
out of `v`. It also says what may be put in: any real number. `small` does not allow that, so it is not in the set.
Who only reads wants nothing but real numbers to come out, and from `small` nothing else does. Who writes wants every
real number to go in, and into `small` only integers may go. And with a vector one can do both. **Things that can
change must have exactly the type that is wanted.** Textbooks call them *invariant*.

Java decided otherwise. There an array of `Integer` objects can be passed for an array of `Number` objects, the
compiler accepts `halve!`, and the mistake comes to light [when the program runs, as an
`ArrayStoreException`](https://docs.oracle.com/javase/specs/jls/se21/html/jls-10.html#jls-10.5). Since then each store
into an array of objects has had to look whether the object belongs there. (For the simple numbers, `int[]` in the
place of `double[]`, it is forbidden.)

It helps to know that this is hard for people as well. The thing that surprises them is that two names can be one
vector. In a course on programming languages at an American university, students were shown a program that gives a
vector a second name, changes it through that name, and prints the first. [Every third
student](https://cs.brown.edu/~sk/Publications/Papers/Published/lk-smol-tutor/paper.pdf) (table 3) expected to see the
old contents.

### Lists do not change

The same is true of pairs, as long as there is `set-car!`. But we want `(Listof Integer)` to be inside
`(Listof Real)`, and we want tests on lists to teach something. So in typed code a list is what most programmers take
it for: a value.

```scheme
(typed
  (define numbers (list 1 2 3))
  (set-car! numbers 1/2))
```
```text
in (set-car! numbers 1/2)
   here a pair never changes, because what a test said about it must stay true: make a new list, or use a vector or a record
```

This is a decision, and it is the one that takes most away from Scheme. (Smaller ones are in [appendix
C](#c-what-is-left-out). And code without types can still change a list that it got from typed code. Then the
checker's knowledge is wrong. [Chapter 17](#17-how-a-checker-goes-wrong) has the list of such things.) The developers
of Racket, which was called PLT Scheme then, decided the same [in
2007](https://blog.racket-lang.org/2007/11/getting-rid-of-set-car-and-set-cdr.html). A pair made by `cons` never
changes there, and who needs the other kind makes it with `mcons`. Their reasons were not types, but `map`, and
libraries whose data somebody else can disturb.

### What to do about vectors

A procedure that only reads could take both kinds. How does one say so? Leave out the type line. Then the text is read
at each call, and for each call it is right:

```scheme
(typed
  (define prices (vector 3 5 4))
  (define (total v)
    (let loop ((i 0) (sum 0))
      (if (= i (vector-length v)) sum (loop (+ i 1) (+ sum (vector-ref v i))))))
  (: total2 (-> (Vectorof Real) Real))
  (define (total2 v) (total v))
  (list (total prices) (total2 (vector 1 2 3))))
(typed (use total2 prices) (total2 prices))
```
```text
(12 6)
in (total2 prices)
   prices is (Vectorof Integer) and has to be (Vectorof Real)
   who gets it can write into it, so say what it may hold, in the type line that it comes from or where it is made: (ann ... (Vectorof Real))
```

In the second program something is missing: a type for vectors that are only read.
TypeScript has one,
[`readonly number[]`](https://www.typescriptlang.org/docs/handbook/2/objects.html#the-readonlyarray-type), and Kotlin
has two kinds of lists for this reason. It could be added ([appendix C](#c-what-is-left-out)).

### A new vector is still undecided

The first of these programs shows an exception that makes life easier. The `(vector 1 2 3)` in its last line is new,
and nobody else has a name for it. So it can just as well be made as a vector of real numbers. (The same goes for a
constant such as `'#(1 2 3)`. In standard Scheme nobody may write into one, and the checker relies on that: it is one
of the holes in [chapter 17](#the-promise-exactly).)

And if it has got a name? This is how vectors are used most often:

```scheme
(typed
  (: seats (-> Natural (Vectorof (U String #f))))
  (define (seats n)
    (let ((v (make-vector n #f)))
      (if (< 0 n) (vector-set! v 0 "Tom"))
      v))
  (seats 3))
```
```text
#("Tom" #f #f)
```

When `v` is made it holds only `#f`, and later a string is put into it. The checker takes it for a vector of booleans,
goes on, and meets the `vector-set!`. Then it takes back what it thought, makes `v` a vector that holds strings too,
and looks at everything again from the `let` on. At the end it sees that the result has to be a vector of
`(U String #f)`, and makes it one. It can do so because everybody who knows this vector stands in the text. Where that
is no longer so, it asks for a word from you:

```scheme
(typed
  (define v (make-vector 3 #f))
  (vector-set! v 0 "Tom"))
(typed
  (: v (Vectorof (U String #f)))
  (define v (make-vector 3 #f))
  (vector-set! v 0 "Tom")
  v)
```
```text
in (vector-set! v 0 "Tom")
   "Tom" has to be Boolean
   if it is to hold this too, say so with a type line: (: v (Vectorof ...))
#("Tom" #f #f)
```

### Variables and records

Let us call everything into which something can be written later a *place*. An element of a vector is one, and so is
an assigned variable. Inside a procedure the checker looks at all assignments and finds out what can be in it. (So
the type line of a procedure says what its argument is at the beginning, and `set!` may put something else into it.) A
variable of the whole program can be assigned from anywhere, so it needs a type line:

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
count: in (define count 0)
   count is assigned somewhere, and so it needs a type line here: (: count ...)
1
```

A record needs a type line for its constructor, because that says what the fields hold. Fields with a modifier are
places, and the others are values:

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
(typed (use a set-account-balance!) (set-account-balance! a "much"))
```
```text
15
in (set-account-balance! a "much")
   "much" has to be Integer
```

A record can be one for every type, as a list is. Then its name takes a type in brackets:

```scheme
(typed
  (: make-box (All (A) (-> A (Box A))))
  (define-record-type Box (make-box value) box? (value box-value set-box-value!))
  (: open (-> Any Any))
  (define (open x) (if (box? x) (box-value x) x))
  (: fill! (-> Box Void))
  (define (fill! b) (set-box-value! b 1))
  (open (make-box "tea")))
```
```text
fill!: in (set-box-value! b 1)
   b is Box and has to be (Box 1)
   nobody has said what this Box was made for, so nothing can be written into it
```

`(box? x)` tells that `x` is a box, but not what it is for. The name alone, `Box`, is the type of such a box. One can
read from it, and what comes out is `Any`. One cannot write into it: whoever made it may have made it for strings.

### A definition that happens twice

There is one more way to give a variable another value, and no `set!` is needed for it. The `k` of a `call/cc` is the
rest of the program from there on. A program can keep it, and call it when all is long over. Then the rest runs once
more, with every definition in it:

```scheme
(typed
  (: back (U #f (-> (U Integer String) Nothing)))
  (define back #f)
  (: x (U Integer String))
  (define x (call/cc (lambda (k) (set! back k) "tea")))
  (: size (-> Integer))
  (define size (if (string? x) (lambda () (string-length x)) (lambda () 0)))
  (let ((k back)) (set! back #f) (if k (k 5)))
  (size))
```
```text
size: in (string-length x)
   x can be Integer and has to be String
   a continuation can come back and give x another value, so a test does not tell what it is later: give the value a name with let, and test that
```

When `size` was made, `x` was a string. After `(k 5)` it is `5`, and an older `size` that somebody has kept would ask
for its length. So where a continuation is kept, the checker takes the variables after it for assigned ones: a test
does not tell what they are later, at the top each needs a type line, and a record type has to be defined further up,
because it would be another one the second time. The variables of a `let` are new ones each time, and nothing changes
for them.

Most programs that use `call/cc` keep nothing. They only call `k` to leave a loop early, as `place-of` does in
[chapter 5](#what-never-returns), and there nothing happens twice. The checker sees that if `k` is only called, by
code that runs at once. [Chapter 19](#if-a-continuation-is-kept) says exactly when that is so, and what holds in the
body of a procedure, in a file and in a library.

**Try it.**

1. Which of these are inside `(Listof (Vectorof Real))`: `(Listof (Vectorof Integer))`, `(List (Vectorof Real))`,
   `'()`?
2. `(-> (Vectorof Integer) Integer)` and `(-> (Vectorof Real) Integer)`: is one of them inside the other? Use
   chapter 5.
3. A procedure `clear!` that writes 0 into every place of a vector works for `(Vectorof Integer)` and for
   `(Vectorof Real)`. Why does no type line of the form `(All (A) (-> (Vectorof A) Void))` fit?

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

People solve such things by trying. First guess that `best` is always `#f`, because that is how it starts. Go through
the loop with this guess. The call at the end passes `(car l)`, a real number. So the guess was too small. Enlarge it,
and go through again. The checker does exactly this, and one can watch it:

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
round 1: l is (Listof Real); best is #f; (= (length numbers) (length l))
round 2: l is (Listof Real); best is (U #f Real); (<= (length l) (length numbers))
round 3: l is (Listof Real); best is (U #f Real); (<= (length l) (length numbers))
```

(What stands in brackets at the end of a line is about sizes, and [chapter 11](#how-the-checker-finds-it) comes back
to it. If a variable of a loop has the name of another one outside of it, both are printed with that name.)

The third round has found nothing new. (The second one had: that the loop can give a real number.) At this point the
checker stops, and it is worth thinking about why it may. It has looked at two or three rounds, and the program may
make a million.

The last look showed: *if* `best` is `#f` or a real number at the beginning of a round, *then* it is so at the
beginning of the next. And it is so at the beginning of the first. So it is so in every round. That is mathematical
induction, with one look at the text for both of its steps. **When a round finds nothing new, it has proved something
about all rounds.**

The method was described in general by Patrick and Radhia Cousot in 1977, under the name [*abstract
interpretation*](https://cs.nyu.edu/~pmc309/COUSOTpapers/POPL77.shtml): run the program with sets of values, and go
round loops until nothing changes. Compilers use it to find out which variables are constant and which registers are
free. This type checker is the same thing with other sets. (Those of ML and Haskell are not: they collect equations
between types and solve them.)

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
   the type of this grows and grows: give it a name with define-type, and say it with ann or a type line
```

`x` is a string, or a list with a string, or a list with a list with a string, and so on. Each round finds something
new, and going round never comes to an end. (`Any` would be large enough, and it would say nothing.) So a checker has
to do something rough from time to time. This one makes `String` out of the string `"core"`. As soon as a list has two
lengths, it takes it for a list of any length, and two rounds later it does so with lists that stand in a list. That
is enough for most loops, and it can throw away something that was needed. Here it is not enough, and after some
rounds the checker gives up.

It never goes on for ever. There are limits: 40 rounds for a loop, a size that a type may have after ten of them,
100,000 steps for one form of the program, and 200,000 for the program, after which no other form is begun. They are
counted in steps and not in seconds, so that the answer is the same on every machine.

If the checker cannot find the type, you can say it. A `(: x T)` at the beginning of the body is about a variable of
the loop, and `(: loop (-> ...))` with the loop's own name is about the arguments and the result:

```scheme
(typed
  (define-type Wrapped (U String (List Wrapped)))
  (: wrap (-> Natural Any))
  (define (wrap n)
    (let loop ((i 0) (x "core"))
      (: x Wrapped)
      (if (= i n) x (loop (+ i 1) (list x)))))
  (wrap 3))

(typed (use Wrapped)
  (: depth (-> Wrapped Natural))
  (define (depth w)
    (let loop ((w w) (n 0))
      (: loop (-> Wrapped Natural Natural))
      (if (string? w) n (loop (car w) (+ n 1)))))
  (depth '((("core")))))
```
```text
((("core")))
3
```

(The line `(: loop ...)` in the second program is not needed. The checker finds it by itself. But with it, the loop is
looked at once and not in rounds, and that can matter where loops stand in loops: [chapter 21](#what-can-take-long).)

*Finding* the type was the hard part. *Checking* it takes one look. The virtual machine of Java has learned this the
practical way. It checks each class before running it, and at first it found the types at the loops by going round.
Since version 6 [the compiler writes them into the class
file](https://openjdk.org/groups/hotspot/docs/RuntimeOverview.html), and the machine [only checks
them](https://docs.oracle.com/javase/specs/jvms/se21/html/jvms-4.html#jvms-4.10), in one pass. We will meet this
division of labour twice more: for sums in [chapter 10](#10-how-a-machine-does-sums), and for proofs in chapter 15.

### Loops without `let`

A procedure without a type line that calls itself is a loop too, and it is read in the same way, round by round. This
holds for its result as well: `(map walk tree)` inside of `walk` gives a list of what `walk` gives. In the first round
nothing is known about that, and in the next one a little more.

```scheme
(typed
  (define (count-leaves tree)
    (if (list? tree) (apply + (map count-leaves tree)) 1))
  (: leaves (-> Any Natural))
  (define (leaves tree) (count-leaves tree))
  (leaves '(a (b (c)) d)))
(typed
  (define (copy tree)
    (if (pair? tree) (cons (copy (car tree)) (copy (cdr tree))) tree))
  (copy '((1 2) (3 . 4))))
```
```text
4
in (copy '((1 2) (3 . 4)))
   the type of this grows and grows: give it a name with define-type, and say it with ann or a type line
   this is what it does for (copy '((1 2) (3 . 4)))
```

What `copy` gives is a tree, and a tree needs a name, as `Wrapped` did.

`do` and `letrec` are other ways to write the same thing, and the checker turns them into it. Only a complaint shows
the form as it stands in the program. A `do` has no place for a type line. If one of its variables needs a type, the
starting value can say it, as in `(l (ann '() (Listof Integer)) (cons i l))`.

**Try it.**

1. Watch a loop of your own. How many rounds does it take? (If something does not fit at the end, the checker goes
   through the loop again with other guesses. Then you see the rounds of one loop more than once.)
2. A loop goes through a `(Listof Any)` and keeps the last string that it has seen, or `#f`. How many rounds do you
   expect?

## 9. Sizes

What does `vector-ref` need? A vector and an integer are not enough: `(vector-ref (vector 'a 'b 'c) 3)` is an error.
It needs an integer that is right *for this vector*. With `where` a type can say that:

```scheme
(typed
  (: element (All (A) (-> (v : (Vectorof A))
                          (i : Integer where (<= 0 i) (< i (vector-length v)))
                          A)))
  (define (element v i) (vector-ref v i))
  (element (vector 'a 'b 'c) 2))
(typed (use element) (element (vector 'a 'b 'c) 3))
```
```text
c
in (element (vector 'a 'b 'c) 3)
   I cannot see that (< 3 (vector-length (vector 'a 'b 'c)))
   it is not so if (= (vector-length (vector 'a 'b 'c)) 3)
```

Read the second line of the type like this: *the argument `i` is an integer, where the two tests say yes*. The tests
are written as in a program, and [chapter 19](#the-types) lists those that can stand here. `v` and `i` are names for
the arguments, so that the type can speak about them. After the last argument stands the result, as always.

The type of the second argument mentions the first argument. So there is not one type for `i`, there is one for each
`v`: for a vector of length 3 it has the values 0, 1 and 2, and for the empty vector it has none. A type that mentions
a value is called a **dependent type**, and you have just used one.

Here is somebody who calls `element`:

```scheme
(typed (use element)
  (: last (-> (Vectorof Integer) Integer))
  (define (last v) (element v (- (vector-length v) 1))))
(typed (use element)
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

The checker says what it cannot see, and gives an example. In the example the condition is false, and everything is
true that the checker has understood at this place. Often it is the case that one has forgotten, as here. In the
second program there is a test, and after a no the case is gone. (Sometimes the example cannot really happen. Then it
shows what the checker does *not* know. [Chapter 11](#11-what-stays-true-in-every-round) has one like that.)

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
(typed (use dot-product) (dot-product (vector 1 2 3) (vector 4 5)))
(typed (use dot-product)
  (: product (-> (Vectorof Real) (Vectorof Real) Real))
  (define (product a b) (dot-product a b)))
(typed (use dot-product)
  (: product (-> (Vectorof Real) (Vectorof Real) (U Real #f)))
  (define (product a b)
    (and (= (vector-length a) (vector-length b)) (dot-product a b))))
```
```text
32
in (dot-product (vector 1 2 3) (vector 4 5))
   I cannot see that (<= (vector-length (vector 1 2 3)) (vector-length (vector 4 5)))
   it is not so if (= (vector-length (vector 4 5)) 2) and (= (vector-length (vector 1 2 3)) 3)
product: in (dot-product a b)
   I cannot see that (<= (vector-length b) (vector-length a))
   it is not so if (= (vector-length a) 0) and (= (vector-length b) 1)
```

How does the checker know that `(vector-ref w i)` is all right? Here is all that is known when the program gets there,
with `n` for the length of `v` and `m` for that of `w`:

| Fact | Where it comes from |
|---|---|
| 0 ≤ i | true in every round. It was guessed, it is true at the start, and no round broke it ([chapter 11](#how-the-checker-finds-it)) |
| i ≤ n | the same |
| i ≠ n | the test `(= i (vector-length v))` said no |
| m = n | the type line |

What is needed is 0 ≤ i and i < m. It follows, by adding up. The next chapter is about how a machine does that. What
matters here is that nothing is new. These are facts and needs as in chapter 4, from tests, type lines and loops. Only
now they are about numbers.

A vector can change, and chapter 4 said that tests tell nothing lasting about things that change. But the *length* of
a vector never changes. So `(vector-length v)` may stand in a type, and `(vector-ref v 0)` may not. In the same way
`length` may be used for lists, `string-length` for strings, and fields of records that have no modifier.

For lists there is a little more. How long a list is also says what one can take from it: after `(>= (length l) 3)`
the checker knows that there is a `(caddr l)`, and after `(= (length l) 3)` one can `apply` a procedure of three
arguments to `l`.

### Two fields that belong together

A span goes from one place to a later one. Everybody who makes one knows that, and its type does not say it:

```scheme
(typed
  (: make-range (-> Integer Integer range))
  (define-record-type range (make-range from to) range?
    (from range-from) (to range-to))
  (: size (-> range Natural))
  (define (size s) (- (range-to s) (range-from s))))
```
```text
size: in (define (size s) (- (range-to s) (range-from s)))
   (- (range-to s) (range-from s)) is Integer and has to be Natural
   it is not so if (= (range-to s) -1) and (= (range-from s) 0)
```

Many programs have a rule of this kind for their data, in a comment or in the head of the author. The type line of a
record's constructor says what a field holds ([chapter 7](#7-things-that-change)), and it can have a condition, such
as `(n : Natural where (< n 10))`. But it speaks about each field alone. What two fields have to do with each other it
cannot say.

Then choose other fields. If the second one says how wide the span is, and not where it ends, nothing is left that
could be wrong:

```scheme
(typed
  (: make-span (-> Integer Natural span))
  (define-record-type span (make-span from width) span?
    (from span-from) (width span-width))
  (: span-to (-> (s : span) (to : Integer where (<= (span-from s) to))))
  (define (span-to s) (+ (span-from s) (span-width s)))
  (: span-between (-> (from : Integer) (to : Integer where (<= from to)) span))
  (define (span-between from to) (make-span from (- to from)))
  (span-width (span-between 3 10)))
(typed (use span-between) (span-between 10 3))
```
```text
7
in (span-between 10 3)
   3 has to be (to : Integer where (< 9 to))
```

(In whole numbers `(<= 10 to)` and `(< 9 to)` say the same, and the checker writes the second.) Any integer and any
natural number together are a span. The rule has not gone away. It stands in the type line of `span-between` now, and
whoever makes a span from two ends is asked there. Programmers who think in types have a saying for this: [make
illegal states unrepresentable](https://blog.janestreet.com/effective-ml-revisited/).

Fields can belong together in another way: one says what is in the other. A search has a flag, and beside it what was
found, or a text that says why there is nothing. That a text comes with `#f` and a number with `#t` is once more a
rule between two fields. Two types of record do without a flag, and one name for both of them is what the program
passes around:

```scheme
(typed
  (: make-found (-> Integer found))
  (define-record-type found (make-found value) found? (value found-value))
  (: make-missing (-> String missing))
  (define-record-type missing (make-missing why) missing? (why missing-why))
  (define-type Answer (U found missing))
  (: show (-> Answer String))
  (define (show a) (if (found? a) (number->string (found-value a)) (missing-why a)))
  (list (show (make-found 5)) (show (make-missing "nothing there"))))
```
```text
("5" "nothing there")
```

Not every rule can be taken away like this. In a search tree everything on the left is smaller than what stands in the
middle, and no choice of fields says so. There a procedure that relies on the rule looks for itself, and what it does
if the rule is broken stands in the program. (A checker could also believe a condition between two fields. The
constructor is the only door, so what was true there stays true, as long as none of the two has a modifier. This one
does not, since each thing that it believes is one more that has to be right.)

### Names for such types

In a type line such a condition can become long, and one would like to give it a name, as other types have one. If it
needs no number from outside, that is no problem: `(define-type Digit (n : Natural where (< n 10)))`. But an index is
a number below a length, and the length is another one each time. So the condition is written where it is needed:

```scheme
(typed
  (: pick (-> (v : (Vectorof Symbol)) (i : Natural where (< i (vector-length v))) Symbol))
  (define (pick v i) (vector-ref v i))
  (: numbers (-> (n : Natural) (l : (Listof (i : Natural where (< i n))) where (= (length l) n))))
  (define (numbers n)
    (let loop ((i n) (l '()))
      (if (= i 0) l (loop (- i 1) (cons (- i 1) l)))))
  (define v (vector 'a 'b 'c))
  (map (lambda (i) (pick v i)) (numbers (vector-length v))))
```
```text
(a b c)
```

The type of `numbers` says how its result depends on its argument: `(numbers 4)` is a list of 4 numbers below 4, and
`(numbers n)` is a list of `n` numbers below `n`. The last line has a vector of length 3, so each of the numbers is
good for an index.

`Listof` takes a type and gives a type. One could have a name that takes a *number* and gives a type, so that a number
below `n` is a `(Below n)`. Lean has it, and there it is `Fin n`. This library has no such names. They would save some
typing, and nothing else: whatever they stand for can be written out.

The checker had to find a type for `l` here, and what it sees going into `l` are only numbers that are not negative.
That `l` holds numbers *below n* is not something that it reads off the program. It supposes it, because that is what
the loop has to give. It tries this for a variable that starts with a constant such as `'()`, since such variables
usually collect the result. Then it looks whether every round keeps it. So this is once more: guess, and then check.
Where the guess is not good enough, a type line for the variable says it, at the start of the loop. Here it would be
`(: l (Listof (i : Natural where (< i n))))`.

### A matrix that knows its size

A matrix with `w` columns and `h` rows is a list of `h` rows, and each row is a list of `w` numbers. A type can say
both. The program turns a matrix, so that its columns become the rows:

```scheme
(typed
  (: turned (-> (w : Natural) (h : Natural)
                (m : (Listof (row : (Listof Integer) where (= (length row) w))) where (= (length m) h))
                (t : (Listof (row : (Listof Integer) where (= (length row) h))) where (= (length t) w))))
  (define (turned w h m)
    (define (first-one row) (car row))
    (define (others row) (cdr row))
    (if (= w 0) '() (cons (map first-one m) (turned (- w 1) h (map others m)))))
  (turned 2 3 '((1 2) (3 4) (5 6))))
```
```text
((1 3 5) (2 4 6))
```

What goes in has `w` columns and `h` rows, and what comes out has `h` columns and `w` rows. Whoever gives the matrix
back as it is, or forgets a row, is refused.

(Why not `(map car m)`? It does the same, and the checker refuses it. A `car` that is handed on is compared with its
place by types alone: it takes a pair, and a list of `w` elements need not be one. The body of `first-one` is read
here, where a test has shown that `w` is not 0.)

What does it take to see that `turned` is right? `(map first-one m)` takes the first element of every row. There is
one, since each row has `w` elements, and `w` is not 0. The new row has `h` elements, since there are `h` rows. In
`(map others m)` each row is one shorter, so it is a matrix with `w - 1` columns, and `turned` can be called with it.
What comes back has `w - 1` rows, and with the first one there are `w`. The checker does this for all sizes at once,
and it takes a few hundredths of a second.

In courses about dependent types, this is the example that everybody meets. There `Vec` is a kind of list of its own,
made so that its type can count, and ordinary procedures for lists do not work with it. Here these are
ordinary lists. [Chapter 14](#14-when-types-are-programs) shows the other kind.

### How others do it

| | |
|---|---|
| Pascal, Ada | have types such as `1..10`, and look when the program runs (in Pascal a compiler may leave that out) |
| C, C++, Rust | have arrays with the length in the type, if it is a number that the compiler knows |
| Java, JavaScript, most others | the type says nothing about the length, and each access looks |
| Haskell with the tool Liquid Haskell, F*, Dafny | much as here: types with conditions (in Dafny mostly in lines of their own, `requires` and `ensures`), and a machine that settles them |
| Typed Racket | has the notation too, as an experiment that one has to switch on |
| Idris, Agda, Lean | there are types with the length in them, such as `Vect n a` in Idris, and the type checker can compute with it ([chapter 14](#14-when-types-are-programs)) |

Types with conditions are often called *refinement types*, since they start from a coarse type and make it finer. To
let a machine settle conditions that are simple enough is an old idea. In 1998 Hongwei Xi and Frank Pfenning built it
into the types of an ordinary language, ML, and used it [to leave out the checks of array
accesses](https://doi.org/10.1145/277650.277732). Does it help for programs that were not written for it? Andrew Kent
and others tried it on 56,000 lines of Typed Racket. [Half of all accesses to
vectors](https://arxiv.org/abs/1511.07033) could be shown to be safe although nobody had changed or added anything.

**Try it.**

1. Write the type line of `(define (first-char s) (string-ref s 0))`.
2. `(define (swap! v i j) ...)` exchanges two elements. What does it need?
3. The result of `(take l n)` is a list with the first `n` elements of `l`. Write its type line so that a caller knows
   the length of the result. Then write `take`, and see whether the checker believes you.
4. In `turned`, put `(null? m)` in the place of `(= w 0)`: go on until there are no more rows. That looks just as
   good, and the checker refuses it. It is wrong in two ways. Which?
5. Before you write a program that multiplies two matrices, write its type line. It takes three numbers. Which one
   occurs in the types of both arguments, and not in the type of the result?

## 10. How a machine does sums

In `dot-product` there were four facts and a need, `i < m`. How does one find out whether the need follows?

First, turn the question round. If the need did *not* follow, there would be numbers for which all facts are true and
the need is false. So add its opposite to the facts and ask: **can all this be true at once?** If not, the need
follows. This one question is enough for everything. "Is this branch ever reached?" is the same question without a
need, and so is "is this example possible?".

Between whole numbers, `i < n` is the same as `i + 1 ≤ n`. So write everything as something that is at least 0. (The
last column is for the program below: there a sum is a constant and a list of unknowns with their factors.)

| | | |
|---|---|---|
| i ≥ 0 | known | `(0 (i . 1))` |
| n − i − 1 ≥ 0 | known, from i ≤ n and i ≠ n | `(-1 (n . 1) (i . -1))` |
| m − n ≥ 0 | known, one half of m = n | `(0 (m . 1) (n . -1))` |
| i − m ≥ 0 | the opposite of i < m | `(0 (i . 1) (m . -1))` |

Now get rid of the unknowns, one at a time. Take `n`. One line says that it is *at least* something, n ≥ i + 1.
Another says that it is *at most* something, n ≤ m. Whatever `n` is, it stands between the two, so i + 1 ≤ m. That can
be had by adding the lines: (n − i − 1) + (m − n) = m − i − 1. `n` is gone, and nothing has been lost, since a
suitable `n` exists exactly if there is room between its bounds. (That is so because `n` stands there alone. If it
were 2n, there might be room for a fraction and for no whole number. We come back to that.) Next `m`: (m − i − 1) + (i
− m) = −1.

So all these lines together say −1 ≥ 0. They cannot all be true, and `i < m` is shown. Nobody had to be clever.

This is all there is to it: **add each line that bounds an unknown from below to each line that bounds it from above,
and go on without the unknown.** Joseph Fourier described it in a report that was [printed in
1827](https://archive.org/details/mmoiresdelacad07memo/page/n63), long before there was a machine to do it. Here it is
as a program:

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
        (define (those test) (keep (lambda (s) (test (factor x s) 0)) sums))
        (impossible?
         (append (those =)
                 (apply append
                        (map (lambda (s)
                               (map (lambda (t) (combine (- (factor x t)) s (factor x s) t))
                                    (those <)))
                             (those >))))))))
```

The last nine lines are Fourier's method, and the rest is adding up. Let us ask it about the four lines of the table,
then about a loop that goes one too far (known: 0 ≤ i and i ≤ n, needed: i < n), and about the middle of a binary
search (known: lo < hi, and q is at most half of hi − lo; needed: lo + q < hi):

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

The program sees nothing wrong with it, because it does not know that `x` has to be whole. The cure is simple. In 2x −
1 ≥ 0 all factors can be divided by 2, and what is left is x − 1/2 ≥ 0. A whole number that is at least 1/2 is at
least 1. So divide, and round the constant *down*: x − 1 ≥ 0. The other line gives −x ≥ 0, and now they contradict
each other. The real checker does this with every line that it makes.

There are still questions about whole numbers for which the method finds no contradiction although there is one. It
helps to choose the unknowns in the right order. If an unknown stands everywhere with a factor, like `x` in 2x, then
with it goes the knowledge that it is whole, so the library lets it go last. (William Pugh found this in 1991, for a
program that he called the *Omega test*.) What is left is rare in programs, and the mistake is in the harmless
direction: the checker says that it cannot see it.

### Whom do we have to trust?

The version in the library is longer than the one above. It chooses the unknown that makes the least work, throws away
lines that say nothing, and gives up when there are too many. Any of this could have a mistake, and a mistake here
would make the checker accept what is wrong.

So it is not believed. When `solve` says "impossible", it has to say why: which lines are to be added, and how often.
This is a list, and anybody can follow it with a few additions. The library does so each time:

```scheme lib/patina/typed/facts.scm
        (let* ((answer (solve facts proof-steps))
               (numbers (case (car answer)
                          ((yes) answer)
                          ;; `solve` can be wrong, and its proof is read
                          ((no) (and (absurd? (conclusion (cdr answer) facts)) 'none))
                          (else #f))))
```

`conclusion` knows five steps, and takes some twenty lines. A line is one of the given ones, or some were added, or
one was divided and rounded. (The other two steps come in a moment.) If what comes out in the end is not a number
below 0, there was no proof, and the checker says that it does not know. This is the pattern of [chapter 8](#8-loops)
once more: **finding may be hard and clever, as long as checking is easy**.

The other answer is useful too. When the lines can all be true, one can go back the way one came and choose a number
for each unknown between its bounds. That is where "it is not so if (= i 3)" in the messages comes from.

### Products

All this is about sums. What is `(* w y)` for the checker? One more unknown, with a name of its own. It could be
anything, whatever `w` and `y` are. But two things can be said about it, and they are enough for a good many programs:

- If two things are at least 0, then their product is, too. So **the product of two facts is a fact.**
- A number times itself is never negative.

Here is a program that needs it. A table with `w` columns and `h` rows is kept in one vector, row by row. The element
in column `x` and row `y` is at `w y + x`:

```scheme
(typed
  (: at (All (A) (-> (cells : (Vectorof A)) (w : Natural)
                     (h : Natural where (= (vector-length cells) (* w h)))
                     (x : Natural where (< x w)) (y : Natural where (< y h))
                     A)))
  (define (at cells w h x y) (vector-ref cells (+ (* w y) x)))
  (at (vector 'a 'b 'c 'd 'e 'f) 3 2 1 1))
(typed
  (: at2 (All (A) (-> (cells : (Vectorof A)) (w : Natural)
                      (h : Natural where (= (vector-length cells) (* w h)))
                      (x : Natural where (< x w)) (y : Natural where (< y h))
                      A)))
  (define (at2 cells w h x y) (vector-ref cells (+ (* w x) y))))
```
```text
e
at2: in (vector-ref cells (+ (* w x) y))
   I cannot see that (< (+ (* x w) y) (vector-length cells))
```

Why is w y + x less than w h? Two of the facts are w ≥ 0 and h − y − 1 ≥ 0. Their product is w h − w y − w ≥ 0. In
words: if there is one more row, then there is room for `w` more elements. The rest is adding up.

The second program has mixed up rows and columns. Take a table with one row and two elements. Somebody asks for the
element in column 1, and the program looks for it at place 2, behind the end.

Which facts should be multiplied? The library first tries without. If it finds no contradiction, it looks for the
products that occur, takes for each of them all facts about the one factor and all facts about the other, multiplies
them, and tries again.

### Where it ends

This cannot go on until everything is covered. In 1929 Mojżesz Presburger showed that a machine can decide every
statement about whole numbers that uses only addition and comparison. Take multiplication of two unknowns as well, and
it is over: in 1970 Yuri Matiyasevich completed the proof that no program can decide whether an equation with
unknowns, sums and products has a solution in whole numbers.

So somewhere this checker stops as well. It multiplies what is there, and has no ideas of its own. That a² + b² is
never less than 2ab can be seen from (a − b)² ≥ 0, but then somebody has to think of a − b. And some truths about
whole numbers are not about more or less at all: of two neighbours one is always even. [Chapter
15](#15-a-proof-where-the-machine-gives-up) says where help comes from.

Some other checkers do their own sums too. Xi and Pfenning used this very method, with the same rounding, and Typed
Racket has a small solver of its own. Most hand such questions to a large program, usually
[Z3](https://github.com/Z3Prover/z3), that also knows about bits, arrays and much else. That is stronger. But it
cannot be part of a library for Scheme, and its answers are harder to check.

**Try it.**

1. Do it by hand: known are 0 ≤ i, i < n and n ≤ 10. Is i < 10?
2. `impossible?` multiplies when it combines two lines. By what, and why may it, although multiplying an inequality by
   a negative number turns it round?
3. Write `(rounded s)`: it divides the factors of a line by their greatest common divisor and rounds the constant
   down. Where must `impossible?` use it, so that it answers `#t` for 2x = 1? And where else, so that it also sees
   that x = 2y and x = 2z + 1 cannot both be true? The lines for that are `(0 (x . 1) (y . -2))`,
   `(0 (y . 2) (x . -1))`, `(-1 (x . 1) (z . -2))` and `(1 (z . 2) (x . -1))`, in this order: the unknown that stands
   first goes first, and here that has to be `x`.
4. If the table is kept column by column, where is the element in column `x` and row `y`? Write the program. Which two
   facts does the checker multiply now?
5. Ten lines bound an unknown from below, and ten from above. How many lines are there without it? And after two more
   steps, if each time half of the lines bound the next unknown from below and half from above? This is why the real
   one has a limit.

## 11. What stays true in every round

Binary search is ten lines long, and most people get it wrong the first time. Even the one in Java's library had a
mistake [for nine
years](https://research.google/blog/extra-extra-read-all-about-it-nearly-all-binary-searches-and-mergesorts-are-broken/):
`lo + hi` could become larger than the largest `int`. (In Patina there is no largest integer, so that cannot happen
here. The standard of Scheme recommends this and does not demand it. A checker for Java would have to count as Java
does.) Here it is. The type of the result says what a caller needs: if there is an answer, it is a good index.

```scheme
(watch-loops! #t)
(typed
  (: search (-> (v : (Vectorof Integer)) Integer (U (i : Natural where (< i (vector-length v))) #f)))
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
round 1: lo is Natural; hi is Natural; (= lo 0); (= (vector-length v) hi); (<= lo (vector-length v)); (<= lo hi); (= (vector-length v) (+ lo hi)); (= hi (+ lo (vector-length v)))
round 2: lo is Natural; hi is Natural; (<= hi (vector-length v)); (<= lo (vector-length v)); (<= lo hi); (<= hi (+ lo (vector-length v)))
(2 #f)
```

`(vector-ref v mid)` needs `mid` to be below the length of `v`. Nothing in the text says so. To see it, one has to
know what is true at the beginning of *every* round, and the line for round 2 has it:

> 0 ≤ lo ≤ hi ≤ (vector-length v)

With this and the test `lo < hi`, the middle is at least `lo` and less than `hi`, so it is a good index. And if it was
true before a round, it is true before the next, whichever way the search goes on.

Such a statement is called a **loop invariant**, and it is the most useful idea in the whole art of being sure about
programs. A loop does different things in each round, and there are too many rounds to think about each. So think
about what is the same in all of them. Robert Floyd and Tony Hoare made this into a method in the late sixties. People
who write loops well do it without words, and when a loop is wrong it is nearly always because the invariant does not
hold at the edges:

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
   it is not so if (= (vector-length v) 0) and (= mid 0)
sum-by-pairs: in (vector-ref v (+ i 1))
   I cannot see that (< (+ i 1) (vector-length v))
   it is not so if (= (vector-length v) 1) and (= i 0)
```

One `=` is missing in the first, and the example says for which vector it matters: the empty one. (It is not the only
one. `lo = hi` can also happen at the right end.) The second is fine for vectors of even length, and the smallest odd
one is the example.

### How the checker finds it

In [chapter 8](#8-loops) a type started small and grew, until a round found nothing new. With statements about numbers
it is the other way round. Before the first round the checker writes down many that *could* be true all the time: that
each variable stays above or below its first value, that the sum of two of them or their difference stays the same,
and the comparisons that stand in the text. What is not true before the first round is crossed out at once. Then it
goes round, and each statement that a round breaks is crossed out. What is left is true at the start and is kept by
each round. So it is true in every round, by induction, as before.

In the output above, `(= (vector-length v) hi)` was true in the first round. It did not survive the second, and `(<=
hi (vector-length v))` did. (Some of the statements in the last line follow from the others, or say little. That does
no harm. There are also statements about the *result* of the loop. They are crossed out in the same way, and the
output does not show them.)

This is not only good for an index. Here is a loop that collects a list, and its type line says how many elements that
has:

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
round 1: i is Natural; out is '(); (= n i); (= (length out) 0); (= n (+ i (length out))); (= (+ (length out) n) i)
round 2: i is Natural; out is (Listof Natural); (<= i n); (= n (+ i (length out))); (<= i (+ n (length out)))
(1 4 9 16)
```

Why are there `n`? Because in each round `i` and the length of `out` together are `n`, and at the end `i` is 0. You
would have to see that in order to believe the promise, and the checker has to see it too.

A well-known tool works in this way. Cormac Flanagan and Rustan Leino described it in 2001. They used it to add
annotations to Java programs, and called it [Houdini](https://users.soe.ucsc.edu/~cormac/papers/fme01.pdf). It finds
what is on its list, and nothing else.

### When the checker does not see it

Sometimes the right statement is not on the list of the checker. Here two vectors, each in order, become one:

```scheme
(typed
  (: merge (-> (a : (Vectorof Real)) (b : (Vectorof Real))
               (r : (Vectorof Real) where (= (vector-length r) (+ (vector-length a) (vector-length b))))))
  (define (merge a b)
    (let ((r (make-vector (+ (vector-length a) (vector-length b)) 0)))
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
   it is not so if (= (vector-length a) 1) and (= i 1)
```

Is `(vector-ref a i)` right? If `b` is used up and there is still room in `r`, then something must be left of `a`.
That is true, because `k` counts all elements that were taken, from `a` and from `b`: `k` is always `i + j`. This is
what the author of the loop had in mind, and the checker does not see it, since it does not try statements about three
variables. So say it:

```scheme
(typed
  (: merge (-> (a : (Vectorof Real)) (b : (Vectorof Real))
               (r : (Vectorof Real) where (= (vector-length r) (+ (vector-length a) (vector-length b))))))
  (define (merge a b)
    (let ((r (make-vector (+ (vector-length a) (vector-length b)) 0)))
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

**The type line of a loop variable is the invariant.** It is not believed, it is checked: before the first round 0 is
0 + 0, and at each call of `loop` the third argument is the sum of the first two again. If a call does not keep it,
the complaint is about that call. The rest the checker does alone. It adds up five or six facts, and none of them
would be hard for you. But you would have to do it each time that you change the loop.


Here are other things that it does not see, and what helps:

| what it does not see | what helps |
|---|---|
| that `(quotient n 2)` is above 0 where `(even? n)` was so, and `n` is not 0. Tests such as `even?` say nothing about sums | name the half and compare: `(let ((h (quotient n 2))) (if (= n (* 2 h)) ...` |
| that the number from `(digit-value c)` is below 10 | `(let ((d (digit-value c))) (and d (< d 10) ...` |
| something about products, in a loop with many variables. It multiplies what it knows about the factors, but not everything with everything | a procedure for the place, `(: at (-> (w : Natural) (h : Natural) ... ))`, with its own type line. There it knows only what matters |
| what holds for a variable that somebody assigns | a type line with the condition, `(: best (k : Natural where (< k 10)))`, beside its `define`. For a variable of a `let`, say it where it begins: `(let ((best (ann 0 (k : Natural where (< k 10))))) ...` |

### A type line that says everything about the result

In binary search the type of the result left something out. (Is `x` really at that index? The type does not say.) Here
is a procedure whose type line leaves nothing out of what the result is. It computes the whole part of a square root:

```scheme
(typed
  (: root (-> (n : Natural) (r : Natural where (<= (* r r) n) (< n (* (+ r 1) (+ r 1))))))
  (define (root n)
    (let loop ((r 0))
      (: r (r : Natural where (<= (* r r) n)))
      (if (< n (* (+ r 1) (+ r 1)))
          r
          (loop (+ r 1)))))
  (root 2026))
```
```text
45
```

The square of `r` is not more than `n`, and the square of the next number is. For each `n` there is only one such `r`.
So whoever has read the type line knows what `root` gives, if it gives something, and need not read on.

Now compare the promise with the text. The promise has two halves. The first, *r is not too large*, is the invariant.
The second, *the next one would be*, is the test that ends the loop. That is no accident, it is a method: **cut the
promise in two, keep one half true in every round, and go on until the other half is true.** It is one of several ways
that lead from what a loop is for to its invariant. A textbook of 1981, by David Gries, has [a chapter about
them](https://link.springer.com/chapter/10.1007/978-1-4612-5983-1_17).

This loop takes as many rounds as `r` is large. There is a way that needs only a few steps, and it is the fourth
exercise. Its type line is the same. So one can be put in the place of the other, and no caller has to think about it.

### A program from 1998

Olin Shivers wrote a library of sorting procedures that many Scheme systems use, Patina among them. In its heap sort
the indices of the two children are computed from that of their parent. They are `(+ 1 k*2-start)` and `(+ 2
k*2-start)`, where `k*2-start` is `(+ k (- k start))`, and the vector is read there. The procedures inside do not look
whether the index is good. A comment says that one may even switch off the look that `vector-ref` itself takes,
because the checks in the exported procedures "guarantee that there will be no type errors or array-indexing errors".

Is it true? [`sorts.sld`](../examples/typed/sorts.sld) has some of this library, as it was. The type lines are in a
file of their own beside it, `sorts.types` ([chapter 19](#a-checker-for-files) tells how that works). This is one of
them:

```scheme examples/typed/sorts.types
(: really-vector-heap-sort!
   (All (A) (-> (-> A A Any) (v : (Vectorof A)) (start : Natural)
                (end : Natural where (<= start end) (<= end (vector-length v)))
                Void)))
```

It is accepted, so half of the comment is true: if `start` and `end` are good, the procedures inside stay within the
vector. Nothing had to be changed or added for that. The five loops of the heap sort and the insertion sort have been
given their invariants by the list of simple statements.

The other half is about the exported procedures. The comment says that they look at the two numbers, and in the
version that Patina has they do not. So the type line of `vector-heap-sort!` has to ask the caller for good ones, or
it is refused, and whoever uses the library hears of it. Here is a [program](../examples/typed/sort-too-far.scm) that
sorts the vector `#(3 1 2)` from 0 to 10:

```scheme
(import (patina typed files))
(check-file "examples/typed/sort-too-far.scm")
```
```text
examples/typed/sorts.sld (sorts): accepted; 13 procedures with type lines
  nobody has checked this:
    examples/typed/sorts.types:49:1: (believe vector-portion-copy (All (A) (-> (vec : (Vectorof A)) ...)))
    examples/typed/sorts.types:58:1: (believe vector-start+end (case-> (-> (v : Vector) '() (Values ...)) ...))
examples/typed/sort-too-far.scm:4:1: in (vector-heap-sort! < v 0 10)
   I cannot see that (< 9 (vector-length v))
   it is not so if (= (vector-length v) 3)
examples/typed/sort-too-far.scm: refused, 1 complaint
```

(The first lines are about the library. They name two type lines that nobody has checked, for two small procedures of
it. That is told in chapter 19, too.)

When the program runs, it fails inside of the library. That is an error and nothing worse, because `vector-ref` looks.
Whoever had believed the comment and switched that off would now read what stands behind the vector.

**Try it.**

1. In `search`, replace `(loop (+ mid 1) hi)` by `(loop mid hi)`. The checker does not complain, and it is right not
   to. What goes wrong? Which promise would you need that this checker does not give?
2. In `merge`, change the type line of `k` into `(k : Integer where (<= k (+ i j)))`. Is it still an invariant? Is it
   still enough to know that `i` is a good index?
3. Write a procedure that reverses a vector in place, with one variable that goes up and one that goes down. Does it
   need help?
4. If you know the root of a quarter of `n`, then the root of `n` is twice that number, or one more. Write `root` in
   this way, as a procedure that calls itself. What does it have to test?
5. Change `(- i 1)` in `squares` into `(- i 2)`. For which `n` does the program still end? What does the checker say,
   and which of its statements was crossed out?

## 12. Your own tests in types

Sizes are not the only thing that one wants to say. Here is a test that any program could contain, and a procedure
that needs a list for which it says yes:

```scheme
(typed
  (: sorted? (-> (Listof Integer) Boolean))
  (define (sorted? l)
    (or (null? l) (null? (cdr l))
        (and (<= (car l) (cadr l)) (sorted? (cdr l)))))
  (: least (-> (l : (Listof Integer) where (sorted? l) (pair? l)) Integer))
  (define (least l) (car l))
  (least '(1 2 3)))
(typed (use least) (least '(3 1 2)))
(typed (use least sorted?)
  (: least-of (-> (Listof Integer) (U Integer #f)))
  (define (least-of l) (if (and (pair? l) (sorted? l)) (least l) #f)))
```
```text
1
in (least '(3 1 2))
   I cannot see that (sorted? '(3 1 2))
```

The checker knows nothing about order. `sorted?` is a procedure like any other, and its answer is a fact like any
other: in `least-of` a test has said yes, so it may be used. One can go a long way with this alone. Let some procedure
be the only one that makes a kind of value and tests it, and let all others ask for it in their types. Then it is
clear at every place of the program whether the test has been made, and it is made once.

### What a yes means

But the checker can also read. For `(least '(1 2 3))` it had to find out whether `(sorted? '(1 2 3))` is true. It
took the text of `sorted?` and did what the program would do, down to the end of the list. A test in a type has to have
a type line, as here. That says what one may ask it about, and that it answers with yes or no.

With a constant the text has an answer, and one can find it. (If that takes too long, some ten thousand steps, the
checker gives up.) For a list that it does not know, it reads the text of `sorted?` once, and does not go into the
`sorted?` that it finds there. So it learns what a yes means for `l`, and what it means for `(cdr l)` is another fact
with the name `sorted?`:

```scheme
(typed (use sorted?)
  (: insert (-> (x : Integer) (l : (Listof Integer) where (sorted? l))
                (r : (Listof Integer) where (sorted? r))))
  (define (insert x l)
    (cond ((null? l) (list x))
          ((<= x (car l)) (cons x l))
          (else (cons (car l) (insert x (cdr l)))))))
```
```text
insert: in (cond ((null? l) (list x)) ((<= x (car l)) (cons x l)) (else ...))
   I cannot see that (sorted? (cons (car l) (insert x (cdr l))))
```

The first two cases are settled. `(cons x l)` is sorted if `x` is at most the car of `l` and `l` is sorted, says the
text, and both are known. In the last case the checker is stuck, and for a good reason. The result is sorted if
`(car l)` is at most the first element of `(insert x (cdr l))`. What do we know of that? Only what the type line says:
it is a sorted list. Its first element could be anything.

You know that it is `x` or an element of `l`. So the type has said too little:

```scheme
(typed (use sorted?)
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

This happens all the time when one proves something about a program, and it is the same as with loops. The statement
has to be strong enough to be used one step further down. **To show something about each step, one often has to
promise more than one wants to know in the end.** Mathematicians call it strengthening the induction hypothesis.

So `sort` gives a sorted list, whatever its argument. This was not tested, it was shown. It does not matter how `sort`
goes through the list. With a loop that has a variable `(out '())` and goes on with
`(loop (cdr l) (insert (car l) out))` it is accepted too. And who needs such a type often gives it a name:
`(define-type Sorted (l : (Listof Integer) where (sorted? l)))`.

A test can also help where no type mentions it. The digits here are good for the vector, because `digits?` has said so:

```scheme
(typed
  (: digits? (-> (Listof Integer) Boolean))
  (define (digits? l) (or (null? l) (and (<= 0 (car l) 9) (digits? (cdr l)))))
  (: name-of-first (-> (Listof Integer) String))
  (define (name-of-first l)
    (if (and (pair? l) (digits? l))
        (vector-ref (vector "zero" "one" "two" "three" "four" "five" "six" "seven" "eight" "nine") (car l))
        "?"))
  (name-of-first '(7 1)))
```
```text
"seven"
```

The checker does not begin with this. It looks at the program without the texts of such tests first, and only if
something is wrong then, it reads them and looks once more. There is a reason for this order: code that has relied on
what a test says holds on to it, and nobody may define that test again.

### It has the type, and it is wrong

```scheme
(typed (use sorted?)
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
anybody means by sorting. A checker compares two things that you have written, the program and the type. If both are
wrong in the same way, or if the type leaves something out, it cannot know. What is missing here is that the result
has the same elements as the argument. You can say it, with a test of your own that counts, `(same-elements? l r)`,
and then both are refused. But the right `sort` is refused as well. To see that inserting keeps the elements, one has
to think about every number *x* and how often it occurs, and this checker does not find such a proof. An `assert` can
test it for each result. And in `(patina proof)` one can prove it: [chapter
14](PROOF_LIBRARY.md#14-a-program-that-is-proved-right) of that course has a sort with both theorems.

### Which tests may stand in a type?

A test means the same in a type as in a program. So there is nothing new to learn for them. One can write
`where (positive? n)`, `where (memq side '(left right))` and, for something that can be `#f`, just `where x`. `and`,
`or`, `not` and `if` can stand there too. A program that has made the same test, with `if` or with `assert`, has
settled the condition. And the conditions of a type are read from left to right, like the parts of an `and`.
`(x : Any where (real? x) (< x 5))` is all right. Without `(real? x)` it is refused, because `<` cannot be asked about
everything.

```scheme
(typed
  (: turn (-> (side : Symbol where (memq side '(left right))) Symbol))
  (define (turn side) (if (eq? side 'left) 'right 'left))
  (: turn-if-possible (-> Symbol Symbol))
  (define (turn-if-possible s) (if (memq s '(left right)) (turn s) s))
  (list (turn 'left) (turn-if-possible 'up)))
```
```text
(right up)
```

But two things can go wrong. The first is a test that does not always give the same answer:

```scheme
(typed
  (: full? (-> (Vectorof Boolean) Boolean))
  (define (full? v) (and (< 0 (vector-length v)) (vector-ref v 0)))
  (: start (-> (v : (Vectorof Boolean) where (full? v)) Integer))
  (define (start v) 1))
```
```text
start: in (: start (-> (v : (Vectorof Boolean) where (full? v)) Integer))
   I do not see that full? always gives the same answer for the same arguments, so a type cannot speak of it
   this is in the way: (vector-ref v 0)
```

Somebody can write into `v` after the test. So a test in a type has to be *steady*: it only looks at what never
changes, and it calls only procedures that are steady too. (`(eqv? a b)` will do, and so will `(eq? a 'left)`, or
`(eq? a b)` for two symbols. But `(eq? a b)` may say yes and no about the same large number, and `(equal? a b)` looks
into vectors and strings, which can change.) The checker finds this out by reading. (At a prompt you can define a procedure again. A test that calls
it does something else from then on, and is steady no more. If a type has asked for the test before that, then the new
definition is refused.)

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

Suppose the checker had read the text of `liar?` and believed it. Then `(liar? n)` is true exactly if it is false.
This cannot be, so `nonsense` would never be called, and what stands in it would not matter. `(car '())` would be
fine. *From one contradiction everything follows*, and with it a checker accepts every program. (A type line with a
plain contradiction, such as `(n : Integer where (< 5 n) (< n 3))`, does no harm: no integer fits it, and so each call
is refused.)

Is the text of `liar?` wrong? No. It calls itself for ever, so `(liar? n)` is neither true nor false. It just never
comes to an answer, and the mistake would be to speak about its answer as if there were one. That is why the library
reads the text of a test only if it can see that the test always ends. Without that the test is only a name: if it has
said yes once for some arguments, it says yes again. There has to be one argument that is, at every call to itself, a
part of what it was, or a smaller natural number. It must be the same one at all the calls. (The test has to call
itself. A loop in it, or a procedure that is defined in it, does not count.) `sorted?` is called with `(cdr l)`, and
lists do not go on for ever. For the same reason Lean lets types and proofs look into a definition only if it has seen
that it ends. There a program that never ends would be a proof of everything. (One may write `partial` in front. Then
the program runs, and for proofs it is a closed box.)

The idea is old. The prover of Robert Boyer and J Moore, for a kind of Lisp, has used the definitions of programs like
this since the 1970s, and asks of each that it ends. For types with conditions it is quite young. Niki Vazou and
Ranjit Jhala described it for Haskell [in 2016](https://arxiv.org/abs/1610.04641), and called it *refinement
reflection*.

**Try it.**

1. Give `least` a wrong text, `(define (least l) (apply max l))`. What is missing in its type line?
2. Write `(: member? ...)`, a test whether a number is in a list. Then give `insert` a type line that says that `x` is
   in the result. Do you need to promise more?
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

`(-> String Any * String)` promises too much: `(format "~a")` fits it, and fails. And it says nothing about what is
needed. How many arguments, and of which kind, is in the text. After `"~a is ~d years old"` two are needed, and the
second must be an integer. So the type of the other arguments depends on the *value* of the first, and no sum or
comparison expresses how. One has to go through the text and look.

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

`type-rule!` gives such a program to the checker, under a name. The line `(believe format … by format-type)` says that
it knows the type of `format`. At each call of `format` the checker calls it with the types of the arguments, and it
answers with the type that `format` has *for this call*:

```scheme
(type-rule! 'format-type
  (lambda (arguments)
    (if (and (pair? arguments) (string? (car arguments)))
        `(-> String ,@(types-in (string->list (car arguments))) String)
        '(-> Nothing Any * String))))
(typed
  (believe format (-> Nothing Any * String) by format-type)
  (format "~a is ~d years old" "Tom" 9))
(typed (use format) (format "~a is ~d years old" "Tom" "nine"))
(typed (use format) (format "~a is ~d years old" "Tom"))
(typed (use format)
  (: line (-> String Integer String))
  (define (line text n) (format text n)))
```
```text
"Tom is 9 years old"
in (format "~a is ~d years old" "Tom" "nine")
   "nine" has to be Integer
in (format "~a is ~d years old" "Tom")
   by its type this takes 3 arguments and gets 2
line: in (format text n)
   text is String and has to be Nothing
```

In Scheme this is little work, because types are lists and symbols, like everything else. The rule can read
`"~a is ~d years old"` because it gets a constant string, or a constant number, as it is and not as `String` or
`Integer`.

**A computed type means the same wherever the procedure is called.** What a rule answers is read at the place where
`believe` stands. So `circle` in it is the `circle` of that place, whatever the caller calls by this name. The names
of standard Scheme always mean the standard here, and a program that has an `Integer` of its own is refused. What only
the caller knows, such as a type of its own or the `A` of an `(All (A) ...)`, the rule gets under a new name that
nobody else has. It can hand on what it has got, and its answer can have an `A` too.

In the last program the text is not known. The rule gets `String`, and there is nothing to read in that. What should
it answer? Each type that allows the call would be a guess, since the text could contain anything. So it gives a type
that allows no call, because there is no value of type `Nothing`. The type in the line with `believe` is the same, for
the same reason. It counts where nobody asks the rule, as in `(map format l)`. **What one cannot read, one must not
accept.**

(`believe` gives the type of something that is defined elsewhere, and nobody checks it. The rule is believed as well:
if it says something wrong about `format`, the checker is wrong. And a constant says more than one thinks. If a rule
answers that a procedure gives the string `"~a"`, then it says that this string never changes, too. If somebody
changes it with `string-set!`, the checker is wrong.)

In a [file](#a-checker-for-files) nothing runs, and so nobody is there to say what `format-type` does. Then the type
in the line counts, also for each call, and the summary lists the line among the things that nobody has checked. But
whoever calls `check-files` can give the rule a meaning before, with `type-rule!`.

How is this elsewhere? A C compiler knows `printf`, and warns when the arguments do not fit. That knowledge is built
in. One can tell the compiler that a function of one's own takes the same kind of text, but one cannot teach it a new
kind. In Zig such a check is an ordinary part of the library, because functions can be run by the compiler. TypeScript
has a small language of its own for computing with types, and people have written an interpreter for a programming
language in it. And in 1998 Lennart Augustsson used exactly this example, `printf`, to show what one can do in a
language where types and programs are [the same thing](https://dl.acm.org/doi/10.1145/289423.289451). That is the next
chapter.

**Try it.**

1. Give `format` a third letter: `~s` for a symbol. What has to be changed, and where would you notice if you forgot
   one of the places?
2. `(pick n x ...)` gives the argument number `n`, counted from 0, of those that come after `n`. Write a rule for it.
   The rule gets a constant `n` as a number. What does it say if `n` is not a constant? And what has to stand in the
   line with `believe`?
3. Put the definition of `format` into a `typed` form, with the type line `(: format (-> String Any * String))`. Does
   the checker see that this promises too much?

## 14. When types are programs

In the last chapter a program computed a type, and the checker believed it. Can one also *check* the procedure against
such a type, for all arguments at once? Then the checker has to know what the program that computes the type does, for
a text that nobody knows yet.

There are languages for that. The best known today are Lean, Rocq, Agda and Idris, and `(patina proof)` is a small one
of the same family, as a library for Scheme. [Its course](PROOF_LIBRARY.md) explains it from the beginning.
This chapter shows only what is different from everything so far, and it is a look over the fence: you can use the
types of this library without it. Its notation will look familiar:

| `(patina proof)` | Read it as |
|---|---|
| `(def (f (n : Nat)) T body)` | `(define (f n) body)` and its type line in one: `f` takes a `Nat` and gives a `T` |
| `Nat` | the numbers 0, 1, 2 and so on. Each of them is `zero`, or `(succ k)`, which is k + 1 |
| `(match n (zero a) ((succ k) b))` | `(if (= n 0) a (let ((k (- n 1))) b))` |
| `(fun (x) e)` | `(lambda (x) e)` |
| `(forall ((n : Nat)) T)` | `(-> (n : Nat) T)`, where `T` can mention `n` |
| `(check e)` and `(reduce e)` | show the type of `e`; run `e` and show what comes out |
| `(example T e)` | look whether `e` has the type `T`. It gets no name |
| `(theorem (t (n : Nat)) S p)` | like `def`, for a statement `S` and its proof `p` |
| `(by step ...)` | a value or a proof, given in steps. `(exact e)` says: it is `e` |
| `Type` | the type of a type |

The last line is the new thing. So far a type was something that one writes behind a colon. Here `Nat` is a value like
3, one can ask for its type, and a procedure can have it as its result.

The first example is a relative of `format`, with a number in the place of the text:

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

`Args` is an ordinary recursive definition, and what it gives are types: `(Args 0)` is `Nat`, `(Args 1)` is
`(-> Nat Nat)`, `(Args 2)` is `(-> Nat (-> Nat Nat))`. `add-up` takes a number `n`, then something to start from, and
then `n` more numbers. Its type line says so *for every n*, and `add-up` was checked once. (Procedures take their
arguments one by one here, so `(add-up 3 0 10 20 12)` is short for five calls. If you ask for `(reduce (Args 2))`, the
answer has a `Nat.rec` in it. It is what the library makes of a definition that calls itself: *go down from this
number*.) If one of the cases is wrong, this is seen before `add-up` is ever used:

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
`(Args (Nat.succ k))`. The checker computes one step, finds `(-> Nat (Args k))`, and sees that a number is no
procedure.

### Equal by computing

Here are lists again that know their length. In [chapter 9](#a-matrix-that-knows-its-size) they were ordinary lists
that fulfil a condition. This time `Vec` is a kind of list of its own, and the length is a part of the type:
`(Vec Nat 0)`, `(Vec Nat 1)` and `(Vec Nat 2)` are three different types. `inductive` says which ways there are
to make a value. `Vec.nil` is a `(Vec A 0)`. And if you have a number `n`, an element and a `(Vec A n)`, then
`Vec.cons` makes a `(Vec A (+ n 1))` of them. (The machine finds out by itself what `A` is.)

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

The checker says that the list with the 7 in it has the type `(Vec Nat (+ 0 1))`. We say that it has the type
`(Vec Nat 1)`, and it agrees. Nobody has added up inequalities: `(+ 0 1)` is a program, the checker ran it, and it
gave 1. For `(Vec Nat 2)` the 0 would have to be a 1, says the refusal.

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

The first is accepted, and the second is not! Addition is defined by going down the second number: *n + 0 is n, and
n + (k + 1) is (n + k) + 1*. So the machine can compute `(+ n 0)` without knowing `n`. For `(+ 0 n)` it would have to
know whether `n` is zero. That 0 + n is n for every `n` is true all the same, but it is a theorem, and somebody has to
prove it. With the proof one can go on. You need not read the proof here. What counts is the first line, which says
what was proved, and the last one, which uses it to write `(+ 0 n)` for `n`. Then the type is that of `v`:

```scheme
(theorem (zero_add (n : Nat)) (= (+ 0 n) n)
  (by (induction n
        (zero (rfl))
        ((succ k ih) (exact (congrArg Nat.succ ih))))))
(example (forall ((A : Type) (n : Nat) (v : (Vec A (+ 0 n)))) (Vec A n))
  (by (intro A n v) (rw (<- (zero_add n))) (exact v)))
```

With the lists of chapter 9 there is no such question. To the checker of chapter 10, `(+ n 0)` and `(+ 0 n)` are the
same sum, and so are `(+ m n)` and `(+ n m)`. That is what one gets for a checker that knows about numbers. What one
gives up for it is the first example of this chapter: a checker that runs programs, whatever they are about.

### A proof is a program

What was that, a theorem? If types can say anything, one of them can say *if p then q*. In this family of languages it
is written like the type of a procedure:

```scheme
(theorem (use-it (p : Prop) (q : Prop)) (-> (-> p q) p q)
  (fun (f x) (f x)))
```

`Prop` is the type of statements. Suppose that `f` is a proof of *if p then q*, and `x` is a proof of p. What is a
proof of q? `(f x)`. So a proof of *if p then q* is a procedure that makes a proof of q out of a proof of p, and to
use it is to call it. **A statement is a type, and a proof of it is a program of this type.** Who checks types has
checked proofs.

A statement about *every* number, `(forall ((n : Nat)) ...)`, is the type of a procedure too. A proof of it takes a
number and gives a proof for this number. Here is the promised answer to *who chooses?* A test is one `n`, chosen by
you. A theorem has to be ready for whatever `n` somebody else may choose. It may look at `n`: one answer for zero,
another one for k + 1. But it must have an answer for each, and that is why it says more than any number of tests.

### A condition asks for one more argument

Now the two kinds of dependent types can be put side by side. The first element of a list exists only if the list is
not empty. In the chapters before, that was a condition, and the checker looked for a reason why it is true. Here the
procedure takes one more argument. The condition is its type, and the reason is what the caller hands over:

```scheme
(def (Full (A : Type) (xs : (List A))) Prop
  (match xs (nil False) ((cons x rest) True)))
(def (first-of (A : Type) (xs : (List A))) (-> (Full A xs) A)
  (match xs
    (nil (fun (reason) (False.elim reason)))
    ((cons x rest) (fun (reason) x))))
(reduce (first-of Nat (List.cons 7 List.nil) True.intro))
(example Nat (first-of Nat List.nil True.intro))
```
```text Patina
7
error: example is refused
  type mismatch True.intro has type True but is expected to have type (Full Nat List.nil)
```

`Full` computes a statement. For the empty list it is `False`, for every other list it is `True`. There is a proof of
`True`, with the name `True.intro`, and there is none of `False`. So `first-of` takes a list and a proof that the list
is not empty. For the empty list nobody can have one. That is why the first case need not give an element:
`False.elim` makes anything at all out of a proof of `False`. When the program is translated into Scheme, the reasons
are left out. They have done their work.

**A condition asks for one more argument, a reason, and the checker of the chapters before is a machine that finds it
for you.** You never write it, and you never see it. What the machine cannot find, you can hand over yourself.
`assert` makes a reason out of a test. The next chapter has two other ways.

### Two ways

| | types with conditions (chapters 9 to 12) | types that are programs |
|---|---|---|
| a type can say | what tests, sums and comparisons say | everything that mathematics can say |
| the reason for a condition | is found, and nobody sees it | is an argument like the others |
| who shows it | a machine, or it is refused | a machine as far as computing goes, then you, often with programs that search for a proof |
| what has to be trusted | a list of rules, and some arithmetic | a small kernel, in Lean, Rocq and `(patina proof)` |
| the data | are those of Scheme: a list with a known length is a list | can be made for the type, as `Vec` here, or be a list together with a proof about it |
| programs | may run for ever | must end, if a type or a proof looks into them |

(The *kernel* is the small part of such a system that looks at each step of a proof. The rest may have mistakes, since
what it finds is looked at there.)

The last line is the one that costs most. The checker runs programs in order to compare types. If they need not end,
it need not end either. And a procedure that calls itself for ever fits every type, so it would be a proof of
everything, as `liar?` was in chapter 12. One can take that into the bargain: Cayenne, the language of Augustsson,
did, and its checker gave up after a number of steps. Lean did not. There one can still write a program that may run
for ever, but no type and no proof can look into it.

### Which of the two for Scheme?

One would like to have the right column, since it can say everything. But look at the line about the data. A program
in `(patina proof)` is not a Scheme program. It is translated into one after it has been checked, and it can only do
what its language has: no `set!`, no `call/cc`, no input, no vectors that change. For a type checker that is to be
used on programs *as they are*, the left column is the only choice. This is why this library is built on it. And where
the left column ends, one can walk over to the right one, for a single fact, and come back. The next chapter does
that.

**Try it.**

1. What is the type of `(add-up 2 0)`, and what does this type stand for? Ask with `check`, then give `(add-up 2 0)`
   two more arguments, one, and three.
2. Put two such lists together. `Vec.append` takes `A`, `m`, `n`, a `(Vec A m)` with the name `v` and a `(Vec A n)`,
   and gives a `(Vec A (+ n m))`. Write it with
   `(by (induction v (nil (exact ...)) ((cons k x rest ih) (exact ...))))`, where `ih` is what comes out for `rest`.
   (`match` will not do here, since the type changes from case to case.) Why does the result say `(+ n m)`? Try
   `(+ m n)`. Then do the same with the lists of chapter 9, where the length is a condition. Which of the two does the
   checker want there?
3. Read chapters 1 and 2 of [the other course](PROOF_LIBRARY.md). They fit in here.

## 15. A proof where the machine gives up

The young Gauss, so the story goes, was told by his teacher to add up the numbers from 1 to 100. The others in the
class began to add. He wrote down 5050, because twice the sum of the numbers from 1 to `n` is `n (n + 1)`. Here are
the two ways as programs. They have the same type line, and it says that the result is right:

```scheme
(typed
  (: slow (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
  (define (slow n)
    (if (= n 0) 0 (+ n (slow (- n 1)))))
  (slow 100))
(typed
  (: fast (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
  (define (fast n)
    (quotient (* n (+ n 1)) 2)))
```
```text
5050
fast: in (define (fast n) (quotient (* n (+ n 1)) 2))
   I cannot see that (<= (+ n (* n n)) (* 2 (quotient (* n (+ n 1)) 2)))
```

The slow one is accepted. The type line says what Gauss found, and nobody told the checker why it is true. For 0 the
promise is true. For any other `n`, the call `(slow (- n 1))` promises that twice its result is `(n - 1) n`, and if
`n` is added to that result, twice the sum is `(n - 1) n + 2n`, which is `n (n + 1)`. That is adding up, and the
checker is good at it.

The fast one is refused, although it is right as well. `quotient` rounds down. If `n (n + 1)` were odd, the result
would be too small by a half. It is never odd, because of two neighbours one is always even. But this is no question
of more or less, and the checker does not think of it. (Two numbers are
equal if none of them is below the other. The message has only one half of that, because the checker knows the other
one: twice the quotient is at most `n (n + 1)`. And there is no example below it, because it has found no numbers for
which the promise is false.)

So what is missing? Only this: *n (n + 1) is never 2 q + 1*. The rest are sums, and the machine can do those. This is
the first thing to learn about working with such a machine: **cut out the smallest piece that it cannot do, and deal
with that.**

[Chapter 4](#4-what-a-test-tells) said that there are three ways to settle a need. The checker sees it, or the program
tests it, or a theorem says it. The checker does not see it here. A test would be
`(assert (= (* 2 q) (* n (+ n 1))))`, and nothing is wrong with that: it costs very little. But then the question is
only put off until the program runs. If you want to know the answer *now*, somebody has to give a reason. There are
two ways to write one down.

### A reason that is a program

```scheme
(typed
  (: never-odd (-> (n : Natural) (q : Natural)
                   (a : Any where (not (= (* n (+ n 1)) (+ (* 2 q) 1))))))
  (define (never-odd n q)
    (let ((h (quotient n 2)))
      (if (= n (* 2 h)) 'n-is-even 'n-is-odd)))
  (: fast (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
  (define (fast n)
    (let ((q (quotient (* n (+ n 1)) 2)))
      (never-odd n q)
      q))
  (fast 100))
```
```text
5050
```

`never-odd` gives a symbol that nobody looks at. What counts is its type line. The condition there does not speak
about the result `a`. It speaks about the *arguments*, and it promises something about them, whatever they are.

And why does the checker believe it? It does not, it checks it, as it does with every type line. Wherever a procedure
returns, the promise has to be true. In the first branch `n` is `2 h`, so `n (n + 1)` is twice some number. In the
second it is `2 h + 1`, then `n + 1` is twice some number, and so is the product. The test does what somebody does who
explains it to you: *suppose that n is even … and now suppose that it is odd.*

In `fast` the call `(never-odd n q)` says: *here I use this, for these two numbers.* For that, too, the checker needs
no new rule. It takes the promise of a procedure as given, as for every other call.

So a program can be a proof, and each part of one has its part in the other:

| In a proof | In a program |
|---|---|
| a statement about all `n` and `q` | a type line, with a condition about the arguments |
| to use it for two certain numbers | a call |
| *suppose that n is even … and now suppose that it is odd* | `if` |
| induction: it is true for 0, and it is true for `n` if it is true for `n - 1` | a procedure that calls itself with `(- n 1)` |

For the last line look at `slow` again. It is a proof by induction, and nobody had to say so. You can even use it as
the reason why `fast` is right. Put `(slow n)` in the place of `(never-odd n q)`, and the checker accepts that as
well. (It is no good idea. Then `fast` is no longer fast.)

There is a catch, and we have seen it before. This is accepted too:

```scheme
(typed
  (: anything (-> (n : Natural) (a : Any where (= 1 2))))
  (define (anything n) (anything n)))
```

A procedure that calls itself for ever fits every type, so here is a "proof" of 1 = 2. It does no harm: who calls
`anything` will never use what it says, since the call does not return. But this holds only because **the proof is
run**, each time, together with the program. If one wants a proof that costs nothing when the program runs, one has to
be sure that it would come to an end.

### A reason that is a theorem

The kernel of `(patina proof)` is sure of that. In chapter 14's language the reason looks like this. (The usual laws,
such as a + b = b + a, come from a file. `sum` is our slow program once more.)

```scheme
(import (patina proof) (patina typed proof))
(load "./examples/typed/laws.scm")
(def (sum (n : Nat)) Nat
  (match n (zero 0) ((succ k) (+ (sum k) (+ k 1)))))
(theorem (gauss (n : Nat)) (= (* 2 (sum n)) (* n (+ n 1)))
  (by (induction n
        (zero (rfl))
        ((succ k ih) (rw sum mul_add ih (<- add_mul) mul_comm)))))
(def (Odd (n : Nat)) Prop
  (match n (zero False) ((succ k) (not (Odd k)))))
(theorem (twice_is_not_odd (k : Nat)) (not (Odd (* 2 k)))
  (by (induction k
        (zero (intro h) (exact h))
        ((succ k ih) (intro h) (exact (h ih))))))
(theorem (never_odd_proof (n q : Nat)) (not (= (* n (+ n 1)) (+ (* 2 q) 1)))
  (by (intro e)
      (apply (twice_is_not_odd (sum n)))
      (rw gauss e)
      (exact (twice_is_not_odd q))))
```

The *statements* are what you should read here. The proofs are for the machine, and if you want to understand them,
the other course is the place. The first theorem is what Gauss wrote down. `Odd` is a statement that is computed: 0 is
not odd, and `k + 1` is odd if `k` is not. The second theorem says that twice a number is never odd. The last one puts
the two together. `n (n + 1)` is twice a number, so it is not odd, and `2 q + 1` is.

Twice *which* number? Twice `(sum n)`. The slow program is still there. But now it stands only in the proof, and
nobody runs it.

```scheme
(typed
  (define-lemma never-odd
    (-> (n : Natural) (q : Natural)
        (p : Void where (not (= (* n (+ n 1)) (+ (* 2 q) 1)))))
    by never_odd_proof)
  (: fast (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
  (define (fast n)
    (let ((q (quotient (* n (+ n 1)) 2)))
      (never-odd n q)
      q))
  (fast 100))
```
```text
5050
```

`define-lemma` makes a procedure that does nothing at all. It has a type line like the one before, and in the place of
its text there is the name of a theorem.

### Who guarantees that the lemma is true?

The promise of the other `never-odd` was checked against its text. A lemma has no text. Instead its type line is
translated into a statement of `(patina proof)`, and the kernel is asked whether the theorem proves exactly this
statement. One can look at the translation. (*a < b* becomes "there is a k with a + (k + 1) = b", and `Nat.succ k` is
k + 1.)

```scheme
(statement-of '(-> (n : Natural) (q : Natural)
                   (p : Void where (not (= (* n (+ n 1)) (+ (* 2 q) 1))))))
(statement-of '(-> (r : Natural) (h : Natural where (< r h)) (p : Void where (<= (+ r 1) h))))
```
```text
(forall ((n : Nat) (q : Nat)) (not (= (* n (+ n 1)) (+ (* 2 q) 1))))
(forall ((r : Nat) (h : Nat)) (-> (exists ((k : Nat)) (= (+ r (Nat.succ k)) h)) (exists ((k : Nat)) (= (+ (+ r 1) k) h))))
```

If you promise more than was proved, or something else, the two do not fit together:

```scheme
(typed
  (define-lemma never-odd
    (-> (n : Natural) (q : Natural)
        (p : Void where (not (= (* n (+ n 2)) (+ (* 2 q) 1)))))
    by never_odd_proof))
```
```text Patina
never-odd: in (define-lemma never-odd (-> (n : Natural) (q : Natural) (p : ...)) ...)
   the theorem never_odd_proof has to prove (forall ((n : Nat) (q : Nat)) (not (= (* n (+ n 2)) (+ (* 2 q) 1))))
   type mismatch never_odd_proof has type (forall ((n q : Nat)) (not (= (* n (+ n 1)) (+ (* 2 q) 1)))) but is expected to have type (forall ((n q : Nat)) (not (= (* n (+ n 2)) (+ (* 2 q) 1))))
```

So who believes whom? The checker believes the kernel, and the kernel checks each step of the proof. In between stands
the [translation](../lib/patina/typed/lemmas.scm), about fifty lines, and nobody checks it. It is small because it
knows only natural numbers, `+`, `*` and comparisons. It refuses everything else, also a lemma that gives a value, and
one that uses a name twice. Most of its care goes into names. If a program has a constant `limit` and the proof
library has another one, a lemma about `limit` could be proved for the one and used for the other. So a lemma can only
speak of its own arguments, and `Natural` in it is always that of the numbers. On the other side the notation `+` can
get another meaning, `(notation! '+ 'Nat.mul)`, and a program that talks to the kernel itself can give a theorem the
name of a notation. So the kernel gets no names from here. It gets the constant `Nat.add` itself, which nobody can
define again, and the theorem itself, and that one is asked what it rests on.

And a theorem that rests on `sorry`, which is how one leaves a gap in a proof, or on an axiom of your own, does not
count. There somebody believes something, and the word for that is `believe`. In a [file](#a-checker-for-files) the
kernel is not asked, because nothing runs. So a lemma is among the things that the summary lists, and that nobody has
checked. If it stands in a `(typed ...)`, the kernel looks at it when the program runs.

### Which of the three?

| | when the program runs | if you are wrong, you hear of it |
|---|---|---|
| `assert` | a test, each time | some day, when it happens |
| a program as a reason | the reason runs as well | now |
| a theorem | nothing | now |

The first takes a minute to write, the second an hour, and the third perhaps an afternoon. In most programs an
`assert` in the right place is the right answer. It is good to know that there is more.

### How others do it

Dafny, F* and Liquid Haskell have lemmas of the second kind: procedures that are proved by their own text and are
called where the solver needs a hint. Their checkers also want to see that a lemma comes to an end, and refuse one
like `anything`. So it need not be run, and in Dafny and F* it is not. In Lean everything is one language, and the
machine for sums is a *tactic* called `omega`, a program that searches for a proof, which the kernel then reads. There
a program can carry its proofs with it: `xs[i]` is accepted if a proof that `i` is in range can be found or is given.
Here the two halves are separate, and that has a reason. The typed half can deal with Scheme as it is, and the proving
half has a kernel that is small enough to read.

**Try it.**

1. Compare the theorem `gauss` with the program `slow`. What stands in the place of the type line? What is
   `(zero (rfl))` in the program, and what is `ih`?
2. a² + b² is never less than 2ab. Write a program as a reason for it, with an `if` in it. What do you have to ask?
3. Write a program as a reason why `(* n n)` is never 4q + 2 or 4q + 3. How many cases are there?

## 16. Typed code meets other code

Nobody adds types to a whole program in one day. So there is always a border: on this side code that has been checked,
on the other side code that nobody has looked at. What happens when a value crosses it?

```scheme
(typed
  (: average (-> (l : (Listof Real) where (pair? l)) Real))
  (define (average l) (/ (apply + l) (length l)))
  (: label (-> (U 'small 'large) String))
  (define (label size) (if (eq? size 'small) "S" "L")))
(average '())
(label 'medium)
```
```text Patina
error: Division by zero
"L"
```

The last two lines stand outside of `(typed ...)`, so nobody checked them. They are calls that the type lines do not
allow, and they happen all the same: **the types are gone.** They were read by the checker, and what runs is the
program without them. That is why types cost nothing here when the program runs, and it is also why they protect
nothing. The first call at least fails, though the message comes from the inside of a procedure that is right. The
second one does not even fail. It says that medium is large.

### Guards

There is a second form. It names what the outside may use:

```scheme
(typed (export average label)
  (: average (-> (l : (Listof Real) where (pair? l)) Real))
  (define (average l) (/ (apply + l) (length l)))
  (: label (-> (U 'small 'large) String))
  (define (label size) (if (eq? size 'small) "S" "L")))
(average '(1 2 6))
(average '())
(average '(1 "2"))
(label 'medium)
```
```text
3
error: typed: argument 1 of average has to be (Pairof Real (Listof Real)), and it is ()
error: typed: argument 1 of average has to be (Pairof Real (Listof Real)), and it is (1 "2")
error: typed: argument 1 of label has to be (U 'small 'large), and it is medium
```

Now `average` is known to the outside only in a wrapper, a *guard*, and the guard was made from the type line. It
looks at the arguments before the procedure sees them. (The message says `(Pairof Real (Listof Real))` where the line
says "a list, and it is a pair". That is the same set, and the checker keeps it in the shorter form.) What about the
result? Nobody has to look at that: the checker has seen already that it is a number. So a guard has work to do in one
direction only, and **what it finds is always a mistake of the outside.**

A list is easy to look at. A procedure is not. Is `(lambda (n) (/ n 2))` a procedure that gives integers? One cannot
find that out by looking at it, and one cannot try all numbers. But one can wait:

```scheme
(typed (export tabulate)
  (: tabulate (-> (-> Integer Integer) Natural (Listof Integer)))
  (define (tabulate f n)
        (if (= n 0) '() (let ((x (f n))) (cons x (tabulate f (- n 1)))))))
(tabulate (lambda (n) (* n n)) 3)
(tabulate (lambda (n) (/ n 2)) 3)
```
```text
(9 4 1)
error: typed: the result of argument 1 of tabulate has to be Integer, and it is 3/2
```

A procedure that comes in gets a wrapper of its own, and each result is looked at when it arrives. For 3 the answer
was 3/2, and that is the first moment at which anybody could know. Look at who is named in the message: *the result of
argument 1*. It was not `tabulate` that made the mistake, but the procedure that somebody gave it. For a procedure
that takes procedures that take procedures the roles change with each level, just as in [chapter 5](#5-procedures) the
direction of *fits* did.

And a condition? It is a test, and so the guard runs it. It has the other arguments at hand, and so it can also look
whether each row of a matrix has as many elements as an earlier argument says ([chapter
9](#a-matrix-that-knows-its-size)):

```scheme
(typed (export element)
  (: element (-> (v : Vector) (i : Natural where (< i (vector-length v))) Any))
  (define (element v i) (vector-ref v i)))
(element (vector 'a 'b) 2)
```
```text
error: typed: argument 2 of element has to be (i : Natural where (< i (vector-length v))), and it is 2
```

### Behind the door

With `export` the forms stand in a body, and only the names in the list come out of it. That has three consequences.
The first is that the outside cannot disturb what lies inside. Here somebody gives `limit` another value and thinks
that this changes `clip`:

```scheme
(typed (export clip)
  (define limit 10)
  (: clip (-> Integer Integer))
  (define (clip n) (if (> n limit) limit n)))
(define limit "none")
(clip 12)
(typed (use limit) limit)
```
```text
10
in (use limit)
   I see no typed form that has defined this limit
   if it is not typed, say what to expect of it: (believe limit ...)
```

In a plain `(typed ...)` the second `limit` would have been the one that `clip` sees, and `(clip 12)` an error.

The second is that in a body the definitions come first and the expressions behind them. Standard Scheme wants it so,
and the checker says it if they do not. The names come out when the whole form has come to its end, and until then
nobody outside has them. So a variable that is assigned with `set!` cannot be exported: the outside would get the
value that it has at this moment, and never the next one. Export a procedure that gives its value.

The third is about other typed code. It has been checked, so it needs no guard. When it says `use`, it gets the
procedure *behind* the guard:

```scheme
(typed (export total)
  (: total (-> (Listof Integer) Integer))
  (define (total l) (apply + l)))
(typed (use total)
  (: mean (-> (Listof Integer) Real))
  (define (mean l) (if (null? l) 0 (/ (total l) (length l)))))
(mean '(1 2 6))
(total '(1 "2" 6))
```
```text
3
error: typed: argument 1 of total has to be (Listof Integer), and it is (1 "2" 6)
```

`mean` calls `total`, and nobody walks through the list to look for strings. The checker did it, once, with the text.
So the guard is not a part of the procedure. It stands at the door to a place where nobody has looked. (All that the
second form *defines* has what is behind the door. An expression that only runs, once and at once, goes through the
guard like everybody else.) The price is that a procedure with a guard cannot be defined again once typed code uses
it: what uses it has the old one from behind the door in its hands, and would never see a new one.

Types stay behind the door, too, those of `define-type` and of records. If others are to write them in their own type
lines, then they have to be exported like everything else: `(typed (export total Prices) ...)` here, and
`(typed (use total Prices) ...)` there.

In a file that is checked with [`check-files`](#a-checker-for-files) everybody inside of it is typed code, and the
checker holds the rest of the file to the type lines. The guards are still made when the program runs, for whoever
imports it without having been checked. What `(typed (export ...) ...)` does not export, the rest of the file does not
see, and two such forms can each have a `limit` for themselves.

### The other way round

Typed code also calls code without types. There `believe` says what is to be expected, and the word is meant as it is
written: nobody checks it.

```scheme
(define (read-price text) (string->number text))
(typed
  (believe read-price (-> String Real))
  (: with-tax (-> String Real))
  (define (with-tax text) (* 6/5 (read-price text)))
  (with-tax "10"))
(with-tax "ten")
```
```text Patina
12
error: *: expected number, got non-numeric
```

`string->number` gives `#f` when the text is no number, and whoever wrote the line with `believe` forgot it. The
mistake is in that line, and the error comes up in the multiplication, in code that has been checked. If you are not
sure about the outside, believe less and test what you get. The checker understands tests:

```scheme
(define (read-price* text) (string->number text))
(typed
  (believe read-price* (-> String Any))
  (: with-tax* (-> String (U Real #f)))
  (define (with-tax* text)
    (let ((price (read-price* text)))
      (if (real? price) (* 6/5 price) #f)))
  (with-tax* "ten"))
```
```text
#f
```

A library can also bring values of a new kind, as [SRFI 69](https://srfi.schemers.org/srfi-69/srfi-69.html) does with
its hash tables. `define-type` without a type gives them a name, and nothing else is known of them. What one can do
with them, the lines with `believe` say:

```scheme
(import (srfi 69))
(typed
  (define-type (Table K V))
  (believe make-hash-table (All (K V) (-> (Table K V))))
  (believe hash-table-set! (All (K V) (-> (Table K V) K V Void)))
  (believe hash-table-ref/default (All (K V D) (-> (Table K V) K D (U V D))))
  (: how-often (-> (Listof Symbol) (Table Symbol Integer)))
  (define (how-often words)
    (let ((counts (ann (make-hash-table) (Table Symbol Integer))))
      (for-each (lambda (w)
                  (hash-table-set! counts w (+ 1 (hash-table-ref/default counts w 0))))
                words)
      counts))
  (hash-table-ref/default (how-often '(to be or not to be)) 'be 0))
```
```text
2
```

`hash-table-ref/default` gives what stands in the table, or its last argument if nothing does. So with `#f` in the
place of the first `0` the checker says: `(hash-table-ref/default counts w #f) can be #f and has to be Number`.

### From one `typed` to another

Typed code meets typed code as well. A library was checked in one `(typed ...)`, and a program in another one calls
it. How does the second one know what the first one has found out?

The first version of this library did what seems obvious. It kept a table of names and types, one for everything. Then
there were two libraries. One had a procedure `size` with the type `(-> String Integer)`. The other one had a `size`
without a type line, which returned a string, and called it. The checker looked for `size` in its table, found the one
from the other library, and accepted a program that failed. **A name is not a thing.** What it stands for depends on
the place where it stands.

So each `(typed ...)` is an island. It knows standard Scheme and what stands in it. What it takes from another one it
has to name:

```scheme
(typed
  (: size (-> String Integer))
  (define (size s) (string-length s)))
(define how-long size)
(define (size s) "three")
(typed (use how-long) (+ 1 (how-long "abc")))
(typed (use size) (+ 1 (size "abc")))
```
```text
4
in (use size)
   I see no typed form that has defined this size
   if it is not typed, say what to expect of it: (believe size ...)
```

`(use size)` does not look for the name. It takes the *value* that the name has at this place, and looks for the typed
form that has defined this very object. So `how-long` is known, although no type line mentions it, and the new `size`
is not. The same holds between libraries: **`import` brings the value, and `use` brings its type.** What another typed
form believes can be used in this way too. So the type lines for a library that has none can stand in one place. (A
`believe` is about something outside of the form. If the checker for files finds the definition in the same file, it
says that this is defined twice. There one writes a type line, or puts the `believe` into a [file of
types](#a-checker-for-files).)

(Two things cannot be found by their value alone. A number, a symbol, a character, `#t`, `#f` or `'()` can stand in
many places, so there the name has to be the same too. And a variable that is assigned somewhere has another value
tomorrow. `use` refuses it, and also what has the same value *now* and another name, since an `import` with `rename`
can give the variable that other name. For numbers and the like it does not, since a counter that is 0 would then
stand in the way of every constant that is 0.)

A type can mention a variable of its form. For whoever uses both, it is the same variable:

```scheme
(typed
  (define seats (string-length "abcdefgh"))
  (: name-of (-> (n : Natural where (< n seats)) Char))
  (define (name-of n) (string-ref "abcdefgh" n)))
(typed
  (use seats name-of)
  (: name-or-dash (-> Natural Char))
  (define (name-or-dash n) (if (< n seats) (name-of n) #\-))
  (list (name-or-dash 2) (name-or-dash 9)))
```
```text
(#\c #\-)
```

How does the second form know that? The checker gives each variable a number, and a condition contains this number, not
the name `seats`. The number stays with the variable when `use` or `import` brings it somewhere else, also under a new
name. Until [#1438](https://github.com/avalonalex/patina/issues/1438) each `use` gave out a new one, and this program
was refused. But a number stands for one *value*. If a continuation comes back into the first form and `seats` gets
another value, then it gets another number, too: what was made for 8 seats need not be good for 20.

Can a later form define `how-long` again? The code that was checked with the old one would call the new one. So this
is looked at before the form runs, and it is refused, unless both are procedures, and the new one has the same type,
or a smaller one:

```scheme
(typed
  (use how-long)
  (: longer? (-> String String Boolean))
  (define (longer? a b) (> (how-long a) (how-long b))))
(typed
  (: how-long (-> String String))
  (define (how-long s) (string-append s ", which is long")))
```
```text
in (define how-long)
   code that was checked before relies on what this was: (: how-long (-> String Integer)) and it is never assigned
   give the new one another name
```

Why only procedures? A list with the same type should be as good as the old list. The first version of this rule said
so, and here is the program that broke it:

```scheme
(typed
  (: stock (Listof Integer))
  (define stock '())
  (: some? Boolean)
  (define some? (pair? stock))
  (: next-price (-> Integer))
  (define (next-price) (if some? (car stock) 0)))
(typed
  (: some? Boolean)
  (define some? #t))
```
```text
in (define some?)
   code that was checked before relies on what this was: (: some? Boolean) and it is never assigned
   give the new one another name
```

The checker lets `(car stock)` through, because it has seen what `some?` means: if it is true, then `stock` is a pair.
That is more than its type says, and it is true of *this* value only. The new one is a `Boolean` as well, and
`(next-price)` would take the car of `'()`. What a procedure does, on the other hand, nobody has seen from outside.
All that others know of it is its type.

If a procedure has no type line, then nobody has said what it is, and its own form has read what it *does*. So once
something in that form has mentioned it, no later form can define it again.

At a prompt this can be a nuisance. A procedure that calls itself relies on itself, so it can be written again if it
has a type line, but only with the same type, or a smaller one. For some hours this library had an exception: a form
that defines again *all* that an old one has defined was a new version of it, and the old one was forgotten. Then
somebody tried to break it, and it took them minutes. If `(define keep f)` stands somewhere, then the old `f` is still
there, and it calls the new versions of everything around it. So there is no exception. Who wants to change a type
begins a new session, or takes another name. Loading a file for a second time works only if its forms use nothing but
procedures of each other. And if a form was stopped by an error in the middle, then what it had defined until then
stays taken, too.

A procedure can have a typed form in it, and run many times. Each time the form is checked, and its variables are new
ones. But they have the names of the old ones, and code that was checked then relies on those. How does the checker
know that they are others? It looks at what they hold *before* their definitions run. If that is nothing, they are new.

In Gauche that is not enough. With `(define k n)` in a procedure its compiler takes `k` for another name of `n`, and
with `(define k (* 2 3))` it knows the 6. So `k` would have its value before the definition has run. Somebody could use
it too early, and if the last call had the same number, the two would look like one variable. So `typed` writes a `(define
k (later (lambda () n)))` there. `later` only calls what it gets, but the compiler does not know that.

But what if a `k` has a value and its definition has not run yet? Then the body has defined it before, and that is a
mistake, or a continuation has come back into the call, and all is well. The checker looks at another variable, one that
`typed` itself defines at the same place, and that gets its value only when the form has been accepted. As long as that
one is undefined, the form runs for the first time in this call. In chibi this needs care: there an argument `k` and a
`k` that the body defines are one place, so it has a value from the start. A macro of chibi can see the names of the
arguments, and tells the checker.

And what the first run has made does not vanish when the form runs again. In a procedure that calls itself, the inner
call checks the same form, defines another `h`, and comes back. Then the outer one goes on with its own `h`. Or
somebody has kept what a run gave. So where `(use h)` finds nobody else with this value, the checker also looks at what
earlier runs have defined. It remembers the types of the last ten thousand of these, but it does not keep the values:
if a run has made a long vector and nobody has it any more, the memory is free again. A number is in many places, and
if `k` was 5 each time, the value does not say which `k` it is. Then it is the one that the others in the `(use ...)`
speak of, as `h` does with `(-> (i : Integer where (< i k)) Integer)`.

There is one more nuisance. Here are two procedures *without* types that have a typed form inside of them:

```scheme
(define (first-one)
  (typed (define x '(1 2))
         (: go (-> Integer)) (define (go) (car x))
         (go)))
(define (both)
  (typed (believe first-one (-> Integer))
         (define y (first-one))
         (define x "s")
         (: go (-> Integer)) (define (go) (+ y (string-length x)))
         (go)))
```

Both are right, and the two `x` are different variables. But when `both` calls `first-one`, neither `x` has a value
yet, and the checker cannot tell them apart. If they were one variable, then `(car x)` would soon be the car of a
string. So `(both)` is refused, with the words `a typed form that has not come to its end defines x in another way`.
(A macro would have to find out whether it stands in a body. No way was found that works in chibi.) With another name
for one `x` it works. It is better still to put `typed` around the procedures, and not inside of them: then all of it is
one text, and the checker sees which `x` is which.

That goes for the names of standard Scheme, too. Once checked code has used `car`, no later typed form may give the
name `car` to something else there. What happens in code without `typed` nobody sees, and that is one of the
[holes](#the-promise-exactly).

The names of standard Scheme are a question of their own. Is `string-upcase` in this program the one of the standard?
The program may have defined another one, or it may have forgotten the import. A checker that sees nothing but the
text cannot know. But a macro can find out. A word in the list behind `syntax-rules` fits only if it *means* the same
at both places:

```scheme
(define-syntax standard-upcase?
  (syntax-rules (string-upcase)
    ((_ string-upcase) #t)
    ((_ other) #f)))
(standard-upcase? string-upcase)
(let ((string-upcase string-length)) (standard-upcase? string-upcase))
```
```text
#t
#f
```

`typed` is such a macro, with a list of all names of standard Scheme
([`standard.scm`](../lib/patina/typed/standard.scm)). It sends the checker the text and, with it, what the names in
the text mean:

```scheme
(define (exact-integer-sqrt n) "a root")
(typed (exact-integer-sqrt 17))
```
```text
in (exact-integer-sqrt 17)
   I do not know exact-integer-sqrt
   it is not the one of (scheme base) here: that is not imported, or something hides it
```

### What a guard costs, and what it cannot do

A guard walks through the whole list, at each call. That is nothing for `average`, which walks through it anyway. It
is much for a procedure that only looks at the first element, and if a loop outside calls it for the rest of a list
again and again, then a program that took *n* steps takes *n*² steps. Inside of `(typed ...)` this never happens. The
procedures there call each other directly. For the smallest things a call through a guard takes about a microsecond,
where the call alone takes a fortieth of that. And what comes back from outside is looked at when it is there. So a
typed procedure that calls one from outside as its last step has to wait for it, and if that one calls the typed one
again, and so on for ever, as in a loop that handles events, then the memory fills up.

And some things cannot be guarded, at least not in a library for standard Scheme:

```scheme
(typed (export call-all)
  (: call-all (-> (v : (Vectorof (-> Integer Integer))) Void))
  (define (call-all v) (vector-for-each (lambda (f) (f 1)) v)))
```
```text
in (export call-all)
   (Vectorof (-> Integer Integer)) cannot pass the border:
   a vector cannot be shared and have its elements wrapped
```

The procedures in the vector would have to be wrapped. If the guard changes the vector, the outside sees that. If it
makes a new one, then typed code changes a vector that nobody else has. Racket has a special kind of vector for this,
which looks like the old one and does something when it is touched. That needs help from the language. So here such a
type is refused at the border, and that is said *before* the program runs, as for any other mistake.

Some other types are refused there. The first is a procedure *from outside* that is said to work for every type:

```scheme
(typed (export pair-up)
  (: pair-up (-> (All (A) (-> A A)) (Pairof Integer String)))
  (define (pair-up f) (cons (f 1) (f "a"))))
```
```text
in (export pair-up)
   (All (A) (-> A A)) cannot pass the border:
   nobody can see that a procedure works for every type
```

Is it `(lambda (x) x)`, or does it look at `x`? Its answers do not tell. (Racket puts everything that has the type `A`
into a closed box until it comes back.) The second is a choice between procedures, such as `(U (-> Integer Integer)
(-> String Integer))`. A procedure that comes in does not say which of them it is. The same goes for a procedure with
several types, if a call can fit two of them and it makes a difference which one is meant. And for some things
standard Scheme has no test that a guard could use: a parameter object, what a promise will give, any record at all,
an environment, and a type of which only the name is known.

And there are things that a guard does not notice. A vector of numbers is looked at when it crosses, and only then. If
the outside keeps it and later writes a string into it, nobody sees that. The outside can even have it written by
typed code: it gives the vector to one exported procedure that wants numbers, and then to another one that fills
vectors of anything. The same goes for a record with a field that can be changed. Somebody exports a stack for any
type of elements, with `(: push! (All (A) (-> (Stack A) A Void)))`, and the outside pushes a string on a stack of
numbers. The next procedure that wants a `(Stack Integer)` looks at it and finds the string. But if typed code has
kept this stack, it does not look again.

A guard goes by the type that stands in the type line. If a procedure returns `Any`, the guard sees whether that is a
procedure, and then lets nobody call it, since nobody knows what it takes. (That is a nuisance if the outside gets
back what it has put in itself. Then the type line can say so: `(All (A) (-> A A))` looks at nothing.) But if the
`Any` is a list or a vector, or what a promise will give, the guard does not look for procedures in it. Nor does it do
so in a record of which the line does not say what is in it, such as a plain `Box`. And what is thrown with `raise`
goes past it. The guard calls a procedure from outside with as many arguments as the type says, and whether that one
takes so many, it cannot ask. Then an error can come out of checked code, although the outside is to blame. These are
gaps in the promise of the [next chapter](#17-how-a-checker-goes-wrong).

Not everything that Scheme programmers do fits such a line. `(memv x '(2 3))` is often used as a test, and it gives a
list and no `#t`. So for tests that come from outside, write `(-> A Any)` and not `(-> A Boolean)`. And if such a test
is about a type variable, as in `(-> A Boolean : B)`, then its yes can be taken as it is: what a `B` is, only the
outside knows. But its no would say that this value is *not* one, and nobody can see that. So write `(-> A Boolean : B
/ Nothing)`: the no says nothing. Nor may a test from outside say that something is a `(Vectorof Integer)`. That can
be right now and wrong a moment later, when somebody has written into the vector. And it may not say `(Vectorof Any)`,
since who has one of those can write anything into it, and perhaps it is a `(Vectorof Integer)` of somebody else. What
`vector?` can say is `Vector`: one can read from it, and not write.

A procedure that crosses the border gets a wrapper, a new one each time. So it is another object afterwards. If
`add-hook!` and `remove-hook!` are both exported and compare with `eq?`, the second never finds what the first has
kept. Let the first return a key, and the second take that. For the same reason a type at the border cannot ask a test
of your own whether two procedures are the same, as in `(h : (-> Integer Integer) where (same? g h))`. The guard would
ask it about one object, and typed code would see another. And if a type contains itself, like the trees of [chapter
2](#2-a-type-is-a-set-of-values), its guard walks through the whole value. If that one has a ring in it, the guard
never comes back. (If the same part stands in it at many places, the guard looks at it as many times.)

### How others do it

| | what happens at the border | what it costs |
|---|---|---|
| TypeScript, Python with `mypy` | nothing: in TypeScript the types are [gone when the program runs](https://www.typescriptlang.org/docs/handbook/2/basic-types.html#erased-types), and Python [does not look at them](https://docs.python.org/3/library/typing.html) | nothing |
| Typed Racket | a wrapper made from the type, as above, and also for vectors and objects | little, or very much |
| "shallow" Typed Racket | typed code tests only the outermost layer: a list, but not of what; and it does so again and again | a little everywhere |

The wrappers come from a paper of 2002 by [Findler and
Felleisen](https://www2.ccs.neu.edu/racket/pubs/icfp2002-ff.pdf). That only the untyped side can be blamed was shown
in 2006 by [Tobin-Hochstadt and Felleisen](https://www2.ccs.neu.edu/racket/pubs/dls06-tf.pdf) for programs with typed
and untyped modules, and in 2009 by [Wadler and
Findler](https://homepages.inf.ed.ac.uk/wadler/papers/blame/blame-tr.pdf) for any mixture. How much is "very much"? In
2022 a set of 21 programs was measured in many mixtures of typed and untyped parts. In the worst mixture of the worst
program, the wrappers made it [15,000 times slower](https://par.nsf.gov/servlets/purl/10331159), and the shallow tests
at most about thirty times.

What follows for you? Put the border where few calls cross it. Check whole libraries, not single procedures out of the
middle of a loop. And do not use `export` at all where both sides are checked: there is no border there.

**Try it.**

1. Export the identity: `(: same (All (A) (-> A A)))`. What does its guard have to look at? Then let the outside give
   a wrong `f` to `(: twice (-> (-> Integer Integer) (-> Integer Integer)))`, and to the procedure that comes out a
   wrong argument. Who is named in the messages?
2. `(: first (-> (l : (Listof Integer) where (pair? l)) Integer))` is exported. A loop outside calls it for a list of
   1,000 numbers, then for the cdr of this list, and so on to the end. How many numbers does the guard look at? What
   would you export instead?
3. Why does the guard for `(-> Integer Integer)` not call the procedure once with 0, to see at once whether an integer
   comes out? Find two reasons.

## 17. How a checker goes wrong

A checker is a program, and programs have mistakes. There are two kinds of them.

It can *refuse a program that is right*. Everybody notices that, and it is a nuisance. No checker is free of it, as
you saw in the second exercise of chapter 3.

Or it can *accept a program that goes wrong*. Nobody notices that. The program runs, and one day it fails in a place
about which the checker had said that it cannot. This chapter is about the second kind, because it takes away the one
thing that a checker is for.

### One wrong line

Take the checker of forty lines again, and teach it a new test. `short?` says yes to strings with less than five
characters. The table of tests has a line for each test, with the kinds that it says yes to. So:

```scheme
(load "./examples/typed/forty-lines.scm")
(define (short? x) (and (string? x) (< (string-length x) 5)))
(set! tests (cons '(short? string) tests))
(define (check e) (write (type-of e (list (cons 'x everything)))) (newline))
(check '(if (short? x) (string-length x) 0))
(check '(if (short? x) 0 (if (string? x) (+ x 1) 0)))
```
```text
(integer)
(integer)
```

The first answer is right. The second is not: if `x` is `"a long string"`, then `short?` says no, `string?` says yes,
and the program adds 1 to a string. Why did the checker not see that? Ask it what `x` is at that place:

```scheme
(check '(if (short? x) 0 (if (string? x) x 0)))
(check '(if (short? x) 0 (if (string? x) (string-length (symbol->string x)) 0)))
```
```text
(integer)
(integer)
```

For `x` it has nothing: the empty set. It learned from the no of `short?` that `x` is not a string, and from the yes
of `string?` that it is one. Then no value is left, so nobody will ever get there, and in a place where nobody gets,
everything is all right. **A mistake does not stay where it was made. Behind it, everything is accepted.** Those who
have read the course about proofs know this from there: [from something false, everything
follows](PROOF_LIBRARY.md#9-how-a-kernel-goes-wrong).

The line in the table was not a lie. Everything that `short?` says yes to *is* a string. But `string?` says yes to
*every* string, and `short?` does not, and the checker needs that to learn from a no. That is why a type in [chapter
4](#4-what-a-test-tells) has two parts for that, what a yes says and what a no says.

### A flaw that was sixteen years old

Does this happen to people who know what they are doing? In 2010 a paper explained how a checker for Scheme can learn
from tests, [with a proof](https://www2.ccs.neu.edu/racket/pubs/icfp10-thf.pdf) that it is right. Typed Racket has
worked in this way since then, and so does the checker of this course. In September 2026 one of its authors and two
others published [a new proof](https://arxiv.org/abs/2609.16299), this time checked by a machine, because the old one
was wrong. So were some of the definitions, and Typed Racket has the most important of these mistakes too. It accepts
this program (tried on 28 December 2026, with the version of that day), and then adds 1 to a text:

```scheme -
(((lambda ([x : Any])
    (lambda ([sure? : (Any -> Boolean : #:+ (Number @ x))])
      (if (sure? x) (add1 x) 0)))
  (ann "text" Any))
 (lambda ([y : Any]) #t))
```

The outer procedure takes something, `x`, and returns a procedure. That one wants a test which says yes only if *`x`*
is a number: `(Number @ x)`. So the inner type mentions `x`. Now somebody calls the outer one with a text. There is no
`x` any more. What becomes of the type that mentioned it?

The old answer was: what one cannot say any more is left out. For a *result* this is right. If I promise less than I
could, nobody is hurt. But here the condition is about an *argument*, and there, leaving it out means to ask for less
than one needs. Then any test will do, and `(lambda ([y : Any]) #t)` is accepted. It is the direction that turns
round, once more, from [chapter 5](#5-procedures).

In this library a yes can only speak of what the test was given, so one cannot write this program. But a condition
about numbers takes the same step. Here the inner type mentions `v`, and then a new vector comes, which has no name:

```scheme
(typed
  (: later (-> (v : Vector) (-> (i : Natural where (< i (vector-length v))) Any)))
  (define (later v)
    (lambda (i) (vector-ref v i)))
  ((later (vector 1 2)) 5))
```
```text
in ((later (vector 1 2)) 5)
   I cannot see that (< 5 (vector-length (vector 1 2)))
   it is not so if (= (vector-length (vector 1 2)) 2)
```

Our checker puts what is known of the argument in the place of `v`. It leaves a condition out only where the type then
promises less.

So a proof on paper did not find it, and neither did sixteen years of use. That does not make either worthless. It
shows what to expect from a checker that has had neither, such as this one.

### Some that were in this one

This checker has been written twice: first to try everything out, together with this course, and then once more, in
stages, for Patina. In the first version, well over a hundred mistakes of the second kind were found. For most of them
there was a program that it accepted and that failed. Each was a place where [the one sentence of chapter
3](#when-is-a-clause-right) did not hold: a value was not in the set that the checker had for it. And they have fewer
causes than one would think.

**A name is taken for a thing.** This was the most frequent one. A program could define `:` itself, and the lines that
looked like types to the checker were calls for the program. There was one table of names for the whole program, so a
type could be found for a name that meant something else ([chapter 16](#16-typed-code-meets-other-code)). A lemma said
something about a `limit`, and the theorem behind it spoke of another `limit`. And what a macro use stands for was
worked out once, and then taken for every place, though at one of them `else` was the name of a variable. A later
piece of code could give `car` another value, and what had been checked before relied on the old one.

The cure for this was to look at the *value* that a name has at this place. That was better, and it had the same
disease from the other side: **a thing is taken for a name.** After `(define a b)` two variables have one value, so
the checker took them for one. But `a` was assigned later, and `b` was not. And a macro can look for a certain word,
as `cond` looks for `else`. The checker took every variable with the same value for that word.

The second version had the disease once more: **a list is taken for a place.** It knew a place in a program by the
list that stands there. A program that has been read from a file has a list of its own at each place. But a program
can also be built by another one, with the same list at two places. At one of them a procedure was only put into a
list, and at the other it was called, too early. The checker took the one place for the other, and said yes. Now it
copies a program before it looks at it.

**A word means more in the checker than in the program.** From a no of `eq?` it followed that two whole numbers are
different. But `eq?` asks whether something is the same *object*, and a large number can be there twice: if `n` is
large, `(eq? (* n n) (* n n))` is `#f`. In a type, `(< (* 2 x) 5)` was taken to mean that `(* 2 x)` is at most 4. That
is right if `x` is a whole number, and `x` was a `Real`. And `Any` was the type of everything that an expression can
give, also of `(values 1 2)`. But that is not a value, it is two.

**A question answers itself.** A question about a type that contains itself can come back while it is being answered,
and then the answer is yes ([chapter 2](#2-a-type-is-a-set-of-values)). But it was compared too loosely: a question
about *the first element* of a list, about which a test had said something, came back as a question about *the next
one*, about which nothing was known. And a type could speak of itself in its own condition. Is 1 in
`(define-type T (x : Integer where (not (: x T))))`? It is, exactly if it is not. With such a type everything can be
shown. Later there was the opposite. For a list whose length stands in its type, a question about `n` elements led to
one about `n - 1`, and that to one about `n - 2`. No question ever came back, and the checker did not either.

**Something is known too early.** Every procedure of a program was taken as there from the start. But if `(define n
(size))` stands above the definition of `size`, there is nothing to call yet. It was the same with records and with
macros. And `let-values` was treated as `let*-values`: in the second binding, `a` was already the new one. In the
second version the same mistake came with the procedures that have no type line. If one of them was called too early,
that was noticed. But it could also be handed on too early, as in `(define x (h g))` above the definition of `g`. Then
its name was looked up, its text was found, and nobody asked whether it was there yet.

**An answer is kept, and the question changes.** After `(define (call f) (f))` take `(call (lambda () (string-length
(call (lambda () 5)))))`. While the checker reads `call` for the outer procedure, it meets `call` again, for the inner
one. That looks as if `call` called itself, so it went in rounds, as a loop does. In the first round nobody knows yet
what `call` gives. For this moment the outer procedure was looked at, and the answer was "it never comes back", as it
waits for `call`. In the later rounds more was known about `call`. But the answer about the procedure was kept, and
nobody asked again. So the length of 5 was accepted. All tests had passed, and so had thousands of random programs,
because in none of them was a procedure given to a call inside of what was given to the same one. Now the procedure is
looked at again in each round. And `call` with another procedure counts as another call.

The same happened in the repair of something else. A procedure is looked at only once for what it does with anything.
If it is mentioned while that goes on, the answer is "it is a procedure", because its text is just being read. But it
could also be that the text was just being read for strings and integers only. Nobody had read it for anything else,
and the answer was the same.

**A guess is taken for knowledge.** What a type variable stands for is found by looking at the arguments ([chapter
6](#6-for-every-a)). Somebody writes `(both string-length vector-length)`, for a procedure that calls the two with the
same thing. The first argument says that an `A` has to be a string. The second says that it has to be a vector. The
checker kept what it had heard last, and `string-length` got a vector.

**Where nobody looks, nobody sees anything.** By its type line, `f` gets an `Integer`. Its body begins with `(if
(string? x) (set! limit 0) ...)`. Nothing gets into this branch, so the checker did not look at it, and that is how it
should be. But it learned of an assignment only by looking at one. So it took `limit` for a variable that nobody
assigns, and in the whole program it relied on the 5 that stands in its definition. And somewhere else there was a
`(trust f (-> Any Integer))`. That was true, since `f` gives a number for everything. It brought a string into that
branch, and `(quotient 10 limit)` divided by 0. Now all assignments are noted before anything else happens, wherever
they stand. And a `trust` around a procedure can say more about what it gives, but no longer that it takes more than
its type says. What it would do with that, nobody has seen. (If it can be one of two procedures, both have to take as
much. For a while it was enough if one of them did.)

The first version of this rule wanted more. It also looked for procedures inside of lists, of records, and of what
other procedures give. So it refused good programs, there were eight ways around it, and for one type it never came to
an end. A `trust` is there to be believed. To believe one half of it and not the other is hard work, and in the end
nobody can say what the rule is.

**A rule stands in two places, and in one of them something is missing.** `(max)` was refused, since `max` needs a
number. `(apply max l)` was accepted, also if `l` can be empty. A direct call was looked at by a rule of its own, and
`apply` went by the type in the table, which said less. And before the checker reads a loop, it has to know which
variables will be assigned further down. For that a small procedure ran ahead and looked for `set!`. What macros do
with names it knew less exactly than the checker itself. There was a program for which it never came back.

Little of this has to do with deep theory. It is what one expects in a program of more than eight thousand lines.

### A program for every rule

How does one find such mistakes before somebody else does? Programs that are accepted are poor tests. A checker that
accepts everything passes them all. Programs that have to be refused are better. The best are pairs of a rule and *a
program that is refused only because of this rule*.

[`scripts/typed/gallery.txt`](../scripts/typed/gallery.txt) has 184 of them. Each entry weakens the checker in one
place, in a way that looks reasonable. Then its program must be refused by the checker as it is, accepted by the
weakened one, and fail when it runs. These are some, and you know most of the reasons.

| entry | the weakened checker believes that ... | then this is accepted, and fails |
|---|---|---|
| `a-variable-that-is-assigned` | what a test said of a variable stays true, although it is assigned | the assignment comes after the test (chapter 4) |
| `vectors-can-be-shared` | a vector of integers is a vector of integers and strings | somebody writes a string into it (chapter 7) |
| `the-first-round` | a loop does in every round what it does in the first | a variable gets another type in the second round (chapter 8) |
| `the-first-guess` | what is guessed about a loop holds in every round, because it holds in the first | the index goes down below 0 (chapter 11) |
| `one-too-many` | the last index of a vector is its length | the index is one too large (chapter 9) |
| `a-test-that-never-ends` | the meaning of a test may be used, although the test may never end | it says yes exactly if it says no (chapter 12) |
| `not-a-number` | of two numbers, one is less than the other, or they are equal | one of them is `+nan.0`, which is neither |

If you write a checker, this is the best advice in this chapter: do not only test that a rule says no. Take the rule
away, and see that something breaks. A rule for which nothing breaks is either not needed, or you have not understood
it.

But who says that no rule has been forgotten? A small program does. It looks for all the places in the
checker where it can say no. There are 296. Then it compares them with
[a list](../scripts/typed/refusals.txt), where each has a line that says why it is needed: a test that notices if it
is gone, an entry of the gallery, two systems that do different things there, or a search that would take too long.
Whoever writes a new rule, or removes one, has to change this list too, or the tests of Patina fail.

### Every rule, asked about everything

A rule can be wrong for years if no program comes to the place where it matters. So one can also turn to the rules
themselves. A test of the library, [`sets.scm`](../crates/patina-tests/tests/scheme/typed/sets.scm), builds a small
world of 60 values: some numbers, symbols, strings, lists, vectors, records and procedures. In a world of this size
one can look at everything. Is the type `(Listof Integer)` in `(U Null (Pairof Real Any))`, as the library says? Then
each of the 60 values that is in the first must be in the second. The test asks that about every pair of 60 types, and
also what is in both, and what is left of one without the other.

[`small-world.scm`](../scripts/typed/small-world.scm) asks the whole checker, about a world of 71 values, and `+nan.0`
is among them. It makes small programs with a die. In each a type line claims something: what is so after a test, what
follows from two comparisons, what a procedure gives. If the checker accepts the program, then the claim has to be
true for each value of the world. That are some two hundred programs a second. The arithmetic gets systems of facts
that are made up in the same way, and where it says that they cannot all be true, no small numbers may be found for
which they are. And 278 standard procedures are really called with what their types allow, more than forty thousand
times. They have to give what their types promise. (The others end the program, or need files.)

In the first version the mistakes with `eq?` and with `(* 2 x)` came to light in this way, and also that
`error-object-message` does not accept everything, as the table of types had said.

It found one more when this chapter had long been written. `file-error?` was to get a better type: a yes means that
the argument is an `Error`, and a no means nothing. That is `(-> Any Boolean : Error / Nothing)`. The author wrote
`/ Any`. Now a no says that the argument is not in `Any`. So after a no there is no value left, and behind it
everything is accepted. It is the mistake with `short?` from the beginning of this chapter, made by the one who had
put it there as a warning. The program that was written by hand to test the new line had nothing to say. The small
world said it 68 times.

And is the small world itself a good test? Somebody else put five mistakes into the table of types, to find that out,
and it noticed one of them. It had chosen its arguments with a die, eight times for each procedure, and the die had
never come to the place where the line was wrong: an index that is as large as the list, a string that is no number, a
negative number to divide, or one of the numbers from 55296 to 57343, which belong to no character. So now each line
of the table is also asked with all the values at such edges, each one together with all others.

The test of the second version was written with that in mind. When this chapter was read once more, five such mistakes
were put in again, and it noticed four. It had tried the numbers that belong to no character where a type says
`Integer`, but not where it says `Natural`, and `integer->char` takes a `Natural`. It has them there now. **Tests are
programs too. If you want to know what yours are worth, put mistakes in.**

Such a test cannot show that a rule is right, since the world is larger than 60 values. But most wrong rules are wrong
in a small world already.

But it finds only what has a place in it. When the types were written for the second time, each pair of the sixty
types was held against the small world from the first day. One line of the code looked after a procedure for every `A`
with another procedure for every `A` inside it: if the outer one is used for integers, the inner `A` has to stay what
it is. Another program then took out one part of the code after the other, and ran the tests each time. They did not
miss this line. So the author took it for needless and left it out. An hour later a reader had a question to which the
answer was now a wrong yes. No type of the small world had the one inside the other. **If a rule can go and nothing
breaks, look for the missing test first.**

The next mistake was in what the code remembers. It keeps the answers that it has given, so that it need not find them
again ([chapter 2](#2-a-type-is-a-set-of-values)). In one place it also kept a yes that rested on a guess about a type
variable ([chapter 6](#6-for-every-a)), and still believed it when the guess had long been given up. More than two
hundred thousand questions, made up with a die, had not shown this. Then a reader went through the code and asked what
would have to come together here so that it goes wrong: a type that contains itself, inside it a procedure for every
`A` where the guess is wrong, and the same question twice. Now the die made up nothing but questions of this kind, and
about one answer in twenty-five was a wrong yes. **A machine can ask more than you, and you know better where to
ask.**

### Programs that nobody wrote

Authors test for the mistakes that they can think of. So there is also a program that makes programs. It takes one of
the programs of the tests, a good one or one that has to be refused, and changes it in one to three places, chosen by
a die: `<` becomes `<=`, two arguments change places, a part is left out or put somewhere else, a variable is assigned
that was not. Most of what comes out is nonsense, and the checker refuses it. What it accepts is run. Each procedure
gets arguments that fit its type line, made up at random, and what it returns has to be what the type line promises.

In the last run 232,000 programs were checked. 25,600 of them were accepted, and none of these failed in a way that
the checker had excluded. What does that say? As much as the net is worth, and what it is worth, the weakened checkers
of the gallery can tell. That comes [further down](#and-all-of-it-a-second-time).

### Somebody who wants to break it

Whoever has written a checker wants it to be right. That is a bad state of mind for testing it. So when the first
version was ready, three others got it, and this course, with one task: find a program that is accepted, and then does
what the checker had excluded. (They were language models, which can write programs and run them.) In half a day they
tried half a million programs, most of them made by generators, and a few thousand written by hand. Their lists had
about 150 entries, many of them the same mistake seen from different sides. Much of the list above is theirs.

When all of that was repaired, three others came, who knew nothing of the first ones, and had an hour each. They tried
81,000 programs. 22,000 of these were accepted, and they found fifteen new holes. Half of them had to do with a name
that means something else later: a macro defines it again, or an import gives it to a second thing. The others were of
a kind of their own each, such as a guess about a type variable at which nobody had looked again in the end. The one
who had asked only about numbers, conditions and loops found none. Fourteen of the fifteen are closed, and the last
one stands in the table below. So the second round found less than the first, and it did find something. Nobody should
expect that a third one would find nothing.

There were more of them later, whenever the checker had grown. The sixth one was at the end of 2026
([#1314](https://github.com/avalonalex/patina/issues/1314)). Three readers had an afternoon, each for one part. The one
who asked about the tests of a program, with 41,000 programs from a generator, found no way past the checker there, but
a mistake in Patina's own `expt`, and a hint that nobody had time to wait for. The other two looked at where one form
meets another one, or the world outside, and found eight ways in. A variable was taken for another one of the same
name, a form was checked a second time and forgot what the first time had relied on, and a continuation came back into
a form that was still running. All of them needed three or four things at once that each work well alone. They are
closed, and this is again a reason to expect more, and not less.

So there was a seventh one on the same day. One reader got nothing but the repairs of the sixth, one the places where
forms meet once more, and one the rules inside of a single form. The first two found ten ways in, and half of them
were in the repairs, which were a few hours old. The third one found none, with about 170,000 programs and questions
from generators, as in the round before. Here is one of the ten. If a form is running, and what it calls keeps a
continuation, then somebody can come back into it, and it was checked without knowing that. So it was refused at its
end, after it had run. That looked right, and it had a test. But a form that ends with a macro that defines something
has no end that the checker can see. And while it was still running, it could already give away what it had defined.
Now the other one is refused, the one that keeps the continuation, and before it runs. The question about the end is
gone. When all ten were closed, the author looked for ways around these repairs too, and found two in an hour. **A
repair is new code. So it is the first thing to attack.**

An eighth one, in the night after that, had the same three parts. The one with the repairs of the seventh found six ways
in, one of them only in Gauche and one only in chibi, and a typed form that got slower with each run. The one with the
places where forms meet found one, and it was a single word. `(trust g (-> Any Integer))` says what `g` is, and that was
even true. But the checker took the word for it, and did not note that this form *needs* `g`. So somebody could define
`g` again. The third one, with the rules inside of one form, found no way in, for the third time, with 24,000 programs
from generators. But there was a small right program for which the checker never came to an end. And looking for ways
around these repairs brought one more, again only in Gauche.

Here is one of the six. Nothing in it is false or unchecked. A typed form keeps a continuation, and then defines a
test `ok?`. A second form defines a better `ok?`, and that is allowed, since by its type it is as good as the first. A
third form reads what this new test does, and relies on it. Then somebody calls the continuation, and it brings the
*first* `ok?` back. When the second form was checked, the checker had asked whether the old one would still do. The
question was right, but it came too early: nobody knew yet what the third form would want. **If an answer depends on
what comes later, ask again later.**

What they did can be learned.

* **Ask for the other half.** If there is a rule for `if`, where is the one for `cond`, for `guard`, for a macro that
  turns into an `if`? If a test of a record teaches something, what does it teach when the record has a type as
  parameter?
* **Look at values, not at failures.** A program in which the checker has a wrong type often runs to its end all the
  same. So they had the checker write down the type of every part, ran the program, and looked whether each value was
  in its type.
* **Ask for what is false.** Take some facts, such as `(<= 0 i)` and `(< i n)`, and numbers for which they are true.
  Then ask the checker whether it can derive this or that which is *not* true for these numbers. It has to say no each
  time. They asked three hundred thousand times, and that part of the checker passed.
* **Change the type lines, not the program.** People make their mistakes there too, and a checker that looks at both
  sides has to notice each.

### And then the machine once more

Both rounds were over, and all that they had found was repaired. More than a thousand test programs were accepted or
refused as they should be. Only some numbers for this chapter were missing. So the program that makes programs ran
once more, as a formality. After a few minutes it had found a hole. When that one was closed it found another one, and
then a third. This is the first:

```scheme
(typed
  (: f (-> Integer))
  (define (f)
    (define w (car 5))
    w)
  (f))
```
```text
f: in (car 5)
   5 has to be (Pairof Any Any)
f: in (define (f) (define w (car 5)) w)
   w is Any and has to be Integer
```

One can hardly write a simpler mistake, and at midnight the checker accepted this program. It had seen the mistake and
made a note that `w` is broken, so that it would not complain again wherever `w` is used. But the use of `w` ended the
look at `f`, and then only what had ended it counted. That was the note, and a note without words was not shown to
anybody.

Inside of a procedure there are no such notes any more. The checker knows nothing of `w` then, and so it complains
twice. That is not as nice to read, but it cannot get lost.

The second one gives a standard procedure to somebody who wants another one, and the third one gives a new vector a
second name:

```scheme
(typed
  (: f (-> (-> Integer String) Integer))
  (define (f g) (string-length (g 1)))
  (f -))
```
```text
in (f -)
   - is (case-> (-> Integer Integer * Integer) (-> Rational Rational * Rational) (-> Float Real * Float) (-> Integer Float Real * Float) (-> Real Real * Real) (-> Number Number * Number)) and has to be (-> Integer String)
```

```scheme
(typed
  (let ((v (vector 1 2 3)))
    (let ((w v))
      (vector-set! w 0 "a"))
    (even? (vector-ref v 0))))
```
```text
in (even? (vector-ref v 0))
   (vector-ref v 0) can be String and has to be Integer
   each reading can give another value: give this one a name with let, and test that
```

`-` has a rule of its own, and what this rule gave was compared with nothing. And in the vector there was a string
now, and the checker knew it. But only the inner `let` was looked at once more, and not the line that reads from `v`.

The third hole was as old as the rule for new vectors. All the attackers had walked past it. The second one was three
hours old, and the first one two. **They had been made by repairs.** The first one came in with a change that was to
bring *one* complaint for one mistake, where there had been two. A repair is a change like any other. It comes late,
it is made for one program, and when that one works everybody is content. And the tests had nothing to say about any
of the three, since each of them had been written for a mistake that somebody had thought of.

What was done about it, besides three repairs?

* There is a program now that takes the good programs of the tests and puts a mistake into them, such as `(car 5)`,
  before an expression. Each of them has to be refused, or to give the same value as before, because nobody ever gets
  to that place. Of the 630 for a single file of tests, the checker of that evening accepted 46.
* The small world gives each standard procedure a type that the die has chosen, too, and calls it under that type.
  With the checker of that evening this went wrong 131 times.
* All of this does not run once, at the end. It runs again after each repair. That is boring, it takes an hour, and it
  belongs to the work.

### And all of it a second time

The second version was written afterwards, with this chapter at hand. Each of its stages was attacked when it was
ready. Then came one more stage, which was to add nothing at all, and only to break what was there. In five rounds,
seventeen attackers who had not written it looked for programs that are accepted and fail. After each round came the
repairs, and in the next one somebody looked at the repairs. They found about thirty ways in, and the fifth round
still found five. Here are five of the holes. All of them look different, and all of them are old acquaintances.

```scheme
(typed (export l same?)
  (: same? (-> Any Any Boolean))
  (define (same? a b) (eqv? a b))
  (: l (p : (Pairof Any Any) where (same? (car p) (cdr p))))
  (define l
    (let ((p (cons car car)))
      (if (same? (car p) (cdr p)) p (raise 'never)))))
```
```text
l: in (: l (p : (Pairof Any Any) where (same? (car p) (cdr p))))
   same? asks whether two things are the same, with (eqv? a b) - and what has a procedure in it is another thing behind a guard
   so where something is exported, or used that was, a type can only ask for it if no procedure fits its type line, and Any fits all
```

Both parts of `l` are the same thing here, and the type says so. That is right, and once it was accepted. Then another
form can rely on it:

```scheme -
(typed (use l same?)
  (if (same? (car l) (cdr l)) (write 'yes) (car '())))
```

This is right too, one would think. But between the two there is a guard. It puts a new procedure around each one that
goes through ([chapter 16](#16-typed-code-meets-other-code)), and so `car` and `car` went in as one thing and came out
as two. **A thing is taken for a thing**, one could say, after the name that was taken for a thing and the thing that
was taken for a name. The repair was too narrow. It asked whether there are guards in *this* program, and the next
attackers let a macro bring the test over from another one.

```scheme
(import (scheme read))
(typed
  (: turns? (-> Any Boolean))
  (define (turns? x) (if (pair? x) (not (turns? (cdr x))) #t))
  (: f (-> (x : (Pairof Any Any)) (y : Any where (if (turns? y) (not (turns? x)) (turns? x))) Any))
  (define (f x y) (if (eqv? y x) (car '()) 1))
  (define x (read (open-input-string "#0=(a . #0#)")))
  (if (pair? x) (f x (cdr x)) 2))
```
```text
in (f x (cdr x))
   I cannot see that (or (not (turns? (cdr x))) (not (turns? x)))
```

`turns?` says yes to a list with two elements, no to one with three, and so on. The checker may read what its answer
means, because it always ends: it calls itself with the `cdr`, and that is smaller. But the list that `read` makes
here is its own `cdr`. For this list `turns?` never ends. If it did, it would have to say yes exactly if it says no,
and from that everything follows, also that nobody ever comes to `(car '())`. Nothing hangs when the program runs,
since the question stands only in a type. Now a `cdr` counts as smaller only if the type of the list says that there
is an end. `(Listof Any)` does, and `Any` does not. The mistake is not in a line. It is in the word *smaller*.

Nobody writes such a program. But this one is quite ordinary:

```scheme
(typed
  (: all-but-last (-> (l : (Listof Integer) where (pair? l)) Integer))
  (define (all-but-last l)
    (let loop ((m l) (sum 0))
      (if (null? m)
          (symbol->string sum)
          (loop (cdr m) (if (= (length (cdr m)) 0) sum (+ sum (car m)))))))
  (all-but-last '(1 2 3)))
```
```text
all-but-last: in (symbol->string sum)
   sum is Integer and has to be Symbol
```

It adds up all numbers but the last, and then its author wanted `number->string`, or nothing. The checker did not look
at this line, because it believed that nobody ever comes there. In a loop, each comparison of the text becomes a
statement that may be true in every round, and what a round breaks is crossed out ([chapter
11](#how-the-checker-finds-it)). So a wrong statement does no harm. One of them was that `(length (cdr m))` is at
least 0. It is true in the first round, where `m` is a pair. In the last one `m` is `()`, and there is no `(cdr m)`.
Is the statement broken then? Nobody could show that it was, so it stayed. But who knows something about `(cdr m)`
knows that there is one, so `m` is a pair, in every round, and `(null? m)` is never true. **Nothing wrong can be said
of what does not exist.** Eight stages had gone by when somebody saw this.

```scheme
(typed
  (let-values (((a b) (let loop ((i 0) (it (values 1 (lambda (x) x))))
                        (if (< i 2) (loop (+ i 1) 5) it))))
    (b a)))
```
```text
in (let loop ((i 0) (it (values 1 (lambda (x) x)))) (if (< i 2) ...))
   (values 1 (lambda (x) x)) is (Values 1 (-> Any Any : (U '() (Pairof Any Any) Number #t Char String Symbol Vector Bytevector Procedure Record Eof Void Port Error Other) / Nothing)) and has to be one value
```

An argument is one value and not two, and for that there was a rule. But a `lambda` that is an argument is looked at
later, when it is known what is wanted of it. This rule stood in one of the two places. No person found this one. The
random programs did, when four attackers had just been at work.

```scheme
(import (scheme lazy))
(typed
  (: f (-> Boolean Any))
  (define (f c)
    (let ((x (force (make-promise (if c (lambda () 1) (make-promise 5))))))
      (if (or (procedure? x) (promise? x)) 1 (car '()))))
  (f #f))
```
```text
f: in (car '())
   '() has to be (Pairof Any Any)
```

`make-promise` gives a promise back as it is, and makes one of anything else. So its rule asked: is there anything
among the kinds of this argument that can be a promise? There was not, as there were no kinds at all. The argument has
a `lambda` in it, and so it was to be looked at later. A list without elements passes every test of the form "each of
these is ...". **I know of none is not the same as there is none.** So `x` was a procedure or a promise, always, and 5
was forgotten.

How good is the net? The weakened checkers can say it again. At first each of them got changed programs of its own for
one minute, and 24 of 100 were caught. Nearly all that minute went into programs that every checker refuses. So now
the *strong* checker looks at the programs, for a longer time, and whatever it refuses is run without it. If that
fails, the refusal was needed, and the program is kept: a few for each complaint. Then each weakened checker is asked
about the kept ones only. A single one that it accepts is enough.

From 70,000 kept programs, 55 of 111 weakened checkers were caught, a little less than half. Where the mistake fits
into one typed form, it was 51 of 69. Where it takes two forms, some files, or code from outside, it was 4 of 42. So
the random programs were a good net inside of a form, and a poor one at its borders. Of the holes that the attackers
found, most were at the borders too.

Now some of the programs are made for the borders (`--borders`): a few typed forms that use what another one defines,
and code around them that nobody has checked. Did that help, or does this generator only know the entries of the
gallery? To see that, half of these entries were put aside while it was written, and only the other half was used to
make it better. By then the gallery had 159 entries, and in 62 of them several forms meet. The old programs caught 1 of
the 62. The new ones caught 12 of the 29 that had been used, and 8 of the 33 that had been put aside. The second number
is the honest one. Of those inside of one form they caught 45 of 89, one less than the old ones, and of the 8 with
several files none, since no random program has a second file. So it is 65 of 159, still less than half. At the borders
one still needs somebody who thinks.

And nobody had seen the plainest one, which was at a border as well. Take two procedures that say yes or no from
another form, and use both: `(if (small? n) (if (tiny? n) 1 (car '())) 0)`. The checker took them for one, as long as no
type asked for either: after the yes of `small?` it was sure of the yes of `tiny?`
([#1548](https://github.com/avalonalex/patina/issues/1548)). All programs that came near it, by hand or by machine, were
about conditions in types, and so there was one in each of them. **Also try what your new part has nothing to do with.**

And who tests the tests? A line that said "15 of 15 are caught" stood in the notes for this chapter for half a day. It
was wrong. The random programs had failed for each of the fifteen, and they failed for the strong checker too, because
the tool gave a procedure to somebody who wanted another one. Since then a run begins with the strong checker, and if
anything fails there, it says nothing about the others and stops. The next tool was wrong in the other direction. It
read the kept programs with one pair of parentheses too many, so each weakened checker saw a call of something that is
no procedure, and refused. Hardly anything was caught, and that looked like bad luck. Now each of them first gets the
program of its own entry in the gallery, on the same way as all the others. If it does not accept that one, then it is
the tool that has to be repaired.

And one hole was found by a program that had been lying in a drawer. Before the first version was thrown away, its
tests were put to the second one, more than a thousand programs. One that has to be refused came through:

```scheme
(typed
  (define-syntax k (syntax-rules () ((_) "s")))
  (define-syntax define-k
    (syntax-rules () ((_) (define-syntax k (syntax-rules () ((_) 5))))))
  (define-k)
  (string-length (k)))
```
```text
in (define-k)
   this stands for (define-syntax k (syntax-rules () ((_) 5)))
   outside there is a macro k too, and with both of them the systems do not agree: give this one another name
```

The two macros called `k` are different ones, because nobody has given the second name to `define-k`. The checker knew
that, and so does Gauche. But at the top of a program, Patina gave the new macro to everybody who said `k`, until this
[was repaired](https://github.com/avalonalex/patina/issues/1448). Chibi still does it, if there is a macro with that
name already. Five rounds of attackers had walked past this place. **Old tests are worth keeping, also those of a
program that is gone.**

The last one until now came up while a test for something else was written. A `` ` `` before a list makes a template:
what stands in it is data, and only after a comma comes code. The checker had taken some of the data for code, and
refused programs that were right. The repair needed a test, and a test needs the opposite too: code in a template that
has to be seen. One of these was a continuation in a *vector*, `` `#(,k) ``. The checker did not see it, nor an
assignment there. Several of its parts walk through a program to look for something, all of them through lists, and
nobody had thought of the one other thing in Scheme that can have code in it. The random programs had not found it
either, since none of them had a comma in a vector. Now they have. **When you repair a mistake, write the test for the
opposite one, too.**

### The other direction

All these tests ask whether something wrong is accepted. A checker that refuses everything passes them all. So there
has to be one that looks the other way. [The report on Scheme](https://small.r7rs.org/) explains its procedures with
small examples. [`report.scm`](../crates/patina-tests/tests/scheme/typed/report.scm) has 295 of that kind. Each of
them has to be accepted, or stand on a list, with the reason why not. There are 22 on the list. This is one of them:

```scheme
(typed
  (string-map (lambda (c) (integer->char (+ 1 (char->integer c)))) "HAL"))
```
```text
in (integer->char (+ 1 (char->integer c)))
   I cannot see that (<= (char->integer c) 1114110)
   it is not so if (= (char->integer c) 1114111)
```

In the report this turns `"HAL"` into `"IBM"`, by taking the next character for each. That is right for all characters
but a few, and the checker does not know which ones are in the text. When all these examples were tried for the first
time, 33 of them were refused, and about half of those for no good reason. Nobody had noticed. And when the second
version got them, it did not know how long the bytes in `#u8(1 2 3)` are, though it knew that of every other constant.
Whoever writes tests for a checker thinks of programs that are wrong.

### What has to be right

[`(patina proof)`](PROOF_LIBRARY.md) has a small kernel. Everything else in it may be wrong, because each
proof is checked in the end by the kernel. This is not so here. When this checker accepts a program, it has nothing to
show for it. It just says yes. So nearly all of its lines have to be right: the rules for each form of Scheme, the
table with the types of the standard procedures, the reader, and the macro expander.

In one place it is built like the other library, in the arithmetic. `solve` searches, and it is complicated. What it
finds is a list of numbers by which to multiply the facts, and `conclusion` multiplies, adds up, and looks whether
nonsense comes out ([chapter 10](#10-how-a-machine-does-sums)). If `solve` has a mistake, then something is not found,
but nothing wrong is accepted.

So "accepted" should be read as the word of a very patient reader who has never been proved right, and who has been
tested in all the ways above. For most programs this is a great deal more than they had before.

### The promise, exactly

If a program is accepted, then, as far as it consists of checked code, it does not

* call something that is no procedure, or call a procedure with a wrong number of arguments,
* give a procedure an argument that it does not accept: of a wrong kind, an index out of range, a zero to divide by,
* use a variable before it is defined.

It can still run for ever, run out of memory, find that a file or a library does not exist, find a text that `read`
cannot read, or stop because it says so itself, with `error`, `raise`, `assert` or `exit`. And it can be accepted and
be nonsense: the checker knows nothing about what you wanted, except what stands in the types.

The last line holds for variables, and also for procedures, record types and macros. In Scheme all of these are there
only from their definition on.

There are holes, and it is better to know them. [`gaps.scm`](../crates/patina-tests/tests/scheme/typed/gaps.scm) has a
program for most of them, which is accepted and fails:

| what | an example |
|---|---|
| Untyped code changes something that typed code relies on | below. Or it calls a typed procedure too early, before a definition that this one needs has run |
| Untyped code calls what no guard protects | what a plain `(typed ...)` defines can be called from outside with anything. So can the maker of its records: `(make-span 10 3)` gives a span that typed code could not make ([chapter 9](#two-fields-that-belong-together)), and then the guard of an exported `width` only asks `span?`. If the maker is exported too, its arguments are looked at |
| Untyped code gives one vector to typed code twice, as two things, or a record that can be changed | one exported procedure keeps a vector of integers for later, and another one, with the type `(-> (Vectorof Any) Void)`, fills any vector with `'()`. Typed code cannot give the same vector to both ([chapter 7](#7-things-that-change)). The outside can, and no guard finds anything wrong |
| A procedure gets out where no guard looks | it is thrown with `raise`, lies in a list that goes out as `Any`, or is given to a procedure from outside that `believe` names, or to `eval`. Then the outside can call it with anything. And with how many arguments a procedure from outside may be called, no guard can see |
| `trust` and `believe` are believed | chapter 16; the file checker counts them in its summary. A `believe` in a file of types, or in another form, can let a procedure take more than its type line says, and nobody has looked at what it does with that. A `trust` around the procedure itself cannot do that. But it can if the procedure is in a list or a record, say, or if nothing is known of what the value takes: because it is an `Any` or a `Procedure`. In the same way it can call a vector of integers a `(Vectorof Any)`, or a parameter, and then somebody puts a text into it. And it can say that `f` calls the procedure that it gets only with integers. Then `f` may get one that takes nothing else, and if `f` keeps it in a variable, somebody can call it later with a text. With `(believe set-car! ...)`, typed code can change a list, and then what a test has said of it is no longer true. And if such a type has a constant in it, such as `"~a"`, the line also says that it never changes |
| A program changes a constant, such as a string that stands in it, or one that `symbol->string` has returned | standard Scheme does not allow it, and not every system notices |
| Untyped code gives a name another value | with `set!`, or by defining it again. What came through `use` keeps its type, and what was checked in a plain `(typed ...)` calls the new one. (A typed form that does this is refused, and what stands in a `(typed (export ...) ...)` cannot be reached from outside) |
| An import gives a variable the name of a constant | a library has a constant `limit` and a variable `now` that it assigns, and both are 0. A program leaves out the first and imports `now` as `limit`. Then `(use limit)` takes it for the constant. The same can happen if a macro defines a variable and somebody imports it under another name |
| A library that nobody has checked exports a name of standard Scheme, or of a checked library, too | a `car` of its own, say, and the program imports both. Standard Scheme does not allow such a program. The checker takes the one that it knows, and only says `nobody has checked (shadow)` |
| `eval` | nobody looks at what it runs |
| `believe` says something of a variable | the line also says that it never changes. If untyped code assigns it later, that is no longer so. The same goes for one that typed code assigns, if a library has it and it is imported under another name: the checker looks for the name that it has there |
| Untyped code keeps a continuation | and goes back to a definition of typed code, or to a typed form, that has finished. The variable gets another value then, and so do those that are defined after it. If checked code keeps the `k` itself, the checker knows it, and is careful with all that comes after ([chapter 19](#if-a-continuation-is-kept)). But it cannot see what a procedure from outside does, even one that `believe` names |
| A macro looks for a word | in `(syntax-rules (stop) ...)`, `stop` fits only what means the same as `stop` where the macro stands. If one thing was imported twice, as `stop` and under another name, then the other name fits too. The checker sees two names, and takes another rule than the one that is used |
| The types of standard procedures leave something open | `(exact +inf.0)`: a number that is not finite has no exact one. [Chapter 19](#what-the-types-of-standard-scheme-leave-open) has the list |
| Ports and bytes | `(read-char (open-output-string))`: the type is `Port`, and does not say in which direction it goes, or that it is still open. `(utf8->string (bytevector 255))`: these bytes are no text |
| A system has an answer of its own | `(log +nan.0)` is an error in Gauche, and a number elsewhere. The ones that are known stand below |
| A promise is a pair | in chibi, and `force` writes into it. So a program that looks into a promise as if it was a pair can find something else there after `force` |

The types say what standard Scheme says. Where one of the four systems does something else, the type is wrong there.
These places were found by running many thousand calls on all of them:

| where | what | what it does |
|---|---|---|
| Gauche | `(log +nan.0)` and `(log 2 +nan.0)`, and `acos` and `asin` of a complex number that has `+nan.0` or `+inf.0` in it | an error |
| Gauche | `(expt 2 (/ 1 (expt 10 9)))`, and fractions with a larger denominator | an error, such as "exponent too big" |
| Patina and Gauche | `(expt 2 (expt 2 32))`, and all larger exponents | an error: the result is too long. In Gauche it is one from 2³¹ on |
| chibi and Gauche | `(expt 0 (expt 2 62))`, `(expt 2 (expt 2 62))`, and all larger exponents | a flonum in chibi, even for 0, 1/2 and -1, where the type says `Integer` or `Rational`. In Gauche an error for all but 1 and -1; for 0 it is one from 2⁶¹ on. Patina is right about 0, 1 and -1 |
| Gauche | `(quotient (expt 2 70) 0)`, and the others that divide a large number by zero | 0 on Apple's processors. On Intel's it is stopped, and nobody can catch that. The other systems raise an error |
| Gauche | a `guard` without a clause that fits, after `(raise 5)`, inside of a handler that returns | the value of the handler becomes the value of the `guard`, and can be of any type. The other systems say that a handler has returned |
| Gauche | `(dynamic-wind (lambda () 1) (lambda () 2) (lambda () 3))` | a procedure and not 2. It is so if the last `lambda` only gives a constant, whatever the first one does, and what comes out can be of any type |
| Gauche | a continuation that was taken in a clause of a `guard`, and is called when the `guard` has finished | "attempt to return from a ghost continuation" |
| Gauche | code that is never reached | wrong numbers of arguments in it are a mistake, as in `(if #t 5 (cons 5))`, and `(let () (define a b) (define b a) a)` too. With `(let () (define x ((lambda (t) x) x)) x)` its compiler does not come to an end |
| Gauche | a `case-lambda` that is called where it is written, as in `((case-lambda ((a . r) a) (() 0)))` | an error, if a clause with a rest argument stands before one that takes fewer. With a name it is right |
| Gauche | more than twenty values, as in `(values 1 2 3 ... 21)` | an error, "values got too many args" |
| Gauche | a macro from outside writes a `typed` form. In it stands a `(define-syntax is (syntax-rules (a) ...))`, and also a `(define (g a) (is a))` | the `a` that `g` gets fits the literal `a`, and it should not. If the macro that writes this stands in the form, the checker sees it, and refuses |
| Gauche | a name was a macro in one `typed` form, and a later one defines it as a procedure | the later form still sees the macro. The other systems stop with an error of their own |
| chibi | `floor-remainder` of numbers near 2 to the power of 62 | can be negative: `(floor-remainder -4611686018427387904 536870911)`. `modulo` is right |
| chibi | `(let loop ((loop 1)) loop)` | the loop and not 1. The other systems take the variable |
| chibi | `(- 1/2 +i)`, `(atan +i)`, `(expt +i 0)`: a fraction minus a complex number, `atan` of one whose real part is an exact 0, and any complex number to the power of 0 | chibi itself crashes |
| chibi | a continuation goes back into a `string-map` that has finished | an error: "port is closed" |
| chibi | the procedure of a `vector-map` writes into the vector that is just being read | it still sees the old elements. In the other systems it sees the new ones |
| Gauche | the procedure of a `string-map` writes into the string that is just being read | here it is Gauche that still sees the old ones |
| Gauche | the word `unquote` or `unquote-splicing` alone, in a template inside of a template: `` `(1 `(,unquote-splicing)) `` | an error, "invalid unquote-splicing form in this context". The other systems take it for a symbol |
| chibi | the last procedure of a `dynamic-wind` calls a continuation from outside of it | "out of stack space" |

The first line of the first table looks like this:

```scheme
(define (spoil! l) (set-car! l "two"))
(typed
  (believe spoil! (-> (Listof Integer) Void))
  (: first+1 (-> (Listof Integer) Integer))
  (define (first+1 l)
    (if (pair? l)
        (begin (spoil! l) (+ 1 (car l)))
        0)))
(first+1 (list 1 2 3))
```
```text Patina
error: +: expected number, got non-numeric
```

The type of `spoil!` says nothing wrong. It takes a list and returns nothing. It only says nothing about what it does
to the list, and no type here can say that. Typed code cannot do it, because it has no `set-car!` ([chapter
7](#7-things-that-change)). In Racket this hole does not exist, since its ordinary pairs cannot be changed. (Only
procedures with *unsafe* in their names still do it.)

**Try it.**

1. In the forty lines, give `type-of` a clause for `(or a b)`, with `'(true false)` for what comes out, and add it to
   `learn` like this: if it says yes, learn from the yes of `a` and then from the yes of `b`. Which program is
   accepted and fails? What is right?
2. Take the entry `one-too-many` in the table above. Write its program before you look it up in
   [`gallery.txt`](../scripts/typed/gallery.txt).
3. Choose a rule in [`lib/patina/typed/rules.scm`](../lib/patina/typed/rules.scm), spoil it, and run the tests of the
   library with `cargo test --package patina-tests --test scheme_suite`. Does any of them notice? If not, you have
   found a test that is missing.

## 18. Decisions and their reasons

A design is what remains when one has said no to the other possibilities. These are the decisions that shape the
library, and what spoke against the alternatives. What is still open is in the [plan](../PRD/TYPED_PRD.md).

### A library, and Scheme stays as it is

The trick is small. A macro can use its text twice, once quoted and once as it stands:

```scheme -
(define-syntax typed
  (syntax-rules ()
    ((_ form ...) (begin (check-or-stop '(form ...)) form ...))))
(define-syntax : (syntax-rules () ((_ name type) (begin))))
```

The first copy is data, and the checker reads it. The second is the program. A type line is itself a macro, and it
stands for nothing. (The real `typed` also tells the checker what the names in the text mean, [chapter
16](#16-typed-code-meets-other-code).) So the evaluator, the expander and the compiler never hear of types, and this
runs wherever `syntax-rules` runs.

The older plans for Patina said that types would have to wait for `syntax-case`, a stronger kind of macro. They do
not. What such macros would bring is the position of each form in the file, and a view into the macros of other
libraries. The checker for files has both already, because it reads the files itself. `(typed ...)` has neither, and
that is the price of this door ([chapter 19](#19-the-library-from-outside)).

### A typed form says what it takes from others

`(use name ...)` could be left out if the checker looked at every name by itself. Then the macro would have to ask for
the value of each word in the text, and for a word that is a macro this is an error, before anything has been checked.
It could also go by the names alone, and [chapter 16](#16-typed-code-meets-other-code) tells what comes of that. And
there is something to be said for the line: it tells a reader on which types of others this code relies.

### Types for Scheme as it is written

The famous way to do without type lines is that of ML and Haskell. There the types of all variables are found by
solving equations, and most programs need no annotations. But this rests on a rule: *an expression has one type*. A
list that holds a symbol and a number, a variable that is `#f` or a string, `(if (pair? x) ...)`: none of this exists
there. One would have to write another language with parentheses, and
[Coalton](https://coalton-lang.github.io/20211010-introducing-coalton/) is exactly that, for Common Lisp. It is good,
and it is used for real work. But the programs that exist already, in Scheme or in Common Lisp, are not written in it.

Here the wish was to check Scheme. So there are unions, and tests that teach. The price is that types cannot be found
by equations, and that the checker needs a type line now and then.

### A type line is a border, and there is no type line inside

Every system has to say where annotations are needed. Typed Racket [wants
them](https://docs.racket-lang.org/ts-guide/more.html) at the definitions of procedures, and often at `lambda` as
well. Here: where others call it, and for records and assigned variables of the whole program. Inside, procedures
without a type line are read at each call, and loops are guessed.

That was not the first idea. It came from looking at real files. A library of 300 lines has a handful of procedures
that it exports, and dozens of small ones that nobody outside knows. Their types are often hard to say and would help
nobody. *What it costs:* a procedure that is called a hundred times is read a hundred times. One that nobody has
called in the end is read too, for arguments of which nothing is known. So no mistake in it is left out, and now and
then it needs a type line although it is right.

### Numbers belong to it

In most languages with types, an index out of range is something for the running program. That is a pity. Once `car`
of something that is no pair is excluded, `vector-ref` is where an accepted program would still fail. And the
difficulty is not large. Most conditions about whole numbers that programs need can be settled with a method from 1827
([chapter 10](#10-how-a-machine-does-sums)). All the arithmetic of this checker, with what it does for products and
for its examples, has 220 lines. Where it fails, the checker says that it cannot see it.

Many other systems hand such questions to a large program, usually [Z3](https://github.com/Z3Prover/z3). That can do
much more, and one would have to install it, call it from Scheme, and believe it.

### What it does not see is an error

If the checker cannot see that a condition holds, it could also warn and go on. Or it could put in a test by itself,
and say nothing. Both have been done. (The compiler of [CHICKEN](http://wiki.call-cc.org/man/5/Types), another Scheme,
knows lines of the form `(: name type)` too, and it warns.) But warnings that are often wrong are soon not read any
more. And a test that nobody sees has two surprises in it: the program may stop at a place where nothing stands, and
it may be slow.

So it refuses, and you write `(assert ...)`. That is one line, it is a test like the one that would have been put in,
and the next reader sees that something is not obvious here.

### The language of conditions is Scheme

What stands behind `where` could have been a logic of its own, with *for all* and *implies*. It is a list of tests
instead, and may use the tests of your program ([chapter 12](#12-your-own-tests-in-types)). So there is nothing new to
learn, and a condition can be tried out at the prompt. It also means that a guard can run it. What cannot be said,
such as "for every index", is said in `(patina proof)`.

### Proofs are asked for, not found

One could have built all of this on the kernel of `(patina proof)`: programs of its language, checked once and for
all, and then translated to Scheme. That is the most trustworthy way, and it was tried (the [notes from the first
version](../PRD/study/typed/README.md#other-designs) tell what came of it). But then one does not write Scheme any
more. The bridge of [chapter 15](#15-a-proof-where-the-machine-gives-up) takes one fact from there, when it is needed.

### Lists do not change

In Scheme a pair can be changed. So a checker can treat lists as Racket does, as things that never change. Or it can
forget what a test on a part of a list has shown as soon as another procedure is called, because that one may have
changed the list. [Flow does this](https://flow.org/en/docs/lang/refinements/) for the fields of JavaScript's objects.
Then `(if (null? (cdr l)) (car l) (loop (cdr l)))` would do, and most longer procedures would not. Few programs change
pairs: `set-car!` or `set-cdr!` is called in 20 of the 313 other library files that come with Patina. So the choice
was easy. Vectors, strings and records are for what changes ([chapter 7](#7-things-that-change)).

### Types are gone when the program runs

And guards appear only where `export` asks for them. The other way, guards everywhere, has been measured by others,
and the result is in [chapter 16](#16-typed-code-meets-other-code).

May the virtual machine leave out its own tests, once a program has been checked? No. `vector-ref` in Patina looks at
the index itself, and it should go on doing so. If the checker has a mistake, then a checked program stops with an
error message. If the machine relied on the checker, it would read somebody else's memory. A checker that has been
proved right could change this. This one has not.

### The notation is that of Typed Racket

`(: name type)`, `->`, `U`, `Listof`, `All`: there is a book's worth of explanations for them already, and many
Schemers have seen them. Names for arguments, `(x : A)`, are the binders of `(patina proof)`. Only `where` is new, and
`/ B` for what a no says.

### Three other answers

The same task was given to others who did not know this design, and three more libraries came out of it. All of them
have a macro that uses its text twice, and all settle conditions about whole numbers by adding up. In the rest they
differ, and it begins with the first question of all:

| a type is ... | so the checker ... | and in doubt |
|---|---|---|
| a test that Scheme can run | runs a procedure once, on unknown values | the test stays in the program |
| a statement for the kernel of `(patina proof)` | translates the program, with a proof for each condition. The kernel looks at it, and then the proofs are crossed out | it is refused |
| a description of some values | runs the program, on descriptions in the place of values | it says "that is not certain" |
| a set of values, with a notation of its own | reads the text, with a list of facts. This is the one of this course | it is refused |

None of them is the best in everything. With the first, one can say whatever can be tested, and a program runs also
where the checker sees nothing. But then one has to ask what was proved and what was not. With the second there is
least to believe, and most to write: a type line for everything. The third hardly wants any lines, and one understands
less well why it refuses something. All of them became much longer than their makers had wanted, from 2,800 lines to
6,750, and the first version of this one was the longest. The [notes](../PRD/study/typed/README.md#other-designs) have
the numbers, and what others said who tried all four.

### What others learned the hard way

A type checker for a dynamic language has been built many times, and given up a few times. The reasons were not about
theory:

* CircleCI, a company, had a part of its Clojure programs checked for two years by `core.typed`, a library that adds
  types, and then
  [stopped](http://web.archive.org/web/20150924184526/http://blog.circleci.com/why-were-no-longer-using-core-typed/).
  Checking one file took two minutes. The messages did not tell whether the program was wrong or the checker too weak.
  And the libraries that they used had no types.
* Two systems that came before Typed Racket, both from the nineties, found all types by themselves, and a small change
  of a program could turn [a type of two lines into one of
  ten](https://drops.dagstuhl.de/storage/00lipics/lipics-vol071-snapl2017/LIPIcs.SNAPL.2017.17/LIPIcs.SNAPL.2017.17.pdf).

So: it has to be fast enough to run after each change; "I cannot see" has to sound different from "this is wrong";
nearly everything in standard Scheme has a type from the first day; type lines for other people's libraries can stand
in a file of their own; and types stand where people can read them.

## 19. The library from outside

This chapter is for looking things up. It has the words, the types, the two ways to have a program checked, and what
to do when the checker complains.

### What to import

| `(import ...)` | gives |
|---|---|
| `(patina typed)` | `typed`, with `use` and `export`, the words `:`, `define-type`, `define-lemma`, `believe`, `ann`, `trust` and `assert`, and the procedures `check-forms`, `watch-loops!` and `type-rule!` |
| `(patina typed notation)` | the same words, and they check nothing. Only `assert` looks, when the program runs |
| `(patina typed files)` | `check-file`, `check-files` and `library-folders`, for [programs and libraries in files](#a-checker-for-files) |
| `(patina typed proof)` | [lemmas](#a-reason-that-is-a-theorem), and `statement-of`. Without it each lemma is refused. So nobody who has none waits for the proof library |
| `(patina typed check)` | `check-forms`, and the parts that the others are made from |

And this is good to know before one begins:

* Two things always need a type line: the constructor of a record that takes a field, and a variable that is defined
  at the top of the program and assigned somewhere. A procedure needs one if it is not right for every value, and a
  library exports it, or another typed form is to use it, or it is put into something before it is called, or nobody
  calls it ([chapter 5](#without-a-type-line)). For everything else a type line is up to you.
* The checker knows all standard procedures but `load` and `interaction-environment`
  ([below](#what-the-types-of-standard-scheme-leave-open)), and macros made with `define-syntax` and `syntax-rules`,
  if they are defined in the program itself, or in a library that a file imports ([chapter
  20](#what-a-macro-stands-for)).
* It guesses what the variables of a loop hold ([chapter 8](#8-loops)), and what stays true of them in every round
  ([chapter 11](#11-what-stays-true-in-every-round)). A loop with a variable that has the loop's own name is refused,
  because the systems do not agree which of the two is meant.
* It computes only with exact whole numbers. What a comparison says about another number, it knows in these words
  alone: after `(< 0 x)` it knows `(< 0 x)` and `(> x 0)`, but not `(<= 0 x)`. Only this much more it sees: after such
  a test, or after a no of `(= x 0)`, one can divide by `x`.
* If two of the four systems on which it is tested (Patina's two, chibi and Gauche) do not agree what a form means, it
  refuses the form.

### The words

`(import (patina typed))` gives them.

| a program writes | and it means |
|---|---|
| `(typed form ...)` | check these forms, and then run them as if `typed` were not there. If something is wrong, it is printed, and nothing runs |
| `(typed (use name ...) form ...)` | the same. These names come from other typed forms, in this program or in a library, with the types that they have there ([chapter 16](#16-typed-code-meets-other-code)) |
| `(typed (export name ...) form ...)` | the same, but only these names are defined, and what comes in through them is looked at. `use` can stand before or after it. The definitions come before the expressions |
| `(: name type)` | the type of `name`. It stands before or after the definition. At the start of the body of a loop, or of a `letrec`, it can also be about one of its variables |
| `(define-type name type)` | a name for a type. With `(define-type (name A B) type)` it takes types. Without a `type`, nothing but the name is known of it, as for [the values of a library that has no types](#the-other-way-round) |
| `(ann e type)` | the value of `e`. *The checker* has to see that it is in this type. What it knows of the value already it does not forget. If a new vector is to hold more later, the type goes around the whole: `(ann (make-vector 2 #f) (Vectorof (U #f Integer)))` |
| `(trust e type)` | the value of `e`. *You* say that it can be used as this type says, and nobody looks. What stands in `e` is checked as everywhere, so the name of something from another form needs a `(use ...)`. And one thing is refused: if `e` is a procedure, then you can say more about what it gives, and about what it calls its arguments with, but not that it takes more than its own type says. The file checker counts it in its summary |
| `(assert test)` | *the program* looks, when it runs, and stops with an error if it is not so. After it the checker knows the test. It costs what the test costs, each time |
| `(believe name type)` | the type of something that is defined elsewhere, in code that nobody has checked. The file checker counts it too. With `by rule` at its end, the type is computed for each call ([chapter 13](#13-types-that-are-computed)) |
| `(define-lemma name type by theorem)` | [chapter 15](#15-a-proof-where-the-machine-gives-up). It needs `(patina typed proof)` as well |

And these are procedures, for those who work on a program:

| | |
|---|---|
| `(check-file file type-file ...)` | checks a file, a program or libraries, without running it. The other files hold type lines for it. If the file is `area.sld` and there is an `area.types` next to it, that one is found by itself. The answer is `#t` or `#f`. This, and the next two, come with `(patina typed files)` |
| `(check-files file ...)` | several files. The order does not matter, only a file of types comes after the file that it is for. The answer is `#t` if all are accepted |
| `library-folders` | a parameter with a list of folders. There it looks for libraries that are not beside the program |
| `(check-forms '(form ...))` | checks a whole program, given as a list of forms without its `import`, and answers `#t` or `#f`. Nothing is run. It knows nothing of the typed forms around it, and remembers nothing |
| `(watch-loops! #t)` | prints what is guessed about the variables of each loop, round by round |
| `(type-rule! 'rule procedure)` | gives a name to a procedure that computes types |
| `(standard-type 'vector-ref)` | the type of a standard procedure, as the checker has it. It comes with `(patina typed check)`, and so does `expand-forms`, which shows [what is left when the macros are gone](#what-a-macro-stands-for) |

A program that is refused does not run. If you want to run it all the same, to see what happens, import
`(patina typed notation)` in the place of `(patina typed)`. It has the same words, and they check nothing. (Only
`assert` still looks.) That is also the way for a program that is to run where there is no checker.

### The types

| type | its values |
|---|---|
| `Any`, `Nothing` | all values; no value |
| `Integer`, `Natural`, `Byte` | exact integers; those from 0 on; those from 0 to 255 |
| `Fraction`, `Rational` | exact numbers that are no integers; all exact numbers that have no imaginary part |
| `Float`, `Real` | inexact numbers without an imaginary part, and `+inf.0`, `-inf.0`, `+nan.0`; these and the exact ones |
| `Complex`, `Number` | numbers with an imaginary part; all numbers |
| `Boolean`, `Char`, `String`, `Symbol`, `Bytevector`, `Port`, `Eof` | what the names say |
| `Environment` | what `environment` returns, and what `eval` takes |
| `Error` | what `error` makes and `error-object?` says yes to |
| `Void` | what expressions give that have nothing to say, such as `(newline)` |
| `Procedure`, `Vector`, `Record` | all procedures, all vectors, all records |
| `Other` | everything of a kind that is not in this table, and also promises and environments. It turns up in messages about `Any`, after tests have taken the others away |
| `#t`, `#f`, `'()`, `'tea`, `0` | just this value. `(U 0 1)` is one of the two numbers. `Null` is another name for `'()`. A string, a character, `2.5` and `1/2` cannot be written as types |
| `(U A B ...)` | what is in one of them |
| `(Pairof A B)`, `(Listof A)`, `(List A B ...)` | pairs; lists of any length; lists with exactly these elements |
| `(Vectorof A)`, `(Parameterof A)`, `(Promiseof A)` | vectors, parameter objects, promises |
| `(-> A B C)` | procedures that take an `A` and a `B` and give a `C` |
| `(-> A B * C)` | after the first argument come any number of `B` |
| `(case-> (-> A B) (-> A A C))` | procedures that have both types, for example because they have an optional argument |
| `(All (A B) (-> A B A))` | for every `A` and `B` ([chapter 6](#6-for-every-a)) |
| `(-> A (Values B C))` | two results |
| `(-> Any Boolean : A)` | a test: yes means that the first argument is in `A`, and no that it is not |
| `(-> Any Boolean : A / B)` | yes means `A`. No means only that it is not in `B`. With `/ Nothing`, a no means nothing |
| `(x : A)`, `(x : A where test ...)` | an `A` for which the tests hold. What comes later in the same type can mention `x` |
| `point`, `(tree A)` | the records of `(define-record-type point ...)`; records that have types as parameters |

A type with a name can contain itself ([chapter 2](#types-that-contain-themselves)), but not in every place.
`(define-type A (U A Integer))` is refused, because it does not say what else is in `A`. And no type may stand in a
test or a condition of its own, as in `(define-type P (-> Any Boolean : P))`. Take a procedure that says no to itself,
and is right about everything else. If it is a `P`, its no is wrong, and so it is none. If it is none, its no is
right, and so it is one. The words of the notation, such as `U`, `List` and `->`, cannot be names of types.

The constructor of a record needs a type line as soon as it takes a field, because that says what the fields hold. The
type of a field can speak of the field itself, and of nothing else. This one asks for more:

```scheme
(typed
  (: make-span (-> (low : Integer) (high : Integer where (<= low high)) span))
  (define-record-type span (make-span low high) span? (low span-low) (high span-high))
  (: size (-> span Natural))
  (define (size s) (- (span-high s) (span-low s)))
  (size (make-span 3 10)))
```
```text
in (: make-span (-> (low : Integer) (high : Integer where (<= low ...)) ...))
   the type of a field can only mention this field, and no other one: low
```

[Chapter 9](#two-fields-that-belong-together) says what to do instead. And a type can take types, as in `(tree A)`,
but no number, as in `(Row 9)`. What that would say is [written out](#names-for-such-types).

**Tests in types** are written as in a program, and mean what they mean there. These are possible:

* `and`, `or`, `not` and `if`,
* `(: x A)`, which says that `x` is in the type `A`,
* `<`, `<=`, `=`, `>`, `>=`, `zero?`, `positive?` and `negative?`,
* tests that ask what kind of thing something is, and have a type that says so: `pair?`, `string?`, `exact-integer?`
  and others,
* `eq?`, `memq` and their relatives, with a symbol, `#t`, `#f` or `'()`, or a list of these, that stands there,
* `even?`, `odd?`, `nan?`, `finite?`, `infinite?`, and those for characters, such as `char<?` and `char-alphabetic?`.
  About these the checker knows only what a test in the program has shown. It does not even see `(even? 4)`,
* the name of something that may be `#f`, just by itself.

They can be about names that are never assigned, constants, `car`, `cdr`, `cadr` and all the others of that family,
fields of records that cannot be changed, `length`, `vector-length`, `string-length` and `bytevector-length`. `+`, `-`
and `*` are for whole numbers only, and `*` may stand between two unknowns, as in `(* w h)`. A product of more than
four of them is too large. As in a program, a test may need the ones before it: `(x : Any where (pair? x) (number?
(car x)))`. The names in a type are those of the standard, also where a program imports them under other names.

And [your own tests](#12-your-own-tests-in-types) are possible, if they are made with `define` at the top of the
program, have a type line with one arrow, and read nothing that changes ([chapter
12](#which-tests-may-stand-in-a-type)). In such a test `eq?`, `memq` and `assq` may also compare symbols that it gets,
and `equal?`, `member` and `assoc` numbers and characters too. A test of another typed form comes in with `use`. The type that a
[rule](#13-types-that-are-computed) computes cannot ask for your own tests, but the name of a type that does can stand
in it.

### What the types of standard Scheme leave open

Every standard procedure has a type, but for the two above. For most of them the type is all that there is to say: if
the arguments are in it, the call goes well. For these it is not. The checker accepts such a call, and it can fail:

| what | for example | in which procedures |
|---|---|---|
| vectors that are not equally long | `(vector-map + (vector 1 2) (vector 1))` | `vector-map`, in chibi and in Gauche |
| two zeros | `(lcm 0 0)` | `lcm`, in chibi |
| a number that has no exact one | `(exact +inf.0)` | `exact`, `inexact->exact`, `numerator`, `denominator` |
| `+nan.0` | `(log +nan.0)` | `log`, in Gauche |
| a number that is below zero | `(rationalize 1 -1)` | `rationalize`, in chibi |
| bytes that are no text | `(utf8->string (bytevector 255))` | `utf8->string` |
| what a port is for, and whether it is open | `(read-char (open-output-string))` | all that take a port |
| code | `(eval '(car 5) env)` | `eval`, `environment` |
| that somebody answers | `(raise-continuable 1)` | `raise-continuable` |
| files | `(open-input-file "none")` | all that take the name of a file |

This is a list that a test keeps, in
[`standard-procedures.scm`](../crates/patina-tests/tests/scheme/typed/standard-procedures.scm). It calls each
procedure with values from the borders of its types, on every system: with 0 and with a very large number, the empty
list, the last character, a port that is closed. What comes out has to be in the type of the result. If a call fails,
there has to be a row for it in this list, and the row says for exactly which arguments. And if a row is never needed,
that is an error too. If you give a type to a procedure from elsewhere, with `believe`, the same question helps: which
values of this type does it *not* take?

What the types say depends on the procedure:

* **One type says it all** for most of them, such as `(string-upcase s)`.
* **Several arrows** are needed where the result depends on the kind of the arguments. `(+ 1 2)` is an `Integer`, and
  `(+ 1 2.5)` is a `Float`. So `+` has one arrow for each. In a sum, one `Float` is enough, but it has to be one of the
  first two numbers. In a product, all others also have to be known not to be an exact 0: `(* 0 2.5)` is `0.0` in
  Patina and `0` in chibi. And `(- 1/2 0.0)` is `1/2` in Gauche. So if a fraction may come first in a difference, the
  result is only a `Real`.
* **A rule** is needed where no arrow can say it. `(cadr l)` is a way into a pair. `(append l m)` ends with `m`
  itself. `(map f l m)` calls `f` with two arguments because there are two lists. `(equal? x "a")` tells something
  about `x`. A rule is a procedure of the checker, in [`rules.scm`](../lib/patina/typed/rules.scm). If you give such a
  procedure to somebody, as in `(map cadr l)`, only its type is left, and that says less.

`set-car!`, `set-cdr!` and `list-set!` have a type that nothing fits, because [lists do not
change](#lists-do-not-change).

### Two ways in

**A form in a program.** `(typed form ...)` checks when it is evaluated, at the prompt too, form by form. It sees only
the forms that stand in it, and knows the names of standard Scheme, if they mean what they should mean at this place.
What other typed forms have defined it takes with `use`, and everything else needs `believe`. A typed form cannot
stand in another one. Macros can be defined in it, and they can also make type lines and types. But it cannot see the
macros of other forms or libraries. If there are definitions in it, it has to stand where definitions may stand, and
not in the middle of an expression.

When a form is refused, nothing in it runs. The form raises an error, so a program stops there, and at the prompt one
can go on. Only its macros are there afterwards, because Scheme defines macros before anything runs. (And at the
prompt of chibi, a name that it would have defined has lost the value that it had. In Gauche this happens to names
that were imported. Both make room for a new variable before the form runs.)

Once other checked code uses a name, it keeps its type for the whole session, since that code relies on it. A
procedure with a type line can still be defined again, with the same type or a smaller one. (A test on whose answer
something relies cannot.) All that the new one needs has to be there before anything runs that could call it, and with
other code around, nearly every call could. For everything else take another name, or start again.

**A checker for files.** `(check-file "area.sld")` reads a file and does not run it. It sees the imports, follows
them, finds macros and types there, and it can say the line and the column of a mistake. The file does not have to
know anything about types.

Which is better? The file checker, wherever it can be used. It knows more. And if the type lines stand in a file of
their own, then the program does not even import the library, and nothing is left of the types when it runs. The form
is for trying things out, for teaching, and for programs in one piece. If a file has `(typed ...)` in it, the file
checker reads that together with the rest. When the program runs, each of these forms is alone again, and needs its
`use`.

### A checker for files

There are two ways to ask it. In a shell, `scripts/typed/check.scm` takes the names of files. A file of types comes
after the file that it is for, if it has not the same name, and `-I folder` says where else to look for libraries. The
exit status is 0 if everything is accepted, so a `make` or a CI job can use it:

```bash
patina scripts/typed/check.scm main.scm
patina scripts/typed/check.scm -I ../my-libraries main.scm types-of-main.types
```

A file that has type lines in it imports `(patina typed)`, or `(patina typed notation)`, since the words have to come
from somewhere when it runs.

And in Scheme:

```scheme
(import (patina typed files))
(check-file "examples/typed/circles.scm")
```
```text
examples/typed/shapes.sld (shapes): accepted; 2 procedures with type lines
examples/typed/circles.scm:6:10: in (bigger (make-box 1 1) (make-box 2 3))
   (make-box 1 1) is box and has to be circle
examples/typed/circles.scm: refused, 1 complaint; 1 procedure with a type line
```

[`circles.scm`](../examples/typed/circles.scm) imports `(shapes)`. That library is looked for in the same folder, as
`shapes.sld`, and it is checked first. Then `circles.scm` is held against what the type lines of the library say.
`box` and `circle` are records of the library, which it does not even export. The checker knows them all the same.

**Where does a name come from?** For `(typed ...)` this was the hard question ([chapter 20](#how-typed-is-made)). A
file answers it in its first lines, and nobody has to guess. Two libraries may define the same name, and a program may
give new names to what it imports. In [this program](../examples/typed/two-names.scm) there is a library
`(first-names)`. It has a type `Thing` that is a `String`, and it exports a procedure of its own under the name `car`.
Here is the second library:

```scheme two-names.scm
(define-library (second-names)
  (export number-of)
  (import (first-names) (scheme base) (patina typed))
  (begin
    (define-type Thing Integer)
    (: number-of (-> (Listof Thing) Thing))
    (define (number-of l) (if (pair? l) (car l) 0))))
```

Its `car` is the one of the standard, because it imports `(scheme base)` after `(first-names)`. The program does it
the other way round, and so has the other one. And in this library a `Thing` is a number.

So for the checker the name of a thing is not what the program writes. What a library defines gets a name that nobody
else has, such as `|area 17|`, when the library has been checked. An import is then nothing but a table: what is
called `area` here is `|area 17|`. `only`, `except`, `prefix` and `rename` change the left side of the table, and
never the right one. A macro keeps the table of the library that it comes from, and looks into that one. This is why
it can use a procedure that its library does not export, whatever the program calls by the same name.

**Which libraries does it read?** Those with types: one that imports `(patina typed)` or `(patina typed notation)`, or
that has a file of types next to it. In them, what is exported needs a type line, because the others see nothing but
its type. (It can do without if it is right for every value.) And those that define only macros, because they need no
types. Of every other library it knows the names, and no more. A program that uses one of these says what it expects,
with `believe`. If a library is refused, nobody looks at what imports it. A library that nobody has checked is named
in the summary. Its procedures have only the types that somebody believes, and what it does while it is loaded nobody
has seen.

**Where are they?** `(a b)` is looked for as the file `a/b.sld`, in the folder of the program, in the folder in which
the library that wants it was found, and in the folders that `library-folders` or `-I` give.

**Types in a file of their own.** `sorts.sld` has code from [SRFI
132](https://srfi.schemers.org/srfi-132/srfi-132.html), as it is, without a change. Its type lines are in
`sorts.types`. Such a file can hold type lines, `define-type` and `believe`, and nothing else, because the program
never sees it:

```scheme
(check-file "examples/typed/sorts.sld")
```
```text
examples/typed/sorts.sld (sorts): accepted; 13 procedures with type lines
  nobody has checked this:
    examples/typed/sorts.types:49:1: (believe vector-portion-copy (All (A) (-> (vec : (Vectorof A)) ...)))
    examples/typed/sorts.types:58:1: (believe vector-start+end (case-> (-> (v : Vector) '() (Values ...)) ...))
```

Two of the procedures sort from one index to another, and these can be left out. So their type lines have a case for
each number of arguments:

```scheme examples/typed/sorts.types
(: vector-heap-sort!
   (All (A) (case-> (-> (-> A A Any) (Vectorof A) Void)
                    (-> (-> A A Any) (v : (Vectorof A)) (start : Natural where (<= start (vector-length v))) Void)
                    (-> (-> A A Any) (v : (Vectorof A)) (start : Natural)
                        (end : Natural where (<= start end) (<= end (vector-length v))) Void))))
```

**What does "accepted" cover?** The last lines say it, and one should read them. All thirteen procedures do what their
type lines say. For two of them there is a second line, which promises more, and that one somebody only believes. (One
takes the two indices out of the list of the arguments that may be left out, and the checker does not see that what it
brings back is the first element of that list, or the second. The other one makes a new vector and fills it. That
every place of it has been filled is more than the checker can see.) If a `believe` is wrong, then "accepted" is worth
nothing, and this is the place to begin with. Every `believe` and every `trust` is in this list. The first line also
counts the procedures that have no type line. They have been read too, but nobody has said what they are for. And for
a library that passes on the names of others there is one more number: how many of them nobody has checked.

**Two lines for one procedure.** In a file of types a `believe` can be about a procedure of the library itself, and it
can stand alone. Then nobody looks at that procedure, and the `believe` says that the whole of it is right. If it puts
a text into a vector of numbers, or calls `(add 1 "2")`, then the `believe` is false, even if what comes out has the
type that stands there. And so that the checker can follow the rest of the library, such a procedure may not give
another value to a variable at the top, or need one that is defined further down.

It is better to give it a type line as well, one that the checker can see. This one is for a procedure that takes a
part out of a vector:

```scheme examples/typed/sorts.types
(: vector-portion-copy
   (-> (vec : Vector) (start : Natural) (end : Natural where (<= start end) (<= end (vector-length vec)))
       (new : Vector where (= (vector-length new) (- end start)))))
(believe vector-portion-copy
   (All (A) (-> (vec : (Vectorof A)) (start : Natural)
                (end : Natural where (<= start end) (<= end (vector-length vec)))
                (new : (Vectorof A) where (= (vector-length new) (- end start))))))
```

The procedure is checked for the first line, and whoever uses it gets the second. That no index is wrong, and how long
the new vector is, has been seen. That its elements come from the old one is believed.

The second line can also let in more than the first one. Say the first is for an `Integer` and the second for `Any`,
and the procedure begins with `(if (string? x) ...)`. By the first line nothing gets into that branch, so nobody looks
at it. By the second line something does. So the second line says that this branch is right, too. Of such a branch the
checker knows only one thing: which variables it assigns. They need a type line, like all others that are assigned. In
one `typed` form this is not so easy. What it defines it cannot also believe, and a `trust` around the procedure that
lets it take more than its type says is refused.

**What it refuses.** It has the same rule as everywhere: if the systems do not agree, the answer is no. For files that
is above all:

| the file | and the systems |
|---|---|
| defines a name that it also imports | in a library, a procedure above the definition calls the new one in Patina and the old one in Gauche, and chibi stops. Leave the name out, with `except` |
| has a `cond-expand` in which no clause fits | an error in Patina and Gauche, and nothing in chibi |
| gets an `include` from a macro | nobody says beside which file one has to look |
| is included from another folder, and has an `include` itself | in a program Patina and Gauche look beside the file, and chibi where it was started. In the declarations of a library all of them look beside the library |
| has an `include` inside a `begin` of a library | chibi looks for that file where the program was started. Outside of the `begin`, as a declaration, all look beside the library. But chibi looks beside the *other* libraries too, so there may be no second file with this name |
| wants the value of an `include` | `#f` in chibi, and in the others the value of the last expression |
| imports a library that is in two of the folders, or that has the name of a standard one | they look into the folders in another order. And Gauche takes `a.scm` for the library `(a)`, if it comes first |
| imports a library of yours with the name `(user)`, `(meta)`, `(null)`, or one that begins with `chibi`, `gauche` or `r7rs` | one of them has such a library from the start, and never opens your file |
| imports `(only (prefix (a) b:) b:c)` | chibi looks for the name that was there before. The `only` has to be inside |
| has an `import` in a library after a `begin` | Gauche does not know the names in what stands before |
| asks with `cond-expand` for a library of yours, `(library (a))`, or for `srfi-43` | Gauche looks for the first in another way, and the second it *imports* when it is asked for it. Then `vector-map` is another one |
| does not import `...`, and has a macro with dots | chibi takes them for a variable |
| imports a library whose file has something after it | chibi and Gauche run that too, and Patina does not |
| uses a macro that looks for a word, such as `in`, that its library defines, and the program has another `in` | chibi finds it, or does not, in other cases than Patina |
| has something that this system reads in another way than the checker | the checker needs the places, so it has a reader of its own. It reads each file with `read` as well, and compares |
| has a name or a number that is not written as in the standard, or `1@0` or `1+0i` | `1@0` is 1 in Patina and 1.0 in Gauche, and `a\|b\|` is one name in chibi and two in Patina. `#e4.35` is a number near to 4.35 in chibi, and exact in the others |

A `cond-expand` is read for the system on which the checker runs. On another one the program is another program, so
check it there too. The checker itself runs on all of them. And a library in the same file as its program is not for
chibi 0.12, which knows `define-library` only in a file of its own: such a program stops there in its first line. So
does one with `(only (a) g)`, if `(a)` exports `g` with a `rename`: that chibi does not find it.

What the attackers found here ([#1414](https://github.com/avalonalex/patina/issues/1414),
[#1473](https://github.com/avalonalex/patina/issues/1473)) was nearly always the same mistake: the checker was right
about the program that it had read, and the system then ran another one.

### If a continuation is kept

[Chapter 7](#a-definition-that-happens-twice) has a program that keeps the `k` of a `call/cc`. When it calls `k`
later, all that comes after the `call/cc` runs once more, each definition too. So the first question is whether `k` is
kept.

It is not, if it is only called, and by code that runs at once: the `lambda` that gets it, a loop in that, or another
`lambda` that goes straight to `for-each`, `map`, `vector-for-each`, `vector-map`, `string-for-each`, `string-map`,
`apply`, `dynamic-wind`, `with-exception-handler` or `call-with-values`. If `k` is put somewhere, returned, or handed
to a procedure of your own, it counts as kept. The same goes for a `lambda` that calls it and is given to anything
else, as to `member` for its comparison, or to `call-with-port`.

**In the body of a procedure** the checker always supposes that a call can come back a second time. A body may call a
procedure that it was given, and what happens in there is written in some other form, perhaps tomorrow. Mostly you
will not notice. If `x` is tested right after it was defined, then the second time the test runs again as well:

```scheme
(typed
  (: size (-> (-> Any) (-> Any Any) Any))
  (define (size get show)
    (define x (get))
    (if (string? x) (show (string-length x)) 0))
  (: size-2 (-> (-> Any) (-> Any Any) Any))
  (define (size-2 get show)
    (define x (get))
    (if (string? x) (begin (show x) (string-length x)) 0)))
```
```text
size-2: in (string-length x)
   x is Any and has to be String
   a continuation can come back and give x another value, so a test does not tell what it is later: give the value a name with let, and test that
```

In `size-2` there is a call between the test and the use, and while `show` runs somebody can come back into `(get)`.
With `(let ((x (get))) ...)` in place of the `define` all is well. One trap is easy to miss: the values of a `let`
with several variables may come in any order, and chibi begins with the last. So `(let ((n (string-length x)) (m (show
x))) ...)` is refused too, and with `let*` it is accepted.

**In a file** it is a little different, because there a system reads one form after the other. Only the form in which
`k` was taken runs again, and then the system goes on with the next form that it has not read. So the form that has
called `k` is never finished, and what it defines has no value. The checker says so, and `(let () ...)` around all
that belongs together helps.

**In a library** the systems do not agree. In chibi and Gauche all the rest of the library runs again, and Patina goes
on with the next form as in a program. So there the checker asks for both: no definition that would get another value,
and none that would be left without one.

And a library can be left in the middle, if it calls the continuation of another one while it is loaded. In chibi and
Gauche it is then never loaded to its end, and nobody gets what it exports, not even what stands before the call. So a
library that uses one which keeps a continuation may call nothing unknown while it is loaded. Two libraries can also
meet in a third: one puts a procedure there that calls its continuation, the other calls it. Neither of the two can
know that, so the checker says it to the program that imports both.

**At a prompt, or in a program** with several `typed` forms, the checker remembers whether one of them keeps a
continuation, and is careful with all that come later. What about one that is not finished yet? It can call a procedure
that has a `typed` form in it, and that one keeps a `k`. When the outer form was checked, nobody knew. Now it is too
late to be careful with it, but not to refuse the inner one, which has not run yet. The checker cannot always see that
a form is finished: not if an error has stopped it, and not if a macro in it defines something after a call. So it can
refuse a form that keeps a `k` although no other one is running. Then that form has to come first, or, after an error
at a prompt, one starts again. And if a form stands in a procedure, then a `call/cc` in it stands in a procedure
too, also if the form has none of its own: somebody can call the procedure again.

A form that is finished can come back too. Everything that it has defined after its first call is then defined once
more, and that is a trap if somebody has given one of these names to something else since:

```scheme
(typed
  (: back (U #f (-> Any Nothing)))
  (define back #f)
  (: again (-> Any))
  (define (again) (let ((k back)) (set! back #f) (if k (k 0) 0)))
  (: start Any)
  (define start (call/cc (lambda (k) (set! back k) 0)))
  (define x "abc"))
(typed
  (define x (list 1 2))
  (: how-many (-> Integer))
  (define (how-many) (length x)))
```
```text
in (define x)
   a continuation can come back to the form that has defined this before, and then it is again what it was there: give the new one another name
```

After `(again)`, `x` would be a text again, and `how-many` would ask for its length as a list. A procedure may take the
place of an old one here if both have the same type. That is enough for all who rely on nothing but the type. If a later
form relies on what the new one *does*, because it is a test that a type asks for, or has no type line, then that form
is refused, with `a continuation can come back to a form that has defined ok? in another way`.

### A whole program

[`examples/sudoku.scm`](../examples/sudoku.scm) solves sudokus, in 245 lines of plain Scheme, and it was written
before there was a checker. If one asks about it as it is, the first complaint is that the constructor of a record
needs a type line. So one begins there. What do the four fields hold? A board has 81 digits, and three tables say for
each of the nine rows, columns and boxes which of the ten digits it has already. That is worth four names. The rest
are procedures that take one of these. All of it stands in a file of its own, and the program is not changed:

```scheme sudoku.types
(define-type Digit (d : Natural where (<= d 9)))
(define-type Place (p : Natural where (<= p 8)))
(define-type Table (t : (Vectorof Boolean) where (= 90 (vector-length t))))
(define-type Board (b : (Vectorof Digit) where (= 81 (vector-length b))))
(: make-sudoku (-> Board Table Table Table <sudoku>))
(: candidates (-> <sudoku> Place Place (Listof Digit)))
(: grid-row? (-> String Any))
(: parse-row! (-> Board Place (line : String where (<= 9 (string-length line))) Any))
(: best-empty-cell (-> <sudoku> (U (Pairof Place Place) #f)))
```
```scheme
(import (patina typed files))
(check-file "examples/sudoku.scm" "examples/typed/sudoku.types")
```
```text
examples/sudoku.scm: accepted; 4 procedures with type lines; 16 without
  nobody has checked this:
    examples/typed/sudoku.types:12:1: (believe digit-value (-> Char Digit))
    examples/typed/sudoku.types:15:1: (believe read-grids (-> Port (Listof (Pairof String Board))))
```

Two lines are believed. `digit-value` gives `#f` for a letter, and that each line of a grid begins with nine digits is
nothing that a checker can see. And `read-grids` makes its boards with `(make-vector 81 0)`. Only a word in the
program itself could say that they are for digits and not for any number.

For the rest, no index in this program can be out of range now, for any puzzle. And if somebody makes a mistake? Ten
were put into it, one at a time (they are in [`libraries.txt`](../scripts/typed/libraries.txt)). Nine are refused,
each with a complaint at the right place. Here are four of them:

| what the program says | in place of | and what the checker says |
|---|---|---|
| `(+ (* row 10) col)` | `(+ (* row 9) col)` | `I cannot see that (< (+ (* 10 row) col) (vector-length (sudoku-board s)))` |
| `(let loop ((digit 10) ...` | `(let loop ((digit 9) ...` | `I cannot see that (< (+ (* 10 unit) digit) (vector-length (sudoku-rows s)))` |
| `(>= (string-length line) 8)` | `(>= (string-length line) 9)` | `I cannot see that (< i (string-length line))` |
| `(if (eq? cell 'none) ...` | `(if (not cell) ...` | `cell can be #f and has to be (Pairof Any Any)` |

A checker that takes any `Integer` for an index would find two of the ten: the one with `'none`, and a call with an
argument too few.

The tenth is accepted. At one place row and column are exchanged, and then the program finds no solution for any
puzzle. To the checker a row and a column are the same: a number from 0 to 8. *A type is a set, and what is in the set
fits.* Languages in which a type is more of a name than a set can tell the two apart, if somebody gives them two
names. Here one would need two kinds of records, and they would be there when the program runs.

### Libraries that have types

Ten of the libraries that Patina ships have a file of types beside them, and five more pass their names on:

| library | what it is for | type lines | believed |
|---|---|---|---|
| `(r6rs lists)`, also as `(rnrs lists)` | `find`, `filter`, `partition`, `fold-left` and others | 14 | 5 |
| `(srfi 33)`, `(srfi 60)` | the bits of a number, in two older ways | 10 | 0 |
| `(srfi 128)`, also as `(scheme comparator)` | comparing and hashing | 73 | 17 |
| `(srfi 141)`, also as `(scheme division)` | the many ways to divide whole numbers | 16 | 0 |
| `(srfi 142)`, `(srfi 151)`, also as `(scheme bitwise)` | the bits of a number | 35 | 8 |
| `(srfi 143)`, also as `(scheme fixnum)` | small whole numbers | 28 | 1 |
| `(gleckler vector-edit)` | taking parts out of vectors | 2 | 1 |
| `(patina bitvector)` | vectors of bits | 9 | 3 |

So the checker knows what they take and give, and a program that imports one of them needs no `believe` for it. Here
is [one](../examples/typed/first-number.scm):

```scheme first-number.scm
(import (scheme base) (scheme write) (only (rnrs lists) filter find))

(define mixed '(1 "one" 2 "two"))

(display (apply string-append (filter string? mixed)))
(newline)
(display (+ 10 (find number? mixed)))
(newline)
```

In the shell one asks with `patina scripts/typed/check.scm examples/typed/first-number.scm`. That looks into the `lib`
folder by itself. In Scheme one has to say where the libraries are:

```scheme
(parameterize ((library-folders '("lib")))
  (check-file "examples/typed/first-number.scm"))
```
```text
lib/r6rs/lists.sld (r6rs lists): accepted; 14 procedures with type lines; 1 without
  nobody has checked this:
    lib/r6rs/lists.types:18:1: (believe cons* (All (A B C D E) (case-> (-> A A) (-> A B (Pairof ...)) ...)))
    lib/r6rs/lists.types:30:1: (believe for-all (All (A B C) (case-> (-> (-> A Any) (Listof ...) ...) ...)))
    lib/r6rs/lists.types:36:1: (believe exists (All (A B C) (case-> (-> (-> A Any) (Listof A) ...) ...)))
    lib/r6rs/lists.types:42:1: (believe fold-left (All (A B C D) (case-> (-> (-> B A B) B (Listof ...) ...) ...)))
    lib/r6rs/lists.types:48:1: (believe fold-right (All (A B C D) (case-> (-> (-> A B B) B (...) ...) ...)))
lib/rnrs/lists.sld (rnrs lists): accepted
examples/typed/first-number.scm:8:10: in (+ 10 (find number? mixed))
   (find number? mixed) can be #f and has to be Number
   each call can give another value: give this one a name with let, and test that
examples/typed/first-number.scm: refused, 1 complaint
```

Both procedures look for something. That `filter` gives nothing but strings here, the checker has from the type of
`string?`, and so `string-append` may have them. And `find` may find nothing. In this list there is a number, but
nobody has looked.

**What is believed?** Each of the 35 lines with `believe` is one more thing that can be wrong, so it is good to know
where they come from. For 18 the procedure is written in Rust, and the checker cannot read that. For 8 there is a type
line beside it, as above. And 9 stand for something that these types cannot say. For example, a comparator for
everything gives each kind of value a number, and chooses the procedure for a kind by that number.

Nobody checks these lines, so they are asked. [`lines.scm`](../scripts/typed/lines.scm) calls each of the procedures a
few thousand times, with random values that its line allows, and looks whether the line tells the truth. On its first
day it found two mistakes. `fold-left` and its relatives take two lists, and their lines did not say that these have
to be of the same length. And a comparator for strings asks a procedure for the length of each. Its line allowed one
that gives less than the real length, and so also one that gives another number each time. With that one the
comparison looks for a letter that is not there. The lines ask for more now.

But it asked only what a library exports. Somebody who then read all lines found five more that were false. One of
them said that every value has a record type, and that is so for records only. These five were about procedures that
are used only inside of their library, and there nobody called them with anything that they do not take. Now they are
asked too. Four lines are still left out: three because no value fits what they take, and one because its procedure
changes what the others do. [The list](../scripts/typed/libraries.txt) has to name them, so that nobody takes them for
tested. **A line that is only believed can be wrong like any other, and nobody tells you. So ask.**

And if a line and a procedure do not agree, the line may be the one that is right. `bit-set?` asks for one bit of a
number, and its line allows every position. Somebody who was looking for a wrong line tried `(bit-set? (expt 2 60)
5)`, and it stopped with an error. There is a good answer, since so far up all bits of 5 are 0. So here the
[procedure](https://github.com/avalonalex/patina/issues/1504) was repaired.

**And do the types find anything?** Somebody put 69 mistakes into these ten libraries, one at a time. 59 of them are
refused. The others are of the kind for which there is no type: the wrong one of two things is called the smaller one,
or the bits come out in the wrong order. A test asks for all of this again each time that something changes. It also
runs small programs with these libraries, right ones and wrong ones
([`libraries.txt`](../scripts/typed/libraries.txt)).

Planted mistakes are easier than real ones. But there had been real ones too, nine of them, in the same libraries. Put
back into the code, five are refused: a rotation divides by the length of an empty field, a procedure that is made for
one argument has two, a complex number is asked whether it is positive, and two procedures take their arguments in
another order than the document says. The other four give a wrong answer of the right type, or none at all.

### Mistakes that nobody had planted

Type lines were also written for libraries that have none in Patina now, such as trees. Most of these libraries come
from others. They are in use in many places, they have tests, and they pass them. Still, some mistakes came to light.
Here are two. Both are repaired now.

`(srfi 128)` compares things of every kind. One of its procedures says whether `a` is smaller than `b`, for two things
of the same kind. The kinds have numbers, and the empty list has the number 0:

```scheme -
(define (dispatch-ordering type a b)
  (case type
    ((0) 0) ; All empty lists are equal
    ((1) ((make-pair<? (make-default-comparator) (make-default-comparator)) a b))
    ((2) (boolean<? a b))
    ...
```

`0 has to be Boolean`, says the checker, if the type line promises a yes or a no. The 0 must have come from a time
when the answer was −1, 0 or 1. Now it is yes or no, and in Scheme everything but `#f` means yes, 0 too. So the empty
list was [smaller than itself](https://github.com/avalonalex/patina/issues/1290), and whoever sorts with such an
answer can get anything.

The other one was in the trees behind `(srfi 146)`. To join two trees, one goes down in the higher one until what is
left is as high as the other, and joins them there. At this place the checker said: `tree can be #f and has to be
Tree`. How can there be no tree? Only if one goes down too far, and that cannot happen, since the two heights were
computed before. So somebody looked at how they are computed. The answer was always 0. (A pattern asks for the colour
`red`, and what stood there was a variable with this name, which fits every colour.) So no tree was ever higher than
another one, nobody ever went down, and joined trees became [as deep as a
list](https://github.com/avalonalex/patina/issues/1291). Everything in them was still found, so no test noticed. It
only took hundreds of times longer, and now and then taking something out of such a tree stopped with an error.
(Behind this mistake there was another one. The loop also counted the red nodes, and as long as the height was always
0, nobody could see that.)

Look at the second case again. The complaint was not about the mistake. It was about a place where the program relied
on something and did not say so. **If a checker complains about something that cannot happen, ask why it cannot.**
Most of the time there is a good reason. Then write it down, in a type or with `assert`. And now and then there is
none.

### If it complains

One mistake should give one complaint. Now and then there are two, so begin with the first one. Each has the
expression, then what is wrong with it, and sometimes a hint. These are the most frequent ones.

Everything that the checker can say about a program stands in its tests, each time with a program that is as small as
possible: [`check-messages.scm`](../crates/patina-tests/tests/scheme/typed/check-messages.scm) for expressions, and
[`definition-messages.scm`](../crates/patina-tests/tests/scheme/typed/definition-messages.scm) for definitions. What
it says about names from outside of a `typed` is in `islands.scm` and `again.scm` next to them, and what it says about
chapters 12, 13 and 15 in `check-own-tests.scm`, `check-computed.scm` and `check-lemmas.scm`.

**About values:**

| it says | it means | what helps |
|---|---|---|
| `x can be String and has to be Number` | one of the values that can come does not fit | test it before, or correct the type |
| `(- n 1) is Integer and has to be Natural`, and below it `it is not so if (= n 0)` | it can be below 0. The second line is an example: with these numbers it is not so, and all that the checker knows is | a test before it, or a condition for `n` in the type line |
| `I cannot see that (< i (vector-length v))` | a condition that is needed does not follow from what is known. Below it there is an example, if the checker has found one | can that happen? Then there is a mistake. If not: a test, a condition in the type line, `assert`, or [the type line of a loop variable](#when-the-checker-does-not-see-it) |
| `this can say no, and I cannot see that ...` | the type line of a test promises more than the test does | correct it. With `/ Nothing` at its end, a no means nothing |
| `it can be that no clause applies` | a `cond` without `else`, and a case that no clause takes. The line below it says which | a clause for this case. An `else` only if all the others are treated alike |
| `what comes after this is never reached` | the expression before it never returns | take the rest away |

**About calls:**

| it says | it means | what helps |
|---|---|---|
| `this takes 1 argument and gets 2` | the number is wrong. With `by its type` before it: the procedure could take two, and its type line does not say so | correct the call, or the type line |
| `what is called here is Any and nobody knows what it takes` | it may be no procedure. And if it is one, nobody has said what one may give it | say it where it comes from: `(-> Integer Integer)` in the place of `Any` or `Procedure` |
| `car is (All (A B) (-> (Pairof A B) A)) and has to be (-> Integer B)` | a procedure is given to somebody who will call it with something that it does not take. A letter such as `A` stands for a type that is chosen at each call ([chapter 6](#6-for-every-a)) | is it the right procedure? Is what it will be called with right, for example the list in a `map`? |
| `f is (-> Integer Integer) and a trust cannot let it take more than that` | what `f` does with anything else, nobody has looked at | the `trust` goes around what `f` is given. Or a type line says that `f` takes more, and then its text is checked for that |
| `no value fits here` | the checker had to find out what an `A` stands for, from a procedure of which nobody has said what it takes. And it found nothing that fits | say it: `(ann (lambda (n) ...) (-> Integer Integer))` |

**About things that change:**

| it says | it means | what helps |
|---|---|---|
| `x is assigned somewhere, so a test does not tell what it is later` | between the test and the use somebody may write into `x` | `(let ((y x)) ...)`, and test `y` |
| `a continuation can come back and give x another value`, or `a continuation can come back to a place before this` | the program keeps the `k` of a `call/cc`, and when it calls it, all that comes after runs once more ([above](#if-a-continuation-is-kept)) | a type line, and `(let ((y x)) ...)` as above. Or do not keep `k`: only call it, inside of the `call/cc` |
| `a typed form that has not come to its end defines x after a call, ...` | that form has called something in which this one stands, or that evaluates it. When it was checked, nobody could know that anything can come back there. So this one, which keeps the continuation, may not run now | let this form run before that one begins. If that one is over and the checker cannot see it, because an error has stopped it, start again |
| `a continuation can come back to the form that has defined this before` | an earlier form is run again from the middle when somebody calls that continuation. Then this name has the old value once more ([above](#if-a-continuation-is-kept)) | another name |
| `a continuation can leave this form for ever` | the same in a file. There a system goes on with the next form that it has not read, and never finishes this one | `(let () ...)` around all that belongs together |
| `this can call a continuation that goes back to a place outside of this library` | the library may never be loaded to its end, and then nobody gets what it exports | call it in a procedure that is exported, and not while the library is loaded |
| `each reading can give another value` | the same, for a field that can be changed or an element of a vector | the same |
| `each call can give another value` | the same, for what a procedure gives | the same |
| `if the vector is to hold this too, say so ...` | a vector holds what it was made with | say it where it is made, `(ann (vector 1 2) (Vectorof (U Integer String)))`, or in the type line that the vector comes from |
| `who gets it can write into it` | for reading, this vector would do. But the one who gets it may write a `Real` into it, and you still take it for a vector of `Integer`s. The same goes for a record with a modifier | the type line of the vector says what it may hold: `(Vectorof Real)` |
| `count is defined outside, and cannot be assigned here` | another form or a library has defined `count`, or it belongs to Scheme. All that uses it was checked without knowing of this | a procedure that does it, where `count` is defined |
| `here a pair never changes` | typed code has no `set-car!` | a new list. Or a vector, or a record with a modifier |

**What it wants to know:**

| it says | it means | what helps |
|---|---|---|
| `make-point needs a type line like this` | the constructor of a record needs one | the message proposes it, with `Any` for each field |
| `count is assigned somewhere, and so it needs a type line here` | anybody can write into it, so somebody has to say what may be in it | `(: count Integer)` |
| `nobody has said what x is` | `x` is an argument, and nothing tells what it will be. So it can be anything, and only what a test shows about it is known | the type of the procedure: a type line, or for a `lambda` `(ann (lambda (x) ...) (-> Integer Integer))` |
| `f can call itself, so it needs a type line` | here stands a procedure without a type line, and nothing tells what it gives, or what it will be given | a type line for it |
| `nobody has said what this can give` | the value of a `call/cc` can come from anywhere: whoever has `k` can give one | say it with `(ann (call/cc (lambda (k) ...)) Integer)` |
| `the type of this grows and grows` | a loop, an assignment or a procedure that gets back what it gave puts things into things, and each round has a new type | give the type a name with `define-type`, and say it in a type line |
| `nobody has said what twice takes and gives, and without that only its own form can call it` | after `(use twice)`: it was accepted without a type line, for the calls in its own form | a type line, in the form that defines it |
| `this takes too long` | a limit was reached | type lines for the procedures and loops that are used there, or `ann` around a `lambda` |
| `what stands before this has taken too long, so nobody looks at the rest` | the limit for the whole program was reached | the same, for what stands before |

**About macros:**

If something is wrong inside of what a macro has made, the complaint has two lines before it says what:

```scheme
(typed
  (define-syntax add1
    (syntax-rules () ((_ n) (+ n 1))))
  (: f (-> String Any))
  (define (f s) (add1 s)))
```
```text
f: in (add1 s)
   this stands for (+ s 1)
   s is String and has to be Number
```

The first is what the program says, and the second what the macro has made of it. The mistake can be in either.

| it says | it means | what helps |
|---|---|---|
| `no rule of this macro fits here.  It has rules for: ...` | the use does not have the form of any of its patterns | the line shows the patterns |
| `outside there is a macro m too, and with both of them the systems do not agree` | a macro whose name comes from a template has the name of another macro that is there already. Chibi can take the two for one | another name |
| `a macro that comes from a macro mentions a and where it is used there is another a that Gauche takes for it` | a template has `(let ((a 1)) (define-syntax t (syntax-rules () ((_) a))) (let ((a 2)) (t)))` in it. The `a` that `t` mentions is the first one, and Gauche takes the second | another name for one of the two |
| `a macro that comes from a macro looks for a here, and this is another a that Gauche takes for it` | the same with `(syntax-rules (a) ...)`: the literal is one `a`, and what the macro gets is another one | the same |
| `dots after the literal k`, `dots after a vector that has dots in it`, or `so many dots after ...` | a pattern or a template that is right, and that one of the four systems does not do as the standard says: chibi, Gauche, and chibi again | another pattern: often a list around the part helps |
| `a macro has a A of its own in this type, and gets another one` | the template has `(All (A) (-> A t))`, and `A` comes in for `t`. In `syntax-rules` nobody knows that types have letters. So the two would become one | another letter in the macro |
| `a macro has written this form, and x stands for two variables in it, so a macro that looks for one of them may not find the other` | the same as in the next line, and `x` is a word that another macro looks for, as in `(syntax-rules (x) ...)` | another name in the macro |
| `a macro of a library believes something of f here, and that comes from a library that has been checked: what it is, is known` | the template has a `(believe f ...)`, and the library of the macro has `f` from another one. Only the checker for files says it | no `believe`: what `f` takes and gives is known |
| `a macro has written this form, and x stands for two variables in it` | the macro has a whole `(typed ...)` in its template, with an `x`, and an `x` from outside comes in too. One of them is defined there, or used, or believed ([how `typed` is made](#how-typed-is-made)) | another name in the macro |
| `n is defined twice`, and then `a macro believes something of it, and this program defines it` | the template has a `(believe n ...)`, and this `n` is a variable of the same form. The form knows better what it is | a type line for `n`, and no `believe` |
| `macros make more and more of this, and it does not seem to come to an end` | what the macro makes has a use of the same macro in it, and so on. Or it doubles its argument each time | is there a rule in which it stops? |

**About names, and what comes first:**

| it says | it means | what helps |
|---|---|---|
| `I do not know add-one - it is no variable here` | the name is not from standard Scheme, and not from here. Or a library that nobody has checked gives another meaning to it. If two libraries that have been checked have a name, the one that is imported last counts | a typing error? If not, the message says it: `(use add-one)`, `(believe add-one type)`, or a missing import |
| `it is not the one of (scheme base) here: that is not imported, or something hides it` | the name is one of standard Scheme, and in this program it means something else, or nothing | an import, or another name for what hides it |
| `I see no typed form that has defined this f` | after `(use f)`: nothing that was checked has the value that `f` has here. It was defined without `typed`, or defined again | `typed` around its definition, or `(believe f type)` |
| `code that was checked before relies on what this was: ...` | an earlier typed form uses this name, and with what you give it now that form would no longer be right | another name. Or, for a procedure, keep to the type that stands there |
| `this body defines it already, and it can do that only once` | two typed forms in one body define the same name. Standard Scheme does not allow that. Patina and Gauche say so themselves, before this does, and in chibi both are one variable | another name for one of the two |
| `code that was checked before relies on what this did, and not only on its type` | the same, for a procedure without a type line. Its form has read its text | another name. And with a type line it could have been written again |
| `code that was checked before relies on what this test did: ...` | a type asks for this test or for one that calls it, or an earlier form is right only because of what its yes or its no says | another name for the new one |
| `counter has the same value now, and it gets others: ...` | after `(use limit)`: `counter` is assigned somewhere, and `limit` could be the same variable under another name | `(believe limit type)`, if it is not. Or a procedure in the other form that gives the value |
| `a typed form that has not come to its end defines f in another way, ...` | while one form runs, it has called something with another typed form in it, and that one uses `f` | another name for one of the two |
| `a continuation can come back to a form that has defined f in another way, and then it is again what it was there` | a typed form has defined `f`, and has kept a continuation. Later code has defined `f` again, and this form relies on the new one. If somebody calls the continuation, then the old one is there again | another name for the new one |
| `this form does something before it defines it again` | checked code uses the name, and in some systems it has no value from the moment when this form begins | the definition first, or in a form of its own |
| `I do not know load yet` | what it does depends on a file, or on the prompt. The same goes for `interaction-environment` | say what it takes and gives: `(believe load (-> String Any))` |
| `there is no type with this name: Shape` | the same for the name of a type | a `define-type`, or `(use Shape)`. For a letter: `(All (A) ...)` around the type |
| `x has no value yet when (f 5) runs`, or `(f 5) can get here, and then x has no value yet` | a definition further down has not run at this moment. If `(f 5)` has nothing to do with it: the name in front was defined before, and other checked code calls it | put the definition first |
| `m is used before this, and there it is something else`, or `the systems do not agree what m is before its definition` | at the top of a program a macro comes after its first use. In the body of a procedure that is no mistake | put the macro first |
| `if the lambda around this is for later ...` | the same in a `lambda` that stands in the middle of a definition. It is looked at where it stands, and that is too early | `(define (show-help) ...)` with a type line, and put the name where the `lambda` was |
| `x has a type line and no definition here` | often a name with a typing error, or a type line for an argument | correct it. An argument gets its type in the type line of the procedure. For something that is defined elsewhere it is `believe` |
| `a body ends with an expression` | the last thing in it is a definition, a type line or an empty `(begin)`. What comes out then is nothing, or not the same on all systems | an expression at the end |
| `in a body the definitions come first` | the standard wants it so, and not every system takes anything else | `(let () ...)` around the definition and all that follows |
| `the systems do not agree what cdr is here` | the program defines `cdr` for itself, further down. After that, what stands above it has the new one on some systems, and keeps the standard one on others | give yours another name |
| `two types have this name` | `x is A and has to be A`, and these are two different ones. Or it is one `All`, and a continuation brings what one call has got into another one, where `A` is something else | another letter in one of the two `All`. Nothing helps in the second case: each call chooses its `A` |
| `this is a type already, so the variable needs another name: Item` | the program has a type `Item`, and an `(All (Item) ...)` too. In a procedure with this type nobody could say which of them `Item` is. For a type of the standard, as `Integer`, it is the same | another letter in the `All` |
| `a typed form defines Integer for itself and means the standard type of this name, and the program has a type Integer too` | only in a file. A form with `(export ...)` keeps a variable `Integer` to itself and has the type `Integer` in a `define-type`, and elsewhere the file has `(define-type Integer ...)` | another name for your type |

**About files:**

| it says | it means | what helps |
|---|---|---|
| `I do not find this library, so I do not know what names it has` | it is not beside the program, and in no folder that was given. It can be one that is made in Rust, or that only this system has | `-I folder`. Or `(only (its name) f g)`, and then a `believe` for `f` and `g` |
| `it comes from (a b) and nobody has checked that` | the library is there, and has no types | `(believe f type)`. Or types for the library, in a file next to it |
| `(a b) was refused, so nobody looks at what imports it` | the complaints above this are about `(a b)` | correct these first |
| `nobody looks at all of f then, and it needs n which comes further down` | there is a `believe` for `f`, so its text is not read, or only for what its type line lets in ([two lines for one procedure](#a-checker-for-files)). And something above the definition of `n` could call it | put `f` below `n` |
| `nobody looks at f then, and it gives other values to n` | the same. But who reads the rest has to know what is put into `n` | a type line in place of the `believe`, and a `trust` inside, at the place where it is needed |
| `more than its type line says can be believed only of a procedure, and this is none` | in the file of types, a variable has a type line and a `believe` | one of the two |
| `this is exported, so it needs a type line` | others will use it, and they see only its type | `(: f (-> ...))`. If it is for nobody, take it out of the exports |
| `it gets other values, and only its own library sees when` | an exported variable that is assigned | export a procedure that gives its value |
| `car is imported, and the systems do not agree what it is if it is defined here too` | the program defines a name that it imports | `(except (scheme base) car)` in the import |
| `a macro has looked for in before, as a name that means nothing` | `(for x in l)`, and further down something is called `in` | another name for that |
| `a macro looks for the in of its library here, and this is another one` | the library defines the word that its macro looks for, and does not export it, or you have another one | import the word too, if the library exports it. Or another name for yours |
| `(a) is in two files, x/a.sld and y/a.sld` | the systems look into the folders in another order | take one of them away, or give fewer folders |
| `in a.sld I want this library, and nothing else` | after the library the file has a program, or a second library | give each a file of its own |
| `I cannot read this: 1+0i` | see the table above: not all systems read this, or not as the same thing | write it in another way |
| `there has to be a blank after a` | in `a"b"` or `a'b` some systems see one thing and some two | a blank |
| `these libraries import each other` | `(a)` needs `(b)`, and `(b)` needs `(a)` | what both need goes into a third one |
| `this system reads something else here than I do` | a way to write something that is not in the standard, or not the same on all systems | write it in another way |

**About conditions:**

| it says | it means | what helps |
|---|---|---|
| `nothing with this name is known here: m` | a test in a type can only mention what stands before it in the same type, and what has a name around the type line | give the argument a name, `(m : Integer)` |
| `this comes further on, so the condition has to stand there: v` | the same, and `v` is the name of an argument further to the right | `(-> (i : Natural) (v : Vector where (< i (vector-length v))) ...)` |
| `the type of a field can only mention this field, and no other one` | [above](#the-types) | the condition goes to the procedures that need it, or an `assert` or a test into them |
| `there is no type with this name, and a value with a name is written (i : Natural)` | in `(i Natural)` the colon is missing | `(i : Natural)` |
| `this is not a test that a type can use: (integer? x)`, or `this cannot stand in a type: (max a b)` | see [above](#the-types) for what is possible | say it in another way, such as `(<= a m) (<= b m)`. Or with `assert` in the program |
| `in a condition this has to be Integer: x` | sums and comparisons are for whole numbers | `Integer` for `x`, if it is one |
| `this product is too large for a type: ...` | more than four factors | a name for a part of it |

**About the border, your own tests in types, rules and lemmas:**

| it says | it means | what helps |
|---|---|---|
| `... cannot pass the border` | nothing can look at values of this type from outside | [chapter 16](#16-typed-code-meets-other-code). Let another type stand in the type line of what is exported |
| `a type asks for big? - then it needs a type line` | a type uses your test, and nobody has said what one may ask it about | `(: big? (-> Integer Boolean))` |
| `I do not see that full? always gives the same answer for the same arguments, so a type cannot speak of it` | the test reads something that can change. The line below it says what | give it only what never changes, such as numbers, symbols and lists. Vectors and strings can change |
| `I do not see that f? always ends, so I do not read what its answer means` | this comes below another complaint. The test may stand in the type, but the checker goes by its name alone ([chapter 12](#12-your-own-tests-in-types)) | let one argument get smaller at each call. Or settle the condition with `assert` or a lemma |
| `there is no type rule with this name: format-type` | the rule has to be there when the form with `believe` is checked | `(type-rule! 'format-type ...)` before it |
| `the type rule format-type gives ...`, or `the type rule format-type ends with an error for ...` | what the rule has answered is no type for a procedure, or the rule itself is wrong | call the rule yourself, with the types that stand in the message |
| `the type rule format-type gives its answer when something else has been checked, or has run` | it has left the checker with a continuation, and came back when the program had gone on. What the checker knew of other names is old by then | a rule that just returns its answer |
| `the theorem T has to prove ...` | the type of the lemma says something else than the theorem. Below it is what the proof library says | `(statement-of 'type)` shows what a theorem has to prove |
| `the proof of T has a hole: sorry`, or `the theorem T rests on the axiom A` | somebody believes this, and nobody has proved it | `believe`, if you do too |
| `this type cannot be a lemma: ...` | the translation knows only natural numbers, `+`, `*` and comparisons | say it with these |

## 20. How it is built, and how it is tested

### The parts

The library is in [`lib/patina/typed/`](../lib/patina/typed/), in plain Scheme. Types as sets are in three files, and
what conditions need is in two more: `arithmetic.scm`, which knows nothing of types or programs, and `facts.scm`.
These five are a fifth of the whole, and with them one can already ask whether one type is inside another one. The
checker is three times as long. `typed` with its guards has about 1,100 lines, and the reader of files 600. In this
order the files are easiest to read:

| file | lines | what it does | chapter |
|---|---|---|---|
| `lists.scm` | 17 | small things that all the others need | |
| `types.scm` | 310 | types as sets: what is in both, in one or the other, in the first and not in the second | 2, 3 |
| `inside.scm` | 258 | is every value of this type in that one? Also what `A` is, at a call | 2, 5, 6 |
| `notation.scm` | 525 | types as people write them, and back | 19 |
| `arithmetic.scm` | 219 | sums, and whether some of them can all be true | 10 |
| `complain.scm` | 104 | complaints; and it counts the work, so that there always is an answer | 19 |
| `facts.scm` | 460 | what is known at a place, what a new fact adds to it, and what follows from all of them | 4, 9, 10 |
| `look.scm` | 245 | an expression, and what comes out of it | 3 |
| `hints.scm` | 115 | what helps, for a complaint that does not say it itself | 19 |
| `forms.scm` | 294 | `if`, `cond`, `let` and the other forms | 4 |
| `rules.scm` | 367 | `car`, `not`, `eq?`, `<`, `+` and the others for which a type says too little | 4, 9 |
| `lambdas.scm` | 103 | procedures, held against their type lines | 5 |
| `calls.scm` | 315 | calls, and what `A` is at each of them | 5, 6 |
| `texts.scm` | 343 | procedures without a type line, and loops | 5, 8 |
| `guesses.scm` | 82 | what could stay true in every round of a loop | 11 |
| `cells.scm` | 132 | what can change: variables that somebody assigns, and new vectors | 7 |
| `definitions.scm` | 385 | a program or a body from top to bottom: what has a value when | [here](#what-happens-to-a-program) |
| `kept.scm` | 263 | does the program keep a continuation, and what can happen twice then | 7 |
| `records.scm` | 134 | what a `define-record-type` defines | 7 |
| `steady.scm` | 542 | which tests of a program may stand in types, and what their answers mean | 12 |
| `constants.scm` | 133 | what a test of the program says to constants | 12 |
| `computed.scm` | 138 | types that a rule computes for each call | 13 |
| `lemmas.scm` | 71 | the statement that a theorem has to prove. `proof.sld`, next to it, asks the kernel | 15 |
| `macros.scm`, `expand.scm` | 881 | what a macro stands for | [here](#what-a-macro-stands-for) |
| `shapes.scm`, `table.scm`, `front.scm` | 593 | how each form is written; what standard Scheme has; `check-forms` | 19 |
| `islands.scm`, `standard.scm`, `marks.sld` | 366 | `typed`; and what the names of standard Scheme mean at a place | [here](#how-typed-is-made), 16 |
| `known.scm` | 654 | what is remembered of the forms before, `use`, and what is defined again | 16 |
| `guards.scm` | 391 | what stands at the door of a form with `(export ...)` | 16 |
| `imports.scm` | 263 | what a name from an import means, and what others can know of a library | [19](#a-checker-for-files) |
| `reader.scm`, `files.scm` | 616 | reading a file and its places; finding libraries; the summary | [19](#a-checker-for-files) |

Most of this is not deep, and it adds up: Scheme has some forty forms and 297 standard procedures, and each needs its
few lines. A checker for a language with fewer forms would be much smaller. The heart of it, without which nothing
works, is `types.scm`, `inside.scm`, `facts.scm`, `look.scm`, `forms.scm`, `calls.scm`, `texts.scm` and
`definitions.scm`.

Some questions about types are as hard as any puzzle. Three pigeons are to sit in two holes, one in each. Can they?
[`limits.scm`](../crates/patina-tests/tests/scheme/typed/limits.scm) asks this as a question about types, and the
library knows the answer. With four pigeons and three holes it gives up, and says no, as it does when it does not
know.

### What happens to a program

The checker follows the program as it runs, from top to bottom. The names in brackets are those of the procedures that
do it, most of them in [`definitions.scm`](../lib/patina/typed/definitions.scm):

1. In the place of each use of a macro comes what it stands for (`expand-program`, in `expand.scm`). If something is
   not written as it has to be, it ends here.
2. The program is split into its *items*: definitions, type lines, types and expressions (`items-of`). Each gets a
   number. Every complaint belongs to an item.
3. Is a name defined twice? Has one a type line and no definition? (`check-names!`) Then all types are read at once,
   because they can mention each other, and after them the type lines.
4. The items are looked at in their order. What one of them has shown is known in the next (`run-items`).
5. When a procedure is defined, nothing happens yet. Its turn comes when its name is mentioned for the first time,
   because from then on somebody can call it (`use!`). If it has a type line, it is looked at right after the item
   that mentions it, and its arguments are what the line says. If it has none, it is looked at on the spot, because
   now one has to know what it gives. At a call its text is read for the arguments of this call (`apply-text`, in
   [`texts.scm`](../lib/patina/typed/texts.scm)). If it is handed on, the place that takes it says for which ones. And
   if it calls itself, it is read in rounds, as a loop is (`in-rounds`).
6. Procedures that nobody has mentioned are looked at in the end (`look-at-the-rest!`), and so are those without a
   type line whose text nobody has read (`look-at-the-unread!`).
7. If it turns out on the way that a variable is assigned, or that a vector gets something new, the checker goes back
   to the place where the variable begins, and this time it knows (`settled`, in `cells.scm`). What it has said since
   then is forgotten.
8. The complaints are printed, in the order of the items.

`check-forms` remembers nothing. What it gets the next time is another program. What `typed` has accepted is
remembered, with its types and values, in [`known.scm`](../lib/patina/typed/known.scm).

Why does it matter when a procedure is looked at? Because everything that it mentions needs a value by then. This is
one of the tests:

```scheme crates/patina-tests/tests/scheme/typed/definition-messages.scm
  (says ("size: in (string-length name)"
         "   (define n (size)) can get here, and then name has no value yet")
    (: size (-> Integer))
    (define (size) (string-length name))
    (define n (size))
    (define name "abc"))
```

`size` itself is right. If the last two lines change places, nothing is wrong, and if nobody calls `size` before
`name` is defined, nothing is wrong either. Only the order shows it. A procedure can also be put somewhere and wait
there, as in `(define commands (list (cons "help" help)))`. Then it counts as mentioned when somebody mentions
`commands`. The beginning of `definitions.scm` has the whole rule.

### How `typed` is made

`typed` is written with `syntax-rules`, all but one small part of it, and so it runs on every Scheme. This is its heart:

```scheme lib/patina/typed/islands.scm
(define-syntax seen                     ; the names of the text, as they are before it defines any
  (syntax-rules ()
    ((_ used names form ...) (cons (marks-in (used names form ...)) (meanings-in (form ...))))))
(define-syntax checked                  ; what `remember!` needs, or an error
  (syntax-rules ()
    ((_ seen own (x ...) #f form ...)
     (look-first '(form ...) seen (list (value-named x x) ...) (names-inside x ...) own
                 (values-named value-named form ...) #f))
```

`look-first` is a procedure, and it calls the checker. It cannot see the program. So the macro hands it everything
that it has to know, and for that it writes the same forms down four times:

* `'(form ...)` is quoted. That is data, lists and symbols, and this is what the checker reads.
* `(marks-in (used names form ...))` says which names in it are the same. More about that below. `used` are the
  names of `(use x ...)`, and `names` those of `(export name ...)`, if there are any.
* `(meanings-in (form ...))` goes through the text and asks for each name in it whether it means here what it means in
  standard Scheme, in the way of `standard-upcase?` in [chapter 16](#from-one-typed-to-another). The checker learns,
  for example, that `string-length` is the standard one, and that `size` is none of them. This is asked when the
  program is read. By the time it runs, somebody can have defined a `string-length`. So the checker gets a test as
  well, and compares the two procedures at that moment.
* `(values-named value-named form ...)` finds the names that the forms define. For each one it makes a pair, `(cons
  'size (lambda () size))`. The checker cannot ask a symbol for its value. But it can call this procedure, now or
  later, and gets what the variable holds then. This is how `use` finds things by their values, and `(value-named x
  x)` makes such a pair for each name that is used.
* `(names-inside x ...)` is for Gauche: which of the used names nothing has at the top of the program. Those are
  variables of a procedure. If such a name is defined at the top later, that is another variable.
* `(own typed:run)` makes a procedure that reads `typed:run`, the variable in which `typed` keeps what the checker says.
  So the checker can see whether the form stands in the body of a procedure, and runs there for the first time: then
  this variable is undefined. At the top of a program reading it is an error until it has a value. In chibi both look
  the same, and there a macro looks at the place where it stands.

If the answer is yes, the forms stand there once more, as they are, and run. The type lines are among them. But
`:` is a macro too, and it stands for nothing. What runs is what would run without `typed`, and that is what it means
that types are **erased**. No type is there any more when the program runs, and nobody looks at one.

After the last definition there is one more step, `(remember! run ...)`. It calls the procedures again, and the
checker remembers the values. If an error leaves the form before that, what it has defined stays unknown. `run` is
what the checker has returned. The same form can be running twice at one time, in a procedure that calls itself, and
without it the values of one run went to the types of the other. As long as a form has not come to this step, no other
one may rely on something that it is going to change.

Three things make it longer than it looks here. `(lambda () if)` is an error, so there is a list of all words that are
no variables. And a definition may not stand everywhere. If the forms define something, then in some systems the check
in front of them has to be a definition as well. So it is `(define-values (typed:run) (checked ...))`, and since a
macro has brought in the name `typed:run`, nobody else can see it.

The third is `seen`, which is a definition of its own in front of the check. It asks what the names mean before the
forms define any of them: a form can give `x` another type only if it can say that `x` is the one from before. But a
system may read all definitions that a macro has made before it expands any of them, and then it is too late to ask. So
this one is `(first (define-values (typed:seen) (seen ...)))`. Most systems take the definitions one after the other, and
there `first` does nothing. For Patina it is a word of its own ([#1640](https://github.com/avalonalex/patina/issues/1640)).

Why does it have to be said which names are the same? They are written alike! But perhaps a macro has written them:

```scheme
(define x "text")
(define-syntax define-adder
  (syntax-rules ()
    ((_ name e) (typed (: name (-> Integer Integer)) (define (name x) (+ x e))))))
(begin
  (define-adder add-size (let ((x "abc")) (string-length x)))
  (add-size 1))
(define-adder add x)
```
```text
4
add: in (+ x x)
   I do not know x - it is no variable here
   if it comes from a library, say what it takes and gives: (believe x (-> ...))
```

In `(+ x x)` the first `x` is the parameter from the template, and the second one is the text. The procedure would add
a text to a number. But a quoted name is only a symbol, and then both are one. Until
[#1434](https://github.com/avalonalex/patina/issues/1434) the checker took both for the parameter, and accepted this.
Now `marks-in` gives it the same forms once more, with a number in place of each name that comes from a template. Two
names with different numbers are two, and the checker treats them as it treats names from macros in the text
([below](#what-a-macro-stands-for)). So `add-size` is right, and `add` is not.

It says no more than it has to: a name that the form takes from outside, with `use` or `believe`, can come from the
template and from the program, and mean one thing. For that `marks-in` also says which of these names mean the same
outside. If they do not, or if the form defines such a name for everybody, then no other form could say which of the
two it means, and the checker refuses the form.

`syntax-rules` could find all this out, by comparing each name with all others. For a form with 2,000 names that takes
chibi 7 seconds. So [`marks.sld`](../lib/patina/typed/marks.sld) is the one place in this library where each system has
its own way: a word of its own in Patina, and in chibi and Gauche the macros that they have besides `syntax-rules`. In
any other system `marks-in` finds nothing, and there two such names are taken for one. How to remember something about
a value without keeping it, for [forms that run again](#from-one-typed-to-another), is different in each system
too, and so it stands there as well.

With `(export name ...)` the forms go into a body, and what comes out of it is guarded:

```scheme lib/patina/typed/islands.scm
       (first (define-values (typed:seen) (seen used (name ...) form ...)))
       (define-values (typed:run) (checked typed:seen (own typed:run) used (name ...) form ...))
       (define-values (typed:values)
         (let ()
           (with-behind used form) ...
           (guarded typed:run (list name ...) (values-named value-named form ...))))
       (define-in-turn typed:values name ...)
```

`guarded` returns the values of the names, in their wrappers, and `define-in-turn` gives each name the next one of
them. (All at once would be nicer. But in Gauche, `define-values` cannot take more than twenty.) `guarded` gets the
values of all other names in the body as well. A condition can mention a variable that nobody outside knows, and the
guard has to read it. And the test of a record type may be a secret of the body, but the guard needs it. The checker
has said which types can be guarded before anything runs. For that it makes each guard once with nothing in it, and
looks whether one of the types refuses.

The forms can define a `list` of their own. That changes nothing here, since this `list` is the macro's, and means
what it means where `typed` is defined.

`with-behind` is there for names that come through `use`. If a guard is found under one of them, the definitions of
the form stand in a `let` that gives the name to the procedure behind it.

### What a macro stands for

A Scheme system replaces each use of a macro by what the macro makes of it, and only then the program runs. The
checker has to see the same program. It cannot ask the system for it, since standard Scheme has no way to do that. So
it has an expander of its own. `(expand-forms '(form ...))` shows what comes out. It is in `(patina typed check)`.

```scheme crates/patina-tests/tests/scheme/typed/check-macros.scm
  (test-equal "each variable gets a name that nobody else has"
    '((define (f |tmp 1| |other 2|)
        (let ((|tmp 3| |tmp 1|)) (set! |tmp 1| |other 2|) (set! |other 2| |tmp 3|))
        (list |tmp 1| |other 2|)))
    (expand-forms
      '((define-syntax swap!
          (syntax-rules () ((_ a b) (let ((tmp a)) (set! a b) (set! b tmp)))))
        (define (f tmp other) (swap! tmp other) (list tmp other)))))
```

Written out by hand, `(swap! tmp other)` would be `(let ((tmp tmp)) (set! tmp other) (set! other tmp))`, and that
exchanges nothing. The macro has a `tmp` of its own, and the procedure has one too. Scheme promises that they stay
two. (One says that its macros are *hygienic*.) Here they do, because every variable that is not one of the whole
program gets a name with a number in it. After that a name means the same wherever it stands. So the rest of the
checker does not have to know that there are macros. (The checker for files uses the same trick for `(typed (export f)
...)`. All that such a form defines gets a name with a number, `f` as well, and behind the last form it writes
`(define f |f 7|)`.)

How does it do that? A template can bring in a name, as `swap!` does with `tmp`. Such a name is wrapped up at each
use, with a note where the macro was defined. When a form binds the wrapped name, it becomes a new variable, and the
program's own `tmp` is still the old one. When nobody binds it, as with `let` and `set!` here, the wrapping comes off,
and the name means what it means *where the macro was defined*. That is the whole trick, and it is short. What is long
is everything else: patterns with `...`, macros that define macros or procedures, and the question from which place on
a macro is there.

A mistake here would be a hole in everything, because then the checker looks at another program than the one that
runs. The tests run each program twice, as it is and as the expander has made it, and both have to give the same. And
another program wrote 12,000 small programs with macros, in which nearly all variables were called `a`, `b`, `x`, `y`
or `t`. The checker had an answer to 5,525 of them, and none was wrong. The others it refused. Many of these had a
mistake, and with the rest the systems do not agree, or might not.

Some of what it found was not about the checker, because the systems often disagree about macros. Patina took two
variables for one, if their names were the same and a macro had bound only one of them. That
[has been repaired](https://github.com/avalonalex/patina/issues/1447). In chibi, what a macro has made can change a
macro of the whole program, when it defines one with the same name. In Gauche, a symbol quoted by a macro can
be different from the same symbol written by hand, and a macro that comes from a macro can take the wrong one of two
variables. Each time the standard says what is right. But the promise of the checker is about programs that run, on
systems as they are. So it refuses these programs, and says why.

### The tests

They are in [`crates/patina-tests/tests/scheme/typed/`](../crates/patina-tests/tests/scheme/typed/), and they run with
all the others that Patina has. (The larger numbers are rounded.)

| what | how many | |
|---|---|---|
| programs that are accepted, and give the right value | 1,150 | `(good form ... value)` |
| programs that are refused, and fail when they run | 700 | `(bad form ...)` |
| the same, but they would run for ever, or only some systems notice the mistake, or it is in the types | 590 | `(refused form ...)` |
| programs that are refused although they run | 110 | `(strict form ... value)`: what one would like to have, and what is wrong without failing |
| complaints, letter by letter | 540 | `(says (line ...) form ...)` |
| `typed` forms that follow each other, and what their guards say | 450 | [chapter 16](#from-one-typed-to-another) |
| a few small files, and all that the checker says about them | 220 | [chapter 19](#a-checker-for-files). The files are in the test, not on the disk |
| whole programs, each of them also with several mistakes, one at a time | 30 | `(program "name" (form ...) value change ...)` |
| the examples of the report on Scheme | 295 | 22 are refused, and there it says why |
| known holes | 21 | [chapter 17](#the-promise-exactly). If one is closed, its test fails |
| the exercises | all | with their answers: [`exercises.scm`](../crates/patina-tests/tests/scheme/typed/exercises.scm), and for chapter 3 [`forty-lines.scm`](../crates/patina-tests/tests/scheme/typed/forty-lines.scm) |
| pairs of types, held against a world of 60 values | 3,600 | [chapter 17](#every-rule-asked-about-everything) |
| calls of the standard procedures | 42,600 | the same |

And some are programs of their own, in [`scripts/typed/`](../scripts/typed/):

| what | how many | |
|---|---|---|
| libraries of Patina that have types | 10 | [chapter 19](#libraries-that-have-types), with 144 right uses and 97 wrong ones |
| type lines of these libraries, each asked with random values | 212 | that [found two mistakes](#libraries-that-have-types) |
| wrong versions of these, of a heap sort, and of the [sudoku solver](#a-whole-program) | 96 | 82 are refused. For each of the others the list says why that is no mistake of the checker |
| weakened checkers | 184 | [chapter 17](#a-program-for-every-rule) |
| places that say no, each with its reason | 303 | the same |
| programs changed at random | as many as there is time for | [chapter 17](#programs-that-nobody-wrote) |
| the examples of this document | all | each is run, and has to print what stands here |

A `bad` program is run as well, and has to fail. Without that one collects programs that the checker *should* accept,
and is proud of refusing them. For the same reason each `good` program is checked a second time with `(car 5)` at its
end. If that is accepted too, then the checker believes that the end is never reached, and its yes was worth nothing.

Everything runs on four systems: both backends of Patina, chibi, and Gauche. They have to agree letter by letter. If
they do not, then the checker relies on something that the standard leaves open, or one of the systems has a mistake.
Both have happened. (Gauche 0.9.15 translates a certain kind of small loop wrongly, and so one procedure of the
checker gave another answer there. Now it is written in another way. It happened again with the reader of libraries.)

```bash
scripts/typed/check-document.py --all-hosts       # this document, on all four
scripts/typed/libraries.py                        # the libraries that have types, and whether each line is true
scripts/typed/refusals.py --quick                 # does each place that says no have a reason?
scripts/typed/gallery.py                          # the weakened checkers
scripts/typed/random-programs.py 60               # changed programs, for 60 seconds
scripts/typed/random-programs.py 60 --planted     # right programs with one mistake put in
scripts/typed/random-programs.py 60 --again       # a continuation comes back, and all is defined once more
scripts/typed/random-programs.py 60 --types       # types without an end, and many that name each other
scripts/typed/random-programs.py 60 --borders     # several typed forms, and code that nobody has checked
scripts/typed/gallery.py --random=600 --right     # do such programs find the weakened checkers?
target/release/patina scripts/typed/small-world.scm 60
```

All but the last but one run each time that somebody wants to change Patina, the random ones for less than a minute.

## 21. How fast it is

When a program runs, types cost nothing, since there are none. What costs time is the check. These are seconds of
computing time on a laptop (an Apple M4 Pro), from a cold start:

| | lines | Patina | Patina `--tree-walker` | chibi | Gauche |
|---|---|---|---|---|---|
| loading `(patina typed)` | 8,200 | 0.5 | 0.7 | 0.5 | 0.4 |
| and a `typed` around 50 small procedures | 250 | 0.8 | 2.3 | 1.3 | 1.0 |
| and around 200 of them | 1,000 | 1.7 | 8.0 | 4.3 | 2.9 |
| loading `(patina typed files)` | 8,700 | 0.5 | 0.8 | 0.5 | 0.4 |
| and a heap sort and an insertion sort, with their types | 180 | 0.9 | 19 | 2.7 | 1.7 |
| and the sudoku solver with 5 type lines | 170 | 1.4 | 40 | 5.3 | 3.6 |
| and the same solver with 21 type lines | 185 | 0.7 | 6.7 | 1.3 | 0.9 |
| and the ten libraries that have types | 1,600 | 1.6 | 49 | 10 | 3.9 |
| `(patina typed notation)`, which has the words and no checker | 42 | 0.01 | 0.01 | 0.1 | 0.1 |

The half second for loading is the price that one pays most often. With a faster start, for example by keeping the
library in a compiled form, it would go away. Programs with many indexes take the longest. Each index is a question
about sums, and in a loop it is asked in each round.

### What can take long

Reading a procedure at each call has a danger. Here each procedure calls the one before it twice:

```scheme
(define (doubled n)
  (define (name i) (string->symbol (string-append "f" (number->string i))))
  (let next ((i n) (forms (list (list (name n) 0))))
    (if (= i 0)
        (cons '(define (f0 x) (+ x 1)) forms)
        (next (- i 1)
              (cons `(define (,(name i) x) (,(name (- i 1)) (,(name (- i 1)) x)))
                    forms)))))
(doubled 2)
(check-forms (doubled 6))
```
```text
((define (f0 x) (+ x 1)) (define (f1 x) (f0 (f0 x))) (define (f2 x) (f1 (f1 x))) (f2 0))
#t
```

With each further procedure the text of `f0` is read twice as often: 64 times for six, a million times for twenty. For
twelve the checker needs about half a second. What does it do for twenty?

```scheme
(check-forms (doubled 20))
```
```text
f0: in (+ x 1)
   this takes too long: type lines for the procedures that it uses will help, or ann around a lambda
   this is what it does for (f0 x)
   this is what it does for (f1 (f1 x))
   this is what it does for (f2 x)
#f
```

It stops in less than a second, and says what to do. **The checker always answers.** There is a limit for everything
that could go on for ever:

| what | how much of it | what the checker says then |
|---|---|---|
| steps for one form of the program | 100,000 | `this takes too long` |
| steps for all forms together | 200,000 | `what stands before this has taken too long, so nobody looks at the rest` |
| procedures without a type line that call one another in a chain | 300 | `this takes too long` |
| rounds for a loop, or for a procedure that calls itself | 40. If a type in it has more than 100 parts, ten | `the type of this grows and grows` |
| rounds for a variable that is assigned; for a new vector; for what `A` is at a call | 20; 8; 6 | the same |
| parts of the type of such a variable, or of one in a loop | 1,000 | the same |
| lists for one `map` | 50 | `so many lists at once take too long` |
| uses of macros inside one another | 400 | `macros make more and more of this, and it does not seem to come to an end` |
| steps for the macros of one form; of all forms | 200,000; 5,000,000 | the same |
| parts of a form when its macros are gone | 100,000 | the same |
| words in a type | 1,000 | `this type is too large` |
| steps for one question about types | 30,000 | that the one has to be the other |
| steps for one question about sums | 3,000 | `I cannot see that` |
| files that are put into other files | 500 | `these files include each other, or there are too many` |

If one of these is reached, the program is refused, never accepted. In a few other places the checker does not stop,
but knows less from there on. If a written list has more than eight elements, it knows one type for all of them, and
how many there are. If the type of a value has more than 10,000 parts, it only knows what kind of value this is, such
as a list, and not what is in it. And of a `cond` with very many clauses it forgets what each of them has shown.

Loops in loops are the other case. A loop is read about three times, and in each of these rounds the loop inside of it
is read three times again. Three loops in each other are nothing, nine take the checker more than half a second, and
with ten it stops. A `(: loop (-> ...))` saves the rounds of its own loop. And if the inner loops become a procedure
with a type line, they are read once.

With a type line each procedure is read once, and the twenty take no time at all:

```scheme
(define (with-lines forms)
  (append (map (lambda (form) (list ': (car (cadr form)) '(-> Integer Integer)))
               (reverse (cdr (reverse forms))))
          forms))
(check-forms (with-lines (doubled 20)))
```
```text
#t
```

This is the rule for large programs: a type line is a wall, and what is behind it is read once. The table shows it for
the sudoku solver. It is accepted with five type lines. But then the other 16 procedures are read where they are
called, again for each call, and in each round of a loop. With a line for each of them, which are [16 more
lines](../examples/typed/sudoku-all.types), the check takes 0.2 seconds in place of 0.9, without the loading. And with
type lines at the borders of files, a change in one file has effects in this file only.

**For two kinds of types there was no answer, for a long time.** A type can say that a list has no end, as
`(define-type Zeros (Pairof 0 Zeros))` does. No value is like that, but one can write it down. How long is such a
list? It is one longer than its `cdr`, and that is one longer than its own `cdr`, and so on. The other kind were ten
types that all name each other. The checker looked for something inside of them, on every way from one to the next,
and there are millions of ways. Now it asks first whether a list of this type can end at all, and it looks into each
type once. And since then a program makes up such types and asks only one thing: does an answer come? At first it
made up no types with an `A`, and no tests that go down such a type. The same fault was in both, and somebody else
found it: a program tries only what it has been told to try.

### Measure first

One of the tests turned a vector of vectors over, so that rows become columns. It had ten lines, with two loops, and
the first version of the checker needed 2.5 seconds for it. Where did they go? A count said: into sums. The method of
[chapter 10](#10-how-a-machine-does-sums) was asked 6,882 times.

So the method was made faster. In place of names such as `(vector-length v)`, which are long to compare, it worked
with numbers. It was a nice idea, and it gained nothing: to replace the names took as long as had been saved. A second
count helped. Of the 6,882 questions, 5,765 had been among the last forty. A loop is read in several rounds, and in
each round most of its lines ask what they have asked before. From then on the last forty answers were kept, which
took eight lines, and 0.6 seconds were left.

The second version keeps old answers too, and one thing more. If the sums can all be true, the method finds numbers
for which they are. The next question is often about nearly the same sums, and then the old numbers are an answer to
it as well. To try that is a matter of adding them up. For the sudoku solver 6,167 questions were asked. 1,506 times
it was an old one, 3,232 times the old numbers did, and only for the other 1,429 the method had to work. With both,
the check took 1.5 seconds, and without them 2.8.

There are two things in this for any program. Before you make something faster, count how often it is done, and how
often in vain. And the memory for old answers was easy to add, because the answer to a question about sums depends on
the question and on nothing else. A procedure that is *steady* ([chapter 12](#12-your-own-tests-in-types)) can be
given a memory at any time.

# Appendices

## A. Side by side with Typed Racket and TypeScript

The same small programs, written in the way of each language, and checked on 28 December 2026: this library, Typed
Racket (9.4.0.10, the nightly version), and TypeScript 6.0.3 with its option `strict`. (Version 7.1 is newer. It is
meant to check in the same way, and was not asked.) "Fails" means that the program was accepted and goes wrong when it
runs. The programs are in [`compared.txt`](../PRD/study/typed/compared.txt), and those for this library in a test,
[`compared.scm`](../crates/patina-tests/tests/scheme/typed/compared.scm).

| a program that ... | here | Typed Racket | TypeScript |
|---|---|---|---|
| forgets one case of something that can be anything | refused | refused | refused |
| takes an element at an index that may be out of range | refused | accepted, fails | accepted, fails [1] |
| takes the first element of a list that may be empty | refused | accepted, fails | accepted, fails [1] |
| goes one step too far in a loop over a vector | refused | accepted, fails | accepted, and gives not a number [1] |
| divides by a number that may be zero | refused | accepted, fails | accepted, fails [3] |
| lets somebody write a string into a vector of numbers | refused | refused | accepted, fails |
| relies on a test of a variable that another procedure assigns | refused | refused | accepted, fails |
| calls a procedure that has no type line | accepted | refused [2] | refused [2] |
| has a small procedure without a type line inside of another one | accepted | refused [2] | refused [2] |
| tests with a procedure of its own, without a type line | accepted | accepted | accepted |
| collects a list in a loop that starts with `'()` | accepted | refused [2] | accepted [4] |
| is `(map cons '(a b c d) '(1 2 3 4))` | accepted | refused | - |

[1] TypeScript has an option for this, `noUncheckedIndexedAccess`. With it every element that is taken by an index may
be `undefined`, also where the index was compared with the length. Only a test of the element itself helps. [2]
Accepted if the types of the arguments, or of the loop variable, are written down. [3] With whole numbers of any size,
`bigint`, as in the program that was tried. With `number` nothing fails, and the result is `Infinity`. [4] If the list
is changed in each round. If it is made anew each time, as in Scheme, its type has to be written down.

That does not make this library better than the other two. Both have been used for years on large programs, which this
one has not, and both check a larger language, with classes, which Scheme does not have. Typed Racket has [refinements
with numbers](https://docs.racket-lang.org/ts-reference/Experimental_Features.html) too, as an experiment that one has
to switch on. What the table shows is where the border was drawn. TypeScript says openly that to accept no wrong
program is [not one of its goals](https://github.com/microsoft/TypeScript/wiki/TypeScript-Design-Goals).

The notation differs little from Typed Racket's:

| here | Typed Racket | TypeScript |
|---|---|---|
| `(: f (-> Integer String))` | the same | `function f(n: number): string` |
| `(U Integer #f)` | the same | `number \| undefined` |
| `(Listof A)`, `(Vectorof A)`, `(All (A) ...)` | the same | `A[]`, `A[]`, `<A>` |
| `(-> Any Boolean : String)` | the same | `(x: unknown) => x is string` |
| `(i : Integer where (< i n))` | `(Refine [i : Integer] (< i n))` | - |
| `(assert (string? x))` | the same, or `(assert x string?)` | `if (typeof x !== "string") throw ...` |
| `(trust e T)` | - (`cast` looks when the program runs) | `e as T`, or `e as unknown as T` |
| `(believe f T)` | `(unsafe-require/typed ...)` | `declare function f...` |
| `(typed (export f) ...)` | what a module in `typed/racket` does by itself | - |

## B. Often said, and not so

| often said | and what is true |
|---|---|
| Languages without type lines have no types | In Scheme each value carries a mark of its kind, and `string?` looks at it. What is missing is somebody who looks at the program before it runs. And in Haskell most programs need no type lines: the types are found and checked all the same |
| Well-typed programs do not go wrong | [Milner's](https://homepages.inf.ed.ac.uk/wadler/papers/papers-we-love/milner-type-polymorphism.pdf) sentence is about a small language and about two kinds of "wrong". A division by zero, an empty list and an endless loop were not meant |
| Types prove that a program is right | They prove what they say, and that is usually little. `(-> (Listof Integer) (Listof Integer))` fits a sort, and also a procedure that always returns `'()` |
| Types replace tests | A type speaks about all inputs, and about few properties. A test can ask about any property, and does it for one input |
| Experiments have shown that types help | [Most studies find very small effects, if any](https://danluu.com/empirical-pl/), and the few that find larger ones have faults. Of 400 public JavaScript mistakes, [15 percent](https://blog.acolyer.org/2017/09/19/to-type-or-not-to-type-quantifying-detectable-bugs-in-javascript/) would have been found by types |
| A checker needs a compiler | This one is a library |
| Types make programs fast | They can, if the compiler relies on them. Here nothing does ([chapter 18](#types-are-gone-when-the-program-runs)) |
| Dependent types need proofs | Not if they are conditions with sums, as in chapter 9: there a machine finds the reasons. If types are computed by running programs, even `0 + n = n` needs a proof ([chapter 14](#14-when-types-are-programs)) |
| If the checker refuses a program, the program is wrong | Or the checker does not see why it is right. The message tries to say which |

## C. What is left out

| what | why, and what one can do |
|---|---|
| **A vector that is only read.** `(Vectorof Integer)` does not fit `(Vectorof Real)`, although reading would be harmless | a type `(Reading A)` would do it, and every procedure that only reads would have to say so. Now: write `(All (A) ...)`, or make a copy with `vector-map`, as in `(vector-map (lambda (x) x) v)`. (What `vector-copy` returns has the type of the old one) |
| **"For all" about elements**: a vector is sorted, all elements are different | a condition speaks about whole numbers and about a list as a whole. For lists: a test of your own ([chapter 12](#12-your-own-tests-in-types)). For more: `(patina proof)` |
| **What a procedure changes** | nothing here says "this writes into its first argument". So nothing is ever learned about what is *in* a vector |
| **That a program ends** | it is looked at only for tests that stand in types |
| **Ports** | one type for reading and writing, for characters and bytes, open and closed |
| **Exceptions** | a type does not say what may be raised. What a handler gets is `Any` |
| **What needs an induction** | the checker multiplies facts with one another ([chapter 10](#10-how-a-machine-does-sums)), and finds no induction but that of a loop, or of a procedure that calls itself. For others there are lemmas ([chapter 15](#15-a-proof-where-the-machine-gives-up)) |
| **Fractions and floats in conditions** | a test on them is remembered. Nothing is calculated, and constants are compared only if they are whole: `(< 3 5)` holds, and `(< 2.5 5)` is not seen |
| **Several procedures of the same name for different types** | Scheme does not have them |
| **Macros of other libraries in a `(typed ...)`** | only a checker that reads files finds them. Or put the macro into the form |
| **`let-syntax`, `letrec-syntax`** | few programs use them. `define-syntax` at the start of a body does the same |
| **Two types with the same values**, such as rows and columns | a type is a set, so the two are one ([chapter 19](#a-whole-program)). Records can tell them apart |
| **`load` and `interaction-environment`** | what they do depends on a file, or on the prompt. `believe` |
| **Other implementations' extensions** | `believe` |

## D. Where to read on

* [Typed Racket's guide](https://docs.racket-lang.org/ts-guide/): short, and most of it is true here as well. The best
  next step.
* Shriram Krishnamurthi, [Programming Languages: Application and Interpretation](https://www.plai.org/): a free book
  that makes a type checker out of an evaluator, and then says where the two part. Chapter 3 of this course begins
  with the same idea.
* Benjamin Pierce, [Types and Programming Languages](https://www.cis.upenn.edu/~bcpierce/tapl/): *the* textbook. Each
  feature with its rules and its proof, and most of them with a small checker.
* Ranjit Jhala and Niki Vazou, [Refinement Types: A Tutorial](https://arxiv.org/abs/2010.07763): conditions with
  numbers, in eight small languages, each with something more than the one before. Chapters 9 to 12, done thoroughly.
* Daniel Friedman and David Christiansen, [The Little Typer](https://thelittletyper.com/): types that are programs, in
  questions and answers, in the syntax of Scheme.
* [The course about `(patina proof)`](PROOF_LIBRARY.md): how to prove, and how a prover works.
* Sam Tobin-Hochstadt and others, [Migratory Typing: Ten Years
  Later](https://drops.dagstuhl.de/storage/00lipics/lipics-vol071-snapl2017/LIPIcs.SNAPL.2017.17/LIPIcs.SNAPL.2017.17.pdf):
  what one learns when one adds types to a language that has none.
* Alexis King, [Parse, don't validate](https://lexi-lambda.github.io/blog/2019/11/05/parse-don-t-validate/): how to
  use types well, in one blog post.

## E. Words

Some of these words do not stand in the course. One meets them elsewhere, and the chapter is the one that explains the
thing.

| word | meaning | chapter |
|---|---|---|
| **annotation** | a type that a programmer writes into a program; here a *type line* | 1 |
| **blame** | who is at fault when a guard finds something | 16 |
| **certificate** | something that comes with an answer and makes it easy to check | 10 |
| **contract** | a condition that is tested when the program runs; here a *guard* | 16 |
| **contravariant** | what the arguments of a procedure are: the direction of *fits* turns round | 5 |
| **dependent type** | a type that mentions a value | 9 |
| **erasure** | leaving out the types before the program runs | 16 |
| **exhaustive** | with a clause for every case | 2 |
| **gradual typing** | letting some parts of a program have types, and others not | 16 |
| **inference** | finding types that nobody wrote | 5, 8 |
| **invariant** (of a loop) | what is true in every round | 11 |
| **invariant** (of a container) | `(Vectorof A)` fits `(Vectorof B)` only if `A` and `B` are the same | 7 |
| **kernel** | the small part of a prover that looks at each step of a proof | 14 |
| **narrowing** | the type of a variable gets smaller by a test; also *occurrence typing* | 4 |
| **parametric** | working the same for every type, without looking | 6 |
| **polymorphic** | having many types, such as `(All (A) ...)` | 6 |
| **refinement type** | a type with a condition, such as `(x : Integer where (< 0 x))` | 9 |
| **SMT solver** | a program that looks whether formulas about numbers, arrays, bits and the like can be true, such as Z3. It may also answer that it does not know | 10 |
| **sound** | a checker that accepts no program that goes wrong. What counts as wrong has to be said | 3, 17 |
| **subtype** | a type that fits another one; a subset | 2 |
| **total** | giving an answer for every argument, and always coming to an end | 12, 14 |
| **tagged union**, **sum type** | "one of these", where each value says which. Scheme's values do | 2 |
| **union** | "one of these" | 2 |
| **widening** | giving up detail in order to come to an end | 8 |
