(import (scheme base) (scheme write))
(define (loop i acc) (if (= i 0) acc (let* ((a (+ acc 1)) (b (+ a 1)) (c (- b 1))) (loop (- i 1) c))))
(display (loop N 0))
