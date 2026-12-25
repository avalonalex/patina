;;; Each typed form is an island.  It knows standard Scheme, what stands in it, and what it takes
;;; from other typed forms with `use`.  Things are found by their values, not by their names.
(import (scheme base) (scheme write) (patina typed) (islands one) (prefix (islands two) two:)
        (prefix (only (scheme base) string-length string-append) s:)
        (rename (only (scheme base) if) (if when-not-false)))
(define (try name thunk)
  (write name) (display ": ")
  (call-with-current-continuation
   (lambda (k)
     (with-exception-handler
      (lambda (e)
        (display (error-object-message e))
        (for-each (lambda (x) (display " ") (write x)) (error-object-irritants e))
        (k (newline)))
      (lambda ()
        (write (parameterize ((current-error-port (current-output-port))) (thunk)))
        (newline))))))
(define-syntax tries
  (syntax-rules () ((_ (name form ...) ...) (begin (try 'name (lambda () (typed form ...))) ...))))

(define basket (list (make-item "tea" 3) (make-item "cake" 5)))
(typed (use item Basket total make-item item-name)
  (: names (-> Basket (Listof String)))
  (define (names b) (map item-name b))
  (: gift (-> String item))
  (define (gift name) (make-item name 0)))
(define (untyped x) (if (pair? x) (car x) x))
(define also-total total)

(tries
 ;; what is used, under any name, from any library
 (a-type-and-a-procedure (use names gift total)
                         (total (list (gift "rose")))
                         (names (list (gift "rose"))))
 (another-name (use also-total make-item) (also-total (list (make-item "tea" 3))))
 (the-wrong-argument (use total) (total '(1 2)))
 (a-condition (use small? first-small) (let ((l (list 1 2))) (if (small? l) (first-small l) 0)))
 (a-condition-that-nobody-tested (use first-small) (first-small '(1 2)))
 ;; small? of the one library says nothing about small? of the other
 (the-other-test (use two:small? first-small)
                 (let ((l (list 1 2))) (if (two:small? l) (first-small l) 0)))
 (its-own-test (use two:small? two:first-small)
               (let ((l (list 11 12))) (if (two:small? l) (two:first-small l) 0)))
 ;; what is not used, or cannot be
 (not-used (total '()))
 (not-used-type (: f (-> item String)) (define (f x) "f") (f 1))
 (not-typed (use untyped) (untyped 1))
 (not-typed-there (use two:total) (string-append (two:total 1) "!"))
 (a-number (use limit) (+ limit 1))
 (assigned (use counter) (+ counter 1)))

;; A form can also use what another one believes.  A type that was checked comes before a belief.
(define (half n) (if (even? n) (quotient n 2) #f))
(define (another-half n) (/ n 2))
(typed (believe half (-> Integer (U Integer #f))) (believe later-defined (-> Integer Integer)))
(define (later-defined n) n)
(typed (believe another-half (-> Integer Rational)))
(typed (believe another-half (-> Integer Integer)) (believe total (-> Any String)))
(tries
 (a-belief (use half) (let ((h (half 6))) (if h (+ h 1) 0)))
 (a-belief-and-a-mistake (use half) (+ (half 6) 1))
 (a-belief-about-nothing (use later-defined) (later-defined 1))
 (two-beliefs (use another-half) (another-half 3))
 (a-wrong-belief (use total) (+ 1 (total '()))))

;; A guard asks the test of its own library.
(define (guarded name f l)
  (try name (lambda () (f l))))
(guarded 'one first-small '(1 2))
(guarded 'one first-small '(11 12))
(guarded 'two two:first-small '(1 2))
(guarded 'two two:first-small '(11 12))

;; Names that do not mean what they mean in standard Scheme, or that mean nothing here; and
;; variables that only have the same name.
(define (cdr p) (car p))
(define-syntax unless (syntax-rules () ((_ test e) (if test e #f))))
(tries
 (another-cdr (: rest (-> (Pairof Integer String) String))
              (define (rest p) (cdr p))
              (rest '(1 . "a")))
 (another-cdr-in-a-vector (define v `#(,(cdr '(1 . "a"))))
                          (if (< 0 (vector-length v)) (string-length (vector-ref v 0)) 0))
 (another-cdr-in-a-type (: f (-> (l : Any where (pair? l) (null? (cdr l))) Integer))
                        (define (f l) (length l))
                        (f '(1)))
 (another-unless (: f (-> (U Integer #f) Integer)) (define (f n) (unless n 0) 1) (f 1))
 (not-imported (: up (-> Char Char)) (define (up c) (char-upcase c)) (up #\a))
 (a-parameter-of-that-name (: f (-> Integer Integer)) (define (f cdr) (+ cdr 1)) (f 1))
 (a-variable-of-that-name (let ((unless 1) (exp 2)) (+ unless exp))))

;; A standard name after an import that changes it.
(tries
 (a-prefix (: long (-> String String Integer))
           (define (long a b) (s:string-length (s:string-append a b)))
           (long "ab" "c"))
 (a-prefix-and-a-mistake (s:string-length 5))
 (another-if (: size (-> (U String #f) Integer))
             (define (size s) (when-not-false s (s:string-length s) 0))
             (list (size "abc") (size #f))))

;; A macro does not leave the form that defines it.
(typed (define-syntax twice (syntax-rules () ((_ e) (begin e e))))
       (: two Integer)
       (define two (twice 2)))
(tries (a-macro-of-another-form (twice two)))
