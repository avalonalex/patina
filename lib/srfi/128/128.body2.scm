;;; SPDX-License-Identifier: MIT
;;;
;;; Copyright (C) John Cowan (2015). All Rights Reserved.
;;; 
;;; Permission is hereby granted, free of charge, to any person
;;; obtaining a copy of this software and associated documentation
;;; files (the "Software"), to deal in the Software without
;;; restriction, including without limitation the rights to use,
;;; copy, modify, merge, publish, distribute, sublicense, and/or
;;; sell copies of the Software, and to permit persons to whom the
;;; Software is furnished to do so, subject to the following
;;; conditions:
;;; 
;;; The above copyright notice and this permission notice shall be
;;; included in all copies or substantial portions of the Software.
;;; 
;;; THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
;;; EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES
;;; OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
;;; NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT
;;; HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
;;; WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
;;; FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
;;; OTHER DEALINGS IN THE SOFTWARE. 

;;; The default comparator

;;; Standard comparators and their functions

;; The type of an unknown object: a number, or the type itself for a record. The
;; last number is for an environment, which no predicate tells from the rest.
(define (unknown-object-type obj)
  (cond
    ((procedure? obj) 0)
    ((port? obj) 1)
    ((eof-object? obj) 2)
    ((promise? obj) 3)
    ((error-object? obj) 4)
    ((ephemeron? obj) 5)
    ((continuation-prompt-tag? obj) 6)
    ((%record-type? obj) 7)
    ((eq? obj (if #f #f)) 8)
    ((%record? obj) (%record-type-of obj))
    (else 9)))

;; Record types come last, in the order of their names. The identity hash only
;; tells two types of one name apart, since it can differ from run to run.
(define (unknown-object-type<? a b)
  (cond
    ((number? a) (or (not (number? b)) (< a b)))
    ((number? b) #f)
    ((symbol=? (%record-type-name a) (%record-type-name b))
     (< (identity-hash a) (identity-hash b)))
    (else (symbol<? (%record-type-name a) (%record-type-name b)))))

;; The unknown-object comparator, used as a fallback to everything else
;; PATINA LOCAL EDIT: #1206. Upstream takes all of these objects for equal and
;; hashes them to 0, so a table keeps one record out of many and answers for the
;; others with its value. Here they compare with `equal?` and hash with
;; `equal-hash`, which agrees with it. So a table does not find a record again
;; that was changed after it went in, as it does not find a list again.
;;
;; SRFI 128 wants all objects of one type before all objects of another, so the
;; types have an order. Two objects of one type have none: `<?` raises an error
;; if they are not equal, since `#f` both ways would say that they are, and an
;; ordered table would lose one of them without a word.
(define unknown-object-comparator
  (make-comparator
    (lambda (obj) #t)
    equal?
    (lambda (a b)
      (let ((a-type (unknown-object-type a))
            (b-type (unknown-object-type b)))
        (cond
          ((unknown-object-type<? a-type b-type) #t)
          ((unknown-object-type<? b-type a-type) #f)
          ((equal? a b) #f)
          (else
           (error "the default comparator has no order for these objects" a b)))))
    (lambda (obj) ((make-hasher) (equal-hash obj)))))

;; Next index for added comparator

(define first-comparator-index 9)
(define *next-comparator-index* 9)
(define *registered-comparators* (list unknown-object-comparator))

;; Register a new comparator for use by the default comparator.
(define (comparator-register-default! comparator)
  (set! *registered-comparators* (cons comparator *registered-comparators*))
  (set! *next-comparator-index* (+ *next-comparator-index* 1)))

;; Return ordinal for object types: null sorts before pairs, which sort
;; before booleans, etc.  Implementations can extend this.
;; People who call comparator-register-default! effectively do extend it.
(define (object-type obj)
  (cond
    ((null? obj) 0)
    ((pair? obj) 1)
    ((boolean? obj) 2)
    ((char? obj) 3)
    ((string? obj) 4)
    ((symbol? obj) 5)
    ((number? obj) 6)
    ((vector? obj) 7)
    ((bytevector? obj) 8)
    ; Add more here if you want: be sure to update comparator-index variables
    (else (registered-index obj))))

;; Return the index for the registered type of obj.
(define (registered-index obj)
  (let loop ((i 0) (registry *registered-comparators*))
    (cond
      ((null? registry) (+ first-comparator-index i))
      ((comparator-test-type (car registry) obj) (+ first-comparator-index i))
      (else (loop (+ i 1) (cdr registry))))))

;; Given an index, retrieve a registered conductor.
;; Index must be >= first-comparator-index.
(define (registered-comparator i)
  (list-ref *registered-comparators* (- i first-comparator-index)))

(define (dispatch-equality type a b)
  (case type
    ((0) #t) ; All empty lists are equal
    ((1) ((make-pair=? (make-default-comparator) (make-default-comparator)) a b))
    ((2) (boolean=? a b))
    ((3) (char=? a b))
    ((4) (string=? a b))
    ((5) (symbol=? a b))
    ((6) (= a b))
    ((7) ((make-vector=? (make-default-comparator)
                         vector? vector-length vector-ref) a b))
    ((8) ((make-vector=? (make-comparator exact-integer? = < default-hash)
                         bytevector? bytevector-length bytevector-u8-ref) a b))
    ; Add more here
    (else (binary=? (registered-comparator type) a b))))

(define (dispatch-ordering type a b)
  (case type
    ;; PATINA LOCAL EDIT: #1290. Upstream answers 0, which is true in Scheme, so
    ;; the empty list was smaller than itself.
    ((0) #f) ; All empty lists are equal
    ((1) ((make-pair<? (make-default-comparator) (make-default-comparator)) a b))
    ((2) (boolean<? a b))
    ((3) (char<? a b))
    ((4) (string<? a b))
    ((5) (symbol<? a b))
    ((6) (complex<? a b))
    ((7) ((make-vector<? (make-default-comparator) vector? vector-length vector-ref) a b))
    ((8) ((make-vector<? (make-comparator exact-integer? = < default-hash)
			 bytevector? bytevector-length bytevector-u8-ref) a b))
    ; Add more here
    (else (binary<? (registered-comparator type) a b))))

;;; The author of SRFI 128 has suggested a post-finalization note
;;; saying the first and third bullet items stating "must" requirements
;;; for default-hash may be weakened.  That allows a much faster hash
;;; function to be used for lists and vectors.

;; PATINA LOCAL EDIT: #1322. Upstream hashes a list or a vector with
;; `equal-hash`, which follows `equal?`. But the default comparator compares the
;; elements with itself: it takes (1) and (1.0) for equal, and two lists of
;; equal sets. So here `structure-hash` walks over the elements, and hashes each
;; in a way that agrees with the default comparator.
;;
;; `equal-hash` is right for an element that is no number and has no registered
;; comparator, and faster than `string-hash` and `symbol-hash`. It is right for
;; exact numbers too, and finite numbers that are `=` are the same exact number.
(define (element-hash obj)
  (cond
    ((exact-integer? obj) (equal-hash obj))
    ((number? obj) (number-element-hash obj))
    ((or (symbol? obj) (string? obj) (char? obj) (boolean? obj) (null? obj)
         (bytevector? obj))
     (equal-hash obj))
    (else
     (let ((comparator (comparator-for obj)))
       ;; Without a hash function, as a mapping of SRFI 146: one hash for all.
       (if (comparator-hashable? comparator)
         (comparator-hash comparator obj)
         0)))))

(define (number-element-hash obj)
  (cond
    ((not (real? obj))
     (if (= (imag-part obj) 0)
       (number-element-hash (real-part obj))
       (+ (number-element-hash (real-part obj))
          (* 3 (number-element-hash (imag-part obj))))))
    ((finite? obj) (equal-hash (exact obj)))
    (else (equal-hash obj))))

;; The registered comparator that the default comparator uses for `obj`.
(define (comparator-for obj)
  (let loop ((registry *registered-comparators*))
    (cond
      ((null? registry) unknown-object-comparator)
      ((comparator-test-type (car registry) obj) (car registry))
      (else (loop (cdr registry))))))

;; The walk looks at so many elements, those of inner lists and vectors
;; included, and an inner list or vector counts as one itself. So it ends on
;; circular data too. Objects that differ only later have the same hash. A
;; higher limit costs time for long lists; `equal-hash` looks at 8 elements.
(define structure-hash-limit 64)

(define-syntax add-to-hash
  (syntax-rules ()
    ((add-to-hash hash n)
     (modulo (+ (* hash 1000003) n) (hash-bound)))))

;; `obj` is what is left of the list in hand, and `rest` holds what is left of
;; the lists around it. The large numbers stand for the beginning of a list or
;; vector, the dot of an improper list, and the end, so that the shape counts.
(define (structure-hash obj)
  (let walk ((obj obj) (rest '()) (left structure-hash-limit) (hash (hash-salt)))
    (cond
      ((= left 0) hash)
      ((pair? obj)
       (let ((element (car obj)))
         (cond
           ((pair? element)
            (walk element (cons (cdr obj) rest) (- left 1)
                  (add-to-hash hash 11400713)))
           ((vector? element)
            (walk (first-elements element left) (cons (cdr obj) rest) (- left 1)
                  (add-to-hash hash (+ 24036583 (vector-length element)))))
           (else
            (walk (cdr obj) rest (- left 1)
                  (add-to-hash hash (element-hash element)))))))
      ((null? obj)
       (let ((hash (add-to-hash hash 6972593)))
         (if (null? rest)
           hash
           (walk (car rest) (cdr rest) left hash))))
      ((vector? obj)
       (walk (first-elements obj left) rest (- left 1)
             (add-to-hash hash (+ 30402457 (vector-length obj)))))
      (else
       (walk '() rest (- left 1)
             (add-to-hash hash (+ 20996011 (element-hash obj))))))))

(define (first-elements vec n)
  (vector->list vec 0 (min n (vector-length vec))))

(define (default-hash obj)
  (case (object-type obj)
    ((0 1 7) ; empty list, pair, or vector
     (structure-hash obj))
    ((2) (boolean-hash obj))
    ((3) (char-hash obj))
    ((4) (string-hash obj))
    ((5) (symbol-hash obj))
    ((6) (number-hash obj))
    ((8) ((make-vector-hash (make-default-comparator)
                             bytevector? bytevector-length bytevector-u8-ref) obj))
    ; Add more here
    (else (comparator-hash (registered-comparator (object-type obj)) obj))))
  
(define (default-ordering a b)
  (let ((a-type (object-type a))
        (b-type (object-type b)))
    (cond
      ((< a-type b-type) #t)
      ((> a-type b-type) #f)
      (else (dispatch-ordering a-type a b)))))

(define (default-equality a b)
  (let ((a-type (object-type a))
        (b-type (object-type b)))
    (if (= a-type b-type) (dispatch-equality a-type a b) #f)))

(define (make-default-comparator)
  (make-comparator
    (lambda (obj) #t)
    default-equality
    default-ordering
    default-hash))

