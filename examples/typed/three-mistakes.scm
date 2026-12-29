(import (scheme base) (scheme write))

(define (largest l)
  (let loop ((l l) (best #f))
    (if (null? l)
        best
        (loop (cdr l) (max best (car l))))))

(define (sum v)
  (let loop ((i 0) (total 0))
    (if (> i (vector-length v))
        total
        (loop (+ i 1) (+ total (vector-ref v i))))))

(define (average l) (quotient (apply + l) (length l)))

(display (largest '(3 1 2)))
(display (sum (vector 1 2 3)))
(display (average '(1 2 4)))
(display (average '()))
