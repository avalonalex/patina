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

;; Each type may speak about all the variables before it.
(define (implicits t) (if (or (lam? t) (pi? t)) (cons (binder-info t) (implicits (binder-body t))) '()))
(test-equal "the type of a function of five variables"
  '((forall ((A Type) (P (-> A Prop)) (x A)) (-> (P x) A (P x))) (implicit explicit implicit explicit explicit))
  (let* ((f (core->term '(fun ((A Type) (P (-> A Prop)) (x A) (h (P x)) (y A)) h)))
         (P (binder-body f)) (x (binder-body P))
         (f (mk-lam 'A (binder-type f) (mk-lam 'P (binder-type P) (mk-lam 'x (binder-type x) (binder-body x) 'implicit)
                                               'explicit) 'implicit))
         (type (infer env f)))
    (list (term->core type) (implicits type))))
(test-equal "runs of different length" '(#t #t #f #f)
  (map (lambda (p) (same? (car p) (cadr p)))
       '(((fun ((x Nat) (y Nat)) (f x y)) (fun ((x Nat)) (f x))) ((fun ((x Nat)) (f x)) (fun ((x Nat) (y Nat)) (f x y)))
         ((fun ((x Nat) (y Nat)) (f y x)) (fun ((x Nat)) (f x))) ((-> Nat Nat Nat) (-> Nat Nat)))))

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
;; Quick questions
;; ---------------------------------------------------------------------------

;; Each of these is answered within so many steps, so whoever makes the kernel faster for one
;; of them sees here what becomes of the others.
(define numbers (make-environment))
(for-each
 (lambda (d) (run-core numbers d))
 '((inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
   (inductive And () 2 (-> Prop Prop Prop) (And.intro (forall ((p Prop) (q Prop)) (-> p q (And p q)))))
   (def + () (-> Nat Nat Nat)
     (fun ((m Nat) (n Nat)) ((@ Nat.rec 1) (fun ((x Nat)) Nat) m (fun ((k Nat) (ih Nat)) (Nat.succ ih)) n)))
   (def * () (-> Nat Nat Nat)
     (fun ((m Nat) (n Nat)) ((@ Nat.rec 1) (fun ((x Nat)) Nat) 0 (fun ((k Nat) (ih Nat)) (+ ih m)) n)))
   (def cube () (-> Nat Nat) (fun ((n Nat)) (* n (* n n))))
   (axiom g () (-> Nat Nat Nat))))
(define-syntax within
  (syntax-rules ()
    ((_ steps question)
     (begin (set-step-limit! steps)
            (let ((answer (outcome question))) (set-step-limit! 5000000) answer)))))
(define (equal-within steps a b) (within steps (def-eq? numbers (core->term a) (core->term b))))

(test-equal "the factor is computed before the cube of it" #t (equal-within 2000 '(cube (+ 10 10)) '(cube 20)))
(test-equal "two hundred lines, and each uses the one before it twice" '(-> Nat Nat)
  (let ((x (lambda (i) (string->symbol (string-append "x" (number->string i))))))
    (within 5000 (term->core
      (infer numbers (core->term
        `(fun ((x0 Nat))
           ,(let loop ((i 0))
              (if (= i 200) (x i) `(let ((,(x (+ i 1)) Nat (g ,(x i) ,(x i)))) ,(loop (+ i 1))))))))))))
;; The same with the three lines before it.  A memory that is searched from its end finds the last one
;; at once and these not so soon.
(test-equal "a hundred lines, and each uses the three before it" '(-> Nat Nat)
  (let ((x (lambda (i) (string->symbol (string-append "x" (number->string (max i 0)))))))
    (within 5000 (term->core
      (infer numbers (core->term
        `(fun ((x0 Nat))
           ,(let loop ((i 0))
              (if (= i 100) (x i)
                  `(let ((,(x (+ i 1)) Nat (g ,(x (- i 2)) (g ,(x (- i 1)) ,(x i))))) ,(loop (+ i 1))))))))))))
