;; From what a person writes to kernel terms: holes, unification, elaboration.
;; Nothing here is trusted.  A mistake here makes a term the kernel refuses.
(define-library (patina proof elab)
  (import (scheme base) (scheme cxr) (scheme write) (srfi 69)
          (patina proof kernel))
  (export
   current-env set-current-env!
   ;; holes
   new-hole new-goal hole-of hole-type hole-locals hole-value hole-assign! hole-solved?
   new-level-hole reset-holes! mark undo! resolve resolve-level holes-in
   ;; unification
   unify type-of whnf-r
   ;; elaboration
   elaborate elaborate-type elaborate-in with-own-blocks set-deferred-runner! finish
   local? elab elab-head eliminate inductive-type-of generalize same-head-unify visible?
   filter-context settle-levels! beta-apply unfold-head without-unfolding
   close-lam constant-term expand-binders notation! notation-for free-name
   clause-for clause-variables pattern-variables check-clauses names?
   split-binders one-binder list-head
   proof-error attempt parts a-name
   ;; printing
   show-term show-type)
  (include "elab.scm" "print.scm"))
