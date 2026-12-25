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
         (if (accepted? '(form ...) (meanings-in (form ...)) (list (cons 'x x) ...)
                        (list (value-named name) ...))
             (values)
             (error "typed: this program is refused, and was not run")))
       (define-values (name ...)
         (let ()
           form ...
           (guard-exports '(name ...) (list name ...) (values-named () form ...))))))
    ((_ (use x ...) form ...)
     (begin
       (define-values ()                ; a definition, since other definitions may follow
         (if (accepted? '(form ...) (meanings-in (form ...)) (list (cons 'x x) ...)
                        (values-named () form ...))
             (values)
             (error "typed: this program is refused, and was not run")))
       (run-forms (values-named () form ...) form ...)))
    ((_ (export name ...) (use x ...) form ...)
     (typed (use x ...) (export name ...) form ...))
    ((_ form ...) (typed (use) form ...))))
;; The value is that of the last form, if it is an expression.
(define-syntax run-forms
  (syntax-rules (begin define define-values define-record-type define-syntax : define-type believe
                 define-lemma)
    ((_ values) (remember! values))
    ((_ values form ... (begin . x)) (run-all values form ... (begin . x)))
    ((_ values form ... (define . x)) (run-all values form ... (define . x)))
    ((_ values form ... (define-values . x)) (run-all values form ... (define-values . x)))
    ((_ values form ... (define-record-type . x))
     (run-all values form ... (define-record-type . x)))
    ((_ values form ... (define-syntax . x)) (run-all values form ... (define-syntax . x)))
    ((_ values form ... (: . x)) (run-all values form ... (: . x)))
    ((_ values form ... (define-type . x)) (run-all values form ... (define-type . x)))
    ((_ values form ... (believe . x)) (run-all values form ... (believe . x)))
    ((_ values form ... (define-lemma . x)) (run-all values form ... (define-lemma . x)))
    ((_ values form ... last) (begin form ... (remember! values) last))))
