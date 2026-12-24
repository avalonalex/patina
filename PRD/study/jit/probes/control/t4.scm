;; abort to a prompt whose call is in tail position of a handler's thunk
(import (scheme base) (scheme write))
(define t (make-continuation-prompt-tag 'p))
(define (test)
  (let ((v (with-exception-handler
             (lambda (e) 'inner)
             (lambda ()
               (call-with-continuation-prompt
                 (lambda () (+ 1 (abort-current-continuation t 5)))
                 t (lambda (x) x))))))
    (list v (raise-continuable 'oops))))
(display (with-exception-handler
           (lambda (e) 'outer)
           (lambda () (list (test)))))
(newline)
