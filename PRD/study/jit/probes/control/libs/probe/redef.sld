(define-library (probe redef) (export noop) (import (scheme base)) (begin (define (car x) x) (define (noop) (car 1))))
