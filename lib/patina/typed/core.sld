;; The inside of `(patina typed types)`, for the checker: all that it needs to take types apart.
;; Programs import `(patina typed types)`, which is the same with a small door.
(define-library (patina typed core)
  (import (scheme base) (scheme write)
          (only (patina typed arithmetic) fixed just constant-of terms-of combine multiply
                mentions-one? unknowns-in true-in? solve
                example conclusion absurd? steps-taken))
  (export standard-types define-types parse show fits? join meet minus type-of-datum whole? fresh
          define-name! letter?
          ;; small things that R7RS leaves out
          first second third fourth filter fold any? every? map-in-order append-map first-ones twice?
          ;; what types are made of
          tag tagged? none none? pair-type list-of list-type? make-fn fn-vars fn-params fn-rest
          fn-result fn-test instance spelling parts kinds-in all-members join* one-value? general
          type-variables substitute seen unknown unfold field-types
          record-changes as-defined apart? promise-type?
          make-such no-parts? plain as-condition with-objects with-objects-in-type ->sum sum->object fn-names
          forgotten blurred objects-in objects-in-fact naming
          ;; what is known at a place
          yes no failed conj disj opposite compare compare-all less at-most assume prove
          nothing-known condition-of
          make-scope
          scope? scope-names scope-types nots-of scope-choices with-names with-name types-of
          type-of has-type? length-known? length-by-type fits-here? takes-enough? part-type owner size? set-worker! set-object-of-variable!
          set-field-read! type-named sizes reading-scope
          term-in names-of-paths steps-of written-tests written-object gap nobody-gets-here? numbers-against
          set-meaning-of! meaning-of looks choices-deep in-a-question? set-own-test! yes-to compared-as
          tests-by-name facts-about
          ;; what the variables of a call have to stand for
          fit solution uppers-of steps-so-far)
  (include "lists.scm" "types.scm" "facts.scm" "inside.scm" "notation.scm"))
