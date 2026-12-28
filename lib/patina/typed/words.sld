;; What a program writes for `(patina typed)` (#1304).  All of it stands for ordinary Scheme, or for
;; nothing, so that a program is the same with it and without it.  `(patina typed)` and
;; `(patina typed notation)` have these words, and `typed` as well.  `(patina typed check)` looks at
;; them.
(define-library (patina typed words)
  (import (scheme base))
  (export ann trust assert : define-type define-lemma believe use (rename export-word export) in-a-list define-in-turn)
  (begin
    (define-syntax ann (syntax-rules () ((_ e type) e)))        ; e, and the checker has to agree
    (define-syntax trust (syntax-rules () ((_ e type) e)))      ; e, and nobody checks the type
    (define-syntax : (syntax-rules () ((_ name type) (begin)))) ; what the name stands for
    (define-syntax believe              ; of other code
      (syntax-rules () ((_ name type) (begin)) ((_ name type by rule) (begin))))
    (define-syntax define-lemma         ; a procedure that does nothing: what counts is its type
      (syntax-rules () ((_ name type by theorem) (define (name . arguments) (if #f #f)))))
    ;; What a typed form takes from others; `typed` knows it.  It is a word with a meaning of its own,
    ;; since at Gauche's prompt `use` is something else.
    (define-syntax use
      (syntax-rules () ((_ . x) (error "typed: (use ...) comes first in a typed form"))))
    (define-syntax export-word          ; the names that a typed form guards
      (syntax-rules () ((_ . x) (error "typed: (export ...) comes first in a typed form"))))
    ;; The name of a type is defined, so that a library can export it, and other typed forms can use
    ;; it: they find it by its value.
    (define-syntax define-type
      (syntax-rules ()
        ((_ (name . parameters) . type) (define name (list 'type 'name)))
        ((_ name . type) (define name (list 'type 'name)))))
    ;; What a form exports comes out of it in a list, since Gauche has no more than 20 values at once.
    ;; (In Patina a `list` that stands beside the forms would be theirs, if they define one: #771.)
    (define-syntax in-a-list (syntax-rules () ((_ x ...) (list x ...))))
    (define-syntax define-in-turn
      (syntax-rules ()
        ((_ values) (begin))
        ((_ values name . more)
         (begin (define name (car values)) (define-in-turn (cdr values) . more)))))
    (define (assert ok) (if (not ok) (error "assertion failed")))))
