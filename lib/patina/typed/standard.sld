;; What the names in a program mean: for `typed`, in `(patina typed)` (#1304).  It needs nothing of
;; standard Scheme but the names, so it imports all of it, and it is kept small: some systems look
;; through all names of a library when they compare two.  Chapter 16 of PRD/typed/TYPED_DESIGN.md
;; explains it.
(define-library (patina typed standard)
  (import (scheme base) (scheme case-lambda) (scheme char) (scheme complex) (scheme cxr)
          (scheme eval) (scheme file) (scheme inexact) (scheme lazy) (scheme load)
          (scheme process-context) (scheme read) (scheme repl) (scheme time) (scheme write)
          (only (scheme r5rs) exact->inexact inexact->exact null-environment
                scheme-report-environment)
          (patina typed words))
  (export standard-names meanings-in)
  (include "standard.scm"))
