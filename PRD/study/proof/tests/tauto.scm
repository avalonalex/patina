;;; A tactic is a Scheme procedure.  This one proves statements of plain logic
;;; by trying everything that could help, down to a given depth.
(import (scheme base) (scheme write) (patina proof) (patina proof tactic))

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

(theorem and_or_distrib
  (forall ((p q r : Prop)) (-> (and p (or q r)) (or (and p q) (and p r))))
  (by (tauto 9)))
(theorem not_not_em (forall ((p : Prop)) (not (not (or p (not p)))))
  (by (tauto 9)))
(theorem curry (forall ((p q r : Prop)) (iff (-> (and p q) r) (-> p q r)))
  (by (tauto 9)))
;; The first hypothesis that fits is the wrong one here.
(theorem not_or
  (forall ((p q : Prop)) (iff (not (or p q)) (and (not p) (not q))))
  (by (tauto 9)))
(print not_not_em)
(print axioms curry)

;; Peirce's law needs classical logic, so no search can find it.
(guard (e (#t (display (error-object-message e)) (newline)))
  (theorem peirce (forall ((p q : Prop)) (-> (-> (-> p q) p) p)) (by (tauto 6))))
