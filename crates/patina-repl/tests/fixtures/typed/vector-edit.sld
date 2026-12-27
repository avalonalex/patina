;;; Arthur Gleckler's vector-edit, as it is, with one procedure that uses its macro.
(define-library (vector-edit)
  (import (scheme base))
  (export vector-edit vector-replace-one vector-without swapped)
  (include "../../../../../lib/gleckler/vector-edit.scm")
  (begin
    (define (swapped v i j)
      (vector-edit v (add i 'new) (drop j 2) (add (vector-length v) 'end)))))
