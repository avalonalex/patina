;; Questions and definitions that would take for ever, or longer than anybody would wait.
;;
;; Types can grow while one looks into them, a type can have 2^20 members, and whether a list is in
;; one of many types can be as hard as any puzzle.  So the library counts its steps, and after many
;; of them it gives the careful answer: "no" for `fits?`, and for `meet` and `minus` the first of
;; the two types.  What this file tests is that there is an answer.

(import (scheme base) (scheme write) (patina typed types) (srfi 64))

(test-begin "typed limits")

(define (type t names) (parse t names))
(define (answers a b)                   ; to all three questions
  (list (fits? a b) (show (meet a b)) (show (minus a b))))
(define (counted from to f)             ; ((f from) ... (f to)), in this order
  (if (> from to) '() (let ((x (f from))) (cons x (counted (+ from 1) to f)))))
(define (name . parts)
  (string->symbol
   (apply string-append (map (lambda (p) (if (number? p) (number->string p) p)) parts))))

;; ---- Types that grow

(define growing
  (define-types
   '((define-type (Grow A) (U '() (Pairof A (Grow (Listof A))))) ; (), (1), (1 (2)), (1 (2) ((3)))
     (define-type (Grow2 A) (U '() (Pairof A (Grow2 (Listof A)))))
     (define-type (Double A) (U '() (Pairof A (Double (Pairof A A)))))
     (define-type (Listed A) (U '() (Pairof A (Listed A))))
     (define-type (Nest A) (U A (Listof (Nest A)))))
   standard-types))
(define (ask a b) (fits? (type a growing) (type b growing)))
(test-equal "the same type, twice" #t (ask '(Grow Integer) '(Grow Integer)))
(test-equal "the same definition, twice" #f (ask '(Grow Integer) '(Grow2 Integer)))
(test-equal "the next question begins from nothing" #t (ask '(Listed Integer) '(Listof Real)))
(test-equal "twice as large with each step" #f (ask '(Double Integer) '(Double Real)))
(test-equal "what is in both" '(Grow Integer)
  (show (meet (type '(Grow Integer) growing) (type '(Grow2 Integer) growing))))
(test-equal "what is only in the first" '(Pairof Integer (Grow (Listof Integer)))
  (show (minus (type '(Grow Integer) growing) (type '(Grow2 Integer) growing))))
;; Some questions come up again and again, and are answered once: many in the first of these, and
;; in the second whether Any is in one of the types.
(test-equal "() is in both"
  '(U Symbol (Pairof (Nest Symbol) (Listof (Nest Symbol)))
      (Pairof (Nest (Nest Symbol)) (Listof (Nest (Nest Symbol)))))
  (show (minus (type '(Nest (Nest Symbol)) growing) (type '(Nest (Nest Integer)) growing))))
(test-equal "what is in both and what is not are the whole" #t
  (let ((a (type '(U (Nest Natural) (Nest Vector) (Pairof (Listof Symbol) Any)) growing))
        (b (type '(U (Nest Natural) (Nest Vector) (Pairof (Listof Symbol) String)) growing)))
    (fits? a (join (meet a b) (minus a b)))))

;; Each number is held against each number, and the steps end before that.  None may get lost.
(let* ((numbers (lambda (from to) (cons 'U (counted from to (lambda (i) i)))))
       (a (type (numbers 1 130) growing)) (b (type (numbers 100 229) growing)))
  (test-equal "130 numbers and 130 others" #t (fits? (type (numbers 100 130) growing) (meet a b)))
  (test-equal "130 numbers without 130 others" (numbers 1 99) (show (minus a b))))

;; In both lists stands an R, so that they can have something in common, and what that is asks for
;; the same once more.  The second list is large enough, but the first one is looked at before.
(define rounds
  (define-types
   '((define-type P (List Integer (Pairof Integer (Pairof (Listof P) Boolean))))
     (define-type Q (List Any (Pairof Any (U Integer (Pairof (Listof Q) #f)))))
     (define-type R (List (Pairof (Listof P) Boolean)))
     (define-type S (List (U Integer (Pairof (Listof Q) #f)))))
   standard-types))
(test-equal "round and round" #t
  (fits? (type '(List 'x R) rounds) (type '(U (List 'x S) (List 'x (U R Integer))) rounds)))

;; ---- Large grammars

;; D, E and F are the same language with 100 kinds of nodes, each time in another order.  In G each
;; kind of node has a name and a test.  H and I have 80 kinds, and a name for every 20 of them.
(define (kind i) (list 'quote (name "k" i)))
(define grammars
  (let ((grammar (lambda (E order)
                   (define (node i) (list 'List (kind (order i)) E E))
                   `(define-type ,E (U Integer ,@(counted 1 100 node)))))
        (groups (lambda (H order)
                  (define (group i) (name H i))
                  (define (node i) (list 'List (kind (order i)) (group 0) (group 0)))
                  (cons `(define-type ,(group 0) (U Integer ,@(counted 1 4 group)))
                        (counted 1 4
                          (lambda (i)
                            `(define-type ,(group i)
                               (U ,@(counted (- (* 20 i) 19) (* 20 i) node)))))))))
    (define-types
     (append
      (groups "H" (lambda (i) i)) (groups "I" (lambda (i) (- 81 i)))
      (list (grammar 'D (lambda (i) i)) (grammar 'E (lambda (i) (- 101 i)))
            (grammar 'F (lambda (i) (if (> i 50) (- i 50) (+ i 50))))
            `(define-type G (U Integer ,@(counted 1 30 (lambda (i) (name "G" i))))))
      (counted 1 30 (lambda (i) `(define-type ,(name "G" i) (List ,(kind i) G (Listof G)))))
      (counted 1 30
        (lambda (i) `(define-type ,(name "G" i "?") (-> Any Boolean : ,(name "G" i))))))
     standard-types)))
(define (grammar t) (type t grammars))
;; Three times is too much, and the steps end in the third one, or in the second.  The answer is no
;; then, but this no must not be kept for the next questions.
(test-equal "three at once" #f (fits? (grammar '(List D E F)) (grammar '(List E F D))))
(test-equal "one after the other" '(#t #t #t)
  (map (lambda (a b) (fits? (grammar a) (grammar b))) '(D E F) '(E F D)))
(test-equal "in groups" #t (fits? (grammar 'H0) (grammar 'I0)))
(let ((last (grammar '(Pairof 'k100 Any))))
  (test-equal "what has the last tag" '(List 'k100 D D) (show (meet (grammar 'D) last)))
  (test-equal "and the others" '(#t #f)
    (let ((others (minus (grammar 'D) last)))
      (list (fits? (grammar '(List 'k99 D D)) others)
            (fits? (grammar '(List 'k100 D D)) others)))))
(test-equal "without the integers" (cons 'U (counted 1 30 (lambda (i) (name "G" i))))
  (show (minus (grammar 'G) (grammar 'Integer))))

;; A language in layers: an expression is made of two terms, a term of two factors, and so on.  So
;; there are 2^20 ways down, and each question has to be asked only once.  Also in a call, while it
;; is not yet known what the A of the procedure is.
(define layers
  (let ((layer (lambda (L number)
                 (lambda (i)
                   (let ((next (name L (+ i 1))))
                     `(define-type ,(name L i)
                        ,(if (= i 20) number `(U ,number (List ,(kind i) ,next ,next)))))))))
    (define-types (append (counted 1 20 (layer "L" 'Integer)) (counted 1 20 (layer "M" 'Real)))
                  standard-types)))
(test-equal "20 layers" '(#t #f)
  (list (fits? (type 'L1 layers) (type 'M1 layers)) (fits? (type 'M1 layers) (type 'L1 layers))))
(test-equal "20 layers in a call" '(#t #f)
  (map (lambda (t) (fits? (type t layers) (type '(-> L1 1 1) layers)))
       '((All (A) (-> M1 A A)) (All (A) (-> M2 A A)))))

;; J1 is no K1, because Real is no Integer, 20 layers below.  In each layer a K has two ways to be
;; right, and both ask about the next layer.  Only if each no is remembered, there are steps left
;; for the other half of the second question, where the answer is yes.
(define deep-no
  (let ((below (lambda (L i end) (if (= i 20) end (name L (+ i 1))))))
    (define-types
     (append
      (counted 1 20
        (lambda (i) `(define-type ,(name "J" i) (List ,(below "J" i 'Real) Boolean))))
      (counted 1 20
        (lambda (i)
          (let ((next (below "K" i 'Integer)))
            `(define-type ,(name "K" i) (U (List ,next #t) (List ,next #f)))))))
     standard-types)))
(test-equal "no, 20 layers below" '(#f #t)
  (list (fits? (type 'J1 deep-no) (type 'K1 deep-no))
        (fits? (type '(Pairof J1 5) deep-no)
               (type '(U (Pairof K1 Any) (Pairof Any Integer)) deep-no))))

;; ---- Long data

;; The type of a value that is written in a program is as large as the value.
(define expressions
  (define-types
   '((define-type Exp (U Integer (List 'add Exp Exp) (List 'mul Exp Exp)))
     (define-type Post (U Integer (List Post Post 'add) (List Post Post 'mul))))
   standard-types))
(define (nested n make) (if (= n 0) 0 (make n (nested (- n 1) make))))
(define (long n make t) (fits? (type-of-datum (nested n make)) (type t expressions)))
(test-equal "(add 200 (add 199 ...))" #t (long 200 (lambda (i e) (list 'add i e)) 'Exp))
(test-equal "(mul (mul ... 199) 200)" #t (long 200 (lambda (i e) (list 'mul e i)) 'Exp))
(test-equal "((... 199 add) 200 add)" #t (long 200 (lambda (i e) (list e i 'add)) 'Post))
(test-equal "a mistake deep inside" #f
  (long 200 (lambda (i e) (list (if (= i 1) 'sub 'add) i e)) 'Exp))
;; The same as an argument, while it is not yet known what the A of the procedure is.
(define (called n make t)
  (fits? (type `(All (A) (-> ,t A A)) expressions)
         (type `(-> ,(show (type-of-datum (nested n make))) 1 1) expressions)))
(test-equal "((... 49 add) 50 add) in a call" #t (called 50 (lambda (i e) (list e i 'add)) 'Post))
(test-equal "((... 49 sub) 50 add) in a call" #f
  (called 50 (lambda (i e) (list e i (if (= i 49) 'sub 'add))) 'Post))

;; ---- Definitions that double

;; (T0 A) is one kind of thing, and each other one is twice as many: (T20 A) is 2^20.
(define many
  (define-types
   (cons '(define-type (T0 A) (Pairof A A))
         (counted 1 20
           (lambda (i)
             (define T (name "T" (- i 1)))
             `(define-type (,(name "T" i) A) (U (,T (Pairof A 'l)) (,T (Pairof A 'r)))))))
   standard-types))
(test-equal "8 members" '(#t (T3 Integer) Nothing)
  (answers (type '(T3 Integer) many) (type '(T3 Real) many)))
(let ((a (type '(T20 Integer) many)) (b (type '(T20 Real) many)))
  (test-equal "2^20 members, and each is in the other type" '(#f (T20 Integer) #t)
    (list (fits? a b) (show (meet a b)) (pair? (show (minus a b)))))       ; some of them are left
  (test-equal "2^20 members, and none is in the other type" '(T20 Integer)
    (show (minus a (type '(T20 Symbol) many)))))

;; (D1 A) has only two members, but there are 2^40 numbers in each.
(define doubled
  (define-types
   (cons '(define-type (D41 A) (U (Pairof A 'l) (Pairof A 'r)))
         (counted 1 40
           (lambda (i) `(define-type (,(name "D" i) A) (,(name "D" (+ i 1)) (Pairof A A))))))
   standard-types))
(test-equal "2^40 numbers in 2 members" '(#f (D1 Integer) (D1 Integer))
  (answers (type '(D1 Integer) doubled) (type '(D1 Real) doubled)))

;; (S0 A B) has two ends, and (S20 A B) has 2^21.  Only the last one is a B.
(define large
  (define-types
   (cons '(define-type (S0 A B) (Pairof A B))
         (counted 1 20
           (lambda (i)
             `(define-type (,(name "S" i) A B) (,(name "S" (- i 1)) (Pairof A A) (Pairof A B))))))
   standard-types))
(test-equal "16 ends" '(#t #f)
  (list (fits? (type '(S3 1 'a) large) (type '(S3 Integer Symbol) large))
        (fits? (type '(S3 1 'a) large) (type '(S3 Integer 'b) large))))
(test-equal "2^21 ends" #f
  (fits? (type '(S20 Integer 'a) large) (type '(S20 Integer 'b) large)))
(test-equal "two such types together" #t
  (let ((t (type '(U (S20 Integer 'a) (S20 Integer 'b)) large)))
    (equal? (show t) (show (minus t (type 'Integer large))))))

;; ---- For all types

(define (for-all n) (if (= n 0) 'Integer `(All (A) (-> A ,(for-all (- n 1))))))
(let ((arrows (nested 1000 (lambda (i t) (list '-> t)))))
  (test-equal "1000 arrows" arrows (show (type arrows standard-types))))
(test-equal "20 in each other" #t
  (fits? (type (for-all 20) standard-types) (type (for-all 20) standard-types)))
;; Each V is a pair of the next one, twice, and the last one is an Integer.
(define (tangle n)
  (define V (lambda (i) (name "V" i)))
  `(All ,(counted 0 n V)
     (-> ,@(counted 1 n (lambda (i) `(-> (Pairof ,(V i) ,(V i)) ,(V (- i 1))))) ,(V n) ,(V 0))))
(define (ids n) `(-> ,@(counted 1 n (lambda (i) '(All (A) (-> A A)))) Integer Any))
(define (tangled? n) (fits? (type (tangle n) standard-types) (type (ids n) standard-types)))
(test-equal "a type of 8 numbers for a variable" #t (tangled? 3))
(test-equal "a type of 2^20 numbers" #f (tangled? 20))

;; What a question makes for itself is gone after it.
(test-equal "the numbers of variables" 1
  (let* ((a (type (tangle 3) standard-types)) (b (type (ids 3) standard-types))
         (number (fresh 'A)))
    (fits? a b)
    (- (fresh 'A) number)))

;; ---- A puzzle

;; Here 25 of the types have nothing to do with the question.  In the first test only their cars
;; show it, and in the second only their cdrs.  Each one that is not left out doubles the ways to
;; try.
(define (others make) (counted 1 25 (lambda (i) (make (list 'quote (name "k" i))))))
(test-equal "25 other tags in front" #t
  (fits? (type '(Pairof (U 'a 'b) Integer) standard-types)
         (type `(U ,@(others (lambda (k) `(Pairof ,k (U Natural ,k))))
                   (Pairof 'a Integer) (Pairof 'b Integer))
               standard-types)))
(test-equal "and behind" #t
  (fits? (type '(Pairof Integer (U 'a 'b)) standard-types)
         (type `(U ,@(others (lambda (k) `(Pairof (U Natural ,k) ,k)))
                   (Pairof Integer 'a) (Pairof Integer 'b))
               standard-types)))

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
(test-equal "4 pigeons and 3 holes" #f (pigeons-fit-badly? 3))         ; it gives up

(test-end)
