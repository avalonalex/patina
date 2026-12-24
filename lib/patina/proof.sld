;; A small proof assistant after Lean 4 (#1219): declare types, functions and
;; theorems, and nothing is a theorem that the kernel has not checked.
;;
;;   (import (patina proof))
;;   (theorem (And.symm (p q : Prop) (h : (and p q))) (and q p)
;;     (And.intro (And.right h) (And.left h)))
;;   (print axioms And.symm)
;;
;; This library is the commands, and a prelude of logic, equality, natural numbers
;; and lists, with Lean's names.  `(patina proof tactic)` has what new tactics need.
;;
;; Names are settled, and are Lean's where Lean has one.
;; docs/PROOF_LIBRARY.md is manual and course in one; begin with its chapter 1.
;; `(patina proof file)` has the second check, in a fresh process: only that makes
;; sure that nothing in this one was tampered with.
(define-library (patina proof)
  (import (scheme base) (scheme cxr) (scheme write)
          (only (patina proof core) show-datum)
          (patina proof kernel) (patina proof elab) (patina proof tactic))
  (export def theorem inductive axiom example check reduce print axioms
          show-proof define-tactic tactic! run-tactic trace-proofs
          proof-environment declare! notation!)
  (include "proof/front.scm" "proof/prelude.scm"))
