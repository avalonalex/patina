(import (scheme base) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")
(bad nan-is-not-ordered
  (: f (-> Real Vector Any))
  (define (f x v) (cond ((< x 0) 0) ((>= x 1) 1) (else (vector-ref v x))))
  (f +nan.0 (vector 1)))
(bad half (: f (-> (n : Natural) (v : (Vectorof Integer) where (< n (vector-length v))) Integer))
  (define (f n v) (vector-ref v (/ n 2))) (f 1 (vector 1 2)))
(bad inexact-index
  (: f (-> (Vectorof Integer) Integer))
  (define (f v) (if (< 0 (vector-length v)) (vector-ref v (sqrt 0.0)) 0))
  (f (vector 1)))
(bad string-longer
  (: f (-> String Char))
  (define (f s) (if (<= 0 (string-length s)) (string-ref s 0) #\a))
  (f ""))
(bad square-root-of-negative (: f (-> Integer Real)) (define (f n) (sqrt n)) (< (f -4) 1))
(bad expt-to-rational (: f (-> Integer Natural)) (define (f n) (expt 2 n)) (make-vector (f -1) 0))
(bad exact-of-infinity (: f (-> Real Rational)) (define (f x) (exact x)) (f +inf.0))
(good exact-of-a-finite-number
  (: f (-> Real Rational))
  (define (f x) (if (finite? x) (exact x) 0))
  (list (f 1.5) (f 3) (f +inf.0))
  (3/2 3 0))
(bad exact-of-a-number-that-is-not-nan
  (: f (-> Real Rational))
  (define (f x) (if (= x x) (exact x) 0))
  (f -inf.0))
(bad zero-to-a-negative-power
  (: f (-> Integer Integer Number))
  (define (f a b) (expt a b))
  (f 0 -1))
(good powers-of-two (: f (-> Natural Natural)) (define (f n) (quotient 1000 (expt 2 n))) (f 3) 125)
(refused strange-radix
  (: f (-> Integer Integer String))
  (define (f n r) (number->string n r))
  (f 5 1))
(good known-radix
  (: f (-> Integer String))
  (define (f n) (string-append "x" (number->string n 16)))
  (f 255)
  "xff")
(bad minus-below-zero (: f (-> Natural Natural)) (define (f n) (- n 1)) (make-vector (f 0) 0))
;; a condition with a name is still a condition
(good a-condition-with-a-name
  (define-type (Below (n : Integer)) (i : Integer where (<= 0 i) (< i n)))
  (: pick (-> (v : (Vectorof Symbol)) (Below (vector-length v)) Symbol))
  (define (pick v i) (vector-ref v i))
  (: five (Vectorof Integer))
  (define five (vector 1 2 3 4 5))
  (: at (-> (U #f (Below (vector-length five))) Integer))
  (define (at i) (if i (vector-ref five i) 0))
  (: all (-> (Listof (Below 5)) (Listof Integer)))
  (define (all l) (if (null? l) '() (cons (vector-ref (vector 5 4 3 2 1) (car l)) (all (cdr l)))))
  (list (pick (vector 'a 'b) 1) (at 4) (at #f) (all '(0 4)))
  (b 5 0 (5 1)))
(bad a-condition-with-a-name-that-is-not-met
  (define-type (Below (n : Integer)) (i : Integer where (<= 0 i) (< i n)))
  (: pick (-> (v : (Vectorof Symbol)) (Below (vector-length v)) Symbol))
  (define (pick v i) (vector-ref v i))
  (pick (vector 'a 'b) 2))
;; types that are defined in the wrong order, and a condition that needs the other one
(good types-in-any-order
  (define-type Small (i : Index where (< i 3)))
  (define-type Index (n : Integer where (<= 0 n)))
  (: get (-> Small Integer))
  (define (get i) (vector-ref (vector 7 8 9) i))
  (get 2)
  9)
(refused no-such-size
  (define-type (Below (n : Integer)) (i : Integer where (<= 0 i) (< i n)))
  (: f (-> (s : String) (Below s) Integer))
  (define (f s i) i))
(refused a-size-of-another-kind
  (define-type (Below (n : String)) (i : Integer where (<= 0 i) (< i n))))
(refused a-size-that-can-be-negative
  (define-type (Upto (n : Natural)) (i : Natural where (<= i n)))
  (: f (-> (n : Integer) (Upto n) Integer))
  (define (f n i) i))
(refused a-type-in-its-own-condition (define-type A (x : A where (< 0 x))))
;; a loop that collects
(good a-list-of-this-length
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
(strict a-list-that-is-one-too-long
  (: range (-> (n : Natural) (l : (Listof Natural) where (= (length l) n))))
  (define (range n) (let loop ((i n) (l '())) (if (= i 0) (cons 0 l) (loop (- i 1) (cons i l))))))
(strict numbers-below-zero
  (: range (-> Natural (Listof Natural)))
  (define (range n) (let loop ((i n) (l '())) (if (= i 0) l (loop (- i 1) (cons (- i 2) l))))))
;; a type can mention what the program defines, if it is known what that will be
(good a-board
  (define size 3)
  (: cells (c : (Vectorof Integer) where (= (vector-length c) (* size size))))
  (define cells (make-vector (* size size) 7))
  (: at (-> (row : Natural where (< row size)) (column : Natural where (< column size)) Integer))
  (define (at row column) (vector-ref cells (+ (* row size) column)))
  (at 2 2)
  7)
(bad off-the-board
  (define size 3)
  (: cells (c : (Vectorof Integer) where (= (vector-length c) (* size size))))
  (define cells (make-vector (* size size) 7))
  (: at (-> (row : Natural where (<= row size)) (column : Natural where (< column size)) Integer))
  (define (at row column) (vector-ref cells (+ (* row size) column)))
  (at 3 0))
(good of-what-is-there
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
(bad before-there-is-a-value
  (: f (-> Integer))
  (define (f) (car '()))
  (define before (f))
  (: n (n : Integer where (< n 0) (< 0 n)))
  (define n (f)))
(refused of-what-changes
  (define size 3)
  (: f (-> (i : Integer where (< i size)) Integer))
  (define (f i) (set! size (+ size 1)) i))
(refused of-what-nobody-has-typed
  (define names (vector 'a 'b 'c))
  (: name (-> (i : Integer where (<= 0 i) (< i (vector-length names))) Symbol))
  (define (name i) (vector-ref names i)))
;; a place that the numbers rule out is never reached
(good never-reached
  (: at (-> (v : (Vectorof Integer)) (i : Integer where (<= 0 i) (< i (vector-length v))) Integer))
  (define (at v i) (if (< i (vector-length v)) (vector-ref v i) #f))
  (: half (-> Integer Integer))
  (define (half n) (if (= (* 2 n) 1) "no whole number" n))
  (list (at (vector 1 2 3) 2) (half 7))
  (3 7))
(bad one-too-far
  (: at (-> (v : (Vectorof Integer)) (i : Integer where (<= 0 i) (<= i (vector-length v))) Integer))
  (define (at v i) (if (< i (vector-length v)) (vector-ref v i) #f))
  (+ 1 (at (vector 1 2 3) 3)))
;; what stays true here says something of three variables, and nobody guesses that
(define-syntax merging
  (syntax-rules ()
    ((_ kind name line result)
     (kind name
      (: merge (-> (a : (Vectorof Real)) (b : (Vectorof Real))
                   (r : (Vectorof Real)
                      where (= (vector-length r) (+ (vector-length a) (vector-length b))))))
      (define (merge a b)
        (let ((r (make-vector (+ (vector-length a) (vector-length b)) 0)))
          (: r (Vectorof Real))
          (let loop ((i 0) (j 0) (k 0))
            line
            (cond ((= k (vector-length r)) r)
                  ((or (= j (vector-length b))
                       (and (< i (vector-length a)) (< (vector-ref a i) (vector-ref b j))))
                   (vector-set! r k (vector-ref a i)) (loop (+ i 1) j (+ k 1)))
                  (else (vector-set! r k (vector-ref b j)) (loop i (+ j 1) (+ k 1)))))))
      (vector->list (merge (vector 1 4 6) (vector 2 3)))
      . result))))
(merging good two-vectors-in-order (: k (k : Integer where (= k (+ i j)))) ((1 2 3 4 6)))
(merging strict two-vectors-without-help (begin) ())
;;;; Constants are computed, and so are the standard tests of constants.
(define-syntax part
  (syntax-rules ()
    ((_ kind name form ...)
     (kind name
       (: part (-> (x : Real where (<= 0 x) (<= x 1)) Real)) (define (part x) x) form ...))))
(part good constants-that-are-no-whole-numbers (list (part 1) (part 1/2)) (1 1/2))
(part refused a-constant-that-is-too-large (part 1.5))
(good even-constant
  (: half (-> (n : Integer where (even? n)) Integer)) (define (half n) (quotient n 2)) (half 4) 2)
(refused odd-constant
  (: half (-> (n : Integer where (even? n)) Integer)) (define (half n) (quotient n 2)) (half 5))
(good a-letter
  (: code (-> (c : Char where (char-alphabetic? c)) Integer)) (define (code c) 1) (code #\a) 1)
(refused no-letter
  (: code (-> (c : Char where (char-alphabetic? c)) Integer)) (define (code c) 1) (code #\1))
(good logarithm-of-what-was-tested
  (: ln (-> Integer Real)) (define (ln x) (if (< 0 x) (log x) 0)) (< 0.6 (ln 2) 0.7) #t)
(strict a-square-is-never-negative      ; that is known of whole numbers only
  (: distance (-> Real Real Real))
  (define (distance x y) (sqrt (+ (* x x) (* y y))))
  (distance 3 4))

;;;; From a real number to a whole one.
(good whole-part
  (: whole (-> Real Integer))
  (define (whole x) (if (finite? x) (exact (floor x)) 0))
  (list (whole 2.5) (whole 7/2) (whole +inf.0))
  (2 3 0))
(bad whole-part-of-anything
  (: whole (-> Real Integer)) (define (whole x) (exact (floor x))) (whole +inf.0))
(bad whole-part-without-floor
  (: whole (-> Real Integer))
  (define (whole x) (if (finite? x) (exact x) 0))
  (vector-ref (vector 1 2 3) (whole 0.5)))
(good percent
  (: percent (-> Natural (n : Natural where (< 0 n)) Integer))
  (define (percent a n) (exact (round (* 100 (/ a n)))))
  (percent 1 3)
  33)

;;;; What a length says about the list.
(good length-is-three
  (: middle (-> (Listof Integer) Integer))
  (define (middle l) (if (= (length l) 3) (cadr l) 0))
  (list (middle '(1 2 3)) (middle '(1 2)))
  (2 0))
(bad length-is-one
  (: middle (-> (Listof Integer) Integer))
  (define (middle l) (if (= (length l) 1) (cadr l) 0))
  (middle '(1)))
;;;; Whole numbers as types, products, and what is known of the parts of a list.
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
(finish)
