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
