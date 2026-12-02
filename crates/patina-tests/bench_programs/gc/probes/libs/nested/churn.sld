;; The nested churn probe's library (nested-churn.scm): one body form that
;; allocates 2,000,000 16-element vectors, each dropped by the next, as a
;; library loaded at a running program's call runs it (K16, #948).
(define-library (nested churn)
  (export n)
  (import (scheme base))
  (begin
    (define n
      (let loop ((i 0) (last #f))
        (if (= i 2000000)
            (vector-length last)
            (loop (+ i 1) (make-vector 16 i)))))))
