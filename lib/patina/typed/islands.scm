;;; (typed form ...), and (typed (use name ...) form ...): the forms are checked, and then they are
;;; what they are.  (typed (export name ...) form ...) defines these names and no others, and what
;;; the outside gets is guarded, see guards.scm.
;;;
;;; The macro uses its text twice.  Once it is quoted, for the checker, and once it stands there as
;;; it is.  With the text the checker gets which names in it are the same, `marks-in`, what a name
;;; means at this place, `meanings-in`, and for each name that is used or defined a procedure that says
;;; what its value is now.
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
       (first (define-values (typed:seen) (seen used (name ...) form ...)))
       (define-values (typed:run) (checked typed:seen (own typed:run) used (name ...) form ...))
       (define-values (typed:values)
         (let ()
           (with-behind used form) ...
           (guarded typed:run (list name ...) (values-named value-named form ...))))
       (define-in-turn typed:values name ...)
       (define-values () (known-now typed:run (list (value-named name name) ...)))))))
;; If something is defined, then the check is a definition too, because others may follow; in Gauche
;; none can come after an expression.  If nothing is, then this can stand wherever an expression can.
(define-syntax typed-forms
  (syntax-rules ()
    ((_ used) (define-values () (begin (checked (seen used ()) #f used #f) (values))))
    ((_ used form ... last)
     (if-defined (form ... last)
       (begin (first (define-values (typed:seen) (seen used () form ... last)))
              (define-values (typed:run) (checked typed:seen (own typed:run) used #f form ... last))
              (run-them used (typed:run (values-named value-named form ... last)) (form ...) last))
       (begin (checked (seen used () form ... last) #f used #f form ... last) form ... last)))))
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
(define-syntax seen                     ; the names of the text, as they are before it defines any
  (syntax-rules ()
    ((_ used names form ...) (cons (marks-in (used names form ...)) (meanings-in (form ...))))))
(define-syntax checked                  ; what `remember!` needs, or an error
  (syntax-rules ()
    ((_ seen own (x ...) #f form ...)
     (look-first '(form ...) seen (list (value-named x x) ...) (names-inside x ...) own
                 (values-named value-named form ...) #f))
    ;; here the names of the body mean something else, and perhaps a macro
    ((_ seen own (x ...) (name ...) form ...)
     (look-first '(form ...) seen (list (value-named x x) ...) (names-inside x ...) own
                 (values-named only-named form ...) (list (value-named name name) ...)))))
(define (look-first text seen used inside own defined exports)
  (or (accepted text (car seen) (cdr seen) used inside own defined exports standard-names)
      (error "typed: this program is refused, and was not run")))
(define-syntax known-now                ; it asks again what the values are, since on some systems
  (syntax-rules ()                      ; a definition makes a new variable
    ((_ this-run names) (begin (remember! this-run names) (values)))))
;; If (use x) finds a guard, then the definitions of this form have the procedure behind it: typed
;; code has been checked, and need not be looked at again.  All other forms are what they are.
(define-syntax with-behind
  (syntax-rules (begin define define-values)
    ((_ () form) (in-its-turn form))
    ((_ used (begin form ...)) (begin (with-behind used form) ...))
    ((_ used (define (name . formals) . body))
     (define name (from-behind used (lambda formals . body))))
    ((_ used (define name e)) (define name (from-behind used e)))
    ((_ used (define-values formals e)) (define-values formals (from-behind used e)))
    ((_ used form) form)))
;; In Gauche a variable of a body can have a constant, or what another variable has, before its definition runs.
;; Then somebody could use it, and it looks like another one that has the same value.
(cond-expand
  (gauche
   (define (later thunk) (thunk))
   (define-syntax in-its-turn
     (syntax-rules (begin define define-values lambda)
       ((_ (begin form ...)) (begin (in-its-turn form) ...))
       ((_ (define (name . formals) . body)) (define (name . formals) . body))
       ((_ (define name (lambda . x))) (define name (lambda . x)))
       ((_ (define name e)) (define name (later (lambda () e))))
       ((_ (define-values formals e)) (define-values formals (later (lambda () e))))
       ((_ form) form))))
  (else (define-syntax in-its-turn (syntax-rules () ((_ form) form)))))
(define-syntax from-behind
  (syntax-rules ()
    ((_ (x ...) e) (if (guarded? x ...) (let ((x (behind x)) ...) e) e))))
(define-syntax if-defined               ; (if-defined (form ...) this that): does one define a name?
  (syntax-rules (begin define define-values define-record-type define-syntax : define-type define-lemma believe)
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
    ((_ ((define-lemma . x) . more) this that) this)
    ((_ (form . more) this that) (if-defined more this that))))

;;; ((name . thunk) ...) for what these forms define or believe.  how: value-named, or only-named if
;;; there is no thunk for what they define.
(define-syntax values-named
  (syntax-rules () ((_ how form ...) (append (values-in how form) ...))))
(define-syntax only-named (syntax-rules () ((_ name x) (cons 'x #f))))
(define-syntax values-in
  (syntax-rules (begin define define-values define-record-type define-type define-lemma believe)
    ((_ how (begin form ...)) (values-named how form ...))
    ((_ how (define (name . formals) . body)) (list (how name name)))
    ((_ how (define name e)) (list (how name name)))
    ((_ how (define-values formals e)) (values-of how formals))
    ((_ how (define-type (name . parameters) . type)) (list (how name name)))
    ((_ how (define-type name . type)) (list (how name name)))
    ((_ how (define-lemma name . type)) (list (how name name)))
    ((_ how (believe name type . by)) (list (value-named name name)))
    ((_ how (define-record-type type (maker . x) test (field name ...) ...))
     (append (list (how type type) (how maker maker) (how test test))
             (list (how name name) ...) ...))
    ((_ how form) '())))
(define-syntax values-of
  (syntax-rules ()
    ((_ how ()) '())
    ((_ how (name . more)) (cons (how name name) (values-of how more)))
    ((_ how name) (list (how name name)))))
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
  unquote-splicing when syntax-rules case-lambda delay delay-force define-type define-lemma believe ann trust
  : typed use export)
