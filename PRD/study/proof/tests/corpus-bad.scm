;; Each entry: (why  good-declaration ...  bad-declaration).  All but the last
;; must be accepted, and the last refused.  Loaded on top of corpus-good.
;; Lean's kernel gives the same verdicts (scripts/proof/ask_lean.py), but for those that begin
;; with "Lean accepts it".  "Only here" is what cannot be put to Lean.
("Type is not a member of itself"
  (def bad-univ () Type Type))
("Prop : Prop"
  (def bad-prop () Prop Prop))
("a theorem must state a proposition"
  (theorem bad-data () Nat Nat.zero))
("wrong side of the conjunction"
  (theorem bad-swap () (forall ((p Prop) (q Prop)) (-> (And p q) (And q p)))
    (fun ((p Prop) (q Prop) (h (And p q))) h)))
("2 + 2 = 5"
  (theorem bad-sum () ((@ Eq 1) Nat (Nat.add (Nat.succ (Nat.succ Nat.zero)) (Nat.succ (Nat.succ Nat.zero))) (Nat.succ (Nat.succ (Nat.succ (Nat.succ (Nat.succ Nat.zero))))))
    ((@ Eq.refl 1) Nat (Nat.succ (Nat.succ (Nat.succ (Nat.succ Nat.zero)))))))
("0 + n = n is not true by computation alone"
  (theorem bad-refl () (forall ((n Nat)) ((@ Eq 1) Nat (Nat.add Nat.zero n) n)) (fun ((n Nat)) ((@ Eq.refl 1) Nat n))))
("unknown constant"
  (theorem bad-name () False nowhere))
("a definition may not use itself"
  (theorem loop () False loop))
("declared twice"
  (theorem add-comm () True True.intro))
("undeclared universe parameter"
  (def bad-level () (Type u) (Sort u)))
("universe parameter given twice"
  (def bad-level2 (u u) (Type u) (Sort u)))
("wrong number of universe levels"
  (def bad-level3 () (-> Nat Nat Prop) ((@ Eq) Nat)))
("Curry's paradox: the type occurs to the left of an arrow"
  (inductive bad () 0 Type (bad.mk (-> (-> bad False) bad))))
("negative occurrence two arrows deep is still not strictly positive"
  (inductive bad () 0 Type (bad.mk (-> (-> (-> bad False) False) bad))))
("constructor field too large"
  (inductive bad () 0 Type (bad.mk (-> Type bad))))
("a constructor must make its own type"
  (inductive bad () 0 Type (bad.mk Nat)))
("a parameter may not change in the result"
  (inductive bad () 1 (-> Type Type) (bad.mk (forall ((A Type)) (-> A (bad Nat))))))
("the type may not occur in its own index"
  (inductive bad () 0 (-> Prop Prop) (bad.mk (bad (bad True)))))
("two constructors, one name"
  (inductive bad () 0 Type (bad.mk bad) (bad.mk bad)))
("a proposition with two constructors has no recursor into data"
  (def bad-or () (-> (Or True True) Nat)
    (fun ((h (Or True True)))
      ((@ Or.rec 1) True True (fun ((x (Or True True))) Nat) (fun ((a True)) Nat.zero) (fun ((b True)) (Nat.succ Nat.zero)) h))))
("a witness may not be taken out of a proof of existence"
  (def bad-witness () (-> ((@ Exists 1) Nat (fun ((n Nat)) True)) Nat)
    (fun ((h ((@ Exists 1) Nat (fun ((n Nat)) True))))
      ((@ Exists.rec 1 1) Nat (fun ((n Nat)) True) (fun ((x ((@ Exists 1) Nat (fun ((n Nat)) True)))) Nat)
         (fun ((n Nat) (t True)) n) h))))
