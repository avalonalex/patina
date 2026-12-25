(import (scheme base) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")
;; facts about the first element say nothing about the others
(bad one-element-is-not-all
  (define-type Pos (U Null (Pairof (x : Integer where (< 0 x)) Pos)))
  (: inverses (-> Pos (Listof Rational)))
  (define (inverses l) (if (null? l) '() (cons (/ 1 (car l)) (inverses (cdr l)))))
  (: f (-> (Listof Integer) (Listof Rational)))
  (define (f l) (if (and (pair? l) (< 0 (car l))) (inverses l) '()))
  (f '(1 0)))
;; a record with a procedure that takes an A: a (sink Integer) is no (sink Any)
(bad sink
  (: make-sink (All (A) (-> (-> A Integer) (sink A))))
  (define-record-type sink (make-sink f) sink? (f sink-f))
  (: feed (-> (sink Any) Integer))
  (define (feed s) ((sink-f s) "text"))
  (: s (sink Integer))
  (define s (make-sink (lambda (n) (+ n 1))))
  (feed s))
(good source
  (: make-source (All (A) (-> (-> A) (source A))))
  (define-record-type source (make-source f) source? (f source-f))
  (: get (-> (source Any) Any))
  (define (get s) ((source-f s)))
  (: s (source Integer))
  (define s (make-source (lambda () 3)))
  (get s)
  3)
;; the program of arXiv 2609.16299: a fact about a variable that is gone
(bad gone-variable
  (: outer (-> (x : Any) (-> (f : (-> Any Boolean : (: x Number))) Number)))
  (define (outer x) (lambda (f) (if (f x) (+ x 1) 1)))
  ((outer "") (lambda (w) #t)))
(finish)
