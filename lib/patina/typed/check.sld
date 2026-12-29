;; The checker of `(patina typed)` (#1304).  It looks at a program and does not run it:
;;
;;   (check-forms '((: size (-> (U String #f) Integer))
;;                  (define (size x) (string-length x))))       =>  #f
;;
;;   size: in (string-length x)
;;      x can be #f and has to be String
;;
;; #t means: nothing is called that is no procedure, no procedure gets a value of a kind that it
;; does not take, and the type of each expression is right.  It says nothing about an index that is
;; too large, or a division by 0.  When it cannot be sure the answer is #f, and it says what it
;; misses.
;;
;; This one gets the program without its imports.  `(patina typed)` checks a program where it stands
;; and then runs it.  In `(patina typed notation)` type lines stand for nothing.
;;
;; A procedure without a type line is read again at each call, and what the variables of a loop hold
;; is guessed, see texts.scm.  (watch-loops! #t) prints the guesses.  (expand-forms '(form ...)) is
;; the program without its macros.
;;
;; An experiment: until #1315 is finished, names here may change without notice.
;; PRD/typed/TYPED_DESIGN.md explains the code: tests are in chapter 4 (rules.scm), calls in chapters
;; 5 and 6 (calls.scm), what can change in chapter 7 (cells.scm), loops in chapters 8 and 11 (texts.scm
;; and guesses.scm), and what happens to a program in chapter 20 (definitions.scm), and to its macros
;; (expand.scm).
(define-library (patina typed check)
  (import (scheme base) (scheme write) (scheme char) (only (scheme inexact) finite? infinite? nan?)
          (only (scheme lazy) promise?) (patina typed core)
          (only (patina typed arithmetic) fixed just constant-of terms-of combine multiply unknowns-in))
  (export check-forms expand-forms standard-type watch-loops! type-rule! no-rule-runs! statement-of set-prover!
          accepted remember! guarded guarded? behind    ; for the macro `typed`, in (patina typed)
          all-names                     ; for a test, of the names that `typed` finds
          ;; the rest is for `(patina typed files)`
          begin-files! end-files! note-place! place-in-a-file place-now at splice! note-behind! wrong code as-data
          complaints-of with-nothing-asked quiet separate-look typed-word print print-place last
          standard-library unchecked-library unchecked-meaning import-names library-in
          import-all library? library-unchecked? look-at-part)
  (include "complain.scm" "look.scm" "hints.scm" "cells.scm" "calls.scm" "texts.scm"
           "guesses.scm" "shapes.scm" "macros.scm" "expand.scm" "forms.scm" "definitions.scm" "kept.scm" "lambdas.scm"
           "rules.scm" "records.scm" "steady.scm" "computed.scm" "lemmas.scm"
           "table.scm" "guards.scm" "known.scm" "imports.scm" "front.scm"))