(define-syntax run-all (syntax-rules () ((_ values form ...) (begin form ... (remember! values)))))
(define-syntax value-named              ; the thunk tells what it is, now or later
  (syntax-rules () ((_ name) (cons 'name (cons #f (lambda () name))))))
(define-syntax belief-named (syntax-rules () ((_ name) (cons 'name (cons #t (lambda () name))))))
(define-syntax values-named    ; ((name belief? . thunk) ...) for what is defined or believed
  (syntax-rules (begin define define-values define-record-type define-type define-lemma believe)
    ((_ found) (list . found))
    ((_ found (begin form ...) more ...) (values-named found form ... more ...))
    ((_ found (define (name . formals) . body) more ...)
     (values-named ((value-named name) . found) more ...))
    ((_ found (define name e) more ...) (values-named ((value-named name) . found) more ...))
    ((_ found (define-values (name ...) e) more ...)
     (values-named ((value-named name) ... . found) more ...))
    ((_ found (define-type (name . parameters) . type) more ...)
     (values-named ((value-named name) . found) more ...))
    ((_ found (define-type name . type) more ...)
     (values-named ((value-named name) . found) more ...))
    ((_ found (define-lemma name . type) more ...)
     (values-named ((value-named name) . found) more ...))
    ((_ found (believe name . type) more ...)
     (values-named ((belief-named name) . found) more ...))
    ((_ found (define-record-type type (maker . x) test field ...) more ...)
     (values-named ((value-named maker) . found) (define-record-type type #f test field ...)
                   more ...))
    ((_ found (define-record-type type maker test field ...) more ...)
     (fields-named ((value-named type) (value-named maker) (value-named test) . found)
                   (field ...)
                   more ...))
    ((_ found form more ...) (values-named found more ...))))
(define-syntax fields-named
  (syntax-rules ()
    ((_ found () form ...) (values-named found form ...))
    ((_ found ((field name ...) more ...) form ...)
     (fields-named ((value-named name) ... . found) (more ...) form ...))
    ((_ found (field more ...) form ...) (fields-named found (more ...) form ...))))

;;; What typed forms have defined, and what they believe about other things: ((value name entry
;;; scope belief? thunk) ...).  An entry is one of a scope.  The value of a variable that is
;;; assigned is what the thunk says.
(define known '())
(define (changes-later? k) (eq? 'assigned (car (third k))))
(define (values-now thunk) (if (works? thunk) (list (thunk)) '()))    ; none, if it has none yet
(define (value-known k)
  (if (not (changes-later? k)) (first k)
      (let ((v (values-now (list-ref k 5)))) (if (null? v) known (car v)))))

;; ((scope (name belief? . thunk) ...) ...) of the forms that are being run, the last first: what
;; they know, and what they define for others
(define running '())
(define strangers '())                  ; standard names that are something else in this form
(define relied-on '())                  ; standard names that a checked form uses as such
;; If this is true, the form is run now, and `remember!` comes later.
(define (accepted? forms names used defined)
  (parameterize ((current-output-port (current-error-port)) (hint-for hint-in-a-form)
                 (hidden? (lambda (name) (memq name strangers))))
    (let* ((start (catch (lambda ()
                           (fold use-it (with-names (names-here names) empty-scope) used))
                         (lambda (c) (print-complaint (cons #f c) "") #f)))
           (o (and start (check-in start (scope-names start) forms)))
           (fine? (and o (report o)
                       (every? (lambda (n) (may-define? n (outcome-scope o))) defined))))
      (define (as-ever? x)              ; is it a standard name, and not defined here?
        (let ((b (assq x (scope-names start))))
          (and b (not (memq x strangers)) (not (assq x used))
               (eq? b (assq x (scope-names (outcome-scope o)))))))
      (if fine?
          ;; the names are known before the last expression is run, and it may not come to its end
          (begin (set! running (cons (cons (outcome-before o) defined) running))
            (relied-on-tests! o)
            (set! relied-on (append (filter as-ever? (map car names)) relied-on))))
      fine?)))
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
;; have the old type.  If two variables have one name and one value now, they are the same one.
(define (may-define? n sc)              ; n: (name belief? . thunk); a record may have #f as maker
  (let* ((x (car n)) (now (if (second n) '() (values-now (cddr n)))) (new (lookup x sc)))
    (define (type-in b) (and (eq? (car b) 'procedure) (not (text-type? (second b))) (second b)))
    (define (same-variable? k)
      (and (eq? x (second k)) (list-ref k 5)
           (let ((v (values-now (list-ref k 5)))) (and (pair? v) (eqv? (car v) (car now))))))
    (define (type? b) (and (eq? (car b) 'type) (not (tagged? (third b) 'rec))))    ; code has none
    (define (instead-of! old)
      (if (not (or (type? old) (equal? new old)))
          (keep-old-entry (list 'define x) old (type-in new))))
    (or (not x) (and new (null? now))
        (catch (lambda ()
                 (if (not new) (wrong (list 'export x) "this is not defined here"))
                 (if (memq x relied-on) (wrong (list 'define x) was-something-else))
                 (for-each (lambda (k) (if (same-variable? k) (instead-of! (third k)))) known)
                 #t)
               (lambda (c) (print-complaint (cons #f c) "") #f)))))
(define (use-it u sc)                   ; u: (name . value)
  (define (simple? v)                   ; can other things have this value too?
    (or (null? v) (boolean? v) (number? v) (char? v) (symbol? v) (eof-object? v)
        (eq? v (if #f #f))))
  (define (belief-in? k) (list-ref k 4))
  (define (type-in k) (let ((t (second (third k)))) (if (tagged? t 'rule) (third t) t)))
  (let* ((x (car u)) (v (cdr u)) (called-x? (lambda (k) (eq? x (second k))))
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
           (wrong (list 'use x) (list "no typed form has defined" (vector x)
                                      "- say with believe what type it has")))
          ((and (belief-in? k)
                (any? (lambda (other) (not (equal? (type-in other) (type-in k)))) ks))
           (wrong (list 'use x) '("one typed form believes this about it and another one that"
                                  "- say with believe what type it has")))
          (else (both-scopes (cons (cons x (third k)) (scope-names sc)) sc (fourth k))))))
