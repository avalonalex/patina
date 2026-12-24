(import (scheme base) (scheme write))
(define (loop i acc) (if (= i 0) acc (let ((a (+ acc 1))) (loop (- i 1) a))))
(display (loop N 0))
