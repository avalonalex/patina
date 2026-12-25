;; the words of (scheme base) that are no values can be named in an import, too
(import (only (scheme base) define define-syntax syntax-rules ... _ else cond + = newline)
        (scheme write))
(define-syntax sum (syntax-rules () ((_ x ...) (+ x ...))))
(define (size n) (cond ((= n 0) "none") (else "some")))
(display (sum 1 2 3))
(display (size 1))
(newline)
