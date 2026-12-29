;; The examples of the report on Scheme (R7RS-small, chapters 4 and 6), and others like them, for
;; `(patina typed)` (#1315).  A checker that refuses everything passes each of the other tests.  This one
;; looks in the other direction: what the report shows is right, so it has to be accepted, or there is
;; a reason why not.
;;
;; (accepted "section" form ...)   each of these programs is accepted
;; (refused form line ...)         what the checker says to this one; the reason stands above it
(import (scheme base) (scheme write) (srfi 64) (patina typed check))

(define (complaints form)               ; the lines of the first one
  (let ((out (open-output-string)))
    (parameterize ((current-output-port out)) (check-forms (list form)))
    (let ((in (open-input-string (get-output-string out))))
      (let next ((lines '()))
        (let ((line (read-line in)))
          (if (or (eof-object? line) (string=? line "")) (reverse lines) (next (cons line lines))))))))
(define (in-text form)
  (let ((out (open-output-string))) (write form out) (get-output-string out)))
(define-syntax accepted
  (syntax-rules ()
    ((_ section form ...)
     (for-each (lambda (f) (test-equal (string-append section ": " (in-text f)) '() (complaints f)))
               '(form ...)))))
(define-syntax refused
  (syntax-rules ()
    ((_ form line ...) (test-equal (in-text 'form) '(line ...) (complaints 'form)))))

(test-begin "typed-report")

(accepted "4.1, 4.2"
  ((lambda (x) (+ x x)) 4) ((lambda x x) 3 4 5 6) ((lambda (x y . z) z) 3 4 5 6)
  (if (> 3 2) 'yes 'no) (if (> 3 2) (- 3 2) (+ 3 2)) (cond ((> 3 2) 'greater) ((< 3 2) 'less))
  (cond ((> 3 3) 'greater) ((< 3 3) 'less) (else 'equal))
  (cond ((assv 'b '((a 1) (b 2))) => cadr) (else #f))
  (case (* 2 3) ((2 3 5 7) 'prime) ((1 4 6 8 9) 'composite))
  (case (car '(c d)) ((a) 'a) ((b) 'b))
  (case (car '(c d)) ((a e i o u) 'vowel) ((w y) 'semivowel) (else => (lambda (x) x)))
  (and (= 2 2) (> 2 1)) (and 1 2 'c '(f g)) (or (= 2 2) (< 2 1)) (or #f #f #f)
  (let ((x 2) (y 3)) (let ((x 7) (z (+ x y))) (* z x)))
  (let ((x 2) (y 3)) (let* ((x 7) (z (+ x y))) (* z x)))
  (letrec ((even? (lambda (n) (if (zero? n) #t (odd? (- n 1)))))
           (odd? (lambda (n) (if (zero? n) #f (even? (- n 1))))))
    (even? 88))
  (letrec* ((p (lambda (x) (+ 1 (q (- x 1)))))
            (q (lambda (y) (if (zero? y) 0 (+ 1 (p (- y 1)))))) (x (p 5)) (y x))
    y)
  (let-values (((root rem) (exact-integer-sqrt 32))) (* root rem))
  (let ((a 'a) (b 'b) (x 'x) (y 'y))
    (let*-values (((a b) (values x y)) ((x y) (values a b))) (list a b x y)))
  (let () (define-values (x y) (exact-integer-sqrt 17)) (list x y))
  (do ((vec (make-vector 5)) (i 0 (+ i 1))) ((= i 5) vec) (vector-set! vec i i))
  (let ((x '(1 3 5 7 9))) (do ((x x (cdr x)) (sum 0 (+ sum (car x)))) ((null? x) sum)))
  (let loop ((numbers '(3 -2 1 6 -5)) (nonneg '()) (neg '()))
    (cond ((null? numbers) (list nonneg neg))
          ((>= (car numbers) 0) (loop (cdr numbers) (cons (car numbers) nonneg) neg))
          ((< (car numbers) 0) (loop (cdr numbers) nonneg (cons (car numbers) neg)))))
  (force (delay (+ 1 2))) (let ((p (delay (+ 1 2)))) (list (force p) (force p)))
  `(list ,(+ 1 2) 4) (let ((name 'a)) `(list ,name ',name)) `(a ,(+ 1 2) ,@(map abs '(4 -5 6)) b)
  `#(10 5 ,(square 2) ,@(map square '(4 3)) 8)
  `(a `(b ,(c ,(+ 1 2))))
  (begin
    (define range
      (case-lambda
        ((e) (range 0 e))
        ((b e) (do ((r '() (cons e r)) (e (- e 1) (- e 1))) ((< e b) r)))))
    (list (range 3) (range 3 5))))

(accepted "6.1"
  (eqv? 'a 'a) (eqv? '() '()) (eqv? 100000000 100000000) (eqv? 0.0 +nan.0)
  (eqv? (cons 1 2) (cons 1 2)) (eqv? (lambda () 1) (lambda () 2))
  (let ((p (lambda (x) x))) (eqv? p p)) (eqv? #f 'nil) (eq? 'a 'a) (eq? (list 'a) (list 'a))
  (eq? "a" "a") (eq? 2 2) (eq? car car) (let ((x '#())) (eq? x x)) (equal? 'a 'a)
  (equal? '(a (b) c) '(a (b) c)) (equal? (make-vector 5 'a) (make-vector 5 'a)))

(accepted "6.2"
  (complex? 3+4i) (complex? 3) (real? 3) (real? -2.5+0i) (real? 1e10) (real? +inf.0)
  (real? +nan.0) (rational? -inf.0) (rational? 3.5) (rational? 6/10) (integer? 3+0i)
  (integer? 3.0) (integer? 8/4) (exact? 3.0) (exact? #e3.0) (inexact? 3.) (exact-integer? 32)
  (exact-integer? 32.0) (finite? 3) (finite? +inf.0) (finite? 3.0+inf.0i) (infinite? 3) (nan? 32)
  (max 3 4) (max 3.9 4) (+ 3 4) (+ 3) (+) (* 4) (*) (- 3 4) (- 3 4 5) (- 3)
  (/ 3 4 5) (/ 3) (abs -7) (call-with-values (lambda () (floor/ 5 2)) list) (floor/ -5 2)
  (floor-quotient -5 -2)  (gcd 32 -36) (gcd) (lcm 32 -36)  (lcm)
  (numerator (/ 6 4)) (denominator (/ 6 4)) (denominator (inexact (/ 6 4))) (floor -4.3)
  (round 3.5) (round 7/2) (round 7) (rationalize (exact .3) 1/10) (rationalize .3 1/10) (exp 0)
  (exp 1) (log 1) (log 8 2) (log 2) (sin 0) (cos 0) (atan 1 1) (atan 1) (asin 1) (acos 1)
  (square 42) (square 2.0) (sqrt 9) (sqrt 2) (sqrt -1) (exact-integer-sqrt 4) (expt 2 10)
  (expt 2.0 0.5) (expt 0 0) (make-rectangular 1 2) (make-polar 1 2) (real-part 1+2i)
  (magnitude 3+4i) (angle -1) (exact 2.0) (inexact 1/3) (number->string 10)
  (number->string 255 16) (string->number "100") (string->number "100" 16) (string->number "1e2"))

(accepted "6.3"
  (not 3) (not (list 3)) (boolean? 0) (boolean=? #t #t) (boolean=? #t #t #f))

(accepted "6.4"
  (pair? '(a . b)) (pair? '#(a b)) (cons 'a '()) (cons "a" '(b c)) (car '(a b c))
  (car '((a) b c d)) (cdr '((a) b c d)) (list? '(a b c)) (let ((x (list 'a))) (list? x))
  (make-list 2 3) (make-list 2) (list 'a (+ 3 4) 'c) (list) (length '(a b c))
  (length '(a (b) (c d e))) (length '()) (append '(x) '(y)) (append '(a) '(b c d))
  (append '(a (b)) '((c)))   (append) (reverse '(a b c))
  (reverse '(a (b c) d (e (f)))) (list-tail '(1 2 3) 1) (list-ref '(a b c d) 2)
  (memq 'c '(a b c d e)) (memq 'x '(a b c))
  (memq (list 'a) '(b (a) c)) (member (list 'a) '(b (a) c))
  (member "B" '("a" "b" "c") string-ci=?) (memq 101 '(100 101 102)) (memv 101 '(100 101 102))
  (let () (define e '((a 1) (b 2) (c 3))) (list (assq 'a e) (assq 'b e) (assq 'd e)))
  (assq (list 'a) '(((a)) ((b)) ((c)))) (assoc (list 'a) '(((a)) ((b)) ((c))))
  (assoc 2.0 '((1 1) (2 4) (3 9)) =) (assv 5 '((2 3) (5 7) (11 13))) (list-copy '(1 2 3)))

(accepted "6.5"
  (symbol? 'foo) (symbol? (car '(a b))) (symbol? "bar") (symbol=? 'a 'a 'a)
  (symbol->string 'flying-fish) (symbol->string (string->symbol "Malvina"))
  (string->symbol "mISSISSIppi") (eqv? 'bitBlt (string->symbol "bitBlt")))

(accepted "6.6"
  (char-upcase #\i) (char->integer #\A) (integer->char 955) (digit-value #\3)
  (digit-value #\x0AE6) (char<? #\a #\b #\c) (char-alphabetic? #\a) (char-ci=? #\a #\A)
  (char-foldcase #\A))

(accepted "6.7"
  (make-string 3 #\*) (make-string 2) (string #\a #\b) (string) (string-length "abc")
  (string-ref "abc" 0) (let ((s (make-string 3 #\*))) (string-set! s 0 #\?) s)
  (string=? "a" "a" "a") (string<? "a" "b") (string-ci=? "aBc" "AbC") (string-upcase "abc")
  (substring "abcde" 1 3) (string-append) (string-append "ab" "cd") (string->list "abc")
  (string->list "abc" 1) (string->list "abc" 1 2) (list->string (list #\a #\b))
  (string-copy "abc") (string-copy "abc" 1) (string-copy "abc" 1 2)
  (let ((a "12345") (b (string-copy "abcde"))) (string-copy! b 1 a 0 2) b)
  (let ((s (make-string 3 #\a)))
    (string-fill! s #\b)
    (string-fill! s #\c 1)
    (string-fill! s #\d 1 2)
    s))

(accepted "6.8"
  (vector 'a 'b 'c) (vector-ref '#(1 1 2 3 5 8 13 21) 5)
  (let ((vec (vector 0 '(2 2 2 2) "Anna"))) (vector-set! vec 1 '("Sue" "Sue")) vec)
  (vector->list '#(dah dah didah)) (vector->list '#(dah dah didah) 1)
  (vector->list '#(dah dah didah) 1 2) (list->vector '(dididit dah)) (string->vector "ABC")
  (vector->string #(#\1 #\2 #\3)) (string->vector "ABC" 1)
  (let ((a #(1 8 2 8))) (vector-copy a 2 4))
  (let* ((a #(1 8 2 8)) (b (vector-copy a))) (vector-set! b 0 3) b)
  (let ((a (vector 1 2 3 4 5)) (b (vector 10 20 30 40 50))) (vector-copy! b 1 a 0 2) b)
  (vector-append #(a b c) #(d e f)) (vector-append)
  (let ((a (vector 1 2 3 4 5))) (vector-fill! a 9 2 4) a))

(accepted "6.9"
  (make-bytevector 2 12) (bytevector 1 3 5 1 3 5) (bytevector)
  (bytevector-u8-ref '#u8(1 1 2 3 5 8 13 21) 5)
  (let ((bv (bytevector 1 2 3 4))) (bytevector-u8-set! bv 1 3) bv)
  (bytevector-copy #u8(1 2 3 4 5) 2 4)
  (let ((a (bytevector 1 2 3 4 5)) (b (bytevector 10 20 30 40 50)))
    (bytevector-copy! b 1 a 0 2)
    b)
  (bytevector-append (bytevector 0 1 2) (bytevector 3 4 5)) (utf8->string #u8(65))
  (string->utf8 "abc"))

(accepted "6.10"
  (procedure? car) (procedure? 'car)
  (apply + (list 3 4))
  (let ((compose (lambda (f g) (lambda args (f (apply g args)))))) ((compose abs *) 12 -75))
  (map cadr '((a b) (d e) (g h))) (map (lambda (n) (expt n n)) '(1 2 3 4 5))
  (map + '(1 2 3) '(4 5 6))
  (let ((count 0)) (map (lambda (ignored) (set! count (+ count 1)) count) '(a b)))
  (string-map char-foldcase "AbdEgH")
  (string-map (lambda (c k) ((if (eqv? k #\u) char-upcase char-downcase) c)) "studlycaps xxx"
              "ululululul")
  (vector-map cadr '#((a b) (d e) (g h)))
  (vector-map * #(1 2) #(10 20 30))
  (let ((v (make-vector 5))) (for-each (lambda (i) (vector-set! v i (* i i))) '(0 1 2 3 4)) v)
  (let ((v '())) (string-for-each (lambda (c) (set! v (cons (char->integer c) v))) "abcde") v)
  (let ((v (make-list 5))) (vector-for-each (lambda (i) i) #(0 1 2 3 4)) v)
  (call-with-values (lambda () (values 4 5)) (lambda (a b) b)) (call-with-values * -))

(accepted "6.12, 6.13"
  (eval '(* 7 3) (environment '(scheme base)))
  (parameterize ((current-output-port (open-output-string)))
    (display "piece")
    (get-output-string (current-output-port)))
  (read (open-input-string "(1 2)")) (read-line (open-input-string "abc"))
  (read-string 2 (open-input-string "abc")) (write-string "abcd" (current-output-port) 1 3)
  (features))

;; What is refused, and why.

;; That memq finds it, the checker does not know: it would have to run it.
(refused (or (memq 'b '(a b c)) (/ 3 0))
  "in (/ 3 0)"
  "   I cannot see that (not (= 0 0))")
;; The report allows 2, 8, 10 and 16 for the second argument of number->string.
(refused
  (begin
    (define radix
      (make-parameter 10
                      (lambda (x) (if (and (exact-integer? x) (<= 2 x 16)) x (error "invalid radix")))))
    (define (f n) (number->string n (radix)))
    (f 12))
  "f: in (number->string n (radix))"
  "   (radix) is Integer and has to be (U 2 8 10 16)"
  "   it is not so if (= (radix) 0)"
  "   this is what it does for (f 12)")
;; What is raised can be anything.
(refused (guard (condition ((assq 'a condition) => cdr) ((assq 'b condition))) (raise (list (cons 'a 42))))
  "in (assq 'a condition)"
  "   condition is Any and has to be (Listof (Pairof A B))")
(refused
  (with-exception-handler
    (lambda (con)
      (cond ((string? con) (display con)) (else (display "a warning has been issued")))
      42)
    (lambda () (+ (raise-continuable "should be a number") 23)))
  "in (+ (raise-continuable \"should be a number\") 23)"
  "   (raise-continuable \"should be a number\") is Any and has to be Number")
;; Lists that end with something else than ().  The types of append and list-copy speak of lists.
(refused `((foo ,(- 10 3)) ,@(cdr '(c)) . ,(car '(cons)))
  "in `((foo ,(- 10 3)) ,@(cdr '(c)) unquote (car '(cons)))"
  "   ,(car '(cons)) is 'cons and has to be (Listof A)")
(refused (append '(a b) '(c . d))
  "in (append '(a b) '(c . d))"
  "   '(c . d) is (Pairof 'c 'd) and has to be (Listof (U 'a 'b))")
(refused (append '() 'a) "in (append '() 'a)" "   'a has to be (Listof A)")
(refused (list-copy 5) "in (list-copy 5)" "   5 has to be (Listof A)")
;; Whole numbers that are not exact: only a test can tell them from others, such as 0.5.
(refused (truncate/ -5.0 2) "in (truncate/ -5.0 2)" "   -5.0 is Float and has to be Integer")
(refused (lcm 32.0 -36) "in (lcm 32.0 -36)" "   32.0 is Float and has to be Integer")
;; Which number comes out, the checker does not work out.
(refused (list-ref '(a b c d) (exact (round 1.8)))
  "in (list-ref '(a b c d) (exact (round 1.8)))"
  "   I cannot see that (<= 0 (exact (round 1.8)))"
  "   it is not so if (= (exact (round 1.8)) -1)")
(refused (vector-ref '#(1 1 2 3 5 8 13 21) (exact (round (* 2 (acos -1)))))
  "in (round (* 2 (acos -1)))"
  "   (* 2 (acos -1)) can be Complex and has to be Real"
  "in (vector-ref '#(1 1 2 3 5 8 13 21) (exact (round (* 2 (acos -1)))))"
  "   I cannot see that (<= 0 (exact (round (* 2 (acos -1)))))"
  "   it is not so if (= (exact (round (* 2 (acos -1)))) -1)")
;; A vector is for what it was made with, or for what its type line says.
(refused (let ((a (vector 1 2 3 4 5))) (vector-fill! a 'smash 2 4) a)
  "in (vector-fill! a 'smash 2 4)"
  "   'smash has to be Integer")
(accepted "6.8, with a type line"
  (let ()
    (: a (Vectorof (U Integer Symbol)))
    (define a (vector 1 2 3 4 5))
    (vector-fill! a 'smash 2 4)
    a))
;; And in a vector of integers there can be a 0.  A list says what is in it.
(refused (vector-map (lambda (n) (expt n n)) #(1 2 3 4 5))
  "in (expt n n)"
  "   I cannot see that (not (= n 0))"
  "   it is not so if (= n 0)")
;; Not for the last character, and there is a hole in the middle.
(refused (string-map (lambda (c) (integer->char (+ 1 (char->integer c)))) "HAL")
  "in (integer->char (+ 1 (char->integer c)))"
  "   I cannot see that (<= (char->integer c) 1114110)"
  "   it is not so if (= (char->integer c) 1114111)")
(accepted "6.10, for all characters"
  (string-map (lambda (c)
                (let ((n (+ 1 (char->integer c))))
                  (if (or (< n #xD800) (< #xDFFF n #x110000)) (integer->char n) c)))
              "HAL"))
;; Nobody calls it here, so it is looked at for anything.
(refused (procedure? (lambda (x) (* x x)))
  "in (* x x)"
  "   x is Any and has to be Number"
  "   nobody has said what x is: say what the procedure takes and gives, with (ann (lambda ...) (-> ...))")
(refused
  (let ((f (eval '(lambda (f x) (f x x)) (environment '(scheme base))))) (f + 10))
  "in (f + 10)"
  "   what is called here is Any and nobody knows what it takes")
;; Where a continuation comes back, a value can arrive that nobody has seen.  A type line says which.
(refused (call-with-current-continuation procedure?)
  "in (call-with-current-continuation procedure?)"
  "   nobody has said what this can give, and so not what its continuation may be given: say it with (ann (call/cc ...) type)")
(refused
  (call-with-current-continuation
    (lambda (exit) (for-each (lambda (x) (if (negative? x) (exit x))) '(54 0 37 -3 245 19)) #t))
  "in (call-with-current-continuation (lambda (exit) (for-each (lambda ...) ...) ...))"
  "   nobody has said what this can give, and so not what its continuation may be given: say it with (ann (call/cc ...) type)")
(refused
  (let ()
    (define list-length
      (lambda (obj)
        (call-with-current-continuation
          (lambda (return)
            (letrec ((r (lambda (obj)
                          (cond ((null? obj) 0) ((pair? obj) (+ (r (cdr obj)) 1)) (else (return #f))))))
              (r obj))))))
    (list (list-length '(1 2 3 4)) (list-length '(a b . c))))
  "in (call-with-current-continuation (lambda (return) (let () (define ...) ...)))"
  "   nobody has said what this can give, and so not what its continuation may be given: say it with (ann (call/cc ...) type)"
  "   this is what it does for (list-length '(1 2 3 4))")
(refused
  (let ((path '()) (c #f))
    (let ((add (lambda (s) (set! path (cons s path)))))
      (dynamic-wind (lambda () (add 'connect))
                    (lambda () (add (call-with-current-continuation (lambda (c0) (set! c c0) 'talk1))))
                    (lambda () (add 'disconnect)))
      (reverse path)))
  "in (call-with-current-continuation (lambda (c0) (set! c c0) 'talk1))"
  "   nobody has said what this can give, and so not what its continuation may be given: say it with (ann (call/cc ...) type)")
(refused
  (call-with-current-continuation
    (lambda (k)
      (with-exception-handler
        (lambda (e) (display "condition: ") (write e) (newline) (k 'exception))
        (lambda () (+ 1 (raise 'an-error))))))
  "in (call-with-current-continuation (lambda (k) (with-exception-handler ...)))"
  "   nobody has said what this can give, and so not what its continuation may be given: say it with (ann (call/cc ...) type)")
(accepted "6.10, 6.11, with a type for each continuation"
  (ann (call-with-current-continuation procedure?) Boolean)
  (ann (call-with-current-continuation
         (lambda (exit) (for-each (lambda (x) (if (negative? x) (exit x))) '(54 0 37 -3 245 19)) #t))
       (U Integer #t))
  (let ()
    (: list-length (-> Any (U Integer #f)))
    (define list-length
      (lambda (obj)
        (ann (call-with-current-continuation
               (lambda (return)
                 (letrec ((r (ann (lambda (obj)
                                    (cond ((null? obj) 0)
                                          ((pair? obj) (+ (r (cdr obj)) 1))
                                          (else (return #f))))
                                  (-> Any Integer))))
                   (r obj))))
             (U Integer #f))))
    (list (list-length '(1 2 3 4)) (list-length '(a b . c))))
  (let ((path '()) (c #f))
    (let ((add (lambda (s) (set! path (cons s path)))))
      (dynamic-wind
        (lambda () (add 'connect))
        (lambda () (add (ann (call-with-current-continuation (lambda (c0) (set! c c0) 'talk1)) Symbol)))
        (lambda () (add 'disconnect)))
      (reverse path)))
  (ann (call-with-current-continuation
         (lambda (k)
           (with-exception-handler
             (lambda (e) (display "condition: ") (write e) (newline) (k 'exception))
             (lambda () (+ 1 (raise 'an-error))))))
       Any))

(test-end "typed-report")
