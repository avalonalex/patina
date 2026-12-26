;; The checker of `(patina typed)` (#1304).  It looks at a program and does not run it:
;;
;;   (check-forms '((ann (lambda (x) (string-length x)) (-> (U String #f) Integer))))      =>  #f
;;
;;   in (string-length x)
;;      x can be #f and has to be String
;;
;; #t means: no procedure in it gets a value that it does not take, and the type of each expression
;; is right.  When it cannot be sure it says #f, and what it misses.
;;
;; Only expressions are looked at now (#1306), and it knows few standard procedures.  Definitions
;; and records come next.  An experiment: until #1315 is finished, names here may change without
;; notice.  PRD/typed/TYPED_DESIGN.md explains the code: tests are in chapter 4 (facts.scm and
;; rules.scm), calls in chapters 5 and 6 (calls.scm), what can change in chapter 7 (cells.scm).
(define-library (patina typed check)
  (import (scheme base) (scheme write) (patina typed core))
  (export check-forms)
  (include "complain.scm" "facts.scm" "look.scm" "hints.scm" "cells.scm" "calls.scm" "shapes.scm"
           "forms.scm" "definitions.scm" "lambdas.scm" "rules.scm" "records.scm" "table.scm"
           "front.scm"))
