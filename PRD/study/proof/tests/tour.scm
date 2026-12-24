;;; A tour: logic, arithmetic, lists and Cantor's theorem.  The names are those
;;; the same theorems have in Lean.
(import (scheme base) (scheme write) (patina proof))

;;;; Logic

;; A proof is a term: here a function, and a pair taken apart and put together.
(theorem (imp_trans (p q r : Prop)) (-> (-> p q) (-> q r) p r)
  (fun (f g h) (g (f h))))
(theorem (And.symm (p q : Prop) (h : (and p q))) (and q p)
  (And.intro (And.right h) (And.left h)))

;; The same, written backwards from the goal by tactics.
(theorem and_swap (forall ((p q : Prop)) (-> (and p q) (and q p)))
  (by (intro p q h)
      (cases h ((intro hp hq) (constructor) (exact hq) (exact hp)))))
(theorem or_swap (forall ((p q : Prop)) (-> (or p q) (or q p)))
  (by (intro p q h)
      (cases h
        ((inl hp) (right) (exact hp))
        ((inr hq) (left) (exact hq)))))
(theorem not_not_em (forall ((p : Prop)) (not (not (or p (not p)))))
  (by (intro p h) (apply h) (right) (intro hp) (apply h) (left) (exact hp)))
(theorem not_or (forall ((p q : Prop)) (iff (not (or p q)) (and (not p) (not q))))
  (by (intro p q) (constructor)
      (intro h) (constructor)
      (intro hp) (exact (h (Or.inl hp)))
      (intro hq) (exact (h (Or.inr hq)))
      (intro h k)
      (cases k
        ((inl hp) (exact (And.left h hp)))
        ((inr hq) (exact (And.right h hq))))))
(theorem and_assoc (forall ((p q r : Prop)) (-> (and (and p q) r) (and p (and q r))))
  (by (intro p q r h)
      (cases h ((intro hpq hr)
        (cases hpq ((intro hp hq)
          (constructor) (exact hp) (constructor) (exact hq) (exact hr)))))))

;;;; Arithmetic

(theorem two_and_two (= (+ 2 2) 4) (by (rfl)))
(theorem (Nat.zero_add (n : Nat)) (= (+ 0 n) n)
  (by (induction n
        (zero (rfl))
        ((succ k ih) (rw Nat.add ih)))))
(theorem (Nat.succ_add (n m : Nat)) (= (+ (Nat.succ n) m) (Nat.succ (+ n m)))
  (by (induction m
        (zero (rfl))
        ((succ k ih) (rw Nat.add ih Nat.add)))))
(theorem (Nat.add_comm (n m : Nat)) (= (+ n m) (+ m n))
  (by (induction m
        (zero (rw Nat.zero_add Nat.add))
        ((succ k ih) (rw Nat.add ih Nat.succ_add)))))
(theorem (Nat.add_assoc (n m k : Nat)) (= (+ (+ n m) k) (+ n (+ m k)))
  (by (induction k
        (zero (rfl))
        ((succ k ih) (rw Nat.add ih Nat.add Nat.add)))))
(theorem (Nat.add_right_comm (n m k : Nat)) (= (+ (+ n m) k) (+ (+ n k) m))
  (by (rw Nat.add_assoc (Nat.add_comm m k) (<- Nat.add_assoc))))
(theorem (Nat.zero_mul (n : Nat)) (= (* 0 n) 0)
  (by (induction n
        (zero (rfl))
        ((succ k ih) (rw Nat.mul ih)))))
(theorem (Nat.succ_mul (n m : Nat)) (= (* (Nat.succ n) m) (+ (* n m) m))
  (by (induction m
        (zero (rfl))
        ((succ k ih) (rw Nat.mul ih Nat.mul Nat.add Nat.add Nat.add_right_comm)))))
(theorem (Nat.mul_comm (n m : Nat)) (= (* n m) (* m n))
  (by (induction m
        (zero (rw Nat.zero_mul Nat.mul))
        ((succ k ih) (rw Nat.mul ih Nat.succ_mul)))))

