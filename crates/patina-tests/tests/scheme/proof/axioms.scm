;; What a theorem of `(patina proof)` rests on.
;;
;; Lean's library has three axioms, and this file proves the two theorems that are
;; most often taken for axioms: functions that agree everywhere are equal, from
;; `Quot.sound` alone, and every proposition holds or does not, from all three.
;; Everything is written out in full, as in check.scm.

(import (scheme base) (scheme cxr) (patina proof kernel) (patina proof core) (srfi 64))

(test-begin "proof axioms")

(define-syntax outcome
  (syntax-rules ()
    ((_ body) (guard (e ((error-object? e) (error-object-message e))) body))))
(define env (make-environment))

(define library '(
(inductive True () 0 Prop (True.intro True))
(inductive False () 0 Prop)
(def Not () (-> Prop Prop) (fun ((p Prop)) (-> p False)))
(inductive And () 2 (-> Prop Prop Prop)
  (And.intro (forall ((p Prop) (q Prop)) (-> p q (And p q)))))
(def Iff () (-> Prop Prop Prop) (fun ((p Prop) (q Prop)) (And (-> p q) (-> q p))))
(inductive Or () 2 (-> Prop Prop Prop)
  (Or.inl (forall ((p Prop) (q Prop)) (-> p (Or p q))))
  (Or.inr (forall ((p Prop) (q Prop)) (-> q (Or p q)))))
(inductive Exists (u) 2 (forall ((A (Sort u))) (-> (-> A Prop) Prop))
  (Exists.intro (forall ((A (Sort u)) (P (-> A Prop)) (w A)) (-> (P w) ((@ Exists u) A P)))))
(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
  (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
(theorem Eq.subst (u)
  (forall ((A (Sort u)) (P (-> A Prop)) (a A) (b A)) (-> ((@ Eq u) A a b) (P a) (P b)))
  (fun ((A (Sort u)) (P (-> A Prop)) (a A) (b A) (h ((@ Eq u) A a b)) (x (P a)))
    ((@ Eq.rec 0 u) A a (fun ((y A) (e ((@ Eq u) A a y))) (P y)) x b h)))
(theorem Eq.symm (u) (forall ((A (Sort u)) (a A) (b A)) (-> ((@ Eq u) A a b) ((@ Eq u) A b a)))
  (fun ((A (Sort u)) (a A) (b A) (h ((@ Eq u) A a b)))
    ((@ Eq.subst u) A (fun ((x A)) ((@ Eq u) A x a)) a b h ((@ Eq.refl u) A a))))
(theorem Eq.trans (u)
  (forall ((A (Sort u)) (a A) (b A) (c A)) (-> ((@ Eq u) A a b) ((@ Eq u) A b c) ((@ Eq u) A a c)))
  (fun ((A (Sort u)) (a A) (b A) (c A) (h ((@ Eq u) A a b)) (k ((@ Eq u) A b c)))
    ((@ Eq.subst u) A (fun ((x A)) ((@ Eq u) A a x)) b c k h)))
(theorem congrArg (u v)
  (forall ((A (Sort u)) (B (Sort v)) (f (-> A B)) (a A) (b A))
    (-> ((@ Eq u) A a b) ((@ Eq v) B (f a) (f b))))
  (fun ((A (Sort u)) (B (Sort v)) (f (-> A B)) (a A) (b A) (h ((@ Eq u) A a b)))
    ((@ Eq.subst u) A (fun ((x A)) ((@ Eq v) B (f a) (f x))) a b h ((@ Eq.refl v) B (f a)))))

;; ---- Functions that agree everywhere are equal

(quotient)
(axiom Quot.sound (u)
  (forall ((A (Sort u)) (r (-> A A Prop)) (a A) (b A))
    (-> (r a b) ((@ Eq (max 1 u)) ((@ Quot u) A r) ((@ Quot.mk u) A r a) ((@ Quot.mk u) A r b)))))
;; "f and g agree everywhere" is a relation, so divide the functions by it.  A class
;; of functions can still be called, since its members agree.
(def Agree (u v) (forall ((A (Sort u)) (B (Sort v))) (-> (-> A B) (-> A B) Prop))
  (fun ((A (Sort u)) (B (Sort v)) (f (-> A B)) (g (-> A B))) (forall ((x A)) ((@ Eq v) B (f x) (g x)))))
(def call-class (u v)
  (forall ((A (Sort u)) (B (Sort v))) (-> ((@ Quot (imax u v)) (-> A B) ((@ Agree u v) A B)) A B))
  (fun ((A (Sort u)) (B (Sort v)) (c ((@ Quot (imax u v)) (-> A B) ((@ Agree u v) A B))) (x A))
    ((@ Quot.lift (imax u v) v) (-> A B) ((@ Agree u v) A B) B (fun ((f (-> A B))) (f x))
      (fun ((f (-> A B)) (g (-> A B)) (h ((@ Agree u v) A B f g))) (h x)) c)))
;; The classes of f and g are equal, and calling the class of f is calling f.
(theorem funext (u v)
  (forall ((A (Sort u)) (B (Sort v)) (f (-> A B)) (g (-> A B)))
    (-> (forall ((x A)) ((@ Eq v) B (f x) (g x))) ((@ Eq (imax u v)) (-> A B) f g)))
  (fun ((A (Sort u)) (B (Sort v)) (f (-> A B)) (g (-> A B)) (h (forall ((x A)) ((@ Eq v) B (f x) (g x)))))
    ((@ congrArg (max 1 (imax u v)) (imax u v))
      ((@ Quot (imax u v)) (-> A B) ((@ Agree u v) A B)) (-> A B) ((@ call-class u v) A B)
      ((@ Quot.mk (imax u v)) (-> A B) ((@ Agree u v) A B) f)
      ((@ Quot.mk (imax u v)) (-> A B) ((@ Agree u v) A B) g)
      ((@ Quot.sound (imax u v)) (-> A B) ((@ Agree u v) A B) f g h))))

;; ---- Every proposition holds or does not (Diaconescu 1975)

(axiom propext () (forall ((p Prop) (q Prop)) (-> (Iff p q) ((@ Eq 1) Prop p q))))
(inductive Nonempty (u) 1 (-> (Sort u) Prop)
  (Nonempty.intro (forall ((A (Sort u))) (-> A ((@ Nonempty u) A)))))
(axiom Classical.choice (u) (forall ((A (Sort u))) (-> ((@ Nonempty u) A) A)))
;; A value together with a proof that it has the property P.
(inductive Subtype (u) 2 (forall ((A (Sort u))) (-> (-> A Prop) (Sort (max 1 u))))
  (Subtype.mk (forall ((A (Sort u)) (P (-> A Prop)) (val A)) (-> (P val) ((@ Subtype u) A P)))))
(def Subtype.val (u) (forall ((A (Sort u)) (P (-> A Prop))) (-> ((@ Subtype u) A P) A))
  (fun ((A (Sort u)) (P (-> A Prop)) (s ((@ Subtype u) A P)))
    ((@ Subtype.rec u u) A P (fun ((t ((@ Subtype u) A P))) A) (fun ((val A) (h (P val))) val) s)))
(theorem Subtype.property (u)
  (forall ((A (Sort u)) (P (-> A Prop)) (s ((@ Subtype u) A P))) (P ((@ Subtype.val u) A P s)))
  (fun ((A (Sort u)) (P (-> A Prop)) (s ((@ Subtype u) A P)))
    ((@ Subtype.rec 0 u) A P (fun ((t ((@ Subtype u) A P))) (P ((@ Subtype.val u) A P t)))
      (fun ((val A) (h (P val))) h) s)))
;; Something with the property P, given only that there is one.
(def description (u) (forall ((A (Sort u)) (P (-> A Prop))) (-> ((@ Exists u) A P) ((@ Subtype u) A P)))
  (fun ((A (Sort u)) (P (-> A Prop)) (h ((@ Exists u) A P)))
    ((@ Classical.choice (max 1 u)) ((@ Subtype u) A P)
      ((@ Exists.rec u) A P (fun ((t ((@ Exists u) A P))) ((@ Nonempty (max 1 u)) ((@ Subtype u) A P)))
        (fun ((w A) (hw (P w)))
          ((@ Nonempty.intro (max 1 u)) ((@ Subtype u) A P) ((@ Subtype.mk u) A P w hw)))
        h))))
(def choose (u) (forall ((A (Sort u)) (P (-> A Prop))) (-> ((@ Exists u) A P) A))
  (fun ((A (Sort u)) (P (-> A Prop)) (h ((@ Exists u) A P)))
    ((@ Subtype.val u) A P ((@ description u) A P h))))
(theorem choose-spec (u)
  (forall ((A (Sort u)) (P (-> A Prop)) (h ((@ Exists u) A P))) (P ((@ choose u) A P h)))
  (fun ((A (Sort u)) (P (-> A Prop)) (h ((@ Exists u) A P)))
    ((@ Subtype.property u) A P ((@ description u) A P h))))
;; For equal predicates the choice is the same.
(theorem choose-congr (u)
  (forall ((A (Sort u)) (P (-> A Prop)) (Q (-> A Prop)))
    (-> ((@ Eq (max u 1)) (-> A Prop) P Q)
        (forall ((hP ((@ Exists u) A P)) (hQ ((@ Exists u) A Q)))
          ((@ Eq u) A ((@ choose u) A P hP) ((@ choose u) A Q hQ)))))
  (fun ((A (Sort u)) (P (-> A Prop)) (Q (-> A Prop)) (e ((@ Eq (max u 1)) (-> A Prop) P Q))
        (hP ((@ Exists u) A P)))
    ((@ Eq.subst (max u 1)) (-> A Prop)
      (fun ((R (-> A Prop)))
        (forall ((hR ((@ Exists u) A R))) ((@ Eq u) A ((@ choose u) A P hP) ((@ choose u) A R hR))))
      P Q e
      (fun ((hR ((@ Exists u) A P))) ((@ Eq.refl u) A ((@ choose u) A P hP))))))
(theorem True-ne-False () (Not ((@ Eq 1) Prop True False))
  (fun ((h ((@ Eq 1) Prop True False))) ((@ Eq.subst 1) Prop (fun ((x Prop)) x) True False h True.intro)))
;; U and V each say "x is this, or p".  Choice picks a member of each.  If p holds,
;; U and V are the same predicate, so the picks are the same.  If neither pick was
;; made because of p, one is True and the other False, so they differ, and p cannot
;; hold.
(def U () (-> Prop Prop Prop) (fun ((p Prop) (x Prop)) (Or ((@ Eq 1) Prop x True) p)))
(def V () (-> Prop Prop Prop) (fun ((p Prop) (x Prop)) (Or ((@ Eq 1) Prop x False) p)))
(theorem U-is-V () (forall ((p Prop)) (-> p ((@ Eq 1) (-> Prop Prop) (U p) (V p))))
  (fun ((p Prop) (hp p))
    ((@ funext 1 1) Prop Prop (U p) (V p)
      (fun ((x Prop))
        (propext (U p x) (V p x)
          (And.intro (-> (U p x) (V p x)) (-> (V p x) (U p x))
            (fun ((h (U p x))) (Or.inr ((@ Eq 1) Prop x False) p hp))
            (fun ((h (V p x))) (Or.inr ((@ Eq 1) Prop x True) p hp))))))))
(theorem Classical.em () (forall ((p Prop)) (Or p (Not p)))
  (fun ((p Prop))
    (let ((exU ((@ Exists 1) Prop (U p))
            ((@ Exists.intro 1) Prop (U p) True (Or.inl ((@ Eq 1) Prop True True) p ((@ Eq.refl 1) Prop True)))))
    (let ((exV ((@ Exists 1) Prop (V p))
            ((@ Exists.intro 1) Prop (V p) False (Or.inl ((@ Eq 1) Prop False False) p ((@ Eq.refl 1) Prop False)))))
    (let ((a Prop ((@ choose 1) Prop (U p) exU)))
    (let ((b Prop ((@ choose 1) Prop (V p) exV)))
      (Or.rec ((@ Eq 1) Prop a True) p (fun ((t (Or ((@ Eq 1) Prop a True) p))) (Or p (Not p)))
        (fun ((a-is-True ((@ Eq 1) Prop a True)))
          (Or.rec ((@ Eq 1) Prop b False) p (fun ((t (Or ((@ Eq 1) Prop b False) p))) (Or p (Not p)))
            (fun ((b-is-False ((@ Eq 1) Prop b False)))
              (Or.inr p (Not p)
                (fun ((hp p))
                  (True-ne-False
                    ((@ Eq.trans 1) Prop True a False ((@ Eq.symm 1) Prop a True a-is-True)
                      ((@ Eq.trans 1) Prop a b False
                        ((@ choose-congr 1) Prop (U p) (V p) (U-is-V p hp) exU exV) b-is-False))))))
            (fun ((hp p)) (Or.inl p (Not p) hp))
            ((@ choose-spec 1) Prop (V p) exV)))
        (fun ((hp p)) (Or.inl p (Not p) hp))
        ((@ choose-spec 1) Prop (U p) exU))))))))
(theorem not-not () (forall ((p Prop)) (-> (Not (Not p)) p))
  (fun ((p Prop) (h (Not (Not p))))
    (Or.rec p (Not p) (fun ((t (Or p (Not p)))) p) (fun ((hp p)) hp)
      (fun ((np (Not p))) ((@ False.rec 0) (fun ((x False)) p) (h np))) (Classical.em p))))
))

(for-each
 (lambda (d)
   (test-equal (if (pair? (cdr d)) (symbol->string (cadr d)) "quotients") 'accepted
     (outcome (begin (run-core env d) 'accepted))))
 library)

;; ---------------------------------------------------------------------------
;; The report
;; ---------------------------------------------------------------------------

;; Which come first is not said, so they are put in the order of this list.
(define (rests-on name)
  (let ((axioms (axioms-used env name)))
    (let loop ((known '(propext Quot.sound Classical.choice)))
      (cond ((null? known) '())
            ((memq (car known) axioms) (cons (car known) (loop (cdr known))))
            (else (loop (cdr known)))))))
(test-equal "as Lean's #print axioms says"
  '((Eq.trans) (True-ne-False) (call-class) (funext Quot.sound) (choose Classical.choice)
    (U-is-V propext Quot.sound) (Classical.em propext Quot.sound Classical.choice)
    (not-not propext Quot.sound Classical.choice))
  (map (lambda (name) (cons name (rests-on name)))
       '(Eq.trans True-ne-False call-class funext choose U-is-V Classical.em not-not)))
(test-equal "each axiom is named once" 3 (length (axioms-used env 'not-not)))

;; An axiom in each place of a declaration where one can stand.
(for-each
 (lambda (d) (run-core env d))
 '((inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
   (axiom in-statement () Nat) (axiom in-function () Nat) (axiom in-argument () Nat) (axiom in-binder () Nat)
   (axiom in-let-type () Nat) (axiom in-let-value () Nat) (axiom in-let-body () Nat) (axiom some-type () Type)
   (def Number () (-> Nat Type) (fun ((n Nat)) Nat))              ; whatever n is
   (theorem everywhere () ((fun ((n Nat)) True) in-statement)
     ((fun ((n Nat) (m Nat)) True.intro)
      (let ((x (Number in-let-type) in-let-value)) in-let-body)
      ((fun ((n Nat) (y (Number in-binder))) in-function) 0 in-argument)))
   (inductive holds () 0 Type (holds.mk (-> some-type holds)))
   (def in-a-constructor () Type holds)
   (def in-a-recursor () (-> holds Nat) ((@ holds.rec 1) (fun ((h holds)) Nat) (fun ((x some-type)) 0)))))
(test-equal "in all places of a theorem"
  '(in-statement in-function in-argument in-binder in-let-type in-let-value in-let-body)
  (let ((axioms (axioms-used env 'everywhere)))
    (let loop ((names '(in-statement in-function in-argument in-binder in-let-type in-let-value in-let-body)))
      (cond ((null? names) '())
            ((memq (car names) axioms) (cons (car names) (loop (cdr names))))
            (else (loop (cdr names)))))))
(test-equal "in a constructor of a type, and in what is made from it" '((some-type) (some-type) (some-type))
  (map (lambda (name) (axioms-used env name)) '(holds in-a-constructor in-a-recursor)))
;; Such a file from Lean has one line for each part, however often it stands in the proof.
(set-step-limit! 20000)               ; the second kernel looks at each of them, and gives up
(test-equal "a proof that has the same part 2^60 times" '(some-statement some-proof in-both)
  (let* ((env (make-environment)) (P (mk-const 'some-statement '())) (both (mk-const 'in-both '())))
    (for-each (lambda (d) (run-core env d))
              '((axiom some-statement () Prop) (axiom some-proof () some-statement) (axiom in-both () (-> some-statement some-statement some-statement))))
    (add-theorem! env 'large '() P
      (let loop ((i 0) (v (mk-const 'some-proof '())) (outside (lambda (t) t)))
        (define (with-this t) (outside (mk-let 'x P v t)))
        (if (= i 60) (with-this v) (loop (+ i 1) (mk-app (mk-app both v) v) with-this))))
    (axioms-used env 'large)))
(set-step-limit! 5000000)
(test-equal "an axiom rests on itself" '(some-type) (axioms-used env 'some-type))
;; The first version said "no axioms" here.
(test-equal "a name that nothing has" "(kernel) not declared" (outcome (axioms-used env 'nobody)))

(test-end)
