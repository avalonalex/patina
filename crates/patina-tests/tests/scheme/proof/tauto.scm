
;; A tactic written outside of the library, with nothing but what it exports: `tauto` proves
;; statements of plain logic by trying everything that could help, down to a given depth.
;; Chapter 11 of the course explains it.

(import (scheme base) (patina proof) (patina proof tactic) (srfi 64))

(test-begin "proof tauto")

;; Try `tactic` on each hypothesis, until the rest of the proof works too.
(define-tactic (some_hypothesis tactic rest)
  (let ((hypotheses (map cdr (goal-context (car (current-goals))))))
    (run-tactic (cons 'first (map (lambda (h) `(begin (,tactic ,h) ,rest)) hypotheses)))))

(define-tactic (tauto n)
  (if (= n 0) (error "tauto: too deep"))
  (let ((rest `(all_goals (tauto ,(- n 1)))))
    (run-tactic
     `(first (assumption)
             (contradiction)
             (begin (intro h) (repeat (intro h)) ,rest)
             (some_hypothesis cases ,rest)
             (begin (constructor) ,rest)
             (begin (left) ,rest)
             (begin (right) ,rest)
             (some_hypothesis apply ,rest)))))

(define-syntax finds
  (syntax-rules ()
    ((_ depth (name statement) ...)
     (begin (test-equal (symbol->string 'name) 'name (theorem name statement (by (tauto depth)))) ...))))

;; Groups A and B of the ladder.
(finds 9
 (id_imp (forall ((p : Prop)) (-> p p)))
 (const_imp (forall ((p q : Prop)) (-> p q p)))
 (comp_imp (forall ((p q r : Prop)) (-> (-> p q) (-> q r) p r)))
 (s_imp (forall ((p q r : Prop)) (-> (-> p q r) (-> p q) p r)))
 (And.symm (forall ((p q : Prop)) (-> (and p q) (and q p))))
 (Or.symm (forall ((p q : Prop)) (-> (or p q) (or q p))))
 (ex_falso (forall ((p : Prop)) (-> False p)))
 (mt (forall ((p q : Prop)) (-> (-> p q) (not q) (not p))))
 (not_not_em (forall ((p : Prop)) (not (not (or p (not p))))))
 ;; The first hypothesis that fits is the wrong one here, so this needs the way back.
 (not_or (forall ((p q : Prop)) (iff (not (or p q)) (and (not p) (not q)))))
 (iff_not_self (forall ((p : Prop)) (not (iff p (not p))))))
(finds 9
 (and_or_distrib (forall ((p q r : Prop)) (-> (and p (or q r)) (or (and p q) (and p r)))))
 (curry (forall ((p q r : Prop)) (iff (-> (and p q) r) (-> p q r))))
 (contrapose_twice (forall ((p q : Prop)) (-> (-> p q) (not (not p)) (not (not q))))))

;; What is not provable is not found.  Peirce's law needs excluded middle.
(define-syntax not-found
  (syntax-rules ()
    ((_ name statement)
     (test-equal (symbol->string 'name) 'refused
       (guard (e ((error-object? e) 'refused)) (theorem name statement (by (tauto 5))) 'proved)))))
(not-found peirce (forall ((p q : Prop)) (-> (-> (-> p q) p) p)))
(not-found or_to_and (forall ((p q : Prop)) (-> (or p q) (and p q))))
(not-found anything (forall ((p : Prop)) p))
;; With it, it is.
(axiom em (forall ((p : Prop)) (or p (not p))))
(test-equal "peirce, with excluded middle" 'peirce
  (theorem peirce (forall ((p q : Prop)) (-> (-> (-> p q) p) p))
    (by (intro p q) (cases (em p) ((inl h) (tauto 3)) ((inr h) (tauto 5))))))

(test-end)
