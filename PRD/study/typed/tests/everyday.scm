;;; Small programs of all kinds, which came up while the course was written.
(import (scheme base) (scheme char) (scheme cxr) (scheme lazy) (scheme case-lambda)
        (scheme inexact) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")

;;;; Everyday things.
(good "the value of an and"
  (: f (-> (U #f Symbol) Integer))
  (define (f what) (let ((entry (and what (assq what '((tea . 3)))))) (if entry (cdr entry) 0)))
  (f 'tea)
  3)
(good "the first, or 0"
  (: f (-> (Listof Integer) Integer))
  (define (f l) (let ((x (and (pair? l) (car l)))) (if x x 0)))
  (f '(1))
  1)
(good "cond with =>"
  (: f (-> (U #f Symbol) Integer))
  (define (f what) (cond ((and what (assq what '((tea . 3)))) => cdr) (else 0)))
  (f 'tea)
  3)
(good "grammar"
  (define-type P (U String (Pairof String Any)))
  (: p? (-> Any Boolean : P))
  (define (p? x) (or (string? x) (and (pair? x) (string? (car x)))))
  (p? '("a" 1))
  #t)
(good "is this an expression"
  (define-type Exp (U Integer (List 'add Exp Exp)))
  (: exp? (-> Any Boolean : Exp))
  (define (exp? x)
    (or (exact-integer? x)
        (and (list? x) (= (length x) 3) (eq? (car x) 'add) (exp? (cadr x)) (exp? (caddr x)))))
  (exp? '(add 1 2))
  #t)
(strict "a continuation that goes back"
  (define (f)
    (let ((k (call-with-current-continuation (lambda (c) c)))) (if (procedure? k) (k 5) (+ k 1))))
  (f))
(good "a continuation, as a type"
  (define-type K (U Integer (-> Integer Nothing)))
  (define (f)
    (let ((k (ann (call-with-current-continuation (lambda (c) c)) K)))
      (if (procedure? k) (k 5) (+ k 1))))
  (f)
  6)
(good "exit from a loop"
  (: index-of (-> Integer (Listof Integer) (U Integer #f)))
  (define (index-of x l)
    (call-with-current-continuation
     (lambda (return)
       (let loop ((l l) (i 0))
         (if (pair? l) (begin (if (= x (car l)) (return i)) (loop (cdr l) (+ i 1)))))
       #f)))
  (index-of 3 '(1 2 3))
  2)
(good "exit from a loop, with a type"
  (: return-it (-> Integer))
  (define (return-it)
    (call-with-current-continuation (lambda (return) (ann return (-> Integer Nothing)) (return 5))))
  (return-it)
  5)
(good "values"
  (: split (-> (Listof Integer) (Values (Listof Integer) (Listof Integer))))
  (define (split l)
    (if (null? l) (values '() '())
        (let-values (((a b) (split (cdr l)))) (values (cons (car l) b) a))))
  (call-with-values (lambda () (split '(1 2 3))) list)
  ((1 3) (2)))
(good "smallest and largest"
  (: min+max (-> Real Real * (Values Real Real)))
  (define (min+max x . more) (values (apply min x more) (apply max x more)))
  (let-values (((a b) (min+max 3 1 2))) (- b a))
  2)
(good "a type variable inside"
  (: f (All (A) (-> (Listof A) Integer)))
  (define (f l)
    (: loop (-> (Listof A) Integer Integer))
    (define (loop l n) (if (null? l) n (loop (cdr l) (+ n 1))))
    (loop l 0))
  (f '(1 2))
  2)
(refused "a type variable without All"
  (: f (-> (Listof A) Integer))
  (define (f l) 0)
  (f '(1 2)))
(good "a parameter that can be anything"
  (: anything (-> Integer Nothing))
  (define (anything n) (anything n))
  1
  1)
(good "a way out"
  (: quit (-> String Nothing))
  (define (quit why) (error why))
  (: f (-> (U #f Integer) Integer))
  (define (f x) (if (not x) (quit "no")) (+ x 1))
  (f 1)
  2)
(good "json"
  (define-type JSON
               (U Boolean Integer Real String 'null (Vectorof JSON) (Listof (Pairof String JSON))))
  (ann (list (cons "name" "Ann") (cons "tags" (vector "a" "b" 'null))) JSON)
  (("name" . "Ann") ("tags" . #("a" "b" null))))
(refused "json, nil for null"
  (define-type JSON
               (U Boolean Integer Real String 'null (Vectorof JSON) (Listof (Pairof String JSON))))
  (ann '(("name" . "Ann") ("tags" . #("a" "b" nil))) JSON))
(refused "json, a symbol for a string"
  (define-type JSON
               (U Boolean Integer Real String 'null (Vectorof JSON) (Listof (Pairof String JSON))))
  (ann '(("name" . "Ann") (tags . #("a" "b" null))) JSON))

;;;; Vectors, boxes, folds.
(good "seats"
  (: seats (-> Natural (Vectorof (U String #f))))
  (define (seats n) (let ((v (make-vector n #f))) (if (< 0 n) (vector-set! v 0 "Tom")) v))
  (seats 3)
  #("Tom" #f #f))
(good "sieve"
  (: primes (-> Natural (Listof Natural)))
  (define (primes n)
    (let ((prime? (make-vector (+ n 1) #t)))
      (let loop ((i 2))
        (if (<= (* i i) n) (begin
                             (if (vector-ref prime? i)
                                 (do ((j (* i i) (+ j i))) ((> j n)) (vector-set! prime? j #f)))
                             (loop (+ i 1)))))
      (let collect ((i n) (l '()))
        (if (< i 2) l (collect (- i 1) (if (vector-ref prime? i) (cons i l) l))))))
  (primes 30)
  (2 3 5 7 11 13 17 19 23 29))
(strict "seats in the whole program"
  (define v (make-vector 3 #f))
  (vector-set! v 0 "Tom")
  v)
(good "seats in the whole program, with a line"
  (: v (Vectorof (U String #f)))
  (define v (make-vector 3 #f))
  (vector-set! v 0 "Tom")
  v
  #("Tom" #f #f))
(good "seats in the whole program, with ann"
  (define v (ann (make-vector 3 #f) (Vectorof (U String #f))))
  (vector-set! v 0 "Tom")
  v
  #("Tom" #f #f))
(good "as often as wanted"
  (: times (All (A) (-> Integer (-> A A) A A)))
  (define (times n f x) (if (<= n 0) x (times (- n 1) f (f x))))
  (times 3 (lambda (x) (* 2 x)) 1)
  8)
(bad "as often as wanted, and another type"
  (: times (All (A) (-> Integer (-> A A) A A)))
  (define (times n f x) (if (<= n 0) x (times (- n 1) f (f x))))
  (times 3 (lambda (x) (number->string (+ x 1))) 1))
(good "a fold"
  (: fold-left (All (A B) (-> (-> A B B) B (Listof A) B)))
  (define (fold-left f b l) (if (null? l) b (fold-left f (f (car l) b) (cdr l))))
  (fold-left cons '() '(1 2 3))
  (3 2 1))
(good "a fold with max"
  (: fold-left (All (A B) (-> (-> A B B) B (Listof A) B)))
  (define (fold-left f b l) (if (null? l) b (fold-left f (f (car l) b) (cdr l))))
  (fold-left (lambda (x best) (if (or (not best) (< x best)) x best)) #f '(3 1 2))
  1)
(bad "a fold with max, from #f"
  (: fold-left (All (A B) (-> (-> A B B) B (Listof A) B)))
  (define (fold-left f b l) (if (null? l) b (fold-left f (f (car l) b) (cdr l))))
  (fold-left max #f '(3 1 2)))
(refused "any vector gets a 0"
  (: clear! (All (A) (-> (Vectorof A) Void)))
  (define (clear! v) (vector-fill! v 0))
  1)
(refused "any vector gets a 0, with a union"
  (: clear! (All (A) (-> (Vectorof (U A Integer)) Void)))
  (define (clear! v) (vector-fill! v 0))
  (define v (vector 1/2 2.5))
  (clear! v)
  v)
(good "a box"
  (: make-box (All (A) (-> A (Box A))))
  (define-record-type Box (make-box value) box? (value box-value set-box-value!))
  (: b (Box Integer))
  (define b (make-box 1))
  (set-box-value! b 2)
  (+ 1 (box-value b))
  3)
(good "a box of unknown contents"
  (: make-box (All (A) (-> A (Box A))))
  (define-record-type Box (make-box value) box? (value box-value set-box-value!))
  (: f (-> Any Any))
  (define (f x) (if (box? x) (box-value x) x))
  (f (make-box 1))
  1)
(refused "a box of unknown contents gets a value"
  (: make-box (All (A) (-> A (Box A))))
  (define-record-type Box (make-box value) box? (value box-value set-box-value!))
  (: f (-> Box Any))
  (define (f x) (set-box-value! x 1) (box-value x))
  (f (make-box 1)))

;;;; Loops, lists of a known length, records.
(good "a loop that hands itself on"
  (: f (-> Any (Listof Natural)))
  (define (f tree) (let walk ((t tree)) (if (list? t) (begin (map walk t) 2) 1)) '())
  (f '(a (b (c)) d))
  ())
(refused "a loop that hands itself on, wrong"
  (: f (-> Any Natural))
  (define (f tree)
    (let walk ((t tree)) (if (list? t) (let ((l (map walk t))) (ann l (Listof 'x)) 2) 1)))
  (f '(a (b (c)) d)))
(good "apply + to a named list"
  (: f (-> Any Natural))
  (define (f tree) (let walk ((t tree)) (if (list? t) (let ((l (map walk t))) (apply + l)) 1)))
  (f '(a (b (c)) d))
  4)
(good "range without a line"
  (define-type (Below (n : Integer)) (i : Integer where (<= 0 i) (< i n)))
  (: range (-> (n : Natural) (l : (Listof (Below n)) where (= (length l) n))))
  (define (range n) (let loop ((i n) (l '())) (if (= i 0) l (loop (- i 1) (cons (- i 1) l)))))
  (range 4)
  (0 1 2 3))
(refused "range, wrong"
  (define-type (Below (n : Integer)) (i : Integer where (<= 0 i) (< i n)))
  (: range (-> (n : Natural) (l : (Listof (Below n)) where (= (length l) n))))
  (define (range n) (let loop ((i n) (l '())) (if (= i 0) l (loop (- i 1) (cons i l)))))
  (range 4))
(refused "range, wrong 2"
  (define-type (Below (n : Integer)) (i : Integer where (<= 0 i) (< i n)))
  (: range (-> (n : Natural) (l : (Listof (Below n)) where (= (length l) n))))
  (define (range n)
    (let loop ((i n) (l '())) (if (= i 0) (cons 0 l) (loop (- i 1) (cons (- i 1) l)))))
  (range 4))
(good "a list of three"
  (: f (-> (Listof Integer) Integer))
  (define (f l) (if (= (length l) 3) (caddr l) 0))
  (f '(1 2 3))
  3)
(good "at least three"
  (: f (-> (Listof Integer) Integer))
  (define (f l) (if (>= (length l) 3) (caddr l) 0))
  (f '(1 2 3))
  3)
(good "apply, and a length"
  (: f (-> (Listof Integer) Integer))
  (define (f l) (if (= (length l) 3) (apply (lambda (a b c) (+ a (* b c))) l) 0))
  (f '(1 2 3))
  7)
(good "fraction"
  (: make-ratio (-> (top : Integer) (bottom : Integer where (< 0 bottom)) ratio))
  (define-record-type ratio (make-ratio top bottom) ratio? (top ratio-top) (bottom ratio-bottom))
  (: value (-> ratio Rational))
  (define (value r) (/ (ratio-top r) (ratio-bottom r)))
  (value (make-ratio 1 2))
  1/2)
(good "span"
  (: interval (-> (low : Integer) (high : Integer where (<= low high)) span))
  (define-record-type span (interval low high) interval? (low low) (high high))
  (: width (-> span Natural))
  (define (width i) (- (high i) (low i)))
  (width (interval 2 5))
  3)
(refused "span, the wrong way round"
  (: interval (-> (low : Integer) (high : Integer where (<= low high)) span))
  (define-record-type span (interval low high) interval? (low low) (high high))
  (interval 5 2))
(good "matrix"
  (: make-matrix (-> (rows : Natural) (columns : Natural)
                     (v : (Vectorof Real) where (= (vector-length v) (* rows columns))) matrix))
  (define-record-type matrix
    (make-matrix rows columns data)
    matrix?
    (rows rows)
    (columns columns)
    (data data))
  (make-matrix 2 2 (vector 1 2 3 4))
  'done
  done)
(good "the first few"
  (: take (All (A) (-> (l : (Listof A)) (n : Natural where (<= n (length l)))
                       (r : (Listof A) where (= (length r) n)))))
  (define (take l n) (if (= n 0) '() (cons (car l) (take (cdr l) (- n 1)))))
  (take '(1 2 3) 2)
  (1 2))
(good "two places change"
  (: swap! (All (A) (-> (v : (Vectorof A)) (i : Integer where (<= 0 i) (< i (vector-length v)))
                        (j : Integer where (<= 0 j) (< j (vector-length v))) Void)))
  (define (swap! v i j)
    (let ((x (vector-ref v i))) (vector-set! v i (vector-ref v j)) (vector-set! v j x)))
  (let ((v (vector 1 2))) (swap! v 0 1) v)
  #(2 1))

;;;; Conditions.
(good "a type for sorted lists"
  (define-type Sorted (l : (Listof Integer) where (sorted? l)))
  (: sorted? (-> (Listof Integer) Boolean))
  (define (sorted? l) (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (sorted? (cdr l)))))
  (: insert (-> (x : Integer) (l : Sorted)
              (r : Sorted where (pair? r) (or (= (car r) x) (and (pair? l) (= (car r) (car l)))))))
  (define (insert x l)
    (cond ((null? l) (list x))
          ((<= x (car l)) (cons x l))
          (else (cons (car l) (insert x (cdr l))))))
  (: sort (-> (Listof Integer) Sorted))
  (define (sort l) (if (null? l) '() (insert (car l) (sort (cdr l)))))
  (sort '(3 1 2))
  (1 2 3))
(good "a test that needs the one before it"
  (: f (-> (x : Any where (real? x) (< x 5)) Real))
  (define (f x) (+ x 1))
  (f 2)
  3)
(refused "the same without the one before it"
  (: f (-> (x : Any where (< x 5)) Real))
  (define (f x) (+ x 1))
  (f 2))
(refused "a condition on the car of anything"
  (: f (-> (x : (Listof Integer) where (= 1 (car x))) Integer))
  (define (f x) (car x))
  (f '(1)))
(good "a condition on the car of a pair"
  (: f (-> (x : (Listof Integer) where (pair? x) (= 1 (car x))) Integer))
  (define (f x) (car x))
  (f '(1))
  1)

;;;; apply.
(bad "apply car"
  (apply car (list 1)))
(refused "apply, the wrong type"
  (: f (-> Integer String Integer Integer))
  (define (f a b c) a)
  (apply f 1 '("a" "b")))
(bad "apply, one too few"
  (: f (-> Integer String Integer Integer))
  (define (f a b c) a)
  (apply f 1 "a" '()))
(refused "apply, wrong at the start"
  (: f (-> Integer String Integer Integer))
  (define (f a b c) a)
  (apply f "a" "a" '(1)))
(good "apply"
  (: f (-> Integer String Integer Integer))
  (define (f a b c) a)
  (apply f 1 "a" '(1))
  1)
(bad "apply, a procedure without a line"
  (define (f a b c) (+ a b c))
  (apply f 1 "a" '(1)))
(bad "apply, a procedure without a line, the list first"
  (apply (lambda (a b c) (+ a b c)) 1 "a" '(1)))
(bad "apply + to strings"
  (: f (-> (List String Integer) Integer))
  (define (f l) (apply + l))
  (f '("a" 1)))
(bad "apply vector-ref"
  (apply vector-ref (list (vector 1 2) 5)))

;;;; Quasiquote: an unquote takes one expression.  (Patina takes several, as R6RS does.)
(refused "two in an unquote"
  (let ((l (quasiquote (1 (unquote 1 2))))) (if (= (length l) 2) 0 (car 5))))
(refused "two in a splicing"
  (let ((l (quasiquote (1 (unquote-splicing (list 1) (list 2)))))) (if (= (length l) 2) 0 (car 5))))
(refused "none"
  (quasiquote (1 (unquote))))
(refused "a symbol at the end"
  (let ((l (quasiquote (1 unquote)))) (+ 1 (cadr l))))
(strict "an unquote in a vector"
  (vector-ref (quasiquote #(1 (unquote 5))) 1))
(refused "two in a vector"
  (let ((v (quasiquote #(1 (unquote 5 6))))) (if (= 2 (vector-length v)) 1 (car 5))))
(good "one quasiquote in another"
  (quasiquote (1 (quasiquote (2 (unquote (unquote (+ 1 2)))))))
  (1 `(2 ,3)))
(refused "splicing at the end"
  (quasiquote (1 (unquote-splicing 5))))

;;;; What random-programs.py found: each of these was accepted.
;; With an argument before the list, apply looked only at that one.
(bad "apply with an argument before the list"
  (: f (-> (Listof String) Any))
  (define (f l) (apply + 1 l))
  (f '("a")))
;; A vector in a quasiquote counted as a vector of its first element.
(bad "a vector in a quasiquote"
  (define v `#(1 ,(string #\a)))
  (if (< 1 (vector-length v)) (+ 1 (vector-ref v 1)) 0))
;; Nobody asked whether p? takes the value that a type line gives it.
(bad "a condition that asks about something else"
  (: p? (-> Symbol Boolean))
  (define (p? x) (and (integer? x) #f))
  (: f (-> (r : Integer where (p? r))))
  (define (f) 1)
  (car (f)))
;; An argument that is an `if` or a `cond`: each of its ends has to be what is wanted.
(good "what a loop collects, or not"
  (define-type Digit (d : Integer where (<= 0 d) (<= d 9)))
  (: evens (-> (Listof Digit)))
  (define (evens)
    (let loop ((d 9) (acc '()))
      (: acc (Listof Digit))
      (if (= d 0) acc (loop (- d 1) (if (even? d) (cons d acc) acc)))))
  (evens)
  (2 4 6 8))
(good "a cond as an argument"
  (define-type Digit (d : Integer where (<= 0 d) (<= d 9)))
  (: count (-> (Listof Digit) Integer))
  (define (count l) (length l))
  (: digits (-> Integer Integer))
  (define (digits d) (count (cond ((< d 0) '()) ((< d 10) (list d)) (else (list 1 2)))))
  (digits 3)
  1)
(strict "a cond as an argument, and one end is wrong"
  (define-type Digit (d : Integer where (<= 0 d) (<= d 9)))
  (: count (-> (Listof Digit) Integer))
  (define (count l) (length l))
  (: digits (-> Integer Integer))
  (define (digits d) (count (cond ((< d 0) '()) ((< d 11) (list d)) (else (list 1 2)))))
  (digits 10))
;; Any number of lists.
(good "columns to rows, with apply"
  (: turned (-> (Listof (Listof Symbol)) (Listof (Listof Symbol))))
  (define (turned rows) (if (null? rows) '() (apply map list rows)))
  (turned '((a b) (c d) (e f)))
  ((a c e) (b d f)))
(bad "columns to rows, and there may be none"
  (: turned (-> (Listof (Listof Symbol)) (Listof (Listof Symbol))))
  (define (turned rows) (apply map list rows))
  (turned '()))
(finish)
