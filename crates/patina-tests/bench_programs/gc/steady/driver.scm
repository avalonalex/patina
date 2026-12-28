;; The steady-state lane's driver (PRD/GC_PRD.md §17.4, #652), included by
;; every row. A row defines `(cycle i)`, one iteration of what it repeats,
;; and calls `(steady-run cycle)`, which runs it 4N times, N the first
;; command-line argument, and prints readings at N, 2N, 3N and 4N for
;; scripts/run_steady_state.py, one key=value per key:
;;
;;   STEADY at=<cycle> cpu-us=<..> pause-total-us=<..> collections=<..>
;;   STEADY-AFTER at=<cycle> live-bytes=<..> ... collections=<..>
;;
;; The first, `steady-before-keys`, at each of the four. At N and 4N it is
;; read before the driver calls (gc) twice, and the second,
;; `steady-after-keys`, after, once the driver has taken `steady-settle`'s
;; steps, in which the memory the second (gc) found empty again goes back to
;; the system (5e.5, #1057): what the collection found, live-bytes, the
;; footprint's two parts, sparse-bytes and the per-owner counts, then the times. (gc)
;; collects at its call, so these readings are deterministic. `block-bytes` is
;; the compiled tier's memory, from (jit-stats), `none` where it is off. The segments
;; [N, 2N) and [3N, 4N) are timed by cpu-us less pause-total-us, and the
;; forced collections fall outside them.
;;
;; The per-owner counts are `steady-per-owner-keys`, each an SS5 clause of
;; its own in the runner (`SS5:<key>`), whose PER_OWNER_KEYS must be this
;; list: a test keeps the two equal. A key comes with the PR that adds it to
;; (gc-stats). Every key is read through `steady-value`, which prints `none`
;; for a key the statistics lack or one that answers #f, and the runner fails a
;; row that reads `none` in a key one of its clauses reads.
;;
;; A row that holds a key to a bound (the runner's `Row.bounds`, #910) calls
;; `(steady-bound-reading keys)` where the bound is to hold, before
;; `steady-run`: two (gc)s, then one line,
;;
;;   STEADY-BOUND at=0 <key>=<..> ...
;;
;; A row that drops a peak and then waits (the runner's `Row.idle`, 5e.6,
;; #1057) calls `(steady-idle-reading)` where it would wait, before
;; `steady-run`: one line before a `(notify-idle)`, at=0, and one after it,
;; at=1,
;;
;;   STEADY-IDLE at=<0 or 1> live-bytes=<..> ... collections=<..>

(define (steady-arg k)
  (list-ref (command-line) k))

(define (steady-number k)
  (string->number (steady-arg k)))

(define steady-per-owner-keys '(symbols ports namespaces cells binding-records code-units scope-sets documents))

(define steady-before-keys '(cpu-us pause-total-us collections))

(define steady-after-keys
  (append '(live-bytes committed-bytes external-bytes sparse-bytes)
          steady-per-owner-keys
          '(block-bytes resident-bytes cpu-us pause-total-us collections)))

;; `key`'s value in `stats`, or `none` when they have no such key or it
;; answers #f, as `resident-bytes` and `cpu-us` do where they cannot be read.
(define (steady-value key stats)
  (let ((entry (assq key stats)))
    (if (and entry (cdr entry)) (cdr entry) 'none)))

(define (steady-print kind at keys stats)
  (display kind)
  (display " at=")
  (display at)
  (for-each (lambda (key)
              (display " ")
              (display key)
              (display "=")
              (display (steady-value key stats)))
            keys)
  (newline))

;; Run what the last collection left for after its pause: a slice at each
;; step, 4 MiB decommitted by one at most (docs/GC_DESIGN.md §4.5). A fixed
;; count, far past what any row's peak needs, so that a decommit that stopped
;; short shows.
(define (steady-settle)
  (let loop ((k 0))
    (if (< k 5000) (loop (+ k 1)))))

(define (steady-reading at forced)
  (let ((before (gc-stats)))
    (if forced
        (begin
          (gc)
          (gc)
          (steady-settle)
          (let ((after (append (gc-stats) (jit-stats))))
            (steady-print "STEADY" at steady-before-keys before)
            (steady-print "STEADY-AFTER" at steady-after-keys after)))
        (steady-print "STEADY" at steady-before-keys before))))

;; The reading a row's bounds are held to: `keys` of (gc-stats) after two
;; collections, which is when a returned stack's pages have gone back
;; (docs/GC_DESIGN.md §6.4).
(define (steady-bound-reading keys)
  (gc)
  (gc)
  (steady-print "STEADY-BOUND" 0 keys (gc-stats)))

;; What one `(notify-idle)` leaves, with no `(gc)` before the reading, which
;; would give the same memory back.
(define (steady-idle-reading)
  (define keys '(live-bytes committed-bytes external-bytes sparse-bytes collections))
  (let ((before (gc-stats)))
    (notify-idle)
    (let ((after (gc-stats)))
      (steady-print "STEADY-IDLE" 0 keys before)
      (steady-print "STEADY-IDLE" 1 keys after))))

(define (steady-run cycle)
  (let ((n (steady-number 1)))
    (let loop ((i 0))
      (cond ((= i n) (steady-reading i #t))
            ((or (= i (* 2 n)) (= i (* 3 n))) (steady-reading i #f)))
      (if (< i (* 4 n))
          (begin (cycle i) (loop (+ i 1)))
          (steady-reading i #t)))))
