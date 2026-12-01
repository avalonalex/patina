;; A procedure comparing its argument with eight quoted constants (lists,
;; strings, symbols, a vector), called 3,000,000 times (#942): LoadConst
;; dominates its body.
(import (scheme base) (scheme write))
(define (hits x)
  (+ (if (eq? x '(a b)) 1 0) (if (eq? x "str") 1 0) (if (eq? x 'sym) 1 0)
     (if (eq? x '(c . d)) 1 0) (if (eq? x "s2") 1 0) (if (eq? x 'sym2) 1 0)
     (if (eq? x '#(1 2)) 1 0) (if (eq? x 'sym3) 1 0)))
(define (loop n acc) (if (= n 0) acc (loop (- n 1) (+ acc (hits 'sym)))))
(display (loop 3000000 0))
(newline)