("nonempty has no recursor into data either"
  (def bad-choice (u) (forall ((A (Sort u))) (-> ((@ Nonempty u) A) A))
    (fun ((A (Sort u)) (h ((@ Nonempty u) A)))
      ((@ Nonempty.rec u u) A (fun ((x ((@ Nonempty u) A))) A) (fun ((a A)) a) h))))
("wrong motive for induction"
  (theorem bad-motive () (forall ((n Nat)) ((@ Eq 1) Nat n Nat.zero))
    (fun ((n Nat)) ((@ Nat.rec 0) (fun ((n Nat)) ((@ Eq 1) Nat n Nat.zero)) ((@ Eq.refl 1) Nat Nat.zero)
       (fun ((k Nat) (ih ((@ Eq 1) Nat k Nat.zero))) ih) n))))
("Quot.lift needs a function that respects the relation"
  (def bad-lift () (-> ((@ Quot 1) Nat (fun ((a Nat) (b Nat)) True)) Nat)
    ((@ Quot.lift 1 1) Nat (fun ((a Nat) (b Nat)) True) Nat (fun ((n Nat)) n) (fun ((a Nat) (b Nat) (h True)) ((@ Eq.refl 1) Nat a)))))
("applied, but not a function"
  (def bad-app () Nat (Nat.zero Nat.zero)))
("an argument of the wrong type"
  (def bad-arg () Nat (Nat.succ True.intro)))
("only here: a name must be a symbol"
  (def "zero" () Nat Nat.zero))
("what a variable ranges over must be a type"
  (def bad-binder () (-> Nat Nat) (fun ((n Nat.zero)) n)))
("an inductive type must be a type"
  (inductive bad () 0 Nat))
("more parameters than arguments"
  (inductive bad () 2 (-> Type Type) (bad.mk (forall ((A Type)) (bad A)))))
("a constructor must take the parameters of its type"
  (inductive bad () 1 (-> Type Type) (bad.mk (forall ((n Nat)) (bad Nat)))))
("a constructor may not take the name of the recursor"
  (inductive bad () 0 Type (bad.rec bad)))
("the name of the recursor is taken"
  (def taken.rec () Nat Nat.zero)
  (inductive taken () 0 Type))
("Lean accepts it: a type nested in another type"
  (inductive tree () 0 Type (tree.node (-> ((@ List 0) tree) tree))))
