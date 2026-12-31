;; From what a person writes to kernel terms (#1226): holes for what was left out,
;; unification to fill them, universe levels, `match`, notations, and the printer.
;;
;; Nothing here is trusted.  A mistake here makes a term that the kernel refuses, or
;; one that says something else than you meant, which `print` shows.
;;
;; This is the inside of the front end, exported for `(patina proof)`, for tactics and for
;; tests: unlike those of the other libraries, names here may change.
;; docs/PROOF_LIBRARY.md explains it in chapter 10.  Portable like the kernel.
(define-library (patina proof elab)
  (import (scheme base) (scheme cxr) (scheme write) (srfi 69)
          (patina proof kernel))
  (export
   current-env set-current-env!
   ;; holes
   new-hole new-goal hole-of hole-type hole-locals hole-value hole-assign! hole-solved?
   new-level-hole level-hole? level-assign! reset-holes! mark undo! resolve resolve-level holes-in
   ;; unification
   unify type-of whnf-r statement? set-attempts-limit!
   ;; elaboration
   elaborate elaborate-type elaborate-in with-own-blocks set-deferred-runner! finish
   local? elab elab-head eliminate inductive-type-of generalize same-head-unify visible?
   filter-context settle-levels! beta-apply unfold-head without-unfolding
   close-lam constant-term declaration-meant expand-binders notation! notation-for free-name
   clause-for clause-variables pattern-variables check-clauses constructor-named
   split-binders one-binder list-head
   proof-error attempt attempt-freely parts a-variable
   ;; printing
   show-term show-type show-in root-name full-name)
  (include "elab.scm" "print.scm"))
