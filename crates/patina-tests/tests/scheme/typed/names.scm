;; Types with a name, and what `fits?`, `meet`, `minus` and `type-of-datum` say about them.
;;
;; A named type can contain itself, so a question about it can come back to itself, or go on for
;; ever.  Records, and types of which nothing but the name is known, have rules of their own.  And
;; what chapter 2 of PRD/typed/TYPED_DESIGN.md says about its examples is asked here.

(import (scheme base) (scheme cxr) (scheme write) (patina typed types) (srfi 64))

(test-begin "typed names")

(define (text x) (let ((port (open-output-string))) (write x port) (get-output-string port)))

;; Records have no notation of their own yet.  These have one parameter A.  (fields self A) makes
;; the types of the fields, and each of them can be changed or not.
(define (record name changes fields)
  (let ((id (fresh name)) (A (fresh 'A)))
    (define-name! id (list A) (fields (list 'rec id (list 'var A)) (list 'var A)) changes)
    (list name 1 (list 'rec id))))
(define (procedure params result) (list 'fn '() params #f result #f))
(define names
  (define-types
   '((define-type Exp (U Integer (List 'add Exp Exp) (List 'if0 Exp Exp Exp)))
     (define-type (Chain A) (U '() (Pairof A (Chain A))))
     (define-type (Even A) (U '() (Pairof A (Odd A)))) (define-type (Odd A) (Pairof A (Even A)))
     (define-type (Nest A) (U A (Listof (Nest A)))) (define-type (Nest2 A) (U A (Listof (Nest2 A))))
     (define-type Stream (Pairof Integer (Promiseof Stream)))
     (define-type Atom (U Number Boolean Char String Symbol Vector Bytevector Procedure Record Eof
                          Void Port Error Other))
     (define-type (Stack A))            ; nothing but the name is known
     ;; these grow each time when one looks into them
     (define-type (Grow A) (U '() (Pairof A (Grow (Listof A)))))
     (define-type (Grow2 A) (U '() (Pairof A (Grow2 (Listof A)))))
     (define-type (Double A) (U '() (Pairof A (Double (Pairof A A)))))
     (define-type (Double2 A) (U '() (Pairof A (Double2 (Pairof A A))))))
   (append
    (list (record 'box '(#t) (lambda (self A) (list A)))
          (record 'source '(#f) (lambda (self A) (list (procedure '() A))))
          (record 'sink '(#f) (lambda (self A) (list (procedure (list A) 'int))))
          (record 'node '(#f #f) (lambda (self A) (list A (list 'or 'null self))))
          (list 'V 0 (list 'var (fresh 'V))))   ; a type variable: some type, nobody says which
    standard-types)))
(define (type t) (parse t names))

;; ---- Is every value of the first a value of the second?

(define (ask! expected questions)
  (for-each (lambda (q) (test-equal (text q) expected (fits? (type (car q)) (type (cadr q)))))
            questions))

(ask! #t
 '(('tea Symbol) ((List Integer Integer) (Listof Integer)) (Nothing Integer) (Nothing Nothing)
   (5 (U String Integer #f))
   ;; two definitions of one set
   ((Chain Integer) (Listof Integer)) ((Listof Integer) (Chain Integer))
   ((Nest Integer) (Nest2 Integer))
   ;; one of them is larger
   ((Chain Integer) (Listof Real)) ((Even Integer) (Listof Integer))
   ((Odd Integer) (Pairof Any (Listof Any))) ((Nest Integer) (Nest2 (U Integer Symbol)))
   ((List 'add 1 (List 'if0 2 3 4)) Exp) ((Listof (List 'add Natural Exp)) (Listof Exp))
   ((Pairof 1 (Promiseof Stream)) Stream)
   ;; in several together, and in none of them alone
   ((List 'add (U 1 2) Exp) (U (List 'add 1 Exp) (List 'add 2 Exp)))
   ((Pairof (U 'a 'b) (U '() Integer)) (U (Pairof 'a Any) (Pairof 'b '()) (Pairof 'b Integer)))
   ((List (U 'a 'b) (U 'a 'b)) (U (List 'a Any) (List Any 'a) (List 'b 'b)))
   ((Odd (U 'a 'b)) (U (Pairof 'a (Even Symbol)) (Pairof 'b (Even Symbol))))
   (Any (U Atom '() (Pairof Any Any)))
   ;; records: what cannot be changed can only be read
   ((source Integer) (source Any)) ((sink Any) (sink Integer))
   ((node Integer) (node Real)) ((node (node Integer)) (node (node Any)))
   ;; some node: nobody says of what
   ((node Integer) node) (node node) (node (node Any)) ((box Integer) box) ((sink Integer) sink)
   (box Record) ((node Integer) Record)
   ((Stack Integer) (Stack Integer)) ((Stack Integer) Stack) (Stack Any)
   ((Promiseof Integer) (Promiseof Real)) (Promiseof (Promiseof Any))
   (V V) (V Any) (V (U V Integer)) ((Listof V) (Chain V))
   ;; several values at once
   ((Values) (Values)) ((Values 1 'a) (Values Integer Symbol))
   ;; for all types: with the right ones in their place
   ((All (A) (-> A A)) (All (B) (-> B B))) ((All (A B) (-> A B B)) (All (A) (-> A A A)))
   ((All (A) (-> (Listof A) (Listof A))) (-> (Listof Integer) (Listof Any)))
   ((All (A) (-> A * (Listof A))) (-> Integer Symbol (Listof (U Integer Symbol))))
   ((All (A B C) (-> (-> B C) (-> A B) (-> A C)))
    (-> (-> Real String) (-> Symbol Integer) (-> Symbol String)))
   ((All (A B) (-> (-> A B B) B (Listof A) B))
    (-> (-> Integer (Listof Integer) (Listof Integer)) '() (Listof Integer) (Listof Integer)))
   ;; `map` with `car`: both are for all types
   ((All (A B) (-> (-> A B) (Listof A) (Listof B)))
    (-> (All (C D) (-> (Pairof C D) C)) (Listof (Pairof Integer String)) (Listof Integer)))))

(ask! #f
 '(((Chain Integer) (Listof String)) ((Listof Integer) (Even Integer))
   ((Even Integer) (Odd Integer)) ((Nest (U Integer Symbol)) (Nest2 Integer))
   ((List 'add 1 (List 'mul 2 3)) Exp) ((List 'add 1) Exp) (Any (U Atom '()))
   ((List 'add (U 1 3) Exp) (U (List 'add 1 Exp) (List 'add 2 Exp)))
   ((List (U 'a 'b) (U 'a 'b)) (U (List 'a Any) (List Any 'a)))
   ((source Any) (source Integer)) ((sink Integer) (sink Any))  ; it may get a string
   ((node Any) (node Integer)) ((box Integer) (box Real)) ((box Real) (box Integer))
   (node (node Integer)) (source (source Integer)) (sink (sink Any)) (box (box Any)) (Record box)
   ((Stack Integer) (Stack Real)) ((Stack Real) (Stack Integer)) ((Stack Integer) Integer)
   (Stack (Stack Integer)) (Any Stack)
   ((Promiseof Real) (Promiseof Integer)) (Promiseof (Promiseof Integer))
   (V Integer) (Integer V) ((Listof Any) (Listof V))
   ((Values Integer Integer) Any) ((Values 1 2) (Values Integer)) (Integer (Values Integer))
   ((All (A) (-> A A)) (All (A B) (-> A B))) ((All (A) (-> A A A)) (All (A B) (-> A B B)))
   ((-> Integer Integer) (All (A) (-> A A)))
   ((All (A) (-> A * (Listof A))) (-> Integer Symbol (Listof Integer)))
   ((All (A B C) (-> (-> B C) (-> A B) (-> A C)))
    (-> (-> Integer String) (-> Symbol Real) (-> Symbol String)))
   ((All (A B) (-> (-> A B) (Listof A) (Listof B)))
    (-> (All (C D) (-> (Pairof C D) C)) (Listof (Pairof Integer String)) (Listof String)))))

;; These questions have no end, because the types grow with each step.  After many steps the library
;; says no, whatever the right answer is.
(ask! #t '(((Grow Integer) (Grow Integer))))    ; (this one ends at once)
(ask! #f '(((Grow Integer) (Grow2 Integer)) ((Double Integer) (Double Real))))
(test-equal "the next question is a new one" #t (fits? (type '(Chain Integer)) (type '(Listof Any))))

;; ---- What is in both, and what is in the first and not in the second

(for-each
 (lambda (l)
   (let ((a (type (car l))) (b (type (cadr l))))
     (test-equal (text (list (car l) (cadr l)))
       (cddr l) (list (show (meet a b)) (show (minus a b))))))
 '((Exp Integer    Integer (U (List 'add Exp Exp) (List 'if0 Exp Exp Exp)))
   (Exp (Pairof 'add Any)    (List 'add Exp Exp) (U Integer (List 'if0 Exp Exp Exp)))
   (Exp (Listof Any)    (U (List 'add Exp Exp) (List 'if0 Exp Exp Exp)) Integer)
   ((Chain Integer) '()    '() (Pairof Integer (Chain Integer)))
   ((Chain Any) (Listof Symbol)    (Listof Symbol) (Pairof Any (Chain Any)))
   ((Pairof (U 'a 'b) Integer) (Pairof 'a Real)    (Pairof 'a Integer) (Pairof 'b Integer))
   ((Pairof 'a (U Integer String)) (Pairof Any String)    (Pairof 'a String) (Pairof 'a Integer))
   ((Listof (U Integer String)) (Listof (U String Symbol))
    (Listof String) (Pairof (U Integer String) (Listof (U Integer String))))
   ((Pairof Any (Pairof Any Any)) (Pairof Integer Integer)    Nothing (Pairof Any (Pairof Any Any)))
   ((node Real) (node Integer)    (node Integer) (node Real))
   ((node Integer) (box Integer)    Nothing (node Integer))
   (node (node Integer)    (node Integer) node)
   ((U V Integer) V    V Integer) (V Integer    Integer V)
   ((Values Integer Real) (Values Real Integer)    (Values Integer Integer) (Values Integer Real))
   ((Values Integer) (Values Integer Integer)    Nothing (Values Integer))
   ((Values Integer 'a) (Values Integer 'b)    Nothing (Values Integer 'a))
   ;; Nobody knows what a Stack is made of: it may be a number.
   ((Stack Integer) Integer    (Stack Integer) (Stack Integer))
   (Integer (Stack Integer)    (Stack Integer) Integer)
   ;; Nor what (if #f #f) gives.  R7RS says that it can be anything.
   (Void Boolean    Boolean Void) (Boolean Void    Boolean Boolean)
   ;; On chibi a promise is a pair, and R7RS allows that it is a procedure.  But no string.
   ((Promiseof Integer) (Pairof Any Any)    (Promiseof Integer) (Promiseof Integer))
   ((Pairof Any Any) (Promiseof Integer)    (Promiseof Integer) (Pairof Any Any))
   ((Promiseof Integer) Procedure    (Promiseof Integer) (Promiseof Integer))
   ((Promiseof Integer) String    Nothing (Promiseof Integer))
   (String (Promiseof Integer)    Nothing String)
   ;; without an end, as above
   ((Grow Integer) (Grow2 Integer)
    (Grow Integer) (Pairof Integer (Grow (Listof Integer))))))

;; ---- The type of a value that is written in a program

(for-each
 (lambda (l) (test-equal (text (car l)) (cadr l) (show (type-of-datum (car l)))))
 '((7 7) (-7 -7) (1/2 Fraction) (0.5 Float) (tea 'tea) ("tea" "tea") (#\t Char) (#t #t) (() '())
   ((1 . a) (Pairof 1 'a)) ((1 2 "x") (List 1 2 "x")) (((a) #f) (List (List 'a) #f))
   (#u8(1 2) Bytevector)
   ;; another value can be written into a vector
   (#(1 2) (Vectorof Integer)) (#(1 a) (Vectorof (U Integer Symbol))) (#(#f) (Vectorof Boolean))
   (#("x" 1/2) (Vectorof (U String Fraction))) (#((1) 2) (Vectorof (U (List 1) Integer)))
   ;; of a long list only what the elements have in common
   ((1 2 3 4 5 6 7 8) (List 1 2 3 4 5 6 7 8))
   ((1 2 3 4 5 6 7 8 9) (Pairof Natural (Listof Natural)))
   ((a 1 b 2 a 3 b -4 a) (Pairof (U 'a 'b Integer) (Listof (U 'a 'b Integer))))
   (((add 1 2) (add 3 4) (neg 5) (neg 6) (add 7 8) (neg 9) (neg 0) (neg 1) (neg 2))
    (Pairof (U (List 'add Natural Natural) (List 'neg Natural))
            (Listof (U (List 'add Natural Natural) (List 'neg Natural)))))))
(test-equal "'(1 2 \"x\")" #f (fits? (type-of-datum '(1 2 "x")) (type '(Listof Integer))))
(test-equal "3.0" #f (fits? (type-of-datum 3.0) (type 'Integer)))
(test-equal "\"tea\"" '(#t #f)
  (map (lambda (t) (fits? (type-of-datum "tea") (type t))) '(String Symbol)))
(test-equal "#()" '(#t #t)              ; there is no place for a wrong value in it
  (map (lambda (t) (fits? (type-of-datum '#()) (type t))) '((Vectorof Integer) (Vectorof String))))

(define (table n)                       ; ((s1 1 "1") (s2 2 "2") ...)
  (let next ((n n) (rows '()))
    (if (= n 0) rows
        (let ((digits (number->string n)))
          (next (- n 1)
                (cons (list (string->symbol (string-append "s" digits)) n digits) rows))))))
(test-equal "a long table with many names" '(Pairof (List Symbol Natural String)
                                                    (Listof (List Symbol Natural String)))
  (show (type-of-datum (table 1000))))
(define (circle)                        ; #0=(1 2 . #0#)
  (let ((l (list 1 2))) (set-cdr! (cdr l) l) l))
(define (knot)                          ; #0=(#0# 2 3 4 5 6 7 8 9)
  (let ((l (list 1 2 3 4 5 6 7 8 9))) (set-car! l l) l))
(for-each
 (lambda (l) (test-equal (text (cddr l)) (car l) (fits? (type-of-datum (cadr l)) (type (caddr l)))))
 (list (list #t (circle) '(Pairof 1 (Pairof 2 (Pairof 1 Any)))) (list #f (circle) '(Listof Integer))
       (list #t (knot) '(Pairof Any (Listof Any)))))

(test-end)
