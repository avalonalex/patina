;; (patina proof): the commands a person uses, and a prelude of logic,
;; equality, natural numbers and lists.
(define-library (patina proof)
  (import (scheme base) (scheme cxr) (scheme write)
          (patina proof kernel) (patina proof elab) (patina proof tactic))
  (export def theorem inductive axiom example check reduce print axioms
          show-proof define-tactic tactic! run-tactic trace-proofs
          proof-environment declare! notation!)
  (include "proof/front.scm" "proof/prelude.scm"))
