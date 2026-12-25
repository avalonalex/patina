;; include is a procedure of this program, so nothing is read
(import (scheme base) (scheme write))
(define (include x) x)
(include "nested/other.scm")
(display "read nothing")
(newline)
