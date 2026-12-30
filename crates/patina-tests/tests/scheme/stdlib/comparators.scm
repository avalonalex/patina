;; SRFI 128's comparators, and SRFI 162's comparator constants and min/max
;; procedures, which live in `(srfi 128)`.
;;
;; Migrated from `crates/patina-tests/tests/srfi_162_comparators.rs` (#193
;; Phase 2), which is deleted. The upstream SRFI 128 suite
;; (`upstream_srfi_suites.rs`) is the real gate — 170 assertions, and it
;; reaches these names because Patina exports them from `(srfi 128)`. What it
;; does not check is where they come from, which is the whole design
;; decision: SRFI 162 says its bindings belong in the SRFI 128 library rather
;; than one of their own. So the first rows pin that reachability, and
;; `pair-comparator`, which the specification lists and chibi's export list
;; omits.
;;
;; Nor does it ask about what SRFI 128's reference implementation gets wrong.
;; The rows under "SRFI 128 itself" hold Patina's local edits of it, which
;; `lib/srfi/128.sld` lists: equal lists that were smaller than each other, the
;; hash of a complex number with an infinite part, the error of a comparator
;; without a hash function (#1290), every record being the same key (#1206),
;; `eq?` tables that lost a key when it was changed (#1321), and equal lists with
;; two hashes (#1322). What chibi or Gauche answers otherwise has a row of its
;; own, so that all three still check the rest.

(import (scheme base) (scheme complex) (scheme eval) (scheme lazy)
        (srfi 128) (prefix (scheme comparator) sc:)
        (only (srfi 113) set set-contains? set-size)
        (only (srfi 116) ilist ilist-comparator ipair-comparator)
        (only (srfi 124) make-ephemeron)
        (only (srfi 125) make-hash-table hash-table-ref/default hash-table-set!
              hash-table-size)
        (only (srfi 132) list-stable-sort)
        (srfi 64))

(test-begin "comparators")

;; Every SRFI 162 name resolves through `(srfi 128)`, and each constant is
;; actually a comparator rather than an unbound name that merely imported.
(test-equal "every SRFI 162 constant is a comparator exported by (srfi 128)"
  '(#t #t #t #t #t #t #t #t #t #t #t #t #t)
  (map comparator?
       (list default-comparator boolean-comparator real-comparator
             char-comparator char-ci-comparator
             string-comparator string-ci-comparator
             pair-comparator list-comparator vector-comparator
             eq-comparator eqv-comparator equal-comparator)))

;; `pair-comparator` is specified by SRFI 162 ("compares pairs as if by the
;; application of make-pair-comparator … with default-comparator") and
;; defined by its sample implementation, but chibi's `(srfi 128)` export list
;; leaves it out. Ours does not, so the omission cannot be inherited by
;; copying chibi's list in some later edit.
(test-equal "pair-comparator orders pairs" '(#t #t #t)
  (list (=? pair-comparator '(1 . 2) '(1 . 2))
        (<? pair-comparator '(1 . 2) '(1 . 3))
        (<? pair-comparator '(1 . 9) '(2 . 0))))

(test-equal "comparator-min and -max take arguments and lists" '(5 1 "c" "a")
  (list (comparator-max real-comparator 3 1 4 1 5)
        (comparator-min real-comparator 3 1 4 1 5)
        (comparator-max-in-list string-comparator '("b" "a" "c"))
        (comparator-min-in-list string-comparator '("b" "a" "c"))))

;; The case-insensitive constants are not aliases of their case-sensitive
;; neighbours — the pairing is easy to get wrong when transcribing a list of
;; sixteen names.
(test-equal "the case-insensitive comparators ignore case" '(#t #f #t #f)
  (list (=? string-ci-comparator "Abc" "aBC")
        (=? string-comparator "Abc" "aBC")
        (=? char-ci-comparator #\A #\a)
        (=? char-comparator #\A #\a)))

;; R7RS-large reaches the same bindings under `(scheme comparator)`.
;; `r7rs_large_aliases.rs` checks the export sets are equal; this checks the
;; names work through the alias, which an equal-but-both-broken pair of lists
;; would not catch. Imported under a prefix so the file does not depend on
;; the two libraries exporting identical bindings.
(test-equal "the names work through the R7RS-large alias" '(7 #t #t)
  (list (sc:comparator-max sc:real-comparator 2 7 1)
        (sc:comparator? sc:default-comparator)
        (sc:=? sc:equal-comparator '(1 #(2)) '(1 #(2)))))

;; SRFI 128: a comparator's hash answers alike for two objects its equality
;; accepts. Two records with the same fields are `equal?` (field by field, as
;; chibi compares them), so `default-hash` of lists holding them agrees
;; (#1018). chibi and Gauche answer #t.
(test-assert "two records with the same fields hash alike under default-hash"
  (let ()
    (define-record-type point (make-point x y) point? (x point-x) (y point-y))
    (= (default-hash (list (make-point 1 2)))
       (default-hash (list (make-point 1 2))))))

;; ── SRFI 128 itself ────────────────────────────────────────────────────────

;; Where `a` stands to `b` when the five comparison procedures agree on it, and
;; their answers when they do not.
(define (place comparator a b)
  (let ((answers (list (<? comparator a b) (<=? comparator a b)
                       (=? comparator a b)
                       (>=? comparator a b) (>? comparator a b))))
    (cond ((equal? answers '(#t #t #f #f #f)) 'before)
          ((equal? answers '(#f #t #t #t #f)) 'same)
          ((equal? answers '(#f #f #f #t #t)) 'after)
          (else answers))))

;; #1290. The reference implementation orders two empty lists by answering 0,
;; which is true in Scheme, and a list comparator had a parenthesis in the wrong
;; place. So each of two equal lists was smaller than the other.
(test-equal "equal lists are in the same place under the default comparator"
  '(same same)
  (list (place default-comparator '() '())
        (place default-comparator (list 1 2) (list 1 2))))
(test-equal "equal lists are in the same place under a list comparator"
  '(same same)
  (list (place list-comparator '() '())
        (place list-comparator (list 1 2) (list 1 2))))
(test-equal "a list comes before a longer one that starts with it"
  '(before after before after)
  (list (place default-comparator '(1) '(1 2))
        (place default-comparator '(1 2) '(1))
        (place list-comparator '(1) '(1 2))
        (place list-comparator '(1 2) '(1))))

;; What that did to a program: a stable sort asks whether the later of two items
;; is smaller, and a search tree went on past the key it was looking for.
(test-equal "a stable sort by a list key keeps the order of equal keys"
  '(2 4 6 1 3 5)
  (map cadr
       (list-stable-sort (lambda (x y) (<? list-comparator (car x) (car y)))
                         '(((b) 1) ((a) 2) ((b) 3) ((a) 4) ((b) 5) ((a) 6)))))

(define-record-type node
  (make-node key value left right) node?
  (key node-key) (value node-value) (left node-left) (right node-right))
(define (tree-add tree key value)
  (cond ((not tree) (make-node key value #f #f))
        ((<? default-comparator key (node-key tree))
         (make-node (node-key tree) (node-value tree)
                    (tree-add (node-left tree) key value) (node-right tree)))
        ((<? default-comparator (node-key tree) key)
         (make-node (node-key tree) (node-value tree)
                    (node-left tree) (tree-add (node-right tree) key value)))
        (else (make-node key value (node-left tree) (node-right tree)))))
(define (tree-ref tree key)
  (cond ((not tree) 'lost)
        ((<? default-comparator key (node-key tree))
         (tree-ref (node-left tree) key))
        ((<? default-comparator (node-key tree) key)
         (tree-ref (node-right tree) key))
        (else (node-value tree))))

;; Each key starts with the one before it: chibi 0.12's default comparator takes
;; two lists that differ only in their last element for neither smaller nor
;; greater, which is not what this row is about.
(test-equal "a search tree that asks only <? finds its list keys"
  '(none one two three)
  (let* ((tree (tree-add #f (list 1 1) 'two))
         (tree (tree-add tree (list) 'none))
         (tree (tree-add tree (list 1 1 1) 'three))
         (tree (tree-add tree (list 1) 'one)))
    (map (lambda (key) (tree-ref tree key))
         (list (list) (list 1) (list 1 1) (list 1 1 1)))))

;; #1290. `number-hash` asked `positive?` of a complex number, an error.
(test-equal "a complex number with an infinite part has a hash" '(#t #t #t)
  (map (lambda (z)
         (let ((hash (default-hash z)))
           (and (exact-integer? hash) (>= hash 0))))
       (list (make-rectangular +inf.0 1.0) (make-rectangular 1.0 -inf.0)
             (make-rectangular -inf.0 +inf.0))))

;; The default comparator compares numbers with `=`, and SRFI 128 wants the same
;; hash for two objects that a comparator takes for the same.
(test-equal "numbers that are = have the same hash" '(#t #t #t #t)
  (map (lambda (a b) (= (default-hash a) (default-hash b)))
       (list 1 1 1/2 (make-rectangular 1 2))
       (list 1.0 (make-rectangular 1 0.0) 0.5 (make-rectangular 1.0 2.0))))

;; #1322. The default comparator compares the elements of a list or a vector
;; with itself, so `(1)` and `(1.0)` are the same key, and so are two lists that
;; hold equal sets. The hash went by `equal?`, which says no to both. The answer
;; is the pairs that =? takes for equal and that have two hashes.
(test-equal "lists and vectors that =? takes for equal have the same hash" '()
  (let loop ((pairs (list (cons (list 1) (list 1.0))
                          (cons (vector 1/2 'a) (vector 0.5 'a))
                          (cons (cons 'a 2) (cons 'a 2.0))
                          (cons (list "a" (vector 1 (list 2)))
                                (list "a" (vector 1.0 (list 2.0))))
                          (cons (list (make-rectangular 1 2))
                                (list (make-rectangular 1.0 2.0)))
                          (cons (list (set default-comparator 1 2 3))
                                (list (set default-comparator 3 2 1)))
                          (cons (vector (ilist 1 2)) (vector (ilist 1.0 2)))))
             (wrong '()))
    (cond ((null? pairs) wrong)
          ((and (=? default-comparator (caar pairs) (cdar pairs))
                (not (= (default-hash (caar pairs)) (default-hash (cdar pairs)))))
           (loop (cdr pairs) (cons (car pairs) wrong)))
          (else (loop (cdr pairs) wrong)))))
(test-equal "a table finds a list of numbers by their values" '(list vector pair)
  (let ((table (make-hash-table default-comparator)))
    (hash-table-set! table (list 1 2) 'list)
    (hash-table-set! table (vector 1/2) 'vector)
    (hash-table-set! table (cons 'a 2) 'pair)
    (map (lambda (key) (hash-table-ref/default table key 'lost))
         (list (list 1.0 2.0) (vector 0.5) (cons 'a 2.0)))))
(test-equal "a table finds a list by an equal set in it" 'found
  (let ((table (make-hash-table default-comparator)))
    (hash-table-set! table (list (set default-comparator 1 2 3)) 'found)
    (hash-table-ref/default table (list (set default-comparator 3 2 1)) 'lost)))

;; The next three hold the walk over the elements: it has a limit, and what it
;; has seen by then tells ordinary lists apart.
(cond-expand (gauche (test-skip 1)) (else))     ; Gauche 0.9.15 does not end here
(test-assert "a circular list has a hash under the equal? comparator"
  (let ((circle (list 1 2 3)))
    (set-cdr! (cddr circle) circle)
    (exact-integer? (comparator-hash equal-comparator circle))))
(test-equal "lists of ten that differ only at the end have different hashes" 10
  (set-size
   (apply set default-comparator
          (map (lambda (last) (default-hash (list 0 0 0 0 0 0 0 0 0 last)))
               '(1 2 3 4 5 6 7 8 9 10)))))
(test-equal "the order and the shape of a list count in its hash" 9
  (set-size
   (apply set default-comparator
          (map default-hash
               (list '() '(1 2) '(2 1) '((1) 2) '(1 (2)) '((1 2)) '(1 . 2)
                     (vector 1 2) (vector '(1 2)))))))

;; #1290. The procedure that stands in for the missing one took two arguments,
;; so the error was about their number. SRFI 69 calls a hash function with two,
;; of which the second is a bound.
(test-equal "a comparator without a hash function says so"
  '("hashing not supported" "hashing not supported")
  (map (lambda (arguments)
         (guard (e ((error-object? e) (error-object-message e)))
           (apply (comparator-hash-function (make-comparator number? = < #f))
                  arguments)))
       '((1) (1 100))))

;; #1206. SRFI 128 names no type for a record or a procedure, and its reference
;; implementation takes all such objects for equal: a table kept one record out
;; of many and answered for the others with its value.
(define-record-type point (make-point x) point? (x point-x set-point-x!))
(define one (make-point 1))
(define two (make-point 2))
(define make-other-point                ; of another type that has the same name
  (let ()
    (define-record-type point (make-point x) point? (x point-x))
    make-point))

(test-equal "the default comparator tells records and procedures apart"
  '(#f #f #f #t #t)
  (list (=? default-comparator one two)
        (=? default-comparator car cdr)
        (=? default-comparator one car)
        (=? default-comparator one one)
        (=? default-comparator car car)))

;; Whether two records with the same contents are `equal?` is open in R7RS.
;; Patina and chibi say yes, Gauche says no.
(test-assert "records with the same contents are equal if equal? says so"
  (eq? (=? default-comparator (make-point 1) (make-point 1))
       (equal? (make-point 1) (make-point 1))))
(test-assert "records that are equal have the same hash"
  (let ((a (make-point 1)) (b (make-point 1)))
    (or (not (=? default-comparator a b))
        (= (default-hash a) (default-hash b)))))

(test-equal "a hash table keeps two different records apart" '(2 one two)
  (let ((table (make-hash-table default-comparator)))
    (hash-table-set! table one 'one)
    (hash-table-set! table two 'two)
    (list (hash-table-size table)
          (hash-table-ref/default table one #f)
          (hash-table-ref/default table two #f))))

(test-equal "a set keeps two different records apart" '(2 #t #f)
  (let ((ones (set default-comparator one)))
    (list (set-size (set default-comparator one two))
          (set-contains? ones one)
          (set-contains? ones two))))

(test-assert "different records do not all have one hash"
  (not (apply = (map (lambda (x) (default-hash (make-point x)))
                     '(1 2 3 4 5 6 7 8)))))

;; There is no order between two different objects of one of these types. To
;; answer `#f` both ways would say that they are equal, and an ordered table
;; would lose one of them without a word.
(test-equal "two different objects of a type without an order have none"
  '((error error) (error error))
  (map (lambda (a b)
         (list (guard (e (#t 'error)) (<? default-comparator a b))
               (guard (e (#t 'error)) (<? default-comparator b a))))
       (list one car) (list two cdr)))
(test-equal "a record is in the same place as itself" 'same
  (place default-comparator one one))
(test-equal "a record comes after a number" '(after before)
  (list (place default-comparator one 1) (place default-comparator 1 one)))

;; But SRFI 128 wants all objects of one type before all objects of another,
;; whatever the types are. The answer is the pairs of types that are not so.
(define (caught thunk) (guard (e (#t e)) (thunk)))
(test-equal "objects of two types are in the order of the types" '()
  (let ((types `((point ,one ,two)
                 (node ,(make-node 1 1 #f #f) ,(make-node 2 2 #f #f))
                 (other-point ,(make-other-point 1) ,(make-other-point 2))
                 (procedure ,car ,cdr)
                 (port ,(current-input-port) ,(current-output-port))
                 (eof-object ,(eof-object))
                 (promise ,(delay 1) ,(make-promise 2))
                 (error-object ,(caught (lambda () (error "one")))
                               ,(caught (lambda () (error "two"))))
                 (environment ,(environment '(scheme base))
                              ,(environment '(scheme lazy)))
                 (ephemeron ,(make-ephemeron one 1) ,(make-ephemeron two 2))
                 (record-type ,point ,node)
                 (unspecified ,(if #f #f))
                 ,@(cond-expand
                     (patina `((prompt-tag ,(make-continuation-prompt-tag 'a)
                                           ,(make-continuation-prompt-tag 'b))))
                     (else '())))))
    (define (places as bs)
      (apply append
             (map (lambda (a)
                    (map (lambda (b) (place default-comparator a b)) bs))
                  as)))
    (define (in-order? as bs)
      (let ((found (places as bs)))
        (or (equal? found (map (lambda (x) 'before) found))
            (equal? found (map (lambda (x) 'after) found)))))
    (let loop ((types types) (wrong '()))
      (if (null? types)
          wrong
          (let inner ((others (cdr types)) (wrong wrong))
            (cond ((null? others) (loop (cdr types) wrong))
                  ((in-order? (cdar types) (cdar others))
                   (inner (cdr others) wrong))
                  (else (inner (cdr others)
                               (cons (list (caar types) (caar others))
                                     wrong)))))))))
;; Record types are in the order of their names, so that a program sorts alike
;; on both of Patina's backends. The two were defined the other way round.
(test-equal "a node comes before a point" '(before after)
  (let ((a-node (make-node 1 1 #f #f)))
    (list (place default-comparator a-node one)
          (place default-comparator one a-node))))

;; An immutable list is made of records in Patina, and SRFI 116's comparators
;; leave the rest of one to the default comparator.
(test-equal "immutable lists are in the order of lists"
  '(before after same before before before)
  (list (place ipair-comparator (ilist 1 2) (ilist 1 3))
        (place ipair-comparator (ilist 1 3) (ilist 1 2))
        (place ipair-comparator (ilist 1 2) (ilist 1 2))
        (place ilist-comparator (ilist (ilist 1)) (ilist (ilist 2)))
        (place default-comparator (ilist 1) (ilist 1 2))
        (place default-comparator (list (ilist 1 2)) (list (ilist 1 3)))))

;; A comparator that a program registers takes over for its own type, also in
;; `default-comparator`, which was made before.
(define-record-type version
  (make-version number note) version?
  (number version-number) (note version-note))
(comparator-register-default!
 (make-comparator version?
                  (lambda (a b) (= (version-number a) (version-number b)))
                  (lambda (a b) (< (version-number a) (version-number b)))
                  version-number))
(test-equal "a registered comparator takes over for its type"
  '(before same found)
  (list (place default-comparator (make-version 1 "old") (make-version 2 "new"))
        (place default-comparator (make-version 2 "old") (make-version 2 "new"))
        (let ((table (make-hash-table default-comparator)))
          (hash-table-set! table (make-version 2 "old") 'found)
          (hash-table-ref/default table (make-version 2 "new") 'lost))))

;; #1322. Such a comparator may come without a hash function. Its objects have
;; no hash, but a list with one in it had one, and still has.
(define-record-type label (make-label text) label? (text label-text))
(comparator-register-default!
 (make-comparator label?
                  (lambda (a b) (string=? (label-text a) (label-text b)))
                  #f #f))
(test-equal "a list has a hash if a comparator without one takes its element"
  '(#t found)
  (let ((table (make-hash-table default-comparator))
        (a (list (make-label "a") 1)) (b (list (make-label "a") 1)))
    (hash-table-set! table a 'found)
    (list (=? default-comparator a b) (hash-table-ref/default table b 'lost))))

;; #1321. A table that compares by identity has to hash by it too: a key is the
;; same object after its contents were changed. The reference implementation has
;; `default-hash` in both comparators, which looks at the contents.
(define (found-after-change comparator)
  (define (found? key change!)
    (let ((table (make-hash-table comparator)))
      (hash-table-set! table key #t)
      (change! key)
      (hash-table-ref/default table key #f)))
  (list (found? (list 1 2) (lambda (key) (set-car! key 3)))
        (found? (vector 1 2) (lambda (key) (vector-set! key 0 3)))
        (found? (string #\a #\b) (lambda (key) (string-set! key 0 #\c)))
        (found? (bytevector 1 2) (lambda (key) (bytevector-u8-set! key 0 3)))
        (found? (make-point 1) (lambda (key) (set-point-x! key 3)))))
(test-equal "a table that compares with eq? finds a key that was changed"
  '(#t #t #t #t #t)
  (found-after-change eq-comparator))
(test-equal "a table that compares with eqv? finds a key that was changed"
  '(#t #t #t #t #t)
  (found-after-change eqv-comparator))
(test-equal "a table that compares with eqv? finds numbers by their value"
  '(flonum bignum ratio complex)
  (let ((table (make-hash-table eqv-comparator)))
    (hash-table-set! table 1.5 'flonum)
    (hash-table-set! table (expt 10 30) 'bignum)
    (hash-table-set! table 1/3 'ratio)
    (hash-table-set! table (make-rectangular 1 2) 'complex)
    (map (lambda (key) (hash-table-ref/default table key 'lost))
         (list (/ 3.0 2.0) (* 10 (expt 10 29)) (/ 2 6)
               (make-rectangular 1 2)))))

(test-end)
