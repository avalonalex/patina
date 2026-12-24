;; Fully explicit notation for kernel terms, as lists: a reader and a printer.
(define-library (patina proof core)
  (import (scheme base) (scheme cxr) (scheme write) (patina proof kernel))
  (export core->term core->level term->core level->core run-core)
  (include "core.scm"))
