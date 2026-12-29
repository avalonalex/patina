;; Loops and the numbers in them, for the checker of `(patina typed)` (#1311, chapter 11 of
;; PRD/typed/TYPED_DESIGN.md): what stays true in every round, what is known of the result, and numbers that
;; are handed on inside of pairs, lists and several values.  Each program runs as well.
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

(test-begin "typed-check-indexes")


;;; What a loop builds.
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

;;; Trees need a type with a name, if nobody has a type line.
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

;;; What does not change stays what it is; and what is wanted of a loop's value.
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

;;; Type lines at the start of a loop.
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

;;; A loop that hands itself to another procedure: its value is not known yet, or its type grows.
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
;;; What a loop gives is an index.
(bad "one too far"
  (: last (-> (n : Natural) Integer))
  (define (last n)
    (let ((i (let loop ((i 0)) (if (< i n) (loop (+ i 1)) i)))) (vector-ref (make-vector n 0) i)))
  (last 3))
(good "insertion sort, as in SRFI 132"
  (: sort! (All (A) (-> (-> A A Any) (v : (Vectorof A)) (start : Natural)
                        (end : Natural where (<= end (vector-length v))) Void)))
  (define (sort! elt< v start end)
    (do ((i (+ 1 start) (+ i 1)))
        ((>= i end))
      (let ((val (vector-ref v i)))
        (vector-set! v (let lp ((j i))
                         (if (<= j start) start
                             (let* ((j-1 (- j 1)) (vj-1 (vector-ref v j-1)))
                               (cond ((elt< val vj-1) (vector-set! v j vj-1) (lp j-1))
                                     (else j)))))
                     val))))
  (let ((v (vector 3 1 2))) (sort! < v 0 3) (vector-ref v 0))
  1)
(refused "a loop that can leave the vector on its left"
  (: sort! (-> (v : (Vectorof Integer)) (end : Natural where (<= end (vector-length v))) Void))
  (define (sort! v end)
    (do ((i 1 (+ i 1)))
        ((>= i end))
      (let lp ((j i)) (if (< (vector-ref v j) (vector-ref v (- j 1))) (lp (- j 1)) 0)))))

;;; Java's binary search was wrong for nine years: lo + hi can be too large for an int.  Here `int` says
;;; what an int is.  In Scheme the same sum is always right, see the binary search above.
(refused "binary search, with numbers that have an end"
  (define-type Int (i : Integer where (<= -2147483648 i 2147483647)))
  (: int (-> (x : Int) (r : Int where (= r x))))
  (define (int x) x)
  (: middle (-> (lo : Natural where (<= lo 2147483647)) (hi : Int where (<= lo hi)) Int))
  (define (middle lo hi) (quotient (int (+ lo hi)) 2)))
(good "and its repair"
  (define-type Int (i : Integer where (<= -2147483648 i 2147483647)))
  (: int (-> (x : Int) (r : Int where (= r x))))
  (define (int x) x)
  (: middle (-> (lo : Natural where (<= lo 2147483647)) (hi : Int where (<= lo hi))
                (m : Int where (<= lo m hi))))
  (define (middle lo hi) (int (+ lo (quotient (int (- hi lo)) 2))))
  (middle 2147483640 2147483646)
  2147483643)

