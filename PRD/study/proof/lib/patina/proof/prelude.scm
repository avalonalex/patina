;;; The prelude, in the notation of the library itself.  Names and definitions
;;; are those of Lean's own prelude, except where a comment says otherwise.

(notation! '= 'Eq)  (notation! '+ 'Nat.add) (notation! '* 'Nat.mul)
(notation! 'and 'And) (notation! 'or 'Or) (notation! 'not 'Not) (notation! 'iff 'Iff)
(notation! '∧ 'And) (notation! '∨ 'Or) (notation! '¬ 'Not) (notation! '↔ 'Iff)

;;; Logic

(inductive True Prop (True.intro True))
(inductive False Prop)
(inductive (And (a b : Prop)) Prop (And.intro (-> a b (And a b))))
(inductive (Or (a b : Prop)) Prop (Or.inl (-> a (Or a b))) (Or.inr (-> b (Or a b))))
(def (Not (a : Prop)) Prop (-> a False))
(def (Iff (a b : Prop)) Prop (And (-> a b) (-> b a)))         ; a structure in Lean
(inductive (Exists (implicit A : (Sort u)) (p : (-> A Prop))) Prop
  (Exists.intro (forall ((w : A)) (-> (p w) (Exists p)))))
(inductive (Eq (implicit A : (Sort u)) (a : A)) (-> A Prop)
  (Eq.refl (Eq a a)))

(def (False.elim (implicit C : (Sort u)) (h : False)) C (False.rec (fun (x) C) h))
(theorem (And.left (implicit a b : Prop) (h : (And a b))) a (match h ((intro ha hb) ha)))
(theorem (And.right (implicit a b : Prop) (h : (And a b))) b (match h ((intro ha hb) hb)))

;;; Equality: everything below comes from the one recursor, Eq.rec

(theorem (Eq.symm (implicit A : (Sort u)) (implicit a b : A) (h : (= a b))) (= b a)
  (Eq.rec (fun (x e) (= x a)) Eq.refl h))
(theorem (Eq.subst (implicit A : (Sort u)) (implicit p : (-> A Prop)) (implicit a b : A)
                   (h : (= a b)) (x : (p a)))
  (p b)
  (Eq.rec (fun (y e) (p y)) x h))
(theorem (Eq.trans (implicit A : (Sort u)) (implicit a b c : A) (h : (= a b)) (k : (= b c))) (= a c)
  (@ Eq.subst A (fun (x) (= a x)) b c k h))
(theorem (congrArg (implicit A : (Sort u)) (implicit B : (Sort v)) (implicit a b : A)
                   (f : (-> A B)) (h : (= a b)))
  (= (f a) (f b))
  (@ Eq.subst A (fun (x) (= (f a) (f x))) a b h Eq.refl))
(theorem (congrFun (implicit A : (Sort u)) (implicit B : (Sort v)) (implicit f g : (-> A B))
                   (h : (= f g)) (a : A))
  (= (f a) (g a))
  (@ Eq.subst (-> A B) (fun (k) (= (f a) (k a))) f g h Eq.refl))
(def (Eq.mp (implicit a b : (Sort u)) (h : (= a b)) (x : a)) b
  (Eq.rec (fun (y e) y) x h))
(def (Eq.mpr (implicit a b : (Sort u)) (h : (= a b)) (x : b)) a
  (Eq.rec (fun (y e) y) x (Eq.symm h)))

;;; Data

(inductive Nat Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
(def (Nat.add (n m : Nat)) Nat
  (match m (zero n) ((succ k) (Nat.succ (Nat.add n k)))))
(def (Nat.mul (n m : Nat)) Nat
  (match m (zero 0) ((succ k) (Nat.add (Nat.mul n k) n))))
(inductive (List (A : (Type u))) (Type u)
  (List.nil (List A))
  (List.cons (-> A (List A) (List A))))
(def (List.append (implicit A : (Type u)) (xs ys : (List A))) (List A)
  (match xs (nil ys) ((cons h t) (List.cons h (List.append t ys)))))

;;; Quotients: four constants the kernel knows, and one axiom.  Then `sorry`,
;;; which proves anything and is reported by (print axioms ...).

(add-quotient! env)
(axiom (Quot.sound (implicit A : (Sort u)) (implicit r : (-> A A Prop)) (implicit a b : A)
                   (h : (r a b)))
  (= (Quot.mk r a) (Quot.mk r b)))
(axiom (sorry (implicit A : (Sort u))) A)
