;;; Programs that go wrong for some input, one mistake each.  `runs` shows it: every line
;;; below ends in an error when it is run.  A type system should refuse each definition,
;;; and say where and why.  (level 1: the wrong kind of value.  level 2: a value of the right
;;; kind that is out of range.  level 3: right for the machine, and not what was meant.)
(import (scheme base) (scheme char) (scheme cxr) (scheme write))
(define-syntax runs
  (syntax-rules ()
    ((_ name e) (begin (display name) (display ": ")
                       (write (call-with-current-continuation
                               (lambda (k) (with-exception-handler
                                            (lambda (x) (k (if (error-object? x) (list 'error (error-object-message x)) (list 'raised x))))
                                            (lambda () (list 'answers e))))))
                       (newline)))))
;; level 1
(define (b01 l) (if (null? l) 0 (+ (car l) (b01 l (cdr l)))))                 ; too many arguments
(runs "b01 arity" (b01 '(1 2)))
(define (b02 what) (cdr (assq what '((tea . 3)))))                           ; assq may answer #f
(runs "b02 forgotten #f" (b02 'ale))
(define (b03 x) (if (string? x) (string-length x) (string-length (symbol->string x)))) ; what if it is a number?
(runs "b03 forgotten case" (b03 7))
(define (b04 s) (string-append s 1))
(runs "b04 wrong kind" (b04 "a"))
(define (b05 n) (if (< n 0) "negative" (sqrt n)))                            ; sometimes a string
(runs "b05 one branch of another kind" (+ 1 (b05 -4)))
(define (b06) (define x 5) (define (clobber!) (set! x #f)) (if x (begin (clobber!) (+ x 1)) 0)) ; what a test told is over after set!
(runs "b06 assignment after a test" (b06))
(define (b07 v) (vector-set! v 0 "text") v)                                  ; ok for a vector of anything ...
(define b07-ints (vector 1 2 3))
(runs "b07 a vector seen in two ways" (begin (b07 b07-ints) (+ 1 (vector-ref b07-ints 0))))
(define (b08 f) (+ (f 1) (string-length (f "one"))))                         ; f must be polymorphic
(runs "b08 one function, two uses" (b08 (lambda (x) 1)))
(define (b09 l) (map (lambda (x) (+ x 1)) l))
(runs "b09 inside a higher-order call" (b09 '(1 "2")))
(define (b10 e) (cond ((number? e) e) ((eq? (car e) 'add) (+ (b10 (cadr e)) (b10 (cadr (cddr e)))))))  ; wrong place in the S-expression
(runs "b10 path into data" (b10 '(add 1 2)))
(define (b11 x) (if (integer? x) (make-vector x 0) 'no))                     ; (integer? 3.0) is #t
(runs "b11 3.0 is an integer" (b11 3.0))
(define (b12 l) (let loop ((l l) (best #f)) (if (null? l) best (loop (cdr l) (max best (car l))))))
(runs "b12 bad seed" (b12 '(1 2)))
;; level 2
(define (b20 l) (car l))
(runs "b20 car of a list that may be empty" (b20 '()))
(define (b21 v) (let loop ((i 0) (acc 0)) (if (> i (vector-length v)) acc (loop (+ i 1) (+ acc (vector-ref v i))))))  ; one too far
(runs "b21 one too far" (b21 #(1 2 3)))
(define (b22 a b) (let loop ((i 0) (acc 0)) (if (= i (vector-length a)) acc (loop (+ i 1) (+ acc (* (vector-ref a i) (vector-ref b i)))))))
(runs "b22 two lengths" (b22 #(1 2 3) #(1 2)))
(define (b23 l) (quotient (apply + l) (length l)))                           ; the average of nothing
(runs "b23 division by zero" (b23 '()))
(define (b24 v x) (let loop ((lo 0) (hi (vector-length v)))                  ; hi should be mid, lo is right: too far when lo = hi
  (if (> lo hi) #f (let* ((mid (quotient (+ lo hi) 2)) (y (vector-ref v mid))) (cond ((= x y) mid) ((< x y) (loop lo (- mid 1))) (else (loop (+ mid 1) hi)))))))
(runs "b24 binary search, off by one" (b24 #(1 3 5) 9))
(define (b25 l n) (if (= n 0) '() (cons (car l) (b25 (cdr l) (- n 1)))))
(runs "b25 take too many" (b25 '(1 2) 3))
;; level 3: no error, a wrong answer
(define (b30 a b) (if (null? a) b (b30 (cdr a) b)))                          ; "append" that forgets
(runs "b30 append that loses elements" (b30 '(1 2) '(3)))
(define (b31 v x) (let loop ((lo 0) (hi (vector-length v))) (if (>= lo hi) #f (let ((mid (quotient (+ lo hi) 2))) (cond ((= x (vector-ref v mid)) mid) ((< x (vector-ref v mid)) (loop lo mid)) (else (loop (+ mid 1) hi)))))))
(runs "b31 binary search in a vector that is not sorted" (b31 #(5 1 4) 5))
