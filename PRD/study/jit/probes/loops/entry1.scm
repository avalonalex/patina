(import (scheme base) (scheme write))
(define (inner j) (if (= j 2) j (inner (+ j 1))))
(define (go n acc) (if (= n 0) acc (go (- n 1) (inner 0))))
(display (go N 0))
