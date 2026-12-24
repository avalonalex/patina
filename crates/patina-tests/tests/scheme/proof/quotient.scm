;; Quotients in `(patina proof)`: four constants that the kernel knows.
;;
;; `Quot A r` is A with a and b made equal where (r a b) holds.  A function on it is
;; a function on A that gives equal results for related things, and `Quot.lift` asks
;; for a proof of that.  "Equal" is a word of the library and not of the kernel, so
;; the kernel has to look what stands behind it.

(import (scheme base) (scheme cxr) (patina proof kernel) (patina proof core) (srfi 64))

(test-begin "proof quotients")

(define-syntax outcome
  (syntax-rules ()
    ((_ body) (guard (e ((error-object? e) (error-object-message e))) body))))
(define (declare! env . ds) (for-each (lambda (d) (run-core env d)) ds))
(define (names env) (map declaration-name (environment-declarations env)))

;; ---------------------------------------------------------------------------
;; Which equality
;; ---------------------------------------------------------------------------

;; If one could bring along an equality, one that never holds between different
;; things would do for `Quot.lift`, and one that always holds would prove too much.
;; What that leads to is in paradox.scm.
(define (refused label . ds)
  (test-equal label "(kernel) quotients need the standard equality"
    (let ((env (make-environment)))
      (apply declare! env ds)
      (outcome (begin (add-quotient! env) 'accepted)))))
(define Eq
  '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
     (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a)))))

(refused "no equality at all")
(refused "an axiom called Eq" '(axiom Eq (u) (forall ((A (Sort u))) (-> A A Prop))))
(refused "two axioms with the right names and types"
         '(axiom Eq (u) (forall ((A (Sort u))) (-> A A Prop)))
         '(axiom Eq.refl (u) (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
(refused "a definition called Eq"
         '(def Eq (u) (forall ((A (Sort u))) (-> A A Prop))
            (fun ((A (Sort u)) (a A) (b A)) (forall ((p Prop)) (-> p p)))))
(refused "an Eq that never holds" '(inductive Eq (u) 1 (forall ((A (Sort u))) (-> A A Prop))))
(refused "an Eq that always holds"
         '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
            (Eq.refl (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b)))))
(refused "an Eq that always holds, by a second constructor"
         '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
            (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a)))
            (Eq.any (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b)))))
(refused "an Eq that is data"
         '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Type))
            (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a)))))
(refused "an Eq without universe parameters"
         '(inductive Eq () 2 (forall ((A Type)) (-> A A Prop)) (Eq.refl (forall ((A Type) (a A)) (Eq A a a)))))
(refused "Eq.refl without Eq" '(axiom Eq.refl () Type))
(refused "two constructors called Eq and Eq.refl" '(inductive T () 0 Type (Eq T) (Eq.refl T)))
(refused "an Eq with two universe parameters"
         '(inductive Eq (u v) 2 (forall ((A (Sort u))) (-> A A Prop))
            (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u v) A a a)))))

