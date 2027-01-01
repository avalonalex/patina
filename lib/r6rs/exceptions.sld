(define-library (r6rs exceptions)
  (export with-exception-handler guard raise raise-continuable
          ;; PATINA DEVIATION: R6RS exports the literals of `guard` too
          else =>)
  (import (scheme base)))