;; (Eq.rec m) with the proof still missing is the function that gives m whatever
;; proof it gets.  Lean knows this since 4.38 (lean4#12520).
("Lean accepts it: a cast that still waits for its proof"
  (theorem cast-waits ()
    (forall ((f (-> ((@ Eq 1) Nat Nat.zero Nat.zero) Nat)))
      ((@ Eq 1) (-> ((@ Eq 1) Nat Nat.zero Nat.zero) Nat)
        ((@ Eq.rec 1 1) Nat Nat.zero (fun ((v Nat) (e ((@ Eq 1) Nat Nat.zero v))) Nat)
          (f ((@ Eq.refl 1) Nat Nat.zero)) Nat.zero)
        f))
    (fun ((f (-> ((@ Eq 1) Nat Nat.zero Nat.zero) Nat)))
      ((@ Eq.refl 1) (-> ((@ Eq 1) Nat Nat.zero Nat.zero) Nat) f))))
("a proposition with an index has no recursor into data, unless it is like equality"
  (inductive even () 0 (-> Nat Prop) (even.zero (even Nat.zero))
    (even.step (forall ((n Nat)) (-> (even n) (even (Nat.succ (Nat.succ n)))))))
  (def bad-half () (forall ((n Nat)) (-> (even n) Nat))
    (fun ((n Nat) (h (even n)))
      ((@ even.rec 1) (fun ((i Nat) (x (even i))) Nat) Nat.zero (fun ((k Nat) (e (even k)) (ih Nat)) (Nat.succ ih)) n h))))
("since Lean 4.38: a proposition that is written with itself gives no data"
  (def Ignore-prop () (-> Prop Prop) (fun ((p Prop)) True))
  (inductive seems () 0 Prop (seems.mk (-> (Ignore-prop seems) seems)))
  (def data-from-seems () (-> seems Nat)
    (fun ((h seems))
      ((@ seems.rec 1) (fun ((x seems)) Nat) (fun ((x (Ignore-prop seems))) Nat.zero) h))))

("since Lean 4.38: Acc has no recursor into data"
  (inductive reach () 0 (-> Nat Prop)
    (reach.intro (forall ((n Nat)) (-> (forall ((m Nat)) (-> ((@ Eq 1) Nat (Nat.succ m) n) (reach m))) (reach n)))))
  (def bad-fix () (-> (reach Nat.zero) Nat)
    (fun ((h (reach Nat.zero)))
      ((@ reach.rec 1) (fun ((i Nat) (x (reach i))) Nat)
        (fun ((n Nat) (f (forall ((m Nat)) (-> ((@ Eq 1) Nat (Nat.succ m) n) (reach m))))
              (ih (forall ((m Nat)) (-> ((@ Eq 1) Nat (Nat.succ m) n) Nat)))) Nat.zero) Nat.zero h))))

;;;; Each of these was written to notice one mistake planted in the kernel

("let: the value must have the type given"
  (theorem m1 () False (let ((h False True.intro)) h)))
("let: the type must be well typed, though it computes to Nat"
  (def m2 () Nat (let ((y ((fun ((x Nat)) Nat) True.intro) Nat.zero)) y)))
("fun: the argument type must be well typed, though it computes to Nat"
  (def m3 () (-> Nat Nat) (fun ((y ((fun ((x Nat)) Nat) True.intro))) y)))
("fun: the same, where the type is inferred and not known beforehand"
  (def m3b () Nat ((fun ((y ((fun ((x Nat)) Nat) True.intro))) y) Nat.zero)))
("fun: the argument type must be the one wanted"
  (theorem m4 () (-> True True) (fun ((x Nat)) True.intro)))
("the levels of a constant matter"
  (axiom T (u) Type) (axiom t () (@ T 0)) (def m5 () (@ T 1) t))
("imax u v is 0 when v is"
  (def m6 (u v) (-> (Sort (imax u v)) (Sort (max u v))) (fun ((A (Sort (imax u v)))) A)))
("a field of type Sort u is too large for Sort (imax u v)"
  (inductive box (u v) 1 (-> (Sort u) (Sort (imax u v))) (box.mk (forall ((A (Sort u))) (-> A ((@ box u v) A))))))
("max (u+2) 5 is not max (u+1) 5"
  (def m7 (u) (-> (Sort (max (succ (succ u)) 5)) (Sort (max (succ u) 5))) (fun ((A (Sort (max (succ (succ u)) 5)))) A)))
("Sort u is not Sort (u+1)"
  (def m7b (u) (-> (Sort u) (Type u)) (fun ((A (Sort u))) A)))
("K: a cast along n = m does not compute, for n and m are not the same"
  (theorem m8 () (forall ((n Nat) (m Nat) (e ((@ Eq 1) Nat n m)) (a Nat))
      ((@ Eq 1) Nat ((@ Eq.rec 1 1) Nat n (fun ((x Nat) (h ((@ Eq 1) Nat n x))) Nat) a m e) a))
    (fun ((n Nat) (m Nat) (e ((@ Eq 1) Nat n m)) (a Nat)) ((@ Eq.refl 1) Nat a))))
("K is for propositions: an equality in Type does not compute on a variable"
  (inductive teq () 1 (-> Nat Nat Type) (teq.refl (forall ((a Nat)) (teq a a))))
  (theorem m9 () (forall ((a Nat) (h (teq a a)) (x Nat))
      ((@ Eq 1) Nat ((@ teq.rec 1) a (fun ((b Nat) (h (teq a b))) Nat) x a h) x))
    (fun ((a Nat) (h (teq a a)) (x Nat)) ((@ Eq.refl 1) Nat x))))
("two variables are not equal"
  (theorem m10 () (forall ((a Nat) (b Nat)) ((@ Eq 1) Nat a b)) (fun ((a Nat) (b Nat)) ((@ Eq.refl 1) Nat a))))
("nor is a function applied to them"
  (theorem m11 () (forall ((f (-> Nat Nat)) (a Nat) (b Nat)) ((@ Eq 1) Nat (f a) (f b)))
    (fun ((f (-> Nat Nat)) (a Nat) (b Nat)) ((@ Eq.refl 1) Nat (f a)))))
("two functions are not equal"
  (theorem m12 () (forall ((f (-> Nat Nat)) (g (-> Nat Nat))) ((@ Eq 1) (-> Nat Nat) f g))
    (fun ((f (-> Nat Nat)) (g (-> Nat Nat))) ((@ Eq.refl 1) (-> Nat Nat) f))))
("data does not become irrelevant because a proof is about it"
  (theorem m13 () (forall ((P (-> Nat Prop)) (a Nat) (b Nat)) (-> (P a) (P b)))
    (fun ((P (-> Nat Prop)) (a Nat) (b Nat) (h (P a))) h)))
("a proof of p is not a proof of q"
  (theorem m14 () (forall ((p Prop) (q Prop)) (-> p q)) (fun ((p Prop) (q Prop) (h p)) h)))
("a type nested in another, and to the left of an arrow there: refused by Lean too"
  (inductive neg () 0 Type (neg.mk (-> ((@ List 0) (-> neg False)) neg))))
("the parameters of a recursive argument may not change"
  (inductive nest () 1 (-> Type Type) (nest.mk (forall ((A Type)) (-> (nest (-> A A)) (nest A))))))
("a constructor's parameters are the type's, in order"
  (inductive swap () 2 (-> Prop Type Type) (swap.mk (forall ((A Type) (B Prop)) (swap B A)))))
("induction must prove the case it claims to"
  (theorem m15 () (forall ((n Nat)) False)
    (fun ((n Nat)) ((@ Nat.rec 0) (fun ((n Nat)) False) True.intro (fun ((k Nat) (ih False)) ih) n))))
("fun with a body of the wrong type"
  (def m16 () (-> Nat Nat) (fun ((x Nat)) True.intro)))
("unfolding must reach the difference"
  (theorem m17 () ((@ Eq 1) Nat (Nat.mul 3 4) (Nat.add 6 7)) ((@ Eq.refl 1) Nat (Nat.mul 3 4))))
("a function type must end in a type"
  (def m18 () Prop (forall ((n Nat)) n)))
("a type of functions into Type 0 is not small"
  (def m19 () Type (-> Nat Type)))
("one may not name a recursor before its type is there"
  (inductive bad () 0 Type (bad.mk (-> ((@ bad.rec 1) (fun ((x bad)) Type)) bad))))
("the body of a function applied on the spot is checked"
  (def m20 () Nat ((fun ((x Nat)) (Nat.succ True.intro)) Nat.zero)))
("a function's result type matters"
  (def m21 () (-> (-> Nat Nat) Nat True) (fun ((f (-> Nat Nat))) f)))
("a function's argument type matters"
  (def m22 () (-> (-> Nat Nat) True Nat) (fun ((f (-> Nat Nat))) f)))
("Quot.lift computes on Quot.mk and on nothing else"
  (axiom qx () (-> Nat Nat Nat ((@ Quot 1) Nat (fun ((a Nat) (b Nat)) False))))
  (theorem m23 () ((@ Eq 1) Nat ((@ Quot.lift 1 1) Nat (fun ((a Nat) (b Nat)) False) Nat Nat.succ
                      (fun ((a Nat) (b Nat) (h False)) ((@ False.elim 0) ((@ Eq 1) Nat (Nat.succ a) (Nat.succ b)) h)) (qx 1 2 3)) 4)
    ((@ Eq.refl 1) Nat 4)))
;; Each of the next five let `False` through on a kernel with one mistake, and
;; nothing noticed, until somebody planted these mistakes.
("a definition means something else at other levels"
  (def Single (u) Prop (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b)))
  (theorem single-everywhere (u)
    (-> (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b)) (@ Single 0))
    (fun ((h (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b)))) h)))
