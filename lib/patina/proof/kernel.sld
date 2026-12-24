;; The trusted part of `(patina proof)`: a small proof checker after the kernel
;; of Lean 4 (#1219).  So far universe levels and terms (#1220); the checker
;; itself comes with #1221.
;;
;; An experiment: until #1229 is finished, names here may change without notice.
;; PRD/proof/PROOF_DESIGN.md explains every line, levels in chapter 3 and terms
;; in chapter 4.  Portable on purpose: R7RS-small and SRFI 69, nothing of
;; Patina's own, so that chibi and Gauche run the same tests.
(define-library (patina proof kernel)
  (import (scheme base))
  (export
   ;; levels
   level-zero level-succ level-max level-imax level-param
   level? level-kind level-a level-b (rename door:level-substitute level-substitute)
   (rename door:level=? level=?) (rename door:level<=? level<=?)
   ;; terms
   mk-bvar mk-sort mk-app mk-lam mk-pi mk-let (rename door:mk-const mk-const)
   term? bvar? fvar? sort? const? app? lam? pi? let?
   bvar-index fvar-id fvar-name fvar-type sort-level
   const-name (rename door:const-levels const-levels)
   app-fn app-arg
   binder-name binder-type binder-body binder-info
   let-name let-type let-value let-body
   term-range term-open? fresh-fvar apply-term term-head term-args
   (rename door:instantiate instantiate) (rename door:instantiate* instantiate*)
   (rename door:abstract abstract) (rename door:abstract* abstract*)
   (rename door:lam-over lam-over) (rename door:pi-over pi-over)
   (rename door:instantiate-level-params instantiate-level-params)
   set-step-limit!)
  (include "kernel.scm"))
