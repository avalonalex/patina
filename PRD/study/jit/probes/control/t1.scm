;; call/cc in tail position of a handler's thunk, re-entered after the
;; thunk has returned: is the inner handler still installed?
(import (scheme base) (scheme write))
(define k #f)
(define count 0)
(define (test)
  (let ((v (with-exception-handler
             (lambda (e) 'inner)
             (lambda () (call/cc (lambda (c) (set! k c) 0))))))
    (set! count (+ count 1))
    (if (< count 2)
        (k 1)
        (raise-continuable 'oops))))
(display (with-exception-handler
           (lambda (e) 'outer)
           (lambda () (list (test)))))
(newline)
