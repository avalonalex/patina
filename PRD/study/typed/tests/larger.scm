;;; What larger code asked for.  Two proof checkers, SRFI 1, a hash trie, red-black trees and the
;;; comparators of SRFI 128 got type lines, and these small programs are what was left of the places
;;; where right code was refused; with their wrong neighbours.
(import (scheme base) (scheme char) (scheme cxr) (scheme lazy) (scheme case-lambda)
        (scheme inexact) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")

;;;; Procedures that take a test, and give what it lets through.
(good "every one, with cond"
  (: all? (All (A B) (-> (-> A Any : B) (l : (Listof A)) Boolean : (: l (Listof B)) / Nothing)))
  (define (all? ok? l) (cond ((null? l) #t) ((ok? (car l)) (all? ok? (cdr l))) (else #f)))
  1
  1)
(good "two values and a test"
  (: two (All (A B) (-> (-> A Any : B) A A (U (Pairof B B) #f))))
  (define (two ok? x y) (if (and (ok? x) (ok? y)) (cons x y) #f))
  1
  1)
(good "a pair and a test"
  (: two (All (A B) (-> (-> A Any : B) (Pairof A A) (U (Pairof B B) #f))))
  (define (two ok? p) (if (and (ok? (car p)) (ok? (cdr p))) (cons (car p) (cdr p)) #f))
  1
  1)
(good "a pair and a test, the pair itself"
  (: two (All (A B) (-> (-> A Any : B) (Pairof A A) (U (Pairof B B) #f))))
  (define (two ok? p) (if (and (ok? (car p)) (ok? (cdr p))) p #f))
  1
  1)
(good "a pair and a test for strings"
  (: two (-> (-> Any Any : String) (Pairof Any Any) (U (Pairof String String) #f)))
  (define (two ok? p) (if (and (ok? (car p)) (ok? (cdr p))) p #f))
  1
  1)
(good "every one is a string"
  (: strings? (-> (l : (Listof Any)) Boolean : (: l (Listof String)) / Nothing))
  (define (strings? l) (or (null? l) (and (string? (car l)) (strings? (cdr l)))))
  1
  1)
(good "two tests that never say yes"
  (: either (All (A B) (-> (-> A Any : B) (-> A Any : B) A (U B #f))))
  (define (either p q x) (if (p x) (if (q x) x #f) #f))
  (: rest (All (A B) (-> (-> A Any : B) (-> A Any : B) (U A String) Integer)))
  (define (rest p q x) 1)
  (rest (lambda (x) (string? x)) (lambda (x) (symbol? x)) 5)
  1)
(bad "what is no string and no symbol"
  (: others (All (A B) (-> (-> (U A B) Any : B) (-> (U A B) Any : B) (U A B) (U A #f))))
  (define (others p q x) (if (p x) #f x))
  (: f (-> (U Integer String Symbol) Integer))
  (define (f x)
    (let ((y (others (lambda (x) (string? x)) (lambda (x) (symbol? x)) x))) (if y (+ y 1) 0)))
  (f 'a))
(strict "a union of two unknown types"
  (: others (All (A B) (-> (-> (U A B) Any : B) (U A B) (U A #f))))
  (define (others p x) (if (p x) #f x))
  (: f (-> (U Integer String) Integer))
  (define (f x) (let ((y (others string? x))) (if y (+ y 1) 0)))
  (f "a"))
(good "a lambda that asks for more"
  (: keep (All (A B) (-> (-> A Any : B / Nothing) (Listof A) (Listof B))))
  (define (keep ok? l)
    (cond ((null? l) '())
          ((ok? (car l)) (cons (car l) (keep ok? (cdr l))))
          (else (keep ok? (cdr l)))))
  (ann (keep (lambda (x) (and (exact-integer? x) (< x 5))) '(1 "a" b 9)) (Listof Integer))
  (1))
(good "a lambda that says nothing about the type"
  (: keep (All (A B) (-> (-> A Any : B / Nothing) (Listof A) (Listof B))))
  (define (keep ok? l)
    (cond ((null? l) '())
          ((ok? (car l)) (cons (car l) (keep ok? (cdr l))))
          (else (keep ok? (cdr l)))))
  (ann (keep (lambda (x) (even? x)) '(1 2 3)) (Listof Integer))
  (2))
(good "even? where only a yes counts"
  (: keep (All (A B) (-> (-> A Any : B / Nothing) (Listof A) (Listof B))))
  (define (keep ok? l)
    (cond ((null? l) '())
          ((ok? (car l)) (cons (car l) (keep ok? (cdr l))))
          (else (keep ok? (cdr l)))))
  (ann (keep even? '(1 2 3)) (Listof Integer))
  (2))
(bad "two tests for one type"
  (: pick (All (B) (-> (-> Any Any : B) (-> Any Any : B) Any
                       (U #f (List (y : Any where (not (: y B))))))))
  (define (pick p q x) (if (p x) #f (list x)))
  (: f (-> Any Integer))
  (define (f v)
    (let ((r (pick (lambda (x) (string? x)) (lambda (x) (symbol? x)) v)))
      (if r (if (symbol? (car r)) (vector-ref (car r) 5) 0) 0)))
  (f 'a))
(bad "two tests for one type, by name"
  (: pick (All (B) (-> (-> Any Any : B) (-> Any Any : B) Any
                       (U #f (List (y : Any where (not (: y B))))))))
  (define (pick p q x) (if (p x) #f (list x)))
  (: f (-> Any Integer))
  (define (f v)
    (let ((r (pick string? symbol? v))) (if r (if (symbol? (car r)) (vector-ref (car r) 5) 0) 0)))
  (f 'a))
(good "what a no says"
  (: pick (All (B) (-> (-> Any Any : B) Any (U #f (List (y : Any where (not (: y B))))))))
  (define (pick p x) (if (p x) #f (list x)))
  (: f (-> Any Integer))
  (define (f v)
    (let ((r (pick symbol? v))) (if r (if (symbol? (car r)) (vector-ref (car r) 5) 0) 0)))
  (f 'a)
  0)
(bad "a no that says less"
  (: pick (All (B) (-> (-> Any Any : B) Any (U #f (List (y : Any where (not (: y B))))))))
  (define (pick p x) (if (p x) #f (list x)))
  (: f (-> Any Integer))
  (define (f v)
    (let ((r (pick (lambda (x) (and (exact-integer? x) (< x 5))) v)))
      (if r (if (exact-integer? (car r)) (vector-ref (car r) 5) 0) 0)))
  (f 7))
(bad "a no of even?"
  (: pick
     (All (B) (-> (-> Integer Any : B) Integer (U #f (List (y : Integer where (not (: y B))))))))
  (define (pick p x) (if (p x) #f (list x)))
  (: f (-> Integer Integer))
  (define (f v) (let ((r (pick even? v))) (if r (vector-ref (vector) (car r)) 0)))
  (f 7))
(good "only a yes counts"
  (: keep (All (A B) (-> (-> A Any : B / Nothing) (Listof A) (Listof B))))
  (define (keep ok? l)
    (cond ((null? l) '())
          ((ok? (car l)) (cons (car l) (keep ok? (cdr l))))
          (else (keep ok? (cdr l)))))
  (ann (keep even? '(1 2 3)) (Listof Integer))
  (2))
(bad "a test that always says yes"
  (: f (-> (-> Any Any : String) Any Integer))
  (define (f p x) (if (p x) (string-length x) 0))
  (f (lambda (x) #t) 5))
(bad "a procedure that is no test"
  (: f (-> (-> Any Any : String) Any Integer))
  (define (f p x) (if (p x) (string-length x) 0))
  (: yes? (-> Any Boolean))
  (define (yes? x) #t)
  (f yes? 5))
(good "where everything is a string any procedure is a test"
  (: f (-> (-> String Any : String / Nothing) String Integer))
  (define (f p x) (if (p x) (string-length x) 0))
  (: yes? (-> Any Boolean))
  (define (yes? x) #t)
  (f yes? "a")
  1)
(strict "the type of a test and of another value"
  (: g (All (B) (-> (-> Any Any : B) Any B B)))
  (define (g p x other) (if (p x) x other))
  (string-length (g string? "abc" 5)))
(good "the type of a test and of another value, right"
  (: g (All (B) (-> (-> Any Any : B) Any B B)))
  (define (g p x other) (if (p x) x other))
  (string-length (g string? "abc" ""))
  3)
(strict "the other value makes the type larger"
  (: g (All (B) (-> (-> Any Any : B) Any B (U B #f))))
  (define (g p x other) (if (p x) x #f))
  (: f (-> Any Integer))
  (define (f v) (let ((r (g string? v 5))) (if (string? r) (string-length r) (if r (+ r 1) 0))))
  (f 'a))
(good "keep the strings"
  (: keep (All (A B) (-> (-> A Any : B) (Listof A) (Listof B))))
  (define (keep ok? l)
    (cond ((null? l) '())
          ((ok? (car l)) (cons (car l) (keep ok? (cdr l))))
          (else (keep ok? (cdr l)))))
  (: names (-> (Listof Any) (Listof String)))
  (define (names l) (keep string? l))
  (names '(1 "a" b))
  ("a"))
(good "keep, and use what is kept"
  (: keep (All (A B) (-> (-> A Any : B) (Listof A) (Listof B))))
  (define (keep ok? l)
    (cond ((null? l) '())
          ((ok? (car l)) (cons (car l) (keep ok? (cdr l))))
          (else (keep ok? (cdr l)))))
  (string-length (car (append (keep string? '(1 "a" b)) (list "x"))))
  1)
(bad "keep the symbols, and take them for strings"
  (: keep (All (A B) (-> (-> A Any : B) (Listof A) (Listof B))))
  (define (keep ok? l)
    (cond ((null? l) '())
          ((ok? (car l)) (cons (car l) (keep ok? (cdr l))))
          (else (keep ok? (cdr l)))))
  (string-length (car (append (keep symbol? '(1 "a" b)) (list "x")))))
(strict "a keep that keeps everything"
  (: keep (All (A B) (-> (-> A Any : B) (Listof A) (Listof B))))
  (define (keep ok? l)
    (cond ((null? l) '())
          ((ok? (car l)) (cons (car l) (keep ok? (cdr l))))
          (else (cons (car l) (keep ok? (cdr l))))))
  1)
(good "a test of the program"
  (: small? (-> Any Boolean : (n : Integer where (< n 5))))
  (define (small? x) (and (exact-integer? x) (< x 5)))
  (: keep (All (A B) (-> (-> A Any : B / Nothing) (Listof A) (Listof B))))
  (define (keep ok? l)
    (cond ((null? l) '())
          ((ok? (car l)) (cons (car l) (keep ok? (cdr l))))
          (else (keep ok? (cdr l)))))
  (ann (keep small? '(1 7 a)) (Listof Integer))
  (1))
(good "split a list by a test"
  (: split (All (A B) (-> (-> A Any : B) (Listof A) (Values (Listof B) (Listof (U A))))))
  (define (split ok? l)
    (let loop ((l l) (yes '()) (no '()))
      (cond ((null? l) (values yes no))
            ((ok? (car l)) (loop (cdr l) (cons (car l) yes) no))
            (else (loop (cdr l) yes (cons (car l) no))))))
  (let-values (((a b) (split symbol? '(1 a 2 b)))) (ann a (Listof Symbol)))
  (b a))
(good "a lambda as the test"
  (: keep (All (A B) (-> (-> A Any : B) (Listof A) (Listof B))))
  (define (keep ok? l)
    (cond ((null? l) '())
          ((ok? (car l)) (cons (car l) (keep ok? (cdr l))))
          (else (keep ok? (cdr l)))))
  (ann (keep (lambda (x) (string? x)) '(1 "a" b)) (Listof String))
  ("a"))
(strict "after a no it may be a number too"
  (: keep (All (A B) (-> (-> A Any : B) (Listof A) (Listof B))))
  (define (keep ok? l)
    (cond ((null? l) '())
          ((ok? (car l)) (cons (car l) (keep ok? (cdr l))))
          (else (keep ok? (cdr l)))))
  (ann (keep (lambda (x) (eq? x 1)) '(1 "a" b)) (Listof Any)))
(good "even? says nothing about the type"
  (: keep (case-> (All (A B) (-> (-> A Any : B) (Listof A) (Listof B)))
                  (All (A) (-> (-> A Any) (Listof A) (Listof A)))))
  (define (keep ok? l)
    (cond ((null? l) '())
          ((ok? (car l)) (cons (car l) (keep ok? (cdr l))))
          (else (keep ok? (cdr l)))))
  (ann (keep even? '(1 2 3)) (Listof Integer))
  (2))
(good "every one of a list"
  (: all? (All (A B) (-> (-> A Any : B) (l : (Listof A)) Boolean : (: l (Listof B)) / Nothing)))
  (define (all? ok? l) (or (null? l) (and (ok? (car l)) (all? ok? (cdr l)))))
  (: f (-> (Listof Any) Integer))
  (define (f l) (if (and (all? string? l) (pair? l)) (string-length (car l)) 0))
  (f '("abc"))
  3)
(good "a test that is passed on"
  (: first-that (All (A B) (-> (-> A Any : B) (Listof A) (U B #f))))
  (define (first-that ok? l)
    (cond ((null? l) #f) ((ok? (car l)) (car l)) (else (first-that ok? (cdr l)))))
  (ann (first-that symbol? (list 1 'a)) (U Symbol #f))
  a)
(bad "a test that is passed on, and the wrong use"
  (: first-that (All (A B) (-> (-> A Any : B) (Listof A) (U B #f))))
  (define (first-that ok? l)
    (cond ((null? l) #f) ((ok? (car l)) (car l)) (else (first-that ok? (cdr l)))))
  (string-length (or (first-that symbol? (list 1 'a)) "")))

;;;; What is wanted of a loop says what it collects.
(good "digits"
  (define-type Digit (d : Integer where (<= 0 d) (<= d 9)))
  (: digits (-> Natural (Listof Digit)))
  (define (digits n)
    (let loop ((n n) (out '()))
      (if (< n 10) (cons n out) (loop (quotient n 10) (cons (remainder n 10) out)))))
  (digits 1234)
  (1 2 3 4))
(good "digits, reversed"
  (define-type Digit (d : Integer where (<= 0 d) (<= d 9)))
  (: digits (-> Natural (Listof Digit)))
  (define (digits n)
    (let loop ((n n) (out '()))
      (if (< n 10) (reverse (cons n out)) (loop (quotient n 10) (cons (remainder n 10) out)))))
  (digits 1234)
  (4 3 2 1))
(strict "digits, wrong"
  (define-type Digit (d : Integer where (<= 0 d) (<= d 9)))
  (: digits (-> Natural (Listof Digit)))
  (define (digits n)
    (let loop ((n n) (out '()))
      (if (< n 11) (cons n out) (loop (quotient n 10) (cons (remainder n 10) out)))))
  (digits 1234))
(good "bits"
  (: bits (-> Natural (Listof (n : Integer where (<= 0 n) (<= n 1)))))
  (define (bits n)
    (let loop ((n n) (l '())) (if (= n 0) l (loop (quotient n 2) (cons (remainder n 2) l)))))
  (bits 5)
  (1 0 1))
(good "filter"
  (: f (-> (Listof Integer) (Listof (n : Integer where (< 5 n)))))
  (define (f l)
    (let loop ((l l) (out '()))
      (cond ((null? l) out)
            ((< 5 (car l)) (loop (cdr l) (cons (car l) out)))
            (else (loop (cdr l) out)))))
  (f '(1 6 7))
  (7 6))
(strict "filter, wrong"
  (: f (-> (Listof Integer) (Listof (n : Integer where (< 5 n)))))
  (define (f l)
    (let loop ((l l) (out '()))
      (cond ((null? l) out)
            ((< 4 (car l)) (loop (cdr l) (cons (car l) out)))
            (else (loop (cdr l) out)))))
  (f '(1 5 7)))
(strict "do"
  (: f (-> (Listof Integer) (Listof (n : Integer where (< 5 n)))))
  (define (f l)
    (do ((l l (cdr l)) (out '() (if (< 5 (car l)) (cons (car l) out) out))) ((null? l)
                                                                             (reverse out))))
  (f '(1 6 7)))
(good "word"
  (: letters (-> String (Listof (U 'a 'b))))
  (define (letters s)
    (let loop ((i 0) (out '()))
      (if (= i (string-length s)) (reverse out)
          (loop (+ i 1) (cons (if (char=? #\a (string-ref s i)) 'a 'b) out)))))
  (letters "ab")
  (a b))
(good "largest"
  (: f (-> (Listof Integer) (n : Integer where (<= 0 n) (<= n 9))))
  (define (f l)
    (let loop ((l l) (m 0))
      (cond ((null? l) m)
            ((<= 0 (car l) 9) (loop (cdr l) (if (< m (car l)) (car l) m)))
            (else (loop (cdr l) m)))))
  (f '(1 6 77))
  6)
(strict "largest, wrong"
  (: f (-> (Listof Integer) (n : Integer where (<= 0 n) (<= n 9))))
  (define (f l)
    (let loop ((l l) (m 0))
      (cond ((null? l) m)
            ((<= 0 (car l) 10) (loop (cdr l) (if (< m (car l)) (car l) m)))
            (else (loop (cdr l) m)))))
  (f '(1 6 10)))
(bad "a value that two procedures take"
  (: both (All (A) (-> (-> A Any) (-> A Any) (-> A Any))))
  (define (both f g) (lambda (x) (f x) (g x)))
  ((both string-length vector-length) (vector 1 2)))
(good "as many as wanted"
  (: numbers (-> (n : Natural) (l : (Listof Integer) where (= (length l) n))))
  (define (numbers n) (let loop ((i 0) (r '())) (if (= i n) r (loop (+ i 1) (cons i r)))))
  (numbers 3)
  (2 1 0))
(good "two variables, one at double speed"
  (: len (-> (Listof Any) Natural))
  (define (len x)
    (let lp ((x x) (lag x) (n 0))
      (if (pair? x) (let ((x (cdr x))) (if (pair? x) (lp (cdr x) (cdr lag) (+ n 2)) (+ n 1))) n)))
  (len '(1 2 3))
  3)
(good "a list that is turned round in each round"
  (: f (-> (l : (Listof Integer)) (n : Natural where (<= n (length l))) Integer))
  (define (f l n) (let loop ((l l) (n n)) (if (= n 0) 0 (+ (car l) (loop (reverse l) (- n 1))))))
  (f '(1 2) 1)
  1)

;;;; Lists of a known length.
(good "long enough"
  (: f (-> (l : (Listof Real)) (k : Natural where (< k (length l))) Real))
  (define (f l k) (car l))
  (f '(1) 0)
  1)
(good "long enough, a constant"
  (: f (-> (l : (Listof Real) where (< 0 (length l))) Real))
  (define (f l) (car l))
  (f '(1))
  1)
(good "long enough, two"
  (: f (-> (l : (Listof Real) where (<= 2 (length l))) Real))
  (define (f l) (cadr l))
  (f '(1 2))
  2)
(good "long enough, tested"
  (: f (-> (Listof Real) Real))
  (define (f l) (if (<= 2 (length l)) (cadr l) 0))
  (f '(1 2))
  2)
(bad "not long enough"
  (: f (-> (Listof Real) Real))
  (define (f l) (if (<= 1 (length l)) (cadr l) 0))
  (f '(1)))
(good "long enough, given on"
  (: g (-> (Pairof Real (Listof Real)) Real))
  (define (g l) (car l))
  (: f (-> (l : (Listof Real)) (k : Natural where (< k (length l))) Real))
  (define (f l k) (g l))
  (f '(1) 0)
  1)
(good "minus"
  (: f (-> (l : (Listof Real)) (m : (Listof Real))
           (k : Natural where (< k (+ (length l) (length m)))) Real))
  (define (f l m k) (if (< k (length l)) (car l) (car m)))
  (f '(1) '(2) 1)
  2)
(good "apply, with a list of two"
  (define-type Two (List Integer String))
  (: g (-> Integer String Integer))
  (define (g a b) a)
  (: f (-> Two Integer))
  (define (f l) (apply g l))
  (f '(1 "a"))
  1)
(bad "apply, with a list of three"
  (define-type Two (List Integer String Any))
  (: g (-> Integer String Integer))
  (define (g a b) a)
  (: f (-> Two Integer))
  (define (f l) (apply g l))
  (f '(1 "a" 2)))
(bad "apply, with a list of two or none"
  (define-type Two (U Null (List Integer String)))
  (: g (-> Integer String Integer))
  (define (g a b) a)
  (: f (-> Two Integer))
  (define (f l) (apply g l))
  (f '()))

;;;; Numbers.
(good "a number that is not 0 is at least 1"
  (: f (-> (U Natural Symbol) (U Natural Symbol)))
  (define (f l) (cond ((eqv? l 0) 'zero) ((integer? l) (- l 1)) (else l)))
  (f 3)
  2)
(good "the same with equal?"
  (: f (-> (U Natural Symbol) (U Natural Symbol)))
  (define (f l) (cond ((equal? 0 l) 'zero) ((integer? l) (- l 1)) (else l)))
  (f 3)
  2)
(strict "from a no of eq? nothing follows about a number"
  (: f (-> (U Natural Symbol) (U Natural Symbol)))
  (define (f l) (cond ((eq? l 0) 'zero) ((integer? l) (- l 1)) (else l)))
  (f 3))
(strict "not 0, but perhaps 0.0"
  (: f (-> Real Real))
  (define (f l) (cond ((eqv? l 0) 1) (else (/ 1 l))))
  (f 0.0))
(bad "not 0.0, but perhaps 0"
  (: f (-> Rational Rational))
  (define (f l) (cond ((eqv? l 0.0) 1) (else (/ 1 l))))
  (f 0))
(good "the same with case"
  (: f (-> (U Natural Symbol) (U Natural Symbol)))
  (define (f l) (case l ((0) 'zero) ((a) 'b) (else (if (integer? l) (- l 1) l))))
  (f 3)
  2)
(strict "a rational number that is not 0 (right, and not seen)"
  (: f (-> Rational Rational))
  (define (f l) (cond ((eqv? l 0) 1) (else (/ 1 l))))
  (f 0))
(good "a power"
  (: size (n : Natural where (= n 32)))
  (define size (expt 2 5))
  size
  32)
(good "a power as a length"
  (define size (expt 2 5))
  (define v (make-vector size 0))
  (vector-ref v 31)
  0)
(bad "a power as a length, one too far"
  (define size (expt 2 5))
  (define v (make-vector size 0))
  (vector-ref v 32))
(good "three powers"
  (list (expt 2 -1) (expt 0 0) (expt -2 3))
  (1/2 1 -8))
(good "a counter"
  (: counter (-> (-> Natural)))
  (define (counter) (let ((n 0)) (lambda () (set! n (+ n 1)) n)))
  ((counter))
  1)
(good "exact and round"
  (: to-int (-> (x : Real where (finite? x)) Integer))
  (define (to-int x) (exact (round x)))
  (to-int 2.5)
  2)
(good "neither infinite nor no number"
  (: to-int (-> Real Integer))
  (define (to-int x) (if (or (nan? x) (infinite? x)) 0 (exact (round x))))
  (to-int 2.5)
  2)

;;;; Trees.
(good "leaves of a tree"
  (: count-leaves (-> Any Natural))
  (define (count-leaves tree) (if (list? tree) (apply + (map count-leaves tree)) 1))
  (count-leaves '(a (b (c)) d))
  4)
(good "leaves of a tree, a whole number"
  (define (count-leaves tree) (if (list? tree) (apply + (map count-leaves tree)) 1))
  (: leaves (-> Any Integer))
  (define (leaves tree) (count-leaves tree))
  (leaves '(a (b (c)) d))
  4)
(good "leaves of a tree, a procedure without a line"
  (define (count-leaves tree) (if (list? tree) (apply + (map count-leaves tree)) 1))
  (: leaves (-> Any Natural))
  (define (leaves tree) (count-leaves tree))
  (leaves '(a (b (c)) d))
  4)
(good "leaves of a tree, two calls"
  (define (count-leaves tree)
    (cond ((null? tree) 0)
          ((pair? tree) (+ (count-leaves (car tree)) (count-leaves (cdr tree))))
          (else 1)))
  (: leaves (-> Any Natural))
  (define (leaves tree) (count-leaves tree))
  (leaves '(a (b (c)) d))
  4)
(good "the sum of a list"
  (: f (-> (Listof Natural) Natural))
  (define (f l) (apply + l))
  (f '(1 2))
  3)
(good "leaves of a tree, a named let"
  (: f (-> Any Natural))
  (define (f tree) (let walk ((t tree)) (if (list? t) (apply + (map walk t)) 1)))
  (f '(a (b (c)) d))
  4)
(good "a length of one's own"
  (define (len l) (if (null? l) 0 (+ 1 (len (cdr l)))))
  (: f (-> (Listof Any) Natural))
  (define (f l) (len l))
  (f '(1 2))
  2)
(good "the depth of a tree"
  (define (depth t) (if (list? t) (+ 1 (apply max 0 (map depth t))) 0))
  (: f (-> Any Natural))
  (define (f l) (depth l))
  (f '(1 (2)))
  2)
(good "the largest of a list"
  (: f (-> (Listof 1) Natural))
  (define (f l) (apply + l))
  (f '(1 1))
  2)
(good "the largest of a list is not negative"
  (: f (-> (Listof Natural) Natural))
  (define (f l) (apply max 0 l))
  (f '(1 1))
  1)

;;;; The rest.
(good "a field that can change keeps its condition"
  (define-record-type box (make-box n) box? (n box-n set-box-n!))
  (: make-box (-> Natural box))
  (: same (-> box box))
  (define (same b) (make-box (box-n b)))
  (box-n (same (make-box 1)))
  1)
(strict "and is held to it"
  (define-record-type box (make-box n) box? (n box-n set-box-n!))
  (: make-box (-> Natural box))
  (define b (make-box 1))
  (set-box-n! b -1)
  (box-n b))
(good "a test in a type"
  (: f (-> (Listof (x : Any where (string? x))) (Listof String)))
  (define (f l) l)
  (f '("a"))
  ("a"))
(good "a test in a type, and more"
  (: f (-> (x : (U Integer String) where (string? x) (< 0 (string-length x))) String))
  (define (f l) l)
  (f "a")
  "a")
(good "a tree of lists"
  (define-type Rose (U Integer (Listof Rose)))
  (: double (-> Rose Rose))
  (define (double t) (let walk ((t t)) (if (exact-integer? t) (* 2 t) (map walk t))))
  (double '(1 (2 3)))
  (2 (4 6)))
(good "many choices"
  (define (first? c more?)
    (or (char<=? #\a c #\z) (memv c '(#\! #\$)) (and more? (char-alphabetic? c))))
  (define (rest? c more?) (or (first? c more?) (char<=? #\0 c #\9) (memv c '(#\+ #\-))))
  (: name? (-> String Boolean Any))
  (define (name? s more?)
    (let ((cs (string->list s)))
      (and (pair? cs) (first? (car cs) more?)
           (let all? ((cs cs)) (or (null? cs) (and (rest? (car cs) more?) (all? (cdr cs))))))))
  (name? "abc" #f)
  #t)
(good "the value of an and"
  (: f (-> (Listof Integer) Integer))
  (define (f l) (let ((p (and (pair? l) l))) (if p (car p) 0)))
  (f '(1))
  1)
(good "the value of an if"
  (: f (-> Any Integer))
  (define (f x) (let ((p (if (eq? x 'a) 5 #f))) (if p p 0)))
  (f 'a)
  5)
(good "one more, in a pair"
  (: f (-> (Pairof Natural Any) (Pairof Natural Any)))
  (define (f p) (cons (+ (car p) 1) (cdr p)))
  (f '(1 . 2))
  (2 . 2))
(good "a procedure that makes one"
  (define (question f) (lambda args (apply f args)))
  (: g (-> Integer Integer))
  (define g (question (lambda (x) 5)))
  (: h (-> Any Integer))
  (define (h x) (g x))
  (h 1)
  5)
(good "a list that grows inside a pair"
  (: f (-> (Listof Integer) (Listof Integer)))
  (define (f l)
    (let loop ((l l) (r (cons '() 5)))
      (if (null? l) (car r) (loop (cdr l) (cons (cons (car l) (car r)) (cdr r))))))
  (f '(1 2))
  (2 1))
(good "the logarithm of a whole number"
  (: g (-> Real))
  (define (g) (log 8))
  (g)
  2.0794415416798357)
(good "a whole number for a real one"
  (: f (-> (x : Real where (< 0 x)) Integer))
  (define (f x) 1)
  (: g (-> Integer Integer))
  (define (g n) (if (< 0 n) (f n) 0))
  (g 1)
  1)
(good "compose"
  (: compose (All (A B C) (-> (-> B C) (-> A B) (-> A C))))
  (define (compose f g) (lambda (x) (f (g x))))
  (define (add1 n) (+ n 1))
  ((compose add1 string-length) "abc")
  4)
(good "compose, with a name"
  (: compose (All (A B C) (-> (-> B C) (-> A B) (-> A C))))
  (define (compose f g) (lambda (x) (f (g x))))
  (define size+1 (compose (lambda (n) (+ n 1)) string-length))
  (size+1 "abc")
  4)
(good "a type for tests"
  (define-type (Test A) (-> Any Any : A))
  (: f (-> (Test String) Any Integer))
  (define (f test x) (if (test x) (string-length x) 0))
  (f string? "abc")
  3)
(good "a case-lambda with a rest"
  (: f (case-> (-> Integer Integer) (-> Integer Integer * Integer)))
  (define f (case-lambda ((a) a) ((a . r) a)))
  (f 1 2 3)
  1)
(good "a vector of naturals"
  (: v (Vectorof Natural))
  (define v (make-vector 3 0))
  v
  #(0 0 0))
(good "a vector of naturals, written out"
  (: v (Vectorof Natural))
  (define v (vector 1 2 3))
  v
  #(1 2 3))
(good "a parameter that is a natural"
  (: salt (Parameterof Natural))
  (define salt (make-parameter 16064047))
  (salt)
  16064047)
(good "a list test of one's own"
  (: my-list? (-> Any Boolean : (Listof Any)))
  (define (my-list? x) (or (null? x) (and (pair? x) (my-list? (cdr x)))))
  (my-list? '(1 2))
  #t)
(strict "cons*"
  (define (list* first . rest)
    (let recur ((x first) (rest rest)) (if (pair? rest) (cons x (recur (car rest) (cdr rest))) x)))
  (ann (list* 1 2 '(3 4)) (Listof Integer)))
(good "member with ="
  (member 1 '(1 2) =)
  (1 2))
(good "assoc with ="
  (assoc 1.0 '((1 . 2)) =)
  (1 . 2))
(bad "member with string=?"
  (member 1 '("a") string=?))
(good "one of two lists"
  (: f (-> (Listof Integer) (Listof Integer) (Listof Integer)))
  (define (f a b) (if (eq? a b) a b))
  (f '(1) '(2))
  (2))
(good "a power (another)"
  (: size (n : Natural where (= n 32)))
  (define size (expt 2 5))
  size
  32)
(strict "a place in a grid"
  (: at (-> (v : (Vectorof Integer)) (w : Natural) (h : Natural where (= (vector-length v) (* w h)))
            (x : Natural where (< x w)) (y : Natural where (< y h)) Integer))
  (define (at v w h x y) (vector-ref v (+ x (* w y))))
  (at (vector 1 2 3 4) 2 2 1 1))
(good "a list that is turned round in each round (another)"
  (: f (-> (l : (Listof Integer)) (n : Natural where (<= n (length l))) Integer))
  (define (f l n) (let loop ((l l) (n n)) (if (= n 0) 0 (+ (car l) (loop (reverse l) (- n 1))))))
  (f '(1 2) 1)
  1)
(good "values as a procedure"
  (: tabulate (All (A) (-> Natural (-> Natural A) (Listof A))))
  (define (tabulate n f) (let loop ((i 0)) (if (< i n) (cons (f i) (loop (+ i 1))) '())))
  (tabulate 4 values)
  (0 1 2 3))
(good "a field that says what the other one holds"
  (define-record-type bag (make-bag entries pairs?) bag? (entries bag-entries) (pairs? bag-pairs?))
  (: make-bag (case-> (-> (Listof (Pairof Any Any)) #t bag) (-> (Listof Any) #f bag)))
  (: first-key (-> bag Any))
  (define (first-key b)
    (if (null? (bag-entries b)) #f (let ((e (car (bag-entries b)))) (if (bag-pairs? b) (car e) e))))
  (first-key (make-bag '((a . 1)) #t))
  a)
(good "a result that only takes"
  (: same (All (A) (-> (-> A A Any) (-> A A Any))))
  (define (same eq) (lambda (a b) (eq a b)))
  (: f (-> Any Any Any))
  (define (f x y) ((same equal?) x y))
  (f 1 2)
  #f)
(bad "a result that only takes, and a lambda"
  (: same (All (A) (-> (-> A A Any) (-> A A Any))))
  (define (same eq) (lambda (a b) (eq a b)))
  ((same (lambda (a b) (string=? a b))) 1 2))
(bad "a result that only takes strings"
  (: same (All (A) (-> (-> A A Any) (-> A A Any))))
  (define (same eq) (lambda (a b) (eq a b)))
  (: f (-> Any Any Any))
  (define (f x y) ((same string=?) x y))
  (f 1 2))
(strict "a result that takes and gives"
  (: id2 (All (A) (-> (-> A A))))
  (define (id2) (lambda (x) x))
  (string-length ((id2) "abc")))
(bad "a result that would have to take two types"
  (: both (All (A) (-> (-> A Any) (-> A Any) (-> A Any))))
  (define (both f g) (lambda (x) (f x) (g x)))
  ((both string-length vector-length) (vector 1 2)))
(bad "nobody can believe set-car!"
  (believe set-car! (-> (Pairof Any Any) Any Void))
  (: f (-> (Listof (Listof Integer)) Integer))
  (define (f l) (if (and (pair? l) (pair? (car l))) (begin (set-car! l '()) (car (car l))) 0))
  (f (list (list 1))))
(finish)
