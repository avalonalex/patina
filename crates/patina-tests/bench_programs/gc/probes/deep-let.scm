;; A non-tail recursion D deep with a `let` per level, whose closure dies once
;; called while its frame stays on the stack (4f.1, #986). Each closure is
;; charged an estimate and dropped, so collections come at a steady rate
;; while every one marks the whole chain so far: the pause grows with the
;; square of D until frames once captured count in L (ruling 6 (iii) on
;; #782). Argument: D (default 100,000).
(import (scheme base) (scheme write) (scheme process-context))
(define (arg k default) (if (> (length (command-line)) k) (string->number (list-ref (command-line) k)) default))
(define (down d)
  (if (= d 0)
      0
      (let ((x d))
        (+ 1 (down (- x 1))))))
(define d (arg 1 100000))
(display (- (down d) d))
(newline)
