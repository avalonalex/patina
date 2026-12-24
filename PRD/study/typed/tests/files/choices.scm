;;; A program that depends on what the system has.  The checker asks the system that runs it.
(import (scheme base) (scheme write) (patina typed notation)
        (only (srfi 151) bitwise-and bit-count))        ; the checker knows a type for one of them
(believe bit-count (-> Integer Natural))
(define (even-bits? n) (even? (bit-count (bitwise-and n 255))))
(cond-expand
  ((library (there is no such library)) (car '()))
  ((and (library (scheme base)) (not (library (there is no such library))))
   (display (even-bits? 7)))
  (else (car '())))
(define (one-or-two)
  (cond-expand ((library (there is no such library)) (car '())) (else 1)))
(display (even-bits? (+ (one-or-two) (string-length "seven"))))
(display (even-bits? "7"))
