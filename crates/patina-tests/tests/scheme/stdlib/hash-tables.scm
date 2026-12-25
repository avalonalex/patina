;; SRFI 125 hash tables, and the SRFI 69 layer under them — what chibi's own
;; SRFI 125 suite cannot see.
;;
;; Migrated from `crates/patina-tests/tests/srfi_125_hash_tables.rs` (#193
;; Phase 2), which is deleted. The upstream suite is the headline gate — 74
;; assertions, run on both backends by `upstream_srfi_suites.rs` — and covers
;; the library far better than a hand-written file would. So this one holds
;; only the cases it *misses*, each of which was a real defect found by review
;; after the suite was green:
;;
;;   - a hash function handed straight to the constructor, which only works
;;     because SRFI 125 adapts every hash function on the way in;
;;   - `hash-table-update!`'s `success` argument, which the suite calls with
;;     at most four arguments;
;;   - `(srfi 69)`'s own `hash` on inexact and non-rational keys, and an `eq?`
;;     table hashing by identity, which the suite never calls.
;;
;; And one row for #608, found against chibi and Gauche rather than by review:
;; an `eq?` table keyed by the current output port, which found nothing while
;; each read of the port made a new object.
;;
;; `(scheme hash-table)`'s export list is checked against `(srfi 125)`'s by
;; `r7rs_large_aliases.rs`, in both directions — a stronger check than
;; sampling bindings here.
;;
;; SRFI 69 is imported under a prefix. It shares most of its names with
;; SRFI 125, and whether an implementation's two libraries export the *same*
;; bindings for them is its own business; the prefix keeps the file from
;; depending on it.

(import (scheme base) (srfi 125) (srfi 128) (prefix (srfi 69) s69:) (srfi 64))

;; Each implementation's own collector, for the weak tables' rows below.
(cond-expand
  (patina (import (only (patina debug) gc) (only (srfi 124) make-ephemeron
                                                  ephemeron-broken?)))
  (chibi (import (only (chibi ast) gc)))
  (gauche (import (only (gauche base) gc))))

(test-begin "hash-tables")

;; ── SRFI 125 ───────────────────────────────────────────────────────────────

;; A copy's mutability does not change when the program mutates a value the
;; copy shares with its source. Whether the copy is immutable is the
;; implementation's choice: chibi's is, Gauche's is not (SRFI 125: immutable
;; "provided that the implementation supports immutable hash tables"). This
;; library keeps its immutable tables in an `eq?` table, which hashed each by
;; `equal-hash`; once `equal-hash` walked a record's fields (#1018), it walked
;; the table's buckets into the shared vector, the vector's mutation moved the
;; table's hash, and the copy read as mutable.
(test-equal "a copy's mutability holds when a shared value changes" #t
  (let ((h (make-hash-table (make-equal-comparator)))
        (shared (make-vector 4 0)))
    (do ((i 0 (+ i 1))) ((= i 64)) (hash-table-set! h i shared))
    (let* ((copy (hash-table-copy h))
           (before (hash-table-mutable? copy)))
      (vector-fill! shared 1)
      (eq? before (hash-table-mutable? copy)))))

;; A hash function handed straight to the constructor — which the upstream
;; suite does at its `ht-symbol` fixture, extracting
;; `(comparator-hash-function default-comparator)` and passing it along. It
;; is a *one*-argument procedure, while our SRFI 69 always supplies the bound,
;; so it only works because SRFI 125 adapts every hash function on the way in
;; rather than only the ones it reads out of a comparator. Adapting only the
;; comparator path passes every other row here and fails the upstream suite.
(test-equal "a hash function passed by hand is adapted" '(1 2 2)
  (let ((ht (alist->hash-table '((a . 1) (b . 2))
                               equal?
                               (comparator-hash-function (make-default-comparator)))))
    (list (hash-table-ref/default ht 'a 'missing)
          (hash-table-ref/default ht 'b 'missing)
          (hash-table-size ht))))

