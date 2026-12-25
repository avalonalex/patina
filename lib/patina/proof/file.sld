;; Write all declarations of an environment to a file, and check such a file
;; again.  A theorem in memory is as safe as the program around it is honest;
;; a theorem in a file has to convince the kernel a second time.
;; docs/PROOF_LIBRARY.md explains it in chapter 9, and the format in chapter 18.
(define-library (patina proof file)
  (import (scheme base) (scheme cxr) (scheme read) (scheme write) (scheme file)
          (scheme process-context) (srfi 69) (patina proof kernel) (patina proof core))
  (export write-declarations check-declarations check-port check-file add-datum! term->datum
          set-parts-limit! report)
  (include "standard.scm" "file.scm"))
