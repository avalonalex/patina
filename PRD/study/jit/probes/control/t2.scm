;; a continuable raise inside a prompt, answered by a handler installed
;; outside it: is that handler still installed after the prompt's body returns?
(import (scheme base) (scheme write))
(define t (make-continuation-prompt-tag 'p))
(display (with-exception-handler
           (lambda (e) (list 'h e))
           (lambda ()
             (let* ((a (call-with-continuation-prompt
                         (lambda () (list (raise-continuable 1))) t))
                    (b (raise-continuable 2)))
               (list a b)))))
(newline)
