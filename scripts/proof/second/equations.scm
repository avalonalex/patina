;;; equations.scm GOOD SEED COUNT STEPS
;;; Puts COUNT equations made at random to both kernels of (patina proof), and stops at the
;;; first one that they answer differently.  compare_kernels.py runs it: there the two are the
;;; libraries (first proof kernel) and (second proof kernel).  GOOD is a file with the good
;;; corpus of the suite's check.scm, and STEPS is the step limit.
;;;
;;; An equation is a pair of terms of one type, with free variables in them.  There are three
;;; kinds, which take turns:
;;;
;;;   same   one term twice, but here and there one side says it in other words.  So the two
;;;          are equal, and a kernel that says no is wrong even if both say it
;;;   near   the same, but in a few places one side has something else
;;;   free   two terms that have nothing in common but their type
;;;
;;; What the kernels must agree on: are the two equal, asked both ways round; what are their
;;; types; and what do they compute to.
;;;
;;; It prints ((how many, how many of them equal, how many answers were left out because a kernel
;;; gave up) (declaration ...) (answer theorem) ...).  The theorems say of every tenth equation that
;;; it holds, after GOOD and the declarations, and compare_kernels.py asks a third checker.

(import (scheme base) (scheme cxr) (scheme read) (scheme file) (scheme write)
        (scheme process-context)
        (prefix (first proof kernel) k1:) (prefix (first proof core) k1:)
        (prefix (second proof kernel) k2:) (prefix (second proof core) k2:))

