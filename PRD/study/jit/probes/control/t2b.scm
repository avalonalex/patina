;; the control: the same program with no prompt in it
(import (scheme base) (scheme write))
(display (with-exception-handler
           (lambda (e) (list 'h e))
           (lambda ()
             (let* ((a ((lambda () (list (raise-continuable 1)))))
                    (b (raise-continuable 2)))
               (list a b)))))
(newline)
