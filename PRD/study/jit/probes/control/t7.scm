;; how long the stale handler of t3 lasts: it answers a later raise of the same procedure,
;; and is gone once the procedure has returned
(import (scheme base) (scheme write))
(define (first-odd lst)
  (call/cc (lambda (return)
    (for-each (lambda (x) (if (odd? x) (return x))) lst) #f)))
(define (test)
  (let ((v (with-exception-handler (lambda (e) 'inner) (lambda () (first-odd '(2 3 4))))))
    (list v (raise-continuable 'one) (raise-continuable 'two))))
(display (with-exception-handler (lambda (e) 'outer)
  (lambda () (let ((a (test))) (list a (raise-continuable 'three))))))
(newline)
