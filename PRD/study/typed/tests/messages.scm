;;; What the checker can say, with a small program for each.  Chapter 19 of the course says what
;;; helps.
(import (scheme base) (scheme char) (scheme cxr) (scheme lazy) (scheme case-lambda)
        (scheme inexact) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")

;;;; Values and types.
(says "\"a\" has to be Number" (+ 1 "a"))
(says "(string-append \"a\" \"b\") is String and has to be Number" (+ 1 (string-append "a" "b")))
(says "x can be String and has to be Number"
  (: f (-> (U Integer String) Integer)) (define (f x) (+ x 1)))
(says "I cannot see that (< i (vector-length v))"
  (: f (-> (Vectorof Integer) Natural Integer)) (define (f v i) (vector-ref v i)))
(says "it is not so if (= (vector-length v) 0)"
  (: f (-> (Vectorof Integer) Integer)) (define (f v) (vector-ref v 0)))
;; The value has no name.  The parameter of the test is none for it, above all if the program has a
;; variable that is called so.
(says "I cannot see that (up? (reverse l))"
  (: up? (-> (Listof Integer) Boolean))
  (define (up? l) (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (up? (cdr l)))))
  (: f (-> (Listof Integer) (r : (Listof Integer) where (up? r)))) (define (f l) (reverse l)))
