;; Server-style: a peak of 2,000,000 two-element vectors, dropped by a program
;; that then waits (#616): one `(notify-idle)`, after which the footprint is
;; read, and then a loop with little live data. Argument 2 is the peak's
;; length.
(import (scheme base) (scheme write) (scheme process-context) (patina debug))
(include "driver.scm")
(define (build n) (let loop ((i 0) (acc '())) (if (= i n) acc (loop (+ i 1) (cons (vector i i) acc)))))
(define big (build (steady-number 2)))
(set! big #f)
(steady-idle-reading)
(define acc '())
(steady-run
 (lambda (i)
   (set! acc (if (= 0 (modulo i 1000)) '() (cons i acc)))))
