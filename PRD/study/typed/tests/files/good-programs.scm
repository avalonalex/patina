;;; Programs that never go wrong.  A type system for Scheme should be able to say so,
;;; with as few type lines as possible.  Every one of them is plain R7RS.
(import (scheme base) (scheme char) (scheme cxr) (scheme write))

;; g01  a loop over a list
(define (sum l)
  (if (null? l) 0 (+ (car l) (sum (cdr l)))))

;; g02  the same with an accumulator and a named let
(define (sum2 l)
  (let loop ((l l) (acc 0))
    (if (null? l) acc (loop (cdr l) (+ acc (car l))))))

;; g03  a table: assq answers a pair or #f, and both are looked at
(define prices '((tea . 3) (cake . 5)))
(define (price what)
  (let ((entry (assq what prices)))
    (if entry (cdr entry) 0)))

;; g04  polymorphic, higher-order
(define (my-map f l)
  (if (null? l) '() (cons (f (car l)) (my-map f (cdr l)))))
(define (my-filter keep? l)
  (cond ((null? l) '())
        ((keep? (car l)) (cons (car l) (my-filter keep? (cdr l))))
        (else (my-filter keep? (cdr l)))))
(define (my-fold f seed l)
  (if (null? l) seed (my-fold f (f (car l) seed) (cdr l))))
(define (compose f g) (lambda (x) (f (g x))))
(define squares (my-map (lambda (x) (* x x)) '(1 2 3)))
(define total (my-fold + 0 squares))
(define names (my-map symbol->string '(a b c)))

;; g05  what a test tells: one variable, several kinds of value
(define (width x)
  (cond ((string? x) (string-length x))
        ((symbol? x) (string-length (symbol->string x)))
        ((integer? x) 8)
        (else 0)))
(define (first-integer l)               ; the first integer of a mixed list, or #f
  (cond ((null? l) #f)
        ((integer? (car l)) (car l))
        (else (first-integer (cdr l)))))

;; g06  records
(define-record-type circle (make-circle radius) circle? (radius circle-radius))
(define-record-type box (make-box width height) box? (width box-width) (height box-height set-box-height!))
(define (area shape)
  (if (circle? shape)
      (* 3 (circle-radius shape) (circle-radius shape))
      (* (box-width shape) (box-height shape))))

;; g07  an evaluator: programs as S-expressions, tagged by a symbol
;;      expression = integer | (add expression expression) | (if0 expression expression expression)
(define (evaluate e)
  (cond ((integer? e) e)
        ((eq? (car e) 'add) (+ (evaluate (cadr e)) (evaluate (caddr e))))
        (else (if (= 0 (evaluate (cadr e)))
                  (evaluate (caddr e))
                  (evaluate (cadddr e))))))

;; g08  assignment
(define (make-counter)
  (let ((n 0))
    (lambda () (set! n (+ n 1)) n)))
(define (index-of x l)
  (define i 0)
  (define found #f)
  (for-each (lambda (y) (if (and (not found) (eqv? x y)) (set! found i)) (set! i (+ i 1))) l)
  found)

;; g09  any number of arguments
(define (largest first . rest)
  (my-fold (lambda (a b) (if (< a b) b a)) first rest))
(define (add-all . numbers) (apply + numbers))

;; g10  indices: no vector-ref here can fail
(define (vector-sum v)
  (let loop ((i 0) (acc 0))
    (if (= i (vector-length v)) acc (loop (+ i 1) (+ acc (vector-ref v i))))))
(define (vector-reverse! v)
  (let loop ((i 0) (j (- (vector-length v) 1)))
    (if (< i j)
        (let ((t (vector-ref v i)))
          (vector-set! v i (vector-ref v j))
          (vector-set! v j t)
          (loop (+ i 1) (- j 1))))))
(define (binary-search v x)             ; v is sorted; the index of x, or #f
  (let loop ((lo 0) (hi (vector-length v)))
    (if (>= lo hi)
        #f
        (let* ((mid (quotient (+ lo hi) 2)) (y (vector-ref v mid)))
          (cond ((= x y) mid)
                ((< x y) (loop lo mid))
                (else (loop (+ mid 1) hi)))))))

;; g11  two vectors: they must have the same length
(define (dot-product a b)
  (let loop ((i 0) (acc 0))
    (if (= i (vector-length a)) acc (loop (+ i 1) (+ acc (* (vector-ref a i) (vector-ref b i)))))))

;; g12  lists that know their length
(define (my-append a b)                 ; its length is the sum of the two
  (if (null? a) b (cons (car a) (my-append (cdr a) b))))
(define (take l n)                      ; wants 0 <= n <= (length l)
  (if (= n 0) '() (cons (car l) (take (cdr l) (- n 1)))))
(define (zip a b)                       ; wants two lists of the same length
  (if (null? a) '() (cons (cons (car a) (car b)) (zip (cdr a) (cdr b)))))

;; g13  a matrix in one vector: the index is (+ (* i width) j), which is not linear
(define (matrix-ref cells width height i j)   ; wants 0 <= i < height, 0 <= j < width, length = width * height
  (vector-ref cells (+ (* i width) j)))

;; g14  control
(define (find-first keep? l)
  (call-with-current-continuation
   (lambda (return)
     (for-each (lambda (x) (if (keep? x) (return x))) l)
     #f)))
(define (safe-divide a b)
  (guard (e (#t #f))
    (if (= b 0) (raise 'zero) (quotient a b))))
(define (min-max l)                     ; of a list that is not empty
  (let loop ((l (cdr l)) (lo (car l)) (hi (car l)))
    (if (null? l)
        (values lo hi)
        (loop (cdr l) (min lo (car l)) (max hi (car l))))))

;; g15  text
(define (split-words s)                 ; "a bc" => ("a" "bc")
  (let loop ((i (- (string-length s) 1)) (word '()) (words '()))
    (cond ((< i 0) (if (null? word) words (cons (list->string word) words)))
          ((char-whitespace? (string-ref s i))
           (loop (- i 1) '() (if (null? word) words (cons (list->string word) words))))
          (else (loop (- i 1) (cons (string-ref s i) word) words)))))

;; g16  a binary tree, with any kind of thing at the nodes
(define-record-type node (make-node left key right) node? (left node-left) (key node-key) (right node-right))
(define (insert x less? t)
  (cond ((null? t) (make-node '() x '()))
        ((less? x (node-key t)) (make-node (insert x less? (node-left t)) (node-key t) (node-right t)))
        (else (make-node (node-left t) (node-key t) (insert x less? (node-right t))))))
(define (tree->list t)
  (if (null? t) '() (my-append (tree->list (node-left t)) (cons (node-key t) (tree->list (node-right t))))))

(for-each (lambda (x) (write x) (newline))
  (list (sum '(1 2 3)) (sum2 '(1 2 3)) (price 'tea) (price 'ale) squares total names (width "abc") (width 'abcd) (width 7) (width #\a)
        (first-integer '(a "b" 3 4)) (area (make-circle 2)) (area (make-box 2 3)) (evaluate '(if0 (add 1 -1) (add 2 3) 9))
        (let ((c (make-counter))) (c) (c)) (index-of 'c '(a b c d)) (largest 3 9 2) (add-all 1 2 3)
        (vector-sum #(1 2 3)) (let ((v (vector 1 2 3))) (vector-reverse! v) v) (binary-search #(1 3 5 7) 5) (binary-search #(1 3 5 7) 4)
        (dot-product #(1 2 3) #(4 5 6)) (my-append '(1 2) '(3)) (take '(1 2 3) 2) (zip '(1 2) '(a b)) (matrix-ref #(1 2 3 4 5 6) 3 2 1 1)
        (find-first even? '(1 3 4 6)) (safe-divide 7 2) (safe-divide 7 0) (call-with-values (lambda () (min-max '(3 1 4))) list)
        (split-words " a bc d") (tree->list (insert 2 < (insert 1 < (insert 3 < '()))))))