;; SRFI 125 defines `hash-table-update!` as
;; `(hash-table-set! ht key (updater (hash-table-ref ht key failure success)))`
;; — so `success` transforms the value *before* the updater sees it. SRFI 69's
;; version takes only a failure thunk and has a rest argument, so an inherited
;; one accepted `success` and silently ignored it: the update below produced 8
;; instead of 71.
(test-equal "hash-table-update! applies success before the updater" '(71 10)
  (let ((ht (make-hash-table (make-equal-comparator))))
    (hash-table-set! ht 'k 7)
    (hash-table-update! ht 'k (lambda (v) (+ v 1)) (lambda () 0) (lambda (v) (* v 10)))
    (hash-table-update! ht 'absent (lambda (v) (* v 2)) (lambda () 5))
    (list (hash-table-ref/default ht 'k #f)
          (hash-table-ref/default ht 'absent #f))))

;; ── SRFI 69, under SRFI 125 ────────────────────────────────────────────────

;; `hash` feeds a `vector-ref` index, so an inexact result crashes the table
;; outright — which it did, for every inexact key. Two branches produce one:
;; `real?` reaches `numerator`/`denominator`, which R7RS makes inexact for
;; inexact input, and `integer?` matches 2.0 first. The first fix covered only
;; `real?`, so 2.0 still crashed — hence a case from each branch, plus a
;; composite that recurses back into `hash`.
(test-equal "inexact keys hash to exact values"
  '(#t #t #t #t real-branch integer-branch)
  (let ((ht (s69:make-hash-table)))
    (s69:hash-table-set! ht 2.718 'real-branch)
    (s69:hash-table-set! ht 2.0 'integer-branch)
    (list (exact-integer? (s69:hash 2.718))
          (exact-integer? (s69:hash 2.0))
          (exact-integer? (s69:hash 1e10))
          (exact-integer? (s69:hash (vector 'a 2.0)))
          (s69:hash-table-ref/default ht 2.718 'missing)
          (s69:hash-table-ref/default ht 2.0 'missing))))

;; D7 — `hash` reached `numerator` for any real that is not rational, so the
;; infinities and NaN raised instead of hashing. The `exact` wrap that fixed
;; 2.0 and the rationals did not reach them.
(test-equal "non-rational reals are hashable" '(#t #t #t inf)
  (let ((ht (s69:make-hash-table)))
    (s69:hash-table-set! ht +inf.0 'inf)
    (list (exact-integer? (s69:hash +inf.0))
          (exact-integer? (s69:hash -inf.0))
          (exact-integer? (s69:hash +nan.0))
          (s69:hash-table-ref/default ht +inf.0 'missing))))

;; `(make-hash-table eq?)` keys by identity, so it must *hash* by identity
;; too. Upstream's `hash-by-identity` is the structural `hash`. Three failures,
;; one per way structure and identity part company: a key mutated after
;; insertion moves out of its bucket, a procedure has no structure to hash, and
;; a circular one has no end. (`comparators.scm` has the first of the three for
;; a table made with SRFI 128's `make-eq-comparator`, which has its own hash.)
(test-equal "an eq? table hashes by identity" '(v v v)
  (list (let ((ht (s69:make-hash-table eq?))
              (k (vector 1 2 3)))
          (s69:hash-table-set! ht k 'v)
          (vector-set! k 0 99)
          (s69:hash-table-ref/default ht k 'missing))
        (let ((ht (s69:make-hash-table eq?)))
          (s69:hash-table-set! ht car 'v)
          (s69:hash-table-ref/default ht car 'missing))
        (let ((ht (s69:make-hash-table eq?))
              (circ (list 1 2)))
          (set-cdr! (cdr circ) circ)
          (s69:hash-table-set! ht circ 'v)
          (s69:hash-table-ref/default ht circ 'missing))))

;; Identity hashing must still agree with `eq?` on everything `eq?` accepts,
;; and must still tell distinct objects apart.
(define-record-type <p> (mk a) p? (a p-a))
(test-equal "identity hashing agrees with eq?"
  '(found found found found found found found (A B) found (A B))
  (let ((round-trip (lambda (key)
                      (let ((h (s69:make-hash-table eq?)))
                        (s69:hash-table-set! h key 'found)
                        (s69:hash-table-ref/default h key 'missing))))
        (s (string #\s)))
    (list (round-trip (mk 1)) (round-trip 'sym) (round-trip 42) (round-trip #\a)
          (round-trip #t) (round-trip '()) (round-trip s)
          (let ((h (s69:make-hash-table eq?)) (a (vector 1)) (b (vector 1)))
            (s69:hash-table-set! h a 'A)
            (s69:hash-table-set! h b 'B)
            (list (s69:hash-table-ref/default h a '?)
                  (s69:hash-table-ref/default h b '?)))
          ;; Closures (#990): one round-trips, and two of one lambda are
          ;; two keys. Counters, which R7RS §6.1 makes distinct: chibi and
          ;; Gauche answer one object for two closures of a lambda with no
          ;; free variables, which the standard leaves open.
          (round-trip (lambda (x) x))
          (let* ((h (s69:make-hash-table eq?))
                 (mk (lambda () (let ((n 0)) (lambda () (set! n (+ n 1)) n))))
                 (a (mk))
                 (b (mk)))
            (s69:hash-table-set! h a 'A)
            (s69:hash-table-set! h b 'B)
            (list (s69:hash-table-ref/default h a '?)
                  (s69:hash-table-ref/default h b '?))))))

;; A port read twice from its parameter is one object (#608), so a table
;; keyed by `eq?` finds it. When each read made a new object around the same
;; port, the second read was a key the table had never seen.
(test-equal "an eq? table keyed by the current output port finds it" 'found
  (let ((ht (s69:make-hash-table eq?)))
    (s69:hash-table-set! ht (current-output-port) 'found)
    (s69:hash-table-ref/default ht (current-output-port) 'missing)))
;; ── Weak and ephemeral tables (5a.12d, #1053) ─────────────────────────────
;;
;; SRFI 125 asks that `weak-keys`, `ephemeral-keys`, `weak-values` and
;; `ephemeral-values` make tables that drop an entry once the collector
;; finds its key or value unreachable, and lets an implementation use
;; ephemeral references for weak ones. Patina does both; chibi 0.12 and
;; Gauche 0.9.15 accept the symbols and keep every entry, which SRFI 125
;; allows ("no mandated support"), so the rows where an entry goes are
;; registered as `latitude`.
;;
;; Each entry is made inside `add!`, so no frame of the row's still holds
;; its key or value when the row collects.

(define (add! ht make-key make-value)
  (hash-table-set! ht (make-key) (make-value)))

(define (fresh) (list 'fresh))

(define (after-collection ht)
  (gc)
  (list (hash-table-size ht) (hash-table-keys ht)))

(test-equal "a weak-keys table drops an entry whose key nothing else holds"
  '(0 ())
  (let ((ht (make-hash-table (make-eq-comparator) 'weak-keys)))
    (add! ht fresh (lambda () 'value))
    (after-collection ht)))

(test-equal "an ephemeral-keys table drops an entry whose key nothing else holds"
  '(0 ())
  (let ((ht (make-hash-table (make-equal-comparator) 'ephemeral-keys)))
    (add! ht fresh (lambda () 'value))
    (after-collection ht)))

(test-equal "a weak-values table drops an entry whose value nothing else holds"
  '(#f 0)
  (let ((ht (make-hash-table (make-eq-comparator) 'weak-values))
        (key (fresh)))
    (add! ht (lambda () key) fresh)
    (gc)
    (list (hash-table-contains? ht key) (hash-table-size ht))))

(test-equal "an ephemeral-values table drops an entry whose value nothing else holds"
  '(#f 0)
  (let ((ht (make-hash-table (make-eq-comparator) 'ephemeral-values))
        (key (fresh)))
    (add! ht (lambda () key) fresh)
    (gc)
    (list (hash-table-contains? ht key) (hash-table-size ht))))

;; The value holds the key, which a weak reference to the key alone would
;; keep alive through the table's strong hold on the value; an ephemeron's
;; does not, and SRFI 125 lets an ephemeral key stand for a weak one.
(test-equal "a weak key its own value refers to does not keep the entry"
  '(0 ())
  (let ((ht (make-hash-table (make-eq-comparator) 'weak-keys)))
    (let ((key (fresh)))
      (add! ht (lambda () key) (lambda () (list 'holds key)))
      (set! key #f))
    (after-collection ht)))

(test-equal "weak keys and values: the entry goes when its value dies though its key lives"
  '(#f 0)
  (let ((ht (make-hash-table (make-eq-comparator) 'weak-keys 'weak-values))
        (key (fresh)))
    (add! ht (lambda () key) fresh)
    (gc)
    (list (hash-table-contains? ht key) (hash-table-size ht))))

;; Kept: a key still held, and keys a program can make again with `eq?`
;; identity, an interned symbol and a fixnum, which no weak reference breaks
;; (PRD §9.5's canonicality rule).
(test-equal "a weak-keys table keeps a held key's entry, and a symbol's and a fixnum's"
  '(3 a b c)
  (let ((ht (make-hash-table (make-eq-comparator) 'weak-keys))
        (held (fresh)))
    (hash-table-set! ht held 'a)
    (add! ht (lambda () 'a-symbol) (lambda () 'b))
    (add! ht (lambda () 42) (lambda () 'c))
    (gc)
    (list (hash-table-size ht)
          (hash-table-ref/default ht held #f)
          (hash-table-ref/default ht 'a-symbol #f)
          (hash-table-ref/default ht 42 #f))))

(test-equal "a weak table's copies are weak too"
  '((0 ()) (0 ()) (0 ()))
  (let* ((ht (make-hash-table (make-eq-comparator) 'weak-keys))
         (copy (hash-table-copy ht #t))
         (empty (hash-table-empty-copy ht)))
    (add! ht fresh (lambda () 1))
    (add! copy fresh (lambda () 2))
    (add! empty fresh (lambda () 3))
    (list (after-collection ht) (after-collection copy)
          (after-collection empty))))

(test-equal "alist->hash-table takes a weakness, and the first association wins"
  '(first 0)
  (let* ((key (fresh))
         (ht (alist->hash-table (list (cons key 'first) (cons key 'second)
                                      (cons (fresh) 'dropped))
                                (make-eq-comparator) 'weak-keys)))
    (gc)
    (list (hash-table-ref/default ht key #f)
          (begin (hash-table-delete! ht key) (hash-table-size ht)))))

;; With every key held, a weak table answers as a strong one: the whole
;; surface, run on both.
(test-equal "a weak table with its keys held answers as a strong one"
  #t
  (let* ((keys (list (fresh) (fresh) (fresh) (fresh)))
         (run
          (lambda (ht)
            (for-each (lambda (k) (hash-table-set! ht k (length keys))) keys)
            (hash-table-update! ht (car keys) (lambda (v) (* v 10)))
            (hash-table-update!/default ht (cadr keys) (lambda (v) (+ v 1)) 0)
            (hash-table-delete! ht (list-ref keys 2))
            (let ((intern (hash-table-intern! ht (list-ref keys 2) (lambda () 'back))))
              (gc)
              (list intern
                    (hash-table-size ht)
                    (map (lambda (k) (hash-table-ref/default ht k #f)) keys)
                    (hash-table-contains? ht (list-ref keys 3))
                    (hash-table-fold ht (lambda (k v acc) (+ acc 1)) 0)
                    (hash-table-count (lambda (k v) (number? v)) ht)
                    (length (hash-table->alist ht))
                    (hash-table-mutable? (hash-table-copy ht))
                    (hash-table? ht))))))
    (equal? (run (make-hash-table (make-eq-comparator)))
            (run (make-hash-table (make-eq-comparator) 'weak-keys 'weak-values)))))

;; Upstream's equality-predicate form took its first optional argument as the
;; hash function, whatever it was: the table's first insertion then applied
;; the symbol.
(test-equal "the equality-predicate form takes a weakness as an option, not a hash function"
  'found
  (let ((ht (make-hash-table eq? 'weak-keys))
        (key (fresh)))
    (hash-table-set! ht key 'found)
    (hash-table-ref/default ht key 'missing)))

;; `hash-table-copy`'s immutable copy is recorded in a table keyed by the
;; copy (deviation 2 in `125.sld`), which held it for ever until that table
;; became weak. Patina only: the row needs SRFI 124, and the registry is
;; Patina's.
(cond-expand
  (patina
   (test-equal "an immutable copy nothing holds is released" #t
     (let ((watch
            (let ((copy (hash-table-copy (make-hash-table (make-eq-comparator)))))
              (make-ephemeron copy 'copy))))
       (gc)
       (ephemeron-broken? watch))))
  (else))

(test-end)
