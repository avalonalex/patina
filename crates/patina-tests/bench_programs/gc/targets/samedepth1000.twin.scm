;; samedepth1000's twin: the same loop under the same 1,000 frames, each
;; call/cc replaced by a call of the same lambda with a procedure that
;; captures nothing.
(import (scheme base) (scheme write))
(define (nocc f) (f (lambda (v) v)))
(define (loop n acc) (if (= n 0) acc (loop (- n 1) (+ acc (nocc (lambda (k) 1))))))
(define (deep d) (if (= d 0) (loop 20000 0) (+ 0 (deep (- d 1)))))
(display (deep 1000))
