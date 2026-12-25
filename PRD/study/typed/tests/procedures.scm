(import (scheme base) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")
(bad result-of-another-kind
  (: f (-> (-> Integer) Integer))
  (define (f g) (+ 1 (g)))
  (f (lambda () "a")))
(bad precondition-is-forgotten
  (: ref0 (-> (v : (Vectorof Integer) where (< 0 (vector-length v))) Integer))
  (define (ref0 v) (vector-ref v 0))
  (: f (-> (-> (Vectorof Integer) Integer) Integer)) (define (f g) (g (vector))) (f ref0))
(bad rest-of-another-kind (: f (-> Integer * Integer)) (define (f . l) (apply + l)) (f 1 2 "a"))
(bad apply-with-too-few
  (: f (-> Integer Integer Integer))
  (define (f a b) (+ a b))
  (apply f (list 1)))
(bad map-with-two-lists
  (: f (-> (Listof Integer) (Listof String) (Listof Integer)))
  (define (f a b) (map (lambda (x y) (+ x y)) a b))
  (f '(1) '("a")))
(bad self-application
  (define-type D (-> D Integer))
  (: f D)
  (define (f x) (+ 1 (x x)))
  (f (lambda (y) "a")))
(bad polymorphic-means-any
  (: pick (All (A) (-> A A A)))
  (define (pick a b) (if (exact-integer? a) (+ a b) a))
  (pick 1 "a"))
(bad polymorphic-body-looks
  (: first-or (All (A) (-> (Listof A) A A)))
  (define (first-or l d) (if (null? l) 0 (car l)))
  (string-length (first-or '() "a")))
(bad values-too-many
  (: f (-> (Values Integer Integer)))
  (define (f) (values 1 2))
  (+ 1 (call-with-values f (lambda (a) a))))
(bad values-of-another-kind
  (: f (-> Integer (Values Integer String)))
  (define (f n) (values n "a"))
  (call-with-values (lambda () (f 1)) +))
;;; Any number of arguments, for procedures without a type line.
(good a-rest-parameter-is-a-list
  (define (f x . l) (+ x (length l)))
  (define (total . l) (if (null? l) 0 (+ (car l) (apply total (cdr l)))))
  (list (f 1) (f 1 2 3) (total 1 2 3))
  (1 3 6))
(good apply-takes-a-list-apart
  (define (f x . l) (+ x (length l)))
  (: g (-> (Listof Integer) Integer))
  (define (g l) (if (pair? l) (apply f l) (apply f 7 l)))
  (: h (-> (Listof Integer) (Listof Integer)))
  (define (h l) (apply (lambda (x y . more) more) 1 2 l))
  (list (g '()) (g '(1 2)) (h '(3 4)))
  (7 2 (3 4)))
(bad apply-to-too-few
  (define (f x . l) (+ x (length l)))
  (: g (-> (Listof Integer) Integer))
  (define (g l) (apply f l))
  (g '()))
(bad apply-to-too-many
  (define (f x y) (+ x y))
  (: g (-> (Listof Integer) Integer))
  (define (g l) (apply f l))
  (g '(1 2 3)))
(bad a-wrong-one-among-the-rest
  (define (total . l) (if (null? l) 0 (+ (car l) (apply total (cdr l)))))
  (total 1 "2" 3))
(bad no-arguments-for-call/cc (call-with-current-continuation))
(bad one-argument-for-call-with-values (call-with-values (lambda () 1)))
;;; Standard procedures with optional arguments, and for any number of lists.
(good parts-of-things
  (define v (vector 1 2 3 4)) (define s (string-copy "abcd"))
  (vector-copy! v 0 v 2) (vector-fill! v 0 3) (string-fill! s #\x 1 3)
  (list (vector->list v 1 3) (string->vector "abc" 1) (vector->string (vector #\a #\b) 0 1) s
        (utf8->string (bytevector 65 66 67) 1) (bytevector-copy (bytevector 1 2 3) 1 2))
  ((4 3) #(#\b #\c) "a" "axxd" "BC" #u8(2)))
(bad a-part-too-far (vector->list (vector 1 2 3) 1 4))
(refused a-copy-that-does-not-fit      ; an error, but chibi copies as much as there is room for
  (vector-copy! (vector 1 2 3) 1 (vector 7 8 9 10) 1))
(good into-a-vector-that-takes-more
  (: grown (-> (v : (Vectorof Integer)) (Vectorof (U #f Integer))))
  (define (grown v)
    (let ((new (ann (make-vector (* 2 (vector-length v)) #f) (Vectorof (U #f Integer)))))
      (vector-copy! new 0 v)
      new))
  (grown (vector 1 2))
  #(1 2 #f #f))
(bad into-a-vector-that-takes-less
  (: f (-> (Vectorof Integer) (Vectorof (U #f Integer)) Integer))
  (define (f to from)
    (vector-copy! to 0 from 0 (min (vector-length to) (vector-length from)))
    (+ 1 (vector-ref to 0)))
  (f (vector 1) (vector #f)))
(good many-lists
  (define (inner a b) (apply + (map * a b)))
  (list (inner '(1 2) '(3 4)) (map (lambda (a b c) (list c b a)) '(1 2) '(x y) '("p" "q"))
        (vector-map + #(1 2) #(10 20)) (string-map (lambda (a b) (if (char<? a b) a b)) "adc" "bbb")
        (map car '())
        (vector-map (lambda (a b c) (+ a (string-length b) c)) (vector 1) (vector "xy") (vector 3)))
  (11 (("p" x 1) ("q" y 2)) #(11 22) "abb" () #(6)))
(bad many-lists-in-the-wrong-order (map (lambda (n s) (+ n (string-length s))) '("p" "q") '(1 2)))
(good nothing-left-for-apply
  (define (f x . l) (apply + x (map (lambda (y) (* 2 y)) l)))
  (list (f 1) (f 1 2 3))
  (1 11))
(good parts-of-each
  (: seconds (-> (Listof (List Symbol Integer)) (Listof Integer)))
  (define (seconds l) (map cadr l))
  (: names (-> (Listof (List (List Symbol Integer) String)) (Listof Symbol)))
  (define (names l) (map caar l))
  (list (seconds '((a 1) (b 2))) (names '(((a 1) "x"))) (apply + (map cadr '((a 1) (b 2)))))
  ((1 2) (a) 3))
(bad no-second-part
  (map cadr '((a 1) (b))))
;;; "For every A" means that each call may choose another A.  So nothing may pass from one call to
;;; the next: not in a vector, not in a variable, and not through a continuation (a trick that
;;; Harper and Lillibridge found for ML in 1991).
(bad one-vector-for-every-type
  (: f (All (A) (-> (U #f A) (U #f A))))
  (define f
    (let ((cell (vector #f)))
      (lambda (x) (let ((old (vector-ref cell 0))) (vector-set! cell 0 x) old))))
  (f 1)
  (let ((s (f "abc"))) (if s (string-length s) 0)))
(bad one-variable-for-every-type
  (: f (All (A) (-> (U #f A) (U #f A))))
  (define f (let ((cell #f)) (lambda (x) (let ((old cell)) (set! cell x) old))))
  (f 1)
  (let ((s (f "abc"))) (if s (string-length s) 0)))
(bad one-continuation-for-every-type
  (: f (All (A) (-> A A)))
  (define f (call-with-current-continuation (lambda (k) (lambda (x) (k (lambda (y) x))))))
  (f 1)
  (string-length (f "abc")))
(good a-procedure-that-wants-one-for-every-type
  (: both (-> (All (A) (-> A A)) Integer))
  (define (both same) (+ (same 1) (string-length (same "abc"))))
  (both (lambda (x) x))
  4)
(bad a-procedure-that-is-not-for-every-type
  (: both (-> (All (A) (-> A A)) Integer))
  (define (both same) (+ (same 1) (string-length (same "abc"))))
  (both (lambda (x) 5)))
;;;; What is wanted of the result, and what a type line says inside a procedure, reach a call of
;;;; map.
(good "1"
  (: f (-> (Listof Integer) (Listof (U 0 1))))
  (define (f l) (map (lambda (x) (if (< x 0) 1 0)) l))
  (f '(1))
  (0))
(good "2"
  (: f (-> (Pairof Integer (Listof Integer)) (Listof (U 0 1))))
  (define (f l) (map (lambda (x) (if (< x 0) 1 0)) l))
  (f '(1))
  (0))
(good "3"
  (: f (-> (Listof Integer) (Listof (Listof (U 0 1)))))
  (define (f l) (map (lambda (x) (map (lambda (y) (if (< x y) 1 0)) l)) l))
  (f '(1 2))
  ((0 1) (0 0)))
(good "4"
  (: f (-> (Listof Integer) (Listof (Listof (U 0 1)))))
  (define (f l) (if (null? l) '() (map (lambda (x) (map (lambda (y) (if (< x y) 1 0)) l)) l)))
  (f '(1 2))
  ((0 1) (0 0)))
(good "vector 1"
  (: f (-> (m : (Vectorof Number) where (<= 3 (vector-length m))) Any))
  (define (f m)
    (vector-map (lambda (j) (vector-ref m j))
                (ann #(0 1 2) (Vectorof (j : Natural where (< j 3))))))
  (f #(1 2 3))
  #(1 2 3))
(strict "vector 2"
  (: f (-> (m : (Vectorof Number) where (<= 3 (vector-length m))) Any))
  (define (f m) (map (lambda (j) (vector-ref m j)) '(0 1 2)))
  (f #(1 2 3)))
(good "vector 3"
  (: f (-> (m : (Vectorof Number) where (<= 3 (vector-length m))) Any))
  (define (f m)
    (vector-map (lambda (j) (: j (j : Natural where (< j 3))) (vector-ref m j)) #(0 1 2)))
  (f #(1 2 3))
  #(1 2 3))
(bad "line, wrong"
  (: f (-> (m : (Vectorof Number) where (<= 3 (vector-length m))) Any))
  (define (f m) (map (lambda (j) (: j (j : Natural where (< j 3))) (vector-ref m j)) '(0 1 3)))
  (f #(1 2 3)))
(good "line, right"
  (: f (-> (m : (Vectorof Number) where (<= 3 (vector-length m))) Any))
  (define (f m) (map (lambda (j) (: j (j : Natural where (< j 3))) (vector-ref m j)) '(0 1 2)))
  (f #(1 2 3))
  (1 2 3))
(good "line, wider"
  (map (lambda (j) (: j Real) (+ j 1)) '(0 1 3))
  (1 2 4))
(bad "line, another type"
  (map (lambda (j) (: j String) (string-length j)) '(0 1 3)))
(good "line, a new vector"
  (vector-map (lambda (j) (: j Real) (+ j 1)) (make-vector 3 1))
  #(2 2 2))
(strict "wanted, wrong"
  (: f (-> (Listof Integer) (Listof (U 0 1))))
  (define (f l) (map (lambda (x) (if (< x 0) 1 2)) l))
  (f '(1)))
;;;; Arguments before the list of apply.
(bad "apply"
  (: f (-> (Listof String) Any))
  (define (f l) (apply + 1 l))
  (f '("a")))
(good "apply, right"
  (: f (-> (Listof Integer) Any))
  (define (f l) (apply + 1 l))
  (f '(1))
  2)
(bad "apply, 2"
  (: f (-> (Listof Integer) Any))
  (define (f l) (apply + "a" l))
  (f '(1)))
(finish)
