;; The words of `(patina typed)` without the checker (#1304).  A program that imports this library in
;; its place means the same, and nothing is checked: to see what a refused program does, or to run
;; one that has been checked without waiting for the checker.
(define-library (patina typed notation)
  (import (scheme base) (patina typed words))
  (export typed use export : define-type define-lemma believe ann trust assert watch-loops!
          type-rule!)
  (begin
    (define (watch-loops! on?) (if #f #f))      ; nobody looks at a loop
    (define (type-rule! name compute) (if #f #f))       ; and nobody asks for a type
    (define-syntax typed
      (syntax-rules (use export)
        ((_ (use x ...) (export name ...) form ...) (typed (export name ...) form ...))
        ((_ (export name ...) (use x ...) form ...) (typed (export name ...) form ...))
        ((_ (export name ...) form ...)
         (begin (define-values (typed:values) (let () form ... (in-a-list name ...)))
                (define-in-turn typed:values name ...)))
        ((_ (use name ...) form ...) (begin form ...))
        ((_ form ...) (begin form ...))))))
