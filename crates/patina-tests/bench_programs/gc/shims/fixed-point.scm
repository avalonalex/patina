;; The arithmetic of a float kernel's fixnum twin (K6, #1058): a number x is
;; the fixnum nearest 2^20 x. scripts/gc_bench.py puts this before the kernel,
;; whose flonum constants it has written so, and whose calls of `*`, `/`,
;; `inexact`, `sqrt`, `sin`, `cos` and `atan` it has pointed here. The rest of
;; the program, `+`, `-` and the comparisons among it, runs as written.
(import (scheme base) (scheme inexact))

(define-syntax fixed-*
  (syntax-rules ()
    ((_ a b) (quotient (* a b) 1048576))))

(define-syntax fixed-/
  (syntax-rules ()
    ((_ a b) (quotient (* a 1048576) b))))

(define (fixed-inexact n) (* n 1048576))

;; These make a few flonums a call. Neither kernel calls them often.
(define (fixed-of f)
  (lambda (x)
    (exact (round (* 1048576.0 (f (/ (inexact x) 1048576.0)))))))

(define (fixed-sqrt x)
  (let-values (((root rest) (exact-integer-sqrt (* x 1048576))))
    root))
(define fixed-sin (fixed-of sin))
(define fixed-cos (fixed-of cos))
(define fixed-atan (fixed-of atan))
