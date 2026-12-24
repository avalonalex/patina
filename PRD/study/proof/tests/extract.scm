;;; Checked definitions as ordinary Scheme.
(import (scheme base) (scheme write) (patina proof) (patina proof extract))

(def (pred (n : Nat)) Nat (match n (zero 0) ((succ k) k)))
(def (map (implicit A B : Type) (f : (-> A B)) (xs : (List A))) (List B)
  (match xs (nil List.nil) ((cons h t) (List.cons (f h) (map f t)))))
(def (reverse (implicit A : Type) (xs : (List A))) (List A)
  (match xs
    (nil List.nil)
    ((cons h t) (List.append (reverse t) (List.cons h List.nil)))))
(def (square (n : Nat)) Nat (* n n))
(def (squares (xs : (List Nat))) (List Nat) (map square xs))

(define (show name)
  (for-each (lambda (d) (write d) (newline))
            (extract-definitions (proof-environment) name)))
(for-each show '(pred Nat.mul reverse squares))
(define rev (extract-procedure (proof-environment) 'reverse))
(define sq (extract-procedure (proof-environment) 'squares))
(write (rev '(1 2 3 4))) (newline)
(write (sq '(3 4 5 1000))) (newline)

;; A function that comes out of a proof: its own argument is no part of the proof.
(def (add-one (p q : Prop) (h : (and p q)) (n : Nat)) Nat
  ((the (-> Nat Nat) (match h ((intro a b) (fun (k) (Nat.succ k))))) n))
(show 'add-one)
(write ((extract-procedure (proof-environment) 'add-one) 5)) (newline)
;; Names that mean something in the code: a variable gets another one, and a
;; definition is refused.
(def (first-of (car : (-> Nat Nat)) (list : (List Nat))) Nat (match list (nil 0) ((cons if cdr) (car if))))
(show 'first-of)
(write (((lambda (f) (lambda (xs) (f square xs))) (extract-procedure (proof-environment) 'first-of)) '(7 8))) (newline)
(def (cdr (xs : (List Nat))) (List Nat) (match xs (nil List.nil) ((cons h t) t)))
(display (guard (e ((error-object? e) (error-object-message e))) (show 'cdr) "*** ACCEPTED ***")) (newline)
