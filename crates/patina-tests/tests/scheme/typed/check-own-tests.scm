;; Tests that a program defines, in the types of `(patina typed)` (#1313): (l where (sorted? l)).
;; See docs/TYPED_LIBRARY.md, chapter 12.  In each program `sorted?` is there before its forms.
;;
;; (good "name" form ... value)    is accepted and gives the value.  With (car 5) at its end it is
;;                                 refused: so the checker does not think that the end is never reached.
;; (bad "name" form ...)           is refused, and an error when it runs.
;; (strict "name" form ...)        is refused, although it runs: what the checker cannot see.
;; (refused "name" form ...)       is refused, and does not run here.
;; (says "name" (line ...) form ...)       what it prints.
(import (scheme base) (scheme write) (scheme cxr) (scheme inexact) (scheme eval) (srfi 64)
        (patina typed check))

(define (with-sorted forms)
  (append '((: sorted? (-> (Listof Integer) Boolean))
            (define (sorted? l)
              (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (sorted? (cdr l))))))
          forms))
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
    ((_ name form ... value) (test-equal name '(accepted value) (outcome (with-sorted '(form ...)))))))
(define-syntax bad
  (syntax-rules () ((_ name form ...) (test-equal name '(refused an-error) (outcome (with-sorted '(form ...)))))))
