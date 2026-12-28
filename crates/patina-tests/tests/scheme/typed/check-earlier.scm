;; (patina typed): programs with conditions in their types that somebody has written against an
;; earlier checker, the prototype in PRD/study/typed/tests.  Many of them once were accepted and wrong.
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

(test-begin "typed-check-earlier")


;;; bad-1
;; no error, a wrong answer: here the type says what was meant
(strict "b30 append that loses"
  (: f (All (A) (-> (a : (Listof A)) (b : (Listof A))
                    (r : (Listof A) where (= (length r) (+ (length a) (length b)))))))
  (define (f a b) (if (null? a) b (f (cdr a) b))) (f '(1 2) '(3)))

;;; changes
;; numbers
;; A vector that nobody else knows yet can be made for what is wanted; an old one cannot.
(good "made for this"
  (: halve! (-> (v : (Vectorof Real) where (< 0 (vector-length v))) Real))
  (define (halve! v) (vector-set! v 0 1/2) (vector-ref v 0))
  (: put (All (A) (-> A (Vectorof A) A)))
  (define (put x v) (if (< 0 (vector-length v)) (vector-set! v 0 x)) x)
  (: first-is (-> Real Real))
  (define (first-is r) (put r (vector 1 2)))
  (list (halve! (vector 1 2 3)) (halve! (make-vector 2 0)) (first-is 1/2))
  (1/2 1/2 1/2))
(bad "an old one"
  (: halve! (-> (v : (Vectorof Real) where (< 0 (vector-length v))) Real))
  (define (halve! v) (vector-set! v 0 1/2) (vector-ref v 0))
  (let ((v (vector 1 2 3))) (halve! v) (even? (vector-ref v 0))))
(bad "an old one through apply"
  (: halve! (-> Integer (v : (Vectorof Real) where (< 0 (vector-length v))) Real))
  (define (halve! n v) (vector-set! v 0 1/2) (vector-ref v 0))
  (let ((v (vector 1 2 3))) (apply halve! 1 (list v)) (even? (vector-ref v 0))))
(bad "an old one in the expression"
  (: halve! (-> (v : (Vectorof Real) where (< 0 (vector-length v))) Real))
  (define (halve! v) (vector-set! v 0 1/2) (vector-ref v 0))
  (let ((v (vector 1 2 3))) (halve! (begin v)) (even? (vector-ref v 0))))
(bad "an old one that is kept"
  (: halve! (-> (v : (Vectorof Real) where (< 0 (vector-length v))) Real))
  (define (halve! v) (vector-set! v 0 1/2) (vector-ref v 0))
  (: keep (Vectorof Integer))
  (define keep (vector 1))
  (halve! (begin (set! keep (vector 1 2)) keep))
  (even? (if (< 0 (vector-length keep)) (vector-ref keep 0) 0)))
(refused "one more kind later"
  (: put (All (A) (-> A (v : (Vectorof A) where (< 0 (vector-length v))) A A)))
  (define (put x v y) (vector-set! v 0 y) x)
  (: f (-> Real Real))
  (define (f r) (put r (vector 1 2) "three")))
