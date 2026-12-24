;; the same, with one ordinary call that returns before the raise
(import (scheme base) (scheme write))
(define k #f)
(define count 0)
(define (id x) (if (eq? x 'never) (id x) x))
(define (test)
  (let ((v (with-exception-handler
             (lambda (e) 'inner)
             (lambda () (call/cc (lambda (c) (set! k c) 0))))))
    (set! count (+ count 1))
    (if (< count 2)
        (k 1)
        (let ((w (id v)))
          (raise-continuable 'oops)))))
(display (with-exception-handler
           (lambda (e) 'outer)
           (lambda () (list (test)))))
(newline)
