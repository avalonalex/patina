;; Types as sets of values: the first part of `(patina typed)` (#1304), which will check Scheme
;; programs before they run.  Nothing is checked yet.
;;
;;   (define names (define-types '((define-type (Chain A) (U '() (Pairof A (Chain A)))))
;;                               standard-types))
;;   (define (type t) (parse t names))
;;   (fits? (type '(Chain Integer)) (type '(Listof Real)))      =>  #t
;;   (show (minus (type '(Chain Integer)) (type ''())))         =>  (Pairof Integer (Chain Integer))
;;
;; An experiment: until #1315 is finished, names here may change without notice.
;; PRD/typed/TYPED_DESIGN.md explains it: sets in chapter 2, tests in 4, procedures in 5, types for
;; all types in 6, and what can be changed in 7.  All types are listed in chapter 19.
;; Portable on purpose: R7RS-small, and nothing of Patina's own, so that chibi and Gauche run the
;; same tests.
(define-library (patina typed types)
  (import (scheme base) (scheme write))
  (export standard-types define-types parse show        ; how a person writes them
          fits? join meet minus type-of-datum           ; what one can ask
          fresh define-name!)                           ; for a record type
  (include "lists.scm" "types.scm" "inside.scm" "notation.scm"))
