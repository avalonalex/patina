(import (scheme base) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")
;; things that change
(bad assigned-in-a-closure
  (: g (-> (-> (-> Any) Any) Integer)) (define (g run) (define y 1) (define (kill) (set! y #f)) (if y (begin (run kill) (+ y 1)) 0)) (g (lambda (k) (k))))
(good a-parameter-is-a-copy (: f (-> (U Integer #f) (-> Any) Integer)) (define (f x go) (if x (begin (go) (+ x 1)) 0))
  (: g (-> Integer)) (define (g) (define y 1) (define (kill) (set! y #f)) (f y kill)) (g) 2)
(bad assigned-loop-variable (: f (-> (Listof Integer) Integer))
  (define (f l) (let loop ((l l) (last #f)) (cond ((null? l) (+ last 1)) (else (loop (cdr l) (car l)))))) (f '()))
(bad mutable-field-tested-then-changed
  (: make-cell (-> (U Integer #f) cell)) (define-record-type cell (make-cell v) cell? (v cell-v set-cell-v!))
  (: f (-> cell cell Integer))
  (define (f a b) (if (cell-v a) (begin (set-cell-v! b #f) (+ 1 (cell-v a))) 0))
  (define c (make-cell 1)) (f c c))
(bad vector-element-tested-then-changed
  (: f (-> (Vectorof (U Integer #f)) (Vectorof (U Integer #f)) Integer))
  (define (f v w) (if (and (< 0 (vector-length v)) (< 0 (vector-length w)) (vector-ref v 0)) (begin (vector-set! w 0 #f) (+ 1 (vector-ref v 0))) 0))
  (: v (Vectorof (U Integer #f))) (define v (vector 1)) (f v v))
(bad covariant-vector
  (: spoil (-> (Vectorof (U Integer String)) Void)) (define (spoil v) (if (< 0 (vector-length v)) (vector-set! v 0 "s")))
  (: v (Vectorof Integer)) (define v (vector 1)) (spoil v) (if (< 0 (vector-length v)) (+ 1 (vector-ref v 0))))
(bad covariant-mutable-record
  (: make-cell (All (A) (-> A (cell A)))) (define-record-type cell (make-cell v) cell? (v cell-v set-cell-v!))
  (: spoil (-> (cell (U Integer String)) Void)) (define (spoil c) (set-cell-v! c "s"))
  (: c (cell Integer)) (define c (make-cell 1)) (spoil c) (+ 1 (cell-v c)))
(bad polymorphic-cell
  (: c (All (A) (-> A (U Null A)))) (define c (let ((v (vector '()))) (lambda (x) (let ((old (vector-ref v 0))) (vector-set! v 0 x) old))))
  (c 1) (let ((x (c "s"))) (if (null? x) 0 (string-length x))))
(bad parameter-object (define p (make-parameter #f))
  (: f (-> Integer)) (define (f) (+ 1 (p))) (f))
(bad set-to-another-kind (: x Integer) (define x 1) (: f (-> Void)) (define (f) (set! x "s")) (f) (+ x 1))
(bad call/cc-comes-back (: f (-> Integer))
  (define (f) (let ((k (call-with-current-continuation (lambda (k) k)))) (if (procedure? k) (k 5) (string-length k)))) (f))
(bad before-definition (: f (-> Integer)) (define (f) (+ 1 (g))) (define x (f)) (: g (-> Integer)) (define (g) y) (: y Integer) (define y (length '())) x)
(bad letrec-too-early (: f (-> Integer)) (define (f) (letrec ((a (+ b 1)) (b (length '()))) a)) (f))
;; numbers
(finish)
