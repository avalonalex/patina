;; Check a file that Lean 4.38 wrote: `lean4export`, format 3.2.0.  Lean's proofs
;; come as terms of its kernel, and this library gives them to ours.
;; docs/PROOF_LIBRARY.md explains it in chapter 23.
(define-library (patina proof lean)
  (import (scheme base) (scheme cxr) (scheme write) (scheme file) (scheme process-context)
          (patina proof kernel) (patina proof core) (patina proof file))
  (export read-lean check-lean-port check-lean-file)
  (include "lean.scm"))
