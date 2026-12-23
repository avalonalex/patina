;; early exit through call/cc in tail position of a handler's thunk
(import (scheme base) (scheme write))
(define (find-odd lst)
  (call/cc (lambda (return)
    (for-each (lambda (x) (if (odd? x) (return x))) lst)
    #f)))
(define (test)
  (let ((v (with-exception-handler
             (lambda (e) 'inner)
             (lambda () (find-odd '(2 3 4))))))
    (list v (raise-continuable 'oops))))
(display (with-exception-handler
           (lambda (e) 'outer)
           (lambda () (list (test)))))
(newline)
