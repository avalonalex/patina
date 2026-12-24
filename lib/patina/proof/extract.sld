;; From definitions to ordinary Scheme procedures (#1228).  Types and proofs are dropped:
;; their work was done when the kernel accepted the definition.
;;
;;   (def (double (n : Nat)) Nat (match n (zero 0) ((succ k) (+ (double k) 2))))
;;   ((extract-procedure (proof-environment) 'double) 21)   =>  42
;;
;; `extract-definitions` answers the code.  A Nat is an integer from 0 up, a List a list,
;; a Bool #t or #f, and any other value a list headed by the name of its constructor.
;; A procedure takes the arguments that are there at run time, all at once; a function that
;; is given to it takes one argument at a time, and gets #f for a type or a proof.
;; `represent!` adds other representations.
;;
;; The kernel does not check this translation, so who runs the code trusts it.  It has no
;; part in what is a theorem.
;;
;; An experiment: until #1229 is finished, names here may change without notice.
;; PRD/proof/PROOF_DESIGN.md explains it in chapter 14.
(define-library (patina proof extract)
  (import (scheme base) (scheme cxr) (scheme eval) (srfi 69) (patina proof kernel))
  (export extract-definitions extract-procedure represent!)
  (include "extract.scm"))
