;;; The words of (patina typed) and of (patina typed notation), without `typed` itself.
(define-library (patina typed words)
  (export : define-type believe define-lemma ann trust assert)
  (import (scheme base))
  (include "words.scm"))
