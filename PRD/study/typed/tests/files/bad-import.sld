(define-library (bad import)
  (export f)
  (import (only (scheme base) define stirng-append))
  (begin (define (f x) x)))
