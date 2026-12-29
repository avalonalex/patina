;; Answers to the exercises of docs/TYPED_LIBRARY.md (#1315).  Try them yourself first: most of them have
;; more than one right answer.  Those of chapter 3, and the first of chapter 17, change the small checker,
;; so they are in forty-lines.scm.
;;
;; (good "name" form ... value)       is accepted, and the last expression gives the value.  With (car 5)
;;                                    at its end it is refused.
;; (bad "name" form ...)              is refused, and goes wrong when it runs all the same.
;; (strict "name" form ...)           is refused, although it runs.
;; (refused "name" form ...)          is refused, and does not run here.
;; (says "name" "words" form ...)     is refused, and the complaint has these words in it.
(import (scheme base) (scheme write) (scheme cxr) (scheme eval) (srfi 64)
        (patina typed) (patina typed check) (patina proof) (patina typed proof))

(define env (environment '(scheme base) '(scheme char) '(scheme cxr) '(patina typed words)))
(define (run forms) (guard (e (#t 'an-error)) (eval (cons 'let (cons '() forms)) env)))
(define (printed forms)
  (let ((out (open-output-string)))
    (parameterize ((current-output-port out)) (check-forms forms))
    (get-output-string out)))
(define (accepted? forms)
  (parameterize ((current-output-port (open-output-string))) (check-forms forms)))
(define (outcome forms)
  (list (cond ((not (accepted? forms)) 'refused) ((end-seen? forms) 'accepted) (else 'end-not-seen))
        (run forms)))
(define (end-seen? forms)               ; the checker is the same everywhere, and that one is slow
  (cond-expand (patina-tree-walker #t) (else (not (accepted? (append forms '((car 5))))))))
(define (the-words words text)          ; the words, if the text has them
  (let ((n (string-length words)))
    (let next ((i 0))
      (cond ((< (string-length text) (+ i n)) text) ((string=? words (substring text i (+ i n))) words)
            (else (next (+ i 1)))))))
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
  (syntax-rules ()
    ((_ name words form ...) (test-equal name words (the-words words (printed '(form ...)))))))

(test-begin "typed-exercises")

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
  (: price-of-tea (-> Integer))
  (define (price-of-tea) (cdr (assq 'tea '((cake . 5) (tea . 3)))))
  (price-of-tea))

;;;; 2. A type is a set of values
;; 1. Only the empty list; no value at all, since nothing can be its cdr; everything.
(good "2.1"
  (: only-the-empty-list (-> (Listof Nothing) '()))
  (define (only-the-empty-list l) l)
  (: no-value (-> (Pairof Integer Nothing) Nothing))
  (define (no-value p) p)
  (: everything (-> Any (U Integer Any)))
  (define (everything x) x)
  (only-the-empty-list '())
  ())
;; 2. (car e) is an error for a symbol, and the checker finds that before anybody else does.  And
;; an evaluator with variables needs to know what they are.
(says "2.2 the complaint" "e can be Symbol and has to be (Pairof Any Any)"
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
(says "2.3 a mistake deep inside" "has to be Json"
  (define-type Json (U 'null Boolean Real String (Vectorof Json) (Listof (Pairof Symbol Json))))
  (ann '#("cat" ((name . "Rex") (age . 9) (toys . #("ball" ((color . red)))))) Json))

;;;; 3. A checker in forty lines
;; 1, 2.  See forty-lines.scm, beside this file.
;; 3. The test (integer? x) stays true for the small checker, whatever the next test does.
(bad "3.3"
  (define (f x) (if (integer? x) (if (begin (set! x "text") #t) (+ x 1) 0) 0))
  (f 5))
;; With procedures there are more of them: one can assign the variable while nobody looks.  After
;; (set! x 5) the small checker would take x for an integer until it sees another set!, and in the last
;; line there is none.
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
(says "4.3 a yes for 3.0" "this can say yes, and I cannot see that x is Integer then"
  (: whole? (-> Any Boolean : Integer))
  (define (whole? x) (integer? x)))
(says "4.3 a no for 3.5" "this can say no, and I cannot see that x is not (U Integer Float) then"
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
(says "6.2 the complaint" "x is A and has to be B"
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
;; What stands behind the colon of an arrow is about the first argument, and so that is the list.
(good "6.4"
  (: all? (All (A B) (-> (Listof A) (-> A Any : B / Nothing) Boolean : (Listof B) / Nothing)))
  (define (all? l good?) (or (null? l) (and (good? (car l)) (all? (cdr l) good?))))
  (: lengths (-> (Listof Any) (Listof Integer)))
  (define (lengths l) (if (all? l string?) (map string-length l) '()))
  (list (lengths '("one" "three")) (lengths '("one" 2)))
  ((3 5) ()))

;;;; 7. Things that change
;; 1. The second and the third.
(says "7.1 the first" "has to be (Listof (Vectorof Real))"
  (: f (-> (Listof (Vectorof Integer)) (Listof (Vectorof Real))))
  (define (f l) l))
(good "7.1"
  (: f (-> (List (Vectorof Real)) (Listof (Vectorof Real))))
  (define (f l) l)
  (ann '() (Listof (Vectorof Real)))
  ())
;; 2. No.  The arguments are compared the other way round, but there is no way round in which one
;; of these two vectors fits the other.
(says "7.2" "has to be (-> (Vectorof Real) Integer)"
  (: f (-> (-> (Vectorof Integer) Integer) (-> (Vectorof Real) Integer)))
  (define (f g) g))
(says "7.2 the other way" "has to be (-> (Vectorof Integer) Integer)"
  (: f (-> (-> (Vectorof Real) Integer) (-> (Vectorof Integer) Integer)))
  (define (f g) g))
;; 3. It would promise to work for a vector of strings, and 0 is no string.  Without a type line it
;; works for each vector that may have a 0 in it.  Or the caller says what is to be written.
(says "7.3 for every A" "0 has to be A"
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
;; 2. Three: #f; then a string or #f; and then nothing is new.  (There are two l here, the list and the
;; variable of the loop, and what is printed does not tell them apart.)
(define-syntax watched
  (syntax-rules ()
    ((_ form ...)
     (let ((out (open-output-string)))
       (watch-loops! #t)
       (parameterize ((current-output-port out)) (check-forms '(form ...)))
       (watch-loops! #f)
       (get-output-string out)))))
(test-equal "8.2"
  (string-append "round 1: l is (Listof Any); last is #f; (= (length l) (length l))\n"
                 "round 2: l is (Listof Any); last is (U #f String); (<= (length l) (length l))\n"
                 "round 3: l is (Listof Any); last is (U #f String); (<= (length l) (length l))\n")
  (watched
    (: last-string (-> (Listof Any) (U String #f)))
    (define (last-string l)
      (let loop ((l l) (last #f))
        (if (null? l) last (loop (cdr l) (if (string? (car l)) (car l) last)))))))

;;;; 9. Sizes
(good "9.1"
  (: first-char (-> (s : String where (< 0 (string-length s))) Char))
  (define (first-char s) (string-ref s 0))
  (first-char "abc")
  #\a)
(good "9.2"
  (: swap! (All (A) (-> (v : (Vectorof A)) (i : Natural where (< i (vector-length v)))
                        (j : Natural where (< j (vector-length v))) Void)))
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
;; 4. If a matrix without rows is turned, there have to be w rows with nothing in them, and it gives none.
;; And the rows of m do not get fewer, they get shorter.  After w rounds there is no first element left.
(says "9.4 how many rows" "it is not so if (= (length '()) 0) and (= w 1)"
  (: turned (-> (w : Natural) (h : Natural)
                (m : (Listof (row : (Listof Integer) where (= (length row) w))) where (= (length m) h))
                (t : (Listof (row : (Listof Integer) where (= (length row) h))) where (= (length t) w))))
  (define (turned w h m)
    (define (first-one row) (car row))
    (define (others row) (cdr row))
    (if (null? m) '() (cons (map first-one m) (turned (- w 1) h (map others m))))))
(bad "9.4 no first element"
  (: turned (-> (w : Natural) (h : Natural)
                (m : (Listof (row : (Listof Integer) where (= (length row) w))) where (= (length m) h))
                (t : (Listof (row : (Listof Integer) where (= (length row) h))) where (= (length t) w))))
  (define (turned w h m)
    (define (first-one row) (car row))
    (define (others row) (cdr row))
    (if (null? m) '() (cons (map first-one m) (turned (- w 1) h (map others m)))))
  (turned 2 3 '((1 2) (3 4) (5 6))))
;; 5. The first matrix has as many columns as the second has rows: n.  It has h rows, and the second
;; one has w columns.
(good "9.5"
  (: turned (-> (w : Natural) (h : Natural)
                (m : (Listof (row : (Listof Integer) where (= (length row) w))) where (= (length m) h))
                (t : (Listof (row : (Listof Integer) where (= (length row) h))) where (= (length t) w))))
  (define (turned w h m)
    (define (first-one row) (car row))
    (define (others row) (cdr row))
    (if (= w 0) '() (cons (map first-one m) (turned (- w 1) h (map others m)))))
  (: dot (-> (v : (Listof Integer)) (w : (Listof Integer) where (= (length w) (length v))) Integer))
  (define (dot v w) (if (null? v) 0 (+ (* (car v) (car w)) (dot (cdr v) (cdr w)))))
  (: product (-> (w : Natural) (n : Natural) (h : Natural)
                 (a : (Listof (row : (Listof Integer) where (= (length row) n))) where (= (length a) h))
                 (b : (Listof (row : (Listof Integer) where (= (length row) w))) where (= (length b) n))
                 (c : (Listof (row : (Listof Integer) where (= (length row) w))) where (= (length c) h))))
  (define (product w n h a b)
    (define columns (turned w n b))
    (map (lambda (row) (map (lambda (column) (dot row column)) columns)) a))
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
(test-equal "10.1" #t (impossible? '((0 (i . 1)) (-1 (n . 1) (i . -1)) (10 (n . -1)) (-10 (i . 1)))))
;; 2. In s the factor of x is above 0, and s is taken as often as the factor of x in t says, without
;; its minus.  In t it is below 0, and t is taken as often as the factor of x in s says.  So both
;; are multiplied by something above 0, and nothing turns round.
;; 3. For 2x = 1 the lines that are given have to be rounded.  For x = 2y and x = 2z + 1 those that
;; are made on the way: without x, 2z - 2y + 1 >= 0 is left, and that is z - y >= 0.
(test-equal "10.3" #t (impossible? '((-1 (x . 2)) (1 (x . -2)))))
(test-equal "10.3 two is possible" #f (impossible? '((-2 (x . 2)) (2 (x . -2)))))
(test-equal "10.3 even and odd" #t
  (impossible? '((0 (x . 1) (y . -2)) (0 (y . 2) (x . -1))
                 (-1 (x . 1) (z . -2)) (1 (z . 2) (x . -1)))))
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
;; 2. It is true in every round, since k is i + j.  But k could be less than that, and then i could be
;; too large.  So it is not enough.
(says "11.2" "it is not so if (= (vector-length a) 1) and (= i 1)"
  (: merge (-> (a : (Vectorof Real)) (b : (Vectorof Real))
               (r : (Vectorof Real) where (= (vector-length r) (+ (vector-length a) (vector-length b))))))
  (define (merge a b)
    (let ((r (make-vector (+ (vector-length a) (vector-length b)) 0)))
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
;; 4. Whether the higher one is too large already.  Or whether the lower one is too small still: that is
;; the same test, written with the lower one.
(good "11.4"
  (: root (-> (n : Natural) (r : Natural where (<= (* r r) n) (< n (* (+ r 1) (+ r 1))))))
  (define (root n)
    (if (= n 0) 0
        (let ((r (+ 1 (* 2 (root (quotient n 4)))))) (if (<= (* r r) n) r (- r 1)))))
  (root 2026)
  45)
(good "11.4 with the lower one"
  (: root (-> (n : Natural) (r : Natural where (<= (* r r) n) (< n (* (+ r 1) (+ r 1))))))
  (define (root n)
    (if (= n 0) 0
        (let ((r (* 2 (root (quotient n 4))))) (if (< n (* (+ r 1) (+ r 1))) r (+ r 1)))))
  (root 2026)
  45)
;; 5. For even n.  Two statements were crossed out: i is not Natural any more, since 1 - 2 is less
;; than 0; and the sum of i and the length of `out` is not always n.
(says "11.5" "I cannot see that (<= n (length out))"
  (: squares (-> (n : Natural) (r : (Listof Natural) where (= (length r) n))))
  (define (squares n)
    (let loop ((i n) (out '()))
      (if (= i 0) out (loop (- i 2) (cons (* i i) out))))))

;;;; 12. Your own tests in types
;; 1. The type line says that an integer comes out, and not which one.  Since the list is sorted,
;; the least is the first.
(says "12.1" "I cannot see that (<= (apply max l) (car l))"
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
(says "13.1" "\"tea\" has to be Symbol"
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
(test-equal "13.2" 4 size-of-the-text)
(says "13.2 which one?" "I cannot see that (<= 0 n)"
  (believe pick (-> Nothing Any * Any) by pick-type)
  (: one-of-them (-> Integer (U Symbol String)))
  (define (one-of-them n) (pick n 'a "text")))

(says "13.2 nobody asks the rule" "pick is (-> Nothing Any * Any) and has to be (-> 5 'a B)"
  (believe pick (-> Nothing Any * Any) by pick-type)
  (map pick '(5) '(a)))
;; 3. Yes: nothing says that there are as many arguments as the text needs.
(says "13.3" "and has to be (Pairof Any Any)"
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
(test-equal "14.1" "(add-up 2 0) : (Args 2)\n" (said (check (add-up 2 0))))
(test-equal "14.1 two more" "11\n" (said (reduce (add-up 2 0 5 6))))
(example (-> Nat Nat Nat) (add-up 2 0))
(example (-> Nat Nat) (add-up 2 0 5))
(test-equal "14.1 three more" "example is refused"
  (the-words "example is refused" (refusal (example Nat (add-up 2 0 5 6 7)))))
;; 2. In the first case m is 0, and `w` has the type (Vec A n).  (+ n 0) is n by computing, and
;; (+ 0 n) is not.  In the second m is (+ k 1), and it is the same there.
(inductive (Vec (A : Type)) (-> Nat Type)
  (Vec.nil (Vec A 0))
  (Vec.cons (forall ((n : Nat)) (-> A (Vec A n) (Vec A (+ n 1))))))
(def (Vec.append (A : Type) (m n : Nat) (v : (Vec A m)) (w : (Vec A n))) (Vec A (+ n m))
  (by (induction v
        (nil (exact w))
        ((cons k x rest ih) (exact (Vec.cons (+ n k) x ih))))))
(test-equal "14.2" "(Vec.cons 1 7 (Vec.cons 0 8 Vec.nil))\n"
  (said (reduce (Vec.append Nat 1 1 (Vec.cons 0 7 Vec.nil) (Vec.cons 0 8 Vec.nil)))))
(test-equal "14.2 the other way" "refused"
  (the-words "refused"
    (refusal
      (def (Vec.append2 (A : Type) (m n : Nat) (v : (Vec A m)) (w : (Vec A n))) (Vec A (+ m n))
        (by (induction v
              (nil (exact w))
              ((cons k x rest ih) (exact (Vec.cons (+ k n) x ih)))))))))
;; For the lists of chapter 9 these are the same sum, and either will do.
(good "14.2 with the lists of chapter 9"
  (: joined (All (A) (-> (v : (Listof A)) (w : (Listof A))
                         (r : (Listof A) where (= (length r) (+ (length w) (length v)))))))
  (define (joined v w) (append v w))
  (: joined-2 (All (A) (-> (v : (Listof A)) (w : (Listof A))
                           (r : (Listof A) where (= (length r) (+ (length v) (length w)))))))
  (define (joined-2 v w) (if (null? v) w (cons (car v) (joined-2 (cdr v) w))))
  (list (joined '(a b) '(c)) (joined-2 '(a b) '(c)))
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
(says "15.2 without a test" "I cannot see that (<= (* 2 b a) (+ (* a a) (* b b)))"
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
(test-equal "16.1" 5 (same 5))
(test-equal "16.1 a wrong f" "typed: the result of argument 1 of twice has to be Integer, and it is"
  (refusal ((twice (lambda (n) (/ n 2))) 6)))
(test-equal "16.1 a wrong argument" "typed: argument 1 of the result of twice has to be Integer, and it is"
  (refusal ((twice (lambda (n) (* n 2))) "6")))
;; 2. 1,000 + 999 + ... + 1 = 500,500, although `first` looks at one.  Export the procedure that has
;; the loop in it.  Then the list crosses the border once.
;; 3. The procedure may do something, such as writing a file, and nobody has asked for that.  And an
;; integer for 0 says nothing about the other numbers.  (It may also fail for 0, or never end.)
(test-end)
