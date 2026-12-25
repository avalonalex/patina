(define-library (patina typed)
  (export check-forms check-file check-files forget-files! forget-program! typed : define-type
          believe define-lemma ann trust assert set-prover! type-rule! watch-loops!)
  (import (scheme base) (scheme write) (scheme cxr) (scheme char) (scheme inexact) (scheme file)
          (scheme lazy) (scheme eval) (patina typed words) (patina typed standard))
  (include "typed/lists.scm" "typed/arithmetic.scm" "typed/types.scm" "typed/facts.scm"
    "typed/inside.scm" "typed/notation.scm"
    "typed/macros.scm" "typed/check.scm" "typed/texts.scm" "typed/forms.scm" "typed/bodies.scm"
    "typed/rules.scm" "typed/steady.scm" "typed/shapes.scm" "typed/basics.scm" "typed/front.scm"
    "typed/guards.scm" "typed/islands.scm" "typed/reader.scm" "typed/file.scm"))
