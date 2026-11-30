;; A self-recursive non-tail call 1,000 deep, repeated 16,000 times (#942):
;; every call and return stays in one procedure, so the dispatch prologue
;; never switches code.
(import (scheme base) (scheme write))
(define (count d) (if (= d 0) 0 (+ 1 (count (- d 1)))))
(define (loop n acc) (if (= n 0) acc (loop (- n 1) (+ acc (count 1000)))))
(display (loop 16000 0))
(newline)
