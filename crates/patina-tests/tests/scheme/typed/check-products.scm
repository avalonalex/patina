;; Products of unknown numbers in the conditions of `(patina typed)` (#1311): tables that are kept in
;; one vector, division by a number that is not known, squares.  To the method for sums a product of
;; two unknowns is one more unknown.  Two things are known of it: the product of two facts is a fact,
;; and a square is never negative.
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

(test-begin "typed-check-products")


;;; Tables that are kept in one vector.
(good "a place in a table"
  (: at (All (A) (-> (cells : (Vectorof A)) (w : Natural)
                     (h : Natural where (= (vector-length cells) (* w h)))
                     (x : Natural where (< x w)) (y : Natural where (< y h)) A)))
  (define (at cells w h x y) (vector-ref cells (+ (* w y) x)))
  (at (vector 'a 'b 'c 'd 'e 'f) 3 2 1 1)
  e)
(strict "a place in a table, rows for columns"
  (: at (All (A) (-> (cells : (Vectorof A)) (w : Natural)
                     (h : Natural where (= (vector-length cells) (* w h)))
                     (x : Natural where (< x w)) (y : Natural where (< y h)) A)))
  (define (at cells w h x y) (vector-ref cells (+ (* w x) y)))
  (at (vector 'a 'b 'c 'd 'e 'f) 3 2 1 1))
(bad "a place in a table, one too far"
  (: at (All (A) (-> (cells : (Vectorof A)) (w : Natural)
                     (h : Natural where (= (vector-length cells) (* w h)))
                     (x : Natural where (<= x w)) (y : Natural where (< y h)) A)))
  (define (at cells w h x y) (vector-ref cells (+ (* w y) x)))
  (at (vector 'a 'b 'c 'd 'e 'f) 3 2 3 1))
(good "a table with three directions"
  (: at
     (-> (cells : (Vectorof Symbol)) (a : Natural) (b : Natural)
       (c : Natural where (= (vector-length cells) (* a b c)))
       (i : Natural where (< i a)) (j : Natural where (< j b)) (k : Natural where (< k c)) Symbol))
  (define (at cells a b c i j k) (vector-ref cells (+ k (* c (+ j (* b i))))))
  (at (vector 'a 'b 'c 'd 'e 'f 'g 'h) 2 2 2 1 0 1)
  f)
(good "a table that is filled"
  (: table (-> (w : Natural) (h : Natural) (-> Natural Natural Integer)
               (v : (Vectorof Integer) where (= (vector-length v) (* w h)))))
  (define (table w h f)
    (let ((v (make-vector (* w h) 0)))
      (do ((y 0 (+ y 1))) ((= y h) v)
        (do ((x 0 (+ x 1))) ((= x w)) (vector-set! v (+ x (* w y)) (f x y))))))
  (table 3 2 (lambda (x y) (+ x (* 10 y))))
  #(0 1 2 10 11 12))
(good "a table that is turned"
  (: turn (-> (w : Natural) (h : Natural)
              (v : (Vectorof Integer) where (= (vector-length v) (* w h)))
              (r : (Vectorof Integer) where (= (vector-length r) (* w h)))))
  (define (turn w h v)
    (let ((r (make-vector (* w h) 0)))
      (do ((y 0 (+ y 1))) ((= y h) r)
        (do ((x 0 (+ x 1))) ((= x w))
          (vector-set! r (+ y (* h x)) (vector-ref v (+ x (* w y))))))))
  (turn 3 2 (vector 1 2 3 4 5 6))
  #(1 4 2 5 3 6))
(refused "a table that is turned wrongly"
  (: turn (-> (w : Natural) (h : Natural)
              (v : (Vectorof Integer) where (= (vector-length v) (* w h)))
              (r : (Vectorof Integer) where (= (vector-length r) (* w h)))))
  (define (turn w h v)
    (let ((r (make-vector (* w h) 0)))
      (do ((y 0 (+ y 1))) ((= y h) r)
        (do ((x 0 (+ x 1))) ((= x w))
          (vector-set! r (+ y (* w x)) (vector-ref v (+ x (* w y)))))))))
(good "a triangle: row i has i + 1 places"
  (: at (-> (cells : (Vectorof Symbol))
            (n : Natural where (<= (* n (+ n 1)) (* 2 (vector-length cells))))
            (i : Natural where (< i n)) (j : Natural where (<= j i)) Symbol))
  (define (at cells n i j) (vector-ref cells (+ (quotient (* i (+ i 1)) 2) j)))
  (at (vector 'a 'b 'c 'd 'e 'f) 3 2 1)
  e)
(bad "a triangle, one too far"
  (: at (-> (cells : (Vectorof Symbol))
            (n : Natural where (<= (* n (+ n 1)) (* 2 (vector-length cells))))
            (i : Natural where (< i n)) (j : Natural where (<= j (+ i 1))) Symbol))
  (define (at cells n i j) (vector-ref cells (+ (quotient (* i (+ i 1)) 2) j)))
  (at (vector 'a 'b 'c 'd 'e 'f) 3 2 3))
(good "the nine boxes of a sudoku"
  (: box-of (-> (row : Natural where (< row 9)) (col : Natural where (< col 9))
                (b : Natural where (< b 9))))
  (define (box-of row col) (+ (* 3 (quotient row 3)) (quotient col 3)))
  (box-of 8 8)
  8)
(strict "the nine boxes, wrong"
  (: box-of (-> (row : Natural where (< row 9)) (col : Natural where (< col 9))
                (b : Natural where (< b 9))))
  (define (box-of row col) (+ (* 3 (quotient row 2)) (quotient col 3)))
  (box-of 1 1))

;;; Division by a number that is not known.
(good "from the place back to row and column"
  (: at (All (A) (-> (cells : (Vectorof A)) (w : Natural)
                     (h : Natural where (= (vector-length cells) (* w h)))
                     (x : Natural where (< x w)) (y : Natural where (< y h)) A)))
  (define (at cells w h x y) (vector-ref cells (+ (* w y) x)))
  (: nth (All (A) (-> (cells : (Vectorof A)) (w : Natural where (< 0 w))
                      (h : Natural where (= (vector-length cells) (* w h)))
                      (i : Natural where (< i (vector-length cells))) A)))
  (define (nth cells w h i) (at cells w h (remainder i w) (quotient i w)))
  (nth (vector 'a 'b 'c 'd 'e 'f) 3 2 4)
  e)
(bad "from the place back, the wrong way round"
  (: at (All (A) (-> (cells : (Vectorof A)) (w : Natural)
                     (h : Natural where (= (vector-length cells) (* w h)))
                     (x : Natural where (< x w)) (y : Natural where (< y h)) A)))
  (define (at cells w h x y) (vector-ref cells (+ (* w y) x)))
  (: nth (All (A) (-> (cells : (Vectorof A)) (w : Natural where (< 0 w))
                      (h : Natural where (= (vector-length cells) (* w h)))
                      (i : Natural where (< i (vector-length cells))) A)))
  (define (nth cells w h i) (at cells w h (quotient i w) (remainder i w)))
  (nth (vector 'a 'b 'c 'd 'e 'f) 3 2 5))
(good "an average is not larger than the largest"
  (: average (-> (sum : Natural) (n : Natural where (< 0 n) (<= sum (* n 100)))
                 (r : Natural where (<= r 100))))
  (define (average sum n) (quotient sum n))
  (average 250 3)
  83)
(strict "quotient of a number below 0 goes up"
  (: f (-> (i : Integer) (w : Natural where (< 0 w)) (r : Integer where (<= (* r w) i))))
  (define (f i w) (quotient i w))
  (f -5 3))
(good "floor-quotient goes down"
  (: f (-> (i : Integer) (w : Natural where (< 0 w))
           (r : Integer where (<= (* r w) i) (< i (* (+ r 1) w)))))
  (define (f i w) (floor-quotient i w))
  (f -5 3)
  -2)

;;; Squares.
(good "a square is never negative"
  (: f (-> (x : Integer) (r : Natural where (= r (* x x))))) (define (f x) (* x x))
  (f -3)
  9)
(good "n is at most its square, once one looks at 0"
  (: f (-> (n : Natural) (r : Natural where (<= n r)))) (define (f n) (if (= n 0) 0 (* n n)))
  (f 3)
  9)
(strict "n is at most its square"        ; 0 is a case of its own, and nobody has asked for it
  (: f (-> (n : Natural) (r : Natural where (<= n r)))) (define (f n) (* n n))
  (f 3))
(good "the larger number has the larger square"
  (: f (-> (x : Natural) (y : Integer where (<= x y)) (r : Integer where (<= (* x x) r))))
  (define (f x y) (* y y))
  (f 2 3)
  9)
(strict "not below 0"
  (: f (-> (x : Integer) (y : Integer where (<= x y)) (r : Integer where (<= (* x x) r))))
  (define (f x y) (* y y))
  (f 1 2))
(good "the sum of the first odd numbers"
  (: f (-> (n : Natural) (r : Natural where (= r (* n n)))))
  (define (f n)
    (let loop ((i 0) (s 0))
      (: i (i : Natural where (<= i n)))
      (: s (s : Natural where (= s (* i i))))
      (if (= i n) s (loop (+ i 1) (+ s i i 1)))))
  (f 4)
  16)
(good "the whole part of a square root"
  (: root (-> (n : Natural) (r : Natural where (<= (* r r) n) (< n (* (+ r 1) (+ r 1))))))
  (define (root n)
    (let loop ((r 0))
      (: r (r : Natural where (<= (* r r) n)))
      (if (< n (* (+ r 1) (+ r 1))) r (loop (+ r 1)))))
  (root 17)
  4)
(strict "the whole part of a square root, one too low"
  (: root (-> (n : Natural) (r : Natural where (<= (* r r) n) (< n (* (+ r 1) (+ r 1))))))
  (define (root n)
    (let loop ((r 0))
      (: r (r : Natural where (<= (* r r) n)))
      (if (<= n (* (+ r 1) (+ r 1))) r (loop (+ r 1)))))
  (root 4))
(good "the same in few steps"
  (: root (-> (n : Natural) (r : Natural where (<= (* r r) n) (< n (* (+ r 1) (+ r 1))))))
  (define (root n)
    (if (= n 0) 0
        (let ((r (+ 1 (* 2 (root (quotient n 4)))))) (if (<= (* r r) n) r (- r 1)))))
  (root 1000000)
  1000)
(good "a square of a difference"
  (: f (-> (a : Integer) (b : Integer) (r : Natural where (= r (- (+ (* a a) (* b b)) (* 2 a b))))))
  (define (f a b) (let ((d (- a b))) (* d d)))
  (f 2 5)
  9)
(strict "a square of a difference that nobody has written"
  (: f (-> (a : Integer) (b : Integer) (r : Natural where (= r (- (+ (* a a) (* b b)) (* 2 a b))))))
  (define (f a b) (- (+ (* a a) (* b b)) (* 2 a b)))
  (f 2 5))

;;; 1 + 2 + ... + n.
(good "the slow way"
  (: sum-to (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
  (define (sum-to n) (if (= n 0) 0 (+ n (sum-to (- n 1)))))
  (sum-to 100)
  5050)
(strict "the fast way"
  (: sum-to (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
  (define (sum-to n) (quotient (* n (+ n 1)) 2))
  (sum-to 100))
(good "the fast way, tested"
  (: sum-to (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
  (define (sum-to n)
    (let ((q (quotient (* n (+ n 1)) 2))) (assert (= (* 2 q) (* n (+ n 1)))) q))
  (sum-to 100)
  5050)
(good "the fast way, with a proof that is a program"
  (: never-odd
     (-> (n : Natural) (q : Natural) (p : Any where (not (= (* n (+ n 1)) (+ (* 2 q) 1))))))
  (define (never-odd n q) (let ((h (quotient n 2))) (if (= n (* 2 h)) 'even 'odd)))
  (: sum-to (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
  (define (sum-to n) (let ((q (quotient (* n (+ n 1)) 2))) (never-odd n q) q))
  (sum-to 100)
  5050)
(strict "a proof of something false"
  (: never-odd
     (-> (n : Natural) (q : Natural) (p : Any where (not (= (* n (+ n 2)) (+ (* 2 q) 1))))))
  (define (never-odd n q) (let ((h (quotient n 2))) (if (= n (* 2 h)) 'even 'odd)))
  (never-odd 1 1))
(good "the slow way as a proof for the fast one"
  (: slow (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
  (define (slow n) (if (= n 0) 0 (+ n (slow (- n 1)))))
  (: fast (-> (n : Natural) (r : Natural where (= (* 2 r) (* n (+ n 1))))))
  (define (fast n) (let ((r (slow n))) (quotient (* n (+ n 1)) 2)))
  (fast 100)
  5050)
;;; What it says.
(says "too many factors"
  ("f: in (: f (-> (a : Integer) (b : Integer) (r : Integer where (= r ...))))"
   "   this product is too large for a type: (* a b a b b)")
  (: f (-> (a : Integer) (b : Integer) (r : Integer where (= r (* a b a b b)))))
  (define (f a b) (* a b a b b)))
(good "a product that is too large has no name in a program"
  (: f (-> Integer Integer))
  (define (f a) (* a a a a a))
  (f 2)
  32)
;;; There are more facts about n here than can be multiplied with each other.
(good "a diagonal, and one more variable"
  (: trace (-> (n : Natural) (v : (Vectorof Integer) where (= (vector-length v) (* n n))) Integer))
  (define (trace n v)
    (let loop ((i 0) (j n) (sum 0))
      (if (< i n) (loop (+ i 1) (- j 1) (+ sum (vector-ref v (+ (* i n) i)))) sum)))
  (trace 2 (vector 1 2 3 4))
  5)
(bad "a diagonal, one too far"
  (: trace (-> (n : Natural) (v : (Vectorof Integer) where (= (vector-length v) (* n n))) Integer))
  (define (trace n v)
    (let loop ((i 0) (j n) (sum 0))
      (if (<= i n) (loop (+ i 1) (- j 1) (+ sum (vector-ref v (+ (* i n) i)))) sum)))
  (trace 2 (vector 1 2 3 4)))
(good "the product of two matrices"
  (: product (-> (n : Natural) (a : (Vectorof Integer) where (= (vector-length a) (* n n)))
                 (b : (Vectorof Integer) where (= (vector-length b) (* n n))) (Vectorof Integer)))
  (define (product n a b)
    (let ((c (make-vector (* n n) 0)))
      (do ((i 0 (+ i 1))) ((= i n) c)
        (do ((j 0 (+ j 1))) ((= j n))
          (do ((k 0 (+ k 1))
               (sum 0 (+ sum (* (vector-ref a (+ (* i n) k)) (vector-ref b (+ (* k n) j))))))
              ((= k n) (vector-set! c (+ (* i n) j) sum)))))))
  (product 2 (vector 1 2 3 4) (vector 0 1 1 0))
  #(2 1 4 3))
(bad "the product of two matrices, one too far"
  (: product (-> (n : Natural) (a : (Vectorof Integer) where (= (vector-length a) (* n n)))
                 (b : (Vectorof Integer) where (= (vector-length b) (* n n))) (Vectorof Integer)))
  (define (product n a b)
    (let ((c (make-vector (* n n) 0)))
      (do ((i 0 (+ i 1))) ((= i n) c)
        (do ((j 0 (+ j 1))) ((= j n))
          (do ((k 0 (+ k 1))
               (sum 0 (+ sum (* (vector-ref a (+ (* i n) k)) (vector-ref b (+ (* k n) j 1))))))
              ((= k n) (vector-set! c (+ (* i n) j) sum)))))))
  (product 2 (vector 1 2 3 4) (vector 0 1 1 0)))

(test-end)
