;; a library that exports a car of its own, and a program that imports both
(define-library (two-cars)
  (export (rename first-of car))
  (import (scheme base) (patina typed))
  (begin
    (: first-of (-> Any String))
    (define (first-of x) "first")))
(import (scheme base) (scheme write) (two-cars))
(display (+ 1 (car '(1))))
