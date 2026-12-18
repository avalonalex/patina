;;; SRFI 125's weak and ephemeral tables (5a.12d, #1053).
;;;
;;; Patina-authored; `125/hash.scm` is upstream's. A table made with
;;; `weak-keys`, `ephemeral-keys`, `weak-values` or `ephemeral-values` is this
;;; record, not a SRFI 69 table: SRFI 69 is a separate published SRFI with its
;;; own importers, and its buckets hold plain pairs. `125.sld` sends each
;;; operation on one of these here, and every other table to SRFI 69.
;;;
;;; **Every weakness is ephemeral.** SRFI 125 lets an implementation use
;;; ephemeral keys or values where weak ones were asked for, and an
;;; ephemeron is the one weak reference the runtime has (SRFI 124). An entry
;;; is held through ephemerons whose datum is the entry's `(key . value)`
;;; pair:
;;;
;;;   - keys:   (ephemeron key pair)
;;;   - values: (ephemeron value pair)
;;;   - both:   (ephemeron key (ephemeron value pair))
;;;
;;; so it lives while its key, its value, or both are reachable from outside
;;; the table, and a value that refers to its own key does not keep it (the
;;; difference between ephemeral and weak). The collector breaks the
;;; ephemerons; the table drops a broken entry when an operation meets it.
;;;
;;; **What is reachable.** The collector decides, by heap reachability, so a
;;; key the program can re-create stays: an immediate (a fixnum, a character,
;;; a boolean) never breaks, nor does an interned symbol, which the symbol
;;; table holds (PRD §9.5's canonicality rule keeps it so once the table is
;;; weak). A string or a list key in an `equal?` table breaks when the
;;; object stored dies, even though an equal one could be built again: that
;;; is what a weak `equal?` table means.
;;;
;;; **Reading an entry.** An entry's pair is read with `ephemeron-datum`,
;;; which answers `#f` once the ephemeron is broken. Whoever holds the pair
;;; holds the key and the value, so an entry read live stays live while it is
;;; used; there is no window between a check and a read.
;;;
;;; **Size.** `hash-table-size` drops the broken entries before it counts, so
;;; it is exact and takes time in the table's size, not SRFI 125's constant
;;; time. A size that counted entries the collector had already broken would
;;; disagree with `hash-table-keys`.

(define-record-type <weak-hash-table>
  (%make-weak-table weakness equality hash count buckets)
  weak-table?
  ;; `keys`, `values` or `both`.
  (weakness weak-table-weakness)
  (equality weak-table-equality)
  ;; SRFI 69's convention, `(obj bound)`, as `125.sld` adapts every hash
  ;; function to: what `hash-table-hash-function` answers for any table.
  (hash weak-table-hash)
  ;; Entries added and not yet deleted or dropped: an upper bound on the live
  ;; ones, which the resize reads.
  (count weak-table-count weak-table-set-count!)
  (buckets weak-table-buckets weak-table-set-buckets!))

(define weak-initial-buckets 64)

