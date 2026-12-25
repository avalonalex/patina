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
;; a test with `or` says: one of these kinds
(good one-of-two-kinds
  (: size (-> (U String Symbol) Integer))
  (define (size x) (string-length (if (symbol? x) (symbol->string x) x)))
  (: at-once (-> Any Integer))
  (define (at-once x) (if (or (string? x) (symbol? x)) (size x) 0))
  (: named-first (-> Any Integer))
  (define (named-first x) (let ((ok? (or (string? x) (symbol? x)))) (if ok? (size x) 0)))
  (define (text? x) (or (string? x) (symbol? x)))
  (: by-another (-> Any Integer))
  (define (by-another x) (if (text? x) (size x) 0))
  (: of-the-first (-> (Listof Any) Integer))
  (define (of-the-first l)
    (let ((ok? (and (pair? l) (or (string? (car l)) (symbol? (car l))))))
      (if ok? (size (car l)) 0)))
  (list (at-once "abc") (at-once 'ab) (at-once 1) (named-first 'ab) (by-another "a")
        (of-the-first '(ab)))
  (3 2 0 2 1 2))
(good a-test-of-two-kinds
  (: text? (-> Any Boolean : (U String Symbol)))
  (define (text? x) (or (string? x) (symbol? x)))
  (: size (-> Any Integer))
  (define (size x)
    (cond ((not (text? x)) 0)
          ((string? x) (string-length x))
          (else (string-length (symbol->string x)))))
  (list (size 'abc) (size "ab") (size 5))
  (3 2 0))
(bad one-kind-too-many
  (: size (-> (U String Symbol) Integer))
  (define (size x) (string-length (if (symbol? x) (symbol->string x) x)))
  (: f (-> Any Integer))
  (define (f x) (if (or (string? x) (symbol? x) (char? x)) (size x) 0))
  (f #\a))
(bad one-kind-too-many-and-named
  (: size (-> (U String Symbol) Integer))
  (define (size x) (string-length (if (symbol? x) (symbol->string x) x)))
  (: f (-> Any Integer))
  (define (f x) (let ((ok? (or (string? x) (symbol? x) (char? x)))) (if ok? (size x) 0)))
  (f #\a))
(refused a-test-that-says-yes-too-often
  (: text? (-> Any Boolean : String))
  (define (text? x) (or (string? x) (symbol? x))))
(refused a-test-that-says-no-too-often
  (: text? (-> Any Boolean : (U String Symbol)))
  (define (text? x) (string? x)))
;; g is one or the other, and nobody knows which
(bad which-one
  (: call (-> (U (-> Integer Integer) #f) (U (-> Integer Integer) #f) Integer))
  (define (call g h) (if (or g h) (g 1) 0))
  (call #f (lambda (n) n)))
(good the-other-one
  (: call (-> (U (-> Integer Integer) #f) (U (-> Integer Integer) #f) Integer))
  (define (call g h) (if (or g h) (if g (g 1) (h 1)) 0))
  (call #f (lambda (n) (+ n 1)))
  2)
;;; The answer of a test, where its type says what it means: both answers are looked at.
(good "a test whose type line says what its answer means"
  (: small? (-> (n : Integer) (r : Boolean where (or (and r (< n 3)) (and (not r) (<= 3 n))))))
  (define (small? n) (< n 3))
  (: f (-> Integer Integer))
  (define (f n) (if (small? n) 0 (vector-ref (make-vector n 5) 2)))
  (list (f 1) (f 3))
  (0 5))
(good "and its answer has a name"
  (: empty? (-> (l : (Listof Integer)) (r : Boolean where (or (not r) (= (length l) 0)))))
  (define (empty? l) (let ((answer (null? l))) answer))
  (empty? '())
  #t)
(bad "a test that means something else"
  (: small? (-> (n : Integer) (r : Boolean where (or (and r (< n 3)) (and (not r) (<= 3 n))))))
  (define (small? n) (< n 2))
  (: f (-> Integer Integer))
  (define (f n) (if (small? n) 0 (vector-ref (make-vector n 5) 2)))
  (f 2))
(finish)
