;; Questions and definitions that would take for ever, or longer than anybody would wait.
;;
;; Types can grow while one looks into them, a type can have 2^40 members, and whether a list is in
;; one of many types can be as hard as any puzzle.  So the library counts its steps, and after many
;; of them it gives the careful answer: "no" for `fits?`, and for `meet` and `minus` the first of
;; the two types.  What this file tests is that there is an answer.

(import (scheme base) (scheme write) (patina typed types) (srfi 64))

(test-begin "typed limits")

(define (type t names) (parse t names))
(define (answers a b)                   ; to all three questions
  (list (fits? a b) (show (meet a b)) (show (minus a b))))
(define (counted from to f)             ; ((f from) ... (f to))
  (if (> from to) '() (cons (f from) (counted (+ from 1) to f))))
(define (name word i) (string->symbol (string-append word (number->string i))))

;; ---- Types that grow

(define growing
  (define-types
   '((define-type (Grow A) (U '() (Pairof A (Grow (Listof A))))) ; (), (1), (1 (2)), (1 (2) ((3)))
     (define-type (Grow2 A) (U '() (Pairof A (Grow2 (Listof A)))))
     (define-type (Double A) (U '() (Pairof A (Double (Pairof A A)))))
     (define-type (Double2 A) (U '() (Pairof A (Double2 (Pairof A A)))))
     (define-type (Listed A) (U '() (Pairof A (Listed A)))))
   standard-types))
(define (ask a b) (fits? (type a growing) (type b growing)))
(test-equal "the same type, twice" #t (ask '(Grow Integer) '(Grow Integer)))
(test-equal "the same definition, twice" #f (ask '(Grow Integer) '(Grow2 Integer)))
(test-equal "the next question begins from nothing" #t (ask '(Listed Integer) '(Listof Real)))
(test-equal "twice as large with each step" #f (ask '(Double Integer) '(Double2 Integer)))
(test-equal "and for another A" #f (ask '(Double Integer) '(Double Real)))
(test-equal "what is in both" '(Grow Integer)
  (show (meet (type '(Grow Integer) growing) (type '(Grow2 Integer) growing))))
(test-equal "what is only in the first" '(Pairof Integer (Grow (Listof Integer)))
  (show (minus (type '(Grow Integer) growing) (type '(Grow2 Integer) growing))))

;; ---- Definitions that double

;; (T0 A) is one kind of thing, and each other one is twice as many: (T40 A) is 2^40.
(define many
  (define-types
   (cons '(define-type (T0 A) (Pairof A A))
         (counted 1 40
           (lambda (i)
             (define T (name "T" (- i 1)))
             `(define-type (,(name "T" i) A) (U (,T (Pairof A 'l)) (,T (Pairof A 'r)))))))
   standard-types))
(test-equal "16 members" '(#t (T4 Integer) Nothing)
  (answers (type '(T4 Integer) many) (type '(T4 Real) many)))
(test-equal "2^40 members" '(#f (T40 Integer) (T40 Integer))
  (answers (type '(T40 Integer) many) (type '(T40 Real) many)))

;; (S0 A B) has two ends, and (S40 A B) has 2^40.  Only the last one is a B.
(define large
  (define-types
   (cons '(define-type (S0 A B) (Pairof A B))
         (counted 1 40
           (lambda (i)
             `(define-type (,(name "S" i) A B) (,(name "S" (- i 1)) (Pairof A A) (Pairof A B))))))
   standard-types))
(test-equal "32 ends" '(#t #f)
  (list (fits? (type '(S4 1 'a) large) (type '(S4 Integer Symbol) large))
        (fits? (type '(S4 1 'a) large) (type '(S4 Integer 'b) large))))
(test-equal "2^40 ends" '(#f (S40 Integer 'a) (S40 Integer 'a))
  (answers (type '(S40 Integer 'a) large) (type '(S40 Integer 'b) large)))
(test-equal "two such types together" #t
  (let ((t (type '(U (S40 Integer 'a) (S40 Integer 'b)) large)))
    (equal? (show t) (show (minus t (type 'Integer large))))))

;; ---- For all types

(define (nested n) (if (= n 0) 'Integer `(All (A) (-> A ,(nested (- n 1))))))
(test-equal "20 in each other" #t
  (fits? (type (nested 20) standard-types) (type (nested 20) standard-types)))
;; Each V is a pair of the next one, twice, and the last one is an Integer.
(define (tangle n)
  (define V (lambda (i) (name "V" i)))
  `(All ,(counted 0 n V)
     (-> ,@(counted 1 n (lambda (i) `(-> (Pairof ,(V i) ,(V i)) ,(V (- i 1))))) ,(V n) ,(V 0))))
(define (ids n) `(-> ,@(counted 1 n (lambda (i) '(All (A) (-> A A)))) Integer Any))
(define (tangled? n) (fits? (type (tangle n) standard-types) (type (ids n) standard-types)))
(test-equal "a type of 8 numbers for a variable" #t (tangled? 3))
(test-equal "a type of 2^25 numbers" #f (tangled? 25))

;; ---- A puzzle

;; Put n + 1 pigeons into n holes, and write down for each pigeon and each hole #t if it is in
;; there and #f if not.  Then there is a pigeon without a hole or a hole with two pigeons.  So
;; every list of n(n + 1) times #t or #f is in one of the types below.
(define (pigeons-fit-badly? n)
  (define (lists mark value)            ; with this value where (mark pigeon hole), and any other
    (cons 'List (apply append
                       (counted 0 n
                         (lambda (p) (counted 1 n (lambda (h) (if (mark p h) value 'Any))))))))
  (define without-hole (counted 0 n (lambda (p) (lists (lambda (p2 h) (= p p2)) #f))))
  (define with-two
    (apply append
      (counted 1 n
        (lambda (h)
          (apply append
            (counted 1 n
              (lambda (p)
                (counted 0 (- p 1)
                  (lambda (q)
                    (lists (lambda (p2 h2) (and (= h h2) (or (= p p2) (= q p2)))) #t))))))))))
  (fits? (type (lists (lambda (p h) #t) 'Boolean) standard-types)
         (type `(U ,@without-hole ,@with-two) standard-types)))
(test-equal "3 pigeons and 2 holes" #t (pigeons-fit-badly? 2))
(test-equal "7 pigeons and 6 holes" #f (pigeons-fit-badly? 6))         ; it gives up

(test-end)
