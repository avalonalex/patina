;;; Loops: what is guessed of their variables and of their value, and what a type line for them
;;; says.
(import (scheme base) (scheme char) (scheme cxr) (scheme lazy) (scheme case-lambda)
        (scheme inexact) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")

;;;; What a loop builds.
(good "two lists in a pair"
  (define (evens+odds l)
    (let loop ((l l) (r (cons '() '())))
      (cond ((null? l) r)
            ((even? (car l)) (loop (cdr l) (cons (cons (car l) (car r)) (cdr r))))
            (else (loop (cdr l) (cons (car r) (cons (car l) (cdr r))))))))
  (evens+odds '(1 2 3 4))
  ((4 2) 3 1))
(good "a sum in front of a list"
  (define (sum+list l)
    (let loop ((l l) (r (cons 0 '())))
      (if (null? l) r (loop (cdr l) (cons (+ (car l) (car r)) (cons (car l) (cdr r)))))))
  (sum+list '(1 2 3))
  (6 3 2 1))
(good "a queue"
  (define (last-of l)
    (let loop ((l l) (q (cons '() '())))
      (cond ((pair? l) (loop (cdr l) (cons (car q) (cons (car l) (cdr q)))))
            ((pair? (car q)) (car q))
            ((pair? (cdr q)) (loop l (cons (reverse (cdr q)) '())))
            (else 'empty))))
  (last-of '(1 2 3))
  (1 2 3))
(good "a list that is not empty stays so"
  (define (f n) (let loop ((n n) (r (list 0))) (if (= n 0) (car r) (loop (- n 1) (cons n r)))))
  (f 3)
  1)
(good "different symbols in front, as in data"
  (define (last-text l)
    (let loop ((l l) (last (cons 'none 0)))
      (cond ((pair? l)
             (loop (cdr l) (if (string? (car l)) (cons 'text (car l)) (cons 'number (car l)))))
            ((eq? (car last) 'text) (string-length (cdr last)))
            (else 0))))
  (last-text '(1 "abc"))
  3)
(bad "and what stands behind is not mixed up"
  (define (last-text l)
    (let loop ((l l) (last (cons 'none 0)))
      (cond ((pair? l)
             (loop (cdr l) (if (string? (car l)) (cons 'text (car l)) (cons 'number (car l)))))
            ((eq? (car last) 'number) (string-length (cdr last)))
            (else 0))))
  (last-text '("abc" 1)))

;;;; Trees need a type with a name, if nobody has a type line.
(refused "copying a tree, without a type line"
  (define (copy-tree x) (if (pair? x) (cons (copy-tree (car x)) (copy-tree (cdr x))) x))
  (copy-tree '((1 2) (3 . 4))))
(good "copying a tree"
  (define-type Tree (U Integer Null (Pairof Tree Tree)))
  (: copy-tree (-> Tree Tree))
  (define (copy-tree x) (if (pair? x) (cons (copy-tree (car x)) (copy-tree (cdr x))) x))
  (copy-tree '((1 2) (3 . 4)))
  ((1 2) (3 . 4)))
(refused "a list in a list in a list, without a type line"
  (define (nest n) (if (= n 0) 0 (list (nest (- n 1)))))
  (nest 3))
(good "a list in a list in a list"
  (define-type Nested (U Integer (List Nested)))
  (: nest (-> Natural Nested))
  (define (nest n) (if (= n 0) 0 (list (nest (- n 1)))))
  (nest 3)
  (((0))))
(good "a binary tree"
  (define-type Tree (U '() (List Tree Integer Tree)))
  (: insert (-> Integer Tree Tree))
  (define (insert x t)
    (cond ((null? t) (list '() x '()))
          ((< x (cadr t)) (list (insert x (car t)) (cadr t) (caddr t)))
          (else (list (car t) (cadr t) (insert x (caddr t))))))
  (insert 2 (insert 1 (insert 3 '())))
  ((() 1 (() 2 ())) 3 ()))
(good "a stream"
  (define-type Stream (Promiseof (Pairof Integer Stream)))
  (: from (-> Integer Stream))
  (define (from n) (delay (cons n (from (+ n 1)))))
  (car (force (cdr (force (from 1)))))
  2)
(good "walking through a tree with map"
  (define (total t) (cond ((pair? t) (apply + (map total t))) ((number? t) t) (else 0)))
  (total '(1 (2 3) 4))
  10)
(good "and with for-each, in a loop"
  (: leaves (-> Any Integer))
  (define (leaves t)
    (let ((n 0))
      (let walk ((t t)) (if (list? t) (for-each walk t) (set! n (+ n 1))))
      n))
  (leaves '(1 (2 3) 4))
  4)

;;;; A test for a type that mentions itself.
(define-syntax expressions
  (syntax-rules ()
    ((_ kind name form ...)
     (kind name
       (define-type Exp (U Integer Symbol (List 'add Exp Exp)))
       (: value-of (-> Exp Integer))
       (define (value-of e)
         (cond ((exact-integer? e) e) ((symbol? e) 0)
               (else (+ (value-of (cadr e)) (value-of (caddr e))))))
       form ...))))
(expressions good "whatever comes in is looked at first"
  (: exp? (-> Any Boolean : Exp))
  (define (exp? x)
    (or (exact-integer? x) (symbol? x)
        (and (list? x) (= (length x) 3) (eq? (car x) 'add) (exp? (cadr x)) (exp? (caddr x)))))
  (define (value x) (if (exp? x) (value-of x) 'nonsense))
  (list (value '(add 1 (add x 2))) (value '(add 1)))
  (3 nonsense))
(expressions bad "and one look too few is seen"
  (: exp? (-> Any Boolean : Exp))
  (define (exp? x)
    (or (exact-integer? x) (symbol? x)
        (and (list? x) (= (length x) 3) (eq? (car x) 'add) (exp? (cadr x)))))
  (if (exp? '(add 1 "a")) (value-of '(add 1 "a"))))

;;;; What does not change stays what it is; and what is wanted of a loop's value.
(good "binary search, as everybody writes it"
  (: search (-> (v : (Vectorof Integer)) Integer
                (U (i : Integer where (<= 0 i) (< i (vector-length v))) #f)))
  (define (search v x)
    (let loop ((lo 0) (hi (vector-length v)))
      (if (< lo hi)
          (let ((mid (quotient (+ lo hi) 2)))
            (cond ((< (vector-ref v mid) x) (loop (+ mid 1) hi))
                  ((< x (vector-ref v mid)) (loop lo mid))
                  (else mid)))
          #f)))
  (list (search (vector 1 3 5) 3) (search (vector 1 3 5) 4))
  (1 #f))
(good "a vector that is handed on at each call"
  (: total (-> (Vectorof Integer) Integer))
  (define (total v)
    (let loop ((v v) (i 0) (sum 0))
      (if (< i (vector-length v)) (loop v (+ i 1) (+ sum (vector-ref v i))) sum)))
  (total (vector 1 2 3))
  6)
(define-syntax sorting
  (syntax-rules ()
    ((_ kind name form ...)
     (kind name
       (: sorted? (-> (Listof Integer) Boolean))
       (define (sorted? l)
         (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (sorted? (cdr l)))))
       (define-type Sorted (l : (Listof Integer) where (sorted? l)))
       (: insert (-> (x : Integer) (l : Sorted)
                     (r : Sorted where (pair? r)
                                       (or (= (car r) x) (and (pair? l) (= (car r) (car l)))))))
       (define (insert x l)
         (cond ((null? l) (list x)) ((<= x (car l)) (cons x l))
               (else (cons (car l) (insert x (cdr l))))))
       (: sort (-> (Listof Integer) Sorted))
       form ...))))
(sorting good "a sort that calls itself"
  (define (sort l) (if (null? l) '() (insert (car l) (sort (cdr l))))) (sort '(3 1 2)) (1 2 3))
(sorting good "a sort with a loop"
  (define (sort l)
    (let loop ((l l) (out '()))
      (: out Sorted)
      (if (null? l) out (loop (cdr l) (insert (car l) out)))))
  (sort '(3 1 2))
  (1 2 3))
(sorting strict "a sort that forgets to insert, for a list that is sorted the other way round"
  (define (sort l)
    (let loop ((l l) (out '()))
      (: out Sorted)
      (if (null? l) out (loop (cdr l) (cons (car l) out)))))
  (sort '(3 2 1)))
(sorting good "a type line for the loop"
  (define (sort l)
    (let loop ((l l) (out '()))
      (: loop (-> (Listof Integer) Sorted Sorted))
      (if (null? l) out (loop (cdr l) (insert (car l) out)))))
  (sort '(3 1 2))
  (1 2 3))
(bad "a loop whose value is not what is wanted"
  (: f (-> Natural String))
  (define (f n) (let loop ((i 0)) (if (= i n) i (loop (+ i 1)))))
  (string-length (f 3)))
(bad "nor after another call"
  (: f (-> Natural String))
  (define (f n) (let loop ((i 0)) (if (= i n) "a" (begin (loop (+ i 1)) i))))
  (string-length (f 3)))
(good "a loop that calls itself in the middle"
  (: f (-> (Listof Integer) Natural))
  (define (f l) (let loop ((l l)) (if (null? l) 0 (+ 1 (loop (cdr l))))))
  (f '(4 5 6))
  3)

;;;; Type lines at the start of a loop.
(good "one for the loop itself"
  (: f (-> Natural (Listof Natural)))
  (define (f n)
    (let loop ((i 0) (out '()))
      (: loop (-> Natural (Listof Natural) (Listof Natural)))
      (if (= i n) out (loop (+ i 1) (cons i out)))))
  (f 3)
  (2 1 0))
(strict "one that is wrong"
  (: f (-> Natural (Listof Natural)))
  (define (f n)
    (let loop ((i 0) (out '()))
      (: loop (-> Natural String (Listof Natural)))
      (if (= i n) out (loop (+ i 1) (cons i out)))))
  (f 3))
(strict "one for a variable, and a call that does not keep it"
  (: f (-> Natural Integer))
  (define (f n) (let loop ((i 0) (x 'a)) (: x Symbol) (if (= i n) 0 (loop (+ i 1) "s"))))
  (f 3))
(strict "one for a variable, with a condition that a call does not keep"
  (let loop ((i 0) (k 0))
    (: k (k : Integer where (= k (* 2 i))))
    (if (= i 3) k (loop (+ i 1) (+ k 5)))))
(strict "one for something that is not there"
  (define (f n) (: loop Integer) (+ n 1)) (f 1))
;;;; A loop that hands itself to another procedure: its value is not known yet, or its type grows.
(good "walk"
  (: f (-> Any Any))
  (define (f t) (let walk ((t t)) (if (list? t) (map walk t) 1)))
  (f '(1 (2 (3))))
  (1 (1 (1))))
(good "walk, a procedure"
  (: f (-> Any Any))
  (define (walk t) (if (list? t) (map walk t) 1))
  (define (f t) (walk t))
  (f '(1 (2 (3))))
  (1 (1 (1))))
(strict "walk, given to map"
  (: f (-> (Listof Any) Any))
  (define (walk t) (if (list? t) (map walk t) 1))
  (define (f t) (map walk t))
  (f '(1 (2 (3)))))
(good "count leaves"
  (: f (-> Any Integer))
  (define (f t) (let walk ((t t)) (if (list? t) (apply + (map walk t)) 1)))
  (f '(1 (2 (3))))
  3)
(bad "count leaves, wrong"
  (: f (-> Any Integer))
  (define (f t) (let walk ((t t)) (if (list? t) (apply + 0 (map walk t)) "a")))
  (f '(1 (2 (3)))))
(strict "without a line"
  (define (walk t) (if (list? t) (map walk t) 1))
  (walk '(1 (2 (3)))))
(good "two arguments"
  (: f (-> Any Any Any))
  (define (f t u) (let walk ((t t) (u u)) (if (and (list? t) (list? u)) (map walk t u) 1)))
  (f '(1 (2 (3))) '(1 (2 (3))))
  (1 (1 (1))))
(strict "for-each"
  (: f (-> Any Any))
  (define (f t) (let walk ((t t)) (if (list? t) (for-each walk t) (string-length t))))
  (f '("a")))
(good "group-by"
  (: group-by (All (K A) (-> (-> A K) (Listof A) (Listof (Pairof K (Listof A))))))
  (define (group-by key l)
    (let loop ((l l) (groups '()))
      (if (null? l) groups
          (let* ((k (key (car l))) (old (assoc k groups)))
            (loop (cdr l)
              (if old (map (lambda (g) (if (eq? g old) (cons k (cons (car l) (cdr g))) g)) groups)
                  (cons (list k (car l)) groups)))))))
  (group-by even? '(1 2 3 4))
  ((#t 4 2) (#f 3 1)))
;; Five counters that change independently of each other.
(good "five counters"
  (: kinds (-> (Listof Integer) (Listof Integer)))
  (define (kinds l)
    (let loop ((l l) (a 0) (b 0) (c 0) (d 0) (e 0))
      (cond ((null? l) (list a b c d e)) ((< (car l) 0) (loop (cdr l) (+ a 1) b c d e))
            ((= (car l) 0) (loop (cdr l) a (+ b 1) c d e))
            ((< (car l) 10) (loop (cdr l) a b (+ c 1) d e))
            ((< (car l) 100) (loop (cdr l) a b c (+ d 1) e))
            (else (loop (cdr l) a b c d (+ e 1))))))
  (kinds '(1 -2 30 0 500 7))
  (1 1 2 1 1))
;; What the loop compares its variable with may be true of the result, too.
(good "the result of a search is an index, or the size"
  (: at (-> (v : (Vectorof Integer)) Integer))
  (define (at v)
    (let ((i (let loop ((i 0)) (if (< i (vector-length v)) (loop (+ i 1)) i))))
      (if (= i (vector-length v)) 0 (vector-ref v i))))
  (at (vector 1 2))
  0)
(good "a loop counts up to n"
  (: last (-> (n : Natural) Integer))
  (define (last n)
    (let ((i (let loop ((i 0)) (if (= i n) i (loop (+ i 1))))))
      (vector-ref (make-vector (+ n 1) 0) i)))
  (last 5)
  0)
(bad "a loop counts one too far"
  (: last (-> (n : Natural) Integer))
  (define (last n)
    (let ((i (let loop ((i 0)) (if (< n i) i (loop (+ i 1))))))
      (vector-ref (make-vector (+ n 1) 0) i)))
  (last 5))
(finish)
