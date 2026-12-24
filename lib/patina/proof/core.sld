;; Fully explicit notation for the terms of `(patina proof kernel)`, as lists: a
;; reader and a printer.  docs/PROOF_LIBRARY.md explains it in chapter 10.
(define-library (patina proof core)
  (import (scheme base) (scheme cxr) (srfi 69) (patina proof kernel))
  (export core->term core->level term->core level->core run-core)
  (include "core.scm"))
