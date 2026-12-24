;; a composable continuation tail-called from a handler's thunk
(import (scheme base) (scheme write))
(define t (make-continuation-prompt-tag 'p))
(define kc #f)
(call-with-continuation-prompt
  (lambda () (+ 1 (call-with-composable-continuation
                    (lambda (k) (set! kc k) 1) t)))
  t (lambda (x) x))
(define (test)
  (let ((v (with-exception-handler
             (lambda (e) 'inner)
             (lambda () (kc 41)))))
    (list v (raise-continuable 'oops))))
(display (with-exception-handler
           (lambda (e) 'outer)
           (lambda () (list (test)))))
(newline)
