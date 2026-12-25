;;; Libraries that nobody wrote for this checker, unchanged, with their type lines in files of their
;;; own.  And a program, with type lines in it; then the same with a line for each procedure.
(import (scheme base) (scheme process-context) (patina typed))
(exit (if (and (check-files "files/vector-edit.sld" "files/lists.sld" "files/sorts.sld"
                            "files/sudoku.scm")
               (check-file "files/sudoku.scm" "files/sudoku-all.types"))
          0 1))