("a function written with fun is not equal to every function"
  (theorem same-as-succ () ((@ Eq 1) (-> Nat Nat) (fun ((n Nat)) n) Nat.succ)
    ((@ Eq.refl 1) (-> Nat Nat) Nat.succ)))
("a function out of a quotient does not forget its argument"
  (def out-of-quotient () (-> Nat Nat)
    ((@ Quot.lift 1 1) Nat (fun ((a Nat) (b Nat)) False) (-> Nat Nat) (fun ((a Nat) (x Nat)) x)
      (fun ((a Nat) (b Nat) (h False)) ((@ Eq.refl 1) (-> Nat Nat) (fun ((x Nat)) x)))
      ((@ Quot.mk 1) Nat (fun ((a Nat) (b Nat)) False) 0)))
  (theorem all-the-same () ((@ Eq 1) Nat (out-of-quotient 1) (out-of-quotient 2))
    ((@ Eq.refl 1) Nat (out-of-quotient 1))))
("the body of a forall is checked: Nat is no proposition"
  (def number-as-statement () Prop (forall ((t True)) ((fun ((A Prop)) A) Nat))))
("so is what a forall ranges over: Type is no proposition"
  (def small () Type (forall ((X ((fun ((A Prop)) A) Type))) (-> X Nat))))

