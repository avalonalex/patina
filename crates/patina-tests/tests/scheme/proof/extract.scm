
;; Programs out of definitions: what `(patina proof extract)` makes of them, and that the
;; result answers what the kernel computes.
;;
;; The kernel does not check this translation.  A mistake in it makes a program wrong that
;; was proved right, so most of what is here compares the two: every function of the ladder
;; on random numbers and lists, and programs made at random.  With the numbers below set to
;; 84 and 1,000 it is 1,000 of each, and takes half a minute.

(import (scheme base) (scheme cxr) (scheme write) (patina proof) (patina proof kernel) (patina proof core)
        (patina proof extract) (srfi 64))

(test-begin "proof extract")

(define trials 8)                       ; for each of 12 functions
(define programs 30)
(define env (proof-environment))
(define (code name) (extract-definitions env name))
(define (last xs) (if (null? (cdr xs)) (car xs) (last (cdr xs))))
(define (own-code name) (last (code name)))                    ; without what it uses
(define (run name . args)
  (let ((p (extract-procedure env name))) (if (null? args) p (apply p args))))
(define-syntax outcome
  (syntax-rules ()
    ((_ form) (guard (e ((error-object? e) (cons (error-object-message e) (error-object-irritants e)))) form))))

;; ---------------------------------------------------------------------------
;; The code
;; ---------------------------------------------------------------------------

(def (Nat.pred (n : Nat)) Nat (match n (zero 0) ((succ k) k)))
(def (List.map (implicit A B : Type) (f : (-> A B)) (as : (List A))) (List B)
  (match as (nil List.nil) ((cons a as) (List.cons (f a) (List.map f as)))))
(def (List.reverse (implicit A : Type) (as : (List A))) (List A)
  (match as (nil List.nil) ((cons a as) (List.append (List.reverse as) (List.cons a List.nil)))))
