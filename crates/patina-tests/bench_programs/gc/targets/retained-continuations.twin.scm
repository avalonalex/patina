;; retained-continuations' twin: the same descents to depth 100 and the
;; same ring of 1,000, each slot given a closure instead of a continuation.
(import (scheme base) (scheme write) (scheme process-context))
(define (arg k default) (if (> (length (command-line)) k) (string->number (list-ref (command-line) k)) default))
(define ring (make-vector 1000 #f))
(define (capture i d)
  (if (= d 0)
      (begin (vector-set! ring (modulo i 1000) (lambda () i)) 0)
      (+ 0 (capture i (- d 1)))))
(let loop ((i 0) (n (arg 1 30000)))
  (if (< i n) (begin (capture i 100) (loop (+ i 1) n))))
(display (vector-length ring))
(newline)
