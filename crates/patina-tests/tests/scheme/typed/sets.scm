;; The types of `(patina typed types)`, held against real values.
;;
;; A type is a set of values.  So what the library says about two types can be found out
;; without it: try every value of a small world.  This is done for every pair of the types
;; below.  Is a inside b?  What is in both, what in one or the other, what in a and not in b?
;;
;; An answer may be more careful than the values are.  "No" is always allowed, and what is
;; in both, or left, may be more than it has to be.  But never less: a checker would believe
;; it.  Where `fits?` and `meet` are careful is at the end, with the reasons, and also which
;; types `minus` can take away exactly.
;;
;; What a type means is written down here once more, from chapters 2 and 19 of
;; PRD/typed/TYPED_DESIGN.md, and nothing of it comes from the library.  procedures.scm
;; does the same for what one has to call to know what it is.

(import (scheme base) (scheme complex) (scheme cxr) (scheme eval) (scheme write)
        (patina typed types) (srfi 64) (srfi 151))

(test-begin "typed sets")

(define (any? p l) (and (pair? l) (or (p (car l)) (any? p (cdr l)))))
(define (every? p l) (or (null? l) (and (p (car l)) (every? p (cdr l)))))

;; ---- The values

(define-record-type point (make-point x y) point? (x point-x) (y point-y))
(define-record-type slot (make-slot content) slot? (content slot-content set-slot-content!))
(define (world-with make-point make-slot)
  (append
    '(0 1 2 -1 255 256 1/2 0.5 #t #f a b c "tea" #\a ()
      (0) (1) (1 2) (0 1 2) (1/2) (0.5) (a) (a b) (#f) ("tea") (()) (() ()) (1 a)
      (a . 1) (b . 2) (a . "tea") (b . "tea") (1 . 2) (1 . a) (#f . 1) (() . a)
      ((1)) ((1) (a)) ((a) b) (1 (2 (a))) ((() ()) ())
      #() #(1) #(1/2) #(a) #(1 a) #((1)))
    (list (make-rectangular 0 1) (make-point 0 1) (make-point 'a 1/2)
          (make-slot 1) (make-slot 1/2) (make-slot 'a) (list (make-slot 1)) (cons (make-slot 'a) 1)
          car (eof-object) (bytevector 1 2)
          (guard (e (#t e)) (error "an error object")))))
(define world (world-with make-point make-slot))

;; ---- What the types mean

(define definitions
  '((define-type Tree (U '() (Pairof Tree Tree)))
    (define-type (Nest A) (U A (Listof (Nest A))))
    (define-type (Chain A) (U '() (Pairof A (Chain A))))
    (define-type (Even A) (U '() (Pairof A (Odd A))))
    (define-type (Odd A) (Pairof A (Even A)))))
(define (whole? v) (and (number? v) (exact? v) (integer? v)))
(define kinds
  (list (cons 'Integer whole?) (cons 'Natural (lambda (v) (and (whole? v) (<= 0 v))))
        (cons 'Byte (lambda (v) (and (whole? v) (<= 0 v 255))))
        (cons 'Fraction (lambda (v) (and (real? v) (exact? v) (not (integer? v)))))
        (cons 'Rational (lambda (v) (and (real? v) (exact? v))))
        (cons 'Float (lambda (v) (and (real? v) (inexact? v))))
        (cons 'Real real?) (cons 'Complex (lambda (v) (and (number? v) (not (real? v)))))
        (cons 'Number number?) (cons 'Boolean boolean?) (cons 'Char char?) (cons 'String string?)
        (cons 'Symbol symbol?) (cons 'Bytevector bytevector?) (cons 'Eof eof-object?)
        (cons 'Error error-object?) (cons 'Vector vector?) (cons 'Procedure procedure?)
        (cons 'Record (lambda (v) (or (point? v) (slot? v)))) (cons 'point point?)
        (cons 'slot slot?) (cons 'Any (lambda (v) #t)) (cons 'Nothing (lambda (v) #f))
        ;; there is a type for each value of this world, so nothing is left for these
        (cons 'Port (lambda (v) #f)) (cons 'Void (lambda (v) #f)) (cons 'Other (lambda (v) #f))))
(define (definition t)                  ; of Tree or (Chain Integer): the type that it stands for
  (define (replace what with t)
    (cond ((pair? t) (cons (replace what with (car t)) (replace what with (cdr t))))
          ((eq? t what) with) (else t)))
  (let next ((ds definitions))
    (cond ((null? ds) #f)
          ((eq? t (cadar ds)) (caddar ds))
          ((and (pair? t) (pair? (cadar ds)) (eq? (car t) (car (cadar ds))))
           (replace (cadr (cadar ds)) (cadr t) (caddar ds)))
          (else (next (cdr ds))))))
(define (in? v t)
  (define (all-in? vs t) (every? (lambda (v) (in? v t)) vs))
  (cond ((assq t kinds) => (lambda (kind) ((cdr kind) v)))
        ((definition t) => (lambda (t) (in? v t)))
        ((not (pair? t)) (equal? v t))
        (else
         (case (car t)
           ((quote) (eqv? v (cadr t)))
           ((U) (any? (lambda (t) (in? v t)) (cdr t)))
           ((Pairof) (and (pair? v) (in? (car v) (cadr t)) (in? (cdr v) (caddr t))))
           ((List) (if (null? (cdr t)) (null? v)
                       (and (pair? v) (in? (car v) (cadr t)) (in? (cdr v) (cons 'List (cddr t))))))
           ((Listof) (and (list? v) (all-in? v (cadr t))))
           ((Vectorof) (and (vector? v) (all-in? (vector->list v) (cadr t))))
           ((slot) (and (slot? v) (in? (slot-content v) (cadr t))))
           (else (error "this test does not know the type" t))))))
(define known '())                      ; type -> a number, with one bit for each value in it
(define (values-in t)
  (cond ((and (pair? t) (eq? (car t) 'U)) (apply bitwise-ior 0 (map values-in (cdr t))))
        ((assoc t known) => cdr)
        (else
         (let next ((vs world) (bit 1) (set 0))
           (if (pair? vs) (next (cdr vs) (* 2 bit) (if (in? (car vs) t) (+ set bit) set))
               (begin (set! known (cons (cons t set) known)) set))))))

;; ---- The types, for the library

(define names                           ; a record type has no notation of its own yet
  (let ((point (fresh 'point)) (slot (fresh 'slot)) (A (fresh 'A)))
    (define-name! point '() '(any any) '(#f #f))        ; its parameters, fields, can they change?
    (define-name! slot (list A) (list (list 'var A)) '(#t))
    (define-types definitions
      (append (list (list 'point 'type 0 (list 'rec point)) (list 'slot 'type 1 (list 'rec slot)))
              standard-types))))
(define types                           ; each with the type of the library, and with its set
  (map (lambda (t) (list t (parse t names) (values-in t)))
       '(Any Nothing Integer Natural Byte Fraction Float Real Number Boolean #t #f
         'a 1 Symbol String '() Vector Procedure Record
         (U 1 2) (U 'a 'b) (U #f Integer) (U Symbol Boolean) (U '() Integer) (U 'a Natural)
         (Pairof Any Any) (Pairof Integer Integer) (Pairof Real '()) (Pairof 'a Any)
         (Pairof (U 'a 'b) Integer) (U (Pairof 'a Integer) (Pairof 'b Integer))
         (U (Pairof 'a Integer) (Pairof 'b String)) (U '() (Pairof Integer Any))
         (Pairof Any (Listof Any))
         (Listof Integer) (Listof Any) (Listof (U Integer Symbol)) (Listof (Listof Integer))
         (List Integer) (List Any Any) (List Natural Symbol)
         Tree (Nest Integer) (Nest (U Symbol '())) (Chain Integer) (Even Integer) (Odd Integer)
         (Vectorof Integer) (Vectorof Real) (Vectorof Any) (Vectorof (U Integer Symbol))
         point (slot Integer) (slot Real) (slot Any) slot (U slot '()) (Pairof slot Any)
         (U point (slot Integer)))))

;; ---- Every pair

(define careful '())                    ; a "no" that no value of this world explains
(define larger-meet '())                ; where the answer is more than it has to be
(define larger-minus '())
;; (bitwise-andc2 would do this.  But that of chibi 0.12 is wrong for some numbers of 64 bits.)
(define (without as bs) (- as (bitwise-and as bs)))
(define (inside? as bs) (= 0 (without as bs)))
(define (mistakes a b)                  ; the questions about a and b with a wrong answer
  (define-values (ta tb va vb) (values (cadr a) (cadr b) (caddr a) (caddr b)))
  (define pair (list (car a) (car b)))
  (define (of what exact right? t)
    (if (right? exact (values-in (show t))) '() (list (list what (car a) (car b) (show t)))))
  (let ((yes (fits? ta tb)) (both (meet ta tb)) (left (minus ta tb)))
    (if (and (inside? va vb) (not yes)) (set! careful (cons pair careful)))
    (if (not (= (bitwise-and va vb) (values-in (show both))))
        (set! larger-meet (cons pair larger-meet)))
    (if (not (= (without va vb) (values-in (show left))))
        (set! larger-minus (cons pair larger-minus)))
    (append (if (and yes (not (inside? va vb))) (list (cons 'inside pair)) '())
            (of 'both (bitwise-and va vb) inside? both)
            (of 'left (without va vb) inside? left)
            (of 'either (bitwise-ior va vb) = (join ta tb)))))
(define (text x) (let ((port (open-output-string))) (write x port) (get-output-string port)))
(for-each
 (lambda (a)
   (test-equal (text (car a)) '() (apply append (map (lambda (b) (mistakes a b)) types))))
 types)

(test-equal "each value that can be written in a program is in its own type" '()
  (let next ((vs world))
    (define (written? v)
      (cond ((pair? v) (and (written? (car v)) (written? (cdr v))))
            ((vector? v) (written? (vector->list v)))
            (else (not (or (point? v) (slot? v) (procedure? v) (eof-object? v)
                           (error-object? v))))))
    (cond ((null? vs) '())
          ((or (not (written? (car vs))) (in? (car vs) (show (type-of-datum (car vs)))))
           (next (cdr vs)))
          (else (cons (car vs) (next (cdr vs)))))))

;; ---- Where the library is careful

;; Every (vector 1 2) is a vector of reals.  But who has it as a vector of reals may write 1/2
;; into it, and somebody else still takes it for a vector of integers.  That is the only reason
;; for a "no" here.  (And nobody knows what may be written into a Vector, which is any vector.)
(test-equal "a no for what can be written to"
  '((Vector (Vectorof Any))
    ((Vectorof Integer) (Vectorof Real)) ((Vectorof Integer) (Vectorof Any))
    ((Vectorof Integer) (Vectorof (U Integer Symbol))) ((Vectorof Real) (Vectorof Any))
    ((Vectorof (U Integer Symbol)) (Vectorof Any))
    ((slot Integer) (slot Real)) ((slot Integer) (slot Any)) ((slot Real) (slot Any))
    (slot (slot Any)))
  (reverse careful))
;; What is in both of two such types is one of them: a vector of reals that is also one of
;; integers is a type that nobody needs.
(test-equal "what is in both is too large only for what can be written to"
  '(((Vectorof Real) (Vectorof Integer)) ((Vectorof Real) (Vectorof (U Integer Symbol)))
    ((Vectorof Any) (Vectorof Integer)) ((Vectorof Any) (Vectorof Real))
    ((Vectorof Any) (Vectorof (U Integer Symbol)))
    ((Vectorof (U Integer Symbol)) (Vectorof Integer))
    ((Vectorof (U Integer Symbol)) (Vectorof Real))
    ((slot Real) (slot Integer)) ((slot Real) (U point (slot Integer)))
    ((slot Any) (slot Integer)) ((slot Any) (slot Real)) ((slot Any) (U point (slot Integer))))
  (reverse larger-meet))
;; What is left without b has a type if b has all values of a kind or none.  There is no type for
;; the integers without 1, and one for the pairs that are no lists is not looked for: then all of
;; the kind stay.
(define (left-exactly? b) (not (any? (lambda (pair) (equal? (cadr pair) b)) larger-minus)))
(test-equal "these can be taken away from every type, and what is left is exact"
  '(Any Nothing Integer Fraction Float Real Number Boolean #t #f Symbol String '()
    Vector Procedure Record (U #f Integer) (U Symbol Boolean) (U '() Integer)
    (Pairof Any Any) (U '() (Pairof Integer Any)) (List Any Any))
  (let next ((ts (map car types)))
    (cond ((null? ts) '())
          ((left-exactly? (car ts)) (cons (car ts) (next (cdr ts))))
          (else (next (cdr ts))))))

;; ---- Guards

;; `(typed (export ask) ...)` looks at what comes in, see guards.scm.  Here ask takes one of the types
;; above, and gets every value of the world, one after the other.  (Records of this world are records
;; of the typed form, which makes them too.)
(define checked (environment '(scheme base) '(patina typed)))
(define (guarded-with t)                ; (ask make-point make-slot), or #f if the form is refused
  (guard (e (#t #f))
    (parameterize ((current-error-port (open-output-string)))
      (eval `(let ()
               (typed (export ask make-point make-slot)
                 ,@definitions
                 (: make-point (-> Any Any point))
                 (define-record-type point (make-point x y) point? (x point-x) (y point-y))
                 (: make-slot (All (A) (-> A (slot A))))
                 (define-record-type slot (make-slot content) slot?
                   (content slot-content set-slot-content!))
                 (: ask (-> ,t Boolean))
                 (define (ask x) #t))
               (list ask make-point make-slot))
            checked))))
(define (let-in t)                      ; the values that the guard lets through, one bit for each
  (let ((all (guarded-with t)))
    (and all
         (let next ((vs (apply world-with (cdr all))) (bit 1) (set 0))
           (if (null? vs) set
               (next (cdr vs) (* 2 bit) (if (guard (e (#t #f)) ((car all) (car vs))) (+ set bit) set)))))))
(define (mentions-any-slot? t)          ; slot without a type is for `parse`: no program can write it
  (or (eq? t 'slot)
      (and (pair? t) (not (eq? (car t) 'slot)) (or (mentions-any-slot? (car t)) (mentions-any-slot? (cdr t))))))
(for-each
 (lambda (t)
   (if (not (or (mentions-any-slot? t) (eq? t 'Record)))
       (test-equal (string-append "guard " (text t)) (values-in t) (let-in t))))
 (map car types))
(test-equal "there is no test for any record at all" #f (guarded-with 'Record))

(test-end)
