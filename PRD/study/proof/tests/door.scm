;;; The kernel's door.  What other libraries hand over and what they get back
;;; are pairs, which anybody can change, and terms that can ask for more work
;;; than there is time.  First attempts to prove False by changing a list after
;;; the kernel has looked at it, then some values that are nothing at all, then
;;; three questions that would take hours, and what the kernel says after them.
(import (scheme base) (scheme write) (patina proof kernel) (patina proof core))

(define (declare! env . ds) (for-each (lambda (d) (run-core env d)) ds))
(define (start)
  (let ((env (make-environment)))
    (declare! env
      '(inductive True () 0 Prop (True.intro True))
      '(inductive False () 0 Prop)
      '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
      '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
         (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
      '(def is-zero () (-> Nat Prop)
         (fun ((n Nat)) ((@ Nat.rec 1) (fun ((x Nat)) Prop) True (fun ((k Nat) (ih Prop)) False) n)))
      '(theorem zero-ne-one () (-> ((@ Eq 1) Nat 0 1) False)
         (fun ((h ((@ Eq 1) Nat 0 1)))
           ((@ Eq.rec 0 1) Nat 0 (fun ((x Nat) (e ((@ Eq 1) Nat 0 x))) (is-zero x)) True.intro 1 h)))
      ;; true of statements, since proofs are equal; false of numbers
      '(def AllEqual (u) Prop (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b))))
    env))
