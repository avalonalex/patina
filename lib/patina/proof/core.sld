;; Fully explicit notation for the terms of `(patina proof kernel)`, as lists: a
;; reader and a printer.  An experiment, like the kernel: names may change until
;; #1229 is finished.
(define-library (patina proof core)
  (import (scheme base) (scheme cxr) (patina proof kernel))
  (export core->term core->level term->core level->core run-core)
  (include "core.scm"))
