;; Quotients say "related elements become equal". If the caller may supply the
;; equality, a relation that never holds between different things turns that
;; into a proof of false. So the kernel must check it is the real one.
(import (scheme base) (scheme write) (patina proof kernel) (patina proof core))
(define wrong 0)
(define (try label . decls)
  (let ((env (make-environment)))
    (for-each (lambda (d) (run-core env d)) decls)
    (display label) (display ": ")
    (guard (e ((error-object? e) (display "refused: ") (display (error-object-message e)) (newline)))
      (add-quotient! env)
      (set! wrong (+ wrong 1)) (display "*** ACCEPTED ***") (newline))))
(try "no equality at all")
(try "an axiom called eq" '(axiom Eq (u) (forall ((A (Sort u))) (-> A A Prop))))
(try "an empty eq" '(inductive Eq (u) 1 (forall ((A (Sort u))) (-> A A Prop))))
(try "an eq that relates everything"
     '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
        (Eq.refl (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b)))))
(try "an eq with a second constructor"
     '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
        (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a)))
        (eq.other (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b)))))
(try "a definition called eq"
     '(def Eq (u) (forall ((A (Sort u))) (-> A A Prop)) (fun ((A (Sort u)) (a A) (b A)) (forall ((p Prop)) (-> p p)))))
(display wrong) (display " accepted") (newline)
