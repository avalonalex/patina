;; `(typed (export f ...) form ...)` of `(patina typed)`: what code gives to f that nobody has
;; checked is looked at; chapter 16 of docs/TYPED_LIBRARY.md (#1312).  sets.scm holds the guards
;; of many types against every value of a small world.
;;
;; (gives value e)              e has this value.
;; (blames message thing e)     e is an error with this message, and it shows this thing.
;; (says (line ...) form ...)   is a typed form that is refused, before it runs, with these words.
(import (scheme base) (scheme cxr) (scheme write) (scheme eval) (scheme case-lambda) (scheme lazy) (srfi 64)
        (patina typed))

(define-syntax gives
  (syntax-rules () ((_ value e) (test-equal (as-text 'e) value (try (lambda () e))))))
(define-syntax blames
  (syntax-rules ()
    ((_ message thing e) (test-equal (as-text 'e) (list 'error message (list thing)) (try (lambda () e))))))
(define (as-text x) (let ((out (open-output-string))) (write x out) (get-output-string out)))
;; a procedure that went out as Any
(define-syntax blames-nobody-can-call
  (syntax-rules ()
    ((_ e) (test-equal (as-text 'e) "nobody can call it"
             (let ((message (cadr (try (lambda () (e))))))
               (string-copy message (- (string-length message) 18)))))))
(define (try thunk)
  (guard (e ((error-object? e) (list 'error (error-object-message e) (error-object-irritants e))))
    (thunk)))
(define (not-of-chibi? line)            ; which says this if a definition comes after an expression
  (not (and (< 7 (string-length line)) (string=? "WARNING" (string-copy line 0 7)))))
(define (lines text)
  (let next ((chars (string->list text)) (line '()) (found '()))
    (cond ((null? chars) (reverse found))
          ((char=? (car chars) #\newline)
           (let ((l (list->string (reverse line)))) (next (cdr chars) '() (if (not-of-chibi? l) (cons l found) found))))
          (else (next (cdr chars) (cons (car chars) line) found)))))
(define checked (environment '(scheme base) '(scheme lazy) '(scheme case-lambda) '(scheme write) '(patina typed)))
(define (run forms) (run-in (list 'let '() (cons 'typed forms) ''accepted)))
(define (run-in form)                   ; the message, and what was said to the error port
  (let* ((said (open-output-string))
         (value (parameterize ((current-error-port said))
                  (guard (e ((error-object? e) (error-object-message e))) (eval form checked)))))
    (cons value (lines (get-output-string said)))))
(define-syntax says
  (syntax-rules ()
    ((_ (line ...) form ...)
     (test-equal (as-text '(form ...)) '("typed: this program is refused, and was not run" line ...) (run '(form ...))))))
(define-syntax fine
  (syntax-rules () ((_ form ...) (test-equal (as-text '(form ...)) '(accepted) (run '(form ...))))))
(define (no-guard x type why)
  (list "typed: this program is refused, and was not run" (string-append "in (export " x ")")
        (string-append "   " type " cannot pass the border:") (string-append "   " why)))
(define-syntax no-guard-for             ; f takes or gives this type
  (syntax-rules ()
    ((_ in-type shown why)
     (test-equal (as-text 'in-type) (no-guard "f" shown why)
       (run '((export f) (: f (-> in-type Integer)) (define (f x) 1)))))))

(test-begin "typed-guards")

(test-group "what comes in"
  (typed (export add shout label push-all average up-to)
    (: add (-> Integer Integer Integer))
    (define (add a b) (+ a b))
    (: shout (-> (Listof String) (Listof (U String #f)) Integer))
    (define (shout a b) (+ (length a) (length b)))
    (: label (-> (U 'small 'large) String))
    (define (label size) (if (eq? size 'small) "S" "L"))
    (define-type (Stack A) (U Null (Pairof A (Stack A))))
    (: push-all (-> (Stack Integer) Integer * (Stack Integer)))
    (define (push-all s . xs) (if (null? xs) s (cons (car xs) (apply push-all s (cdr xs)))))
    (: average (-> (l : (Listof Real) where (pair? l)) Real))
    (define (average l) (/ (apply + l) (length l)))
    (define limit 10)
    (: up-to (-> (n : Integer where (<= n limit)) Integer))
    (define (up-to n) n))
  (gives 3 (add 1 2))
  (blames "typed: argument 2 of add has to be Integer, and it is" "2" (add 1 "2"))
  (blames "typed: argument 1 of add has to be Integer, and it is" 1/2 (add 1/2 "2"))
  (blames "typed: add has the type (-> Integer Integer Integer), and gets another number of arguments:" '(1) (add 1))
  (blames "typed: add has the type (-> Integer Integer Integer), and gets another number of arguments:" '(1 2 3) (add 1 2 3))
  (gives 3 (shout '("a") '(#f "b")))
  (blames "typed: argument 2 of shout has to be (Listof (U String #f)), and it is" '(#t "b")
    (shout '("a") '(#t "b")))
  (blames "typed: argument 1 of shout has to be (Listof String), and it is" '("a" . "b")
    (shout '("a" . "b") '()))
  (gives "S" (label 'small))
  (blames "typed: argument 1 of label has to be (U 'small 'large), and it is" 'medium (label 'medium))
  (gives '(1 2 3) (push-all '() 1 2 3))
  (gives '() (push-all '()))
  (blames "typed: argument 3 of push-all has to be Integer, and it is" 'b (push-all '() 1 'b 3))
  (blames "typed: argument 1 of push-all has to be (Stack Integer), and it is" '(1 . 2)
    (push-all '(1 . 2) 1))
  (blames "typed: push-all has the type (-> (Stack Integer) Integer * (Stack Integer)), and gets another number of arguments:" '() (push-all))
  (gives 3 (average '(1 2 6)))
  (blames "typed: argument 1 of average has to be (Pairof Real (Listof Real)), and it is" '()
    (average '()))
  (gives 10 (up-to 10))
  (blames "typed: argument 1 of up-to has to be (n : Integer where (: limit Integer) (<= n limit)), and it is" 11 (up-to 11)))

(test-group "in a form that exports something, nothing is at the top"
  (typed (export four)
    (define-syntax defm
      (syntax-rules ()
        ((_ f) (begin (define k "s") (: f (-> Integer))
                      (define (f) (define-syntax k (syntax-rules () ((_) 4))) (k))))))
    (defm four))
  (gives 4 (four)))

(test-group "a procedure is looked at when it is called"
  (typed (export twice tabulate compose keep choose run-twice)
    (: twice (-> (-> Integer Integer) (-> Integer Integer)))
    (define (twice f) (lambda (x) (f (f x))))
    (: tabulate (-> (-> Integer Integer) Natural (Listof Integer)))
    (define (tabulate f n) (if (= n 0) '() (let ((x (f n))) (cons x (tabulate f (- n 1))))))
    (: compose (All (A B C) (-> (-> B C) (-> A B) (-> A C))))
    (define (compose f g) (lambda (x) (f (g x))))
    (: keep (All (A) (-> (-> A Boolean) (Listof A) (Listof A))))
    (define (keep ok? l)
      (cond ((null? l) '()) ((ok? (car l)) (cons (car l) (keep ok? (cdr l)))) (else (keep ok? (cdr l)))))
    (: choose (All (A B) (-> (-> A Boolean : B / Nothing) (Listof A) (Listof B))))
    (define (choose ok? l)
      (cond ((null? l) '()) ((ok? (car l)) (cons (car l) (choose ok? (cdr l)))) (else (choose ok? (cdr l)))))
    (: run-twice (-> (-> Void) Integer))
    (define (run-twice f) (f) (f) 5))
  (gives 18 ((twice (lambda (n) (* n 3))) 2))
  (blames "typed: argument 1 of twice has to be (-> Integer Integer), and it is" 5 (twice 5))
  (blames "typed: the result of argument 1 of twice has to be Integer, and it is" "no"
    ((twice (lambda (n) "no")) 2))
  (blames "typed: argument 1 of the result of twice has to be Integer, and it is" "x"
    ((twice (lambda (n) n)) "x"))
  (gives '(9 4 1) (tabulate (lambda (n) (* n n)) 3))
  (blames "typed: the result of argument 1 of tabulate has to be Integer, and it is" 3/2
    (tabulate (lambda (n) (/ n 2)) 3))
  (gives 2 ((compose car cdr) '(1 2)))
  (gives '(1 3) (keep odd? '(1 2 3)))
  (blames "typed: the result of argument 1 of keep has to be Boolean, and it is" 5
    (keep (lambda (x) 5) '(1 2 3)))
  (gives '("a") (choose string? '(1 "a")))
  (gives '(2) (choose even? '(1 2 3)))  ; B is what this test says yes to
  (gives 5 (run-twice (lambda () 'anything)))
  (gives 5 (run-twice (lambda () (values)))))

(test-group "tests, several values, several types"
  (typed (export strings-of smallest second-of sorted same-kind)
    (: strings-of (-> (-> Any Boolean : String) (Listof Any) (Listof String)))
    (define (strings-of text? l)
      (cond ((null? l) '()) ((text? (car l)) (cons (car l) (strings-of text? (cdr l))))
            (else (strings-of text? (cdr l)))))
    (: smallest (case-> (-> Integer Integer) (-> Integer Integer Integer)))
    (define smallest (case-lambda ((a) a) ((a b) (min a b))))
    (: second-of (-> (-> Integer (Values Integer String)) String))
    (define (second-of f) (let-values (((a b) (f 1))) b))
    (: sorted (-> Integer Integer (Values Integer Integer)))
    (define (sorted a b) (if (< a b) (values a b) (values b a)))
    (: same-kind (-> (case-> (-> Integer Integer) (-> String String)) String))
    (define (same-kind f) (f 1) (f "a")))
  (gives '("a" "c") (strings-of string? '(1 "a" b "c")))
  (blames "typed: the result of argument 1 of strings-of has to say whether argument 1 is String, and for this one it is wrong:"
    1 (strings-of (lambda (x) #t) '("a" 1)))
  (blames "typed: the result of argument 1 of strings-of has to say whether argument 1 is String, and for this one it is wrong:"
    "a" (strings-of (lambda (x) #f) '(1 "a")))
  (let ()
    (typed (export count-of)
      (: count-of (-> (-> Any Boolean : (n : Integer where (< 5 n))) (Listof Any) Integer))
      (define (count-of ok? l) (if (null? l) 0 (+ (if (ok? (car l)) 1 0) (count-of ok? (cdr l))))))
    (gives 1 (count-of (lambda (x) (and (number? x) (> x 5))) '(1 a 7)))
    (blames "typed: the result of argument 1 of count-of has to say whether argument 1 is (n : Integer where (< 5 n)), and for this one it is wrong:"
      7 (count-of (lambda (x) (eqv? x 6)) '(1 7))))
  (gives 3 (smallest 3))
  (gives 3 (smallest 4 3))
  (blames "typed: argument 1 of smallest has to be Integer, and it is" 'a (smallest 'a))
  (blames "typed: smallest has the type (case-> (-> Integer Integer) (-> Integer Integer Integer)), and nothing in it fits these arguments:" '() (smallest))
  (gives "x" (second-of (lambda (n) (values n "x"))))
  (blames "typed: the result of argument 1 of second-of has to be String, and it is" 1
    (second-of (lambda (n) (values n n))))
  (blames "typed: the result of argument 1 of second-of has to be (Values Integer String), and the number of values is"
    1 (second-of (lambda (n) n)))
  (gives '(1 2) (call-with-values (lambda () (sorted 2 1)) list))
  (gives "a" (same-kind (lambda (x) x)))
  (blames "typed: the result of argument 1 of same-kind has to be String, and it is" 1
    (same-kind (lambda (x) 1))))

(test-group "what depends on another argument"
  (typed (export element between)
    (: element (All (A) (-> (v : (Vectorof A)) (i : Natural where (< i (vector-length v))) A)))
    (define (element v i) (vector-ref v i))
    (: between (-> (a : Integer) (b : Integer where (<= a b)) (-> (n : Integer where (<= a n) (<= n b)) Integer)))
    (define (between a b) (lambda (n) (- n a))))
  (gives 'b (element (vector 'a 'b) 1))
  (blames "typed: argument 2 of element has to be (i : Natural where (< i (vector-length v))), and it is" 2
    (element (vector 'a 'b) 2))
  (blames "typed: argument 1 of element has to be (Vectorof A), and it is" '(a b) (element '(a b) 0))
  (let ()                               ; a condition is written as it was
    (typed (export two before)
      (: two (-> (l : (Listof Integer) where (= 2 (length l))) Integer)) (define (two l) (car l))
      (: before (-> (n : Integer) (i : Integer where (= (+ i 1) n)) Integer)) (define (before n i) i))
    (blames "typed: argument 1 of two has to be (l : (Listof Integer) where (= (length l) 2)), and it is" '(1) (two '(1)))
    (blames "typed: argument 2 of before has to be (i : Integer where (= (+ i 1) n)), and it is" 5 (before 5 5)))
  (gives 2 ((between 1 5) 3))
  (blames "typed: argument 1 of the result of between has to be (n : Integer where (<= a n) (<= n b)), and it is" 6
    ((between 1 5) 6)))

(test-group "records"
  (typed (export make-circle circle circle? area make-pile pile pile-top push! make-tree tree tree-sum
                 tree-size make-handler handler-of set-handler! make-span span span-size)
    (: make-circle (-> Real circle))
    (define-record-type circle (make-circle radius) circle? (radius circle-radius))
    (: area (-> circle Real))
    (define (area c) (* 3 (square (circle-radius c))))
    (: make-pile (-> Integer pile))
    (define-record-type pile (make-pile top) pile? (top pile-top set-pile-top!))
    (: push! (-> pile Integer Void))
    (define (push! p n) (set-pile-top! p n))
    (define-type (Tree A) (U Null (tree A)))
    (: make-tree (All (A) (-> (Tree A) A (Tree A) (tree A))))
    (define-record-type tree (make-tree left key right) tree?
      (left tree-left) (key tree-key) (right tree-right))
    (: tree-sum (-> (Tree Integer) Integer))
    (define (tree-sum t) (if (null? t) 0 (+ (tree-sum (tree-left t)) (tree-key t) (tree-sum (tree-right t)))))
    (: tree-size (All (A) (-> (Tree A) Integer)))
    (define (tree-size t) (if (null? t) 0 (+ 1 (tree-size (tree-left t)) (tree-size (tree-right t)))))
    (: make-handler (-> (-> Integer Integer) handler))
    (define-record-type handler (make-handler f) handler? (f handler-of set-handler!))
    (: make-span (-> Integer Integer span))
    (define-record-type span (make-span lo hi) span? (lo span-lo) (hi span-hi))
    (: span-size (-> (s : span where (< (span-lo s) (span-hi s))) Integer))
    (define (span-size s) (- (span-hi s) (span-lo s))))
  ;; another form guards what takes these records, and the test of the type was not exported there
  (typed (use pile make-pile pile-top tree make-tree) (export height rooted)
    (: height (-> pile Integer)) (define (height p) (pile-top p))
    (: rooted (-> (tree Integer) Integer)) (define (rooted t) 1))
  (gives 12 (area (make-circle 2)))
  (gives '(#t #f) (list (circle? (make-circle 1)) (circle? 5)))
  (blames "typed: argument 1 of make-circle has to be Real, and it is" 'a (make-circle 'a))
  (blames "typed: argument 1 of area has to be circle, and it is" '(circle 2) (area '(circle 2)))
  (gives 5 (let ((p (make-pile 1))) (push! p 5) (pile-top p)))
  (blames "typed: argument 2 of push! has to be Integer, and it is" "5" (push! (make-pile 1) "5"))
  ;; of this type there are records that do not fit
  (gives 3 (tree-sum (make-tree '() 1 (make-tree '() 2 '()))))
  (let* ((bad (make-tree '() 'two '())) (worse (make-tree bad 1 '())))
    (gives 2 (tree-size worse))
    (blames "typed: argument 1 of tree-sum has to be (Tree Integer), and it is" bad (tree-sum bad))
    (blames "typed: argument 1 of tree-sum has to be (Tree Integer), and it is" worse (tree-sum worse)))
  (gives 6 ((handler-of (make-handler (lambda (x) (+ x 1)))) 5))
  (blames "typed: argument 1 of the result of handler-of has to be Integer, and it is" 'a
    ((handler-of (make-handler (lambda (x) x))) 'a))
  (blames "typed: the result of argument 1 of make-handler has to be Integer, and it is" 'b
    ((handler-of (make-handler (lambda (x) 'b))) 1))
  (gives 'c (let ((h (make-handler (lambda (x) x))))
              (set-handler! h (lambda (x) 7))
              (if (= 7 ((handler-of h) 1)) 'c 'd)))
  (gives 3 (span-size (make-span 1 4)))
  (let ((s (make-span 1 1)))
    (blames "typed: argument 1 of span-size has to be (s : span where (< (span-lo s) (span-hi s))), and it is" s
      (span-size s)))
  (gives 4 (height (make-pile 4)))
  (blames "typed: argument 1 of height has to be pile, and it is" 4 (height 4))
  (gives 1 (rooted (make-tree '() 1 '())))
  (let ((t (make-tree '() "1" '())))
    (blames "typed: argument 1 of rooted has to be (tree Integer), and it is" t (rooted t))))

(test-group "what goes out"
  (typed (export steps start table any-of same ready hidden)
    (: steps (Listof (-> Integer Integer)))
    (define steps (list (lambda (x) (+ x 1))))
    (define start 5)
    (define table (vector 1 2 3))
    (: any-of (-> Any)) (define (any-of) car)
    (: same (All (A) (-> A A))) (define (same x) x)
    (: ready (Promiseof Integer)) (define ready (delay (+ 1 2)))
    (define (helper) 1)
    (: hidden (-> Integer)) (define (hidden) (helper)))
  (gives 2 ((car steps) 1))
  (blames "typed: argument 1 of something in steps has to be Integer, and it is" "1" ((car steps) "1"))
  (gives 5 start)
  (gives '#(1 2 3) table)
  (test-assert (procedure? (any-of)))
  (gives '(error "typed: the result of any-of is a procedure, and no type line says what it takes, so nobody can call it" ())
    ((any-of) '(1)))
  (gives #t (eq? car (same car)))
  (gives 3 (force ready))
  (gives 1 (hidden))
  (let ((helper (lambda () "of this program"))) (gives "of this program" (helper))))

;; Typed code has been checked already, so it calls what is behind the guard.
(test-group "use finds what is behind the guard"
  (typed (export first-of next)
    (: first-of (-> (l : (Listof Integer) where (pair? l)) Integer)) (define (first-of l) (car l))
    (: next (-> Integer Integer)) (define (next n) (+ n 1)))
  (typed (use first-of next)
    (: first-or-0 (-> (Listof Integer) Integer))
    (define (first-or-0 l) (if (pair? l) (first-of l) 0))
    (define inner-next next)
    (define-values (one two) (values next 2))
    (: later (-> Integer Integer)) (define later (lambda (n) (next (next n)))))
  (gives '(4 0) (list (first-or-0 '(4)) (first-or-0 '())))
  (gives 3 (later 1))
  (gives #f (eq? next inner-next))      ; the one behind it is another object
  (gives #t (eq? one inner-next))
  ;; outside nobody looks at the new one, and it calls the one behind the guard
  (gives #f (equal? (try (lambda () (next "a"))) (try (lambda () (inner-next "a"))))))

;; What has to stay the same object, does.
(test-group "only what has a procedure in it is another one afterwards"
  (typed (export left through sum-of add-1)
    (define-type Tree (U #f (List Tree Integer Tree)))
    (: left (-> Tree Tree)) (define (left t) (if t (car t) #f))
    (: through (-> (Listof Any) (Listof Any))) (define (through l) l)
    (define-type Exp (U Integer (List 'add Exp Exp) (List 'call (-> Integer Integer) Any)))
    (: sum-of (-> Exp Integer))
    (define (sum-of e) (cond ((integer? e) e) ((eq? 'add (car e)) (+ (sum-of (cadr e)) (sum-of (caddr e))))
                             (else ((cadr e) 1))))
    (: up (-> Integer Integer)) (define (up n) (+ n 1))
    (: add-1 (-> Any Exp))
    (define (add-1 what) (list 'add 1 (list 'call up what))))
  (let ((leaf (list #f 1 #f)) (l (list 1 "2")))
    (gives #t (eq? leaf (left (list leaf 2 #f))))
    (gives #t (eq? l (through l))))
  (gives '(1 "2") (cdr (through (list car 1 "2"))))
  (blames-nobody-can-call (car (through (list car 1))))
  (blames-nobody-can-call (list-ref (list-ref (add-1 car) 2) 2))
  (gives 3 (sum-of (add-1 5)))
  (gives 12 (sum-of (list 'add 5 (list 'call (lambda (n) (* 7 n)) 'x))))
  (blames "typed: the result of something in argument 1 of sum-of has to be Integer, and it is" "x"
    (sum-of (list 'add 5 (list 'call (lambda (n) "x") 'x))))
  (blames "typed: argument 1 of something in the result of add-1 has to be Integer, and it is" 'a
    ((cadr (list-ref (add-1 5) 2)) 'a)))

(test-group "types that have no guard"
  (no-guard-for (Vectorof (-> Integer Integer)) "(Vectorof (-> Integer Integer))"
    "a vector cannot be shared and have its elements wrapped")
  (no-guard-for (All (A) (-> A A)) "(All (A) (-> A A))"
    "nobody can see that a procedure works for every type")
  (no-guard-for (U (-> Integer Integer) (-> String Integer)) "(U (-> Integer Integer) (-> String Integer))"
    "one cannot see which of these types a procedure has")
  (no-guard-for (Promiseof Integer) "(Promiseof Integer)" "nobody can see what a promise will give: take a procedure without arguments")
  (no-guard-for (Parameterof Integer) "(Parameterof Integer)"
    "one can give a parameter object other values, and no guard sees that: let a procedure read it")
  (no-guard-for Record "Record" "there is no test for it")
  (no-guard-for (Listof (Vectorof (-> Integer))) "(Vectorof (-> Integer))"
    "a vector cannot be shared and have its elements wrapped")
  (no-guard-for (-> (Vectorof (-> Integer)) Integer) "(Vectorof (-> Integer))"
    "a vector cannot be shared and have its elements wrapped")
  (test-equal "a parameter object that goes out"
    (no-guard "p" "(Parameterof Integer)"
              "one can give a parameter object other values, and no guard sees that: let a procedure read it")
    (run '((export p) (: p (Parameterof Integer)) (define p (make-parameter 5)))))
  (test-equal "a record with procedures in it"
    (no-guard "f" "(box (-> Integer))"
              "a record cannot be shared and have its fields wrapped: write a type without variables for the procedures in it")
    (run '((export f)
           (: make-box (All (A) (-> A (box A))))
           (define-record-type box (make-box it) box? (it box-it))
           (: f (-> (box (-> Integer)) Integer)) (define (f b) 1))))
  (test-equal "a test that says what a type variable is not"
    (no-guard "f" "(-> Any Boolean : (Pairof A Integer))"
              "nobody can see whether a no of this test is right.  Then let only its yes say something: (-> ... Boolean : (Pairof A Integer) / Nothing)")
    (run '((export f) (: f (All (A) (-> (-> Any Boolean : (Pairof A Integer)) Integer))) (define (f x) 1))))
  (test-equal "and one for a type variable"
    (no-guard "f" "(-> Any Boolean : A)"
              "nobody can see whether a no of this test is right.  Then let only its yes say something: (-> ... Boolean : A / Nothing)")
    (run '((export f) (: f (All (A) (-> (-> Any Boolean : A) A Integer))) (define (f a? x) (if (a? x) 1 (car 5))))))
  (test-equal "a condition that says so"
    (no-guard "f" "A" "a condition says that something is not in it, and nobody can see that")
    (run '((export f) (: f (All (A) (-> (x : Any where (not (: x A))) Integer))) (define (f x) 1))))
  (test-equal "a procedure without a type that goes out in a vector"
    (no-guard "table" "(Vectorof Procedure)" "a vector cannot be shared and have its elements wrapped")
    (run '((export table) (: table (Vectorof Procedure)) (define table (vector car)))))
  (test-equal "a procedure of which nothing is known, in a promise"
    (no-guard "later" "(Promiseof Procedure)" "nobody can see what a promise will give: take a procedure without arguments")
    (run '((export later) (: later (Listof (Promiseof Procedure))) (define later (list (delay car))))))
  (test-equal "a type variable beside a procedure type"
    (no-guard "f" "(U (-> Integer) A)" "one cannot see which of these types a procedure has")
    (run '((export f) (: f (All (A) (-> (U (-> Integer) A) Integer))) (define (f x) 1))))
  ;; what has no test must not hide a procedure
  (test-equal "a type of which only the name is known, beside a procedure"
    (no-guard "f" "(U S (-> Integer Integer))" "one cannot see which of these types a procedure has")
    (run '((export f) (define-type S) (: up (-> Integer Integer)) (define (up n) (+ n 1))
           (: f (-> (U S (-> Integer Integer)))) (define (f) up))))
  (test-equal "a type variable beside any procedure"
    (no-guard "f" "(U A Procedure)" "one cannot see which of these types a procedure has")
    (run '((export f) (: up (-> Integer Integer)) (define (up n) (+ n 1))
           (: f (All (A) (-> A (U A Procedure)))) (define (f x) up))))
  (let ()
    (typed (export either)
      (: up (-> Integer Integer)) (define (up n) (+ n 1))
      (: either (-> (U Record (-> Integer Integer)))) (define (either) up))
    (blames "typed: argument 1 of the result of either has to be Integer, and it is" "a" ((either) "a")))
  (test-equal "several types, and a call fits two of them"
    (no-guard "f" "(case-> (-> Integer (-> Integer Integer)) (-> Real (-> String String)))"
              "one cannot see which of these types a call goes by")
    (run '((export f) (: f (-> (case-> (-> Integer (-> Integer Integer)) (-> Real (-> String String))) Integer))
           (define (f g) ((g 1) 5)))))
  (test-equal "the same from inside"
    (no-guard "f" "(case-> (-> (-> Integer) Integer) (-> (-> String) String))"
              "one cannot see which of these types a call goes by")
    (run '((export f) (: f (case-> (-> (-> Integer) Integer) (-> (-> String) String))) (define (f g) (g)))))
  (let ()
    (typed (export of-one)
      (: of-one (-> (case-> (-> Integer Integer) (-> (Promiseof Integer) String) (-> Real Real)) Integer))
      (define (of-one g) (g 1)))
    (gives 1 (of-one (lambda (x) (if (promise? x) "p" x))))
    (blames "typed: the result of argument 1 of of-one has to be Integer, and it is" 3/2
      (of-one (lambda (x) 3/2))))
  (test-equal "a type that gets larger with each step"
    (no-guard "f" "(-> (Perfect Integer) Integer)" "it has too many different parts")
    (run '((export f) (define-type (Perfect A) (U Null (Pairof A (Perfect (Pairof A A)))))
           (: f (-> (Perfect Integer) Integer)) (define (f x) 1))))
  (test-equal "a test that nobody can verify"
    (no-guard "f" "(-> Any Boolean : (-> Integer))" "nobody can see whether this test is right")
    (run '((export f) (: f (-> (-> Any Boolean : (-> Integer)) Integer)) (define (f x) 1))))
  (fine (export f) (: f (-> (Promiseof Any) (Vectorof (Listof Integer)) Port (U #f (-> Integer)) Integer))
        (define (f a b c d) 1)))

;; Where a type variable comes in twice, once in something that can be changed.  A wrong call can put
;; something wrong into it, as into a vector, and nobody sees that before somebody looks again.
(define-syntax with-boxes
  (syntax-rules ()
    ((_ in-type)
     (run '((export f)
            (: make-box (All (A) (-> A (box A))))
            (define-record-type box (make-box it) box? (it box-it set-box-it!))
            (: make-holder (All (A) (-> A (holder A))))
            (define-record-type holder (make-holder in) holder? (in holder-in))
            (define-type (Box A) (box A))
            (: f in-type)
            (define f (trust 1 in-type)))))))
(define-syntax together
  (syntax-rules () ((_ in-type) (test-equal (as-text 'in-type) '(accepted) (with-boxes in-type)))))
(test-group "arguments that go together"
  (together (All (A) (-> (box A) (-> A Void))))
  (together (All (A) (-> (Pairof (box A) A) Void)))
  (together (All (A) (-> (Listof (box A)) Void)))
  (together (All (A) (-> (box A) * Void)))
  (together (All (A) (-> (-> (Values (box A) A)) Void)))
  (together (All (A) (-> (-> (box A)) Void)))
  (together (All (A) (-> (Box A) A Void)))
  (together (All (A) (-> (holder (box A)) A Void)))
  (together (All (A) (-> (box A) A)))
  (together (All (A) (-> A * (box A))))
  (together (All (A) (-> (Box A) (Box A))))
  (together (All (A) (-> (Box A) (-> A))))
  (together (All (A) (-> (holder A) A A)))
  (together (All (A) (-> (box Integer) A A))))

(test-group "a choice with a type variable in it"
  (typed (export pick leaf push! new-stack sum-of)
    (: pick (All (A B) (-> A B Boolean (U A B))))
    (define (pick a b first?) (if first? a b))
    (define-type (Tree A) (U A (Pairof (Tree A) (Tree A))))
    (: leaf (All (A) (-> A (Tree A)))) (define (leaf x) x)
    (: new-stack (All (A) (-> (Listof A) (stack A))))
    (define-record-type stack (new-stack items) stack? (items items-of set-items!))
    (: push! (All (A) (-> (stack A) A Void)))
    (define (push! s x) (set-items! s (cons x (items-of s))))
    (: sum-of (-> (stack Integer) Integer)) (define (sum-of s) (apply + (items-of s))))
  (define s (new-stack '(1 2)))
  (gives '(1 "b") (list (pick 1 "b" #t) (pick 1 "b" #f)))
  (gives car (pick car 1 #t))
  (gives 5 (leaf 5))
  (gives 6 (begin (push! s 3) (sum-of s)))
  (blames "typed: argument 1 of sum-of has to be (stack Integer), and it is" s (begin (push! s "4") (sum-of s))))

;; Each part of such a tree fits two types until the word in the middle has been seen.
(test-group "a tree of 200 levels"
  (typed (export size size-in-front)
    (define-type Exp (U Integer (List Exp 'plus Exp) (List Exp 'times Exp)))
    (: size (-> Exp Integer))
    (define (size e) (if (integer? e) 1 (+ (size (car e)) (size (caddr e)))))
    (define-type Term (U Integer (List 'minus Term) (List 'minus Term Term)))
    (: size-in-front (-> Term Integer))
    (define (size-in-front t)
      (cond ((integer? t) 1) ((null? (cddr t)) (size-in-front (cadr t)))
            (else (+ (size-in-front (cadr t)) (size-in-front (caddr t)))))))
  (define (chain n make) (if (= n 0) 1 (make (chain (- n 1) make))))
  (gives 201 (size (chain 200 (lambda (e) (list e 'times 1)))))
  (gives 201 (size-in-front (chain 200 (lambda (e) (list 'minus e 1))))))

(test-group "what cannot be exported"
  (says ("in (export f)" "   f is not defined here") (export f) (define (g x) 1))
  (says ("in (export (rename f g))" "   (rename f g) is not defined here")
    (export (rename f g)) (: f (-> Integer)) (define (f) 1))
  (says ("in (export car)" "   car is not defined here") (export car) (define x 1))
  (says ("in (export y)" "   y is not defined here") (export y) (believe y Integer))
  (says ("in (export x)" "   x gets other values, and the outside would never see them: export a procedure that gives its value")
    (export x) (: x Integer) (define x 1) (set! x 2))
  (says ("in (export f)" "   this is exported, so it needs a type line, such as (: f (-> ...))")
    (export f) (define (f x) (+ x 1)) (f 2))
  (cond-expand
   ((or gauche patina))                 ; they say so themselves, before the checker does
   (else
    (says ("in (export x x)" "   one name is exported twice") (export x x) (define x 1))))
  (cond-expand
   (gauche)
   (else
    (says ("in (define (f) 1)"
           "   with (export ...) all of this stands in a body, and there the definitions come first: put the expressions behind them")
      (export f) (display "x") (define (f) 1))))
  (says ("in (export x)" "   I do not know export" "   (export ...) comes first in a typed form, and only once")
    (define x 1) (export x))
  (says ("in (+ 1 \"a\")" "   \"a\" has to be Number") (export) (+ 1 "a")))

(test-group "more names than Gauche has values"
  (define names
    (let next ((n 30) (l '())) (if (= n 0) l (next (- n 1) (cons (string->symbol (string-append "f" (number->string n))) l)))))
  (define form
    (append (list 'typed (cons 'export names))
            (apply append (map (lambda (f) `((: ,f (-> Integer Integer)) (define (,f n) (+ n 1)))) names))))
  (gives 3 (eval (list 'let '() form '(f1 (f30 1))) checked))
  (gives 3 (eval (list 'let '() form '(f1 (f30 1))) (environment '(scheme base) '(patina typed notation)))))

;; A continuation goes back into the form, and then v is another one.
(define seen '())
(define (goes-back)
  (define n 0) (define k #f)
  (define (mark) (call-with-current-continuation (lambda (c) (set! k c) n)))
  (define (see! x) (set! seen (cons x seen)))
  (typed (export up) (believe mark (-> Integer)) (define v (mark))
    (: up (-> (n : Integer where (<= n v)) Integer)) (define (up n) (- v n)))
  (see! (up 0)) (set! n (+ n 5)) (if (= n 5) (k n)) (see! (up 3)))
(goes-back)
(test-equal "a condition asks what a variable is now" '(2 5 0) seen)

(test-group "without the checker nothing is guarded"
  (define notation (environment '(scheme base) '(patina typed notation)))
  (gives '(3 "S") (eval '(let ()
                           (typed (export add) (: add (-> Integer Integer Integer)) (define (add a b) (+ a b)))
                           (typed (use add) (export label) (define (label x) (if x "S" "L")))
                           (typed (export also) (use label) (define (also) (label "any")))
                           (list (add 1 2) (also)))
                        notation))
  (gives 'unbound
    (guard (e (#t 'unbound))
      (eval '(let () (typed (export f) (define helper-of-f 1) (define (f) helper-of-f)) (f) helper-of-f)
            notation))))

(test-group "private names that the macro typed has too, or that are macros outside"
  (gives 1 (let () (typed (export f) (: list (-> Integer Integer)) (define (list x) x)
                          (: f (-> Integer)) (define (f) (list 1)))
             (f)))
  (gives '(5 5) (let () (typed (export f this-run) (define this-run 5) (: f (-> Integer)) (define (f) this-run))
                  (list (f) this-run)))
  (gives 5 (let-syntax ((v (syntax-rules () ((_ x) (+ x 1)))))
             (typed (export g) (define v 5) (: g (-> Integer)) (define (g) v))
             (g)))
  (gives 1 (let () (typed (export x) (define d (string-length "abc")) (: cnt Integer) (define cnt 0)
                          (: x (-> (y : Integer where (< y d)) Integer)) (define (x y) y) (set! cnt 1))
             (x 1))))

(test-group "types of a union with the same large parts"
  ;; without notes each of these takes twice as long for each level, and they have forty
  (gives '(41 4) (let ()
    (typed (export size deep)
      (define-type Sum (U '+ '-)) (define-type Prod (U '* '/))
      (define-type E (U Integer (List E Sum E) (List E Prod E)))
      (: deep (-> Natural E)) (define (deep n) (if (= n 0) 1 (list (deep (- n 1)) '* 2)))
      (: size (-> E Integer))
      (define (size e) (if (pair? e) (+ (size (car e)) (size (car (cddr e)))) 1)))
    (list (size (deep 40)) (size '((1 + 2) * (3 / 4))))))
  (gives '(40 "row") (let ()
    (typed (export row)
      (define-type Row (U Null (Pairof (Listof Integer) Row) (Pairof (Listof String) Row)))
      (: row (-> Row Integer)) (define (row r) (length r)))
    (define (empties n x) (if (= n 0) x (cons '() (empties (- n 1) x))))
    (list (row (empties 40 '())) (let ((e (try (lambda () (row (empties 40 'x)))))) (if (eq? 'error (car e)) "row" e)))))
  (gives 1 (let ()
    (typed (export look deep)
      (define-type L (U Integer (List (Listof L) 'a) (List (Listof L) 'b)))
      (: deep (-> Natural L)) (define (deep n) (if (= n 0) 1 (list (list (deep (- n 1))) 'b)))
      (: look (-> L Integer)) (define (look l) 1))
    (look (deep 40))))
  (gives 1 (let ()
    (typed (export look deep)
      (define-type N (U Null (t : (Pairof N Integer) where (< (cdr t) 0)) (u : (Pairof N Integer) where (<= 0 (cdr u)))))
      (: deep (-> Natural N)) (define (deep n) (if (= n 0) '() (cons (deep (- n 1)) 5)))
      (: look (-> N Integer)) (define (look l) 1))
    (look (deep 40)))))

;; What has a procedure in it is another object behind a guard, and with eqv? a test can see that.  So
;; here no type asks for one that takes procedures.  More of that is at the end of again.scm.
(test-group "tests of the program (#1313, #1460)"
  (define (compares line)
    (list "typed: this program is refused, and was not run" (string-append "f: in " line)
          "   same? asks whether two things are the same, with (eqv? a b) - and what has a procedure in it is another thing behind a guard"
          "   so where something is exported, or used that was, a type can only ask for it if no procedure fits its type line, and Any fits all"))
  (test-equal "of a procedure"
    (compares "(: f (-> (g : (-> Integer Integer)) (h : (-> Integer Integer) ...) ...))")
    (run '((export f) (: same? (-> Any Any Boolean)) (define (same? a b) (eqv? a b))
           (: f (-> (g : (-> Integer Integer)) (h : (-> Integer Integer) where (same? g h)) Integer))
           (define (f g h) (if (same? g h) 1 (car '()))))))
  (test-equal "of what a procedure that comes in gives"
    (compares "(: f (-> (-> (a : Any) (r : Any where (same? a r))) Integer))")
    (run '((export f) (: same? (-> Any Any Boolean)) (define (same? a b) (eqv? a b))
           (: f (-> (-> (a : Any) (r : Any where (same? a r))) Integer)) (define (f g) (g f) 1))))
  (test-equal "of what goes out"
    (compares "(: f (-> (a : Any) (r : Any where (same? a r))))")
    (run '((export f) (: same? (-> Any Any Boolean)) (define (same? a b) (eqv? a b))
           (: f (-> (a : Any) (r : Any where (same? a r)))) (define (f a) (if (same? a a) a (raise 1))))))
  (gives '(1 #t #t) (let ()              ; no procedure fits these, or the test does not compare
    (typed (export f near five)
      (: same? (-> (U Symbol Integer) (U Symbol Integer) Boolean)) (define (same? a b) (eqv? a b))
      (: five? (-> Any Boolean)) (define (five? a) (eqv? a 5))
      (: f (-> (a : Symbol) (b : Symbol where (same? a b)) Integer)) (define (f a b) (if (same? a b) 1 (car '())))
      (: near (-> (g : (-> Integer Integer)) (n : Integer where (same? n 5)) Boolean))
      (define (near g n) (same? n 5))
      (: five (-> (g : Any where (five? g)) Boolean)) (define (five g) (five? g)))
    (list (f 'a 'a) (near abs 5) (five 5))))
  (gives '((5) 6 1) (let ()              ; of parts that are the same on both sides, and of what goes out
    (typed (export some first-of nth)
      (: short? (-> (Listof Any) Boolean)) (define (short? l) (or (null? l) (null? (cdr l))))
      (: some (-> Integer (r : (Listof Any) where (short? r)))) (define (some n) (list n))
      (: below? (-> Integer Integer Boolean)) (define (below? a b) (< -1 a b))
      (: first-of (-> (p : (Pairof Integer (-> Integer)) where (below? (car p) 2)) Integer))
      (define (first-of p) (vector-ref (vector 5 6) (car p)))
      (: nth (-> (fs : (Listof (-> Integer))) (k : Integer where (below? k (length fs))) Integer))
      (define (nth fs k) ((list-ref fs k))))
    (list (some 5) (first-of (cons 1 (lambda () 1))) (nth (list (lambda () 1)) 0)))))

;; What the second round of attacks on the checker found (#1314, #1468).
;; A macro of the form can define another variable with the same name.
(test-group "two variables of one name"                                              ; #1562
  (typed (export f-91 g-91)
    (define-syntax five (syntax-rules () ((_) (begin (define f-91 5) (: g-91 (-> String Integer)) (define (g-91 s) 1)))))
    (: f-91 (-> Integer Integer)) (define (f-91 x) (+ x 1))
    (: g-91 (-> Integer Integer)) (define (g-91 x) (+ x 2))
    (five))
  (gives 2 (f-91 1))
  (gives 3 (g-91 1))
  (blames "typed: argument 1 of f-91 has to be Integer, and it is" "a" (f-91 "a"))
  (blames "typed: argument 1 of g-91 has to be Integer, and it is" "a" (g-91 "a"))
  (says ("in (export v)" "   (Vectorof (-> Integer Integer)) cannot pass the border:"
         "   a vector cannot be shared and have its elements wrapped")
    (export v) (define-syntax m (syntax-rules () ((_) (define v 5))))
    (: v (Vectorof (-> Integer Integer))) (define v (vector abs)) (m))
  (test-equal "a condition with the variable of the macro"
    '("typed: this program is refused, and was not run" "in (export f)"
      "   (-> (i : Natural where (: n Integer) (< i n)) Integer) cannot pass the border:"
      "   its condition mentions something that has no value outside")
    (run-in '(let ()
               (typed (define n 100))
               (typed (use n) (export f)
                 (define-syntax m
                   (syntax-rules ()
                     ((_ g) (begin (define n 3) (: g (-> (i : Natural where (< i n)) Integer))
                                   (define (g i) (vector-ref (vector 1 2 3) i))))))
                 (m f))
               'accepted))))
;; It is refused in less than a second, and not after many.
(test-group "a type that grows"                                                      ; #1564
  (says ("in (export f)" "   (-> (N Integer) Integer) cannot pass the border:" "   it has too many different parts")
    (export f) (define-type (N a) (U '() (Pairof a (N (Listof a)))))
    (: f (-> (N Integer) Integer)) (define (f n) 0)))

(test-group "what a guard cannot see"
  (no-guard-for (-> Any Boolean : (Vectorof Integer)) "(-> Any Boolean : (Vectorof Integer))"
    "this test can only see what is in it now, and somebody can write into it later")
  (gives '(3 0) (let ()
    (typed (export f) (: f (-> (-> Any Boolean : Vector) Any Integer))
      (define (f v? x) (if (v? x) (vector-length x) 0)))
    (list (f vector? (vector 1 2 3)) (f vector? 5))))
  (blames "typed: the result of argument 1 of f has to say whether argument 1 is Integer, and for this one it is wrong:" "a"
    (let ()
      (typed (export f) (: f (-> (-> Any Void : Integer) Any Integer))
        (define (f whole? x) (if (whole? x) (+ x 1) 0)))
      (f (lambda (x) #t) "a")))
  (no-guard-for (case-> (-> (Promiseof Integer) Integer) (-> (Promiseof String) String))
    "(case-> (-> (Promiseof Integer) Integer) (-> (Promiseof String) String))"
    "one cannot see which of these types a call goes by"))

;; And the third round (#1314, #1475): a condition can say the same as a test.
(test-group "a condition about what can change"
  (no-guard-for (-> (x : Any) (b : Boolean where (: x (Vectorof Integer)))) "(Vectorof Integer)"
    "a condition can only see what is in it now, and somebody can write into it later")
  (no-guard-for (-> (x : Any) (b : Boolean where (or (: b #f) (not (: x (Listof (Vectorof Integer)))))))
    "(Listof (Vectorof Integer))"
    "a condition can only see what is in it now, and somebody can write into it later")
  (test-equal "inside of the type of a test" "typed: this program is refused, and was not run"
    (car (run '((export f)
                (: f (-> (-> Any Boolean : (q : (Pairof Any Any) where (: (car q) (Vectorof Integer))) / Nothing) Integer))
                (define (f look) 1)))))
  ;; who has one can write anything into it (#1478)
  (no-guard-for (-> Any Boolean : (Vectorof Any)) "(-> Any Boolean : (Vectorof Any))"
    "this test can only see what is in it now, and somebody can write into it later")
  (no-guard-for (-> (x : Any) (b : Boolean where (: x (Vectorof Any)))) "(Vectorof Any)"
    "a condition can only see what is in it now, and somebody can write into it later")
  (gives 3 (let ()
    (typed (export f) (: f (-> (-> (x : Any) (b : Boolean where (: x Vector))) Any Integer))
      (define (f v? x) (v? x) (vector-length x)))
    (f vector? (vector 1 2 3)))))

(test-end "typed-guards")
