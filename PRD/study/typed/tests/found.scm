;;; What the last round of attacks found: each `bad` program here was once accepted.  Next to many
;;; of them stands the right program that looks most like it, which has to stay accepted.
(import (scheme base) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")

;;; A test is one value, and nobody knows what an unspecified value is.
(bad two-values-as-a-test (if (values #f 1) (car 1) (car '())))
(bad two-values-in-and (and (values 1 2) (car '())))
(bad perhaps-two-values
  (: g (-> Boolean Integer))
  (define (g c) (call-with-values (lambda () (if c 1 (values 1 2))) (lambda (x) (string-length x))))
  (g #f))
(refused the-value-of-set! (define (f x) (if (set! x #f) 1 (car '()))) (f 1))
(refused the-value-of-for-each (if (string-for-each (lambda (c) #f) "a") 1 (car '())))
(refused the-value-of-a-case-without-else (if (case 1 ((2) 3)) 1 (car '())))
(good two-values-are-received
  (call-with-values (lambda () (values 1 2)) (lambda (a b) (if (< a b) (+ a b) 0)))
  3)
(bad a-yes-that-is-not-true
  (: h (-> Any (U Integer #f) : Integer))
  (define (h x) (if (exact-integer? x) x #f))
  (string-length (if (eq? (h 5) #t) "a" 5)))
(good a-yes-that-is-a-number
  (: h (-> Any (U Integer #f) : Integer))
  (define (h x) (if (exact-integer? x) x #f))
  (: f (-> Any Integer))
  (define (f x) (if (h x) (+ x 1) 0))
  (list (f 5) (f "5"))
  (6 0))

;;; A promise of a promise: make-promise gives it back as it is.
(bad a-promise-stays-one-promise
  (: f (-> (Promiseof Integer)))
  (define (f) (force (make-promise (delay 5))))
  (+ 1 (force (car (list (f) (car '()))))))
(good a-promise-is-given-back (+ 1 (force (make-promise (delay 5)))) 6)
(good a-promise-can-be-a-pair
  (: f (-> Any Integer))
  (define (f x) (if (promise? x) 1 (if (pair? x) 2 3)))
  (list (f (delay 1)) (f '(1)) (f 1))
  (1 2 3))

;;; A type line about something else.
(bad a-line-for-an-outer-variable
  (define x "abc")
  (let ((y 1)) (: x Integer) (+ 1 x)))
(refused a-line-after-the-start
  (define (f x) (begin (: x String)) (+ 1 x)) (f 5))
(refused a-line-as-a-value
  (: f (-> Integer Integer)) (define (f n) (if (< n 0) (: m Integer) n)) (+ 1 (f -1)))
(refused a-line-in-the-result-of-do
  (do ((i 0 (+ i 1)) (l '() (cons i l))) ((= i 3) l) (: l (Listof String))))
(refused a-line-that-mentions-its-neighbour
  (define a 100)
  (let ((a 1) (b 50)) (: b (n : Integer where (< n a))) (vector-ref (make-vector a 0) b)))
(refused a-line-that-means-an-outer-name
  (define n 3)
  (define (f n v)
    (: v (v : (Vectorof Integer) where (= (vector-length v) n)))
    (if (= (vector-length v) n) 1 (car '())))
  (f 10 (vector 1 2 3)))
(good the-last-x-has-the-line
  (let* ((x 1) (x (list x))) (: x (Listof Integer)) (length x))
  1)

;;; What a text says is read where the text stands, and not where its result is used.
(bad an-argument-read-in-another-scope
  (define x 5)
  (define (f v)
    (: v (Vectorof Integer))
    (let ((w v)) (if (< 0 (vector-length w)) (+ 1 (vector-ref w 0)) 0)))
  (let ((x "five")) (f (vector x))))
(bad a-type-that-changes-its-limit
  (let loop ((i 1) (l '()))
    (define-type Small (z : Integer where (< z i)))
    (: below (-> (List Small)))
    (define (below) (list (- i 1)))
    (if (null? l) (loop 0 (below))
        (let ((c (car l))) (if (<= i 0) (quotient 1 c) 0)))))
(bad a-test-that-changes-its-limit
  (let loop ((i 1) (l '()))
    (: small? (-> Integer Boolean))
    (define (small? z) (< z i))
    (: below (-> (List (z : Integer where (small? z)))))
    (define (below) (list (- i 1)))
    (if (null? l) (loop 0 (below))
        (let ((c (list-ref l 0))) (if (<= i 0) (quotient 1 c) 0)))))
(bad a-question-that-is-still-open
  (: h (-> Any Any))
  (define (h y)
    (define-type V (U Null (x : Integer where (not (null? y)))))
    (define-type W (U (z : V where (not (eq? z 'a))) (z : V where (not (eq? z 'b)))))
    (: w? (-> Any Boolean : W / Nothing))
    (define (w? v) (if (exact-integer? v) (not (null? y)) #f))
    (: l (-> (Listof V)))
    (define (l) (if (null? y) '() (list 5)))
    (: f (-> (-> Any Boolean : W / Nothing) Any))
    (define (f w?)
      (if (w? y)
          (let ()
            (: only-empty (-> (Listof V) (Listof Null)))
            (define (only-empty l) l)
            (map length (only-empty (l))))
          '()))
    (f w?))
  (h 5))
(bad a-parameter-with-the-name-of-another
  (: later (All (C) (-> C (-> (n : Natural) (-> (m : Natural where (< m n)) C)))))
  (define (later c) (lambda (n) (lambda (m) (vector-ref (make-vector n 0) m) c)))
  (((((later (later 1)) 10) 5) 3) 7))
(bad a-type-variable-with-the-name-of-another
  (: f (All (C) (-> C (All (A) (-> A C))))) (define (f c) (lambda a c))
  (define g (f 1))
  (define (consume g) (g 1))
  (: mk (All (D) (-> D (-> D Integer) (-> D Integer)))) (define (mk d k) k)
  (define h (f (mk g consume)))
  ((h "x") string-length))
(bad a-named-type-as-a-parameter
  (define-type (Taker A) (-> A Integer))
  (: make (-> (n : Integer) (Taker (x : Integer where (< x n)))))
  (define (make n) (lambda (x) (quotient 1 (- x n))))
  (map (lambda (f) (f 1)) (map (lambda (n) (make n)) '(1 2 3))))
(refused a-named-type-that-leaves-its-place
  (define-type (Taker A) (-> A Integer))
  (: mk (-> (n : Natural) (Taker (i : Natural where (< i n)))))
  (define (mk n) (lambda (i) (vector-ref (make-vector n 0) i)))
  (: call (All (A) (-> (-> A) A)))
  (define (call f) (f))
  ((call (lambda () (let ((n (length (features)))) (mk n)))) 10000))
(bad a-list-whose-tail-has-a-name
  (define-type Ints (U Null (Pairof Integer Ints)))
  (: ints (-> Ints)) (define (ints) '(1 2))
  (: g (-> Integer Void))
  (define (g n)
    (for-each string-length
              (let loop ((n n)) (if (= n 0) '() (if (= n 1) (cons "a" (ints)) (loop (- n 1)))))))
  (g 1))
(bad a-list-of-one-of-two-kinds
  (: f (-> (U (a : (Listof Symbol) where (pair? a)) (b : (Listof String) where (pair? b))) Any))
  (define (f l) (if (pair? l) (+ 1 (car l)) 0))
  (f '("s")))
(bad reversed-or-new
  (: last-or (-> (Listof String) Integer Integer))
  (define (last-or l d) (car (if (pair? l) (reverse l) (list d))))
  (+ 1 (last-or '("a") 0)))
(bad a-result-that-mentions-itself
  (: bit (-> Integer (r : Integer where (= r (* r r)))))
  (define (bit x) (if (= x 0) 0 1))
  (let ((p (bit 0)) (q (bit 1))) (if (= p q) 1 (car '()))))
(refused a-procedure-with-other-arguments
  (: f (-> (-> Integer Integer * Nothing) Integer))
  (define (f k) (k 1 2))
  (+ 1 (call-with-current-continuation f)))
(bad a-receiver-that-is-none (call-with-values (lambda () 1) (car '())))

;;; Names that decide how a body is read.
(bad a-word-that-is-defined (define lambda 28) (define f (lambda (x) x)) (f 1))
(bad a-word-in-letrec (letrec ((lambda (list 1)) (f (lambda (x) x))) (f 1)))
(refused quote-as-a-name (let ((quote -)) (vector-ref (vector 1) '5)))
(refused unquote-as-a-name (define (f unquote) `(1 ,(car '()))) (f 5))
(bad a-name-in-a-template-that-is-hidden-later
  (define-syntax n (syntax-rules () ((_ x) 1)))
  (define (f)
    (define-syntax m (syntax-rules () ((_ x) (n x))))
    (define (n x) "a")
    (m 5))
  (+ 1 (f)))
(good a-name-in-a-template-that-is-not-hidden
  (define-syntax n (syntax-rules () ((_ x) 1)))
  (define (f)
    (define-syntax m (syntax-rules () ((_ x) (n x))))
    (define (k x) "a")
    (m 5))
  (+ 1 (f))
  2)
(bad a-literal-that-is-hidden-later
  (define stop '())
  (define-syntax m (syntax-rules (stop) ((_ stop) 1) ((_ x) (car x))))
  (define (f) (define stop '()) (m stop))
  (f))
(good a-literal-of-this-body
  (define (g)
    (define-syntax m (syntax-rules (stop) ((_ stop) 1) ((_ x) (car x))))
    (define stop '())
    (m stop))
  (+ 1 (g))
  2)
(good a-literal-and-a-parameter
  (define-syntax m (syntax-rules (stop) ((_ stop) 1) ((_ x) (car x))))
  (define (f stop) (m stop))
  (f '(2))
  2)
(refused a-macro-and-a-record-type-of-one-name
  (define-syntax m (syntax-rules () ((_) 1)))
  (define (f) (define-record-type m (mk) m?) (m))
  (f))
(refused a-macro-that-defines-itself
  (define-syntax k (syntax-rules () ((_) "s")))
  (define-syntax defm (syntax-rules () ((_) (define-syntax k (syntax-rules () ((_) 5))))))
  (defm)
  (string-length (k)))
(good a-macro-that-defines-one-of-this-name
  (define-syntax defm
    (syntax-rules () ((_ k v) (define-syntax k (syntax-rules () ((_) v))))))
  (defm five 5)
  (+ (five) 1)
  6)

;;; Is a test steady?
(bad a-loop-name-that-is-something-else
  (: x Integer)
  (define x 1)
  (define (p? f) (let go ((i 0)) (let ((go f)) (go i))))
  (define (q i) (= x 1))
  (define (h f) (if (p? f) (begin (set! x 2) (if (p? f) 0 (car 1))) 0))
  (h q))
(bad a-variable-that-let*-hides-too-late
  (: x Integer)
  (define x 1)
  (: p? (-> Integer Boolean))
  (define (p? n) (let* ((x x)) (= x n)))
  (define (f n) (if (p? n) (begin (set! x 2) (if (p? n) 0 (car '()))) 0))
  (f 1))
(good steady-with-let*
  (: p? (-> Integer Boolean))
  (define (p? n) (let* ((x n) (y (+ x 1))) (< y 10)))
  (: f (-> (n : Integer where (p? n)) Integer))
  (define (f n) (if (p? n) 1 (car '())))
  (f 5)
  1)
(refused constants-that-look-alike
  (: p (-> Any Boolean))
  (define (p x) (eq? x '(1 2)))
  (define l '(1 2))
  (if (p l) 0 (if (p l) (car '()) (if (p '(1 2)) (car '()) (car 1)))))
(good constants-of-which-there-is-one
  (: p? (-> Any Any))
  (define (p? x) (or (eq? x 'a) (memv x '(1 2 3)) (memq x '(b c)) (assq x '((d . 1)))))
  (: f (-> (n : Any where (p? n)) Integer))
  (define (f n) (if (p? n) 1 (car '())))
  (list (f 'a) (f 2) (f 'c))
  (1 1 1))
(good asked-twice-without-a-boolean
  (: find-it (-> Symbol (Listof (Pairof Symbol Integer)) (U Integer #f)))
  (define (find-it x l)
    (if (null? l) #f (if (symbol=? x (car (car l))) (cdr (car l)) (find-it x (cdr l)))))
  (: get (-> Symbol (Listof (Pairof Symbol Integer)) Integer))
  (define (get x l) (if (find-it x l) (let ((n (find-it x l))) (if n (+ n 1) (car '()))) 0))
  (list (get 'b '((a . 1) (b . 2))) (get 'c '((a . 1))))
  (3 0))
(bad asked-twice-and-not-steady
  (: n Integer)
  (define n 0)
  (: next (-> (U Integer #f)))
  (define (next) (set! n (+ n 1)) (if (= n 1) n #f))
  (: f (-> Integer))
  (define (f) (if (next) (let ((p (next))) (if p p (car '()))) 0))
  (f))

;;; Two numbers of one value can be two things for eq?.
(refused eq-of-numbers
  (: f (-> Integer Integer Integer))
  (define (f a b) (if (eq? a b) (if (eq? (- (+ a 1) 1) b) 1 (car '())) 0))
  (let ((n (expt 10 30))) (f n n)))
(refused memq-of-numbers
  (: g (-> Any (Listof Any) Integer))
  (define (g x l) (if (memq x l) (if (integer? x) (if (memq (- (+ x 1) 1) l) 1 (car '())) 2) 3))
  (let ((n (expt 10 30))) (g n (list n))))
(refused eq-of-something-that-turns-out-to-be-a-number
  (: f (-> (x : Any) (y : Any where (eq? x y)) Boolean))
  (define (f x y) (if (eq? x y) (pair? y) (car '())))
  (: g (-> Any Any Boolean))
  (define (g x y) (assert (eq? x y)) (if (integer? x) (f (- (+ x 1) 1) y) #f))
  (let ((n (expt 10 30))) (g n n)))
(good eq-of-symbols-is-the-same-each-time
  (: f (-> Symbol Symbol Integer))
  (define (f a b) (if (eq? a b) (if (eq? a b) 1 (car '())) 0))
  (list (f 'a 'a) (f 'a 'b))
  (1 0))
;; what is the same thing is of the same type
(good both-are-of-both-types
  (: f (-> Any (Vectorof Integer) (Vectorof Integer)))
  (define (f x y) (if (eq? x y) x y))
  (f 1 (vector 1))
  #(1))
(bad equal-is-less
  (: f (-> (Vectorof Any) (Vectorof Integer) (Vectorof Integer)))
  (define (f x y) (if (equal? x y) x y))
  (define v (vector 1))
  (define w (vector 1))
  (: spoil! (-> (Vectorof Any) Void))
  (define (spoil! v) (if (< 0 (vector-length v)) (vector-set! v 0 "a")))
  (define r (f v w))
  (spoil! v)
  (if (< 0 (vector-length r)) (+ 1 (vector-ref r 0)) 0))

;;; Records.
(bad a-field-that-depends-on-another
  (: make-p (-> (n : Integer) (l : (List (i : Integer where (= i n)))) p))
  (define-record-type p (make-p n l) p? (n p-n) (l p-l))
  (let ((a (car (p-l (make-p 1 '(1))))) (b (car (p-l (make-p 2 '(2))))))
    (vector-ref (vector 0) (- b a))))
(good a-field-of-one-record
  (: make-p (-> (n : Integer) (l : (Listof (i : Integer where (< i n)))) p))
  (define-record-type p (make-p n l) p? (n p-n) (l p-l))
  (: all-below (-> (r : p) (Listof (i : Integer where (< i (p-n r))))))
  (define (all-below r) (p-l r))
  (length (all-below (make-p 5 '(1 2 3))))
  3)
(strict what-is-put-in-later
  (: make-p (-> (n : Integer) (l : (Listof (i : Integer where (< i n)))) p))
  (define-record-type p (make-p n l) p? (n p-n) (l p-l set-p-l!))
  (define q (make-p 5 '(1 2 3)))
  (set-p-l! q (list 7)))
(bad two-records-of-unknown-contents
  (: make-p (All (A) (case-> (-> 'a A (p A)) (-> 'b (-> A Integer) (p A)))))
  (define-record-type p (make-p k v) p? (k p-k) (v p-v))
  (: g (-> (p Any) (p Any) Integer))
  (define (g y z) (if (and (eq? (p-k y) 'a) (eq? (p-k z) 'b)) ((p-v z) (p-v y)) 0))
  (g (make-p 'a 1) (make-p 'b string-length)))
(good two-records-of-the-same-contents
  (: make-p (All (A) (case-> (-> 'a A (p A)) (-> 'b (-> A Integer) (p A)))))
  (define-record-type p (make-p k v) p? (k p-k) (v p-v))
  (: g (All (A) (-> (p A) (p A) Integer)))
  (define (g y z) (if (and (eq? (p-k y) 'a) (eq? (p-k z) 'b)) ((p-v z) (p-v y)) 0))
  (g (make-p 'a "abc") (make-p 'b string-length))
  3)
(good a-flag-says-what-is-in-it
  (: make-p (All (A) (case-> (-> 'none #f (p A)) (-> 'some (Listof A) (p A)))))
  (define-record-type p (make-p k v) p? (k p-k) (v p-v))
  (: size (-> Any Integer))
  (define (size x) (if (p? x) (if (eq? (p-k x) 'some) (length (p-v x)) 0) -1))
  (list (size (make-p 'some '(1 2))) (size (make-p 'none #f)) (size 5))
  (2 0 -1))
(refused a-maker-without-parentheses (define-record-type p make-p p? (x p-x)) (make-p))

;;; Names that a typed form keeps for itself.
(good two-helpers-of-one-name
  (typed (export f)
    (: f (-> Integer Integer)) (define (helper n) (+ n 1)) (define (f n) (helper n)))
  (typed (export g)
    (: g (-> Integer Integer)) (define (helper n) (- n 1)) (define (g n) (helper n)))
  (f (g 1))
  1)
(bad a-helper-is-not-seen-outside
  (typed (export f)
    (: f (-> Integer Integer)) (define (helper n) (+ n 1)) (define (f n) (helper n)))
  (helper 1))
(bad a-macro-is-not-seen-outside
  (typed (export f)
    (define-syntax two (syntax-rules () ((_) 2))) (: f (-> Integer)) (define (f) (two)))
  (two))
(good a-type-is-seen-outside
  (typed (export f make-p)
    (: make-p (-> Integer p))
    (define-record-type p (make-p x) p? (x p-x))
    (: f (-> p Integer)) (define (f a) (p-x a)))
  (: g (-> p Integer))
  (define (g a) (f a))
  (g (make-p 1))
  1)

;;; Macros of a body: they know each other, and those that come later.
(good a-macro-that-uses-a-later-one
  (define-syntax n (syntax-rules () ((_ x) (+ 1 x))))
  (define (f)
    (define-syntax m (syntax-rules () ((_ x) (n x))))
    (define-syntax n (syntax-rules () ((_ x) (car x))))
    (m '(5)))
  (f)
  5)
(bad a-macro-that-uses-a-later-one-wrongly
  (define-syntax n (syntax-rules () ((_ x) (+ 1 x))))
  (define (f)
    (define-syntax m (syntax-rules () ((_ x) (n x))))
    (define-syntax n (syntax-rules () ((_ x) (car x))))
    (m 5))
  (f))
(good a-macro-of-a-body-that-calls-itself
  (define (f)
    (define-syntax ones
      (syntax-rules () ((_) (begin)) ((_ x more ...) (begin (define x 1) (ones more ...)))))
    (ones a b)
    (+ a b))
  (f)
  2)

;;; What the systems do with a macro that is written badly, or used so, differs.
(good two-lists-of-one-length
  (define-syntax pairs (syntax-rules () ((_ (x ...) (y ...)) '((x y) ...))))
  (pairs (1 2) (a b))
  ((1 a) (2 b)))
(refused two-lists-of-different-lengths
  (define-syntax pairs (syntax-rules () ((_ (x ...) (y ...)) '((x y) ...))))
  (pairs (1 2) (a b c)))
(refused a-template-without-the-dots-of-its-pattern
  (define-syntax first (syntax-rules () ((_ x ...) x)))
  1)
(refused dots-that-repeat-nothing (define-syntax m (syntax-rules () ((_ x) '(1 ...)))) 1)
(refused dots-twice-in-one-list (define-syntax m (syntax-rules () ((_ x ... y ...) 1))) 1)
(refused dots-at-the-start (define-syntax m (syntax-rules () ((_ (... x)) 1))) 1)
(refused no-clause-applies (cond-expand (no-system-has-this 1)))

;;; A continuation as an argument, and constants that hold themselves.
(good a-continuation-for-a-procedure
  (: give (-> (-> Natural Nothing) Natural)) (define (give k) (k 1))
  (: x Natural) (define x (call/cc (lambda (k) (give k))))
  x
  1)
(strict a-continuation-that-takes-less
  (: give (-> (-> Integer Nothing) Natural)) (define (give k) (k 1))
  (: x Natural) (define x (call/cc (lambda (k) (give k))))
  x)
(strict a-constant-with-a-ring-in-it (car '#0=(1 . #0#)))
(says "about the first argument, and there is none" (: yes? (-> Boolean : #t)) (define (yes?) #t) 1)
;;; A name that begins in a form hides what has the same name outside, also for the look ahead.
(good a-macro-that-binds-its-own-name
  (define-syntax twice (syntax-rules () ((_ e) (let ((twice (+ e e))) twice))))
  (: n Integer)
  (define n 1)
  (: next! (-> Integer))
  (define (next!) (set! n (+ n (twice 1))) n)
  (next!)
  3)
(good a-pattern-variable-that-is-assigned
  (define counter 5)
  (define-syntax put! (syntax-rules () ((_ counter e) (set! counter e))))
  (let ((x 1)) (put! x 2) (+ x counter))
  7)
(good a-local-variable-with-the-name-of-a-later-one
  (define total (let ((sum 5)) (+ sum 1)))
  (: sum (-> Integer Integer))
  (define (sum n) (+ n total))
  (sum 1)
  7)
(refused a-word-that-becomes-a-procedure (define (g) (when #f 1) 5) (define (when c) c) (g))
(refused a-macro-that-becomes-a-procedure
  (define-syntax add (syntax-rules () ((_ x) (+ x 1))))
  (define (g) (add 1))
  (define (add x) x)
  (g))
(good a-quoted-pattern-variable
  (define-syntax names (syntax-rules () ((_ x ...) (list 'x ...))))
  (names a b)
  (a b))
(good a-vector-of-pattern-variables
  (define-syntax row (syntax-rules () ((_ x ...) '(#(x 0) ...))))
  (row a b)
  (#(a 0) #(b 0)))

;;; The type line of a record's maker says one type for each field, and nothing more.
(refused a-maker-that-takes-more (: make-p (-> Integer Integer * p))
         (define-record-type p (make-p x) p? (x p-x))
         (p-x (make-p 1 2)))
(refused a-maker-that-is-a-test
  (: make-p (-> Any p : String))
  (define-record-type p (make-p x) p? (x p-x))
  (: f (-> Any Integer))
  (define (f x) (if (make-p x) (string-length x) 0))
  (f 5))
(refused a-field-that-stands-twice
  (: make-p (-> Integer p))
  (define-record-type p (make-p x) p? (x p-x) (x p-also-x))
  (make-p 1))
(refused an-exit-with-a-symbol (exit 'done))
(good what-a-file-error-is
  (: words (-> Any String))
  (define (words e)
    (if (file-error? e) (begin (error-object-message e) "a file") "nothing"))
  (words 5)
  "nothing")
(refused what-no-file-error-is
  (: f (-> Any Integer))
  (define (f e) (if (file-error? e) 1 (car e)))
  (f 5))
(refused a-word-as-an-element-of-a-vector `#(unquote (car '(1))))
(good a-word-in-a-list-of-a-vector `#((1 ,(+ 1 1))) #((1 2)))
;;; What a type variable stands for is a guess, and the last one has to be good for all arguments,
;;; and also for a procedure with type variables that goes where one without them is wanted.
(bad a-test-of-a-smaller-type
  (: pick (All (B) (-> (-> Any Any : B) B Integer)))
  (define (pick b? y) (if (b? y) 1 (car '())))
  (: use (-> (-> (-> Any Any : Integer) String Integer) Integer))
  (define (use f) (f exact-integer? "abc"))
  (use pick))
(bad a-variable-found-in-a-smaller-scope
  (define-type Zero (z : Natural where (= z 0)))
  (: f (-> (n : Natural) Integer))
  (define (f n)
    (define-type Below (y : Natural where (< y n)))
    (: second-one (All (A) (-> (-> Below (-> A A)) A A)))
    (define (second-one g x) x)
    (: use (-> (-> (-> Below (-> Below Zero)) Zero Below) Integer))
    (define (use h) (vector-ref (make-vector n 5) (h (lambda (i) (lambda (y) 0)) 0)))
    (use second-one))
  (f 0))
(bad a-test-in-a-record-of-unknown-contents
  (: make-p (All (A) (-> (-> Any Any : A) (p A))))
  (define-record-type p (make-p t) p? (t p-t))
  (: pick (All (A) (-> (p A) A Integer)))
  (define (pick r y) (if ((p-t r) y) 1 (car '())))
  (: f (-> p Integer))
  (define (f r) (pick r "abc"))
  (f (make-p exact-integer?)))
(bad a-text-that-is-read-before-a-type-grows
  (define-type (Taker A) (-> A Integer))
  (: call (All (A) (-> (Taker A) A (-> A) Integer)))
  (define (call f x y) (f (y)))
  (call (lambda (x) (string-length x)) "abc" (lambda () 5)))
(good a-text-that-is-read-again
  (define-type (Taker A) (-> A Integer))
  (: call (All (A) (-> (Taker A) A (-> A) Integer)))
  (define (call f x y) (f (y)))
  (call (lambda (x) (if (string? x) (string-length x) x)) "abc" (lambda () 5))
  5)
(good a-procedure-for-all-types-where-one-is-wanted
  (: second-one (All (A B) (-> A B B)))
  (define (second-one x y) y)
  (: use (-> (-> String Integer Integer) Integer))
  (define (use f) (+ 1 (f "a" 1)))
  (use second-one)
  2)

;;; The type line of a record's maker can say what a field does not hold.
(bad what-a-field-does-not-hold
  (: make-p (All (A) (-> A (x : Any where (not (: x A))) (p A))))
  (define-record-type p (make-p y x) p? (y p-y) (x p-x))
  (: f (-> (p Real) Integer))
  (define (f r) (if (real? (p-x r)) (car '()) 1))
  (f (ann (make-p 1 1.5) (p Integer))))
(good what-a-field-does-not-hold-either
  (: make-p (All (A) (-> A (x : Any where (not (: x A))) (p A))))
  (define-record-type p (make-p y x) p? (y p-y) (x p-x))
  (: f (-> (p Real) Integer))
  (define (f r) (if (real? (p-x r)) (car '()) 1))
  (f (ann (make-p 1 "a") (p Real)))
  1)
(good what-a-field-holds
  (: make-p (All (A) (-> (y : A) (n : Natural where (< 0 n)) (p A))))
  (define-record-type p (make-p y n) p? (y p-y) (n p-n))
  (: f (-> (p Real) Real))
  (define (f r) (vector-ref (make-vector (p-n r) (p-y r)) 0))
  (: r (p Integer))
  (define r (make-p 1 2))
  (f r)
  1)

;;; A new vector can be made for what is wanted.  Then it is no longer what it was read as.
(bad a-new-vector-that-comes-back
  (: same (-> (v : (Vectorof Any)) (r : Vector where (eq? r v))))
  (define (same v)
    (if (< 0 (vector-length v)) (vector-set! v 0 "a"))
    (if (eq? v v) v (error "no")))
  (let ((r (same (vector 1))))
    (if (< 0 (vector-length r)) (+ 1 (vector-ref r 0)) 0)))
(good the-size-of-a-new-vector
  (: copy
     (-> (v : (Vectorof Any)) (r : (Vectorof Any) where (= (vector-length r) (vector-length v)))))
  (define (copy v) (make-vector (vector-length v) 0))
  (vector-ref (copy (vector 1 2)) 1)
  0)

;;; A variable, an argument and an element are one value.  Gauche keeps all of them in a variable.
(refused two-values-in-a-variable
  (let ((x (values 1 2))) (call-with-values (lambda () x) (lambda (a b) (+ a b)))))
(refused two-values-as-an-argument
  (define (f x) (call-with-values (lambda () x) (lambda (a b) (+ a b))))
  (f (values 1 2)))
(refused no-value-in-a-variable (define (f) (values)) (let ((x (f))) 1))
(refused two-values-in-a-list `(1 ,(values 1 2)))
(good one-value-is-a-value (let ((x (values 1))) (+ x 1)) 2)

;;; From here on, what random programs found when nobody expected anything more.

;;; A mistake in an inner definition, and then the name is used.  This ended the look at the whole
;;; with "there has been a complaint about this name", and with that the complaint itself was lost.
;;; A repair had opened this hole.  See also planted.scm.
(bad a-mistake-in-an-inner-value (define (f) (define w (car 5)) w) (f))
(bad a-mistake-with-a-type-line
  (: f (-> Any)) (define (f) (define v (vector 1)) (define w ((car '(5)))) (vector-ref w 0)) (f))
(bad a-mistake-in-a-procedure-inside
  (define (f) (define (g) (car 5)) (define w (g)) (list w w)) (f))
(bad a-mistake-among-several-values
  (define (f) (define-values (a b) (values 1 (car 5))) (+ a b)) (f))
(bad a-mistake-in-let (let ((w (car 5))) (list w)))
(bad a-mistake-in-let* (let* ((w (car 5)) (v (list w))) v))
(bad a-mistake-in-letrec (letrec ((y 5) (l (list ((car '(5)))))) (+ 1 ((car l)))))
(bad a-mistake-beside-it-in-letrec (letrec ((y 5) (l (car 5))) y))
(bad a-mistake-in-letrec* (letrec* ((y 5) (l (car y))) (list y l)))
(bad a-mistake-in-a-loop (let loop ((i 0)) (define w (car i)) (if (< i w) (loop (+ i 1)) w)))
(bad a-mistake-in-do (do ((i 0 (+ i w)) (w (car 5) w)) ((= i 3) w)))
(good no-mistake-in-an-inner-value (define (f) (define w (car '(5))) w) (f) 5)
(good no-mistake-in-letrec (letrec ((y 5) (l (list (lambda () y)))) (+ 1 ((car l)))) 6)
(good no-mistake-in-letrec* (letrec* ((y '(5)) (l (car y))) (list y l)) ((5) 5))
(good no-mistake-in-a-loop
  (let loop ((i 0)) (define w (car (list 3))) (if (< i w) (loop (+ i 1)) w)) 3)
;; the complaint is about the mistake, and there is only this one
(only "5 is Integer and has to be" (define (f) (define w (car 5)) (define v (list w)) v) (f))
(only "this is called, and it is Integer" (letrec ((y 5) (l (5))) (list y l)))

;;; A standard procedure where a procedure is wanted.  What it gives was not compared with that.
(bad a-standard-procedure-as-another-one
  (: f (-> (-> Integer String) Integer)) (define (f g) (string-length (g 1))) (f -))
(bad the-same-with-ann (string-length ((ann car (-> (List Integer) String)) '(1))))
(bad the-same-with-map
  (: f (-> (Listof Integer) (Listof String))) (define (f l) (map - l)) (map string-length (f '(1))))
(bad the-same-with-two-lists
  (: f (-> (Listof Integer) (Listof Symbol) (Listof (List Symbol Symbol))))
  (define (f a b) (map list a b))
  (map (lambda (l) (symbol->string (car l))) (f '(1) '(b))))
(good a-standard-procedure-under-its-type
  (: f (-> (Listof Integer) Natural)) (define f length)
  (: g (-> (Listof Integer) (Listof Symbol) (Listof (List Integer Symbol))))
  (define (g a b) (map list a b))
  (list (f '(1)) (g '(1) '(b)) ((ann car (-> (List Integer) Integer)) '(1)))
  (1 ((1 b)) 1))

;;; One after the other: nobody knows at first what the second one takes, only that it is a pair.
(bad first-one-then-the-other
  (: do-both (All (A B C) (-> (-> B C) (-> A B) A C)))
  (define (do-both g f x) (g (f x)))
  (+ 1 (do-both (ann car (-> (List Integer) Integer)) cdr '(1 "a"))))
(bad first-one-then-one-that-takes-something-else
  (: do-both (All (A B C) (-> (-> B C) (-> A B) A C)))
  (define (do-both g f x) (g (f x)))
  (do-both vector-length cdr '(1 2)))
(good first-one-then-the-right-one
  (: do-both (All (A B C) (-> (-> B C) (-> A B) A C)))
  (define (do-both g f x) (g (f x)))
  (list (do-both car cdr '(1 2)) (do-both car list 5) (do-both length list 5)
        (do-both (ann car (-> (List Integer) Integer)) cdr '(1 2))
        (do-both (ann (lambda (l) (car l)) (-> (List Integer) Integer))
                 (ann cdr (-> (List Integer Integer) (List Integer))) '(1 2)))
  (2 5 1 2 2))
;; whatever a procedure can do, others see what its type line says
(strict a-line-says-less-than-there-is
  (define (question f) (lambda args (apply f args)))
  (: g (-> Integer Integer)) (define g (question (lambda (x) 5)))
  (: h (-> Any Integer)) (define (h x) (g x)) (h 'a))

;;; Another name for a new vector.  When the vector got something else to hold, only the look at
;;; what is inside that name was repeated, and not the one at the vector's own.
(bad a-procedure-that-changes-a-new-vector
  (define (put! v) (vector-set! v 0 "a"))
  (let ((v (vector 1 2 3))) (put! v) (even? (vector-ref v 0))))
(bad another-name-for-a-new-vector
  (let ((v (vector 1 2 3))) (let ((w v)) (vector-set! w 0 "a")) (even? (vector-ref v 0))))
(bad another-name-by-let-values
  (let ((v (vector 1 2 3)))
    (let-values (((w) (values v))) (vector-set! w 0 "a")) (even? (vector-ref v 0))))
(bad another-name-by-apply
  (define (halve! n v) (vector-set! v 0 1/2))
  (let ((v (vector 1 2 3))) (apply halve! 1 (list v)) (even? (vector-ref v 0))))
(bad another-name-in-a-body
  (define (put! v x) (let ((u v)) (vector-set! u 0 x)))
  (define (f) (define v (vector 1 2 3)) (define w v) (put! w "a") (even? (vector-ref v 0)))
  (f))
(bad another-name-after-a-use
  (let ((v (vector 1 2 3)))
    (define (g) (even? (vector-ref v 0))) (let ((w v)) (vector-set! w 0 "a")) (g)))
(good another-name-and-nothing-wrong
  (define (put! v x) (let ((u v)) (vector-set! u 0 x)))
  (define (swap! v i j)
    (let ((x (vector-ref v i))) (vector-set! v i (vector-ref v j)) (vector-set! v j x)))
  (let ((v (vector 1 2 3)) (w (make-vector 2 #f)))
    (put! v "a") (put! w 'b) (swap! w 0 1)
    (list (vector-ref v 0) (let ((x (vector-ref w 1))) (if x (symbol->string x) "none"))))
  ("a" "b"))
;;; After a condition, / #f says that a no means nothing.  It was read as the type of #f.
(good a-no-that-means-nothing
  (: small? (-> (x : Any) Boolean : (: x Integer) / #f))
  (define (small? x) (and (exact-integer? x) (< x 10)))
  (: f (-> Any Integer)) (define (f x) (if (small? x) (+ x 1) 0))
  (list (f 5) (f 50) (f "5") (f #f)) (6 0 0 0))
(bad it-means-nothing
  (: small? (-> (x : Any) Boolean : (: x Integer) / #f))
  (define (small? x) (and (exact-integer? x) (< x 10)))
  (: f (-> (U Integer String) Integer)) (define (f x) (if (small? x) (+ x 1) (string-length x)))
  (f 50))
;;; There always is an answer.  Each of these ran until the memory was full, or for minutes: with a
;;; list of which nothing is known, in a type that is itself by way of another one, in procedures
;;; that are read inside each other, in questions that did not count as work, in writing out an
;;; expression that doubled each time, with types that did, and with numbers that got long.
(refused a-list-of-which-nothing-is-known (: f (-> Any Any)) (define (f l) (apply + l)))
(refused a-type-that-is-itself-by-way-of-another
  (define-type (Or-null A) (U A Null)) (define-type T (U Integer (Or-null T)))
  (: f (-> T Integer)) (define (f x) (if (exact-integer? x) x 0)))
(refused the-same-and-the-other-one-comes-later
  (define-type T (U Integer (Or-null T))) (define-type (Or-null A) (U A Null))
  (: f (-> T Integer)) (define (f x) (if (exact-integer? x) x 0)))
(good a-type-that-is-in-itself-by-way-of-another
  (define-type (Or-null A) (U A Null)) (define-type T (U Integer (Pairof Integer (Or-null T))))
  (: f (-> T Integer))
  (define (f x) (cond ((exact-integer? x) x) ((null? (cdr x)) (car x)) (else (f (cdr x)))))
  (list (f 5) (f '(1)) (f '(1 2 . 3))) (5 1 3))
(refused procedures-without-end
  (define-syntax m (syntax-rules () ((_) ((lambda () (m)))))) (m))
(refused an-assigned-procedure-gives-itself-to-map
  (define (f t) (define (walk t) (set! walk walk) (if (list? t) (map walk t) 1)) (walk t))
  (f '(1 (2 (3)))))
(refused a-type-that-becomes-longer-and-shorter
  (define-type (Vec A (n : Integer))
    (U (l : (Pairof A (Vec A (- n 1))) where (< 0 n))
       (l : (Pairof A (Vec A (+ n 1))) where (< 0 n))))
  (: longer (All (A) (-> (n : Natural) (Vec A n) (Vec A (+ n 1))))) (define (longer n v) v))
(refused an-argument-that-doubles
  (define-syntax twice (syntax-rules () ((_ e) (1 ((twice (+ e e)) twice))))) (twice 1))
(refused a-form-that-doubles
  (define-syntax twice (syntax-rules () ((_ x) (twice (x x))))) (twice car))
(refused a-type-that-doubles (define (two x) (cons x x))
  (two (two (two (two (two (two (two (two (two (two (two (two (two (two (two 1))))))))))))))))
(refused a-number-that-is-squared-again-and-again
  (define (sq x) (* x x)) (define (a x) (sq (sq (sq (sq (sq x))))))
  (: f (-> Integer)) (define (f) (a (a (a (a (a (a (a 10)))))))) (f))
(good a-number-with-400-digits
  (: f (-> Integer)) (define (f) (* (expt 10 200) (expt 10 200))) (= (f) (* 100 (expt 10 398))) #t)
;;; And here the checker stumbled: after these definitions it had nothing that it knew.
(refused a-constant-that-cannot-be (: x Nothing) (define x (car 5)) (+ x 1))
(refused two-values-of-which-one-cannot-be
  (: f (-> (Values Nothing Integer))) (define (f) (f)) (define-values (a b) (f)) (+ a b))
(finish)
