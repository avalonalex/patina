;; pingpong1000's twin: the same producer and consumer loops under the
;; same 1,000-frame stack, each switch! a call that captures nothing, so
;; the loops run one after the other.
(import (scheme base) (scheme write))
(define other #f)
(define (nocc f) (f (lambda (v) v)))
(define (switch!) (nocc (lambda (k) (let ((o other)) (set! other k) #f))))
(define (producer n) (if (> n 0) (begin (switch!) (producer (- n 1))) 'done))
(define (consumer n) (if (> n 0) (begin (switch!) (consumer (- n 1))) 'done))
(define (deep d thunk) (if (= d 0) (thunk) (let ((r (deep (- d 1) thunk))) r)))
(define (main)
  (nocc (lambda (exit)
    (set! other (lambda (ignored) #f))
    (producer 20000)
    (deep 1 (lambda () (consumer 20000) (exit 'c))))))
(display (deep 1000 main))
