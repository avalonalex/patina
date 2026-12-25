;;; The names of (islands one) for other things: small? is the other way round, total is not typed.
(define-library (islands two)
  (export small? first-small total)
  (import (scheme base) (patina typed))
  (begin
    (define (total b) "a text")
    (typed (export small? first-small)
      (: small? (-> (Listof Integer) Boolean))
      (define (small? l) (or (null? l) (and (< 10 (car l)) (small? (cdr l)))))
      (: first-small (-> (l : (Listof Integer) where (pair? l) (small? l)) Integer))
      (define (first-small l) (car l)))))
