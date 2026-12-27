;;; The arithmetic of (patina typed): can sums of whole numbers all be at least 0?  (#1311)
;;; Each answer is held against trying: a no has a proof that somebody else can read, and there are
;;; no small numbers for which everything is true.
(import (scheme base) (scheme write) (patina typed arithmetic) (srfi 64))
(test-begin "typed-arithmetic")

(define (ask . facts)                   ; no, or numbers for which all of it is true, or unknown
  (let ((answer (solve facts 3000)))
    (case (car answer)
      ((no) (if (absurd? (conclusion (cdr answer) facts)) 'no 'a-wrong-proof))
      ((yes) (or (example answer) 'yes))
      (else 'unknown))))

;;; The examples of chapter 10.
(test-equal "the need of dot-product follows" 'no
  (ask '(0 (i . 1)) '(-1 (n . 1) (i . -1)) '(0 (m . 1) (n . -1)) '(0 (i . 1) (m . -1))))
(test-equal "a loop that goes one too far" '((i . 0) (n . 0))
  (ask '(0 (i . 1)) '(0 (n . 1) (i . -1)) '(0 (i . 1) (n . -1))))
(test-equal "the middle of a binary search" 'no
  (ask '(-1 (hi . 1) (lo . -1)) '(0 (hi . 1) (lo . -1) (q . -2)) '(0 (lo . 1) (q . 1) (hi . -1))))
(test-equal "2x is not 1" 'no (ask '(-1 (x . 2)) '(1 (x . -2))))
(test-equal "x is not 2y and 2z + 1" 'no
  (ask '(0 (x . 1) (y . -2)) '(0 (x . -1) (y . 2)) '(-1 (x . 1) (z . -2)) '(1 (x . -1) (z . 2))))
(test-equal "nothing is known" '() (ask))
(test-equal "-1 is not at least 0" 'no (ask '(-1)))
(test-equal "0 is" '() (ask '(0)))
(test-equal "an unknown can be any data" 'no
  (ask '(0 ((length v) . 1)) '(-1 ((length v) . -1))))
(test-equal "the order of the terms does not matter" 'no
  (ask '(0 (x . 1) (y . 1)) '(-1 (y . -1) (x . -1))))

;;; Sums.
(test-equal "added up" '(7 (x . 1) (z . -3))
  (combine 1 '(1 (x . 1) (y . 3)) 3 '(2 (y . -1) (z . -1))))
(test-equal "times nothing" '(0) (combine 0 '(5 (x . 2)) 0 '(3 (y . 1))))
(test-equal "the factor of an unknown" '(2 0) (list (factor 'x '(1 (x . 2))) (factor 'y '(1 (x . 2)))))
(test-assert "true in an example" (true-in? '((x . 3)) '(-3 (x . 1))))
(test-assert "not true in another one" (not (true-in? '((x . 2)) '(-3 (x . 1)))))

;;; What is no proof.
(define two '((0 (x . 1)) (-1 (x . -1))))
(define (proved p) (conclusion p two))
(test-equal "added" '(-1) (proved '(added 1 (known (0 (x . 1))) 1 (known (-1 (x . -1))))))
(test-equal "something that nobody has said" #f (proved '(known (-5))))
(test-equal "times a number below 0" #f
  (proved '(added -1 (known (0 (x . 1))) 1 (known (0 (x . 1))))))
(test-equal "times a half" #f (proved '(added 1/2 (known (0 (x . 1))) 1 (known (0 (x . 1))))))
(test-equal "divided by what does not divide it" #f (proved '(divided 2 (known (0 (x . 1))))))
(test-equal "divided by 0" #f (proved '(divided 0 (known (0 (x . 1))))))
(test-equal "divided by less than 0" #f (proved '(divided -1 (known (0 (x . 1))))))
(test-equal "an unknown step" #f (proved '(because)))
(test-equal "a part that proves nothing" #f
  (proved '(added 1 (known (0 (x . 1))) 1 (added 1 (known (-7)) 1 (known (0 (x . 1)))))))
(test-equal "rounded down" '(-2 (x . 1)) (conclusion '(divided 3 (known (-4 (x . 3)))) '((-4 (x . 3)))))
(test-assert "0 is not absurd" (not (absurd? '(0))))
(test-assert "-1 + x is not absurd" (not (absurd? '(-1 (x . 1)))))
(test-assert "no proof is not absurd" (not (absurd? #f)))

;;; A limit for the work, and the same answer each time.
(test-equal "too much work" '(unknown)
  (solve '((0 (x . 1)) (0 (x . 1) (y . 1)) (9 (x . -1)) (8 (x . -1) (y . -1)) (3 (y . 2) (x . -3))) 5))
(test-assert "the work is counted" (< 0 (begin (solve two 100) steps-taken) 100))

;;; Random systems, held against all small numbers.
(define seed 20271227)
(define (random n)                      ; from 0 on, below n
  (set! seed (floor-remainder (+ (* seed 1103515245) 12345) 2147483648))
  (floor-remainder (quotient seed 65536) n))
(define (times n f) (if (= n 0) '() (let ((x (f))) (cons x (times (- n 1) f)))))
(define (any-of? p l) (and (pair? l) (or (p (car l)) (any-of? p (cdr l)))))
(define (all-of? p l) (not (any-of? (lambda (x) (not (p x))) l)))
(define (some-numbers xs try)           ; do numbers from -5 to 5 exist for which (try e) is so?
  (let next ((xs xs) (e '()))
    (if (null? xs) (try e)
        (let loop ((n -5)) (and (<= n 5) (or (next (cdr xs) (cons (cons (car xs) n) e)) (loop (+ n 1))))))))
(define (random-system xs largest)
  (define (term x) (let ((k (- (random (+ 1 (* 2 largest))) largest))) (if (= k 0) '() (list (cons x k)))))
  (times (+ 2 (random 5)) (lambda () (cons (- (random 9) 5) (apply append (map term xs))))))
(define counted (map (lambda (what) (cons what 0)) '(no yes open wrong)))
(define (count! what) (let ((c (assq what counted))) (set-cdr! c (+ 1 (cdr c)))))
(define (try-one xs largest . products) ; products: these are unknowns as well
  (let* ((facts (random-system (append products xs) largest)) (answer (apply ask facts))
         (true? (lambda (e) (all-of? (lambda (s) (true-in? e s)) facts))))
    (cond ((pair? answer) (count! (if (true? answer) 'yes 'wrong)))
          ((eq? answer 'no) (count! (if (some-numbers xs true?) 'wrong 'no)))
          ((null? answer) (count! (if (true? '()) 'yes 'wrong)))
          ((eq? answer 'a-wrong-proof) (count! 'wrong))
          (else (count! 'open)))))
(define (count-of what) (cdr (assq what counted)))
(times 400 (lambda () (try-one '(x y) 3)))
(times 200 (lambda () (try-one '(x y z) 2)))
(test-equal "nothing is wrong" 0 (count-of 'wrong))
(test-assert "often the answer is no" (< 100 (count-of 'no)))
(test-assert "and often yes" (< 100 (count-of 'yes)))
(test-assert "and seldom none" (< (count-of 'open) 20))

;;; Products of unknowns.
(define xy '(times x y))
(test-equal "a product of sums" '(2 (x . 2) (y . 1) ((times x y) . 1)) (multiply '(1 (x . 1)) '(2 (y . 1))))
(test-equal "in one order" (multiply '(0 (b . 1)) '(0 ((f a) . 1))) (multiply '(0 ((f a) . 1)) '(0 (b . 1))))
(test-equal "nothing is left" '(-1 ((times x x) . 1)) (multiply '(1 (x . 1)) '(-1 (x . 1))))
(test-equal "too many factors" #f (multiply '(0 ((times a b c) . 1)) '(0 ((times a b) . 1))))
(test-equal "two numbers that are not below 0" 'no (ask '(0 (x . 1)) '(0 (y . 1)) (list -1 (cons xy -1))))
(test-equal "a square" 'no (ask '(-1 ((times x x) . -1))))
(test-equal "the place in a table" 'no  ; x < w, y < h, and w*y + x >= w*h
  (ask '(0 (x . 1)) '(0 (w . 1)) '(-1 (w . 1) (x . -1)) '(0 (y . 1)) '(-1 (h . 1) (y . -1))
       '(0 ((times w y) . 1) (x . 1) ((times h w) . -1))))
(test-assert "one too far: here are numbers"
  (not (eq? 'no (ask '(0 (x . 1)) '(0 (w . 1)) '(0 (w . 1) (x . -1)) '(0 (y . 1)) '(-1 (h . 1) (y . -1))
                     '(0 ((times w y) . 1) (x . 1) ((times h w) . -1))))))
(define facts-of-two (list '(0 (x . 1)) '(-1 (y . 1))))
(test-equal "a proof with a product" (list 0 '(x . -1) (cons xy 1))
  (conclusion '(product (known (0 (x . 1))) (known (-1 (y . 1)))) facts-of-two))
(test-equal "a product of what nobody knows" #f
  (conclusion '(product (known (0 (x . 1))) (known (-2 (y . 1)))) facts-of-two))
(set! counted (map (lambda (what) (cons what 0)) '(no yes open wrong)))
(times 150 (lambda () (try-one '(x y) 2 xy)))
(times 100 (lambda () (try-one '(x y) 2 xy '(times x x))))
(test-equal "nothing is wrong with products" 0 (count-of 'wrong))
(test-assert "often the answer is no, with products" (< 50 (count-of 'no)))

;;; Long chains: x1 < x2 < ... < x40 < x1 + 39.  A proof has many parts, and each is read once.
(define (chain n)
  (define (x i) (list 'x i))
  (cons (list (- n 2) (cons (x 1) 1) (cons (x n) -1))
        (let next ((i 1))
          (if (= i n) '() (cons (list -1 (cons (x (+ i 1)) 1) (cons (x i) -1)) (next (+ i 1)))))))
(test-equal "a chain of 40" 'no (apply ask (chain 40)))
(test-assert "without the last link" (pair? (apply ask (cdr (chain 40)))))
(test-end)
