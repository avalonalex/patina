
;; What `(patina proof elab)` makes of what a person writes: holes and how they are filled,
;; universe levels, `match`, and how a term is printed.
;;
;; A wrong answer here does no harm to a theorem, since the kernel checks what comes out.
;; It can do harm to a statement, which says what you wrote only if the holes were filled
;; as you meant.

(import (scheme base) (scheme cxr) (scheme write)
        (patina proof) (patina proof kernel) (patina proof core) (patina proof elab) (srfi 64))

(test-begin "proof elaborate")

(define (start!) (reset-holes!) (set-current-env! (proof-environment)))
(define-syntax outcome
  (syntax-rules ()
    ((_ form) (guard (e ((error-object? e) (cons (error-object-message e) (error-object-irritants e)))) form))))
(define-syntax reason
  (syntax-rules () ((_ form) (let ((r (outcome form))) (if (and (pair? r) (string? (car r))) (car r) r)))))
;; In core notation nothing is left out.
(define (full x) (start!) (reason (term->core (elaborate x '() #f))))
(define (full-type x) (start!) (reason (term->core (elaborate-type x '()))))
;; x as a term of the type.
(define (full-as type x) (start!) (reason (term->core (elaborate x '() (elaborate-type type '())))))

(def (id (implicit A : (Sort u)) (a : A)) A a)
(axiom f (-> Nat Nat))
(axiom P (-> Nat Prop))

;; ---------------------------------------------------------------------------
;; What was left out
;; ---------------------------------------------------------------------------

(test-equal "a type, found from an argument" '((@ id 1) Nat (Nat.succ Nat.zero)) (full '(id 1)))
(test-equal "a level, found from a type" '((@ id 2) Type Nat) (full '(id Nat)))
(test-equal "and from a proof" '((@ id 0) True True.intro) (full '(id True.intro)))
(test-equal "from what is wanted" '((@ List.nil 0) Nat) (full-as '(List Nat) 'List.nil))
(test-equal "from a later argument" '((@ Eq 1) ((@ List 0) Nat) ((@ List.nil 0) Nat) ((@ List.cons 0) Nat (Nat.succ Nat.zero) ((@ List.nil 0) Nat)))
  (full '(= List.nil (List.cons 1 List.nil))))
(test-equal "nothing is left out after @" '((@ id 1) Nat Nat.zero) (full '(@ id Nat 0)))
(test-equal "a hole that is written" '((@ id 1) Nat Nat.zero) (full '(@ id _ 0)))
(test-equal "the type of a variable" '(fun ((x Nat)) (f x)) (full '(fun (x) (f x))))
(test-equal "and in forall" '(forall ((x Nat)) (P x)) (full-type '(forall (x) (P x))))
(test-equal "an arrow in the place of a function's type" '(-> (-> Nat Nat) Nat)
  (full-type '(-> (-> Nat Nat) Nat)))

;; A function for a hole: `p` in (Exists.intro w h).
(test-equal "a hole that stands for a function"
  '((@ Exists.intro 1) Nat (fun ((n Nat)) ((@ Eq 1) Nat (f n) (f Nat.zero))) Nat.zero ((@ Eq.refl 1) Nat (f Nat.zero)))
  (full-as '(exists ((n : Nat)) (= (f n) (f 0))) '(Exists.intro 0 Eq.refl)))
(test-equal "the motive of a recursor"
  '(fun ((n Nat) (m Nat) (h ((@ Eq 1) Nat n m)))
     ((@ Eq.subst 1) Nat (fun ((x Nat)) (P x)) n m h))
  (full-as '(forall ((n m : Nat)) (-> (= n m) (P n) (P m)))
           '(fun (n m h) (@ Eq.subst Nat (fun (x) (P x)) n m h))))

(test-equal "what nothing can tell" "cannot work out a part of" (full 'List.nil))
(test-equal "too many arguments" "applied to too many arguments" (full '(f 1 2)))
(test-equal "an unknown name" "unknown name" (full '(f nobody)))
(test-equal "not what is wanted" "type mismatch" (full '(f True)))
(test-equal "a function applied to itself" "applied to too many arguments" (full '(fun (x) (x x))))
;; Each argument was read three times if it was wrong, and so was each argument of that one.
(define (nested n x) (if (= n 0) x (list '+ 1 (nested (- n 1) x))))
(test-equal "something wrong 40 levels deep" '("unknown name" "type mismatch")
  (list (full (nested 40 'nobody)) (full (nested 40 'True))))

;; ---------------------------------------------------------------------------
;; Making two terms equal
;; ---------------------------------------------------------------------------

(define nat (mk-const 'Nat '()))
(define (value h) (let ((v (resolve h))) (if (hole-of v) 'open (term->core v))))
(define (in-context names) (map (lambda (n) (cons n (fresh-fvar n nat))) names))
(define (read x context) (resolve (elab x context #f)))
(define-syntax with-holes                ; each a number, which may depend on the variables
  (syntax-rules ()
    ((_ context (hole ...) body)
     (begin (start!) (let ((hole (new-hole nat context)) ...) body)))))

(test-equal "a hole and a term" '(#t (f (Nat.succ Nat.zero)))
  (with-holes '() (a) (let ((r (unify a (read '(f 1) '())))) (list r (value a)))))
(test-equal "inside of two terms" '(#t (Nat.succ Nat.zero) (f Nat.zero))
  (with-holes '() (a b)
    (let ((r (unify (read '(= 1 _) (list)) (read '(= 1 1) '()))))
      (unify (mk-app (mk-const 'f '()) a) (read '(f 1) '()))
      (unify (read '(f (f 0)) '()) (mk-app (mk-const 'f '()) b))
      (list r (value a) (value b)))))
(test-equal "two holes, and then a value" '(Nat.zero Nat.zero)
  (with-holes '() (a b) (begin (unify a b) (unify b (read 0 '())) (list (value a) (value b)))))
(test-equal "a hole inside its own value" '(#f open)
  (with-holes '() (a) (let ((r (unify a (mk-app (mk-const 'f '()) a)))) (list r (value a)))))
(test-equal "by computing" '(#t #f)
  (begin (start!) (list (unify (read '(+ 2 2) '()) (read '(* 2 2) '())) (unify (read '(+ 2 2) '()) (read 5 '())))))
(test-equal "by computing with a hole" '(#t Nat.zero)
  (with-holes '() (a) (let ((r (unify (apply-term (mk-const 'Nat.add '()) (list a (read 2 '()))) (read 2 '()))))
                        (list r (value a)))))
(test-equal "two proofs of one statement" #t
  (begin (start!)
         (let ((statement (elaborate-type '(P 0) '())))
           (unify (fresh-fvar 'h statement) (fresh-fvar 'k statement)))))
(test-equal "eta" #t
  (begin (start!) (unify (read 'f '()) (read '(fun ((x : Nat)) (f x)) '()))))

;; A hole knows where it was made: its value can use only the variables that were there.
(let* ((context (in-context '(x y))) (x (cdar context)) (y (cdadr context)))
  (test-equal "a variable that the hole may see, and one that it may not" '(#t #f)
    (with-holes (list (car context)) (a b) (list (unify a x) (unify b y))))
  (test-equal "a hole that sees more is narrowed" '(#t #f #t)
    (with-holes (list (car context)) (a)
      (let* ((b (new-hole nat context)) (r (unify a (mk-app (mk-const 'f '()) b))))
        (list r (unify b y) (unify b x)))))
  ;; ?h x = f x has one answer that does not look at x by itself.  ?h x x = f x has more, and
  ;; one of them is a guess that is as good as another: the kernel sees what comes of it.
  (test-equal "a hole applied to a variable" '(#t (fun ((x Nat)) (f x)))
    (begin (start!)
           (let* ((h (new-hole (mk-pi '_ nat nat 'explicit) '())) (r (unify (mk-app h x) (mk-app (mk-const 'f '()) x))))
             (list r (value h)))))
  (test-equal "applied to one variable twice" '(#t (fun ((x Nat)) f))
    (begin (start!)
           (let* ((h (new-hole (mk-pi '_ nat (mk-pi '_ nat nat 'explicit) 'explicit) '()))
                  (r (unify (apply-term h (list x x)) (mk-app (mk-const 'f '()) x))))
             (list (if r #t #f) (value h))))))

(test-equal "what an attempt that failed has filled is empty again" '(#f open)
  (with-holes '() (a)
    (let ((r (attempt (lambda () (and (unify a (read 1 '())) (unify (read 1 '()) (read 2 '()))))))) (list r (value a)))))
(test-equal "an error is a failure too" '(#f open)
  (with-holes '() (a)
    (let ((r (attempt (lambda () (unify a (read 1 '())) (read 'nobody '()))))) (list r (value a)))))
;; That the kernel gave up is not a no.
(test-equal "but not when the kernel gives up" "(kernel) gave up; steps allowed:"
  (begin (start!) (set-step-limit! 100)
         (let ((r (reason (attempt (lambda () (def-eq? (proof-environment) (read '(* 9 9) '()) (read 81 '())))))))
           (set-step-limit! 5000000) r)))

;; ---------------------------------------------------------------------------
;; Forms
;; ---------------------------------------------------------------------------

(test-equal "levels" '((Type 2) (Type u) (Sort (max u v)) (Sort (imax u v)) Prop Type)
  (map full '((Type 2) (Type u) (Sort (max u v)) (Sort (imax u v)) (Sort 0) (Sort 1))))
(test-equal "several variables of one type" '(forall ((x Nat) (y Nat)) ((@ Eq 1) Nat x y))
  (full-type '(forall ((x y : Nat)) (= x y))))
(test-equal "other letters for the same" #t
  (equal? (full '(∀ ((x : Nat)) (∃ ((y : Nat)) (→ (∧ (P x) (P y)) (¬ (P x))))))
          (full '(forall ((x : Nat)) (exists ((y : Nat)) (-> (and (P x) (P y)) (not (P x))))))))
(test-equal "let puts the value in" '(f (f Nat.zero)) (full '(let ((x (f 0)) (y (f x))) y)))
(test-equal "the" '((@ List.nil 0) Nat) (full '(the (List Nat) List.nil)))
(test-equal "have" '((fun ((h True)) h) True.intro) (full '(have (h : True) True.intro h)))
(test-equal "have hides the proof" "type mismatch"
  (full '(have (n : Nat) 1 (the (= n 1) Eq.refl))))
(test-equal "by" '((fun ((h True)) h) True.intro) (full-as 'True '(by (have (h : True) True.intro) (exact h))))

(test-equal "match" '(fun ((n Nat)) ((@ Nat.rec 1) (fun ((t Nat)) Nat) Nat.zero (fun ((k Nat) (ih Nat)) k) n))
  (full '(fun ((n : Nat)) (match n (zero 0) ((succ k) k)))))
(test-equal "clauses in another order, and names in full" #t
  (equal? (full '(fun ((n : Nat)) (match n (zero 0) ((succ k) k))))
          (full '(fun ((n : Nat)) (match n ((Nat.succ k) k) (Nat.zero 0))))))
(test-equal "a goal that depends on what is matched" 'ok
  (example (forall ((n : Nat)) (or (= n 0) (exists ((k : Nat)) (= n (Nat.succ k)))))
    (fun (n) (match n (zero (Or.inl Eq.refl)) ((succ k) (Or.inr (Exists.intro k Eq.refl)))))))
(test-equal "and on an index" 'ok
  (example (forall ((a b : Nat) (h : (= a b))) (= b a)) (fun (a b h) (match h (refl Eq.refl)))))
(test-equal "a proof is not taken apart to make data"
  "a proof may only be taken apart to make another proof, and this is not one:"
  (full '(fun ((h : (exists ((n : Nat)) (P n)))) (the Nat (match h ((intro n k) n))))))
(test-equal "no clause" "no clause for" (full '(match 0 (zero 1))))
(test-equal "nothing to match" "not a member of an inductive type" (full '(match f (zero 1))))

;; ---------------------------------------------------------------------------
;; Printing
;; ---------------------------------------------------------------------------

(define (again x) (start!) (show-term (elaborate x '() #f)))
(define as-written
  '(Prop Type (Type 1) Nat 3 (f 3) (-> Nat Nat) (= 1 (+ 1 0)) (List Nat) (forall ((x : Nat)) (P x))
    (forall ((x y : Nat) (h : (= x y))) (= h h)) (fun ((x y : Nat)) (+ x y)) (not (and True (or False True)))
    (exists ((n : Nat)) (P n)) (iff True (-> True True)) (Nat.succ (f 1))))
(test-equal "printed as it was written" as-written
  (map again as-written))
(test-equal "implicit arguments are hidden" '(Eq.trans Eq.refl Eq.refl)
  (begin (start!) (show-term (elaborate '(Eq.trans (@ Eq.refl Nat 1) Eq.refl) '() #f))))
;; Two terms that differ may not look alike because of a name.
(define prop (mk-sort level-zero))
(axiom p Prop)
(test-equal "a variable with the name of a constant" '((forall ((p1 : Prop)) (-> p1 p)) (forall ((p : Prop)) (-> p p)))
  (map show-term
       (list (mk-pi 'p prop (mk-pi 'h (mk-bvar 0) (mk-const 'p '()) 'explicit) 'explicit)
             (mk-pi 'p prop (mk-pi 'h (mk-bvar 0) (mk-bvar 1) 'explicit) 'explicit))))
(test-equal "two variables of one name" '(fun ((x x1 : Nat)) (+ x x1))
  (show-term (mk-lam 'x nat (mk-lam 'x nat (apply-term (mk-const 'Nat.add '()) (list (mk-bvar 1) (mk-bvar 0)))
                                    'explicit) 'explicit)))
;; Nor because it has the name of a notation, a word of the language or a number.
(define (one-two name) (mk-pi name (core->term '(-> Nat Nat Prop))
                              (mk-pi '_ (core->term '((@ Eq 1) Nat 1 2)) (apply-term (mk-bvar 1) (list (read 1 '()) (read 2 '()))) 'explicit)
                              'explicit))
(test-equal "a variable with a name that means something else"
  '((forall ((=1 : (-> Nat Nat Prop))) (-> (= 1 2) (=1 1 2)))
    (forall ((->1 : (-> Nat Nat Prop))) (-> (= 1 2) (->1 1 2)))
    (forall ((x1 : (-> Nat Nat Prop))) (-> (= 1 2) (x1 1 2))))
  (begin (start!) (map show-term (list (one-two '=) (one-two '->) (one-two (string->symbol "1"))))))
(test-equal "a bound variable with the name of a free one" '((exists ((y1 : Nat)) (= y y1)) (exists ((y : Nat)) (= y y)))
  (let ((y (fresh-fvar 'y nat)))
    (start!)
    (map (lambda (x) (show-term (elaborate-type x (list (cons 'x y)))))
         '((exists ((y : Nat)) (= x y)) (exists ((y : Nat)) (= y y))))))
;; Each statement of the prelude, printed and read again.
(test-equal "what is printed can be read" '()
  (let loop ((ds (environment-declarations (proof-environment))) (wrong '()))
    (if (null? ds)
        wrong
        (let ((type (declaration-type (car ds))))
          (start!)
          (loop (cdr ds)
                (if (eq? #t (reason (def-eq? (proof-environment) type (elaborate-type (show-term type) '()))))
                    wrong
                    (cons (declaration-name (car ds)) wrong)))))))

(test-end)
