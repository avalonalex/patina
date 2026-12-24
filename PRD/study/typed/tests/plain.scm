;;; Two files of ordinary programs, unchanged.  The first ones never go wrong; each of the others
;;; does.
(import (scheme base) (scheme write) (patina typed))
(check-file "files/good-programs.scm")
(newline)
(check-file "files/bad-programs.scm")
