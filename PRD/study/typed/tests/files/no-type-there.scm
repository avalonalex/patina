;; a library that is refused: its car has no type line, and hides the one of standard Scheme
(define-library (no type there)
  (export car first)
  (import (except (scheme base) car) (patina typed))
  (begin
    (define (car x) "not the first one")
    (: first (-> Integer Integer))
    (define (first n) n)))
(import (scheme base) (scheme write) (patina typed) (no type there))
(define (sum l) (if (pair? l) (+ (first (car l)) (sum (cdr l))) 0))
(display (sum '(1 2)))
(newline)
