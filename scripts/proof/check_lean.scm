;;; Check a file that Lean 4.38 wrote, and tell more about the theorems of these names:
;;;
;;;   patina --isolated-libraries scripts/proof/check_lean.scm FILE [NAME ...]
;;;
;;; `lean4export` writes such files, and so does export.lean in this directory.  The exit status is
;;; 0 for "accepted", 1 for "rejected", 2 for "nobody knows", and 3 if no check took place.
;;; docs/PROOF_LIBRARY.md has more in chapter 23.
(import (scheme base) (scheme write) (scheme process-context) (patina proof lean))
(let ((arguments (cdr (command-line))))
  (if (null? arguments)
      (begin (display "Which file?") (newline) (exit 3))
      (apply check-lean-file (car arguments) (map string->symbol (cdr arguments)))))
