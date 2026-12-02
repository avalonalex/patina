;; Two closures over one four-parameter frame per iteration (4f.1, #986). A
;; 64-entry ring keeps the latest pairs alive, so most closures die young and
;; a few outlive a collection, their shared frame with them. Argument:
;; iterations (default 1,000,000).
(import (scheme base) (scheme write) (scheme process-context))
(define (arg k default) (if (> (length (command-line)) k) (string->number (list-ref (command-line) k)) default))
(define ring (make-vector 64 #f))
(define (pair a b c d) (cons (lambda () (+ a b)) (lambda () (* c d))))
(define (loop i n acc)
  (if (= i n)
      acc
      (let ((p (pair i 1 2 3)))
        (vector-set! ring (modulo i 64) p)
        (loop (+ i 1) n (+ acc ((car p)) ((cdr p)))))))
(display (loop 0 (arg 1 1000000) 0))
(newline)
