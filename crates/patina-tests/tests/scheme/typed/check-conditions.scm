;; Conditions about values in the types of `(patina typed)`, and numbers that are known by them
;; (#1311): (i : Natural where (< i n)).  See docs/TYPED_LIBRARY.md, chapters 9 to 11.
;;
;; (good "name" form ... value)    is accepted and gives the value.  With (car 5) at its end it is
;;                                 refused: so the checker does not think that the end is never reached.
;; (bad "name" form ...)           is refused, and an error when it runs.
;; (strict "name" form ...)        is refused, although it runs: what the checker cannot see.
;; (refused "name" form ...)       is refused, and does not run here.
;; (says "name" (line ...) form ...)       what it prints.
(import (scheme base) (scheme write) (scheme cxr) (scheme inexact) (scheme eval) (srfi 64)
        (patina typed check))

(define env (environment '(scheme base) '(scheme char) '(scheme cxr) '(scheme lazy) '(scheme inexact)
                         '(scheme case-lambda) '(scheme write) '(patina typed words)))
(define (run forms) (guard (e (#t 'an-error)) (eval (cons 'let (cons '() forms)) env)))
(define (printed forms)                 ; a list of lines
  (let ((out (open-output-string)))
    (parameterize ((current-output-port out)) (check-forms forms))
    (let ((in (open-input-string (get-output-string out))))
      (let next ((l '()))
        (let ((line (read-line in))) (if (eof-object? line) (reverse l) (next (cons line l))))))))
(define (accepted? forms)
  (parameterize ((current-output-port (open-output-string))) (check-forms forms)))
(define (outcome forms)
  (list (cond ((not (accepted? forms)) 'refused) ((end-seen? forms) 'accepted) (else 'end-not-seen))
        (run forms)))
(define (end-seen? forms)               ; the checker is the same everywhere, and that one is slow
  (cond-expand (patina-tree-walker #t) (else (not (accepted? (append forms '((car 5))))))))
(define-syntax good
  (syntax-rules ()
    ((_ name form ... value) (test-equal name '(accepted value) (outcome '(form ...))))))
(define-syntax bad
  (syntax-rules () ((_ name form ...) (test-equal name '(refused an-error) (outcome '(form ...))))))
(define-syntax strict
  (syntax-rules ()
    ((_ name form ...)
     (test-equal name '(refused #t)
       (let ((o (outcome '(form ...)))) (list (car o) (not (eq? 'an-error (cadr o)))))))))
(define-syntax refused
  (syntax-rules () ((_ name form ...) (test-equal name #f (accepted? '(form ...))))))
(define-syntax says
  (syntax-rules () ((_ name (line ...) form ...) (test-equal name '(line ...) (printed '(form ...))))))

(test-begin "typed-check-conditions")

(strict "sorts the wrong way round"
  (: sorted? (-> (Listof Integer) Boolean))
  (define (sorted? l) (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (sorted? (cdr l)))))
  (: insert (-> (x : Integer) (l : (Listof Integer) where (sorted? l))
                (r : (Pairof Integer (Listof Integer)) where (sorted? r)
                   (or (= (car r) x) (and (pair? l) (= (car r) (car l)))))))
  (define (insert x l)
    (cond ((null? l) (list x))
          ((>= x (car l)) (cons x l))
          (else (cons (car l) (insert x (cdr l)))))))
(good "zip"
  (: zip (All (A B) (-> (a : (Listof A)) (b : (Listof B) where (= (length a) (length b)))
                        (Listof (Pairof A B)))))
  (define (zip a b) (if (null? a) '() (cons (cons (car a) (car b)) (zip (cdr a) (cdr b)))))
  (zip '(1 2) '(a b))
  ((1 . a) (2 . b)))
(bad "first of an empty list"
  (: zip3 (All (A B) (-> (a : (Listof A)) (b : (Listof B) where (= (length a) (length b)))
                         (Listof (Pairof A B)))))
  (define (zip3 a b) (let ((x (car b))) '()))
  (zip3 '() '()))
(good "append has a length"
  (: my-append (All (A) (-> (a : (Listof A)) (b : (Listof A))
                            (r : (Listof A) where (= (length r) (+ (length a) (length b)))))))
  (define (my-append a b) (if (null? a) b (cons (car a) (my-append (cdr a) b))))
  (my-append '(1 2) '(3))
  (1 2 3))
;; What is known of one element, or in one round, is not known of the others.
(bad "what map was told of one"
  (: f (-> (Listof Natural) Integer))
  (define (f l)
    (let ((vs (map (lambda (n) (make-vector n 0)) l)))
      (if (and (pair? vs) (pair? (cdr vs)) (< 0 (vector-length (car vs)))) (vector-ref (cadr vs) 0)
          0)))
  (f '(1 0)))
(bad "what one round has made"
  (: g (-> Integer Integer))
  (define (g k)
    (let ((last (make-vector 1 0)))
      (let loop ((i 0))
        (if (< i k)
            (let ((v (make-vector i 0))) (set! last v) (loop (+ i 1)))
            (vector-ref last 0)))))
  (g 1))
(refused "a test with a mistake"
  (: sorted? (-> (Listof Integer) Boolean))
  (define (sorted? l) (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (sorted? (cdr)))))
  (: least (-> (l : (Listof Integer) where (sorted? l) (pair? l)) Integer))
  (define (least l) (car l))
  (least '(1 2)))
(good "positive or not zero"
  (: f (-> (n : Integer where (positive? n)) Integer))
  (define (f n) (quotient 10 n))
  (: g (-> (n : Integer where (not (zero? n))) Integer))
  (define (g n) (quotient 10 n))
  (define (h n) (if (positive? n) (+ (f n) (g n)) 0))
  (list (f 3) (g -3) (h 5) (h 0))
  (3 -3 4 0))
(bad "positive is not seen"
  (: f (-> (n : Integer where (positive? n)) Integer))
  (define (f n) (quotient 10 n))
  (define (g n) (if (<= 0 n) (f n) 0))
  (g 0))
(good "a symbol but not that one"
  (: f (-> (x : (U Symbol Integer) where (not (eq? x 'none))) (U Integer #t)))
  (define (f x) (if (symbol? x) (if (eq? x 'none) "never" #t) x))
  (list (f 'some) (f 5))
  (#t 5))
(bad "the symbol that is ruled out"
  (: f (-> (x : (U Symbol Integer) where (not (eq? x 'none))) Any))
  (define (f x) (if (eq? x 'none) (car '()) x))
  (f 'none))
(good "one of two symbols"
  (: turn (-> (d : Symbol where (memq d '(left right))) Symbol))
  (define (turn d) (case d ((left) 'right) ((right) 'left)))
  (define (try d) (if (memq d '(left right)) (turn d) d))
  (list (try 'left) (try 'up))
  (right up))
(good "a variable is a test"
  (: f (-> (x : (U #f Integer) where x) Integer))
  (define (f x) (+ x 1))
  (: g (-> (U #f Integer) Integer))
  (define (g x) (if x (f x) 0))
  (list (g 1) (g #f))
  (2 0))
;; eq? may say no to two numbers that are the same, if they are large
(bad "eq of large numbers"
  (: f (-> Integer Integer Integer))
  (define (f a b) (if (= a b) (if (eq? a b) 1 (car '())) 0))
  (: big (-> Integer Integer))
  (define (big n) (* n n))
  (f (big 1000000000000000) (big 1000000000000000)))
(bad "memq of large numbers"
  (: f (-> Integer Integer))
  (define (f a)
    (if (= a 1000000000000000000000000) (if (memq a '(1000000000000000000000000)) 1 (car '())) 0))
  (: big (-> Natural Integer))
  (define (big n) (expt 10 n))
  (f (big 24)))
(good "eqv of large numbers"
  (: f (-> Integer Integer Integer))
  (define (f a b) (if (= a b) (if (eqv? a b) 1 (car '())) 0))
  (: big (-> Natural Integer))
  (define (big n) (expt 10 n))
  (list (f (big 30) (big 30)) (f 1 2))
  (1 0))
;; sums in types are for whole numbers: with other numbers, no question is ever settled by them
(refused "a sum of real numbers"
  (: at
     (-> (v : (Vectorof Integer)) (x : Real where (<= 0 x) (< (* 2 x) (vector-length v))) Integer))
  (define (at v x) (vector-ref v 0)))
(refused "the length of a number"
  (: f (-> (n : Integer where (< 0 (vector-length n))) Integer))
  (define (f n) n))
;; what holds of the parts of a condition is known to the parts after them
(good "a part that needs the one before"
  (: f (-> (x : Any where (pair? x) (number? (car x))) Number))
  (define (f x) (car x))
  (f '(1 2))
  1)
(refused "a part that comes too early"
  (: f (-> (x : Any where (number? (car x)) (pair? x)) Number))
  (define (f x) (car x)))
;; A test in a type means what it means in the program.  If a word of it is something else there,
;; there is no such type.
(strict "own vector length"
  (define (vector-length v) 1)
  (: at (-> (v : (Vectorof Integer)) (i : Natural where (< i (vector-length v))) Integer))
  (define (at v i) (vector-ref v i))
  (at (vector 1 2) 0))
(strict "a parameter called <"
  (: at (-> (< : (-> Integer Integer Boolean)) (v : (Vectorof Integer))
            (i : Natural where (< i (vector-length v))) Integer))
  (define (at < v i) (vector-ref v i))
  (at > (vector 1 2) 0))
(bad "what is not in it"
  (define-type T (x : Integer where (not (: x T))))
  (: f (-> T Integer))
  (define (f x) (car 5))
  (f 1))
(bad "what is not in it through another type"
  (define-type A (x : Integer where (not (: x B))))
  (define-type B (x : Integer where (: x A)))
  (: f (-> A Integer))
  (define (f x) (car 5))
  (f 1))
(bad "what is not in it through a parameter"
  (define-type (Not A) (x : Any where (not (: x A))))
  (define-type T (U (Not Integer) (Not T)))
  (: f (-> T Integer))
  (define (f x) (if (exact-integer? x) (car 5) 0))
  (f 1))
(good "a condition in a type that contains itself"
  (define-type (Not A) (x : Any where (not (: x A))))
  (define-type T (U Null (p : (Pairof Integer T) where (< 0 (car p)))))
  (: f (-> T Natural))
  (define (f x) (if (null? x) 0 (+ (car x) (f (cdr x)))))
  (: g (-> (Not T) Integer))
  (define (g x) (if (eqv? x 5) 1 0))
  (+ (f '(1 2 3)) (g 5))
  7)

;;; To know what a test means, one has to know a procedure whose type asks this test.  (The
;;; checker once went round in that ring for ever.)
(strict "a ring of a test and a type"
  (: even-half? (-> Natural Boolean))
  (define (even-half? n) (= (half n) 0))
  (: half (-> (n : Natural where (even-half? n)) Natural))
  (define (half n) (if (= n 0) 0 (half (- n 2))))
  1)
(strict "a longer one"
  (: ev? (-> Natural Boolean))
  (define (ev? n) (if (= n 0) #t (od? (- n 1))))
  (: od? (-> Natural Boolean))
  (define (od? n) (if (= (half n) 0) #f (ev? (- n 1))))
  (: half (-> (n : Natural where (ev? n)) Natural))
  (define (half n) (if (= n 0) 0 (half (- n 2))))
  1)

;;; `if` in a condition is what it is in a program.
(bad "if in a type, the other way round"
  (: pick (-> (first? : Boolean) (a : (Listof Integer))
              (b : (Listof Integer) where (if first? (pair? a) (pair? b)))
              Integer))
  (define (pick first? a b) (if first? (car b) (car a)))
  (pick #t '(1) '()))

;;; What the maker of a record says about a field is known before the field was read.
(good "a field that nobody has read yet"
  (: make-box (-> Natural box))
  (define-record-type box (make-box size) box? (size box-size))
  (: f (-> (b : box) (r : Integer where (<= r (box-size b)))))
  (define (f b) 0)
  (f (make-box 2))
  0)
(bad "the first of an empty queue"
  (: make-queue
     (All (A) (-> (front : (Listof A)) (back : (Listof A) where (or (pair? front) (null? back)))
                  (queue A))))
  (define-record-type queue (make-queue front back) queue? (front queue-front) (back queue-back))
  (: peek (All (A) (-> (q : (queue A) where (pair? (queue-front q))) A)))
  (define (peek q) (car (queue-front q)))
  (peek (make-queue '() '())))
(bad "nan is not ordered"
  (: f (-> Real Vector Any))
  (define (f x v) (cond ((< x 0) 0) ((>= x 1) 1) (else (vector-ref v x))))
  (f +nan.0 (vector 1)))
(bad "half" (: f (-> (n : Natural) (v : (Vectorof Integer) where (< n (vector-length v))) Integer))
  (define (f n v) (vector-ref v (/ n 2))) (f 1 (vector 1 2)))
(bad "inexact index"
  (: f (-> (Vectorof Integer) Integer))
  (define (f v) (if (< 0 (vector-length v)) (vector-ref v (sqrt 0.0)) 0))
  (f (vector 1)))
(bad "string longer"
  (: f (-> String Char))
  (define (f s) (if (<= 0 (string-length s)) (string-ref s 0) #\a))
  (f ""))
(bad "square root of negative" (: f (-> Integer Real)) (define (f n) (sqrt n)) (< (f -4) 1))
(bad "expt to rational" (: f (-> Integer Natural)) (define (f n) (expt 2 n)) (make-vector (f -1) 0))
(good "exact of a finite number"
  (: f (-> Real Rational))
  (define (f x) (if (finite? x) (exact x) 0))
  (list (f 1.5) (f 3) (f +inf.0))
  (3/2 3 0))
(bad "zero to a negative power"
  (: f (-> Integer Integer Number))
  (define (f a b) (expt a b))
  (f 0 -1))
(good "powers of two" (: f (-> Natural Natural)) (define (f n) (quotient 1000 (expt 2 n))) (f 3) 125)
(refused "strange radix"
  (: f (-> Integer Integer String))
  (define (f n r) (number->string n r))
  (f 5 1))
(good "known radix"
  (: f (-> Integer String))
  (define (f n) (string-append "x" (number->string n 16)))
  (f 255)
  "xff")
(bad "minus below zero" (: f (-> Natural Natural)) (define (f n) (- n 1)) (make-vector (f 0) 0))
(bad "a condition with a name that is not met"
  (define-type (Below (n : Integer)) (i : Integer where (<= 0 i) (< i n)))
  (: pick (-> (v : (Vectorof Symbol)) (Below (vector-length v)) Symbol))
  (define (pick v i) (vector-ref v i))
  (pick (vector 'a 'b) 2))
;; types that are defined in the wrong order, and a condition that needs the other one
(good "types in any order"
  (define-type Small (i : Index where (< i 3)))
  (define-type Index (n : Integer where (<= 0 n)))
  (: get (-> Small Integer))
  (define (get i) (vector-ref (vector 7 8 9) i))
  (get 2)
  9)
(refused "no such size"
  (define-type (Below (n : Integer)) (i : Integer where (<= 0 i) (< i n)))
  (: f (-> (s : String) (Below s) Integer))
  (define (f s i) i))
(refused "a size of another kind"
  (define-type (Below (n : String)) (i : Integer where (<= 0 i) (< i n))))
(refused "a size that can be negative"
  (define-type (Upto (n : Natural)) (i : Natural where (<= i n)))
  (: f (-> (n : Integer) (Upto n) Integer))
  (define (f n i) i))
(refused "a type in its own condition" (define-type A (x : A where (< 0 x))))
;; a loop that collects
(good "a list of this length"
  (: range (-> (n : Natural) (l : (Listof Natural) where (= (length l) n))))
  (define (range n) (let loop ((i n) (l '())) (if (= i 0) l (loop (- i 1) (cons (- i 1) l)))))
  (: search (-> (Vectorof Integer) Integer (U Natural #f)))
  (define (search v x)
    (let loop ((lo 0) (hi (vector-length v)))
      (if (>= lo hi) #f
          (let* ((mid (quotient (+ lo hi) 2)) (y (vector-ref v mid)))
            (cond ((= x y) mid) ((< x y) (loop lo mid)) (else (loop (+ mid 1) hi)))))))
  (list (range 3) (search (vector 1 3 5) 5) (search (vector 1 3 5) 4))
  ((0 1 2) 2 #f))
(strict "a list that is one too long"
  (: range (-> (n : Natural) (l : (Listof Natural) where (= (length l) n))))
  (define (range n) (let loop ((i n) (l '())) (if (= i 0) (cons 0 l) (loop (- i 1) (cons i l))))))
(strict "numbers below zero"
  (: range (-> Natural (Listof Natural)))
  (define (range n) (let loop ((i n) (l '())) (if (= i 0) l (loop (- i 1) (cons (- i 2) l))))))
(bad "off the board"
  (define size 3)
  (: cells (c : (Vectorof Integer) where (= (vector-length c) (* size size))))
  (define cells (make-vector (* size size) 7))
  (: at (-> (row : Natural where (<= row size)) (column : Natural where (< column size)) Integer))
  (define (at row column) (vector-ref cells (+ (* row size) column)))
  (at 3 0))
(good "of what is there"
  (: names (Vectorof Symbol))
  (define names (vector 'a 'b 'c))
  (: name (-> (i : Integer where (<= 0 i) (< i (vector-length names))) Symbol))
  (define (name i) (vector-ref names i))
  (: count Natural)
  (define count (vector-length names))
  (: last-name (-> (n : Integer where (= n count)) (U Symbol #f)))
  (define (last-name n) (if (< 0 n) (name (- n 1)) #f))
  (last-name count)
  c)
;; what a line says of a value is not believed before there is a value
(bad "before there is a value"
  (: f (-> Integer))
  (define (f) (car '()))
  (define before (f))
  (: n (n : Integer where (< n 0) (< 0 n)))
  (define n (f)))
(refused "of what changes"
  (define size 3)
  (: f (-> (i : Integer where (< i size)) Integer))
  (define (f i) (set! size (+ size 1)) i))
;; a place that the numbers rule out is never reached
(good "never reached"
  (: at (-> (v : (Vectorof Integer)) (i : Integer where (<= 0 i) (< i (vector-length v))) Integer))
  (define (at v i) (if (< i (vector-length v)) (vector-ref v i) #f))
  (: half (-> Integer Integer))
  (define (half n) (if (= (* 2 n) 1) "no whole number" n))
  (list (at (vector 1 2 3) 2) (half 7))
  (3 7))
(bad "one too far"
  (: at (-> (v : (Vectorof Integer)) (i : Integer where (<= 0 i) (<= i (vector-length v))) Integer))
  (define (at v i) (if (< i (vector-length v)) (vector-ref v i) #f))
  (+ 1 (at (vector 1 2 3) 3)))
(refused "odd constant"
  (: half (-> (n : Integer where (even? n)) Integer)) (define (half n) (quotient n 2)) (half 5))
(refused "no letter"
  (: code (-> (c : Char where (char-alphabetic? c)) Integer)) (define (code c) 1) (code #\1))
(good "logarithm of what was tested"
  (: ln (-> Integer Real)) (define (ln x) (if (< 0 x) (log x) 0)) (< 0.6 (ln 2) 0.7) #t)
(strict "a square is never negative"      ; that is known of whole numbers only
  (: distance (-> Real Real Real))
  (define (distance x y) (sqrt (+ (* x x) (* y y))))
  (distance 3 4))

;;; From a real number to a whole one.
(good "whole part"
  (: whole (-> Real Integer))
  (define (whole x) (if (finite? x) (exact (floor x)) 0))
  (list (whole 2.5) (whole 7/2) (whole +inf.0))
  (2 3 0))
(bad "whole part without floor"
  (: whole (-> Real Integer))
  (define (whole x) (if (finite? x) (exact x) 0))
  (vector-ref (vector 1 2 3) (whole 0.5)))
(good "percent"
  (: percent (-> Natural (n : Natural where (< 0 n)) Integer))
  (define (percent a n) (exact (round (* 100 (/ a n)))))
  (percent 1 3)
  33)

;;; What a length says about the list.
(good "length is three"
  (: middle (-> (Listof Integer) Integer))
  (define (middle l) (if (= (length l) 3) (cadr l) 0))
  (list (middle '(1 2 3)) (middle '(1 2)))
  (2 0))
(bad "length is one"
  (: middle (-> (Listof Integer) Integer))
  (define (middle l) (if (= (length l) 1) (cadr l) 0))
  (middle '(1)))

;;; Whole numbers as types, products, and what is known of the parts of a list.
(good "bit"
  (define-type Bit (U 0 1))
  (: flip (-> Bit Bit))
  (define (flip b) (- 1 b))
  (list (flip 0) (flip 1))
  (1 0))
(strict "bit 2"
  (define-type Bit (U 0 1))
  (: flip (-> Bit Bit))
  (define (flip b) (- 2 b))
  (flip 0))
(good "bit list"
  (define-type Bit (U 0 1))
  (: value (-> (Listof Bit) Natural))
  (define (value l) (let loop ((l l) (n 0)) (if (null? l) n (loop (cdr l) (+ (* 2 n) (car l))))))
  (value '(1 0 1))
  5)
(good "bits"
  (define-type Bit (U 0 1))
  (: bits (-> Natural (Listof Bit)))
  (define (bits n)
    (let loop ((n n) (out '()))
      (: out (Listof Bit))
      (if (= n 0) out (loop (quotient n 2) (cons (remainder n 2) out)))))
  (bits 6)
  (1 1 0))
(good "bits 2"
  (define-type Bit (U 0 1))
  (: bits (-> Natural (Listof Bit)))
  (define (bits n) (if (= n 0) '() (cons (remainder n 2) (bits (quotient n 2)))))
  (bits 6)
  (0 1 1))
(strict "wrong bit"
  (define-type Bit (U 0 1))
  (: f (-> Bit Integer))
  (define (f b) b)
  (f 2))
(good "test for bit"
  (define-type Bit (U 0 1))
  (: f (-> Integer (U Bit #f)))
  (define (f n) (if (or (= n 0) (= n 1)) n #f))
  (f 1)
  1)
(good "vector of bits"
  (define-type Bit (U 0 1))
  (: v (Vectorof Bit))
  (define v (make-vector 3 0))
  (vector-set! v 0 1)
  v
  #(1 0 0))
(good "factorial"
  (: fact (-> Natural (r : Natural where (< 0 r))))
  (define (fact n) (if (= n 0) 1 (* n (fact (- n 1)))))
  (fact 5)
  120)
(good "power"
  (: power (-> (b : Natural where (< 0 b)) Natural (r : Natural where (< 0 r))))
  (define (power b n) (if (= n 0) 1 (* b (power b (- n 1)))))
  (power 2 5)
  32)
(good "product at least"
  (: f (-> (a : Natural) (b : Natural where (< 0 b)) (r : Natural where (<= a r))))
  (define (f a b) (* a b))
  (f 2 5)
  10)
(strict "product at least"
  (: f (-> (a : Natural) (b : Natural) (r : Natural where (<= a r))))
  (define (f a b) (* a b))
  (f 2 0))
(good "sum of naturals"
  (: sum (-> (Listof Natural) Natural))
  (define (sum l) (let loop ((l l) (n 0)) (if (null? l) n (loop (cdr l) (+ n (car l))))))
  (sum '(1 0 1))
  2)
(good "sum of naturals, with a name"
  (: sum (-> (Listof Natural) Natural))
  (define (sum l)
    (let loop ((l l) (n 0)) (if (null? l) n (let ((x (car l))) (loop (cdr l) (+ n x))))))
  (sum '(1 0 1))
  2)
(good "sum of bits"
  (: sum (-> (Listof (U 0 1)) Natural))
  (define (sum l) (let loop ((l l) (n 0)) (if (null? l) n (loop (cdr l) (+ n (car l))))))
  (sum '(1 0 1))
  2)
(good "bits, twice"
  (: value (-> (Listof (U 0 1)) Natural))
  (define (value l) (let loop ((l l) (n 0)) (if (null? l) n (loop (cdr l) (+ (* 2 n) (car l))))))
  (value '(1 0 1))
  5)
(good "bits, direct"
  (: value (-> (Listof (U 0 1)) Natural))
  (define (value l) (if (null? l) 0 (+ (* 2 (value (cdr l))) (car l))))
  (value '(1 0 1))
  5)
(good "naturals, twice"
  (: value (-> (Listof Natural) Natural))
  (define (value l) (let loop ((l l) (n 0)) (if (null? l) n (loop (cdr l) (+ (* 2 n) (car l))))))
  (value '(1 0 1))
  5)
(good "constants with an imaginary part"
  (define (f x) (list (eqv? 1+2i 3+4i) (case 1+2i ((3+4i) 1) (else 2)) (= x 1+2i)))
  (f 5)
  (#f 2 #f))
;;; What can stand in a type.
(define-syntax fine (syntax-rules () ((_ name form ...) (test-equal name '() (printed '(form ...))))))
(good "a variable that is defined before"
  (define size 3)
  (: at (-> (row : Natural where (< row size)) Integer))
  (define (at row) row)
  (at 2)
  2)
(good "a variable that is defined later"
  (: at (-> (row : Natural where (< row size)) Integer))
  (define (at row) row)
  (define size 3)
  (at 2)
  2)
(refused "it is not large enough"
  (: at (-> (row : Natural where (< row size)) Integer))
  (define (at row) row)
  (define size 3)
  (at 3))
(says "a variable that is assigned"
  ("at: in (: at (-> (row : Natural where (< row size)) Integer))"
   "   a type can mention the parameters before it, and variables that are never assigned, and this is neither: size")
  (: size Natural)
  (define size 3)
  (: at (-> (row : Natural where (< row size)) Integer))
  (define (at row) row)
  (set! size 4))
(good "a field that nobody can write"
  (: make-box (-> Natural Box))
  (define-record-type Box (make-box size) box? (size box-size))
  (: less (-> (b : Box where (< 0 (box-size b))) Natural))
  (define (less b) (- (box-size b) 1))
  (let ((b (make-box 3))) (if (< 0 (box-size b)) (less b) 0))
  2)
(says "a field that can change"
  ("less: in (: less (-> (b : Box where (< 0 (box-size b))) Natural))"
   "   this field can be changed, and so a type cannot read it: (box-size b)")
  (: make-box (-> Natural Box))
  (define-record-type Box (make-box size) box? (size box-size set-size!))
  (: less (-> (b : Box where (< 0 (box-size b))) Natural))
  (define (less b) (- (box-size b) 1)))
(says "a length of the program's own"
  ("at: in (: at (-> (v : Vector) (i : Natural where (< i (vector-length ...))) ...))"
   "   here this is not the one of standard Scheme, and so a type cannot use it: vector-length")
  (define (vector-length v) 5)
  (: at (-> (v : Vector) (i : Natural where (< i (vector-length v))) Any))
  (define (at v i) i))
(says "a type in a test of its own"
  ("in (define-type T (x : (U Integer (Listof T)) where (if x 1 2)))"
   "   this type stands in a test of its own")
  (define-type T (x : (U Integer (Listof T)) where (if x 1 2))))
(says "two types that need each other"
  ("in (define-type B (x : A where (< x 1)))" "   this type stands in a test of its own")
  (define-type A (x : B where (< x 1)))
  (define-type B (x : A where (< x 1))))
(good "a type that needs one after it"
  (define-type Small (i : Digit where (< i 5)))
  (define-type Digit (i : Natural where (< i 10)))
  (: f (-> Small Digit))
  (define (f i) (+ i 5))
  (f 4)
  9)
(good "a constant"
  (: f (-> (x : Symbol where (not (eq? x 'no))) (U 'yes 'maybe)))
  (define (f x) (if (eq? x 'yes) x 'maybe))
  (f 'yes)
  yes)
(good "one of a list"
  (: f (-> (x : Symbol where (memq x '(a b))) (U 'a 'b)))
  (define (f x) x)
  (f 'a)
  a)
(bad "none of the list"
  (: f (-> (x : Symbol where (memq x '(a b))) Integer))
  (define (f x) (if (eq? x 'a) 1 (if (eq? x 'b) 2 (car x))))
  (f 'c))

;;; What is known of a value that nobody has named.
(good "a call says something of its arguments"
  (: check! (-> (n : Integer) (m : Integer) (r : #t where (< n m))))
  (define (check! n m) (if (< n m) #t (error "too large" n)))
  (: at (-> (Vectorof Integer) Natural Integer))
  (define (at v i) (check! i (vector-length v)) (vector-ref v i))
  (at (vector 1 2) 1)
  2)
(bad "and it can be too little"
  (: check! (-> (n : Integer) (m : Integer) (r : #t where (<= n m))))
  (define (check! n m) (if (<= n m) #t (error "too large" n)))
  (: at (-> (Vectorof Integer) Natural Integer))
  (define (at v i) (check! i (vector-length v)) (vector-ref v i))
  (at (vector 1 2) 2))
(good "sizes of what is put together"
  (list (vector-ref (vector-map (lambda (x) x) (vector 1)) 0)
        (list-ref (map (lambda (x) x) (list 1 2)) 1)
        (string-ref (string-append "a" "bc" (string #\d)) 3)
        (bytevector-u8-ref (bytevector 1 2) 1)
        (vector-ref (vector-append (vector 1) (vector 2 3)) 2))
  (1 2 #\d 2 3))
(good "what is written in the program has a size, too"
  (define-type Two (b : Bytevector where (= 2 (bytevector-length b))))
  (define b #u8(1 2 3))
  (list (vector-ref #(1 2) 1) (list-ref '(1 2) 1) (string-ref "ab" 1) (bytevector-u8-ref b 2)
        (bytevector-u8-ref (car (ann '(#u8(1 2)) (Listof Two))) 1))
  (2 2 #\b 3 2))
(bad "one too far in bytes that are written there" (bytevector-u8-ref #u8(1 2 3) 3))
(refused "and one byte is not two"
  (define-type Two (b : Bytevector where (= 2 (bytevector-length b))))
  (ann '(#u8(1)) (Listof Two)))
(bad "one too far in a string" (string-ref (string-append "a" "bc" (string #\d)) 4))
(bad "one too far in a vector" (vector-ref (vector-append (vector 1) (vector 2 3)) 3))
(bad "one too far in a list" (list-ref (map (lambda (x) x) (list 1 2)) 2))
(good "a list that is one longer"
  (: up-to (-> (n : Natural) (l : (Listof Integer) where (= (length l) n))))
  (define (up-to n) (if (= n 0) '() (let ((r (up-to (- n 1)))) (cons n r))))
  (up-to 3)
  (3 2 1))
(strict "and one that is two longer"
  (: up-to (-> (n : Natural) (l : (Listof Integer) where (= (length l) n))))
  (define (up-to n) (if (= n 0) '() (cons n (cons n (up-to (- n 1))))))
  (up-to 0))
(good "a list of vectors that are not empty"
  (: f (-> (Listof (v : (Vectorof Real) where (< 0 (vector-length v)))) Real))
  (define (f l) (if (null? l) 0 (vector-ref (car l) 0)))
  (f (list (vector 7)))
  7)
(bad "one of them is empty"
  (: f (-> (Listof (v : (Vectorof Real) where (< 0 (vector-length v)))) Real))
  (define (f l) (if (null? l) 0 (vector-ref (car l) 0)))
  (f (list (vector))))
(good "ann keeps the size" (vector-ref (ann (vector 1 2) (Vectorof Real)) 1) 2)
(bad "ann, one too far" (vector-ref (ann (vector 1 2) (Vectorof Real)) 2))
(bad "a vector that is another one later"
  (: v (Vectorof Real))
  (define v (make-vector 10 0))
  (define (f) (vector-ref v 9))
  (define (g) (set! v (vector)))
  (g)
  (f))
(good "what a loop ends with"
  (: last (-> (n : Natural) Integer))
  (define (last n)
    (let ((i (ann (let loop ((i 0)) (if (= i n) i (loop (+ i 1)))) (r : Natural where (= r n)))))
      (vector-ref (make-vector (+ n 1) 0) i)))
  (last 3)
  0)
(bad "an index from a test is good for the text that was tested"
  (: position (-> Char (s : String) (i : Natural where (<= i (string-length s)))
                  (U #f (r : Natural where (< r (string-length s))))))
  (define (position c s i)
    (cond ((= i (string-length s)) #f)
          ((char=? c (string-ref s i)) i)
          (else (position c s (+ i 1)))))
  (let ((i (position #\l "hall" 0))) (if i (string-ref "ha" i) #\a)))

;;; `eq?` and large numbers: it can say no to two that are the same (R7RS, 6.1).
(strict "eq? says no, and this says nothing"
  (: f (-> (n : Integer) (m : Integer) (r : (U #t #f) where (or r (< n m) (< m n)))))
  (define (f n m) (eq? n m))
  (f 1 1))
(good "eqv? says it"
  (: f (-> (n : Integer) (m : Integer) (r : (U #t #f) where (or r (< n m) (< m n)))))
  (define (f n m) (eqv? n m))
  (f 1 1)
  #t)
(good "< says it"
  (: f (-> (n : Integer) (m : Integer) (r : Boolean where (or r (<= m n)) (or (not r) (< n m)))))
  (define (f n m) (< n m))
  (f 1 1)
  #f)
(strict "< does not say this"
  (: f (-> (n : Integer) (m : Integer) (r : Boolean where (or r (< m n)))))
  (define (f n m) (< n m))
  (f 1 1))

;;; Programs, with lines only at their procedures.
(good "turning a vector round"
  (: swap! (All (A) (-> (v : (Vectorof A)) (i : Natural where (< i (vector-length v)))
                        (j : Natural where (< j (vector-length v))) Void)))
  (define (swap! v i j)
    (let ((old (vector-ref v i))) (vector-set! v i (vector-ref v j)) (vector-set! v j old)))
  (: turn-round! (All (A) (-> (Vectorof A) Void)))
  (define (turn-round! v)
    (: from (-> Natural (j : Integer where (< j (vector-length v))) Void))
    (define (from i j) (if (< i j) (begin (swap! v i j) (from (+ i 1) (- j 1)))))
    (from 0 (- (vector-length v) 1)))
  (define v (vector 'a 'b 'c 'd))
  (turn-round! v)
  (vector->list v)
  (d c b a))
(good "a memory"
  (: fibonacci (-> Natural Natural))
  (define (fibonacci n)
    (: known (Vectorof (U Natural #f)))
    (define known (make-vector (+ n 1) #f))
    (: f (-> (i : Natural where (<= i n)) Natural))
    (define (f i)
      (or (vector-ref known i)
          (let ((new (if (< i 2) i (+ (f (- i 1)) (f (- i 2))))))
            (vector-set! known i new)
            new)))
    (f n))
  (fibonacci 50)
  12586269025)
(bad "a memory that is one too small"
  (: fibonacci (-> Natural Natural))
  (define (fibonacci n)
    (: known (Vectorof (U Natural #f)))
    (define known (make-vector n #f))
    (: f (-> (i : Natural where (<= i n)) Natural))
    (define (f i)
      (or (vector-ref known i)
          (let ((new (if (< i 2) i (+ (f (- i 1)) (f (- i 2))))))
            (vector-set! known i new)
            new)))
    (f n))
  (fibonacci 5))

;;; A condition means what it means in a program.  Each test, about two values, is asked of the checker
;;; with (f x y), and run.  A yes where the program says no, or where it ends with an error, would be a
;;; hole.  A no where the program says yes is right only if the test makes no sense for all values of
;;; the types: then the line itself is refused.
(define values-to-try
  (cond-expand (patina-tree-walker '(0 1.5 #f a (1) "ab"))       ; there it takes long
               (else '(-1 0 1 2 1.5 #t #f a () (1) (1 2) "" "ab" #\a))))
(define tests-to-try
  '((< x y) (<= x y) (= x y) (> x y) (>= x y) (< x 1 y) (= x 1) (not (= x 1)) (< (+ x 1) y)
    (= (* 2 x) y) (<= (* x x) y) (< (- x) y) (= (- x y 1) 0) (zero? x) (positive? x) (negative? x)
    (not (negative? x)) x (not x) (and x y) (or x y) (and (not x) (= y 0)) (or (not x) (< 0 x))
    (pair? x) (null? x) (exact-integer? x) (string? x) (symbol? x) (boolean? x) (procedure? x) (char? x)
    (not (pair? x)) (and (pair? x) (exact-integer? (car x)) (= (car x) 1)) (and (pair? x) (pair? (cdr x))) (= (car x) 1)
    (or (null? x) (not (pair? x)) (pair? (cdr x))) (= (length x) 1)
    (and (list? x) (= (length x) 1)) (< 0 (length x)) (= (string-length x) y)
    (and (string? x) (= (string-length x) 2))
    (or (string? x) (< x y)) (and (exact-integer? x) (exact-integer? y) (< x y))
    (and (exact-integer? x) (= (* 2 x) 2))
    (not (or (pair? x) (null? x))) (not (and x y)) (eq? x 'a) (eqv? x 1) (equal? x #t) (not (eq? x 'a))
    (memv x '(1 2)) (memq x '(a b)) (not (memq x '(a #f))) (and) (or) (not (and)) (eq? x '())
    (or (= x y) (not (= x y))) (or (< x y) (< y x)) (not (or (< x y) (< y x))) (eqv? x #f)))
(define (meanings-that-differ)
  (define (forms test t . call) `((: f (-> (x : ,t) (y : ,t where ,test) Any)) (define (f x y) 1) ,@call))
  (define out '())
  (define (mentions-y? e) (if (pair? e) (or (mentions-y? (car e)) (mentions-y? (cdr e))) (eq? e 'y)))
  (define (ask test t xs ys)
    (if (accepted? (forms test t))
        (for-each
         (lambda (x)
           (for-each
            (lambda (y)
              (let ((said (accepted? (forms test t `(f ',x ',y)))))
                (if (not (eq? said (eq? #t (run `((let ((x ',x) (y ',y)) (if ,test #t #f)))))))
                    (set! out (cons (list test x y (if said 'accepted 'refused)) out)))))
            ys))
         xs)
        (set! left-out (cons (cons t test) left-out))))
  (for-each (lambda (test)
              (ask test 'Integer '(-1 0 1 2) (if (mentions-y? test) '(-1 0 2) '(0)))
              (ask test 'Any values-to-try (if (mentions-y? test) '(0 #f a) '(0))))
            tests-to-try)
  (reverse out))
(define left-out '())
(test-equal "what a test means" '() (meanings-that-differ))
(test-equal "so many tests make no sense for all values of a type" 40 (length left-out))


;;; What is said about a line that is not written right
(says "a macro as a test"
  ("in (: f (-> (i : Integer where (small i)) Integer))"
   "   small is a macro, and not a value")
  (define-syntax small (syntax-rules () ((_ x) (< x 5))))
  (: f (-> (i : Integer where (small i)) Integer))
  (define (f i) i))
(says "a macro in a test"
  ("in (: f (-> (i : Integer where (< i lim)) Integer))"
   "   lim is a macro, and not a value")
  (define-syntax lim (syntax-rules () ((_ x) (< x 5))))
  (: f (-> (i : Integer where (< i lim)) Integer))
  (define (f i) i))
(says "a name and no type"
  ("f: in (: f (-> (i :) Integer))"
   "   I want (name : type) or (name : type where test ...): (i :)")
  (: f (-> (i : ) Integer))
  (define (f i) i))
(says "a test without where"
  ("f: in (: f (-> (i : Integer (< i 5)) Integer))"
   "   I want (name : type) or (name : type where test ...): (i : Integer (< i 5))")
  (: f (-> (i : Integer (< i 5)) Integer))
  (define (f i) i))
(says "a test of nothing"
  ("f: in (: f (-> (i : Integer where (not)) Integer))"
   "   the number of arguments is not right: (not)")
  (: f (-> (i : Integer where (not)) Integer))
  (define (f i) i))
(says "a number for a test"
  ("f: in (: f (-> (i : Integer where 5) Integer))"
   "   this is not a test: 5")
  (: f (-> (i : Integer where 5) Integer))
  (define (f i) i))
(says "a test with if"
  ("f: in (: f (-> (i : Integer where (if (< i 1) #t)) Integer))"
   "   the number of arguments is not right: (if (< i 1) #t)")
  (: f (-> (i : Integer where (if (< i 1) #t)) Integer))
  (define (f i) i))
(says "a test that no type can use"
  ("f: in (: f (-> (i : Integer where (square i)) Integer))"
   "   this is not a test that a type can use: (square i)")
  (: f (-> (i : Integer where (square i)) Integer))
  (define (f i) i))
(says "eq? of two names"
  ("f: in (: f (-> (i : Integer) (j : Any where (eq? i j)) Integer))"
   "   a type can ask for symbols, #t, #f and '() this way, and not for: j")
  (: f (-> (i : Integer) (j : Any where (eq? i j)) Integer))
  (define (f i j) i))
(says "a name that nobody knows"
  ("f: in (: f (-> (i : Integer where (< i j)) Integer))"
   "   nothing with this name is known here: j")
  (: f (-> (i : Integer where (< i j)) Integer))
  (define (f i) i))
(says "an element of a vector in a test"
  ("f: in (: f (-> (v : (Vectorof Integer) where (< (vector-ref v 0) 1)) ...))"
   "   this cannot stand in a type: (vector-ref v 0)")
  (: f (-> (v : (Vectorof Integer) where (< (vector-ref v 0) 1)) Integer))
  (define (f v) 1))
;; The parts of a list have the names that they have in a program.
(good "the second element"
  (: half (-> (l : (List Integer Integer) where (< 0 (cadr l))) (r : Integer where (= r (cadr l)))))
  (define (half l) (if (< (quotient (car l) (cadr l)) 0) (car (cdr l)) (cadr l)))
  (half '(5 2))
  2)
(good "an element of an element"
  (: rate (-> (l : (List (List Integer) Integer) where (not (= 0 (caar l)))) Integer))
  (define (rate l) (quotient (cadr l) (car (car l))))
  (rate '((5) 11))
  2)
(bad "the second element is 0"
  (: rate (-> (l : (List Integer Integer) where (not (= 0 (cadr l)))) Integer))
  (define (rate l) (quotient (car l) (cadr l)))
  (rate '(5 0)))
(bad "the second is good, and the first divides"
  (: rate (-> (l : (List Integer Integer) where (not (= 0 (cadr l)))) Integer))
  (define (rate l) (quotient (cadr l) (car l)))
  (rate '(0 5)))
(says "the second element of a list that need not have one"
  ("f: in (: f (-> (l : (Listof Integer) where (< 0 (cadr l))) Integer))"
   "   in a condition this has to be (Pairof Any (Pairof Any Any)): l")
  (: f (-> (l : (Listof Integer) where (< 0 (cadr l))) Integer))
  (define (f l) 1))
(says "a string where a number has to be"
  ("f: in (: f (-> (v : String where (< v 1)) Integer))"
   "   in a condition this has to be Real: v")
  (: f (-> (v : String where (< v 1)) Integer))
  (define (f v) 1))
(says "a number that need not be whole"
  ("f: in (: f (-> (x : Real where (< (* 2 x) 1)) Integer))"
   "   in a condition this has to be Integer: x")
  (: f (-> (x : Real where (< (* 2 x) 1)) Integer))
  (define (f v) 1))
(says "five factors"
  ("f: in (: f (-> (a : Integer) (b : Integer) (c : Integer where (< (* ...) ...)) ...))"
   "   this product is too large for a type: (* a a b b c)")
  (: f (-> (a : Integer) (b : Integer) (c : Integer where (< (* a a b b c) 1)) Integer))
  (define (f a b c) 1))
(says "a half in a test"
  ("f: in (: f (-> (a : Integer where (< a 1/2)) Integer))"
   "   this cannot stand in a type: 1/2")
  (: f (-> (a : Integer where (< a 1/2)) Integer))
  (define (f a) 1))
(says "a result that is not more than it was"
  ("f: in (define (f a) a)"
   "   a is Integer and has to be (r : Integer where (< a r))")
  (: f (-> (a : Integer) (r : Integer where (< a r))))
  (define (f a) a))

;;; A new vector is made for what is wanted, even if its length has to be that of another argument.
(good "two new vectors of the same length"
  (: d (-> (v : (Vectorof Real)) (w : (Vectorof Real) where (= (vector-length w) (vector-length v))) Real))
  (define (d v w) (if (= 0 (vector-length v)) 0 (vector-ref w (- (vector-length v) 1))))
  (d (vector 1 2 3) (vector 4 5 6))
  6)
(says "two new vectors, and one is shorter"
  ("in (d (vector 1 2 3) (vector 4 5))"
   "   I cannot see that (<= (vector-length (vector 1 2 3)) (vector-length (vector 4 5)))"
   "   it is not so if (= (vector-length (vector 4 5)) 2) and (= (vector-length (vector 1 2 3)) 3)")
  (: d (-> (v : (Vectorof Real)) (w : (Vectorof Real) where (= (vector-length w) (vector-length v))) Real))
  (define (d v w) 1)
  (d (vector 1 2 3) (vector 4 5)))
;;; One mistake is one complaint, and what comes after it still gets a look.
(says "what is read there is known"
  ("f: in (vector-ref v i)" "   I cannot see that (<= 0 i)" "   it is not so if (= i -1)")
  (: f (-> (Vectorof Integer) Integer Integer))
  (define (f v i) (let ((y (vector-ref v i))) (+ y 1))))
(says "if the first was right, nobody would get to the second"
  ("in (vector-ref (vector 1 2) 2)"
   "   I cannot see that (< 2 (vector-length (vector 1 2)))"
   "   it is not so if (= (vector-length (vector 1 2)) 2)"
   "in (car 5)" "   5 has to be (Pairof Any Any)")
  (vector-ref (vector 1 2) 2)
  (car 5))

;;; How long a list is says what it is made of, in both directions.
(good "a list of three"
  (: three (-> Any (U (List Any Any Any) #f)))
  (define (three x) (and (list? x) (= (length x) 3) x))
  (list (three '(1 2 3)) (three '(1 2)) (three 5))
  ((1 2 3) #f #f))
(good "a whole grammar"
  (define-type Exp (U Integer (List 'add Exp Exp)))
  (: exp? (-> Any Boolean : Exp))
  (define (exp? x)
    (or (exact-integer? x)
        (and (list? x) (= (length x) 3) (eq? (car x) 'add) (exp? (cadr x)) (exp? (caddr x)))))
  (: size (-> Any Integer))
  (define (size x) (cond ((not (exp? x)) 0) ((pair? x) (+ (size (cadr x)) (size (caddr x)))) (else 1)))
  (map size '((add 1 (add 2 3)) (add 1) 7))
  (3 0 1))
(bad "one more"
  (: three (-> Any (U (List Any Any Any) #f)))
  (define (three x) (and (list? x) (= (length x) 4) x))
  (let ((l (three '(1 2 3 4)))) (if (and l (pair? (cdddr l))) (car 5) 0)))
(bad "or more"
  (: three (-> Any (U (List Any Any Any) #f)))
  (define (three x) (and (list? x) (>= (length x) 3) x))
  (let ((l (three '(1 2 3 4)))) (if (and l (pair? (cdddr l))) (car 5) 0)))
(says "a grammar with four"
  ("exp?: in (if (exact-integer? x) #t (and (list? x) (>= (length x) 3) (eq? ...) ...))"
   "   this can say yes, and I cannot see that x is Exp then")
  (define-type Exp (U Integer (List 'add Exp Exp)))
  (: exp? (-> Any Boolean : Exp))
  (define (exp? x)
    (if (exact-integer? x) #t
        (and (list? x) (>= (length x) 3) (eq? (car x) 'add) (exp? (cadr x)) (exp? (caddr x))))))
;;; What the attackers of #1311 found.
;; Nobody gets to the second loop in the first round of the first one.
(good "a loop after a loop"
  (: f (-> Integer Any))
  (define (f a)
    (let loop ((i (min a 0)) (n 0))
      (if (< n 1) (loop (+ i 1) (+ n 1)) (let down ((j a)) (if (> j 0) (down (- j 1)) 0)))))
  (f 3)
  0)
(bad "a loop after a loop, and a mistake in it"
  (: f (-> Integer Any))
  (define (f a)
    (let loop ((i (min a 0)) (n 0))
      (if (< n 1) (loop (+ i 1) (+ n 1)) (let down ((j a)) (if (> j 0) (down (- j 1)) (car 5))))))
  (f 3))
(good "a loop that nobody gets to"
  (: f (-> Integer Any))
  (define (f b)
    (let ((x (min -7 b))) (if (positive? (abs x)) 0 (let loop ((i b)) (if (= i 0) 0 (loop i))))))
  (f 3)
  0)
;; Of a new vector it is not said at first that there may be numbers below 0 in it.
(good "a table of natural numbers"
  (: fib (-> Natural Natural))
  (define (fib n)
    (let ((t (make-vector (+ n 2) 0)))
      (vector-set! t 1 1)
      (do ((i 2 (+ i 1))) ((> i n) (vector-ref t n))
        (vector-set! t i (+ (vector-ref t (- i 1)) (vector-ref t (- i 2)))))))
  (fib 30)
  832040)
(good "and one of others"
  (: f (-> Integer Integer))
  (define (f n) (let ((t (make-vector 2 0))) (vector-set! t 1 n) (vector-ref t 1)))
  (f -5)
  -5)
(bad "and one of others, that are taken for natural ones"
  (: f (-> Integer Natural))
  (define (f n) (let ((t (make-vector 2 0))) (vector-set! t 1 n) (vector-ref t 1)))
  (vector-ref (vector 1 2) (f -5)))
(bad "somebody else puts them in"
  (: put! (-> (Vectorof Integer) Any))
  (define (put! v) (vector-fill! v -1))
  (: f (-> Natural))
  (define (f) (let ((t (make-vector 2 0))) (put! t) (vector-ref t 1)))
  (vector-ref (vector 1 2) (f)))
(good "a vector of its own indexes"
  (: parents (-> (n : Natural) (Vectorof (q : Natural where (< q n)))))
  (define (parents n)
    (if (= n 0) (vector)
        (let ((v (make-vector n 0))) (do ((i 0 (+ i 1))) ((= i n) v) (vector-set! v i i)))))
  (parents 3)
  #(0 1 2))
(good "made for a condition about a variable"
  (: f (-> (n : Natural where (< 0 n)) (Vectorof (q : Natural where (< q n)))))
  (define (f n) (make-vector n 0))
  (f 2)
  #(0 0))
(bad "made for a condition that does not hold"
  (: f (-> (n : Natural) (Vectorof (q : Natural where (< q n)))))
  (define (f n) (vector 0))
  (: g (-> (n : Natural) Any))
  (define (g n) (vector-ref (make-vector n 0) (vector-ref (f n) 0)))
  (g 0))
(says "and what it says then"
  ("f: in (vector 0)" "   I cannot see that (< 0 n)" "   it is not so if (= n 0)")
  (: f (-> (n : Natural) (Vectorof (q : Natural where (< q n)))))
  (define (f n) (vector 0)))
(says "a condition about something that comes later"
  ("f: in (: f (-> (i : Natural where (< i (vector-length v))) (v : Vector) ...))"
   "   this comes further on, so the condition has to stand there: v")
  (: f (-> (i : Natural where (< i (vector-length v))) (v : Vector) Any))
  (define (f i v) (vector-ref v i)))
(says "a condition about another field"
  ("in (: make-stack (-> (d : Vector) (t : Natural where (<= t (vector-length ...))) ...))"
   "   the type of a field can only mention this field, and no other one: d")
  (: make-stack (-> (d : Vector) (t : Natural where (<= t (vector-length d))) stack))
  (define-record-type stack (make-stack d t) stack? (d stack-d) (t stack-t)))
(says "a name without a colon"
  ("f: in (: f (-> (i Natural) Any))"
   "   there is no type with this name, and a value with a name is written (i : Natural): (i Natural)")
  (: f (-> (i Natural) Any))
  (define (f i) i))

;; Some systems compute the last argument first, and then x stays 5 (#1427)
(refused "it is not known which argument is computed first"
  (: f (-> Integer))
  (define (f)
    (define x 5)
    (guard (e (#t 0)) (apply (begin (set! x "a") (lambda () 1)) (raise 1)))
    (+ x 1))
  (f))

;;; What was found when these repairs were attacked.
;; A size that a value of this type cannot have: nothing can come there, and that is no mistake
(good "the empty list or two elements, by the length"
  (: f (-> (U Null (List Any Any)) Any))
  (define (f x) (if (= (length x) 2) (cadr x) 0))
  (f '(1 2))
  2)
(good "longer than nothing, and nothing"
  (: f (-> (Listof Integer) Any))
  (define (f l) (let ((n (length l))) (if (null? l) (if (> n 0) (car l) 0) (car l))))
  (f '(4 5))
  4)
(good "two elements, and none after the first"
  (: f (-> (Listof Integer) Any))
  (define (f l) (if (= (length l) 2) (if (null? (cdr l)) (cadr l) (cadr l)) 0))
  (f '(4 5))
  5)
(bad "a no that says something else"
  (: f (-> (U Null (List Any Any)) Any))
  (define (f x) (if (= (length x) 2) 0 (cadr x)))
  (f '()))
;; A promise about the yes that only a size keeps, and none about the no
(good "two elements"
  (: two? (-> (Listof Any) Boolean : (List Any Any) / Nothing))
  (define (two? x) (= (length x) 2))
  (: f (-> (Listof Any) Any))
  (define (f l) (if (two? l) (cadr l) 0))
  (f '(1 2))
  2)
(good "some elements"
  (: some? (-> (Listof Integer) Boolean : (Pairof Integer (Listof Integer)) / Nothing))
  (define (some? x) (< 0 (length x)))
  (: f (-> (Listof Integer) Integer))
  (define (f l) (if (some? l) (car l) 0))
  (f '(3))
  3)
(good "an index"
  (: index? (-> (i : Integer) (v : Vector) Boolean : (j : Natural where (< j (vector-length v))) / Nothing))
  (define (index? i v) (and (<= 0 i) (< i (vector-length v))))
  (index? 1 (vector 1 2))
  #t)
(bad "one more than the index"
  (: index? (-> (i : Integer) (v : Vector) Boolean : (j : Natural where (< j (vector-length v))) / Nothing))
  (define (index? i v) (and (<= 0 i) (<= i (vector-length v))))
  (: f (-> Integer (Vectorof Integer) Any))
  (define (f i v) (if (index? i v) (vector-ref v i) 0))
  (f 1 (vector 5)))
;; A vector of which nobody says more is for any Integer, and for Naturals if these are needed
(good "a table of numbers that are taken out by a name"
  (define (f)
    (let ((v (make-vector 2 0)))
      (vector-set! v 1 3)
      (let ((n (vector-ref v 1))) (make-vector n 'a))))
  (f)
  #(a a a))
(bad "and one of them is below 0"
  (define (f)
    (let ((v (make-vector 2 0)))
      (vector-set! v 1 -3)
      (let ((n (vector-ref v 1))) (make-vector n 'a))))
  (f))
(good "a vector in a procedure for map"
  (define (g)
    (map (lambda (x) (let ((v (vector 0))) (vector-set! v 0 (- x 5)) (vector-ref v 0))) '(1 2)))
  (g)
  (-4 -3))
(good "a vector that is given back, and changed there"
  (define (new) (let ((v (make-vector 2 0))) v))
  (define (g) (let ((v (new))) (vector-set! v 0 -1) (vector-ref v 0)))
  (g)
  -1)
(good "rows that a loop collects"
  (: rows (-> Natural (Listof (Vectorof Integer))))
  (define (rows n)
    (let loop ((i 0) (l '()))
      (if (= i n) l
          (let ((v (make-vector 2 0))) (vector-set! v 0 (- i)) (loop (+ i 1) (cons v l))))))
  (rows 2)
  (#(-1 0) #(0 0)))
(good "rows in a grid"
  (: new-grid (-> Natural Natural (Vectorof (Vectorof Integer))))
  (define (new-grid w h)
    (let ((grid (make-vector h (vector))))
      (let loop ((i 0))
        (if (< i h)
            (let ((row (make-vector w 0))) (vector-set! grid i row) (loop (+ i 1)))
            grid))))
  (new-grid 2 1)
  #(#(0 0)))

;; A type can speak of a value inside of a procedure that has returned, and the next call has another one.
(test-group "what was true of another call"
  (bad "a length from inside"
    (: size (-> Natural Natural))
    (define (size i) (if (< 1 i) 3 1))
    (define (new i)
      (let ((n (size i)))
        (if (< i 2) (make-vector n 0)
            (ann (lambda (v) (if (< 1 n) (vector-ref v 1) 0))
                 (-> (v : (Vectorof Integer) where (= (vector-length v) n)) Integer)))))
    (define l (map new '(1 5)))
    (for-each (lambda (a) (for-each (lambda (b) (if (and (vector? a) (procedure? b)) (b a) 0)) l)) l)))

;; Found by the random programs (#1314).
(test-group "a name for no value at all"
  (good "alone" (define-type Index Nothing) (: get (-> Index Integer)) (define (get i) (vector-ref (vector 7 8 9) i)) 1 1)
  (good "with a condition" (define-type Index Nothing) (: get (-> (i : Index where (< i 3)) Integer))
        (define (get i) (vector-ref (vector 7 8 9) i)) 1 1)
  (bad "before its definition" (define-type Small (i : Index where (< i 3))) (define-type Index (n : Nothing where (<= 0 n)))
       (: get (-> Small Integer)) (define (get i) (vector-ref (vector 7 8 9) i)) (get 2) (car '())))

;;; What a reader of the course expected to be accepted (#1315).
(test-group "a comparison of numbers that need not be whole"
  (good "not 0, for a real number"
    (: inverse (-> Real Real))
    (define (inverse x) (if (= x 0) 0 (/ 1 x)))
    (list (inverse 4) (inverse 0) (inverse 0.5) (inverse 1/2))
    (1/4 0 2.0 2))
  (bad "not 1" (: inverse (-> Real Real)) (define (inverse x) (if (= x 1) 0 (/ 1 x))) (inverse 0))
  (bad "the wrong side" (: inverse (-> Real Real)) (define (inverse x) (if (= x 0) (/ 1 x) 0)) (inverse 0))
  (good "zero?" (: inverse (-> Rational Rational)) (define (inverse x) (if (zero? x) 0 (/ 1 x))) (inverse 2/3) 3/2)
  (good "positive?" (: inverse (-> Real Real)) (define (inverse x) (if (positive? x) (/ 1 x) 0)) (inverse 2) 1/2)
  (bad "not negative" (: inverse (-> Real Real)) (define (inverse x) (if (negative? x) 0 (/ 1 x))) (inverse 0))
  (good "between two" (: inverse (-> Real Real)) (define (inverse x) (if (< 0 x 10) (/ 1 x) 0)) (inverse 5) 1/5)
  (bad "0 is between them" (: inverse (-> Real Real)) (define (inverse x) (if (< -1 x 10) (/ 1 x) 0)) (inverse 0))
  (good "for anything" (: inverse (-> Any Any))
        (define (inverse x) (if (and (number? x) (not (= x 0))) (/ 1 x) 0)) (list (inverse 2) (inverse 0) (inverse "0"))
        (1/2 0 0))
  (good "what is needed" (: inverse (-> (x : Real where (not (= x 0))) Real))
        (define (inverse x) (/ 1 x))
        (: f (-> Real Real)) (define (f x) (if (= x 0) 0 (inverse x))) (+ (inverse 2) (f 4)) 3/4)
  (bad "0 is not what is needed" (: inverse (-> (x : Real where (not (= x 0))) Real))
       (define (inverse x) (/ 1 x)) (inverse 0))
  (good "tested as a real number, and whole then"
    (: get (-> Real (Vectorof Integer) Integer))
    (define (get x v) (if (and (<= 0 x) (< x (vector-length v)) (exact-integer? x)) (vector-ref v x) -1))
    (list (get 1 (vector 5 6)) (get 2 (vector 5 6)) (get 0.5 (vector 5 6)))
    (6 -1 -1))
  (bad "one too far"
    (: get (-> Real (Vectorof Integer) Integer))
    (define (get x v) (if (and (<= 0 x) (<= x (vector-length v)) (exact-integer? x)) (vector-ref v x) -1))
    (get 2 (vector 5 6)))
  (bad "not whole"
    (: get (-> Real (Vectorof Integer) Integer))
    (define (get x v) (if (and (<= 0 x) (< x (vector-length v))) (vector-ref v x) -1))
    (get 0.5 (vector 5 6)))
  ;; 0.0 is as large as 0, and of 0.0 it does not know more than that it is no whole number.
  (bad "as large as 0, and not 0"
    (: get (-> Real (Vectorof Integer) Integer))
    (define (get x v) (if (and (= x 0) (< 0 (vector-length v))) (vector-ref v x) -1))
    (get 0.0 (vector 5 6))))
(test-group "the value of a sum"
  (good "where it is wanted" (: f (-> Integer (n : Integer where (= n 3)))) (define (f x) (+ 1 2)) (list (f 0) (ann (* 2 3) 6)) (3 6))
  (says "another one" ("in (ann (- 3 1) 1)" "   (- 3 1) is 2 and has to be 1") (ann (- 3 1) 1))
  (says "one of two" ("f: in (if (= x 0) (+ 1 2) (* 4 1))" "   (* 4 1) is 4 and has to be (U 3 5)")
        (: f (-> Integer (U 3 5))) (define (f x) (if (= x 0) (+ 1 2) (* 4 1)))))
(test-group "apply, after a test of the length"
  (good "three" (: f (-> (Listof Integer) Integer))
        (define (add a b c) (+ a b c))
        (define (f l) (if (= (length l) 3) (apply add l) 0)) (list (f '(1 2 3)) (f '(1 2))) (6 0))
  (bad "two" (: add (-> Integer Integer Integer Integer)) (define (add a b c) (+ a b c))
       (: f (-> (Listof Integer) Integer)) (define (f l) (if (= (length l) 2) (apply add l) 0)) (f '(1 2)))
  (good "one before them" (: add (-> Integer Integer Integer Integer)) (define (add a b c) (+ a b c))
        (: f (-> (Listof Integer) Integer)) (define (f l) (if (= (length l) 2) (apply add 1 l) 0)) (f '(1 2)) 4)
  (good "a lambda" (: f (-> (Listof Integer) Integer))
        (define (f l) (if (= (length l) 2) (apply (lambda (a b) (- a b)) l) 0)) (f '(5 1)) 4)
  (bad "a string is wanted" (: f (-> (Listof Integer) Integer))
       (define (f l) (if (= (length l) 2) (apply (lambda (a b) (string-length b)) l) 0)) (f '(5 1)))
  (good "a condition" (: f (-> (l : (Listof Integer) where (= (length l) 2)) Integer)) (define (f l) (apply - l)) (f '(5 1)) 4)
  (says "the second must not be 0" ("f: in (apply quotient l)" "   I cannot see that (not (= (car (cdr l)) 0))"
                                    "   it is not so if (= (car (cdr l)) 0)")
        (: f (-> (Listof Integer) Integer)) (define (f l) (if (= (length l) 2) (apply quotient l) 0)))
  (good "and is not" (: f (-> (Listof Integer) Integer))
        (define (f l) (if (and (= (length l) 2) (not (= 0 (cadr l)))) (apply quotient l) 0)) (f '(7 2)) 3)
  (refused "one or two" (: add (-> Integer Integer Integer)) (define (add a b) (+ a b))
           (: f (-> (Listof Integer) Integer)) (define (f l) (if (<= 1 (length l) 2) (apply add l) 0))))

;;; What the types of the libraries need (#1315): a loop over the fixnums of SRFI 143, for one.
(test-group "what a yes of a procedure says"
  (good "of two numbers"
    (: less? (-> (a : Integer) (b : Integer) (r : Boolean where (if r (< a b) (<= b a)))))
    (define (less? a b) (< a b))
    (: get (-> Vector Natural Any)) (define (get v i) (if (less? i (vector-length v)) (vector-ref v i) 'none))
    (list (get (vector 1 2) 1) (get (vector 1 2) 2)) (2 none))
  (bad "the next one"
    (: less? (-> (a : Integer) (b : Integer) (r : Boolean where (if r (< a b) (<= b a)))))
    (define (less? a b) (< a b))
    (: get (-> Vector Natural Any))
    (define (get v i) (if (less? i (vector-length v)) (vector-ref v (+ i 1)) 'none)) (get (vector 1 2) 1))
  (good "a no"
    (: less? (-> (a : Integer) (b : Integer) (r : Boolean where (if r (< a b) (<= b a)))))
    (define (less? a b) (< a b))
    (: get (-> Vector Natural Any)) (define (get v i) (if (less? i (vector-length v)) 'some (- i (vector-length v))))
    (: from (-> Vector Natural Vector)) (define (from v i) (if (less? (vector-length v) i) v (vector-copy v i)))
    (list (get (vector 1 2) 5) (from (vector 1 2) 1)) (3 #(2)))
  (bad "a no, one too far"
    (: less? (-> (a : Integer) (b : Integer) (r : Boolean where (if r (< a b) (<= b a)))))
    (define (less? a b) (< a b))
    (: from (-> Vector Natural Any)) (define (from v i) (if (less? (vector-length v) i) v (vector-ref v i)))
    (from (vector 1 2) 2))
  (refused "a no that says too much"
    (: less? (-> (a : Integer) (b : Integer) (r : Boolean where (if r (< a b) (< b a)))))
    (define (less? a b) (< a b)))
  (good "or a value that is no yes"
    (: place (-> (l : (Listof Symbol)) Symbol (r : (U Natural #f) where (if r (< r (length l)) (= 0 0)))))
    (define (place l x)
      (let loop ((n (length l)) (i 0))
        (cond ((<= (length l) i) #f) ((eq? x (list-ref l i)) i) (else (loop n (+ i 1))))))
    (: name (-> (Listof Symbol) Symbol)) (define (name l) (let ((i (place l 'b))) (if i (list-ref l i) 'none)))
    (list (name '(a b)) (name '(a))) (b none))
  (good "a loop"
    (: less? (-> (a : Integer) (b : Integer) (r : Boolean where (if r (< a b) (<= b a)))))
    (define (less? a b) (< a b))
    (: total (-> (Vectorof Integer) Integer))
    (define (total v) (let loop ((i 0) (n 0)) (if (less? i (vector-length v)) (loop (+ i 1) (+ n (vector-ref v i))) n)))
    (total (vector 1 2 3)) 6))
(test-group "another name for a standard procedure"
  (good "less?"
    (: less? (-> (a : Integer) (b : Integer) (r : Boolean where (if r (< a b) (<= b a)))))
    (define less? <)
    (: get (-> Vector Natural Any)) (define (get v i) (if (less? i (vector-length v)) (vector-ref v i) 'none))
    (list (get (vector 1 2) 1) (get (vector 1 2) 2)) (2 none))
  (refused "of another one"
    (: less? (-> (a : Integer) (b : Integer) (r : Boolean where (if r (< a b) (<= b a))))) (define less? <=))
  (good "with any number too"
    (: less? (case-> (-> (a : Integer) (b : Integer) (r : Boolean where (if r (< a b) (<= b a))))
                     (-> Integer Integer Integer * Boolean)))
    (define less? <) (list (less? 1 2) (less? 1 2 2)) (#t #f))
  (good "plus"
    (: plus (-> (a : Integer) (b : Integer) (c : Integer where (= c (+ a b))))) (define plus +)
    (: get (-> (v : Vector where (= (vector-length v) 3)) Any)) (define (get v) (vector-ref v (plus 1 1)))
    (get (vector 1 2 3)) 3)
  (refused "minus is not plus"
    (: plus (-> (a : Integer) (b : Integer) (c : Integer where (= c (+ a b))))) (define plus -))
  (refused "a string"
    (: less? (-> (a : Integer) (b : String) (r : Boolean where (if r (= a a) (= a a))))) (define less? <)))
(test-group "a field in a type"
  (good "a record of the program"
    (: make-room (-> (size : Natural) room)) (define-record-type room (make-room size) room? (size room-size))
    (: place (-> (r : room) (i : Natural where (< i (room-size r))) Natural)) (define (place r i) (- (room-size r) i 1))
    (let ((r (make-room 3))) (if (< 2 (room-size r)) (place r 2) 9)) 0)
  (refused "one too far"
    (: make-room (-> (size : Natural) room)) (define-record-type room (make-room size) room? (size room-size))
    (: place (-> (r : room) (i : Natural where (<= i (room-size r))) Natural)) (define (place r i) (- (room-size r) i 1)))
  (good "a value with the name of its type"
    (: make-point (-> Integer point)) (define-record-type point (make-point x) point? (x point-x))
    (: get (-> (point : point where (< 0 (point-x point) 3)) Vector Any))
    (define (get point v) (if (= (vector-length v) 3) (vector-ref v (point-x point)) 0))
    (let ((p (make-point 2))) (if (< 0 (point-x p) 3) (get p (vector 7 8 9)) 'none)) 9)
  (bad "a value with the name of its type, and nobody has asked"
    (: make-point (-> Integer point)) (define-record-type point (make-point x) point? (x point-x))
    (: get (-> (point : point where (< 0 (point-x point) 3)) Vector Any))
    (define (get point v) (if (= (vector-length v) 3) (vector-ref v (point-x point)) 0))
    (get (make-point -1) (vector 7 8 9))))

(test-end)
