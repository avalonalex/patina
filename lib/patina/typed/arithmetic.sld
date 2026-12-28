;; Can all of these be at least 0?  Questions about sums of whole numbers, for the conditions in the
;; types of `(patina typed)` (#1311).  It knows nothing of types, so it can be read by itself.
;;
;;   (define facts '((-1 (x . 2)) (1 (x . -2))))        ; 2x - 1 and 1 - 2x: so 2x is 1
;;   (define answer (solve facts 1000))                 =>  (no . proof)
;;   (absurd? (conclusion (cdr answer) facts))          =>  #t
;;
;; An experiment: until #1315 is finished, names here may change without notice.
;; PRD/typed/TYPED_DESIGN.md explains the method in chapter 10.
(define-library (patina typed arithmetic)
  (import (scheme base))
  (export fixed just constant-of terms-of combine multiply factor     ; sums
          mentions-one? unknowns-in true-in?
          solve example                                                     ; questions
          conclusion absurd? steps-taken)                                   ; why, and how much work
  (include "lists.scm" "arithmetic.scm"))
