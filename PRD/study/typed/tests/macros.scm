(import (scheme base) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")
;; macros of the program, which the checker has to expand
(good swap (define-syntax swap! (syntax-rules () ((_ a b) (let ((tmp a)) (set! a b) (set! b tmp)))))
  (: f (-> Integer Integer (Listof Integer)))
  (define (f tmp other) (swap! tmp other) (list tmp other)) (f 1 2) (2 1))
(bad swap-of-two-kinds
  (define-syntax swap! (syntax-rules () ((_ a b) (let ((tmp a)) (set! a b) (set! b tmp)))))
  (: f (-> Integer String Integer)) (define (f n s) (swap! n s) (+ n 1)) (f 1 "a"))
(bad test-and-hidden-assignment (define-syntax clear! (syntax-rules () ((_ x) (set! x #f))))
  (: f (-> (U Integer #f) Integer))
  (define (f x) (define (g) (clear! x)) (if x (begin (g) (+ x 1)) 0)) (f 1))
(good while (define-syntax while
              (syntax-rules () ((_ test body ...) (let loop () (if test (begin body ... (loop)))))))
  (: count (-> Natural Integer)) (define (count n) (define i 0) (while (< i n) (set! i (+ i 1))) i)
  (count 5) 5)
(good my-or-is-hygienic (define-syntax my-or (syntax-rules () ((_ a b) (let ((t a)) (if t t b)))))
  (: f (-> Integer Integer)) (define (f t) (my-or #f t)) (f 5) 5)
(good repeated-parts
  (define-syntax my-let*
    (syntax-rules ()
      ((_ () body ...) (let () body ...))
      ((_ ((x e) more ...) body ...) (let ((x e)) (my-let* (more ...) body ...)))))
  (: f (-> Integer Integer)) (define (f n) (my-let* ((a (+ n 1)) (b (* a 2))) (+ a b))) (f 1) 6)
(bad repeated-parts-wrong
  (define-syntax my-let*
    (syntax-rules ()
      ((_ () body ...) (let () body ...))
      ((_ ((x e) more ...) body ...) (let ((x e)) (my-let* (more ...) body ...)))))
  (: f (-> Integer Integer)) (define (f n) (my-let* ((a (+ n 1)) (b (number->string a))) (+ a b)))
  (f 1))
(good literals
  (define-syntax for (syntax-rules (in) ((_ x in l body ...) (for-each (lambda (x) body ...) l))))
  (: f (-> (Listof Integer) Integer)) (define (f l) (define s 0) (for x in l (set! s (+ s x))) s)
  (f '(1 2 3)) 6)
(bad hidden-call-before-definition (define-syntax now (syntax-rules () ((_) (f))))
  (: f (-> Integer)) (define (f) (+ later 1)) (: x Integer) (define x (now)) (: later Integer)
  (define later (length (list 1))) x)
(good nested-dots
  (define-syntax flat (syntax-rules () ((_ (a b ...) ...) (list a ... (list b ...) ...))))
  (: f (-> (Listof Any))) (define (f) (flat (1 2 3) (4 5))) (f) (1 4 (2 3) (5)))
(good macro-that-defines
  (define-syntax define-getter (syntax-rules () ((_ name value) (define (name) value))))
  (define-getter five 5) (: f (-> Integer)) (define (f) (+ (five) 1)) (f) 6)
(good vector-pattern
  (define-syntax third-of (syntax-rules () ((_ #(a b c)) c)))
  (: f (-> Integer))
  (define (f) (third-of #(1 2 3)))
  (f)
  3)
(good shadowed-if
  (: f (-> Integer (Listof Integer)))
  (define (f n) (let ((if list)) (if n n n)))
  (f 1)
  (1 1 1))
;; a macro can write type lines too
(good macro-that-writes-a-type-line
  (define-syntax define-lookup
    (syntax-rules ()
      ((_ name)
       (begin (: name (-> (v : (Vectorof Integer))
                          (i : Natural where (< i (vector-length v)) (or (= i 0) (> i 0))) Integer))
              (define (name v i) (vector-ref v i))))))
  (define-lookup look)
  (look (vector 1 2) 1)
  2)
(bad macro-that-writes-a-type-line-and-a-wrong-call
  (define-syntax define-lookup
    (syntax-rules ()
      ((_ name)
       (begin (: name (-> (v : (Vectorof Integer)) (i : Natural where (< i (vector-length v)))
                          Integer))
              (define (name v i) (vector-ref v i))))))
  (define-lookup look)
  (look (vector 1 2) 2))
(good macro-that-writes-a-type
  (define-syntax define-index
    (syntax-rules () ((_ name) (define-type (name (n : Integer)) (i : Natural where (< i n))))))
  (define-index Below)
  (: f (-> (i : (Below 2)) Integer))
  (define (f i) (vector-ref (vector 1 2) i))
  (f 1)
  2)
;; a name in a pattern stands for a literal only where it means the same
(bad a-literal-that-is-a-variable-here
  (define-syntax pick (syntax-rules (else) ((_ (else a)) a) ((_ (b a)) (if b a "no"))))
  (: f (-> Integer))
  (define (f) (let ((else #f)) (pick (else 1))))
  (+ 1 (f)))
(bad a-literal-that-is-a-variable-here-in-a-loop
  (define-syntax pick (syntax-rules (else) ((_ (else a)) a) ((_ (b a)) (if b a "no"))))
  (let loop ((i 0)) (if (< i 3) (loop (+ i 1)) (+ 1 (let ((else #f)) (pick (else 1)))))))
(good both-meanings-of-a-literal
  (define-syntax pick (syntax-rules (else) ((_ (else a)) a) ((_ (b a)) (if b a 0))))
  (let loop ((i 0))
    (if (< i 3) (loop (+ i 1)) (+ (pick (else 1)) (let ((else #f)) (pick (else 1))))))
  1)
(bad a-test-that-sees-another-literal
  (define-syntax pick (syntax-rules (else) ((_ (else a) b) a) ((_ (c a) b) b)))
  (define v (vector 1))
  (: same? (-> Any Boolean Boolean))
  (define (same? x else) (pick (else #t) (eqv? (vector-ref v 0) x)))
  (: f (-> (x : Any where (same? x #f)) Integer))
  (define (f x) (if (same? x #f) 1 (car '())))
  (define (g) (if (same? 1 #f) (begin (vector-set! v 0 2) (f 1)) 0))
  (g))
;;;; Forms that are not written as they have to be.
(bad "a clause that is no list"
  (define f (case-lambda ((a) (car a)) b)))
(strict "case-> without arrow"
  (: f (case-> (-> Integer Integer) Integer))
  (define (f x) x)
  'done)
(strict "case-> in case->"
  (: f (case-> (case-> (-> Integer Integer) (-> String Integer)) (-> Symbol Integer)))
  (define (f x) 1)
  'done)
(bad "(: loop)"
  (define (f) (let loop ((i 0)) (: loop) (if (= i 3) i (loop (+ i 1)))))
  (f))
(refused "unquote"
  `(1 `(2 ,@(3 (unquote)))))
(bad "do with two steps"
  (define (f n) (do ((i 0 (+ i 1) "x")) ((= i n) i)))
  (f 5))
(good "do"
  (define (f n) (do ((i 0 (+ i 1)) (j 1)) ((= i n) j)))
  (f 5)
  1)
(bad "no dots"
  (define-syntax m (syntax-rules () ((_ x ...) (list x))))
  (m car (list 1)))
;;;; A vector in a quasiquote.
(bad "quasi"
  (define v `#(1 ,(string #\a)))
  (if (< 1 (vector-length v)) (+ 1 (vector-ref v 1)) 0))
(good "quasi, right"
  (define v `#(1 ,(string #\a)))
  (if (< 1 (vector-length v)) (vector-ref v 1) 0)
  "a")
;;;; A literal is one variable, and not every one with the same value; and one macro, not every one
;;;; with the same text.
(bad "two parameters with one value"
  (define (f to from)
    (define-syntax m (syntax-rules (to) ((_ to) 1) ((_ x) (car '()))))
    (m from))
  (f 1 1))
(bad "two names that are defined together"
  (define-syntax m (syntax-rules (to) ((_ to) 1) ((_ x) (car '()))))
  (define (f) (m from))
  (define r (f))
  (define-values (to from) (values 1 2))
  r)
(bad "two macros with one text"
  (define-syntax to (syntax-rules () ((_) 1)))
  (define-syntax from (syntax-rules () ((_) 1)))
  (define-syntax m (syntax-rules (to) ((_ to) 1) ((_ x) (car '()))))
  (m from))
(bad "an inner variable of the same name"
  (define (f to)
    (define-syntax m (syntax-rules (to) ((_ to) 1) ((_ x) (car '()))))
    (let ((to to)) (m to)))
  (f 5))
(good "the variable itself"
  (define (f to)
    (define-syntax m (syntax-rules (to) ((_ to) 1) ((_ x) 2)))
    (let loop ((i 0)) (if (< i 3) (loop (+ i (m to))) (m i))))
  (f 5)
  2)
(finish)
