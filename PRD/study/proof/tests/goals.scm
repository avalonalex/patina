;;; Watching a proof: the goals between the steps, and the term they build.
(import (scheme base) (patina proof))

(theorem (Nat.zero_add (n : Nat)) (= (+ 0 n) n)
  (by (induction n
        (zero (trace_state) (rfl))
        ((succ k ih)
          (trace_state)
          (rewrite Nat.add) (trace_state)
          (rewrite ih) (trace_state)
          (rfl)))))
(show-proof (forall ((p q : Prop)) (-> (and p q) (and q p)))
  (by (intro p q h) (cases h) (constructor) (assumption) (assumption)))
