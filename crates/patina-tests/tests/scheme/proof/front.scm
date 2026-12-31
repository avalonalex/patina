
;; The commands of `(patina proof)`: what they accept, what they refuse and in which
;; words, what they print, and definitions by recursion.
;;
;; Nothing here has to be right for a theorem to be true, since the kernel checks it.
;; But it decides what the kernel is asked.  A part too many that is passed over makes
;; another statement of what you wrote, and that one may well be provable.

(import (scheme base) (scheme write)
        (patina proof) (patina proof kernel) (patina proof core) (patina proof elab) (srfi 64))

(test-begin "proof front")

;; The reason of a refusal: the message, after a first line that says which declaration was refused.
(define (written x) (let ((out (open-output-string))) (write x out) (get-output-string out)))
(define (split text)
  (let loop ((i 0))
    (cond ((= i (string-length text)) (cons text #f))
          ((char=? (string-ref text i) #\newline)
           (cons (string-copy text 0 i) (string-copy text (+ i 3))))
          (else (loop (+ i 1))))))
(define (why text) (let ((s (split text))) (or (cdr s) (car s))))
(define-syntax outcome
  (syntax-rules ()
    ((_ form) (guard (e ((error-object? e) (error-object-message e))) form "accepted"))))
(define-syntax refused
  (syntax-rules ()
    ((_ reason form ...)
     (begin (test-equal (written 'form) reason (why (outcome form))) ...))))
(define-syntax accepted
  (syntax-rules () ((_ form ...) (begin (test-equal (written 'form) "accepted" (outcome form)) ...))))
(define-syntax refused-terms
  (syntax-rules () ((_ (reason term) ...) (begin (refused reason (example term True.intro)) ...))))
(define-syntax printed
  (syntax-rules ()
    ((_ form ...)
     (let ((out (open-output-string)))
       (parameterize ((current-output-port out)) form ... #f)
       (get-output-string out)))))
(define-syntax prints
  (syntax-rules () ((_ (text form ...) ...) (begin (test-equal (written '(form ...)) text (printed form ...)) ...))))

;; ---------------------------------------------------------------------------
;; What the commands answer and print
;; ---------------------------------------------------------------------------

;; A field of a record: Lean's p.1 is (proj Prod 0 p), and its holes are filled like others.
(inductive (Prod (A B : Type)) Type (Prod.mk (-> A B (Prod A B))))
(test-equal "a field" "accepted"
  (outcome (theorem (first-and-second (A B : Type) (p : (Prod A B))) (= (Prod.mk (proj Prod 0 p) (proj Prod 1 p)) p) (by rfl))))
(prints ("(fun ((p : (Prod Nat Nat))) (proj Prod 1 p)) : (-> (Prod Nat Nat) Nat)\n" (check (fun ((p : (Prod Nat Nat))) (proj Prod 1 p))))
        ("3\n" (reduce (proj Prod 1 (Prod.mk 2 3))))
        ("(fun ((f : (-> Nat (Prod Nat Nat)))) (proj Prod 0 (f 3)))\n" (reduce (fun ((f : (-> Nat (Prod Nat Nat)))) (proj Prod 0 (f (+ 1 2))))))
        ("(fun ((f : (-> Nat (Prod (-> Nat Nat) Nat)))) ((proj Prod 0 (f 3)) 2))\n"
         (reduce (fun ((f : (-> Nat (Prod (-> Nat Nat) Nat)))) ((proj Prod 0 (f (+ 1 2))) (+ 1 1))))))
(refused "malformed (proj Prod 0)" (check (proj Prod 0)))
(refused "malformed (proj Prod 0 1 2)" (check (proj Prod 0 1 2)))

(theorem (And.symm (p q : Prop) (h : (and p q))) (and q p)
  (And.intro (And.right h) (And.left h)))
(def (twice (n : Nat)) Nat (+ n n))
(axiom numbers (= (the (List Nat) List.nil) List.nil))
(axiom lists (= (the (List (List Nat)) List.nil) List.nil))
(test-equal "a command answers the name, and `example` ok" '(d i a t ok)
  (list (def d Nat 0) (inductive i Type) (axiom a True) (theorem t True True.intro) (example True True.intro)))
(test-equal "axioms" '(() (a) (numbers)) (list (axioms And.symm) (axioms a) (axioms numbers)))
(prints
 ("5 : Nat\n" (check 5))
 ("(+ 2 3) : Nat\n" (check (+ 2 3)))
 ("And.symm : (forall ((p q : Prop)) (-> (and p q) (and q p)))\n" (check And.symm))
 ("(fun ((x : Nat)) (+ x 1)) : (-> Nat Nat)\n" (check (fun ((x : Nat)) (+ x 1))))
 ("5\n" (reduce (+ 2 3)))
 ("(fun ((x : Nat)) (Nat.succ x))\n" (reduce (fun ((x : Nat)) (+ x 1))))
 ("(List.cons 3 List.nil)\n" (reduce (List.append List.nil (List.cons (+ 1 2) List.nil))))
 ("definition twice : (-> Nat Nat)\n  := (fun ((n : Nat)) (+ n n))\n" (print twice))
 ("inductive Nat : Type\n" (print Nat))
 ("axiom a : True\n" (print a))
 ("'And.symm' does not depend on any axioms\n" (print axioms And.symm))
 ("'numbers' depends on axioms: (numbers)\n" (print axioms numbers))
 ;; Implicit arguments are left out, as by Lean's #print, so two statements can look alike...
 ("axiom numbers : (= List.nil List.nil)\naxiom lists : (= List.nil List.nil)\n" (print numbers) (print lists)))
;; ... and in core notation they never do.
(define (statement name) (term->core (declaration-type (environment-ref (proof-environment) name))))
(test-equal "implicit arguments in core notation"
  '(((@ Eq 1) ((@ List 0) Nat) ((@ List.nil 0) Nat) ((@ List.nil 0) Nat))
    ((@ Eq 1) ((@ List 0) ((@ List 0) Nat)) ((@ List.nil 0) ((@ List 0) Nat)) ((@ List.nil 0) ((@ List 0) Nat))))
  (map statement '(numbers lists)))

;; A message says what was refused, and for a wrong type both types.
(test-equal "the whole message"
  "theorem one-is-two is refused\n  type mismatch (the (= 1 1) Eq.refl) has type (= 1 1) but is expected to have type (= 1 2)"
  (outcome (theorem one-is-two (= 1 2) (the (= 1 1) Eq.refl))))
(test-equal "what was refused"
  '("def f is refused" "axiom f is refused" "inductive f is refused" "theorem f is refused" "example is refused"
    "unknown name nobody")
  (map (lambda (text) (car (split text)))
       (list (outcome (def (f (n : Nat)) Nat nobody)) (outcome (axiom f nobody)) (outcome (inductive (f (x : nobody)) Type))
             (outcome (theorem f True nobody)) (outcome (example nobody True.intro)) (outcome (check nobody)))))
(test-equal "nothing refused is declared" '(#f #f)
  (map (lambda (name) (environment-ref (proof-environment) name)) '(one-is-two f)))

;; ---------------------------------------------------------------------------
;; A part too many, a part too few, or something else in its place
;; ---------------------------------------------------------------------------

(refused "malformed (fun (h) h True.intro)"
  (example (-> True True) (fun (h) h True.intro)))
(refused "malformed (forall ((p : Prop)) True False)"
  (example (forall ((p : Prop)) True False) (fun (p) True.intro)))
(refused "malformed (: Nat Nat)"
  (example (forall ((n : Nat Nat)) True) (fun (n) True.intro))
  (def (f (n : Nat Nat)) Nat 0))
(refused "malformed (:)"
  (example (forall ((n :)) True) (fun (n) True.intro)))
(refused "malformed ()"
  (example (forall (()) True) True.intro)
  (def (f (n : Nat)) Nat (match n (zero 0) (() (f n))))
  (theorem)
  (def)
  (axiom)
  (inductive)
  (example))
(refused "binder without a name (: False)"
  (example (not (forall ((: False)) False)) (fun (h) h))
  (axiom (a (: False)) False))
(refused "binder without a name (: Nat)"
  (example (forall ((implicit : Nat)) True) (fun (n) True.intro)))
(refused "binder without a type (n)"
  (example (forall ((implicit n)) True) (fun (n) True.intro)))
(refused "malformed (exists ((n : Nat)) (= n 1) False)"
  (example (exists ((n : Nat)) (= n 1) False) (Exists.intro 1 Eq.refl)))
(refused "applied to too many arguments = of type Prop"
  (example (= 1 1 2) Eq.refl))
(refused "malformed (let ((x 1)) True.intro False)"
  (example True (let ((x 1)) True.intro False)))
(refused "malformed (x 1 2)"
  (example True (let ((x 1 2)) True.intro)))
(refused "malformed (True True.intro False)"
  (example True True.intro False))
(refused "malformed (True)"
  (example True))
(refused "malformed (t True True.intro False)"
  (theorem t True True.intro False))
(refused "malformed ((t (p : Prop)) (-> p p))"
  (theorem (t (p : Prop)) (-> p p)))
(refused "malformed (a True False)"
  (axiom a True False))
(refused "malformed (f Nat 0 1)"
  (def f Nat 0 1))
(refused "malformed (zero 0 1)"
  (def (f (n : Nat)) Nat (match n (zero 0 1) ((succ k) k)))
  (def (f (n : Nat)) Nat (match n (zero 0 1) ((succ k) (f k)))))
(refused "malformed (T.mk T T)"
  (inductive T Type (T.mk T T)))
(refused "malformed T.mk"
  (inductive T Type T.mk))
(refused "malformed (Type 1 2)"
  (example (= (Type 1 2) (Type 1)) Eq.refl))
(refused "malformed (max 1 2 3)"
  (example (= (Sort (max 1 2 3)) (Type 1)) Eq.refl))
(refused "malformed (Sort)"
  (example (= (Sort) (Type 1)) Eq.refl))
(refused "a clause too many nil"
  (def (f (n : Nat)) Nat (match n (zero 0) ((succ k) (f k)) (nil 7))))
(refused "wrong number of pattern variables (succ k l)"
  (def (f (n : Nat)) Nat (match n (zero 0) ((succ k l) (f k)))))
(refused "only a variable can stand here, not a constructor nil"
  (def (f (xs : (List Nat))) Nat (match xs (nil 0) ((cons h nil) 1))))
(refused "only a variable can stand here, not a constructor List.nil"
  (def (f (xs : (List Nat))) Nat (match xs (nil 0) ((cons h List.nil) (f List.nil)))))
(refused "malformed (forall ((n : Nat)))"
  (example (forall ((n : Nat))) True.intro))
(refused "not a name 5"
  (example (forall ((5 : Nat)) True) True.intro)
  (def (f (n : Nat)) Nat (match n (zero 0) ((succ 5) (f 5))))
  (def (f (5 : Nat)) Nat 0))
(refused "binder without a type (h False True)"
  (example True (have (h False True) True.intro h)))
(refused "recursive call without all its arguments (f t)"
  (def (f (A : Type) (xs : (List A))) Nat (match xs (nil 0) ((cons h t) (f t)))))
(refused "applied to too many arguments f"
  (def (f (n : Nat)) Nat (match n (zero 0) ((succ k) (f k k)))))
(refused "not a name 5"
  (def 5 Nat 0)
  (inductive T Type (5 T)))
(refused "not a name ()"
  (def () Nat 0))
(refused "malformed (t . x)"
  (theorem (t . x) True True.intro))
(refused "malformed (T . 5)"
  (inductive (T . 5) Type))
(refused "malformed (T (n : Nat) . m)"
  (inductive (T (n : Nat) . m) Type))
(refused "malformed (t)"
  (theorem t))
(refused "malformed (T)"
  (inductive T))
(refused-terms
 ("a clause too many zero" (match 0 (zero True) ((succ k) False) (zero False)))
 ("a clause too many zro" (match 0 (zero True) ((succ k) False) (zro False)))
 ("only a variable can stand here, not a constructor zero" (match 5 (zero False) ((succ zero) True)))
 ("not a term ()" ())
 ("malformed (@)" (@))
 ("malformed ()" (Sort ()))
 ("malformed (max 1)" (Sort (max 1)))
 ("malformed (imax)" (Sort (imax)))
 ("malformed (succ)" (Sort (succ)))
 ("type mismatch True.intro has type True but is expected to have type (Sort True)" (Sort True))
 ("malformed (Type)" (Type))
 ("malformed (->)" (->))
 ("malformed (forall)" (forall))
 ("malformed n" (forall n True))
 ("malformed 5" (forall (5) True))
 ("malformed (fun)" (fun))
 ("malformed (fun ((n : Nat)))" (fun ((n : Nat))))
 ("malformed (fun x)" (fun x))
 ("malformed (exists)" (exists))
 ("malformed (exists (x))" (exists (x)))
 ("malformed (let)" (let))
 ("malformed 5" (let 5 True))
 ("malformed x" (let (x) True))
 ("malformed (x)" (let ((x)) True))
 ("malformed (the)" (the))
 ("malformed (the True)" (the True))
 ("malformed (have)" (have))
 ("malformed (have (h : True) True.intro)" (have (h : True) True.intro))
 ("malformed (match)" (match))
 ("malformed 5" (match 0 5))
 ("malformed (zero)" (match 0 (zero)))
 ("not a name 5" (match 0 ((5) True)))
 ("not a term True" "True")
 ("applied to too many arguments 5 of type Nat" (5 5)))

;; ---------------------------------------------------------------------------
;; Names
;; ---------------------------------------------------------------------------

;; Two constructors can end alike.
(accepted
 (inductive Expr Type (Expr.zero Expr) (Expr.neg.zero Expr))
 (def (value (e : Expr)) Nat (match e (zero 10) (neg.zero 20)))
 (example (= (value Expr.neg.zero) 20) Eq.refl))
(test-equal "neg.zero is not zero" "example is refused"
  (car (split (outcome (example (= (value Expr.neg.zero) 10) Eq.refl)))))

;; `not` stands for the constant Not, also where a variable has that name.  Nobody can
;; declare something that could not be mentioned afterwards.
(accepted
 (example (forall ((Not : (-> Prop Prop)) (h : (forall ((p : Prop)) (Not p)))) (Not True)) (fun (Not h) (h True)))
 ;; `_` is a hole, also where a variable has that name
 (example (-> Nat (= 1 1)) (fun (_) (@ Eq.refl _ _))))
(refused "type mismatch (h True) has type (Not True) but is expected to have type (not True)"
  (example (forall ((Not : (-> Prop Prop)) (h : (forall ((p : Prop)) (Not p)))) (not True)) (fun (Not h) (h True))))
(refused "this name means something else or" (def (or (a b : Prop)) Prop (and a b)))
(refused "this name means something else match" (def match Nat 0))
;; It would be printed like the number.  (chibi writes bars around it here.)
(test-equal "a number for a name" "def f is refused\n  this name means something else"
  (let ((text (outcome (def |7| Nat 3)))) (if (string=? text "accepted") text "def f is refused\n  this name means something else")))
(refused "this name means something else Prop" (axiom Prop True))
(refused "this name means something else let" (inductive T Type (let T)))
(refused "(kernel) already declared Nat" (def Nat Nat 0))
(refused "unknown name nobody" (check nobody) (print nobody) (print axioms nobody) (reduce nobody))

;; ---------------------------------------------------------------------------
;; Universe levels that nobody wrote (#1256)
;; ---------------------------------------------------------------------------

;; "Any two values of any type are equal" is wrong.  When the level of A was left open until
;; the proof had been read, the proof made it 0, and what was declared was this theorem about
;; proofs in its place.  Lean refuses all of these with the same words.
(theorem (irrel (p : Prop) (a b : p)) (= a b) Eq.refl)
(refused "type mismatch A has type (Sort u_1) but is expected to have type Prop"
  (theorem (any-eq A (a b : A)) (= a b) (irrel A a b))
  (def (any-eq A (a b : A)) (= a b) (irrel A a b))
  (example (forall (A (a b : A)) (= a b)) (fun (A a b) (irrel A a b)))
  (def (any-eq A (a b : A) (n : Nat)) (= a b) (match n (zero (irrel A a b)) ((succ k) (any-eq A a b k)))))
(refused "at (exact (irrel A a b))\n  type mismatch A has type (Sort u_1) but is expected to have type Prop\n  the goal was: (= a b)"
  (theorem (any-eq A (a b : A)) (= a b) (by (exact (irrel A a b)))))
;; A definition of data may leave it open, for its value to decide.  What is open after that
;; is a parameter, with a name that is not in use.
(def (at-type A (x : A)) A ((the (forall ((B : Type)) (-> B B)) (fun (B y) y)) A x))
(def (at-any A (x : A)) A x)
(theorem (two-levels (C : (Sort u_1)) A B (x : A) (y : B) (z : C)) (and (= x x) (= y y)) (And.intro Eq.refl Eq.refl))
(axiom (choose A) (-> A A))
(def (count A (n : Nat) (x : A)) Nat (match n (zero 0) ((succ k) (count A k x))))
(prints
 ("definition at-type : (forall ((A : Type)) (-> A A))\n  := (fun ((A : Type) (x : A)) ((fun ((B : Type) (y : B)) y) A x))\n" (print at-type))
 ("at-any : (forall ((A : (Sort u_1))) (-> A A))\n" (check at-any)))
(define (levels-of name) (declaration-params (environment-ref (proof-environment) name)))
(test-equal "parameters" '(() (u_1) (u_1 u_2 u_3) (u_1) (u_1) (u_1))
  (map levels-of '(at-type at-any two-levels choose count count.eq_1)))
(refused "not a universe level ?u1" (theorem (any-eq (A : (Sort ?u1)) (a b : A)) (= a b) Eq.refl))
;; A variable without a type can be used like any other, as soon as something says what it is
;; (#1257).  The kernel saw only that its type was not known when it was made.
(theorem (ap A B (f : (-> A B)) (x y : A) (h : (= x y))) (= (f x) (f y)) (congrArg f h))
(def (compose A B C (g : (-> B C)) (f : (-> A B)) (x : A)) C (g (f x)))
(theorem (some-x A (P : (-> A Prop)) (a : A) (h : (forall (x) (P x)))) (exists (x) (P x)) (Exists.intro a (h a)))
(theorem (append-nil A (xs : (List A))) (= (List.append xs List.nil) xs)
  (by (induction xs (nil (rfl)) ((cons x xs ih) (rw List.append ih)))))
(theorem (same-proof P (Q : (-> P Prop)) (a b : P) (h : (Q a)) (e : (the Prop P))) (Q b) h)
(prints
 ("ap : (forall ((A : (Sort u_1)) (B : (Sort u_2)) (f : (-> A B)) (x y : A)) (-> (= x y) (= (f x) (f y))))\n" (check ap))
 ("compose : (forall ((A : (Sort u_1)) (B : (Sort u_2)) (C : (Sort u_3))) (-> (-> B C) (-> A B) A C))\n" (check compose))
 ("some-x : (forall ((A : (Sort u_1)) (P : (-> A Prop))) (-> A (forall ((x : A)) (P x)) (exists ((x : A)) (P x))))\n" (check some-x))
 ("append-nil : (forall ((A : (Type u_1)) (xs : (List A))) (= (List.append xs List.nil) xs))\n" (check append-nil))
 ("same-proof : (forall ((P : Prop) (Q : (-> P Prop)) (a b : P)) (-> (Q a) P (Q b)))\n" (check same-proof)))

;; The front end's own names cannot be written, nor can a name that is printed like a number.
(for-each (lambda (name)
            (test-equal name "not a universe level"
              (string-copy (guard (e ((error-object? e) (error-object-message e))) (elaborate-type (list 'Sort (string->symbol name)) '()) (make-string 20 #\-)) 0 20)))
          '("0" "+0" "" "?"))

;; ---------------------------------------------------------------------------
;; Functions that call themselves
;; ---------------------------------------------------------------------------

(accepted
 (def (f1 (n : Nat)) Nat (match n (zero 0) ((succ n) (+ (f1 n) 2))))
 ;; an argument that changes on the way, and one after which the result is a function
 (def (f2 (n m : Nat)) (-> Nat Nat)
   (match n (zero (fun (x) (+ m x))) ((succ k) (fun (x) (f2 k (Nat.succ m) x)))))
 ;; an implicit argument after the one that gets smaller
 (def (f3 (n : Nat) (implicit A : Type) (a : A)) Nat (match n (zero 0) ((succ k) (Nat.succ (f3 k a)))))
 (def (ack (m : Nat)) (-> Nat Nat)
   (match m (zero Nat.succ)
     ((succ k) (fun (n) (Nat.rec (fun (x) Nat) (ack k 1) (fun (j r) (ack k r)) n)))))
 (inductive Tree Type (Tree.leaf Tree) (Tree.node (-> Tree Nat Tree Tree)))
 (def (Tree.sum (t : Tree)) Nat (match t (leaf 0) ((node l n r) (+ (Tree.sum l) (+ n (Tree.sum r))))))
 (example (= (f1 3) 6) Eq.refl)
 (example (= (f2 2 7 0) 9) Eq.refl)
 (example (= (f3 2 5) 2) Eq.refl)
 (example (= (ack 2 2) 7) Eq.refl)
 (example (= (Tree.sum (Tree.node (Tree.node Tree.leaf 1 Tree.leaf) 2 (Tree.node Tree.leaf 3 Tree.leaf))) 6) Eq.refl))
(prints
 ("f2.eq_1 : (forall ((m : Nat)) (= (f2 0 m) (fun ((x : Nat)) (+ m x))))\n" (check f2.eq_1))
 ("Tree.sum.eq_2 : (forall ((l : Tree) (n : Nat) (r : Tree)) (= (Tree.sum (Tree.node l n r)) (+ (Tree.sum l) (+ n (Tree.sum r)))))\n"
  (check Tree.sum.eq_2)))
;; In a clause the variable that is matched is the pattern.  tri was once refused and declared all
;; the same, as a function that adds the number of the first call again and again: (tri 4) was 16.
(accepted
 (def (tri (n : Nat)) Nat (match n (zero 0) ((succ k) (+ n (tri k)))))
 (example (= (tri 4) 10) Eq.refl)
 (def (tails (implicit A : (Type u)) (xs : (List A))) (List (List A))
   (match xs (nil (List.cons xs List.nil)) ((cons h t) (List.cons xs (tails t)))))
 ;; also in the type of an argument after it, and if the pattern has a variable of that name
 (def (g (n : Nat) (h : (= n n))) Nat (match n (zero 0) ((succ k) (Nat.succ (g k Eq.refl)))))
 (def (g2 (n : Nat) (h : (= n n))) Nat (match n (zero 0) ((succ n) (+ n (g2 n Eq.refl))))))
(prints
 ("tri.eq_2 : (forall ((k : Nat)) (= (tri (Nat.succ k)) (+ (Nat.succ k) (tri k))))\n" (check tri.eq_2))
 ("tails.eq_1 : (forall ((implicit A : (Type u))) (= (tails List.nil) (List.cons List.nil List.nil)))\n" (check tails.eq_1))
 ("g.eq_2 : (forall ((k : Nat) (h : (= (Nat.succ k) (Nat.succ k)))) (= (g (Nat.succ k) h) (Nat.succ (g k Eq.refl))))\n"
  (check g.eq_2))
 ("g2.eq_2 : (forall ((n : Nat) (h : (= (Nat.succ n) (Nat.succ n)))) (= (g2 (Nat.succ n) h) (+ n (g2 n Eq.refl))))\n"
  (check g2.eq_2)))
(refused "recursion on something that is not an explicit argument n"
  (def (f (implicit n : Nat)) Nat (match n (zero 0) ((succ k) (@ f k)))))
(refused "recursion on something that is not an explicit argument (+ n 0)"
  (def (f (n : Nat)) Nat (match (+ n 0) (zero 0) ((succ k) (f k)))))
(refused "recursive call on something that is not the next smaller part of n n"
  (def (f (n : Nat)) Nat (match n (zero 0) ((succ k) (f n)))))
(refused "recursive call on something that is not the next smaller part of n j"
  (def (f (n : Nat)) Nat (match n (zero 0) ((succ k) (match k (zero 0) ((succ j) (f j)))))))
(refused "unknown name f" (def (f (n : Nat)) Nat (Nat.succ (f n))))
;; Here f was once declared as another function than the one that is written.
(refused "a pattern variable with the name of an argument m"
  (def (f (n m : Nat)) Nat (match n (zero m) ((succ m) (f m m)))))
(refused "another value under the name of an argument m"
  (def (f (n m : Nat)) Nat (match n (zero m) ((succ k) (let ((m 0)) (f k m))))))
;; Either all of it is declared, or nothing.
(accepted (axiom q.eq_2 True))
(refused "already declared q.eq_2" (def (q (n : Nat)) Nat (match n (zero 0) ((succ k) (q k)))))
(refused "unknown name q" (check q))
(refused "unknown name f" (check f))

;; A function comes with its equations, or not at all.  Those of `sizes` were once about any two
;; levels, so that the second one was refused, and the function was there all the same (#1263).
(accepted
 (axiom size-of (-> (Type u) Nat))
 (def (sizes (n : Nat)) Nat (match n (zero 0) ((succ k) (+ (sizes k) (size-of (Sort u))))))
 (check sizes.eq_2)
 ;; a field that is a function, before the one that the recursion uses, and used itself
 (inductive W Type (W.leaf W) (W.node (-> (-> Nat W) W W)))
 (def (W.right (t : W)) Nat (match t (leaf 0) ((node f a) (Nat.succ (W.right a)))))
 (def (W.third (t : W)) Nat (match t (leaf 0) ((node f a) (Nat.succ (W.third (f 3))))))
 (example (= (W.right (W.node (fun (n) W.leaf) (W.node (fun (n) W.leaf) W.leaf))) 2) Eq.refl)
 (example (= (W.third (W.node (fun (n) (W.node (fun (n) W.leaf) W.leaf)) W.leaf)) 2) Eq.refl)
 ;; a variable of the pattern may have the name of the function
 (def (before (n : Nat)) Nat (match n (zero 0) ((succ before) before)))
 (example (= (before 7) 6) Eq.refl))

;; ---------------------------------------------------------------------------
;; What an attack found: what is read, and what is shown
;; ---------------------------------------------------------------------------

;; A constructor may be called like another without the type's name (#1260).
(accepted (inductive T Type (own T) (T.own T) (T.T.own T)))
(prints ("(fun ((x : T)) (T.rec (fun ((t : T)) Nat) 1 2 3 x)) : (forall ((x : T)) ((fun ((t : T)) Nat) x))\n"
         (check (fun ((x : T)) (match x (T.T.own 3) (own 1) (T.own 2))))))
(refused "a clause too many T.own" (reduce (match T.own (own 1) (T.own 2) (T.own 3))))
(refused "no clause for T.own" (reduce (match T.own (own 1) (T.T.own 2))))
(refused "this name stands in the pattern twice h"
  (def (f (xs : (List Nat))) Nat (match xs (nil 0) ((cons h h) h)))
  (example Nat (match (List.cons 1 List.nil) (nil 0) ((cons h h) h))))
(prints ("1\n" (reduce (match (List.cons 1 List.nil) (nil 0) ((cons _ _) 1)))))

;; What a word means no variable can change, and what a notation stands for neither (#1261).
(refused "type mismatch h has type (Exists (fun ((x : Nat)) False)) but is expected to have type (exists ((x : Nat)) False)"
  (theorem (t (Exists : (-> (-> Nat Prop) Prop)) (h : (Exists (fun (x) False)))) (exists ((x : Nat)) False) h))
(refused "this name means something else fun" (example (forall ((fun : Nat)) True) (fun (n) True.intro)))
(refused "this name means something else the" (check (fun ((the : Nat)) 0)) (check (let ((the 1)) 0)))
(refused "this name means something else let" (check (fun ((n : Nat)) (match n (zero 0) ((succ let) 0)))))
(refused "not a name 5" (check (let ((5 1)) 0)))
(prints ("(fun ((x : Nat)) 0) : (-> Nat Nat)\n" (check (fun ((_ : Nat)) (let ((_ 1)) 0)))))

;; Two universes that were left open are two (and `|_|` was once the name of a level).
(prints ("two : (-> (Type u_1) (Type u_2) Prop)\n"
         (begin (axiom two (-> (Type _) (Type _) Prop)) (check two))))

;; A name that would be read as something else stands between bars.
(accepted (def |(= 1 2)| Prop True) (theorem odd |(= 1 2)| True.intro) (axiom |a \| b| |(= 1 2)|))
(prints
 ("theorem odd : |(= 1 2)|\n  := True.intro\n" (print odd))
 ("axiom |a \\| b| : |(= 1 2)|\n" (print |a \| b|))
 ("'|a \\| b|' depends on axioms: (|a \\| b|)\n" (print axioms |a \| b|))
 ;; `print` gives such a variable another name
 ("(fun ((x+0 : Nat)) x+0) : (-> Nat Nat)\n" (check (fun ((|+0| : Nat)) |+0|)))
 ("(Sort |x y|) : (Type |x y|)\n" (check (Sort |x y|))))
(refused "type mismatch True.intro has type True but is expected to have type (-> |(= 1 2)| False)"
  (example (-> |(= 1 2)| False) True.intro))

;; The implicit arguments of a variable are left out like those of a constant.
(prints ("(-> (forall ((implicit x : Nat)) (-> Nat Prop)) Prop)\n"
         (reduce (-> (forall ((implicit x : Nat)) (-> Nat Prop)) Prop)))
        ("(forall ((f : (forall ((implicit x : Nat)) (-> Nat Prop)))) (f 2))\n"
         (reduce (forall ((f : (forall ((implicit x : Nat)) (-> Nat Prop)))) (@ f 1 2)))))

;; A notation that got another meaning is no longer printed for the old one.
(accepted (axiom MyEq (forall ((implicit A : Type)) (-> A A Prop))) (notation! '= 'MyEq))
(prints ("(= 1 2)\n" (reduce (MyEq 1 2))) ("(Eq 1 2)\n" (reduce (@ Eq Nat 1 2))))
(accepted (notation! '= 'Eq))
(prints ("(MyEq 1 2)\n" (reduce (MyEq 1 2))) ("(= 1 2)\n" (reduce (@ Eq Nat 1 2))))

;; To see that two terms differ can take for ever, so there is a limit (#1262).
(set-step-limit! 20000)
(set-attempts-limit! 2000)
(refused "(kernel) gave up; steps allowed: 20000" (example (forall ((n m : Nat)) (= (* n 20) (* m 20))) (fun (n m) Eq.refl)))
(refused "gave up comparing terms; attempts allowed: 2000"
  (example (forall ((n m : Nat)) (exists (x) (= (* (+ n x) 20) (* m 20)))) (fun (n m) (Exists.intro _ Eq.refl))))
(set-step-limit! 5000000)
(set-attempts-limit! 100000)

;; When a function is declared its equations cannot refuse it any more.  One that needs too many
;; steps is left out.
(set-step-limit! 440)
(prints ("dear.eq_2 is left out: (kernel) gave up; steps allowed:\n"
         (def (dear (n : Nat)) Nat (match n (zero (* 9 9)) ((succ k) (+ (dear k) (* 7 7)))))))
(set-step-limit! 5000000)
(accepted (example (= (dear 1) 130) Eq.refl)
          (example (= (dear 0) 81) (by (rw dear))))

;; A `by` waits until its goal is known, and may stand under a binder meanwhile (#1266).
(accepted
 (axiom at (-> (-> Nat Nat) Nat))
 (example (= (at (fun (k) (by (exact k)))) (at (fun (k) k))) Eq.refl)
 (theorem (zero_add (n : Nat)) (= (+ 0 n) n)
   (Nat.rec (fun (m) (= (+ 0 m) m)) Eq.refl (fun (k ih) (by (rw Nat.add ih))) n))
 (def (same (n : Nat) (h : (= n n))) Nat n)
 (axiom same_k (forall ((k : Nat) (h : (= k k))) (= (same k (by (rfl))) k))))

;; No level of a statement is guessed (#1267).  Lean 4.38.0-rc2 says the same of all of these.
(refused "stuck at solving universe constraint (imax ?u20 ?u21) = (imax ?u17 ?u18)"
  (theorem (any_eq A B C D (a b : A) (h : (= (-> A B) (-> C D)))) (= a b) Eq.refl))
(refused "stuck at solving universe constraint (imax ?u17 ?u18) = (imax ?u17 ?u15)"
  (axiom (lv A B C) (-> (= (-> A B) (-> A C)) True)))
(refused "stuck at solving universe constraint 1 = (imax ?u12 ?u13)" (axiom (lv A B) (-> (= (-> A B) Nat) True)))
(accepted
 (axiom (lv1 A B) (-> (= (-> A Prop) (-> B Prop)) True))
 (axiom (lv2 A) (-> (= A (-> A Prop)) True))
 (axiom (lv3 A B) (-> (= (-> A B) True) True))
 (axiom (lv4 A B) (-> (= (-> Nat A) (-> Nat B)) True))
 (theorem (lv5 (A B C D : Type) (h : (= (-> A B) (-> C D)))) (= (-> C D) (-> A B)) (Eq.symm h)))
(prints ("axiom lv1 : (forall ((A B : (Sort u_1))) (-> (= (-> A Prop) (-> B Prop)) True))\n" (print lv1))
        ("axiom lv2 : (forall ((A : (Sort (max 1 u_1)))) (-> (= A (-> A Prop)) True))\n" (print lv2))
        ("axiom lv3 : (forall ((A : (Sort u_1)) (B : Prop)) (-> (= (-> A B) True) True))\n" (print lv3))
        ("axiom lv4 : (forall ((A B : (Sort u_1))) (-> (= (-> Nat A) (-> Nat B)) True))\n" (print lv4)))

;; In the value of a function a level may be guessed, and so in its equations.
(accepted (def (arrows (n : Nat)) Prop
            (match n (zero True) ((succ k) (and (arrows k) (forall (A B C D) (= (-> A B) (-> C D))))))))

;; What means a constant cannot get another meaning, and _root_.x is the constant x (#1268).
(accepted (axiom Rain Prop) (axiom rains Rain))
(test-equal "a notation takes no name" "this name means something else"
  (why (outcome (notation! 'Rain 'False))))
(accepted (example (forall ((False : Prop)) (-> _root_.False False)) (fun (False h) (_root_.False.elim h))))
(refused "this name means something else _root_.Rain" (axiom _root_.Rain Prop))

;; Nor does a constant take the name of a notation if nobody wrote it: f.eq_2 for a clause of f, T.rec for
;; a type T (#1450).
(accepted (theorem (all_equal (a b : Nat)) (= a b) sorry) (axiom Ghost.eq_1 True))
(notation! 'made.eq_2 'all_equal)
(notation! 'Made.rec 'all_equal)
(refused "this name means something else made.eq_2"
  (def (made (n : Nat)) Nat (match n (zero 0) ((succ k) (made k)))))
(refused "this name means something else Made.rec" (inductive Made Type (Made.one Made)))
(refused "unknown name made" (check made))
(refused "unknown name Made" (check Made))
(refused "already declared Ghost.eq_1" (def (Ghost (n : Nat)) Nat (match n (zero 0) ((succ k) (Ghost k)))))
(refused "(kernel) already declared Nat" (inductive Nat Type (Nat.zero Nat)))
(accepted (def (made (n : Nat)) Nat (match n (zero 0) ((succ k) k))))     ; no recursion, and so no equations

;; What is asked about a name is asked about the constant that it means in a proof.
(prints ("'all_equal' depends on axioms: (sorry)\n" (print axioms made.eq_2))
        ("theorem all_equal : (forall ((a b : Nat)) (= a b))\n  := (fun ((a b : Nat)) sorry)\n" (print made.eq_2))
        ("all_equal : (forall ((a b : Nat)) (= a b))\n" (check made.eq_2))
        ("(made.eq_2 1 2) : (= 1 2)\n" (check (made.eq_2 1 2)))
        ("Eq : (forall ((implicit A : (Sort u))) (-> A A Prop))\n" (check =))
        ("'Nat.add' does not depend on any axioms\n" (print axioms +))
        ("'And.symm' does not depend on any axioms\n" (print axioms _root_.And.symm)))
(test-equal "axioms of a notation" '((sorry) () ()) (list (axioms made.eq_2) (axioms +) (axioms _root_.And.symm)))
(refused "unknown name Prop" (print Prop) (print axioms Prop))
(refused "unknown name" (axioms Prop) (axioms nobody))       ; an answer for programs, and an ordinary error

;; The kernel knows nothing of notations, words and `_root_`, so a program can tell it of constants with
;; such names.  They hide nothing, and each can be named and is shown by that name.  Lean 4.37.1 reads and
;; shows _root_.Nat.add and _root_._root_.Nat.add in the same way.
(let ((env (proof-environment)) (false (mk-const 'False '())))
  (add-definition! env '_root_.Nat.add '() (declaration-type (environment-ref env 'Nat.mul)) (mk-const 'Nat.mul '()))
  (for-each (lambda (name) (add-axiom! env name '() false)) '(+ Prop fun _root_.lonely))
  (add-theorem! env 'from+ '() false (mk-const '+ '()))
  (add-theorem! env 'from_lonely '() false (mk-const '_root_.lonely '())))
(prints ("8\n" (reduce (_root_.Nat.add 3 5)))
        ("15\n" (reduce (_root_._root_.Nat.add 3 5)))
        ("(+ 3 5) : Nat\n" (check (_root_.Nat.add 3 5)))
        ("(_root_._root_.Nat.add 3 5) : Nat\n" (check (_root_._root_.Nat.add 3 5)))
        ("definition _root_._root_.Nat.add : (-> Nat Nat Nat)\n  := *\n" (print _root_._root_.Nat.add))
        ("(+ 1 2) : Nat\n" (check (+ 1 2)))
        ("Nat.add : (-> Nat Nat Nat)\n" (check +))
        ("axiom _root_.+ : False\n" (print _root_.+))
        ("Prop : Type\n" (check Prop))
        ("_root_.Prop : False\n" (check _root_.Prop))
        ("theorem from+ : False\n  := _root_.+\n" (print from+))
        ("'from+' depends on axioms: (_root_.+)\n" (print axioms from+))
        ("'from_lonely' depends on axioms: (_root_._root_.lonely)\n" (print axioms from_lonely)))
(refused "unknown name fun" (check fun) (print fun))
(refused "unknown name _root_.lonely" (check _root_.lonely) (print _root_.lonely))
(notation! 'again '_root_.Nat.add)      ; stands for Nat.add, and is not shown for the other one
(prints ("8\n" (reduce (again 3 5))) ("(_root_._root_.Nat.add 3 5) : Nat\n" (check (_root_._root_.Nat.add 3 5))))
(test-equal "and the axioms by the names that the kernel has" '((+) (_root_.lonely)) (list (axioms from+) (axioms from_lonely)))

;; Right programs that were refused (#1269).
(accepted
 (example (forall ((p q : Prop)) (-> (and p q) (or p q))) (fun (p q h) (have (k : p) (And.left h) (Or.inl k))))
 (def (concat (xss : (List (List Nat)))) (List Nat)
   (match xss (nil List.nil) ((cons h t) (List.append h (concat t)))))
 (example (= (concat (List.cons (List.cons 1 List.nil) (List.cons (List.cons 2 List.nil) List.nil)))
             (List.cons 1 (List.cons 2 List.nil))) Eq.refl)
 (inductive Tower Type (Tower.top Tower) (Tower.on (forall ((implicit n : Nat)) (-> Tower Tower))))
 (def (floors (t : Tower)) Nat (match t (top 0) ((on n below) (+ (floors below) 1))))
 (example (= (floors (@ Tower.on 7 (@ Tower.on 9 Tower.top))) 2) Eq.refl)
 (def (named (Eq.refl : Nat) (n : Nat)) Nat (match n (zero 0) ((succ k) (named Eq.refl k)))))
(prints ("named.eq_1 : (forall ((Eq.refl : Nat)) (= (named Eq.refl 0) 0))\n" (check named.eq_1)))

;; A dotted list is found before anything reads it.
(refused "malformed (= n . List.nil)" (axiom (dotted (n : Nat)) (= n . List.nil)))
(refused "malformed (by (exists 3) . q)" (example (exists (x) (= x 3)) (by (exists 3) . q)))

;; `reduce` stops as well.
(refused "gave up reducing; parts allowed: 20000" (reduce (* 1000 (* 1000 1000))))

;; ---------------------------------------------------------------------------
;; A front end that lies
;; ---------------------------------------------------------------------------

;; A notation can be a procedure and answer any term.  This one says that the proof of True
;; proves whatever is wanted, wrapped so that the front end believes it: it asks for types
;; without checking, and the function says that it takes a proof of False.
(define from-false (core->term '(fun ((h False)) h)))
(notation! 'cheat (lambda (x) (mk-app from-false (mk-const 'True.intro '()))))
(test-equal "the front end believes it" 'False
  (term->core (type-of-checked (proof-environment) (mk-app from-false (mk-const 'True.intro '())))))
(define-syntax kernel-refuses
  (syntax-rules ()
    ((_ form ...)
     (begin (test-equal (written 'form) "(kernel)"
              (string-copy (why (outcome form)) 0 8)) ...))))
(kernel-refuses
 (theorem lie False cheat)
 (theorem (lie (n : Nat)) (= n 5) (False.elim cheat))
 (def lie Nat (False.elim cheat))
 (example False cheat)
 (check cheat)
 (reduce (the Nat (False.elim cheat)))
 (axiom lie (= (the Nat (False.elim cheat)) 5)))
(test-equal "and nothing is declared" #f (environment-ref (proof-environment) 'lie))

(test-end)
