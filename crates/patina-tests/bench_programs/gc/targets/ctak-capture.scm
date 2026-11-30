;; ctak, 30 times on 18, 12 and 6: every call captures with call/cc and
;; most return by invoking a continuation a few frames up. A Patina-written
;; copy of the Gabriel benchmark's shape, since the GBS's `ctak` runs from
;; the Larceny checkout and has no twin (ruling 5 on #782).
(import (scheme base) (scheme write))
(define (ctak x y z) (call/cc (lambda (k) (ctak-aux k x y z))))
(define (ctak-aux k x y z)
  (if (not (< y x))
      (k z)
      (call/cc
       (lambda (k)
         (ctak-aux k
                   (call/cc (lambda (k) (ctak-aux k (- x 1) y z)))
                   (call/cc (lambda (k) (ctak-aux k (- y 1) z x)))
                   (call/cc (lambda (k) (ctak-aux k (- z 1) x y))))))))
(define (repeat n r) (if (= n 0) r (repeat (- n 1) (ctak 18 12 6))))
(display (repeat 30 0))
(newline)
