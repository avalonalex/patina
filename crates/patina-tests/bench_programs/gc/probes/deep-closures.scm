;; A non-tail recursion D deep with a `let` and a closure per level, then, at
;; the bottom, M short-lived 16-element vectors (4f.1, #986): every collection
;; there marks the whole chain of frames the recursion holds. Arguments: D
;; (default 100,000) and M (default 5,000,000).
(import (scheme base) (scheme write) (scheme process-context))
(define (arg k default) (if (> (length (command-line)) k) (string->number (list-ref (command-line) k)) default))
(define (churn m)
  (let loop ((i 0))
    (if (< i m) (begin (make-vector 16 i) (loop (+ i 1))) 0)))
(define (down d m)
  (if (= d 0)
      (churn m)
      (let ((f (lambda () d)))
        (+ (f) (down (- d 1) m)))))
(define d (arg 1 100000))
(display (- (down d (arg 2 5000000)) (quotient (* d (+ d 1)) 2)))
(newline)
