;; poll-callcc's twin: the same counter and allocation, looped by a named
;; let instead of re-entering a continuation.
(import (scheme base) (scheme write) (scheme process-context))
(define (arg k default) (if (> (length (command-line)) k) (string->number (list-ref (command-line) k)) default))
(define (run n)
  (let ((k #f) (count 0) (acc '()))
    (let again ()
      (set! count (+ count 1))
      (set! acc (cons count (if (pair? acc) (cdr acc) '())))
      (if (< count n) (again) count))))
(display (run (arg 1 2000000)))
(newline)
