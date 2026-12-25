;;; Answers to the exercises of the course, PRD/typed/TYPED_DESIGN.md.  Try them yourself first:
;;; most have more than one right answer.  Every program here is checked and run:
;;;   (good name form ... value)     is accepted, and the last expression gives the value
;;;   (bad name form ...)            is refused, and goes wrong when it runs all the same
;;;   (strict name form ...)         is refused, although it runs
;;;   (says "words" form ...)        is refused, and the complaint has these words in it
;;;   (is name expression value)     nothing is checked: the expression gives the value
(import (scheme base) (scheme write) (scheme cxr) (scheme eval) (scheme process-context)
        (patina typed) (patina proof) (patina typed proof))
(include "harness.scm")
(include "files/forty-lines.scm")
(define (is name got expected)
  (set! count (+ count 1))
  (if (not (equal? got expected)) (begin (fails! name "gives ") (write got) (newline))))

;;;; 1. A mistake that waits
;; 1. The empty vector: its middle would be at 0, and it has no element there.
(good "1.1"
  (: middle (-> (v : (Vectorof Integer) where (< 0 (vector-length v))) Integer))
  (define (middle v) (vector-ref v (quotient (vector-length v) 2)))
  (middle (vector 5 6 7))
  6)
(bad "1.1 without a condition"
  (: middle (-> (Vectorof Integer) Integer))
  (define (middle v) (vector-ref v (quotient (vector-length v) 2)))
  (middle (vector)))
;; 2. For instance: one can see that tea is in the list.  The checker knows only that assq gives
;; #f if it finds nothing.
(strict "1.2"
  (define (price-of-tea) (cdr (assq 'tea '((cake . 5) (tea . 3)))))
  (price-of-tea))

