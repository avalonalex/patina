;; A nested driver-level churn loop (PRD/GC_PRD.md §19, row 4e's gate; K16,
;; #948): `environment` loads (nested churn), whose body allocates 2 M
;; vectors, from probes/libs (the workload's `libraries`). On the VM the load
;; runs in the load stub's frame, whose `LoadLibraryAtCall` lends the
;; dispatching loop's driver to the body's loop, which collects during the
;; load with a bounded heap. The tree-walker's load at a call stays deferred
;; for good (the owner's ruling of 2026-12-01 on #977's Q3): the whole body's
;; garbage is held to the end of the load, one collection after it.
;;
;; It measures what each backend's premise says, and fails if it stops
;; holding. The premises are the default trigger's, under which nothing
;; collects before the load (as libload-point-c's, #799). The VM's window is
;; held under K16's 64 MiB, and the tree-walker's at 250 MiB or more, as
;; libload-point-c's deferred load is.
(import (scheme base) (scheme eval) (scheme write) (patina debug))
(define e (environment '(nested churn)))
(let* ((s (gc-stats))
       (collections (cdr (assq 'collections s)))
       (window (cdr (assq 'deferral-max-bytes s))))
  (cond-expand
    (patina-vm
     (unless (and (>= collections 10) (< window (* 64 1024 1024)))
       (error "the nested load no longer collects" collections window)))
    (else
     (unless (and (= collections 1) (>= window (* 250 1024 1024)))
       (error "the tree-walker's nested load no longer defers" collections window))))
  (display "ok") (newline))
