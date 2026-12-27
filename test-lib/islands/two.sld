;; For tests/scheme/typed/islands.scm (#1308): other things with the names of (islands one), and
;; things that are not typed.
(define-library (islands two)
  (export total small? half another-half later wrong-total ten cdr unless Basket two-lengths)
  (import (except (scheme base) cdr unless)
          (rename (only (scheme base) vector-length) (vector-length s:string-length))
          (prefix (only (islands one) total) one:) (patina typed))
  (begin
    (define (total b) "a text")
    (define (cdr p) (car p))
    (define-syntax unless (syntax-rules () ((_ test e) (if test e #f))))
    (typed (: small? (-> Integer Boolean)) (define (small? n) (< n 10))
           (define-type Basket String))
    (define (half n) (if (even? n) (quotient n 2) #f))
    (define (another-half n) (/ n 2))
    (define wrong-total one:total)
    (define ten 10)
    ;; in the test s:string-length is what it says, and here it is not
    (define-syntax two-lengths
      (syntax-rules () ((_ e) (typed (+ (s:string-length (vector 1 2)) e)))))
    (typed (believe half (-> Integer (U Integer #f))) (believe later (-> Integer Integer)))
    (define (later n) n)
    (typed (believe another-half (-> Integer Rational)))
    (typed (believe another-half (-> Integer Integer)) (believe wrong-total (-> Any String)))))
