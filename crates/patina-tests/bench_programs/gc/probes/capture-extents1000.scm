;; 20,000 call/cc captures at depth 1,000 inside a dynamic-wind and a
;; with-exception-handler, each dropped at once: a capture that copies the
;; wind and handler records as well as the stack (4e.4, D5 on #782).
(import (scheme base) (scheme write))
(define (loop n acc) (if (= n 0) acc (loop (- n 1) (+ acc (call/cc (lambda (k) 1))))))
(define (extents)
  (with-exception-handler
   (lambda (e) 0)
   (lambda () (dynamic-wind (lambda () #f) (lambda () (loop 20000 0)) (lambda () #f)))))
(define (deep d) (if (= d 0) (extents) (+ 0 (deep (- d 1)))))
(display (deep 1000))
