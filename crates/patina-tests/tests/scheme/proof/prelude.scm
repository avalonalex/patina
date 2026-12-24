
;; The prelude of `(patina proof)`: what every program starts with.  Whoever reads a theorem
;; reads it with these definitions in mind, so here they are, once more and by hand.

(import (scheme base) (scheme write)
        (patina proof) (patina proof kernel) (patina proof core) (patina proof file) (srfi 64))

(test-begin "proof prelude")

(define env (proof-environment))
(define-syntax printed
  (syntax-rules ()
    ((_ form ...)
     (let ((out (open-output-string)))
       (parameterize ((current-output-port out)) form ... #f)
       (get-output-string out)))))

;; `standard.scm` has the definitions in core notation, and `check-port` says which of a file's
;; are others.  There is no such line here, so the prelude and that list agree.
(test-equal "the prelude is what (patina proof file) takes it for"
  '("Checked: 53 declarations, 13 of them theorems.")
  (let* ((text (let ((out (open-output-string))) (write-declarations env out) (get-output-string out)))
         (said (printed (check-port (open-input-string text)))))
    (let loop ((i 0))
      (if (char=? (string-ref said i) #\newline) (list (string-copy said 0 i)) (loop (+ i 1))))))
(test-equal "what there is"
  '((inductive True) (inductive False) (inductive And) (inductive Or) (definition Not) (definition Iff)
    (inductive Exists) (inductive Eq) (definition False.elim)
    (theorem And.left) (theorem And.right) (theorem Eq.symm) (theorem Eq.subst) (theorem Eq.trans)
    (theorem congrArg) (theorem congrFun) (definition Eq.mp) (definition Eq.mpr)
    (inductive Nat) (definition Nat.add) (theorem Nat.add.eq_1) (theorem Nat.add.eq_2)
    (definition Nat.mul) (theorem Nat.mul.eq_1) (theorem Nat.mul.eq_2)
    (inductive List) (definition List.append) (theorem List.append.eq_1) (theorem List.append.eq_2)
    (axiom Quot.sound) (axiom sorry))
  (let loop ((ds (environment-declarations env)))
    (cond ((null? ds) '())
          ;; these come with an inductive type and with (quotient)
          ((memq (declaration-kind (car ds)) '(constructor recursor quotient)) (loop (cdr ds)))
          (else (cons (list (declaration-kind (car ds)) (declaration-name (car ds))) (loop (cdr ds)))))))
(test-equal "what rests on an axiom" '((Quot.sound Quot.sound) (sorry sorry))
  (let loop ((ds (environment-declarations env)))
    (if (null? ds) '()
        (let ((as (axioms-used env (declaration-name (car ds)))))
          (if (null? as) (loop (cdr ds)) (cons (cons (declaration-name (car ds)) as) (loop (cdr ds))))))))

;; The theorems.  (The definitions are held to the list above.)
(define-syntax states
  (syntax-rules ()
    ((_ (name text) ...)
     (begin (test-equal (symbol->string 'name) text
              (let ((all (printed (check name))) (skip (+ 3 (string-length (symbol->string 'name)))))
                (string-copy all skip (- (string-length all) 1)))) ...))))
(states
 (And.left
  "(forall ((implicit a b : Prop)) (-> (and a b) a))")
 (And.right
  "(forall ((implicit a b : Prop)) (-> (and a b) b))")
 (Eq.symm
  "(forall ((implicit A : (Sort u)) (implicit a b : A)) (-> (= a b) (= b a)))")
 (Eq.subst
  "(forall ((implicit A : (Sort u)) (implicit p : (-> A Prop)) (implicit a b : A)) (-> (= a b) (p a) (p b)))")
 (Eq.trans
  "(forall ((implicit A : (Sort u)) (implicit a b c : A)) (-> (= a b) (= b c) (= a c)))")
 (congrArg
  "(forall ((implicit A : (Sort u)) (implicit B : (Sort v)) (implicit a b : A) (f : (-> A B))) (-> (= a b) (= (f a) (f b))))")
 (congrFun
  "(forall ((implicit A : (Sort u)) (implicit B : (Sort v)) (implicit f g : (-> A B))) (-> (= f g) (forall ((a : A)) (= (f a) (g a)))))")
 (Nat.add.eq_1
  "(forall ((n : Nat)) (= (+ n 0) n))")
 (Nat.add.eq_2
  "(forall ((n k : Nat)) (= (+ n (Nat.succ k)) (Nat.succ (+ n k))))")
 (Nat.mul.eq_1
  "(forall ((n : Nat)) (= (* n 0) 0))")
 (Nat.mul.eq_2
  "(forall ((n k : Nat)) (= (* n (Nat.succ k)) (+ (* n k) n)))")
 (List.append.eq_1
  "(forall ((implicit A : (Type u)) (ys : (List A))) (= (List.append List.nil ys) ys))")
 (List.append.eq_2
  "(forall ((implicit A : (Type u)) (h : A) (t ys : (List A))) (= (List.append (List.cons h t) ys) (List.cons h (List.append t ys))))"))

;; Each of them used once.
(define-syntax holds
  (syntax-rules () ((_ statement proof) (test-equal (let ((o (open-output-string))) (write 'statement o) (get-output-string o))
                                          'ok (example statement proof)))))
(holds (forall ((p q : Prop)) (-> (and p q) p)) (fun (p q h) (And.left h)))
(holds (forall ((p q : Prop)) (-> p (or q p))) (fun (p q h) (Or.inr h)))
(holds (forall ((p : Prop)) (-> False p)) (fun (p h) (False.elim h)))
(holds (forall ((p : Prop)) (iff p p)) (fun (p) (And.intro (fun (h) h) (fun (h) h))))
(holds (exists ((n : Nat)) (= (* n n) 9)) (Exists.intro 3 Eq.refl))
(holds (forall ((a b c : Nat)) (-> (= a b) (= c b) (= a c))) (fun (a b c h k) (Eq.trans h (Eq.symm k))))
(holds (forall ((a b : Nat)) (-> (= a b) (= (+ a 1) (+ b 1)))) (fun (a b h) (congrArg Nat.succ h)))
(holds (forall ((f g : (-> Nat Nat))) (-> (= f g) (= (f 0) (g 0)))) (fun (f g h) (congrFun h 0)))
(holds (forall ((a b : Nat) (h : (= a b)) (k : (= a 5))) (= b 5))
       (fun (a b h k) (@ Eq.subst Nat (fun (x) (= x 5)) a b h k)))
(holds (forall ((A B : Type) (h : (= A B)) (b : B)) A) (fun (A B h b) (Eq.mpr h b)))
(holds (= (+ (* 3 4) 5) 17) Eq.refl)
(holds (= (List.append (List.cons 1 List.nil) (List.cons 2 List.nil)) (List.cons 1 (List.cons 2 List.nil))) Eq.refl)
(holds (forall ((n k : Nat)) (= (+ n (Nat.succ k)) (Nat.succ (+ n k)))) Nat.add.eq_2)
(holds (forall ((r : (-> Nat Nat Prop)) (a b : Nat)) (-> (r a b) (= (Quot.mk r a) (Quot.mk r b))))
       (fun (r a b h) (Quot.sound h)))

(test-end)
