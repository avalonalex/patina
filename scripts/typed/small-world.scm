;;; small-world.scm [SECONDS [SEED]]: what the checker of (patina typed) believes, and what is so.
;;;
;;; The questions are made at random, and each is a small program with a type line that says
;;; something about x, or about x and y, or about what a procedure gives.  If the checker accepts
;;; it, then what it says has to be so for each value of a small world.  Nothing here knows how the
;;; checker finds its answers.  What a type means is written down once more below, from chapters 2, 8
;;; and 19 of PRD/typed/TYPED_DESIGN.md.
;;;
;;;     patina scripts/typed/small-world.scm 60
;;;
;;; The exit status is 1 if there is a wrong answer.  SECONDS is 10 if nothing is said.
(import (scheme base) (scheme cxr) (scheme complex) (scheme eval) (scheme inexact) (scheme process-context)
        (scheme time) (scheme write) (patina typed check))

(define arguments (map string->number (cdr (command-line))))
(define seconds (if (pair? arguments) (car arguments) 10))
(define seed (if (and (pair? arguments) (pair? (cdr arguments))) (cadr arguments) 1))
(define (random n)
  (set! seed (modulo (+ (* seed 1103515245) 12345) 2147483648))
  (modulo (quotient seed 65536) n))
(define (pick l) (list-ref l (random (length l))))
(define (any? p l) (and (pair? l) (or (p (car l)) (any? p (cdr l)))))
(define (every? p l) (or (null? l) (and (p (car l)) (every? p (cdr l)))))

