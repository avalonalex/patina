;; `eq?` on flonums, and what looks its keys up by it (5f.5 on #1058).
;; R7RS §6.1 leaves `eq?` on numbers to the implementation. Since 5f.5 a
;; flonum of magnitude 2^-255 to 2^257 is a word of its own here, and the
;; zeros, the infinities and the NaN an operation answers have one object
;; each, so two that are `eqv?` are `eq?`. Any other flonum is an object of
;; its own, as every flonum is under chibi 0.12 and Gauche 0.9.15; the rows
;; say so for those too. Nothing here is a promise to a program: a portable
;; one compares numbers with `eqv?` or `=`. The second half holds `eqv?` and
;; `equal?` to what they answered before.

(import (scheme base) (scheme inexact) (srfi 64)
        (only (srfi 69) make-hash-table hash-table-set! hash-table-ref/default))

(test-begin "flonum-identity")

;; Worked out at run time, so that no reader or compiler shares a literal.
(define (sum a b) (+ a b))
(define (product a b) (* a b))
(define inf (product 1e300 1e300))
(define nan (sum inf (- inf)))

(test-eq "equal flonums that were computed" #t
  (eq? (sum 1.0 0.5) (sum 2.0 -0.5)))
(test-eq "equal negative flonums" #t
  (eq? (sum -1.0 -0.5) (sum -2.0 0.5)))
(test-eq "two positive zeros" #t (eq? (sum 1.0 -1.0) (product 0.0 1.0)))
(test-eq "two negative zeros" #t (eq? (product -1.0 0.0) (product 0.0 -2.0)))
(test-eq "two infinities of one sign" #t (eq? inf (product 2.0 inf)))
(test-eq "two NaNs that were computed" #t (eq? nan (product 0.0 inf)))
(test-eq "a flonum read back from a vector" #t
  (let ((v (vector (sum 1.0 0.5))))
    (eq? (vector-ref v 0) (sum 2.0 -0.5))))

(test-eq "zeros of two signs differ" #f (eq? (sum 1.0 -1.0) (product -1.0 0.0)))
(test-eq "infinities of two signs differ" #f (eq? inf (- inf)))
(test-eq "neighbouring flonums differ" #f (eq? 1.0 (sum 1.0 2.220446049250313e-16)))
(test-eq "a flonum is no exact number" #f (eq? (sum 1.0 1.0) 2))
(test-eq "a large flonum is an object of its own" #f
  (eq? (product 1e150 1e150) (product 1e150 1e150)))
(test-eq "a small flonum is an object of its own" #f
  (eq? (product 1e-150 1e-150) (product 1e-150 1e-150)))
(test-eq "a flonum is itself" #t (let ((x (product 1e150 1e150))) (eq? x x)))

;; What compares by `eq?` finds an equal flonum in the same cases.
(test-equal "memq finds an equal flonum" '(1.5 2.5)
  (memq (sum 1.0 0.5) (list 0.5 (sum 2.0 -0.5) 2.5)))
(test-equal "assq finds an equal flonum" '(1.5 . a)
  (assq (sum 1.0 0.5) (list (cons (sum 2.0 -0.5) 'a))))
(test-equal "memq does not find an equal large flonum" #f
  (memq (product 1e150 1e150) (list (product 1e150 1e150))))

(define (look-up key same)
  (let ((table (make-hash-table eq?)))
    (hash-table-set! table key 'found)
    (hash-table-ref/default table same 'missing)))

(test-eq "an eq? table finds an equal flonum" 'found
  (look-up (sum 1.0 0.5) (sum 2.0 -0.5)))
(test-eq "an eq? table finds a zero" 'found
  (look-up (sum 1.0 -1.0) (product 0.0 1.0)))
(test-eq "an eq? table tells the zeros apart" 'missing
  (look-up (sum 1.0 -1.0) (product -1.0 0.0)))
(test-eq "an eq? table does not find an equal large flonum" 'missing
  (look-up (product 1e150 1e150) (product 1e150 1e150)))

;; `eqv?` and `equal?` answer as they did, whichever form a flonum has: by
;; its bits, and never for an exact number.
(define values-of-each-kind
  (list (sum 1.0 0.5) (sum -1.0 -0.5) (sum 1.0 -1.0) (product -1.0 0.0)
        inf (- inf) (product 1e300 1.0) (product 1e-300 1.0) 5e-324 2 3/2))
(define the-same-again
  (list (sum 2.0 -0.5) (sum -2.0 0.5) (product 0.0 1.0) (product 0.0 -2.0)
        (product 2.0 inf) (product -2.0 inf) (product 5e299 2.0)
        (product 5e-301 2.0) 5e-324 2 3/2))

(define (agree same?)
  (let row ((as values-of-each-kind) (i 0))
    (or (null? as)
        (and (let column ((bs the-same-again) (j 0))
               (or (null? bs)
                   (and (eq? (same? (car as) (car bs)) (= i j))
                        (column (cdr bs) (+ j 1)))))
             (row (cdr as) (+ i 1))))))

(test-assert "eqv? of every two flonums is as before" (agree eqv?))
(test-assert "equal? of every two flonums is as before" (agree equal?))
(test-eq "case finds a flonum" 'yes
  (case (sum 1.0 0.5) ((1.5) 'yes) (else 'no)))
(test-eq "eqv? of two NaNs that were computed" #t (eqv? nan (product 0.0 inf)))

(test-end)
