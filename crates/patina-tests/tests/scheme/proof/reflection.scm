;; Proof by reflection, the idea behind Lean's `decide`: write a test, prove once that it
;; is right, and from then on running the test is the proof.
;;
;; Chapter 13 of docs/PROOF_LIBRARY.md is about it.

(import (scheme base) (patina proof) (patina proof kernel) (srfi 64))

(test-begin "proof reflection")

(inductive Bool Type (Bool.false Bool) (Bool.true Bool))
(inductive Even (-> Nat Prop)
  (Even.zero (Even 0))
  (Even.step (forall ((n : Nat)) (-> (Even n) (Even (Nat.succ (Nat.succ n)))))))

(def (flip (b : Bool)) Bool (match b (false Bool.true) (true Bool.false)))
(def (even? (n : Nat)) Bool (match n (zero Bool.true) ((succ k) (flip (even? k)))))

;; (Claims b p) is p if b is true, and says nothing otherwise.
(def (Claims (b : Bool) (p : Prop)) Prop (match b (false True) (true p)))

(theorem (two_more (b : Bool) (k : Nat))
  (-> (Claims b (Even k)) (Claims (flip (flip b)) (Even (Nat.succ (Nat.succ k)))))
  (match b (false (fun (_) True.intro)) (true (Even.step k))))
(theorem (even?_is_right (n : Nat))
  (and (Claims (even? n) (Even n)) (Claims (flip (even? n)) (Even (Nat.succ n))))
  (by (induction n
        (zero (exact (And.intro Even.zero True.intro)))
        ((succ k ih) (exact (And.intro (And.right ih) (two_more (even? k) k (And.left ih))))))))

;; The kernel runs even? on 100, and that is the proof.
(theorem even_100 (Even 100) (And.left (even?_is_right 100)))
(test-equal "100 is even, on no axiom" '() (axioms-used (proof-environment) 'even_100))

;; For 3 the test answers no, and then the theorem about it says nothing.
(define-syntax said
  (syntax-rules ()
    ((_ form)
     (let ((out (open-output-string)))
       (parameterize ((current-output-port out)) form)
       (get-output-string out)))))
(test-equal "what is claimed of 4" "(Even 4)\n" (said (reduce (Claims (even? 4) (Even 4)))))
(test-equal "and of 3" "True\n" (said (reduce (Claims (even? 3) (Even 3)))))
(test-equal "3 is not proved even" 'refused
  (guard (e ((error-object? e) 'refused))
    (theorem even_3 (Even 3) (And.left (even?_is_right 3)))))

(test-end "proof reflection")
