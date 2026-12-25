;; the types stand in a file of their own; assert is a word that the program itself has to import
(import (scheme base))
(define (half n) (assert (even? n)) (quotient n 2))
