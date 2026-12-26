;; The type of a value that is written in a program, `type-of-datum`.
;;
;; It says much: 5 is a 5, and (1 "x") a (List 1 "x").  Three things are less exact.  Into a vector
;; another value can be written.  Of a long list only what the elements have in common is of
;; interest: a table with a thousand lines is a list of lines.  And a value can contain itself, or
;; be so large that nobody would wait for its type.

(import (scheme base) (scheme write) (patina typed types) (srfi 64))

(test-begin "typed constants")

(define (text x) (let ((port (open-output-string))) (write x port) (get-output-string port)))
(define (type t) (parse t standard-types))

(for-each
 (lambda (l) (test-equal (text (car l)) (cadr l) (show (type-of-datum (car l)))))
 '((7 7) (0 0) (-7 -7) (1/2 Fraction) (0.5 Float) (3.0 Float) (tea 'tea) ("tea" "tea")
   (#\t Char) (#t #t) (#f #f) (() '()) (#u8(1 2) Bytevector)
   ((1 . a) (Pairof 1 'a)) ((1 2 "x") (List 1 2 "x")) ((1 2 . "x") (Pairof 1 (Pairof 2 "x")))
   (((a) #f) (List (List 'a) #f))
   ;; symbols that this library uses itself
   ((or fn var use) (List 'or 'fn 'var 'use)) ((var 1) (List 'var 1))
   (#() (Vectorof Nothing)) (#(1 2) (Vectorof Integer)) (#(1 a) (Vectorof (U Integer Symbol)))
   (#(#f) (Vectorof Boolean)) (#("x" 1/2) (Vectorof (U String Fraction)))
   (#((1) 2) (Vectorof (U (List 1) Integer)))
   ;; the ninth element makes a list long
   ((1 2 3 4 5 6 7 8) (List 1 2 3 4 5 6 7 8))
   ((1 2 3 4 5 6 7 8 0) (Pairof Natural (Listof Natural)))
   ((1 2 3 4 5 6 7 8 -9) (Pairof Integer (Listof Integer)))
   ((1 a b 2 a 3 b -4 a) (Pairof (U 'a 'b Integer) (Listof (U 'a 'b Integer))))
   ;; a symbol in front can be a tag, and is no element like the others
   ((sum 1 2 3 4 5 6 7 8) (Pairof 'sum (Pairof Natural (Listof Natural))))
   ((a a a a a a a a a) (Pairof 'a (Pairof 'a (Listof 'a))))
   (((add 1 2) (add 3 4) (neg 5) (neg 6) (add 7 8) (neg 9) (neg 0) (neg 1) (neg 2))
    (Pairof (U (List 'add Natural Natural) (List 'neg Natural))
            (Listof (U (List 'add Natural Natural) (List 'neg Natural)))))))

(test-equal "\"tea\" or a string" 'String (show (join (type-of-datum "tea") (type 'String))))

(define (rows n row)                    ; ((row n) ... (row 2) (row 1))
  (let next ((i 1) (l '())) (if (> i n) l (next (+ i 1) (cons (row i) l)))))
(define (word i) (string->symbol (string-append "w" (number->string i))))
(define (sign i) (if (even? i) 'add 'neg))
(define (mixed i n)                     ; n numbers and strings, in another way for each i
  (if (= n 0) '() (cons (if (even? i) i "odd") (mixed (quotient i 2) (- n 1)))))
(define (list-of t) (list 'Pairof t (list 'Listof t)))
(for-each
 (lambda (l) (test-equal (car l) (cadr l) (show (type-of-datum (cadr (cdr l))))))
 (list
  (list "a table with few words" (list-of '(U (List 'add Natural) (List 'neg Natural)))
        (rows 300 (lambda (i) (list (sign i) i))))
  (list "a table with many words" (list-of '(List Symbol String))
        (rows 300 (lambda (i) (list (word i) (number->string i)))))
  (list "the same as a vector" '(Vectorof (U (List 'add Natural) (List 'neg Natural)))
        (list->vector (rows 100 (lambda (i) (list (sign i) i)))))
  (list "more than 30 kinds of lines" (list-of 'Any) (rows 40 (lambda (i) (mixed i 6))))
  (list "one more kind of element" (list-of '(U Natural "x"))
        (rows 9 (lambda (i) (if (= i 4) "x" i))))))

(define (circle)                        ; #0=(1 2 . #0#)
  (let ((l (list 1 2))) (set-cdr! (cdr l) l) l))
(define (knot)                          ; #0=(#0# 2 3 4 5 6 7 8 9)
  (let ((l (list 1 2 3 4 5 6 7 8 9))) (set-car! l l) l))
(define (tree)                          ; #0=(#0# . #0#)
  (let ((l (list 1))) (set-car! l l) (set-cdr! l l) l))
(define (ring)                          ; #0=#(#0# 2)
  (let ((v (vector 1 2))) (vector-set! v 0 v) v))
(define (deep n) (if (= n 0) 'end (list (deep (- n 1)))))      ; (((end)))
(for-each
 (lambda (l)
   (test-equal (car l) (cadr (cdr l)) (fits? (type-of-datum (cadr l)) (type (car (cddr (cdr l)))))))
 (list (list "a list" '(1 2 3) #t '(Listof Natural))
       (list "no list of numbers" '(1 2 "x") #f '(Listof Integer))
       (list "a float" 3.0 #f 'Integer) (list "a string" "tea" #t 'String)
       (list "no symbol" "tea" #f 'Symbol)
       (list "what cannot be written" car #f 'Integer)
       (list "a tree" '((1 (2)) 3) #t '(Listof (U Integer (Listof Any))))
       (list "eight numbers after a tag" '(sum 1 2 3 4 5 6 7 8) #t '(Pairof 'sum (Listof Integer)))
       (list "() is a list of anything" '() #t '(Listof String))
       ;; there is no place in it where a wrong value could be written
       (list "an empty vector" '#() #t '(Vectorof Integer))
       (list "an empty vector again" '#() #t '(Vectorof String))
       (list "another vector" '#(1) #f '(Vectorof Any))
       (list "nine vectors" (rows 9 vector) #t '(Listof (Vectorof Integer)))
       (list "a circle" (circle) #t '(Pairof 1 (Pairof 2 (Pairof 1 Any))))
       (list "a circle is no list" (circle) #f '(Listof Integer))
       (list "a knot" (knot) #t '(Pairof Any (Listof Any)))
       (list "a tree without leaves" (tree) #t '(Pairof (Pairof Any Any) Any))
       (list "a ring" (ring) #t 'Vector)
       (list "2000 parentheses" (deep 2000) #t '(List (List (List Any))))))
(define (parts t) (if (pair? t) (+ (parts (car t)) (parts (cdr t))) 1))
(test-equal "the type of a circle is not endless" #t
  (< (parts (show (type-of-datum (circle)))) 10000))

(test-end)
