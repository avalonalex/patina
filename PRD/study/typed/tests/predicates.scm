(import (scheme base) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")
;; tests of the program in types
(bad test-that-never-ends
  (: yes? (-> Integer Boolean)) (define (yes? n) (yes? n))
  (: f (-> (n : Integer where (yes? n)) (r : Integer where (= 0 1)))) (define (f n) n)
  (: g (-> (n : Integer where (yes? n)) Integer)) (define (g n) (f n) (car '()))
  (g 1))
(refused test-that-denies-itself
  (: odd-one? (-> Integer Boolean)) (define (odd-one? n) (not (odd-one? n)))
  (: f (-> Integer Integer)) (define (f n) (if (odd-one? n) (car '()) (car '()))) (f 1))
(bad test-that-looks-at-a-variable
  (define limit 5) (: small? (-> Integer Boolean)) (define (small? n) (< n limit))
  (define (more!) (set! limit 0))
  (: f (-> (n : Integer where (small? n)) Integer)) (define (f n) (if (small? n) 1 (car '())))
  (: g (-> Integer)) (define (g) (if (small? 3) (begin (more!) (f 3)) 0)) (g))
(bad test-that-looks-at-a-vector
  (: full? (-> (Vectorof Any) Boolean))
  (define (full? v) (and (< 0 (vector-length v)) (eq? 'x (vector-ref v 0))))
  (: f (-> (v : (Vectorof Any) where (full? v)) Integer)) (define (f v) (if (full? v) 1 (car '())))
  (: g (-> (Vectorof Any) Integer))
  (define (g v) (if (full? v) (begin (vector-set! v 0 'y) (f v)) 0)) (g (vector 'x)))
(bad comparison-of-a-procedure
  (: f (-> Integer Integer)) (define (f n) (if (eq? f n) 1 (car '()))) (f 1))
(bad test-applied-to-what-it-refuses
  (: up? (-> (Listof Integer) Boolean))
  (define (up? l) (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (up? (cdr l)))))
  (: f (-> Any Integer)) (define (f x) (if (up? x) 1 0)) (f '(1 a)))
;; procedures and promises
(bad promise-about-a-parameter
  (: small? (-> (x : Any) Boolean : (: x Integer))) (define (small? x) (string? x))
  (: f (-> Any Integer)) (define (f x) (if (small? x) (+ x 1) 0)) (f "a"))
(bad promise-one-sided
  (: pos? (-> (x : Any) Boolean : (: x Integer))) (define (pos? x) (and (exact-integer? x) (< 0 x)))
  (: f (-> (U Integer String) Integer)) (define (f x) (if (pos? x) 1 (string-length x))) (f -1))
(bad fewer-arguments
  (: f (-> (-> Integer Integer) Integer))
  (define (f g) (g 1))
  (f (lambda (x y) x)))
(bad wider-parameter
  (: f (-> (-> Any Integer) Integer))
  (define (f g) (g "a"))
  (f (lambda (x) (+ x 1))))
(finish)
