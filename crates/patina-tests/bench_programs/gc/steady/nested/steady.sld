;; nested-churn.scm's library: the lane's driver run in a library's body,
;; which the program loads at a call (`environment`), each cycle a 16-element
;; vector dropped by the next (#948).
(define-library (nested steady)
  (export last)
  (import (scheme base) (scheme write) (scheme process-context) (patina debug))
  (begin
    (include "../driver.scm")
    (define last #f)
    (steady-run (lambda (i) (set! last (make-vector 16 i))))))
