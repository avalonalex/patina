;; The inside of `(patina typed types)`, for the checker: all that it needs to take types apart.
;; Programs import `(patina typed types)`, which is the same with a small door.
(define-library (patina typed core)
  (import (scheme base) (scheme write)
          (only (patina typed arithmetic) fixed just constant-of terms-of combine))
  (export standard-types define-types parse show fits? join meet minus type-of-datum fresh
          define-name! letter?
          ;; small things that R7RS leaves out
          first second third fourth filter fold any? every? map-in-order append-map first-ones twice?
          ;; what types are made of
          tag tagged? none none? pair-type list-of list-type? make-fn fn-vars fn-params fn-rest
          fn-result fn-test instance spelling parts kinds-in join* one-value? general
          type-variables substitute seen field-types apart? promise-type?
          make-such plain as-condition with-objects ->sum sum->object set-prover!    ; and conditions
          ;; what the variables of a call have to stand for
          fit solution uppers-of steps-so-far)
  (include "lists.scm" "types.scm" "inside.scm" "notation.scm"))
