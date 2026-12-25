;; Why each guard of `(patina proof)`'s kernel is there.
;;
;; Each entry is (guard "what goes wrong without it" (name reason) declaration ...)
;; and starts from an empty environment.  The kernel refuses the declaration of
;; that name for that reason.  With that one guard taken out it accepts all of them,
;; and the last is a theorem of type `False` that rests on no axiom, but for entry 14,
;; which says so.  (Two guards are held up by a second one, the check of the
;; recursor that the kernel has made, and there that one has to go as well.)
;; scripts/proof/check_kernel.py tries all of them.

(import (scheme base) (scheme cxr) (patina proof kernel) (patina proof core) (srfi 64))

(test-begin "proof paradoxes")

(define paradoxes '(
;; 1. Type : Type.  Hurkens' short form (1995) of Girard's paradox (1972).
;; U is a type of "sets of sets of itself"; Omega is the set of everything that
;; is in all closed properties.  Nothing here is an inductive type but `False`.
(type-in-type "Type is a member of itself: Hurkens' paradox"
  (U "(kernel) type mismatch:")
  (inductive False () 0 Prop)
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

;; 2. The same term, when a function type lives where its result lives even if
;; the result is data (only Prop may do that).  This is Girard's System U-.
(impredicative-type "quantifying over all types gives a type of the same size"
  (U "(kernel) type mismatch:")
  . type-in-type)

;; 3. A constructor field in too large a universe.  Russell's paradox (1901): a
;; set is a family of sets indexed by any type, so there is a set of all the
;; sets that are not members of themselves.
(field-universe "a small type with a large type inside it: Russell's paradox"
  (set "(kernel) constructor field is in too large a universe")
  (inductive False () 0 Prop)
  (def Not () (-> Prop Prop) (fun ((p Prop)) (-> p False)))
  (inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
    (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
  (inductive Exists (u) 2 (forall ((A (Sort u))) (-> (-> A Prop) Prop))
    (Exists.intro (forall ((A (Sort u)) (P (-> A Prop)) (w A)) (-> (P w) ((@ Exists u) A P)))))
  (inductive set () 0 Type (set.mk (forall ((I Type)) (-> (-> I set) set))))
  (def member () (-> set set Prop)
    (fun ((x set) (y set))
      ((@ set.rec 1) (fun ((s set)) Prop)
        (fun ((I Type) (f (-> I set)) (ih (-> I Prop)))
          ((@ Exists 1) I (fun ((i I)) ((@ Eq 1) set (f i) x)))) y)))
  (inductive outsider () 0 Type
    (outsider.mk (forall ((x set)) (-> (Not (member x x)) outsider))))
  (def outsider.set () (-> outsider set)
    (fun ((o outsider)) ((@ outsider.rec 1) (fun ((o outsider)) set) (fun ((x set) (h (Not (member x x)))) x) o)))
  (theorem outsider.out () (forall ((o outsider)) (Not (member (outsider.set o) (outsider.set o))))
    (fun ((o outsider))
      ((@ outsider.rec 0) (fun ((o outsider)) (Not (member (outsider.set o) (outsider.set o))))
        (fun ((x set) (h (Not (member x x)))) h) o)))
  (def R () set (set.mk outsider outsider.set))
  (theorem R-is-not-in-R () (Not (member R R))
    (fun ((h (member R R)))
      ((@ Exists.rec 1) outsider (fun ((o outsider)) ((@ Eq 1) set (outsider.set o) R))
        (fun ((x (member R R))) False)
        (fun ((o outsider) (e ((@ Eq 1) set (outsider.set o) R)))
          ((@ Eq.rec 0 1) set (outsider.set o)
            (fun ((y set) (e ((@ Eq 1) set (outsider.set o) y))) (Not (member y y)))
            (outsider.out o) R e h))
        h)))
  (theorem paradox () False
    (R-is-not-in-R
      ((@ Exists.intro 1) outsider (fun ((o outsider)) ((@ Eq 1) set (outsider.set o) R))
        (outsider.mk R R-is-not-in-R) ((@ Eq.refl 1) set R)))))

;; 4. The type to the left of an arrow in its own constructor.  Curry's paradox:
;; `bad` is the proposition "bad implies False".
(positivity "a type of functions out of itself: Curry's paradox"
  (bad "(kernel) the type occurs to the left of an arrow")
  (inductive False () 0 Prop)
  (inductive bad () 0 Type (bad.mk (-> (-> bad False) bad)))
  (theorem no-bad () (-> bad False)
    (fun ((b bad)) ((@ bad.rec 0) (fun ((x bad)) (-> bad False)) (fun ((f (-> bad False))) f) b b)))
  (theorem paradox () False (no-bad (bad.mk no-bad))))

;; The same without any `False` in the type.  A field that is a function from the
;; type to itself looks harmless, but its induction hypothesis says too much: what
;; is to be shown holds for f x, whatever x is.
(positivity "a type of functions from itself to itself: its induction hypothesis"
  (fn "(kernel) the type occurs to the left of an arrow")
  (inductive False () 0 Prop)
  (inductive fn () 0 Type (fn.mk (-> (-> fn fn) fn)))
  (theorem paradox () False
    ((@ fn.rec 0) (fun ((x fn)) False)
      (fun ((f (-> fn fn)) (ih (forall ((x fn)) False))) (ih (fn.mk f)))
      (fn.mk (fun ((x fn)) x)))))

;; 5. The same guard, two arrows deep: `cp` occurs positively, but not strictly.
;; Coquand and Paulin (1988).  Without strictness a type can contain a copy of
;; the predicates on its predicates, which is Cantor's theorem upside down.
(positivity "to the left of an arrow twice is no better: Coquand and Paulin's paradox"
  (cp "(kernel) the type occurs to the left of an arrow")
  (inductive False () 0 Prop)
  (def Not () (-> Prop Prop) (fun ((p Prop)) (-> p False)))
  (inductive And () 2 (-> Prop Prop Prop)
    (And.intro (forall ((p Prop) (q Prop)) (-> p q (And p q)))))
  (inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
    (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
  (theorem Eq.symm (u) (forall ((A (Sort u)) (a A) (b A)) (-> ((@ Eq u) A a b) ((@ Eq u) A b a)))
    (fun ((A (Sort u)) (a A) (b A) (h ((@ Eq u) A a b)))
      ((@ Eq.rec 0 u) A a (fun ((x A) (e ((@ Eq u) A a x))) ((@ Eq u) A x a)) ((@ Eq.refl u) A a) b h)))
  (inductive Exists (u) 2 (forall ((A (Sort u))) (-> (-> A Prop) Prop))
    (Exists.intro (forall ((A (Sort u)) (P (-> A Prop)) (w A)) (-> (P w) ((@ Exists u) A P)))))
  (inductive cp () 0 Type (cp.mk (-> (-> (-> cp Prop) Prop) cp)))
  (def cp.out () (-> cp (-> cp Prop) Prop)
    (fun ((x cp)) ((@ cp.rec 1) (fun ((y cp)) (-> (-> cp Prop) Prop)) (fun ((f (-> (-> cp Prop) Prop))) f) x)))
  ;; a predicate, as the element that holds exactly that predicate
  (def one () (-> (-> cp Prop) cp)
    (fun ((P (-> cp Prop))) (cp.mk (fun ((Q (-> cp Prop))) ((@ Eq 1) (-> cp Prop) P Q)))))
  (theorem one-is-injective ()
    (forall ((P (-> cp Prop)) (Q (-> cp Prop)))
      (-> ((@ Eq 1) cp (one P) (one Q)) ((@ Eq 1) (-> cp Prop) P Q)))
    (fun ((P (-> cp Prop)) (Q (-> cp Prop)) (h ((@ Eq 1) cp (one P) (one Q))))
      ((@ Eq.rec 0 1) cp (one Q) (fun ((y cp) (e ((@ Eq 1) cp (one Q) y))) (cp.out y Q))
        ((@ Eq.refl 1) (-> cp Prop) Q) (one P) ((@ Eq.symm 1) cp (one P) (one Q) h))))
  (def russell () (-> cp Prop)
    (fun ((x cp)) ((@ Exists 1) (-> cp Prop) (fun ((P (-> cp Prop))) (And ((@ Eq 1) cp (one P) x) (Not (P x)))))))
  (theorem no () (Not (russell (one russell)))
    (fun ((r (russell (one russell))))
      ((@ Exists.rec 1) (-> cp Prop)
        (fun ((P (-> cp Prop))) (And ((@ Eq 1) cp (one P) (one russell)) (Not (P (one russell)))))
        (fun ((x (russell (one russell)))) False)
        (fun ((P (-> cp Prop)) (h (And ((@ Eq 1) cp (one P) (one russell)) (Not (P (one russell))))))
          ((@ And.rec 0) ((@ Eq 1) cp (one P) (one russell)) (Not (P (one russell)))
            (fun ((x (And ((@ Eq 1) cp (one P) (one russell)) (Not (P (one russell)))))) False)
            (fun ((e ((@ Eq 1) cp (one P) (one russell))) (n (Not (P (one russell)))))
              (n ((@ Eq.rec 0 1) (-> cp Prop) russell
                   (fun ((S (-> cp Prop)) (e ((@ Eq 1) (-> cp Prop) russell S))) (S (one russell)))
                   r P ((@ Eq.symm 1) (-> cp Prop) P russell (one-is-injective P russell e)))))
            h))
        r)))
  (theorem paradox () False
    (no ((@ Exists.intro 1) (-> cp Prop)
          (fun ((P (-> cp Prop))) (And ((@ Eq 1) cp (one P) (one russell)) (Not (P (one russell)))))
          russell
          (And.intro ((@ Eq 1) cp (one russell) (one russell)) (Not (russell (one russell)))
            ((@ Eq.refl 1) cp (one russell)) no)))))

;; 6. A recursor into data for a proposition with two constructors.  The two
;; proofs are equal (proof irrelevance), so what is computed from them is too.
(large-elimination "data out of the proof of a disjunction, against proof irrelevance"
  (came-from-the-left "(kernel) wrong number of universe levels")
  (inductive False () 0 Prop)
  (inductive True () 0 Prop (True.intro True))
  (inductive Or () 2 (-> Prop Prop Prop)
    (Or.inl (forall ((p Prop) (q Prop)) (-> p (Or p q))))
    (Or.inr (forall ((p Prop) (q Prop)) (-> q (Or p q)))))
  (def came-from-the-left () (-> (Or True True) Prop)
    (fun ((h (Or True True)))
      ((@ Or.rec 1) True True (fun ((x (Or True True))) Prop) (fun ((a True)) True) (fun ((b True)) False) h)))
  (theorem left-did () (came-from-the-left (Or.inl True True True.intro)) True.intro)
  (theorem right-did () (came-from-the-left (Or.inr True True True.intro)) left-did)
  (theorem paradox () False right-did))

;; 7. The same guard, one constructor whose field is data: a proof that some
;; proposition exists would remember which.
(large-elimination "the witness taken out of a proof of existence"
  (which "(kernel) wrong number of universe levels")
  (inductive False () 0 Prop)
  (inductive True () 0 Prop (True.intro True))
  (inductive some () 0 Prop (some.intro (-> Prop some)))
  (def which () (-> some Prop)
    (fun ((s some)) ((@ some.rec 1) (fun ((x some)) Prop) (fun ((p Prop)) p) s)))
  (theorem it-was-true () (which (some.intro True)) True.intro)
  (theorem it-was-false () (which (some.intro False)) it-was-true)
  (theorem paradox () False it-was-false))

;; 8. Proof irrelevance for things that are not proofs.  `True` and `False` are
;; both of type Prop; that must not make them equal.
(proof-irrelevance "two things of one type are equal only when they are proofs"
  (paradox "(kernel) type mismatch:")
  (inductive False () 0 Prop)
  (inductive True () 0 Prop (True.intro True))
  (theorem paradox () False True.intro))

;; 9. The type in the index of its own constructor (lean4#2125; the Lean
;; version uses choice).  Here `liar Q` holds for one Q only, the
;; Q that says "liar holds for something that is not so".
(own-index "the type in its own index: the liar"
  (liar "(kernel) constructor does not make its own type")
  (inductive False () 0 Prop)
  (def Not () (-> Prop Prop) (fun ((p Prop)) (-> p False)))
  (inductive And () 2 (-> Prop Prop Prop)
    (And.intro (forall ((p Prop) (q Prop)) (-> p q (And p q)))))
  (inductive Exists (u) 2 (forall ((A (Sort u))) (-> (-> A Prop) Prop))
    (Exists.intro (forall ((A (Sort u)) (P (-> A Prop)) (w A)) (-> (P w) ((@ Exists u) A P)))))
  (inductive liar () 0 (-> Prop Prop)
    (liar.mk (liar ((@ Exists 1) Prop (fun ((Q Prop)) (And (liar Q) (Not Q)))))))
  (def P () Prop ((@ Exists 1) Prop (fun ((Q Prop)) (And (liar Q) (Not Q)))))
  (theorem not-P () (Not P)
    (fun ((p P))
      ((@ Exists.rec 1) Prop (fun ((Q Prop)) (And (liar Q) (Not Q))) (fun ((x P)) False)
        (fun ((Q Prop) (h (And (liar Q) (Not Q))))
          ((@ And.rec 0) (liar Q) (Not Q) (fun ((x (And (liar Q) (Not Q)))) False)
            (fun ((l (liar Q)) (n (Not Q)))
              ((@ liar.rec 0) (fun ((i Prop) (l (liar i))) (Not (Not i))) (fun ((n (Not P))) (n p)) Q l n))
            h))
        p)))
  (theorem paradox () False
    (not-P ((@ Exists.intro 1) Prop (fun ((Q Prop)) (And (liar Q) (Not Q))) P
             (And.intro (liar P) (Not P) liar.mk not-P)))))

;; 10. A parameter that is not the same in the result.  The recursor believes
;; what the type says about its parameter, and the constructor lied.
(parameters "a constructor that changes the type's parameter"
  (holds "(kernel) the type occurs at parameters other than its own")
  (inductive False () 0 Prop)
  (inductive True () 0 Prop (True.intro True))
  (inductive holds () 1 (-> Prop Prop) (holds.mk (forall ((p Prop)) (-> p (holds False)))))
  (theorem paradox () False
    ((@ holds.rec 0) False (fun ((x (holds False))) False) (fun ((h False)) h) (holds.mk True True.intro))))

;; 11. A constructor that makes something else is an axiom in disguise.
(own-type "a constructor of another type"
  (bad "(kernel) constructor does not make its own type")
  (inductive False () 0 Prop)
  (inductive bad () 0 Type (bad.mk False))
  (theorem paradox () False bad.mk))

;; 12. A universe parameter nobody declared.  `somewhere` has no parameters, so
;; its u is never replaced; inside another declaration it means that one's u.
(undeclared-universe "a universe parameter that is not declared means whatever is around it"
  (somewhere "(kernel) undeclared universe parameter")
  (inductive False () 0 Prop)
  (inductive True () 0 Prop (True.intro True))
  (inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
    (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
  (def all-equal (u) Prop (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b)))
  (def somewhere () Prop (@ all-equal u))
  (theorem in (u) (-> (@ all-equal u) somewhere) (fun ((h (@ all-equal u))) h))
  (theorem out (u) (-> somewhere (@ all-equal u)) (fun ((h somewhere)) h))
  (theorem all-proofs-are-equal () (@ all-equal 0) (fun ((A Prop) (a A) (b A)) ((@ Eq.refl 0) A a)))
  (theorem all-propositions-are-equal () ((@ Eq 1) Prop True False)
    ((@ out 1) ((@ in 0) all-proofs-are-equal) Prop True False))
  (theorem paradox () False
    ((@ Eq.rec 0 1) Prop True (fun ((X Prop) (e ((@ Eq 1) Prop True X))) X) True.intro False all-propositions-are-equal)))

;; 13. One name, two meanings.
(declared-twice "a name declared again after it was used"
  (P "(kernel) already declared")
  (inductive False () 0 Prop)
  (inductive True () 0 Prop (True.intro True))
  (def P () Prop True)
  (theorem P-holds () P True.intro)
  (def P () Prop False)
  (theorem paradox () False P-holds))

;; 14. Quotients over a relation called `Eq` that is not equality.  `same` is the
;; real one, and the axiom is Lean's Quot.sound with `same` in the place of Eq:
;; this entry rests on that axiom, which is true of real quotients.
(standard-equality "Quot.lift asks for a proof of the wrong equality"
  (quotient "(kernel) quotients need the standard equality")
  (inductive False () 0 Prop)
  (inductive True () 0 Prop (True.intro True))
  (inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
    (Eq.refl (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b))))
  (quotient)
  (inductive same (u) 2 (forall ((A (Sort u))) (-> A A Prop))
    (same.refl (forall ((A (Sort u)) (a A)) ((@ same u) A a a))))
  (axiom Quot.sound (u) (forall ((A (Sort u)) (r (-> A A Prop)) (a A) (b A))
    (-> (r a b) ((@ same (max 1 u)) ((@ Quot u) A r) ((@ Quot.mk u) A r a) ((@ Quot.mk u) A r b)))))
  (def anything () (-> Prop Prop Prop) (fun ((p Prop) (q Prop)) True))
  (def value () (-> ((@ Quot 1) Prop anything) Prop)
    ((@ Quot.lift 1 1) Prop anything Prop (fun ((p Prop)) p)
      (fun ((p Prop) (q Prop) (h True)) ((@ Eq.refl 1) Prop p q))))
  (theorem paradox () False
    ((@ same.rec 0 1) ((@ Quot 1) Prop anything) ((@ Quot.mk 1) Prop anything True)
      (fun ((q ((@ Quot 1) Prop anything))
            (e ((@ same 1) ((@ Quot 1) Prop anything) ((@ Quot.mk 1) Prop anything True) q))) (value q))
      True.intro ((@ Quot.mk 1) Prop anything False)
      ((@ Quot.sound 1) Prop anything True False True.intro))))

;; 15. A number written in one piece is a `Nat`, so `Nat` must be what everybody means by it.
(standard-numbers "a number is an element of whatever is called Nat"
  (paradox "(kernel) numbers need the standard natural numbers")
  (inductive False () 0 Prop)
  (def Nat () Prop False)
  (theorem paradox () False (lit 0)))

;; 16. Taking a field out of a proof, if the field is no proof: entry 7 without a recursor.
(projection "a proof that some proposition exists tells which"
  (which "(kernel) no such field")
  (inductive False () 0 Prop)
  (inductive True () 0 Prop (True.intro True))
  (inductive some () 0 Prop (some.mk (-> Prop some)))
  (def which () (-> some Prop) (fun ((s some)) (proj some 0 s)))
  (theorem because-the-proofs-are-equal () (which (some.mk False))
    ((fun ((x (which (some.mk True)))) x) True.intro))
  (theorem paradox () False because-the-proofs-are-equal))

;; 17. Any two values of a type are equal if there is nothing in them that could differ.
;; In a box with a proposition there is.
(one-element "two boxes with something in them are equal, whatever it is"
  (all-alike "(kernel) type mismatch:")
  (inductive False () 0 Prop)
  (inductive True () 0 Prop (True.intro True))
  (inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
    (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
  (inductive box () 0 (Type 1) (box.mk (-> Prop box)))
  (theorem all-alike () (forall ((a box) (b box)) ((@ Eq 2) box a b))
    (fun ((a box) (b box)) ((@ Eq.refl 2) box a)))
  (theorem paradox () False
    ((@ Eq.rec 0 2) box (box.mk True) (fun ((b box) (e ((@ Eq 2) box (box.mk True) b))) (proj box 0 b))
      True.intro (box.mk False) (all-alike (box.mk True) (box.mk False)))))

;; 18. Whoever writes a type into a file may say what it can do.  This is entry 6, claimed.
(claimed-features "a type that says of itself that data can be made from its proofs"
  (coin "(kernel) the type may not have this feature")
  (inductive False () 0 Prop)
  (inductive True () 0 Prop (True.intro True))
  (claims (large-elimination) (inductive coin () 0 Prop (heads coin) (tails coin)))
  (def side () (-> coin Prop) ((@ coin.rec 1) (fun ((c coin)) Prop) True False))
  (theorem because-the-sides-are-equal () (side tails) ((fun ((x (side heads))) x) True.intro))
  (theorem paradox () False because-the-sides-are-equal))
))

;; What comes after the reason: declarations, or the guard whose entry has them.
(define (declarations entry)
  (let ((ds (cdddr entry)))
    (if (symbol? ds) (declarations (assq ds paradoxes)) ds)))

(define (name-of d)
  (cond ((null? (cdr d)) (car d)) ((eq? (car d) 'claims) (name-of (caddr d))) (else (cadr d))))

;; The name and the reason of what is refused, or `proved`.
(define (outcome entry)
  (let ((env (make-environment)))
    (let loop ((ds (declarations entry)))
      (if (null? ds)
          'proved
          (or (guard (e ((error-object? e) (list (name-of (car ds)) (error-object-message e))))
                (run-core env (car ds))
                #f)
              (loop (cdr ds)))))))

(for-each (lambda (entry) (test-equal (cadr entry) (caddr entry) (outcome entry))) paradoxes)

(test-end)
