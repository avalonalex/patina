;; (shapes) exports the type Shape.  A type line here can also mention its records.
(import (scheme base) (scheme write) (patina typed notation) (shapes))
(: bigger (-> circle box Shape))
(define (bigger a b) (if (< (area a) (area b)) b a))
(display (area (bigger (make-circle 1) (make-box 2 3))))
(display (bigger (make-box 1 1) (make-box 2 3)))
