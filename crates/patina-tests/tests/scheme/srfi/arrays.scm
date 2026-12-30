;; SRFI 231: continuations that come back into a procedure that builds or walks
;; an array (#1541), and the bounds of what `array-append` returns (#1544).
;;
;; The SRFI, "This SRFI and call-with-current-continuation": "It is intended
;; that all procedures in this library whose names do not end with an
;; exclamation point (!) be implemented in a call/cc-safe way." The bundled
;; implementation is chibi's. It filled an array that it had already returned,
;; and in three dimensions it changed the index that a continuation needs.
;;
;; Conformance is not this file's job: chibi's suite of 579 assertions runs in
;; `upstream_srfi_suites.rs`.

(import (scheme base) (srfi 231) (srfi 64))

(test-begin "arrays")

;; The number of an element, 0, 1, 2 ..., in the order of the multi-indices.
(define (number-in dimensions)
  (lambda multi-index
    (let loop ((index multi-index) (dimensions (vector->list dimensions)) (n 0))
      (if (null? index)
          n
          (loop (cdr index) (cdr dimensions)
                (+ (* n (car dimensions)) (car index)))))))

;; Calls `build` with a procedure that makes a computed array whose elements are
;; their numbers from `base` on. The program takes a continuation in the
;; element whose value is 1, and when `build` has returned, goes back there with
;; the value 20. The answer is both results, as `show` gives them. The first is
;; shown after the second is there.
(define (build-and-come-back build show)
  (let ((k #f) (results '()))
    (define (computed dimensions base)
      (let ((number (number-in dimensions)))
        (make-array (make-interval dimensions)
                    (lambda multi-index
                      (let ((x (+ base (apply number multi-index))))
                        (call-with-current-continuation
                          (lambda (c)
                            (if (and (= x 1) (not k)) (set! k c))
                            x)))))))
    (let ((result (build computed)))
      (set! results (cons result results))
      (if (null? (cdr results))
          (k 20)
          (map show (reverse results))))))

(define (itself x) x)

;; ─── Procedures that build an array ──────────────────────────────────────────

(test-equal "array-copy" '((0 1 2) (0 20 2))
  (build-and-come-back (lambda (computed) (array-copy (computed '#(3) 0)))
                       array->list))
(test-equal "array-copy in three dimensions" '((0 1 2 3) (0 20 2 3))
  (build-and-come-back (lambda (computed) (array-copy (computed '#(2 1 2) 0)))
                       array->list))
(test-equal "array-copy into a storage class" '((0 1 2) (0 20 2))
  (build-and-come-back
    (lambda (computed) (array-copy (computed '#(3) 0) u8-storage-class))
    array->list))
(test-equal "array-append" '((0 1 10 11) (0 20 10 11))
  (build-and-come-back
    (lambda (computed)
      (array-append 0 (list (computed '#(2) 0) (computed '#(2) 10))))
    array->list))
(test-equal "array-stack" '((0 10 1 11) (0 10 20 11))
  (build-and-come-back
    (lambda (computed)
      (array-stack 1 (list (computed '#(2) 0) (computed '#(2) 10))))
    array->list))
;; The elements of these two are arrays: a computed one in a computed array.
(define (array-of-arrays computed)
  (make-array (make-interval '#(2)) (lambda (i) (computed '#(2) (* 10 i)))))
(test-equal "array-block" '((0 1 10 11) (0 20 10 11))
  (build-and-come-back
    (lambda (computed) (array-block (array-of-arrays computed)))
    array->list))
(test-equal "array-decurry" '((0 1 10 11) (0 20 10 11))
  (build-and-come-back
    (lambda (computed) (array-decurry (array-of-arrays computed)))
    array->list))

;; Here the continuation is in the array of arrays, not in its elements.
(test-equal "array-block, back into the array of arrays" '((0 0 1 1) (0 0 7 7))
  (let ((k #f) (results '()))
    (define (constant n) (make-array (make-interval '#(2)) (lambda (i) n)))
    (let ((result (array-block
                    (make-array (make-interval '#(2))
                                (lambda (i)
                                  (constant
                                    (call-with-current-continuation
                                      (lambda (c) (if (= i 1) (set! k c)) i))))))))
      (set! results (cons result results))
      (if (null? (cdr results))
          (k 7)
          (map array->list (reverse results))))))

;; The second call of the projection finds how far apart two elements of a
;; column are. It answers 2, and when it comes back, 3.
(test-equal "specialized-array-share" '((0 1 2 3) (0 1 3 4))
  (let ((k #f) (calls 0) (results '())
        (source (list->array (make-interval '#(6)) '(0 1 2 3 4 5))))
    (let ((shared (specialized-array-share
                    source (make-interval '#(2 2))
                    (lambda (i j)
                      (set! calls (+ calls 1))
                      (+ j (* i (if (= calls 2)
                                    (call-with-current-continuation
                                      (lambda (c) (set! k c) 2))
                                    (if (null? results) 2 3))))))))
      (set! results (cons shared results))
      (if (null? (cdr results))
          (k 3)
          (map array->list (reverse results))))))

;; ─── Procedures that walk over an array ──────────────────────────────────────

(test-equal "array->list" '((0 1 2 3) (0 20 2 3))
  (build-and-come-back (lambda (computed) (array->list (computed '#(2 1 2) 0)))
                       itself))
(test-equal "array->vector" '(#(0 1 2 3) #(0 20 2 3))
  (build-and-come-back (lambda (computed) (array->vector (computed '#(2 1 2) 0)))
                       itself))
(test-equal "array->vector*" '(#(#(0 1) #(2 3)) #(#(0 20) #(2 3)))
  (build-and-come-back (lambda (computed) (array->vector* (computed '#(2 2) 0)))
                       itself))
(test-equal "array-fold-left" '((3 2 1 0) (3 2 20 0))
  (build-and-come-back
    (lambda (computed)
      (array-fold-left (lambda (xs x) (cons x xs)) '() (computed '#(2 1 2) 0)))
    itself))
(test-equal "array-fold-right" '((0 1 2 3) (0 20 2 3))
  (build-and-come-back
    (lambda (computed) (array-fold-right cons '() (computed '#(2 1 2) 0)))
    itself))
(test-equal "array-fold-right in one dimension" '((0 1 2 3) (0 20 2 3))
  (build-and-come-back
    (lambda (computed) (array-fold-right cons '() (computed '#(4) 0)))
    itself))
(test-equal "array-reduce" '(6 25)
  (build-and-come-back (lambda (computed) (array-reduce + (computed '#(2 1 2) 0)))
                       itself))
;; Each element after the one that comes back is seen again, once.
(test-equal "interval-for-each" '((0 0 0) (0 0 1) (1 0 0) (1 0 1) (1 0 0) (1 0 1))
  (let ((k #f) (seen '()))
    (interval-for-each
      (lambda multi-index
        (set! seen (cons multi-index seen))
        (call-with-current-continuation
          (lambda (c) (if (= 2 (length seen)) (set! k c)))))
      (make-interval '#(2 1 2)))
    (if (= 4 (length seen)) (k #f))
    (reverse seen)))

;; ─── What the walks and the coefficients answer without one ──────────────────

(test-equal "a walk goes from the lower bounds to the upper bounds"
  '((-1 2 0 5) (-1 2 1 5) (-1 3 0 5) (-1 3 1 5) (0 2 0 5) (0 2 1 5) (0 3 0 5) (0 3 1 5))
  (array->list (make-array (make-interval '#(-1 2 0 5) '#(1 4 2 6)) list)))
(test-equal "no dimension, and an empty one" '((element) ())
  (list (array->list (array-copy (make-array (make-interval '#()) (lambda () 'element))))
        (array->list (array-copy (make-array (make-interval '#(2 0 3)) list)))))
(test-equal "a shared array goes through its source as the projection says"
  '(23 21 13 11 3 1)
  (array->list
    (specialized-array-share
      (array-copy (make-array (make-interval '#(3 4)) (lambda (i j) (+ (* 10 i) j))))
      (make-interval '#(3 1 2))
      (lambda (i j k) (values (- 2 i) (- 3 (* 2 k)))))))
;; ─── The bounds of an appended array ─────────────────────────────────────────

;; #1544. The SRFI: "with the lower bound of this axis set to 0", of the axis
;; along which the arrays are joined. Its definition of `array-append` keeps the
;; bounds of the other axes. chibi's sets them to 0 too.
(define (bounds-and-elements array)
  (list (interval-lower-bounds->list (array-domain array))
        (interval-upper-bounds->list (array-domain array))
        (array->list array)))
(define (from lower upper) (make-array (make-interval lower upper) list))

(test-equal "array-append keeps the bounds of the second axis"
  '((0 5) (3 7) ((1 5) (1 6) (2 5) (2 6) (-1 5) (-1 6)))
  (bounds-and-elements
    (array-append 0 (list (from '#(1 5) '#(3 7)) (from '#(-1 5) '#(0 7))))))
(test-equal "array-append keeps the bounds of the first axis"
  '((-1 0) (1 3) ((-1 2) (-1 3) (-1 9) (0 2) (0 3) (0 9)))
  (bounds-and-elements
    (array-append 1 (list (from '#(-1 2) '#(1 4)) (from '#(-1 9) '#(1 10))))))
;; An array may be empty along the axis.
(test-equal "array-append of one array and of empty ones"
  '(((0 5) (1 6) ((3 5))) ((0 5) (1 6) ((3 5))))
  (let ((one (from '#(3 5) '#(4 6))) (none (from '#(7 5) '#(7 6))))
    (list (bounds-and-elements (array-append 0 (list one)))
          (bounds-and-elements (array-append 0 (list none one none))))))

(test-end)
