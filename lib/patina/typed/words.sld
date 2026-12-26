;; What a program writes for `(patina typed)` (#1304).  All of it stands for ordinary Scheme, or for
;; nothing, so that a program is the same with it and without it.
(define-library (patina typed words)
  (import (scheme base))
  (export ann trust assert)
  (begin
    (define-syntax ann (syntax-rules () ((_ e type) e)))        ; e, and the checker has to agree
    (define-syntax trust (syntax-rules () ((_ e type) e)))      ; e, and nobody checks the type
    (define (assert ok) (if (not ok) (error "assertion failed")))))
