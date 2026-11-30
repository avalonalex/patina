;; capture-extents1000's twin: the same loop inside the same wind and
;; handler under the same 1,000 frames, each call/cc a call that captures
;; nothing.
(import (scheme base) (scheme write))
(define (nocc f) (f (lambda (v) v)))
(define (loop n acc) (if (= n 0) acc (loop (- n 1) (+ acc (nocc (lambda (k) 1))))))
(define (extents)
  (with-exception-handler
   (lambda (e) 0)
   (lambda () (dynamic-wind (lambda () #f) (lambda () (loop 20000 0)) (lambda () #f)))))
(define (deep d) (if (= d 0) (extents) (+ 0 (deep (- d 1)))))
(display (deep 1000))
