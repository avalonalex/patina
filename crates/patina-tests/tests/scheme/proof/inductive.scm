;; Inductive types of `(patina proof)`: the function that the kernel makes from the
;; declaration of a type, its recursor, and how it computes.
;;
;; check.scm shows which types are accepted.  But a declaration that is accepted
;; shows little of the recursor that came with it, so here it is compared with what
;; one would write by hand.

(import (scheme base) (scheme cxr) (scheme write) (patina proof kernel) (patina proof core) (srfi 64))

(test-begin "proof inductive types")

(define env (make-environment))
(define-syntax outcome
  (syntax-rules ()
    ((_ body) (guard (e ((error-object? e) (error-object-message e))) body))))

;; Free variables have numbers and so have bound ones, and a kernel that looks only at the
;; number takes one for the other.  Here T stands at the bound variable i, and one of the
;; six i is the number that the parameter A has got.  (First in this file, while numbers
;; are small, since it takes i binders.)
(define (at-bound-variable i)
  (let ((T (mk-const 'T '())) (type (core->term 'Type)))
    (define (binders n body) (if (= n 0) body (mk-pi '_ type (binders (- n 1) body) 'explicit)))
    (outcome
     (add-inductive! (make-environment) 'T '() 1 (core->term '(-> Type (Type 1)))
                     (list (cons 'T.mk
                                 (mk-pi 'A type
                                        (mk-pi '_ (binders (+ i 1) (mk-app T (mk-bvar i))) (mk-app T (mk-bvar 1)) 'explicit)
                                        'explicit)))))))
(test-equal "a bound variable is not the parameter" '("(kernel) the type occurs at parameters other than its own")
  (let loop ((n 1) (said '()))
    (if (> n 6)
        said
        (let ((s (at-bound-variable (+ n (fvar-id (fresh-fvar 'x (core->term 'Prop)))))))
          (loop (+ n 1) (if (member s said) said (cons s said)))))))

(for-each
 (lambda (d) (run-core env d))
 '((inductive True () 0 Prop (True.intro True))
   (inductive False () 0 Prop)
   (inductive And () 2 (-> Prop Prop Prop)
     (And.intro (forall ((p Prop) (q Prop)) (-> p q (And p q)))))
   (inductive Or () 2 (-> Prop Prop Prop)
     (Or.inl (forall ((p Prop) (q Prop)) (-> p (Or p q))))
     (Or.inr (forall ((p Prop) (q Prop)) (-> q (Or p q)))))
   (inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
     (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
   (inductive Exists (u) 2 (forall ((A (Sort u))) (-> (-> A Prop) Prop))
     (Exists.intro (forall ((A (Sort u)) (P (-> A Prop)) (w A)) (-> (P w) ((@ Exists u) A P)))))
   (inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
   (inductive List (u) 1 (-> (Type u) (Type u))
     (List.nil (forall ((A (Type u))) ((@ List u) A)))
     (List.cons (forall ((A (Type u)) (head A) (tail ((@ List u) A))) ((@ List u) A))))
   ;; a number is an index: it differs from one constructor to the other
   (inductive vec () 1 (-> Type Nat Type)
     (vec.nil (forall ((A Type)) (vec A 0)))
     (vec.cons (forall ((A Type) (n Nat)) (-> A (vec A n) (vec A (Nat.succ n))))))
   ;; the recursive field is a function
   (inductive tree () 0 Type (leaf tree) (node (-> (-> Nat tree) tree)))
   ;; the field must be computed before one sees that it makes a W, and for which number
   (inductive W () 0 (-> Nat Type)
     (W.mk (-> (forall ((n Nat)) ((fun ((k Nat)) (forall ((m Nat)) (W k))) n)) (W 0))))
   ;; two recursive fields, and levels that take the first names for a new one
   (inductive fork (u u_1) 1 (-> (Type u) (Type (max u u_1)))
     (tip (forall ((A (Type u))) ((@ fork u u_1) A)))
     (fork.mk (forall ((A (Type u)) (l ((@ fork u u_1) A)) (x A) (r ((@ fork u u_1) A))) ((@ fork u u_1) A))))
   ;; two constructors without fields, in Prop
   (inductive either () 0 Prop (this either) (that either))
   (inductive Acc (u) 2 (forall ((A (Sort u))) (-> (-> A A Prop) A Prop))
     (Acc.intro (forall ((A (Sort u)) (r (-> A A Prop)) (x A))
       (-> (forall ((y A)) (-> (r y x) ((@ Acc u) A r y))) ((@ Acc u) A r x)))))
   (inductive punit (u) 0 (Sort u) (punit.unit (@ punit u)))))
(define (info name) (declaration-data (environment-ref env name)))

;; ---------------------------------------------------------------------------
;; The recursor's type
;; ---------------------------------------------------------------------------

;; The same term, but for the names of variables.
(define (same? a b)
  (define (both? kind? . parts)
    (and (kind? a) (kind? b)
         (let loop ((ps parts))
           (or (null? ps) (and (same? ((car ps) a) ((car ps) b)) (loop (cdr ps)))))))
  (or (both? app? app-fn app-arg)
      (both? lam? binder-type binder-body)
      (both? pi? binder-type binder-body)
      (and (bvar? a) (bvar? b) (= (bvar-index a) (bvar-index b)))
      (and (sort? a) (sort? b) (level=? (sort-level a) (sort-level b)))
      (and (const? a) (const? b) (eq? (const-name a) (const-name b))
           (equal? (map level->core (const-levels a)) (map level->core (const-levels b))))))

;; Answers #t, or what the kernel made in its place.
(define (recursor-is? type name levels expected)
  (let ((d (environment-ref env name)))
    (or (and (equal? (declaration-params d) levels) (same? (declaration-type d) (core->term expected)))
        (list (declaration-params d) (term->core (declaration-type d))))))
(define-syntax recursor
  (syntax-rules ()
    ((_ type name levels expected)
     (test-equal (symbol->string 'name) #t (recursor-is? 'type 'name 'levels 'expected)))))

;; Induction, if C is a proposition, and recursion, if it is data.
(recursor Nat Nat.rec (u)
  (forall ((C (-> Nat (Sort u))))
    (-> (C 0) (forall ((n Nat)) (-> (C n) (C (Nat.succ n)))) (forall ((n Nat)) (C n)))))
(recursor List List.rec (u_1 u)
  (forall ((A (Type u)) (C (-> ((@ List u) A) (Sort u_1))))
    (-> (C ((@ List.nil u) A))
        (forall ((x A) (xs ((@ List u) A))) (-> (C xs) (C ((@ List.cons u) A x xs))))
        (forall ((xs ((@ List u) A))) (C xs)))))
;; C may say something else for each index.
(recursor vec vec.rec (u)
  (forall ((A Type) (C (forall ((n Nat)) (-> (vec A n) (Sort u)))))
    (-> (C 0 (vec.nil A))
        (forall ((n Nat) (x A) (xs (vec A n))) (-> (C n xs) (C (Nat.succ n) (vec.cons A n x xs))))
        (forall ((n Nat) (xs (vec A n))) (C n xs)))))
;; The hypothesis holds for whatever the function gives.
(recursor tree tree.rec (u)
  (forall ((C (-> tree (Sort u))))
    (-> (C leaf) (forall ((f (-> Nat tree))) (-> (forall ((n Nat)) (C (f n))) (C (node f))))
        (forall ((t tree)) (C t)))))
(recursor W W.rec (u)
  (forall ((C (forall ((n Nat)) (-> (W n) (Sort u)))))
    (-> (forall ((f (forall ((n Nat)) ((fun ((k Nat)) (forall ((m Nat)) (W k))) n))))
          (-> (forall ((n Nat) (m Nat)) (C n (f n m))) (C 0 (W.mk f))))
        (forall ((n Nat) (w (W n))) (C n w)))))
;; One hypothesis for each branch, in the order of the branches.
(recursor fork fork.rec (u_2 u u_1)
  (forall ((A (Type u)) (C (-> ((@ fork u u_1) A) (Sort u_2))))
    (-> (C ((@ tip u u_1) A))
        (forall ((l ((@ fork u u_1) A)) (x A) (r ((@ fork u u_1) A)))
          (-> (C l) (C r) (C ((@ fork.mk u u_1) A l x r))))
        (forall ((t ((@ fork u u_1) A))) (C t)))))
;; Data out of a proof: only if there is nothing to be learned from it.
(recursor False False.rec (u) (forall ((C (-> False (Sort u))) (h False)) (C h)))
(recursor And And.rec (u)
  (forall ((p Prop) (q Prop) (C (-> (And p q) (Sort u))))
    (-> (forall ((a p) (b q)) (C (And.intro p q a b))) (forall ((h (And p q))) (C h)))))
(recursor Eq Eq.rec (u_1 u)
  (forall ((A (Sort u)) (a A) (C (forall ((b A)) (-> ((@ Eq u) A a b) (Sort u_1)))))
    (-> (C a ((@ Eq.refl u) A a)) (forall ((b A) (h ((@ Eq u) A a b))) (C b h)))))
;; Which of the two it was may not be asked, nor what the witness is.
(recursor Or Or.rec ()
  (forall ((p Prop) (q Prop) (C (-> (Or p q) Prop)))
    (-> (forall ((a p)) (C (Or.inl p q a))) (forall ((b q)) (C (Or.inr p q b)))
        (forall ((h (Or p q))) (C h)))))
(recursor Exists Exists.rec (u)
  (forall ((A (Sort u)) (P (-> A Prop)) (C (-> ((@ Exists u) A P) Prop)))
    (-> (forall ((w A) (h (P w))) (C ((@ Exists.intro u) A P w h)))
        (forall ((h ((@ Exists u) A P))) (C h)))))
;; Since Lean 4.38 a proposition that is written with itself gives only proofs.
(recursor Acc Acc.rec (u)
  (forall ((A (Sort u)) (r (-> A A Prop)) (C (forall ((x A)) (-> ((@ Acc u) A r x) Prop))))
    (-> (forall ((x A) (h (forall ((y A)) (-> (r y x) ((@ Acc u) A r y)))))
          (-> (forall ((y A) (s (r y x))) (C y (h y s))) (C x ((@ Acc.intro u) A r x h))))
        (forall ((x A) (h ((@ Acc u) A r x))) (C x h)))))

;; `_` is the name of a variable that nobody needs, and _ih would say little.
(define (hypothesis-name field)
  (let* ((env (make-environment)) (T (mk-const 'T '())) (type (mk-sort (level-succ level-zero))))
    (add-inductive! env 'T '() 0 type (list (cons 'T.mk (mk-pi field T T 'explicit))))
    ;; (forall ((C (-> T (Sort u)))) (-> (forall ((field T)) (-> (C field) ...)) ...))
    (let ((minor (binder-type (binder-body (declaration-type (environment-ref env 'T.rec))))))
      (binder-name (binder-body minor)))))
(test-equal "names of induction hypotheses" '(n_ih ih) (map hypothesis-name '(n _)))

;; ---------------------------------------------------------------------------
;; What the kernel knows about a type
;; ---------------------------------------------------------------------------

(test-equal "a type: parameters, indices, constructors, recursor"
  '((Nat 0 0 (Nat.zero Nat.succ) Nat.rec) (vec 1 1 (vec.nil vec.cons) vec.rec) (False 0 0 () False.rec)
    (Eq 2 1 (Eq.refl) Eq.rec))
  (map (lambda (name)
         (let ((i (info name)))
           (list name (inductive-nparams i) (inductive-nindices i) (inductive-constructors i) (inductive-recursor i))))
       '(Nat vec False Eq)))
(test-equal "a constructor: its type, parameters, fields"
  '((Nat.zero Nat 0 0) (Nat.succ Nat 0 1) (vec.cons vec 1 3) (And.intro And 2 2))
  (map (lambda (name)
         (let ((i (info name)))
           (list name (constructor-inductive i) (constructor-nparams i) (constructor-nfields i))))
       '(Nat.zero Nat.succ vec.cons And.intro)))
;; K? is for a proposition with one constructor and no fields.  Rules are for
;; computing, and nobody computes a proof, so what only proves has none.
(test-equal "a recursor: its type, parameters, cases, indices, K?, from proofs?, rules"
  '((Nat.rec Nat 0 2 0 #f #f (Nat.zero Nat.succ)) (vec.rec vec 1 2 1 #f #f (vec.nil vec.cons))
    (True.rec True 0 1 0 #t #t (True.intro)) (Eq.rec Eq 2 1 1 #t #t (Eq.refl))
    (And.rec And 2 1 0 #f #t (And.intro)) (False.rec False 0 0 0 #f #t ())
    (Or.rec Or 2 2 0 #f #t ()) (Acc.rec Acc 2 1 1 #f #t ()) (punit.rec punit 0 1 0 #f #t (punit.unit)))
  (map (lambda (name)
         (let ((r (info name)))
           (list name (recursor-inductive r) (recursor-nparams r) (recursor-nminors r) (recursor-nindices r)
                 (recursor-k? r) (recursor-proofs? r) (map car (recursor-rules r)))))
       '(Nat.rec vec.rec True.rec Eq.rec And.rec False.rec Or.rec Acc.rec punit.rec)))
(test-equal "all are declared, in this order"
  '((Nat inductive) (Nat.zero constructor) (Nat.succ constructor) (Nat.rec recursor))
  (let ((env (make-environment)))
    (run-core env '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat))))
    (map (lambda (d) (list (declaration-name d) (declaration-kind d))) (environment-declarations env))))

;; ---------------------------------------------------------------------------
;; Computing
;; ---------------------------------------------------------------------------

(for-each
 (lambda (d) (run-core env d))
 '((axiom P () (-> Nat Prop)) (axiom p0 () (P 0)) (axiom f () (-> Nat Nat Nat))
   (theorem both () (And True True) (And.intro True True True.intro True.intro))
   ;; a proof that computes to itself for ever: check.scm has more about it
   (axiom propext () (forall ((p Prop) (q Prop)) (-> (-> p q) (-> q p) ((@ Eq 1) Prop p q))))
   (def Same () Prop (forall ((A Prop)) (-> A A)))
   (def twice-itself () (-> Same Same) (fun ((z Same)) (z Same z)))
   (def omega () Same
     (fun ((A Prop))
       ((@ Eq.rec 0 1) Prop (-> Same Same) (fun ((X Prop) (e ((@ Eq 1) Prop (-> Same Same) X))) X) twice-itself
         (-> A A) (propext (-> Same Same) (-> A A) (fun ((g (-> Same Same)) (a A)) a) (fun ((g (-> A A))) twice-itself)))))))
(define (normal x) (outcome (term->core (whnf env (core->term x)))))
(define (equal-terms? x y) (outcome (def-eq? env (core->term x) (core->term y))))

;; n + m, and the number before.
(define plus '(fun ((n Nat) (m Nat)) ((@ Nat.rec 1) (fun ((x Nat)) Nat) n (fun ((k Nat) (r Nat)) (Nat.succ r)) m)))
(define before '((@ Nat.rec 1) (fun ((n Nat)) Nat) 0 (fun ((n Nat) (r Nat)) n)))
(test-equal "2 + 3 = 5, and not 6" '(#t #f)
  (list (equal-terms? (list plus 2 3) 5) (equal-terms? (list plus 2 3) 6)))
(test-equal "only as far as the first constructor" '(Nat.succ (@ Nat.rec 1))
  (let ((x (normal (list plus 2 3)))) (list (car x) (car (cadr x)))))
(test-equal "each case gets its own fields" '(Nat.zero Nat.zero)
  (list (normal (append before '(0))) (normal (append before '(1)))))
(test-equal "the length of a vector of two" #t
  (equal-terms? '((@ vec.rec 1) Nat (fun ((n Nat) (v (vec Nat n))) Nat) 0
                  (fun ((n Nat) (x Nat) (xs (vec Nat n)) (r Nat)) (Nat.succ r))
                  2 (vec.cons Nat 1 7 (vec.cons Nat 0 8 (vec.nil Nat))))
                2))
(test-equal "what stands behind the last argument is kept" '(f Nat.zero Nat.zero)
  (normal '((@ Nat.rec 1) (fun ((n Nat)) (-> Nat Nat Nat)) f (fun ((n Nat) (r (-> Nat Nat Nat))) r) 1 0 0)))
(test-equal "the major premise is computed first" 'Nat.zero
  (normal (append before '((let ((x Nat 1)) x)))))

;; Without its last argument a recursor cannot begin.  It equals the function that supplies one.
(test-equal "a recursor waits for its number" (term->core (core->term before)) (normal before))
(test-equal "a recursor without its number is a function" #t
  (equal-terms? before `(fun ((n Nat)) ,(append before '(n)))))
(test-equal "nor does it begin on a variable" #f (equal-terms? (list plus 0 '(f 1 1)) '(f 1 1)))

;; K: all proofs of a = a are equal, so a cast along any of them does nothing.
(define (cast from to proof)
  `((@ Eq.rec 1 1) Nat ,from (fun ((n Nat) (h ((@ Eq 1) Nat ,from n))) Nat) 5 ,to ,proof))
(for-each (lambda (d) (run-core env d))
          '((axiom same-0 () ((@ Eq 1) Nat 0 0)) (axiom same-f () ((@ Eq 1) Nat 0 (f 0 0)))))
(test-equal "a cast along 0 = 0 computes, whatever the proof" #t (equal-terms? (cast 0 0 'same-0) 5))
(test-equal "a cast along 0 = f 0 0 does not" #f (equal-terms? (cast 0 '(f 0 0) 'same-f) 5))

;; Not with two constructors, though neither has a field: it might be the other one.
(run-core env '(axiom unsure () either))
(test-equal "a proof of either, with a case for each" '(#f "stays")
  (let ((x '(either.rec (fun ((e either)) True) True.intro True.intro unsure)))
    (list (recursor-k? (info 'either.rec)) (if (equal? (normal x) x) "stays" (normal x)))))

;; A proof is not computed to find out whether it is a pair: this one would never end.  And it
;; need not be, since every proof of (And p q) is the pair of its halves.
(define (first-of proof)
  `((@ And.rec 1) True True (fun ((h (And True True))) Nat) (fun ((a True) (b True)) 3) ,proof))
(test-equal "a pair of proofs is taken apart" #t
  (equal-terms? (first-of '(And.intro True True True.intro True.intro)) 3))
(test-equal "a proof is taken apart without computing it" #t
  (equal-terms? (first-of '(omega (And True True) both)) 3))
(test-equal "two proofs of one statement, one without end" #t (equal-terms? 'True.intro '(omega True True.intro)))

;; ---------------------------------------------------------------------------
;; All of a type is declared, or nothing
;; ---------------------------------------------------------------------------

(define (refused message . d)
  (for-each
   (lambda (d)
     (let ((before (length (environment-declarations env))) (p (open-output-string)))
       (write d p)
       (test-equal (get-output-string p) (list message before)
         (list (outcome (begin (run-core env d) 'accepted)) (length (environment-declarations env))))))
   d))
(refused "(kernel) constructor does not make its own type"
         '(inductive T () 0 Type (T.good T) (T.also (-> T T)) (T.wrong Nat)))
(test-equal "nothing is left of a type that was refused" '(#f #f #f #f)
  (map (lambda (name) (environment-ref env name)) '(T T.good T.also T.rec)))
(refused "(kernel) already declared"
         '(inductive Nat () 0 Type) '(inductive T () 0 Type (Nat.zero T)) '(inductive T () 0 Type (T T))
         '(inductive T () 0 Type (T.mk T) (T.mk (-> T T))) '(inductive T () 0 Type (T.rec T)))
(refused "(kernel) not a number of parameters"
         '(inductive T () -1 Type) '(inductive T () 1/2 Type) '(inductive T () x Type) '(inductive T () () Type))
;; Looked for in the text, wherever it stands and whatever it computes to.
(run-core env '(def Ignore () (-> Type Type) (fun ((A Type)) Nat)))
(run-core env '(axiom about () (-> (-> Type Type) Type)))
(refused "(kernel) the type occurs at parameters other than its own"
         '(inductive T () 1 (-> Type Type) (T.mk (forall ((A Type)) (-> (let ((n (Ignore (T Nat)) 0)) Nat) (T A)))))
         '(inductive T () 1 (-> Type Type) (T.mk (forall ((A Type)) (-> (about T) (T A))))))
(refused "(kernel) constructor does not take the type's parameters" '(inductive T () 1 (-> Type Type) (T.mk Prop)))
(refused "(kernel) fewer arguments than parameters" '(inductive T () 1 Type))
(refused "(kernel) not a type" '(inductive T () 0 (-> Nat Nat)))
(refused "malformed"
         '(inductive) '(inductive T) '(inductive T () 0) '(inductive T () 0 Type (T.mk T T))
         '(inductive T () 0 Type (T.mk)) '(inductive T () 0 Type T.mk) '(inductive T () 0 Type ())
         '(inductive T () 0 Type (T.mk T) . T))
(refused "(kernel) a name must be a symbol"
         '(inductive 5 () 0 Type) '(inductive T () 0 Type (5 T)))

(test-end)
