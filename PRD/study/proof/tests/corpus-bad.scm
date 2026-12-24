;; Each entry: (why  good-declaration ...  bad-declaration).  All but the last
;; must be accepted, and the last refused.  Loaded on top of corpus-good.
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
("quot.lift needs a function that respects the relation"
  (def bad-lift () (-> ((@ Quot 1) Nat (fun ((a Nat) (b Nat)) True)) Nat)
    ((@ Quot.lift 1 1) Nat (fun ((a Nat) (b Nat)) True) Nat (fun ((n Nat)) n) (fun ((a Nat) (b Nat) (h True)) ((@ Eq.refl 1) Nat a)))))
("applied, but not a function"
  (def bad-app () Nat (Nat.zero Nat.zero)))
("an argument of the wrong type"
  (def bad-arg () Nat (Nat.succ True.intro)))
("a name must be a symbol"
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
("true in Lean, not supported here: a type nested in another type"
  (inductive tree () 0 Type (tree.node (-> ((@ List 0) tree) tree))))
("a proposition with an index has no recursor into data, unless it is like equality"
  (inductive even () 0 (-> Nat Prop) (even.zero (even Nat.zero))
    (even.step (forall ((n Nat)) (-> (even n) (even (Nat.succ (Nat.succ n)))))))
  (def bad-half () (forall ((n Nat)) (-> (even n) Nat))
    (fun ((n Nat) (h (even n)))
      ((@ even.rec 1) (fun ((i Nat) (x (even i))) Nat) Nat.zero (fun ((k Nat) (e (even k)) (ih Nat)) (Nat.succ ih)) n h))))
("since Lean 4.38: Acc has no recursor into data"
  (inductive reach () 0 (-> Nat Prop)
    (reach.intro (forall ((n Nat)) (-> (forall ((m Nat)) (-> ((@ Eq 1) Nat (Nat.succ m) n) (reach m))) (reach n)))))
  (def bad-fix () (-> (reach Nat.zero) Nat)
    (fun ((h (reach Nat.zero)))
      ((@ reach.rec 1) (fun ((i Nat) (x (reach i))) Nat)
        (fun ((n Nat) (f (forall ((m Nat)) (-> ((@ Eq 1) Nat (Nat.succ m) n) (reach m))))
              (ih (forall ((m Nat)) (-> ((@ Eq 1) Nat (Nat.succ m) n) Nat)))) Nat.zero) Nat.zero h))))
