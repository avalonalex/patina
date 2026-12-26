;; Types with a name, and what `fits?`, `meet` and `minus` say about them.
;;
;; A named type can contain itself, so a question about it can come back to itself.  Types of which
;; nothing but the name is known have rules of their own, and so have promises, and several values
;; at once.  What chapter 2 of PRD/typed/TYPED_DESIGN.md says about its examples is asked here too.

(import (scheme base) (scheme write) (patina typed types) (srfi 64))

(test-begin "typed names")

(define (text x) (let ((port (open-output-string))) (write x port) (get-output-string port)))

(define names
  (define-types
   '((define-type Exp (U Integer (List 'add Exp Exp) (List 'if0 Exp Exp Exp)))
     (define-type (Chain A) (U '() (Pairof A (Chain A))))
     (define-type (Even A) (U '() (Pairof A (Odd A)))) (define-type (Odd A) (Pairof A (Even A)))
     (define-type (Nest A) (U A (Listof (Nest A)))) (define-type (Nest2 A) (U A (Listof (Nest2 A))))
     (define-type Stream (Pairof Integer (Promiseof Stream)))
     (define-type (One A) (List A)) (define-type (Maybe A) (U 5 (List (U A #f))))
     (define-type (Lists A) (U 5 (List (Listof A))))
     ;; no Left is a Right, but () and nothing else is a list of both
     (define-type Left (Pairof (Listof Left) Integer))
     (define-type Right (Pairof (Listof Right) String))
     ;; symbols that the library uses itself
     (define-type (Tagged A) (U (List 'var A) (List 'fn A) (List 'or A) (List 'use A)))
     (define-type (Apply A) (All (B) (-> (-> A B) (Listof B))))
     (define-type Atom (U Number Boolean Char String Symbol Vector Bytevector Procedure Record Eof
                          Void Port Error Other))
     (define-type (Stack A)))           ; nothing but the name is known
   (cons (list 'V 'type 0 (list 'var (fresh 'V)))     ; a type variable: some type, nobody says which
         standard-types)))
(define (type t) (parse t names))

;; ---- Is every value of the first a value of the second?

(define (ask! expected questions)
  (for-each (lambda (q) (test-equal (text q) expected (fits? (type (car q)) (type (cadr q)))))
            questions))

(ask! #t
 '(('tea Symbol) ((List Integer Integer) (Listof Integer)) (Nothing Integer) (Nothing Nothing)
   (5 (U String Integer #f)) (0 Natural) (0 Byte) (255 Byte) (Byte Natural) (Natural Integer)
   ;; two definitions of one set
   ((Chain Integer) (Listof Integer)) ((Listof Integer) (Chain Integer))
   ((Nest Integer) (Nest2 Integer)) ((One Integer) (List Integer))
   ((Parameterof (Chain Integer)) (Parameterof (Listof Integer)))
   ;; one of them is larger
   ((Chain Integer) (Listof Real)) ((Even Integer) (Listof Integer))
   ((Odd Integer) (Pairof Any (Listof Any))) ((Nest Integer) (Nest2 (U Integer Symbol)))
   ((List 'add 1 (List 'if0 2 3 4)) Exp) ((Listof (List 'add Natural Exp)) (Listof Exp))
   ((Tagged 1) (Tagged Integer)) ((Tagged Integer) (List Symbol Integer))
   ((Apply Natural) (Apply Integer)) ((Apply Integer) (-> (-> Integer Symbol) (Listof Symbol)))
   ;; there is nothing in it
   ((One Nothing) Nothing) ((One Nothing) Integer)
   ((Pairof Boolean (Odd Nothing)) (U (Pairof #t (Odd Nothing)) (Pairof #f (Odd Nothing))))
   ;; in several together, and in none of them alone
   ((List 'add (U 1 2) Exp) (U (List 'add 1 Exp) (List 'add 2 Exp)))
   ((Pairof (U 1 'a) Real) (U (Pairof Integer Real) (Pairof 'a Real)))
   ((Pairof Boolean 1) (U Void (Pairof #t 1) (Pairof #f 1)))
   ((Pairof (U 'a 'b) (U '() Integer)) (U (Pairof 'a Any) (Pairof 'b '()) (Pairof 'b Integer)))
   ((Pairof Any (U 'a 'b)) (U (Pairof Any 'a) (Pairof Any 'b)))
   ((List (U 'a 'b) (U 'a 'b)) (U (List 'a Any) (List Any 'a) (List 'b 'b)))
   ((List Boolean Boolean Boolean)
    (U (List #f #f #f) (List #t Any Any) (List Any #t Any) (List Any Any #t)))
   ((Pairof Any Any)
    (U (Pairof (Pairof Any Any) Any) (Pairof Any (Pairof Any Any)) (Pairof Atom '())
       (Pairof '() '()) (Pairof (U Atom '()) Atom)))
   ((Odd (U 'a 'b)) (U (Pairof 'a (Even Symbol)) (Pairof 'b (Even Symbol))))
   (Any (U Atom '() (Pairof Any Any)))
   ((Stack Integer) (Stack Integer)) ((Stack Integer) Stack) (Stack Stack) (Stack Any)
   ;; what is in a promise can only be read
   ((Promiseof Integer) (Promiseof Real)) (Promiseof (Promiseof Any))
   ((Pairof 1 (Promiseof Stream)) Stream) (Stream (Pairof Any Promiseof))
   (V V) (V Any) (V (U V Integer)) ((Listof V) (Chain V)) ((U V Integer) (U Real V))
   ;; several values at once
   ((Values) (Values)) ((Values 1 'a) (Values Integer Symbol))
   ((Values 1 'a) (U Any (Values 1 'a))) (Integer (U (Values 1 'a) Any))))

(ask! #f
 '((-1 Natural) (-1 Byte) (256 Byte) (Natural Byte) (Integer Natural)
   ((Chain Integer) (Listof String)) ((Listof Integer) (Even Integer))
   ((Even Integer) (Odd Integer)) ((Nest (U Integer Symbol)) (Nest2 Integer))
   ((Parameterof (Chain Integer)) (Parameterof (Listof Real)))
   ((case-> (-> Integer Integer)) (Parameterof (-> Integer Integer)))
   ((List 'add 1 (List 'mul 2 3)) Exp) ((List 'add 1) Exp) (Any (U Atom '()))
   ((Tagged Integer) (Tagged 1)) ((Apply Integer) (Apply Natural)) ((One Integer) Nothing)
   ((List 'add (U 1 3) Exp) (U (List 'add 1 Exp) (List 'add 2 Exp)))
   ((List (U 'a 'b) (U 'a 'b)) (U (List 'a Any) (List Any 'a)))
   ((List Boolean Boolean Boolean) (U (List #f #f #f) (List #t Any Any) (List Any #t Any)))
   (Void (U (Pairof #t 1) (Pairof #f 1)))
   ;; Is a Left a Right?  On the way there every (Listof Left) seems to be a (Listof Right), because
   ;; this is what is being asked.  Then the answer is no, and that has to be forgotten.
   ((Pairof Left (Listof Left)) (U (Pairof Right Any) (Pairof Any (Listof Right))))
   ((Stack Integer) (Stack Real)) ((Stack Real) (Stack Integer)) ((Stack Integer) Integer)
   (Stack (Stack Integer)) (Any Stack)
   ((Promiseof Real) (Promiseof Integer)) (Promiseof (Promiseof Integer))
   (V Integer) (Integer V) ((Listof Any) (Listof V))
   ((Values Integer Integer) Any) ((Values 1 2) (Values Integer)) (Integer (Values Integer))
   ((U Any (Values 1 'a)) Any) ((-> (U Any (Values 1 'a))) (-> Any))))

;; The questions of chapter 2 of the course.  There (Pairof Boolean Boolean) without (Pairof #t #t)
;; has an exact answer, which the library does not find; but it knows when it sees it.
(let ((t (type '(U Integer String #f))))
  (test-equal "chapter 2" '(#f String (U Integer #f) (U Integer String #f Float) #t)
    (list (fits? t (type 'Number)) (show (meet t (type 'String))) (show (minus t (type 'String)))
          (show (join t (type 'Float)))
          (fits? (type '(Pairof Boolean Integer))
                 (type '(U (Pairof #t Integer) (Pairof #f Integer)))))))
(let ((both (type '(Pairof Boolean Boolean))) (one (type '(Pairof #t #t)))
      (exact (type '(U (Pairof #f Boolean) (Pairof #t #f)))))
  (test-equal "the exact answer" '(#t #t Nothing)
    (list (fits? both (join exact one)) (fits? (join exact one) both) (show (meet exact one)))))

;; ---- What is in both, and what is in the first and not in the second

(for-each
 (lambda (l)
   (let ((a (type (car l))) (b (type (cadr l))))
     (test-equal (text (list (car l) (cadr l)))
       (cddr l) (list (show (meet a b)) (show (minus a b))))))
 '((Exp Integer    Integer (U (List 'add Exp Exp) (List 'if0 Exp Exp Exp)))
   (Exp (Pairof 'add Any)    (List 'add Exp Exp) (U Integer (List 'if0 Exp Exp Exp)))
   (Exp (Listof Any)    (U (List 'add Exp Exp) (List 'if0 Exp Exp Exp)) Integer)
   (Exp String    Nothing Exp) ((Chain Integer) (Listof Real)    (Chain Integer) Nothing)
   ((Chain Integer) '()    '() (Pairof Integer (Chain Integer)))
   ((Chain Any) (Listof Symbol)    (Listof Symbol) (Pairof Any (Chain Any)))
   ((Maybe (U Integer #f)) Integer    5 (List (U Integer #f)))
   ((Lists Nothing) Integer    5 (List '()))
   ;; what stays as it is keeps its name
   ((U Exp #f) #f    #f Exp) ((U 'none (Chain Integer)) Symbol    'none (Chain Integer))
   ((U Exp (Chain Integer)) '()    '() (U Exp (Pairof Integer (Chain Integer))))
   ((U Exp String Symbol) (U String (Listof Any))
    (U (List 'add Exp Exp) (List 'if0 Exp Exp Exp) String) (U Integer Symbol))
   ((U #f (Pairof 1 (Chain Integer))) (U 'x (Pairof 1 (Listof Integer)))
    (Pairof 1 (Chain Integer)) #f)
   ((Pairof (U 'a 'b) Integer) (Pairof 'a Real)    (Pairof 'a Integer) (Pairof 'b Integer))
   (Symbol (U 'x Integer 'y)    (U 'x 'y) Symbol)
   ;; what is left of the first pair is a part of the second one
   ((U (Pairof 1 (U 'a 'b)) (Pairof Integer 'a)) (Pairof 1 'b)    (Pairof 1 'b) (Pairof Integer 'a))
   ((Pairof 'a (U Integer String)) (Pairof Any String)    (Pairof 'a String) (Pairof 'a Integer))
   ((Listof (U Integer String)) (Listof (U String Symbol))
    (Listof String) (Pairof (U Integer String) (Listof (U Integer String))))
   ((Pairof Any (Pairof Any Any)) (Pairof Integer Integer)    Nothing (Pairof Any (Pairof Any Any)))
   ((U V Integer) V    V Integer) (V Integer    Integer V) (Integer V    V Integer)
   (V (Values Integer Integer)    Nothing V)
   ((Values Integer Real) (Values Real Integer)    (Values Integer Integer) (Values Integer Real))
   ((Values Integer) (Values Integer Integer)    Nothing (Values Integer))
   ((Values Integer 'a) (Values Integer 'b)    Nothing (Values Integer 'a))
   ((Values Integer Integer) Any    Nothing (Values Integer Integer))
   ;; Nobody knows what a Stack is made of: it may be a number.
   ((Stack Integer) Integer    (Stack Integer) (Stack Integer))
   (Integer (Stack Integer)    (Stack Integer) Integer)
   ;; Nor what (if #f #f) gives.  R7RS says that it can be anything.
   (Void Boolean    Boolean Void) (Boolean Void    Boolean Boolean)
   ;; On chibi a promise is a pair, and R7RS allows that it is a procedure.  But no string.
   ((Promiseof Integer) (Pairof Any Any)    (Promiseof Integer) (Promiseof Integer))
   ((Pairof Any Any) (Promiseof Integer)    (Promiseof Integer) (Pairof Any Any))
   ((Promiseof Integer) Procedure    (Promiseof Integer) (Promiseof Integer))
   ((Promiseof Integer) (U Procedure (Promiseof 'a))    (Promiseof Integer) (Promiseof Integer))
   ((Promiseof Integer) String    Nothing (Promiseof Integer))
   (String (Promiseof Integer)    Nothing String)
   ((Promiseof Integer) (U 7 'a #f)    Nothing (Promiseof Integer))
   ;; Where the exact answer has no end, or is no type here, or is not found, it is larger.
   ((Chain (U Integer String)) (Chain (U String Symbol))
    (U '() (Pairof String (U '() (Pairof String (U '() (Pairof String
           (Chain (U Integer String))))))))
    (Pairof (U Integer String) (Chain (U Integer String))))
   ((Pairof Boolean Boolean) (Pairof #t #t)    (Pairof #t #t) (Pairof Boolean Boolean))))

(test-end)
