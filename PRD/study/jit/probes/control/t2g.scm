(use gauche.partcont)
(display (with-exception-handler
           (lambda (e) (list 'h e))
           (lambda ()
             (let* ((a (reset (list (raise-continuable 1))))
                    (b (raise-continuable 2)))
               (list a b)))))
(newline)
