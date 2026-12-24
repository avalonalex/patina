;;; check-file.scm DECLARATIONS: the second look.  This program loads the kernel
;;; and nothing else of the library, and checks every declaration of a file.
;;; It ends with an error if one is refused.
(import (scheme base) (scheme process-context) (patina proof file))
(check-file (cadr (command-line)))
