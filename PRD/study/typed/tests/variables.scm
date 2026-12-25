;;; What the variables of a type stand for: a guess, made with the values first and the procedures
;;; after them, and then a check that each argument fits it.
(import (scheme base) (scheme char) (scheme cxr) (scheme lazy) (scheme case-lambda)
        (scheme inexact) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")
(define-syntax folding                  ; programs with a fold of their own
  (syntax-rules ()
    ((_ kind name form ...)
     (kind name
       (: fold (All (A B) (-> (-> A B B) B (Listof A) B)))
       (define (fold f seed l) (if (null? l) seed (fold f (f (car l) seed) (cdr l))))
       form ...))))
(define-syntax iterating
  (syntax-rules ()
    ((_ kind name form ...)
     (kind name
       (: iterate (All (A) (-> (-> A A) A Natural A)))
       (define (iterate f x n) (if (= n 0) x (iterate f (f x) (- n 1))))
       form ...))))

;;;; What a procedure gives can come back to it.
(iterating good "the same type each time" (iterate (lambda (x) (* 2 x)) 1 10) 1024)
(iterating bad "another type each time" (iterate (lambda (x) (number->string (+ x 1))) 0 3))
(iterating good "a type that takes in both"
  (iterate (lambda (x) (if (string? x) 1 "one")) 1 3) "one")
(iterating refused "a type that grows for ever" (iterate list 1 3))
(folding good "a sum" (fold + 0 '(1 2 3)) 6)
(folding good "reversed" (fold cons '() '(1 2 3)) (3 2 1))
(folding bad "a reversed list can be longer than one"
  (define r (fold (lambda (x acc) (cons x acc)) '() '(1 2 3)))
  (if (and (pair? r) (pair? (cdr r))) (car '())))
(folding good "the first is no number yet"
  (: smallest (-> (Listof Real) (U Real #f)))
  (define (smallest l) (fold (lambda (x best) (if (and best (< best x)) best x)) #f l))
  (list (smallest '(3 1 2)) (smallest '()))
  (1 #f))
(folding bad "it is a number, and no string"
  (define (smallest l) (fold (lambda (x best) (if (and best (string<? best x)) best x)) #f l))
  (smallest '(3 1 2)))
(folding good "two results in a pair"
         (define (evens+odds l)
           (fold (lambda (x r)
                   (if (even? x) (cons (cons x (car r)) (cdr r)) (cons (car r) (cons x (cdr r)))))
                 (cons '() '()) l))
         (evens+odds '(1 2 3 4))
         ((4 2) 3 1))

;;;; Each argument has to fit in the end.
(bad "two procedures that take different things"
  (: both (All (A) (-> (-> A Void) (-> A Void) (-> A Void))))
  (define (both f g) (lambda (x) (f x) (g x)))
  (: show-any (-> (U Integer String) Void))
  (define (show-any x) (write-string (if (string? x) x (number->string x))))
  (: show-next (-> Integer Void))
  (define (show-next n) (write-string (number->string (+ n 1))))
  ((both show-next show-any) "s"))
(bad "what one gives, the other cannot take"
  (: run (All (A) (-> A (-> A Integer) (-> A) Integer)))
  (define (run first consume produce) (consume (produce)))
  (run 1 (lambda (x) (+ x 1)) (lambda () "s")))
(good "and here it can"
  (: run (All (A) (-> A (-> A Integer) (-> A) Integer)))
  (define (run first consume produce) (consume (produce)))
  (run 1 (lambda (x) (+ x 1)) (lambda () 2))
  3)
(good "compose, without a type line"
  (define (compose f g) (lambda (x) (f (g x))))
  ((compose car cdr) '(1 2 3))
  2)
(strict "compose, and nobody says for what"
  (: compose (All (A B C) (-> (-> B C) (-> A B) (-> A C))))
  (define (compose f g) (lambda (x) (f (g x))))
  ((compose car cdr) '(1 2 3)))
(good "compose, and somebody says it"
  (: compose (All (A B C) (-> (-> B C) (-> A B) (-> A C))))
  (define (compose f g) (lambda (x) (f (g x))))
  (: second (-> (List Integer Integer) Integer))
  (define second (compose (ann car (-> (List Integer) Integer))
                          (ann cdr (-> (List Integer Integer) (List Integer)))))
  (second '(1 2))
  2)

;;;; Several values are not one value.
(bad "two values for one"
  (: f (-> Any))
  (define (f) (values 1 2))
  (call-with-values f (lambda (x) x)))
(refused "two values from a thunk whose value is a list's element"
  (: twice (All (A) (-> (-> A) (Listof A))))
  (define (twice f) (list (f) (f)))
  (length (twice (lambda () (values 1 2)))))
(bad "a list of all values"
  (: f (-> Any))
  (define (f) (values 1 2))
  (define-values all (f))
  (if (null? (cdr all)) "one" (car 5)))
(good "values, to a procedure that takes them"
  (list (call-with-values (lambda () (values 1 2)) list)
        (+ 1 (call-with-values (lambda () (values 1 2)) +)))
  ((1 2) 4))

;;;; Procedures as values: the type counts, and no special rule.
(bad "max of nothing" (: call (-> (-> Integer) Integer)) (define (call f) (f)) (call max))
(bad "max of a list that can be empty"
  (: biggest (-> (Listof Integer) Integer)) (define (biggest l) (apply max l)) (biggest '()))
(good "max of a list that has an element"
  (: biggest (-> (Listof Integer) Integer))
  (define (biggest l) (if (pair? l) (apply max l) 0))
  (list (biggest '()) (biggest '(1 3 2)))
  (0 3))
(refused "< of one number"
  (: ordered? (-> (Listof Real) Boolean))
  (define (ordered? l) (if (pair? l) (apply < l) #t))
  (ordered? '(1)))
(refused "max of complex numbers"
  (: biggest (-> (Listof Number) Number))
  (define (biggest l) (if (pair? l) (apply max l) 0))
  (biggest (list (sqrt -4) 1)))
(refused "a list where a vector is wanted" (vector-for-each (lambda (x) x) '()))
(good "map list"
  (: pairs (-> (Listof Integer) (Listof Symbol) (Listof (List Integer Symbol))))
  (define (pairs a b) (map list a b))
  (pairs '(1 2) '(a b))
  ((1 a) (2 b)))
(good "the first clause that takes the arguments runs"
  (define f (case-lambda ((x) (+ x 1)) ((y) (car y)) (all 0))) (list (f 1) (f 1 2)) (2 0))
(bad "and not a later one" (define f (case-lambda ((x) (car x)) ((y) 5))) (f 1))
(bad "also for a type with any number of arguments"
  (: f (-> Integer * Integer)) (define f (case-lambda ((x) (car x)) (xs 0))) (f 1))
(bad "also as an argument"
  (: g (-> (-> Integer * Integer) Integer))
  (define (g f) (f 1))
  (g (case-lambda ((x) (car x)) (xs 0))))

;;;; The names of type variables, inside of the procedure.
(good "a type variable in the body"
  (: turned (All (A) (-> (Listof A) (Listof A))))
  (define (turned l)
    (let loop ((l l) (out (ann '() (Listof A))))
      (if (null? l) out (loop (cdr l) (cons (car l) out)))))
  (turned '(1 2 3))
  (3 2 1))
(good "a type line for a parameter" (: one (All (A) (-> A (Listof A))))
  (define (one x) (: x A) (list x))
  (one 1) (1))

;;;; New vectors are made for what is wanted, also inside of new lists.
(good "a list of new vectors"
  (: mark! (-> (Listof (Vectorof Any)) Void))
  (define (mark! l) (for-each (lambda (v) (if (< 0 (vector-length v)) (vector-set! v 0 "s"))) l))
  (mark! (list (vector 1) (vector 'a)))
  (length (list (vector 1) (vector 'a)))
  2)
(bad "a vector that is not new"
  (: mark! (-> (Listof (Vectorof Any)) Void))
  (define (mark! l) (for-each (lambda (v) (if (< 0 (vector-length v)) (vector-set! v 0 "s"))) l))
  (define v (vector 1))
  (mark! (list v))
  (+ 1 (vector-ref v 0)))
(bad "a list that is not new"
  (: mark! (-> (Listof (Vectorof Any)) Void))
  (define (mark! l) (for-each (lambda (v) (if (< 0 (vector-length v)) (vector-set! v 0 "s"))) l))
  (define l (list (vector 1)))
  (mark! l)
  (+ 1 (vector-ref (car l) 0)))
(bad "what ann says is what it is from then on"
  (define p (ann (list (vector 1)) (Listof (Vectorof Any))))
  (for-each (lambda (v) (vector-fill! v "s")) p)
  (if (pair? p) (+ 1 (vector-ref (car p) 0)) 0))

;;;; Other things that were once accepted, or refused, and should not have been.
(bad "one over a sum that can be exactly 0"
  (: inverse (-> (Listof Float) Real)) (define (inverse l) (/ 1 (apply + l))) (inverse '()))
(good "a constant list, looked through"
  (if (member 'var '(let var)) "yes" "no") "yes")
(refused "unquote-splicing of what is no list, inside of a nested quasiquote"
  `(1 `(2 ,@(3 ,(car '())))))
(refused "dots that are something else"
  (define-syntax m (syntax-rules (...) ((_ a ...) 1) ((_ . r) "s"))) (+ 1 (m 5 6)))
(finish)
