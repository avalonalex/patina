;; Procedures for all types: when is an (All (A) (-> A A)) good enough for an (-> Integer Integer)?
;;
;; The library looks for types that can stand for the variables, and then asks its question again
;; with these in their place.  So it can say "no" where the right types would have done, but a "yes"
;; does not depend on how they were found.  The answers here are written by hand.  procedures.scm
;; has a few types of this kind too, and holds them against real procedures.

(import (scheme base) (scheme write) (patina typed types) (srfi 64))

(test-begin "typed generic")

(define (text x) (let ((port (open-output-string))) (write x port) (get-output-string port)))

;; What well-known procedures are for all types.  Find gives the first answer that is not #f.
(define names
  (define-types
   '((define-type Id (All (A) (-> A A)))
     (define-type First (All (A) (-> (Listof A) A)))
     (define-type Car (All (A B) (-> (Pairof A B) A)))
     (define-type Cdr (All (A B) (-> (Pairof A B) B)))
     (define-type Cons (All (A) (-> A (Listof A) (Listof A))))
     (define-type Pair (All (A B) (-> A B (Pairof A B))))
     (define-type List1 (All (A) (-> A (Listof A))))
     (define-type Lists (All (A) (-> A * (Listof A))))
     (define-type Map (All (A B) (-> (-> A B) (Listof A) (Listof B))))
     (define-type Map-from (All (A B) (-> (Listof A) (-> A B) (Listof B))))
     (define-type Find (All (A B) (-> (-> A (U B #f)) (Listof A) (U B #f))))
     (define-type Filter (All (A) (-> (-> A Any) (Listof A) (Listof A))))
     (define-type Only (All (A B) (-> (-> A Any : B / Nothing) (Listof A) (Listof B))))
     (define-type Fold (All (A B) (-> (-> A B B) B (Listof A) B)))
     (define-type Apply (All (A B) (-> (-> A * B) (Listof A) B)))
     (define-type Compose (All (A B C) (-> (-> B C) (-> A B) (-> A C))))
     ;; tests, and what makes a new one from two; and one for `filter`, that is true for all but #f
     (define-type (Test A) (-> Any Boolean : A))
     (define-type Either (All (A B) (-> (Test A) (Test B) (Test (U A B)))))
     (define-type Both (All (A B) (-> (Test A) (-> A Boolean : B) (Test B))))
     (define-type Found (All (A) (-> (U A #f) Any : A / Nothing)))
     (define-type Whole (All (A) (-> (-> Integer Boolean : A) (Listof Integer) (Listof A))))
     (define-type Full (All (A) (-> (Listof A) Boolean : (Pairof A (Listof A)))))
     (define-type (Stack A))            ; nothing but the name is known
     (define-type (Chain A) (U '() (Pairof A (Chain A))))
     ;; what has an All of its own, and an A that can be anything
     (define-type (Give A) (All (B) (-> A B))) (define-type (Keep A) (All (B) (-> B A B)))
     (define-type (Give? A) (U #f (All (B) (-> A B))))
     (define-type (Keep? A) (U #f (All (B) (-> B A B))))
     (define-type (Gives A) (U '() (Pairof A (Gives (All (B) (-> A B))))))
     ;; takes something of any type, again and again; or only of the type that came first
     (define-type Takes-all (All (A) (-> A Takes-all)))
     (define-type (Takes A) (-> A (Takes A))) (define-type Takes-one (All (A) (-> A (Takes A))))
     ;; A G1 is no G2: with Id for h, one A would have to be every B.  So a P is no Q either.
     (define-type (Same B) (Pairof B (-> B Integer)))
     (define-type G1 (All (A) (-> (All (B) (-> (Same B) (Same A))) Integer)))
     (define-type G2 (-> Id Integer))
     (define-type P (List (Pairof (Listof P) Boolean) G1))
     (define-type Q (List (U (Pairof (Listof Q) #t) (Pairof (Listof Q) #f)) G2)))
   standard-types))
(define (type t) (parse t names))
(define (ask! expected questions)
  (for-each (lambda (q) (test-equal (text q) expected (fits? (type (car q)) (type (cadr q)))))
            questions))

(ask! #t
 '((Id Id) (Id (-> Integer Integer)) (Id (-> Natural Integer)) (Id (-> Integer Any)) (Id Procedure)
   ((-> Any Nothing) Id)
   ;; the names of the variables do not matter, nor one that is not needed
   ((All (A B) (-> A B B)) (All (B A) (-> B A A)))
   ((All (A B) (-> A A)) Id) (Id (All (A B) (-> A A)))
   ((All (A B) (-> A B B)) (All (A) (-> A A A)))
   ((All (A) (-> A Integer)) (-> Any Integer)) ((-> Any Integer) (All (A) (-> A Integer)))
   ;; the smallest type that is large enough
   ((All (A) (-> A A A)) (-> Integer Symbol (U Symbol Integer)))
   (Lists (-> Integer Symbol (Listof (U Integer Symbol))))
   ;; one that gives an A for each A gives nothing, because there is a type without values
   ((All (A) (-> A)) (-> Integer)) ((All (A) (-> (Pairof A A))) (-> (Pairof Natural Integer)))
   ((All (A) (-> (Listof A))) (-> (Listof Integer)))
   ;; what can be written to leaves no choice
   ((All (A) (-> (Vectorof A) A)) (-> (Vectorof Integer) Real))
   ((All (A) (-> (Vectorof A) A Void)) (-> (Vectorof Integer) 5 Void))
   ((All (A) (-> A (Stack A))) (-> 5 (Stack Integer))) ((All (A) (-> A (Stack A))) (-> 5 Stack))
   ;; in a union the rest goes to the variable
   ((All (A) (-> (U A #f) A)) (-> (U Integer #f) Integer))
   ((All (A) (-> (U A #f) A)) (-> Boolean #t))
   ((All (A) (-> (U A Integer) A)) (-> (U 1 String) String))
   ((All (A) (-> (U (Pairof #t A) (Pairof #f A)) A)) (-> (Pairof Boolean Integer) Integer))
   ;; what one argument has told is not forgotten at the next one
   ((All (A) (-> A Integer A)) (-> String 1 String))
   ((All (A) (-> A Symbol A)) (-> String 'a String))
   (Find (-> (-> Symbol (U Integer #f)) (Listof Symbol) (U Integer #f)))
   (Fold (-> (-> Integer Real Real) 0 (Listof Natural) Real))
   (Filter (-> (-> Integer Boolean) (Listof Integer) (Listof Real)))
   (Only (-> (-> Any Boolean : Integer) (Listof Any) (Listof Integer)))
   (Only (-> (-> Integer Any) (Listof Integer) (Listof Integer)))
   (Compose (-> (-> Real String) (-> Symbol Integer) (-> Symbol String)))
   ;; both are for all types, and nothing is known of one without the other
   (Map (-> Id (Listof Integer) (Listof Integer))) (Map (-> Id (Listof Integer) Any))
   (Map (-> Car (Listof (Pairof Integer String)) (Listof Integer)))
   (Map (-> Car (Listof (Pairof Integer String)) Any))
   (Map (-> First (Listof (Listof Integer)) Any))
   (Map (-> Cdr (Listof (Pairof Integer String)) (Listof String)))
   (Map (-> Lists (Listof Integer) (Listof (Listof Integer))))
   (Map-from (-> (Listof (Pairof Integer String)) Cdr (Listof String)))
   (Map-from (-> (Listof (Pairof Integer String)) Cdr Any))
   (Find (-> Id (Listof (U Integer #f)) (U Integer #f)))
   (Fold (-> Cons '() (Listof Integer) (Listof Integer))) (Fold (-> Cons '() (Listof Integer) Any))
   (Apply (-> Lists (Listof Integer) (Listof Integer)))
   (Compose (-> Id Id (-> Integer Integer))) (Compose (-> First List1 (-> Integer Integer)))
   (Compose (-> Car Cdr (-> (List Integer String) String)))
   ((All (A B) (-> (-> A (Listof B)) B Any)) (-> Id Integer Any))
   ;; A is inside B and B is inside A
   ((All (A B) (-> (-> A B) (-> B A) A Any)) (-> Id Id Integer Any))
   ((All (A B) (-> (-> A B) (-> B A) Any)) (-> Id Id Any))
   ;; an All further inside
   (Id (-> Id Id)) ((-> Id) (-> (-> Integer Integer))) ((-> Id) (All (A) (-> (-> A A))))
   ((All (A) (-> A (All (B) (-> B A)))) (-> Integer (-> String Integer)))
   ((All (A) (-> A (All (B) (-> B A)))) (All (A B) (-> A (-> B A))))
   (Takes-all Takes-one) (Takes-all (Takes Integer)) (Takes-one (Takes Integer))
   ;; in a case-> or a test
   ((All (A) (case-> (-> A A) (-> A A A))) (case-> (-> 1 1) (-> 'a 'a 'a)))
   ((Test Integer) (-> Any Boolean : Integer)) ((-> Any Boolean : Integer) (Test Integer))
   ;; a test that takes a number, or a list
   (Whole (-> (-> Integer Boolean : Natural) (Listof Integer) (Listof Natural)))
   (Whole (-> (-> Integer Boolean : Real) (Listof Integer) (Listof Integer)))
   (Whole (All (A B) (-> (-> Integer Boolean : B) (Listof Integer) (Listof B))))
   (Full (-> (Listof 1) Boolean : (Pairof 1 (Listof 1))))
   (Full (All (A B) (-> (Listof B) Boolean : (Pairof B (Listof B)))))
   ((All (A) (-> Full (Listof A) A)) (-> Full (Listof Integer) Integer))
   ((All (A) (-> Any Boolean : A)) (All (B) (-> Any Boolean : B)))
   ((All (A) (-> A Boolean : A)) (All (B) (-> B Boolean : B)))
   ((All (A) (-> (U A #f) Boolean : A)) (All (B) (-> (U B #f) Boolean : B)))
   ((All (A) (-> A (-> Any Boolean : A))) (All (B) (-> B (-> Any Boolean : B))))
   ((All (A) (-> (Test A) (Test (Listof A)))) (-> (Test Integer) (Test (Listof Integer))))
   (Either (-> (Test Integer) (Test String) (Test (U String Integer))))
   (Either (-> (Test Integer) (Test Natural) (Test Integer))) (Either Either)
   (Both (-> (Test Integer) (-> Integer Boolean : Natural) (Test Natural))) (Both Both)
   (Found (-> (U Integer #f) Any : Integer / Nothing)) (Found Found)
   ;; What is in both vector types is not found, and one of the two will do.
   ((-> Any Boolean : (Vectorof Integer)) (-> (Vectorof Any) Boolean : (Vectorof Integer)))
   (Only (-> Found (Listof (U Integer String #f)) (Listof (U Integer String))))
   ;; Lists has only one variable, and it has to be good for an A and a B together
   ((All (A) (-> (All (B) (-> A B Any)) A Any)) (-> Lists Integer Any))
   ;; A gets into itself, and the first guess, Nothing, happens to be right
   ((All (A) (-> (-> A A) A Any)) (-> (All (A) (-> A (-> A Integer))) Integer Any))
   ;; the first pair does not fit, but what it says about A must not stay
   ((All (A B) (-> (U (Pairof (-> A 1) (Chain A)) (Pairof (-> B 1) (Chain A))) Any))
    (-> (Pairof (-> Symbol 1) (Chain Integer)) Any))
   ((Give (Give Integer)) (-> (Give Integer) String))
   ((Keep (Keep Integer)) (-> 'a (Keep Integer) 'a))))

(ask! #t                                ; every type is inside itself, when it is read once more
 (map (lambda (t) (list t t))
      '((All (A B) (-> (U A B) A)) (All (A) (-> (-> Natural Symbol : A)))
        (All (A) (-> (-> Integer Boolean : A) (Listof Integer) (Listof A)))
        (All (A) (-> (-> (Listof A) Boolean : (Pairof A (Listof A))) A))
        (All (A) (-> (case-> (-> 1) (-> A)) (Vectorof A)))
        (All (A) (-> A (All (B) (-> (U A B) (All (C) (-> (U C B) C)))))))))

(ask! #f
 '((Id (-> Any Integer)) (Id (-> Integer Natural)) (Id (-> Integer Integer Integer))
   ((-> Integer Integer) Id) (Procedure Id) (Any Id) (Id (All (A B) (-> A B)))
   ((All (A) (-> A A A)) (All (A B) (-> A B B)))
   (Lists (-> Integer Symbol (Listof Integer)))
   ((All (A) (-> (Vectorof A) A)) (-> (Vectorof Integer) Natural))
   ((All (A) (-> (Vectorof A) A Void)) (-> (Vectorof Integer) String Void))
   ((All (A) (-> A (Stack A))) (-> Real (Stack Integer)))
   ((All (A) (-> (U A #f) A)) (-> (U Integer #f) Natural))
   ((All (A) (-> (U A #f) A)) (-> (U Integer #f) #f))
   (Find (-> Id (Listof (U Integer #f)) (U String #f)))
   (Filter (-> (-> Natural Boolean) (Listof Integer) (Listof Integer)))    ; it gets a -1
   (Only (-> (-> Any Boolean : Integer) (Listof Any) (Listof Natural)))
   (Only (-> (-> Any Boolean) (Listof Any) (Listof Integer)))
   (Compose (-> (-> Integer String) (-> Symbol Real) (-> Symbol String)))
   (Map (-> Id (Listof Integer) (Listof Natural))) (Map (-> Car (Listof Integer) Any))
   (Map (-> Car (Listof (Pairof Integer String)) (Listof String)))
   (Map-from (-> (Listof Integer) Car Any))
   (Compose (-> First List1 (-> Integer String))) (Compose (-> Car Id (-> Integer Any)))
   ;; after a number it takes numbers only
   (Takes-one Takes-all) ((Takes Integer) Takes-one)
   ;; an A is one value: what gives an A may keep it in a variable before
   ((All (A) (-> (-> A) A)) (-> (-> (Values Integer Integer)) (Values Integer Integer)))
   ;; two stacks, and nobody says that the same is in them
   ((All (A) (-> (Stack A) (Stack A) Integer)) (-> Stack Stack Integer))
   ((Test Integer) (Test Natural))
   (Either (-> (Test Integer) (Test String) (Test (U Integer Symbol))))
   (Both (-> (Test Integer) (-> Natural Boolean : Natural) (Test Natural)))     ; it gets a -1
   (Only (-> Found (Listof (U Integer #f)) (Listof String)))
   ((All (A) (-> (Test A) (Test (Listof A)))) (-> (Test Integer) (Test (Listof Natural))))
   ((All (A) (-> (Test A) (Test (Listof A)))) (-> (-> Any Boolean) (Test (Listof Integer))))
   ;; The guess is that A is B, and it is wrong.  In the last of these the lists come up twice, and
   ;; the second time nobody may believe an answer from the first time that rests on this guess.
   (G1 G2) (P Q) ((Listof P) (Listof Q))
   ((All (A) (-> (U A (Pairof Q 1)) (Listof Q) Any)) (-> (Pairof P 2) (Listof P) Any))
   ;; (define (f k) (k 1) 42) is a (Give (Give Integer)): what it gets never returns
   ((Give (Give Integer)) (-> (-> Integer String) String))
   ((Gives Integer)
    (U '() (Pairof Any (U '() (Pairof Any (U '() (Pairof (-> (-> Integer String) String)
                                                         Any)))))))))

(ask! #f                                ; careful: here a yes would be right
 '((Fold (-> Pair '() (Listof Integer) (Listof Integer)))      ; B would have to contain itself
   ((All (A) (-> (Listof A))) (-> '()))                        ; only () is a list for all types
   ((All (A) (-> (Stack A) Integer)) (-> Stack Integer))       ; each stack is one of something
   ((-> Integer) (-> Nothing Integer))                         ; nobody can call the second one
   ;; an All outside of the first -> or after it means the same here
   ((All (A) (-> (-> A A))) (-> Id))
   ((All (A B) (-> A (-> B A))) (All (A) (-> A (All (B) (-> B A)))))
   ;; the first variable of the union takes everything
   ((All (A B) (-> (U B A) B)) (All (B C) (-> (U B C) B)))
   ;; A would have to be a type of its own for each argument
   ((All (A B) (-> (-> A B) (-> A B))) (-> Id Id))
   ;; the second gives only what is a Symbol and also an 'a or a number
   (Only (-> (Test Symbol) (Listof (U Integer 'a)) (Listof 'a)))))

;; The types of values that are written in a program say what these are.
(test-equal "what one argument has told, after a string" #t
  (let ((names (cons (list 'Tea 'type 0 (type-of-datum "tea")) names)))
    (fits? (parse '(All (A) (-> A String A A)) names)
           (parse '(-> Integer Tea Natural Real) names))))

;; What is left of (Give? Integer) without the #f is a (Give Integer), and has no name.  If this is
;; put into a Give? again, there is an All inside an All, and both come from the same definition.
(define (twice name)
  (define (without-false t names) (minus (parse t names) (type #f)))
  (let ((names (cons (list 'Once 'type 0 (without-false (list name 'Integer) names)) names)))
    (cons (list 'Twice 'type 0 (without-false (list name 'Once) names)) names)))
(define (ask names a b) (fits? (parse a names) (parse b names)))
(test-equal "without its name" '(#t #t #t #t)
  (let ((names (twice 'Give?)))
    (list (ask names 'Once '(Give Integer)) (ask names '(Give Integer) 'Once)
          (ask names 'Twice '(Give (Give Integer))) (ask names '(Give (Give Integer)) 'Twice))))
(test-equal "another one" '(#t #t)
  (let ((names (twice 'Keep?)))
    (list (ask names 'Twice '(Keep (Keep Integer))) (ask names '(Keep (Keep Integer)) 'Twice))))
(test-equal "the inner one has a B of its own" '(#t #f)
  (let ((names (twice 'Give?)))
    (list (ask names 'Twice '(-> (Give Integer) String))
          (ask names 'Twice '(-> (-> Integer String) String)))))

(test-end)