(define (make-weak-table weakness equality hash)
  (%make-weak-table weakness equality hash 0
                    (make-vector weak-initial-buckets '())))

;; The weakness a constructor's arguments ask for, or #f: SRFI 125's four
;; symbols, in any order among its other arguments.
(define (weakness-requested args)
  (let lp ((args args) (keys #f) (values #f))
    (cond
     ((pair? args)
      (case (car args)
        ((weak-keys ephemeral-keys) (lp (cdr args) #t values))
        ((weak-values ephemeral-values) (lp (cdr args) keys #t))
        (else (lp (cdr args) keys values))))
     ((and keys values) 'both)
     (keys 'keys)
     (values 'values)
     (else #f))))

(define (weak-entry weakness key value)
  (let ((pair (cons key value)))
    (case weakness
      ((keys) (make-ephemeron key pair))
      ((values) (make-ephemeron value pair))
      (else (make-ephemeron key (make-ephemeron value pair))))))

;; The entry's `(key . value)` pair, or #f once it is broken.
(define (weak-entry-pair weakness entry)
  (if (eq? weakness 'both)
      (let ((inner (ephemeron-datum entry)))
        (and inner (ephemeron-datum inner)))
      (ephemeron-datum entry)))

(define (weak-bucket-index table key)
  ((weak-table-hash table) key (vector-length (weak-table-buckets table))))

;; The bucket at `index` with its broken entries dropped, and the count
;; lowered by them.
(define (weak-bucket-pruned! table index)
  (let ((weakness (weak-table-weakness table))
        (buckets (weak-table-buckets table)))
    (let lp ((entries (vector-ref buckets index)) (kept '()) (dropped 0))
      (cond
       ((pair? entries)
        (if (weak-entry-pair weakness (car entries))
            (lp (cdr entries) (cons (car entries) kept) dropped)
            (lp (cdr entries) kept (+ dropped 1))))
       (else
        (if (> dropped 0)
            (begin
              (vector-set! buckets index kept)
              (weak-table-set-count! table (- (weak-table-count table) dropped))))
        (vector-ref buckets index))))))

;; The live pair whose key is `key`'s equal, or #f; its bucket pruned on the
;; way.
(define (weak-lookup table key)
  (let ((index (weak-bucket-index table key))
        (equality (weak-table-equality table))
        (weakness (weak-table-weakness table)))
    (let lp ((entries (weak-bucket-pruned! table index)))
      (and (pair? entries)
           (let ((pair (weak-entry-pair weakness (car entries))))
             (if (and pair (equality key (car pair)))
                 pair
                 (lp (cdr entries))))))))

(define (weak-table-ref/default table key default)
  (let ((pair (weak-lookup table key)))
    (if pair (cdr pair) default)))

(define (weak-table-contains? table key)
  (and (weak-lookup table key) #t))

(define (weak-table-delete! table key)
  (let* ((index (weak-bucket-index table key))
         (equality (weak-table-equality table))
         (weakness (weak-table-weakness table))
         (buckets (weak-table-buckets table)))
    (let lp ((entries (weak-bucket-pruned! table index)) (before '()))
      (when (pair? entries)
        (let ((pair (weak-entry-pair weakness (car entries))))
          (if (and pair (equality key (car pair)))
              (begin
                (vector-set! buckets index (append (reverse before) (cdr entries)))
                (weak-table-set-count! table (- (weak-table-count table) 1)))
              (lp (cdr entries) (cons (car entries) before))))))))

(define (weak-table-set! table key value)
  (let ((pair (weak-lookup table key))
        (weakness (weak-table-weakness table)))
    (cond
     ((and pair (eq? weakness 'keys))
      ;; The ephemeron is keyed by the key, which stays: the pair is its
      ;; datum, and it changes in place.
      (set-cdr! pair value))
     (else
      ;; A new key, or an ephemeron keyed by the value, which changes:
      ;; the old entry goes and a new one takes its place.
      (if pair (weak-table-delete! table key))
      (let ((index (weak-bucket-index table key))
            (buckets (weak-table-buckets table)))
        (vector-set! buckets index
                     (cons (weak-entry weakness key value)
                           (vector-ref buckets index)))
        (weak-table-set-count! table (+ (weak-table-count table) 1))
        (weak-table-maybe-grow! table))))))

;; Double the buckets once the count passes their number, as SRFI 69 does,
;; dropping broken entries first: a table whose entries the collector broke
;; does not grow for them.
(define (weak-table-maybe-grow! table)
  (when (> (weak-table-count table) (vector-length (weak-table-buckets table)))
    (let ((live (weak-table-pairs table))
          (length (vector-length (weak-table-buckets table))))
      (when (> (length* live) (quotient length 2))
        (weak-table-set-buckets! table (make-vector (* 2 length) '())))
      (weak-table-refill! table live))))

(define (length* ls)
  (let lp ((ls ls) (n 0))
    (if (pair? ls) (lp (cdr ls) (+ n 1)) n)))

;; Empty the buckets and add `pairs` back, each as a new entry.
(define (weak-table-refill! table pairs)
  (let ((buckets (weak-table-buckets table))
        (weakness (weak-table-weakness table)))
    (vector-fill! buckets '())
    (weak-table-set-count! table 0)
    (for-each
     (lambda (pair)
       (let ((index (weak-bucket-index table (car pair))))
         (vector-set! buckets index
                      (cons (weak-entry weakness (car pair) (cdr pair))
                            (vector-ref buckets index)))
         (weak-table-set-count! table (+ (weak-table-count table) 1))))
     pairs)))

;; The live entries' pairs, as a list the caller holds: a walk applies its
;; procedure to these, so what it does to the table cannot disturb the walk,
;; and an entry live when the walk began stays live through it.
(define (weak-table-pairs table)
  (let ((weakness (weak-table-weakness table))
        (buckets (weak-table-buckets table)))
    (let lp ((index (- (vector-length buckets) 1)) (acc '()))
      (if (< index 0)
          acc
          (lp (- index 1)
              (let inner ((entries (vector-ref buckets index)) (acc acc))
                (if (pair? entries)
                    (inner (cdr entries)
                           (let ((pair (weak-entry-pair weakness (car entries))))
                             (if pair (cons pair acc) acc)))
                    acc)))))))

(define (weak-table-size table)
  (let ((buckets (weak-table-buckets table)))
    (do ((index 0 (+ index 1)))
        ((= index (vector-length buckets)) (weak-table-count table))
      (weak-bucket-pruned! table index))))

(define (weak-table-walk table proc)
  (for-each (lambda (pair) (proc (car pair) (cdr pair)))
            (weak-table-pairs table)))

(define (weak-table-fold table kons knil)
  (let lp ((pairs (weak-table-pairs table)) (acc knil))
    (if (pair? pairs)
        (lp (cdr pairs) (kons (caar pairs) (cdar pairs) acc))
        acc)))

(define (weak-table-empty-copy table)
  (make-weak-table (weak-table-weakness table)
                   (weak-table-equality table)
                   (weak-table-hash table)))

(define (weak-table-copy table)
  (let ((copy (weak-table-empty-copy table)))
    (weak-table-walk table (lambda (key value) (weak-table-set! copy key value)))
    copy))
