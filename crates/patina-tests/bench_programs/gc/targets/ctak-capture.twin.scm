;; ctak-capture's twin: the same calls, each call/cc replaced by a call of
;; the same procedure with one that captures nothing, so each (k z)
;; returns.
(import (scheme base) (scheme write))
(define (nocc f) (f (lambda (v) v)))
(define (ctak x y z) (nocc (lambda (k) (ctak-aux k x y z))))
(define (ctak-aux k x y z)
  (if (not (< y x))
      (k z)
      (nocc
       (lambda (k)
         (ctak-aux k
                   (nocc (lambda (k) (ctak-aux k (- x 1) y z)))
                   (nocc (lambda (k) (ctak-aux k (- y 1) z x)))
                   (nocc (lambda (k) (ctak-aux k (- z 1) x y))))))))
(define (repeat n r) (if (= n 0) r (repeat (- n 1) (ctak 18 12 6))))
(display (repeat 30 0))
(newline)
