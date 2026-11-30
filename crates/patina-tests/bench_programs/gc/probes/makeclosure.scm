;; Three closures made per iteration of a self tail-calling loop, 5,000,000
;; iterations (#942): each dropped by the next iteration, so MakeClosure and
;; the collections it triggers dominate.
(import (scheme base) (scheme write))
(define (loop n a b c)
  (if (= n 0)
      (+ (a) (b) (c))
      (loop (- n 1) (lambda () n) (lambda () (+ n 1)) (lambda () (* n 2)))))
(display (loop 5000000 (lambda () 0) (lambda () 0) (lambda () 0)))
(newline)