;;; The world.
(define records
  '((: make-point (-> Integer Any point))
    (define-record-type point (make-point left right) point? (left point-left) (right point-right))
    (: make-slot (All (A) (-> A (slot A))))
    (define-record-type slot (make-slot content) slot? (content slot-content set-slot-content!))
    (define-type Tree (U '() (Pairof Tree Tree)))
    (define-type (Nest A) (U A (Listof (Nest A))))))
(define-record-type point (make-point left right) point? (left point-left) (right point-right))
(define-record-type slot (make-slot content) slot? (content slot-content set-slot-content!))
(define world
  (append
    '(0 1 2 3 -1 -2 7 1/2 -1/2 0.5 1.0 -0.0 #t #f a b c "" "a" "tea" #\a ()
      (0) (1) (1 2) (0 1 2) (1/2) (0.5) (a) (a b) (#f) ("tea") (()) (() ()) (1 a) (2 1)
      (a . 1) (b . 2) (a . "tea") (b . "tea") (1 . 2) (2 . 1) (1 . a) (#f . 1) (() . a)
      ((1)) ((1) (a)) ((a) b) (1 (2 (a))) ((() ()) ())
      #() #(1) #(1/2) #(a) #(1 a) #((1)) #(1 2) #(0 0 0))
    (list +nan.0 +inf.0 (make-rectangular 0 1) (make-point 0 1) (make-point 1 'a) (make-point 2 '(1))
          (make-slot 1) (make-slot 1/2) (make-slot 'a) (list (make-slot 1)) (bytevector 1 2)
          (lambda () 1) car)))
(define numbers '(-3 -2 -1 0 1 2 3 4))

;;; Types, and what they mean.
(define simple-types
  '(Any Nothing Integer Natural Fraction Rational Float Real Number Boolean #t #f 'a 'b 1 0 Symbol String Char
    Null Vector Procedure Bytevector Tree (Nest Integer) (Nest Symbol)
    (U Integer String) (U #f Integer) (U 'a 'b) (U Symbol Boolean) (U Null Integer) (U 0 1)
    (Pairof Any Any) (Pairof Integer Integer) (Pairof Real Null) (Pairof 'a Any) (Pairof (U 'a 'b) Integer)
    (U (Pairof 'a Integer) (Pairof 'b String)) (U Null (Pairof Integer Any)) (Pairof Any (Listof Any))
    (Listof Integer) (Listof Real) (Listof Any) (Listof Symbol) (Listof (U Integer Symbol)) (List Integer)
    (List Any Any) (Listof (Listof Any)) (Vectorof Integer) (Vectorof Any) (Vectorof (U Integer Symbol))
    point slot (slot Integer) (U point (slot Integer)) (U point Integer)))
(define (whole? v) (and (number? v) (exact? v) (integer? v)))
(define kinds
  (list (cons 'Any (lambda (v) #t)) (cons 'Nothing (lambda (v) #f)) (cons 'Integer whole?)
        (cons 'Natural (lambda (v) (and (whole? v) (<= 0 v))))
        (cons 'Fraction (lambda (v) (and (real? v) (exact? v) (not (integer? v)))))
        (cons 'Rational (lambda (v) (and (real? v) (exact? v))))
        (cons 'Float (lambda (v) (and (real? v) (inexact? v)))) (cons 'Real real?) (cons 'Number number?)
        (cons 'Boolean boolean?) (cons 'Symbol symbol?) (cons 'String string?) (cons 'Char char?)
        (cons 'Null null?) (cons 'Vector vector?) (cons 'Procedure procedure?) (cons 'Bytevector bytevector?)
        (cons 'point point?) (cons 'slot slot?)))
(define (in? v t)
  (cond ((and (symbol? t) (assq t kinds)) => (lambda (k) ((cdr k) v)))
        ((eq? t 'Tree) (or (null? v) (and (pair? v) (in? (car v) t) (in? (cdr v) t))))
        ((not (pair? t)) (eqv? v t))
        (else
         (case (car t)
           ((quote) (eq? v (cadr t)))
           ((U) (any? (lambda (t) (in? v t)) (cdr t)))
           ((Pairof) (and (pair? v) (in? (car v) (cadr t)) (in? (cdr v) (caddr t))))
           ((List) (if (null? (cdr t)) (null? v)
                       (and (pair? v) (in? (car v) (cadr t)) (in? (cdr v) (cons 'List (cddr t))))))
           ((Listof) (and (list? v) (every? (lambda (v) (in? v (cadr t))) v)))
           ((Vectorof) (and (vector? v) (every? (lambda (v) (in? v (cadr t))) (vector->list v))))
           ((slot) (and (slot? v) (in? (slot-content v) (cadr t))))
           ((Nest) (or (in? v (cadr t)) (and (list? v) (every? (lambda (v) (in? v t)) v))))
           (else (error "what is this type?" t))))))

;;; Tests of x, that never fail.
(define simple-tests
  '((exact-integer? x) (integer? x) (rational? x) (real? x) (number? x) (boolean? x) (symbol? x) (string? x)
    (char? x) (null? x) (pair? x) (list? x) (vector? x) (procedure? x) (point? x) (slot? x) (not x) x
    (eq? x 'a) (eqv? x 1) (equal? x '(1 2)) (equal? x "tea") (eq? x '()) (eq? x #f)
    (memq x '(a b)) (memv x '(0 1 a)) (member x '("tea" (1) a)) (assq x '((a . 1) (b . 2)))
    (and (pair? x) (pair? (cdr x))) (and (pair? x) (null? (cdr x))) (and (pair? x) (eq? (car x) 'a))
    (and (pair? x) (exact-integer? (car x))) (and (pair? x) (symbol? (cdr x))) (and (pair? x) (car x))
    (and (real? x) (< 0 x)) (and (real? x) (<= x 1)) (and (real? x) (= x 1)) (and (number? x) (zero? x))
    (and (exact-integer? x) (<= 0 x)) (and (exact-integer? x) (even? x)) (and (real? x) (exact? x))
    (and (string? x) (= 0 (string-length x))) (and (string? x) (< 1 (string-length x)))
    (and (vector? x) (= 1 (vector-length x))) (and (vector? x) (< 0 (vector-length x)))
    (and (list? x) (= 2 (length x))) (and (list? x) (< 0 (length x)))
    (and (point? x) (exact-integer? (point-right x))) (and (point? x) (< 0 (point-left x)))
    (and (point? x) (pair? (point-right x))) (if (pair? x) (symbol? (car x)) (exact-integer? x))
    (if (symbol? x) #t #f) (let ((y x)) (pair? y)) (cond ((pair? x) (car x)) ((symbol? x) #f) (else #t))
    (case x ((a b) #t) ((1 2) #f) (else (null? x)))))
(define (a-test)
  (case (random 8)
    ((0) (list 'and (pick simple-tests) (pick simple-tests)))
    ((1) (list 'or (pick simple-tests) (pick simple-tests)))
    ((2) (list 'not (pick simple-tests)))
    ((3) (list 'if (pick simple-tests) (pick simple-tests) (pick simple-tests)))
    (else (pick simple-tests))))

(define host
  (let ((env (environment '(scheme base) '(scheme cxr) '(scheme inexact)))) env))
(define (procedure-of parameters expression)            ; the records are those of this program
  ((eval (list 'lambda '(point? point-left point-right slot? slot-content) (list 'lambda parameters expression)) host)
   point? point-left point-right slot? slot-content))

;;; Comparisons of the numbers x and y.
(define (a-sum)
  (pick '(x y 0 1 2 3 (+ x 1) (- y 1) (+ x y) (- x y) (* 2 x) (* 3 y) (* x y) (* x x) (- 0 x) (+ x (* 2 y))
          (quotient x 2) (modulo x 3) (remainder y 2) (abs x) (max x y) (min x y) (floor-quotient y 2)
          (if (< x y) x y) (- 3 y) (* (+ x 1) y))))
(define (a-comparison)
  (let ((c (list (pick '(< <= = > >=)) (a-sum) (a-sum))))
    (case (random 10) ((0) (list 'not c)) ((1) (list 'or c (a-comparison))) (else c))))

;;; The questions.  Each gives a program, and a procedure that finds a value for which it is wrong.
(define (witness p l) (let next ((l l)) (and (pair? l) (if (p (car l)) (list (car l)) (next (cdr l))))))
;; x is an a, and the test says yes, or no: is it a b?
(define (about-a-test)
  (let* ((a (pick simple-types)) (b (pick simple-types)) (t (a-test)) (yes? (= 0 (random 2)))
         (holds? (procedure-of '(x) t)) (after? (lambda (v) (if yes? (holds? v) (not (holds? v))))))
    (values (if yes? `((: f (-> ,a (U ,b 'other))) (define (f x) (if ,t x 'other)))
                `((: f (-> ,a (U ,b 'other))) (define (f x) (if ,t 'other x))))
            (lambda () (witness (lambda (v) (and (in? v a) (after? v) (not (in? v b)) (not (eq? v 'other))))
                                world)))))
;; one type with a condition inside another one
(define (about-conditions)
  (let* ((a (pick simple-types)) (b (pick simple-types)) (s (a-condition a)) (t (a-condition b))
         (s? (procedure-of '(x) s)) (t? (procedure-of '(x) t)))
    (values `((: f (-> (x : ,a where ,s) (x : ,b where ,t))) (define (f x) x))
            (lambda () (witness (lambda (v) (and (in? v a) (s? v) (not (and (in? v b) (t? v))))) world)))))
(define (a-condition t)
  (let ((c (pick simple-tests))) (if (memq (car (if (pair? c) c '(x))) '(if let cond case x assq memq memv member)) '(pair? x) c)))
;; what is known of two numbers, and what follows from it
(define (about-numbers)
  (let* ((hs (let next ((n (+ 1 (random 3)))) (if (= n 0) '() (cons (a-comparison) (next (- n 1))))))
         (c (if (= 0 (random 6)) '(< 1 0) (a-comparison)))
         (h? (procedure-of '(x y) (cons 'and hs))) (c? (procedure-of '(x y) c)))
    (values `((: f (-> (x : Integer) (y : Integer) (U #f (r : #t where ,c))))
              (define (f x y) (if (and . ,hs) #t #f)))
            (lambda ()
              (any? (lambda (x) (witness (lambda (y) (and (h? x y) (not (c? x y)))) numbers)) numbers)))))
;; the type of what a procedure gives
(define (about-a-result)
  (let* ((a (pick simple-types)) (b (pick simple-types)) (t (a-test)) (u (a-test))
         (e (pick `((if ,t ,u x) (and ,t x) (or ,t x) (let ((y ,t)) (if y y x)) (if ,t (list x) x)
                    (cons x ,t) (vector x) (list ,t x) (if ,t (if ,u x 0) 1)
                    (let loop ((l x)) (if (pair? l) (loop (cdr l)) l))
                    (let loop ((l x) (n 0)) (if (pair? l) (loop (cdr l) (+ n 1)) n))
                    (let loop ((l x) (r '())) (if (pair? l) (loop (cdr l) (cons (car l) r)) r))
                    (if (list? x) (map (lambda (x) ,t) x) x) (if (list? x) (reverse x) x)
                    (if (list? x) (append x x) (list x)) (if (vector? x) (vector->list x) x)
                    (if (real? x) (abs x) x) (if (real? x) (* x x) x) (if (number? x) (+ x 1) x)
                    (if (number? x) (- x) x) (if (real? x) (max x 0) 0) (if (real? x) (floor x) x)
                    (if (pair? x) (car x) x) (if (pair? x) (cdr x) x) (if (slot? x) (slot-content x) x)
                    (if (point? x) (point-right x) (point-left ,'(make-point 1 2))))))
         (e (if (equal? (last-of e) '(point-left (make-point 1 2))) '(if (point? x) (point-right x) x) e))
         (go (procedure-of '(x) e)))
    (values `((: f (-> ,a ,b)) (define (f x) ,e))
            (lambda () (witness (lambda (v) (and (in? v a) (not (in? (go v) b)))) world)))))
(define (last-of l) (if (pair? (cdr l)) (last-of (cdr l)) (car l)))

(define asked 0)
(define accepted 0)
(define wrong 0)
(define nowhere (open-output-string))
(define (ask kind)
  (let-values (((forms witness) (kind)))
    (set! asked (+ asked 1))
    (if (parameterize ((current-output-port (open-output-string))) (check-forms (append records forms)))
        (begin
          (set! accepted (+ accepted 1))
          (let ((found (witness)))
            (if found
                (begin (set! wrong (+ wrong 1))
                       (display "accepted, and wrong for ") (write (car found)) (display ":") (newline)
                       (for-each (lambda (f) (display "  ") (write f) (newline)) forms))))))))
(define end (+ (current-jiffy) (exact (round (* seconds (jiffies-per-second))))))
(let next ()
  (if (< (current-jiffy) end)
      (begin (for-each ask (list about-a-test about-conditions about-numbers about-a-result)) (next))))
(for-each display (list asked " questions, " accepted " times yes, " wrong " times wrongly"))
(newline)
(exit (if (= wrong 0) 0 1))
