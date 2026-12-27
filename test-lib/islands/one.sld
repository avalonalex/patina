;; A typed library, for tests/scheme/typed/islands.scm (#1308).  (islands two) has other things with
;; the same names.
(define-library (islands one)
  (export item make-item item-name item-price Basket total limit counter count! small? size
          Two box-of)
  (import (scheme base) (patina typed))
  (begin
    (typed
      (: make-item (-> String Natural item))
      (define-record-type item (make-item name price) item? (name item-name) (price item-price))
      (define-type Basket (Listof item))
      (define-type (Two A) (List A A))
      (: total (-> Basket Natural))
      (define (total b) (if (null? b) 0 (+ (item-price (car b)) (total (cdr b)))))
      (define limit 10)
      (: size (U String #f))
      (define size (if (< limit 5) "small" #f))
      (: small? (-> Any Boolean : Integer))
      (define (small? x) (and (integer? x) (exact? x)))
      (: box-of (All (A) (-> A (Vectorof A))))
      (define (box-of x) (vector x))
      (: counter Integer)
      (define counter 0)
      (: count! (-> Void))
      (define (count!) (set! counter (+ counter 1))))))
