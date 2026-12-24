(import (scheme base) (scheme write))
(define (loop i acc) (if (= i 0) acc (loop (- i 1) (- (+ (+ acc 1) 1) 1))))
(display (loop N 0))
