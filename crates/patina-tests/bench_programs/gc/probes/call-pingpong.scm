;; Two procedures calling each other non-tail 1,000 deep, repeated 16,000
;; times (#942): every call and every return crosses procedures, so each
;; one switches the dispatch prologue's code.
(import (scheme base) (scheme write))
(define (ping d) (if (= d 0) 0 (+ 1 (pong (- d 1)))))
(define (pong d) (if (= d 0) 0 (+ 1 (ping (- d 1)))))
(define (loop n acc) (if (= n 0) acc (loop (- n 1) (+ acc (ping 1000)))))
(display (loop 16000 0))
(newline)
