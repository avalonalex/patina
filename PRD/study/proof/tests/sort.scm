;;; Insertion sort: written, specified, proved, and then run as Scheme.
(import (scheme base) (scheme write) (patina proof) (patina proof extract))

;;;; The program

(inductive Bool Type (Bool.false Bool) (Bool.true Bool))
(def (Nat.ble (n m : Nat)) Bool
  (match n
    (zero Bool.true)
    ((succ k) (match m (zero Bool.false) ((succ j) (Nat.ble k j))))))
(def (insert (x : Nat) (xs : (List Nat))) (List Nat)
  (match xs
    (nil (List.cons x List.nil))
    ((cons h t)
     (match (Nat.ble x h)
       (true (List.cons x (List.cons h t)))
       (false (List.cons h (insert x t)))))))
(def (sort (xs : (List Nat))) (List Nat)
  (match xs (nil List.nil) ((cons h t) (insert h (sort t)))))

;;;; What it should do: the result is in order, and every number occurs in it
;;;; as often as in the argument

(def (Below (x : Nat) (xs : (List Nat))) Prop
  (match xs (nil True) ((cons h t) (= (Nat.ble x h) Bool.true))))
(def (Sorted (xs : (List Nat))) Prop
  (match xs (nil True) ((cons h t) (and (Below h t) (Sorted t)))))
(def (Nat.beq (n m : Nat)) Bool
  (match n
    (zero (match m (zero Bool.true) ((succ j) Bool.false)))
    ((succ k) (match m (zero Bool.false) ((succ j) (Nat.beq k j))))))
(def (oneIf (b : Bool)) Nat (match b (true 1) (false 0)))
(def (count (x : Nat) (xs : (List Nat))) Nat
  (match xs (nil 0) ((cons h t) (+ (count x t) (oneIf (Nat.beq x h))))))

;;;; What the proof needs to know about numbers, truth values and order

(theorem (Nat.zero_add (n : Nat)) (= (+ 0 n) n)
  (by (induction n (zero (rfl)) ((succ k ih) (rw Nat.add ih)))))
(theorem (Nat.succ_add (n m : Nat)) (= (+ (Nat.succ n) m) (Nat.succ (+ n m)))
  (by (induction m (zero (rfl)) ((succ k ih) (rw Nat.add ih Nat.add)))))
(theorem (Nat.add_comm (n m : Nat)) (= (+ n m) (+ m n))
  (by (induction m
        (zero (rw Nat.zero_add Nat.add))
        ((succ k ih) (rw Nat.add ih Nat.succ_add)))))
(theorem (Nat.add_assoc (n m k : Nat)) (= (+ (+ n m) k) (+ n (+ m k)))
  (by (induction k (zero (rfl)) ((succ j ih) (rw Nat.add ih Nat.add Nat.add)))))
(theorem (Nat.add_right_comm (n m k : Nat)) (= (+ (+ n m) k) (+ (+ n k) m))
  (by (rw Nat.add_assoc (Nat.add_comm m k) (<- Nat.add_assoc))))

(theorem (Bool.dichotomy (b : Bool)) (or (= b Bool.true) (= b Bool.false))
  (by (cases b (false (right) (rfl)) (true (left) (rfl)))))
(def (IsTrue (b : Bool)) Prop (match b (true True) (false False)))
(theorem (Bool.true_ne_false (h : (= Bool.true Bool.false))) False
  (Eq.mp (congrArg IsTrue h) True.intro))

(theorem Nat.ble_total
  (forall ((n m : Nat)) (-> (= (Nat.ble n m) Bool.false) (= (Nat.ble m n) Bool.true)))
  (by (intro n)
      (induction n
        (zero (intro m h) (exfalso) (exact (Bool.true_ne_false h)))
        ((succ k ih)
          (intro m)
          (cases m
            (zero (intro h) (rfl))
            ((succ j) (intro h) (exact (ih j h))))))))

;;;; The two ways insert can go

(theorem (insert_here (x h : Nat) (t : (List Nat)) (e : (= (Nat.ble x h) Bool.true)))
  (= (insert x (List.cons h t)) (List.cons x (List.cons h t)))
  (by (rw insert e)))
(theorem (insert_later (x h : Nat) (t : (List Nat)) (e : (= (Nat.ble x h) Bool.false)))
  (= (insert x (List.cons h t)) (List.cons h (insert x t)))
  (by (rw insert e)))

;;;; The result is in order

(theorem (below_insert (h x : Nat) (t : (List Nat))
                       (hx : (= (Nat.ble h x) Bool.true)) (ht : (Below h t)))
  (Below h (insert x t))
  (by (cases t
        (nil (exact hx))
        ((cons h2 t2)
          (cases (Bool.dichotomy (Nat.ble x h2))
            ((inl e) (rw (insert_here x h2 t2 e)) (exact hx))
            ((inr e) (rw (insert_later x h2 t2 e)) (exact ht)))))))
(theorem sorted_insert
  (forall ((x : Nat) (xs : (List Nat))) (-> (Sorted xs) (Sorted (insert x xs))))
  (by (intro x xs)
      (induction xs
        (nil (intro h) (exact (And.intro True.intro True.intro)))
        ((cons h t ih)
          (intro s)
          (cases (Bool.dichotomy (Nat.ble x h))
            ((inl e) (rw (insert_here x h t e)) (exact (And.intro e s)))
            ((inr e)
              (rw (insert_later x h t e))
              (exact (And.intro (below_insert h x t (Nat.ble_total x h e) (And.left s))
                                (ih (And.right s))))))))))
(theorem (sorted_sort (xs : (List Nat))) (Sorted (sort xs))
  (by (induction xs
        (nil (exact True.intro))
        ((cons h t ih) (rw sort) (exact (sorted_insert h (sort t) ih))))))

;;;; Nothing is lost and nothing is added

(theorem (count_insert (y x : Nat) (xs : (List Nat)))
  (= (count y (insert x xs)) (+ (count y xs) (oneIf (Nat.beq y x))))
  (by (induction xs
        (nil (rfl))
        ((cons h t ih)
          (cases (Bool.dichotomy (Nat.ble x h))
            ((inl e) (rw (insert_here x h t e) count))
            ((inr e) (rw (insert_later x h t e) count ih count Nat.add_right_comm)))))))
(theorem (count_sort (y : Nat) (xs : (List Nat))) (= (count y (sort xs)) (count y xs))
  (by (induction xs
        (nil (rfl))
        ((cons h t ih) (rw sort count_insert ih count)))))

(print axioms sorted_sort)
(print axioms count_sort)

;;;; Now run it

(define (say x) (write x) (newline))
(for-each say (extract-definitions (proof-environment) 'sort))
(define sort! (extract-procedure (proof-environment) 'sort))
(say (sort! '(31 4 1 59 26 5 35 8 97 9 3 2)))
