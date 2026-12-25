;;; Right programs that were refused once, found when others wrote programs of their own.  Next to
;;; many of them stands a wrong program that looks much like it, which has to stay refused.
(import (scheme base) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")

;;; What is known when a value has got a name.
(good found-or-not
  (: f (-> Integer Integer))
  (define (f x) (let ((m (memv x '(1 2 3)))) (if m (car m) 0)))
  (list (f 2) (f 7))
  (2 0))
(bad found-or-not-and-no-look
  (: f (-> Integer Integer))
  (define (f x) (let ((m (memv x '(1 2 3)))) (car m)))
  (f 7))
(good the-parts-of-a-pair
  (: f (-> (Pairof (U Integer String) (U Integer String)) Integer))
  (define (f p)
    (cond ((and (string? (car p)) (string? (cdr p))) 0)
          ((string? (car p)) (+ 1 (cdr p)))
          (else (+ 1 (car p)))))
  (list (f (cons 1 "a")) (f (cons "a" 2)) (f (cons "a" "b")))
  (2 3 0))
(bad the-parts-of-a-pair-and-one-is-forgotten
  (: f (-> (Pairof (U Integer String) (U Integer String)) Integer))
  (define (f p) (if (string? (car p)) (+ 1 (cdr p)) (+ 1 (car p))))
  (f (cons "a" "b")))
(good a-test-that-says-yes-or-no
  (define-type Digit (i : Integer where (<= 0 i) (< i 10)))
  (: digit? (-> (x : Any) (r : Boolean where (or (not r) (: x Digit)))))
  (define (digit? x) (if (exact-integer? x) (if (<= 0 x 9) #t #f) #f))
  (define (look v) (if (digit? v) (vector-ref (make-vector 10 'here) v) 'nowhere))
  (list (look 9) (look 10) (look "a"))
  (here nowhere nowhere))
(bad a-test-that-says-yes-too-often
  (define-type Digit (i : Integer where (<= 0 i) (< i 10)))
  (: digit? (-> (x : Any) (r : Boolean where (or (not r) (: x Digit)))))
  (define (digit? x) (if (exact-integer? x) (if (<= 0 x 10) #t #f) #f))
  (define (look v) (if (digit? v) (vector-ref (make-vector 10 'here) v) 'nowhere))
  (look 10))
(good a-test-written-where-it-is-used
  (: when-it (All (B) (-> (-> Any Any : B) Any (-> B Integer) Integer)))
  (define (when-it test x f) (if (test x) (f x) 0))
  (define (size x)
    (when-it (lambda (z) (or (exact-integer? z) (string? z))) x
             (lambda (y) (if (string? y) (string-length y) (+ y 1)))))
  (list (size 5) (size "abc") (size 'a))
  (6 3 0))
(bad a-test-written-where-it-is-used-and-one-case-is-forgotten
  (: when-it (All (B) (-> (-> Any Any : B) Any (-> B Integer) Integer)))
  (define (when-it test x f) (if (test x) (f x) 0))
  (when-it (lambda (z) (or (exact-integer? z) (string? z))) "abc" (lambda (y) (+ y 1))))
(good a-loop-along-a-table
  (define-type Place (i : Integer where (<= 0 i 8)))
  (: lines (Listof (List Place Place)))
  (define lines '((0 1) (3 8)))
  (: taken? (-> (board : (Vectorof Boolean) where (= 9 (vector-length board))) Boolean))
  (define (taken? board)
    (let loop ((ls lines))
      (and (pair? ls) (or (vector-ref board (cadr (car ls))) (loop (cdr ls))))))
  (list (taken? (make-vector 9 #t)) (taken? (make-vector 9 #f)))
  (#t #f))
(bad a-loop-along-a-wrong-table
  (define-type Place (i : Integer where (<= 0 i 9)))
  (: lines (Listof (List Place Place)))
  (define lines '((0 1) (3 9)))
  (: taken? (-> (board : (Vectorof Boolean) where (= 9 (vector-length board))) Boolean))
  (define (taken? board)
    (let loop ((ls lines))
      (and (pair? ls) (or (vector-ref board (cadr (car ls))) (loop (cdr ls))))))
  (taken? (make-vector 9 #f)))

;;; Two things that are the same are the same, whichever comes first.
(good the-same-thing
  (: both (-> (x : Any) (y : Any where (eq? x y)) Any))
  (define (both x y) (list x y))
  (: f (-> (Pairof Any Any) Any Any))
  (define (f p x) (if (eq? x (car p)) (both (car p) x) 'other))
  (list (f '(a . b) 'a) (f '(a . b) 'b))
  ((a a) other))
(strict the-same-thing-and-nobody-looked
  (: both (-> (x : Any) (y : Any where (eq? x y)) Any))
  (define (both x y) (list x y))
  (both (car '(a . b)) (list 'a)))

;;; What the standard procedures say about their numbers.
(good two-lists-of-one-length
  (: last-sum
     (-> (a : (Listof Integer) where (< 0 (length a)))
         (b : (Listof Integer) where (= (length a) (length b))) Integer))
  (define (last-sum a b) (vector-ref (list->vector (map + a b)) (- (length b) 1)))
  (last-sum '(1 2) '(3 4))
  6)
(bad two-lists-of-any-length
  (: last-sum (-> (a : (Listof Integer) where (< 0 (length a))) (Listof Integer) Integer))
  (define (last-sum a b) (vector-ref (list->vector (map + a b)) (- (length a) 1)))
  (last-sum '(1 2) '(3)))
(good the-greatest-common-divisor
  (: reduced (-> Integer (d : Integer where (not (= d 0))) Integer))
  (define (reduced n d) (quotient n (gcd n d)))
  (reduced 6 4)
  3)
(bad the-greatest-common-divisor-of-nothing
  (: reduced (-> Integer Integer Integer))
  (define (reduced n d) (quotient n (gcd n d)))
  (reduced 0 0))
(good quotient-and-remainder
  (: digits (-> Natural String))
  (define (digits n)
    (let-values (((q r) (floor/ n 10)))
      (string-append (if (= q 0) "" (digits q)) (string (string-ref "0123456789" r)))))
  (digits 1987)
  "1987")
(bad quotient-and-remainder-of-less-than-nothing
  (: stars (-> Integer (k : Natural where (> k 0)) String))
  (define (stars n k) (let-values (((q r) (floor/ n k))) (make-string q #\*)))
  (stars -7 2))
(good a-round-number
  (: cents (-> Real Integer))
  (define (cents x) (let ((c (round (* 100 x)))) (if (finite? c) (exact c) 0)))
  (list (cents 1.5) (cents 2) (cents +inf.0))
  (150 200 0))
(bad a-round-number-that-is-not-finite
  (: cents (-> Real Integer))
  (define (cents x) (exact (round (* 100 x))))
  (cents +inf.0))

;;; Parameters whose converter is written where they are made.
(good a-converter
  (define name (make-parameter "none" (lambda (x) (if (string? x) (string->symbol x) x))))
  (parameterize ((name 'Ada)) (list (name)))
  (Ada))
;; A parameter has one type, for what it is given and for what it gives.
(strict a-converter-from-one-type-to-another
  (define name (make-parameter "none" (lambda (x) (if (string? x) (string->symbol x) x))))
  (parameterize ((name "Ada")) (list (name))))
(good a-converter-that-refuses
  (define width (make-parameter 5 (lambda (x) (if (exact-integer? x) x (error "no width" x)))))
  (parameterize ((width 7)) (+ 1 (width)))
  8)
(bad a-converter-that-lets-everything-through
  (define width (make-parameter 5 (lambda (x) (if (symbol? x) 0 x))))
  (parameterize ((width "7")) (+ 1 (width))))

;;; Vectors that are made in one place and filled in another.
(good a-new-vector-for-anything
  (define (mark v) (: v (Vectorof Any)) (if (< 0 (vector-length v)) (vector-set! v 0 "seen")) v)
  (let ((v (mark (vector 1 2))))
    (let ((x (if (< 0 (vector-length v)) (vector-ref v 0) 0))) (if (number? x) (+ 1 x) x)))
  "seen")
(bad a-new-vector-for-anything-and-no-look
  (define (mark v) (: v (Vectorof Any)) (if (< 0 (vector-length v)) (vector-set! v 0 "seen")) v)
  (let ((v (mark (vector 1 2)))) (if (< 0 (vector-length v)) (+ 1 (vector-ref v 0)) 0)))
(good the-same-vector-comes-back
  (: fill! (-> (v : (Vectorof Any)) (r : (Vectorof Any) where (eq? r v))))
  (define (fill! v) (vector-fill! v 0) v)
  (vector->list (fill! (vector 1 2)))
  (0 0))
(good buckets
  (define-type Buckets (Vectorof (Listof (Pairof Integer Any))))
  (: regroup (-> Buckets (k : Natural where (> k 0)) Buckets))
  (define (regroup old k)
    (let ((new (make-vector k '())))
      (vector-for-each
        (lambda (bucket)
          (for-each (lambda (p)
                      (let ((i (modulo (car p) k)))
                        (vector-set! new i (cons p (vector-ref new i)))))
                    bucket))
        old)
      new))
  (vector->list (regroup (vector (list (cons 1 'a) (cons 4 'b))) 2))
  (((4 . b)) ((1 . a))))
(bad buckets-and-the-key-is-the-place
  (define-type Buckets (Vectorof (Listof (Pairof Integer Any))))
  (: regroup (-> Buckets (k : Natural where (> k 0)) Buckets))
  (define (regroup old k)
    (let ((new (make-vector k '())))
      (vector-for-each
        (lambda (bucket) (for-each (lambda (p) (vector-set! new (car p) (list p))) bucket))
        old)
      new))
  (regroup (vector (list (cons 4 'b))) 2))
(good a-vector-that-holds-a-procedure-later
  (let ((v (vector #f)))
    (vector-set! v 0 car)
    (let ((f (vector-ref v 0))) (if f (f '(5 6)) 0)))
  5)
(bad a-vector-that-holds-another-procedure-later
  (let ((v (vector #f)))
    (vector-set! v 0 car)
    (let ((f (vector-ref v 0))) (if f (string-length (f '(5 6))) 0))))
(good a-test-in-a-record
  (: make-check (All (A) (-> String (-> Any Any : A) (Check A))))
  (define-record-type Check (make-check name test) check? (name check-name) (test check-test))
  (: passes? (-> Check Any Boolean))
  (define (passes? c x) (if ((check-test c) x) #t #f))
  (list (passes? (make-check "number" exact-integer?) 5) (passes? (make-check "pair" pair?) 5))
  (#t #f))
(bad a-test-of-two-things-in-a-record
  (: make-check (All (A) (-> String (-> Any Any : A) (Check A))))
  (define-record-type Check (make-check name test) check? (name check-name) (test check-test))
  (: passes? (-> Check Any Boolean))
  (define (passes? c x) (if ((check-test c) x) #t #f))
  (passes? (make-check "same" eq?) 5))
(good a-vector-that-grows-with-the-loop
  (define-type (Vec A (n : Integer)) (v : (Vectorof A) where (= (vector-length v) n)))
  (: f (-> (n : Natural) Integer))
  (define (f n)
    (let loop ((i 0) (v (vector)))
      (: v (Vec Integer i))
      (if (= i n) (vector-length v) (loop (+ i 1) (make-vector (+ i 1) 0)))))
  (f 3)
  3)
(strict a-vector-that-grows-too-much
  (define-type (Vec A (n : Integer)) (v : (Vectorof A) where (= (vector-length v) n)))
  (: f (-> (n : Natural) Integer))
  (define (f n)
    (let loop ((i 0) (v (vector)))
      (: v (Vec Integer i))
      (if (= i n) (vector-length v) (loop (+ i 1) (make-vector (+ i 2) 0)))))
  (f 3))

;;; What they say when they are right to refuse.
(says "it is not so if (= x 10)"
  (define-type Digit (i : Integer where (<= 0 i) (< i 10)))
  (: digit? (-> (x : Any) (r : Boolean where (or (not r) (: x Digit)))))
  (define (digit? x) (if (exact-integer? x) (if (<= 0 x 10) #t #f) #f)))
(says "it is not so if (= a -2)"
  (: f (-> (a : Integer where (< (* a a a) 0)) (r : Integer where (< -2 r))))
  (define (f a) a))
(says "say what the parameter can hold: (: indent (Parameterof T))"
  (define indent (make-parameter 0))
  (: line (-> String String))
  (define (line text) (string-append (make-string (indent) #\space) text)))
;;; What is long.  A list was a pair of a pair of a pair, 60 of them at most; and with a hundred
;;; clauses of a cond the checker took three seconds, with 200 it took 20.
(good a-long-list
  (define-syntax many
    (syntax-rules () ((_ x ...) (list x ... x ... x ... x ... x ... x ... x ...))))
  (: sum (-> (Listof Integer) Integer)) (define (sum l) (apply + l))
  (define l (many 1 2 3 4 5 6 7 8 9 10))
  (list (sum l) (list-ref l 69) (sum (append l l))) (385 10 770))
(bad a-long-list-with-something-else
  (define-syntax many
    (syntax-rules () ((_ x ...) (list x ... x ... x ... x ... x ... x ... x ...))))
  (: sum (-> (Listof Integer) Integer)) (define (sum l) (apply + l))
  (sum (many 1 2 3 4 5 6 7 8 9 "10")))
(bad a-long-list-is-not-longer
  (define-syntax many
    (syntax-rules () ((_ x ...) (list x ... x ... x ... x ... x ... x ... x ...))))
  (list-ref (many 1 2 3 4 5 6 7 8 9 10) 70))
(good a-long-table
  (define-syntax many
    (syntax-rules () ((_ x ...) `(x ... x ... x ... x ... x ... x ... x ...))))
  (define table (many (a . ,+) (b . ,-) (c . ,*) (d . ,max) (e . ,min) (f . ,+) (g . ,-) (h . ,*)))
  (: call (-> Symbol Integer Integer Integer))
  (define (call name a b) (let ((e (assq name table))) (if e ((cdr e) a b) 0)))
  (list (call 'c 6 7) (call 'x 6 7)) (42 0))
(bad a-long-table-with-something-else
  (define-syntax many
    (syntax-rules () ((_ x ...) `(x ... x ... x ... x ... x ... x ... x ...))))
  (define table (many (a . ,+) (b . ,-) (c . ,*) (d . ,max) (e . ,min) (f . ,+) (g . ,-) (h . "*")))
  (: call (-> Symbol Integer Integer Integer))
  (define (call name a b) (let ((e (assq name table))) (if e ((cdr e) a b) 0)))
  (call 'h 6 7))
(good a-test-with-eqv (: f (-> (x : Any where (eqv? x 5)) Integer)) (define (f x) (+ x 1)) (f 5) 6)
(bad a-test-with-eqv-and-another-number
  (: f (-> (x : Any where (eqv? x 5)) Symbol))
  (define (f x) (case x ((5) 'five) (else (car x)))) (f 5.0))
(says "limit can be assigned elsewhere, so a test does not tell what it is later"
  (believe limit Integer)
  (: n Natural)
  (define n (if (> limit 0) limit 1)))
(says "a condition after where does not count for this"
  (define-type (Down (n : Natural))
    (U Null (l : (Pairof Integer (Down (- n 1))) where (< 0 n))))
  (: f (-> (n : Natural) (Down n) Integer))
  (define (f n l) (length l)))
(says "this is given 1 argument, and takes 2" (vector-map (lambda (x y) (+ x 1)) (vector 1 2)))
(says "I cannot see that (<= (+ (* 2 a) 2) 0)"
  (: f (-> (b : Integer) (a : Natural where (<= 1 (* b (+ a 1)))) Integer))
  (define (f b a)
    (let loop ((i 0) (j (+ a 1)))
      (: i (i : Integer where (not (= i b))))
      (: j (j : Integer where (< (+ a j) 0)))
      (if (= i 3) 0 (loop i -1)))))
(says "if the vector is to hold this too, say so where it is made: (ann ... (Vectorof T))"
  (let ((v (vector (lambda (x) (+ x 1))))) (vector-set! v 0 (lambda (x) (+ x 2))) v))
(finish)