("let: the value is checked even if it is not used"
  (theorem m24 () True (let ((h Nat True.intro)) True.intro)))

;;;; let

("a let value of another type" (def l1 () Nat (let ((x Nat True.intro)) Nat.zero)))
("a let value of another type, never used" (theorem l2 () True (let ((x False True.intro)) True.intro)))
("a let whose type is no type" (def l3 () Nat (let ((x Nat.zero Nat.zero)) Nat.zero)))
("a wrong body" (def l4 () (-> Nat Nat) (let ((A Type Nat)) (fun ((x A)) (x x)))))
("the value is not what the type says" (theorem l5 () ((@ Eq 1) Nat 2 3) (let ((n Nat 2)) ((@ Eq.refl 1) Nat n))))
("two let variables of one type are not equal" (theorem l6 () ((@ Eq 1) Nat 1 2) (let ((a Nat 1)) (let ((b Nat 2)) ((fun ((h ((@ Eq 1) Nat a b))) h) ((@ Eq.refl 1) Nat a))))))
("two let-bound types of one sort are not equal" (def l7 () Nat (let ((A Type Nat)) (let ((B Type (-> A A))) ((fun ((x B)) Nat.zero) (Nat.succ Nat.zero))))))
("false through a let" (theorem l8 () False (let ((P Prop True)) ((fun ((h P)) h) True.intro))))

;;;; Up to 4.37 Lean let an accessibility proof make data.  From 4.38 it does not.

