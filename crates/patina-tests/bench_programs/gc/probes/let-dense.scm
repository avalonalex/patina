;; Three nested `let`s per iteration of a self tail-calling loop, each reading
;; the one outside it (4f.1, #986): what the tree-walker's frames cost when
;; nearly every expression binds. Argument: iterations (default 1,000,000).
(import (scheme base) (scheme write) (scheme process-context))
(define (arg k default) (if (> (length (command-line)) k) (string->number (list-ref (command-line) k)) default))
(define (step i)
  (let ((a (+ i 1)))
    (let ((b (* a 2)) (c (- a 1)))
      (let ((d (+ b c)))
        (- d a)))))
(define (loop n acc) (if (= n 0) acc (loop (- n 1) (+ acc (step n)))))
(display (loop (arg 1 1000000) 0))
(newline)
