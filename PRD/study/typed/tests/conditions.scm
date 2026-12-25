(import (scheme base) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")
;;; Conditions in types: numbers, sizes, and the program's own tests.
(good sort
  (: sorted? (-> (Listof Integer) Boolean))
  (define (sorted? l) (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (sorted? (cdr l)))))
  (: insert (-> (x : Integer) (l : (Listof Integer) where (sorted? l))
                (r : (Pairof Integer (Listof Integer)) where (sorted? r)
                   (or (= (car r) x) (and (pair? l) (= (car r) (car l)))))))
  (define (insert x l)
    (cond ((null? l) (list x))
          ((<= x (car l)) (cons x l))
          (else (cons (car l) (insert x (cdr l))))))
  (: sort (-> (Listof Integer) (r : (Listof Integer) where (sorted? r))))
  (define (sort l) (if (null? l) '() (insert (car l) (sort (cdr l)))))
  (sort '(3 1 2))
  (1 2 3))
(strict sorts-the-wrong-way-round
  (: sorted? (-> (Listof Integer) Boolean))
  (define (sorted? l) (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (sorted? (cdr l)))))
  (: insert (-> (x : Integer) (l : (Listof Integer) where (sorted? l))
                (r : (Pairof Integer (Listof Integer)) where (sorted? r)
                   (or (= (car r) x) (and (pair? l) (= (car r) (car l)))))))
  (define (insert x l)
    (cond ((null? l) (list x))
          ((>= x (car l)) (cons x l))
          (else (cons (car l) (insert x (cdr l)))))))
(good matrix-with-an-assertion
  (: matrix-ref (-> (cells : (Vectorof Integer)) (width : Natural)
                    (height : Natural where (= (vector-length cells) (* width height)))
                    (i : Natural where (< i height)) (j : Natural where (< j width)) Integer))
  (define (matrix-ref cells width height i j)
    ;; this is always so, but the checker cannot multiply unknowns
    (assert (<= 0 (* (- height i 1) width)))
    (vector-ref cells (+ (* i width) j)))
  (matrix-ref (vector 1 2 3 4 5 6) 3 2 1 1)
  5)
(good zip
  (: zip (All (A B) (-> (a : (Listof A)) (b : (Listof B) where (= (length a) (length b)))
                        (Listof (Pairof A B)))))
  (define (zip a b) (if (null? a) '() (cons (cons (car a) (car b)) (zip (cdr a) (cdr b)))))
  (zip '(1 2) '(a b))
  ((1 . a) (2 . b)))
(bad first-of-an-empty-list
  (: zip3 (All (A B) (-> (a : (Listof A)) (b : (Listof B) where (= (length a) (length b)))
                         (Listof (Pairof A B)))))
  (define (zip3 a b) (let ((x (car b))) '()))
  (zip3 '() '()))
(good append-has-a-length
  (: my-append (All (A) (-> (a : (Listof A)) (b : (Listof A))
                            (r : (Listof A) where (= (length r) (+ (length a) (length b)))))))
  (define (my-append a b) (if (null? a) b (cons (car a) (my-append (cdr a) b))))
  (my-append '(1 2) '(3))
  (1 2 3))
;; What is known of one element, or in one round, is not known of the others.
(bad what-map-was-told-of-one
  (: f (-> (Listof Natural) Integer))
  (define (f l)
    (let ((vs (map (lambda (n) (make-vector n 0)) l)))
      (if (and (pair? vs) (pair? (cdr vs)) (< 0 (vector-length (car vs)))) (vector-ref (cadr vs) 0)
          0)))
  (f '(1 0)))
(bad what-one-round-has-made
  (: g (-> Integer Integer))
  (define (g k)
    (let ((last (make-vector 1 0)))
      (let loop ((i 0))
        (if (< i k)
            (let ((v (make-vector i 0))) (set! last v) (loop (+ i 1)))
            (vector-ref last 0)))))
  (g 1))
;;; Nothing calls sorted? when this runs; but the type of least speaks of it.
(refused a-test-with-a-mistake
  (: sorted? (-> (Listof Integer) Boolean))
  (define (sorted? l) (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (sorted? (cdr)))))
  (: least (-> (l : (Listof Integer) where (sorted? l) (pair? l)) Integer))
  (define (least l) (car l))
  (least '(1 2)))
;;; A test in a type means what it means in a program.
(good positive-or-not-zero
  (: f (-> (n : Integer where (positive? n)) Integer))
  (define (f n) (quotient 10 n))
  (: g (-> (n : Integer where (not (zero? n))) Integer))
  (define (g n) (quotient 10 n))
  (define (h n) (if (positive? n) (+ (f n) (g n)) 0))
  (list (f 3) (g -3) (h 5) (h 0))
  (3 -3 4 0))
(bad positive-is-not-seen
  (: f (-> (n : Integer where (positive? n)) Integer))
  (define (f n) (quotient 10 n))
  (define (g n) (if (<= 0 n) (f n) 0))
  (g 0))
(good a-symbol-but-not-that-one
  (: f (-> (x : (U Symbol Integer) where (not (eq? x 'none))) (U Integer #t)))
  (define (f x) (if (symbol? x) (if (eq? x 'none) "never" #t) x))
  (list (f 'some) (f 5))
  (#t 5))
(bad the-symbol-that-is-ruled-out
  (: f (-> (x : (U Symbol Integer) where (not (eq? x 'none))) Any))
  (define (f x) (if (eq? x 'none) (car '()) x))
  (f 'none))
(good one-of-two-symbols
  (: turn (-> (d : Symbol where (memq d '(left right))) Symbol))
  (define (turn d) (case d ((left) 'right) ((right) 'left)))
  (define (try d) (if (memq d '(left right)) (turn d) d))
  (list (try 'left) (try 'up))
  (right up))
(good a-variable-is-a-test
  (: f (-> (x : (U #f Integer) where x) Integer))
  (define (f x) (+ x 1))
  (: g (-> (U #f Integer) Integer))
  (define (g x) (if x (f x) 0))
  (list (g 1) (g #f))
  (2 0))
(good an-assertion-of-the-same-object
  (: f (-> (x : Any) (y : Any where (eq? x y)) Boolean))
  (define (f x y) (if (pair? x) (pair? y) #f))
  (: g (-> Any Any Boolean))
  (define (g x y) (assert (eq? x y)) (f x y))
  (let ((l (list 1))) (g l l))
  #t)
;; eq? may say no to two numbers that are the same, if they are large
(bad eq-of-large-numbers
  (: f (-> Integer Integer Integer))
  (define (f a b) (if (= a b) (if (eq? a b) 1 (car '())) 0))
  (: big (-> Integer Integer))
  (define (big n) (* n n))
  (f (big 1000000000000000) (big 1000000000000000)))
(bad memq-of-large-numbers
  (: f (-> Integer Integer))
  (define (f a)
    (if (= a 1000000000000000000000000) (if (memq a '(1000000000000000000000000)) 1 (car '())) 0))
  (: big (-> Natural Integer))
  (define (big n) (expt 10 n))
  (f (big 24)))
(good eqv-of-large-numbers
  (: f (-> Integer Integer Integer))
  (define (f a b) (if (= a b) (if (eqv? a b) 1 (car '())) 0))
  (: big (-> Natural Integer))
  (define (big n) (expt 10 n))
  (list (f (big 30) (big 30)) (f 1 2))
  (1 0))
;; sums in types are for whole numbers: with other numbers, no question is ever settled by them
(refused a-sum-of-real-numbers
  (: at
     (-> (v : (Vectorof Integer)) (x : Real where (<= 0 x) (< (* 2 x) (vector-length v))) Integer))
  (define (at v x) (vector-ref v 0)))
(refused the-length-of-a-number
  (: f (-> (n : Integer where (< 0 (vector-length n))) Integer))
  (define (f n) n))
;; what holds of the parts of a condition is known to the parts after them
(good a-part-that-needs-the-one-before
  (: f (-> (x : Any where (pair? x) (number? (car x))) Number))
  (define (f x) (car x))
  (f '(1 2))
  1)
(refused a-part-that-comes-too-early
  (: f (-> (x : Any where (number? (car x)) (pair? x)) Number))
  (define (f x) (car x)))
;; A test in a type means what it means in the program.  If a word of it is something else there,
;; there is no such type.
(strict own-vector-length
  (define (vector-length v) 1)
  (: at (-> (v : (Vectorof Integer)) (i : Natural where (< i (vector-length v))) Integer))
  (define (at v i) (vector-ref v i))
  (at (vector 1 2) 0))
(strict a-parameter-called-<
  (: at (-> (< : (-> Integer Integer Boolean)) (v : (Vectorof Integer))
            (i : Natural where (< i (vector-length v))) Integer))
  (define (at < v i) (vector-ref v i))
  (at > (vector 1 2) 0))
;;; A type in a condition of its own.  1 would be in the first type exactly if it is not.
(bad what-is-not-in-it
  (define-type T (x : Integer where (not (: x T))))
  (: f (-> T Integer))
  (define (f x) (car 5))
  (f 1))
(bad what-is-not-in-it-through-another-type
  (define-type A (x : Integer where (not (: x B))))
  (define-type B (x : Integer where (: x A)))
  (: f (-> A Integer))
  (define (f x) (car 5))
  (f 1))
(bad what-is-not-in-it-through-a-parameter
  (define-type (Not A) (x : Any where (not (: x A))))
  (define-type T (U (Not Integer) (Not T)))
  (: f (-> T Integer))
  (define (f x) (if (exact-integer? x) (car 5) 0))
  (f 1))
;;; A type line that nothing fits.  What stands in such a procedure would be right, whatever it is.
(strict nobody-can-call-this
  (: f (-> (x : Integer where (< x 0) (> x 0)) Integer)) (define (f x) (car x)) 1)
(strict nobody-can-call-this-with-two
  (: f (-> (x : Integer) (y : Integer where (< x y) (< y x)) Integer)) (define (f x y) (car x)) 1)
(strict nobody-can-call-this-with-anything
  (: f (-> (x : String where (pair? x)) Integer)) (define (f x) (car x)) 1)
(strict one-arrow-is-for-nobody
  (: f (case-> (-> Integer Integer) (-> Integer (U) Integer)))
  (define f (case-lambda ((x) x) ((x y) x)))
  (f 1))
(good a-condition-in-a-type-that-contains-itself
  (define-type (Not A) (x : Any where (not (: x A))))
  (define-type T (U Null (p : (Pairof Integer T) where (< 0 (car p)))))
  (: f (-> T Natural))
  (define (f x) (if (null? x) 0 (+ (car x) (f (cdr x)))))
  (: g (-> (Not T) Integer))
  (define (g x) (if (eqv? x 5) 1 0))
  (+ (f '(1 2 3)) (g 5))
  7)
;;;; To know what a test means, one has to know a procedure whose type asks this test.  (The
;;;; checker once went round in that ring for ever.)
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
;;;; `if` in a condition is what it is in a program.
(good "if in a type"
  (: pick (-> (first? : Boolean) (a : (Listof Integer))
              (b : (Listof Integer) where (if first? (pair? a) (pair? b))) Integer))
  (define (pick first? a b) (if first? (car a) (car b)))
  (list (pick #t '(1) '()) (pick #f '() '(2)))
  (1 2))
(says "this cannot stand in a type"      ; it can be a condition, and not a part of one
  (: pick (-> (first? : Boolean) (a : (Listof Integer))
              (b : (Listof Integer) where (pair? (if first? a b))) Integer))
  (define (pick first? a b) (if first? (car a) (car b))))
(bad "if in a type, the other way round"
  (: pick (-> (first? : Boolean) (a : (Listof Integer))
              (b : (Listof Integer) where (if first? (pair? a) (pair? b)))
              Integer))
  (define (pick first? a b) (if first? (car b) (car a)))
  (pick #t '(1) '()))
(says "I cannot see that"
  (: f (-> (yes? : Boolean) (n : Integer where (if yes? (< 0 n) (< n 0))) Integer))
  (define (f yes? n) (if yes? (quotient 1 n) (quotient 1 (+ n 1)))))

;;;; What the maker of a record says about a field is known before the field was read.
(good "a field that nobody has read yet"
  (: make-box (-> Natural box))
  (define-record-type box (make-box size) box? (size box-size))
  (: f (-> (b : box) (r : Integer where (<= r (box-size b)))))
  (define (f b) 0)
  (f (make-box 2))
  0)
(good "the first of a queue, for every A"
  (: make-queue
     (All (A) (-> (front : (Listof A)) (back : (Listof A) where (or (pair? front) (null? back)))
                  (queue A))))
  (define-record-type queue (make-queue front back) queue? (front queue-front) (back queue-back))
  (: peek (All (A) (-> (q : (queue A) where (pair? (queue-front q))) A)))
  (define (peek q) (car (queue-front q)))
  (peek (make-queue '(1) '()))
  1)
(bad "the first of an empty queue"
  (: make-queue
     (All (A) (-> (front : (Listof A)) (back : (Listof A) where (or (pair? front) (null? back)))
                  (queue A))))
  (define-record-type queue (make-queue front back) queue? (front queue-front) (back queue-back))
  (: peek (All (A) (-> (q : (queue A) where (pair? (queue-front q))) A)))
  (define (peek q) (car (queue-front q)))
  (peek (make-queue '() '())))
(finish)
