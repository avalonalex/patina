;;; Libraries that nobody wrote for this checker, unchanged, with their type lines in files of their
;;; own.  And a program, with type lines in it.
(import (scheme base) (scheme process-context) (patina typed))
(exit (if (check-files "files/vector-edit.sld" "files/lists.sld" "files/sorts.sld"
                       "files/sudoku.scm")
          0 1))
