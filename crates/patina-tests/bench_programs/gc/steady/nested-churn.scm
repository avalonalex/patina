;; Churn inside a load a running program asks for (PRD/GC_PRD.md §19, row
;; 4e's gate; #948): `environment` loads (nested steady), whose body runs the
;; cycles, one 16-element vector each, dropped by the next. On the VM the load
;; runs with the driver its load stub's `LoadLibraryAtCall` lends, so the
;; body's loop collects as the program's would. VM only: the tree-walker's
;; load at a call stays deferred for good (the owner's ruling of 2026-12-01
;; on #977's Q3), which the GBS probe nested-churn holds instead.
(import (scheme base) (scheme eval))
(environment '(nested steady))