;; The list that a declaration hands out is a copy.  With one's own Eq in it that
;; always holds, and the second constructor cut off, the kernel would be fooled.
(test-equal "the constructors inductive-constructors answers"
  "(kernel) quotients need the standard equality"
  (let ((env (make-environment)))
    (declare! env
      '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
         (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a)))
         (Eq.any (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b)))))
    (set-cdr! (inductive-constructors (declaration-data (environment-ref env 'Eq))) '())
    (outcome (begin (add-quotient! env) 'accepted))))

;; ---------------------------------------------------------------------------
;; All four, or none
;; ---------------------------------------------------------------------------

(test-equal "the names of parameters do not matter" '(Eq Eq.refl Eq.rec Quot Quot.mk Quot.lift Quot.ind)
  (let ((env (make-environment)))
    (declare! env
      '(inductive Eq (w) 2 (forall ((X (Sort w))) (-> X X Prop))
         (Eq.refl (forall ((X (Sort w)) (x X)) ((@ Eq w) X x x))))
      '(quotient))
    (names env)))
(for-each
 (lambda (name)
   (test-equal (string-append "a name that is taken: " (symbol->string name))
     (list "(kernel) already declared" '(Eq Eq.refl Eq.rec) name)
     (let ((env (make-environment)))
       (declare! env Eq (list 'axiom name '() 'Prop))
       (let* ((said (outcome (begin (add-quotient! env) 'accepted))) (there (reverse (names env))))
         (list said (reverse (cdr there)) (car there))))))
 '(Quot Quot.mk Quot.lift Quot.ind))
;; However early or late the kernel gives up.
(test-equal "a supply of steps that ends in between" '((3 7) #t)
  (let loop ((steps 10) (lengths '()))
    (let ((env (make-environment)))
      (declare! env Eq)
      (set-step-limit! steps)
      (let* ((said (outcome (begin (add-quotient! env) 'accepted))) (n (length (names env))))
        (set-step-limit! 5000000)
        (let ((lengths (if (memv n lengths) lengths (cons n lengths))))
          (if (eq? said 'accepted)
              (list (reverse lengths) (> steps 100))
              (loop (+ steps 10) lengths)))))))

;; ---------------------------------------------------------------------------
;; Their types, and how they compute
;; ---------------------------------------------------------------------------

(define env (make-environment))
(declare! env
  '(inductive True () 0 Prop (True.intro True))
  '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
  '(inductive bool () 0 Type (ff bool) (tt bool))
  Eq '(quotient)
  '(def parity () (-> Nat bool)
     (fun ((n Nat))
       ((@ Nat.rec 1) (fun ((x Nat)) bool) ff
         (fun ((k Nat) (b bool)) ((@ bool.rec 1) (fun ((x bool)) bool) tt ff b)) n)))
  '(def same-parity () (-> Nat Nat Prop) (fun ((a Nat) (b Nat)) ((@ Eq 1) bool (parity a) (parity b))))
  '(def Z2 () Type ((@ Quot 1) Nat same-parity))
  '(def class () (-> Nat Z2) ((@ Quot.mk 1) Nat same-parity))
  '(def Z2.parity () (-> Z2 bool)
     ((@ Quot.lift 1 1) Nat same-parity bool parity (fun ((a Nat) (b Nat) (h (same-parity a b))) h))))
(define (normal x) (term->core (whnf env (core->term x))))
(define (equal-terms? x y) (outcome (def-eq? env (core->term x) (core->term y))))

;; Never a proposition, even if A is one: so since Lean 4.38.
(test-equal "the type of Quot" #t
  (def-eq? env (declaration-type (environment-ref env 'Quot))
           (core->term '(forall ((A (Sort u))) (-> (-> A A Prop) (Sort (max 1 u)))))))
(test-equal "the others are there" '(quotient quotient quotient)
  (map (lambda (name) (declaration-kind (environment-ref env name))) '(Quot.mk Quot.lift Quot.ind)))

(test-equal "a function on a class is the function on its member" '(#t #t #f)
  (list (equal-terms? '(Z2.parity (class 3)) 'tt) (equal-terms? '(Z2.parity (class 4)) 'ff)
        (equal-terms? '(Z2.parity (class 4)) 'tt)))
(test-equal "the class is computed first" #t
  (equal-terms? '(Z2.parity ((fun ((n Nat)) (class (Nat.succ n))) 2)) 'tt))
(test-equal "what stands behind the class is kept" 'Nat.zero
  (normal '((@ Quot.lift 1 1) Nat (fun ((a Nat) (b Nat)) ((@ Eq 1) Nat a b)) (-> Nat Nat) (fun ((a Nat) (x Nat)) x)
            (fun ((a Nat) (b Nat) (h ((@ Eq 1) Nat a b))) ((@ Eq.refl 1) (-> Nat Nat) (fun ((x Nat)) x)))
            ((@ Quot.mk 1) Nat (fun ((a Nat) (b Nat)) ((@ Eq 1) Nat a b)) 7) 0)))
(test-equal "two classes are not equal by computing, though Quot.sound says so" '(#f #t)
  (list (equal-terms? '(class 1) '(class 3)) (equal-terms? '(class 1) '(class ((fun ((x Nat)) x) 1)))))

;; Whoever asks for the statement of Quot.ind gets a proof, and all proofs are
;; equal.  So whether it computes shows only here.
(define ind '((@ Quot.ind 1) Nat same-parity (fun ((q Z2)) True) (fun ((a Nat)) True.intro)))
(test-equal "Quot.ind computes" 'True.intro (normal (append ind '((class 3)))))
(test-equal "Quot.ind waits for its last argument" #t (equal? (normal ind) (term->core (core->term ind))))
;; `whnf` can be asked about terms without a type, and must not fall over them.
(test-equal "a class without its member" #t
  (let ((t '((@ Quot.ind 1) Nat same-parity (fun ((q Z2)) True) (fun ((a Nat)) True.intro)
             ((@ Quot.mk 1) Nat same-parity))))
    (equal? (normal t) (term->core (core->term t)))))
(test-equal "Quot.lift needs a proof about the function" "(kernel) type mismatch:"
  (outcome (declare! env '(def forget () (-> Z2 Nat)
                            ((@ Quot.lift 1 1) Nat same-parity Nat (fun ((n Nat)) n)
                              (fun ((a Nat) (b Nat) (h (same-parity a b))) ((@ Eq.refl 1) Nat a)))))))

(test-end)