(define-syntax strict
  (syntax-rules ()
    ((_ name form ...)
     (test-equal name '(refused #t)
       (let ((o (outcome (with-sorted '(form ...))))) (list (car o) (not (eq? 'an-error (cadr o)))))))))
(define-syntax refused
  (syntax-rules () ((_ name form ...) (test-equal name #f (accepted? (with-sorted '(form ...)))))))
(define-syntax says
  (syntax-rules () ((_ name (line ...) form ...) (test-equal name '(line ...) (printed (with-sorted '(form ...)))))))

(test-begin "typed-check-own-tests")

(test-group "a test has said yes"
  (good "or the constant is sorted"
    (: least (-> (l : (Listof Integer) where (sorted? l) (pair? l)) Integer))
    (define (least l) (car l))
    (: least-of (-> (Listof Integer) (U Integer #f)))
    (define (least-of l) (if (and (pair? l) (sorted? l)) (least l) #f))
    (list (least '(1 2 3)) (least-of '(3 1)) (least-of '(3 4)))
    (1 #f 3))
  (says "the constant is not"
    ("in (least '(3 1 2))" "   I cannot see that (sorted? '(3 1 2))")
    (: least (-> (l : (Listof Integer) where (sorted? l) (pair? l)) Integer))
    (define (least l) (car l))
    (least '(3 1 2)))
  (refused "it has said no"
    (: f (-> (l : (Listof Integer) where (sorted? l)) Integer)) (define (f l) 1)
    (: g (-> (Listof Integer) Integer)) (define (g l) (if (sorted? l) 0 (f l))))
  (good "with not"
    (: f (-> (l : (Listof Integer) where (not (sorted? l))) Integer)) (define (f l) (car l))
    (: g (-> (Listof Integer) Integer)) (define (g l) (if (sorted? l) 0 (f l)))
    (list (g '(2 1)) (f '(5 4)))
    (2 5))
  (refused "of another list"
    (: f (-> (l : (Listof Integer) where (sorted? l)) Integer)) (define (f l) 1)
    (: g (-> (Listof Integer) (Listof Integer) Integer)) (define (g l m) (if (sorted? l) (f m) 0)))
  (good "with assert, and with a name"
    (: f (-> (l : (Listof Integer) where (sorted? l)) Integer)) (define (f l) 1)
    (: g (-> (Listof Integer) Integer))
    (define (g l) (let ((ok? (sorted? l))) (cond ((not ok?) 0) (else (f l)))))
    (: h (-> (Listof Integer) Integer)) (define (h l) (assert (sorted? l)) (f l))
    (+ (g '(1 2)) (h '(1)))
    2)
  (good "a type with a name, in lists and vectors"
    (define-type Sorted (l : (Listof Integer) where (sorted? l)))
    (: f (-> (Listof Sorted) Integer)) (define (f l) (length l))
    (: g (-> Sorted Sorted Integer)) (define (g a b) (f (list a b '(1 2))))
    (: h (-> (v : (Vectorof Sorted) where (< 0 (vector-length v))) Sorted)) (define (h v) (vector-ref v 0))
    (: k (-> (Listof (Listof Integer)) (Listof Sorted)))
    (define (k ls) (map (lambda (l) (if (sorted? l) l '())) ls))
    (list (f '((1 2) () (3 3 4))) (g '(1) '()) (h (vector '(1 2) '())) (k '((1 2) (2 1))))
    (3 3 (1 2) ((1 2) ())))
  (refused "one of them is not sorted"
    (define-type Sorted (l : (Listof Integer) where (sorted? l)))
    (: f (-> (Listof Sorted) Integer)) (define (f l) (length l))
    (f '((1 2) () (3 3 1))))
  (refused "nor in a vector"
    (define-type Sorted (l : (Listof Integer) where (sorted? l)))
    (: h (-> (Vectorof Sorted) Integer)) (define (h v) 1)
    (h (vector '(1 2) '(2 1))))
  (refused "nor in a list that is made"
    (define-type Sorted (l : (Listof Integer) where (sorted? l)))
    (: k (-> (Listof (Listof Integer)) (Listof Sorted))) (define (k ls) (map (lambda (l) l) ls))))

(test-group "what a yes means"
  (says "the type of the result says too little"
    ("insert: in (cond ((null? l) (list x)) ((<= x (car l)) (cons x l)) (else ...))"
     "   I cannot see that (sorted? (cons (car l) (insert x (cdr l))))")
    (: insert (-> (x : Integer) (l : (Listof Integer) where (sorted? l)) (r : (Listof Integer) where (sorted? r))))
    (define (insert x l)
      (cond ((null? l) (list x)) ((<= x (car l)) (cons x l)) (else (cons (car l) (insert x (cdr l)))))))
  (good "insertion sort"
    (: insert (-> (x : Integer) (l : (Listof Integer) where (sorted? l))
                  (r : (Pairof Integer (Listof Integer))
                     where (sorted? r) (or (= (car r) x) (and (pair? l) (= (car r) (car l)))))))
    (define (insert x l)
      (cond ((null? l) (list x)) ((<= x (car l)) (cons x l)) (else (cons (car l) (insert x (cdr l))))))
    (: sort (-> (Listof Integer) (r : (Listof Integer) where (sorted? r))))
    (define (sort l) (if (null? l) '() (insert (car l) (sort (cdr l)))))
    (: sort-too (-> (Listof Integer) (r : (Listof Integer) where (sorted? r))))
    (define (sort-too l) (let loop ((l l) (out '())) (if (null? l) out (loop (cdr l) (insert (car l) out)))))
    (list (sort '(3 1 2 1)) (sort-too '(3 1 2 1)))
    ((1 1 2 3) (1 1 2 3)))
  (refused "with > where < should be"
    (: insert (-> (x : Integer) (l : (Listof Integer) where (sorted? l))
                  (r : (Pairof Integer (Listof Integer))
                     where (sorted? r) (or (= (car r) x) (and (pair? l) (= (car r) (car l)))))))
    (define (insert x l)
      (cond ((null? l) (list x)) ((>= x (car l)) (cons x l)) (else (cons (car l) (insert x (cdr l)))))))
  (refused "always in front"
    (: insert (-> (x : Integer) (l : (Listof Integer) where (sorted? l)) (r : (Listof Integer) where (sorted? r))))
    (define (insert x l) (cons x l)))
  (refused "the two are exchanged"
    (: insert (-> (x : Integer) (l : (Listof Integer) where (sorted? l))
                  (r : (Pairof Integer (Listof Integer))
                     where (sorted? r) (or (= (car r) x) (and (pair? l) (= (car r) (car l)))))))
    (define (insert x l)
      (cond ((null? l) (list x)) ((<= x (car l)) (cons x l)) (else (cons x (insert (car l) (cdr l)))))))
  (refused "a loop that only turns the list round"
    (: sort (-> (Listof Integer) (r : (Listof Integer) where (sorted? r))))
    (define (sort l) (let loop ((l l) (out '())) (if (null? l) out (loop (cdr l) (cons (car l) out))))))
  (refused "a sort that gives back its argument"
    (: sort (-> (Listof Integer) (r : (Listof Integer) where (sorted? r)))) (define (sort l) l))
  (refused "one that sorts only the rest"
    (: sort (-> (Listof Integer) (r : (Listof Integer) where (sorted? r))))
    (define (sort l) (if (null? l) '() (cons (car l) (sort (cdr l))))))
  (good "a sorted list, and the wrong one"
    (: sort2 (-> (Listof Integer) (r : (Listof Integer) where (sorted? r)))) (define (sort2 l) '())
    (: sort3 (-> (l : (Listof Integer)) (r : (Listof Integer) where (sorted? r) (= (length r) (length l)))))
    (define (sort3 l) (if (null? l) '() (let ((r (sort3 (cdr l)))) (if (null? r) '(0) (cons (car r) r)))))
    (list (sort2 '(3 1 2)) (sort3 '(3 1 2)))
    (() (0 0 0)))
  (good "the rest of a sorted list"
    (: rest (-> (l : (Listof Integer) where (sorted? l)) (r : (Listof Integer) where (sorted? r))))
    (define (rest l) (if (null? l) l (cdr l)))
    (: third (-> (l : (Listof Integer) where (sorted? l)) (r : (Listof Integer) where (sorted? r))))
    (define (third l) (if (and (pair? l) (pair? (cdr l))) (cddr l) '()))
    (list (rest '(1 2 3)) (third '(1 2 3)))
    ((2 3) (3)))
  (refused "a longer one"
    (: f (-> (l : (Listof Integer) where (sorted? l)) (r : (Listof Integer) where (sorted? r))))
    (define (f l) (if (null? l) l (cons (+ 1 (car l)) l))))
  (good "the first two are in order"
    (: gap (-> (l : (Listof Integer) where (sorted? l)) Natural))
    (define (gap l) (if (and (pair? l) (pair? (cdr l))) (- (cadr l) (car l)) 0))
    (gap '(1 4)) 3)
  (refused "the other way round"
    (: gap (-> (l : (Listof Integer) where (sorted? l)) Natural))
    (define (gap l) (if (and (pair? l) (pair? (cdr l))) (- (car l) (cadr l)) 0)))
  (refused "what a no does not say"
    (: gap (-> (l : (Listof Integer) where (not (sorted? l))) Natural))
    (define (gap l) (if (and (pair? l) (pair? (cdr l))) (- (car l) (cadr l)) 0)))
  (good "a no says that it is not empty"
    (: f (-> (l : (Listof Integer) where (not (sorted? l))) Integer)) (define (f l) (+ (car l) (cadr l)))
    (f '(3 1)) 4)
  (good "x is in the result"
    (: member? (-> Integer (Listof Integer) Boolean))
    (define (member? x l) (and (pair? l) (or (= x (car l)) (member? x (cdr l)))))
    (: insert (-> (x : Integer) (l : (Listof Integer)) (r : (Listof Integer) where (member? x r))))
    (define (insert x l)
      (cond ((null? l) (list x)) ((<= x (car l)) (cons x l)) (else (cons (car l) (insert x (cdr l))))))
    (insert 3 '(1 5)) (1 3 5))
  (refused "and where it is left out, it is not"
    (: member? (-> Integer (Listof Integer) Boolean))
    (define (member? x l) (and (pair? l) (or (= x (car l)) (member? x (cdr l)))))
    (: insert (-> (x : Integer) (l : (Listof Integer)) (r : (Listof Integer) where (member? x r))))
    (define (insert x l)
      (cond ((null? l) (list x)) ((<= x (car l)) l) (else (cons (car l) (insert x (cdr l)))))))
  (good "a natural number that becomes smaller"
    (: triple? (-> Natural Boolean)) (define (triple? n) (cond ((= n 0) #t) ((< n 3) #f) (else (triple? (- n 3)))))
    (: f (-> (n : Natural where (triple? n)) Natural)) (define (f n) (quotient n 3))
    (f 9) 3)
  (refused "that is no multiple of 3"
    (: triple? (-> Natural Boolean)) (define (triple? n) (cond ((= n 0) #t) ((< n 3) #f) (else (triple? (- n 3)))))
    (: f (-> (n : Natural where (triple? n)) Natural)) (define (f n) (quotient n 3))
    (f 10))
  (good "a test that calls others, with a type line and without"
    (: below-ten? (-> Integer Boolean)) (define (below-ten? n) (< n 10))
    (define (above? n k) (< k n))
    (: digit? (-> Integer Boolean)) (define (digit? n) (and (below-ten? n) (above? n -1)))
    (: f (-> (n : Integer where (digit? n)) (r : Integer where (<= 0 r 9)))) (define (f n) n)
    (f 7) 7)
  (refused "what they do not say"
    (: below-ten? (-> Integer Boolean)) (define (below-ten? n) (< n 10))
    (: digit? (-> Integer Boolean)) (define (digit? n) (and (below-ten? n) (< -1 n)))
    (: f (-> (n : Integer where (digit? n)) (r : Integer where (<= 0 r 8)))) (define (f n) n))
  (good "a variable of the program"
    (define limit 10)
    (: small? (-> Integer Boolean)) (define (small? n) (< n limit))
    (: f (-> (n : Integer where (small? n)) (r : Integer where (< r 10)))) (define (f n) n)
    (f 3) 3)
  (good "the fields of a record"
    (: make-span (-> Integer Integer Span))
    (define-record-type Span (make-span from to) span? (from span-from) (to span-to))
    (: right? (-> Span Boolean)) (define (right? s) (<= (span-from s) (span-to s)))
    (: width (-> (s : Span where (right? s)) Natural)) (define (width s) (- (span-to s) (span-from s)))
    (: width-of (-> Span Natural)) (define (width-of s) (if (right? s) (width s) 0))
    (list (width-of (make-span 2 5)) (width-of (make-span 5 2)))
    (3 0))
  (refused "a record that is not right"
    (: make-span (-> Integer Integer Span))
    (define-record-type Span (make-span from to) span? (from span-from) (to span-to))
    (: right? (-> Span Boolean)) (define (right? s) (<= (span-from s) (span-to s)))
    (: width (-> (s : Span where (right? s)) Natural)) (define (width s) (- (span-to s) (span-from s)))
    (width (make-span 5 2))))

(test-group "a test that is not steady"
  (says "it looks into a vector"
    ("start: in (: start (-> (v : (Vectorof Boolean) where (full? v)) Integer))"
     "   I do not see that full? always gives the same answer for the same arguments, so a type cannot speak of it"
     "   this is in the way: (vector-ref v 0)")
    (: full? (-> (Vectorof Boolean) Boolean)) (define (full? v) (and (< 0 (vector-length v)) (vector-ref v 0)))
    (: start (-> (v : (Vectorof Boolean) where (full? v)) Integer)) (define (start v) 1))
  (refused "or into a string"
    (: a? (-> String Boolean)) (define (a? s) (and (< 0 (string-length s)) (char=? #\a (string-ref s 0))))
    (: f (-> (s : String where (a? s)) Integer)) (define (f s) 1))
  (refused "it compares strings"
    (: hi? (-> String Boolean)) (define (hi? s) (string=? s "hi"))
    (: f (-> (s : String where (hi? s)) Integer)) (define (f s) 1))
  (refused "it compares anything"
    (: same? (-> Any Any Boolean)) (define (same? a b) (equal? a b))
    (: f (-> (s : Any where (same? s s)) Integer)) (define (f s) 1))
  (refused "it reads a field that can be changed"
    (: make-door (-> Boolean Door))
    (define-record-type Door (make-door open) door? (open door-open? set-door-open?!))
    (: open? (-> Door Boolean)) (define (open? d) (door-open? d))
    (: f (-> (d : Door where (open? d)) Integer)) (define (f d) 1))
  (refused "it reads a variable that is assigned"
    (: limit Integer) (define limit 10)
    (: small? (-> Integer Boolean)) (define (small? n) (< n limit))
    (: f (-> (n : Integer where (small? n)) Integer)) (define (f n) n)
    (set! limit 5))
  (refused "it calls one that does"
    (: limit Integer) (define limit 10)
    (: small? (-> Integer Boolean)) (define (small? n) (< n limit))
    (: tiny? (-> Integer Boolean)) (define (tiny? n) (and (small? n) (small? (* 2 n))))
    (: f (-> (n : Integer where (tiny? n)) Integer)) (define (f n) n)
    (set! limit 5))
  (says "it is assigned"
    ("f: in (: f (-> (n : Integer where (small? n)) Integer))"
     "   I do not see that small? always gives the same answer for the same arguments, so a type cannot speak of it"
     "   this is in the way: (set! small? ...)")
    (: small? (-> Integer Boolean)) (define (small? n) (< n 10))
    (: f (-> (n : Integer where (small? n)) Integer)) (define (f n) n)
    (set! small? (lambda (n) #t)))
  (refused "one that it calls is"
    (: small? (-> Integer Boolean)) (define (small? n) (< n 10))
    (: tiny? (-> Integer Boolean)) (define (tiny? n) (small? n))
    (: f (-> (n : Integer where (tiny? n)) Integer)) (define (f n) n)
    (set! small? (lambda (n) #t)))
  (refused "it counts how often it is called"
    (: n Integer) (define n 0)
    (: again? (-> Integer Boolean)) (define (again? x) (set! n (+ n 1)) (= n x))
    (: f (-> (x : Integer where (again? x)) Integer)) (define (f x) x))
  (refused "it reads"
    (believe read-char (-> Char))
    (: next? (-> Char Boolean)) (define (next? c) (char=? c (read-char)))
    (: f (-> (c : Char where (next? c)) Integer)) (define (f c) 1))
  (refused "it calls its argument"
    (: ok? (-> (-> Boolean) Boolean)) (define (ok? f) (f))
    (: f (-> (g : (-> Boolean) where (ok? g)) Integer)) (define (f g) 1))
  (refused "with map, or a lambda"
    (: ok? (-> (Listof Integer) Boolean)) (define (ok? l) (pair? (map (lambda (x) x) l)))
    (: f (-> (l : (Listof Integer) where (ok? l)) Integer)) (define (f l) 1))
  (refused "it is only believed"
    (believe ok? (-> Integer Boolean))
    (: f (-> (n : Integer where (ok? n)) Integer)) (define (f n) n))
  (good "a symbol can be compared, and the length of a vector"
    (: side? (-> Symbol Boolean)) (define (side? s) (or (eq? s 'left) (eq? 'right s)))
    (: turn (-> (s : Symbol where (side? s)) Symbol)) (define (turn s) (if (eq? s 'left) 'right 'left))
    (: long? (-> (Vectorof Integer) Boolean)) (define (long? v) (< 2 (vector-length v)))
    (: third (-> (v : (Vectorof Integer) where (long? v)) Integer)) (define (third v) (vector-ref v 2))
    (list (turn 'left) (third (vector 1 2 3)))
    (right 3)))

(test-group "a test that may run for ever"
  (says "it says the opposite of what it says"
    ("nonsense: in (car '())" "   '() has to be (Pairof Any Any)")
    (: liar? (-> Integer Boolean)) (define (liar? n) (not (liar? n)))
    (: nonsense (-> (n : Integer where (liar? n)) Integer)) (define (nonsense n) (car '())))
  (refused "two of them"
    (: a? (-> Integer Boolean)) (define (a? n) (b? n))
    (: b? (-> Integer Boolean)) (define (b? n) (not (a? n)))
    (: nonsense (-> (n : Integer where (a? n)) Integer)) (define (nonsense n) (car '())))
  (refused "with a list that does not become shorter"
    (: a? (-> (Listof Integer) Boolean)) (define (a? l) (if (pair? l) (not (a? l)) #t))
    (: nonsense (-> (l : (Pairof Integer (Listof Integer)) where (a? l)) Integer)) (define (nonsense n) (car '())))
  (refused "with a list that becomes longer"
    (: a? (-> (Listof Integer) Boolean)) (define (a? l) (not (a? (cons 1 l))))
    (: nonsense (-> (l : (Listof Integer) where (a? l)) Integer)) (define (nonsense n) (car '())))
  (refused "with a number that can be below 0"
    (: a? (-> Integer Boolean)) (define (a? n) (if (= n 0) #t (not (a? (- n 1)))))
    (: nonsense (-> (n : Integer where (a? n) (a? (- n 1)) (not (= n 0))) Integer)) (define (nonsense n) (car '())))
  (refused "with one argument at one call and the other at the next"
    (: a? (-> Natural Natural Boolean))
    (define (a? n m) (cond ((= n 0) #t) ((= m 0) (a? (- n 1) (+ m 1))) (else (not (a? (+ n 1) (- m 1))))))
    (: nonsense (-> (n : Natural where (a? n n) (not (= n 0))) Integer)) (define (nonsense n) (car '())))
  (refused "with an error in it"
    (: a? (-> Integer Boolean)) (define (a? n) (error "no" n))
    (: nonsense (-> (n : Integer where (a? n)) Integer)) (define (nonsense n) (car '())))
  (refused "with a division by its argument"
    (: a? (-> Integer Boolean)) (define (a? n) (= 0 (quotient 5 n)))
    (: nonsense (-> (n : Integer where (= n 0) (a? n)) Integer)) (define (nonsense n) (car '())))
  (refused "with a loop inside"
    (: a? (-> Integer Boolean)) (define (a? n) (let loop ((i 0)) (not (loop i))))
    (: nonsense (-> (n : Integer where (a? n)) Integer)) (define (nonsense n) (car '())))
  (refused "with trust"
    (: a? (-> Integer Boolean)) (define (a? n) (trust (car (trust '() (Pairof Any Any))) Boolean))
    (: nonsense (-> (n : Integer where (a? n)) Integer)) (define (nonsense n) (car '())))
  (good "it is still a name with an answer"
    (: zero-at-last? (-> Integer Boolean))
    (define (zero-at-last? n) (or (= n 0) (zero-at-last? (- n 1))))
    (: f (-> (n : Integer where (zero-at-last? n)) Integer)) (define (f n) n)
    (: g (-> Integer Integer)) (define (g n) (if (zero-at-last? n) (f n) 0))
    (g 5) 5)
  (says "but its text is not read"
    ("in (f 5)" "   I cannot see that (zero-at-last? 5)"
     "   I do not see that zero-at-last? always ends, so I do not read what its answer means")
    (: zero-at-last? (-> Integer Boolean))
    (define (zero-at-last? n) (or (= n 0) (zero-at-last? (- n 1))))
    (: f (-> (n : Integer where (zero-at-last? n)) Integer)) (define (f n) n)
    (f 5)))

(test-group "names"
  (says "without a type line"
    ("f: in (: f (-> (n : Integer where (small? n)) Integer))"
     "   a type asks for small? - then it needs a type line, such as (: small? (-> ... Boolean))")
    (define (small? n) #t)
    (: f (-> (n : Integer where (small? n)) Integer)) (define (f n) n))
  (says "its type line asks for itself"
    ("small?: in (: small? (-> (n : Integer where (small? n)) Boolean))"
     "   the type line of small? asks for small? itself")
    (: small? (-> (n : Integer where (small? n)) Boolean)) (define (small? n) (< n 10)))
  (refused "or each for the other"
    (: a? (-> (n : Integer where (b? n)) Boolean)) (define (a? n) (< n 10))
    (: b? (-> (n : Integer where (a? n)) Boolean)) (define (b? n) (< n 10)))
  (good "its type line comes later, and asks for another test"
    (: f (-> (n : Integer where (not-below-0? n) (small? n)) Integer)) (define (f n) n)
    (: small? (-> (n : Integer where (not-below-0? n)) Boolean)) (define (small? n) (< n 10))
    (: not-below-0? (-> Integer Boolean)) (define (not-below-0? n) (<= 0 n))
    (f 3) 3)
  (refused "without what that line asks for"
    (: f (-> (n : Integer where (small? n)) Integer)) (define (f n) n)
    (: small? (-> (n : Integer where (not-below-0? n)) Boolean)) (define (small? n) (< n 10))
    (: not-below-0? (-> Integer Boolean)) (define (not-below-0? n) (<= 0 n)))
  (good "a parameter has the name of a type of the test"
    (define-type Color Integer)
    (: small? (-> Color Boolean)) (define (small? n) (< n 10))
    (: f (-> (Color : String) (n : Integer where (small? n)) (r : Integer where (< r 10)))) (define (f a n) n)
    (f "a" 3) 3)
  (refused "a parameter has the name of the test"
    (: small? (-> Integer Boolean)) (define (small? n) (< n 10))
    (: f (-> (small? : Integer) (n : Integer where (small? n)) Integer)) (define (f a n) n))
  (refused "a definition inside has it"
    (: small? (-> Integer Boolean)) (define (small? n) (< n 10))
    (: f (-> (n : Integer where (small? n)) (r : Integer where (< r 10)))) (define (f n) n)
    (: g (-> Integer Integer)) (define (g n) (define (small? n) #t) (if (small? n) (f n) 0)))
  (refused "one that is defined inside"
    (: g (-> Integer Integer))
    (define (g n) (: small? (-> Integer Boolean)) (define (small? n) #t)
      (: h (-> (n : Integer where (small? n)) Integer)) (define (h n) n)
      (if (small? n) (h n) 0)))
  (refused "an argument of the wrong type"
    (: f (-> (x : Any where (sorted? x)) Integer)) (define (f x) 1))
  (refused "too many arguments"
    (: f (-> (x : (Listof Integer) where (sorted? x x)) Integer)) (define (f x) 1))
  (good "two arguments"
    (: below? (-> Integer (Listof Integer) Boolean))
    (define (below? x l) (or (null? l) (and (<= x (car l)) (below? x (cdr l)))))
    (: f (-> (x : Integer) (l : (Listof Integer) where (below? x l) (pair? l)) Natural))
    (define (f x l) (- (car l) x))
    (f 1 '(3 1 2)) 2)
  (refused "not for this x"
    (: below? (-> Integer (Listof Integer) Boolean))
    (define (below? x l) (or (null? l) (and (<= x (car l)) (below? x (cdr l)))))
    (: f (-> (x : Integer) (l : (Listof Integer) where (below? x l) (pair? l)) Natural))
    (define (f x l) (- (car l) x))
    (f 2 '(3 1 2)))
  (good "a second name"
    (: small? (-> Integer Boolean)) (define (small? n) (< n 10))
    (define little? small?)
    (: f (-> (n : Integer where (little? n)) (r : Integer where (< r 10)))) (define (f n) n)
    (: g (-> Integer Integer)) (define (g n) (cond ((little? n) (f n)) ((small? n) (f n)) (else 0)))
    (g 5) 5)
  (refused "two that are defined by each other"
    (define a? b?) (define b? a?)
    (: f (-> (n : Integer where (a? n)) Integer)) (define (f n) n))
  (good "for all types"
    (: two? (All (A) (-> (Listof A) Boolean))) (define (two? l) (and (pair? l) (pair? (cdr l))))
    (: second (All (A) (-> (l : (Listof A) where (two? l)) A))) (define (second l) (cadr l))
    (second '(a b)) b))

(test-group "tests of standard Scheme"
  (good "of which only the answer is known"
    (: half (-> (n : Integer where (even? n)) Integer)) (define (half n) (quotient n 2))
    (: f (-> Integer Integer)) (define (f n) (if (even? n) (half n) 0))
    (: letter (-> (c : Char where (char-alphabetic? c)) Integer)) (define (letter c) (char->integer (char-upcase c)))
    (: g (-> Char Integer)) (define (g c) (if (char-alphabetic? c) (letter c) 0))
    (list (f 4) (f 5) (g #\a) (g #\1))
    (2 0 65 0))
  (refused "it has said no"
    (: half (-> (n : Integer where (even? n)) Integer)) (define (half n) (quotient n 2))
    (: f (-> Integer Integer)) (define (f n) (if (odd? n) (half n) 0)))
  (good "numbers that need not be whole"
    (: f (-> (x : Any where (real? x) (< x 5)) Real)) (define (f x) (+ x 1))
    (: g (-> Real Real)) (define (g x) (if (> 5 x) (f x) 0))
    (list (g 1/2) (g 7)) (3/2 0))
  (refused "and could be the other way round"
    (: f (-> (x : Real where (< x 5)) Real)) (define (f x) (+ x 1))
    (: g (-> Real Real)) (define (g x) (if (<= x 5) (f x) 0)))
  (refused "+nan.0 is not below, and not above"
    (: f (-> (x : Real where (<= 5 x)) Real)) (define (f x) (+ x 1))
    (: g (-> Real Real)) (define (g x) (if (< x 5) 0 (f x))))
  (refused "of what is no number"
    (: f (-> (x : Any where (< x 5)) Integer)) (define (f x) 1))
  (good "a condition with if"
    (: f (-> (n : Integer) (m : Integer where (if (= n 0) (= m 0) (> m n))) Natural)) (define (f n m) (- m n))
    (list (f 0 0) (f 1 2)) (0 1))
  (refused "that is not so"
    (: f (-> (n : Integer) (m : Integer where (if (= n 0) (= m 0) (> m n))) Natural)) (define (f n m) (- m n))
    (f 0 1)))

(test-group "a loop over something that has passed a test"
  (good "it stays so"
    (: least (-> (l : (Listof Integer) where (sorted? l) (pair? l)) Integer)) (define (least l) (car l))
    (: sum (-> (l : (Listof Integer) where (sorted? l)) Integer))
    (define (sum l) (let loop ((m l) (o 0)) (if (null? m) o (loop (cdr m) (+ o (least m))))))
    (sum '(1 2 3)) 6)
  (good "and the test says something of each element"
    (: digits? (-> (Listof Integer) Boolean))
    (define (digits? l) (or (null? l) (and (<= 0 (car l) 9) (digits? (cdr l)))))
    (: sum (-> (l : (Listof Integer) where (digits? l)) Natural))
    (define (sum l) (let loop ((m l) (o 0)) (if (pair? m) (loop (cdr m) (+ o (car m))) o)))
    (: count (-> (l : (Listof Integer) where (digits? l)) (Vectorof Integer)))
    (define (count l)
      (define v (make-vector 10 0))
      (let loop ((m l))
        (: m (l : (Listof Integer) where (digits? l)))
        (if (pair? m) (begin (vector-set! v (car m) (+ 1 (vector-ref v (car m)))) (loop (cdr m)))))
      v)
    (list (sum '(1 2 3)) (count '(1 2 1))) (6 #(0 2 1 0 0 0 0 0 0 0)))
  (bad "with other elements"
    (: digits? (-> (Listof Integer) Boolean))
    (define (digits? l) (or (null? l) (and (<= 0 (car l) 10) (digits? (cdr l)))))
    (: count (-> (l : (Listof Integer) where (digits? l)) (Vectorof Integer)))
    (define (count l)
      (define v (make-vector 10 0))
      (let loop ((m l))
        (if (pair? m) (begin (vector-set! v (car m) (+ 1 (vector-ref v (car m)))) (loop (cdr m)))))
      v)
    (count '(1 10)))
  (good "the test is called by the one in the type"
    (: bits? (-> (Listof Integer) Boolean)) (define (bits? l) (or (null? l) (and (<= 0 (car l) 1) (bits? (cdr l)))))
    (: some-bits? (-> (Listof Integer) Boolean)) (define (some-bits? l) (and (pair? l) (bits? l)))
    (: sum (-> (l : (Listof Integer) where (some-bits? l)) Integer))
    (define (sum l) (let loop ((m l) (o 0)) (if (null? m) o (loop (cdr m) (+ o (vector-ref (vector 5 6) (car m)))))))
    (sum '(1 0 1)) 17)
  (bad "something else is put in front"
    (: least (-> (l : (Listof Integer) where (sorted? l) (pair? l)) Integer))
    (define (least l) (if (sorted? l) (car l) (car '())))
    (: sum (-> (l : (Listof Integer) where (sorted? l)) Integer))
    (define (sum l)
      (let loop ((m l) (o 0) (n 0)) (if (or (null? m) (< 5 n)) o (loop (cons 7 m) (+ o (least m)) (+ n 1)))))
    (sum '(1 2 3))))

(test-group "a test that takes any number of arguments"
  (says "nothing is known of its answer"
    ("in (f 1)" "   I cannot see that (some? 1)")
    (: some? (-> Integer Boolean)) (define (some? . xs) (pair? xs))
    (: f (-> (x : Integer where (some? x)) Integer)) (define (f x) 1) (f 1))
  (says "one and more"
    ("in (f 1)" "   I cannot see that (some? 1)")
    (: some? (-> Integer Boolean)) (define (some? x . xs) (null? xs))
    (: f (-> (x : Integer where (some? x)) Integer)) (define (f x) 1) (f 1))
  (good "and what comes later is as it was"
    (: k (-> Integer Integer)) (define (k n) (+ n 3)) (k 3) 6))

;; `cdr` can be a procedure of the program, and then a list is not shorter by it (#1314).
(test-group "a part, by its name"
  (bad "cdr"
    (define (cdr x) x)
    (: liar? (-> (Listof Integer) Boolean))
    (define (liar? x) (if (null? x) #t (not (liar? (cdr x)))))
    (: t (-> (l : (Listof Integer) where (pair? l) (or (liar? l) (not (liar? l)))) (r : Any where (not (liar? l)))))
    (define (t l) 0)
    (: f (-> (Listof Integer) Integer))
    (define (f l) (if (pair? l) (begin (t l) (string-length 5)) 0))
    (f '(1)))
  (bad "caddr"
    (define (caddr x) x)
    (: liar? (-> (Listof Integer) Boolean))
    (define (liar? x) (if (null? x) #t (not (liar? (caddr x)))))
    (: t (-> (l : (Listof Integer) where (pair? l) (or (liar? l) (not (liar? l)))) (r : Any where (not (liar? l)))))
    (define (t l) 0)
    (: f (-> (Listof Integer) Integer))
    (define (f l) (if (pair? l) (begin (t l) (string-length 5)) 0))
    (f '(1)))
  (bad "-"
    (define (- x y) x)
    (: liar? (-> Natural Boolean)) (define (liar? n) (if (= n 0) #t (not (liar? (- n 1)))))
    (: t (-> (n : Natural where (< 0 n) (or (liar? n) (not (liar? n)))) (r : Any where (not (liar? n))))) (define (t n) 0)
    (: f (-> Natural Integer)) (define (f n) (if (< 0 n) (begin (t n) (string-length 5)) 0))
    (f 1)))

;; A list can contain itself, if it comes from `read` or from outside.  Then a test that goes down the
;; cdr of just anything does not end, and says nothing (#1314, #1470).
(test-group "a list that contains itself"
  (says "the cdr of anything"
    ("in (f 5 6)" "   I cannot see that (turns? 6)" "   I do not see that turns? always ends, so I do not read what its answer means")
    (: turns? (-> Any Boolean)) (define (turns? x) (if (pair? x) (not (turns? (cdr x))) #t))
    (: f (-> Any (y : Any where (turns? y)) Any)) (define (f x y) 1) (f 5 6))
  (says "the first of a list of anything"
    ("in (f '())" "   I cannot see that (deep? '())" "   I do not see that deep? always ends, so I do not read what its answer means")
    (: deep? (-> (Listof Any) Boolean))
    (define (deep? x) (if (and (pair? x) (list? (car x))) (not (deep? (car x))) #t))
    (: f (-> (y : (Listof Any) where (deep? y)) Any)) (define (f y) 1) (f '()))
  (good "a list has an end"
    (: even-many? (-> (Listof Any) Boolean)) (define (even-many? x) (if (pair? x) (not (even-many? (cdr x))) #t))
    (: f (-> (y : (Listof Any) where (even-many? y)) Any)) (define (f y) 1) (f '()) 1)
  (good "and so has a tree"
    (define-type Tree (U Integer (Pairof Tree Tree)))
    (: left-even? (-> Tree Boolean)) (define (left-even? t) (if (pair? t) (not (left-even? (car t))) #t))
    (: f (-> (t : Tree where (left-even? t)) Integer)) (define (f t) (if (pair? t) (if (left-even? (car t)) (vector-ref (vector) 0) 7) 8))
    (list (f 5) (f '((1 . 2) . 3))) (8 7))
  (bad "read"
    (: turns? (-> Any Boolean))
    (define (turns? x) (if (pair? x) (not (turns? (cdr x))) #t))
    (: f (-> (x : (Pairof Any Any)) (y : Any where (if (turns? y) (not (turns? x)) (turns? x))) Any))
    (define (f x y) (if (eqv? y x) (car '()) 1))
    (define x (read (open-input-string "#0=(a . #0#)")))
    (if (pair? x) (f x (cdr x)) 2)))

;; A test can speak of variables that have not been looked at yet (#1314, #1485).
(test-group "a test about vectors that are not there yet"
  (bad "the vectors first" (define small (vector 1)) (define big (vector 1 2 3))
       (: between? (-> Integer Boolean)) (define (between? x) (< (vector-length small) x (vector-length big)))
       (: f (-> (x : Integer where (between? x)) Integer)) (define (f x) x)
       (: g (-> Integer Any)) (define (g x) (if (between? x) (car '()) 1)) (g 2))
  (bad "the test first" (: between? (-> Integer Boolean)) (define (between? x) (< (vector-length small) x (vector-length big)))
       (: f (-> (x : Integer where (between? x)) Integer)) (define (f x) x)
       (define small (vector 1)) (define big (vector 1 2 3))
       (: g (-> Integer Any)) (define (g x) (if (between? x) (car '()) 1)) (g 2))
  (good "and a right one" (define small (vector 1)) (define big (vector 1 2 3))
        (: between? (-> Integer Boolean)) (define (between? x) (< (vector-length small) x (vector-length big)))
        (: f (-> (x : Integer where (between? x)) Integer)) (define (f x) x)
        (: g (-> Integer Integer)) (define (g x) (if (between? x) (f x) 1)) (g 2) 2))

;; What is known of a part is known of the pair.  That took four times as long at each level (#1500).
(test-group "a pair with the same part twice"
  (good "twelve levels"
        (: small? (-> Integer Boolean)) (define (small? n) (< n 10))
        (: f (-> (n : Integer where (small? n)) Integer)) (define (f n) n)
        (define (two x) (cons x x))
        (let next ((x (two (two (two (two (two (two (two (two (two (two (two (two 1)))))))))))))
                   (n 0))
          (if (pair? x) (next (car x) (+ n 1)) n))
        12))

;; What stands in a vector of a template is code (#1502).
(test-group "a test that reads what somebody assigns in a vector"
  (bad "it is not steady" (: limit Integer) (define limit 10)
       (: small? (-> Integer Boolean)) (define (small? n) (< n limit))
       (: f (-> (n : Integer where (small? n)) Integer)) (define (f n) (if (small? n) 1 (car '())))
       (: g (-> Integer Integer))
       (define (g n) (if (small? n) (begin `#(,(set! limit 5)) (f n)) 0))
       (g 7)))

;; What is known after two branches that both go wrong is said of the elements of the list, too (#1501).
(test-group "a list, after two branches that go wrong"
  (says "nothing more to say"
        ("g: in (vector-set! it 0 1)"
         "   it is Real and has to be (Vectorof 1)"
         "   this is what it does for (g (ann 1/2 Real))"
         "g: in (vector-set! it 0 2)"
         "   it is Real and has to be (Vectorof 2)"
         "   this is what it does for (g (ann 1/2 Real))")
        (: small? (-> Integer Boolean)) (define (small? n) (< n 10))
        (: f (-> (n : Integer where (small? n)) Integer)) (define (f n) n)
        (define (g it) (if (> it 0) (vector-set! it 0 1) (vector-set! it 0 2)) (list it 1))
        (g (ann 1/2 Real))))

;; Only a program with a test in its types follows the parts of a pair.  Another program with one
;; changes nothing (#1501).
(test-group "one program after the other"
  (define at '((: at (-> (v : (Vectorof Integer)) (i : Natural where (< i (vector-length v))) Integer))
               (define (at v i) (let ((p (cons i v))) (vector-ref (cdr p) (car p))))))
  (define asks '((: small? (-> Integer Boolean)) (define (small? n) (< n 10))
                 (: f (-> (n : Integer where (small? n)) Integer)) (define (f n) n)))
  (define refused (append asks '((car 5))))
  (test-equal "each for itself" '(#f #t #f #f #f #t)
    (map accepted? (list at asks at refused at (append asks at)))))

;; Right programs that were refused until #1452.
(test-group "a test that no type asks for"
  (good "what its yes means helps all the same"
        (: digits? (-> (Listof Integer) Boolean))
        (define (digits? l) (or (null? l) (and (<= 0 (car l) 9) (digits? (cdr l)))))
        (: f (-> (Listof Integer) Integer))
        (define (f l) (if (and (digits? l) (pair? l)) (vector-ref (make-vector 10 1) (car l)) 0))
        (list (f '(1 2)) (f '(10)))
        (1 0))
  (bad "but not more than it says"
       (: digits? (-> (Listof Integer) Boolean))
       (define (digits? l) (or (null? l) (and (<= 0 (car l) 10) (digits? (cdr l)))))
       (: f (-> (Listof Integer) Integer))
       (define (f l) (if (and (digits? l) (pair? l)) (vector-ref (make-vector 10 1) (car l)) 0))
       (f '(10)))
  (says "and the complaints are the shorter list"
        ("in (car 5)" "   5 has to be (Pairof Any Any)")
        (: digit? (-> Integer Boolean)) (define (digit? n) (<= 0 n 9))
        (: f (-> Integer Integer)) (define (f n) (if (digit? n) (vector-ref (make-vector 10 1) n) 0))
        (car 5)))
(test-group "a procedure with a condition, given to another"
  (good "map" (: digit? (-> Integer Boolean)) (define (digit? n) (and (<= 0 n) (< n 5)))
        (: pick (-> (n : Integer where (digit? n)) Integer)) (define (pick n) (vector-ref (make-vector 5 n) n))
        (map pick '(1 2 0))
        (1 2 0))
  (bad "one of them is too large" (: digit? (-> Integer Boolean)) (define (digit? n) (and (<= 0 n) (< n 5)))
       (: pick (-> (n : Integer where (digit? n)) Integer)) (define (pick n) (vector-ref (make-vector 5 n) n))
       (map pick '(1 2 5))))
(test-group "which comparisons are steady"
  (good "memq with symbols"
        (: apart? (-> (Listof Symbol) Boolean))
        (define (apart? l) (or (null? l) (and (not (memq (car l) (cdr l))) (apart? (cdr l)))))
        (: f (-> (l : (Listof Symbol) where (apart? l)) Integer)) (define (f l) (length l))
        (: g (-> (Listof Symbol) Integer)) (define (g l) (if (apart? l) (f l) 0))
        (list (f '()) (f '(a b)) (g '(a b a)))
        (0 2 0))
  (refused "memq with lists" (: apart? (-> (Listof (Listof Integer)) Boolean))
           (define (apart? l) (or (null? l) (and (not (memq (car l) (cdr l))) (apart? (cdr l)))))
           (: f (-> (l : (Listof (Listof Integer)) where (apart? l)) Integer)) (define (f l) (length l)))
  (refused "memq with numbers" (: apart? (-> (Listof Integer) Boolean))
           (define (apart? l) (or (null? l) (and (not (memq (car l) (cdr l))) (apart? (cdr l)))))
           (: f (-> (l : (Listof Integer) where (apart? l)) Integer)) (define (f l) (length l)))
  (refused "member with strings, which can change" (: apart? (-> (Listof String) Boolean))
           (define (apart? l) (or (null? l) (and (not (member (car l) (cdr l))) (apart? (cdr l)))))
           (: f (-> (l : (Listof String) where (apart? l)) Integer)) (define (f l) (length l))))
(test-group "a division in a test comes to an end"
  (good "what its yes says besides" (: divides? (-> Integer Integer Boolean))
        (define (divides? d n) (and (< 0 d) (= 0 (modulo n d))))
        (: odd-one? (-> Integer Boolean)) (define (odd-one? n) (and (< 1 n) (not (divides? 2 n))))
        (: f (-> (n : Integer where (odd-one? n)) (r : Integer where (< 1 r)))) (define (f n) n)
        (f 3)
        3)
  (bad "and no more" (: divides? (-> Integer Integer Boolean))
       (define (divides? d n) (and (< 0 d) (= 0 (modulo n d))))
       (: f (-> (n : Integer where (divides? 2 n)) Integer)) (define (f n) (if (< n 0) (car '()) n))
       (f -2)))
(define-syntax with-digits
  (syntax-rules () ((_ kind name form ...)
                    (kind name (: digits? (-> (Listof Integer) Boolean))
                          (define (digits? l) (or (null? l) (and (<= 0 (car l) 9) (digits? (cdr l)))))
                          form ...))))
(test-group "both branches have passed the test"
  (with-digits good "a loop that ends in one of two ways"
    (: f (-> (l : (Listof Integer) where (digits? l)) (r : (Listof Integer) where (digits? r))))
    (define (f l) (let loop ((a l)) (cond ((null? a) a) ((= 2 (car a)) a) (else (loop (cdr a))))))
    (list (f '(1 2)) (f '(1)))
    ((2) ()))
  (with-digits good "a list that grows in one of them"
    (: f (-> (l : (Listof Integer) where (digits? l)) Boolean (r : (Listof Integer) where (digits? r))))
    (define (f l ok) (let loop ((a l) (b '())) (if (null? a) b (loop (cdr a) (if ok (cons (car a) b) b)))))
    (f '(1 2) #t)
    (2 1))
  (with-digits good "the argument of a loop is an if"
    (: f (-> (l : (Listof Integer) where (digits? l)) (r : (Listof Integer) where (digits? r))))
    (define (f l) (let loop ((a l)) (if (and (pair? a) (= 1 (car a))) (loop (if (pair? a) (cdr a) a)) a)))
    (f '(1 2))
    (2))
  (with-digits bad "only the first has"
    (: use (-> (l : (Listof Integer) where (digits? l)) Integer))
    (define (use l) (if (pair? l) (vector-ref (make-vector 10 1) (car l)) 0))
    (: f (-> (Listof Integer) Boolean Integer)) (define (f l ok) (use (if ok '(1) l)))
    (f '(10) #f))
  (with-digits bad "only the second has"
    (: use (-> (l : (Listof Integer) where (digits? l)) Integer))
    (define (use l) (if (pair? l) (vector-ref (make-vector 10 1) (car l)) 0))
    (: f (-> (Listof Integer) Boolean Integer)) (define (f l ok) (use (if ok l '(1))))
    (f '(10) #t))
  (with-digits bad "what grows is no digit"
    (: use (-> (l : (Listof Integer) where (digits? l)) Integer))
    (define (use l) (if (pair? l) (vector-ref (make-vector 10 1) (car l)) 0))
    (: f (-> (l : (Listof Integer) where (digits? l)) Integer))
    (define (f l) (use (let loop ((a l) (b '())) (if (null? a) b (loop (cdr a) (if (= 1 (car a)) (cons 10 b) b))))))
    (f '(1))))
(define-syntax asks-for                 ; (asks-for kind name (type ...) (test ...) argument [value])
  (syntax-rules ()
    ((_ kind name (type ...) (parameter ...) body (argument ...) . value)
     (kind name (: ok? (-> type ... Boolean)) (define (ok? parameter ...) body)
           (: f (-> (parameter : type) ... (z : Integer where (ok? parameter ...)) Integer))
           (define (f parameter ... z) (if (ok? parameter ...) 1 (car '())))
           (f argument ... 0) . value))))
(test-group "a test that goes down the numbers is not followed to the bottom"     ; #1550
  (says "for a number that nobody knows"
    ("g: in (define (g x) x)" "   I cannot see that (third? x)")
    (: third? (-> Natural Boolean)) (define (third? x) (cond ((< x 3) (= x 0)) (else (third? (- x 3)))))
    (: small? (-> Natural Boolean)) (define (small? x) (cond ((< x 2) (= x 1)) (else (small? (- x 1)))))
    (: g (-> (x : Natural where (small? x)) (r : Natural where (third? r)))) (define (g x) x))
  (says "and what it says of x is not followed to x - 1, x - 2 and so on"
    ("k: in (vector-ref (make-vector 6 1) (- x 1))"
     "   I cannot see that (<= x (vector-length (make-vector 6 1)))"
     "   it is not so if (= (vector-length (make-vector 6 1)) 6) and (= x 7)")
    (: zero-at-last? (-> Natural Boolean))
    (define (zero-at-last? x) (cond ((< x 2) (< x 1)) (else (zero-at-last? (- x 1)))))
    (: h (-> (x : Natural where (zero-at-last? x)) Integer)) (define (h x) 1)
    (: k (-> Natural Integer))
    (define (k x) (if (and (<= 0 (- x 1)) (zero-at-last? x)) (vector-ref (make-vector 6 1) (- x 1)) 0)))
  (good "but for one that stands there"
    (: third? (-> Natural Boolean)) (define (third? x) (cond ((< x 3) (= x 0)) (else (third? (- x 3)))))
    (: g (-> (x : Natural where (third? x)) Natural)) (define (g x) x)
    (g 9)
    9))
(test-group "what a test says to a constant"
  (asks-for good "case" (Integer Integer) (m d)
    (and (<= 1 m 12) (<= 1 d (case m ((2) 29) ((4 6 9 11) 30) (else 31)))) (12 31) 1)
  (asks-for bad "case, and no" (Integer Integer) (m d)
    (and (<= 1 m 12) (<= 1 d (case m ((2) 29) ((4 6 9 11) 30) (else 31)))) (11 31))
  (asks-for good "memv" ((Listof Integer)) (l) (or (null? l) (and (not (memv (car l) (cdr l))) (ok? (cdr l))))
    ('(1 2 3)) 1)
  (asks-for bad "memv, and no" ((Listof Integer)) (l) (or (null? l) (and (not (memv (car l) (cdr l))) (ok? (cdr l))))
    ('(1 2 1)))
  (asks-for good "member" (Symbol) (s) (if (member s '(mo tu we)) #t #f) ('mo) 1)
  (asks-for bad "member, and no" (Symbol) (s) (if (member s '(mo tu we)) #t #f) ('su))
  (asks-for good "assq" (Symbol) (s) (let ((p (assq s '((a . 1) (b . 2))))) (and p (= 2 (cdr p)))) ('b) 1)
  (asks-for bad "assq, and no" (Symbol) (s) (let ((p (assq s '((a . 1) (b . 2))))) (and p (= 2 (cdr p)))) ('a))
  (asks-for good "cond, let* and a definition" (Integer) (n)
    (let* ((a (+ n 1)) (b (* a a))) (define c (- b 1)) (cond ((< c 0) #f) ((= c 8) #t) (else (= 0 (modulo c 3)))))
    (2) 1)
  (asks-for bad "cond, let* and a definition, and no" (Integer) (n)
    (let* ((a (+ n 1)) (b (* a a))) (define c (- b 1)) (cond ((< c 0) #f) ((= c 8) #t) (else (= 0 (modulo c 5)))))
    (4))
  (good "a long list" (: up? (-> (Listof Integer) Boolean))
        (define (up? l) (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (up? (cdr l)))))
        (: f (-> (l : (Listof Integer) where (up? l)) Integer)) (define (f l) (if (up? l) (length l) (car '())))
        (f '(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20))
        20)
  (bad "a long list, and no" (: up? (-> (Listof Integer) Boolean))
       (define (up? l) (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (up? (cdr l)))))
       (: f (-> (l : (Listof Integer) where (up? l)) Integer)) (define (f l) (if (up? l) (length l) (car '())))
       (f '(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 20 19)))
  (good "with a constant of the program" (define limit 3)
        (: ok? (-> Integer Boolean)) (define (ok? n) (= 0 (modulo n limit)))
        (: f (-> (n : Integer where (ok? n)) Integer)) (define (f n) n)
        (f 6)
        6)
  (bad "and with that one it is no" (define limit 3)
       (: ok? (-> Integer Boolean)) (define (ok? n) (= 0 (modulo n limit)))
       (: f (-> (n : Integer where (ok? n)) Integer)) (define (f n) (if (ok? n) n (car '())))
       (f 7))
  ;; two strings with the same letters can be one thing or two
  (asks-for refused "is it the same string?" (Any) (x) (and (pair? x) (eqv? (car x) (cdr x))) ('("a" . "a")))
  ;; that would take a while, and the checker gives up
  (asks-for refused "a long way" (Natural) (n) (or (= n 0) (ok? (- n 1))) (1000000))
  ;; nobody knows how long such a chain is, so what a yes means is not followed to its end (#1595)
  (good "a chain of records" (: make-node (-> Integer (U node #f) node))
        (define-record-type node (make-node val next) node? (val node-val) (next node-next))
        (: more? (-> node Boolean))
        (define (more? x)
          (cond ((not (node-next x)) #t) (else (and (more? (node-next x)) (if (node-next (node-next x)) #t #f)))))
        (: f (-> (x : node where (more? x)) Integer)) (define (f x) (node-val x))
        (: g (-> node Integer)) (define (g x) (if (more? x) (f x) 0))
        (g (make-node 1 #f))
        1)
  (good "two kinds in turn" (: make-a (-> Integer (U b #f) a)) (: make-b (-> (U a #f) b))
        (define-record-type a (make-a val b) a? (val a-val) (b a-b)) (define-record-type b (make-b a) b? (a b-a))
        (: more? (-> a Boolean))
        (define (more? x)
          (let ((y (a-b x)))
            (cond ((not y) #t) (else (let ((z (b-a y))) (if z (and (more? z) (if (a-b z) #t #f)) #f))))))
        (: f (-> (x : a where (more? x)) Integer)) (define (f x) (a-val x))
        (: g (-> a Integer)) (define (g x) (if (more? x) (f x) 0))
        (g (make-a 1 #f))
        1))

(test-end)