(def (squares (xs : (List Nat))) (List Nat) (List.map (fun (n) (* n n)) xs))
(define add-code '(define (Nat.add n m) (let loop ((m m)) (if (= m 0) n (+ (loop (- m 1)) 1)))))
(test-equal "a case for each constructor" '((define (Nat.pred n) (if (= n 0) 0 (- n 1)))) (code 'Nat.pred))
(test-equal "a recursor is a loop" (list add-code) (code 'Nat.add))
(test-equal "types are gone, and what is needed comes first"
  '((define (List.append xs ys) (let loop ((xs xs)) (if (null? xs) ys (cons (car xs) (loop (cdr xs))))))
    (define (List.reverse as)
      (let loop ((as as)) (if (null? as) '() (List.append (loop (cdr as)) (cons (car as) '()))))))
  (code 'List.reverse))
(test-equal "a function given to a function" '(define (squares xs) (List.map (lambda (n) (Nat.mul n n)) xs))
  (own-code 'squares))
(test-equal "and they run" '((4 3 2 1) (9 16 25))
  (list (run 'List.reverse '(1 2 3 4)) (run 'squares '(3 4 5))))
(test-equal "far beyond what the kernel can count to" '(1000000) (run 'squares '(1000)))

;; Other types are lists with the constructor's name in front.
(inductive Tree Type (Tree.leaf Tree) (Tree.node (-> Tree Nat Tree Tree)))
(def (Tree.sum (t : Tree)) Nat (match t (leaf 0) ((node l n r) (+ (Tree.sum l) (+ n (Tree.sum r))))))
(def (Tree.mirror (t : Tree)) Tree
  (match t (leaf Tree.leaf) ((node l n r) (Tree.node (Tree.mirror r) n (Tree.mirror l)))))
(test-equal "a tree" '(6 (Tree.node (Tree.node (Tree.leaf) 3 (Tree.leaf)) 2 (Tree.node (Tree.leaf) 1 (Tree.leaf))))
  (let ((t '(Tree.node (Tree.node (Tree.leaf) 1 (Tree.leaf)) 2 (Tree.node (Tree.leaf) 3 (Tree.leaf)))))
    (list (run 'Tree.sum t) (run 'Tree.mirror t))))

;; ---------------------------------------------------------------------------
;; Where it is easy to go wrong.  The first version of this library had the first five.
;; ---------------------------------------------------------------------------

;; The loop must not take the name of a variable that is needed inside.
(def (square (n : Nat)) Nat (Nat.rec (fun (t) Nat) 0 (fun (k ih) (+ ih n)) n))
(test-equal "the matched variable inside of its loop" 49 (run 'square 7))
;; The order of the constructors is up to the user.
(inductive Bool Type (Bool.true Bool) (Bool.false Bool))
(def (oneIf (b : Bool)) Nat (match b (true 1) (false 0)))
(test-equal "true before false" '(1 0) (list (run 'oneIf #t) (run 'oneIf #f)))
;; A function that only waits for a type is a function all the same.
(def (nils (f : (forall ((A : Type)) (List A)))) (List Nat) (List.cons 1 (f Nat)))
(def one-by-one (List Nat) (nils (@ List.nil)))
(test-equal "a constructor without its type" '(1) (run 'one-by-one))
;; This has an argument that is a proof of False, so its body must not run by itself.
(def (dead (h : False)) Nat (+ 3 (False.elim h)))
(def (careful (n : Nat) (h : (not (= n 0)))) Nat
  ((the (-> (not (= n 0)) Nat) (match n (zero (fun (h) (dead (h Eq.refl)))) ((succ k) (fun (h) k)))) h))
(test-equal "what can never be reached" 4 (run 'careful 5))
(test-equal "is a procedure of no arguments" '(define (dead) (Nat.add 3 (False.elim))) (own-code 'dead))
;; f k + f k may not call f twice, or f 40 would never end.
(def (two-to-the (n : Nat)) Nat (match n (zero 1) ((succ k) (+ (two-to-the k) (two-to-the k)))))
(def (always-one (n : Nat)) Nat (match n (zero 1) ((succ k) (Nat.pred (Nat.pred (+ (always-one k) (Nat.succ (always-one k))))))))
(test-equal "an answer that is used twice" '(1024 1) (list (run 'two-to-the 10) (run 'always-one 60)))

;; Data in which functions are, with an answer for each of their values.
(inductive W Type (W.leaf W) (W.sup (-> (-> Nat W) W)))
(def (size (w : W)) Nat (W.rec (fun (w) Nat) 0 (fun (f ih) (Nat.succ (+ (ih 1) (ih 0)))) w))
(test-equal "a tree with a function in each node" 2
  (run 'size (list 'W.sup (lambda (n) (if (= n 1) (list 'W.leaf) (list 'W.sup (lambda (m) (list 'W.leaf))))))))
;; Proofs in data are not there, and a function that comes out of a proof is.
(inductive (Less (n : Nat)) Type (Less.mk (forall ((k : Nat)) (-> (exists ((d : Nat)) (= (+ k d) n)) Nat (Less n)))))
(def (Less.sum (n : Nat) (x : (Less n))) Nat (match x ((mk k h j) (+ k j))))
(test-equal "a proof inside of data" '(7 ((define (Less.sum n x) (Nat.add (list-ref x 1) (list-ref x 2)))))
  (list (run 'Less.sum 9 '(Less.mk 3 4)) (cdr (code 'Less.sum))))
(def (add-one (p q : Prop) (h : (and p q)) (n : Nat)) Nat
  ((the (-> Nat Nat) (match h ((intro a b) (fun (k) (Nat.succ k))))) n))
(test-equal "a function out of a proof" 6 (run 'add-one 5))
;; A class is one of its members.
(def (of-class (n : Nat)) Nat
  (Quot.lift (fun ((x : Nat)) (Nat.succ x)) (fun (a b h) (congrArg Nat.succ h)) (Quot.mk (fun ((a b : Nat)) (= a b)) n)))
(test-equal "quotients" 6 (run 'of-class 5))

;; Numbers in one piece, fields, and a constant that never unfolds for the kernel.
(inductive (Prod (A B : Type)) Type (Prod.mk (-> A B (Prod A B))))
(def (second-of (implicit A B : Type) (p : (Prod A B))) B (proj Prod 1 p))
(def (swapped (p : (Prod Nat (List Nat)))) (Prod (List Nat) Nat) (Prod.mk (second-of p) (proj Prod 0 p)))
(test-equal "a field" '((7 8) 5) (cdr (run 'swapped '(Prod.mk 5 (7 8)))))
(for-each (lambda (d) (run-core env d))
          '((opaque many () (-> Nat Nat) (fun ((n Nat)) (Nat.add n (lit 1000000)))) (def more () Nat (many (lit 5)))))
(test-equal "a number and an opaque constant" 1000005 (run 'more))

;; Names that mean something in the code.
(def (first-of (car : (-> Nat Nat)) (list : (List Nat))) Nat
  (match list (nil 0) ((cons if cdr) (Nat.rec (fun (loop) Nat) (car if) (fun (- ih) (+ (car if) ih)) (List.rec (fun (t) Nat) 0 (fun (h t ih) (Nat.succ ih)) cdr)))))
(test-equal "variables called car, list, if, cdr and loop" 27 (run 'first-of (lambda (x) (+ x 1)) '(8 0 0)))
(def (cdr (xs : (List Nat))) (List Nat) (match xs (nil List.nil) ((cons h t) t)))
(test-equal "a definition called cdr" '("the code needs this name for itself" cdr) (outcome (code 'cdr)))

;; Another type under a name that has a representation is a list like any other.
(define (elsewhere . declarations)
  (let ((env (make-environment)))
    (for-each (lambda (d) (run-core env d)) declarations)
    (cdr (last (extract-definitions env 'f)))))
(test-equal "a Nat with a truth value inside" '((f n) (if (eq? (car n) 'Nat.zero) (list 'B.no) (list-ref n 1)))
  (elsewhere '(inductive B () 0 Type (B.no B)) '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> B Nat)))
             '(def f () (-> Nat B) (fun ((n Nat)) ((@ Nat.rec 1) (fun ((t Nat)) B) B.no (fun ((b B)) b) n)))))
(test-equal "a Bool with three values"
  '((f b) (if (eq? (car b) 'Bool.false) (list 'Bool.true) (if (eq? (car b) 'Bool.true) (list 'Bool.maybe) (list 'Bool.false))))
  (elsewhere '(inductive Bool () 0 Type (Bool.false Bool) (Bool.true Bool) (Bool.maybe Bool))
             '(def f () (-> Bool Bool)
                (fun ((b Bool)) ((@ Bool.rec 1) (fun ((t Bool)) Bool) Bool.true Bool.maybe Bool.false b)))))

;; ---------------------------------------------------------------------------
;; What there is no program for
;; ---------------------------------------------------------------------------

(inductive (Nonempty (A : (Sort u))) Prop (Nonempty.intro (-> A (Nonempty A))))
(axiom (Classical.choice (implicit A : (Sort u)) (h : (Nonempty A))) A)
(axiom (propext (implicit a b : Prop) (h : (iff a b))) (= a b))
(def chosen Nat (Classical.choice (Nonempty.intro 3)))
(def (uses-it (n : Nat)) Nat (+ n chosen))
(test-equal "an axiom about data" '("rests on an axiom, so there is nothing to run" Classical.choice)
  (outcome (code 'uses-it)))
(def (cast-it (n : Nat)) Nat
  (@ Eq.rec Prop True (fun (p e) Nat) n (or True True) (propext (And.intro (fun (x) (Or.inl x)) (fun (x) True.intro)))))
(test-equal "an axiom about statements does no harm" '(5 #t)
  (list (run 'cast-it 5) (and (memq 'propext (axioms-used env 'cast-it)) #t)))
(test-equal "a statement, a proof, a type and nothing"
  '("a type or a proof, so there is nothing to run" "not a definition, so there is nothing to run"
    "not a definition, so there is nothing to run" "not a definition, so there is nothing to run")
  (map (lambda (name) (car (outcome (code name)))) '(Not Eq.symm Nat nobody)))

;; ---------------------------------------------------------------------------
;; Against the kernel
;; ---------------------------------------------------------------------------

(define seed 1)
(define (random n)
  (set! seed (modulo (+ (* seed 1103515245) 12345) 2147483648))
  (modulo (quotient seed 65536) n))
(define (pick l) (list-ref l (random (length l))))
(define zero (core->term 'Nat.zero))
(define succ (core->term 'Nat.succ))
(define (number->term n) (if (= n 0) zero (mk-app succ (number->term (- n 1)))))
(define nil (core->term '((@ List.nil 0) Nat)))
(define cons-numbers (core->term '((@ List.cons 0) Nat)))
(define (value->term v)
  (cond ((null? v) nil)
        ((pair? v) (apply-term cons-numbers (list (number->term (car v)) (value->term (cdr v)))))
        (else (number->term v))))

(def (sumTo (n : Nat)) Nat (match n (zero 0) ((succ k) (+ (sumTo k) (Nat.succ k)))))
(def (List.length (implicit A : Type) (as : (List A))) Nat
  (match as (nil 0) ((cons a as) (Nat.succ (List.length as)))))
;; The same with names that mean something in the code.
(def (append2 (car cdr : (List Nat))) (List Nat)
  (match car (nil cdr) ((cons if list) (List.cons if (append2 list cdr)))))
(def (add2 (list if : Nat)) Nat (match if (zero list) ((succ cdr) (Nat.succ (add2 list cdr)))))
(define nat (core->term 'Nat))
(define successor (cons succ (lambda (n) (+ n 1))))
;; Each: the name, what comes before the arguments for the kernel and for the program, and the arguments.
(define functions
  (list (list 'Nat.add '() '() 'n 'n) (list 'Nat.mul '() '() 'n 'n) (list 'Nat.pred '() '() 'n)
        (list 'sumTo '() '() 'n) (list 'square '() '() 'n) (list 'add2 '() '() 'n 'n)
        (list 'append2 '() '() 'l 'l) (list 'squares '() '() 'l)
        (list 'List.length (list nat) '() 'l) (list 'List.reverse (list nat) '() 'l)
        (list 'List.append (list nat) '() 'l 'l)
        (list 'List.map (list nat nat succ) (list (cdr successor)) 'l)))
(define (random-argument kind)
  (if (eq? kind 'n) (random 7)
      (let loop ((i (random 5)) (l '())) (if (= i 0) l (loop (- i 1) (cons (random 6) l))))))
(define levels-of (lambda (name) (map (lambda (p) level-zero) (declaration-params (environment-ref env name)))))
(define (compare count)                 ; what goes wrong in so many trials for each function
  (let next ((fs functions) (wrong '()))
    (if (null? fs) wrong
        (let* ((f (car fs)) (name (car f)) (procedure (run name)) (constant (mk-const name (levels-of name))))
          (let loop ((i count) (wrong wrong))
            (if (= i 0) (next (cdr fs) wrong)
                (let* ((args (map random-argument (cdddr f)))
                       (answer (apply procedure (append (list-ref f 2) args)))
                       (term (apply-term constant (append (list-ref f 1) (map value->term args)))))
                  (loop (- i 1)
                        (if (def-eq? env term (value->term answer)) wrong (cons (list name args answer) wrong))))))))))
(test-equal "each function of the ladder on random numbers and lists" '() (compare trials))

;; Random programs of the types below: with matches in matches, functions in data, and
;; variables that hide each other or are called like something in the code.
(inductive (Box (A : Type)) Type (Box.mk (-> A (= 0 0) Nat (Box A))))
(def (twist (implicit A : Type) (f : (-> A A)) (h : (= 0 0)) (x : A)) A (f (f x)))
(define numbers '((@ List 0) Nat))
(define function '(-> Nat Nat))
(define types (list 'Nat 'Nat 'Bool numbers function 'Tree 'W '(Box Nat) '(Box (-> Nat Nat))))
(define names '(x n m xs loop ih car list if a _ x1 loop1))
(define refl '((@ Eq.refl 1) Nat 0))
(define (visible type context)          ; the variables of this type that are not hidden
  (let loop ((c context) (seen '(_)) (found '()))
    (cond ((null? c) found)
          ((memq (caar c) seen) (loop (cdr c) seen found))
          (else (loop (cdr c) (cons (caar c) seen) (if (equal? (cdar c) type) (cons (caar c) found) found))))))
(define (program type context depth)
  (define (sub t) (program t context (- depth 1)))
  (define (under x t type) (program type (cons (cons x t) context) (- depth 1)))
  (let ((vs (visible type context)) (r (random 10)) (x (pick names)) (t (pick types)))
    (cond ((and (pair? vs) (or (<= depth 0) (< r 3))) (pick vs))
          ((or (<= depth 0) (< r 6)) (construct type context (- depth 1)))
          ((= r 6) `(let ((,x ,t ,(sub t))) ,(under x t type)))
          ((= r 7) (if (= 0 (random 2)) `((fun ((,x ,t)) ,(under x t type)) ,(sub t))
                       `(twist ,type (fun ((,x ,type)) ,(under x type type)) ,refl ,(sub type))))
          (else (take-apart type context (- depth 1))))))
(define (construct type context d)
  (define (sub t) (program t context d))
  (define (small?) (or (<= d 0) (= 0 (random 2))))
  (define (function-to t) (let ((x (pick names))) `(fun ((,x Nat)) ,(program t (cons (cons x 'Nat) context) d))))
  (cond ((eq? type 'Nat)
         (case (random 5)
           ((0) 0) ((1) (random 3)) ((2) `(Nat.succ ,(sub 'Nat))) ((3) `(Nat.add ,(sub 'Nat) ,(sub 'Nat)))
           (else (if (> d 0) `(,(sub function) ,(sub 'Nat)) 1))))
        ((eq? type 'Bool) (pick '(Bool.true Bool.false)))
        ((equal? type numbers) (if (small?) '((@ List.nil 0) Nat) `((@ List.cons 0) Nat ,(sub 'Nat) ,(sub numbers))))
        ((equal? type function)
         (case (random 4) ((0) 'Nat.succ) ((1) (if (> d 0) `(Nat.add ,(sub 'Nat)) 'Nat.succ)) (else (function-to 'Nat))))
        ((eq? type 'Tree) (if (small?) 'Tree.leaf `(Tree.node ,(sub 'Tree) ,(sub 'Nat) ,(sub 'Tree))))
        ((eq? type 'W) (if (small?) 'W.leaf `(W.sup ,(function-to 'W))))
        (else `(Box.mk ,(cadr type) ,(sub (cadr type)) ,refl ,(sub 'Nat)))))
(define (take-apart type context d)
  (define (sub t) (program t context d))
  (define (minor . ts)
    (let loop ((ts ts) (context context) (binders '()))
      (if (null? ts) `(fun ,(reverse binders) ,(program type context d))
          (let ((x (pick names))) (loop (cdr ts) (cons (cons x (car ts)) context) (cons (list x (car ts)) binders))))))
  (define (to t) `(fun ((t ,t)) ,type))
  (case (random 7)
    ((0 1) `((@ Nat.rec 1) ,(to 'Nat) ,(sub type) ,(minor 'Nat type) ,(sub 'Nat)))
    ((2) `((@ Bool.rec 1) ,(to 'Bool) ,(sub type) ,(sub type) ,(sub 'Bool)))
    ((3) `((@ List.rec 1 0) Nat ,(to numbers) ,(sub type) ,(minor 'Nat numbers type) ,(sub numbers)))
    ((4) `((@ Tree.rec 1) ,(to 'Tree) ,(sub type) ,(minor 'Tree 'Nat 'Tree type type) ,(sub 'Tree)))
    ((5) `((@ W.rec 1) ,(to 'W) ,(sub type) ,(minor '(-> Nat W) `(-> Nat ,type)) ,(sub 'W)))
    (else (let* ((t (pick (list 'Nat function))) (box (list 'Box t)))
            `((@ Box.rec 1) ,t ,(to box) ,(minor t '((@ Eq 1) Nat 0 0) 'Nat) ,(sub box))))))
(define (try-programs count depth)      ; those with another answer than the kernel's
  (let loop ((i 0) (wrong '()))
    (if (= i count) wrong
        (let ((name (string->symbol (string-append "program" (number->string i)))) (p (program 'Nat '() depth)))
          (add-definition! env name '() nat (core->term p))
          (let ((answer (outcome (run name))))
            (loop (+ i 1)
                  (if (and (integer? answer) (def-eq? env (mk-const name '()) (number->term answer))) wrong
                      (cons (list p answer) wrong))))))))
(set! seed 3)
(test-equal "random programs" '() (try-programs programs 3))

(test-end)
