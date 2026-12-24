;;; Two functions that agree everywhere are equal.  Lean proves this in the same
;;; way: "agreeing everywhere" is a relation, so divide by it.
(import (scheme base) (patina proof))

(def (Agree (implicit A : (Sort u)) (implicit B : (Sort v)) (f g : (-> A B))) Prop
  (forall ((x : A)) (= (f x) (g x))))
(def (runClass (implicit A : (Sort u)) (implicit B : (Sort v))
               (q : (Quot (@ Agree A B))) (x : A))
  B
  (Quot.lift (fun ((f : (-> A B))) (f x)) (fun (f g h) (h x)) q))
(theorem (funext (implicit A : (Sort u)) (implicit B : (Sort v)) (implicit f g : (-> A B))
                 (h : (forall ((x : A)) (= (f x) (g x)))))
  (= f g)
  (congrArg (@ runClass A B) (Quot.sound h)))
(print axioms funext)

(theorem (add_flipped (h : (forall ((n m : Nat)) (= (+ n m) (+ m n)))))
  (= (fun ((n m : Nat)) (+ n m)) (fun (n m) (+ m n)))
  (funext (fun (n) (funext (fun (m) (h n m))))))
