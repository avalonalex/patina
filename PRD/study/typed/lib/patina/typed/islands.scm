;;; (typed form ...) checks the forms, and then they are what they are.  (typed (export name ...)
;;; form ...) defines these names and no others, and guards them.
;;;
;;; Such a form is an island.  It knows standard Scheme and what stands in it.  What it needs from
;;; other typed forms, in this program or in a library, it has to name: (typed (use name ...)
;;; form ...).  They are found by their values.  So nothing goes wrong if two libraries have
;;; different procedures of one name, or if an import has changed a name.
(define-syntax typed
  (syntax-rules (use export)
    ((_ (use x ...) (export name ...) form ...)
     (begin
       (define-values ()
         (if (accepted? '(form ...) (meanings-in (form ...)) (list (value-named x x) ...)
                        (list (value-named name name) ...) #f)
             (values)
             (error "typed: this program is refused, and was not run")))
       (define-values (name ...)
         (let ()
           form ...
           (guard-exports '(form ...) (list name ...) (values-named form ...))))))
    ((_ (use x ...) form ...)
     (begin
       (define-values ()                ; a definition, since other definitions may follow
         (if (accepted? '(form ...) (meanings-in (form ...)) (list (value-named x x) ...)
                        (values-named form ...) #t)
             (values)
             (error "typed: this program is refused, and was not run")))
       (run-forms '(form ...) (values-named form ...) form ...)))
    ((_ (export name ...) (use x ...) form ...)
     (typed (use x ...) (export name ...) form ...))
    ((_ form ...) (typed (use) form ...))))
;; The value is that of the last form, if it is an expression.
;; (The first two parts of run-forms and run-all are the text of the form, and what it defines:
;; that is asked twice, since on some systems a definition makes a new variable.)
(define-syntax run-forms
  (syntax-rules (begin define define-values define-record-type define-syntax : define-type believe
                 define-lemma)
    ((_ text names) (remember! text names))
    ((_ text names form ... (begin . x)) (run-all text names form ... (begin . x)))
    ((_ text names form ... (define . x)) (run-all text names form ... (define . x)))
    ((_ text names form ... (define-values . x))
     (run-all text names form ... (define-values . x)))
    ((_ text names form ... (define-record-type . x))
     (run-all text names form ... (define-record-type . x)))
    ((_ text names form ... (define-syntax . x))
     (run-all text names form ... (define-syntax . x)))
    ((_ text names form ... (: . x)) (run-all text names form ... (: . x)))
    ((_ text names form ... (define-type . x)) (run-all text names form ... (define-type . x)))
    ((_ text names form ... (believe . x)) (run-all text names form ... (believe . x)))
    ((_ text names form ... (define-lemma . x)) (run-all text names form ... (define-lemma . x)))
    ((_ text names form ... last) (begin form ... (remember! text names) last))))
(define-syntax run-all
  (syntax-rules () ((_ text names form ...) (begin form ... (remember! text names)))))
(define-syntax values-named    ; ((name belief? . thunk) ...) for what is defined or believed
  (syntax-rules () ((_ form ...) (append (values-in form) ...))))
(define-syntax values-in
  (syntax-rules (begin define define-values define-record-type define-type define-lemma believe)
    ((_ (begin form ...)) (values-named form ...))
    ((_ (define (name . formals) . body)) (list (value-named name name)))
    ((_ (define name e)) (list (value-named name name)))
    ((_ (define-values (name ...) e)) (list (value-named name name) ...))
    ((_ (define-type (name . parameters) . type)) (list (value-named name name)))
    ((_ (define-type name . type)) (list (value-named name name)))
    ((_ (define-lemma name . type)) (list (value-named name name)))
    ((_ (believe name . type)) (list (cons 'name (cons #t (lambda () name)))))
    ((_ (define-record-type type (maker . x) test field ...))
     (values-in (define-record-type type maker test field ...)))
    ((_ (define-record-type type maker test (field name ...) ...))
     (append (list (value-named type type) (value-named maker maker) (value-named test test))
             (list (value-named name name) ...) ...))
    ((_ form) '())))
;; (value-named x x): the thunk tells what x is, now or later.  If it still is a word of the
;; language, (lambda () x) would be an error.  (Patina has one more such word, expand.)
(define-syntax define-value-named
  (syntax-rules ()
    ((_ value-named word ...)
     (define-syntax value-named
       (syntax-rules (word ...)
         ((_ word x) (cons 'x (cons #f #f))) ...
         ((_ name x) (cons 'x (cons #f (lambda () x)))))))))
(define-value-named value-named
  => else and begin case cond cond-expand define define-record-type define-syntax define-values do
  expand
  guard if include include-ci lambda let let* let*-values let-syntax let-values letrec letrec*
  letrec-syntax or parameterize quasiquote quote set! syntax-error unless unquote unquote-splicing
  when syntax-rules case-lambda delay delay-force define-type believe define-lemma ann trust typed)

;;; What typed forms have defined, what they use under another name, and what they believe about
;;; other things: ((value name entry scope belief? thunk) ...).  An entry is one of a scope.  The
;;; value of a variable that is assigned is what the thunk says.  It is #f for what a macro has
;;; defined: that is known by its name alone.
(define known '())
(define (changes-later? k) (eq? 'assigned (car (third k))))
(define (values-now thunk)              ; none, if it has none yet
  (if (and thunk (works? thunk)) (list (thunk)) '()))
(define (value-known k)
  (if (not (changes-later? k)) (first k)
      (let ((v (values-now (list-ref k 5)))) (if (null? v) known (car v)))))

;; ((scope text unseen (name belief? . thunk) ...) ...) of the forms that are being run, the last
;; first: what they know, and what they define for others
(define running '())
(define strangers '())                  ; standard names that are something else in this form
(define relied-on '())                  ; standard names that a checked form uses as such
;; If this is true, the form is run now, and `remember!` comes later.
(define (accepted? forms names used defined open?)   ; open?: others see all that it defines
  (parameterize ((current-output-port (current-error-port)) (hint-for hint-in-a-form)
                 (hidden? (lambda (name) (memq name strangers))))
    (let* ((start (catch (lambda ()
                           (fold use-it (with-names (names-here names) empty-scope) used))
                         (lambda (c) (print-complaint (cons #f c) "") #f)))
           (o (and start (check-in start (scope-names start) forms)))
           (unseen (if (and o open?) (unseen-names o start defined) '()))
           (fine? (and o (report o)
                       (every? (lambda (n) (may-define? n (outcome-scope o)))
                               (append unseen defined)))))
      (define (used-as u)               ; then this variable has to keep its type, too
        (let ((k (used-one u)))
          (if (eq? (car u) (second k)) '()
              (list (list (first k) (car u) (third k) (fourth k) (list-ref k 4) (cddr u))))))
      (define (as-ever? x)              ; is it a standard name, and not defined here?
        (let ((b (assq x (scope-names start))))
          (and b (not (memq x strangers)) (not (assq x used))
               (eq? b (assq x (scope-names (outcome-scope o)))))))
      (if fine?
          ;; the names are known before the last expression is run, and it may not come to its end
          (begin
            (set! running
                  (cons (cons (outcome-before o) (cons forms (cons unseen defined))) running))
            (set! known (append (append-map used-as used) known))
            (relied-on-tests! o)
            (set! relied-on (append (filter as-ever? (map car names)) relied-on))))
      fine?)))
;; A macro has defined these, or they are macros now.  Which variables they are I do not see.
(define (unseen-names o start defined)
  (let ((old (scope-names start)))
    (let next ((bs (scope-names (outcome-scope o))))
      (cond ((or (null? bs) (eq? bs old)) '())
            ((or (memq (car bs) old) (assq (caar bs) defined)) (next (cdr bs)))
            (else (cons (cons (caar bs) (cons #f #f)) (next (cdr bs))))))))
;; names: what stands in the text, ((name standard . thunk) or (name standard) or (name) ...).  Only
;; those are known: a macro can take a name out of a constant, and nobody has looked at that one.
(define (names-here names)
  (let ((basics (basic-names)) (written (map car names)))
    (define (standard n)                ; what the checker knows of it, if it is a standard name
      (and (pair? (cdr n)) (or (null? (cddr n)) (works? (cddr n))) (assq (second n) basics)))
    (set! strangers '())
    (let next ((names names) (renamed '()))
      (if (null? names)
          (append renamed
                  (filter (lambda (b)
                            (or (eq? 'type (second b))
                                (and (memq (car b) written) (not (memq (car b) strangers)))))
                          basics))
          (let* ((x (car (car names))) (b (standard (car names))) (same (assq x basics)))
            (cond ((and b (eq? x (car b))) (next (cdr names) renamed))
                  (b (next (cdr names) (cons (cons x (cdr b)) renamed)))
                  (else
                   (if (and same (memq (second same) '(special basic)) (not (eq? x 'typed)))
                       (set! strangers (cons x strangers)))
                   (next (cdr names) renamed))))))))
(define (works? thunk)
  (call-with-current-continuation
    (lambda (k) (with-exception-handler (lambda (e) (k #f)) (lambda () (thunk) #t)))))
(define (hint-in-a-form x type?)
  (let ((home (and (memq x strangers) (home-of x))))
    (define (known-as? kind)
      (any? (lambda (k) (let ((b (lookup x (fourth k)))) (and b (eq? kind (car b))))) known))
    (cond ((or (any? (lambda (k) (eq? x (second k))) known) (and type? (known-as? 'type)))
           (list "- to use what another typed form defines, begin with" (list 'use x)))
          ((known-as? 'syntax)
           '("- a macro is known only in the typed form that defines it"))
          ((equal? home '(scheme base))
           '("- something here hides the one of standard Scheme"))
          ((assoc home standard-names)
           (list "-" home "is not imported here, or something else hides it"))
          (type? '())
          (else '("- say with believe what type it has")))))
;; A typed form can define a variable of the program that an earlier one has defined, or a standard
;; name that an earlier one uses.  Checked code sees the new value from then on, so that needs to
;; have the old type.  If two variables have one name and one value now, or none, they are the same
;; one.  If I do not see one of them, they may be the same one.
(define (may-define? n sc)              ; n: (name belief? . thunk); a record may have #f as maker
  (let* ((x (strip (car n))) (thunk (cddr n)) (now (values-now thunk)) (new (lookup (car n) sc)))
    (define (type-in b)
      (case (car b)
        ((procedure) (let ((t (second b)))
                       (cond ((tagged? t 'rule) (third t)) ((text-type? t) #f) (else t))))
        ((variable) (type-of-object (cdr b) sc)) ((result) (result-type (cdr b)))
        (else #f)))
    (define (same-variable? k)
      (and (eq? x (second k))
           (or (not thunk) (not (list-ref k 5))
               (let ((old (values-now (list-ref k 5))))
                 (if (and (pair? old) (pair? now)) (eqv? (car old) (car now))
                     (and (null? old) (null? now)))))))
    (define (type? b) (and (eq? (car b) 'type) (not (tagged? (third b) 'rec))))    ; code has none
    (define (instead-of! old)
      (if (not (or (type? old) (equal? new old)))
          (keep-old-entry (list 'define x) old (type-in new))))
    (or (not x) (second n)
        (catch (lambda ()
                 (if (not new) (wrong (list 'export x) "this is not defined here"))
                 (if (memq x relied-on) (wrong (list 'define x) was-something-else))
                 (for-each (lambda (k) (if (same-variable? k) (instead-of! (third k)))) known)
                 #t)
               (lambda (c) (print-complaint (cons #f c) "") #f)))))
(define (use-it u sc)                   ; u: (name #f . thunk)
  (let ((k (used-one u)))
    (both-scopes (cons (cons (car u) (third k)) (scope-names sc)) sc (fourth k))))
(define (used-one u)                    ; the one of known that has its value
  (define (simple? v)                   ; can other things have this value too?
    (or (null? v) (boolean? v) (number? v) (char? v) (symbol? v) (eof-object? v)
        (eq? v (if #f #f))))
  (define (belief-in? k) (list-ref k 4))
  (define (type-in k) (let ((t (second (third k)))) (if (tagged? t 'rule) (third t) t)))
  (let* ((x (car u)) (v (if (cddr u) ((cddr u)) (list 'nothing)))
         (called-x? (lambda (k) (eq? x (second k))))
         (ks (filter (lambda (k)
                       (and (eqv? v (value-known k)) (or (not (simple? v)) (called-x? k))))
                     known))
         (changing? (any? changes-later? ks))    ; then only the name tells which one it is
         (ks (if changing? (filter called-x? ks) ks))
         ;; what has been checked is better than what somebody believes
         (k (or (find? (lambda (k) (not (belief-in? k))) ks) (and (pair? ks) (car ks)))))
    (cond ((or (any? changes-later? ks) (and changing? (not k)))
           (wrong (list 'use x)
                  '("this variable gets other values, which can be seen only where it is defined"
                    "- define a procedure there that gives its value")))
          ((not k)
           (wrong (list 'use x) (list "I see no typed form that has defined" (vector x)
                                      "- say with believe what type it has")))
          ((and (belief-in? k)
                (any? (lambda (other) (not (equal? (type-in other) (type-in k)))) ks))
           (wrong (list 'use x) '("one typed form believes this about it and another one that"
                                  "- say with believe what type it has")))
          (else k))))
