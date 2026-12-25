;; Answers to the exercises of the course, docs/PROOF_LIBRARY.md.
;;
;; Each uses what the text has taught up to there.  Try them yourself first: most have more
;; than one right answer.

(import (scheme base) (scheme lazy) (scheme write)
        (patina proof) (patina proof kernel) (patina proof core) (patina proof tactic) (srfi 64))

(test-begin "proof exercises")

;; Do it: #t, or the message with which it is refused.
(define-syntax attempt
  (syntax-rules ()
    ((_ form) (guard (e ((error-object? e) (error-object-message e))) form #t))))
(define-syntax said                      ; what a command prints
  (syntax-rules ()
    ((_ form)
     (let ((out (open-output-string)))
       (parameterize ((current-output-port out)) form)
       (get-output-string out)))))

;;;; Chapter 1: from p, and from "p implies q", follows q.
;; Evidence for "p implies q" is a procedure, so the proof is a call.
(theorem (follows (p q : Prop)) (-> p (-> p q) q)
  (fun (hp h) (h hp)))
(test-equal "evidence for an implication is called"
  "follows : (forall ((p q : Prop)) (-> p (-> p q) q))\n"
  (said (check follows)))

;;;; Chapter 2: what can trust_me still prove when it claims Nat.zero?
;; Nothing.  Zero is a number, and a number is evidence for no statement.
(define-tactic (trust_me)
  (close-goal! (car (current-goals)) (mk-const 'Nat.zero '())))
(test-equal "zero proves not even True"
  "theorem fine is refused\n  at (trust_me)\n  (kernel) type mismatch: 0 has type Nat but is expected to have type True\n  the goal was: True"
  (attempt (theorem fine True (by (trust_me)))))
(test-equal "nor that 1 is 2"
  "theorem wrong is refused\n  at (trust_me)\n  (kernel) type mismatch: 0 has type Nat but is expected to have type (= 1 2)\n  the goal was: (= 1 2)"
  (attempt (theorem wrong (= 1 2) (by (trust_me)))))
;; Zero is a Nat.  But Nat is no statement, so that is not a theorem either.
(test-equal "and a number is no theorem"
  "theorem a_number is refused\n  at (trust_me)\n  (kernel) the type of a theorem must be a proposition a_number Nat\n  the goal was: Nat"
  (attempt (theorem a_number Nat (by (trust_me)))))

;;;; Chapter 3: (fun (f x) (f (f x))) with numbers; then its outer fun opened.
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
(test-equal "written with numbers" '(fun (1 (1 0))) (with-numbers body))
(test-equal "g in the place of f" '(fun (g (g 0))) (with-numbers (instantiate body g)))

;;;; Chapter 4: the types of two function types.
;; Nat lives in Type, and so does Prop.  Neither arrow leads to a statement:
;; it leads to Prop, the type of statements.  So the whole lives in Type.
(test-equal "the predicates on predicates"
  "(-> (-> Nat Prop) Prop) : Type\n"
  (said (check (-> (-> Nat Prop) Prop))))
;; Here A can be any member of Type, and Type lives in (Type 1).
(test-equal "a choice from every type"
  "(forall ((A : Type)) (-> (-> A Prop) A)) : (Type 1)\n"
  (said (check (forall ((A : Type)) (-> (-> A Prop) A)))))

;;;; Chapter 5: why does `let` put in the value, where `fun` makes a variable?
;; The body of a fun has to be right for every argument.  The body of a let has
;; to be right for one value, and may be right only because of it.
(theorem (add_zero (n : Nat)) (= (+ n 0) n) Eq.refl)
(test-equal "right for this value"
  #t
  (attempt (example (= (+ 2 0) 2) (let ((n 2)) (add_zero n)))))
(test-equal "not right for every value"
  "example is refused\n  argument mismatch n expected 2"
  (attempt (example (-> Nat (= (+ 2 0) 2)) (fun (n) (add_zero n)))))

;;;; Chapter 6: three equations by Eq.refl, and the time they take.
;; Step 4: the same definition stands in front on both sides, so the arguments
;; are compared.  They are equal, and nothing is multiplied.
(test-assert "1000 times 1000" (attempt (example (= (* 1000 1000) (* 1000 1000)) Eq.refl)))
;; These two are multiplied.  The second takes eight to nine times as long, for a
;; result nine times as large: a number is a pile of Nat.succ, one at a time.
(test-assert "10 times 10" (attempt (example (= (* 10 10) 100) Eq.refl)))
(test-assert "30 times 30" (attempt (example (= (* 30 30) 900) Eq.refl)))

;;;; Chapter 7: equality is transitive; the type of List.rec; the even numbers.
;; h says (= a b).  What is to be shown about x is (= a x).  For x = b that is
;; h itself, and k, which says (= b c), carries it over to c.
(theorem (trans (A : Type) (a b c : A) (h : (= a b)) (k : (= b c))) (= a c)
  (Eq.rec (fun (x _) (= a x)) h k))
(test-equal "equality is transitive"
  "trans : (forall ((A : Type) (a b c : A)) (-> (= a b) (= b c) (= a c)))\n"
  (said (check trans)))
;; Written down by hand.  Instead of comparing by eye, ask whether List.rec has
;; this type.
(test-assert "the type of List.rec, by hand" (attempt
 (example (forall ((A : (Type u)) (motive : (-> (List A) (Sort v))))
            (-> (motive List.nil)
                (forall ((h : A) (t : (List A))) (-> (motive t) (motive (List.cons h t))))
                (forall ((xs : (List A))) (motive xs))))
          (fun (A motive) (List.rec motive)))))
(inductive Even (-> Nat Prop)
  (Even.zero (Even 0))
  (Even.step (forall ((n : Nat)) (-> (Even n) (Even (+ n 2))))))
;; The type of this proof is (Even (+ 2 2)), which is (Even 4) by computing.
(theorem four_is_even (Even 4) (Even.step 2 (Even.step 0 Even.zero)))
(test-equal "four is even"
  "four_is_even : (Even 4)\n"
  (said (check four_is_even)))

;;;; Chapter 8: with propext, "p and q" and "q and p" are the same statement.
(axiom (propext (p q : Prop)) (-> (-> p q) (-> q p) (= p q)))
(theorem (and_swap (p q : Prop)) (-> (and p q) (and q p))
  (fun (h) (And.intro (And.right h) (And.left h))))
(theorem (and_comm_eq (p q : Prop)) (= (and p q) (and q p))
  (propext (and p q) (and q p) (and_swap p q) (and_swap q p)))
(test-equal "two statements are one"
  "and_comm_eq : (forall ((p q : Prop)) (= (and p q) (and q p)))\n"
  (said (check and_comm_eq)))
(test-equal "and that rests on an axiom"
  "'and_comm_eq' depends on axioms: (propext)\n"
  (said (print axioms and_comm_eq)))

;;;; Chapter 9: a proof of False, once a name can be declared twice.
;; P is true when it is proved, and false when it is used.  The kernel as it is
;; refuses the second P, and with it the rest.  To see both lines accepted, run
;; this file with a copy of lib in which this line of check-header is missing:
;;   (if (environment-ref env name) (refuse "already declared" name))
(def P Prop True)
(theorem p_holds P True.intro)
(test-equal "a name is declared once"
  "def P is refused\n  (kernel) already declared P"
  (attempt (def P Prop False)))
(test-equal "so nothing follows"
  "theorem paradox is refused\n  type mismatch p_holds has type P but is expected to have type False"
  (attempt (theorem paradox False p_holds)))

;;;; Chapter 10: the test that `unify` lacks, and a hole that nothing fills.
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
(test-equal "no term is a part of itself" #f (unify '?a '(f ?a) '()))
(test-equal "and what could be filled still is" '((?b . y) (?a . (f (f x))))
  (unify '(= ?a ?b) '(= (f (f x)) y) '()))
;; Something equals itself, but what?  The hole for that thing, ?m4, stays empty,
;; and with it ?m2, the one for its type.
(test-equal "two holes that nothing fills"
  "cannot work out a part of (Eq.symm Eq.refl) ((?m2 : (Sort ?u1)) (?m4 : ?m2))"
  (attempt (check (Eq.symm Eq.refl))))
;; A statement says what.
(test-equal "a statement fills them"
  #t
  (attempt (example (= 2 2) (Eq.symm Eq.refl))))

;;;; Chapter 11: "or" the other way round, by tactics; then a tactic (swap).
(theorem (or_swap (p q : Prop)) (-> (or p q) (or q p))
  (by (intro h)
      (cases h
        ((inl hp) (right) (exact hp))
        ((inr hq) (left) (exact hq)))))
(test-equal "or, the other way round"
  "or_swap : (forall ((p q : Prop)) (-> (or p q) (or q p)))\n"
  (said (check or_swap)))
;; add-goals! puts goals in front of the list and takes none away, so now both
;; are in it twice.  That does no harm: a goal that is filled leaves the list in
;; both places.
(define-tactic (swap)
  (let ((goals (current-goals)))
    (add-goals! (list (cadr goals) (car goals)))))
(theorem (both (p q : Prop) (hp : p) (hq : q)) (and p q)
  (by (constructor) (swap) (exact hq) (exact hp)))
(test-equal "the goals in another order"
  "both : (forall ((p q : Prop)) (-> p q (and p q)))\n"
  (said (check both)))

;;;; Chapter 12: half, and that it undoes double.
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
(test-equal "half of seven"
  "3\n"
  (said (reduce (half 7))))
;; (half (double (Nat.succ k))) computes to (Nat.succ (half (double k))).
(theorem (half_double (n : Nat)) (= (half (double n)) n)
  (by (induction n
        (zero (rfl))
        ((succ k ih) (exact (congrArg Nat.succ ih))))))
(test-equal "half undoes double"
  "half_double : (forall ((n : Nat)) (= (half (double n)) n))\n"
  (said (check half_double)))

;;;; Chapter 13: tauto with one more alternative.
;; Without the ,rest a goal that `simp only` has changed, but not proved, would
;; stay open: `first` calls that a success, and nobody goes on with the goal.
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
(test-assert "logic alone does not find it"
  (string? (attempt (example (forall ((n : Nat) (p : Prop)) (-> p (and p (= (+ 0 n) n))))
                             (by (tauto 5))))))
(test-equal "with one more alternative it does"
  #t
  (attempt (example (forall ((n : Nat) (p : Prop)) (-> p (and p (= (+ 0 n) n))))
                  (by (tauto 5 (simp only zero_add))))))

;;;; Chapter 14: a sort that forgets to insert.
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
(test-equal "the empty list is in order"
  "sorted_sort : (forall ((xs : (List Nat))) (Sorted (sort xs)))\n"
  (said (check sorted_sort)))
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
(test-equal "one 1 before"
  "1\n"
  (said (reduce (count 1 (List.cons 1 List.nil)))))
(test-equal "and none after"
  "0\n"
  (said (reduce (count 1 (sort (List.cons 1 List.nil))))))

;;;; Chapter 15: what follows if every arrow had a fixed point.
;; Take False for p.  The identity is a proof of (-> False False), and its fixed
;; point would be a proof of False.
(theorem no_Y (-> (forall ((p : Prop)) (-> (-> p p) p)) False)
  (fun (Y) (Y False (fun (h) h))))
(test-equal "a fixed point for every arrow proves False"
  "no_Y : (-> (forall ((p : Prop)) (-> (-> p p) p)) False)\n"
  (said (check no_Y)))

;;;; Chapter 16: a list and its reverse have the same length.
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
(test-equal "a list and its reverse are equally long"
  "List.length_reverse : (forall ((implicit A : Type) (xs : (List A))) (= (List.length (List.reverse xs)) (List.length xs)))\n"
  (said (check List.length_reverse)))
(test-equal "and that rests on nothing"
  "'List.length_reverse' does not depend on any axioms\n"
  (said (print axioms List.length_reverse)))

;;;; Chapter 22: an evaluator with `let`, which computes an argument when it is needed.
;; `let` is the rule that chapter 6 calls zeta: the value goes where the variable is looked up.
;; An argument is a promise, so whoever looks at a value has to force it first.
(define (now v) (if (promise? v) (force v) v))
(define (evaluate t vals)
  (cond ((number? t) (now (list-ref vals t)))
        ((symbol? t) t)
        ((eq? (car t) 'fun) (lambda (x) (evaluate (cadr t) (cons x vals))))
        ((eq? (car t) 'let)
         (evaluate (list-ref t 2) (cons (delay (evaluate (cadr t) vals)) vals)))
        (else (apply-value (evaluate (car t) vals) (delay (evaluate (cadr t) vals))))))
(define (apply-value f a) (if (procedure? f) (f a) (list f a)))
(define (read-back v depth)
  (cond ((promise? v) (read-back (force v) depth))
        ((procedure? v) (list 'fun (read-back (v (vector depth)) (+ depth 1))))
        ((vector? v) (- depth (vector-ref v 0) 1))
        ((pair? v) (list (read-back (car v) depth) (read-back (cadr v) depth)))
        (else v)))
(define (normal t) (read-back (evaluate t '()) 0))
(test-equal "a let, and a let under a function" '((g a) (fun ((g 0) (g 0))))
  (map normal '((let a (g 0)) (fun (let (g 0) (0 0))))))
(test-equal "nobody needs the argument that runs for ever" 'a
  (normal '(((fun (fun 1)) a) ((fun (0 0)) (fun (0 0))))))
(test-equal "2 + 2 is still 4" '(fun (fun (1 (1 (1 (1 0))))))
  (normal '(((fun (fun (fun (fun ((3 1) ((2 1) 0)))))) (fun (fun (1 (1 0))))) (fun (fun (1 (1 0)))))))

;;;; Chapter 23: where any two values are equal, and nobody has to prove it.
;; For the last one it is true as well: such a function is never called, so with funext (chapter 8)
;; any two are equal.  But the kernel does not see it, for `Nat` is no type with one element.
(define env (proof-environment))
(run-core env '(inductive One () 0 Type (One.mk One)))
(run-core env '(inductive Two-ones () 0 Type (Two-ones.mk (-> One One Two-ones))))
(define (alike? type)
  (let ((x (fresh-fvar 'x (core->term type))) (y (fresh-fvar 'y (core->term type))))
    (def-eq? env x y)))
(test-equal "types with one element, a statement, and one that only we see through" '(#t #t #t #t #f)
  (map alike? '(One (-> Nat One) Two-ones False (-> False Nat))))

(test-end "proof exercises")