(says "this is called, and it is #f" (: f (U #f (-> Integer))) (define f #f) (f))
(says "this takes 2 arguments and gets 1" (define (add a b) (+ a b)) (add 1))
(says "this takes 1 argument or more, and gets 0" (max))
(says "a parameter takes no arguments" (define p (make-parameter 1)) (p 2))
(says "I do not see that the procedure takes any number of arguments of the type Integer"
  (: f (-> (Listof Integer) Integer)) (define (add a b) (+ a b)) (define (f l) (apply add l)))
(says "l is Any and has to be (Listof Any)" (: f (-> Any Any)) (define (f l) (apply + l)))
(says "this is no name of a feature" (cond-expand (1 2) (else 3)))
(says "I know and, or, not and library here" (cond-expand ((cons r7rs) 1) (else 2)))
(says "the number of arguments is not right"
  (: f (-> (n : Integer where (even?)) Integer)) (define (f n) n))
(says "after this I want  : type  or  : type / type"
  (: f (-> Any Boolean : Integer /)) (define (f x) #f))
(says "3 is Integer and has to be String"
  (define limit 3) (: limit String) (define-type Small (n : Natural where (< n limit))) 1)
(says "this is Any and has to be Integer"
  (: f (-> Any)) (define (f) 5) (: g (-> Integer)) (define (g) (f)))
(says "no clause may apply, and the value has to be Integer"
  (: f (-> Symbol Integer)) (define (f x) (cond ((eq? x 'a) 1) ((eq? x 'b) 2))))
(says "the number of values is not right" (let-values (((a b) (values 1 2 3))) a))
(says "if nobody needs the value, its type can be Any"
  (: show (-> Integer Void)) (define (show n) (number->string n)))
(says "this has to be a parameter" (define x 1) (parameterize ((x 2)) x))

;;;; What can change.
(says "is assigned somewhere, so a test does not tell what it is later"
  (: x (U #f Integer)) (define x #f) (define (set-it!) (set! x 5)) (if x (+ x 1) 0))
(says "each reading can give another value: give this one a name with let, and test that"
  (: f (-> (Vectorof (U #f Integer)) Integer))
  (define (f v) (if (< 0 (vector-length v)) (if (vector-ref v 0) (+ 1 (vector-ref v 0)) 0) 0)))
(says "if the vector is to hold this too, say so where it is made: (ann ... (Vectorof T))"
  (define v (vector 1 2)) (define (f) (vector-set! v 0 "one")) (f))
(says "here a pair never changes" (define l (list 1 2)) (set-car! l 5))
(says "a variable of the whole program that is assigned needs a type line"
  (define n 0) (define (count!) (set! n (+ n 1))) (count!))
(says "this goes back into an expression that has given its value"
  (let ((k (call/cc (lambda (c) c)))) (k 5)))

;;;; What the checker cannot find out by itself.
(says "I cannot tell what type this has; say it with (: x T)"
  (: later (All (A) (-> (-> A Integer) (-> A Integer)))) (define (later f) f)
  (later (lambda (x) 1)))
;; without a type line a procedure is read again at each call, and here that is 3 to the 11th times
(says "this takes too long; type lines for the procedures and loops that are used here will help"
  (define (a x) (+ x 1)) (define (b x) (a (a (a x)))) (define (c x) (b (b (b x))))
  (define (d x) (c (c (c x)))) (define (e x) (d (d (d x)))) (define (f x) (e (e (e x))))
  (define (g x) (f (f (f x)))) (define (h x) (g (g (g x)))) (define (i x) (h (h (h x))))
  (define (j x) (i (i (i x)))) (define (k x) (j (j (j x)))) (define (l x) (k (k (k x)))) (l 1))
(says "the type of this grows and grows; give it a name with define-type, and say it in a type line"
  (define (nest n x) (if (= n 0) x (nest (- n 1) (vector x)))) (nest 5 1))
(says "I cannot tell what type the procedure takes that this gives"
      (: both (All (A) (-> (-> A Any) (-> A Any) (-> A Any))))
      (define (both f g) (lambda (x) (f x) (g x)))
      (both string-length vector-length))
(says "the type of this mentions something that is not known outside; say its type with ann"
  (: below (-> (n : Integer) (-> (i : Integer where (< i n)) Integer)))
  (define (below n) (lambda (i) i))
  (define (f) (let ((kept #f)) (for-each (lambda (n) (set! kept (below n))) '(1 2)) 0)) (f))
(says "this is given any number of arguments, and takes 2"
  (: f (-> (-> Integer * Integer) Integer)) (define (f g) (g 1 2 3)) (f (lambda (a b) a)))
(says "this can say yes, and I cannot see that then (string? x)"
  (: check (-> (-> Any Boolean : String) Integer)) (define (check ok?) 1) (check (lambda (x) #t)))
(says "this can say no, and I cannot see that then (not (string? x))"
  (: check (-> (-> Any Boolean : String) Integer)) (define (check ok?) 1)
  (check (lambda (x) (and (string? x) (< 3 (string-length x))))))

;;;; What is there, and when.
(says "I know no type for add-one" (add-one 5))
(says "this may be used before its definition" (define n (f)) (define (f) 1) n)
(says "this may be used before it has a value" (define (f) n) (define m (f)) (define n 1) m)
(says "this macro is used before its definition"
  (define (f x) (twice x)) (define-syntax twice (syntax-rules () ((_ e) (+ e e)))) (f 1))
(says "this is defined twice" (define a 1) (define a 2))
(says "this has a type line and no definition" (: f (-> Integer Integer)) (display 1))
(says "this has two type lines" (: a Integer) (: a String) (define a 1))
(says "what comes after this is never reached" (error "no") (display 1))
(says "nothing fits its type line, so nobody could ever call this"
  (: f (-> (n : Integer where (< n 0) (< 0 n)) Integer)) (define (f n) n))
(says "this is defined as a procedure, and its type line says something else"
  (: f Integer) (define (f) 1))
(says "this is a type, and not a value" (define-type Name String) (display Name))
(says "this is the name of a form, and not a value" (map if '(1 2)))
(says "if is a word of the language in this body, and defined in it"
  (define (f x) (define if x) (if x 1 2)) (f 1))
(says "this macro is used before its definition, through another one"
  (define-syntax one (syntax-rules () ((_ e) (two e)))) (define (f x) (one x))
  (define-syntax two (syntax-rules () ((_ e) (+ e e)))) (f 1))
(says "there is no type rule with this name" (believe f (-> Any) by nothing) (f))
(says "a lemma needs (import (patina typed proof))"
  (define-lemma small (-> (a : Natural) (p : Void where (= a 0))) by a_theorem))

;;;; Types.
(says "there is no type Numbr" (: f (-> Numbr Integer)) (define (f x) 1))
(says "there is no type Below" (: f (-> (Below 5) Integer)) (define (f x) 1))
(says "this is not a type" (: f (-> (5 Integer) Integer)) (define (f x) 1))
(says "x is not a type" (: f (-> Integer x)) (define x 1) (define (f y) y))
(says "a procedure type ends with the type of the result" (: f (->)) (define (f) 1))
(says "All is for the type of a procedure" (: x (All (A) (Listof A))) (define x '()))
(says "I want (All (A ...) type)" (: f (All A (-> A A))) (define (f x) x))
(says "case-> takes procedure types, one or more" (: f (case-> Integer)) (define (f) 1))
(says "after : comes what a true answer means" (: f (-> Any Boolean :)) (define (f x) #t))
(says "this type takes 1 argument" (: x (Listof Integer String)) (define x '()))
(says "this type takes 1 argument, and gets 2"
  (define-type (Two A) (Pairof A A)) (: x (Two Integer String)) (define x (cons 1 "a")))
(says "a type is a list, and this ends with a dot and something else"
  (: f (-> Integer . Integer)) (define (f x) x))
(says "I want (name : type) or (name : type where test ...)"
  (: f (-> (n : Integer (< 0 n)) Integer)) (define (f n) n))
(says "a type can mention the parameters that come before it"
  (: f (-> (i : Integer where (< i n)) (n : Integer) Integer)) (define (f i n) i))
(says "nothing with this name is known here"
  (: f (-> (i : Integer where (< i n)) Integer)) (define (f i) i))
(says
 "a type can mention this only if it has a type line, is never assigned, and is defined with define"
 (: n Integer) (define n 1) (define (next!) (set! n (+ n 1)))
 (: f (-> (i : Integer where (< i n)) Integer)) (define (f i) i))
(says "a type can only mention variables that are never assigned"
  (define (f) (let ((x 1)) (set! x 2) (ann 1 (i : Integer where (< i x))))) (f))
(says "in a type, + - * are for whole numbers" (: f (-> (x : Real where (< (+ x 1) 5)) Real))
  (define (f x) x))
(says "this is not a test" (: f (-> (x : Integer where 5) Integer)) (define (f x) x))
(says "small? is not a test that I know" (: f (-> (x : Integer where (small? x)) Integer))
  (define (f x) x))
(says "this needs two numbers" (: f (-> (x : Integer where (< x)) Integer)) (define (f x) x))
(says "the number of arguments is not right" (: f (-> (x : Integer where (: x)) Integer))
  (define (f x) x))
(says "this cannot stand in a type"
  (: f (-> (v : (Vectorof Integer) where (< (vector-ref v 0) 1)) Integer)) (define (f v) 1))
(says "here this is not the one of standard Scheme, so a type cannot use it"
  (: car (-> Any Any)) (define (car x) x)
  (: f (-> (x : Any where (pair? x) (string? (car x))) Integer)) (define (f x) 1))
(says "this type is defined by nothing but itself" (define-type T T) (: x T) (define x 1))
(says "this type stands in a condition of its own"
  (define-type T (x : Integer where (not (: x T)))) (: x T) (define x 1))
(says "what a type takes is a type, or a whole number: (n : Integer)"
  (define-type (T (n : String)) Integer) (: x (T "a")) (define x 1))

;;;; Tests of the program in types.
(says "big? has no type line, so I do not read what its answer means"
  (define (big? n) (< 100 n)) (: f (-> (n : Integer where (big? n)) Integer)) (define (f n) n)
  (f 200))
(says "I do not see that f? always ends, so I do not read what its answer means"
  (: f? (-> Integer Boolean)) (define (f? n) (if (= n 0) #t (f? (- n 1))))
  (: g (-> (n : Integer where (f? n)) Integer)) (define (g n) n) (g 4))
(says "so a type cannot speak of it"
  (: ready? (-> (Vectorof Boolean) Boolean))
  (define (ready? v) (and (< 0 (vector-length v)) (vector-ref v 0)))
  (: f (-> (v : (Vectorof Boolean) where (ready? v)) Integer)) (define (f v) 1))
(says "x has to be Real" (: f (-> (x : Any where (< x 5)) Integer)) (define (f x) 1))

;;;; Records.
(says "a type line has to say what the fields hold, perhaps (: make-point (-> Natural point))"
  (define-record-type point (make-point x) point? (x point-x)) (make-point 1))
(says "what the fields hold, perhaps (: make-account (-> Symbol Integer account))"
  (define-record-type account (make-account name money) account? (name name-of) (money money-of))
  (define all (list (make-account 'tom 5) (make-account 'ann -3))))
(says "a type line has to say what the fields hold, perhaps (: make-point (-> Any point))"
  (define-record-type point (make-point x) point? (x point-x)))
(says "here stands one type for each field"
  (: make-point (-> Integer Integer point))
  (define-record-type point (make-point x) point? (x point-x)))
(says "this has to give point"
  (: make-point (-> Integer Integer)) (define-record-type point (make-point x) point? (x point-x)))
(says "this is not a field"
  (: make-point (-> Integer point)) (define-record-type point (make-point z) point? (x point-x)))
(says "this form is not written as it has to be"
      (define-record-type point (make-point x) (point?) (x point-x)))

;;;; Conditions.
(says
  "a type cannot mention a procedure: define a test that needs none, such as (define (digits? l)"
  (: for-all? (-> (-> Any Boolean) (Listof Any) Boolean))
  (define (for-all? f l) (or (null? l) (and (f (car l)) (for-all? f (cdr l)))))
  (: digit? (-> Any Boolean)) (define (digit? x) (and (exact-integer? x) (< -1 x 10)))
  (: f (-> (l : (Listof Any) where (for-all? digit? l)) Integer)) (define (f l) 1))
(says "of numbers that need not be whole I know only what a test has said"
  (: rest (-> (a : Real where (<= 0 a)) (b : Real where (<= 0 b)) (r : Real where (<= 0 r))))
  (define (rest a b) (if (< a b) 0 (- a b))))
(says "x can be +nan.0, and that is not even = to itself"
  (: same (-> (x : Real) (r : Real where (= r x)))) (define (same x) x))
(says "this is 0 here, and nothing can be divided by 0"
  (: f (-> Integer Number)) (define (f n) (/ n (- 5 5))))
(says "this is what it does for (use)"   ; nobody calls it, but one can see what a call would do
  (: inc (-> Integer Integer)) (define (inc n) (+ n 1)) (define (use) (inc "a")))

;; An example in which a product is the product of its factors.
(says "it is not so if (= j 0) and (= h 2) and (= i 1) and (= (vector-length v) 2)"
  (: at (-> (w : Natural) (h : Natural) (v : (Vectorof Integer) where (= (vector-length v) (* w h)))
            (i : Natural where (< i h)) (j : Natural where (< j w)) Integer))
  (define (at w h v i j) (vector-ref v (+ (* i h) j))))
(says "it is not so if (= a 1) and (= b -1)"
  (: f (-> (a : Integer) (b : Integer) Natural)) (define (f a b) (* a b)))

;;;; One mistake is one complaint.
;; An example has to agree with everything that tests have said.
(says "it is not so if (= i 5) and (= (vector-length v) 3)"
      (: f (-> (v : (Vectorof Integer) where (= (vector-length v) 3)) Integer Integer))
      (define (f v i) (if (or (= i 1) (= i 5)) (vector-ref v i) 0)))
(says "it is not so if (= i 4) and (= (vector-length v) 3)"
      (: f (-> (v : Vector where (= (vector-length v) 3)) (i : Natural where (not (= i 3))) Any))
      (define (f v i) (vector-ref v i)))
(says "it is not so if (= i 4) and (= (vector-length v) 3)"
      (: f (-> (v : Vector where (= (vector-length v) 3)) (i : Natural where (even? i)) Any))
      (define (f v i) (vector-ref v i)))
(says "it is not so if (= i 1) and (= (vector-length v) 0)"
      (: f (-> Vector Natural Any))
      (define (f v i) (if (= i (vector-length v)) 0 (vector-ref v i))))
;; If this index was right, the loop would never end.  That is no reason to complain about the rest.
(only "it is not so if (= i "
      (define (sum v)
        (let loop ((i 0) (total 0))
          (if (> i (vector-length v)) total (loop (+ i 1) (+ total (vector-ref v i))))))
      (display (sum (vector 1 2 3)))
      (display "the end"))
(says "(+ 1 \"x\")"
      (define (sum v)
        (let loop ((i 0) (total 0))
          (if (> i (vector-length v)) total (loop (+ i 1) (+ total (vector-ref v i))))))
      (define x (sum (vector 1 2 3)))
      (display x)
      (display (+ 1 "x")))
(only "\"a\" has to be Number" (+ 1 (* 2 (+ "a" 1))))
(only "(* 2 (acos -1)) can be Complex and has to be Real" (exact (round (* 2 (acos -1)))))
(only "x can be '() and has to be (Pairof Any Any)"
  (: f (-> (Listof Integer) Integer)) (define (f x) (let ((a (car x))) (+ a (length (cdr x))))))
;; What a loop collects would be right without the mistake.
(only "it is not so if (= i 9) and (= (vector-length v) 10)"
  (define-type Digit (d : Integer where (<= 0 d) (<= d 9)))
  (: up-to (-> (v : (Vectorof Boolean) where (= 10 (vector-length v))) (Listof Digit)))
  (define (up-to v)
    (let loop ((i 9) (acc '()))
      (if (= i 0) acc (loop (- i 1) (if (vector-ref v (* 2 i)) (cons i acc) acc))))))
(only "it is not so if (= i 10) and (= (vector-length v) 10)"
  (define-type Digit (d : Integer where (<= 0 d) (<= d 9)))
  (: first-yes (-> (v : (Vectorof Boolean) where (= 10 (vector-length v))) (U Digit #f)))
  (define (first-yes v)
    (let loop ((i 0) (found #f))
      (cond ((> i 10) found) ((vector-ref v i) (loop (+ i 1) (or found i)))
            (else (loop (+ i 1) found))))))
;; Two mistakes are two.
(says "\"b\" has to be Number" (define (f) (display (+ 1 "a")) (+ 2 "b")) (f))

;;;; Forms.
(says "I do not know this form" (let-syntax ((m (syntax-rules () ((_) 1)))) (m)))
(says "I do not know this variable" (set! nothing 1))
(says "this form is not written as it has to be" (if))
(says "a call is a list, and this ends with a dot and something else" (+ 1 . 2))
(says "an empty combination" ())
(says "a body ends with an expression" (define (f) (define x 1)) (f))
(says "in a body the definitions come first" (define (f) (display 1) (define x 1) x) (f))
(says "a definition cannot stand here" (if #t (define x 1)))
(says "a name stands here twice" (let-values (((a) 1) ((a) 2)) a))
(says "a clause of case begins with a list of data" (case 1 (1 'one)))
(says "after => comes one procedure" (cond (1 => car cdr)))
(says "else needs something to do, and it comes last" (cond (else 1) (#f 2)))
(says "this belongs into cond or case" (else 1))
(says "this belongs into a quasiquote" ,x)
(says "this has to be an element of a list" `(1 . ,@(list 1)))
(says "this takes one expression" (quasiquote (1 (unquote 1 2))))
(says "this is assigned where I can no longer follow it; say the type of the variable"
  (define (f) (let ((x #f)) (lambda () (set! x 1)))) ((f)))

;;;; Macros.
(says "no rule of this macro fits" (define-syntax m (syntax-rules () ((_ a) a))) (m 1 2))
(says "of macros I only know those made with syntax-rules" (define-syntax m (lambda (x) x)) (m))
(says "in the pattern this stands before dots, and here it does not"
  (define-syntax m (syntax-rules () ((_ a ...) a))) (m 1))
(says "nothing here says how often to repeat this"
  (define-syntax m (syntax-rules () ((_ a) (list a ...)))) (m 1))
(says "a name stands twice in this pattern" (define-syntax m (syntax-rules () ((_ a a) a))) (m 1 1))
(says "uses of macros there still is one" (define-syntax m (syntax-rules () ((_) (m)))) (m))
(finish)
