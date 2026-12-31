;; Lemmas for `(patina typed)` that are theorems of `(patina proof)` (#1313): a procedure that does
;; nothing, and whose type is a fact about its arguments.  See docs/TYPED_LIBRARY.md, chapter 15.
;; What a lemma says and what its theorem proves have to be the same, and most of these are about names
;; that could mean one thing here and another one there.
;;
;; (gives value form ...)       is a typed form that is accepted and gives this value.
;; (says (line ...) form ...)   is one that is refused with these words.
(import (scheme base) (scheme write) (srfi 64) (patina proof) (patina typed) (patina typed proof)
        (prefix (patina proof kernel) k:))

(define (lines text)
  (let ((in (open-input-string text)))
    (let next ((l '()))
      (let ((line (read-line in))) (if (eof-object? line) (reverse l) (next (cons line l)))))))
(define (run thunk)                     ; the value, or what the checker says
  (let* ((said (open-output-string))
         (value (parameterize ((current-error-port said))
                  (guard (e ((error-object? e) (error-object-message e))) (thunk)))))
    (if (equal? value "typed: this program is refused, and was not run") (lines (get-output-string said))
        (list 'it-gives value))))
(define-syntax gives
  (syntax-rules ()
    ((_ name value form ...) (test-equal name '(it-gives value) (run (lambda () (typed form ...)))))))
(define-syntax says
  (syntax-rules ()
    ((_ name (line ...) form ...) (test-equal name '(line ...) (run (lambda () (typed form ...)))))))

(test-begin "typed-check-lemmas")

;;; The usual laws of + and *, from crates/patina-tests/tests/scheme/proof/ladder.scm.
(theorem (zero_add (n : Nat)) (= (+ 0 n) n)
  (by (induction n (zero (rfl)) ((succ k ih) (exact (congrArg Nat.succ ih))))))
(theorem (succ_add (n m : Nat)) (= (+ (Nat.succ n) m) (Nat.succ (+ n m)))
  (by (induction m (zero (rfl)) ((succ k ih) (exact (congrArg Nat.succ ih))))))
(theorem (add_comm (n m : Nat)) (= (+ n m) (+ m n))
  (by (induction m (zero (rw zero_add)) ((succ k ih) (rw Nat.add ih succ_add)))))
(theorem (add_assoc (n m k : Nat)) (= (+ (+ n m) k) (+ n (+ m k)))
  (by (induction k (zero (rfl)) ((succ k ih) (exact (congrArg Nat.succ ih))))))
(theorem (add_right_comm (n m k : Nat)) (= (+ (+ n m) k) (+ (+ n k) m))
  (by (rw add_assoc (add_comm m k) (<- add_assoc))))
(theorem (zero_mul (n : Nat)) (= (* 0 n) 0)
  (by (induction n (zero (rfl)) ((succ k ih) (exact ih)))))
(theorem (succ_mul (n m : Nat)) (= (* (Nat.succ n) m) (+ (* n m) m))
  (by (induction m (zero (rfl))
                 ((succ k ih) (rw Nat.mul ih Nat.mul Nat.add Nat.add add_right_comm)))))
(theorem (mul_comm (n m : Nat)) (= (* n m) (* m n))
  (by (induction m (zero (rw zero_mul Nat.mul)) ((succ k ih) (rw Nat.mul ih succ_mul)))))
(theorem (mul_add (k m n : Nat)) (= (* k (+ m n)) (+ (* k m) (* k n)))
  (by (induction n (zero (rfl)) ((succ n ih) (rw Nat.add Nat.mul ih Nat.mul add_assoc)))))
(theorem (add_mul (m n k : Nat)) (= (* (+ m n) k) (+ (* m k) (* n k)))
  (by (rw mul_comm mul_add (mul_comm k m) (mul_comm k n))))

;; r + (k + 1) = h and c + (j + 1) = w; then (r * w + c) + (j + k * w + 1) = h * w.
(theorem (rest_of_row (c j w m : Nat))
  (-> (= (+ c (Nat.succ j)) w) (= (+ c (Nat.succ (+ j m))) (+ m w)))
  (by (intro e) (rw (<- e) (add_comm m (+ c (Nat.succ j))) add_assoc succ_add)))
(theorem (index_in_matrix (r c w h : Nat))
  (-> (exists ((k : Nat)) (= (+ r (Nat.succ k)) h)) (exists ((j : Nat)) (= (+ c (Nat.succ j)) w))
      (exists ((i : Nat)) (= (+ (+ (* r w) c) (Nat.succ i)) (* h w))))
  (by (intro in_h in_w)
      (cases in_h
        ((intro k ek)
         (cases in_w
           ((intro j ej)
            (exists (+ j (* k w)))
            (rw (<- ek) add_mul succ_mul add_assoc (rest_of_row c j w (* k w) ej))))))))
(gives "an index in a matrix" 5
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
  (matrix-ref (vector 1 2 3 4 5 6) 3 2 1 1))

;; 1 + 2 + ... + n is half of n * (n + 1), and that is a whole number: n * (n + 1) is never odd.
(def (sum (n : Nat)) Nat (match n (zero 0) ((succ k) (+ (sum k) (+ k 1)))))
(theorem (gauss (n : Nat)) (= (* 2 (sum n)) (* n (+ n 1)))
  (by (induction n (zero (rfl)) ((succ k ih) (rw sum mul_add ih (<- add_mul) mul_comm)))))
(def (Odd (n : Nat)) Prop (match n (zero False) ((succ k) (not (Odd k)))))
(theorem (twice_is_not_odd (k : Nat)) (not (Odd (* 2 k)))
  (by (induction k (zero (intro h) (exact h)) ((succ k ih) (intro h) (exact (h ih))))))
(theorem (never_odd_proof (n q : Nat)) (not (= (* n (+ n 1)) (+ (* 2 q) 1)))
  (by (intro e) (apply (twice_is_not_odd (sum n))) (rw gauss e) (exact (twice_is_not_odd q))))
(says "without the lemma"
  ("sum-to: in (define (sum-to n) (quotient (* n (+ n 1)) 2))"
   "   I cannot see that (<= (+ n (* n n)) (* 2 (quotient (* n (+ n 1)) 2)))")
  (: sum-to (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
  (define (sum-to n) (quotient (* n (+ n 1)) 2)))
(typed
  (define-lemma never-odd
    (-> (n : Natural) (q : Natural) (p : Void where (not (= (* n (+ n 1)) (+ (* 2 q) 1)))))
    by never_odd_proof))
(gives "with it, from another form" 5050
  (use never-odd)
  (: sum-to (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
  (define (sum-to n) (let ((q (quotient (* n (+ n 1)) 2))) (never-odd n q) q))
  (sum-to 100))
(says "for other numbers it says nothing about these"
  ("sum-to: in (let ((q (quotient (* n (+ n 1)) 2))) (never-odd (+ n 1) q) q)"
   "   I cannot see that (<= (+ n (* n n)) (* 2 q))")
  (use never-odd)
  (: sum-to (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
  (define (sum-to n) (let ((q (quotient (* n (+ n 1)) 2))) (never-odd (+ n 1) q) q)))
(says "only for natural numbers" ("in (never-odd -1 2)" "   -1 has to be Natural") (use never-odd) (never-odd -1 2))

(test-group "what the theorem does not prove"
  (says "something else"
    ("never-odd: in (define-lemma never-odd (-> (n : Natural) (q : Natural) (p : ...)) ...)"
     "   the theorem never_odd_proof has to prove (forall ((n : Nat) (q : Nat)) (not (= (* n (+ n 2)) (+ (* 2 q) 1))))"
     "   type mismatch never_odd_proof has type (forall ((n q : Nat)) (not (= (* n (+ n 1)) (+ (* 2 q) 1)))) but is expected to have type (forall ((n q : Nat)) (not (= (* n (+ n 2)) (+ (* 2 q) 1))))")
    (define-lemma never-odd
      (-> (n : Natural) (q : Natural) (p : Void where (not (= (* n (+ n 2)) (+ (* 2 q) 1)))))
      by never_odd_proof))
  (test-equal "one condition too few" #f
    (check-forms '((define-lemma index-in-matrix
                     (-> (r : Natural) (c : Natural) (w : Natural) (h : Natural where (< r h))
                         (p : Void where (< (+ (* r w) c) (* h w))))
                     by index_in_matrix))))
  (says "there is no such theorem"
    ("small: in (define-lemma small (-> (a : Natural) (p : Void where (<= 0 a))) ...)"
     "   the theorem not_there has to prove (forall ((a : Nat)) (exists ((k : Nat)) (= (+ 0 k) a)))"
     "   unknown name not_there")
    (define-lemma small (-> (a : Natural) (p : Void where (<= 0 a))) by not_there)))

(theorem (wrong (a b : Nat)) (exists ((k : Nat)) (= (+ a k) b)) sorry)
(theorem (from_wrong (a b : Nat)) (exists ((k : Nat)) (= (+ a k) b)) (wrong a b))
(axiom (all_equal (a b : Nat)) (= a b))
(axiom propext False)                   ; Lean's axiom of this name says something else
(theorem (all_equal_too (a b : Nat)) (= a b) (False.elim propext))
(test-group "what somebody only believes"
  (says "a hole in the proof"
    ("small: in (define-lemma small (-> (a : Natural) (b : Natural) (p : Void ...)) ...)"
     "   the proof of wrong has a hole: sorry")
    (define-lemma small (-> (a : Natural) (b : Natural) (p : Void where (<= a b))) by wrong))
  (says "a hole in one that it uses"
    ("small: in (define-lemma small (-> (a : Natural) (b : Natural) (p : Void ...)) ...)"
     "   the proof of from_wrong has a hole: sorry")
    (define-lemma small (-> (a : Natural) (b : Natural) (p : Void where (<= a b))) by from_wrong))
  (says "an axiom"
    ("equal: in (define-lemma equal (-> (a : Natural) (b : Natural) (p : Void ...)) ...)"
     "   the theorem all_equal rests on the axiom all_equal"
     "   if you believe it, say so: define a procedure that does nothing, and"
     "   write (believe ...) for its type")
    (define-lemma equal (-> (a : Natural) (b : Natural) (p : Void where (= a b))) by all_equal))
  (says "an axiom with a good name"
    ("equal: in (define-lemma equal (-> (a : Natural) (b : Natural) (p : Void ...)) ...)"
     "   the theorem all_equal_too rests on the axiom propext"
     "   if you believe it, say so: define a procedure that does nothing, and"
     "   write (believe ...) for its type")
    (define-lemma equal (-> (a : Natural) (b : Natural) (p : Void where (= a b))) by all_equal_too)))

(theorem (zero_le (n : Nat)) (exists ((k : Nat)) (= (+ Nat.zero k) n))
  (by (exists n) (exact (zero_add n))))
(def limit Nat 5)
(theorem (upto (n : Nat))
  (-> (exists ((k : Nat)) (= (+ n k) 5)) (exists ((k : Nat)) (= (+ n k) limit)))
  (by (intro h) (exact h)))
(theorem (itself (a b : Nat))
  (-> (exists ((k : Nat)) (= (+ b k) 2)) (exists ((k : Nat)) (= (+ b k) 2)))
  (by (intro h) (exact h)))
(theorem (some_k (k m : Nat)) (exists ((l : Nat)) (= (+ k l) (+ k m))) (by (exists m) (rfl)))
(theorem (some_number (k m : Nat)) (exists ((l : Nat)) (= (+ l l) (+ l l))) (by (exists m) (rfl)))
(test-group "names"
  (says "a variable of the program"
    ("small: in (define-lemma small (-> (a : Natural where (<= a 5)) (p : Void ...)) ...)"
     "   nothing with this name is known here: limit")
    (define limit 1)
    (define-lemma small (-> (a : Natural where (<= a 5)) (p : Void where (<= a limit))) by upto)
    (: f (-> (n : Natural where (<= n 5)) Integer))
    (define (f n) (small n) (vector-ref (vector 1 2) n))
    (f 5))
  (gives "a type of the program has the name Natural, and here it is that of numbers" 5
    (define-type Natural Integer)
    (define-lemma not-negative (-> (a : Natural) (p : Void where (<= 0 a))) by zero_le)
    (not-negative 5) 5)
  (says "so it is not for this one"
    ("f: in (not-negative n)" "   n is Integer and has to be Natural" "   it is not so if (= n -1)")
    (define-type Natural Integer)
    (define-lemma not-negative (-> (a : Natural) (p : Void where (<= 0 a))) by zero_le)
    (: f (-> Integer Integer)) (define (f n) (not-negative n) (quotient 5 (+ n 1)))
    (f -1))
  (says "two arguments with one name"
    ("small: in (define-lemma small (-> (a : Natural where (<= a 2)) (a : Natural) ...) ...)"
     "   this type cannot be a lemma: two things in it have one name: a")
    (define-lemma small (-> (a : Natural where (<= a 2)) (a : Natural) (p : Void where (<= a 2))) by itself)
    (define (f n) (small 0 n) (vector-ref (vector 'a 'b 'c) n))
    (f 3))
  (gives "an argument with the name of the number that is there" 1
    (define-lemma more (-> (k : Natural) (m : Natural) (p : Void where (<= k (+ k m)))) by some_k)
    (more 1 2) 1)
  (test-equal "and that is another one" #f
    (check-forms '((define-lemma more (-> (k : Natural) (m : Natural) (p : Void where (<= k m))) by some_number))))
  (gives "a procedure of the program has the name of one in a test" 1
    (: + (-> Integer Integer Integer)) (define (+ a b) (- a b))
    (define-lemma more (-> (k : Natural) (m : Natural) (p : Void where (<= k (+ k m)))) by some_k)
    (more 1 2) 1)
  (test-equal "a name that the prover has too" #t
    (check-forms '((define-lemma l (-> (Nat.add : Natural) (Nat : Natural) (p : Void where (<= Nat.add (+ Nat.add Nat))))
                     by some_k))))
  (says "it is assigned, and then it has to be true of the new value"
    ("in (lambda (n q) (if #f #f))"
     "   I cannot see that (not (= (+ n (* n n)) (+ (* 2 q) 1)))"
     "   it does not always give a value: an else is missing")
    (define-lemma never-odd
      (-> (n : Natural) (q : Natural) (p : Void where (not (= (* n (+ n 1)) (+ (* 2 q) 1)))))
      by never_odd_proof)
    (set! never-odd (lambda (n q) (if #f #f)))))

(theorem (times (a b : Nat)) (= (* a b) (* a b)) (by (rfl)))
(notation! '+ 'Nat.mul)
(says "the program has given another meaning to +"
  ("wrong: in (define-lemma wrong (-> (a : Natural) (b : Natural) (p : Void ...)) ...)"
   "   the theorem times has to prove (forall ((a : Nat) (b : Nat)) (= (* a b) (+ a b)))"
   "   type mismatch times has type (forall ((a b : Nat)) (= (* a b) (* a b))) but is expected to have type (forall ((a b : Nat)) (= (* a b) (Nat.add a b)))")
  (define-lemma wrong (-> (a : Natural) (b : Natural) (p : Void where (= (* a b) (+ a b)))) by times))
(notation! '+ 'Nat.add)

;; (_root_.x is the constant x.  But the kernel can be told of one with this very name.)
(let* ((env (proof-environment)) (mul (k:environment-ref env 'Nat.mul)))
  (k:add-definition! env '_root_.Nat.add '() (k:declaration-type mul) (k:declaration-value mul)))
(says "a constant with a name that one takes for that of another"
  ("wrong: in (define-lemma wrong (-> (a : Natural) (b : Natural) (p : Void ...)) ...)"
   "   the theorem times has to prove (forall ((a : Nat) (b : Nat)) (= (* a b) (+ a b)))"
   "   type mismatch times has type (forall ((a b : Nat)) (= (* a b) (* a b))) but is expected to have type (forall ((a b : Nat)) (= (* a b) (+ a b)))")
  (define-lemma wrong (-> (a : Natural) (b : Natural) (p : Void where (= (* a b) (+ a b)))) by times))

;; The proof hands over `(Type _)`, and so the theorem has a level that is still open.
(theorem (general (A : (Sort u)) (n : Nat)) (= (+ 0 n) n) (zero_add n))
(theorem (with_level (n : Nat)) (= (+ 0 n) n) (general (Type _) n))
(gives "a theorem for each level of types" 5
  (define-lemma level (-> (n : Natural) (p : Void where (= (+ 0 n) n))) by with_level) (level 5) 5)

;; The commands declare nothing with the name of a notation, but a program can tell the kernel.
(def (f (n : Nat)) Nat (match n (zero 0) ((succ k) (f k))))
(notation! 'f_zero 'all_equal)
(let* ((env (proof-environment)) (equation (k:environment-ref env 'f.eq_1)))
  (k:add-theorem! env 'f_zero '() (k:declaration-type equation) (k:declaration-value equation)))
(says "a notation with the name of a theorem"
  ("equal: in (define-lemma equal (-> (a : Natural) (b : Natural) (p : Void ...)) ...)"
   "   the theorem f_zero has to prove (forall ((a : Nat) (b : Nat)) (= a b))"
   "   type mismatch f_zero has type (= (f 0) 0) but is expected to have type (forall ((a b : Nat)) (= a b))")
  (define-lemma equal (-> (a : Natural) (b : Natural) (p : Void where (= a b))) by f_zero))

(define-syntax no-lemma                 ; the line after "in (define-lemma ...)"
  (syntax-rules ()
    ((_ line type)
     (test-equal line line
       (cadr (run (lambda () (typed (define-lemma l type by zero_le)))))))))
(define-syntax states
  (syntax-rules () ((_ name type statement) (test-equal name 'statement (statement-of 'type)))))
(test-group "types that are no lemmas"
  (no-lemma "   this type cannot be a lemma: each argument is (x : Natural) or (x : Natural where test ...), and not (a : Integer)"
    (-> (a : Integer) (p : Void where (<= 0 a))))
  (no-lemma "   this type cannot be a lemma: it ends with (y : Void where test ...), and not with (r : Integer where (<= 0 a))"
    (-> (a : Natural) (r : Integer where (<= 0 a))))
  (no-lemma "   this type cannot be a lemma: it ends with (y : Void where test ...), and not with Void"
    (-> (a : Natural) Void))
  (no-lemma "   this type cannot be a lemma: it is a type with ->, and not Natural" Natural)
  (no-lemma "   this type cannot be a lemma: each argument is (x : Natural) or (x : Natural where test ...), and not Natural"
    (-> Natural (p : Void where (<= 0 1))))
  (no-lemma "   this type cannot be a lemma: numbers are 0, 1, 2 ... there, with + and *, and this is something else: (- a 1)"
    (-> (a : Natural) (p : Void where (<= 0 (- a 1)))))
  (no-lemma "   this type cannot be a lemma: numbers are 0, 1, 2 ... there, with + and *, and this is something else: -1"
    (-> (a : Natural) (p : Void where (<= -1 a))))
  (no-lemma "   this type cannot be a lemma: a number in it is 1000 at most, and not 1000000000"
    (-> (a : Natural) (p : Void where (<= a 1000000000))))
  (no-lemma "   this type cannot be a lemma: each argument needs a name, and this is none: _"
    (-> (_ : Natural) (p : Void where (<= 0 1))))
  (no-lemma "   this type cannot be a lemma: a test in it compares numbers, and this does not: (even? a)"
    (-> (a : Natural where (even? a)) (p : Void where (<= 0 a)))))
(test-group "statements"
  (states "with < and <=" (-> (r : Natural) (h : Natural where (< r h)) (p : Void where (<= (+ r 1) h)))
    (forall ((r : Nat) (h : Nat))
      (-> (exists ((k : Nat)) (= (+ r (Nat.succ k)) h)) (exists ((k : Nat)) (= (+ (+ r 1) k) h)))))
  (states "with several" (-> (a : Natural) (b : Natural) (c : Natural) (p : Void where (= a b c) (or (> a b) (>= a c))))
    (forall ((a : Nat) (b : Nat) (c : Nat))
      (and (and (= a b) (= b c))
           (or (exists ((k : Nat)) (= (+ b (Nat.succ k)) a)) (exists ((k : Nat)) (= (+ c k) a))))))
  (states "with an argument k" (-> (k : Natural) (p : Void where (<= (* k 2 3) k)))
    (forall ((k : Nat)) (exists ((k1 : Nat)) (= (+ (* (* k 2) 3) k1) k)))))

(test-end)
