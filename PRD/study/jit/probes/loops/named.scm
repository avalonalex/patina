(import (scheme base) (scheme write))
(define (f n) (let loop ((i n) (acc 0)) (if (= i 0) acc (loop (- i 1) (+ acc 1)))))
(display (f N))
