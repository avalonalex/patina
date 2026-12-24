;; The checker of `(patina proof)`: declarations it must accept, declarations it
;; must refuse, and five proofs of `False` that must not get through.
;;
;; Everything here is written out in full, with nothing left to guess.  There are
;; no data types yet (#1222), so numbers, equality and the rest are axioms: they
;; have the right types, and nothing computes with them.
;;
;; A kernel can go wrong in two ways.  It can refuse what is right, which somebody
;; notices sooner or later.  Or it can accept what is wrong, which nobody notices.
;; So every declaration in the second list was written to be accepted by a kernel
;; with one particular mistake in it, and says which.  The reason for each refusal
;; is compared as well: a crash inside the kernel is a refusal too, but not one
;; that anybody meant.

(import (scheme base) (scheme cxr) (patina proof kernel) (patina proof core) (srfi 64))

(define (verdict env d)
  (guard (e ((error-object? e) (error-object-message e)))
    (run-core env d)
    'accepted))
(define (name-of d) (if (symbol? (cadr d)) (symbol->string (cadr d)) (cadr d)))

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
(axiom True () Prop)
(axiom True.intro () True)
(axiom False () Prop)
(axiom False.rec (u) (forall ((motive (-> False (Sort u))) (t False)) (motive t)))
(def Not () (-> Prop Prop) (fun ((p Prop)) (-> p False)))
(axiom And () (-> Prop Prop Prop))
(axiom And.intro () (forall ((p Prop) (q Prop)) (-> p q (And p q))))
(axiom And.rec (u)
  (forall ((a Prop) (b Prop) (motive (-> (And a b) (Sort u))))
    (-> (forall ((c a) (d b)) (motive (And.intro a b c d))) (forall ((t (And a b))) (motive t)))))
(axiom Or () (-> Prop Prop Prop))
(axiom Or.inl () (forall ((p Prop) (q Prop)) (-> p (Or p q))))
(axiom Or.inr () (forall ((p Prop) (q Prop)) (-> q (Or p q))))
(axiom Or.rec ()
  (forall ((a Prop) (b Prop) (motive (-> (Or a b) Prop)))
    (-> (forall ((c a)) (motive (Or.inl a b c)))
        (forall ((c b)) (motive (Or.inr a b c)))
        (forall ((t (Or a b))) (motive t)))))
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
(axiom Eq (u) (forall ((A (Sort u))) (-> A A Prop)))
(axiom Eq.refl (u) (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a)))
(axiom Eq.rec (u_1 u)
  (forall ((A (Sort u)) (a A) (motive (forall ((b A)) (-> ((@ Eq u) A a b) (Sort u_1)))))
    (-> (motive a ((@ Eq.refl u) A a)) (forall ((b A) (t ((@ Eq u) A a b))) (motive b t)))))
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
(axiom Nat () Type)
(axiom Nat.zero () Nat)
(axiom Nat.succ () (-> Nat Nat))
(axiom Nat.rec (u)
  (forall ((motive (-> Nat (Sort u))))
    (-> (motive Nat.zero)
        (forall ((a Nat)) (-> (motive a) (motive (Nat.succ a))))
        (forall ((t Nat)) (motive t)))))
(def Nat.add () (-> Nat Nat Nat)
  (fun ((n Nat) (m Nat))
    ((@ Nat.rec 1) (fun ((x Nat)) Nat) n (fun ((k Nat) (ih Nat)) (Nat.succ ih)) m)))
(def Nat.mul () (-> Nat Nat Nat)
  (fun ((n Nat) (m Nat))
    ((@ Nat.rec 1) (fun ((x Nat)) Nat) Nat.zero (fun ((k Nat) (ih Nat)) (Nat.add ih n)) m)))
;; 0 is not 1: compute a proposition from a number.
(def is-zero () (-> Nat Prop)
  (fun ((n Nat)) ((@ Nat.rec 1) (fun ((x Nat)) Prop) True (fun ((k Nat) (ih Prop)) False) n)))
(def pred () (-> Nat Nat)
  (fun ((n Nat)) ((@ Nat.rec 1) (fun ((x Nat)) Nat) Nat.zero (fun ((k Nat) (ih Nat)) k) n)))
;; Cantor: no function from A to predicates on A reaches every predicate.
(axiom Exists (u) (forall ((A (Sort u))) (-> (-> A Prop) Prop)))
(axiom Exists.intro (u) (forall ((A (Sort u)) (P (-> A Prop)) (w A)) (-> (P w) ((@ Exists u) A P))))
(axiom Exists.rec (u)
  (forall ((A (Sort u)) (a (-> A Prop)) (motive (-> ((@ Exists u) A a) Prop)))
    (-> (forall ((w A) (b (a w))) (motive ((@ Exists.intro u) A a w b)))
        (forall ((t ((@ Exists u) A a))) (motive t)))))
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
(axiom List (u) (-> (Type u) (Type u)))
(axiom List.nil (u) (forall ((A (Type u))) ((@ List u) A)))
(axiom List.cons (u) (forall ((A (Type u))) (-> A ((@ List u) A) ((@ List u) A))))
(axiom List.rec (u_1 u)
  (forall ((a (Type u)) (motive (-> ((@ List u) a) (Sort u_1))))
    (-> (motive ((@ List.nil u) a))
        (forall ((b a) (c ((@ List u) a))) (-> (motive c) (motive ((@ List.cons u) a b c))))
        (forall ((t ((@ List u) a))) (motive t)))))
(def List.append (u) (forall ((A (Type u))) (-> ((@ List u) A) ((@ List u) A) ((@ List u) A)))
  (fun ((A (Type u)) (xs ((@ List u) A)) (ys ((@ List u) A)))
    ((@ List.rec (succ u) u) A (fun ((x ((@ List u) A))) ((@ List u) A)) ys
      (fun ((h A) (t ((@ List u) A)) (ih ((@ List u) A))) ((@ List.cons u) A h ih)) xs)))
;; An indexed family, and accessibility, whose recursive field is a function.
(axiom vec (u) (-> (Type u) Nat (Type u)))
(axiom vnil (u) (forall ((A (Type u))) ((@ vec u) A Nat.zero)))
(axiom vcons (u) (forall ((A (Type u)) (n Nat)) (-> A ((@ vec u) A n) ((@ vec u) A (Nat.succ n)))))
(axiom vec.rec (u_1 u)
  (forall ((a (Type u)) (motive (forall ((b Nat)) (-> ((@ vec u) a b) (Sort u_1)))))
    (-> (motive Nat.zero ((@ vnil u) a))
        (forall ((n Nat) (b a) (c ((@ vec u) a n)))
          (-> (motive n c) (motive (Nat.succ n) ((@ vcons u) a n b c))))
        (forall ((b Nat) (t ((@ vec u) a b))) (motive b t)))))
(axiom Acc (u) (forall ((A (Sort u))) (-> (-> A A Prop) A Prop)))
(axiom Acc.intro (u)
  (forall ((A (Sort u)) (r (-> A A Prop)) (x A))
    (-> (forall ((y A)) (-> (r y x) ((@ Acc u) A r y))) ((@ Acc u) A r x))))
(axiom Acc.rec (u)
  (forall ((A (Sort u)) (a (-> A A Prop)) (motive (forall ((b A)) (-> ((@ Acc u) A a b) Prop))))
    (-> (forall ((x A) (b (forall ((y A)) (-> (a y x) ((@ Acc u) A a y)))))
          (-> (forall ((y A) (c (a y x))) (motive y (b y c)))
              (motive x ((@ Acc.intro u) A a x b))))
        (forall ((b A) (t ((@ Acc u) A a b))) (motive b t)))))
(axiom Nonempty (u) (-> (Sort u) Prop))
(axiom Nonempty.intro (u) (forall ((A (Sort u))) (-> A ((@ Nonempty u) A))))
(axiom Nonempty.rec (u)
  (forall ((a (Sort u)) (motive (-> ((@ Nonempty u) a) Prop)))
    (-> (forall ((b a)) (motive ((@ Nonempty.intro u) a b)))
        (forall ((t ((@ Nonempty u) a))) (motive t)))))
;; Proof irrelevance and eta are definitional.
(theorem proof-irrel () (forall ((p Prop) (h p) (k p)) ((@ Eq 0) p h k))
  (fun ((p Prop) (h p) (k p)) ((@ Eq.refl 0) p h)))
(theorem eta () (forall ((f (-> Nat Nat))) ((@ Eq 1) (-> Nat Nat) f (fun ((x Nat)) (f x))))
  (fun ((f (-> Nat Nat))) ((@ Eq.refl 1) (-> Nat Nat) f)))
(axiom bool () Type)
(axiom ff () bool)
(axiom tt () bool)
(axiom bool.rec (u)
  (forall ((motive (-> bool (Sort u))))
    (-> (motive ff) (motive tt) (forall ((t bool)) (motive t)))))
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
;; Types computed by recursion.
(def fun-type () (-> Nat Type) (fun ((n Nat)) ((@ Nat.rec 2) (fun ((x Nat)) Type) Nat (fun ((k Nat) (T Type)) (-> Nat T)) n)))
;; Vectors: a recursor with an index.
(def vsum () (forall ((n Nat)) (-> ((@ vec 0) Nat n) Nat))
  (fun ((n Nat) (v ((@ vec 0) Nat n)))
    ((@ vec.rec 1 0) Nat (fun ((n Nat) (v ((@ vec 0) Nat n))) Nat) Nat.zero
       (fun ((n Nat) (x Nat) (v ((@ vec 0) Nat n)) (ih Nat)) (Nat.add x ih)) n v)))
;; The step of an accessibility proof below.
(def step () (-> Nat Nat Prop) (fun ((y Nat) (x Nat)) ((@ Eq 1) Nat x (Nat.succ y))))
(def parity () (-> Nat bool) (fun ((n Nat)) ((@ Nat.rec 1) (fun ((x Nat)) bool) ff (fun ((k Nat) (b bool)) ((@ bool.rec 1) (fun ((x bool)) bool) tt ff b)) n)))
(def same-parity () (-> Nat Nat Prop) (fun ((a Nat) (b Nat)) ((@ Eq 1) bool (parity a) (parity b))))
;; Infinitely branching trees: the recursive field is a function.
(axiom ord () Type)
(axiom ozero () ord)
(axiom osucc () (-> ord ord))
(axiom olim () (-> (-> Nat ord) ord))
(axiom ord.rec (u)
  (forall ((motive (-> ord (Sort u))))
    (-> (motive ozero)
        (forall ((a ord)) (-> (motive a) (motive (osucc a))))
        (forall ((a (-> Nat ord))) (-> (forall ((b Nat)) (motive (a b))) (motive (olim a))))
        (forall ((t ord)) (motive t)))))
(def oadd () (-> ord ord ord)
  (fun ((a ord) (b ord)) ((@ ord.rec 1) (fun ((x ord)) ord) a (fun ((k ord) (ih ord)) (osucc ih))
                            (fun ((f (-> Nat ord)) (ih (-> Nat ord))) (olim ih)) b)))
;; let: the value is known in the body and in its type.
(def let-1 () (let ((T Type Nat)) (-> T T)) (fun ((x Nat)) x))
(theorem let-3 () ((@ Eq 1) (-> Nat Nat) (fun ((x Nat)) (let ((y Nat (Nat.succ x))) (Nat.add y y))) (fun ((x Nat)) (Nat.add (Nat.succ x) (Nat.succ x))))
  ((@ Eq.refl 1) (-> Nat Nat) (fun ((x Nat)) (Nat.add (Nat.succ x) (Nat.succ x)))))
;; A function applied where it stands.
(theorem redex () ((@ Eq 1) Nat ((fun ((f (-> Nat Nat)) (x Nat)) (f (f x))) Nat.succ 3) 5) ((@ Eq.refl 1) Nat ((fun ((x Nat)) (Nat.succ x)) 4)))
(def TypeFam () (Type 1) (-> Nat Type))
(def endo () (-> Type Type) (fun ((A Type)) (-> A A)))
(def Ignore () (-> Type Type) (fun ((A Type)) Nat))
(axiom punit (u) (Sort u))
(axiom punit.unit (u) (@ punit u))
;;;; `let`: the body must see the value, not only the type
(def let-type () (-> Nat Nat) (let ((A Type Nat)) (fun ((x A)) (Nat.succ x))))
(def let-in-type () (let ((A Type Nat)) (-> A A)) (fun ((x Nat)) x))
(theorem let-function () ((@ Eq 1) Nat 2 2) (let ((f (-> Nat Nat) (fun ((x Nat)) (Nat.succ x)))) ((@ Eq.refl 1) Nat (f 1))))
(def let-nested () (-> (-> Nat Nat) Nat Nat)
  (let ((A Type Nat)) (let ((B Type (-> A A))) (fun ((f B) (x A)) (f (f x))))))
(theorem let-under-fun () (forall ((n Nat)) ((@ Eq 1) Nat (Nat.succ n) (Nat.succ n)))
  (fun ((n Nat)) (let ((m Nat (Nat.succ n))) ((@ Eq.refl 1) Nat m))))
(theorem let-in-result () (forall ((n Nat)) ((@ Eq 1) Nat n n))
  (let ((P (-> Nat Prop) (fun ((n Nat)) ((@ Eq 1) Nat n n)))) (fun ((n Nat)) ((fun ((h (P n))) h) ((@ Eq.refl 1) Nat n)))))
(def let-shadow () Nat (let ((x Nat 1)) (let ((x Nat (Nat.succ x))) (let ((x Nat (Nat.succ x))) x))))
(theorem let-shadow-3 () ((@ Eq 1) Nat let-shadow 3) ((@ Eq.refl 1) Nat 3))
(def let-recursor () (-> Nat Nat)
  (let ((C (-> Nat Type) (fun ((n Nat)) Nat))) (fun ((n Nat)) ((@ Nat.rec 1) C Nat.zero (fun ((k Nat) (ih (C k))) (Nat.succ (Nat.succ ih))) n))))
(def let-applied () Nat ((let ((k Nat 1)) (fun ((x Nat)) (Nat.add x k))) 2))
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
(axiom Iff () (-> Prop Prop Prop))
(axiom Iff.intro () (forall ((p Prop) (q Prop)) (-> (-> p q) (-> q p) (Iff p q))))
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
;;;; Places where the kernel has to compute before it can see what it has
(def Small () (Type 1) Type)
(def Step () Type (-> Nat Nat))
(theorem eta-hidden () (forall ((f Step)) ((@ Eq 1) Step f (fun ((x Nat)) (f x))))
  (fun ((f Step)) ((@ Eq.refl 1) Step f)))
(def Equal () (-> Nat Nat Prop) ((@ Eq 1) Nat))
))

