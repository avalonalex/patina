;;; Forging a theorem.  Patina's (scheme base) exports `%record-set!`, which
;;; can change any record, so a program can edit what a checked theorem says.
;;; In memory nobody notices.  Written to a file and checked again, it falls.
(import (scheme base) (scheme write)
        (patina proof) (patina proof kernel) (patina proof elab) (patina proof file))

(define (check-again)
  (let ((out (open-output-string)))
    (write-declarations (proof-environment) out)
    (guard (e ((error-object? e)
               (display (error-object-message e)) (display " ")
               (display (car (error-object-irritants e))) (newline)))
      (let ((env (check-declarations (open-input-string (get-output-string out)))))
        (display (length (environment-declarations env)))
        (display " declarations checked again") (newline)))))

(theorem honest (= (+ 2 2) 4) (by (rfl)))
(theorem dishonest True (by (exact True.intro)))
(check-again)

;; The type of a declaration is its fourth field.
(define false (elaborate-type 'False '()))
(%record-set! (environment-ref (proof-environment) 'dishonest) 3 false)
(print dishonest)
(theorem anything (= 1 2) (False.elim dishonest))
(print axioms anything)
(check-again)