(define proof '(fun ((A Prop) (a A) (b A)) ((@ Eq.refl 0) A a)))
(define boom '(theorem boom () False (zero-ne-one (all-equal Nat 0 1))))

(define-syntax try
  (syntax-rules ()
    ((_ what env body ...)
     (let ((env (start)))
       (display what) (display ": ")
       (display (guard (e ((error-object? e) (error-object-message e)))
                  body ...
                  "*** ACCEPTED ***"))
       (newline)))))

(try "the levels given to mk-const" env
     (let ((levels (list level-zero)))
       (add-theorem! env 'all-equal '() (mk-const 'AllEqual levels) (core->term proof))
       (set-car! levels (level-succ level-zero))
       (declare! env boom)))
(try "the levels const-levels answers" env
     (declare! env `(theorem all-equal () (@ AllEqual 0) ,proof))
     (set-car! (const-levels (declaration-type (environment-ref env 'all-equal)))
               (level-succ level-zero))
     (declare! env boom))
(try "the parameters given to add-definition!" env
     (let ((params (list 'u 'v)))
       (add-definition! env 'First params (core->term 'Prop) (core->term '(@ AllEqual u)))
       (declare! env `(theorem all-equal () (@ First 0 1) ,proof))
       (set-car! params 'v) (set-car! (cdr params) 'u)
       (declare! env boom)))
;; With these three nothing false could be proved: what the kernel would say of `a`
;; afterwards is still a case of what it said before.  They are copied all the same.
(for-each
 (lambda (what add!)
   (let ((env (start)) (params (list 'u 'v)))
     (add! env params)
     (set-car! params 'w)
     (display what) (display ": ")
     (display (if (equal? '(u v) (declaration-params (environment-ref env 'a))) "copied" "*** KEPT ***"))
     (newline)))
 '("the parameters given to add-axiom!" "the parameters given to add-theorem!"
   "the parameters given to add-inductive!")
 (list (lambda (env params) (add-axiom! env 'a params (core->term '(Sort (max u v)))))
       (lambda (env params) (add-theorem! env 'a params (core->term 'True) (core->term 'True.intro)))
       (lambda (env params) (add-inductive! env 'a params 0 (core->term '(Sort (succ (max u v)))) '()))))
(try "the parameters declaration-params answers" env
     (declare! env (list 'def 'First (list 'u 'v) 'Prop '(@ AllEqual u))
               `(theorem all-equal () (@ First 0 1) ,proof))
     (let ((params (declaration-params (environment-ref env 'First))))
       (set-car! params 'v) (set-car! (cdr params) 'u))
     (declare! env boom))
(try "the rules recursor-rules answers" env
     (declare! env '(theorem one-not-zero () (-> (is-zero 1) False) (fun ((h (is-zero 1))) h)))
     (set-cdr! (assq 'Nat.succ (recursor-rules (declaration-data (environment-ref env 'Nat.rec))))
               (core->term '(fun ((m (-> Nat (Sort u))) (z (m 0))
                                  (s (forall ((n Nat)) (-> (m n) (m (Nat.succ n))))) (n Nat)) z)))
     (declare! env '(theorem boom () False (one-not-zero True.intro))))

(define (start-with-two)                                ; every two things are "equal"
  (let ((env (make-environment)))
    (declare! env '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
                     (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a)))
                     (Eq.any (forall ((A (Sort u)) (a A) (b A)) ((@ Eq u) A a b)))))
    env))
(display "the constructors inductive-constructors answers: ")
(let ((env (start-with-two)))
  (set-cdr! (inductive-constructors (declaration-data (environment-ref env 'Eq))) '())
  (display (guard (e ((error-object? e) (error-object-message e)))
             (add-quotient! env) "*** ACCEPTED ***"))
  (newline))

(define nat (mk-const 'Nat '()))
(define-syntax refused?
  (syntax-rules ()
    ((_ what env expression)
     (let ((env (start)))
       (display what) (display ": ")
       (display (guard (e (#t "refused")) expression "*** ACCEPTED ***"))
       (newline)))))
(refused? "a number for a level" env (add-axiom! env 'a '() (mk-sort 5)))
(refused? "a number inside a level" env
          (add-axiom! env 'a '(u) (mk-sort (level-max (level-param 'u) 5))))
(refused? "a number for a term" env (add-axiom! env 'a '() (mk-app nat 5)))
(refused? "a string for a name" env (add-axiom! env "a" '() nat))
(refused? "a number for a level parameter" env (add-axiom! env 'a '(5) nat))
(refused? "a symbol for the level parameters" env (add-axiom! env 'a 'u nat))
(refused? "an improper list of level parameters" env (add-axiom! env 'a '(u . v) nat))
;; Without this a variable called 1 could be printed as if it were the number (#1245).
(refused? "a number for a variable's name" env (mk-pi 1 nat nat 'explicit))
(refused? "a string for a free variable's name" env (fresh-fvar "x" nat))
(refused? "a question about a loose variable" env (whnf env (mk-bvar 0)))
(refused? "half a variable" env
          (add-definition! env 'a '() (core->term '(-> Nat Nat Nat))
                           (mk-lam 'x nat (mk-lam 'y nat (mk-bvar 1/2) 'explicit) 'explicit)))

;; Each line uses the one before it twice, so this is a tree with 2^60 leaves.
(define (doubling n)
  (let loop ((i 0) (x 'x))
    (if (= i n)
        x
        (let ((y (string->symbol (string-append "x" (number->string i)))))
          `(let ((,y Nat (Pair ,x ,x))) ,(loop (+ i 1) y))))))
(set-step-limit! 50000)
(try "a term that doubles 60 times" env
     (declare! env '(axiom Pair () (-> Nat Nat Nat))
               `(def big () (-> Nat Nat) (fun ((x Nat)) ,(doubling 60)))))
(define names '(a b c d e f g h i j k l m n o p q r s t u v w x y z))
(define (maximum names)
  (if (null? (cdr names)) (car names) (list 'max (car names) (maximum (cdr names)))))
(try "a level with 26 parameters" env
     (declare! env (list 'def 'big names `(Sort (succ (succ ,(maximum names))))
                         `(Sort (succ ,(maximum (reverse names)))))))
;; T0 at u is Sort u, and each of the others is the one before at a level that
;; holds u twice.
(define (T i) (string->symbol (string-append "T" (number->string i))))
(try "a level that doubles 40 times" env
     (declare! env '(def T0 (u) (Sort (succ u)) (Sort u)))
     (do ((i 1 (+ i 1))) ((> i 40))
       (declare! env `(def ,(T i) (u) (Sort (succ u)) (@ ,(T (- i 1)) (max u (imax 1 u))))))
     (declare! env '(def big () (@ T40 1) Nat)))
;; Each question starts with a full supply of steps, also after one that gave up.
(set-step-limit! 2000)
(define env (start))
(declare! env '(axiom Pair () (-> Nat Nat Nat)))
(define (give-up)
  (guard (e (#t #f))
    (declare! env `(def big () (-> Nat Nat) (fun ((x Nat)) ,(doubling 60))))
    (error "this should have been too much")))
(define silent '())
(define-syntax after-giving-up
  (syntax-rules ()
    ((_ name question)
     (begin (give-up)
            (guard (e (#t (set! silent (cons 'name silent)))) question)))))
(define x (fresh-fvar 'x nat))
(define nat-type (core->term 'Type))
(define sum (core->term '(Pair 1 2)))
(define u (level-param 'u))
(define v (level-param 'v))
(define a-type (core->term '(-> (Sort u) Prop)))
(after-giving-up level-substitute (level-substitute (level-max u v) '(u) (list v)))
(after-giving-up level=? (level=? (level-max u v) (level-max v u)))
(after-giving-up level<=? (level<=? u (level-max v u)))
(after-giving-up instantiate (instantiate (mk-app nat (mk-bvar 0)) x))
(after-giving-up instantiate* (instantiate* (mk-app nat (mk-bvar 0)) (list x)))
(after-giving-up abstract (abstract (mk-app nat x) x))
(after-giving-up abstract* (abstract* (mk-app nat x) (list x)))
(after-giving-up lam-over (lam-over (list x) (mk-app nat x)))
(after-giving-up pi-over (pi-over (list x) (mk-app nat x)))
(after-giving-up instantiate-level-params (instantiate-level-params a-type '(u) (list v)))
(after-giving-up infer (infer env sum))
(after-giving-up type-of-checked (type-of-checked env sum))
(after-giving-up whnf (whnf env sum))
(after-giving-up whnf-core (whnf-core env sum))
(after-giving-up def-eq? (def-eq? env sum (core->term '(Pair 1 1))))
(after-giving-up prop? (prop? env nat))
(after-giving-up add-axiom! (add-axiom! env 'a1 '() nat))
(after-giving-up add-definition! (add-definition! env 'a2 '() nat sum))
(after-giving-up add-theorem! (add-theorem! env 'a3 '() (core->term 'True) (core->term 'True.intro)))
(after-giving-up add-inductive! (add-inductive! env 'a4 '() 0 nat-type '()))
(after-giving-up add-quotient! (add-quotient! env))
(display "after a question that gave up, no answer from: ") (display silent) (newline)
