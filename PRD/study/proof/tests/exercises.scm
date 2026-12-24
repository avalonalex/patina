;;; The exercises of "How Lean 4 works" (PRD/proof/PROOF_DESIGN.md), solved
;;; with what the text has taught up to there.  From the root of the repository:
;;;   target/release/patina -I PRD/study/proof/lib PRD/study/proof/tests/exercises.scm
(import (scheme base) (scheme write) (scheme time)
        (patina proof) (patina proof kernel) (patina proof tactic))

;; Do it, and say what became of it.  A refusal is an error with a message.
(define-syntax attempt
  (syntax-rules ()
    ((_ form)
     (guard (e (#t (display (error-object-message e)) (newline)))
       form
       (display "accepted") (newline)))))
(define (chapter n) (newline) (display "Chapter ") (display n) (newline))

;;; Chapter 1: from p, and from "p implies q", follows q.
(chapter 1)
;; Evidence for "p implies q" is a procedure, so the proof is a call.
(theorem (follows (p q : Prop)) (-> p (-> p q) q)
  (fun (hp h) (h hp)))
(check follows)

;;; Chapter 2: what can trust_me still prove when it claims Nat.zero?
(chapter 2)
;; Nothing.  Zero is a number, and a number is evidence for no statement.
(define-tactic (trust_me)
  (close-goal! (car (current-goals)) (mk-const 'Nat.zero '())))
(attempt (theorem fine True (by (trust_me))))
(attempt (theorem wrong (= 1 2) (by (trust_me))))
;; Zero is a Nat.  But Nat is no statement, so that is not a theorem either.
(attempt (theorem a_number Nat (by (trust_me))))

;;; Chapter 3: (fun (f x) (f (f x))) with numbers; then its outer fun opened.
(chapter 3)
;; By hand: (fun (fun (1 (1 0)))).  The body of the outer fun is
;; (fun (1 (1 0))), and each 1 points out of it, to f.  With a free variable g
;; in the place of f it is (fun (g (g 0))).
(define nat (mk-const 'Nat '()))
(define body
  (mk-lam 'x nat (mk-app (mk-bvar 1) (mk-app (mk-bvar 1) (mk-bvar 0))) 'explicit))
(define g (fresh-fvar 'g (mk-pi '_ nat nat 'explicit)))
(define (with-numbers t)
  (cond ((bvar? t) (bvar-index t))
        ((fvar? t) (fvar-name t))
        ((app? t) (list (with-numbers (app-fn t)) (with-numbers (app-arg t))))
        ((lam? t) (list 'fun (with-numbers (binder-body t))))))
(write (with-numbers body)) (newline)
(write (with-numbers (instantiate body g))) (newline)

;;; Chapter 4: the types of two function types.
(chapter 4)
;; Nat lives in Type, and so does Prop.  Neither arrow leads to a statement:
;; it leads to Prop, the type of statements.  So the whole lives in Type.
(check (-> (-> Nat Prop) Prop))
;; Here A can be any member of Type, and Type lives in (Type 1).
(check (forall ((A : Type)) (-> (-> A Prop) A)))

;;; Chapter 5: why does `let` put in the value, where `fun` makes a variable?
(chapter 5)
;; The body of a fun has to be right for every argument.  The body of a let has
;; to be right for one value, and may be right only because of it.
(theorem (add_zero (n : Nat)) (= (+ n 0) n) Eq.refl)
(attempt (example (= (+ 2 0) 2) (let ((n 2)) (add_zero n))))
(attempt (example (-> Nat (= (+ 2 0) 2)) (fun (n) (add_zero n))))

;;; Chapter 6: three equations by Eq.refl, and the time they take.
(chapter 6)
(define-syntax timed
  (syntax-rules ()
    ((_ form)
     (let ((start (current-jiffy)))
       form
       (display (round (/ (* 1000 (- (current-jiffy) start)) (jiffies-per-second))))
       (display " ms") (newline)))))
;; Step 4: the same definition stands in front on both sides, so the arguments
;; are compared.  They are equal, and nothing is multiplied.
(timed (example (= (* 1000 1000) (* 1000 1000)) Eq.refl))
;; These two are multiplied.  The second takes eight to nine times as long, for a
;; result nine times as large: a number is a pile of Nat.succ, one at a time.
(timed (example (= (* 10 10) 100) Eq.refl))
(timed (example (= (* 30 30) 900) Eq.refl))

;;; Chapter 7: equality is transitive; the type of List.rec; the even numbers.
(chapter 7)
;; h says (= a b).  What is to be shown about x is (= a x).  For x = b that is
;; h itself, and k, which says (= b c), carries it over to c.
(theorem (trans (A : Type) (a b c : A) (h : (= a b)) (k : (= b c))) (= a c)
  (Eq.rec (fun (x _) (= a x)) h k))
(check trans)
;; Written down by hand.  Instead of comparing by eye, ask whether List.rec has
;; this type.
(attempt
 (example (forall ((A : (Type u)) (motive : (-> (List A) (Sort v))))
            (-> (motive List.nil)
                (forall ((h : A) (t : (List A))) (-> (motive t) (motive (List.cons h t))))
                (forall ((xs : (List A))) (motive xs))))
          (fun (A motive) (List.rec motive))))
(check List.rec)
(inductive Even (-> Nat Prop)
  (Even.zero (Even 0))
  (Even.step (forall ((n : Nat)) (-> (Even n) (Even (+ n 2))))))
;; The type of this proof is (Even (+ 2 2)), which is (Even 4) by computing.
(theorem four_is_even (Even 4) (Even.step 2 (Even.step 0 Even.zero)))
(check four_is_even)

;;; Chapter 8: with propext, "p and q" and "q and p" are the same statement.
(chapter 8)
(axiom (propext (p q : Prop)) (-> (-> p q) (-> q p) (= p q)))
(theorem (and_swap (p q : Prop)) (-> (and p q) (and q p))
  (fun (h) (And.intro (And.right h) (And.left h))))
(theorem (and_comm_eq (p q : Prop)) (= (and p q) (and q p))
  (propext (and p q) (and q p) (and_swap p q) (and_swap q p)))
(check and_comm_eq)
(print axioms and_comm_eq)

;;; Chapter 9: a proof of False, once a name can be declared twice.
(chapter 9)
;; P is true when it is proved, and false when it is used.  The kernel as it is
;; refuses the second P, and with it the rest.  To see both lines accepted, run
;; this file with a copy of lib in which this line of check-header is missing:
;;   (if (environment-ref env name) (refuse "already declared" name))
(def P Prop True)
(theorem p_holds P True.intro)
(attempt (def P Prop False))
(attempt (theorem paradox False p_holds))

;;; Chapter 10: the test that `unify` lacks, and a hole that nothing fills.
(chapter 10)
;; ?a would be (f ?a), and so (f (f (f ...))) without end.  No term is a part of
;; itself.  Missing is the question whether the hole occurs in its own value.
(define (hole? x) (and (symbol? x) (char=? #\? (string-ref (symbol->string x) 0))))
(define (look x known)
  (let ((p (and (hole? x) (assq x known)))) (if p (look (cdr p) known) x)))
(define (occurs? hole x known)
  (let ((x (look x known)))
    (if (pair? x)
        (or (occurs? hole (car x) known) (occurs? hole (cdr x) known))
        (eq? hole x))))
(define (fill hole x known) (and (not (occurs? hole x known)) (cons (cons hole x) known)))
(define (unify a b known)
  (let ((a (look a known)) (b (look b known)))
    (cond ((eqv? a b) known)
          ((hole? a) (fill a b known))
          ((hole? b) (fill b a known))
          ((and (pair? a) (pair? b))
           (let ((known (unify (car a) (car b) known)))
             (and known (unify (cdr a) (cdr b) known))))
          (else #f))))
(write (unify '?a '(f ?a) '())) (newline)
(write (unify '(= ?a ?b) '(= (f (f x)) y) '())) (newline)
;; Something equals itself, but what?  The hole for that thing, ?m4, stays empty,
;; and with it ?m2, the one for its type.
(attempt (check (Eq.symm Eq.refl)))
;; A statement says what.
(attempt (example (= 2 2) (Eq.symm Eq.refl)))

;;; Chapter 11: "or" the other way round, by tactics; then a tactic (swap).
(chapter 11)
(theorem (or_swap (p q : Prop)) (-> (or p q) (or q p))
  (by (intro h)
      (cases h
        ((inl hp) (right) (exact hp))
        ((inr hq) (left) (exact hq)))))
(check or_swap)
;; add-goals! puts goals in front of the list and takes none away, so now both
;; are in it twice.  That does no harm: a goal that is filled leaves the list in
;; both places.
(define-tactic (swap)
  (let ((goals (current-goals)))
    (add-goals! (list (cadr goals) (car goals)))))
(theorem (both (p q : Prop) (hp : p) (hq : q)) (and p q)
  (by (constructor) (swap) (exact hq) (exact hp)))
(check both)

;;; Chapter 12: half, and that it undoes double.
(chapter 12)
(def (double (n : Nat)) Nat
  (match n (zero 0) ((succ k) (Nat.succ (Nat.succ (double k))))))
(inductive Bool Type (Bool.false Bool) (Bool.true Bool))
;; Every second Nat.succ counts: `second` says whether this one does.
(def (half-from (n : Nat) (second : Bool)) Nat
  (match n
    (zero 0)
    ((succ k) (match second
                (false (half-from k Bool.true))
                (true (Nat.succ (half-from k Bool.false)))))))
(def (half (n : Nat)) Nat (half-from n Bool.false))
(reduce (half 7))
;; (half (double (Nat.succ k))) computes to (Nat.succ (half (double k))).
(theorem (half_double (n : Nat)) (= (half (double n)) n)
  (by (induction n
        (zero (rfl))
        ((succ k ih) (exact (congrArg Nat.succ ih))))))
(check half_double)

;;; Chapter 13: tauto with one more alternative.
;; Without the ,rest a goal that `simp only` has changed, but not proved, would
;; stay open: `first` calls that a success, and nobody goes on with the goal.
(chapter 13)
(theorem (zero_add (n : Nat)) (= (+ 0 n) n)
  (by (induction n (zero (rfl)) ((succ k ih) (rw Nat.add ih)))))
(define-tactic (some_hypothesis tactic rest)
  (let ((hypotheses (map cdr (goal-context (car (current-goals))))))
    (run-tactic (cons 'first (map (lambda (h) `(begin (,tactic ,h) ,rest)) hypotheses)))))
;; What comes after n is tried as well.
(define-tactic (tauto n . more)
  (if (= n 0) (error "tauto: too deep"))
  (let ((rest `(all_goals (tauto ,(- n 1) ,@more))))
    (run-tactic
     `(first (assumption)
             (contradiction)
             (begin (intro h) (repeat (intro h)) ,rest)
             (some_hypothesis cases ,rest)
             (begin (constructor) ,rest)
             (begin (left) ,rest)
             (begin (right) ,rest)
             (some_hypothesis apply ,rest)
             ,@(map (lambda (tactic) `(begin ,tactic ,rest)) more)))))
(attempt (example (forall ((n : Nat) (p : Prop)) (-> p (and p (= (+ 0 n) n))))
                  (by (tauto 5))))
(attempt (example (forall ((n : Nat) (p : Prop)) (-> p (and p (= (+ 0 n) n))))
                  (by (tauto 5 (simp only zero_add)))))

;;; Chapter 14: a sort that forgets to insert.
(chapter 14)
(def (sort (xs : (List Nat))) (List Nat)
  (match xs (nil List.nil) ((cons h t) (sort t))))
;; The answer is always the empty list, and that is in order.  So the first
;; theorem is still true, but it needs another proof.  (Sorted is that of
;; sort.scm.)
(def (at_most (n m : Nat)) Bool
  (match n
    (zero Bool.true)
    ((succ k) (match m (zero Bool.false) ((succ j) (at_most k j))))))
(def (Below (x : Nat) (xs : (List Nat))) Prop
  (match xs (nil True) ((cons h t) (= (at_most x h) Bool.true))))
(def (Sorted (xs : (List Nat))) Prop
  (match xs (nil True) ((cons h t) (and (Below h t) (Sorted t)))))
(theorem (sorted_sort (xs : (List Nat))) (Sorted (sort xs))
  (by (induction xs
        (nil (exact True.intro))
        ((cons h t ih) (rw sort) (exact ih)))))
(check sorted_sort)
;; The second is false: in the list (1), the number 1 occurs once before and
;; never after.
(def (equal (n m : Nat)) Bool
  (match n
    (zero (match m (zero Bool.true) ((succ j) Bool.false)))
    ((succ k) (match m (zero Bool.false) ((succ j) (equal k j))))))
(def (count (x : Nat) (xs : (List Nat))) Nat
  (match xs
    (nil 0)
    ((cons h t) (match (equal x h) (true (Nat.succ (count x t))) (false (count x t))))))
(reduce (count 1 (List.cons 1 List.nil)))
(reduce (count 1 (sort (List.cons 1 List.nil))))

;;; Chapter 15: what follows if every arrow had a fixed point.
(chapter 15)
;; Take False for p.  The identity is a proof of (-> False False), and its fixed
;; point would be a proof of False.
(theorem no_Y (-> (forall ((p : Prop)) (-> (-> p p) p)) False)
  (fun (Y) (Y False (fun (h) h))))
(check no_Y)

;;; Chapter 16: a list and its reverse have the same length.
(chapter 16)
;; From the ladder:
(theorem (succ_add (n m : Nat)) (= (+ (Nat.succ n) m) (Nat.succ (+ n m)))
  (by (induction m (zero (rfl)) ((succ k ih) (rw Nat.add ih Nat.add)))))
(def (List.length (implicit A : Type) (xs : (List A))) Nat
  (match xs (nil 0) ((cons h t) (Nat.succ (List.length t)))))
(theorem (List.length_append (implicit A : Type) (xs ys : (List A)))
  (= (List.length (List.append xs ys)) (+ (List.length xs) (List.length ys)))
  (by (induction xs
        (nil (rw List.append List.length zero_add))
        ((cons h t ih) (rw List.append List.length ih List.length succ_add)))))
(def (List.reverse (implicit A : Type) (xs : (List A))) (List A)
  (match xs
    (nil List.nil)
    ((cons h t) (List.append (List.reverse t) (List.cons h List.nil)))))
;; The new step.  After `ih` it says that (+ (List.length t) 1) is the length of
;; (List.cons h t), and that is so by computing.
(theorem (List.length_reverse (implicit A : Type) (xs : (List A)))
  (= (List.length (List.reverse xs)) (List.length xs))
  (by (induction xs
        (nil (rfl))
        ((cons h t ih) (rw List.reverse List.length_append ih)))))
(check List.length_reverse)
(print axioms List.length_reverse)
