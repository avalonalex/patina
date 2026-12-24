;; From checked definitions to ordinary Scheme procedures.  Types and proofs
;; are dropped: their work was done when the kernel accepted the definition.
;; Nothing checks this translation, so running its output trusts it.
(define-library (patina proof extract)
  (import (scheme base) (scheme cxr) (scheme eval) (srfi 69) (patina proof kernel))
  (export extract-definitions extract-procedure represent!)
  (include "extract.scm"))
