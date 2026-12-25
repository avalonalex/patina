;;; A fact that the checker cannot find, proved in (patina proof) and used in a program.
(import (scheme base) (scheme write) (patina proof) (patina typed) (patina typed proof))

(include "files/laws.scm")

;; r + (k + 1) = h and c + (j + 1) = w; then (r * w + c) + (j + k * w + 1) = h * w.
(theorem (rest_of_row (c j w m : Nat))
  (-> (= (+ c (Nat.succ j)) w) (= (+ c (Nat.succ (+ j m))) (+ m w)))
  (by (intro e) (rw (<- e) (add_comm m (+ c (Nat.succ j))) add_assoc succ_add)))
(theorem (index_in_matrix (r c w h : Nat))
  (-> (exists ((k : Nat)) (= (+ r (Nat.succ k)) h)) (exists ((j : Nat)) (= (+ c (Nat.succ j)) w))
      (exists ((i : Nat)) (= (+ (+ (* r w) c) (Nat.succ i)) (* h w))))
  (by (intro in_h in_w)
      (cases in_h ((intro k ek)
                                 (cases in_w ((intro j ej)
                                               (exists (+ j (* k w)))
                                               (rw (<- ek) add_mul succ_mul add_assoc
                                                   (rest_of_row c j w (* k w) ej))))))))

(typed
  (define-lemma index-in-matrix
                (-> (r : Natural) (c : Natural) (w : Natural) (h : Natural where (< r h) (< c w))
                    (p : Void where (< (+ (* r w) c) (* h w))))
                by index_in_matrix)
  (: matrix-ref (All (A) (-> (cells : (Vectorof A)) (width : Natural)
                             (height : Natural where (= (vector-length cells) (* height width)))
                             (i : Natural where (< i height)) (j : Natural where (< j width)) A)))
  (define (matrix-ref cells width height i j)
    (index-in-matrix i j width height)
    (vector-ref cells (+ (* i width) j)))
  (write (matrix-ref (vector 1 2 3 4 5 6) 3 2 1 1)) (newline))

;; 1 + 2 + ... + n is half of n * (n + 1), and that is a whole number: n * (n + 1) is never odd.
(def (sum (n : Nat)) Nat (match n (zero 0) ((succ k) (+ (sum k) (+ k 1)))))
(theorem (gauss (n : Nat)) (= (* 2 (sum n)) (* n (+ n 1)))
  (by (induction n (zero (rfl)) ((succ k ih) (rw sum mul_add ih (<- add_mul) mul_comm)))))
(def (Odd (n : Nat)) Prop (match n (zero False) ((succ k) (not (Odd k)))))
(theorem (twice_is_not_odd (k : Nat)) (not (Odd (* 2 k)))
  (by (induction k (zero (intro h) (exact h)) ((succ k ih) (intro h) (exact (h ih))))))
(theorem (never_odd_proof (n q : Nat)) (not (= (* n (+ n 1)) (+ (* 2 q) 1)))
  (by (intro e) (apply (twice_is_not_odd (sum n))) (rw gauss e) (exact (twice_is_not_odd q))))
(typed
  (define-lemma never-odd
                (-> (n : Natural) (q : Natural)
                    (p : Void where (not (= (* n (+ n 1)) (+ (* 2 q) 1)))))
                by never_odd_proof)
  (: sum-to (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
  (define (sum-to n)
    (let ((q (quotient (* n (+ n 1)) 2)))
      (never-odd n q)
      q))
  (write (sum-to 100)) (newline))

(define (try forms)
  (forget-program!)
  (display (if (check-forms forms) "accepted" "refused"))
  (newline)
  (newline))
;; without the lemma; with a lemma that says too much; with a theorem that nobody has proved
(try '((: sum-to (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
       (define (sum-to n) (quotient (* n (+ n 1)) 2))))
(try '((define-lemma never-odd
                     (-> (n : Natural) (q : Natural)
                         (p : Void where (not (= (* n (+ n 2)) (+ (* 2 q) 1)))))
                     by never_odd_proof)))
(try '((define-lemma index-in-matrix
                     (-> (r : Natural) (c : Natural) (w : Natural) (h : Natural where (< r h))
                         (p : Void where (< (+ (* r w) c) (* h w))))
                     by index_in_matrix)))
(theorem (wrong (a b : Nat)) (exists ((k : Nat)) (= (+ a k) b)) sorry)
(try '((define-lemma everything-is-small (-> (a : Natural) (b : Natural) (p : Void where (<= a b)))
                     by wrong)))
(try '((define-lemma of-integers (-> (a : Integer) (p : Void where (<= a (* a a)))) by wrong)))

;; What a lemma says and what its theorem says are the same.  So a lemma does not see the names of
;; the program, its arguments have different names, and it gives nothing back.
(theorem (zero_le (n : Nat)) (exists ((k : Nat)) (= (+ Nat.zero k) n))
  (by (exists n) (exact (zero_add n))))
(def limit Nat 5)
(theorem (upto (n : Nat))
  (-> (exists ((k : Nat)) (= (+ n k) 5)) (exists ((k : Nat)) (= (+ n k) limit)))
  (by (intro h) (exact h)))
(theorem (itself (a b : Nat))
  (-> (exists ((k : Nat)) (= (+ b k) 2)) (exists ((k : Nat)) (= (+ b k) 2)))
  (by (intro h) (exact h)))
(try '((define limit 1)
       (define-lemma small (-> (a : Natural where (<= a 5)) (p : Void where (<= a limit))) by upto)
       (: f (-> (n : Natural where (<= n 5)) Integer))
       (define (f n) (small n) (vector-ref (vector 1 2) n))
       (f 5)))
(try '((define-type Natural Integer)
       (define-lemma not-negative (-> (a : Natural) (p : Void where (<= 0 a))) by zero_le)
       (: f (-> Integer Integer))
       (define (f n) (not-negative n) (quotient 5 (+ n 1)))
       (f -1)))
(try '((define-lemma small
                     (-> (a : Natural where (<= a 2)) (a : Natural) (p : Void where (<= a 2)))
                     by itself)
       (define (f n) (small 0 n) (vector-ref (vector 'a 'b 'c) n))
       (f 3)))
(try '((define-lemma one (-> (a : Natural) (r : Integer where (<= 0 a))) by zero_le)
       (+ 1 (one 5))))
(axiom (all_equal (a b : Nat)) (= a b))
(try '((define-lemma equal (-> (a : Natural) (b : Natural) (p : Void where (= a b))) by all_equal)))