;; Three hundred variables, each of a type that is the first of them.  To open them all at once is
;; no good idea: then each type has to look for that one behind all the others.
(test-equal "three hundred binders" '(Type #t)
  (let* ((a (lambda (i) (string->symbol (string-append "a" (number->string i)))))
         (binders (cons '(A Type) (let loop ((i 300) (bs '())) (if (= i 0) bs (loop (- i 1) (cons (list (a i) 'A) bs))))))
         (type (core->term `(forall ,binders Nat)))
         (one (core->term `(fun ,binders 0))) (other (core->term `(fun ,binders ((fun ((n Nat)) n) 0)))))
    (list (within 4000 (begin (infer numbers type) 'Type)) (within 4000 (def-eq? numbers one other)))))
;; The variable of a `let` stands for its value inside, also with something behind it.  In the
;; answer it is gone.
(test-equal "inside of a let the value is known" '(Nat (T Nat) Nat "(kernel) type mismatch:")
  (let ((env (make-environment)))
    (for-each (lambda (d) (run-core env d))
              '((axiom Nat () Type) (axiom Nat.zero () Nat) (axiom Nat.succ () (-> Nat Nat))
                (axiom T () (-> Type Type)) (axiom t () (forall ((A Type)) (-> A (T A))))))
    (map (lambda (x) (outcome (term->core (infer env (core->term x)))))
         '((let ((F (-> Type Type) (fun ((B Type)) B))) (let ((n (F Nat) 1)) (Nat.succ n)))
           (let ((A Type Nat)) (let ((n A 1)) (t A n)))
           (let ((A Type ((fun ((B Type)) B) Nat))) (let ((n A 1)) (Nat.succ n)))
           (let ((A Type (-> Nat Nat))) (let ((n A Nat.succ)) (Nat.succ n)))))))

;; Inside of a `let` the variable has the type of its value, and not what is written beside it.  The
;; two are equal, so to a proof it makes no difference.
(test-equal "the type of a let variable" 'Nat
  (let ((env (make-environment)))
    (for-each (lambda (d) (run-core env d))
              '((axiom Nat () Type) (axiom Nat.zero () Nat) (def Number () Type Nat)))
    (term->core (infer env (core->term '(let ((x Number 0)) x))))))
;; To check a `let` must not cost more than to check the body with the value in it.
(test-equal "what is written beside a let variable is computed once" 'accepted
  (within 60000 (begin (infer numbers (core->term
    `(let ((F (-> Nat Type) (fun ((n Nat)) Nat)))
       (let ((x (F (* 12 12)) 0)) ,(let loop ((i 0)) (if (= i 50) 'x `(g x ,(loop (+ i 1))))))))) 'accepted)))
;; D60 n is a statement about a number that is written with 2^60 n's.  With 0 for n nobody has to
;; walk through it.
(test-equal "a value in a type that doubles 60 times" '(accepted accepted)
  (let ((env (make-environment)) (D (lambda (i) (string->symbol (string-append "D" (number->string i))))))
    (for-each (lambda (d) (run-core env d))
              '((axiom Nat () Type) (axiom Nat.zero () Nat) (axiom Pair () (-> Nat Nat Nat)) (axiom True () Prop)
                (def P () (-> Nat Nat Prop) (fun ((z Nat) (q Nat)) True))
                (def D0 () (-> Nat Prop) (fun ((z Nat)) (forall ((q Nat)) (P z q))))))
    (let loop ((i 1))
      (if (<= i 60)
          (begin (run-core env `(def ,(D i) () (-> Nat Prop) (fun ((z Nat)) (,(D (- i 1)) (Pair z z))))) (loop (+ i 1)))))
    (run-core env '(axiom c () (forall ((x Nat)) (D60 x))))
    (set-step-limit! 20000)
    (let ((answers (map (lambda (x) (outcome (begin (infer env (core->term x)) 'accepted)))
                        '((let ((x Nat 0)) ((c x) 0)) (let ((x Nat 0)) (fun ((y Nat)) ((c x) y)))))))
      (set-step-limit! 5000000)
      answers)))

;; Terms have a hash, and it is looked at first.  The names glad and curie have the same, and so has
;; everything that is made of them in the same way.  So have the function and the type made of the
;; same two parts, all sorts, a constant at all levels, the numbers 5 and 16777218, and a field of
;; one number and of two types.
(test-equal "other things with the same hash" '()
  (let ((env (make-environment)))
    (for-each (lambda (d) (run-core env d))
              '((axiom Nat () Type) (axiom Nat.zero () Nat) (axiom g () (-> Nat Nat Nat))
                (axiom glad () Nat) (axiom curie () Nat) (axiom glad.T () Type) (axiom curie.T () Type) (axiom at (u) Nat)
                (inductive box () 0 Type (box.mk (-> Nat box))) (axiom glad.b () box) (axiom curie.b () box)))
    (let loop ((ps (map (lambda (p) (map core->term p))
                        '((glad curie) ((g glad 0) (g curie 0)) ((g 0 glad) (g 0 curie))
                          ((fun ((x glad.T)) 0) (fun ((x curie.T)) 0)) ((fun ((x Nat)) glad) (fun ((x Nat)) curie))
                          ((-> glad.T Nat) (-> curie.T Nat)) ((-> Nat glad.T) (-> Nat curie.T))
                          ((fun ((x Nat)) Nat) (-> Nat Nat))
                          ((let ((x Nat glad)) x) (let ((x Nat curie)) x))
                          ((let ((x Nat 0)) glad) (let ((x Nat 0)) curie))
                          ((Sort u) (Sort v)) ((Sort u) (Sort (succ u))) ((Sort (succ u)) (Sort (succ v)))
                          ((Sort (max u v)) (Sort (max w v))) ((Sort (max u v)) (Sort (max u w)))
                          ((Sort (max u v)) (Sort (imax u v))) ((@ at u) (@ at v))
                          ((lit 5) (lit 16777218)) ((lit 16777218) (lit 5)) ((proj box 0 glad.b) (proj box 0 curie.b)))))
               (called-equal '()))
      (cond ((null? ps) called-equal)
            ((def-eq? env (caar ps) (cadar ps)) (loop (cdr ps) (cons (map term->core (car ps)) called-equal)))
            (else (loop (cdr ps) called-equal))))))
;; Names chosen by hash, so that a term b has the same one as a term a that is a part of it.  With a
;; hash of 24 bits a program finds such names in a few seconds.
(test-equal "a term and one that holds it, with the same hash" '(#f #f #f #f #f #f #f #f)
  (let* ((env (make-environment)) (term (lambda (x) (core->term x))) (nat (term 'Nat))
         (both-ways (lambda (a b) (list (def-eq? env a b) (def-eq? env b a)))))
    (for-each (lambda (d) (run-core env d))
              '((axiom Nat () Type) (axiom Nat.succ () (-> Nat Nat)) (axiom nought () Nat)
                (axiom flub-droll () Type) (axiom zonal-fire () Type)
                (axiom calm-dap () (-> Nat Nat)) (axiom bees-wain () Nat)))
    (append
     (let* ((b (term 'flub-droll)) (a (mk-pi 'x nat b 'explicit)))
       (both-ways a (mk-pi 'x a b 'explicit)))
     (let* ((t (term 'zonal-fire)) (a (mk-pi 'x t nat 'explicit)))
       (both-ways a (mk-pi 'x t a 'explicit)))
     (let* ((body (mk-app (term 'calm-dap) (mk-bvar 0))) (a (mk-let 'x nat (term 'nought) body)))
       (both-ways a (mk-let 'x nat a body)))
     (let* ((v (term 'bees-wain)) (a (mk-let 'x nat v (mk-app (term 'Nat.succ) (mk-bvar 1))))
            (of-y (lambda (body) (mk-lam 'y nat body 'explicit))))
       (both-ways (of-y a) (of-y (mk-let 'x nat v a)))))))
(test-equal "three hundred, written twice" #t (equal-within 4000 300 300))
;; With all its parts written out this has 2^40 numbers, and there are two of them.  Nobody
;; needs to look at them, neither when they are thrown away nor in a proof.  So all looks in
;; advance together may take a quarter of the steps of the rest of the work, and 1,000 more.
(define (doubled) (let loop ((i 0) (t (core->term 0)))
                    (if (= i 40) t (loop (+ i 1) (apply-term (mk-const 'g '()) (list t t))))))
(define (thrown-away) (mk-app (core->term '(fun ((x Nat)) 0)) (doubled)))
(define (many-of f) (let loop ((i 0)) (if (= i 20) (core->term 0) (apply-term (mk-const 'g '()) (list (f) (loop (+ i 1)))))))
(test-equal "large terms that are thrown away: two, and twenty times two" '(#t #t)
  (list (within 200 (def-eq? numbers (thrown-away) (thrown-away)))
        (within 2000 (def-eq? numbers (many-of thrown-away) (many-of thrown-away)))))
(test-equal "two large proofs of one statement" #t
  (let ((h (fresh-fvar 'h (core->term '(-> Nat (forall ((p Prop)) (-> p p)))))))
    (within 12000 (def-eq? numbers (mk-app h (doubled)) (mk-app h (doubled))))))

;; Both are unfolded at each step, and the same two sums come up again and again.
(test-equal "two factors that change places" #t (equal-within 400000 '(* 8 16) '(* 16 8)))
;; The kernel remembers which calls had different arguments.  Here are a hundred, which are
;; equal once both are unfolded, and then two calls that are equal for no other reason than their
;; arguments: two proofs of one statement.  Those have to be compared, whatever came before.
(for-each
 (lambda (d) (run-core numbers d))
 '((def I () Prop (forall ((p Prop)) (-> p p)))
   (axiom both () (And I I))
   (def zero () (-> Nat Nat) (fun ((n Nat)) 0))
   (def zero-too () (-> Nat Nat) (fun ((n Nat)) 0))
   (def nothing () (-> Nat Nat) (fun ((n Nat)) (zero n)))
   (def of-pair () (-> (And I I) Nat)
     (fun ((h (And I I))) ((@ And.rec 1) I I (fun ((h (And I I))) Nat) (fun ((a I) (b I)) 0) h)))
   (def of-pair-too () (-> Nat (And I I) Nat)
     (fun ((n Nat) (h (And I I))) ((@ And.rec 1) I I (fun ((h (And I I))) Nat) (fun ((a I) (b I)) 0) h)))))
(define named '(of-pair both))
(define written-out '(of-pair (And.intro I I (fun ((p Prop) (h p)) h) (fun ((p Prop) (h p)) h))))
(define (after-many left right)
  (let ((calls (lambda (f last) (let loop ((i 0)) (if (= i 100) last `(g ,(f i) ,(loop (+ i 1))))))))
    (equal-within 200000 (calls left named) (calls right written-out))))
(test-equal "many calls that differ, and one that does not: others, its left side, its right side" '(#t #t #t)
  (list (after-many (lambda (i) `(zero ,i)) (lambda (i) `(zero-too ,i)))
        (after-many (lambda (i) named) (lambda (i) `(of-pair-too ,i both)))
        (after-many (lambda (i) `(nothing ,i)) (lambda (i) written-out))))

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
(test-equal "and the highest is found wherever it stands" (vector->list (make-vector 9 3))
  (let ((env (make-environment)))
    (for-each (lambda (d) (run-core env d))
              '((inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
                (inductive box () 0 Type (box.mk (-> Nat box)))
                (def low () (-> Nat Nat) (fun ((n Nat)) n)) (def high () (-> Nat Nat) (fun ((n Nat)) (low n)))
                (def N () Type Nat) (def M () Type N)))
    (map (lambda (name type value)
           (run-core env `(def ,name () ,type ,value))
           (declaration-height (environment-ref env name)))
         '(d1 d2 d3 d4 d5 d6 d7 d8 d9) '(Nat Nat Nat (-> Nat Nat) (-> Nat Nat) Nat Nat Nat Nat)
         '((high 0) (low (high 0)) (Nat.succ (high 0)) (fun ((n M)) (low n)) (fun ((n Nat)) (high n))
           (let ((x M 0)) (low x)) (let ((x Nat (high 0))) (low x)) (let ((x Nat 0)) (high x)) (proj box 0 (box.mk (high 0)))))))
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
