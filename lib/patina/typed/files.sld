;; The checker of `(patina typed)` for files (#1304).  It reads a program or a library, and does not
;; run it:
;;
;;   (check-files "shapes.sld" "main.scm")          =>  #t if nothing is wrong
;;
;;   main.scm:5:25: in (* 2 x)
;;      x is "three" and has to be Number
;;
;; It follows the imports.  A library that has types is checked first, once: one that imports
;; `(patina typed)`, or `(patina typed notation)`, or that has type lines in a file next to it,
;; `shapes.types` for `shapes.sld`.  Of all others it knows the names, and a program that uses one says
;; what to expect of it, with `believe`.
;;
;; A library (a b) is looked for as a/b.sld, beside the program, where the library that wants it would
;; be too, and in the `library-folders`.  It may be in one of them only.  Programs pay nothing for this: they need not even import
;; `(patina typed)`.
;;
;; An experiment: until #1315 is finished, names here may change without notice.
;; PRD/typed/TYPED_DESIGN.md explains it, in chapter 19.
(define-library (patina typed files)
  (import (scheme base) (scheme char) (scheme eval) (scheme file) (scheme read) (scheme write)
          (patina typed core) (patina typed standard) (patina typed check))
  (export check-files check-file library-folders
          text-of)                      ; for tests: files that are not on the disk
  (include "reader.scm" "files.scm"))
