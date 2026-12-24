(import (scheme base) (scheme write))
(define (test)
  (let ((v (with-exception-handler
             (lambda (e) 'inner)
             (lambda () (call/cc (lambda (k) (k 1)))))))
    (list v (raise-continuable 'oops))))
(display (with-exception-handler (lambda (e) 'outer) (lambda () (list (test)))))
(newline)
