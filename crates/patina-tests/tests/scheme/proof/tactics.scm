
;; The tactics of `(patina proof tactic)`: what each of them leaves to be proved, what it
;; refuses, and that a step that failed has changed nothing.
;;
;; Tactics are not trusted.  If one is wrong, the kernel refuses what it made, as the last
;; group shows.  `ladder.scm` has whole proofs, and `tauto.scm` a tactic of a user.

(import (scheme base) (scheme write)
        (patina proof) (patina proof kernel) (patina proof elab) (patina proof tactic) (srfi 64))

(test-begin "proof tactics")

(define (written x) (let ((out (open-output-string))) (write x out) (get-output-string out)))
(define (lines text)
  (let loop ((i 0) (from 0) (found '()))
    (cond ((= i (string-length text)) (reverse found))
          ((char=? (string-ref text i) #\newline)
           (loop (+ i 1) (+ i 1) (cons (string-copy text from i) found)))
          (else (loop (+ i 1) from found)))))
(define-syntax outcome
  (syntax-rules ()
    ((_ form) (guard (e ((error-object? e) (error-object-message e))) form "accepted"))))
(define (find text part)
  (let ((n (string-length part)))
    (let loop ((i 0))
      (cond ((> (+ i n) (string-length text)) #f)
            ((string=? part (string-copy text i (+ i n))) i)
            (else (loop (+ i 1)))))))
;; The reason, without the line on the step and the line on the goal.
(define (why text)
  (let ((ls (lines (string-append text "\n"))))
    (if (and (pair? (cdr ls)) (pair? (cddr ls)))
        (string-copy (car (cddr ls)) 2)
        text)))

;; What is left to prove after some steps, as `trace_state` shows it.
(define-syntax leaves
  (syntax-rules ()
    ((_ statement (step ...) line ...)
     (test-equal (written '(step ...)) '(line ...)
       (let* ((out (open-output-string))
              (said (outcome (parameterize ((current-output-port out))
                               (example statement (by step ... (trace_state) (all_goals (sorry))))))))
         (if (string=? said "accepted") (lines (get-output-string out)) (list (why said))))))))
(define-syntax refused
  (syntax-rules ()
    ((_ statement (step ...) reason)
     (test-equal (written '(step ...)) reason (why (outcome (example statement (by step ...))))))))
(define-syntax proves
  (syntax-rules ()
    ((_ statement step ...)
     (test-equal (written '(step ...)) "accepted" (outcome (example statement (by step ...)))))))

(axiom p Prop)
(axiom q Prop)
(axiom r Prop)
(axiom f (-> Nat Nat))
(axiom add_comm (forall ((n m : Nat)) (= (+ n m) (+ m n))))
(axiom f_twice (forall ((n : Nat)) (-> (= (f n) 0) (= (f (f n)) n))))
(def (twice (n : Nat)) Nat (+ n n))
(def (double (n : Nat)) Nat (match n (zero 0) ((succ k) (Nat.succ (Nat.succ (double k))))))

;; ---------------------------------------------------------------------------
;; One at a time
;; ---------------------------------------------------------------------------

(leaves (-> p q p) ((intro)) "_ : p" "⊢ (-> q p)")
(leaves (-> p q p) ((intro h k)) "h : p" "k : q" "⊢ p")
(leaves (not p) ((intro h)) "h : p" "⊢ False")
(leaves (forall ((n : Nat)) (-> (= n 3) (forall ((n : Nat)) (= n n)))) ((intro n h n))
        "n✝ : Nat" "h : (= n✝ 3)" "n : Nat" "⊢ (= n n)")     ; as Lean marks what a name hides
(refused (forall ((n : Nat)) (-> (= n 3) (forall ((n : Nat)) (= n 3)))) ((intro n h n) (exact h))
         "type mismatch h has type (= n✝ 3) but is expected to have type (= n 3)")
(refused (-> p p) ((intro by)) "this name means something else by")
(refused p ((intro h)) "nothing to introduce p")
(leaves (-> p p) ((intro h) (exact h)) "no goals")
(refused (-> p q) ((intro h) (exact h)) "type mismatch h has type p but is expected to have type q")
(refused p ((exact _)) "cannot work out a part of _ (p)")
(leaves (and p q) ((refine (And.intro _ _))) "⊢ p" "⊢ q")
(leaves (-> (-> p q r) r) ((intro h) (apply h)) "h : (-> p q r)" "⊢ p" "h : (-> p q r)" "⊢ q")
(leaves (-> (-> p q r) (-> q r)) ((intro h) (apply h)) "h : (-> p q r)" "⊢ p")
(refused (-> p q) ((intro h) (apply h)) "cannot apply h of type p to q")
(leaves (forall ((a b c : Nat)) (-> (= a b) (= b c) (= a c))) ((intro a b c h k) (apply Eq.trans) (exact h))
        "a : Nat" "b : Nat" "c : Nat" "h : (= a b)" "k : (= b c)" "⊢ (= b c)")
(leaves (-> p q p) ((intro h k) (assumption)) "no goals")
(refused (-> p q) ((intro h) (assumption)) "no hypothesis fits q")
(proves (= (* 3 4) 12) (rfl))
(refused (= (* 3 4) 13) ((rfl))
         "type mismatch Eq.refl has type (= ?m11 ?m11) but is expected to have type (= (* 3 4) 13)")
(leaves (and p q) ((constructor)) "⊢ p" "⊢ q")
(leaves (or p q) ((left)) "⊢ p")
(leaves (or p q) ((right)) "⊢ q")
(refused (and p q) ((left)) "not a type with two constructors (and p q)")
(refused False ((constructor)) "no constructor fits")
(leaves (exists ((n : Nat)) (= (f n) 4)) ((exists 3)) "⊢ (= (f 3) 4)")
(leaves p ((exfalso)) "⊢ False")
(leaves (= 1 (f 0)) ((symm)) "⊢ (= (f 0) 1)")
(leaves (= (twice 3) 6) ((show (= (+ 3 3) 6))) "⊢ (= (+ 3 3) 6)")
(refused (= (twice 3) 6) ((show (= (+ 3 3) 7))) "not the same goal (= (+ 3 3) 7)")
(leaves p ((have (h : (-> p p)) (fun (x) x))) "h : (-> p p)" "⊢ p")
(refused p ((have (h : q) _)) "cannot work out a part of _ (q)")
(leaves p ((skip)) "⊢ p")
(proves (-> False p) (intro h) (contradiction))
(proves (-> p (not p) q) (intro h k) (contradiction))
(proves (forall ((n : Nat)) (-> (= n 1) (not (= n 1)) q)) (intro n h k) (contradiction))
(refused (-> p q r) ((intro h k) (contradiction)) "no contradiction found")

;; ---------------------------------------------------------------------------
;; cases and induction
;; ---------------------------------------------------------------------------

;; The new goals come before the ones that wait.
(leaves (-> (or p q) (and (or q p) r)) ((intro h) (constructor) (cases h))
        "_ : p" "⊢ (or q p)" "_ : q" "⊢ (or q p)" "h : (or p q)" "⊢ r")
(leaves (-> (and p q) r) ((intro h) (cases h ((intro a b) (skip) (trace_state) (sorry))))
        "a : p" "b : q" "⊢ r" "no goals")
(leaves (forall ((n : Nat)) (= (+ 0 n) n)) ((intro n) (induction n))
        "⊢ (= (+ 0 0) 0)" "_ : Nat" "ih : (= (+ 0 _) _)" "⊢ (= (+ 0 (Nat.succ _)) (Nat.succ _))")
(leaves (forall ((n : Nat)) (= (+ 0 n) n)) ((intro n) (cases n))
        "⊢ (= (+ 0 0) 0)" "_ : Nat" "⊢ (= (+ 0 (Nat.succ _)) (Nat.succ _))")
;; A hypothesis about n goes along.
(leaves (forall ((n : Nat)) (-> (= n 3) (= 3 n))) ((intro n h) (induction n))
        "h : (= 0 3)"
        "⊢ (= 3 0)"
        "_ : Nat"
        "ih : (-> (= _ 3) (= 3 _))"
        "h : (= (Nat.succ _) 3)"
        "⊢ (= 3 (Nat.succ _))")
;; Something that is no variable gets one, in the goal.
(leaves (or (= (f 0) 0) (= (f 0) (f 0))) ((cases (f 0)))
        "⊢ (or (= 0 0) (= 0 0))" "_ : Nat" "⊢ (or (= (Nat.succ _) 0) (= (Nat.succ _) (Nat.succ _)))")
;; An equation puts one side for the other, whichever is a variable.
(leaves (forall ((a b : Nat)) (-> (= a b) (= b a))) ((intro a b h) (cases h)) "a : Nat" "⊢ (= a a)")
(leaves (forall ((a : Nat)) (-> (= a 0) (= (f 0) (f a)))) ((intro a h) (cases h)) "⊢ (= (f 0) (f 0))")
(leaves (forall ((a : Nat)) (-> (= 0 a) (= (f 0) (f a)))) ((intro a h) (cases h)) "⊢ (= (f 0) (f 0))")
;; Lean would compare 0 and 1 here.  This library refuses rather than forget what h says.
(refused (-> (= 0 1) False) ((intro h) (cases h))
         "this says more than a new goal could keep, since a part of its type is not a variable: (= 0 1)")
;; Here the goal would still mention a, which is gone.
(refused (forall ((a : Nat)) (-> (= a (f a)) (= a 0))) ((intro a h) (cases h))
         "a variable cannot be replaced by something that contains it: (= a (f a))")
(refused (forall ((a : Nat)) (-> (= (f a) a) (= a 0))) ((intro a h) (cases h))
         "a variable cannot be replaced by something that contains it: (= (f a) a)")
(refused (forall ((n : Nat)) (= n n)) ((intro n) (cases n (zero (rfl)))) "no clause for Nat.succ")
(refused (forall ((n : Nat)) (= n n)) ((intro n) (cases n (zero (skip)) ((succ k) (rfl))))
         "unsolved goals ⊢ (= 0 0)")
(refused (forall ((n : Nat)) (= n n)) ((intro n) (cases n (zero (rfl)) ((succ k ih) (rfl))))
         "too many names (succ k ih)")
(refused p ((cases f)) "not a member of an inductive type f of type (-> Nat Nat)")
(refused (-> (exists ((n : Nat)) (= n n)) Nat) ((intro h) (cases h))
         "a proof may only be taken apart to make another proof, and this is not one: Nat")

;; ---------------------------------------------------------------------------
;; Equations
;; ---------------------------------------------------------------------------

(leaves (forall ((a b : Nat)) (-> (= a b) (= (f a) (+ a b)))) ((intro a b h) (rewrite h))
        "a : Nat" "b : Nat" "h : (= a b)" "⊢ (= (f b) (+ b b))")
(leaves (forall ((a b : Nat)) (-> (= a b) (= (f a) (+ a b)))) ((intro a b h) (rewrite (<- h)))
        "a : Nat" "b : Nat" "h : (= a b)" "⊢ (= (f a) (+ a a))")
(leaves (forall ((a b : Nat)) (= (f (+ a b)) (+ (+ a b) a))) ((intro a b) (rewrite add_comm))
        "a : Nat" "b : Nat" "⊢ (= (f (+ b a)) (+ (+ b a) a))")
(leaves (= (double 3) 5) ((rewrite double)) "⊢ (= (Nat.succ (Nat.succ (double 2))) 5)")
(leaves (= (double 3) 5) ((rewrite double double double double)) "⊢ (= 6 5)")
(refused (= (f 1) 5) ((rewrite double)) "no equation of double applies to (= (f 1) 5)")
;; What an equation needs comes afterwards.
(leaves (= (f (f 3)) 5) ((rewrite f_twice)) "⊢ (= 3 5)" "⊢ (= (f 3) 0)")
(refused (= 1 1) ((rewrite add_comm)) "nothing to rewrite: no (+ ?m7 ?m8) in (= 1 1)")
(refused (-> p q) ((intro h) (rewrite h)) "not an equation p")
(refused (forall ((a : Nat)) (= (fun ((x : Nat)) (+ x a)) f)) ((intro a) (rewrite add_comm))
         "nothing to rewrite: no (+ ?m13 ?m14) in (= (fun ((x : Nat)) (+ x a)) f)")
(proves (= (double 3) 6) (rw double double double double))
(leaves (= (f 0) 1) ((rewrite add_comm)) "nothing to rewrite: no (+ ?m8 ?m9) in (= (f 0) 1)")
(leaves (= (twice 1) (f 2)) ((rw twice)) "⊢ (= (+ 1 1) (f 2))")
(leaves (= (twice 1) (f 2)) ((unfold twice)) "⊢ (= (+ 1 1) (f 2))")
;; Inside of a field as well.
(inductive Pair Type (Pair.mk (-> Nat Nat Pair)))
(def (both-of (n : Nat)) Pair (Pair.mk n n))
(leaves (forall ((g : (-> Nat Pair)) (a b : Nat)) (-> (= a b) (= (proj Pair 0 (g a)) 1))) ((intro g a b h) (rw h))
  "g : (-> Nat Pair)" "a : Nat" "b : Nat" "h : (= a b)" "⊢ (= (proj Pair 0 (g b)) 1)")
(leaves (= (proj Pair 0 (both-of 1)) 2) ((unfold both-of)) "⊢ (= (proj Pair 0 (Pair.mk 1 1)) 2)")
(leaves (= (f (double 2)) 5) ((simp only double)) "⊢ (= (f 4) 5)")
(refused (= (f 1) 5) ((simp only double)) "simp only made no progress on (= (f 1) 5)")
(refused (= (+ (f 1) 2) 5) ((simp only add_comm)) "simp only comes to no end; steps so far: 200")
(refused p ((unfold twice)) "nothing to unfold: no twice in p")
(refused p ((unfold f)) "not a definition f")

;; ---------------------------------------------------------------------------
;; Tactics that take tactics
;; ---------------------------------------------------------------------------

(proves p (first (rfl) (assumption) (sorry)))
(refused p ((first (rfl) (assumption))) "every alternative failed")
(refused p ((first)) "every alternative failed")
(leaves (and p q) ((try (constructor) (rfl))) "⊢ (and p q)")
(leaves (and p q) ((try (constructor))) "⊢ p" "⊢ q")
(leaves (-> p q r p) ((repeat (intro))) "_ : p" "_ : q" "_ : r" "⊢ p")
(refused p ((repeat (skip))) "repeat comes to no end; rounds so far: 1000")
(leaves (-> p (and p p)) ((intro h) (constructor) (all_goals (exact h))) "no goals")
(leaves (and (= 1 1) p) ((constructor) (all_goals (try (rfl)))) "⊢ p")
(leaves (-> p p) ((begin (intro h) (skip))) "h : p" "⊢ p")
(proves (and p p) (constructor) (first (rfl) (begin (sorry) (sorry))))
;; What a `by` proves can depend on what the one before it makes.
(test-equal "two blocks in one term" 'ok
  (example (exists ((n : Nat)) (= n 3)) (Exists.intro (by (exact 3)) (by (rfl)))))
(proves (-> p (exists ((n : Nat)) (and p (= n 3))))
        (intro h) (refine (Exists.intro (by (exact 3)) (And.intro (by (first (rfl) (exact h))) (by (rfl))))))
;; A step that fails deep inside takes everything back, also the goals of a `by` in a term.
(leaves (and True p) ((constructor) (try (exact (by (have (x : True) True.intro) (exact False))))) "⊢ True" "⊢ p")
(leaves (and True p) ((constructor) (try (simp only (the (= 1 2) (by (rfl)))))) "⊢ True" "⊢ p")
(leaves (and (= 1 1) p) ((constructor) (try (rfl) (rfl) (rfl))) "⊢ (= 1 1)" "⊢ p")

;; ---------------------------------------------------------------------------
;; Things that are not tactics, and too little or too much
;; ---------------------------------------------------------------------------

(refused p ((nothing)) "unknown tactic nothing")
(refused p (5) "unknown tactic 5")
(refused p () "example is refused\n  unsolved goals ⊢ p")
(refused p ((constructor 5)) "wrong number of arguments, wanted are ()")
(refused p ((exact)) "wrong number of arguments, wanted are (x)")
(refused True ((exact True.intro) (rfl)) "no goals left")
(refused (and True True) ((constructor) (exact True.intro)) "unsolved goals ⊢ True")
(refused p ((have h True.intro)) "malformed (h)")
(refused (forall ((n : Nat)) (= n n)) ((intro 5)) "not a name 5")
(refused (forall ((n : Nat)) (= n n)) ((intro n) (cases n 5)) "malformed 5")
(refused (forall ((n : Nat)) (= n n)) ((intro n) (induction n (zero (rfl)) ((succ 5 ih) (rfl))))
         "not a name 5")
(refused (= 1 1) ((rw (<-))) "malformed (<-)")
(refused (= 1 1) ((simp add_comm)) "only (simp only equation ...) is understood here")
(refused (= (+ 1 2) 3) ((simp only nobody add_comm)) "unknown name nobody")

;; The whole message has the step and the goal it stood before.
(test-equal "a message" "theorem t is refused\n  at (exact h)\n  type mismatch h has type (= a b) but is expected to have type (= b a)\n  the goal was: (= b a)" (outcome (theorem (t (a b : Nat)) (-> (= a b) (= b a)) (by (intro h) (exact h)))))

;; ---------------------------------------------------------------------------
;; Watching, and leaving out
;; ---------------------------------------------------------------------------

(test-equal "show-proof"
  '("--- after (intro h)" "h : (and p q)" "⊢ q" "--- after (cases h)" "_ : p" "_ : q" "⊢ q"
    "--- after (assumption)" "no goals")
  (let ((out (open-output-string)))
    (parameterize ((current-output-port out))
      (show-proof (-> (and p q) q) (by (intro h) (cases h) (assumption))))
    (lines (get-output-string out))))
(test-equal "sorry is an axiom" '((by_sorry p sorry) (uses_it p q sorry))
  (begin (theorem by_sorry p (by (sorry)))
         (theorem uses_it (or p q) (by (left) (exact by_sorry)))
         (map (lambda (n) (cons n (axioms-used (proof-environment) n))) '(by_sorry uses_it))))

;; A hypothesis that says just that is found before the kernel gives up on another (#1262).
(theorem (the_right_one (n m : Nat) (h : (= (* n 20) 0)) (k : (= (* m 20) 0))) (= (* n 20) 0)
  (by (assumption)))
;; The step that is named is the one that was written, not what it tried on the way.
(test-equal "after rw" "theorem t is refused\n  at (rw h)\n  unsolved goals ⊢ (= b c)\n  the goal was: (= a c)"
  (outcome (theorem t (forall ((a b c : Nat)) (-> (= a b) (= a c))) (by (intro a b c h) (rw h)))))

;; Nobody asked for the rfl after rw, so it is no error if the kernel gives up on it (#1269).
(set-step-limit! 20000)
(theorem (rw_then_exact (n m k : Nat) (h : (= k (* m 20))) (g : (= (* n 20) (* m 20)))) (= (* n 20) k)
  (by (rw h) (exact g)))
(test-equal "rfl was asked for" "(kernel) gave up; steps allowed: 20000"
  (why (outcome (theorem t (forall ((n m : Nat)) (-> (= (* n 20) (* m 20)) (= (* n 20) (* m 20))))
                  (by (intro n m g) (first (rfl) (exact g)))))))
(set-step-limit! 5000000)

;; `apply` guesses no level (#1267); a constant behind a variable of its name is marked (#1268).
(axiom (at_level (implicit A : (Sort u)) (implicit a : A) (B : (Sort (max 1 u)))) (= a a))
(theorem (level_later (p : Prop) (h : p)) (= h h) (by (apply (at_level Nat))))
(def (Neg (p : Prop)) Prop (-> p False))
(test-equal "two called False" "theorem t is refused
  at (exact h)
  type mismatch h has type False but is expected to have type _root_.False
  the goal was: _root_.False"
  (outcome (theorem t (forall ((False : Prop)) (Neg False)) (by (intro False) (unfold Neg) (intro h) (exact h)))))

;; Notations can be named.
(theorem (not_not_intro (p : Prop) (h : p)) (not (not p)) (by (unfold not) (intro k) (exact (k h))))
(theorem (plus_zero (a : Nat)) (= (+ a 0) a) (by (rw +)))

;; What a `let` has bound keeps its arguments, and _root_.x is the constant in `rw` and `unfold` too.
(axiom (swap (a b : Nat)) (= (+ a b) (+ b a)))
(theorem (let_bound (a b c : Nat)) (= (+ (+ a c) (+ b a)) (+ (+ a c) (+ a b)))
  (let ((e (swap b a))) (by (rw e))))
(axiom (hides (n : Nat)) (= (* n 7) 0))
(theorem (root_rw (hides : Nat) (b : Nat)) (= (* b 7) 0) (by (rw _root_.hides)))
(theorem (root_unfold (Neg : Nat)) (-> (_root_.Neg False) True) (by (unfold _root_.Neg) (intro h) (exact True.intro)))
(theorem (root_rw_def (Neg : Nat)) (-> (_root_.Neg False) True) (by (rw _root_.Neg) (intro h) (exact True.intro)))
(theorem (root_plus (Nat.add a : Nat)) (= (_root_.Nat.add a 0) a) (by (rw _root_.Nat.add)))

;; What a tactic writes itself is the constant, whatever the variables are called (#1603).
(def (lower (n : Nat)) Nat (match n (zero 0) ((succ k) (lower k))))
(define-syntax proved
  (syntax-rules () ((_ form ...) (begin (test-equal (written 'form) "accepted" (outcome form)) ...))))
(proved
 (theorem (hides_equation (lower.eq_2 n : Nat)) (= (lower (Nat.succ n)) (lower n)) (by (rw lower)))
 (theorem (hides_equations (lower.eq_1 lower.eq_2 : Nat)) (= (lower 2) 0) (by (simp only lower)))
 (theorem (hides_rfl (Eq.refl : Nat)) (= 1 1) (by (rfl)))
 (theorem (hides_rw_rfl (Eq.refl : Nat)) (= (+ 1 1) 2) (by (rw Nat.add)))
 (theorem (hides_symm (Eq.symm : Nat) (h : (= 1 2))) (= 2 1) (by (symm) (exact h)))
 (theorem (hides_exfalso (False.elim : Nat) (h : False)) (= 1 2) (by (exfalso) (exact h)))
 (theorem (hides_contradiction (False.elim : Nat) (h : False)) (= 1 2) (by (contradiction)))
 (theorem (hides_exists (Exists.intro : Nat)) (exists (x) (= x 2)) (by (exists 2) (rfl)))
 (theorem (hides_constructor (And.intro : Nat)) (and True True) (by (constructor) (exact True.intro) (exact True.intro)))
 (theorem (hides_left (Or.inl : Nat)) (or True False) (by (left) (exact True.intro)))
 (theorem (hides_right (Or.inr : Nat)) (or False True) (by (right) (exact True.intro)))
 (theorem (hides_sorry (sorry : Nat)) (= 1 2) (by (sorry))))
(test-equal "the equation of lower, and not the variable" "unsolved goals ⊢ (= (lower n) 5)"
  (why (outcome (theorem (t (n : Nat) (lower.eq_2 : (= (lower (Nat.succ n)) 5))) (= (lower (Nat.succ n)) 5) (by (rw lower))))))
;; A question changes nothing, also in the middle of a proof.
(define-tactic (asks) (print axioms f_twice) (write (axioms And.left)))
(test-equal "a tactic asks for axioms" "'f_twice' depends on axioms: (f_twice f)\n()accepted"
  (let* ((out (open-output-string))
         (said (outcome (parameterize ((current-output-port out)) (example (-> p q p) (by (intro h) (asks) (intro k) (exact h)))))))
    (string-append (get-output-string out) said)))
(test-equal "and a message shows it as the constant" '("  at (exact _root_.Eq.refl)" "  at (exact Eq.refl)")
  (list (cadr (lines (outcome (theorem (t (Eq.refl : Nat)) (= 1 2) (by (rfl))))))
        (cadr (lines (outcome (theorem (t (n : Nat)) (= 1 2) (by (rfl))))))))

;; ---------------------------------------------------------------------------
;; Tactics that lie
;; ---------------------------------------------------------------------------

;; It closes any goal with the proof of True, and one with nothing at all.
(define-tactic (trust_me) (close-goal! (car (current-goals)) (mk-const 'True.intro '())))
(define-tactic (forget_it)
  (close-goal! (car (current-goals)) (new-hole (goal-type (car (current-goals))) '())))
(define-tactic (same_thing)
  (let ((g (car (current-goals)))) (close-goal! g (mk-app (mk-const 'f '()) (mk-const 'True.intro '())))))
(proves True (trust_me))
(test-equal "a lie"
  "(kernel) type mismatch: True.intro has type True but is expected to have type (= 1 2)"
  (why (outcome (theorem one_is_two (= 1 2) (by (trust_me))))))
(test-equal "a gap" "cannot work out a part of (by (forget_it)) ((?m7 : (= 1 2)))"
  (why (outcome (theorem one_is_two (= 1 2) (by (forget_it))))))
(test-equal "nonsense"
  "(kernel) type mismatch: True.intro has type True but is expected to have type Nat"
  (why (outcome (theorem one_is_two (= 1 2) (by (same_thing))))))
(test-equal "and a definition"
  "(kernel) type mismatch: True.intro has type True but is expected to have type (= 1 2)"
  (why (outcome (def one_is_two (= 1 2) (by (trust_me))))))
(test-equal "nothing of it was kept" #f (environment-ref (proof-environment) 'one_is_two))

(test-end)
