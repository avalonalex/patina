;; The trusted part of `(patina proof)`: a small proof checker after the kernel
;; of Lean 4 (#1219): universe levels, terms, the checker, inductive types,
;; quotients, and the list of axioms that a declaration rests on.
;;
;; Nothing outside this library can make a declaration, so a theorem that is in an
;; environment got there through `add-theorem!`, which checked it.
;;
;; An experiment: until #1229 is finished, names here may change without notice.
;; PRD/proof/PROOF_DESIGN.md explains every line, in chapters 3 to 8.  Portable
;; on purpose: R7RS-small and SRFI 69, nothing of Patina's own, so that chibi and
;; Gauche run the same tests.
(define-library (patina proof kernel)
  (import (scheme base) (scheme cxr) (srfi 69))
  (export
   ;; levels
   level-zero level-succ level-max level-imax level-param
   level? level-kind level-a level-b (rename door:level-substitute level-substitute)
   (rename door:level=? level=?) (rename door:level<=? level<=?)
   ;; terms
   mk-bvar mk-sort mk-app (rename door:mk-lam mk-lam) (rename door:mk-pi mk-pi)
   (rename door:mk-let mk-let) (rename door:mk-const mk-const)
   term? bvar? fvar? sort? const? app? lam? pi? let?
   bvar-index fvar-id fvar-name fvar-type sort-level
   const-name (rename door:const-levels const-levels)
   app-fn app-arg
   binder-name binder-type binder-body binder-info
   let-name let-type let-value let-body
   term-range term-open? (rename door:fresh-fvar fresh-fvar)
   (rename door:apply-term apply-term) (rename door:term-head term-head)
   (rename door:term-args term-args)
   (rename door:instantiate instantiate) (rename door:instantiate* instantiate*)
   (rename door:abstract abstract) (rename door:abstract* abstract*)
   (rename door:lam-over lam-over) (rename door:pi-over pi-over)
   (rename door:instantiate-level-params instantiate-level-params)
   ;; environments and declarations
   make-environment environment? environment-ref environment-declarations
   declaration? declaration-kind declaration-name
   (rename door:declaration-params declaration-params)
   declaration-type declaration-value declaration-height declaration-data
   recursor-info? recursor-inductive recursor-nparams recursor-nminors recursor-nindices
   (rename door:recursor-rules recursor-rules) recursor-k? recursor-proofs?
   inductive-info? inductive-nparams inductive-nindices
   (rename door:inductive-constructors inductive-constructors) inductive-recursor
   constructor-info? constructor-inductive constructor-nparams constructor-nfields
   (rename door:add-axiom! add-axiom!) (rename door:add-definition! add-definition!)
   (rename door:add-theorem! add-theorem!) (rename door:add-inductive! add-inductive!)
   (rename door:add-quotient! add-quotient!)
   ;; the judgements
   (rename door:infer infer) type-of-checked (rename door:whnf whnf) (rename door:whnf-core whnf-core)
   (rename door:def-eq? def-eq?) (rename door:prop? prop?)
   set-step-limit! axioms-used)
  (include "kernel.scm"))
