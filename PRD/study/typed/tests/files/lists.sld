;;; The list library of R6RS, as it is.  Macros define most of its procedures.
(define-library (lists)
  (import (scheme base) (scheme case-lambda))
  (export find for-all exists filter partition fold-left fold-right remp remove remv remq memp assp
          cons*)
  (include "../../../../../lib/r6rs/lists.body.scm"))
