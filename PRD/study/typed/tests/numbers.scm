(import (scheme base) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")
(bad nan-is-not-ordered
  (: f (-> Real Vector Any))
  (define (f x v) (cond ((< x 0) 0) ((>= x 1) 1) (else (vector-ref v x))))
  (f +nan.0 (vector 1)))
(bad half (: f (-> (n : Natural) (v : (Vectorof Integer) where (< n (vector-length v))) Integer))
  (define (f n v) (vector-ref v (/ n 2))) (f 1 (vector 1 2)))
(bad inexact-index
  (: f (-> (Vectorof Integer) Integer))
  (define (f v) (if (< 0 (vector-length v)) (vector-ref v (sqrt 0.0)) 0))
  (f (vector 1)))
(bad string-longer
  (: f (-> String Char))
  (define (f s) (if (<= 0 (string-length s)) (string-ref s 0) #\a))
  (f ""))
(bad square-root-of-negative (: f (-> Integer Real)) (define (f n) (sqrt n)) (< (f -4) 1))
(bad expt-to-rational (: f (-> Integer Natural)) (define (f n) (expt 2 n)) (make-vector (f -1) 0))
(bad exact-of-infinity (: f (-> Real Rational)) (define (f x) (exact x)) (f +inf.0))
(good exact-of-a-finite-number
  (: f (-> Real Rational))
  (define (f x) (if (finite? x) (exact x) 0))
  (list (f 1.5) (f 3) (f +inf.0))
  (3/2 3 0))
(bad exact-of-a-number-that-is-not-nan
  (: f (-> Real Rational))
  (define (f x) (if (= x x) (exact x) 0))
  (f -inf.0))
(bad zero-to-a-negative-power
  (: f (-> Integer Integer Number))
  (define (f a b) (expt a b))
  (f 0 -1))
(good powers-of-two (: f (-> Natural Natural)) (define (f n) (quotient 1000 (expt 2 n))) (f 3) 125)
(refused strange-radix
  (: f (-> Integer Integer String))
  (define (f n r) (number->string n r))
  (f 5 1))
(good known-radix
  (: f (-> Integer String))
  (define (f n) (string-append "x" (number->string n 16)))
  (f 255)
  "xff")
(bad minus-below-zero (: f (-> Natural Natural)) (define (f n) (- n 1)) (make-vector (f 0) 0))
(finish)
