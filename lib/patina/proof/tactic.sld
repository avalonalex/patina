;; Tactics (#1227): Scheme procedures that fill a goal and leave new ones, and what
;; one needs to write more of them.  `(by tactic ...)` in a proof runs them.
;;
;;   (define-tactic (swap)                    ; the second goal first
;;     (let ((goals (current-goals))) (add-goals! (list (cadr goals)))))
;;
;; Nothing here is trusted.  What the tactics leave behind is a term, and the kernel
;; checks it like any other.
;;
;; An experiment: until #1229 is finished, names here may change without notice.
;; PRD/proof/PROOF_DESIGN.md explains it in chapter 11, and chapter 18 has the list.
(define-library (patina proof tactic)
  (import (scheme base) (scheme cxr) (scheme write) (srfi 69)
          (patina proof kernel) (patina proof elab))
  (export run-tactics tactic! define-tactic run-tactic current-goals
          goal-type goal-context close-goal! add-goals! show-goals trace-proofs
          current-tactic set-current-tactic! set-equations!)
  (include "tactic.scm"))