;;; Several values.
(good "a number among several values"
  (: f (-> (n : Natural) (r : Natural where (< n r))))
  (define (f n) (call-with-values (lambda () (values (+ n 1) 'a)) (lambda (m a) m)))
  (f 1)
  2)
(good "in one of two ways"
  (: f (-> (n : Natural) (r : Natural where (< n r))))
  (define (f n)
    (let-values (((m a) (if (< n 3) (values (+ n 1) 'a) (values (+ n 2) "b")))) m))
  (f 3)
  5)
(refused "one of the two is too small"
  (: f (-> (n : Natural) (r : Natural where (< n r))))
  (define (f n) (let-values (((m a) (if (< n 3) (values (+ n 1) 'a) (values n "b")))) m)))
(good "a type line for several values"
  (: g (-> (n : Natural) (Values (r : Natural where (< n r)) Symbol)))
  (define (g n) (values (+ n 1) 'a))
  (: f (-> (n : Natural) (r : Natural where (< n r))))
  (define (f n) (let-values (((m a) (g n))) m))
  (f 1)
  2)
(refused "no value is not one value"
  (for-each (lambda (x) (values)) '(1 2)))

;;; Numbers inside of pairs and lists.
(good "the car of a new pair"
  (: f (-> (x : Natural) (r : Natural where (= x r))))
  (define (f x) (car (cons x "a")))
  (f 2)
  2)
(good "a pair of small numbers"
  (define-type Digit (d : Natural where (<= d 9)))
  (: f (-> Natural (Pairof Digit Digit)))
  (define (f x) (if (< x 10) (cons x x) (cons 1 2)))
  (f 3)
  (3 . 3))
(refused "one of them can be larger"
  (define-type Digit (d : Natural where (<= d 9)))
  (: f (-> Natural (Pairof Digit Digit)))
  (define (f x) (if (< x 10) (cons x (+ x 1)) (cons 1 2))))
(good "a list of small numbers"
  (define-type Digit (d : Natural where (<= d 9)))
  (: f (-> Natural (Listof Digit)))
  (define (f x) (if (< x 10) (list x x) (cons 1 '())))
  (f 3)
  (3 3))
(refused "and in a list"
  (define-type Digit (d : Natural where (<= d 9)))
  (: f (-> Natural (Listof Digit)))
  (define (f x) (if (<= x 10) (list 1 x) '())))
(good "an argument that is a list or another one"
  (define-type Digit (d : Natural where (<= d 9)))
  (: size (-> (Listof Digit) Integer))
  (define (size l) (length l))
  (: f (-> Natural (Listof Digit) Integer))
  (define (f d l) (size (if (< d 5) (cons d l) l)))
  (f 3 '(1))
  2)
(refused "where the number can be too large"
  (define-type Digit (d : Natural where (<= d 9)))
  (: size (-> (Listof Digit) Integer))
  (define (size l) (length l))
  (: f (-> Natural (Listof Digit) Integer))
  (define (f d l) (size (if (< d 11) (cons d l) l))))

;;; A loop that collects numbers.
(good "all digits"
  (define-type Digit (d : Natural where (<= d 9)))
  (: digits (-> Any (Listof Digit)))
  (define (digits x)
    (let loop ((d 9) (all '())) (if (= d 0) all (loop (- d 1) (if (eqv? x d) all (cons d all))))))
  (length (digits 4))
  8)
(refused "one number too many"
  (define-type Digit (d : Natural where (<= d 9)))
  (: digits (-> Any (Listof Digit)))
  (define (digits x)
    (let loop ((d 10) (all '())) (if (= d 0) all (loop (- d 1) (if (eqv? x d) all (cons d all)))))))
(good "a pair, or #f if there is none"
  (define-type Place (p : Natural where (<= p 8)))
  (: find-it (-> Any (U (Pairof Place Place) #f)))
  (define (find-it x)
    (let loop ((i 0) (best #f))
      (if (= i 81) best (loop (+ i 1) (if (eqv? x i) (cons (quotient i 9) (remainder i 9)) best)))))
  (find-it 20)
  (2 . 2))
(refused "a table that is one longer"
  (define-type Place (p : Natural where (<= p 8)))
  (: find-it (-> Any (U (Pairof Place Place) #f)))
  (define (find-it x)
    (let loop ((i 0) (best #f))
      (if (= i 82) best (loop (+ i 1) (if (eqv? x i) (cons (quotient i 9) (remainder i 9)) best))))))

;;; A procedure that says how long something is, handed on.
(good "vector-length is handed on"
  (: get (-> (-> (v : Vector) (n : Natural where (<= n (vector-length v)))) Vector Natural Any))
  (define (get size v i) (if (< i (size v)) (vector-ref v i) 'none))
  (list (get vector-length (vector 'a 'b) 1) (get vector-length (vector 'a 'b) 2))
  (b none))
(bad "a length that is only a number"
  (: get (-> (-> (v : Vector) (n : Natural where (<= n (vector-length v)))) Vector Natural Any))
  (define (get size v i) (if (< i (size v)) (vector-ref v i) 'none))
  (get (lambda (v) 3) (vector 'a 'b) 2))
(good "the sizes of all that has one"
  (: with-both (All (A) (-> (-> (l : (Listof Any)) (n : Natural where (= n (length l))))
                            (-> (s : String) (n : Natural where (= n (string-length s))))
                            (-> (b : Bytevector) (n : Natural where (= n (bytevector-length b)))) A A)))
  (define (with-both f g h x) (if (= (f '(1 2)) (g "ab") (h (bytevector 1 2))) x x))
  (with-both length string-length bytevector-length 'done)
  done)

;;; Optional arguments.  The type gives them names, and they are in the list of the rest.
(good "where to end, if somebody says it"
  (: total (case-> (-> (Vectorof Integer) Integer)
                   (-> (v : (Vectorof Integer)) (end : Natural where (<= end (vector-length v))) Integer)))
  (define (total v . rest)
    (let ((end (if (pair? rest) (car rest) (vector-length v))))
      (let loop ((i 0) (sum 0)) (if (< i end) (loop (+ i 1) (+ sum (vector-ref v i))) sum))))
  (list (total (vector 1 2 3)) (total (vector 1 2 3) 2))
  (6 3))
(bad "nobody has said that it is a place"
  (: total (case-> (-> (Vectorof Integer) Integer) (-> (Vectorof Integer) Natural Integer)))
  (define (total v . rest)
    (let ((end (if (pair? rest) (car rest) (vector-length v))))
      (let loop ((i 0) (sum 0)) (if (< i end) (loop (+ i 1) (+ sum (vector-ref v i))) sum))))
  (total (vector 1 2 3) 4))
(good "a condition between two of them"
  (: part (All (A) (-> (v : (Vectorof A)) (start : Natural)
                       (end : Natural where (<= start end) (<= end (vector-length v)))
                       (r : (Vectorof A) where (= (vector-length r) (- end start))))))
  (define (part v . where) (vector-copy v (car where) (cadr where)))
  (vector-ref (part (vector 'a 'b 'c 'd) 1 3) 1)
  c)
(bad "the two of them the wrong way round"
  (: part (All (A) (-> (v : (Vectorof A)) (start : Natural)
                       (end : Natural where (<= start end) (<= end (vector-length v))) (Vectorof A))))
  (define (part v . where) (vector-copy v (cadr where) (car where)))
  (part (vector 'a 'b 'c 'd) 1 3))
(bad "a result that is as long as another argument says"
  (: two (-> (m : Natural) (n : Natural) (r : (Vectorof Any) where (= (vector-length r) n))))
  (define (two . sizes) (make-vector (car sizes) 0))
  (vector-ref (two 1 5) 4))
(good "handed on with apply"
  (: tail (All (A) (-> (l : (Listof A)) (n : Natural where (<= n (length l)))
                       (r : (Listof A) where (= (length r) (- (length l) n))))))
  (define (tail l n) (list-tail l n))
  (: tail-too (All (A) (-> (l : (Listof A)) (n : Natural where (<= n (length l)))
                           (r : (Listof A) where (= (length r) (- (length l) n))))))
  (define (tail-too . all) (apply tail all))
  (length (tail-too '(a b c) 1))
  2)
(bad "handed on with one more in front"
  (: place (-> (v : (Vectorof Any)) (i : Natural where (< i (vector-length v))) Any))
  (define (place v i) (vector-ref v i))
  (: later (-> (v : (Vectorof Any)) (i : Natural) (k : Natural where (< k (vector-length v))) Any))
  (define (later v . is) (apply place v (list (+ (cadr is) (car is)))))
  (later (vector 1 2) 1 1))
(bad "the list is another one by then"
  (: sized (-> (n : Natural) (r : (Vectorof Any) where (= (vector-length r) n))))
  (define (sized . rest) (set! rest (list 1)) (make-vector (car rest) 0))
  (vector-ref (sized 5) 4))
(good "names for some, and any number after them"
  (: pick (-> (v : (Vectorof Any)) (i : Natural where (< i (vector-length v))) Any * Any))
  (define (pick v . rest) (if (null? (cdr rest)) (vector-ref v (car rest)) (cdr rest)))
  (list (pick (vector 1 2) 1) (pick (vector 1 2) 1 'a 'b))
  (2 (a b)))

;;; Constants below 0 are below 0.
(refused "a constant that is no index"
  (: f (-> (x : -3) Any))
  (define (f x) (vector-ref (make-vector 5 0) (+ x 1))))
(refused "one of two constants"
  (: f (-> (U 0 -3) (r : Natural)))
  (define (f x) x))

;;; Nobody has said what this is, and the loop asks how long it is.
(says "a vector that nobody knows"
  ("p: in (vector-ref b c)"
   "   b is Any and has to be Vector"
   "   nobody has said what b is: p needs a type line, such as (: p (-> ...))")
  (define (p b) (let loop ((c 0)) (if (< c 9) (begin (vector-ref b c) (loop (+ c 1))) 1))))

(test-end)
