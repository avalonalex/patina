;; a handler's thunk that tail-calls a procedure with more registers
(import (scheme base) (scheme write))
(define (big a b c d e f g h)
  (list (+ a 1) (+ b 1) (+ c 1) (+ d 1) (+ e 1) (+ f 1) (+ g 1) (+ h 1)))
(define (test)
  (let ((v (with-exception-handler
             (lambda (e) 'inner)
             (lambda () (big 1 2 3 4 5 6 7 8)))))
    (list v (raise-continuable 'oops))))
(display (with-exception-handler
           (lambda (e) 'outer)
           (lambda () (list (test)))))
(newline)