("no data out of an accessibility proof"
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

("a universe level is missing" (def c1 () Nat (id Nat 3)))
("a universe level too many" (def c2 () Nat ((@ id 1 1) Nat 3)))

;;;; A constructor may mention its type only at the type's own levels and
;;;; parameters, whatever computing would make of it.  Lean's kernel gives the
;;;; same verdict on each of these, asked in 4.38.0-rc2.

("the type at another parameter, where computing would drop it"
 (inductive um1 () 1 (-> Type Type) (um1.mk (forall ((A Type)) (-> (Ignore (um1 Nat)) (um1 A))))))
("the type at another level, where computing would drop it"
 (inductive um2 (u) 1 (-> (Type u) (Type u))
   (um2.mk (forall ((A (Type u))) (-> (Ignore ((@ um2 0) Nat)) ((@ um2 u) A))))))
("a parameter of the result that has to be computed first"
 (inductive um3 () 1 (-> Type Type) (um3.mk (forall ((A Type)) (-> Nat (um3 ((fun ((X Type)) X) A)))))))
("a level of the result, written another way"
 (inductive um4 (u) 1 (-> (Type u) (Type u))
   (um4.mk (forall ((A (Type u))) (-> Nat ((@ um4 (max u 0)) A))))))
("the type in the type of a parameter, where computing would drop it"
 (inductive um5 () 1 (-> Type Type)
   (um5.mk (forall ((A ((fun ((X Type)) Type) (um5 Nat)))) (-> Nat (um5 A))))))
("the type of a constructor that has to be computed first"
 (inductive um6 () 1 (-> Type Type)
   (um6.mk ((fun ((X (Type 1))) X) (forall ((A Type)) (-> Nat (um6 A)))))))
("a result that has to be computed first"
 (inductive um7 () 1 (-> Type Type)
   (um7.mk (forall ((A Type)) (-> Nat ((fun ((X Type)) X) (um7 A)))))))
;; To find the parameters Lean's kernel counts binders, and Z has the number that
;; it expects of A.  Ours wants no mention in the type of a parameter at all.
("Lean accepts it: the type in the type of a parameter, at a variable that counts as the parameter"
 (inductive um8 () 1 (-> Type Type)
   (um8.mk (forall ((A ((fun ((X Type)) Type) ((fun ((Z Type)) (um8 Z)) Nat)))) (-> Nat (um8 A))))))

;;;; Each of these notices a mistake in the kernel that nothing above notices.
;;;; Somebody replaced every condition in it by "yes" and by "no", one at a time.

;; Levels.  Each pair is the same for u = 0, and for most other numbers it is not.
("max u 1 is not max u 2"
  (def n1 (u) (-> (Sort (max u 1)) (Sort (max u 2))) (fun ((A (Sort (max u 1)))) A)))
("imax 2 u is not u"
  (def n2 (u) (-> (Sort (imax 2 u)) (Sort u)) (fun ((A (Sort (imax 2 u)))) A)))
("a field of type Sort (imax 3 u) is too large for Sort (u+1)"
  (inductive n3 (u) 1 (-> (Sort (imax 3 u)) (Sort (succ u)))
    (n3.mk (forall ((A (Sort (imax 3 u)))) (-> A ((@ n3 u) A))))))
("an undeclared universe parameter, on the left side of a max"
  (axiom n4 (u) (Sort (max v 1))))
("an undeclared universe parameter, in the proof and not in the theorem"
  (theorem n5 () True ((fun ((A (Sort (succ v)))) True.intro) (Sort v))))
("an undeclared universe parameter, in the type of an inductive type"
  (inductive n6 () 0 (Sort (succ v))))
("an undeclared universe parameter, as the second level of a constant"
  (axiom two-levels (u v) Type)
  (axiom n7 (u) (@ two-levels u v)))
("the second level of a constant matters too"
  (axiom at-1 (u) (@ two-levels u 1))
  (def n8 (u) (@ two-levels u 2) (@ at-1 u)))
;; Declarations.
("an inductive type may not take the name of a definition"
  (def taken-too () Nat Nat.zero)
  (inductive taken-too () 0 Type))
;; Where the type being defined may be mentioned.
("the type to the left of an arrow: in the type of a let"
  (inductive n9 () 0 Type (n9.mk (forall ((x n9)) (-> (-> (let ((y n9 x)) Nat) Nat) n9)))))
("the type to the left of an arrow: in the value of a let"
  (inductive n10 () 0 Type (n10.mk (-> (-> (let ((X Type n10)) Nat) Nat) n10))))
("the type to the left of an arrow: in the body of a let"
  (inductive n11 () 0 Type (n11.mk (-> (-> (let ((n Nat Nat.zero)) n11) Nat) n11))))
("the type at its own first parameter, twice"
  (inductive n12 () 2 (-> Type Type Type)
    (n12.mk (forall ((A Type) (B Type)) (-> (n12 A A) (n12 A B))))))
("the type at its own parameters, exchanged"
  (inductive n13 () 2 (-> Type Type Type)
    (n13.mk (forall ((A Type) (B Type)) (-> (n13 B A) (n13 A B))))))
("the type at another parameter, inside a function that is applied"
  (inductive n14 () 1 (-> Type Type)
    (n14.mk (forall ((A Type)) (-> ((fun ((n Nat)) (Ignore (n14 Nat))) Nat.zero) (n14 A))))))
("the type at another parameter, in the value of a let"
  (inductive n19 () 1 (-> Type Type)
    (n19.mk (forall ((A Type)) (-> (Ignore (let ((X Type (n19 Nat))) Nat)) (n19 A))))))
("the type at another parameter, in the body of a let"
  (inductive n20 () 1 (-> Type Type)
    (n20.mk (forall ((A Type)) (-> (Ignore (let ((n Nat Nat.zero)) (n20 Nat))) (n20 A))))))
("the type may not occur in its own second index"
  (inductive n15 () 0 (-> Nat Prop Prop) (n15.mk (n15 Nat.zero (n15 Nat.zero True)))))
;; Data out of proofs.
("since Lean 4.38: data out of a type with an index, only if it is never a proposition"
  (inductive at-zero (u) 0 (-> Nat (Sort u)) (at-zero.mk ((@ at-zero u) Nat.zero)))
  (def n16 (u) (forall ((n Nat)) (-> ((@ at-zero u) n) Nat))
    (fun ((n Nat) (h ((@ at-zero u) n)))
      ((@ at-zero.rec 1 u) (fun ((n Nat) (h ((@ at-zero u) n))) Nat) Nat.zero n h))))
("since Lean 4.38: a proposition with an index and a field gives no data"
  (inductive if-true () 0 (-> Nat Prop) (if-true.mk (-> True (if-true Nat.zero))))
  (def n17 () (forall ((n Nat)) (-> (if-true n) Nat))
    (fun ((n Nat) (h (if-true n)))
      ((@ if-true.rec 1) (fun ((n Nat) (h (if-true n))) Nat) (fun ((t True)) Nat.zero) n h))))
;; Neither kernel computes this proof.  But Lean's knows that a pair is the pair of
;; its halves, and takes it apart all the same.  Ours waits until a pair stands there.
("Lean accepts it: data out of a pair of proofs that is not written as a pair"
  (def pair-of-truths () (And True True) (And.intro True True True.intro True.intro))
  (theorem n18 () ((@ Eq 1) Nat (one-of pair-of-truths) 1) ((@ Eq.refl 1) Nat 1)))
;; Nothing tells two values of such a type apart, and Lean's kernel takes any two of
;; them for equal without a proof: always if there is no field, and since 4.38 also if
;; each field is a proof or again such a value.  Here one proves it by cases.
("Lean accepts it: any two values of a type with one constructor and no fields"
  (inductive unit () 0 Type (unit.mk unit))
  (theorem units () (forall ((a unit) (b unit)) ((@ Eq 1) unit a b))
    (fun ((a unit) (b unit)) ((@ Eq.refl 1) unit a))))
("Lean accepts it: any two values of a type whose only field is a proof"
  (inductive proved () 0 Type (proved.mk (-> True proved)))
  (theorem proveds () (forall ((a proved) (b proved)) ((@ Eq 1) proved a b))
    (fun ((a proved) (b proved)) ((@ Eq.refl 1) proved a))))
