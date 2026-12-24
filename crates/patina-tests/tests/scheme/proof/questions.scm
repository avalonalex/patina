;; What `(patina proof)`'s kernel answers when it is asked something.  A declaration
;; shows only whether the last answer was yes.  Here are the others, and the
;; declarations that are not even written properly.

(import (scheme base) (scheme cxr) (scheme write) (patina proof kernel) (patina proof core) (srfi 64))

(test-begin "proof questions")

(define env (make-environment))
(for-each
 (lambda (d) (run-core env d))
 '((axiom True () Prop) (axiom True.intro () True)
   (axiom Nat () Type) (axiom Nat.zero () Nat) (axiom Nat.succ () (-> Nat Nat))
   (axiom f () (-> Nat Nat Nat))
   (def same (u) (forall ((A (Sort u))) (-> A A)) (fun ((A (Sort u)) (a A)) a))
   (def id () (-> Nat Nat) (fun ((n Nat)) n))
   (def one () Nat 1)
   (def one-too () Nat (id one))
   (def Number () Type Nat)
   (def swap () (-> Nat Nat Nat) (fun ((x Nat) (y Nat)) (f y x)))
   (theorem self () (forall ((p Prop)) (-> p p)) (fun ((p Prop) (h p)) h))))
(define-syntax outcome
  (syntax-rules ()
    ((_ body) (guard (e ((error-object? e) (error-object-message e))) body))))
(define (type-of x) (outcome (term->core (infer env (core->term x)))))
(define (believed x) (outcome (term->core (type-of-checked env (core->term x)))))
(define (same? x y) (outcome (def-eq? env (core->term x) (core->term y))))

;; ---------------------------------------------------------------------------
;; Which type
;; ---------------------------------------------------------------------------

(test-equal "types"
  '(Type (Type 1) Nat (-> Nat Nat) (-> Prop Prop) Type Prop (Sort (imax (succ u) u))
    (forall ((p Prop)) (-> p p)) Nat ((fun ((A Type)) A) Nat))
  (map type-of
       '(Prop Type 2 (f 1) (fun ((p Prop)) (-> p p)) (-> Nat Nat) (-> Nat True) (forall ((A (Sort u))) A)
         self (let ((x Nat 1)) (f x x)) ((@ same 1) ((fun ((A Type)) A) Nat) 1))))
