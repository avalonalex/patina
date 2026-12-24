;;; The ladder: some forty theorems, from "p implies p" to excluded middle, in
;;; groups that each need a little more of the kernel than the one before.
;;; Where Lean's library has the theorem, the name is Lean's.  The same ladder
;;; in Lean is ladder.lean.
(import (scheme base) (patina proof))

;;;; A. Functions only

(theorem (id_imp (p : Prop)) (-> p p) (fun (h) h))
(theorem (const_imp (p q : Prop)) (-> p q p) (fun (hp _) hp))
(theorem (comp_imp (p q r : Prop)) (-> (-> p q) (-> q r) p r)
  (fun (f g hp) (g (f hp))))
(theorem (s_imp (p q r : Prop)) (-> (-> p q r) (-> p q) p r)
  (fun (f g hp) (f hp (g hp))))

;;;; B. And, or, not

(theorem (And.symm (p q : Prop)) (-> (and p q) (and q p))
  (fun (h) (And.intro (And.right h) (And.left h))))
(theorem (Or.symm (p q : Prop)) (-> (or p q) (or q p))
  (fun (h) (match h ((inl hp) (Or.inr hp)) ((inr hq) (Or.inl hq)))))
(theorem (ex_falso (p : Prop)) (-> False p) (fun (h) (False.elim h)))
(theorem (mt (p q : Prop)) (-> (-> p q) (not q) (not p))
  (fun (f nq hp) (nq (f hp))))
(theorem (not_not_em (p : Prop)) (not (not (or p (not p))))
  (fun (h) (h (Or.inr (fun (hp) (h (Or.inl hp)))))))
(theorem (not_or (p q : Prop)) (iff (not (or p q)) (and (not p) (not q)))
  (And.intro
    (fun (h) (And.intro (fun (hp) (h (Or.inl hp))) (fun (hq) (h (Or.inr hq)))))
    (fun (h k) (match k ((inl hp) (And.left h hp)) ((inr hq) (And.right h hq))))))
(theorem (iff_not_self (p : Prop)) (not (iff p (not p)))
  (fun (h)
    (have (np : (not p)) (fun (hp) (And.left h hp hp))
      (np (And.right h np)))))

;;;; C. Computation and equality

