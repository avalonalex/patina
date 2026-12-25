;; Server-style: a loop with little live data that, once, half-way between
;; its two timed segments, builds a peak of vectors and drops it (#616).
;; What a collection does in its pause after the drop is held to what it did
;; before the peak (SS3). The `(gc)` at the drop is the first collection
;; after it, from which the runner reads. Argument 2 is the peak's length.
(import (scheme base) (scheme write) (scheme process-context) (patina debug))
(include "driver.scm")
(define (build n) (let loop ((i 0) (acc '())) (if (= i n) acc (loop (+ i 1) (cons (vector i i) acc)))))
(define drop-at (* 2 (steady-number 1)))
(define big #f)
(define acc '())
(steady-run
 (lambda (i)
   (if (= i drop-at)
       (begin
         (set! big (build (steady-number 2)))
         (set! big #f)
         (gc)))
   (set! acc (if (= 0 (modulo i 1000)) '() (cons i acc)))))
