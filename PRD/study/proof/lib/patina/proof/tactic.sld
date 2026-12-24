;; Tactics: Scheme procedures that fill goals.  None of this is trusted.
(define-library (patina proof tactic)
  (import (scheme base) (scheme cxr) (scheme write) (srfi 69)
          (patina proof kernel) (patina proof elab))
  (export run-tactics tactic! define-tactic run-tactic current-goals
          goal-type goal-context close-goal! add-goals! show-goals trace-proofs
          current-tactic set-current-tactic! set-equations!)
  (include "tactic.scm"))
