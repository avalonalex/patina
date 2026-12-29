(import (scheme base) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")
;;; The programs of appendix A of the course.  They are in compared.txt for Typed Racket and for
;;; TypeScript.
(bad forgot-a-case
  (: size (-> Any Integer))
  (define (size x) (if (string? x) (string-length x) (string-length (symbol->string x))))
  (size 5))
(bad index
  (: pick (-> (Vectorof Integer) Integer Integer))
  (define (pick v i) (vector-ref v i))
  (pick (vector 1 2 3) 3))
(bad first
  (: first-or-0 (-> (Listof Integer) Integer))
  (define (first-or-0 l) (car l))
  (first-or-0 '()))
(bad loop-index
  (: sum (-> (Vectorof Integer) Integer))
  (define (sum v)
    (let loop ((i 0) (s 0))
      (if (<= i (vector-length v)) (loop (+ i 1) (+ s (vector-ref v i))) s)))
  (sum (vector 1 2 3)))
(bad zero
  (: share (-> Integer Integer Integer))
  (define (share a b) (quotient a b))
  (share 1 0))
(bad shared-vector
  (: spoil! (-> (Vectorof (U Integer String)) Void))
  (define (spoil! v) (vector-set! v 0 "gone"))
  (: v (Vectorof Integer))
  (define v (vector 1 2))
  (spoil! v)
  (+ 1 (vector-ref v 0)))
(bad assigned
  (: f (-> Integer))
  (define (f)
    (: x (U String Integer))
    (define x "abc")
    (define (change!) (set! x 5))
    (if (string? x) (begin (change!) (string-length x)) 0))
  (f))
(good no-type-line
  (define (inc x) (+ x 1))
  (inc 5)
  6)
(good own-test
  (define (text? x) (string? x))
  (: size (-> Any Integer))
  (define (size x) (if (text? x) (string-length x) 0))
  (size "abc")
  3)
(good loop-with-a-list
  (: count-down (-> Natural (Listof Integer)))
  (define (count-down n)
    (let loop ((i 0) (acc '()))
      (if (= i n) acc (loop (+ i 1) (cons i acc)))))
  (count-down 3)
  (2 1 0))
(good two-lists
  (define pairs (map cons '(a b c d) '(1 2 3 4)))
  pairs
  ((a . 1) (b . 2) (c . 3) (d . 4)))
(good local-helper
  (: fold-left (All (A B) (-> (-> A B B) B (Listof A) B)))
  (define (fold-left f b l) (if (null? l) b (fold-left f (f (car l) b) (cdr l))))
  (: total (-> (Listof Integer) Integer))
  (define (total l)
    (define (add a b) (+ a b))
    (fold-left add 0 l))
  (total '(1 2 3))
  6)
(finish)
