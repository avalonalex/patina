;; fibc on 25: Fibonacci in continuation-passing style, each argument
;; computed under a call/cc whose continuation the callee invokes. A
;; Patina-written copy of the benchmark's shape, with a twin (ruling 5 on
;; #782).
(import (scheme base) (scheme write))
(define (succ n) (+ n 1))
(define (pred n) (- n 1))
(define (addc x y k) (if (zero? y) (k x) (addc (succ x) (pred y) k)))
(define (fibc x c)
  (if (zero? x)
      (c 0)
      (if (zero? (pred x))
          (c 1)
          (addc (call/cc (lambda (c) (fibc (pred x) c)))
                (call/cc (lambda (c) (fibc (pred (pred x)) c)))
                c))))
(display (fibc 25 (lambda (n) n)))
(newline)
