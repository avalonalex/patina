;;; The words of (patina typed) without the checker: programs mean the same, and nothing is checked.
(define-library (patina typed notation)
  (export typed : define-type believe define-lemma ann trust assert)
  (import (scheme base))
  (include "words.scm")
  (begin
    (define-syntax typed
      (syntax-rules (export)
        ((_ (export name ...) form ...)
         (define-values (name ...) (let () form ... (values name ...))))
        ((_ form ...) (begin form ...))))))
