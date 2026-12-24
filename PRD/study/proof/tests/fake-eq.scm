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
(try "an eq in Type"
     '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Type))
        (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a)))))
(try "an eq with two universe parameters"
     '(inductive Eq (u v) 2 (forall ((A (Sort u))) (-> A A Prop))
        (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u v) A a a)))))
(try "two axioms with the right names and types"
     '(axiom Eq (u) (forall ((A (Sort u))) (-> A A Prop)))
     '(axiom Eq.refl (u) (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
(define real
  '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
     (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a)))))
(try "the real one, but a name is taken" real '(axiom Quot.ind () Prop))
;; Nothing of the four may be there if one of them is not.
(let ((env (make-environment)))
  (run-core env real)
  (run-core env '(axiom Quot.ind () Prop))
  (guard (e (#t #f)) (add-quotient! env))
  (display "left behind: ")
  (write (map declaration-name (environment-declarations env))) (newline))
(display wrong) (display " accepted") (newline)