(define env (make-environment))
(for-each (lambda (d) (test-equal (name-of d) 'accepted (verdict env d))) good)

;; ---------------------------------------------------------------------------
;; To be refused
;; ---------------------------------------------------------------------------

;; Each entry: what is wrong, what the kernel says, and one or more declarations.
;; All but the last must be accepted.  Lean's kernel gives the same verdicts, but
;; for the one that says so.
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
("undeclared universe parameter" "(kernel) undeclared universe parameter"
  (def bad-level () (Type u) (Sort u)))
("universe parameter given twice" "(kernel) universe parameter given twice"
  (def bad-level2 (u u) (Type u) (Sort u)))
("wrong number of universe levels" "(kernel) wrong number of universe levels"
  (def bad-level3 () (-> Nat Nat Prop) ((@ Eq) Nat)))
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
("applied, but not a function" "(kernel) applied, but not a function"
  (def bad-app () Nat (Nat.zero Nat.zero)))
("an argument of the wrong type" "(kernel) type mismatch:"
  (def bad-arg () Nat (Nat.succ True.intro)))
("what a variable ranges over must be a type" "(kernel) not a type"
  (def bad-binder () (-> Nat Nat) (fun ((n Nat.zero)) n)))
;; (Eq.rec m) with the proof still missing is the function that gives m whatever
;; proof it gets.  Lean knows this since 4.38 (lean4#12520).
("Lean accepts it: a cast that still waits for its proof" "(kernel) type mismatch:"
  (theorem cast-waits ()
    (forall ((f (-> ((@ Eq 1) Nat Nat.zero Nat.zero) Nat)))
      ((@ Eq 1) (-> ((@ Eq 1) Nat Nat.zero Nat.zero) Nat)
        ((@ Eq.rec 1 1) Nat Nat.zero (fun ((v Nat) (e ((@ Eq 1) Nat Nat.zero v))) Nat)
          (f ((@ Eq.refl 1) Nat Nat.zero)) Nat.zero)
        f))
    (fun ((f (-> ((@ Eq 1) Nat Nat.zero Nat.zero) Nat)))
      ((@ Eq.refl 1) (-> ((@ Eq 1) Nat Nat.zero Nat.zero) Nat) f))))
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
("max (u+2) 5 is not max (u+1) 5" "(kernel) type mismatch:"
  (def m7 (u) (-> (Sort (max (succ (succ u)) 5)) (Sort (max (succ u) 5))) (fun ((A (Sort (max (succ (succ u)) 5)))) A)))
("Sort u is not Sort (u+1)" "(kernel) type mismatch:"
  (def m7b (u) (-> (Sort u) (Type u)) (fun ((A (Sort u))) A)))
("K: a cast along n = m does not compute, for n and m are not the same" "(kernel) type mismatch:"
  (theorem m8 () (forall ((n Nat) (m Nat) (e ((@ Eq 1) Nat n m)) (a Nat))
      ((@ Eq 1) Nat ((@ Eq.rec 1 1) Nat n (fun ((x Nat) (h ((@ Eq 1) Nat n x))) Nat) a m e) a))
    (fun ((n Nat) (m Nat) (e ((@ Eq 1) Nat n m)) (a Nat)) ((@ Eq.refl 1) Nat a))))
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
("the body of a function applied on the spot is checked" "(kernel) type mismatch:"
  (def m20 () Nat ((fun ((x Nat)) (Nat.succ True.intro)) Nat.zero)))
("a function's result type matters" "(kernel) type mismatch:"
  (def m21 () (-> (-> Nat Nat) Nat True) (fun ((f (-> Nat Nat))) f)))
("a function's argument type matters" "(kernel) type mismatch:"
  (def m22 () (-> (-> Nat Nat) True Nat) (fun ((f (-> Nat Nat))) f)))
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
;;;; Each of these notices a mistake in the kernel that nothing above notices.
;;;; Somebody replaced every condition in it by "yes" and by "no", one at a time.
;; Levels.  Each pair is the same for u = 0, and for most other numbers it is not.
("max u 1 is not max u 2" "(kernel) type mismatch:"
  (def n1 (u) (-> (Sort (max u 1)) (Sort (max u 2))) (fun ((A (Sort (max u 1)))) A)))
("imax 2 u is not u" "(kernel) type mismatch:"
  (def n2 (u) (-> (Sort (imax 2 u)) (Sort u)) (fun ((A (Sort (imax 2 u)))) A)))
("an undeclared universe parameter, on the left side of a max" "(kernel) undeclared universe parameter"
  (axiom n4 (u) (Sort (max v 1))))
("an undeclared universe parameter, in the proof and not in the theorem" "(kernel) undeclared universe parameter"
  (theorem n5 () True ((fun ((A (Sort (succ v)))) True.intro) (Sort v))))
("an undeclared universe parameter, as the second level of a constant" "(kernel) undeclared universe parameter"
  (axiom two-levels (u v) Type)
  (axiom n7 (u) (@ two-levels u v)))
("the second level of a constant matters too" "(kernel) type mismatch:"
  (axiom at-1 (u) (@ two-levels u 1))
  (def n8 (u) (@ two-levels u 2) (@ at-1 u)))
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
;; Five proofs of False
;; ---------------------------------------------------------------------------

;; Why five guards of the kernel are there.  Each entry has the name of a guard,
;; what goes wrong without it, the declaration that the kernel refuses with its
;; reason, and the declarations, which start from nothing.  On a kernel without
;; that one guard all of them are accepted, and the last is a theorem of type
;; `False` that rests on no axiom.  (Tried by hand with the prototype's
;; tests/weaken.scm; a script for it comes with #1224.)
(define paradoxes '(
;; Type : Type.  Hurkens' short form (1995) of Girard's paradox (1972).  U is a
;; type of "sets of sets of itself"; Omega is the set of everything that is in all
;; closed properties.
(type-in-type "Type is a member of itself: Hurkens' paradox"
  (U "(kernel) type mismatch:")
  (def False () Prop (forall ((p Prop)) p))
  (def Not () (-> Prop Prop) (fun ((p Prop)) (-> p False)))
  (def U () Type
    (forall ((X Type)) (-> (-> (-> (-> X Prop) Prop) X) (-> X Prop) Prop)))
  (def tau () (-> (-> (-> U Prop) Prop) U)
    (fun ((t (-> (-> U Prop) Prop)) (X Type) (f (-> (-> (-> X Prop) Prop) X)) (p (-> X Prop)))
      (t (fun ((x U)) (p (f (x X f)))))))
  (def sigma () (-> U (-> U Prop) Prop) (fun ((s U)) (s U tau)))
  (def Delta () (-> U Prop)
    (fun ((y U)) (Not (forall ((p (-> U Prop))) (-> (sigma y p) (p (tau (sigma y))))))))
  (def Omega () U (tau (fun ((p (-> U Prop))) (forall ((x U)) (-> (sigma x p) (p x))))))
  (theorem well-founded ()
    (forall ((p (-> U Prop))) (-> (forall ((x U)) (-> (sigma x p) (p x))) (p Omega)))
    (fun ((p (-> U Prop)) (one (forall ((x U)) (-> (sigma x p) (p x)))))
      (one Omega (fun ((x U)) (one (tau (sigma x)))))))
  (theorem paradox () False
    (well-founded Delta
      (fun ((x U) (two (sigma x Delta))
            (three (forall ((p (-> U Prop))) (-> (sigma x p) (p (tau (sigma x)))))))
        (three Delta two (fun ((p (-> U Prop))) (three (fun ((y U)) (p (tau (sigma y))))))))
      (fun ((p (-> U Prop))) (well-founded (fun ((y U)) (p (tau (sigma y)))))))))
;; The same term again, on a kernel where a function type lives where its result
;; lives even if the result is data (only Prop may do that).  This is Girard's
;; System U-.
(impredicative-type "quantifying over all types gives a type of the same size"
  (U "(kernel) type mismatch:")
  . type-in-type)
(proof-irrelevance "two things of one type are equal only when they are proofs"
  (paradox "(kernel) type mismatch:")
  (def False () Prop (forall ((p Prop)) p))
  (def True () Prop (forall ((p Prop)) (-> p p)))
  (theorem True.intro () True (fun ((p Prop) (h p)) h))
  (theorem paradox () False True.intro))
;; b equals a if it has every property of a.
(undeclared-universe "a universe parameter that is not declared means whatever is around it"
  (somewhere "(kernel) undeclared universe parameter")
  (def False () Prop (forall ((p Prop)) p))
  (def True () Prop (forall ((p Prop)) (-> p p)))
  (theorem True.intro () True (fun ((p Prop) (h p)) h))
  (def Eq (u) (forall ((A (Sort u))) (-> A A Prop))
    (fun ((A (Sort u)) (a A) (b A)) (forall ((P (-> A Prop))) (-> (P a) (P b)))))
  (theorem Eq.refl (u) (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))
    (fun ((A (Sort u)) (a A) (P (-> A Prop)) (h (P a))) h))
  (def all-equal (u) Prop (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b)))
  (def somewhere () Prop (@ all-equal u))
  (theorem in (u) (-> (@ all-equal u) somewhere) (fun ((h (@ all-equal u))) h))
  (theorem out (u) (-> somewhere (@ all-equal u)) (fun ((h somewhere)) h))
  (theorem all-proofs-are-equal () (@ all-equal 0)
    (fun ((A Prop) (a A) (b A)) ((@ Eq.refl 0) A a)))
  (theorem all-propositions-are-equal () ((@ Eq 1) Prop True False)
    ((@ out 1) ((@ in 0) all-proofs-are-equal) Prop True False))
  (theorem paradox () False (all-propositions-are-equal (fun ((X Prop)) X) True.intro)))
(declared-twice "a name declared again after it was used"
  (P "(kernel) already declared")
  (def False () Prop (forall ((p Prop)) p))
  (def True () Prop (forall ((p Prop)) (-> p p)))
  (theorem True.intro () True (fun ((p Prop) (h p)) h))
  (def P () Prop True)
  (theorem P-holds () P True.intro)
  (def P () Prop False)
  (theorem paradox () False P-holds))
))

(for-each
 (lambda (entry)
   (test-equal (cadr entry) (caddr entry)
     (let ((env (make-environment)))
       (let loop ((ds (if (symbol? (cdddr entry)) (cdddr (assq (cdddr entry) paradoxes)) (cdddr entry))))
         (if (null? ds)
             'proved
             (let ((v (verdict env (car ds))))
               (if (eq? v 'accepted) (loop (cdr ds)) (list (cadar ds) v))))))))
 paradoxes)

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
