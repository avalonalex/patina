;; docs/TYPED_LIBRARY.md, chapter 19: what the types of (rnrs lists) say about a program that uses it.
(import (scheme base) (scheme write) (only (rnrs lists) filter find))

(define mixed '(1 "one" 2 "two"))

(display (apply string-append (filter string? mixed)))
(newline)
(display (+ 10 (find number? mixed)))
(newline)