(define arguments (cdr (command-line)))
(define seed (string->number (cadr arguments)))
(define count (string->number (caddr arguments)))
(define steps (string->number (cadddr arguments)))
(define (read-all port)
  (let ((x (read port))) (if (eof-object? x) '() (cons x (read-all port)))))

;;;; Chance

(define (random n)
  (set! seed (modulo (+ (* seed 1103515245) 12345) 2147483648))
  (modulo (quotient seed 65536) n))
(define (percent? n) (< (random 100) n))
(define (pick l) (list-ref l (random (length l))))
(define-syntax one-of                   ; only the one that is picked is evaluated
  (syntax-rules () ((_ e ...) ((pick (list (lambda () e) ...))))))

;;;; Where the terms live

(define more
  '((def bnot () (-> bool bool)
      (fun ((b bool)) ((@ bool.rec 1) (fun ((x bool)) bool) tt ff b)))
    (def even? () (-> Nat bool)
      (fun ((n Nat)) ((@ Nat.rec 1) (fun ((x Nat)) bool) tt (fun ((k Nat) (ih bool)) (bnot ih)) n)))
    (def twice () (-> (-> Nat Nat) Nat Nat) (fun ((f (-> Nat Nat)) (n Nat)) (f (f n))))
    (def fst () (-> Nat Nat Nat) (fun ((x Nat) (y Nat)) x))
    (def snd () (-> Nat Nat Nat) (fun ((x Nat) (y Nat)) y))
    (theorem both.swap () (forall ((p Prop) (q Prop)) (-> p q (And q p)))
      (fun ((p Prop) (q Prop) (a p) (b q)) (And.intro q p b a)))
    ;; records: with a parameter, with a proof in it, with a field whose type speaks of another,
    ;; and one that has proofs, and things of which there is only one, in it
    (inductive duo () 2 (-> Type Type Type) (duo.mk (forall ((A Type) (B Type)) (-> A B (duo A B)))))
    (inductive sub () 1 (-> (-> Nat Prop) Type) (sub.mk (forall ((P (-> Nat Prop)) (i Nat)) (-> (P i) (sub P)))))
    (inductive dep () 1 (-> (-> Nat Type) Type) (dep.mk (forall ((Q (-> Nat Type)) (i Nat)) (-> (Q i) (dep Q)))))
    (axiom at-level (u) Nat) (axiom type-at-level (u) Type) (axiom prop-at-level (u v) Prop)
    (inductive tag (u) 0 Type (tag.mk (-> Nat (@ tag u))))
    ;; numbers up to a relation that never holds
    (def never () (-> Nat Nat Prop) (fun ((i Nat) (j Nat)) False))
    (def Z () Type ((@ Quot 1) Nat never))
    (def Z.mk () (-> Nat Z) ((@ Quot.mk 1) Nat never))
    (def Z.lift () (-> (-> Nat Nat) Z Nat)
      (fun ((f (-> Nat Nat)))
        ((@ Quot.lift 1 1) Nat never Nat f
          (fun ((i Nat) (j Nat) (t False)) ((@ False.elim 0) ((@ Eq 1) Nat (f i) (f j)) t)))))))

(define n=n '((@ Eq 1) Nat n n))
(define z=z '((@ Eq 1) Nat 0 0))
(define context
  `((p Prop) (q Prop) (h1 p) (h2 p) (k1 q) (k2 q) (hpq (And p q))
    (n Nat) (m Nat) (f (-> Nat Nat)) (g (-> Nat Nat Nat)) (F (-> (-> Nat Nat) Nat))
    (c bool) (A Type) (x A) (y A) (r (-> A A)) (s (-> Nat A)) (zz Z) (H (-> Z Nat))
    ;; from proofs to data
    (w (-> p Nat)) (W (-> (And p q) Nat))
    (P (-> Nat Prop)) (pn (P n)) (z (forall ((i Nat)) (-> (P i) Nat)))
    (Q (-> Nat Type)) (qn (Q n)) (R (forall ((i Nat)) (-> (Q i) A)))
    ;; records, and functions of them
    (uu unit) (uf (-> Nat unit)) (vv proved) (pt point) (pf (-> Nat point)) (dd (duo Nat unit)) (sb (sub P)) (dp (dep Q))
    (U0 (-> unit Nat)) (U1 (-> (-> Nat unit) Nat)) (U2 (-> proved Nat)) (U3 (-> point Nat)) (U4 (-> (duo Nat unit) Nat))
    (U5 (-> (sub P) Nat)) (U6 (-> (dep Q) Nat)) (U7 (-> (duo unit proved) Nat))
    ;; equations, for casts, and functions that take one
    (e ((@ Eq 1) Nat n m)) (e2 ,n=n) (he ((@ HEq 1) Nat n Nat n))
    (G (-> (-> ,n=n Nat) Nat)) (G0 (-> (-> ,z=z Nat) Nat))))

(define names 0)
(define (new-name base)
  (set! names (+ names 1))
  (string->symbol (string-append (symbol->string base) (number->string names))))
(define-syntax with-names
  (syntax-rules () ((_ (v ...) body ...) (let* ((v (new-name 'v)) ...) body ...))))

;; a, whose type may speak of n, moved along a proof that n = to.
(define (cast level type a to proof)
  (with-names (v t)
    `((@ Eq.rec ,level 1) Nat n (fun ((,v Nat) (,t ((@ Eq 1) Nat n ,v))) ,type) ,a ,to ,proof)))
(define (without-last l) (if (null? (cdr l)) '() (cons (car l) (without-last (cdr l)))))
(define (always domain body) (with-names (v) `(fun ((,v ,domain)) ,body)))

;;;; Equations

;; An equation is a pair of terms.  (build ((a eq) ...) form) makes a new one of others: form
;; once with every left side, and once with every right side.
(define-syntax build
  (syntax-rules ()
    ((_ ((a equation) ...) form)
     (let* ((a equation) ...)
       (cons (let ((a (car a)) ...) form) (let ((a (cdr a)) ...) form))))))
(define (twice x) (cons x x))
(define (any-of . xs) (if (eq? kind 'free) (cons (pick xs) (pick xs)) (twice (pick xs))))
(define (proofs . xs) (cons (pick xs) (pick xs)))       ; two proofs of one thing are equal

(define kind 'same)
(define (equation type depth scope)
  (let* ((new (fresh-equation type depth scope))
         (new (if (and (not (eq? kind 'free)) (percent? 22))
                  (let ((t (in-other-words type (cdr new) scope)))
                    (if (percent? 50) (cons (car new) t) (cons t (car new))))
                  new)))
    (if (percent? (case kind ((same) 0) ((near) 8) (else 12)))
        (cons (car new) (cdr (fresh-equation type (if (eq? kind 'near) (min depth 1) depth) scope)))
        new)))

(define (proof-of? type) (or (memq type '(p q)) (member type `((And p q) (P n) ,n=n))))
;; Two casts to a type that is Nat at 0, given in two ways, and a type that is not Nat elsewhere.
(define (from-zero motive a)
  (with-names (v t)
    `((@ Eq.rec 1 1) Nat 0 (fun ((,v Nat) (,t ((@ Eq 1) Nat 0 ,v))) ,(motive v)) ,a 0)))
(define (nat-at-0 v)
  (with-names (i ih) `((@ Nat.rec 2) ,(always 'Nat 'Type) Nat (fun ((,i Nat) (,ih Type)) bool) ,v)))

;; Another term that is equal to t.
(define (in-other-words type t scope)
  (define level (cond ((proof-of? type) 0) ((eq? type 'Type) 2) (else 1)))
  (with-names (v u)
    (one-of
     `((fun ((,v ,type)) ,v) ,t)
     `(let ((,v ,type ,t)) ,v)
     `((@ id ,level) ,type ,t)
     `((fun ((,v (-> Nat Nat))) ,t) f)
     (cast level type t 'n 'e2)
     (cast level type t 'n '((@ Eq.symm 1) Nat n n e2))
     `((@ HEq.rec ,level 1) Nat n
       (fun ((,u Type) (,v ,u) (,(new-name 'e) ((@ HEq 1) Nat n ,u ,v))) ,type) ,t Nat n he)
     `((@ And.rec ,level) True True ,(always '(And True True) type)
       (fun ((,v True) (,u True)) ,t) (And.intro True True True.intro True.intro))
     `((@ Nat.rec ,level) ,(always 'Nat type) ,t (fun ((,v Nat) (,u ,type)) ,u) ,(pick '(0 1 2)))
     `((@ bool.rec ,level) ,(always 'bool type) ,t ,t ,(pick '(ff tt)))
     (cond ((eq? type 'Nat)
            (one-of `(proj point 0 (point.at ,t n)) `(proj point 1 (point.at m ,t)) `(proj duo 1 (duo.mk unit Nat uu ,t))
                    `(proj sub 0 (sub.mk (fun ((,v Nat)) True) ,t True.intro)) `(proj dep 0 (dep.mk (fun ((,v Nat)) Nat) ,t m))
                    `(proj dep 1 (dep.mk (fun ((,v Nat)) Nat) m ,t))
                    `((@ point.rec 1) ,(always 'point 'Nat) (fun ((,v Nat) (,u Nat)) ,t) pt)
                    `(fst ,t ,(car (equation 'Nat 0 scope))) `(Nat.add ,t 0)
                    `(Z.lift (fun ((,v Nat)) ,v) (Z.mk ,t))))
           ((equal? type '(-> Nat Nat)) `(fun ((,v Nat)) (,t ,v)))
           ;; a record is the record of its fields
           ((eq? type 'point)
            (one-of `(point.at (proj point 0 ,t) (proj point 1 ,t)) `(let ((,v point ,t)) (point.at (proj point 0 ,v) (up ,v)))
                    `(point.at (across ,t) (up ,t))
                    `((@ point.rec 1) ,(always 'point 'point) point.at ,t)))
           ((equal? type '(duo Nat unit)) `(duo.mk Nat unit (proj duo 0 ,t) ,(pick `(uu unit.mk (proj duo 1 ,t)))))
           ((equal? type '(sub P)) `(sub.mk P (proj sub 0 ,t) (proj sub 1 ,t)))
           ((equal? type '(dep Q)) `(dep.mk Q (proj dep 0 ,t) (proj dep 1 ,t)))
           (else t)))))

(define (fresh-equation type depth scope)
  (define d (- depth 1))
  (define (sub type) (equation type d scope))
  (define (under vars type) (equation type d (append vars scope)))
  (define variables
    (let loop ((s scope))
      (cond ((null? s) '())
            ((equal? (cadar s) type) (cons (caar s) (loop (cdr s))))
            (else (loop (cdr s))))))
  (define leaf? (<= depth 0))

  (define (number)
    (with-names (v u)
      (one-of
       (build ((a (sub 'Nat))) `(Nat.succ ,a))
       (build ((a (sub 'Nat)) (b (sub 'Nat))) `(Nat.add ,a ,b))
       (build ((a (sub 'Nat)) (b (sub 'Nat))) `(Nat.mul ,a ,b))
       (build ((a (sub 'Nat))) `(pred ,a))
       (build ((a (sub 'Nat))) `(f ,a))
       (build ((a (sub 'Nat)) (b (sub 'Nat))) `(g ,a ,b))
       (build ((a (sub '(-> Nat Nat)))) `(F ,a))
       (build ((a (sub '(-> Nat Nat))) (b (sub 'Nat))) `(twice ,a ,b))
       (build ((a (sub 'Nat)) (b (sub 'Nat))) `(fst ,a ,b))
       (build ((a (sub 'Nat)) (b (sub 'Nat))) `(snd ,a ,b))
       ;; functions of proofs
       (build ((h (sub 'p))) `(w ,h))
       (build ((h (sub '(And p q)))) `(W ,h))
       (build ((h (sub '(P n)))) `(z n ,h))
       (build ((h (sub `(-> ,n=n Nat)))) `(G ,h))
       (build ((h (sub `(-> ,z=z Nat)))) `(G0 ,h))
       ;; recursors: what they take apart may be a constructor or not
       (build ((a (sub 'Nat)) (b (under `((,v Nat) (,u Nat)) 'Nat)) (k (sub 'Nat)))
              `((@ Nat.rec 1) ,(always 'Nat 'Nat) ,a (fun ((,v Nat) (,u Nat)) ,b) ,k))
       (build ((a (sub 'Nat)) (b (sub '(-> Nat Nat Nat))) (k (sub 'Nat)))
              `((@ Nat.rec 1) ,(always 'Nat 'Nat) ,a ,b ,k))
       (build ((a (sub 'Nat)) (b (sub 'Nat)) (k (sub 'bool)))
              `((@ bool.rec 1) ,(always 'bool 'Nat) ,a ,b ,k))
       (build ((a (sub 'Nat)) (h (sub '(And p q))))
              `((@ And.rec 1) p q ,(always '(And p q) 'Nat) (fun ((,v p) (,u q)) ,a) ,h))
       (build ((a (sub 'Nat))) (cast 1 'Nat a 'm 'e))
       ;; records, and what has only one value
       (build ((a (sub 'point))) `(proj point 0 ,a))
       (build ((a (sub 'point))) `(proj point 1 ,a))
       (build ((a (sub 'point)) (b (under `((,v Nat) (,u Nat)) 'Nat)))
              `((@ point.rec 1) ,(always 'point 'Nat) (fun ((,v Nat) (,u Nat)) ,b) ,a))
       (build ((a (sub '(duo Nat unit)))) `(proj duo 0 ,a))
       (build ((a (sub '(sub P)))) `(proj sub 0 ,a))
       (build ((a (sub '(dep Q)))) `(proj dep 0 ,a))
       (build ((a (sub 'unit))) `(U0 ,a))
       (build ((a (sub '(-> Nat unit)))) `(U1 ,a))
       (build ((a (sub 'proved))) `(U2 ,a))
       (build ((a (sub 'point))) `(U3 ,a))
       (build ((a (sub '(duo Nat unit)))) `(U4 ,a))
       (build ((a (sub '(sub P)))) `(U5 ,a))
       (build ((a (sub '(dep Q)))) `(U6 ,a))
       (build ((a (sub '(duo unit proved)))) `(U7 ,a))
       ;; quotients
       (build ((a (sub '(-> Nat Nat))) (b (sub 'Z))) `(Z.lift ,a ,b))
       (build ((a (sub 'Z))) `(H ,a))
       ;; binders that are used at once
       (let ((type (pick '(Nat bool (-> Nat Nat) p A))))
         (build ((b (under `((,v ,type)) 'Nat)) (a (sub type)))
                (if (percent? 50) `((fun ((,v ,type)) ,b) ,a) `(let ((,v ,type ,a)) ,b))))
       (build ((a (sub 'Nat))) `(let ((,v Nat ,a)) (Nat.add ,v ,v)))
       (let ((a (sub 'Nat)))
         (cons `(g ,(car a) ,(car a)) `(let ((,v Nat ,(cdr a))) (g ,v ,v))))
       (any-of '(@ at-level 0) '(@ at-level 1) '(@ at-level (max 0 1)) '(@ at-level (imax 1 0))
               '(@ at-level (imax 0 1))))))

  (define (proposition)
    (with-names (v)
      (one-of
       (build ((a (sub 'Nat))) `(P ,a))
       (build ((a (sub 'Nat))) `(is-zero ,a))
       (let ((type (pick '(Nat bool (-> Nat Nat)))))
         (build ((a (sub type)) (b (sub type))) `((@ Eq 1) ,type ,a ,b)))
       (build ((a (sub 'Type)) (b (sub 'Type))) `((@ Eq 2) Type ,a ,b))
       (build ((a (sub 'Prop)) (b (sub 'Prop))) `(And ,a ,b))
       (build ((a (sub 'Prop)) (b (sub 'Prop))) `(AND ,a ,b))
       (build ((a (sub 'Prop)) (b (sub 'Prop))) `(-> ,a ,b))
       (let ((a (sub 'Prop))) (cons `(Not ,(car a)) `(-> ,(cdr a) False)))
       (build ((a (sub 'Type)) (b (sub 'Prop))) `(forall ((,v ,a)) ,b))
       (build ((a (under `((,v Nat)) 'Prop))) `(forall ((,v Nat)) ,a))
       (build ((a (under `((,v Nat)) 'Prop))) `((@ Exists 1) Nat (fun ((,v Nat)) ,a))))))

  (define (type-of-data)
    (with-names (v u)
      (one-of
       (build ((a (sub 'Nat))) `(Q ,a))
       (build ((a (sub 'Type)) (b (sub 'Type))) `(-> ,a ,b))
       (build ((a (sub 'Prop)) (b (sub 'Type))) `(-> ,a ,b))
       (build ((a (under `((,v Nat)) 'Type))) `(forall ((,v Nat)) ,a))
       (build ((a (sub 'Type))) `((@ List 0) ,a))
       (build ((a (sub 'Type)) (b (sub 'Nat))) `((@ vec 0) ,a ,b))
       (build ((a (sub 'Type))) `((@ id 2) Type ,a))
       (build ((a (sub 'Type)) (b (under `((,v Nat) (,u Type)) 'Type)) (k (sub 'Nat)))
              `((@ Nat.rec 2) ,(always 'Nat 'Type) ,a (fun ((,v Nat) (,u Type)) ,b) ,k))
       (any-of '(@ type-at-level 0) '(@ type-at-level 1) '(@ type-at-level (max 1 0))))))

  (define (function from to)
    (define (abstraction)
      (with-names (v) (build ((b (under `((,v ,from)) to))) `(fun ((,v ,from)) ,b))))
    (if (equal? type '(-> Nat Nat))
        (one-of (abstraction) (abstraction)
                (build ((a (sub 'Nat))) `(Nat.add ,a))
                (build ((a (sub 'Nat))) `(g ,a))
                (build ((a (sub 'Nat))) `(fst ,a))
                (build ((a (sub 'Nat)) (b (sub '(-> Nat Nat Nat))))
                       `((@ Nat.rec 1) ,(always 'Nat 'Nat) ,a ,b))
                (any-of 'Nat.succ 'f 'pred '(Nat.add 1)))
        (abstraction)))

  ;; A cast that still waits for its proof
  (define (waiting-at-n)
    (define waits? (percent? 70))
    (define (waiting a) (without-last (cast 1 'Nat a 'n 'e2)))
    (build ((a (sub 'Nat))) (if waits? (waiting a) (always n=n a))))
  (define (waiting-at-0)
    (define (nat v) 'Nat)
    (let ((a (sub 'Nat)))
      (with-names (v)
        (one-of (build ((a a)) (always z=z a))
                (build ((a a)) (from-zero nat a))
                (cons (from-zero nat (car a)) `(fun ((,v ,z=z)) (,(from-zero nat (cdr a)) ,v)))
                (cons (from-zero nat (car a)) (from-zero nat-at-0 (cdr a)))))))

  (cond
   ((and (pair? variables) (not (proof-of? type)) (or leaf? (percent? 30))) (apply any-of variables))
   ((eq? type 'Nat)
    (cond ((not leaf?) (number))        ; a number can be written in one piece and in others
          ((percent? 70) (any-of 'Nat.zero 'n 'm 1 '(lit 2) '(@ at-level 0) '(@ at-level 1)))
          ((percent? 50) (proofs 2 '(lit 2) '(Nat.succ (lit 1)) '(Nat.succ 1)))
          (else (proofs 'Nat.zero '(lit 0)))))
   ((eq? type 'point)
    (if leaf?
        (twice 'pt)
        (one-of (build ((a (sub 'Nat)) (b (sub 'Nat))) `(point.at ,a ,b))
                (build ((a (sub 'Nat))) `(pf ,a)))))
   ((equal? type '(duo Nat unit))
    (if leaf? (twice 'dd) (build ((a (sub 'Nat)) (b (sub 'unit))) `(duo.mk Nat unit ,a ,b))))
   ((equal? type '(sub P))
    (if leaf?
        (twice 'sb)
        (build ((a (one-of (proofs '(sub.mk P n pn) '(sub.mk P n ((fun ((u (P n))) u) pn))) (sub '(sub P))))) a)))
   ((equal? type '(dep Q)) (twice (pick '(dp (dep.mk Q n qn)))))
   ((eq? type 'unit) (proofs 'uu 'unit.mk '(uf n) '(uf m) '(proj duo 1 dd) '(proj duo 0 (duo.mk unit Nat uu n))))
   ((equal? type '(-> Nat unit)) (proofs 'uf '(fun ((i Nat)) unit.mk) '(fun ((i Nat)) uu) '(fun ((i Nat)) (uf (Nat.succ i)))))
   ((eq? type 'proved) (proofs 'vv '(proved.mk True.intro uu uf) '(proved.mk (proj proved 0 vv) unit.mk uf)))
   ((equal? type '(duo unit proved))
    (proofs '(duo.mk unit proved uu vv) '(duo.mk unit proved (uf n) (proved.mk True.intro uu uf))
            '((fun ((x (duo unit proved))) (duo.mk unit proved (proj duo 0 x) vv)) (duo.mk unit proved unit.mk vv))))
   ((eq? type 'bool)
    (if leaf?
        (any-of 'tt 'ff 'c)
        (one-of (build ((a (sub 'bool))) `(bnot ,a))
                (build ((a (sub 'Nat))) `(even? ,a))
                (build ((a (sub 'Nat))) `(z2-parity ((@ Quot.mk 1) Nat same-parity ,a)))
                (any-of 'tt 'ff))))
   ((eq? type 'Z)
    (if leaf?
        (twice 'zz)
        (build ((a (sub 'Nat))) `(,(if (percent? 50) 'Z.mk '((@ Quot.mk 1) Nat never)) ,a))))
   ((eq? type 'A)
    (if leaf?
        (any-of 'x 'y)
        (one-of (build ((a (sub 'A))) `(r ,a))
                (build ((a (sub 'Nat))) `(s ,a))
                (twice '(R n qn))
                (build ((a (sub 'A))) (cast 1 'A a 'm 'e)))))
   ((eq? type 'ord)
    (if leaf?
        (twice 'ozero)
        (with-names (v)
          (one-of (build ((a (sub 'ord))) `(osucc ,a))
                  (build ((a (under `((,v Nat)) 'ord))) `(olim (fun ((,v Nat)) ,a)))
                  (build ((a (sub 'ord)) (b (sub 'ord))) `(oadd ,a ,b))))))
   ((eq? type 'Prop)
    (if leaf?
        (any-of 'p 'q 'True 'False '(@ prop-at-level 0 1) '(@ prop-at-level 1 0) '(@ prop-at-level 1 1))
        (proposition)))
   ((eq? type 'Type)
    (if leaf?
        (any-of 'Nat 'bool 'A 'ord '(@ type-at-level 0) '(@ type-at-level 1) '(@ tag 0) '(@ tag 1))
        (type-of-data)))
   ((eq? type 'p)
    (proofs 'h1 'h2 '(proj And 0 hpq) '(proj And 1 (both.swap p q h2 k2)) '(And.left p q hpq) '(And.left p q (both.swap q p k1 h1))
            '(And.right q p (both.swap p q h2 k2))))
   ((eq? type 'q) (proofs 'k1 'k2 '(And.right p q (both.swap q p k2 h1))))
   ((equal? type '(And p q))
    (proofs 'hpq '(And.intro p q (proj And 0 hpq) k1) '(both.swap q p k1 h1) '(And.intro p q h2 k2) '(And.intro p q h1 k2)
            '(And.intro p q (And.left p q hpq) k1) '(and-swap q p (both.swap p q h1 k1))))
   ((equal? type '(P n)) (proofs 'pn '(proj sub 1 (sub.mk P n pn)) '((fun ((u (P n))) u) pn)))
   ((equal? type n=n) (proofs 'e2 '((@ Eq.refl 1) Nat n) '((@ Eq.symm 1) Nat n n e2)))
   ((equal? type `(-> ,n=n Nat)) (waiting-at-n))
   ((equal? type `(-> ,z=z Nat)) (waiting-at-0))
   (else                                ; (-> from to) or (-> from more ... to)
    (function (cadr type) (if (null? (cdddr type)) (caddr type) (cons '-> (cddr type)))))))

(define types
  `(Nat Nat Nat Nat bool (-> Nat Nat) (-> Nat Nat Nat) A Z ord (-> Nat ord) Prop Prop Type Type
    (-> p Nat) (And p q) (-> ,n=n Nat) (-> ,z=z Nat)
    point point (duo Nat unit) (sub P) (dep Q) unit (-> Nat unit) proved (duo unit proved)))

;;;; What a kernel says to an equation

(define gave-up "(kernel) gave up; steps allowed:")
(define (answer thunk)
  (guard (e ((error-object? e)
             (let ((m (error-object-message e))) (if (string=? m gave-up) 'gave-up (list 'error m)))))
    (thunk)))

(define declarations (append (call-with-input-file (car arguments) read-all) more))
(define (asker make-environment set-step-limit! run-core core->term term->core lam? binder-name
               binder-type binder-body instantiate fresh-fvar infer whnf whnf-core def-eq?)
  (define env (make-environment))
  (define variables                     ; those of the context, outermost first
    (begin
      (set-step-limit! steps)
      (for-each (lambda (d) (run-core env d)) declarations)
      (let loop ((t (core->term `(fun ,context Prop))))
        (if (lam? t)
            (let ((x (fresh-fvar (binder-name t) (binder-type t))))
              (cons x (loop (instantiate (binder-body t) x))))
            '()))))
  (define (term x)
    (let loop ((t (core->term `(fun ,context ,x))) (vars variables))
      (if (null? vars) t (loop (instantiate (binder-body t) (car vars)) (cdr vars)))))
  (lambda (a b)
    (let ((a (term a)) (b (term b)))
      (define (text question t) (answer (lambda () (term->core (question env t)))))
      `((equal ,(answer (lambda () (def-eq? env a b))))
        (equal-the-other-way-round ,(answer (lambda () (def-eq? env b a))))
        (type-of-the-first ,(text infer a)) (type-of-the-second ,(text infer b))
        (whnf-of-the-first ,(text whnf a)) (whnf-core-of-the-second ,(text whnf-core b))))))

(define ask-first
  (asker k1:make-environment k1:set-step-limit! k1:run-core k1:core->term k1:term->core k1:lam?
         k1:binder-name k1:binder-type k1:binder-body k1:instantiate k1:fresh-fvar
         k1:infer k1:whnf k1:whnf-core k1:def-eq?))
(define ask-second
  (asker k2:make-environment k2:set-step-limit! k2:run-core k2:core->term k2:term->core k2:lam?
         k2:binder-name k2:binder-type k2:binder-body k2:instantiate k2:fresh-fvar
         k2:infer k2:whnf k2:whnf-core k2:def-eq?))

;;;; All of them

;; The same answer?  Universe levels may be written differently: (Sort (max 1 1)) is Type.
(define (same-answer? x y)
  (define (sort? x) (or (memq x '(Prop Type)) (and (pair? x) (memq (car x) '(Sort Type)))))
  (define (same-levels? xs ys)
    (if (or (null? xs) (null? ys))
        (eq? xs ys)
        (and (k1:level=? (k1:core->level (car xs)) (k1:core->level (car ys)))
             (same-levels? (cdr xs) (cdr ys)))))
  (cond ((and (sort? x) (sort? y))
         (k1:level=? (k1:sort-level (k1:core->term x)) (k1:sort-level (k1:core->term y))))
        ((not (and (pair? x) (pair? y))) (equal? x y))
        ((and (eq? (car x) '@) (eq? (car y) '@))
         (and (eq? (cadr x) (cadr y)) (same-levels? (cddr x) (cddr y))))
        (else
         (let loop ((x x) (y y))        ; by elements: (Type A) at the end of (-> Type A) is no sort
           (if (or (null? x) (null? y))
               (eq? x y)
               (and (same-answer? (car x) (car y)) (loop (cdr x) (cdr y))))))))

(define equal-ones 0)
(define samples '())
(define (theorem type a b)
  (let ((level (cond ((memq type '(Type Prop)) (if (eq? type 'Type) 2 1)) ((proof-of? type) 0) (else 1))))
    `(theorem ,(new-name 'sample) () (forall ,context ((@ Eq ,level) ,type ,a ,b))
       (fun ,context ((@ Eq.refl ,level) ,type ,a)))))
(define silent 0)                       ; a kernel gave up, so there is nothing to compare
(define (complain what a b first second)
  (for-each (lambda (x) (write x) (newline))
            (list what kind a b (cons 'first first) (cons 'second second)))
  (exit 1))
(define (compare type a b)
  (let ((first (ask-first a b)) (second (ask-second a b)))
    (for-each
     (lambda (x y)
       (cond ((or (eq? (cadr x) 'gave-up) (eq? (cadr y) 'gave-up)) (set! silent (+ silent 1)))
             ((not (same-answer? x y)) (complain 'DIFFERENT a b x y))
             ((and (pair? (cadr x)) (eq? (caadr x) 'error)) (complain 'NOT-A-TERM a b x y))
             ((and (eq? kind 'same) (eq? (cadr x) #f)) (complain 'NOT-EQUAL a b x y))))
     first second)
    (if (and (= 0 (random 10)) (boolean? (cadar first)))
        (set! samples (cons (list (cadar first) (theorem type a b)) samples)))
    (if (eq? (cadar first) #t) (set! equal-ones (+ equal-ones 1)))
    (if (not (or (memq 'gave-up (car first)) (memq 'gave-up (cadr first))
                 (eq? (cadar first) (cadadr first))))
        (complain 'NOT-SYMMETRIC a b (car first) (cadr first)))))

(do ((i 0 (+ i 1))) ((= i count))
  (set! kind (list-ref '(same near free) (modulo i 3)))
  (let* ((type (pick types)) (depth (+ 1 (random 4))) (one (equation type depth context)))
    (if (eq? kind 'free)
        (compare type (car one) (car (equation type depth context)))
        (compare type (car one) (cdr one)))))
(write `((,count ,equal-ones ,silent) ,more ,@samples))
(newline)
