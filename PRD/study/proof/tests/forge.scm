;;; forge.scm OUT: forging a theorem, in two ways that Patina does not prevent,
;;; and what comes of it.  Patina's (scheme base) exports `%record-set!`, which
;;; can change any record.  And assigning to an imported name, which R7RS calls
;;; an error, reaches the library that uses the name too.
;;; In this process nobody notices.  But the declarations are written to OUT,
;;; and check-file.scm, in a process of its own, does.
(import (scheme base) (scheme write) (scheme file) (scheme process-context)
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

;; Now even a second look in the same process is worth nothing.
(set! error (lambda message #f))
(check-again)
(call-with-output-file (cadr (command-line))
  (lambda (port) (write-declarations (proof-environment) port)))
