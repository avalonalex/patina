(import (scheme base) (scheme write))
(define l (make-list 1000 1))
(define (go n acc) (if (= n 0) acc (go (- n 1) (+ acc (length l)))))
(display (go N 0))
