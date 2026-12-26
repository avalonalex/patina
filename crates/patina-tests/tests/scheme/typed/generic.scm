;; Procedures for all types: when is an (All (A) (-> A A)) good enough for an (-> Integer Integer)?
;;
;; The library looks for types that can stand for the variables, and then asks its question again
;; with these in their place.  So it can say "no" where the right types would have done, but a "yes"
;; does not depend on how they were found.  The answers here are written by hand.  procedures.scm
;; has a few types of this kind too, and holds them against real procedures.

(import (scheme base) (scheme write) (patina typed types) (srfi 64))

(test-begin "typed generic")

(define (text x) (let ((port (open-output-string))) (write x port) (get-output-string port)))

;; What well-known procedures are for all types.  Find takes the first with a true answer.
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
     (define-type (Test A) (-> Any Boolean : A))
     (define-type (Stack A))            ; nothing but the name is known
     ;; takes something of any type, again and again; or only of the type that came first
     (define-type Takes-all (All (A) (-> A Takes-all)))
     (define-type (Takes A) (-> A (Takes A))) (define-type Takes-one (All (A) (-> A (Takes A)))))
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
   ((Test Integer) (-> Any Boolean : Integer)) ((-> Any Boolean : Integer) (Test Integer))))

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
   ((Test Integer) (Test Natural))))

(ask! #f                                ; careful: here a yes would be right
 '((Fold (-> Pair '() (Listof Integer) (Listof Integer)))      ; B would have to contain itself
   ((All (A) (-> (Listof A))) (-> '()))                        ; only () is a list for all types
   ((All (A) (-> (Stack A) Integer)) (-> Stack Integer))       ; each stack is one of something
   ((-> Integer) (-> Nothing Integer))                         ; nobody can call the second one
   ;; an All outside of the first -> or after it means the same here
   ((All (A) (-> (-> A A))) (-> Id))
   ((All (A B) (-> A (-> B A))) (All (A) (-> A (All (B) (-> B A)))))))

(test-end)