(bad "a constant too short"
  (: second-of (-> (v : (Vectorof Real) where (< 1 (vector-length v))) Real))
  (define (second-of v) (vector-ref v 1))
  (second-of '#(1)))
(good "a constant long enough"
  (: second-of (-> (v : (Vectorof Real) where (< 1 (vector-length v))) Real))
  (define (second-of v) (vector-ref v 1))
  (second-of '#(1 2))
  2)

;;; everyday
(refused "range, wrong"
  (define-type (Below (n : Integer)) (i : Integer where (<= 0 i) (< i n)))
  (: range (-> (n : Natural) (l : (Listof (Below n)) where (= (length l) n))))
  (define (range n) (let loop ((i n) (l '())) (if (= i 0) l (loop (- i 1) (cons i l)))))
  (range 4))
(refused "range, wrong 2"
  (define-type (Below (n : Integer)) (i : Integer where (<= 0 i) (< i n)))
  (: range (-> (n : Natural) (l : (Listof (Below n)) where (= (length l) n))))
  (define (range n)
    (let loop ((i n) (l '())) (if (= i 0) (cons 0 l) (loop (- i 1) (cons (- i 1) l)))))
  (range 4))
(good "fraction"
  (: make-ratio (-> (top : Integer) (bottom : Integer where (< 0 bottom)) ratio))
  (define-record-type ratio (make-ratio top bottom) ratio? (top ratio-top) (bottom ratio-bottom))
  (: value (-> ratio Rational))
  (define (value r) (/ (ratio-top r) (ratio-bottom r)))
  (value (make-ratio 1 2))
  1/2)
(refused "span, the wrong way round"
  (: interval (-> (low : Integer) (high : Integer where (<= low high)) span))
  (define-record-type span (interval low high) interval? (low low) (high high))
  (interval 5 2))
(good "the first few"
  (: take (All (A) (-> (l : (Listof A)) (n : Natural where (<= n (length l)))
                       (r : (Listof A) where (= (length r) n)))))
  (define (take l n) (if (= n 0) '() (cons (car l) (take (cdr l) (- n 1)))))
  (take '(1 2 3) 2)
  (1 2))
(good "two places change"
  (: swap! (All (A) (-> (v : (Vectorof A)) (i : Integer where (<= 0 i) (< i (vector-length v)))
                        (j : Integer where (<= 0 j) (< j (vector-length v))) Void)))
  (define (swap! v i j)
    (let ((x (vector-ref v i))) (vector-set! v i (vector-ref v j)) (vector-set! v j x)))
  (let ((v (vector 1 2))) (swap! v 0 1) v)
  #(2 1))
(refused "the same without the one before it"
  (: f (-> (x : Any where (< x 5)) Real))
  (define (f x) (+ x 1))
  (f 2))
(refused "a condition on the car of anything"
  (: f (-> (x : (Listof Integer) where (= 1 (car x))) Integer))
  (define (f x) (car x))
  (f '(1)))
(good "a condition on the car of a pair"
  (: f (-> (x : (Listof Integer) where (pair? x) (= 1 (car x))) Integer))
  (define (f x) (car x))
  (f '(1))
  1)
;; Nobody asked whether p? takes the value that a type line gives it.
(bad "a condition that asks about something else"
  (: p? (-> Symbol Boolean))
  (define (p? x) (and (integer? x) #f))
  (: f (-> (r : Integer where (p? r))))
  (define (f) 1)
  (car (f)))
;; An argument that is an `if` or a `cond`: each of its ends has to be what is wanted.
(good "what a loop collects, or not"
  (define-type Digit (d : Integer where (<= 0 d) (<= d 9)))
  (: evens (-> (Listof Digit)))
  (define (evens)
    (let loop ((d 9) (acc '()))
      (: acc (Listof Digit))
      (if (= d 0) acc (loop (- d 1) (if (even? d) (cons d acc) acc)))))
  (evens)
  (2 4 6 8))
(good "a cond as an argument"
  (define-type Digit (d : Integer where (<= 0 d) (<= d 9)))
  (: count (-> (Listof Digit) Integer))
  (define (count l) (length l))
  (: digits (-> Integer Integer))
  (define (digits d) (count (cond ((< d 0) '()) ((< d 10) (list d)) (else (list 1 2)))))
  (digits 3)
  1)
(strict "a cond as an argument, and one end is wrong"
  (define-type Digit (d : Integer where (<= 0 d) (<= d 9)))
  (: count (-> (Listof Digit) Integer))
  (define (count l) (length l))
  (: digits (-> Integer Integer))
  (define (digits d) (count (cond ((< d 0) '()) ((< d 11) (list d)) (else (list 1 2)))))
  (digits 10))

;;; exercises
;; 1. The empty vector: its middle would be at 0, and it has no element there.
(good "1.1"
  (: middle (-> (v : (Vectorof Integer) where (< 0 (vector-length v))) Integer))
  (define (middle v) (vector-ref v (quotient (vector-length v) 2)))
  (middle (vector 5 6 7))
  6)
(good "9.1"
  (: first-char (-> (s : String where (< 0 (string-length s))) Char))
  (define (first-char s) (string-ref s 0))
  (first-char "abc")
  #\a)
(good "9.3"
  (: take (All (A) (-> (l : (Listof A)) (n : Natural where (<= n (length l)))
                       (r : (Listof A) where (= (length r) n)))))
  (define (take l n) (if (= n 0) '() (cons (car l) (take (cdr l) (- n 1)))))
  (take '(a b c) 2)
  (a b))
;; 1. The statement is the type line.  (zero (rfl)) is (if (= n 0) 0 ...): for 0 both sides are 0.
;; ih is what the type line promises for (slow (- n 1)).
;; 2. Which of the two is larger.  Then the difference is not negative, and its square is at hand.
(good "15.2"
  (: squares (-> (a : Integer) (b : Integer)
                 (x : Any where (<= (* 2 a b) (+ (* a a) (* b b))))))
  (define (squares a b) (if (< a b) 'the-second-is-larger 'the-first-is))
  (squares 3 5)
  the-second-is-larger)
;; 3. Two.  The square of 2h is 4 times h h, and the square of 2h + 1 is 4 times (h h + h), and 1.
(good "15.3"
  (: remainder-of-square (-> (n : Natural) (q : Integer)
                             (a : Any where (not (= (* n n) (+ (* 4 q) 2)))
                                            (not (= (* n n) (+ (* 4 q) 3))))))
  (define (remainder-of-square n q)
    (let ((h (quotient n 2))) (if (= n (* 2 h)) 'n-is-even 'n-is-odd)))
  (remainder-of-square 7 0)
  n-is-odd)

;;; found
(refused "a line that mentions its neighbour"
  (define a 100)
  (let ((a 1) (b 50)) (: b (n : Integer where (< n a))) (vector-ref (make-vector a 0) b)))
(refused "a line that means an outer name"
  (define n 3)
  (define (f n v)
    (: v (v : (Vectorof Integer) where (= (vector-length v) n)))
    (if (= (vector-length v) n) 1 (car '())))
  (f 10 (vector 1 2 3)))
(bad "a type that changes its limit"
  (let loop ((i 1) (l '()))
    (define-type Small (z : Integer where (< z i)))
    (: below (-> (List Small)))
    (define (below) (list (- i 1)))
    (if (null? l) (loop 0 (below))
        (let ((c (car l))) (if (<= i 0) (quotient 1 c) 0)))))
(bad "a test that changes its limit"
  (let loop ((i 1) (l '()))
    (: small? (-> Integer Boolean))
    (define (small? z) (< z i))
    (: below (-> (List (z : Integer where (small? z)))))
    (define (below) (list (- i 1)))
    (if (null? l) (loop 0 (below))
        (let ((c (list-ref l 0))) (if (<= i 0) (quotient 1 c) 0)))))
(bad "a question that is still open"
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
(bad "a parameter with the name of another"
  (: later (All (C) (-> C (-> (n : Natural) (-> (m : Natural where (< m n)) C)))))
  (define (later c) (lambda (n) (lambda (m) (vector-ref (make-vector n 0) m) c)))
  (((((later (later 1)) 10) 5) 3) 7))
(bad "a named type as a parameter"
  (define-type (Taker A) (-> A Integer))
  (: make (-> (n : Integer) (Taker (x : Integer where (< x n)))))
  (define (make n) (lambda (x) (quotient 1 (- x n))))
  (map (lambda (f) (f 1)) (map (lambda (n) (make n)) '(1 2 3))))
(refused "a named type that leaves its place"
  (define-type (Taker A) (-> A Integer))
  (: mk (-> (n : Natural) (Taker (i : Natural where (< i n)))))
  (define (mk n) (lambda (i) (vector-ref (make-vector n 0) i)))
  (: call (All (A) (-> (-> A) A)))
  (define (call f) (f))
  ((call (lambda () (let ((n (length (features)))) (mk n)))) 10000))
(bad "a list of one of two kinds"
  (: f (-> (U (a : (Listof Symbol) where (pair? a)) (b : (Listof String) where (pair? b))) Any))
  (define (f l) (if (pair? l) (+ 1 (car l)) 0))
  (f '("s")))
(bad "a result that mentions itself"
  (: bit (-> Integer (r : Integer where (= r (* r r)))))
  (define (bit x) (if (= x 0) 0 1))
  (let ((p (bit 0)) (q (bit 1))) (if (= p q) 1 (car '()))))
(refused "eq of something that turns out to be a number"
  (: f (-> (x : Any) (y : Any where (eq? x y)) Boolean))
  (define (f x y) (if (eq? x y) (pair? y) (car '())))
  (: g (-> Any Any Boolean))
  (define (g x y) (assert (eq? x y)) (if (integer? x) (f (- (+ x 1) 1) y) #f))
  (let ((n (expt 10 30))) (g n n)))
(bad "a field that depends on another"
  (: make-p (-> (n : Integer) (l : (List (i : Integer where (= i n)))) p))
  (define-record-type p (make-p n l) p? (n p-n) (l p-l))
  (let ((a (car (p-l (make-p 1 '(1))))) (b (car (p-l (make-p 2 '(2))))))
    (vector-ref (vector 0) (- b a))))
(strict "what is put in later"
  (: make-p (-> (n : Integer) (l : (Listof (i : Integer where (< i n)))) p))
  (define-record-type p (make-p n l) p? (n p-n) (l p-l set-p-l!))
  (define q (make-p 5 '(1 2 3)))
  (set-p-l! q (list 7)))
(bad "a variable found in a smaller scope"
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
(bad "what a field does not hold"
  (: make-p (All (A) (-> A (x : Any where (not (: x A))) (p A))))
  (define-record-type p (make-p y x) p? (y p-y) (x p-x))
  (: f (-> (p Real) Integer))
  (define (f r) (if (real? (p-x r)) (car '()) 1))
  (f (ann (make-p 1 1.5) (p Integer))))
(good "what a field holds"
  (: make-p (All (A) (-> (y : A) (n : Natural where (< 0 n)) (p A))))
  (define-record-type p (make-p y n) p? (y p-y) (n p-n))
  (: f (-> (p Real) Real))
  (define (f r) (vector-ref (make-vector (p-n r) (p-y r)) 0))
  (: r (p Integer))
  (define r (make-p 1 2))
  (f r)
  1)
(bad "a new vector that comes back"
  (: same (-> (v : (Vectorof Any)) (r : Vector where (eq? r v))))
  (define (same v)
    (if (< 0 (vector-length v)) (vector-set! v 0 "a"))
    (if (eq? v v) v (error "no")))
  (let ((r (same (vector 1))))
    (if (< 0 (vector-length r)) (+ 1 (vector-ref r 0)) 0)))
(refused "a type that becomes longer and shorter"
  (define-type (Vec A (n : Integer))
    (U (l : (Pairof A (Vec A (- n 1))) where (< 0 n))
       (l : (Pairof A (Vec A (+ n 1))) where (< 0 n))))
  (: longer (All (A) (-> (n : Natural) (Vec A n) (Vec A (+ n 1))))) (define (longer n v) v))

;;; good-1
(good "g11 two vectors"
  (: dot-product (-> (a : (Vectorof Integer))
                   (b : (Vectorof Integer) where (= (vector-length a) (vector-length b))) Integer))
  (define (dot-product a b)
    (let loop ((i 0) (acc 0))
      (if (= i (vector-length a)) acc
          (loop (+ i 1) (+ acc (* (vector-ref a i) (vector-ref b i)))))))
  (dot-product (vector 1 2 3) (vector 4 5 6)) 32)
(good "g13 matrix with an assertion"
  (: matrix-ref (-> (cells : (Vectorof Integer)) (width : Natural)
                    (height : Natural where (= (vector-length cells) (* width height)))
                    (i : Natural where (< i height)) (j : Natural where (< j width)) Integer))
  (define (matrix-ref cells width height i j)
    (assert (<= 0 (* (- height i 1) width)))
    (vector-ref cells (+ (* i width) j)))
  (matrix-ref (vector 1 2 3 4 5 6) 3 2 1 1) 5)
(good "g14 control" (: find-first (All (A) (-> (-> A Any) (Listof A) (U A #f))))
  (define (find-first keep? l)
    (call-with-current-continuation
     (lambda (return) (for-each (lambda (x) (if (keep? x) (return x))) l) #f)))
  (: safe-divide (-> Integer Integer (U Integer #f)))
  (define (safe-divide a b) (guard (e (#t #f)) (if (= b 0) (raise 'zero) (quotient a b))))
  (: min-max (-> (l : (Listof Real) where (< 0 (length l))) (Values Real Real)))
  (define (min-max l)
    (let loop ((l (cdr l)) (lo (car l)) (hi (car l)))
      (if (null? l) (values lo hi) (loop (cdr l) (min lo (car l)) (max hi (car l))))))
  (list (find-first even? '(1 3 4 6)) (safe-divide 7 2) (safe-divide 7 0)
        (call-with-values (lambda () (min-max '(3 1 4))) list))
  (4 3 #f (1 4)))

;;; larger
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
(good "digits"
  (define-type Digit (d : Integer where (<= 0 d) (<= d 9)))
  (: digits (-> Natural (Listof Digit)))
  (define (digits n)
    (let loop ((n n) (out '()))
      (if (< n 10) (cons n out) (loop (quotient n 10) (cons (remainder n 10) out)))))
  (digits 1234)
  (1 2 3 4))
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
(good "do"
  (: f (-> (Listof Integer) (Listof (n : Integer where (< 5 n)))))
  (define (f l)
    (do ((l l (cdr l)) (out '() (if (< 5 (car l)) (cons (car l) out) out)))
      ((null? l) (reverse out))))
  (f '(1 6 7))
  (6 7))
(strict "largest, wrong"
  (: f (-> (Listof Integer) (n : Integer where (<= 0 n) (<= n 9))))
  (define (f l)
    (let loop ((l l) (m 0))
      (cond ((null? l) m)
            ((<= 0 (car l) 10) (loop (cdr l) (if (< m (car l)) (car l) m)))
            (else (loop (cdr l) m)))))
  (f '(1 6 10)))
(good "as many as wanted"
  (: numbers (-> (n : Natural) (l : (Listof Integer) where (= (length l) n))))
  (define (numbers n) (let loop ((i 0) (r '())) (if (= i n) r (loop (+ i 1) (cons i r)))))
  (numbers 3)
  (2 1 0))
(good "a list that is turned round in each round"
  (: f (-> (l : (Listof Integer)) (n : Natural where (<= n (length l))) Integer))
  (define (f l n) (let loop ((l l) (n n)) (if (= n 0) 0 (+ (car l) (loop (reverse l) (- n 1))))))
  (f '(1 2) 1)
  1)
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
(good "a list that is turned round in each round (another)"
  (: f (-> (l : (Listof Integer)) (n : Natural where (<= n (length l))) Integer))
  (define (f l n) (let loop ((l l) (n n)) (if (= n 0) 0 (+ (car l) (loop (reverse l) (- n 1))))))
  (f '(1 2) 1)
  1)

;;; macros
;; a macro can write type lines too
(good "macro that writes a type line"
  (define-syntax define-lookup
    (syntax-rules ()
      ((_ name)
       (begin (: name (-> (v : (Vectorof Integer))
                          (i : Natural where (< i (vector-length v)) (or (= i 0) (> i 0))) Integer))
              (define (name v i) (vector-ref v i))))))
  (define-lookup look)
  (look (vector 1 2) 1)
  2)
(bad "macro that writes a type line and a wrong call"
  (define-syntax define-lookup
    (syntax-rules ()
      ((_ name)
       (begin (: name (-> (v : (Vectorof Integer)) (i : Natural where (< i (vector-length v)))
                          Integer))
              (define (name v i) (vector-ref v i))))))
  (define-lookup look)
  (look (vector 1 2) 2))
(bad "a test that sees another literal"
  (define-syntax pick (syntax-rules (else) ((_ (else a) b) a) ((_ (c a) b) b)))
  (define v (vector 1))
  (: same? (-> Any Boolean Boolean))
  (define (same? x else) (pick (else #t) (eqv? (vector-ref v 0) x)))
  (: f (-> (x : Any where (same? x #f)) Integer))
  (define (f x) (if (same? x #f) 1 (car '())))
  (define (g) (if (same? 1 #f) (begin (vector-set! v 0 2) (f 1)) 0))
  (g))

;;; named-types
(bad "a constant that is too large"
  (define-type Small (x : Natural where (< x limit)))
  (define limit 4)
  (: place (-> Small Symbol))
  (define (place x) (vector-ref (vector 'a 'b 'c) x))
  (place 3))
(strict "a variable that is assigned"
  (: limit Natural)
  (define limit 3)
  (define-type Small (x : Integer where (< x limit)))
  (: next (-> Small Integer))
  (define (next x) (set! limit x) (+ x 1))
  (next 2))
(bad "a value that does not pass the test"
  (define-type Small (x : Natural where (small? x)))
  (: small? (-> Integer Boolean))
  (define (small? x) (< x limit))
  (define limit 3)
  (: place (-> Small Symbol))
  (define (place x) (vector-ref (vector 'a 'b 'c) x))
  (place 3))
(strict "a test whose answer can change"
  (: limit Natural)
  (define limit 10)
  (: small? (-> Integer Boolean))
  (define (small? x) (< x limit))
  (define-type Small (x : Integer where (small? x)))
  (: f (-> Small Integer))
  (define (f x) (set! limit 0) (if (small? x) 1 2))
  (f 3))
(strict "and which refuses another list"
  (define-type Sorted (l : (Listof Integer) where (sorted? l)))
  (: sorted? (-> (Listof Integer) Boolean))
  (define (sorted? l)
    (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (sorted? (cdr l)))))
  (: make-bag (-> Sorted Bag))
  (define-record-type Bag (make-bag items) bag? (items items))
  (length (items (make-bag '(1 3 2)))))
(strict "a type that stands in a condition of its own"
  (define-type Strange (x : Any where (not (: x Strange)))) 1)
(strict "reader in a test's line, not known"
  (: p? (-> (s : span where (< (span-lo s) 3)) Boolean))
  (define (p? s) (= 1 (span-lo s)))
  (: make-span (-> (lo : Integer) (hi : Integer where (<= lo hi)) span))
  (define-record-type span (make-span lo hi) span? (lo span-lo) (hi span-hi))
  (: f (-> (s : span where (p? s)) Integer))
  (define (f s) 1)
  (f (make-span 1 2)))
(strict "a maker's line asks a test"
  (: p? (-> Symbol Boolean))
  (define (p? s) (eq? s 'a))
  (: make-a (-> (s : Integer where (p? s)) a))
  (define-record-type a (make-a s) a? (s a-s))
  (make-a 1))
(strict "a type asks a test"
  (: p? (-> Symbol Boolean))
  (define (p? s) (eq? s 'a))
  (define-type T (s : Integer where (p? s)))
  (: f (-> T Integer))
  (define (f s) 1)
  (f 1))
(strict "a believed type asks a test"
  (: p? (-> Symbol Boolean))
  (define (p? s) (eq? s 'a))
  (believe g (-> (s : Integer where (p? s)) Integer))
  (define (f s) 1)
  (f 1))
(strict "a line of a variable asks a test"
  (: p? (-> Symbol Boolean))
  (define (p? s) (eq? s 'a))
  (: x (s : Integer where (p? s)))
  (define x 1)
  x)
(bad "asks about something else"
  (: p? (-> Symbol Boolean))
  (define (p? x) (and (integer? x) #f))
  (: f (-> (r : Integer where (p? r))))
  (define (f) 1)
  (car (f)))
(strict "A and B"
  (define-type A (x : A where (: x B)))
  (define-type B (x : Integer where (: x A)))
  'done)
(bad "a matrix can have no columns"
  (define-type (Vec A (n : Integer)) (l : (Listof A) where (= (length l) n)))
  (: firsts (-> (w : Natural) (h : Natural) (Vec (Vec Integer w) h) (Vec Integer h)))
  (define (firsts w h m)
    (if (null? m) '() (cons (car (car m)) (firsts w (- h 1) (cdr m)))))
  (firsts 0 1 '(())))
(bad "one more than there are"
  (define-type (Vec A (n : Integer))
    (U (l : Null where (= n 0)) (l : (Pairof A (Vec A (- n 1))) where (< 0 n))))
  (: longer (All (A) (-> (n : Natural) (Vec A n) (Vec A (+ n 1)))))
  (define (longer n v) v)
  (car (longer 0 '())))
(bad "the rest of the one, and all of the other"
  (define-type (Vec A (n : Integer))
    (U (l : Null where (= n 0)) (l : (Pairof A (Vec A (- n 1))) where (< 0 n))))
  (: add-up (-> (n : Natural) (Vec Integer n) (Vec Integer n) (Vec Integer n)))
  (define (add-up n v w)
    (if (null? w) '() (cons (+ (car v) (car w)) (add-up (- n 1) (cdr v) w))))
  (add-up 1 '(1) '(2)))
(bad "at most n, and at most n - 1"
  (define-type (Few (n : Integer)) (U Null (l : (Pairof Integer (Few (- n 1))) where (< 0 n))))
  (define-type (Fewer (n : Integer))
    (U Null (l : (Pairof Integer (Fewer (- n 1))) where (< 1 n))))
  (: f (-> (n : Natural) (Few n) (Fewer n)))
  (define (f n l) l)
  (: g (-> (Fewer 1) Integer))
  (define (g l) (if (pair? l) (car 1) 0))
  (g (f 1 '(5))))
(bad "at most 3, and at most 2"
  (define-type (Few (n : Integer)) (U Null (l : (Pairof Integer (Few (- n 1))) where (< 0 n))))
  (define-type (Fewer (n : Integer))
    (U Null (l : (Pairof Integer (Fewer (- n 1))) where (< 1 n))))
  (: f (-> (Few 3) (Fewer 3)))
  (define (f l) l)
  (: g (-> (Fewer 3) Integer))
  (define (g l) (if (and (pair? l) (pair? (cdr l)) (pair? (cddr l))) (car 1) 0))
  (g (f '(1 2 3))))
(bad "a matrix without rows, turned round"
  (define-type (Vec A (n : Integer)) (l : (Listof A) where (= (length l) n)))
  (define-type (Matrix (w : Natural) (h : Natural)) (Vec (Vec Integer w) h))
  (: turned (-> (w : Natural) (h : Natural) (Matrix w h) (Matrix h w)))
  (define (turned w h m)
    (if (null? m) '() (cons (map car m) (turned (- w 1) h (map cdr m)))))
  (car (turned 2 0 '())))
(bad "rows of the one and rows of the other"
  (define-type (Vec A (n : Integer)) (l : (Listof A) where (= (length l) n)))
  (define-type (Matrix (w : Natural) (h : Natural)) (Vec (Vec Integer w) h))
  (: dot (-> (n : Natural) (Vec Integer n) (Vec Integer n) Integer))
  (define (dot n v w)
    (if (null? v) 0 (+ (* (car v) (car w)) (dot (- n 1) (cdr v) (cdr w)))))
  (: product (-> (k : Natural) (h : Natural) (w : Natural) (Matrix k h) (Matrix w k) (Matrix k h)))
  (define (product k h w a b)
    (map (lambda (row) (map (lambda (other) (dot k row other)) b)) a))
  (product 3 1 2 '((1 2 3)) '((1 2) (3 4) (5 6))))
(bad "what a number of another variable says"
  (: f (-> (n : Natural) (l : (U (x : Null where (= n 0)) (Pairof Integer Any))) Any))
  (define (f n l) (car l))
  (f 0 '()))
(strict "a nest that is no number"
  (define-type (Nest (n : Integer))
    (U (t : (List (Nest (- n 1))) where (< 0 n)) (List (Listof Integer))))
  (: f (-> (n : Integer) (Nest n) Integer))
  (define (f n l) l)
  5)
(strict "a number that is squared at each step"
  (define-type (T (n : Integer)) (U Null (Pairof (x : Integer where (<= x n)) (T (* n n)))))
  (: f (-> (p : Integer) (T p) (T (+ p 1))))
  (define (f p l) l)
  5)

;;; names
(bad "a procedure from another round"
  (: f (-> (v : (Vectorof Integer) where (= 3 (vector-length v))) Integer))
  (define (f v)
    (let loop ((i 0) (g (lambda () 0)))
      (if (< i 3) (loop (+ i 1) (lambda () (vector-ref v i)))
          (begin (g) (car 5)))))
  (f (vector 1 2 3)))
(good "a procedure from another round with a type"
  (: f (-> (v : (Vectorof Integer) where (= 3 (vector-length v))) Integer))
  (define (f v)
    (let loop ((i 0) (g (lambda () 0)))
      (: g (-> Integer))
      (if (< i 3) (loop (+ i 1) (lambda () (vector-ref v i)))
          (g))))
  (f (vector 1 2 3))
  3)

;;; order
(refused "a test that a type mentions"
  (: ok? (-> Any Boolean)) (: f (-> (x : Any where (ok? x)) Integer))
  (define (f x) 1) (define y (if (ok? 1) (f 1) 0)) (define (ok? x) #t) y)

;;; parts
;; facts about the first element say nothing about the others
(bad "one element is not all"
  (define-type Pos (U Null (Pairof (x : Integer where (< 0 x)) Pos)))
  (: inverses (-> Pos (Listof Rational)))
  (define (inverses l) (if (null? l) '() (cons (/ 1 (car l)) (inverses (cdr l)))))
  (: f (-> (Listof Integer) (Listof Rational)))
  (define (f l) (if (and (pair? l) (< 0 (car l))) (inverses l) '()))
  (f '(1 0)))

;;; predicates
;; tests of the program in types
(bad "test that never ends"
  (: yes? (-> Integer Boolean)) (define (yes? n) (yes? n))
  (: f (-> (n : Integer where (yes? n)) (r : Integer where (= 0 1)))) (define (f n) n)
  (: g (-> (n : Integer where (yes? n)) Integer)) (define (g n) (f n) (car '()))
  (g 1))
(bad "test that looks at a variable"
  (define limit 5) (: small? (-> Integer Boolean)) (define (small? n) (< n limit))
  (define (more!) (set! limit 0))
  (: f (-> (n : Integer where (small? n)) Integer)) (define (f n) (if (small? n) 1 (car '())))
  (: g (-> Integer)) (define (g) (if (small? 3) (begin (more!) (f 3)) 0)) (g))
(bad "test that looks at a vector"
  (: full? (-> (Vectorof Any) Boolean))
  (define (full? v) (and (< 0 (vector-length v)) (eq? 'x (vector-ref v 0))))
  (: f (-> (v : (Vectorof Any) where (full? v)) Integer)) (define (f v) (if (full? v) 1 (car '())))
  (: g (-> (Vectorof Any) Integer))
  (define (g v) (if (full? v) (begin (vector-set! v 0 'y) (f v)) 0)) (g (vector 'x)))
(good "and its answer has a name"
  (: empty? (-> (l : (Listof Integer)) (r : Boolean where (or (not r) (= (length l) 0)))))
  (define (empty? l) (let ((answer (null? l))) answer))
  (empty? '())
  #t)
(bad "a test that means something else"
  (: small? (-> (n : Integer) (r : Boolean where (or (and r (< n 3)) (and (not r) (<= 3 n))))))
  (define (small? n) (< n 2))
  (: f (-> Integer Integer))
  (define (f n) (if (small? n) 0 (vector-ref (make-vector n 5) 2)))
  (f 2))

;;; procedures
(bad "precondition is forgotten"
  (: ref0 (-> (v : (Vectorof Integer) where (< 0 (vector-length v))) Integer))
  (define (ref0 v) (vector-ref v 0))
  (: f (-> (-> (Vectorof Integer) Integer) Integer)) (define (f g) (g (vector))) (f ref0))
(good "vector 1"
  (: f (-> (m : (Vectorof Number) where (<= 3 (vector-length m))) Any))
  (define (f m)
    (vector-map (lambda (j) (vector-ref m j))
                (ann #(0 1 2) (Vectorof (j : Natural where (< j 3))))))
  (f #(1 2 3))
  #(1 2 3))
(bad "line, wrong"
  (: f (-> (m : (Vectorof Number) where (<= 3 (vector-length m))) Any))
  (define (f m) (map (lambda (j) (: j (j : Natural where (< j 3))) (vector-ref m j)) '(0 1 3)))
  (f #(1 2 3)))

;;; refused-once
(bad "a test that says yes too often"
  (define-type Digit (i : Integer where (<= 0 i) (< i 10)))
  (: digit? (-> (x : Any) (r : Boolean where (or (not r) (: x Digit)))))
  (define (digit? x) (if (exact-integer? x) (if (<= 0 x 10) #t #f) #f))
  (define (look v) (if (digit? v) (vector-ref (make-vector 10 'here) v) 'nowhere))
  (look 10))
(good "a loop along a table"
  (define-type Place (i : Integer where (<= 0 i 8)))
  (: lines (Listof (List Place Place)))
  (define lines '((0 1) (3 8)))
  (: taken? (-> (board : (Vectorof Boolean) where (= 9 (vector-length board))) Boolean))
  (define (taken? board)
    (let loop ((ls lines))
      (and (pair? ls) (or (vector-ref board (cadr (car ls))) (loop (cdr ls))))))
  (list (taken? (make-vector 9 #t)) (taken? (make-vector 9 #f)))
  (#t #f))
(bad "a loop along a wrong table"
  (define-type Place (i : Integer where (<= 0 i 9)))
  (: lines (Listof (List Place Place)))
  (define lines '((0 1) (3 9)))
  (: taken? (-> (board : (Vectorof Boolean) where (= 9 (vector-length board))) Boolean))
  (define (taken? board)
    (let loop ((ls lines))
      (and (pair? ls) (or (vector-ref board (cadr (car ls))) (loop (cdr ls))))))
  (taken? (make-vector 9 #f)))
(strict "the same thing and nobody looked"
  (: both (-> (x : Any) (y : Any where (eq? x y)) Any))
  (define (both x y) (list x y))
  (both (car '(a . b)) (list 'a)))
(bad "two lists of any length"
  (: last-sum (-> (a : (Listof Integer) where (< 0 (length a))) (Listof Integer) Integer))
  (define (last-sum a b) (vector-ref (list->vector (map + a b)) (- (length a) 1)))
  (last-sum '(1 2) '(3)))
(bad "quotient and remainder of less than nothing"
  (: stars (-> Integer (k : Natural where (> k 0)) String))
  (define (stars n k) (let-values (((q r) (floor/ n k))) (make-string q #\*)))
  (stars -7 2))
(good "buckets"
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
(bad "buckets and the key is the place"
  (define-type Buckets (Vectorof (Listof (Pairof Integer Any))))
  (: regroup (-> Buckets (k : Natural where (> k 0)) Buckets))
  (define (regroup old k)
    (let ((new (make-vector k '())))
      (vector-for-each
        (lambda (bucket) (for-each (lambda (p) (vector-set! new (car p) (list p))) bucket))
        old)
      new))
  (regroup (vector (list (cons 4 'b))) 2))
(strict "a vector that grows too much"
  (define-type (Vec A (n : Integer)) (v : (Vectorof A) where (= (vector-length v) n)))
  (: f (-> (n : Natural) Integer))
  (define (f n)
    (let loop ((i 0) (v (vector)))
      (: v (Vec Integer i))
      (if (= i n) (vector-length v) (loop (+ i 1) (make-vector (+ i 2) 0)))))
  (f 3))
(bad "a test with eqv and another number"
  (: f (-> (x : Any where (eqv? x 5)) Symbol))
  (define (f x) (case x ((5) 'five) (else (car x)))) (f 5.0))

;;; values
(good "numbers too"
  (: around
     (All (A) (-> (v : (Vectorof A)) (i : Natural where (< i (vector-length v))) (Pairof A A))))
  (define (around v i)
    (let-values (((a b) (if (= i 0) (values 0 0) (values (- i 1) i))))
      (cons (vector-ref v a) (vector-ref v b))))
  (list (around (vector 1 2 3) 0) (around (vector 1 2 3) 2))
  ((1 . 1) (2 . 3)))
(bad "numbers too far"
  (: around
     (All (A) (-> (v : (Vectorof A)) (i : Natural where (< i (vector-length v))) (Pairof A A))))
  (define (around v i)
    (let-values (((a b) (if (= i 0) (values 0 0) (values i (+ i 1)))))
      (cons (vector-ref v a) (vector-ref v b))))
  (around (vector 1 2 3) 2))

;;; variables
(refused "a list where a vector is wanted" (vector-for-each (lambda (x) x) '()))

;;; vectors
(good "squares"
  (: squares (-> (n : Natural) (v : (Vectorof Natural) where (= n (vector-length v)))))
  (define (squares n)
    (let ((v (make-vector n 0))) (do ((i 0 (+ i 1))) ((= i n) v) (vector-set! v i (* i i)))))
  (squares 4)
  #(0 1 4 9))
(good "histogram"
  (: histogram (-> (Listof (d : Natural where (< d 10))) (Vectorof Natural)))
  (define (histogram ds)
    (let ((counts (make-vector 10 0)))
      (for-each (lambda (d) (vector-set! counts d (+ 1 (vector-ref counts d)))) ds)
      counts))
  (histogram '(1 2 2))
  #(0 1 2 0 0 0 0 0 0 0))
(bad "a type that mentions it"
  (: f (-> Any))
  (define (f)
    (define v (make-vector 3 0))
    (define-type Index (i : Natural where (< i (vector-length v))))
    (: at (-> Index Any))
    (define (at i) (vector-ref v i))
    (vector-set! v 0 "a")
    (+ 1 (at 2))
    (car 5))
  (f))
(strict "a type that mentions it, again"
  (: f (-> Any))
  (define (f)
    (define v (make-vector 3 0))
    (define-type Index (i : Natural where (< i (vector-length v))))
    (: at (-> Index Any))
    (define (at i) (vector-ref v i))
    (vector-set! v 0 "a")
    (at 2))
  (f))
;;; What these programs found when the library got its conditions

;; Two pairs were known by one name, and so 1 was 2, and nobody could get to the end.
(bad "two pairs that begin with a symbol"
  (let* ((a (cons 'x 1)) (b (cons 'x 2))) (vector-ref (vector 1 2 3) (+ (cdr a) (cdr b)))))
(good "two pairs that begin with a symbol, and in reach"
  (let* ((a (cons 'x 1)) (b (cons 'x 2))) (vector-ref (vector 1 2 3) (+ (cdr a) (cdr b) -1)))
  3)
;; What is written in the program has to be so, and not only its parts.
(bad "a string that is too short"
  (: second-of (-> (s : String where (< 1 (string-length s))) Char))
  (define (second-of s) (string-ref s 1))
  (second-of "a"))
(refused "a vector in a constant that is too short"
  (define-type Row (v : (Vectorof Real) where (< 1 (vector-length v))))
  (: f (-> (Vectorof Row) Integer))
  (define (f v) 1)
  (f '#(#(1 2) #(1))))
(refused "a list in a constant that is too short"
  (define-type Row (l : (Listof Real) where (< 1 (length l))))
  (: f (-> (Vectorof Row) Integer))
  (define (f v) 1)
  (f '#((1 2) (1))))
(good "all are long enough"
  (define-type Digit (n : Natural where (< n 10)))
  (define-type Row (v : (Vectorof Digit) where (< 1 (vector-length v))))
  (: f (-> (Listof Row) (Vectorof Row) Integer))
  (define (f l v) (if (= 0 (vector-length v)) 0 (vector-ref (vector-ref v 0) 1)))
  (f '(#(1 2) #(1 4)) '#(#(1 2 3) #(1 4)))
  2)
;; Each squaring doubles the digits.
(refused "a number that is squared again and again, and in a vector"
  (define (sq x) (* x x))
  (define (a x) (sq (sq (sq (sq (sq x))))))
  (vector-ref (vector 1 2) (a (a (a (a (a (a (a 10)))))))))
;; Numbers in a sum over a list, when nobody has given a type for it.
(good "the sum of what map gives"
  (: size (-> Any Natural))
  (define (size x) (if (list? x) (apply + (map size x)) 1))
  (size '(a (b (c)) d))
  4)
(good "one of two places, taken apart"
  (: around (All (A) (-> (v : (Vectorof A)) (i : Natural where (< i (vector-length v))) (Pairof A A))))
  (define (around v i)
    (let-values (((a b) (if (= i 0) (values 0 0) (values (- i 1) i))))
      (cons (vector-ref v a) (vector-ref v b))))
  (around (vector 1 2 3) 2)
  (2 . 3))

(good "a new vector that can hold anything has a size too"
  (: copy (-> (v : (Vectorof Any)) (r : (Vectorof Any) where (= (vector-length r) (vector-length v)))))
  (define (copy v) (make-vector (vector-length v) 0))
  (vector-ref (copy (vector 1 2)) 1)
  0)
(bad "a new vector that can hold anything, and one too far"
  (: copy (-> (v : (Vectorof Any)) (r : (Vectorof Any) where (= (vector-length r) (vector-length v)))))
  (define (copy v) (make-vector (vector-length v) 0))
  (vector-ref (copy (vector 1 2)) 2))
(good "map, as long as the shorter list"
  (: f (-> (a : (Listof Integer)) (b : (Listof Integer) where (<= (length a) (length b)))
           (r : (Listof Integer) where (= (length r) (length a)))))
  (define (f a b) (map + a b))
  (f '(1 2) '(3 4 5))
  (4 6))
(refused "map, not as long as the longer list"
  (: f (-> (a : (Listof Integer)) (b : (Listof Integer) where (<= (length a) (length b)))
           (r : (Listof Integer) where (= (length r) (length b)))))
  (define (f a b) (map + a b))
  (f '(1 2) '(3 4 5)))
(bad "vector-map, as long as the longer one"
  (define v (vector-map + (vector 1 2 3) (vector 1 2)))
  (vector-ref v 2))
(bad "the greatest common divisor of nothing"
  (: reduced (-> Integer Integer Integer))
  (define (reduced n d) (quotient n (gcd n d)))
  (reduced 0 0))

(good "symbols that are words of the checker itself"
  (define-type (Tagged A) (U (List 'use A) (List 'fn A) (List 'such A) (List 'var A)))
  (: value-of (All (A) (-> (Tagged A) A)))
  (define (value-of t) (cadr t))
  (value-of '(use 5))
  5)

(test-end)
