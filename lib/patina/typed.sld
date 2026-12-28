;; Types for parts of a program (#1304):
;;
;;   (import (scheme base) (patina typed))
;;   (typed
;;     (: size (-> (U String #f) Integer))
;;     (define (size x) (if x (string-length x) 0)))
;;
;; The checker looks at what stands in a `typed` form.  If something is wrong it says what, and the
;; form is an error, before any of it has run.  Otherwise the form is what stands in it, and the types
;; are gone.
;;
;; Each typed form is an island.  It knows standard Scheme and itself.  What another typed form has
;; defined, in this program or in a library, it has to name: (typed (use size) (size "abc")).  And of
;; other code one says what to expect: (believe name type).
;;
;; A typed form that begins with (export name ...) guards what the outside gives to these.
;;
;; `(patina typed notation)` has the same words and no checker.  `(patina typed check)` is the
;; checker alone, for programs that are data.
;;
;; An experiment: until #1315 is finished, names here may change without notice.
;; PRD/typed/TYPED_DESIGN.md explains it, in chapter 16.
(define-library (patina typed)
  (import (scheme base) (scheme case-lambda) (scheme lazy)
          (patina typed words) (patina typed standard) (patina typed check))
  (export typed use export : define-type define-lemma believe ann trust assert check-forms watch-loops!
          type-rule!)
  (include "typed/islands.scm"))
