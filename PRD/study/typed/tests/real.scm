;;; Libraries that nobody wrote for this checker, unchanged.  Their type lines are in files of their
;;; own.
(import (scheme base) (scheme process-context) (patina typed))
(exit (if (check-files "files/vector-edit.sld" "files/lists.sld" "files/sorts.sld") 0 1))
