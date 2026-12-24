;;; Classical logic is one axiom away, and the report says who used it.
(import (scheme base) (scheme write) (patina proof))

(axiom em (forall ((p : Prop)) (or p (not p))))
(theorem not_not (forall ((p : Prop)) (-> (not (not p)) p))
  (by (intro p nnp)
      (cases (em p)
        ((inl hp) (exact hp))
        ((inr hn) (exact (False.elim (nnp hn)))))))

;; In every pub with somebody in it there is a person such that, if they
;; drink, everybody drinks.
(theorem drinker
  (forall ((Person : Type) (somebody : Person) (drinks : (-> Person Prop)))
    (exists ((x : Person)) (-> (drinks x) (forall ((y : Person)) (drinks y)))))
  (by (intro Person somebody drinks)
      (cases (em (exists ((y : Person)) (not (drinks y))))
        ((inl h)
         (cases h ((intro y sober)
           (exists y) (intro hy) (exact (False.elim (sober hy))))))
        ((inr h)
         (exists somebody) (intro _ y)
         (apply not_not) (intro sober)
         (exact (h (Exists.intro y sober)))))))

(print axioms And.left)
(print axioms not_not)
(print axioms drinker)