;;;; 2. A type is a set of values
;; 1. Only the empty list; no value at all, since nothing can be its cdr; everything.
(good "2.1"
  (: only-the-empty-list (-> (Listof Nothing) '()))
  (define (only-the-empty-list l) l)
  (: everything (-> Any (U Integer Any)))
  (define (everything x) x)
  (only-the-empty-list '())
  ())
(says "nothing fits its type line"
  (: no-value (-> (Pairof Integer Nothing) Nothing))
  (define (no-value p) p))
;; 2. (car e) is an error for a symbol, and the checker finds that before anybody else does.  And
;; an evaluator with variables needs to know what they are.
(says "e can be Symbol and has to be (Pairof Any Any)"
  (define-type Exp (U Integer Symbol (List 'add Exp Exp) (List 'if0 Exp Exp Exp)))
  (: evaluate (-> Exp Integer))
  (define (evaluate e)
    (cond ((exact-integer? e) e)
          ((eq? (car e) 'add) (+ (evaluate (cadr e)) (evaluate (caddr e))))
          (else (if (= 0 (evaluate (cadr e))) (evaluate (caddr e)) (evaluate (cadddr e)))))))
(good "2.2"
  (define-type Exp (U Integer Symbol (List 'add Exp Exp) (List 'if0 Exp Exp Exp)))
  (: evaluate (-> Exp (Listof (Pairof Symbol Integer)) Integer))
  (define (evaluate e known)
    (cond ((exact-integer? e) e)
          ((symbol? e)
           (let ((entry (assq e known)))
             (if entry (cdr entry) (error "I do not know this variable" e))))
          ((eq? (car e) 'add) (+ (evaluate (cadr e) known) (evaluate (caddr e) known)))
          ((= 0 (evaluate (cadr e) known)) (evaluate (caddr e) known))
          (else (evaluate (cadddr e) known))))
  (evaluate '(add x (if0 y 1 2)) '((x . 5) (y . 0)))
  6)
;; 3. SRFI 180 makes a list of pairs from an object, a vector from an array, and the symbol null
;; from null.
(good "2.3"
  (define-type Json (U 'null Boolean Real String (Vectorof Json) (Listof (Pairof Symbol Json))))
  (define pets
    (ann '#("cat" ((name . "Rex") (age . 9) (toys . #("ball" ((color . "red")))))) Json))
  (if (vector? pets) (vector-length pets) 0)
  2)
(says "has to be Json"
  (define-type Json (U 'null Boolean Real String (Vectorof Json) (Listof (Pairof Symbol Json))))
  (ann '#("cat" ((name . "Rex") (age . 9) (toys . #("ball" ((color . red)))))) Json))

;;;; 3. A checker in forty lines
(define (small e)                       ; what the small checker says, and the type
  (let ((out (open-output-string)))
    (parameterize ((current-output-port out)) (write (type-of e (list (cons 'x everything)))))
    (get-output-string out)))
;; 1. They need a pair, and what they give can be everything.  In the second program (car x) was
;; tested, and still it can be everything: `learn` knows variables, and (car x) is none.  And the
;; kind `pair` has no place to write down what is known of the car.
(set! procedures
  (cons (list 'car '(pair) '-> everything) (cons (list 'cdr '(pair) '-> everything) procedures)))
(is "3.1" (small '(if (pair? x) (+ 1 (car x)) 0))
    "(car x) can be (string symbol false true null pair)\n(integer)")
(is "3.1 tested" (small '(if (pair? x) (if (integer? (car x)) (+ 1 (car x)) 0) 0))
    "(car x) can be (string symbol false true null pair)\n(integer)")
;; 2. It would have to know that y and x are the same value.  Then a test of the one says something
;; about the other.  In chapter 4 that is the last line of the table: a name for the value.
(define type-of-the-rest type-of)
(set! type-of
  (lambda (e known)
    (define (is? word) (and (pair? e) (eq? (car e) word)))
    (cond ((is? 'let)
           (let ((y (car (car (cadr e)))) (value (cadr (car (cadr e)))))
             (type-of (caddr e) (cons (cons y (type-of value known)) known))))
          ;; 3.
          ((is? 'begin)
           (let ((x (cadr (cadr e))) (value (caddr (cadr e))))
             (type-of (caddr e) (cons (cons x (type-of value known)) known))))
          (else (type-of-the-rest e known)))))
(is "3.2" (small '(let ((y x)) (if (string? y) (string-length x) 0)))
    "x can be (integer symbol false true null pair)\n(integer)")
;; 3. A procedure can assign the variable while nobody looks.  After (set! x 5) the small checker
;; would take x for an integer until it sees another set!, and in the last line there is none.
(is "3.3" (small '(begin (set! x 5) (+ x 1))) "(integer)")
(bad "3.3 with a procedure"
  (define (f x)
    (define (change!) (set! x "text"))
    (set! x 5)
    (change!)
    (+ x 1))
  (f 0))

;;;; 4. What a test tells
;; 1. Accepted.  One of them is a string.  If it is not x, it is y.
(good "4.1"
  (: size (-> Any Any Integer))
  (define (size x y)
    (if (or (string? x) (string? y)) (if (string? x) (string-length x) (string-length y)) 0))
  (list (size "a" 1) (size 1 "bc") (size 1 2))
  (1 2 0))
;; 2. Yes.  Between the test of x and its use there is no set!, only a call.
;; 3. It says yes to 3 and to 3.0.  So a yes means Integer or Float.  But a no does not mean "no
;; Float", because of 3.5.  It means "not an exact integer", and nothing more.
(good "4.3"
  (: whole? (-> Any Boolean : (U Integer Float) / Integer))
  (define (whole? x) (integer? x))
  (list (whole? 3) (whole? 3.0) (whole? 3.5))
  (#t #t #f))
(says "this can say yes, and I cannot see that then (exact-integer? x)"
  (: whole? (-> Any Boolean : Integer))
  (define (whole? x) (integer? x)))
(says "this can say no, and I cannot see that then (not (: x (U Integer Float)))"
  (: whole? (-> Any Boolean : (U Integer Float)))
  (define (whole? x) (integer? x)))

;;;; 5. Procedures
;; 1. The first: yes, since it promises an integer, and that is a real number.  The second: no,
;; since it needs a string and would get anything.
(good "5.1" ((ann string-length (-> String Real)) "abc") 3)
(bad "5.1 anything" ((ann string-length (-> Any Integer)) 'abc))
;; 2.
(good "5.2"
  (define (compose f g) (lambda (x) (f (g x))))
  (list ((compose string-length symbol->string) 'abc)
        ((compose (lambda (n) (+ n 1)) (lambda (n) (* 2 n))) 5))
  (3 11))
;; 3. The result is Nothing: "if there is an answer, it is one of these", and there are none.
(refused "5.3 it returns"
  (: stop (-> String Nothing))
  (define (stop why) (if (string=? why "") 0 (error why))))
(good "5.3"
  (: stop (-> String Nothing))
  (define (stop why) (error why))
  (: half (-> Integer Rational))
  (define (half n) (if (= n 0) (stop "nothing to halve") (/ n 2)))
  (half 3)
  3/2)

;;;; 6. For every A
;; 1. Two.
(good "6.1"
  (: swap (All (A B) (-> (Pairof A B) (Pairof B A))))
  (define (swap p) (cons (cdr p) (car p)))
  (+ 1 (cdr (swap (cons 5 "five"))))
  6)
;; 2. It has to give back a B, whatever that is, and nobody has given it one.  So it cannot return.
(says "x is A and has to be B"
  (: magic (All (A B) (-> A B)))
  (define (magic x) x))
(good "6.2"
  (: magic (All (A B) (-> A B)))
  (define (magic x) (error "I have no B, only this:" x))
  (if (string? "x") 1 (magic 2))
  1)
;; 3. The text of `both` is read with `list` in the place of f, and `list` takes 1 and "one".
;; Nobody has said anything about other procedures.
(good "6.3"
  (define (both f) (list (f 1) (f "one")))
  (both list)
  ((1) ("one")))
;; 4. A yes of `all?` says something about every element, and a no says nothing.
(good "6.4"
  (: all? (All (A B) (-> (-> A Any : B / Nothing) (l : (Listof A)) Boolean
                         : (: l (Listof B)) / Nothing)))
  (define (all? good? l) (or (null? l) (and (good? (car l)) (all? good? (cdr l)))))
  (: lengths (-> (Listof Any) (Listof Integer)))
  (define (lengths l) (if (all? string? l) (map string-length l) '()))
  (list (lengths '("one" "three")) (lengths '("one" 2)))
  ((3 5) ()))

;;;; 7. Things that change
;; 1. The second and the third.
(says "has to be (Listof (Vectorof Real))"
  (: f (-> (Listof (Vectorof Integer)) (Listof (Vectorof Real))))
  (define (f l) l))
(good "7.1"
  (: f (-> (List (Vectorof Real)) (Listof (Vectorof Real))))
  (define (f l) l)
  (ann '() (Listof (Vectorof Real)))
  ())
;; 2. No.  The arguments are compared the other way round, but there is no way round in which one
;; of these two vectors fits the other.
(says "has to be (-> (Vectorof Real) Integer)"
  (: f (-> (-> (Vectorof Integer) Integer) (-> (Vectorof Real) Integer)))
  (define (f g) g))
(says "has to be (-> (Vectorof Integer) Integer)"
  (: f (-> (-> (Vectorof Real) Integer) (-> (Vectorof Integer) Integer)))
  (define (f g) g))
;; 3. It would promise to work for a vector of strings, and 0 is no string.  Without a type line it
;; works for each vector that may have a 0 in it.  Or the caller says what is to be written.
(says "0 is Integer and has to be A"
  (: clear! (All (A) (-> (Vectorof A) Void)))
  (define (clear! v) (vector-fill! v 0)))
(good "7.3"
  (define (clear! v) (vector-fill! v 0))
  (: fill-up! (All (A) (-> (Vectorof A) A Void)))
  (define (fill-up! v x) (vector-fill! v x))
  (define whole (vector 1 2))
  (define parts (vector 1 1/2))
  (define names (vector "Tom"))
  (clear! whole)
  (clear! parts)
  (fill-up! names "")
  (list whole parts names)
  (#(0 0) #(0 0) #("")))

;;;; 8. Loops
;; 1. For even n.  Two statements were crossed out: i is not Natural any more, since 1 - 2 is less
;; than 0; and the sum of i and the length of `out` is not always n.
(says "I cannot see that (= n (length out))"
  (: squares (-> (n : Natural) (r : (Listof Natural) where (= (length r) n))))
  (define (squares n)
    (let loop ((i n) (out '()))
      (if (= i 0) out (loop (- i 2) (cons (* i i) out))))))
;; 3. Three: #f; then a string or #f; and then nothing is new.
(define-syntax watched
  (syntax-rules ()
    ((_ form ...)
     (let ((out (open-output-string)))
       (forget-program!)
       (watch-loops! #t)
       (parameterize ((current-error-port out)) (check-forms '(form ...)))
       (watch-loops! #f)
       (get-output-string out)))))
(is "8.3"
  (watched
    (: last-string (-> (Listof Any) (U String #f)))
    (define (last-string l)
      (let loop ((l l) (last #f))
        (if (null? l) last (loop (cdr l) (if (string? (car l)) (car l) last))))))
  "round 1: l is (Listof Any); last is #f
round 2: l is (Listof Any); last is (U String #f)
round 3: l is (Listof Any); last is (U String #f)
")

;;;; 9. Sizes
(good "9.1"
  (: first-char (-> (s : String where (< 0 (string-length s))) Char))
  (define (first-char s) (string-ref s 0))
  (first-char "abc")
  #\a)
(good "9.2"
  (define-type (Below (n : Integer)) (i : Integer where (<= 0 i) (< i n)))
  (: swap! (All (A) (-> (v : (Vectorof A)) (Below (vector-length v)) (Below (vector-length v))
                        Void)))
  (define (swap! v i j)
    (let ((x (vector-ref v i)))
      (vector-set! v i (vector-ref v j))
      (vector-set! v j x)))
  (define v (vector 'a 'b 'c))
  (swap! v 0 2)
  v
  #(c b a))
(good "9.3"
  (: take (All (A) (-> (l : (Listof A)) (n : Natural where (<= n (length l)))
                       (r : (Listof A) where (= (length r) n)))))
  (define (take l n) (if (= n 0) '() (cons (car l) (take (cdr l) (- n 1)))))
  (take '(a b c) 2)
  (a b))
;; 4. The first matrix has as many columns as the second has rows: n.
(good "9.4"
  (define-type (Vec A (n : Integer)) (l : (Listof A) where (= (length l) n)))
  (define-type (Matrix (w : Natural) (h : Natural)) (Vec (Vec Integer w) h))
  (: turned (-> (w : Natural) (h : Natural) (Matrix w h) (Matrix h w)))
  (define (turned w h m)
    (if (= w 0) '() (cons (map car m) (turned (- w 1) h (map cdr m)))))
  (: dot (-> (n : Natural) (Vec Integer n) (Vec Integer n) Integer))
  (define (dot n v w) (apply + (map * v w)))
  (: product (-> (w : Natural) (n : Natural) (h : Natural) (Matrix n h) (Matrix w n) (Matrix w h)))
  (define (product w n h a b)
    (let ((columns (turned w n b)))
      (map (lambda (row) (map (lambda (column) (dot n row column)) columns)) a)))
  (product 2 3 1 '((1 2 3)) '((1 0) (0 1) (1 1)))
  ((4 5)))

;;;; 10. How a machine does sums
(define (keep good? l) (apply append (map (lambda (x) (if (good? x) (list x) '())) l)))
(define (factor x sum) (cond ((assq x (cdr sum)) => cdr) (else 0)))
(define (combine m s n t)
  (define others (keep (lambda (x) (not (assq x (cdr s)))) (map car (cdr t))))
  (cons (+ (* m (car s)) (* n (car t)))
        (keep (lambda (p) (not (= 0 (cdr p))))
              (map (lambda (x) (cons x (+ (* m (factor x s)) (* n (factor x t)))))
                   (append (map car (cdr s)) others)))))
;; 3. The lines that are given, and each line that is made.  (The arithmetic says that a new line
;; is made of rounded ones; it can be rounded once more.)
(define (rounded s)
  (if (null? (cdr s)) s
      (let ((d (apply gcd 0 (map cdr (cdr s)))))
        (cons (floor-quotient (car s) d)
              (map (lambda (p) (cons (car p) (quotient (cdr p) d))) (cdr s))))))
(define (impossible? sums) (no-numbers? (map rounded sums)))
(define (no-numbers? sums)
  (define with-unknowns (keep (lambda (s) (pair? (cdr s))) sums))
  (if (null? with-unknowns)
      (pair? (keep (lambda (s) (< (car s) 0)) sums))
      (let ((x (car (cadr (car with-unknowns)))))
        (define (where test) (keep (lambda (s) (test (factor x s) 0)) sums))
        (no-numbers?
         (append (where =)
                 (apply append
                        (map (lambda (s)
                               (map (lambda (t)
                                      (rounded (combine (- (factor x t)) s (factor x s) t)))
                                    (where <)))
                             (where >))))))))
;; 1. The opposite of i < 10 is i - 10 >= 0.  Add n - i - 1 >= 0 and 10 - n >= 0: -1 >= 0.  So yes.
(is "10.1" (impossible? '((0 (i . 1)) (-1 (n . 1) (i . -1)) (10 (n . -1)) (-10 (i . 1)))) #t)
;; 2. In s the factor of x is above 0, and s is taken as often as the factor of x in t says, without
;; its minus.  In t it is below 0, and t is taken as often as the factor of x in s says.  So both
;; are multiplied by something above 0, and nothing turns round.
;; 3. For 2x = 1 the lines that are given have to be rounded.  For x = 2y and x = 2z + 1 those that
;; are made on the way: without x, 2z - 2y + 1 >= 0 is left, and that is z - y >= 0.
(is "10.3" (impossible? '((-1 (x . 2)) (1 (x . -2)))) #t)
(is "10.3 two is possible" (impossible? '((-2 (x . 2)) (2 (x . -2)))) #f)
(is "10.3 even and odd"
    (impossible? '((0 (x . 1) (y . -2)) (0 (y . 2) (x . -1))
                   (-1 (x . 1) (z . -2)) (1 (z . 2) (x . -1))))
    #t)
;; 4. At h x + y.  Now one more column is room for h more elements: h >= 0, times w - x - 1 >= 0.
(good "10.4"
  (: at (All (A) (-> (cells : (Vectorof A)) (w : Natural)
                     (h : Natural where (= (vector-length cells) (* w h)))
                     (x : Natural where (< x w)) (y : Natural where (< y h)) A)))
  (define (at cells w h x y) (vector-ref cells (+ (* h x) y)))
  (at (vector 'a 'b 'c 'd 'e 'f) 3 2 1 1)
  d)
;; 5. 100.  Then 50 * 50 = 2,500, and then 1,250 * 1,250 = 1,562,500.

;;;; 11. What stays true in every round
;; 1. If hi is lo + 1, then mid is lo, and the next round is the same as this one: it goes on for
;; ever.  One would have to promise that the program ends.
(refused "11.1 as long as it is wrong"
  (: search (-> (Vectorof Integer) Integer (U Natural #f)))
  (define (search v x)
    (let loop ((lo 0) (hi (vector-length v)))
      (if (> lo hi) #f
          (let* ((mid (quotient (+ lo hi) 2)) (y (vector-ref v mid)))
            (cond ((= x y) mid) ((< x y) (loop lo mid)) (else (loop mid hi))))))))
;; 2. It is true in every round, since k is i + j.  But if k could be less than that, i could be too
;; large, so it is not enough.  The checker accepts it because it sees k and i + j in one
;; comparison, and then it also tries the other direction.
(is "11.2"
  (has? (watched
          (: merge (-> (a : (Vectorof Real)) (b : (Vectorof Real))
                       (r : (Vectorof Real)
                          where (= (vector-length r) (+ (vector-length a) (vector-length b))))))
          (define (merge a b)
            (let ((r (make-vector (+ (vector-length a) (vector-length b)) 0)))
              (: r (Vectorof Real))
              (let loop ((i 0) (j 0) (k 0))
                (: k (k : Integer where (<= k (+ i j))))
                (cond ((= k (vector-length r)) r)
                      ((or (= j (vector-length b))
                           (and (< i (vector-length a)) (< (vector-ref a i) (vector-ref b j))))
                       (vector-set! r k (vector-ref a i))
                       (loop (+ i 1) j (+ k 1)))
                      (else
                       (vector-set! r k (vector-ref b j))
                       (loop i (+ j 1) (+ k 1))))))))
        "(<= (+ i j) k)")
  #t)
;; 3. No.
(good "11.3"
  (: turn-round! (All (A) (-> (Vectorof A) Void)))
  (define (turn-round! v)
    (let loop ((i 0) (j (- (vector-length v) 1)))
      (if (< i j)
          (let ((x (vector-ref v i)))
            (vector-set! v i (vector-ref v j))
            (vector-set! v j x)
            (loop (+ i 1) (- j 1))))))
  (define v (vector 1 2 3 4 5))
  (turn-round! v)
  v
  #(5 4 3 2 1))
;; 4. Twice the root may be one too low, so try the higher one first.
(good "11.4"
  (: root (-> (n : Natural) (r : Natural where (<= (* r r) n) (< n (* (+ r 1) (+ r 1))))))
  (define (root n)
    (if (= n 0) 0
        (let ((r (+ 1 (* 2 (root (quotient n 4)))))) (if (<= (* r r) n) r (- r 1)))))
  (root 2026)
  45)

;;;; 12. Your own tests in types
;; 1. The type line says that an integer comes out, and not which one.  Since the list is sorted,
;; the least is the first.
(says "I cannot see that (= (car l)"
  (: sorted? (-> (Listof Integer) Boolean))
  (define (sorted? l)
    (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (sorted? (cdr l)))))
  (: least (-> (l : (Listof Integer) where (sorted? l) (pair? l))
               (r : Integer where (= r (car l)))))
  (define (least l) (apply max l)))
;; 2. No.  What is known of (insert x (cdr l)) is what is needed of it.
(good "12.2"
  (: member? (-> Integer (Listof Integer) Boolean))
  (define (member? x l) (and (pair? l) (or (= x (car l)) (member? x (cdr l)))))
  (: insert (-> (x : Integer) (l : (Listof Integer)) (r : (Listof Integer) where (member? x r))))
  (define (insert x l)
    (cond ((null? l) (list x))
          ((<= x (car l)) (cons x l))
          (else (cons (car l) (insert x (cdr l))))))
  (insert 2 '(1 3))
  (1 2 3))
;; 3. The elements of a vector can change, so a test that looks at them is not steady.  One would
;; need vectors that never change, or types that say who writes into them.

;;;; 13. Types that are computed
;; 1. `format` displays whatever it gets, so it does not have to be changed: only `types-in`.  If
;; you forget that, nobody notices.  Then ~s takes anything.
(define (types-in cs)
  (cond ((or (null? cs) (null? (cdr cs))) '())
        ((not (char=? (car cs) #\~)) (types-in (cdr cs)))
        (else (cons (case (cadr cs) ((#\d) 'Integer) ((#\s) 'Symbol) (else 'Any))
                    (types-in (cddr cs))))))
(type-rule! 'format-type
  (lambda (arguments)
    (if (and (pair? arguments) (string? (car arguments)))
        `(-> String ,@(types-in (string->list (car arguments))) String)
        '(-> Nothing Any * String))))
(says "\"tea\" has to be Symbol"
  (believe format (-> Nothing Any * String) by format-type)
  (format "~d cups of ~s" 3 "tea"))
;; 2. If n is not a constant, any of them can be the answer.  Where nobody asks the rule, as in
;; (map pick '(5) '(a)), the line has to say something that is true: it takes nothing.
(type-rule! 'pick-type
  (lambda (arguments)
    (let* ((n (car arguments)) (xs (cdr arguments)) (any (map (lambda (x) 'Any) xs)))
      (if (and (exact-integer? n) (< -1 n (length xs)))
          `(-> Integer ,@any ,(list-ref xs n))
          `(-> (n : Integer where (<= 0 n) (< n ,(length xs))) ,@any (U ,@xs))))))
(define (pick n . xs) (list-ref xs n))
(typed
  (believe pick (-> Nothing Any * Any) by pick-type)
  (define size-of-the-text (string-length (pick 1 'a "text" 3))))
(is "13.2" size-of-the-text 4)
(says "I cannot see that (<= 0 n)"
  (believe pick (-> Nothing Any * Any) by pick-type)
  (: one-of-them (-> Integer (U Symbol String)))
  (define (one-of-them n) (pick n 'a "text")))

(says "pick is (-> Nothing Any * Any) and has to be (-> Natural 'a B)"
  (believe pick (-> Nothing Any * Any) by pick-type)
  (map pick '(5) '(a)))
;; 3. Yes: nothing says that there are as many arguments as the text needs.
(says "and has to be (Pairof Any Any)"
  (: format (-> String Any * String))
  (define (format text . arguments)
    (define out (open-output-string))
    (let next ((cs (string->list text)) (as arguments))
      (cond ((null? cs) (get-output-string out))
            ((and (char=? (car cs) #\~) (pair? (cdr cs)))
             (display (car as) out)
             (next (cddr cs) (cdr as)))
            (else (write-char (car cs) out) (next (cdr cs) as))))))

;;;; 14. When types are programs
(define-syntax said
  (syntax-rules ()
    ((_ command)
     (let ((out (open-output-string)))
       (parameterize ((current-output-port out)) command)
       (get-output-string out)))))
(define-syntax refusal
  (syntax-rules ()
    ((_ command)
     (guard (e ((error-object? e) (error-object-message e))) command "it is accepted"))))
(def (Args (n : Nat)) Type
  (match n (zero Nat) ((succ k) (-> Nat (Args k)))))
(def (add-up (n : Nat)) (-> Nat (Args n))
  (match n (zero (fun (sum) sum)) ((succ k) (fun (sum x) (add-up k (+ sum x))))))
;; 1. (Args 2), which is (-> Nat Nat Nat).  So it takes two more, and with one it is still a
;; procedure.
(is "14.1" (said (check (add-up 2 0))) "(add-up 2 0) : (Args 2)\n")
(is "14.1 two more" (said (reduce (add-up 2 0 5 6))) "11\n")
(example (-> Nat Nat Nat) (add-up 2 0))
(example (-> Nat Nat) (add-up 2 0 5))
(is "14.1 three more" (has? (refusal (example Nat (add-up 2 0 5 6 7))) "example is refused") #t)
;; 2. In the first case m is 0, and `w` has the type (Vec A n).  (+ n 0) is n by computing, and
;; (+ 0 n) is not.  In the second m is (+ k 1), and it is the same there.
(inductive (Vec (A : Type)) (-> Nat Type)
  (Vec.nil (Vec A 0))
  (Vec.cons (forall ((n : Nat)) (-> A (Vec A n) (Vec A (+ n 1))))))
(def (Vec.append (A : Type) (m n : Nat) (v : (Vec A m)) (w : (Vec A n))) (Vec A (+ n m))
  (by (induction v
        (nil (exact w))
        ((cons k x rest ih) (exact (Vec.cons (+ n k) x ih))))))
(is "14.2"
  (said (reduce (Vec.append Nat 1 1 (Vec.cons 0 7 Vec.nil) (Vec.cons 0 8 Vec.nil))))
  "(Vec.cons 1 7 (Vec.cons 0 8 Vec.nil))\n")
(is "14.2 the other way"
  (has? (refusal
          (def (Vec.append2 (A : Type) (m n : Nat) (v : (Vec A m)) (w : (Vec A n))) (Vec A (+ m n))
            (by (induction v
                  (nil (exact w))
                  ((cons k x rest ih) (exact (Vec.cons (+ k n) x ih)))))))
        "refused")
  #t)
;; For the Vec of chapter 9 they are the same sum, and either will do.
(good "14.2 with the Vec of chapter 9"
  (define-type (Vec A (n : Integer)) (l : (Listof A) where (= (length l) n)))
  (: joined (All (A) (-> (m : Natural) (n : Natural) (Vec A m) (Vec A n) (Vec A (+ n m)))))
  (define (joined m n v w) (append v w))
  (: joined-2 (All (A) (-> (m : Natural) (n : Natural) (Vec A m) (Vec A n) (Vec A (+ m n)))))
  (define (joined-2 m n v w)
    (if (null? v) w (cons (car v) (joined-2 (- m 1) n (cdr v) w))))
  (list (joined 2 1 '(a b) '(c)) (joined-2 2 1 '(a b) '(c)))
  ((a b c) (a b c)))

;;;; 15. A proof where the machine gives up
;; 1. The statement is the type line.  (zero (rfl)) is (if (= n 0) 0 ...): for 0 both sides are 0.
;; ih is what the type line promises for (slow (- n 1)).
;; 2. Which of the two is larger.  Then the difference is not negative, and its square is at hand.
(good "15.2"
  (: squares (-> (a : Integer) (b : Integer)
                 (x : Any where (<= (* 2 a b) (+ (* a a) (* b b))))))
  (define (squares a b) (if (< a b) 'the-second-is-larger 'the-first-is))
  (squares 3 5)
  the-second-is-larger)
(says "I cannot see that (<= (* 2 (* a b)) (+ (* a a) (* b b)))"
  (: squares (-> (a : Integer) (b : Integer)
                 (x : Any where (<= (* 2 a b) (+ (* a a) (* b b))))))
  (define (squares a b) 'so-it-is))
;; 3. Two.  The square of 2h is 4 times h h, and the square of 2h + 1 is 4 times (h h + h), and 1.
(good "15.3"
  (: remainder-of-square (-> (n : Natural) (q : Integer)
                             (a : Any where (not (= (* n n) (+ (* 4 q) 2)))
                                            (not (= (* n n) (+ (* 4 q) 3))))))
  (define (remainder-of-square n q)
    (let ((h (quotient n 2))) (if (= n (* 2 h)) 'n-is-even 'n-is-odd)))
  (remainder-of-square 7 0)
  n-is-odd)

;;;; 16. Typed code meets other code
;; 1. At nothing: every value is an A for some A.  For `twice` it is always the outside: once for
;; what its procedure gave, and once for what it gave to the procedure that came out.
(typed (export same twice)
  (: same (All (A) (-> A A)))
  (define (same x) x)
  (: twice (-> (-> Integer Integer) (-> Integer Integer)))
  (define (twice f) (lambda (n) (f (f n)))))
(is "16.1" (same 5) 5)
(is "16.1 a wrong f" (refusal ((twice (lambda (n) (/ n 2))) 6))
    "typed: the result of argument 1 of twice has to be Integer, and it is")
(is "16.1 a wrong argument" (refusal ((twice (lambda (n) (* n 2))) "6"))
    "typed: argument 1 of the result of twice has to be Integer, and it is")
;; 2. 1,000 + 999 + ... + 1 = 500,500, although `first` looks at one.  Export the procedure that has
;; the loop in it.  Then the list crosses the border once.
;; 3. The procedure may do something, such as writing a file, and nobody has asked for that.  And an
;; integer for 0 says nothing about the other numbers.  (It may also fail for 0, or never end.)

;;;; 17. How a checker goes wrong
;; 1. (if (or (string? x) (symbol? x)) (string-length x) 0): no value is a string and a symbol, so
;; nothing is left of x, and then everything is accepted.  A yes means that one of the two was a
;; yes, and nobody knows which: so x is what it can be after the one, or after the other.
(define (learn-from-or how)
  (let ((learn-the-rest learn))
    (set! learn
      (lambda (test yes? known)
        (if (and (pair? test) (eq? (car test) 'or))
            (how (cadr test) (caddr test) yes? known)
            (learn-the-rest test yes? known)))))
  (let ((type-of-the-rest type-of))
    (set! type-of
      (lambda (e known)
        (if (and (pair? e) (eq? (car e) 'or)) '(true false) (type-of-the-rest e known))))))
(define wrong-program '(if (or (string? x) (symbol? x)) (string-length x) 0))
(let ((before learn))
  (learn-from-or (lambda (a b yes? known) (learn b yes? (learn a yes? known))))
  (is "17.1 the wrong way" (small wrong-program) "(integer)")
  (set! learn before))
(learn-from-or
  (lambda (a b yes? known)
    (if yes?
        (let ((x (car (car known)))
              (after-a (learn a #t known)) (after-b (learn b #t (learn a #f known))))
          (cons (cons x (either (cdr (assq x after-a)) (cdr (assq x after-b)))) known))
        (learn b #f (learn a #f known)))))    ; a no means that both were a no
(is "17.1" (small wrong-program) "x can be (symbol)\n(integer)")
;; 2. In gallery.txt.

(finish)
