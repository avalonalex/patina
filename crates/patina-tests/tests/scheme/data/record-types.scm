;; R7RS §5.5 record types: `define-record-type`, and the primitives under it.
;;
;; Migrated from `crates/patina-tests/tests/record_types.rs` (#193 Phase 2),
;; which is deleted. That file built a `TreeWalkInterpreter` by hand for every
;; test, so **none of its 41 tests ever ran on the VM**, the default backend —
;; the same coverage gap `hygiene.rs` had. Every row here runs on both.
;;
;; Two kinds of row, kept apart:
;;
;;   - `define-record-type` as R7RS specifies it — construction, predicates,
;;     accessors, modifiers, disjointness, generativity. Portable, and
;;     answered by chibi and Gauche on the oracle lane.
;;   - Patina's own record machinery: the `%record-*` primitives the macro
;;     expands to (`lib/scheme/base/records.scm`), the record type as a value,
;;     and how a record prints. `(scheme base)` exports those primitives —
;;     they would be unreachable otherwise (`primitives_reachable_by_import`)
;;     — so a portable file can name them, but only Patina has them. Each such
;;     row is scoped with `(cond-expand (patina) (else (test-skip 1)))`, so the
;;     oracles *report* a skip rather than losing the row, and each keeps its
;;     `define`s inside its own expression so nothing unbound runs at top
;;     level elsewhere.
;;
;; Divergences are recorded in `DIVERGENCES.tsv`, not restated here.

(import (scheme base) (scheme eval) (scheme write) (srfi 64))

(test-begin "record-types")

;; ── The record machinery (Patina-specific) ─────────────────────────────────
;;
;; A record type descriptor is `%make-record-type name fields`; a record is
;; `%make-record rtd field-vector`; fields are addressed by index. This is the
;; layer `define-record-type` expands to.

(cond-expand (patina) (else (test-skip 1)))
(test-equal "%make-record-type makes a record type descriptor" '(#t #f #f)
  (list (%record-type? (%make-record-type 'point '(x y)))
        (%record-type? 42)
        (%record-type? '())))

(cond-expand (patina) (else (test-skip 1)))
(test-assert "%make-record makes a record"
  (let ((rtd (%make-record-type 'point '(x y))))
    (%record? (%make-record rtd (vector 10 20)))))

(cond-expand (patina) (else (test-skip 1)))
(test-equal "%record-ref reads a field by index" '(10 20)
  (let* ((rtd (%make-record-type 'point '(x y)))
         (r (%make-record rtd (vector 10 20))))
    (list (%record-ref r 0) (%record-ref r 1))))

(cond-expand (patina) (else (test-skip 1)))
(test-equal "%record-set! writes a field by index" 100
  (let* ((rtd (%make-record-type 'point '(x y)))
         (r (%make-record rtd (vector 10 20))))
    (%record-set! r 0 100)
    (%record-ref r 0)))

(cond-expand (patina) (else (test-skip 1)))
(test-assert "%record-type-of answers the descriptor the record was made with"
  (let* ((rtd (%make-record-type 'point '(x y)))
         (r (%make-record rtd (vector 10 20))))
    (eq? (%record-type-of r) rtd)))

;; The type read from a record is one object (4g.4, #1022): the same each
;; time, and the one `define-record-type` bound, so `eq?` and `eqv?` agree
;; and an `eq?` table or an ephemeron keyed by it finds it again. chibi,
;; Gauche and Chez answer the same of their own record-type accessors.
(cond-expand (patina) (else (test-skip 1)))
(test-equal "the type read from a record twice is one object, the binding's" '(#t #t #t)
  (let ()
    (define-record-type point (make-point x y) point? (x point-x) (y point-y))
    (let ((p (make-point 1 2)))
      (list (eq? (%record-type-of p) (%record-type-of p))
            (eqv? (%record-type-of p) (%record-type-of p))
            (eq? (%record-type-of p) point)))))

(cond-expand (patina) (else (test-skip 1)))
(test-equal "two records of one type answer one type object" #t
  (let ()
    (define-record-type point (make-point x y) point? (x point-x) (y point-y))
    (eq? (%record-type-of (make-point 1 2)) (%record-type-of (make-point 3 4)))))

(cond-expand (patina) (else (test-skip 1)))
(test-equal "a descriptor knows its name and its fields" '(point (x y z))
  (let ((rtd (%make-record-type 'point '(x y z))))
    (list (%record-type-name rtd) (%record-type-fields rtd))))

(cond-expand (patina) (else (test-skip 1)))
(test-equal "%record-type-field-index finds a field, or answers #f" '(1 #f)
  (let ((rtd (%make-record-type 'point '(x y z))))
    (list (%record-type-field-index rtd 'y)
          (%record-type-field-index rtd 'w))))

;; Given an index, or the `#f` that stands for none, it answers that, of a
;; record type.
(cond-expand (patina) (else (test-skip 1)))
(test-equal "%record-type-field-index checks the type of an index it is given"
  '(2 #f error)
  (let ((rtd (%make-record-type 'point '(x y z))))
    (list (%record-type-field-index rtd 2)
          (%record-type-field-index rtd #f)
          (guard (e ((error-object? e) 'error))
            (%record-type-field-index car 2)))))

;; R7RS binds the type name to "a representation of the record type itself"
;; and says nothing more; on Patina it is the descriptor `%make-record-type`
;; returns, so the introspection primitives apply to it.
(cond-expand (patina) (else (test-skip 1)))
(test-equal "the type name of a define-record-type is its descriptor"
  '(#t <point> (x y))
  (let ()
    (define-record-type <point> (make-point x y) point? (x point-x) (y point-y))
    (list (%record-type? <point>)
          (%record-type-name <point>)
          (%record-type-fields <point>))))

;; How a record and its type print is implementation-defined; these are
;; Patina's spellings, pinned exactly. (The Rust rows checked only that the
;; text *contained* "record" and the type's name.)
(cond-expand (patina) (else (test-skip 1)))
(test-equal "a record and its type print with the type's name"
  '("#<record <point>>" "#<record-type <point>>" "#<record-type point>")
  (let ()
    (define-record-type <point> (make-point x y) point? (x point-x) (y point-y))
    (define (written x)
      (let ((port (open-output-string)))
        (write x port)
        (get-output-string port)))
    (list (written (make-point 1 2))
          (written <point>)
          (written (%make-record-type 'point '(x y))))))

;; ── define-record-type ─────────────────────────────────────────────────────
;;
;; The first type is R7RS §5.5's own example, and most rows below reuse it.

(define-record-type <pare>
  (kons x y)
  pare?
  (x kar set-kar!)
  (y kdr))

(test-equal "the report's example: construct, test, access, modify"
  '(#t #f 1 2 3)
  (list (pare? (kons 1 2))
        (pare? (cons 1 2))
        (kar (kons 1 2))
        (kdr (kons 1 2))
        (let ((k (kons 1 2)))
          (set-kar! k 3)
          (kar k))))

(define-record-type <point>
  (make-point x y)
  point?
  (x point-x)
  (y point-y))

;; §3.2: a record type is disjoint from every other type — the predicates of
;; the built-in types all answer #f to a record.
(test-equal "a record is none of the built-in types"
  '(#f #f #f #f #f #f #f #f)
  (let ((p (make-point 1 2)))
    (list (pair? p) (vector? p) (null? p) (boolean? p)
          (number? p) (string? p) (symbol? p) (procedure? p))))

;; Each `define-record-type` makes a new type, even one structurally
;; identical to an existing one.
(define-record-type <point1> (make-point1 x y) point1? (x point1-x) (y point1-y))
(define-record-type <point2> (make-point2 x y) point2? (x point2-x) (y point2-y))

(test-equal "record types are generative" '(#f #f #t #t)
  (list (point1? (make-point2 1 2))
        (point2? (make-point1 1 2))
        (point1? (make-point1 1 2))
        (point2? (make-point2 1 2))))

(define-record-type <point3d>
  (make-point3d x y z)
  point3d?
  (x point3d-x)
  (y point3d-y)
  (z point3d-z set-point3d-z!))

(test-equal "a record with three fields" '(1 2 3)
  (let ((p (make-point3d 1 2 3)))
    (list (point3d-x p) (point3d-y p) (point3d-z p))))

(define-record-type <wrapper>
  (wrap value)
  wrapper?
  (value unwrap set-unwrap!))

(test-equal "a record with a single field" 42
  (unwrap (wrap 42)))

(define-record-type <box>
  (make-box contents)
  box?
  (contents unbox set-box!))

(test-equal "a field holds any value" '((a b c) #t 7)
  (list (unbox (make-box '(a b c)))
        (procedure? (unbox (make-box (lambda (x) x))))
        ((unbox (make-box (lambda (x) (+ x 1)))) 6)))

(define-record-type <rect>
  (make-rect top-left bottom-right)
  rect?
  (top-left rect-top-left)
  (bottom-right rect-bottom-right))

(test-equal "a record can hold another record" 10
  (let ((r (make-rect (make-point 0 0) (make-point 10 10))))
    (point-x (rect-bottom-right r))))

;; ── The constructor's field list ───────────────────────────────────────────

;; The constructor names fields in its own order, not the declaration's.
(define-record-type <swapped>
  (make-swapped y x)
  swapped?
  (x swapped-x)
  (y swapped-y))

(test-equal "the constructor's field order is its own" '(10 20)
  (let ((p (make-swapped 20 10)))
    (list (swapped-x p) (swapped-y p))))

;; A field the constructor does not name starts with an unspecified value;
;; a modifier can set it.
(define-record-type <partial>
  (make-partial x y)
  partial?
  (x partial-x)
  (y partial-y)
  (z partial-z set-partial-z!))

(test-equal "the constructor may name a subset of the fields" '(1 2 3)
  (let ((p (make-partial 1 2)))
    (set-partial-z! p 3)
    (list (partial-x p) (partial-y p) (partial-z p))))

;; ── A wrong type, a wrong count (#736) ─────────────────────────────────────

;; R7RS §5.5 makes an accessor or a modifier applied to a record of another
;; type "an error", and Patina signals one, as chibi and Gauche do. A
;; constructor's arguments are its formals, so a wrong count is a wrong-arity
;; call.
(test-equal "an accessor refuses a record of another type" 'error
  (guard (e ((error-object? e) 'error))
    (point-x (kons 1 2))))

(test-equal "a modifier refuses a record of another type, and leaves it as it was"
  '(error 1)
  (let ((p (make-point 1 2)))
    (list (guard (e ((error-object? e) 'error)) (set-kar! p 3))
          (point-x p))))

(test-equal "a constructor refuses too few arguments and too many" '(error error)
  (list (guard (e ((error-object? e) 'error)) (make-point 1))
        (guard (e ((error-object? e) 'error)) (make-point 1 2 3))))

;; R7RS forbids only a repeated field name, so a field may share its type's
;; name.
(define-record-type same-name
  (make-same-name same-name)
  same-name?
  (same-name same-name-value))

(test-equal "a field named as its type" 7
  (same-name-value (make-same-name 7)))

;; Nor may a field's name meet a variable of the expansion. srfi-19's
;; `(make-time type nanosecond second)` is the shape: with the fields as the
;; constructor's formals, `type` once made the expansion's references to its own
;; `type` ambiguous (#771).
(define-record-type <time>
  (make-time type nanosecond second)
  time?
  (type time-type)
  (nanosecond time-nanosecond)
  (second time-second))

(test-equal "a field named as a variable of the expansion" '(utc 5 7)
  (let ((t (make-time 'utc 5 7)))
    (list (time-type t) (time-nanosecond t) (time-second t))))

;; Each variable Patina's expansion binds, as a field, in a constructor of
;; ten fields, whose formals the expansion makes in three steps.
(define-record-type <own>
  (make-own type indices v1 v2 v3 v4 field record value obj)
  own?
  (type own-type) (indices own-indices) (v1 own-v1) (v2 own-v2) (v3 own-v3)
  (v4 own-v4) (field own-field set-own-field!) (record own-record)
  (value own-value set-own-value!) (obj own-obj))

(test-equal "fields named as each variable of the expansion"
  '(#t 1 2 3 4 5 6 70 8 90 10)
  (let ((o (make-own 1 2 3 4 5 6 7 8 9 10)))
    (set-own-field! o 70)
    (set-own-value! o 90)
    (list (own? o) (own-type o) (own-indices o) (own-v1 o) (own-v2 o)
          (own-v3 o) (own-v4 o) (own-field o) (own-record o) (own-value o)
          (own-obj o))))

;; Nor is a field a macro's template adds the program's field of that name:
;; the two are different identifiers, so the record has both. Until #887
;; Patina looked a field up by its symbol, and the two were one: the row
;; answered `((red red 10) (blue blue 10) (other other 10))`. The shapes with
;; a library that binds the field's name are a Rust test
;; (`macro_definition_env.rs`'s
;; `a_records_fields_are_told_apart_by_identifier_not_by_name`).
(define-syntax define-tagged
  (syntax-rules ()
    ((_ type make pred tag-of set-tag-of! (field get set) ...)
     (define-record-type type
       (make tag field ...)
       pred
       (tag tag-of set-tag-of!)
       (field get set) ...))))

(define-tagged <item> make-item item? item-kind set-item-kind!
  (tag item-tag set-item-tag!)
  (size item-size set-item-size!))

(test-equal "a field a macro's template adds is not the program's of that name"
  '((kind red 10) (kind blue 10) (other blue 10))
  (let* ((i (make-item 'kind 'red 10))
         (all (lambda () (list (item-kind i) (item-tag i) (item-size i))))
         (made (all))
         (tagged (begin (set-item-tag! i 'blue) (all))))
    (set-item-kind! i 'other)
    (list made tagged (all))))

;; A constructor, predicate or accessor of the type's own name takes the
;; name from the type, which a later part of the definition needs; and a
;; constructor's field has to be an identifier.
(test-equal "a definition that cannot work is refused where it stands"
  '(refused refused refused refused refused)
  (map (lambda (definition)
         (guard (e (#t 'refused))
           (eval (list 'let '() definition ''defined)
                 (environment '(scheme base)))))
       '((define-record-type point (point x) point? (x px))
         (define-record-type point (make x) point (x px))
         (define-record-type point (make x y) point? (x point) (y py))
         (define-record-type point (make "x") point? (x px))
         (define-record-type point (make 0) point? (x px)))))

;; A field has one modifier at most. chibi takes the definition and leaves
;; the second name undefined (`DIVERGENCES.tsv`).
(test-equal "a field with two modifiers is refused"
  'refused
  (guard (e (#t 'refused))
    (eval '(let ()
             (define-record-type point (make x) point? (x px set-px! put-px!))
             'defined)
          (environment '(scheme base)))))

;; ── Identity and equality ──────────────────────────────────────────────────

(test-equal "a record is eq? and eqv? to itself and to no other" '(#t #f #t #f)
  (let ((p (make-point 1 2)))
    (list (eq? p p)
          (eq? (make-point 1 2) (make-point 1 2))
          (eqv? p p)
          (eqv? (make-point 1 2) (make-point 1 2)))))

;; R7RS §6.1 leaves `equal?` on records open — "in all other cases, equal?
;; may return either #t or #f" — and the field splits. Patina and chibi
;; compare the fields; Gauche compares identity (registered as latitude).
;; Asserted here because it is Patina's choice and a change to it should be
;; deliberate, not because the report requires it.
(test-equal "equal? compares two records of one type by their fields" '(#t #f)
  (list (equal? (make-point 1 2) (make-point 1 2))
        (equal? (make-point 1 2) (make-point 1 3))))

;; Records of different types are never `equal?`, whatever their fields —
;; which every implementation agrees on, whichever way it reads the rule
;; above.
(test-equal "equal? never equates records of different types" #f
  (equal? (make-point1 1 2) (make-point2 1 2)))

;; ── Mutation ───────────────────────────────────────────────────────────────

(test-equal "a modifier changes one instance only" '(99 1)
  (let ((b1 (make-box 1))
        (b2 (make-box 1)))
    (set-box! b1 99)
    (list (unbox b1) (unbox b2))))

(test-equal "a modifier is seen through every reference" 99
  (let* ((b (make-box 1))
         (alias b))
    (set-box! alias 99)
    (unbox b)))

(test-end)
