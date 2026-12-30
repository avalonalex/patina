;; SRFI 144, flonums, held to the C99 functions its procedures are named after.
;;
;; "When a C99 variable, procedure, macro, or operator is specified for a
;; procedure in this SRFI, the semantics [...] are the same as its C
;; equivalent", and a result that is not a real number is +nan.0. The SRFI's
;; own implementation, which Patina bundles, answered otherwise in the places
;; below (#1325, #1335, #1535). The expected answers are the C library's.

(import (scheme base) (scheme inexact) (srfi 64) (srfi 144))

(test-begin "srfi 144 as C99")

(define-syntax values->list
  (syntax-rules ()
    ((_ e) (call-with-values (lambda () e) list))))

;; #t if every one of the numbers is a NaN.
(define (all-nan? . xs)
  (let loop ((xs xs))
    (or (null? xs)
        (and (real? (car xs)) (nan? (car xs)) (loop (cdr xs))))))

;;; Where the answer is not a real number (#1325)

(test-assert "a root or a logarithm of a negative number is a NaN"
  (all-nan? (flsqrt -1.0) (fllog -1.0) (fllog2 -1.0) (fllog10 -1.0)
            (fllog1+ -2.0)))
(test-assert "a logarithm that make-fllog-base made does the same"
  (all-nan? ((make-fllog-base 3.0) -1.0)))
(test-assert "flasin, flacos and flatanh outside their range are a NaN"
  (all-nan? (flasin 2.0) (flacos -2.0) (flatanh 2.0) (flatanh -2.0)))
(test-assert "flexpt of a negative number and a fraction is a NaN"
  (all-nan? (flexpt -8.0 0.5) (flexpt -2.0 +nan.0) (flexpt -1.0 +nan.0)))
(test-assert "flexpt is a NaN where the size of the answer is too small"
  (all-nan? (flexpt -1e300 -1.5)))
(test-equal "flexpt of a negative number and an infinite exponent"
  '(+inf.0 0.0 0.0 +inf.0 1.0 1.0)
  (list (flexpt -8.0 +inf.0) (flexpt -8.0 -inf.0)
        (flexpt -0.5 +inf.0) (flexpt -0.5 -inf.0)
        (flexpt -1.0 +inf.0) (flexpt -1.0 -inf.0)))
(test-equal "flexpt of -inf.0"
  '(+inf.0 0.0 -inf.0 +inf.0 -0.0)
  (list (flexpt -inf.0 0.5) (flexpt -inf.0 -1.5)
        (flexpt -inf.0 3.0) (flexpt -inf.0 2.0) (flexpt -inf.0 -3.0)))
(test-equal "what is a real number is as before"
  '(3.0 -8.0 0.25 -inf.0 +inf.0)
  (list (flsqrt 9.0) (flexpt -2.0 3.0) (flexpt -2.0 -2.0)
        (fllog 0.0) (flatanh 1.0)))
(test-error "an argument that is no flonum is still an error" #t (flsqrt -1))

;;; Exponents (#1325, #1335)

(test-equal "flinteger-exponent of 0.0 and of a NaN"
  (list fl-integer-exponent-zero fl-integer-exponent-zero fl-integer-exponent-nan)
  (list (flinteger-exponent 0.0) (flinteger-exponent -0.0)
        (flinteger-exponent +nan.0)))
(test-assert "flinteger-exponent of an infinity is a large exact integer"
  (and (exact-integer? (flinteger-exponent -inf.0))
       (> (flinteger-exponent +inf.0) 1024)))
(test-equal "flexponent of 0.0 and of an infinity"
  '(-inf.0 +inf.0) (list (flexponent 0.0) (flexponent -inf.0)))
(test-equal "flinteger-exponent is right at each power of two and just below"
  '()
  (let loop ((n -1074) (wrong '()))
    (if (> n 1023)
        wrong
        (let ((x (make-flonum 1.0 n)))
          (loop (+ n 1)
                (if (and (= n (flinteger-exponent x))
                         (= n (flinteger-exponent (- x)))
                         (= n (flexponent x))
                         (or (< n -1021)
                             (= (- n 1)
                                (flinteger-exponent (fladjacent x 0.0)))))
                    wrong
                    (cons n wrong)))))))

;;; Division (#1335)

;; The quotient is right in its low three bits, and has the right sign.
(define (remquo x y)
  (call-with-values (lambda () (flremquo x y))
    (lambda (r q) (list r (if (negative? q) (- (modulo (- q) 8)) (modulo q 8))))))

(test-equal "flremquo with each combination of signs"
  '((-0.25 3) (-0.25 -3) (0.25 -3) (0.25 3))
  (map remquo '(8.0 8.0 -8.0 -8.0) '(2.75 -2.75 2.75 -2.75)))
(test-equal "flremquo where the first argument is the smaller"
  '((-0.5 1) (0.5 -1) (-0.5 -1) (0.5 1) (0.5 0) (-0.5 0))
  (map remquo '(1.5 -1.5 1.5 -1.5 0.5 -0.5) '(2.0 2.0 -2.0 -2.0 2.0 2.0)))
(test-equal "flremquo of equal sizes and of multiples"
  '((0.0 1) (-0.0 -1) (0.0 -1) (-0.0 -2) (0.0 -2))
  (map remquo '(3.0 -3.0 3.0 -6.0 6.0) '(3.0 3.0 -3.0 3.0 -3.0)))
(test-equal "flremquo of the smallest numbers"
  '((-5e-324 2) (5e-324 -2))
  (map remquo '(2.5e-323 -2.5e-323) '(1.5e-323 1.5e-323)))
(test-equal "flremquo with an infinite divisor"
  '((-1.5 0) (1.5 0)) (map remquo '(-1.5 1.5) '(+inf.0 -inf.0)))
(test-assert "flremquo has a NaN for a remainder where there is none"
  (all-nan? (car (remquo 1.0 0.0)) (car (remquo -inf.0 2.0))))

(test-equal "flremainder has the sign of its first argument"
  '(-1.5 1.5 -0.5 0.5 -0.0 0.0 -0.0)
  (map flremainder '(-1.5 1.5 -2.5 2.5 -4.0 4.0 -2.0)
                   '(2.0 -2.0 2.0 -2.0 2.0 -2.0 2.0)))

;;; Sizes and signs of zero (#1535)

(test-equal "flhypot of numbers far apart, with each combination of signs"
  '(1.0 1.0 1e200 1e200 1e200 5.0)
  (map flhypot '(-1.0 -1.0 1.0 -1.0 -1e200 -3.0)
               '(1e-300 -1e-300 -1e200 -1e200 1.0 -4.0)))
(test-equal "make-flonum with a power that is no flonum by itself"
  '(2.0 1.0 5e-324 -0.0 +inf.0)
  (list (make-flonum (make-flonum 1.0 1023) -1022)
        (make-flonum (make-flonum 1.0 -1074) 1074)
        (make-flonum 2.0 -1075)
        (make-flonum -1.0 -1076)
        (make-flonum 1.0 1024)))
(test-equal "make-flonum below the smallest power of two"
  (make-flonum 1e300 -540)
  (make-flonum (make-flonum 1e300 -1080) 540))
(test-equal "make-flonum of a zero, an infinity and exponents past any flonum"
  '(-0.0 0.0 -inf.0 -0.0 +inf.0)
  (list (make-flonum -0.0 1100) (make-flonum 0.0 5000)
        (make-flonum -inf.0 -5000) (make-flonum -1.0 -5000)
        (make-flonum 1e-300 5000)))
(test-equal "odd functions of -0.0 are -0.0"
  '(-0.0 -0.0 -0.0 -0.0)
  (list (flexp-1 -0.0) (flcbrt -0.0) (flsinh -0.0) (fltanh -0.0)))

(test-end)
