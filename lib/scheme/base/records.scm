;; records.scm -- Record types for (scheme base)
;;
;; Record types (R7RS Section 5.5)
;;
;; define-record-type creates a new record type with:
;; - A type descriptor (bound to <name>)
;; - A constructor procedure
;; - A predicate procedure
;; - Accessor and optional mutator procedures for each field
;;
;; The constructor takes a formal for each field it names, so the machine
;; checks how many arguments it is given, and it makes the record in one
;; call. The accessors, mutators and predicate check a record's type in
;; Rust, comparing its descriptor with theirs by identity, with no
;; allocation (#736). An accessor or mutator captures one key, its type and
;; its field's index paired, so that a call runs as many of the VM's
;; instructions as an unchecked one did.
;;
;; No lambda of the expansion has a formal of the program's, so a field may
;; be named as its type, or as a variable of the expansion. The templates
;; bind by applying a lambda, which is what `let` expands to, since each
;; `let` costs a step of expansion: as `let`s, they were a third of what
;; defining a record type of two fields cost. Of the helpers below only
;; `%define-field-accessors` is exported: the template resolves the others
;; where they are defined, as `guard`'s does `%guard-aux`.
;;
;; A field's index is the place of its identifier among the record type's
;; fields, found as the definition is expanded (`%identifier-position`), and
;; not the place of its name. Two fields can be different identifiers of one
;; name, since a macro's template can add a field of its own to those the
;; program names, and quoted, the two are one symbol (#887). When the
;; definition runs, `%record-type-field-index` answers that place, or raises
;; an error if the type's name no longer means the type, as it does not
;; after a constructor, a predicate or an accessor of the same name.

;; The indices of the fields at `places` in the record type `rtd`, as a
;; vector: a constructor's, computed once when it is defined (#736).
(define (%record-field-indices rtd places)
  (list->vector
   (map (lambda (place) (%record-type-field-index rtd place)) places)))

;; A constructor of the record type `type` with a formal for each field it
;; is given, which `indices` places. The formals are this macro's own rather
;; than the fields: with the fields as formals, a field named as a variable
;; of the expansion, as srfi-19's `type` is, made that variable's references
;; ambiguous (#771). A step makes up to four, so a constructor of four
;; fields or fewer takes one step, and each step's formals are new names.
(define-syntax %record-constructor
  (syntax-rules ()
    ((_ type indices () (formal ...))
     (lambda (formal ...)
       (%make-record-from type indices formal ...)))
    ((_ type indices (f1) (formal ...))
     (lambda (formal ... v1)
       (%make-record-from type indices formal ... v1)))
    ((_ type indices (f1 f2) (formal ...))
     (lambda (formal ... v1 v2)
       (%make-record-from type indices formal ... v1 v2)))
    ((_ type indices (f1 f2 f3) (formal ...))
     (lambda (formal ... v1 v2 v3)
       (%make-record-from type indices formal ... v1 v2 v3)))
    ((_ type indices (f1 f2 f3 f4) (formal ...))
     (lambda (formal ... v1 v2 v3 v4)
       (%make-record-from type indices formal ... v1 v2 v3 v4)))
    ((_ type indices (f1 f2 f3 f4 . fields) (formal ...))
     (%record-constructor type indices fields (formal ... v1 v2 v3 v4)))))

;; Helper macro to define accessor and optional mutator for a field of the
;; record type `rtd`, whose fields are `fields`
(define-syntax %define-field-accessors
  (syntax-rules ()
    ;; Field with accessor only
    ((%define-field-accessors rtd fields field-name accessor)
     (define accessor
       ((lambda (field)
          (lambda (record)
            (%record-field record field)))
        (cons rtd
              (%record-type-field-index
               rtd (%identifier-position field-name fields))))))
    ;; Field with accessor and mutator
    ((%define-field-accessors rtd fields field-name accessor mutator)
     (begin
       (define accessor
         ((lambda (field)
            (lambda (record)
              (%record-field record field)))
          (cons rtd
                (%record-type-field-index
                 rtd (%identifier-position field-name fields)))))
       (define mutator
         ((lambda (field)
            (lambda (record value)
              (%record-field-set! record field value)))
          (cons rtd
                (%record-type-field-index
                 rtd (%identifier-position field-name fields)))))))))

;; Helper macro to hand each field the list of all of them. A field stays a
;; macro use of its own, since at top level a definition declares its name
;; as it is expanded, before anything has run: one step for all of them
;; would leave the second field's `begin` and `define` to be read where an
;; accessor of the first, named `begin`, has replaced the keyword.
(define-syntax %define-record-fields
  (syntax-rules ()
    ((_ rtd fields (field-name accessor . maybe-mutator) ...)
     (begin
       (%define-field-accessors rtd fields field-name accessor . maybe-mutator)
       ...))))

;; Main define-record-type macro
;; Syntax: (define-record-type <name>
;;           (<constructor> <field-name> ...)
;;           <pred>
;;           (<field-name> <accessor>) ...
;;           (<field-name> <accessor> <mutator>) ...)
(define-syntax define-record-type
  (syntax-rules ()
    ((define-record-type name
       (constructor constructor-field ...)
       pred
       (field-name accessor . maybe-mutator) ...)
     (begin
       ;; Create the record type descriptor
       (define name (%make-record-type 'name '(field-name ...)))

       ;; Create the predicate
       (define pred
         ((lambda (type)
            (lambda (obj)
              (%record-of? obj type)))
          name))

       ;; Create the constructor: the fields it names, in its order, at
       ;; their indices; the others unspecified
       (define constructor
         ((lambda (type indices)
            (%record-constructor type indices (constructor-field ...) ()))
          name
          (%record-field-indices
           name (%identifier-position (constructor-field ...) (field-name ...)))))

       ;; Create accessors and mutators for each field
       (%define-record-fields
        name (field-name ...) (field-name accessor . maybe-mutator) ...)))))
