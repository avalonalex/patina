;; macros that look for a name: `else` is that of (scheme base) in both places; `stop` is a name of
;; the library, and none of the program
(define-library (kinds)
  (export kind other-kind)
  (import (scheme base))
  (begin
    (define stop 5)
    (define-syntax kind (syntax-rules (else) ((_ else) "else") ((_ e) 'other)))
    (define-syntax other-kind (syntax-rules (stop) ((_ stop) 1) ((_ e) 'other)))))
(import (scheme base) (scheme write) (kinds))
(display (symbol->string (kind else)))
(display (other-kind stop))
