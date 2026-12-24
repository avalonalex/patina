(import (scheme base) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")
;; tests of the program in types
(bad test-that-never-ends
  (: yes? (-> Integer Boolean)) (define (yes? n) (yes? n))
  (: f (-> (n : Integer where (yes? n)) (r : Integer where (= 0 1)))) (define (f n) n)
  (: g (-> (n : Integer where (yes? n)) Integer)) (define (g n) (f n) (car '()))
  (g 1))
(bad test-that-denies-itself
  (: odd-one? (-> Integer Boolean)) (define (odd-one? n) (not (odd-one? n)))
  (: f (-> Integer Integer)) (define (f n) (if (odd-one? n) (car '()) (car '()))) (f 1))
(bad test-that-looks-at-a-variable
  (define limit 5) (: small? (-> Integer Boolean)) (define (small? n) (< n limit)) (define (more!) (set! limit 0))
  (: f (-> (n : Integer where (small? n)) Integer)) (define (f n) (if (small? n) 1 (car '())))
  (: g (-> Integer)) (define (g) (if (small? 3) (begin (more!) (f 3)) 0)) (g))
(bad test-that-looks-at-a-vector
  (: full? (-> (Vectorof Any) Boolean)) (define (full? v) (and (< 0 (vector-length v)) (eq? 'x (vector-ref v 0))))
  (: f (-> (v : (Vectorof Any) where (full? v)) Integer)) (define (f v) (if (full? v) 1 (car '())))
  (: g (-> (Vectorof Any) Integer)) (define (g v) (if (full? v) (begin (vector-set! v 0 'y) (f v)) 0)) (g (vector 'x)))
(bad comparison-of-a-procedure
  (: f (-> Integer Integer)) (define (f n) (if (eq? f n) 1 (car '()))) (f 1))
(bad test-applied-to-what-it-refuses
  (: up? (-> (Listof Integer) Boolean)) (define (up? l) (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (up? (cdr l)))))
  (: f (-> Any Integer)) (define (f x) (if (up? x) 1 0)) (f '(1 a)))
;; procedures and promises
(bad promise-about-a-parameter
  (: small? (-> (x : Any) Boolean : (: x Integer))) (define (small? x) (string? x))
  (: f (-> Any Integer)) (define (f x) (if (small? x) (+ x 1) 0)) (f "a"))
(bad promise-one-sided
  (: pos? (-> (x : Any) Boolean : (: x Integer))) (define (pos? x) (and (exact-integer? x) (< 0 x)))
  (: f (-> (U Integer String) Integer)) (define (f x) (if (pos? x) 1 (string-length x))) (f -1))
(bad fewer-arguments (: f (-> (-> Integer Integer) Integer)) (define (f g) (g 1)) (f (lambda (x y) x)))
(bad wider-parameter (: f (-> (-> Any Integer) Integer)) (define (f g) (g "a")) (f (lambda (x) (+ x 1))))
(bad result-of-another-kind (: f (-> (-> Integer) Integer)) (define (f g) (+ 1 (g))) (f (lambda () "a")))
(bad precondition-is-forgotten (: ref0 (-> (v : (Vectorof Integer) where (< 0 (vector-length v))) Integer)) (define (ref0 v) (vector-ref v 0))
  (: f (-> (-> (Vectorof Integer) Integer) Integer)) (define (f g) (g (vector))) (f ref0))
(bad rest-of-another-kind (: f (-> Integer * Integer)) (define (f . l) (apply + l)) (f 1 2 "a"))
(bad apply-with-too-few (: f (-> Integer Integer Integer)) (define (f a b) (+ a b)) (apply f (list 1)))
(bad map-with-two-lists (: f (-> (Listof Integer) (Listof String) (Listof Integer))) (define (f a b) (map (lambda (x y) (+ x y)) a b)) (f '(1) '("a")))
(bad self-application (define-type D (-> D Integer)) (: f D) (define (f x) (+ 1 (x x))) (f (lambda (y) "a")))
(bad polymorphic-means-any (: pick (All (A) (-> A A A))) (define (pick a b) (if (exact-integer? a) (+ a b) a)) (pick 1 "a"))
(bad polymorphic-body-looks (: first-or (All (A) (-> (Listof A) A A))) (define (first-or l d) (if (null? l) 0 (car l))) (string-length (first-or '() "a")))
(bad values-too-many (: f (-> (Values Integer Integer))) (define (f) (values 1 2)) (+ 1 (call-with-values f (lambda (a) a))))
(bad values-of-another-kind (: f (-> Integer (Values Integer String))) (define (f n) (values n "a")) (call-with-values (lambda () (f 1)) +))
(finish)
