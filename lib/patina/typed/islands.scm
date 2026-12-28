;;; (typed form ...), and (typed (use name ...) form ...): the forms are checked, and then they are
;;; what they are.  (typed (export name ...) form ...) defines these names and no others, and what
;;; the outside gets is guarded, see guards.scm.
;;;
;;; The macro uses its text twice.  Once it is quoted, for the checker, and once it stands there as
;;; it is.  With the text the checker gets what a name in it means at this place, `meanings-in`, and
;;; for each name that is used or defined a procedure that says what its value is now.
(define-syntax typed
  (syntax-rules (use export)
    ((_ (use x ...) (export name ...) form ...) (typed-behind (x ...) (name ...) form ...))
    ((_ (export name ...) (use x ...) form ...) (typed-behind (x ...) (name ...) form ...))
    ((_ (export name ...) form ...) (typed-behind () (name ...) form ...))
    ((_ (use x ...) form ...) (typed-forms (x ...) form ...))
    ((_ form ...) (typed-forms () form ...))))
;; The forms stand in a body, so nobody outside sees what is not exported.
(define-syntax typed-behind
  (syntax-rules ()
    ((_ used (name ...) form ...)
     (begin
       (define-values (this-run) (checked used (name ...) form ...))
       (define-values (those)
         (let ()
           (with-behind used form) ...
           (guarded this-run (list name ...) (values-named form ...))))
       (define-in-turn those name ...)
       (define-values () (known-now this-run (list (value-named name name) ...)))))))
;; If something is defined, then the check is a definition too, because others may follow; in Gauche
;; none can come after an expression.  If nothing is, then this can stand wherever an expression can.
(define-syntax typed-forms
  (syntax-rules ()
    ((_ used) (define-values () (begin (checked used #f) (values))))
    ((_ used form ... last)
     (if-defined (form ... last)
       (begin (define-values (this-run) (checked used #f form ... last))
              (run-them used (this-run (values-named form ... last)) (form ...) last))
       (begin (checked used #f form ... last) form ... last)))))
;; What the form defines is known to others before its last expression runs, since that one may
;; never come to its end.  This step is a definition after a definition, and an expression after an
;; expression.
(define-syntax run-them                 ; (run-them used all (form ...) last)
  (syntax-rules (begin)
    ((_ used all (form ...) (begin x ... last)) (run-them used all (form ... x ...) last))
    ((_ used all (form ...) last)
     (if-defined (last)
       (begin (with-behind used form) ... (with-behind used last) (define-values () (known-now . all)))
       (run-with-value used all (form ...) last)))))
(define-syntax run-with-value
  (syntax-rules ()
    ((_ used all (form ... before) last)
     (if-defined (before)
       (begin (with-behind used form) ... (with-behind used before)
              (define-values () (known-now . all)) last)
       (begin (with-behind used form) ... before (known-now . all) last)))))
(define-syntax checked                  ; what `remember!` needs, or an error
  (syntax-rules ()
    ((_ (x ...) exports form ...)
     (or (accepted '(form ...) (meanings-in (form ...)) (list (value-named x x) ...)
                   (values-named form ...) (exports-named exports) standard-names)
         (error "typed: this program is refused, and was not run")))))
(define-syntax exports-named
  (syntax-rules () ((_ #f) #f) ((_ (name ...)) (list (value-named name name) ...))))
(define-syntax known-now                ; it asks again what the values are, since on some systems
  (syntax-rules ()                      ; a definition makes a new variable
    ((_ this-run names) (begin (remember! this-run names) (values)))))
;; If (use x) finds a guard, then the definitions of this form have the procedure behind it: typed
;; code has been checked, and need not be looked at again.  All other forms are what they are.
(define-syntax with-behind
  (syntax-rules (begin define define-values)
    ((_ () form) form)
    ((_ used (begin form ...)) (begin (with-behind used form) ...))
    ((_ used (define (name . formals) . body))
     (define name (from-behind used (lambda formals . body))))
    ((_ used (define name e)) (define name (from-behind used e)))
    ((_ used (define-values formals e)) (define-values formals (from-behind used e)))
    ((_ used form) form)))
(define-syntax from-behind
  (syntax-rules ()
    ((_ (x ...) e) (if (guarded? x ...) (let ((x (behind x)) ...) e) e))))
(define-syntax if-defined               ; (if-defined (form ...) this that): does one define a name?
  (syntax-rules (begin define define-values define-record-type define-syntax : define-type believe)
    ((_ () this that) that)
    ((_ ((begin)) this that) this)
    ((_ ((begin form ...) . more) this that) (if-defined (form ... . more) this that))
    ((_ ((define . x) . more) this that) this)
    ((_ ((define-values . x) . more) this that) this)
    ((_ ((define-record-type . x) . more) this that) this)
    ((_ ((define-syntax . x) . more) this that) this)
    ((_ ((: . x) . more) this that) this)
    ((_ ((define-type . x) . more) this that) this)
    ((_ ((believe . x) . more) this that) this)
    ((_ (form . more) this that) (if-defined more this that))))

;;; ((name . thunk) ...) for what these forms define or believe.
(define-syntax values-named
  (syntax-rules () ((_ form ...) (append (values-in form) ...))))
(define-syntax values-in
  (syntax-rules (begin define define-values define-record-type define-type believe)
    ((_ (begin form ...)) (values-named form ...))
    ((_ (define (name . formals) . body)) (list (value-named name name)))
    ((_ (define name e)) (list (value-named name name)))
    ((_ (define-values formals e)) (values-of formals))
    ((_ (define-type (name . parameters) . type)) (list (value-named name name)))
    ((_ (define-type name . type)) (list (value-named name name)))
    ((_ (believe name type)) (list (value-named name name)))
    ((_ (define-record-type type (maker . x) test (field name ...) ...))
     (append (list (value-named type type) (value-named maker maker) (value-named test test))
             (list (value-named name name) ...) ...))
    ((_ form) '())))
(define-syntax values-of
  (syntax-rules ()
    ((_ ()) '())
    ((_ (name . more)) (cons (value-named name name) (values-of more)))
    ((_ name) (list (value-named name name)))))
;; (value-named x x): the thunk tells what x is, now or later.  If it still is a word of the
;; language, (lambda () x) would be an error.  (Patina has one more such word, expand.)
(define-syntax define-value-named
  (syntax-rules ()
    ((_ value-named word ...)
     (define-syntax value-named
       (syntax-rules (word ...)
         ((_ word x) (cons 'x #f)) ...
         ((_ (a . b) x) (cons 'x #f))   ; that is no name, and nothing runs now
         ((_ name x) (cons 'x (lambda () x))))))))
(define-value-named value-named
  => else and begin case cond cond-expand define define-record-type define-syntax define-values do
  expand guard if include include-ci lambda let let* let*-values let-syntax let-values letrec
  letrec* letrec-syntax or parameterize quasiquote quote set! syntax-error unless unquote
  unquote-splicing when syntax-rules case-lambda delay delay-force define-type believe ann trust
  : typed use export)
