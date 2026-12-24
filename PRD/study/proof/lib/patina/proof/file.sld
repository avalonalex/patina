;; Write all declarations of an environment to a file, and check such a file
;; again.  A theorem in memory is as safe as the program around it is honest;
;; a theorem in a file has to convince the kernel a second time.
(define-library (patina proof file)
  (import (scheme base) (scheme cxr) (scheme read) (scheme write) (patina proof kernel))
  (export write-declarations check-declarations add-datum! term->datum)
  (include "file.scm"))
