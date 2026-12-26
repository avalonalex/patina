;; The checker of `(patina typed)` (#1304), as far as it is there.
(define-library (patina typed check)
  (import (scheme base) (scheme write) (patina typed core))
  (export check-forms)
  (include "complain.scm" "facts.scm" "look.scm" "cells.scm" "calls.scm" "shapes.scm" "forms.scm"
           "lambdas.scm" "rules.scm" "table.scm" "front.scm"))
