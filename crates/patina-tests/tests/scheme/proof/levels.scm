;; Universe levels of `(patina proof)`: is one at most another, whatever numbers
;; their parameters stand for?
;;
;; The kernel decides that by cases (`level<=?`).  Here it is asked about levels
;; made at random, and the truth is found by trying: every number from 0 to 6 for
;; each of the two parameters.  Six is one more than the largest constant such a
;; level can contain, and with less the rows would report mistakes that are none.
;; The random numbers are made here, so every engine asks the same questions.
;;
;; A wrong "yes" is what matters: with one, `Type` can be put into itself, and
;; from there `False` has a proof.

(import (scheme base) (scheme cxr) (patina proof kernel) (patina proof core) (srfi 64))

(define (at-most? a b) (level<=? (core->level a) (core->level b)))
(define (equal-levels? a b) (level=? (core->level a) (core->level b)))
(define (both a b) (list (at-most? a b) (at-most? b a)))

(test-begin "proof levels")

;; ---------------------------------------------------------------------------
;; Laws, as one would write them down
;; ---------------------------------------------------------------------------

;; `imax a b` is 0 when b is 0, and the maximum otherwise.  It is the level of
;; "for all x in A, B": a statement about everything is still a statement.
(test-equal "imax with zero is zero" #t (equal-levels? '(imax u 0) 0))
(test-equal "imax with a successor is max" #t
  (equal-levels? '(imax u (succ v)) '(max u (succ v))))
(test-equal "imax is at most max, and not the other way round" '(#t #f)
  (both '(imax u v) '(max u v)))
(test-equal "imax of a level with itself" #t (equal-levels? '(imax u u) 'u))
(test-equal "imax of an imax" #t
  (equal-levels? '(imax u (imax v w)) '(imax (max u v) w)))
(test-equal "max in either order" #t (equal-levels? '(max u v) '(max v u)))
(test-equal "imax in either order" '(#f #f) (both '(imax u v) '(imax v u)))
(test-equal "a level and its successor" '(#t #f) (both 'u '(succ u)))
;; Asked as a question of its own, since "equal" is not one half of "at most".
(test-equal "a level is not equal to its successor" '(#f #f)
  (list (equal-levels? 'u '(succ u)) (equal-levels? '(succ u) 'u)))
(test-equal "nor to a level above it" #f (equal-levels? 'u '(max u v)))
(test-equal "zero and a parameter" '(#t #f) (both 0 'u))
(test-equal "one and a parameter, which can be zero" '(#f #f) (both 1 'u))
(test-equal "two parameters" '(#f #f) (both 'u 'v))
(test-equal "a successor goes into a max" #t
  (equal-levels? '(succ (max u v)) '(max (succ u) (succ v))))
(test-equal "a constant that another part covers" #t
  (equal-levels? '(max 1 (succ u)) '(succ u)))

;; Two parameters under one max, where the one that decides is not the first.
;; Chance finds these too seldom.
(test-equal "a larger offset for the second of two parameters" '(#t #t)
  (list (at-most? 'u '(max (succ v) (max u v))) (at-most? 'v '(max (succ u) (max v u)))))
(test-equal "a constant that the second of two parameters covers" '(#t #t)
  (list (at-most? '(imax 2 v) '(max u (succ v))) (at-most? '(imax 2 v) '(max (succ v) u))))
;; Where u is 0 both are 0; the smallest other u is 1.
(test-equal "the largest constant that u+1 covers, and the next" '(#t #f)
  (list (at-most? '(imax 2 u) '(succ u)) (at-most? '(imax 3 u) '(succ u))))
(test-equal "a parameter that is not replaced stays" #t
  (level=? (core->level '(max 1 w))
           (level-substitute (core->level '(max u w)) '(v u) (map core->level '(0 1)))))

;; ---------------------------------------------------------------------------
;; What is written is what is meant
;; ---------------------------------------------------------------------------

(define (again x) (level->core (core->level x)))
(test-equal "levels that print as they were written"
  '(0 1 7 u (succ u) (succ (succ u)) (max u v) (imax u v) (max (succ u) (imax 1 v)))
  (map again
       '(0 1 7 u (succ u) (succ (succ u)) (max u v) (imax u v) (max (succ u) (imax 1 v)))))
(test-equal "a successor of a number is a number" 3 (again '(succ (succ 1))))
(test-equal "imax is resolved where that needs no question" '(0 (max u 2))
  (map again '((imax u 0) (imax u 2))))

;; ---------------------------------------------------------------------------
;; At random, against trying it out
;; ---------------------------------------------------------------------------

(define seed 20261223)
(define (random n)
  (set! seed (modulo (* seed 16807) 2147483647))
  (modulo (quotient seed 8) n))
(define (random-level depth)
  (define (less) (random-level (- depth 1)))
  (case (if (= depth 0) (random 5) (random 15))
    ((0) 0) ((1) 1) ((2) 2) ((3) 'u) ((4) 'v)
    ((5 6 7) (list 'succ (less)))
    ((8 9 10) (let* ((a (less)) (b (less))) (list 'max a b)))
    (else (let* ((a (less)) (b (less))) (list 'imax a b)))))

(define (value x u v)
  (let value ((x x))
    (cond ((number? x) x)
          ((symbol? x) (if (eq? x 'u) u v))
          ((eq? (car x) 'succ) (+ 1 (value (cadr x))))
          (else (let ((a (value (cadr x))) (b (value (list-ref x 2))))
                  (if (and (eq? (car x) 'imax) (= b 0)) 0 (max a b)))))))

(define numbers '(0 1 2 3 4 5 6))
(define (every? p l) (or (null? l) (and (p (car l)) (every? p (cdr l)))))
(define (for-all-numbers p)
  (every? (lambda (u) (every? (lambda (v) (p u v)) numbers)) numbers))

(define pairs
  (let loop ((i 0) (made '()))
    (if (= i 1000)
        (reverse made)
        (let* ((a (random-level 3)) (b (random-level 2)))
          (loop (+ i 1) (cons (list a b) made))))))

;; The pairs for which the kernel's answer is not the truth, with that answer:
;; at most three of them, since one is enough to go looking.
(define (wrong answer truth)
  (let loop ((ps pairs) (found '()))
    (if (or (null? ps) (= (length found) 3))
        (reverse found)
        (let* ((a (caar ps)) (b (cadar ps))
               (said (answer (core->level a) (core->level b)))
               (true (for-all-numbers
                      (lambda (u v) (truth (value a u v) (value b u v) (value a (value b u v) 0))))))
          (loop (cdr ps)
                (if (eq? said true) found (cons (list a b 'the 'kernel 'says said) found)))))))

(test-equal "a <= b" '() (wrong level<=? (lambda (a b a-at-b) (<= a b))))
(test-equal "b <= a" '() (wrong (lambda (a b) (level<=? b a)) (lambda (a b a-at-b) (<= b a))))
;; Most pairs differ, so ask also about two that are often the same.
(test-equal "max a b = b" '()
  (wrong (lambda (a b) (level=? (level-max a b) b)) (lambda (a b a-at-b) (= (max a b) b))))
(test-equal "a with b for u and 0 for v is b" '()
  (wrong (lambda (a b) (level=? (level-substitute a '(u v) (list b level-zero)) b))
         (lambda (a b a-at-b) (= a-at-b b))))

;; A level that is a part of the other one, the same object in memory.
(test-equal "a level and the one above it" '(#f #f #t #f)
  (let* ((a (level-max (level-param 'u) (level-succ (level-param 'v)))) (b (level-succ a)) (c (level-succ b)))
    (list (level=? b c) (level=? c b) (level<=? b c) (level<=? c b))))

;; ---------------------------------------------------------------------------
;; Every question ends
;; ---------------------------------------------------------------------------

;; Each level uses the one before twice, so as a tree this has 2^60 leaves.  The
;; kernel counts its steps and gives up; that is no answer, and says so.
(define (doubling start)
  (let loop ((i 0) (l start))
    (if (= i 60) l (loop (+ i 1) (level-max l (level-succ l))))))
(define (maximum names)
  (if (null? (cdr names)) (car names) (list 'max (car names) (maximum (cdr names)))))
(define letters '(a b c d e f g h i j k l m n o p q r s t u v w x y z))
(define-syntax outcome
  (syntax-rules ()
    ((_ question) (guard (e ((error-object? e) (error-object-message e))) question))))

(set-step-limit! 20000)
(define gave-up "(kernel) gave up; steps allowed:")
(test-equal "levels that double sixty times" gave-up
  (outcome (level=? (doubling (level-param 'u)) (doubling (level-param 'u)))))
(test-equal "the same without a parameter" gave-up
  (outcome (level<=? (doubling level-zero) (doubling level-zero))))
(test-equal "one of them and a small one" gave-up
  (outcome (level=? (doubling (level-param 'u)) (level-param 'v))))
(test-equal "something to put into it" gave-up
  (outcome (level-substitute (doubling (level-param 'u)) '(u) (list level-zero))))
(test-equal "nothing to put in, so nothing to walk over" #t
  (outcome (let ((l (doubling level-zero))) (eq? l (level-substitute l '(u) (list level-zero))))))
;; Zero or not, for each parameter: that doubles with each.
(test-equal "twenty-six parameters" gave-up
  (outcome (equal-levels? (maximum letters) (maximum (reverse letters)))))
(test-equal "and the next question has a full supply of steps again" #t
  (outcome (at-most? 'u '(max v u))))

(test-end)
