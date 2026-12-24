(import (scheme base) (scheme write))
(define (g x) (+ x 1))
(define (loop i acc) (if (= i 0) acc (loop (- i 1) (g acc))))
(display (loop N 0))
