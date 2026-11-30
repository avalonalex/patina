;; escape1000's twin: the same dives under the same 1,000 frames, each
;; leaving by a procedure that captures nothing, so it returns through the
;; 10 frames the probe's escape cuts.
(import (scheme base) (scheme write))
(define (nocc f) (f (lambda (v) v)))
(define (dive k d) (if (= d 0) (k 1) (+ 1 (dive k (- d 1)))))
(define (loop n acc) (if (= n 0) acc (loop (- n 1) (+ acc (nocc (lambda (k) (dive k 10)))))))
(define (deep d) (if (= d 0) (loop 20000 0) (+ 0 (deep (- d 1)))))
(display (deep 1000))