(theorem two_add_two (= (+ 2 2) 4) Eq.refl)
(theorem (Nat.add_zero (n : Nat)) (= (+ n 0) n) Eq.refl)
;; Eq.symm, Eq.trans and congrArg belong here: see the prelude.
(theorem (proof_irrel (p : Prop) (h k : p)) (= h k) Eq.refl)
;; Moving a along a proof that its type equals itself does nothing, even when
;; that proof is only a variable (Lean's rule K).
(theorem (cast_eq (A : (Sort u)) (h : (= A A)) (a : A)) (= (Eq.mp h a) a) Eq.refl)

;;;; D. Induction on numbers

(theorem (Nat.zero_add (n : Nat)) (= (+ 0 n) n)
  (by (induction n
        (zero (rfl))
        ((succ k ih) (exact (congrArg Nat.succ ih))))))
(theorem (Nat.succ_add (n m : Nat)) (= (+ (Nat.succ n) m) (Nat.succ (+ n m)))
  (by (induction m
        (zero (rfl))
        ((succ k ih) (exact (congrArg Nat.succ ih))))))
(theorem (Nat.add_comm (n m : Nat)) (= (+ n m) (+ m n))
  (by (induction m
        (zero (rw Nat.zero_add Nat.add_zero))
        ((succ k ih) (rw Nat.add ih Nat.succ_add)))))
(theorem (Nat.add_assoc (n m k : Nat)) (= (+ (+ n m) k) (+ n (+ m k)))
  (by (induction k
        (zero (rfl))
        ((succ k ih) (exact (congrArg Nat.succ ih))))))
(theorem (Nat.add_right_comm (n m k : Nat)) (= (+ (+ n m) k) (+ (+ n k) m))
  (by (rw Nat.add_assoc (Nat.add_comm m k) (<- Nat.add_assoc))))
(theorem (Nat.zero_mul (n : Nat)) (= (* 0 n) 0)
  (by (induction n
        (zero (rfl))
        ((succ k ih) (exact ih)))))
(theorem (Nat.succ_mul (n m : Nat)) (= (* (Nat.succ n) m) (+ (* n m) m))
  (by (induction m
        (zero (rfl))
        ((succ k ih)
          (rw Nat.mul ih Nat.mul Nat.add Nat.add Nat.add_right_comm)))))
(theorem (Nat.mul_comm (n m : Nat)) (= (* n m) (* m n))
  (by (induction m
        (zero (rw Nat.zero_mul Nat.mul))
        ((succ k ih) (rw Nat.mul ih Nat.succ_mul)))))
(theorem (Nat.mul_add (k m n : Nat)) (= (* k (+ m n)) (+ (* k m) (* k n)))
  (by (induction n
        (zero (rfl))
        ((succ n ih) (rw Nat.add Nat.mul ih Nat.mul Nat.add_assoc)))))
(theorem (Nat.add_mul (m n k : Nat)) (= (* (+ m n) k) (+ (* m k) (* n k)))
  (by (rw Nat.mul_comm Nat.mul_add (Nat.mul_comm k m) (Nat.mul_comm k n))))
(def (sumTo (n : Nat)) Nat
  (match n (zero 0) ((succ k) (+ (sumTo k) (Nat.succ k)))))
(theorem (gauss (n : Nat)) (= (* 2 (sumTo n)) (* n (Nat.succ n)))
  (by (induction n
        (zero (rfl))
        ((succ k ih) (rw sumTo Nat.mul_add ih (<- Nat.add_mul) Nat.mul_comm)))))
(def (isZero (n : Nat)) Prop (match n (zero True) ((succ k) False)))
(theorem Nat.zero_ne_one (not (= 0 1))
  (fun (h) (Eq.mp (congrArg isZero h) True.intro)))
(def (Nat.pred (n : Nat)) Nat (match n (zero 0) ((succ k) k)))
(theorem (Nat.succ.inj (n m : Nat) (h : (= (Nat.succ n) (Nat.succ m)))) (= n m)
  (congrArg Nat.pred h))

;;;; E. Induction on lists

(theorem (List.append_nil (implicit A : Type) (as : (List A)))
  (= (List.append as List.nil) as)
  (by (induction as
        (nil (rfl))
        ((cons a as ih) (exact (congrArg (List.cons a) ih))))))
(theorem (List.append_assoc (implicit A : Type) (as bs cs : (List A)))
  (= (List.append (List.append as bs) cs) (List.append as (List.append bs cs)))
  (by (induction as
        (nil (rfl))
        ((cons a as ih) (exact (congrArg (List.cons a) ih))))))
(def (List.length (implicit A : Type) (as : (List A))) Nat
  (match as (nil 0) ((cons a as) (Nat.succ (List.length as)))))
(theorem (List.length_append (implicit A : Type) (as bs : (List A)))
  (= (List.length (List.append as bs)) (+ (List.length as) (List.length bs)))
  (by (induction as
        (nil (exact (Eq.symm (Nat.zero_add _))))
        ((cons a as ih) (rw List.append List.length ih List.length Nat.succ_add)))))
(def (List.reverse (implicit A : Type) (as : (List A))) (List A)
  (match as
    (nil List.nil)
    ((cons a as) (List.append (List.reverse as) (List.cons a List.nil)))))
(theorem (List.reverse_append (implicit A : Type) (as bs : (List A)))
  (= (List.reverse (List.append as bs)) (List.append (List.reverse bs) (List.reverse as)))
  (by (induction as
        (nil (exact (Eq.symm (List.append_nil _))))
        ((cons a as ih) (rw List.append List.reverse ih List.reverse List.append_assoc)))))
(theorem (List.reverse_reverse (implicit A : Type) (as : (List A)))
  (= (List.reverse (List.reverse as)) as)
  (by (induction as
        (nil (rfl))
        ((cons a as ih) (rw List.reverse List.reverse_append ih)))))
(def (List.map (implicit A B : Type) (f : (-> A B)) (as : (List A))) (List B)
  (match as (nil List.nil) ((cons a as) (List.cons (f a) (List.map f as)))))
(theorem (List.map_map (implicit A B C : Type) (g : (-> B C)) (f : (-> A B)) (as : (List A)))
  (= (List.map g (List.map f as)) (List.map (fun (x) (g (f x))) as))
  (by (induction as
        (nil (rfl))
        ((cons a as ih) (exact (congrArg (List.cons (g (f a))) ih))))))

;;;; F. There exists

(theorem three_works (exists ((n : Nat)) (= (+ n 2) 5))
  (Exists.intro 3 Eq.refl))
(def (Even (n : Nat)) Prop (exists ((k : Nat)) (= n (* 2 k))))
(theorem (Even.add (m n : Nat)) (-> (Even m) (Even n) (Even (+ m n)))
  (fun (hm hn)
    (match hm ((intro a ha)
      (match hn ((intro b hb)
        (Exists.intro (+ a b) (by (rw ha hb Nat.mul_add)))))))))

;;;; G. The diagonal

;; No list of the predicates on A, indexed by A itself, has them all.
(theorem (cantor (A : Type) (f : (-> A A Prop)))
  (not (forall ((p : (-> A Prop))) (exists ((a : A)) (= (f a) p))))
  (fun (onto)
    (match (onto (fun (x) (not (f x x)))) ((intro a h)
      (have (key : (= (f a a) (not (f a a)))) (congrFun h a)
        (have (no : (not (f a a))) (fun (y) (Eq.mp key y y))
          (no (Eq.mpr key no))))))))
;; What 11, 32 and the Y combinator have in common.
(theorem (lawvere (A B : Type) (f : (-> A A B))
                  (onto : (forall ((s : (-> A B))) (exists ((a : A)) (= (f a) s))))
                  (g : (-> B B)))
  (exists ((x : B)) (= (g x) x))
  (match (onto (fun (x) (g (f x x))))
    ((intro a h) (Exists.intro (f a a) (Eq.symm (congrFun h a))))))

;;;; H. Quotients, and Lean's other two axioms

(def (Agree (implicit A : (Sort u)) (implicit B : (Sort v)) (f g : (-> A B))) Prop
  (forall ((x : A)) (= (f x) (g x))))
(def (callClass (implicit A : (Sort u)) (implicit B : (Sort v))
                (q : (Quot (@ Agree A B))) (x : A))
  B
  (Quot.lift (fun ((f : (-> A B))) (f x)) (fun (f g h) (h x)) q))
(theorem (funext (implicit A : (Sort u)) (implicit B : (Sort v)) (implicit f g : (-> A B))
                 (h : (forall ((x : A)) (= (f x) (g x)))))
  (= f g)
  (congrArg (@ callClass A B) (Quot.sound h)))

(axiom (propext (implicit a b : Prop) (h : (iff a b))) (= a b))
(inductive (Nonempty (A : (Sort u))) Prop
  (Nonempty.intro (-> A (Nonempty A))))
(axiom (Classical.choice (implicit A : (Sort u)) (h : (Nonempty A))) A)

(inductive (Subtype (implicit A : (Sort u)) (p : (-> A Prop))) (Sort (max 1 u))
  (Subtype.mk (forall ((val : A)) (-> (p val) (Subtype p)))))
(def (Subtype.val (implicit A : (Sort u)) (implicit p : (-> A Prop)) (s : (Subtype p))) A
  (match s ((mk val _) val)))
(theorem (Subtype.property (implicit A : (Sort u)) (implicit p : (-> A Prop)) (s : (Subtype p)))
  (p (Subtype.val s))
  (match s ((mk _ property) property)))
;; Something with the property p, given only that there is one.
(def (Classical.description (implicit A : (Sort u)) (implicit p : (-> A Prop)) (h : (Exists p)))
  (Subtype p)
  (Classical.choice (match h ((intro w hw) (Nonempty.intro (Subtype.mk w hw))))))
(def (Classical.choose (implicit A : (Sort u)) (implicit p : (-> A Prop)) (h : (Exists p))) A
  (Subtype.val (Classical.description h)))
(theorem (Classical.choose_spec (implicit A : (Sort u)) (implicit p : (-> A Prop)) (h : (Exists p)))
  (p (Classical.choose h))
  (Subtype.property (Classical.description h)))
;; Excluded middle from choice (Diaconescu).  U and V each say "x is this, or
;; p".  Choice picks a member of each.  If p holds, U and V are the same
;; predicate, so the picks are the same.  If neither pick was made because of p,
;; one is True and the other False, so they differ, so p cannot hold.
(def (em.U (p x : Prop)) Prop (or (= x True) p))
(def (em.V (p x : Prop)) Prop (or (= x False) p))
(theorem (em.same (p : Prop) (hp : p)) (= (em.U p) (em.V p))
  (funext (fun (x) (propext (And.intro (fun (_) (Or.inr hp)) (fun (_) (Or.inr hp)))))))
(theorem (Classical.choose_congr (implicit A : (Sort u)) (implicit p q : (-> A Prop))
                                 (h : (= p q)) (hp : (Exists p)) (hq : (Exists q)))
  (= (Classical.choose hp) (Classical.choose hq))
  (Eq.rec (fun (q e) (forall ((hq : (Exists q))) (= (Classical.choose hp) (Classical.choose hq))))
          (fun (hq) Eq.refl) h hq))
(theorem True_ne_False (not (= True False)) (fun (h) (Eq.mp h True.intro)))
(theorem (Classical.em (p : Prop)) (or p (not p))
  (have (exU : (Exists (em.U p))) (Exists.intro True (Or.inl Eq.refl))
    (have (exV : (Exists (em.V p))) (Exists.intro False (Or.inl Eq.refl))
      (match (Classical.choose_spec exU)
        ((inr hp) (Or.inl hp))
        ((inl u)
          (match (Classical.choose_spec exV)
            ((inr hp) (Or.inl hp))
            ((inl v)
              (Or.inr (fun (hp)
                (True_ne_False
                  (Eq.trans (Eq.symm u)
                    (Eq.trans (Classical.choose_congr (em.same p hp) exU exV) v))))))))))))
(theorem (not_and (p q : Prop)) (-> (not (and p q)) (or (not p) (not q)))
  (fun (h)
    (match (Classical.em p)
      ((inl hp) (Or.inr (fun (hq) (h (And.intro hp hq)))))
      ((inr np) (Or.inl np)))))
(theorem (not_not (p : Prop)) (-> (not (not p)) p)
  (fun (h) (match (Classical.em p) ((inl hp) hp) ((inr np) (False.elim (h np))))))
;; In every pub with somebody in it there is a person such that, if they
;; drink, everybody drinks.
(theorem (drinker (Person : Type) (somebody : Person) (drinks : (-> Person Prop)))
  (exists ((x : Person)) (-> (drinks x) (forall ((y : Person)) (drinks y))))
  (by (cases (Classical.em (exists ((y : Person)) (not (drinks y))))
        ((inl h)
         (cases h ((intro y sober)
           (exists y) (intro hy) (exact (False.elim (sober hy))))))
        ((inr h)
         (exists somebody) (intro _ y)
         (apply not_not) (intro sober)
         (exact (h (Exists.intro y sober)))))))

(print axioms gauss)
(print axioms List.reverse_reverse)
(print axioms cantor)
(print axioms funext)
(print axioms Classical.choose_spec)
(print axioms Classical.em)
(print axioms drinker)
