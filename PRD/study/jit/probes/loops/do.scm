(import (scheme base) (scheme write))
(define (f n) (do ((i n (- i 1)) (acc 0 (+ acc 1))) ((= i 0) acc)))
(display (f N))
