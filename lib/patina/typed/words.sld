;; What a program writes for `(patina typed)` (#1304).  All of it stands for ordinary Scheme, or for
;; nothing, so that a program is the same with it and without it.  A program with type lines imports
;; this, and runs.  `(patina typed check)` looks at them.
(define-library (patina typed words)
  (import (scheme base))
  (export ann trust assert : define-type)
  (begin
    (define-syntax ann (syntax-rules () ((_ e type) e)))        ; e, and the checker has to agree
    (define-syntax trust (syntax-rules () ((_ e type) e)))      ; e, and nobody checks the type
    (define-syntax : (syntax-rules () ((_ name type) (begin)))) ; what the name stands for
    (define-syntax define-type (syntax-rules () ((_ . definition) (begin))))
    (define (assert ok) (if (not ok) (error "assertion failed")))))
