;;; A typed library.  (islands two) has other things with the same names.
(define-library (islands one)
  (export Basket item make-item item-name item-price limit counter count! small? first-small total)
  (import (scheme base) (patina typed))
  (begin
    (typed
      (: make-item (-> String Natural item))
      (define-record-type item (make-item name price) item? (name item-name) (price item-price))
      (define-type Basket (Listof item))
      (: total (-> Basket Natural))
      (define (total b) (if (null? b) 0 (+ (item-price (car b)) (total (cdr b)))))
      (define limit 10)
      (: small? (-> (Listof Integer) Boolean))
      (define (small? l) (or (null? l) (and (< (car l) limit) (small? (cdr l)))))
      (: counter Integer)
      (define counter 0)
      (: count! (-> Void))
      (define (count!) (set! counter (+ counter 1))))
    ;; what others get of this one has a guard
    (typed (use small?) (export first-small)
      (: first-small (-> (l : (Listof Integer) where (pair? l) (small? l)) Integer))
      (define (first-small l) (car l)))))
