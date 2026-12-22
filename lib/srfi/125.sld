;; SRFI 125: Intermediate Hash Tables
;;
;; A thin layer over SRFI 69 and SRFI 128 rather than a hash table of its own.
;; `125/hash.scm` is byte-identical to upstream; provenance and licence are in
;; `lib/srfi/PROVENANCE.md`.
;;
;; Five deviations, all in the `(begin ...)` below and in `125.weak.scm` —
;; `125/hash.scm` itself is untouched. The first four exist because upstream
;; runs against chibi's *C-backed* SRFI 69, which already has behaviour the
;; portable reference implementation we bundle does not, so upstream inherits
;; what we have to supply; the fifth is a feature neither has.
;;
;; 1. **Hash-function arity.** SRFI 69 hash functions take `(obj [bound])` and
;;    return a value below `bound`; SRFI 128 comparator hash functions take
;;    `(obj)` and return anything. Our SRFI 69 always passes the bound, so a
;;    comparator's would be called with one argument too many. Every hash
;;    function reaching SRFI 69's constructors is therefore adapted, and called
;;    with one argument.
;;
;;    That placement is a trade, not an oversight, and neither side is free:
;;    adapting *only* the comparator path would leave a caller who extracts
;;    `(comparator-hash-function c)` by hand and passes it along — which the
;;    upstream conformance suite does — handing SRFI 69 a one-argument
;;    procedure. Adapting everything instead costs the reverse: a hash function
;;    that *requires* two arguments works under plain `(srfi 69)`, which always
;;    supplies the bound, and fails here. Adapting everything is the better
;;    trade because every hash function SRFI 69 itself defines takes the bound
;;    optionally, so a conforming one is always callable with one argument;
;;    only a two-argument-only procedure, which SRFI 125 never produces, is
;;    lost. Distinguishing them needs arity introspection Scheme does not have.
;;
;;    `lib/srfi/113/sets-impl.scm`'s `modulizer` is the same shim for the same
;;    mismatch, inside a vendored include.
;;
;; 2. **Immutability.** Upstream uses `(chibi ast)`'s `immutable?` and
;;    `make-immutable!` for `hash-table-mutable?` and the immutable result of a
;;    one-argument `hash-table-copy`. Patina has no object-level immutability,
;;    so the flag lives in a table keyed by identity. Two consequences worth
;;    stating rather than leaving to be discovered:
;;      - the flag is **advisory**. SRFI 69's `hash-table-set!` cannot consult
;;        it, so mutating a table that reports `(hash-table-mutable? ht)` =>
;;        `#f` still succeeds. chibi's object-level mark is enforced; this is
;;        not.
;;      - the table is weak in its keys (deviation 5), so an immutable copy
;;        nothing else holds is released with its entry. Until 5a.12d it held
;;        every copy for the life of the process, and the leaky spelling was
;;        the default one, `(hash-table-copy ht)`.
;;
;; 3. **`hash-table-ref` and `hash-table-update!`** take SRFI 125's `success`
;;    argument, which SRFI 69's do not; inherited, `success` was accepted and
;;    silently ignored.
;;
;; 4. **`hash-table-union!`** (spelled `merge!` upstream, which `hash.scm`
;;    aliases) must leave associations already in the first table alone.
;;    SRFI 69's overwrites them, which silently gave the *second* table
;;    priority — the opposite of what SRFI 125 specifies, and invisible
;;    because both tables still end up the right size.
;;
;; 5. **Weakness** (5a.12d, #1053). `weak-keys`, `ephemeral-keys`,
;;    `weak-values` and `ephemeral-values`, given to `make-hash-table` or
;;    `alist->hash-table`, make a table that drops an entry once the collector
;;    finds its key, or its value, unreachable; every one is ephemeral, which
;;    SRFI 125 allows where weak was asked for. Upstream drops the arguments
;;    (and so do chibi and Gauche, measured): `hash.scm`'s `make-hash-table`
;;    reads `o` only for a hash function, and in the equality-predicate form
;;    took a symbol there as one. So the two constructors and
;;    `hash-table-empty-copy`, which must keep a table's weakness, are this
;;    library's own, exported under upstream's names; a weak table is
;;    `125.weak.scm`'s record, and every operation on a table that `hash.scm`
;;    and the exports reach sends a weak one there and any other to SRFI 69.
;;    SRFI 125 mandates no weakness and requires no error for one an
;;    implementation lacks; an earlier comment here said it did, which was
;;    wrong (#782, row 11).
;;
;; Widening `(srfi 69)` itself was considered and rejected for 3, 4 and 5: it
;; is a separate published SRFI with its own narrower spec and 16 importers in
;; the compat corpus, so changing it would alter results for code that never
;; asked for SRFI 125.
(define-library (srfi 125)
  (import (scheme base)
          ;; SRFI 128 also binds `string-hash` and `string-ci-hash`, to the
          ;; one-argument convention; SRFI 125 re-exports SRFI 69's, which take
          ;; an optional bound, so 128's are excluded rather than left to
          ;; collide.
          (except (srfi 128) string-hash string-ci-hash)
          ;; The three names deviations 3 and 4 replace are excluded; the two
          ;; constructors are renamed so deviation 1 can wrap what they are
          ;; handed. Every name an operation on a table reaches is renamed
          ;; too, for deviation 5 to send a weak table elsewhere; the `%`
          ;; names it defines over them are upstream's own rename list.
          (rename (except (srfi 69)
                          hash-table-ref hash-table-update! hash-table-merge!)
                  (make-hash-table srfi-69:make-hash-table)
                  (alist->hash-table srfi-69:alist->hash-table)
                  (hash-table? srfi-69:hash-table?)
                  (hash-table-equivalence-function
                   srfi-69:hash-table-equivalence-function)
                  (hash-table-hash-function srfi-69:hash-table-hash-function)
                  (hash-table-ref/default srfi-69:hash-table-ref/default)
                  (hash-table-exists? srfi-69:hash-table-exists?)
                  (hash-table-update!/default srfi-69:hash-table-update!/default)
                  (hash-table-size srfi-69:hash-table-size)
                  (hash-table-keys srfi-69:hash-table-keys)
                  (hash-table-values srfi-69:hash-table-values)
                  (hash-table-walk srfi-69:hash-table-walk)
                  (hash-table->alist srfi-69:hash-table->alist)
                  (hash-table-copy srfi-69:hash-table-copy)
                  (hash-table-set! srfi-69:hash-table-set!)
                  (hash-table-delete! srfi-69:hash-table-delete!)
                  (hash-table-fold srfi-69:hash-table-fold))
          (only (srfi 124) make-ephemeron ephemeron-datum)
          (only (patina internal predicates) equal-hash))
  (export
   ;; Constructors (deviation 5 for the two that take a weakness):
   (rename make-hash-table/weakness make-hash-table)
   hash-table hash-table-unfold
   (rename alist->hash-table/weakness alist->hash-table)
   ;; Predicates:
   hash-table? hash-table-contains? hash-table-exists?
   hash-table-empty? hash-table=? hash-table-mutable?
   ;; Accessors:
   hash-table-ref hash-table-ref/default
   ;; Mutators:
   hash-table-set! hash-table-delete! hash-table-intern!
   hash-table-update! hash-table-update!/default hash-table-pop!
   hash-table-clear!
   ;; The whole hash table:
   hash-table-size hash-table-keys hash-table-values
   hash-table-entries hash-table-find hash-table-count
   ;; Mapping and folding:
   hash-table-map hash-table-for-each hash-table-walk
   hash-table-map! hash-table-map->list hash-table-fold hash-table-prune!
   ;; Copying and conversion:
   hash-table-copy (rename hash-table-empty-copy/weakness hash-table-empty-copy)
   hash-table->alist
   ;; Hash tables as sets:
   hash-table-union! hash-table-merge!
   hash-table-intersection! hash-table-difference! hash-table-xor!
   ;; Hash functions and reflectivity:
   hash string-hash string-ci-hash hash-by-identity
   hash-table-equivalence-function hash-table-hash-function)

  ;; Before the body below, whose `immutable-tables` is one of its tables.
  (include "125.weak.scm")

  (begin
    ;; Deviation 1.
    (define (as-srfi-69-hash-function hash)
      (lambda (obj . bound)
        (let ((h (hash obj)))
          (if (pair? bound) (modulo h (car bound)) h))))

    (define (%make-hash-table equal hash)
      (srfi-69:make-hash-table equal (as-srfi-69-hash-function hash)))

    (define (%alist->hash-table alist equal hash)
      (srfi-69:alist->hash-table alist equal (as-srfi-69-hash-function hash)))

    ;; Deviation 2. Keyed by identity, and hashed by it too: SRFI 69's
    ;; `hash-by-identity` is `eq?`'s own hash, for a table its object's word,
    ;; which separates the tables and does not move when one's contents change.
    ;; `equal-hash` hashed a table by its slot until it walked a record's
    ;; fields (#1018); after that a mutation of a key or value an immutable
    ;; table shares moved its hash, and the table read as mutable.
    ;; Weak in its keys (deviation 5), so an immutable table nothing else
    ;; holds is released with its entry.
    (define immutable-tables
      (make-weak-table 'keys eq? hash-by-identity))

    (define (immutable? ht)
      (hash-table-ref/default immutable-tables ht #f))

    (define (make-immutable! ht)
      (%hash-table-set! immutable-tables ht #t)
      ht)

    ;; Deviation 3.
    (define missing (list 'missing))

    (define (hash-table-ref ht key . failure+success)
      (let ((value (hash-table-ref/default ht key missing)))
        (cond
         ((eq? value missing)
          (if (pair? failure+success)
              ((car failure+success))
              (error "hash-table-ref: no association for key" key)))
         ((and (pair? failure+success) (pair? (cdr failure+success)))
          ((cadr failure+success) value))
         (else value))))

    ;; SRFI 125 defines this as `(hash-table-set! ht key (updater
    ;; (hash-table-ref ht key failure success)))`, so it is written that way.
    (define (hash-table-update! ht key updater . failure+success)
      (%hash-table-set!
       ht key
       (updater (apply hash-table-ref ht key failure+success))))

    ;; Deviation 4.
    (define (hash-table-merge! ht1 ht2)
      (hash-table-walk
       ht2
       (lambda (key value)
         (if (not (hash-table-exists? ht1 key))
             (%hash-table-set! ht1 key value))))
      ht1)

    ;; Deviation 5. Each operation on a table takes a weak one to
    ;; `125.weak.scm` and any other to SRFI 69.
    (define (hash-table? obj)
      (or (srfi-69:hash-table? obj) (weak-table? obj)))
    (define (hash-table-equivalence-function ht)
      (if (weak-table? ht)
          (weak-table-equality ht)
          (srfi-69:hash-table-equivalence-function ht)))
    (define (hash-table-hash-function ht)
      (if (weak-table? ht)
          (weak-table-hash ht)
          (srfi-69:hash-table-hash-function ht)))
    (define (hash-table-ref/default ht key default)
      (if (weak-table? ht)
          (weak-table-ref/default ht key default)
          (srfi-69:hash-table-ref/default ht key default)))
    (define (hash-table-exists? ht key)
      (if (weak-table? ht)
          (weak-table-contains? ht key)
          (srfi-69:hash-table-exists? ht key)))
    (define (hash-table-update!/default ht key updater default)
      (if (weak-table? ht)
          (weak-table-set! ht key
                           (updater (weak-table-ref/default ht key default)))
          (srfi-69:hash-table-update!/default ht key updater default)))
    (define (hash-table-size ht)
      (if (weak-table? ht)
          (weak-table-size ht)
          (srfi-69:hash-table-size ht)))
    (define (hash-table-keys ht)
      (if (weak-table? ht)
          (weak-table-fold ht (lambda (key value acc) (cons key acc)) '())
          (srfi-69:hash-table-keys ht)))
    (define (hash-table-values ht)
      (if (weak-table? ht)
          (weak-table-fold ht (lambda (key value acc) (cons value acc)) '())
          (srfi-69:hash-table-values ht)))
    (define (hash-table-walk ht proc)
      (if (weak-table? ht)
          (weak-table-walk ht proc)
          (srfi-69:hash-table-walk ht proc)))
    (define (hash-table->alist ht)
      (if (weak-table? ht)
          (weak-table-fold ht (lambda (key value acc) (cons (cons key value) acc))
                           '())
          (srfi-69:hash-table->alist ht)))
    (define (%hash-table-copy ht)
      (if (weak-table? ht)
          (weak-table-copy ht)
          (srfi-69:hash-table-copy ht)))
    (define (%hash-table-set! ht key value)
      (if (weak-table? ht)
          (weak-table-set! ht key value)
          (srfi-69:hash-table-set! ht key value)))
    (define (%hash-table-delete! ht key)
      (if (weak-table? ht)
          (weak-table-delete! ht key)
          (srfi-69:hash-table-delete! ht key)))
    (define (%hash-table-fold ht kons knil)
      (if (weak-table? ht)
          (weak-table-fold ht kons knil)
          (srfi-69:hash-table-fold ht kons knil)))

    ;; The constructors' arguments after the comparator or equality
    ;; predicate: a weakness among them makes a weak table. Upstream's
    ;; equality-predicate form takes its first as the hash function, a
    ;; symbol too, so only procedures are passed on to it (SRFI 125: none
    ;; of the other arguments can be a procedure).
    (define (equality+hash x o)
      (if (comparator? x)
          (values (comparator-equality-predicate x)
                  (as-srfi-69-hash-function (comparator-hash-function x)))
          (let ((procs (procedures-of o)))
            (values x (as-srfi-69-hash-function (opt-hash x procs))))))

    (define (procedures-of ls)
      (cond ((null? ls) '())
            ((procedure? (car ls)) (cons (car ls) (procedures-of (cdr ls))))
            (else (procedures-of (cdr ls)))))

    (define (make-hash-table/weakness x . o)
      (let ((weakness (weakness-requested o)))
        (if weakness
            (call-with-values (lambda () (equality+hash x o))
              (lambda (equality hash) (make-weak-table weakness equality hash)))
            (apply make-hash-table x (procedures-of o)))))

    (define (alist->hash-table/weakness alist x . o)
      (if (weakness-requested o)
          (let ((ht (apply make-hash-table/weakness x o)))
            (for-each
             (lambda (entry)
               (if (not (hash-table-exists? ht (car entry)))
                   (%hash-table-set! ht (car entry) (cdr entry))))
             alist)
            ht)
          (apply alist->hash-table alist x (procedures-of o))))

    (define (hash-table-empty-copy/weakness ht)
      (if (weak-table? ht)
          (weak-table-empty-copy ht)
          (hash-table-empty-copy ht))))

  (include "125/hash.scm"))
