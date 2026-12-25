;;; Several typed forms, one after the other, as at a prompt: a name that is defined again.  What
;;; was checked before relies on what the name was then.
(import (scheme base) (scheme write) (scheme eval) (scheme repl))
(define here                            ; at the prompt of Gauche `use` is a word of Gauche
  (cond-expand (gauche (eval '(find-module 'r7rs.user) (interaction-environment)))
               (else (interaction-environment))))
(define (starts? start text)
  (let ((n (string-length start)))
    (and (>= (string-length text) n) (string=? start (string-copy text 0 n)))))
(define (show form)
  (call-with-current-continuation
   (lambda (k)
     (with-exception-handler
      (lambda (e)
        (let ((m (if (error-object? e) (error-object-message e) "")))
          (if (starts? "typed:" m)
              (begin
                (display m)
                (for-each (lambda (x) (display " ") (write x)) (error-object-irritants e)))
              (display "an error, and none of a guard"))
          (newline) (k #f)))
      (lambda ()                        ; what a checker says stands where it was said
        (parameterize ((current-error-port (current-output-port))) (eval form here))
        (newline))))))
(for-each (lambda (form) (eval form here))
          '((import (scheme base)) (import (scheme write)) (import (patina typed))))
(for-each show
  '((typed (define numbers '(1 2 3)) (: first-number (-> Integer))
      (define (first-number) (car numbers))
      (display (first-number)))
    ;; another value, for which nothing was checked
    (typed (define numbers 5))
    ;; a procedure with a type line, and another one of that type
    (typed (: next (-> Integer Integer)) (define (next n) (+ n 1)) (display (next 1)))
    (typed
      (use next)
      (: later (-> Integer Integer))
      (define (later n) (next (next n)))
      (display (later 1)))
    (typed (: next (-> Integer Natural)) (define (next n) (+ 10 (abs n))) (display (next 1)))
    (typed (use later) (display (later 1)))
    ;; and one of another type
    (typed (: next (-> Integer String)) (define (next n) (number->string n)))
    ;; and one that was tried: nothing relies on what it has answered
    (typed (: an-even (-> (Listof Integer) (U Integer #f)))
           (define (an-even l) (if (and (pair? l) (even? (car l))) (car l) #f))
           (display (an-even '(1 2 3))))
    (typed (: an-even (-> (Listof Integer) (U Integer #f)))
           (define (an-even l)
             (cond ((null? l) #f) ((even? (car l)) (car l)) (else (an-even (cdr l)))))
           (display (an-even '(1 2 3))))
    ;; a standard name that checked code has used, and one that it has not
    (typed (: car (-> Integer Integer)) (define (car n) n))
    (typed
      (: square (-> String String))
      (define (square s) (string-append s s))
      (display (square "ab")))
    (typed (use square) (display (string-length (square "ab"))))
    ;; a type: nothing that was checked with the old one needs it any more
    (typed (define-type Size (n : Integer where (< 0 n))) (: size (-> Size)) (define (size) 1))
    (typed
      (define-type Size (U 'small 'large))
      (: letter (-> Size String))
      (define (letter s) (if (eq? s 'small) "S" "L"))
      (display (letter 'large)))
    (typed (use letter size) (display (letter (size))))
    ;; a test: what it answers is read where something relies on it
    (typed (: small? (-> Integer Boolean)) (define (small? n) (< n 10))
           (: long? (-> (Listof Integer) Boolean)) (define (long? l) (< 3 (length l))))
    (typed (use small?) (: f (-> (n : Integer where (small? n)) (n : Integer where (< n 10))))
           (define (f n) n))
    (typed (: long? (-> (Listof Integer) Boolean)) (define (long? l) (< 5 (length l))))
    (typed (: small? (-> Integer Boolean)) (define (small? n) (< n 20)))
    ;; one whose answer said that a place is never reached
    (typed (: tiny? (-> Integer Boolean)) (define (tiny? n) (< n 2)))
    (typed (use tiny?) (: first-tiny (-> Integer Integer))
           (define (first-tiny n) (if (tiny? n) (if (tiny? n) 1 (car n)) 0))
           (display (first-tiny 1)))
    (typed (: tiny? (-> Integer Boolean)) (define (tiny? n) (< n 3)))
    ;; a procedure that becomes a type
    (typed (: half (-> Integer Integer)) (define (half n) (quotient n 2)))
    (typed (use half) (: more (-> Integer Integer)) (define (more n) (+ 1 (half n))))
    (typed (define-record-type half (make-half) half?))
   ;; A variable of the program that gets other values, beside one that never does.
   (typed (define one (list 1)) (: two (U (Listof Integer) String)) (define two one)
          (: change! (-> Void)) (define (change!) (set! two "s")))
   (typed (use one) (display (list-ref one 0)))
   (typed (use two change!) (change!) (display (list-ref two 0)))
   ;; What was exported is defined again, with another type and with the same one.
   (typed (export twice) (: twice (-> Integer Integer)) (define (twice n) (* 2 n)))
   (typed (use twice) (: four-times (-> Integer Integer)) (define (four-times n) (twice (twice n))))
   (typed (export twice) (: twice (-> Integer String)) (define (twice n) (number->string n)))
   (typed (export twice) (: twice (-> Integer Natural)) (define (twice n) (* 2 (abs n))))
   (typed (use four-times) (display (four-times -1)))
   (typed (export nothing-like-this) (define x 1))
   ;; A continuation comes back into a form that has been left.
   (typed (: again (U #f (-> Integer Nothing))) (define again #f)
          (define x (call-with-current-continuation (lambda (k) (set! again k) 1)))
          (display x)
          (let ((k again)) (set! again #f) (if k (k 2))))
   ;; What a guard could not see is not exported: whether a procedure from outside is good for all
   ;; types; and whether somebody else writes into a box for numbers.
   (typed (export use-it) (: use-it (-> (All (A) (-> A A)) Integer))
          (define (use-it f) (string-length (f "abc"))))
   (typed (export set-box-value!) (: make-box (All (A) (-> A (Box A))))
          (define-record-type Box (make-box value) box? (value box-value set-box-value!)))
   (typed (export p) (: size (-> String Integer)) (define (size s) (string-length s))
          (: p (U (Pairof Integer (-> Integer Integer)) (Pairof Integer (-> String Integer))))
          (define p (cons 1 size)))
   ;; Each line of a type that fits the arguments has to be kept.
   (typed (export use-both)
          (: use-both (-> (case-> (-> Integer String) (-> Real Integer)) Real Integer))
          (define (use-both f x) (+ 1 (f x))))
   (display (use-both (lambda (x) (if (exact-integer? x) "one" 1)) 1.5))
   (display (use-both (lambda (x) "a") 1))))