;; Constructors are injective and different: a function that tells them apart.
(def (Nat.pred (n : Nat)) Nat (match n (zero 0) ((succ k) k)))
(theorem (Nat.succ.inj (n m : Nat) (h : (= (Nat.succ n) (Nat.succ m)))) (= n m)
  (congrArg Nat.pred h))
(def (Nat.isZero (n : Nat)) Prop (match n (zero True) ((succ k) False)))
(theorem (Nat.succ_ne_zero (n : Nat)) (not (= (Nat.succ n) 0))
  (fun (h) (Eq.mpr (congrArg Nat.isZero h) True.intro)))

(def (Even (n : Nat)) Prop (exists ((k : Nat)) (= n (+ k k))))
(theorem (Even.add (n m : Nat) (hn : (Even n)) (hm : (Even m))) (Even (+ n m))
  (by (cases hn ((intro a ha)
        (cases hm ((intro b hb)
          (exists (+ a b))
          (rw ha hb Nat.add_assoc Nat.add_assoc
              (<- (Nat.add_assoc a b b)) (Nat.add_comm (+ a b) b))))))))
(theorem square_root_of_49 (exists ((n : Nat)) (= (* n n) 49)) (by (exists 7) (rfl)))

;;;; Lists

(theorem (List.append_nil (implicit A : Type) (xs : (List A))) (= (List.append xs List.nil) xs)
  (by (induction xs
        (nil (rfl))
        ((cons h t ih) (rw List.append ih)))))
(theorem (List.append_assoc (implicit A : Type) (xs ys zs : (List A)))
  (= (List.append (List.append xs ys) zs) (List.append xs (List.append ys zs)))
  (by (induction xs
        (nil (rfl))
        ((cons h t ih) (rw List.append List.append ih List.append)))))
(def (List.length (implicit A : Type) (xs : (List A))) Nat
  (match xs (nil 0) ((cons h t) (Nat.succ (List.length t)))))
(theorem (List.length_append (implicit A : Type) (xs ys : (List A)))
  (= (List.length (List.append xs ys)) (+ (List.length xs) (List.length ys)))
  (by (induction xs
        (nil (rw List.append List.length Nat.zero_add))
        ((cons h t ih) (rw List.append List.length ih List.length Nat.succ_add)))))
(def (List.map (implicit A B : Type) (f : (-> A B)) (xs : (List A))) (List B)
  (match xs (nil List.nil) ((cons h t) (List.cons (f h) (List.map f t)))))
(theorem (List.map_map (implicit A B C : Type) (f : (-> A B)) (g : (-> B C)) (xs : (List A)))
  (= (List.map g (List.map f xs)) (List.map (fun (x) (g (f x))) xs))
  (by (induction xs
        (nil (rfl))
        ((cons h t ih) (rw List.map List.map ih List.map)))))
(def (List.reverse (implicit A : Type) (xs : (List A))) (List A)
  (match xs
    (nil List.nil)
    ((cons h t) (List.append (List.reverse t) (List.cons h List.nil)))))
(theorem (List.reverse_append (implicit A : Type) (xs ys : (List A)))
  (= (List.reverse (List.append xs ys)) (List.append (List.reverse ys) (List.reverse xs)))
  (by (induction xs
        (nil (rw List.append List.reverse List.append_nil))
        ((cons h t ih) (rw List.append List.reverse ih List.reverse List.append_assoc)))))
(theorem (List.reverse_reverse (implicit A : Type) (xs : (List A)))
  (= (List.reverse (List.reverse xs)) xs)
  (by (induction xs
        (nil (rfl))
        ((cons h t ih) (rw List.reverse List.reverse_append ih)))))

;;;; Cantor: no function from A reaches every subset of A

(theorem (cantor (A : Type) (f : (-> A A Prop)))
  (not (forall ((p : (-> A Prop))) (exists ((a : A)) (= (f a) p))))
  (by (intro onto)
      (cases (onto (fun (x) (not (f x x)))) ((intro a h)
        (have (key : (= (f a a) (not (f a a)))) (congrFun h a))
        (have (no : (not (f a a))) (fun (y) (Eq.mp key y y)))
        (exact (no (Eq.mpr key no)))))))

(print axioms cantor)
(print axioms List.reverse_reverse)
