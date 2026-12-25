;; The checker of `(patina proof)`: declarations it must accept and declarations it
;; must refuse, written out in full, with nothing left to guess.
;;
;; A kernel can go wrong in two ways.  It can refuse what is right, which somebody
;; notices sooner or later.  Or it can accept what is wrong, which nobody notices.
;; So every declaration in the second list was written to be accepted by a kernel
;; with one particular mistake in it, and says which.  The reason for each refusal
;; is compared as well: a crash inside the kernel is a refusal too, but not one
;; that anybody meant.  What gets through a kernel without one of its guards is in
;; paradox.scm.

(import (scheme base) (scheme cxr) (patina proof kernel) (patina proof core) (srfi 64))

(define (verdict env d)
  (guard (e ((error-object? e) (error-object-message e)))
    (run-core env d)
    'accepted))
(define (name-of d) (symbol->string (if (null? (cdr d)) (car d) (cadr d))))   ; (quotient) has none

(test-begin "proof check")

;; ---------------------------------------------------------------------------
;; To be accepted, in this order
;; ---------------------------------------------------------------------------

(define good '(
(def id (u) (forall ((A (Sort u))) (-> A A)) (fun ((A (Sort u)) (a A)) a))
(theorem imp-refl () (forall ((p Prop)) (-> p p)) (fun ((p Prop) (h p)) h))
(theorem imp-trans () (forall ((p Prop) (q Prop) (r Prop)) (-> (-> p q) (-> q r) p r))
  (fun ((p Prop) (q Prop) (r Prop) (f (-> p q)) (g (-> q r)) (x p)) (g (f x))))
;; Logic with nothing but functions and an impredicative Prop.
(def AND () (-> Prop Prop Prop)
  (fun ((p Prop) (q Prop)) (forall ((r Prop)) (-> (-> p q r) r))))
(theorem AND-swap () (forall ((p Prop) (q Prop)) (-> (AND p q) (AND q p)))
  (fun ((p Prop) (q Prop) (h (AND p q)) (r Prop) (k (-> q p r)))
    (h r (fun ((x p) (y q)) (k y x)))))
(inductive True () 0 Prop (True.intro True))
(inductive False () 0 Prop)
(def Not () (-> Prop Prop) (fun ((p Prop)) (-> p False)))
(inductive And () 2 (-> Prop Prop Prop)
  (And.intro (forall ((p Prop) (q Prop)) (-> p q (And p q)))))
(inductive Or () 2 (-> Prop Prop Prop)
  (Or.inl (forall ((p Prop) (q Prop)) (-> p (Or p q))))
  (Or.inr (forall ((p Prop) (q Prop)) (-> q (Or p q)))))
(theorem And.left () (forall ((p Prop) (q Prop)) (-> (And p q) p))
  (fun ((p Prop) (q Prop) (h (And p q)))
    ((@ And.rec 0) p q (fun ((x (And p q))) p) (fun ((a p) (b q)) a) h)))
(theorem And.right () (forall ((p Prop) (q Prop)) (-> (And p q) q))
  (fun ((p Prop) (q Prop) (h (And p q)))
    ((@ And.rec 0) p q (fun ((x (And p q))) q) (fun ((a p) (b q)) b) h)))
(theorem and-swap () (forall ((p Prop) (q Prop)) (-> (And p q) (And q p)))
  (fun ((p Prop) (q Prop) (h (And p q)))
    (And.intro q p (And.right p q h) (And.left p q h))))
(theorem or-swap () (forall ((p Prop) (q Prop)) (-> (Or p q) (Or q p)))
  (fun ((p Prop) (q Prop) (h (Or p q)))
    (Or.rec p q (fun ((x (Or p q))) (Or q p))
      (fun ((a p)) (Or.inr q p a)) (fun ((b q)) (Or.inl q p b)) h)))
(def False.elim (u) (forall ((C (Sort u))) (-> False C))
  (fun ((C (Sort u)) (h False)) ((@ False.rec u) (fun ((x False)) C) h)))
(theorem not-not-em () (forall ((p Prop)) (Not (Not (Or p (Not p)))))
  (fun ((p Prop) (h (Not (Or p (Not p)))))
    (h (Or.inr p (Not p) (fun ((x p)) (h (Or.inl p (Not p) x)))))))
(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
  (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
(theorem Eq.symm (u) (forall ((A (Sort u)) (a A) (b A)) (-> ((@ Eq u) A a b) ((@ Eq u) A b a)))
  (fun ((A (Sort u)) (a A) (b A) (h ((@ Eq u) A a b)))
    ((@ Eq.rec 0 u) A a (fun ((x A) (e ((@ Eq u) A a x))) ((@ Eq u) A x a))
      ((@ Eq.refl u) A a) b h)))
(theorem Eq.trans (u) (forall ((A (Sort u)) (a A) (b A) (c A))
    (-> ((@ Eq u) A a b) ((@ Eq u) A b c) ((@ Eq u) A a c)))
  (fun ((A (Sort u)) (a A) (b A) (c A) (h ((@ Eq u) A a b)) (k ((@ Eq u) A b c)))
    ((@ Eq.rec 0 u) A b (fun ((x A) (e ((@ Eq u) A b x))) ((@ Eq u) A a x)) h c k)))
(theorem congrArg (u v) (forall ((A (Sort u)) (B (Sort v)) (f (-> A B)) (a A) (b A))
    (-> ((@ Eq u) A a b) ((@ Eq v) B (f a) (f b))))
  (fun ((A (Sort u)) (B (Sort v)) (f (-> A B)) (a A) (b A) (h ((@ Eq u) A a b)))
    ((@ Eq.rec 0 u) A a (fun ((x A) (e ((@ Eq u) A a x))) ((@ Eq v) B (f a) (f x)))
      ((@ Eq.refl v) B (f a)) b h)))
(theorem congr-fun (u v) (forall ((A (Sort u)) (B (Sort v)) (f (-> A B)) (g (-> A B)))
    (-> ((@ Eq (imax u v)) (-> A B) f g) (forall ((a A)) ((@ Eq v) B (f a) (g a)))))
  (fun ((A (Sort u)) (B (Sort v)) (f (-> A B)) (g (-> A B))
        (h ((@ Eq (imax u v)) (-> A B) f g)) (a A))
    ((@ Eq.rec 0 (imax u v)) (-> A B) f
      (fun ((k (-> A B)) (e ((@ Eq (imax u v)) (-> A B) f k))) ((@ Eq v) B (f a) (k a)))
      ((@ Eq.refl v) B (f a)) g h)))
(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
(def Nat.add () (-> Nat Nat Nat)
  (fun ((n Nat) (m Nat))
    ((@ Nat.rec 1) (fun ((x Nat)) Nat) n (fun ((k Nat) (ih Nat)) (Nat.succ ih)) m)))
(def Nat.mul () (-> Nat Nat Nat)
  (fun ((n Nat) (m Nat))
    ((@ Nat.rec 1) (fun ((x Nat)) Nat) Nat.zero (fun ((k Nat) (ih Nat)) (Nat.add ih n)) m)))
(theorem two-plus-two () ((@ Eq 1) Nat (Nat.add (Nat.succ (Nat.succ Nat.zero)) (Nat.succ (Nat.succ Nat.zero)))
                                       (Nat.succ (Nat.succ (Nat.succ (Nat.succ Nat.zero)))))
  ((@ Eq.refl 1) Nat (Nat.succ (Nat.succ (Nat.succ (Nat.succ Nat.zero))))))
(theorem add-zero () (forall ((n Nat)) ((@ Eq 1) Nat (Nat.add n Nat.zero) n))
  (fun ((n Nat)) ((@ Eq.refl 1) Nat n)))
(theorem zero-add () (forall ((n Nat)) ((@ Eq 1) Nat (Nat.add Nat.zero n) n))
  (fun ((n Nat))
    ((@ Nat.rec 0) (fun ((n Nat)) ((@ Eq 1) Nat (Nat.add Nat.zero n) n))
      ((@ Eq.refl 1) Nat Nat.zero)
      (fun ((k Nat) (ih ((@ Eq 1) Nat (Nat.add Nat.zero k) k)))
        ((@ congrArg 1 1) Nat Nat Nat.succ (Nat.add Nat.zero k) k ih))
      n)))
(theorem succ-add () (forall ((n Nat) (m Nat)) ((@ Eq 1) Nat (Nat.add (Nat.succ n) m) (Nat.succ (Nat.add n m))))
  (fun ((n Nat) (m Nat))
    ((@ Nat.rec 0) (fun ((m Nat)) ((@ Eq 1) Nat (Nat.add (Nat.succ n) m) (Nat.succ (Nat.add n m))))
      ((@ Eq.refl 1) Nat (Nat.succ n))
      (fun ((k Nat) (ih ((@ Eq 1) Nat (Nat.add (Nat.succ n) k) (Nat.succ (Nat.add n k)))))
        ((@ congrArg 1 1) Nat Nat Nat.succ (Nat.add (Nat.succ n) k) (Nat.succ (Nat.add n k)) ih))
      m)))
(theorem add-comm () (forall ((n Nat) (m Nat)) ((@ Eq 1) Nat (Nat.add n m) (Nat.add m n)))
  (fun ((n Nat) (m Nat))
    ((@ Nat.rec 0) (fun ((m Nat)) ((@ Eq 1) Nat (Nat.add n m) (Nat.add m n)))
      ((@ Eq.symm 1) Nat (Nat.add Nat.zero n) n (zero-add n))
      (fun ((k Nat) (ih ((@ Eq 1) Nat (Nat.add n k) (Nat.add k n))))
        ((@ Eq.trans 1) Nat (Nat.succ (Nat.add n k)) (Nat.succ (Nat.add k n)) (Nat.add (Nat.succ k) n)
          ((@ congrArg 1 1) Nat Nat Nat.succ (Nat.add n k) (Nat.add k n) ih)
          ((@ Eq.symm 1) Nat (Nat.add (Nat.succ k) n) (Nat.succ (Nat.add k n)) (succ-add k n))))
      m)))
(theorem add-assoc () (forall ((a Nat) (b Nat) (c Nat))
    ((@ Eq 1) Nat (Nat.add (Nat.add a b) c) (Nat.add a (Nat.add b c))))
  (fun ((a Nat) (b Nat) (c Nat))
    ((@ Nat.rec 0) (fun ((c Nat)) ((@ Eq 1) Nat (Nat.add (Nat.add a b) c) (Nat.add a (Nat.add b c))))
      ((@ Eq.refl 1) Nat (Nat.add a b))
      (fun ((k Nat) (ih ((@ Eq 1) Nat (Nat.add (Nat.add a b) k) (Nat.add a (Nat.add b k)))))
        ((@ congrArg 1 1) Nat Nat Nat.succ (Nat.add (Nat.add a b) k) (Nat.add a (Nat.add b k)) ih))
      c)))
;; 0 is not 1: compute a proposition from a number.
(def is-zero () (-> Nat Prop)
  (fun ((n Nat)) ((@ Nat.rec 1) (fun ((x Nat)) Prop) True (fun ((k Nat) (ih Prop)) False) n)))
(theorem zero-ne-one () (Not ((@ Eq 1) Nat Nat.zero (Nat.succ Nat.zero)))
  (fun ((h ((@ Eq 1) Nat Nat.zero (Nat.succ Nat.zero))))
    ((@ Eq.rec 0 1) Nat Nat.zero (fun ((x Nat) (e ((@ Eq 1) Nat Nat.zero x))) (is-zero x))
      True.intro (Nat.succ Nat.zero) h)))
(def pred () (-> Nat Nat)
  (fun ((n Nat)) ((@ Nat.rec 1) (fun ((x Nat)) Nat) Nat.zero (fun ((k Nat) (ih Nat)) k) n)))
(theorem succ-inj () (forall ((a Nat) (b Nat)) (-> ((@ Eq 1) Nat (Nat.succ a) (Nat.succ b)) ((@ Eq 1) Nat a b)))
  (fun ((a Nat) (b Nat) (h ((@ Eq 1) Nat (Nat.succ a) (Nat.succ b))))
    ((@ congrArg 1 1) Nat Nat pred (Nat.succ a) (Nat.succ b) h)))
;; Cantor: no function from A to predicates on A reaches every predicate.
(inductive Exists (u) 2 (forall ((A (Sort u))) (-> (-> A Prop) Prop))
  (Exists.intro (forall ((A (Sort u)) (P (-> A Prop)) (w A)) (-> (P w) ((@ Exists u) A P)))))
(theorem cantor (u) (forall ((A (Sort u)) (f (-> A A Prop)))
    (Not (forall ((P (-> A Prop))) ((@ Exists u) A (fun ((a A)) ((@ Eq (max u 1)) (-> A Prop) (f a) P))))))
  (fun ((A (Sort u)) (f (-> A A Prop))
        (onto (forall ((P (-> A Prop))) ((@ Exists u) A (fun ((a A)) ((@ Eq (max u 1)) (-> A Prop) (f a) P))))))
    ((@ Exists.rec u) A (fun ((a A)) ((@ Eq (max u 1)) (-> A Prop) (f a) (fun ((x A)) (Not (f x x)))))
      (fun ((x ((@ Exists u) A (fun ((a A)) ((@ Eq (max u 1)) (-> A Prop) (f a) (fun ((x A)) (Not (f x x)))))))) False)
      (fun ((a A) (h ((@ Eq (max u 1)) (-> A Prop) (f a) (fun ((x A)) (Not (f x x))))))
        (let ((no (Not (f a a))
               (fun ((y (f a a)))
                 ((@ Eq.rec 0 (max u 1)) (-> A Prop) (f a)
                   (fun ((g (-> A Prop)) (e ((@ Eq (max u 1)) (-> A Prop) (f a) g))) (g a))
                   y (fun ((x A)) (Not (f x x))) h y))))
          (no ((@ Eq.rec 0 (max u 1)) (-> A Prop) (fun ((x A)) (Not (f x x)))
                (fun ((g (-> A Prop)) (e ((@ Eq (max u 1)) (-> A Prop) (fun ((x A)) (Not (f x x))) g))) (g a))
                no (f a) ((@ Eq.symm (max u 1)) (-> A Prop) (f a) (fun ((x A)) (Not (f x x))) h)))))
      (onto (fun ((x A)) (Not (f x x)))))))
(inductive List (u) 1 (-> (Type u) (Type u))
  (List.nil (forall ((A (Type u))) ((@ List u) A)))
  (List.cons (forall ((A (Type u))) (-> A ((@ List u) A) ((@ List u) A)))))
(def List.append (u) (forall ((A (Type u))) (-> ((@ List u) A) ((@ List u) A) ((@ List u) A)))
  (fun ((A (Type u)) (xs ((@ List u) A)) (ys ((@ List u) A)))
    ((@ List.rec (succ u) u) A (fun ((x ((@ List u) A))) ((@ List u) A)) ys
      (fun ((h A) (t ((@ List u) A)) (ih ((@ List u) A))) ((@ List.cons u) A h ih)) xs)))
(theorem append-assoc (u) (forall ((A (Type u)) (xs ((@ List u) A)) (ys ((@ List u) A)) (zs ((@ List u) A)))
    ((@ Eq (succ u)) ((@ List u) A) ((@ List.append u) A ((@ List.append u) A xs ys) zs)
                                    ((@ List.append u) A xs ((@ List.append u) A ys zs))))
  (fun ((A (Type u)) (xs ((@ List u) A)) (ys ((@ List u) A)) (zs ((@ List u) A)))
    ((@ List.rec 0 u) A
      (fun ((xs ((@ List u) A)))
        ((@ Eq (succ u)) ((@ List u) A) ((@ List.append u) A ((@ List.append u) A xs ys) zs)
                                        ((@ List.append u) A xs ((@ List.append u) A ys zs))))
      ((@ Eq.refl (succ u)) ((@ List u) A) ((@ List.append u) A ys zs))
      (fun ((h A) (t ((@ List u) A))
            (ih ((@ Eq (succ u)) ((@ List u) A) ((@ List.append u) A ((@ List.append u) A t ys) zs)
                                        ((@ List.append u) A t ((@ List.append u) A ys zs)))))
        ((@ congrArg (succ u) (succ u)) ((@ List u) A) ((@ List u) A) ((@ List.cons u) A h)
          ((@ List.append u) A ((@ List.append u) A t ys) zs) ((@ List.append u) A t ((@ List.append u) A ys zs)) ih))
      xs)))
;; An indexed family, and accessibility, whose recursive field is a function.
(inductive vec (u) 1 (-> (Type u) Nat (Type u))
  (vnil (forall ((A (Type u))) ((@ vec u) A Nat.zero)))
  (vcons (forall ((A (Type u)) (n Nat)) (-> A ((@ vec u) A n) ((@ vec u) A (Nat.succ n))))))
(inductive Acc (u) 2 (forall ((A (Sort u))) (-> (-> A A Prop) A Prop))
  (Acc.intro (forall ((A (Sort u)) (r (-> A A Prop)) (x A))
     (-> (forall ((y A)) (-> (r y x) ((@ Acc u) A r y))) ((@ Acc u) A r x)))))
(inductive Nonempty (u) 1 (-> (Sort u) Prop)
  (Nonempty.intro (forall ((A (Sort u))) (-> A ((@ Nonempty u) A)))))
(inductive HEq (u) 2 (forall ((A (Sort u))) (-> A (forall ((B (Sort u))) (-> B Prop))))
  (HEq.refl (forall ((A (Sort u)) (a A)) ((@ HEq u) A a A a))))
;; Proof irrelevance and eta are definitional.
(theorem proof-irrel () (forall ((p Prop) (h p) (k p)) ((@ Eq 0) p h k))
  (fun ((p Prop) (h p) (k p)) ((@ Eq.refl 0) p h)))
(theorem eta () (forall ((f (-> Nat Nat))) ((@ Eq 1) (-> Nat Nat) f (fun ((x Nat)) (f x))))
  (fun ((f (-> Nat Nat))) ((@ Eq.refl 1) (-> Nat Nat) f)))
(quotient)
(axiom Quot.sound (u) (forall ((A (Sort u)) (r (-> A A Prop)) (a A) (b A))
   (-> (r a b) ((@ Eq (max 1 u)) ((@ Quot u) A r) ((@ Quot.mk u) A r a) ((@ Quot.mk u) A r b)))))
(theorem lift-mk (u v) (forall ((A (Sort u)) (r (-> A A Prop)) (B (Sort v)) (f (-> A B))
      (h (forall ((a A) (b A)) (-> (r a b) ((@ Eq v) B (f a) (f b))))) (a A))
    ((@ Eq v) B ((@ Quot.lift u v) A r B f h ((@ Quot.mk u) A r a)) (f a)))
  (fun ((A (Sort u)) (r (-> A A Prop)) (B (Sort v)) (f (-> A B))
        (h (forall ((a A) (b A)) (-> (r a b) ((@ Eq v) B (f a) (f b))))) (a A))
    ((@ Eq.refl v) B (f a))))
;; Function extensionality follows from quotients.
(theorem funext (u v) (forall ((A (Sort u)) (B (Sort v)) (f (-> A B)) (g (-> A B)))
    (-> (forall ((x A)) ((@ Eq v) B (f x) (g x))) ((@ Eq (imax u v)) (-> A B) f g)))
  (fun ((A (Sort u)) (B (Sort v)) (f (-> A B)) (g (-> A B)) (h (forall ((x A)) ((@ Eq v) B (f x) (g x)))))
    ((@ congrArg (max 1 (imax u v)) (imax u v))
      ((@ Quot (imax u v)) (-> A B) (fun ((f (-> A B)) (g (-> A B))) (forall ((x A)) ((@ Eq v) B (f x) (g x)))))
      (-> A B)
      (fun ((q ((@ Quot (imax u v)) (-> A B) (fun ((f (-> A B)) (g (-> A B))) (forall ((x A)) ((@ Eq v) B (f x) (g x)))))) (x A))
        ((@ Quot.lift (imax u v) v) (-> A B)
          (fun ((f (-> A B)) (g (-> A B))) (forall ((x A)) ((@ Eq v) B (f x) (g x))))
          B (fun ((f (-> A B))) (f x))
          (fun ((f (-> A B)) (g (-> A B)) (h (forall ((x A)) ((@ Eq v) B (f x) (g x))))) (h x)) q))
      ((@ Quot.mk (imax u v)) (-> A B) (fun ((f (-> A B)) (g (-> A B))) (forall ((x A)) ((@ Eq v) B (f x) (g x)))) f)
      ((@ Quot.mk (imax u v)) (-> A B) (fun ((f (-> A B)) (g (-> A B))) (forall ((x A)) ((@ Eq v) B (f x) (g x)))) g)
      ((@ Quot.sound (imax u v)) (-> A B) (fun ((f (-> A B)) (g (-> A B))) (forall ((x A)) ((@ Eq v) B (f x) (g x)))) f g h))))
;;;; The corners of equality and of inductive types
(inductive bool () 0 Type (ff bool) (tt bool))
;; Universe laws.
(def lv1 (u v) (-> (Sort (max u v)) (Sort (max v u))) (fun ((A (Sort (max u v)))) A))
(def lv2 (u) (-> (Sort (imax u 0)) Prop) (fun ((A (Sort (imax u 0)))) A))
(def lv3 (u) (-> (Sort (imax u u)) (Sort u)) (fun ((A (Sort (imax u u)))) A))
(def lv4 (u v) (-> (Sort (imax u (succ v))) (Sort (max u (succ v)))) (fun ((A (Sort (imax u (succ v))))) A))
(def lv5 (u) Prop (forall ((A (Sort u))) (-> A True)))
(def lv6 (u v w) (-> (Sort (imax u (imax v w))) (Sort (imax (max u v) w))) (fun ((A (Sort (imax u (imax v w))))) A))
;; A cast along an equality of types; K makes it compute on any proof of A = A.
(def cast (u) (forall ((A (Sort u)) (B (Sort u))) (-> ((@ Eq (succ u)) (Sort u) A B) A B))
  (fun ((A (Sort u)) (B (Sort u)) (h ((@ Eq (succ u)) (Sort u) A B)) (a A))
    ((@ Eq.rec u (succ u)) (Sort u) A (fun ((X (Sort u)) (e ((@ Eq (succ u)) (Sort u) A X))) X) a B h)))
(theorem cast-id (u) (forall ((A (Sort u)) (h ((@ Eq (succ u)) (Sort u) A A)) (a A)) ((@ Eq u) A ((@ cast u) A A h a) a))
  (fun ((A (Sort u)) (h ((@ Eq (succ u)) (Sort u) A A)) (a A)) ((@ Eq.refl u) A a)))
(theorem cast-id-2 () (forall ((n Nat) (h ((@ Eq 2) Type ((@ id 2) Type Nat) Nat))) ((@ Eq 1) Nat ((@ cast 1) ((@ id 2) Type Nat) Nat h n) n))
  (fun ((n Nat) (h ((@ Eq 2) Type Nat Nat))) ((@ Eq.refl 1) Nat n)))
(theorem heq-k (u v) (forall ((A (Sort u)) (a A) (C (Sort v)) (c C) (h ((@ HEq u) A a A a)))
    ((@ Eq v) C ((@ HEq.rec v u) A a (fun ((B (Sort u)) (b B) (h ((@ HEq u) A a B b))) C) c A a h) c))
  (fun ((A (Sort u)) (a A) (C (Sort v)) (c C) (h ((@ HEq u) A a A a))) ((@ Eq.refl v) C c)))
;; Eta: on both sides, under a constructor, in a recursor's case.
(theorem eta-2 () (forall ((g (-> Nat Nat Nat))) ((@ Eq 1) (-> Nat Nat Nat) (fun ((x Nat) (y Nat)) (g x y)) (fun ((x Nat)) (g x))))
  (fun ((g (-> Nat Nat Nat))) ((@ Eq.refl 1) (-> Nat Nat Nat) g)))
(theorem eta-case () (forall ((s (-> Nat Nat Nat)) (n Nat))
    ((@ Eq 1) Nat ((@ Nat.rec 1) (fun ((x Nat)) Nat) Nat.zero s n) ((@ Nat.rec 1) (fun ((x Nat)) Nat) Nat.zero (fun ((k Nat) (i Nat)) (s k i)) n)))
  (fun ((s (-> Nat Nat Nat)) (n Nat)) ((@ Eq.refl 1) Nat ((@ Nat.rec 1) (fun ((x Nat)) Nat) Nat.zero s n))))
(theorem eta-def () ((@ Eq 1) (-> Nat Nat Nat) Nat.add (fun ((a Nat) (b Nat)) (Nat.add a b))) ((@ Eq.refl 1) (-> Nat Nat Nat) Nat.add))
(theorem partial () (forall ((n Nat)) ((@ Eq 1) (-> Nat Nat) (Nat.add n) (fun ((m Nat)) ((@ Nat.rec 1) (fun ((x Nat)) Nat) n (fun ((k Nat) (i Nat)) (Nat.succ i)) m))))
  (fun ((n Nat)) ((@ Eq.refl 1) (-> Nat Nat) (Nat.add n))))
;; Irrelevant proofs inside data and inside types.
(theorem irr-arg () (forall ((p Prop) (f (-> p Nat)) (h p) (k p)) ((@ Eq 1) Nat (f h) (f k)))
  (fun ((p Prop) (f (-> p Nat)) (h p) (k p)) ((@ Eq.refl 1) Nat (f h))))
(def irr-type () (forall ((p Prop) (F (-> p Type)) (h p) (k p)) (-> (F h) (F k)))
  (fun ((p Prop) (F (-> p Type)) (h p) (k p) (x (F h))) x))
(theorem irr-fun () (forall ((p Prop) (q Prop) (f (-> p q)) (g (-> p q))) ((@ Eq 0) (-> p q) f g))
  (fun ((p Prop) (q Prop) (f (-> p q)) (g (-> p q))) ((@ Eq.refl 0) (-> p q) f)))
(theorem irr-pair () (forall ((p Prop) (q Prop) (h (And p q))) ((@ Eq 0) (And p q) h (And.intro p q (And.left p q h) (And.right p q h))))
  (fun ((p Prop) (q Prop) (h (And p q))) ((@ Eq.refl 0) (And p q) h)))
;; A conjunction may be taken apart to make data, for its parts are proofs.
(def and-nat () (forall ((p Prop) (q Prop)) (-> (-> p q Nat) (And p q) Nat))
  (fun ((p Prop) (q Prop) (f (-> p q Nat)) (h (And p q))) ((@ And.rec 1) p q (fun ((x (And p q))) Nat) f h)))
(theorem and-nat-intro () (forall ((p Prop) (q Prop) (f (-> p q Nat)) (a p) (b q)) ((@ Eq 1) Nat (and-nat p q f (And.intro p q a b)) (f a b)))
  (fun ((p Prop) (q Prop) (f (-> p q Nat)) (a p) (b q)) ((@ Eq.refl 1) Nat (f a b))))
;; Types computed by recursion.
(def fun-type () (-> Nat Type) (fun ((n Nat)) ((@ Nat.rec 2) (fun ((x Nat)) Type) Nat (fun ((k Nat) (T Type)) (-> Nat T)) n)))
(def sum-of () (forall ((n Nat)) (-> Nat (fun-type n)))
  (fun ((n Nat)) ((@ Nat.rec 1) (fun ((n Nat)) (-> Nat (fun-type n))) (fun ((Acc Nat)) Acc)
     (fun ((k Nat) (ih (-> Nat (fun-type k))) (Acc Nat) (x Nat)) (ih (Nat.add Acc x))) n)))
(theorem sum-3 () ((@ Eq 1) Nat (sum-of 3 0 5 6 7) 18) ((@ Eq.refl 1) Nat 18))
;; Vectors: a recursor with an index.
(def vsum () (forall ((n Nat)) (-> ((@ vec 0) Nat n) Nat))
  (fun ((n Nat) (v ((@ vec 0) Nat n)))
    ((@ vec.rec 1 0) Nat (fun ((n Nat) (v ((@ vec 0) Nat n))) Nat) Nat.zero
       (fun ((n Nat) (x Nat) (v ((@ vec 0) Nat n)) (ih Nat)) (Nat.add x ih)) n v)))
(theorem vsum-2 () ((@ Eq 1) Nat (vsum 2 ((@ vcons 0) Nat 1 4 ((@ vcons 0) Nat 0 5 ((@ vnil 0) Nat)))) 9) ((@ Eq.refl 1) Nat 9))
(def vtail-type () (-> ((@ vec 0) Nat (Nat.add 1 1)) ((@ vec 0) Nat 2)) (fun ((v ((@ vec 0) Nat (Nat.add 1 1)))) v))
;; Recursion over a proof: n is reached from all smaller by single steps.
(def step () (-> Nat Nat Prop) (fun ((y Nat) (x Nat)) ((@ Eq 1) Nat x (Nat.succ y))))
(theorem step-acc () (forall ((n Nat)) ((@ Acc 1) Nat step n))
  (fun ((n Nat))
    ((@ Nat.rec 0) (fun ((n Nat)) ((@ Acc 1) Nat step n))
      ((@ Acc.intro 1) Nat step Nat.zero
         (fun ((y Nat) (h (step y Nat.zero)))
            ((@ False.elim 0) ((@ Acc 1) Nat step y)
               ((@ Eq.rec 0 1) Nat Nat.zero (fun ((x Nat) (e ((@ Eq 1) Nat Nat.zero x))) (is-zero x)) True.intro (Nat.succ y) h))))
      (fun ((k Nat) (ih ((@ Acc 1) Nat step k)))
        ((@ Acc.intro 1) Nat step (Nat.succ k)
           (fun ((y Nat) (h (step y (Nat.succ k))))
              ((@ Eq.rec 0 1) Nat k (fun ((x Nat) (e ((@ Eq 1) Nat k x))) ((@ Acc 1) Nat step x)) ih y (succ-inj k y h)))))
      n)))
;; Quotients: lift and induction.
(def parity () (-> Nat bool) (fun ((n Nat)) ((@ Nat.rec 1) (fun ((x Nat)) bool) ff (fun ((k Nat) (b bool)) ((@ bool.rec 1) (fun ((x bool)) bool) tt ff b)) n)))
(def same-parity () (-> Nat Nat Prop) (fun ((a Nat) (b Nat)) ((@ Eq 1) bool (parity a) (parity b))))
(def z2 () Type ((@ Quot 1) Nat same-parity))
(def z2-parity () (-> z2 bool) ((@ Quot.lift 1 1) Nat same-parity bool parity (fun ((a Nat) (b Nat) (h (same-parity a b))) h)))
(theorem z2-3 () ((@ Eq 1) bool (z2-parity ((@ Quot.mk 1) Nat same-parity 3)) tt) ((@ Eq.refl 1) bool tt))
(theorem z2-1-3 () ((@ Eq 1) z2 ((@ Quot.mk 1) Nat same-parity 1) ((@ Quot.mk 1) Nat same-parity 3))
  ((@ Quot.sound 1) Nat same-parity 1 3 ((@ Eq.refl 1) bool tt)))
(theorem z2-ind () (forall ((q z2)) ((@ Eq 1) bool (z2-parity q) (z2-parity q)))
  (fun ((q z2)) ((@ Quot.ind 1) Nat same-parity (fun ((q z2)) ((@ Eq 1) bool (z2-parity q) (z2-parity q)))
     (fun ((a Nat)) ((@ Eq.refl 1) bool (parity a))) q)))
;; Infinitely branching trees: the recursive field is a function.
(inductive ord () 0 Type (ozero ord) (osucc (-> ord ord)) (olim (-> (-> Nat ord) ord)))
(def oadd () (-> ord ord ord)
  (fun ((a ord) (b ord)) ((@ ord.rec 1) (fun ((x ord)) ord) a (fun ((k ord) (ih ord)) (osucc ih))
                            (fun ((f (-> Nat ord)) (ih (-> Nat ord))) (olim ih)) b)))
(theorem oadd-lim () (forall ((a ord) (f (-> Nat ord))) ((@ Eq 1) ord (oadd a (olim f)) (olim (fun ((n Nat)) (oadd a (f n))))))
  (fun ((a ord) (f (-> Nat ord))) ((@ Eq.refl 1) ord (oadd a (olim f)))))
;; let: the value is known in the body and in its type.
(def let-1 () (let ((T Type Nat)) (-> T T)) (fun ((x Nat)) x))
(theorem let-2 () (let ((two Nat 2)) ((@ Eq 1) Nat (Nat.add two two) 4)) (let ((four Nat 4)) ((@ Eq.refl 1) Nat four)))
(theorem let-3 () ((@ Eq 1) (-> Nat Nat) (fun ((x Nat)) (let ((y Nat (Nat.succ x))) (Nat.add y y))) (fun ((x Nat)) (Nat.add (Nat.succ x) (Nat.succ x))))
  ((@ Eq.refl 1) (-> Nat Nat) (fun ((x Nat)) (Nat.add (Nat.succ x) (Nat.succ x)))))
;; A function applied where it stands.
(theorem redex () ((@ Eq 1) Nat ((fun ((f (-> Nat Nat)) (x Nat)) (f (f x))) Nat.succ 3) 5) ((@ Eq.refl 1) Nat ((fun ((x Nat)) (Nat.succ x)) 4)))
;;;; Inductive types of unusual shapes
(def TypeFam () (Type 1) (-> Nat Type))
(def endo () (-> Type Type) (fun ((A Type)) (-> A A)))
(def Ignore () (-> Type Type) (fun ((A Type)) Nat))
;; the arity hidden behind a definition
(inductive hidden-arity () 0 TypeFam (ha.zero (hidden-arity Nat.zero))
  (ha.succ (forall ((n Nat)) (-> (hidden-arity n) (hidden-arity (Nat.succ n))))))
;; a parameter binder hidden behind a redex; all arguments as indices
(inductive eq0 (u) 0 (forall ((A (Sort u))) (-> A A Prop))
  (eq0.refl (forall ((A (Sort u)) (a A)) ((@ eq0 u) A a a))))
(inductive eq1 (u) 1 (forall ((A (Sort u))) (-> A A Prop))
  (eq1.refl (forall ((A (Sort u)) (a A)) ((@ eq1 u) A a a))))
(inductive W (u v) 2 (forall ((A (Type u))) (-> (-> A (Type v)) (Type (max u v))))
  (W.sup (forall ((A (Type u)) (B (-> A (Type v))) (a A)) (-> (-> (B a) ((@ W u v) A B)) ((@ W u v) A B)))))
(inductive redex-field () 0 Type (rf.leaf redex-field)
  (rf.node (-> ((fun ((X Type)) (-> Nat X)) redex-field) redex-field)))
(inductive let-field () 0 Type (lf.leaf let-field)
  (lf.node (-> (let ((X Type let-field)) (-> Nat Nat X)) let-field)))
(inductive ignored-self () 0 Type (is.mk (-> (Ignore ignored-self) ignored-self)))
(inductive ignored-negative () 0 Type (in.mk (-> (Ignore (-> ignored-negative Nat)) ignored-negative)))
(inductive ignored-at-parameter () 1 (-> Type Type)
  (ip.mk (forall ((A Type)) (-> (Ignore (ignored-at-parameter A)) (ignored-at-parameter A)))))
;; the type of a parameter, written another way than in the type itself
(inductive parameter-redex () 1 (-> Type Type)
  (pr.mk (forall ((A ((fun ((X (Type 1))) X) Type))) (-> Nat (parameter-redex A)))))
;; a later field whose type mentions an earlier recursive one through a redex
(inductive dep-on-rec () 0 Type (dr.base dep-on-rec)
  (dr.step (forall ((x dep-on-rec) (n ((fun ((y dep-on-rec)) Nat) x))) dep-on-rec)))
;; indices computed from fields
(inductive fin () 0 (-> Nat Type) (fzero (forall ((n Nat)) (fin (Nat.succ n))))
  (fsucc (forall ((n Nat)) (-> (fin n) (fin (Nat.succ n))))))
(inductive image (u v) 3 (forall ((A (Sort u)) (B (Sort v))) (-> (-> A B) B Prop))
  (image.mk (forall ((A (Sort u)) (B (Sort v)) (f (-> A B)) (a A)) ((@ image u v) A B f (f a)))))
(inductive le () 1 (-> Nat Nat Prop) (le.refl (forall ((n Nat)) (le n n)))
  (le.step (forall ((n Nat) (m Nat)) (-> (le n m) (le n (Nat.succ m))))))
;; sorts that are Prop for some levels
(inductive punit (u) 0 (Sort u) (punit.unit (@ punit u)))
(inductive pempty (u) 0 (Sort u))
(inductive pprod (u v) 2 (-> (Sort u) (Sort v) (Sort (max 1 (max u v))))
  (pprod.mk (forall ((A (Sort u)) (B (Sort v))) (-> A B ((@ pprod u v) A B)))))
(inductive mbox (u) 1 (-> (Sort u) (Sort u)) (mbox.mk (forall ((A (Sort u))) (-> A ((@ mbox u) A)))))
(inductive ulift (u v) 1 (-> (Type u) (Type (max u v))) (ulift.up (forall ((A (Type u))) (-> A ((@ ulift u v) A)))))
(inductive plift (u) 1 (-> (Sort u) (Type u)) (plift.up (forall ((A (Sort u))) (-> A ((@ plift u) A)))))
;; propositions with data in the indices, large elimination allowed
(inductive index-gives () 0 (-> Nat Type Prop) (ig.mk (forall ((n Nat) (A Type)) (-> True (index-gives n A)))))
(inductive both () 0 Prop (both.mk (-> True True both)))
;; a universe parameter called u and one called u_1, so that `u` must be avoided
(inductive clash (u u_1) 2 (-> (Type u) (Type u_1) (Type (max u u_1)))
  (clash.mk (forall ((A (Type u)) (B (Type u_1))) (-> A B ((@ clash u u_1) A B)))))
;; field names that repeat, or look like what the kernel makes up
(inductive names () 0 Type (names.base names)
  (names.mk (forall ((motive names) (t names) (names.mk Nat) (motive names)) names)))
(inductive exists2 (u) 2 (forall ((A (Sort u))) (-> (-> A Prop) Prop))
  (exists2.intro (forall ((A (Sort u)) (P (-> A Prop)) (w A) (h (P w)) (w2 A) (h2 (P w2))) ((@ exists2 u) A P))))
;;;; `let`: the body must see the value, not only the type
(def let-type () (-> Nat Nat) (let ((A Type Nat)) (fun ((x A)) (Nat.succ x))))
(def let-in-type () (let ((A Type Nat)) (-> A A)) (fun ((x Nat)) x))
(theorem let-value () ((@ Eq 1) Nat (Nat.add 2 2) 4) (let ((n Nat 2)) ((@ Eq.refl 1) Nat (Nat.add n n))))
(theorem let-function () ((@ Eq 1) Nat 2 2) (let ((f (-> Nat Nat) (fun ((x Nat)) (Nat.succ x)))) ((@ Eq.refl 1) Nat (f 1))))
(def let-nested () (-> (-> Nat Nat) Nat Nat)
  (let ((A Type Nat)) (let ((B Type (-> A A))) (fun ((f B) (x A)) (f (f x))))))
(theorem let-under-fun () (forall ((n Nat)) ((@ Eq 1) Nat (Nat.succ n) (Nat.succ n)))
  (fun ((n Nat)) (let ((m Nat (Nat.succ n))) ((@ Eq.refl 1) Nat m))))
(theorem let-in-result () (forall ((n Nat)) ((@ Eq 1) Nat n n))
  (let ((P (-> Nat Prop) (fun ((n Nat)) ((@ Eq 1) Nat n n)))) (fun ((n Nat)) ((fun ((h (P n))) h) ((@ Eq.refl 1) Nat n)))))
(def let-shadow () Nat (let ((x Nat 1)) (let ((x Nat (Nat.succ x))) (let ((x Nat (Nat.succ x))) x))))
(theorem let-shadow-3 () ((@ Eq 1) Nat let-shadow 3) ((@ Eq.refl 1) Nat 3))
(theorem let-argument () (is-zero (let ((z Nat Nat.zero)) z)) (let ((z Nat Nat.zero)) (let ((p (is-zero z) True.intro)) p)))
(def let-recursor () (-> Nat Nat)
  (let ((C (-> Nat Type) (fun ((n Nat)) Nat))) (fun ((n Nat)) ((@ Nat.rec 1) C Nat.zero (fun ((k Nat) (ih (C k))) (Nat.succ (Nat.succ ih))) n))))
(theorem let-recursor-3 () ((@ Eq 1) Nat (let-recursor 3) 6) ((@ Eq.refl 1) Nat 6))
(def let-applied () Nat ((let ((k Nat 1)) (fun ((x Nat)) (Nat.add x k))) 2))
(theorem let-applied-3 () ((@ Eq 1) Nat let-applied 3) ((@ Eq.refl 1) Nat 3))
;;;; The order of comparing
;; A number taken out of a proof.  Two proofs of one statement are equal, so the
;; first equation holds because the arguments are equal, if one looks at them
;; first.  Whoever unfolds one-of first gets 1 on the right and waits on the left,
;; since `two-truths` is a theorem and never unfolded.  The second holds because the
;; higher definition is unfolded first, which makes it the same question.
(theorem two-truths () (And True True) (And.intro True True True.intro True.intro))
(def one-of () (-> (And True True) Nat)
  (fun ((h (And True True))) (and-nat True True (fun ((a True) (b True)) 1) h)))
(def one-of-too () (-> (And True True) Nat) (fun ((h (And True True))) (one-of h)))
(theorem same-definition-first ()
  ((@ Eq 1) Nat (one-of two-truths) (one-of (And.intro True True True.intro True.intro)))
  ((@ Eq.refl 1) Nat (one-of two-truths)))
(theorem higher-definition-first ()
  ((@ Eq 1) Nat (one-of two-truths) (one-of-too (And.intro True True True.intro True.intro)))
  ((@ Eq.refl 1) Nat (one-of two-truths)))
;;;; A proof that never finishes
;; The proof in the middle computes to itself for ever, by way of the K rule
;; (Abel and Coquand, https://arxiv.org/abs/1911.08174).  Nothing false is
;; assumed: h is only a hypothesis.  Two proofs of one proposition are equal
;; whatever they compute to, so a kernel that asks for that first stops.
(theorem spin-proofs () (forall ((h (forall ((A Prop) (B Prop)) ((@ Eq 1) Prop A B))) (P (-> (forall ((A Prop)) (-> A A)) Prop)))
    (-> (P ((fun ((z (forall ((A Prop)) (-> A A)))) (z (-> (forall ((A Prop)) (-> A A)) (forall ((A Prop)) (-> A A))) (fun ((x (forall ((A Prop)) (-> A A)))) x) z)) (fun ((A Prop) (a A)) ((@ Eq.rec 0 1) Prop (-> (forall ((A Prop)) (-> A A)) (forall ((A Prop)) (-> A A))) (fun ((X Prop) (e ((@ Eq 1) Prop (-> (forall ((A Prop)) (-> A A)) (forall ((A Prop)) (-> A A))) X))) X) (fun ((z (forall ((A Prop)) (-> A A)))) (z (-> (forall ((A Prop)) (-> A A)) (forall ((A Prop)) (-> A A))) (fun ((x (forall ((A Prop)) (-> A A)))) x) z)) A (h (-> (forall ((A Prop)) (-> A A)) (forall ((A Prop)) (-> A A))) A))))) (P (fun ((A Prop) (a A)) a))))
  (fun ((h (forall ((A Prop) (B Prop)) ((@ Eq 1) Prop A B))) (P (-> (forall ((A Prop)) (-> A A)) Prop)) (p (P ((fun ((z (forall ((A Prop)) (-> A A)))) (z (-> (forall ((A Prop)) (-> A A)) (forall ((A Prop)) (-> A A))) (fun ((x (forall ((A Prop)) (-> A A)))) x) z)) (fun ((A Prop) (a A)) ((@ Eq.rec 0 1) Prop (-> (forall ((A Prop)) (-> A A)) (forall ((A Prop)) (-> A A))) (fun ((X Prop) (e ((@ Eq 1) Prop (-> (forall ((A Prop)) (-> A A)) (forall ((A Prop)) (-> A A))) X))) X) (fun ((z (forall ((A Prop)) (-> A A)))) (z (-> (forall ((A Prop)) (-> A A)) (forall ((A Prop)) (-> A A))) (fun ((x (forall ((A Prop)) (-> A A)))) x) z)) A (h (-> (forall ((A Prop)) (-> A A)) (forall ((A Prop)) (-> A A))) A))))))) p))
;; The same with nothing assumed but propext, one of the axioms of Lean's library.
(inductive Iff () 2 (-> Prop Prop Prop)
  (Iff.intro (forall ((p Prop) (q Prop)) (-> (-> p q) (-> q p) (Iff p q)))))
(axiom propext () (forall ((p Prop) (q Prop)) (-> (Iff p q) ((@ Eq 1) Prop p q))))
(def Same () Prop (forall ((A Prop)) (-> A A)))
(def twice-itself () (-> Same Same) (fun ((z Same)) (z Same z)))
(theorem Same-is () (forall ((A Prop)) ((@ Eq 1) Prop (-> Same Same) (-> A A)))
  (fun ((A Prop))
    (propext (-> Same Same) (-> A A)
      (Iff.intro (-> Same Same) (-> A A) (fun ((f (-> Same Same)) (a A)) a) (fun ((f (-> A A))) twice-itself)))))
(def omega () Same
  (fun ((A Prop)) ((@ Eq.rec 0 1) Prop (-> Same Same) (fun ((X Prop) (e ((@ Eq 1) Prop (-> Same Same) X))) X)
                    twice-itself (-> A A) (Same-is A))))
(theorem spin-closed () (forall ((x Same)) ((@ Eq 0) Same (twice-itself omega) x))
  (fun ((x Same)) ((@ Eq.refl 0) Same x)))
;;;; Each of these notices a mistake in the kernel that nothing above notices
;; Two levels that are the same, though they do not look it.
(def lv7 (u) (-> (Sort (max u (succ u))) (Sort (succ u))) (fun ((A (Sort (max u (succ u))))) A))
(def lv8 (u v) (-> (Sort (max (max u (succ v)) (imax 2 v))) (Sort (max u (succ v))))
  (fun ((A (Sort (max (max u (succ v)) (imax 2 v))))) A))
;; A variable beside a constant that has a level.
(def zero-at (u) Nat 0)
(theorem zero-at-u (u) (forall ((P (-> Nat Prop))) (-> (P (@ zero-at u)) (P 0)))
  (fun ((P (-> Nat Prop)) (h (P (@ zero-at u)))) h))
;; punit is a proposition at level 0, but at level 1 it has a value to be computed.
(def unit-1 () (@ punit 1) (@ punit.unit 1))
(theorem unit-1-computes () ((@ Eq 1) Nat ((@ punit.rec 1 1) (fun ((x (@ punit 1))) Nat) 3 unit-1) 3)
  ((@ Eq.refl 1) Nat 3))
;; A lift that still waits for its last argument.
(theorem lift-waits ()
  ((@ Eq 1) (-> z2 bool)
    ((@ Quot.lift 1 1) Nat same-parity bool parity (fun ((a Nat) (b Nat) (h (same-parity a b))) h))
    (fun ((q z2)) (z2-parity q)))
  ((@ Eq.refl 1) (-> z2 bool) z2-parity))
;; A let to the left of an arrow in a field.
(inductive let-domain () 0 Type (ld.leaf let-domain)
  (ld.node (-> (-> (let ((X Type Nat)) X) let-domain) let-domain)))
;;;; Places where the kernel has to compute before it can see what it has
(def Small () (Type 1) Type)
(axiom Thing () Small)
(axiom a-thing () Thing)
(def Step () Type (-> Nat Nat))
(theorem eta-hidden () (forall ((f Step)) ((@ Eq 1) Step f (fun ((x Nat)) (f x))))
  (fun ((f Step)) ((@ Eq.refl 1) Step f)))
(def Equal () (-> Nat Nat Prop) ((@ Eq 1) Nat))
(theorem K-hidden () (forall ((h (Equal 0 0)))          ; is h a proof of an equation?
                       ((@ Eq 1) Nat ((@ Eq.rec 1 1) Nat 0 (fun ((b Nat) (e ((@ Eq 1) Nat 0 b))) Nat) 3 0 h) 3))
  (fun ((h (Equal 0 0))) ((@ Eq.refl 1) Nat 3)))
(def class-of-3 () z2 ((@ Quot.mk 1) Nat same-parity 3))
(theorem lift-hidden () ((@ Eq 1) bool (z2-parity class-of-3) tt) ((@ Eq.refl 1) bool tt))
;;;; What only the type of two terms can tell
;; Neither Lean's kernel nor ours computes a proof.  But a pair is the pair of its halves, so
;; it can be taken apart all the same.
(def pair-of-truths () (And True True) (And.intro True True True.intro True.intro))
(theorem halves () ((@ Eq 1) Nat (one-of pair-of-truths) 1) ((@ Eq.refl 1) Nat 1))
;; Nothing tells two values of such a type apart: always if there is no field, and since 4.38
;; also if each field is a proof or again such a value, or if it is a function that makes one.
(inductive unit () 0 Type (unit.mk unit))
(theorem units () (forall ((a unit) (b unit)) ((@ Eq 1) unit a b))
  (fun ((a unit) (b unit)) ((@ Eq.refl 1) unit a)))
(inductive proved () 0 Type (proved.mk (-> True unit (-> Nat unit) proved)))
(theorem proveds () (forall ((a proved) (b proved)) ((@ Eq 1) proved a b))
  (fun ((a proved) (b proved)) ((@ Eq.refl 1) proved a)))
(theorem unit-functions () (forall ((f (-> Nat proved)) (g (-> Nat proved))) ((@ Eq 1) (-> Nat proved) f g))
  (fun ((f (-> Nat proved)) (g (-> Nat proved))) ((@ Eq.refl 1) (-> Nat proved) f)))
;; (Eq.rec m) with the proof still missing is the function that gives m whatever
;; proof it gets.  Lean knows this since 4.38 (lean4#12520).
(theorem cast-waits ()
  (forall ((f (-> ((@ Eq 1) Nat Nat.zero Nat.zero) Nat)))
    ((@ Eq 1) (-> ((@ Eq 1) Nat Nat.zero Nat.zero) Nat)
      ((@ Eq.rec 1 1) Nat Nat.zero (fun ((v Nat) (e ((@ Eq 1) Nat Nat.zero v))) Nat)
        (f ((@ Eq.refl 1) Nat Nat.zero)) Nat.zero)
      f))
  (fun ((f (-> ((@ Eq 1) Nat Nat.zero Nat.zero) Nat)))
    ((@ Eq.refl 1) (-> ((@ Eq 1) Nat Nat.zero Nat.zero) Nat) f)))
;; A record is the record of its fields, also if they are taken out by a recursor, if the
;; constructor waits for its last field, and if the type is written with a definition.
(inductive point () 0 Type (point.at (-> Nat Nat point)))
(def across () (-> point Nat) (fun ((p point)) ((@ point.rec 1) (fun ((p point)) Nat) (fun ((x Nat) (y Nat)) x) p)))
(def up () (-> point Nat) (fun ((p point)) (proj point 1 p)))
(def Place () Type point)
(theorem point-eta () (forall ((p Place)) ((@ Eq 1) Place p (point.at (across p) (up p))))
  (fun ((p Place)) ((@ Eq.refl 1) Place p)))
(theorem point-waits ()
  (forall ((f (-> Nat point)) (h ((@ Eq 1) (-> Nat Nat) (fun ((y Nat)) (up (f y))) (fun ((y Nat)) y))))
    ((@ Eq 1) (-> Nat Nat) (fun ((y Nat)) (across (point.at 3 y))) (fun ((y Nat)) 3)))
  (fun ((f (-> Nat point)) (h ((@ Eq 1) (-> Nat Nat) (fun ((y Nat)) (up (f y))) (fun ((y Nat)) y))))
    ((@ Eq.refl 1) (-> Nat Nat) (fun ((y Nat)) 3))))
))

(define env (make-environment))
(for-each (lambda (d) (test-equal (name-of d) 'accepted (verdict env d))) good)

;; ---------------------------------------------------------------------------
;; To be refused
;; ---------------------------------------------------------------------------

;; Each entry: what is wrong, what the kernel says, and one or more declarations.
;; All but the last must be accepted.  Lean's kernel gives the same verdicts, but
;; for those that begin with "Lean accepts it".
(define bad '(
("Type is not a member of itself" "(kernel) type mismatch:"
  (def bad-univ () Type Type))
("Prop : Prop" "(kernel) type mismatch:"
  (def bad-prop () Prop Prop))
("a theorem must state a proposition" "(kernel) the type of a theorem must be a proposition"
  (theorem bad-data () Nat Nat.zero))
("wrong side of the conjunction" "(kernel) type mismatch:"
  (theorem bad-swap () (forall ((p Prop) (q Prop)) (-> (And p q) (And q p)))
    (fun ((p Prop) (q Prop) (h (And p q))) h)))
("2 + 2 = 5" "(kernel) type mismatch:"
  (theorem bad-sum () ((@ Eq 1) Nat (Nat.add (Nat.succ (Nat.succ Nat.zero)) (Nat.succ (Nat.succ Nat.zero))) (Nat.succ (Nat.succ (Nat.succ (Nat.succ (Nat.succ Nat.zero))))))
    ((@ Eq.refl 1) Nat (Nat.succ (Nat.succ (Nat.succ (Nat.succ Nat.zero)))))))
("0 + n = n is not true by computation alone" "(kernel) type mismatch:"
  (theorem bad-refl () (forall ((n Nat)) ((@ Eq 1) Nat (Nat.add Nat.zero n) n)) (fun ((n Nat)) ((@ Eq.refl 1) Nat n))))
("unknown constant" "(kernel) unknown constant"
  (theorem bad-name () False nowhere))
("a definition may not use itself" "(kernel) unknown constant"
  (theorem loop () False loop))
("declared twice" "(kernel) already declared"
  (theorem add-comm () True True.intro))
("undeclared universe parameter" "(kernel) undeclared universe parameter"
  (def bad-level () (Type u) (Sort u)))
("universe parameter given twice" "(kernel) universe parameter given twice"
  (def bad-level2 (u u) (Type u) (Sort u)))
("wrong number of universe levels" "(kernel) wrong number of universe levels"
  (def bad-level3 () (-> Nat Nat Prop) ((@ Eq) Nat)))
("Curry's paradox: the type occurs to the left of an arrow" "(kernel) the type occurs to the left of an arrow"
  (inductive bad () 0 Type (bad.mk (-> (-> bad False) bad))))
("negative occurrence two arrows deep is still not strictly positive" "(kernel) the type occurs to the left of an arrow"
  (inductive bad () 0 Type (bad.mk (-> (-> (-> bad False) False) bad))))
("constructor field too large" "(kernel) constructor field is in too large a universe"
  (inductive bad () 0 Type (bad.mk (-> Type bad))))
("a constructor must make its own type" "(kernel) constructor does not make its own type"
  (inductive bad () 0 Type (bad.mk Nat)))
("a parameter may not change in the result" "(kernel) the type occurs at parameters other than its own"
  (inductive bad () 1 (-> Type Type) (bad.mk (forall ((A Type)) (-> A (bad Nat))))))
("the type may not occur in its own index" "(kernel) constructor does not make its own type"
  (inductive bad () 0 (-> Prop Prop) (bad.mk (bad (bad True)))))
("two constructors, one name" "(kernel) already declared"
  (inductive bad () 0 Type (bad.mk bad) (bad.mk bad)))
("a proposition with two constructors has no recursor into data" "(kernel) wrong number of universe levels"
  (def bad-or () (-> (Or True True) Nat)
    (fun ((h (Or True True)))
      ((@ Or.rec 1) True True (fun ((x (Or True True))) Nat) (fun ((a True)) Nat.zero) (fun ((b True)) (Nat.succ Nat.zero)) h))))
("a witness may not be taken out of a proof of existence" "(kernel) wrong number of universe levels"
  (def bad-witness () (-> ((@ Exists 1) Nat (fun ((n Nat)) True)) Nat)
    (fun ((h ((@ Exists 1) Nat (fun ((n Nat)) True))))
      ((@ Exists.rec 1 1) Nat (fun ((n Nat)) True) (fun ((x ((@ Exists 1) Nat (fun ((n Nat)) True)))) Nat)
         (fun ((n Nat) (t True)) n) h))))
("nonempty has no recursor into data either" "(kernel) wrong number of universe levels"
  (def bad-choice (u) (forall ((A (Sort u))) (-> ((@ Nonempty u) A) A))
    (fun ((A (Sort u)) (h ((@ Nonempty u) A)))
      ((@ Nonempty.rec u u) A (fun ((x ((@ Nonempty u) A))) A) (fun ((a A)) a) h))))
("wrong motive for induction" "(kernel) type mismatch:"
  (theorem bad-motive () (forall ((n Nat)) ((@ Eq 1) Nat n Nat.zero))
    (fun ((n Nat)) ((@ Nat.rec 0) (fun ((n Nat)) ((@ Eq 1) Nat n Nat.zero)) ((@ Eq.refl 1) Nat Nat.zero)
       (fun ((k Nat) (ih ((@ Eq 1) Nat k Nat.zero))) ih) n))))
("Quot.lift needs a function that respects the relation" "(kernel) type mismatch:"
  (def bad-lift () (-> ((@ Quot 1) Nat (fun ((a Nat) (b Nat)) True)) Nat)
    ((@ Quot.lift 1 1) Nat (fun ((a Nat) (b Nat)) True) Nat (fun ((n Nat)) n) (fun ((a Nat) (b Nat) (h True)) ((@ Eq.refl 1) Nat a)))))
("applied, but not a function" "(kernel) applied, but not a function"
  (def bad-app () Nat (Nat.zero Nat.zero)))
("an argument of the wrong type" "(kernel) type mismatch:"
  (def bad-arg () Nat (Nat.succ True.intro)))
("only here: a name must be a symbol" "(kernel) a name must be a symbol"
  (def "zero" () Nat Nat.zero))
("what a variable ranges over must be a type" "(kernel) not a type"
  (def bad-binder () (-> Nat Nat) (fun ((n Nat.zero)) n)))
("an inductive type must be a type" "(kernel) not a type"
  (inductive bad () 0 Nat))
("more parameters than arguments" "(kernel) fewer arguments than parameters"
  (inductive bad () 2 (-> Type Type) (bad.mk (forall ((A Type)) (bad A)))))
("a constructor must take the parameters of its type" "(kernel) constructor does not take the type's parameters"
  (inductive bad () 1 (-> Type Type) (bad.mk (forall ((n Nat)) (bad Nat)))))
("a constructor may not take the name of the recursor" "(kernel) already declared"
  (inductive bad () 0 Type (bad.rec bad)))
("the name of the recursor is taken" "(kernel) already declared"
  (def taken.rec () Nat Nat.zero)
  (inductive taken () 0 Type))
("Lean accepts it: a type nested in another type" "(kernel) the type occurs in a place it may not"
  (inductive tree () 0 Type (tree.node (-> ((@ List 0) tree) tree))))
("a proposition with an index has no recursor into data, unless it is like equality" "(kernel) wrong number of universe levels"
  (inductive even () 0 (-> Nat Prop) (even.zero (even Nat.zero))
    (even.step (forall ((n Nat)) (-> (even n) (even (Nat.succ (Nat.succ n)))))))
  (def bad-half () (forall ((n Nat)) (-> (even n) Nat))
    (fun ((n Nat) (h (even n)))
      ((@ even.rec 1) (fun ((i Nat) (x (even i))) Nat) Nat.zero (fun ((k Nat) (e (even k)) (ih Nat)) (Nat.succ ih)) n h))))
("since Lean 4.38: a proposition that is written with itself gives no data" "(kernel) wrong number of universe levels"
  (def Ignore-prop () (-> Prop Prop) (fun ((p Prop)) True))
  (inductive seems () 0 Prop (seems.mk (-> (Ignore-prop seems) seems)))
  (def data-from-seems () (-> seems Nat)
    (fun ((h seems))
      ((@ seems.rec 1) (fun ((x seems)) Nat) (fun ((x (Ignore-prop seems))) Nat.zero) h))))
("since Lean 4.38: Acc has no recursor into data" "(kernel) wrong number of universe levels"
  (inductive reach () 0 (-> Nat Prop)
    (reach.intro (forall ((n Nat)) (-> (forall ((m Nat)) (-> ((@ Eq 1) Nat (Nat.succ m) n) (reach m))) (reach n)))))
  (def bad-fix () (-> (reach Nat.zero) Nat)
    (fun ((h (reach Nat.zero)))
      ((@ reach.rec 1) (fun ((i Nat) (x (reach i))) Nat)
        (fun ((n Nat) (f (forall ((m Nat)) (-> ((@ Eq 1) Nat (Nat.succ m) n) (reach m))))
              (ih (forall ((m Nat)) (-> ((@ Eq 1) Nat (Nat.succ m) n) Nat)))) Nat.zero) Nat.zero h))))
;;;; Each of these was written to notice one mistake planted in the kernel
("let: the value must have the type given" "(kernel) type mismatch:"
  (theorem m1 () False (let ((h False True.intro)) h)))
("let: the type must be well typed, though it computes to Nat" "(kernel) type mismatch:"
  (def m2 () Nat (let ((y ((fun ((x Nat)) Nat) True.intro) Nat.zero)) y)))
("fun: the argument type must be well typed, though it computes to Nat" "(kernel) type mismatch:"
  (def m3 () (-> Nat Nat) (fun ((y ((fun ((x Nat)) Nat) True.intro))) y)))
("fun: the same, where the type is inferred and not known beforehand" "(kernel) type mismatch:"
  (def m3b () Nat ((fun ((y ((fun ((x Nat)) Nat) True.intro))) y) Nat.zero)))
("fun: the argument type must be the one wanted" "(kernel) type mismatch:"
  (theorem m4 () (-> True True) (fun ((x Nat)) True.intro)))
("the levels of a constant matter" "(kernel) type mismatch:"
  (axiom T (u) Type) (axiom t () (@ T 0)) (def m5 () (@ T 1) t))
("imax u v is 0 when v is" "(kernel) type mismatch:"
  (def m6 (u v) (-> (Sort (imax u v)) (Sort (max u v))) (fun ((A (Sort (imax u v)))) A)))
("a field of type Sort u is too large for Sort (imax u v)" "(kernel) constructor field is in too large a universe"
  (inductive box (u v) 1 (-> (Sort u) (Sort (imax u v))) (box.mk (forall ((A (Sort u))) (-> A ((@ box u v) A))))))
("max (u+2) 5 is not max (u+1) 5" "(kernel) type mismatch:"
  (def m7 (u) (-> (Sort (max (succ (succ u)) 5)) (Sort (max (succ u) 5))) (fun ((A (Sort (max (succ (succ u)) 5)))) A)))
("Sort u is not Sort (u+1)" "(kernel) type mismatch:"
  (def m7b (u) (-> (Sort u) (Type u)) (fun ((A (Sort u))) A)))
("K: a cast along n = m does not compute, for n and m are not the same" "(kernel) type mismatch:"
  (theorem m8 () (forall ((n Nat) (m Nat) (e ((@ Eq 1) Nat n m)) (a Nat))
      ((@ Eq 1) Nat ((@ Eq.rec 1 1) Nat n (fun ((x Nat) (h ((@ Eq 1) Nat n x))) Nat) a m e) a))
    (fun ((n Nat) (m Nat) (e ((@ Eq 1) Nat n m)) (a Nat)) ((@ Eq.refl 1) Nat a))))
("K is for propositions: an equality in Type does not compute on a variable" "(kernel) type mismatch:"
  (inductive teq () 1 (-> Nat Nat Type) (teq.refl (forall ((a Nat)) (teq a a))))
  (theorem m9 () (forall ((a Nat) (h (teq a a)) (x Nat))
      ((@ Eq 1) Nat ((@ teq.rec 1) a (fun ((b Nat) (h (teq a b))) Nat) x a h) x))
    (fun ((a Nat) (h (teq a a)) (x Nat)) ((@ Eq.refl 1) Nat x))))
("two variables are not equal" "(kernel) type mismatch:"
  (theorem m10 () (forall ((a Nat) (b Nat)) ((@ Eq 1) Nat a b)) (fun ((a Nat) (b Nat)) ((@ Eq.refl 1) Nat a))))
("nor is a function applied to them" "(kernel) type mismatch:"
  (theorem m11 () (forall ((f (-> Nat Nat)) (a Nat) (b Nat)) ((@ Eq 1) Nat (f a) (f b)))
    (fun ((f (-> Nat Nat)) (a Nat) (b Nat)) ((@ Eq.refl 1) Nat (f a)))))
("two functions are not equal" "(kernel) type mismatch:"
  (theorem m12 () (forall ((f (-> Nat Nat)) (g (-> Nat Nat))) ((@ Eq 1) (-> Nat Nat) f g))
    (fun ((f (-> Nat Nat)) (g (-> Nat Nat))) ((@ Eq.refl 1) (-> Nat Nat) f))))
("data does not become irrelevant because a proof is about it" "(kernel) type mismatch:"
  (theorem m13 () (forall ((P (-> Nat Prop)) (a Nat) (b Nat)) (-> (P a) (P b)))
    (fun ((P (-> Nat Prop)) (a Nat) (b Nat) (h (P a))) h)))
("a proof of p is not a proof of q" "(kernel) type mismatch:"
  (theorem m14 () (forall ((p Prop) (q Prop)) (-> p q)) (fun ((p Prop) (q Prop) (h p)) h)))
("a type nested in another, and to the left of an arrow there: refused by Lean too" "(kernel) type mismatch:"
  (inductive neg () 0 Type (neg.mk (-> ((@ List 0) (-> neg False)) neg))))
("the parameters of a recursive argument may not change" "(kernel) the type occurs at parameters other than its own"
  (inductive nest () 1 (-> Type Type) (nest.mk (forall ((A Type)) (-> (nest (-> A A)) (nest A))))))
("a constructor's parameters are the type's, in order" "(kernel) constructor does not take the type's parameters"
  (inductive swap () 2 (-> Prop Type Type) (swap.mk (forall ((A Type) (B Prop)) (swap B A)))))
("induction must prove the case it claims to" "(kernel) type mismatch:"
  (theorem m15 () (forall ((n Nat)) False)
    (fun ((n Nat)) ((@ Nat.rec 0) (fun ((n Nat)) False) True.intro (fun ((k Nat) (ih False)) ih) n))))
("fun with a body of the wrong type" "(kernel) type mismatch:"
  (def m16 () (-> Nat Nat) (fun ((x Nat)) True.intro)))
("unfolding must reach the difference" "(kernel) type mismatch:"
  (theorem m17 () ((@ Eq 1) Nat (Nat.mul 3 4) (Nat.add 6 7)) ((@ Eq.refl 1) Nat (Nat.mul 3 4))))
("a function type must end in a type" "(kernel) not a type"
  (def m18 () Prop (forall ((n Nat)) n)))
("a type of functions into Type 0 is not small" "(kernel) type mismatch:"
  (def m19 () Type (-> Nat Type)))
("one may not name a recursor before its type is there" "(kernel) unknown constant"
  (inductive bad () 0 Type (bad.mk (-> ((@ bad.rec 1) (fun ((x bad)) Type)) bad))))
("the body of a function applied on the spot is checked" "(kernel) type mismatch:"
  (def m20 () Nat ((fun ((x Nat)) (Nat.succ True.intro)) Nat.zero)))
("a function's result type matters" "(kernel) type mismatch:"
  (def m21 () (-> (-> Nat Nat) Nat True) (fun ((f (-> Nat Nat))) f)))
("a function's argument type matters" "(kernel) type mismatch:"
  (def m22 () (-> (-> Nat Nat) True Nat) (fun ((f (-> Nat Nat))) f)))
("Quot.lift computes on Quot.mk and on nothing else" "(kernel) type mismatch:"
  (axiom qx () (-> Nat Nat Nat ((@ Quot 1) Nat (fun ((a Nat) (b Nat)) False))))
  (theorem m23 () ((@ Eq 1) Nat ((@ Quot.lift 1 1) Nat (fun ((a Nat) (b Nat)) False) Nat Nat.succ
                      (fun ((a Nat) (b Nat) (h False)) ((@ False.elim 0) ((@ Eq 1) Nat (Nat.succ a) (Nat.succ b)) h)) (qx 1 2 3)) 4)
    ((@ Eq.refl 1) Nat 4)))
;; Each of the next five let `False` through on a kernel with one mistake, and
;; nothing noticed, until somebody planted these mistakes.
("a definition means something else at other levels" "(kernel) type mismatch:"
  (def Single (u) Prop (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b)))
  (theorem single-everywhere (u)
    (-> (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b)) (@ Single 0))
    (fun ((h (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b)))) h)))
("a function written with fun is not equal to every function" "(kernel) type mismatch:"
  (theorem same-as-succ () ((@ Eq 1) (-> Nat Nat) (fun ((n Nat)) n) Nat.succ)
    ((@ Eq.refl 1) (-> Nat Nat) Nat.succ)))
("a function out of a quotient does not forget its argument" "(kernel) type mismatch:"
  (def out-of-quotient () (-> Nat Nat)
    ((@ Quot.lift 1 1) Nat (fun ((a Nat) (b Nat)) False) (-> Nat Nat) (fun ((a Nat) (x Nat)) x)
      (fun ((a Nat) (b Nat) (h False)) ((@ Eq.refl 1) (-> Nat Nat) (fun ((x Nat)) x)))
      ((@ Quot.mk 1) Nat (fun ((a Nat) (b Nat)) False) 0)))
  (theorem all-the-same () ((@ Eq 1) Nat (out-of-quotient 1) (out-of-quotient 2))
    ((@ Eq.refl 1) Nat (out-of-quotient 1))))
("the body of a forall is checked: Nat is no proposition" "(kernel) type mismatch:"
  (def number-as-statement () Prop (forall ((t True)) ((fun ((A Prop)) A) Nat))))
("so is what a forall ranges over: Type is no proposition" "(kernel) type mismatch:"
  (def small () Type (forall ((X ((fun ((A Prop)) A) Type))) (-> X Nat))))
("let: the value is checked even if it is not used" "(kernel) type mismatch:"
  (theorem m24 () True (let ((h Nat True.intro)) True.intro)))
;;;; let
("a let value of another type" "(kernel) type mismatch:"
  (def l1 () Nat (let ((x Nat True.intro)) Nat.zero)))
("a let value of another type, never used" "(kernel) type mismatch:"
  (theorem l2 () True (let ((x False True.intro)) True.intro)))
("a let whose type is no type" "(kernel) not a type"
  (def l3 () Nat (let ((x Nat.zero Nat.zero)) Nat.zero)))
("a wrong body" "(kernel) applied, but not a function"
  (def l4 () (-> Nat Nat) (let ((A Type Nat)) (fun ((x A)) (x x)))))
("the value is not what the type says" "(kernel) type mismatch:"
  (theorem l5 () ((@ Eq 1) Nat 2 3) (let ((n Nat 2)) ((@ Eq.refl 1) Nat n))))
("two let variables of one type are not equal" "(kernel) type mismatch:"
  (theorem l6 () ((@ Eq 1) Nat 1 2) (let ((a Nat 1)) (let ((b Nat 2)) ((fun ((h ((@ Eq 1) Nat a b))) h) ((@ Eq.refl 1) Nat a))))))
("two let-bound types of one sort are not equal" "(kernel) type mismatch:"
  (def l7 () Nat (let ((A Type Nat)) (let ((B Type (-> A A))) ((fun ((x B)) Nat.zero) (Nat.succ Nat.zero))))))
("false through a let" "(kernel) type mismatch:"
  (theorem l8 () False (let ((P Prop True)) ((fun ((h P)) h) True.intro))))
;;;; Up to 4.37 Lean let an accessibility proof make data.  From 4.38 it does not.
("no data out of an accessibility proof" "(kernel) wrong number of universe levels"
  (def double-acc () (forall ((n Nat)) (-> ((@ Acc 1) Nat step n) Nat))
    (fun ((n Nat) (a ((@ Acc 1) Nat step n)))
      ((@ Acc.rec 1 1) Nat step (fun ((x Nat) (a ((@ Acc 1) Nat step x))) Nat)
        (fun ((x Nat) (h (forall ((y Nat)) (-> (step y x) ((@ Acc 1) Nat step y)))) (ih (forall ((y Nat)) (-> (step y x) Nat))))
          ((@ Nat.rec 1) (fun ((x Nat)) (-> (forall ((y Nat)) (-> (step y x) Nat)) Nat))
            (fun ((ih (forall ((y Nat)) (-> (step y Nat.zero) Nat)))) Nat.zero)
            (fun ((k Nat) (_ (-> (forall ((y Nat)) (-> (step y k) Nat)) Nat)) (ih (forall ((y Nat)) (-> (step y (Nat.succ k)) Nat))))
               (Nat.succ (Nat.succ (ih k ((@ Eq.refl 1) Nat (Nat.succ k))))))
            x ih))
        n a))))
;;;; Constants take as many universe levels as they were declared with
("a universe level is missing" "(kernel) wrong number of universe levels"
  (def c1 () Nat (id Nat 3)))
("a universe level too many" "(kernel) wrong number of universe levels"
  (def c2 () Nat ((@ id 1 1) Nat 3)))
;;;; A constructor may mention its type only at the type's own levels and
;;;; parameters, whatever computing would make of it.  Lean's kernel gives the
;;;; same verdict on each of these, asked in 4.38.0-rc2.
("the type at another parameter, where computing would drop it" "(kernel) the type occurs at parameters other than its own"
  (inductive um1 () 1 (-> Type Type) (um1.mk (forall ((A Type)) (-> (Ignore (um1 Nat)) (um1 A))))))
("the type at another level, where computing would drop it" "(kernel) the type occurs at parameters other than its own"
  (inductive um2 (u) 1 (-> (Type u) (Type u))
   (um2.mk (forall ((A (Type u))) (-> (Ignore ((@ um2 0) Nat)) ((@ um2 u) A))))))
("a parameter of the result that has to be computed first" "(kernel) the type occurs at parameters other than its own"
  (inductive um3 () 1 (-> Type Type) (um3.mk (forall ((A Type)) (-> Nat (um3 ((fun ((X Type)) X) A)))))))
("a level of the result, written another way" "(kernel) the type occurs at parameters other than its own"
  (inductive um4 (u) 1 (-> (Type u) (Type u))
   (um4.mk (forall ((A (Type u))) (-> Nat ((@ um4 (max u 0)) A))))))
("the type in the type of a parameter, where computing would drop it" "(kernel) constructor does not take the type's parameters"
  (inductive um5 () 1 (-> Type Type)
   (um5.mk (forall ((A ((fun ((X Type)) Type) (um5 Nat)))) (-> Nat (um5 A))))))
("the type of a constructor that has to be computed first" "(kernel) constructor does not take the type's parameters"
  (inductive um6 () 1 (-> Type Type)
   (um6.mk ((fun ((X (Type 1))) X) (forall ((A Type)) (-> Nat (um6 A)))))))
("a result that has to be computed first" "(kernel) constructor does not make its own type"
  (inductive um7 () 1 (-> Type Type)
   (um7.mk (forall ((A Type)) (-> Nat ((fun ((X Type)) X) (um7 A)))))))
;; To find the parameters Lean's kernel counts binders, and Z has the number that
;; it expects of A.  Ours wants no mention in the type of a parameter at all.
("Lean accepts it: the type in the type of a parameter, at a variable that counts as the parameter" "(kernel) constructor does not take the type's parameters"
  (inductive um8 () 1 (-> Type Type)
   (um8.mk (forall ((A ((fun ((X Type)) Type) ((fun ((Z Type)) (um8 Z)) Nat)))) (-> Nat (um8 A))))))
;;;; Each of these notices a mistake in the kernel that nothing above notices.
;;;; Somebody replaced every condition in it by "yes" and by "no", one at a time.
;; Levels.  Each pair is the same for u = 0, and for most other numbers it is not.
("max u 1 is not max u 2" "(kernel) type mismatch:"
  (def n1 (u) (-> (Sort (max u 1)) (Sort (max u 2))) (fun ((A (Sort (max u 1)))) A)))
("imax 2 u is not u" "(kernel) type mismatch:"
  (def n2 (u) (-> (Sort (imax 2 u)) (Sort u)) (fun ((A (Sort (imax 2 u)))) A)))
("a field of type Sort (imax 3 u) is too large for Sort (u+1)" "(kernel) constructor field is in too large a universe"
  (inductive n3 (u) 1 (-> (Sort (imax 3 u)) (Sort (succ u)))
    (n3.mk (forall ((A (Sort (imax 3 u)))) (-> A ((@ n3 u) A))))))
("an undeclared universe parameter, on the left side of a max" "(kernel) undeclared universe parameter"
  (axiom n4 (u) (Sort (max v 1))))
("an undeclared universe parameter, in the proof and not in the theorem" "(kernel) undeclared universe parameter"
  (theorem n5 () True ((fun ((A (Sort (succ v)))) True.intro) (Sort v))))
("an undeclared universe parameter, in the type of an inductive type" "(kernel) undeclared universe parameter"
  (inductive n6 () 0 (Sort (succ v))))
("an undeclared universe parameter, as the second level of a constant" "(kernel) undeclared universe parameter"
  (axiom two-levels (u v) Type)
  (axiom n7 (u) (@ two-levels u v)))
("the second level of a constant matters too" "(kernel) type mismatch:"
  (axiom at-1 (u) (@ two-levels u 1))
  (def n8 (u) (@ two-levels u 2) (@ at-1 u)))
;; Declarations.
("an inductive type may not take the name of a definition" "(kernel) already declared"
  (def taken-too () Nat Nat.zero)
  (inductive taken-too () 0 Type))
;; Where the type being defined may be mentioned.
("the type to the left of an arrow: in the type of a let" "(kernel) the type occurs to the left of an arrow"
  (inductive n9 () 0 Type (n9.mk (forall ((x n9)) (-> (-> (let ((y n9 x)) Nat) Nat) n9)))))
("the type to the left of an arrow: in the value of a let" "(kernel) the type occurs to the left of an arrow"
  (inductive n10 () 0 Type (n10.mk (-> (-> (let ((X Type n10)) Nat) Nat) n10))))
("the type to the left of an arrow: in the body of a let" "(kernel) the type occurs to the left of an arrow"
  (inductive n11 () 0 Type (n11.mk (-> (-> (let ((n Nat Nat.zero)) n11) Nat) n11))))
("the type at its own first parameter, twice" "(kernel) the type occurs at parameters other than its own"
  (inductive n12 () 2 (-> Type Type Type)
    (n12.mk (forall ((A Type) (B Type)) (-> (n12 A A) (n12 A B))))))
("the type at its own parameters, exchanged" "(kernel) the type occurs at parameters other than its own"
  (inductive n13 () 2 (-> Type Type Type)
    (n13.mk (forall ((A Type) (B Type)) (-> (n13 B A) (n13 A B))))))
("the type at another parameter, inside a function that is applied" "(kernel) the type occurs at parameters other than its own"
  (inductive n14 () 1 (-> Type Type)
    (n14.mk (forall ((A Type)) (-> ((fun ((n Nat)) (Ignore (n14 Nat))) Nat.zero) (n14 A))))))
("the type at another parameter, in the value of a let" "(kernel) the type occurs at parameters other than its own"
  (inductive n19 () 1 (-> Type Type)
    (n19.mk (forall ((A Type)) (-> (Ignore (let ((X Type (n19 Nat))) Nat)) (n19 A))))))
("the type at another parameter, in the body of a let" "(kernel) the type occurs at parameters other than its own"
  (inductive n20 () 1 (-> Type Type)
    (n20.mk (forall ((A Type)) (-> (Ignore (let ((n Nat Nat.zero)) (n20 Nat))) (n20 A))))))
("the type may not occur in its own second index" "(kernel) constructor does not make its own type"
  (inductive n15 () 0 (-> Nat Prop Prop) (n15.mk (n15 Nat.zero (n15 Nat.zero True)))))
;; Data out of proofs.
("since Lean 4.38: data out of a type with an index, only if it is never a proposition" "(kernel) wrong number of universe levels"
  (inductive at-zero (u) 0 (-> Nat (Sort u)) (at-zero.mk ((@ at-zero u) Nat.zero)))
  (def n16 (u) (forall ((n Nat)) (-> ((@ at-zero u) n) Nat))
    (fun ((n Nat) (h ((@ at-zero u) n)))
      ((@ at-zero.rec 1 u) (fun ((n Nat) (h ((@ at-zero u) n))) Nat) Nat.zero n h))))
("since Lean 4.38: a proposition with an index and a field gives no data" "(kernel) wrong number of universe levels"
  (inductive if-true () 0 (-> Nat Prop) (if-true.mk (-> True (if-true Nat.zero))))
  (def n17 () (forall ((n Nat)) (-> (if-true n) Nat))
    (fun ((n Nat) (h (if-true n)))
      ((@ if-true.rec 1) (fun ((n Nat) (h (if-true n))) Nat) (fun ((t True)) Nat.zero) n h))))
))

(for-each
 (lambda (entry)
   (test-equal (car entry) (cadr entry)
     (let loop ((ds (cddr entry)))
       (if (null? (cdr ds))
           (verdict env (car ds))
           (begin (run-core env (car ds)) (loop (cdr ds)))))))
 bad)

;; ---------------------------------------------------------------------------
;; What is printed is what was checked
;; ---------------------------------------------------------------------------

;; The same term, but for the names of variables.
(define (same? a b)
  (define (both? kind? . parts)
    (and (kind? a) (kind? b)
         (let loop ((ps parts))
           (or (null? ps) (and (same? ((car ps) a) ((car ps) b)) (loop (cdr ps)))))))
  (or (both? app? app-fn app-arg)
      (both? lam? binder-type binder-body)
      (both? pi? binder-type binder-body)
      (both? let? let-type let-value let-body)
      (and (bvar? a) (bvar? b) (= (bvar-index a) (bvar-index b)))
      (and (sort? a) (sort? b) (level=? (sort-level a) (sort-level b)))
      (and (lit? a) (lit? b) (= (lit-value a) (lit-value b)))
      (and (both? proj? proj-struct) (eq? (proj-of a) (proj-of b)) (= (proj-index a) (proj-index b)))
      (and (const? a) (const? b) (eq? (const-name a) (const-name b))
           (equal? (map level->core (const-levels a)) (map level->core (const-levels b))))))
(define (reads-back? t) (same? t (core->term (term->core t))))
(test-equal "declarations that do not read back as they were printed" '()
  (let loop ((ds (environment-declarations env)) (wrong '()))
    (if (null? ds)
        wrong
        (let ((v (declaration-value (car ds))))
          (loop (cdr ds)
                (if (and (reads-back? (declaration-type (car ds))) (or (not v) (reads-back? v)))
                    wrong
                    (cons (declaration-name (car ds)) wrong)))))))

(test-end)
