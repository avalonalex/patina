(define-library (patina typed)
  (export check-forms check-program typed : define-type believe ann assert)
  (import (scheme base) (scheme write) (scheme cxr))
  (include "typed/lists.scm" "typed/arithmetic.scm" "typed/types.scm" "typed/facts.scm" "typed/inside.scm" "typed/notation.scm"
           "typed/macros.scm" "typed/check.scm" "typed/texts.scm" "typed/forms.scm" "typed/bodies.scm" "typed/rules.scm" "typed/steady.scm" "typed/basics.scm" "typed/front.scm"))
