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
;; To run a program that has type lines, import `(patina typed words)` in it.  There they stand for
;; nothing.  This one gets the program without its imports.
;;
;; A procedure that does something with its arguments needs a type line, and there are no loops yet
;; (#1309).  (expand-forms '(form ...)) is the program without its macros.
;;
;; An experiment: until #1315 is finished, names here may change without notice.
;; PRD/typed/TYPED_DESIGN.md explains the code: tests are in chapter 4 (facts.scm and rules.scm),
;; calls in chapters 5 and 6 (calls.scm), what can change in chapter 7 (cells.scm), and what happens
;; to a program in chapter 20 (definitions.scm), and to its macros (expand.scm).
(define-library (patina typed check)
  (import (scheme base) (scheme write) (patina typed core))
  (export check-forms expand-forms standard-type)
  (include "complain.scm" "facts.scm" "look.scm" "hints.scm" "cells.scm" "calls.scm" "shapes.scm"
           "macros.scm" "expand.scm" "forms.scm" "definitions.scm" "lambdas.scm" "rules.scm"
           "records.scm" "table.scm" "front.scm"))
