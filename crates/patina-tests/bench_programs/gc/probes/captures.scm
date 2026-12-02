;; call/cc captures at the bottom of a non-tail recursion D deep with a `let`
;; per level (4f.1, #986). A 64-entry ring keeps the latest captures, so most
;; die young and a few outlive a collection with the levels below them, and
;; each capture conses a short list. Arguments: D (default 10,000) and
;; captures (default 200,000).
(import (scheme base) (scheme write) (scheme process-context))
(define (arg k default) (if (> (length (command-line)) k) (string->number (list-ref (command-line) k)) default))
(define ring (make-vector 64 #f))
(define (capture-loop n)
  (let loop ((i 0) (acc 0))
    (if (= i n)
        acc
        (let ((k (call/cc (lambda (k) k))))
          (vector-set! ring (modulo i 64) (list k i i i))
          (loop (+ i 1) (+ acc 1))))))
(define (down d n)
  (if (= d 0)
      (capture-loop n)
      (let ((x d))
        (+ 0 (down (- x 1) n)))))
(display (down (arg 1 10000) (arg 2 200000)))
(newline)