(test-equal "without checking, the same types" #t
  (let ((terms '(Prop 2 (f 1) (fun ((n Nat)) (f n n)) (-> Nat True) (let ((x Nat 1)) (f x x)))))
    (equal? (map type-of terms) (map believed terms))))
;; This is why there are two procedures: the second answers for a wrong term too.
(test-equal "a wrong argument, checked and believed" '("(kernel) type mismatch:" (-> Nat Nat))
  (list (type-of '(f True.intro)) (believed '(f True.intro))))
(test-equal "no type"
  '("(kernel) unknown constant" "(kernel) wrong number of universe levels" "(kernel) wrong number of universe levels"
    "(kernel) applied, but not a function" "(kernel) not a type" "(kernel) not a type")
  (map type-of '(nobody (@ Nat 1) same (1 1) (fun ((x 1)) x) (-> Nat 1))))
;; The type of `at` does not mention its level, so nobody else would miss it.
(test-equal "a level too few, and it makes no difference to the type" "(kernel) wrong number of universe levels"
  (let ((env (make-environment)))
    (for-each (lambda (d) (run-core env d)) '((axiom Nat () Type) (axiom at (u) Nat)))
    (outcome (infer env (core->term 'at)))))

;; Two variables of one type are two things, also while the kernel is inside of the function or of
;; the type that binds them.  One that filled in the same for both would take h for a proof of (P y).
(test-equal "a proof about another variable" '("(kernel) type mismatch:" "(kernel) type mismatch:")
  (let ((env (make-environment)))
    (for-each (lambda (d) (run-core env d))
              '((axiom Nat () Type) (axiom P () (-> Nat Prop)) (axiom use () (forall ((n Nat)) (-> (P n) Prop)))))
    (map (lambda (x) (outcome (term->core (infer env (core->term x)))))
         '((fun ((x Nat) (y Nat) (h (P x))) (use y h)) (forall ((x Nat) (y Nat) (h (P x))) (use y h))))))

;; Three answers, not two.  Lean once took the third for "no" (lean4#14807).
(test-equal "is it a proposition?" '(#t #t #f #f "(kernel) not a type")
  (map (lambda (x) (outcome (prop? env (core->term x))))
       '(True (forall ((A Type)) True) Nat Prop 1)))

;; A variable with no binder was caught by the next binder that came along: K of variable 0
;; computed to the function that gives back its argument (#1246).
(define K (core->term '(fun ((x Nat) (y Nat)) x)))
(define loose (mk-app K (mk-bvar 0)))
(define a-var (fresh-fvar 'x (mk-const 'Nat '())))
(define askers
  (list (list 'whnf (lambda () (whnf env loose))) (list 'whnf-core (lambda () (whnf-core env loose)))
        (list 'def-eq? (lambda () (def-eq? env loose K))) (list 'def-eq? (lambda () (def-eq? env K loose)))
        (list 'prop? (lambda () (prop? env loose))) (list 'infer (lambda () (infer env loose)))
        (list 'type-of-checked (lambda () (type-of-checked env loose)))
        (list 'instantiate (lambda () (instantiate (binder-body K) (mk-bvar 0))))
        (list 'instantiate* (lambda () (instantiate* (binder-body K) (list K (mk-bvar 0)))))
        (list 'abstract (lambda () (abstract loose a-var))) (list 'abstract* (lambda () (abstract* loose (list a-var))))
        (list 'lam-over (lambda () (lam-over (list a-var) loose)))
        (list 'pi-over (lambda () (pi-over (list a-var) loose)))))
(test-equal "a variable with no binder" (map (lambda (q) (list (car q) "(kernel) loose bound variable")) askers)
  (map (lambda (q) (list (car q) (outcome ((cadr q))))) askers))
;; To these questions a term with too few levels is a term without a type: anything but an
;; error of the Scheme system will do.
(test-equal "too few levels, or too many"
  '("(kernel) wrong number of universe levels" #f "(kernel) wrong number of universe levels")
  (let ((ax (make-environment)))
    (run-core ax '(axiom two (u v) Type))
    (list (outcome (def-eq? ax (core->term '(@ two 1)) (core->term '(@ two 1 1))))
          (outcome (def-eq? ax (core->term '(@ two 1 1)) (core->term '(@ two 1))))
          (outcome (whnf env (mk-app (mk-const 'same '()) (mk-const 'Nat '())))))))

;; ---------------------------------------------------------------------------
;; Computing
;; ---------------------------------------------------------------------------

(define (normal x) (term->core (whnf env (core->term x))))
(define (normal-core x) (term->core (whnf-core env (core->term x))))
(test-equal "to the outermost form, and no further"
  '((f 2 1) (Nat.succ (id 0)) (fun ((n Nat)) (id n)) (-> Number Nat) Nat (Nat.succ Nat.zero))
  (map (lambda (x)
         (let loop ((x (normal x)))                     ; numbers are easier to read
           (cond ((equal? x 'Nat.zero) x)
                 ((equal? x '(f (Nat.succ (Nat.succ Nat.zero)) (Nat.succ Nat.zero))) '(f 2 1))
                 ((equal? x '(Nat.succ (id Nat.zero))) '(Nat.succ (id 0)))
                 (else x))))
       '((swap 1 2) (Nat.succ (id 0)) ((@ same 1) (-> Nat Nat) (fun ((n Nat)) (id n)))
         (-> Number Nat) Number one-too)))
(test-equal "without definitions" '((swap Nat.zero) one (f one))
  (map normal-core '(((fun ((g (-> Nat Nat Nat))) (g 0)) swap) (let ((x Nat one)) x)
                     (let ((x Nat one)) ((fun ((y Nat)) (f y)) x)))))
(test-equal "a name that is not declared stays as it is" '(nobody (nobody Nat.zero))
  (map (lambda (x) (outcome (normal x))) '(nobody (nobody 0))))
(test-equal "a theorem is not unfolded" '(self True) (normal '(self True)))
(test-equal "a function with one binder, given two arguments" '(f Nat.zero)
  (normal '((fun ((g (-> Nat Nat Nat))) g) f 0)))
(test-equal "a let with arguments behind it" '(f Nat.zero one)
  (normal '((let ((x Nat 0)) (fun ((y Nat)) (f x y))) one)))

;; Whoever asks can see with eq? that there was nothing to compute.
(test-equal "nothing to compute, and the answer is the very same term" '()
  (let loop ((ts (map core->term '(Prop Nat (Nat.succ (id 0)) (f 1 (id 0)) (fun ((n Nat)) (id n)) (-> Number Nat)
                                   (self True))))
             (others '()))
    (cond ((null? ts) others)
          ((and (eq? (car ts) (whnf env (car ts))) (eq? (car ts) (whnf-core env (car ts)))) (loop (cdr ts) others))
          (else (loop (cdr ts) (cons (term->core (car ts)) others))))))
;; A recursor may look at a proof if a pair stands there: also when a variable stands for the
;; beginning of the pair, or when the pair is half of another.
(test-equal "a pair of proofs that is put together on the way" '(Nat.zero Nat.zero)
  (let ((env (make-environment)))
    (for-each (lambda (d) (run-core env d))
              '((axiom Nat () Type) (axiom Nat.zero () Nat) (axiom p () Prop) (axiom q () Prop)
                (inductive And () 2 (-> Prop Prop Prop) (And.intro (forall ((p Prop) (q Prop)) (-> p q (And p q)))))
                (def of-pair () (-> (And p q) Nat)
                  (fun ((h (And p q))) ((@ And.rec 1) p q (fun ((h (And p q))) Nat) (fun ((a p) (b q)) 0) h)))
                (def of-first () (-> (And (And p q) q) Nat)
                  (fun ((h (And (And p q) q)))
                    ((@ And.rec 1) (And p q) q (fun ((h (And (And p q) q))) Nat) (fun ((h (And p q)) (c q)) (of-pair h)) h)))
                (axiom a () p) (axiom b () q)))
    (map (lambda (x) (term->core (whnf env (core->term x))))
         '((let ((h (-> q (And (And p q) q)) (And.intro (And p q) q (And.intro p q a b)))) (of-first (h b)))
           (of-first (And.intro (And p q) q (And.intro p q a b) b))))))

;; ---------------------------------------------------------------------------
;; Equal by computing
;; ---------------------------------------------------------------------------

(test-equal "equal" '(#t #t #t #t #t #t #t #t)
  (map (lambda (p) (same? (car p) (cadr p)))
       '((one 1) (one-too one) (Number Nat) ((-> Number Nat) (-> Nat Number)) ((swap 1 one) (f one 1))
         (f (fun ((x Nat) (y Nat)) (f x y))) ((Sort (max 1 0)) Type)
         ((fun ((x Nat)) (id x)) (fun ((y Nat)) y)))))
(test-equal "not equal" '(#f #f #f #f #f #f #f #f #f #f #f #f #f #f #f)
  (map (lambda (p) (same? (car p) (cadr p)))
       '((one 2) (swap f) (Nat Type) (Nat (-> Nat Nat)) ((f 1) (f 2)) ((f 1) (f 1 1)) ((f 1 1) (f 1)) (Prop Type)
         ((swap 1 2) (swap 2 1)) ((id 1) (swap 1 1)) ((swap 1) (swap 2)) ((swap 1) (fun ((y Nat)) (swap y 1)))
         ((fun ((x Nat)) x) (fun ((x Nat)) one)) ((fun ((x Nat)) x) 1) (1 (fun ((x Nat)) x)))))
;; What f gives has the type that it is given.  A kernel that tried f on its own type would get a
;; function again, and go on for ever.
(test-equal "two unknown functions from types" #f
  (let ((some (lambda (name) (fresh-fvar name (core->term '(forall ((X Type)) X))))))
    (def-eq? env (some 'f) (some 'g))))
;; Two proofs are equal if they prove the same, and only then.
(define self-too '(fun ((p Prop) (h p)) ((fun ((k p)) k) h)))
(test-equal "two proofs of one statement" '(#t #t)
  (list (same? 'self self-too) (same? 'True.intro '(self True True.intro))))
(test-equal "proofs of two statements" #f (same? 'True.intro 'self))
(test-equal "two statements" #f (same? 'True '(forall ((p Prop)) (-> p p))))

;; Each of these uses the one before twice, so to compute D40 takes 2^40 steps.  But
;; the same definition with equal arguments gives equal results.
(define (D i) (string->symbol (string-append "D" (number->string i))))
(let ((env (make-environment)))
  (for-each (lambda (d) (run-core env d))
            '((axiom Nat () Type) (axiom Nat.zero () Nat) (def zero-too () Nat 0) (axiom D0 () (-> Nat Nat))))
  (do ((i 1 (+ i 1))) ((> i 40))
    (run-core env `(def ,(D i) () (-> Nat Nat) (fun ((n Nat)) (,(D (- i 1)) (,(D (- i 1)) n))))))
  (set-step-limit! 20000)
  (test-equal "arguments are compared before anything is unfolded" #t
    (outcome (def-eq? env (core->term '(D40 0)) (core->term '(D40 zero-too)))))
  (test-equal "the higher definition is unfolded first" #t
    (outcome (def-eq? env (core->term '(D40 0)) (core->term '(D39 (D39 zero-too))))))
  ;; Two trees with 2^60 leaves.  Nothing in them computes, but comparing counts too.
  (let ((tree (lambda () (let loop ((i 0) (t (mk-const 'Nat '())))
                           (if (= i 60) t (loop (+ i 1) (mk-pi '_ t t 'explicit)))))))
    (test-equal "comparing two large types gives up" "(kernel) gave up; steps allowed:"
      (outcome (def-eq? env (tree) (tree)))))
  (set-step-limit! 5000000))

;; ---------------------------------------------------------------------------
;; Environments
;; ---------------------------------------------------------------------------

(test-equal "declarations, in their order"
  '((True axiom) (True.intro axiom) (Nat axiom) (Nat.zero axiom) (Nat.succ axiom) (f axiom)
    (same definition) (id definition) (one definition) (one-too definition) (Number definition) (swap definition) (self theorem))
  (map (lambda (d) (list (declaration-name d) (declaration-kind d))) (environment-declarations env)))
(test-equal "what is kept of a definition" '(definition same (u) (forall ((A (Sort u))) (-> A A)) (fun ((A (Sort u)) (a A)) a))
  (let ((d (environment-ref env 'same)))
    (list (declaration-kind d) (declaration-name d) (declaration-params d)
          (term->core (declaration-type d)) (term->core (declaration-value d)))))
(test-equal "an axiom has no value, an unknown name no declaration" '(#f #f)
  (list (declaration-value (environment-ref env 'f)) (environment-ref env 'nobody)))
;; One more than the highest that a definition mentions, so that the higher of two
;; can be unfolded first.
(test-equal "heights" '(0 1 1 2 1 0)
  (map (lambda (name) (declaration-height (environment-ref env name))) '(f id one one-too swap self)))
(test-equal "another environment knows nothing of it" #f (environment-ref (make-environment) 'Nat))
(test-equal "a declaration that was refused is not there" '("(kernel) type mismatch:" #f 13)
  (let ((said (outcome (run-core env '(def wrong () Nat True.intro)))))
    (list said (environment-ref env 'wrong) (length (environment-declarations env)))))

;; ---------------------------------------------------------------------------
;; Declarations that are not written properly
;; ---------------------------------------------------------------------------

;; Refused, and for this reason: a part too many must not be passed over.
(define (written x) (let ((p (open-output-string))) (write x p) (get-output-string p)))
(define (refused message d)
  (test-equal (written d) message (outcome (begin (run-core env d) 'accepted))))
(for-each
 (lambda (d) (refused "malformed" d))
 '((axiom a () True True) (axiom a ()) (axiom) (axiom . a)
   (def T () Type) (def T () Type Nat Nat)
   (theorem a () True) (theorem a () True True.intro True.intro)
   (axiom a () (forall ((p Prop Prop)) p))
   (axiom a () (forall ((p Prop)) p True))
   (axiom a () (let ((x Type Prop) (y Type Prop)) True))
   (theorem a () True (True.intro . True.intro))
   () T 5))
(refused "unknown declaration" '(data T () Type))
(refused "(kernel) not a list" '(axiom a 5 True))
(refused "(kernel) a name must be a symbol" '(axiom 5 () True))
(refused "(kernel) unknown constant"            ; the last _ is the statement, not what the arrow takes
         '(theorem a () (forall ((_ Prop) (h (-> Prop _))) False)
            (fun ((p Prop) (h (forall ((q Prop)) q))) (h False))))

(test-end)
