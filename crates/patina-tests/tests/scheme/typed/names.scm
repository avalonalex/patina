;; Types with a name, and questions about them: `fits?` and its relatives of `(patina typed types)`.
;;
;; A named type can contain itself, so a question about it can come back to itself, or go on for
;; ever.  Records and types of which nothing but the name is known have rules of their own.  And
;; what chapter 2 of PRD/typed/TYPED_DESIGN.md says about its examples is asked here.

(import (scheme base) (scheme write) (patina typed types) (srfi 64))

(test-begin "typed names")

(define (text x) (let ((port (open-output-string))) (write x port) (get-output-string port)))

;; Records have no notation of their own yet.  A field is a type, and can be changed or not.
(define (record name fields changes)    ; one with a parameter; (fields A) makes the types of the fields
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
     (define-type (Stack A))            ; nothing but the name is known
     ;; these grow each time when one looks into them
     (define-type (Grow A) (U '() (Pairof A (Grow (Listof A)))))
     (define-type (Grow2 A) (U '() (Pairof A (Grow2 (Listof A)))))
     (define-type (Double A) (U '() (Pairof A (Double (Pairof A A)))))
     (define-type (Double2 A) (U '() (Pairof A (Double2 (Pairof A A))))))
   (append
    (list (record 'box (lambda (self A) (list A)) '(#t))
          (record 'source (lambda (self A) (list (procedure '() A))) '(#f))
          (record 'sink (lambda (self A) (list (procedure (list A) 'int))) '(#f))
          (record 'node (lambda (self A) (list A (list 'or 'null self))) '(#f #f))
          (record 'growing (lambda (self A) (list A (list 'or 'null (list 'rec (cadr self) (list 'vec A)))))
                  '(#f #f)))
    standard-types)))
(define (type t) (parse t names))

;; ---- Is every value of the first a value of the second?

(define (ask! questions expected)
  (for-each (lambda (q) (test-equal (text q) expected (fits? (type (car q)) (type (cadr q)))))
            questions))

(ask! '(('tea Symbol) ((List Integer Integer) (Listof Integer)) (Nothing Integer) (Nothing Nothing)
        (5 (U String Integer #f))
        ;; two definitions of one set
        ((Chain Integer) (Listof Integer)) ((Listof Integer) (Chain Integer))
        ((Nest Integer) (Nest2 Integer)) ((Even Integer) (Listof Integer))
        ;; one is larger
        ((Chain Integer) (Listof Real)) ((Odd Integer) (Pairof Any (Listof Any)))
        ((Nest Integer) (Nest2 (U Integer Symbol)))
        ((List 'add 1 (List 'if0 2 3 4)) Exp) ((Listof (List 'add Natural Exp)) (Listof Exp))
        ((Pairof 1 (Promiseof Stream)) Stream)
        ;; a pair of a union is a union of pairs
        ((List 'add (U 1 2) Exp) (U (List 'add 1 Exp) (List 'add 2 Exp)))
        ((Pairof (U 'a 'b) (U '() Integer)) (U (Pairof 'a Any) (Pairof 'b '()) (Pairof 'b Integer)))
        ;; what is written there is never changed
        ((source Integer) (source Any)) ((sink Any) (sink Integer))
        ((node Integer) (node Real)) ((node (node Integer)) (node (node Any)))
        ;; some node, some sink: nobody says of what
        ((node Integer) node) (node node) (node (node Any)) ((sink Integer) sink) ((box Integer) box)
        (box Record) ((node Integer) Record)
        ((Stack Integer) (Stack Integer)) ((Stack Integer) Stack) (Stack Any)
        ((Promiseof Integer) (Promiseof Real)) (Promiseof (Promiseof Any)))
      #t)

(test-end)
