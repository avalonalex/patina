;;; A tactic that lies.  It closes any goal by claiming that the proof of True
;;; proves it.  The library believes it; the kernel does not.
(import (scheme base) (scheme write)
        (patina proof) (patina proof tactic) (patina proof elab) (patina proof kernel))

(define-tactic (trust_me)
  (close-goal! (car (current-goals)) (mk-const 'True.intro '())))

(define-syntax try
  (syntax-rules ()
    ((_ command)
     (guard (e ((error-object? e) (display (error-object-message e)) (newline)))
       command
       (display "accepted") (newline)))))

(try (theorem fine True (by (trust_me))))
(try (theorem one_is_two (= 1 2) (by (trust_me))))
(try (theorem one_is_two (= 1 2) (by (rfl))))
(try (theorem anything (forall ((p : Prop)) p) (by (intro p) (assumption))))
(try (check one_is_two))
