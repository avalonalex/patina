;; The trusted part: terms, the type checker and the environment.
;; Nothing outside this library can make a declaration, so a theorem that is
;; in an environment got there through `add-theorem!`, which checked it.
(define-library (patina proof kernel)
  (import (scheme base) (scheme cxr) (srfi 69))
  (export
   ;; levels
   level-zero level-succ level-max level-imax level-param
   level? level-kind level-a level-b level=? level<=? level-substitute
   ;; terms
   mk-bvar mk-sort mk-const mk-app mk-lam mk-pi mk-let
   term? bvar? fvar? sort? const? app? lam? pi? let?
   bvar-index fvar-id fvar-name fvar-type sort-level const-name const-levels
   app-fn app-arg
   binder-name binder-type binder-body binder-info
   let-name let-type let-value let-body
   term-range term-open? fresh-fvar
   instantiate instantiate* abstract abstract* apply-term
   term-head term-args lam-over pi-over instantiate-level-params
   ;; environments and declarations
   make-environment environment? environment-ref environment-declarations
   declaration? declaration-kind declaration-name declaration-params
   declaration-type declaration-value declaration-height declaration-data
   recursor-info? recursor-inductive recursor-nparams recursor-nmotives
   recursor-nminors recursor-nindices recursor-rules recursor-k? recursor-proofs?
   inductive-info? inductive-nparams inductive-nindices inductive-constructors
   inductive-recursor
   constructor-info? constructor-inductive constructor-index
   constructor-nparams constructor-nfields
   add-axiom! add-definition! add-theorem! add-inductive! add-quotient!
   ;; the judgements
   infer whnf whnf-core def-eq? prop?
   axioms-used)
  (include "kernel.scm"))
