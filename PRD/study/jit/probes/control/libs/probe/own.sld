(define-library (probe own) (export noop) (import (except (scheme base) car)) (begin (define (car x) x) (define (noop) (car 1))))
