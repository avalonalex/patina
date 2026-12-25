;;; What the names in a program mean.  This library needs nothing of its own but the names, so it
;;; imports all of standard Scheme, and it is kept small: some systems look through all names of a
;;; library when they compare two.
(define-library (patina typed standard)
  (export standard-names meanings-in)
  (import (scheme base) (scheme case-lambda) (scheme char) (scheme complex) (scheme cxr)
          (scheme eval) (scheme file) (scheme inexact) (scheme lazy) (scheme process-context)
          (scheme read) (scheme time) (scheme write) (patina typed words))
  (include "standard.scm"))
