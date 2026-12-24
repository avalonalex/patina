;; Fully explicit notation for the terms of `(patina proof kernel)`, as lists: a
;; reader and a printer, and how names are shown.  docs/PROOF_LIBRARY.md explains it in chapter 10.
(define-library (patina proof core)
  (import (scheme base) (scheme char) (scheme cxr) (scheme write) (srfi 69) (patina proof kernel))
  (export core->term core->level term->core level->core run-core show-datum)
  (include "core.scm"))
