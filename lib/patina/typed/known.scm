;;; What a typed form knows of the program around it, and what others will know of it.  The macro
;;; `typed` is in islands.scm, and chapter 16 of the course is about this.

;;; Names from outside.  In the text of a form `car` is the one of standard Scheme only if it means
;;; that at the place where the form stands.  `outside` says how a name that the form does not
;;; define is called in the new program, see expand.scm: a name of standard Scheme means the one of
;;; standard Scheme there, whatever it is called here.  So one that is something else here gets a
;;; number, as |car 1|, and nobody knows it.
(define (see-outside! names used)       ; names: from `meanings-in`.  used: ((name . thing) ...)
  (define found '())                    ; ((name . meaning) ...), and |name 1| if it is something else
  (define (standard n)
    (and (pair? (cdr n))
         (or (null? (cddr n)) (works? (cddr n))
             (begin (set! empty (cons (car n) empty)) #f))
         (second n)))
  (define (hide! x) (let ((new (hidden-name x))) (put! x new) new))
  (define (put! x m) (set! found (cons (cons x m) found)))
  (for-each (lambda (u)
              (let ((x (car u)))
                (put! x (if (standard-name? x) (own-name x) x))
                (reserve! x (list (code x) "comes from another typed form, by (use ...), and cannot"
                                  "be defined here too"))))
            used)
  (for-each (lambda (n)                 ; if one name has two meanings, then a macro has written
              (let* ((x (car n)) (old (assq x found)))  ; this form, and nobody sees which is which
                (if (not (or (assq x used) (and old (memq (cdr old) (cons x hidden))
                                                (not (standard-name? x)))
                             (and old (memq (cdr old) hidden))))
                    (let ((m (standard n)))
                      (cond ((not m) (if (standard-name? x) (hide! x) (put! x x)))
                            ((not old) (put! x m)
                             (if (not (eq? x m))
                                 (begin
                                   (set! called (cons (cons m x) called))
                                   (reserve! x (list (code x) "is" (code m) "of standard Scheme here,"
                                                     "so this needs another name"))
                                   (reserve! m (list "standard Scheme has a" (code m) "too, and here"
                                                     "it is called" (code x) "- give this one"
                                                     "another name")))))
                            ((not (eq? m (cdr old))) (hide! x)))))))
            names)
  (set-outside!
        (lambda (x)
          (cond ((assq x found) => cdr)
                ((standard-name? x) (hide! x))  ; a macro has taken it out of a constant
                (else x)))))
(define (hidden-name x) (let ((new (own-name x))) (set! hidden (cons new hidden)) new))
(define (reserve! x line) (set! reserved (cons (cons x line) reserved)))
(define all-names                       ; those of standard Scheme, and the words of this library
  (append (map car standard-procedures) standard-procedures-for-later
          (filter (lambda (x) (not (memq x '(define-library import begin-for-syntax)))) all-words)))
(define (standard-name? x) (memq x all-names))
(define libraries '())                  ; ((library name ...) ...), or () if this is no typed form
(define (about-unknown x)               ; a line about the name x, if there is more to say, or #f
  (let ((y (without-number x)))
    (define (known-as? . kinds)
      (any? (lambda (k) (and (eq? y (thing-name k)) (memq (thing-kind k) kinds))) known))
    (cond ((assq x not-known) => cdr)   ; it comes from another file
          ((null? libraries) #f)
          ((memq x hidden)
           (cond ((any? (lambda (l) (and (memq y (cdr l)) (car l))) libraries)
                  => (lambda (library)
                       (list "it is not the one of" (code library)
                             "here: that is not imported, or something hides it")))
                 (else (list "a macro has written this form, and" (code y) "stands for two things in it"))))
          ((memq y '(use export))
           (list (code (list y '...)) "comes first in a typed form, and only once"))
          ((eq? y 'typed) "a typed form cannot stand in another one")
          ((known-as? 'value 'assigned 'belief 'type)
           (list "to use what another typed form defines, begin this one with" (code (list 'use y))))
          ((known-as? 'macro) "a macro is known only in the typed form that defines it")
          (else #f))))

;; Gauche makes the variables that a form defines before any of it runs, and they are empty.  So if a
;; name of standard Scheme is empty there, then either it is not imported, or this form defines it.
;; And an empty variable is new, and can hide one that was imported and that checked code uses.  In
;; doubt I say that it does.
(define empty '())
(define empty-at-first? (cond-expand (gauche #t) (else #f)))

;;; A name is not a thing.  Two libraries can have different procedures of one name, and an import
;;; can give a procedure another name.  So what a form uses is found by its value: it is the thing
;;; that a typed form has defined with this very value.
(define-record-type thing
  (make-thing name kind type rule new? late? thunk text value relied? door object) thing?
  (name thing-name)
  (kind thing-kind)                     ; `value`; `assigned`, a variable that gets other values;
                                        ; `belief`, that is about other code; `type` or `macro`
  (type thing-type)                     ; of a `type`: how many it takes, and what it means; it is
                                        ; `unsaid` of a procedure that has none
  (rule thing-rule)                     ; see `rule-of`
  (new? thing-new?)                     ; is it a procedure of which others know only this type?
                                        ; `read` if its own form can have read its text at a call;
                                        ; (constant name . text) if that form gives it a constant
  (late? thing-late?)                   ; does its form do something before it defines this?
  (thunk thing-thunk set-thing-thunk!)  ; says what the value is now; or #f, if a macro has defined
                                        ; this, and so nobody can say it
  (text thing-text)                     ; the form that defines or uses it
  (value thing-value set-thing-value!)  ; (value), or () until that is known; or #f, if this is only
                                        ; another variable for a thing, see `use-of`, or `inside`,
                                        ; if in addition that is a variable of a body
  (relied? thing-relied?)               ; does its own form mention it?  For others, see `use-of`
  (door thing-door set-thing-door!)     ; of what a form exports: (guard), a procedure that makes the
                                        ; guarded value, or (guard behind guarded).  (#f) if another
                                        ; form uses it, and #f if there is no guard
  (object thing-object set-thing-object!))      ; what conditions call this value, or #f
(define known '())
;; What a form defined when it ran before.  In a procedure that calls itself, one run of a form can stand
;; inside the time of another one, which goes on afterwards; and what a run has made can be kept.  Those
;; are other variables than the ones of now, so only `use` looks here, for a value that nobody else has.
;; These values are not kept by that, see `hold` in marks.sld: what is here has neither the value nor its
;; variable, and what is behind a guard is there as long as the guard is.  A number is #(value thing).
(define of-earlier-runs '())
(define records-of-earlier-runs '())    ; the same as `records-known`
(define new-since 0)                    ; so that the lists are not cut each time
(define (hold-value v x) (if (simple? v) (vector v x) (hold v x)))
(define (held-now h)                    ; (value . x), or #f if the value is gone
  (if (vector? h) (cons (vector-ref h 0) (vector-ref h 1)) (held h)))
(define (copy-of k value door)
  (make-thing (thing-name k) (thing-kind k) (thing-type k) (thing-rule k) (thing-new? k) (thing-late? k) #f
              (thing-text k) value (thing-relied? k) door (thing-object k)))
(define (keep-for-use! k)               ; if it has a value; and if not yet, then `remember!` does this
  (define d (thing-door k))
  (if (and (pair? (thing-value k)) (not (assigned? k)))
      (begin
        (set! of-earlier-runs
              (cons (hold-value (car (thing-value k))
                                (copy-of k '() (and d (if (pair? (cdr d)) (list (hold-value (second d) #f)) (list #f)))))
                    of-earlier-runs))
        (let-go!))))
(define (let-go!)                       ; of what is gone; and the last ten thousand are enough
  (set! new-since (+ 1 new-since))
  (if (> new-since 100)
      (begin
        (set! of-earlier-runs (first-ones (filter held-now of-earlier-runs) 10000))
        (set! records-of-earlier-runs (first-ones records-of-earlier-runs 10000))
        (set! new-since 0))))
(define (from-earlier-runs this-one?)   ; the things of these, with their values
  (let next ((l of-earlier-runs))
    (let ((h (and (pair? l) (held-now (car l)))))
      (cond ((null? l) '())
            ((and h (this-one? (cdr h) (car h)))
             (let* ((d (thing-door (cdr h))) (b (and d (car d) (held-now (car d)))))
               (cons (copy-of (cdr h) (list (car h)) (and d (if b (list #f (car b) (car h)) (list #f)))) (next (cdr l)))))
            (else (next (cdr l)))))))
(define (earlier-with v) (from-earlier-runs (lambda (k value) (same-value? v value))))
;; The forms that have been accepted and have not come to their end: (text names things x over?), once for
;; each time that it runs.  names are those that mean something of standard Scheme until the form defines
;; them.  x is a variable that a call gives a value, or #f if there is none or the form is careful with it,
;; see `may-be-kept!`.  A form that is left by an error stays here, and see `remember!` for over?.
(define running '())
(define relied-on '())                  ; the names of standard Scheme that checked code has used

;;; If a macro has written a form, then two names in it can be written alike and be two variables: one
;;; comes from the template, and one from whoever uses the macro.  marks says which names are the same,
;;; see marks.sld, for (used exported . text).  This is the text where all but one of the two are aliases,
;;; as if a macro of the form had brought them in.  `two-in-one` has the names that are two variables,
;;; and `one-outside` those of them that are one variable outside of the form.
(define (told-apart text marks used exported)
  (define seen '())                     ; ((name mark ...) ...)
  (define quoted '())                   ; the same for constants: a macro can put something there
  (define made '())                     ; ((mark . alias) ...)
  (define believed '())                 ; ((name . mark) ...): these keep their names
  (define around (make-frame '() #f 0 #f))      ; what none of them is bound in means what it means outside
  (define (constant? x) (and (eq? 'quote (car x)) (pair? (cdr x)) (null? (cddr x))))
  (define (marks-of x l) (cond ((assq x l) => cdr) (else '())))
  (define (with-mark x m l)
    (cond ((assq x l) => (lambda (b) (if (not (memv m (cdr b))) (set-cdr! b (cons m (cdr b)))) l))
          (else (cons (list x m) l))))
  (define (two? ms) (and (pair? ms) (pair? (cdr ms))))
  (define (twice? x)                    ; that would be two types for one variable
    (any? (lambda (b) (and (eq? x (car b)) (not (plain? x (cdr b))))) believed))
  (define (meant-outside m) (cond ((assv m (car marks)) => cdr) (else m)))
  (define (plain? x m)                  ; does this one keep its name?  The only variable does
    (let ((ms (marks-of x seen)))
      (cond ((assq x believed) => (lambda (b) (eqv? m (cdr b))))
            ((two? ms) (symbol? m))
            (else (or (null? ms) (eqv? m (car ms)))))))
  (define (look! x m in-constant?)
    (cond ((pair? x)
           (if (and (eq? 'believe (car x)) (pair? (cdr x)) (symbol? (second x)) (not in-constant?))
               (set! believed (cons (cons (second x) (second m)) believed)))
           (look! (car x) (car m) in-constant?)
           (look! (cdr x) (cdr m) (or in-constant? (constant? x))))
          ((vector? x) (for-each (lambda (x m) (look! x m in-constant?)) (vector->list x) (vector->list m)))
          ((not (symbol? x)) #t)
          (in-constant? (set! quoted (with-mark x m quoted)))
          (else (set! seen (with-mark x m seen)))))
  (define (apart x m)
    (cond ((pair? x) (cons (apart (car x) (car m)) (apart (cdr x) (cdr m))))
          ((vector? x) (vector-map apart x m))
          ((or (not (symbol? x)) (plain? x m)) x)
          ((assv m made) => cdr)
          (else (let ((new (make-alias x (list around)))) (set! made (cons (cons m new) made)) new))))
  (set-frame-outside! around
    (lambda (x)
      (cond ((assq x (frame-names program-frame)) => second)    ; that is believed
            (else (ask! x program-frame) (outside x)))))
  (check-size! text)                    ; so it is no circle
  (look! (cons used (cons exported text)) (cdr marks) #f)
  (set! two-in-one (map car (filter (lambda (l) (two? (cdr l))) seen)))
  (set! one-outside
    (filter (lambda (x)
              (let ((ms (map meant-outside (marks-of x seen))))
                (and (not (twice? x)) (not (any? (lambda (m) (not (eqv? m (car ms)))) ms)))))
            two-in-one))
  (for-each (lambda (x) (parameterize ((place (list 'use x))) (not-two! x #t))) used)
  (if (or (pair? two-in-one)
          (any? (lambda (l) (any? (lambda (m) (not (plain? (car l) m))) (cdr l))) quoted))
      (apart text (cdr (cddr marks)))
      text))

;;; Is this program right, at this place?  Then it runs now, and `remember!` comes later, with what
;;; this gives.  marks: see `told-apart`.  inside: names that are `used` and have a value, but not at
;;; the top of the program, if the system can say that.  used, defined and exports: ((name . thunk) ...), and home is
;;; for `libraries`.  exports is #f if others see all that is defined; if not, then defined has thunks only for what
;;; the form believes.
(define (accepted text marks names used inside own defined exports home)
  (define things '())                   ; what it defines
  (define uses '())                     ; and what it uses of others
  (define standard '())
  (define replaced '())                 ; names of standard Scheme that it defines
  (define records '())                  ; see `records-of`
  (define from-a-call #f)               ; a variable that a call gives a value, see `may-be-kept!`
  (define asked-before sources)
  (define (asked-now? k)                ; by a type of this form, as the first one
    (let ((s (source-of-rule (thing-rule k))))
      (and s (let next ((l sources)) (and (pair? l) (not (eq? l asked-before)) (or (eq? s (cdar l)) (next (cdr l))))))))
  (define (relied-on? x)                ; in a body these are other variables
    (and (not exports)
         (any? (lambda (k) (and (eq? x (thing-name k)) (thing-relied? k) (not (eq? text (thing-text k))))) known)))
  (no-rule-runs!) (set! used-inside inside) (set! libraries home) (set! runs-in-a-body? (and exports #t))
  (set! called-by-others? relied-on?) (set! kept-elsewhere kept-in-a-form)
  (set! in-a-procedure-itself? (or (not own) (runs-first? own)))
  (parameterize ((current-output-port (current-error-port)))
    (let ((fine?
           (listen
            (lambda ()
              (let* ((found (used-things used))
                     (sc (look-at-program (told-apart text marks (map car used) (map car (or exports '())))
                                               (lambda ()
                                                 (let ((l (filter (lambda (f) (thing-door (cdr f))) found)))
                                                   ;; if one has a guard, then all are new variables, see `from-behind`
                                                   (if (or exports (pair? l))
                                                       (note-behind! (if (pair? l) (map car found) '()))))
                                                 (see-outside! names found)
                                                 (fold with-used start found)))))
                (if (and sc (null? complaints))
                    (begin
                      (set! records (records-of sc))
                      (set! things (things-of sc (or exports defined) text))
                      (if (not (in-a-procedure? kept-in-a-form))        ; else this form has been careful
                          (set! from-a-call (any? from-a-call? (reverse things))))   ; the first one
                      (if exports       ; what it believes is about the outside
                          (set! things (append (exported things sc records exports defined used)
                                               (filter belief? (things-of sc defined text)))))
                      (for-each not-assigned-elsewhere! (filter belief? things))
                      (set! uses (apply append (map (lambda (u f)
                                                       (use-of (car f) (cdr f) (cdr u) text))
                                                     used found)))
                      (set! standard (filter (lambda (x) (and (standard-here? x) (not (defined? x))))
                                             (frame-asked program-frame)))
                      (set! replaced (filter standard-until-now?
                                             (map thing-name (filter (lambda (k) (not (belief? k)))
                                                                     things))))
                      (set! new-here (if (runs-first? own) things '()))
                      (for-each may-be-kept! (filter own-continuation? kept))
                      (for-each may-be-defined! things)
                      (if (pair? come-back)
                          (stays-good! (append uses (filter belief? things) (filter asked-now? known)) standard))
                      (may-be-used! (append uses things) standard text)))))
            text)))
      (set! libraries '()) (set! two-in-one '()) (set! one-outside '())
      (set! runs-in-a-body? #f) (set! called-by-others? (lambda (x) #f))
      (set! kept-elsewhere '()) (set! in-a-procedure-itself? #f)
      (and (as-asked-before asked-before (lambda () fine?))
           (begin
             (for-each (lambda (new)
                         (for-each (lambda (k) (if (and (not (belief? new)) (not (belief? k))
                                                        (is-variable-of? k new))
                                                   (note-replaced! (thing-rule k))))
                                   known))
                       things)
             ;; If this form has run before, as one in a procedure can, then nobody relies on that.  But a
             ;; variable of then can still be there, and get other values: its name stays.  And of a variable
             ;; that is the same one in both runs, the first can have needed more: see `needed-before`.
             (for-each (lambda (k) (if (eq? text (thing-text k)) (keep-for-use! k))) known)
             (let ((those (filter (lambda (r) (eq? text (car r))) records-known)))
               (set! records-of-earlier-runs (append those records-of-earlier-runs))
               (if (pair? those) (let-go!)))
             (let ((before (filter (lambda (k) (eq? text (thing-text k))) known)))
               (set! known (append uses things
                                   (needed-before before (append uses (filter belief? things)))
                                   (map (lambda (x) (make-thing x 'assigned 'any #f 'earlier #f #f text '() #f #f #f))
                                        (once-each-item (map thing-name (filter assigned? before))))
                                   (filter (lambda (k) (not (eq? text (thing-text k)))) known))))
             (set! relied-on
                   (append (filter (lambda (x) (not (memq x relied-on))) standard) relied-on))
             (if (pair? things) (set! running (cons (list text replaced things from-a-call #f) running)))
             ;; a continuation that this form keeps can come back into all that are running, and into this one
             (if (any? own-continuation? kept) (for-each (lambda (r) (can-come-back! (car r))) running))
             (if (in-a-procedure? kept) (can-come-back! text))
             (if (pair? kept) (set! kept-in-a-form (list (cons 'elsewhere (in-a-procedure? (append kept kept-in-a-form))))))
             (set! records-known (filter (lambda (r) (not (eq? text (car r)))) records-known))
             (list things text records))))))
;; What the form relied on in an earlier run, and does not in this one, of variables that are the same now.
;; A type in it can be another one in each run.  In both lists others see only that somebody relies on it.
;; Two types can look the same and speak of different variables, perhaps of another one in each of a thousand
;; runs.  Then one thing stands for all of them, for which no new one is good enough: see `good-for?`, of
;; which this is the other half.
(define (needed-before before now)
  (define (never-good? n)
    (and (memq (thing-new? n) '(#t #f)) (not (assigned? n))
         (not (if (thing-new? n) (tagged? (thing-type n) 'fn 'both)
                  (tagged? (thing-type n) 'num 'sym 'true 'false 'null)))))
  (define (as-much? k n)
    (or (never-good? n)
        (and (not (never-good? k)) (same-computing? (thing-rule k) (thing-rule n))
             (catch (lambda () (and (fits? (thing-type n) (thing-type k)) (fits? (thing-type k) (thing-type n))))
                    (lambda (c) #f)))))         ; that took too long
  (define (of-the-same? k) (lambda (n) (same-variable? k (thing-name n) (thing-thunk n))))
  (define (looks-like? k) (lambda (n) (equal? (show (thing-type k)) (show (thing-type n)))))
  (fold (lambda (k out)
          (let ((same (if (and (thing-relied? k) (or (belief? k) (memq (thing-value k) '(#f inside)))
                               (any? (of-the-same? k) now))
                          (filter (of-the-same? k) (append now out))
                          '())))
            (cond ((or (null? same) (any? (lambda (n) (as-much? k n)) same)) out)
                  ((or (belief? k) (any? (looks-like? k) same))
                   (cons (make-thing (thing-name k) 'value (thing-type k) (thing-rule k)
                                     (and (not (any? (looks-like? k) same)) (thing-new? k)) #f (thing-thunk k)
                                     (thing-text k) (if (belief? k) #f (thing-value k)) #t #f #f)
                         out))
                  (else (cons k out)))))
        '() (append (filter never-good? before) (filter (lambda (k) (not (never-good? k))) before))))
(define (defined? x) (assq x (frame-names program-frame)))
(define (standard-here? x) (and (symbol? x) (standard-name? (outside x)) #t))
(define (with-used f sc)                ; f: (name . thing)
  (with-outside (outside (car f)) (thing-type (cdr f)) (thing-rule (cdr f)) (thing-kind (cdr f))
                (thing-object (cdr f)) sc))
(define (with-outside x t rule kind o sc) ; something that is there before the program begins
  (cond ((eq? 'type kind) (with-name x (cons 'type t) sc))
        ((tagged? t 'fn 'both) (with-name x (list 'standard t rule) sc))
        (else (let ((o (or o (fresh x))))        ; a condition of the form that defines it means o
                (or (assume (list 'is o t)
                            (with-name x (append (list 'object o) (if (eq? 'belief kind) '(believed) '())) sc))
                    (wrong "nothing has this type"))))))

;; What this program defines or believes.  sc: what is known in it
(define (things-of sc defined text)
  (map-in-order
   (lambda (b)                          ; (name meaning number made), see expand.scm
     (let* ((x (car b)) (m (second b)) (e (if (macro? m) '(macro) (lookup m sc)))
            (thunk (cond ((and (symbol? x) (assq x defined)) => cdr) (else #f))))
       (define (constant d)
         (let* ((i (definition-item d)) (e (and ((kind? 'value) i) (item-expression i))))
           (and (if (pair? e) (eq? 'quote (car e)) (and i ((kind? 'value) i) (not (symbol? e))))
                (cons 'constant (cons (spelled x) text)))))
       (define (thing kind type rule new? late? relied? object)
         (make-thing (spelled x) kind type rule new? late? thunk text '() relied? #f object))
       (define (new kind type relied?) (thing kind type #f #f #f relied? #f))
       (case (car e)
         ((macro) (new 'macro #f #f))
         ((type) (new 'type (cdr e) #f))
         ((variable)
          (let* ((v (second e)) (d (variable-definition v)))
            (thing (if (variable-holds v) 'assigned 'value)
                   (or (variable-holds v) (definition-line d)
                       (let ((t (variable-text v)))     ; it can be another name for a procedure
                         (if t (or (definition-type (defined-in-program (text-name t) sc)) 'unsaid)
                             (definition-type d)))
                       'any)
                   (or (definition-rule d) (and (definition-line d)
                                                (rule-for-others (second b) (definition-line d))))
                   (cond ((and (variable-text v) (definition-mentioned? d)) 'read)
                         (else (or (constant d) (and ((kind? 'procedure) (definition-item d)) #t))))
                   (and first-that-runs (<= first-that-runs (item-number (definition-item d))))
                   (definition-mentioned? d) (and (not (variable-holds v)) (name-in-types v (spelled x) sc)))))
         ((standard) (thing 'belief (second e) (third e) #t #f #t #f))
         (else (thing 'belief (type-of (second e) sc) #f #f #f #t (second e))))))
   (frame-names program-frame)))
;; What types call this variable, in this form and in all later ones that use it: it is one variable.
(define (name-in-types v x sc)
  (define i (definition-item (variable-definition v)))
  (define e (and ((kind? 'value) i) (item-expression i)))       ; define-values makes a new list
  (define b (and (symbol? e) (lookup e sc)))    ; what a form in a file exports is (define x inside)
  (let ((o (variable-object v)))
    (or (and b (eq? 'variable (car b)) (variable-in-types (second b)))
        (variable-in-types v) (and (integer? o) o) (fresh x))))
;; Now the form has run, and what it has defined has its value.  If it was left by an error, it never
;; gets here.
(define (remember! this-run names)      ; this-run: from `accepted`
  (define things (first this-run))
  ;; The macro sees no definition that another macro writes.  If one is the last thing in the form,
  ;; then it comes after this, and what it runs can have others checked.  So this form has no end.  But of
  ;; those that have none, the last run of a form is enough: what macros define has only its name.
  (define no-end? (any? (lambda (k) (and (thing-late? k) (not (thing-thunk k)))) things))
  (something-new!)
  (if (not (any? thing-door things)) (remember-records! this-run names))
  (for-each (lambda (k)
              (let ((n (assq (thing-name k) names)))
                (cond ((and n (thing-thunk k))
                       (set-thing-thunk! k (cdr n)) (now-has! k (values-now (cdr n))))
                      ((and (belief? k) (thing-thunk k)) (now-has! k (values-now (thing-thunk k))))))
              (if (not (memq k known)) (keep-for-use! k)))      ; it has run again before it came to its end
            things)
  (if (pair? things)
      (set! running
            (append-map (lambda (r)
                          (cond ((eq? things (third r)) (if no-end? (list (append (first-ones r 4) '(#t))) '()))
                                ((and no-end? (list-ref r 4) (eq? (car r) (thing-text (car things)))) '())
                                (else (list r))))
                        running))))
;; This form keeps a continuation, k is (call/cc . in-a-procedure?), and other forms are running.  They were
;; checked before anybody knew that, and k can go back into them, see kept.scm: what a call has given a
;; variable is not all that it gets.  So this one has to wait.
(define (may-be-kept! k)
  (define x (any? fourth running))
  (if x
      (parameterize ((place (car k)))
        (complain (list "a typed form that has not come to its end defines" (code x) "after a call, and this"
                        "continuation can come back there: then" (code x) "gets another value")
                  "let this form run before that one begins"
                  "perhaps that one is over, and I cannot see it: an error has stopped it, or a macro in it defines something"))))
(define (own-continuation? k) (not (eq? 'elsewhere (car k))))
(define (from-a-call? k)
  (and (eq? 'value (thing-kind k)) (thing-late? k) (not (thing-new? k)) (thing-name k)))
;; The texts of all forms into which a continuation can come back that checked code keeps, also when they have
;; come to their end.  Such a form gives all variables again what it has given them, from the first call on.
(define come-back '())
(define (can-come-back! text) (if (not (memq text come-back)) (set! come-back (cons text come-back))))
(define (comes-back? k)
  (and (thing-late? k) (memq (thing-kind k) '(value assigned)) (memq (thing-text k) come-back)))
(define (now-has! k value)              ; a continuation can come back, and then it is another value
  (if (and (pair? (thing-value k)) (not (and (pair? value) (same-value? (car (thing-value k)) (car value)))))
      (let ((o (thing-object k)))
        (set-thing-object! k #f)
        (for-each (lambda (h)
                    (let ((k (held-now h))) (if (and o k (eqv? o (thing-object (cdr k)))) (set-thing-object! (cdr k) #f))))
                  of-earlier-runs)))
  (set-thing-value! k value))
(define (values-now thunk)              ; none, if it has none yet
  (if thunk
      (call-with-current-continuation
       (lambda (k) (with-exception-handler (lambda (x) (k '())) (lambda () (list (thunk))))))
      '()))
;; The same for many.  A continuation can be as long as the program is deep, so here is one for all.
(define (all-now thunks)
  (define left thunks)
  (define out '())
  (define again #f)
  (define (note! l) (set! out (cons l out)))
  (define (look!)
    (if (pair? left)
        (let ((thunk (car left))) (set! left (cdr left)) (note! (if thunk (list (thunk)) '())) (look!))))
  (call-with-current-continuation (lambda (k) (set! again k)))
  (with-exception-handler (lambda (x) (note! '()) (again #f)) look!)
  (reverse out))
(define (works? thunk) (equal? '(#t) (values-now thunk)))        ; see standard.scm
(define (same-value? a b)               ; in Gauche +nan.0 is not even the same as itself
  (or (eqv? a b) (and (real? a) (real? b) (not (= a a)) (not (= b b)))))

;;; (use x ...), and this is ((x . thing) ...).  A number can be the value of a variable in two runs of a
;;; form.  Then it is the one that the other things here speak of, or that speaks of them.
(define (used-things used)
  (define found (map-in-order (lambda (u) (cons (car u) (used-thing u))) used))
  (define (is-here? o) (any? (lambda (f) (eqv? o (thing-object (cdr f)))) found))
  (define speaks-of-others?
    (any? (lambda (f) (not (every? is-here? (objects-in (list (thing-type (cdr f))))))) found))
  (define (value-of f) (car (values-now (cdr (assq (car f) used)))))
  (define (of-one-place? f) (not (simple? (value-of f))))
  (define (goes-with? k sure)
    (define (speaks-of? k other) (and (thing-object other) (memv (thing-object other) (objects-in (list (thing-type k))))))
    (any? (lambda (f) (or (speaks-of? k (cdr f)) (speaks-of? (cdr f) k))) sure))
  (define (better f sure)               ; (x . thing), or #f
    (any? (lambda (k)
            (and (eq? 'value (thing-kind k)) (eq? (car f) (thing-name k)) (pair? (thing-value k)) (not (unsaid? k))
                 (same-value? (car (thing-value k)) (value-of f))
                 (goes-with? k sure) (cons (car f) k)))
          (append known (earlier-with (value-of f)))))
  (let next ((sure (filter of-one-place? found)))
    (define (new f) (and (not (assq (car f) sure)) (better f sure)))
    (cond ((not speaks-of-others?) found)
          ((any? new found) => (lambda (f) (next (cons f sure))))
          (else (map (lambda (f) (or (assq (car f) sure) f)) found)))))
(define (used-thing u)
  (let* ((x (car u)) (now (values-now (cdr u))))
    (define (has-this-value? k)
      (let* ((variable? (or (assigned? k) (and (belief? k) (null? (thing-value k)))))
             (old (if variable? (values-now (thing-thunk k)) (thing-value k))))
        (and (pair? old) (same-value? (car now) (car old))
             (or (called-x? k) (not (simple? (car now)))))))
    (define (called-x? k) (eq? x (thing-name k)))
    (parameterize ((place (list 'use x)))
      (if (null? now) (wrong (list (code x) "has no value here")
                             (if (cdr u)
                                 "if it is a type: where it is defined, it has to be exported, too"
                                 #f)))
      ;; nobody sees what that variable holds, so another thing with this value would be taken for it
      (if (any? (lambda (k) (and (assigned? k) (called-x? k) (not (thing-thunk k)))) known)
          (wrong (list "a typed form defines a" (code x) "that gets other values, in a macro or in a"
                       "procedure that ran twice, and I cannot see whether this is that one:"
                       "define a procedure there that gives its value")))
      (let* ((ks (let ((those (filter has-this-value? known)))
                   (if (null? those) (filter has-this-value? (earlier-with (car now))) those)))
             (checked (filter (lambda (k) (not (belief? k))) ks)))
        (cond ((any? (lambda (k) (and (assigned? k) (called-x? k))) ks)
               (wrong (list (code x) "gets other values, and only the form that defines it sees when:"
                            "define a procedure there that gives its value")))
              ;; an import can give it another name, so nobody knows whether this is that variable
              ((any? (lambda (k) (and (assigned? k) k)) ks)
               => (lambda (other)
                    (wrong (list (code (thing-name other)) "has the same value now, and it gets others:"
                                 (code x) "could be another name for it")
                           (list "if it is not, say so:" (code (list 'believe x '...))))))
              ((pair? checked)
               (let ((k (or (any? (lambda (k) (and (called-x? k) k)) checked) (car checked))))
                 (if (unsaid? k)
                     (wrong (list "nobody has said what" (code x) "takes and gives, and without that only"
                                  "its own form can call it: it" needs-a-line
                                  (code (list ': (thing-name k) '(-> ...))))))
                 k))
              ((null? ks)
               (wrong (list "I see no typed form that has defined this" (code x))
                      (list "if it is not typed, say what to expect of it:"
                            (code (list 'believe x '...)))))
              ((every? (lambda (k) (and (equal? (show (thing-type k)) (show (thing-type (car ks))))
                                      (same-computing? (thing-rule k) (thing-rule (car ks))))) ks)
               (car ks))
              (else (wrong (list "one typed form believes" (code (show (thing-type (car ks))))
                                 "of it, and another one something else: say here what it is, with"
                                 (code (list 'believe x '...))))))))))
(define (unsaid? k) (eq? 'unsaid (thing-type k)))
(define (assigned? k) (eq? 'assigned (thing-kind k)))
(define (belief? k) (eq? 'belief (thing-kind k)))
(define (simple? v)                     ; can the same value be in many places?
  (or (null? v) (boolean? v) (number? v) (char? v) (symbol? v) (eof-object? v) (eq? v (if #f #f))))

;;; What is defined again.  At a prompt a form can define a variable that another form has defined
;;; before.  Code that was checked then sees the new value from now on, so that has to be good for
;;; it too.  The same goes for a name of standard Scheme.
;;;
;;; Of a procedure other code knows only its type.  Of any other constant it can know more: tests
;;; have told something about this one value, and that can be in what is known of other variables.
;;; So such a one cannot have another value.  And if a procedure has no type line, then its own form
;;; knows more too: it has read what it does.
(define (good-for? k new)
  (define (fits-in? a b) (fits? (thing-type a) (thing-type b)))
  (case (thing-kind new)
    ((value) (and (not (or (assigned? k) (unsaid? new)))
                  (if (and (eq? #t (thing-new? k)) (not (was-read? k)))
                      (and (tagged? (thing-type k) 'fn 'both) (fits-in? new k)
                           ;; what a rule has said was not in the type line
                           (or (not (assq (thing-rule k) computed-rules))
                               (same-computing? (thing-rule k) (thing-rule new))))
                      (and (tagged? (thing-type k) 'num 'sym 'true 'false 'null)        ; one value
                           (equal? (thing-type k) (thing-type new))))))
    ((assigned) (and (assigned? k) (fits-in? new k) (fits-in? k new)))
    (else #f)))
(define (relies-on? k new)              ; can it be that checked code uses k, and gets the new one?
  (and (in-use? k new) (not (good-for? k new))
       ;; A form that runs once more defines all that it did, and in a procedure they are others.
       ;; But a continuation can go back to before a form, and then they are the same, and have
       ;; values: what comes first is new while the rest is still old, and something can be called.  If
       ;; the form has not come to its end nobody knows which values it had.  But a new variable has none.
       ;; A procedure that was read has this very text again, and all that the form uses of others is
       ;; still good for what was found in it.  A constant is the very same again.
       (not (same-constant? k new))
       (not (and (eq? (thing-text k) (thing-text new))
                 (or (was-read? k)
                     (and (null? (thing-value k)) (not (has-a-value? k new))
                          (equal? (show (thing-type k)) (show (thing-type new)))))))))
;; What a variable of a body holds before it has a value: in most systems what (if #f #f) gives, and in chibi
;; another object.
(define seems-empty
  (let ()
    (define (get) x)
    (define now (values-now get))
    (define x (list now))
    now))
(define (has-a-value? k new)
  (let ((now (if (has-it-early? new) '() (values-now (thing-thunk new)))))
    (if (null? now)
        ;; nobody can see what a macro has defined
        (and (not (thing-thunk new)) (pair? kept-in-a-form) (not (eq? 'macro (thing-kind new))))
        (not (and (memv (car now) seems-empty)
                   (or (null? kept-in-a-form) (not (fits? 'void (thing-type k)))))))))
(define (same-constant? k new)          ; k can be what another form uses, also under another name
  (let ((c (thing-new? k)) (d (thing-new? new)))
    (and (pair? c) (pair? d) (eq? (cadr c) (cadr d)) (eq? (cddr c) (cddr d)))))
(define (was-read? k) (or (eq? 'read (thing-new? k)) (asked-for? k)))
(define (asked-for? k)                  ; by a type, or by a test that a type asks for
  (let ((s (source-of-rule (thing-rule k)))) (and s (source-asked? s))))
(define (in-use? k new)
  (and (thing-relied? k) (is-variable-of? k new)))
(define (may-be-defined! new)
  (define (from-others? k) (not (eq? (thing-text k) (thing-text new))))
  (define (used? k) (and (from-others? k) (in-use? k new)))
  (cond ((belief? new))
        ((and (memq (thing-name new) relied-on)
              (or (standard-until-now? (thing-name new))    ; Patina knows all macros before a form runs
                  (and (eq? 'macro (thing-kind new)) (memq (thing-name new) empty))))
         (complain-about new (list "code that was checked before uses the" (code (thing-name new))
                                   "of standard Scheme here: give this one another name")))
        ((any? (lambda (k) (and (relies-on? k new) k)) known) => (lambda (k) (no-new-one! k new)))
        ;; the old one is there again when a continuation comes back, and then it has to be as good as the new one
        ((and (memq (thing-kind new) '(value assigned))
              (any? (lambda (k) (and (from-others? k) (comes-back? k) (is-variable-of? k new) (not (good-for? new k))))
                    known))
         (complain-about new (list "a continuation can come back to the form that has defined this before, and then it is"
                                   "again what it was there: give the new one another name")))
        ;; on some systems the variable is new and empty from the moment when this form begins
        ((and (thing-late? new) (any? used? known))
         (complain-about new (list "code that was checked before uses this, and this form does"
                                   "something before it defines it again: define it first")))
        ((and (not empty-at-first?) (holds-something? new)      ; Gauche says so itself
              (any? (lambda (k) (and (from-others? k) (was-it? k new))) (append known (earlier-with (value-of-now new)))))
         (complain-about new "this body defines it already, and it can do that only once"
                         "give one of them another name"))))
;; Something is there already, although this body runs its definition for the first time.  Is it k, from another
;; form?  In chibi it can also be an argument with this name, and then a number can be in both.
(define (was-it? k new)
  (define v (value-of-now new))
  (define (has-it?) (and (pair? (thing-value k)) (same-value? (car (thing-value k)) v)))
  (and (eq? (thing-name k) (thing-name new)) (not (memq (thing-kind k) '(type macro)))
       (if (memq (thing-name new) arguments-here) (and (has-it?) (not (simple? v))) (or (assigned? k) (has-it?)))))
(define (value-of-now k) (car (values-now (thing-thunk k))))
;; To believe something of a variable is to believe that it stays what it is.
(define (not-assigned-elsewhere! b)
  (define (is-this-one? k)              ; if I cannot see one of the two, then the name counts
    (and (assigned? k) (same-variable? k (thing-name b) (thing-thunk b)) k))
  (let ((k (any? is-this-one? known)))
    (if k
        (parameterize ((place (list 'believe (thing-name b) (show (thing-type b)))))
          (if (and (thing-thunk k) (thing-thunk b))
              (complain "a typed form gives this variable other values, so it does not stay what it is:" a-procedure-there)
              (complain (cannot-be-seen k) (list "and this could be that one:" a-procedure-there)))))))
(define (cannot-be-seen k)
  (list "a typed form defines a" (code (thing-name k)) "that gets other values, in a macro or in a"
        "procedure that ran twice, and I cannot see which variable that is"))
(define a-procedure-there "define a procedure there that gives its value")
(define (standard-until-now? x) (or (standard-here? x) (and empty-at-first? (memq x empty))))
;; While one form runs, it can call something that has this one checked.  And this one cannot rely on
;; what the first one will change when it goes on.
(define (may-be-used! uses standard text)
  (define all (map cons uses (all-now (map thing-thunk uses))))
  (define news                          ; ((new standard? (k . value) ...) ...): the k have its name
    (append-map
     (lambda (r)
       (define (row new)
         (define x (thing-name new))
         (cons new (cons (and (memq x standard) (memq x (second r)))
                         (filter (lambda (k) (eq? x (thing-name (car k)))) all))))
       (if (eq? text (first r)) '()
           (filter (lambda (l) (or (second l) (pair? (cddr l))))
                   (map row (filter (lambda (k) (not (belief? k))) (third r))))))
     running))
  ;; In a deep recursion there are many, and most of them are other variables: they have other values.
  (define (others? a b) (and (pair? a) (pair? b) (not (same-value? (car a) (car b)))))
  (for-each
   (lambda (l now)
     (define new (car l))
     (if (or (second l)
             ;; and also if it is as good, but not there yet: it can need more
             (any? (lambda (k) (and (not (others? now (cdr k)))
                                    (or (relies-on? (car k) new) (and (thing-late? new) (in-use? (car k) new)))))
                   (cddr l)))
         (parameterize ((place text))
           (complain (list "a typed form that has not come to its end defines" (code (thing-name new))
                           "in another way, and this one would rely on what it was")
                     "if that one was stopped by an error, take another name here"))))
   news (all-now (map (lambda (l) (thing-thunk (car l))) news))))
;; A form relies on these things and on these names of standard Scheme, or a type in it asks for the test.  If a
;; continuation can come back to a form that has defined the same variable before, then that is there again, and
;; has to be good for this one too.
(define (stays-good! uses standard)
  (define those (filter (lambda (k) (and (comes-back? k) (not (belief? k)))) known))
  (define (another-one? k u)
    (let ((now (values-now (thing-thunk u))))
      (not (and (pair? now) (pair? (thing-value k)) (same-value? (car now) (car (thing-value k)))))))
  (define (worse? u)
    (any? (lambda (k)
            (and (not (eq? (thing-text k) (thing-text u))) (same-variable? k (thing-name u) (thing-thunk u))
                 (another-one? k u) (not (good-for? u k)) (thing-name u)))
          those))
  ;; If it still has what its form gave it, then it is a variable of a body: this one has that of the standard.
  (define (hides-it? k)
    (let ((now (values-now (thing-thunk k))))
      (and (memq (thing-name k) standard)
           (not (and (pair? now) (pair? (thing-value k)) (same-value? (car now) (car (thing-value k)))))
           (thing-name k))))
  (let ((x (or (any? worse? uses) (any? hides-it? those))))
    (if x
        (parameterize ((place (list 'use x)))
          (complain (list "a continuation can come back to a form that has defined" (code x) "in another way,"
                          "and then it is again what it was there")
                    "give the new one another name")))))
(define (complain-about new . lines)
  (parameterize ((place (list (if (eq? 'macro (thing-kind new)) 'define-syntax 'define)
                              (thing-name new))))
    (apply complain lines)))
(define (no-new-one! k new)
  (complain-about new
                  (cond ((asked-for? k)
                         (list "code that was checked before relies on what this test did: a type there asks for"
                               "it, or for one that calls it, or what its answer means was needed there"))
                        ((was-read? k)
                         (list "code that was checked before relies on what this did, and not only on its"
                               "type, because it had no type line"))
                        ((and (thing-rule k) (assq (thing-rule k) computed-rules))
                         (list "code that was checked before relies on what a type rule has said of this"))
                        ((thing-door k)
                         (list "code that was checked before has the procedure behind the guard of this one,"
                               "and would not see another"))
                        (else
                         (list "code that was checked before relies on what this was:"
                               (code (list ': (thing-name new) (show (thing-type k))))
                               (if (assigned? k) "and it is assigned" "and it is never assigned"))))
                  (if (thing-thunk new) "give the new one another name"
                      (list "or that was another variable with this name: where macros are at work"
                            "I cannot see that, so give the new one another name"))))
;; If two variables have one name and one value now, or none, I take them for one.  And if I cannot
;; see one of them, too.
(define (same-variable? k x thunk)
  (and (eq? x (thing-name k))
       (or (not thunk) (not (thing-thunk k))
           (let ((a (values-now thunk)) (b (values-now (thing-thunk k))))
             (cond ((and (pair? a) (pair? b)) (same-value? (car a) (car b)))
                   ((pair? b) (and empty-at-first? (not (or (pair? (thing-value k)) (eq? 'inside (thing-value k))))))
                   (else (null? a)))))))
;; Is k the variable that this form defines as new?  In Gauche a procedure of a body can be there before its
;; definition has run, and if it needs nothing of the body, then it is the same one in each call.  So there it can
;; look like the k of another call.  But when its form runs for the first time in this body, it is new, and if it
;; is empty, then it is no k that has a value.  Once the form runs, that is no answer any more.  And of what a
;; macro defines nobody can see whether it is empty.
(define (is-variable-of? k new)
  (and (same-variable? k (thing-name new) (thing-thunk new))
       (not (and empty-at-first? (memq new new-here) (thing-thunk k) (thing-thunk new)
                 (if (holds-something? new) (not (or (belief? k) (null? (thing-value k))))
                     (not-empty? k))))))
(define new-here '())                   ; what this form defines, if it runs for the first time in a body
(define arguments-here '())             ; and in chibi the names of the arguments there
(define (has-it-early? new) (and empty-at-first? (holds-something? new)))
(define (holds-something? new) (and (memq new new-here) (not-empty? new)))
(define (not-empty? k)
  (let ((now (values-now (thing-thunk k)))) (and (pair? now) (not (memv (car now) seems-empty)))))
;; own: a thunk for a variable that `typed` itself defines there, see marks.sld, or #f.  It has a list when the
;; form has been accepted.  Before that nobody can say what it is at the top of a program, and in a body it is
;; undefined.
(define (runs-first? own)
  (let ((now (values-now own)))
    (set! arguments-here (if (and (pair? now) (vector? (car now))) (vector->list (car now)) '()))
    (and (pair? now) (not (pair? (car now))))))
;; The form with this text uses the thing k as x.  From now on x has to stay what it is.  It can be
;; another variable than the one that was defined, after an import for example, and later the two can
;; have different values.  So it is a thing of its own.  (Types are gone when a program runs.)
(define (use-of x k thunk text)
  (if (eq? 'type (thing-kind k)) '()
      ;; if there is a guard, then this form has what is behind it, and sees no new one
      (let ((guard? (and (thing-door k) (memq (thing-new? k) '(#t read)))))
        (list (make-thing x (thing-kind k) (thing-type k) (thing-rule k) (and (not guard?) (thing-new? k))
                          #f thunk text (and (memq x used-inside) 'inside) #t (and guard? '(#f)) #f)))))
(define used-inside '())                ; of the names in (use x ...), those of variables of a body

;;; (export x ...).  Guards are made when the form is checked, so that what has none is refused before
;;; anything runs.  But some ask for a value that is there only later: the test of a record type,
;;; what reads a field, or a variable that a condition mentions.
(define records-known '())              ; ((text key . procedure) ...), of all forms that have run
(define (records-of sc)                 ; ((key . name) ...): the key is (id) for the test of a record
  (append-map                           ; type, and (id . number) for what reads a field
   (lambda (i)
     (let* ((f (item-form i)) (id (second (third (lookup (second f) sc)))) (fields (fields-of f)))
       (map (lambda (key x) (cons key (name-of x)))
            (cons (list id) (map (lambda (n) (cons id n)) (numbers-below (length fields))))
            (cons (list-ref f 3) (map second fields)))))
   (once-each-item
    (append-map (lambda (b) (let ((d (and (symbol? (second b)) (defined-in-program (second b) sc))))
                              (if (and d ((kind? 'record) (definition-item d))) (list (definition-item d))
                                     '())))
                (frame-names program-frame)))))
(define (once-each-item l)
  (fold (lambda (i out) (if (memq i out) out (cons i out))) '() l))
(define (name-of meaning)               ; the name in the program, or #f if a macro has made it
  (any? (lambda (b) (and (eq? meaning (second b)) (symbol? (car b)) (car b))) (frame-names program-frame)))
(define (remember-records! this-run names)
  (for-each (lambda (r)
              (let ((n (assq (cdr r) names)))
                (if n (set! records-known (cons (cons (second this-run) (cons (car r) ((cdr n))))
                                                records-known)))))
            (third this-run)))
(define (exported things sc records exports defined used)
  (define now #f)                       ; the values, when the form has run: ((name . thunk) ...)
  (define (later x)                     ; what x is then
    (let ((thunk #f)) (lambda () (if (not thunk) (set! thunk (cdr (assq x now)))) (thunk))))
  (define (record-part key)             ; this procedure, or #f
    (cond ((assoc key records)
           => (lambda (r) (and (assq (cdr r) defined) (let ((f (later (cdr r)))) (lambda (v) ((f) v))))))
          ((pair? finders) car)         ; in a file: where it comes from is not looked at
          (else (any? (lambda (r) (and (equal? key (second r)) (cddr r)))
                      (append records-known records-of-earlier-runs)))))
  (define (value-of-test o)             ; o: its number, or a name of standard Scheme
    (let* ((s (cond ((assv o sources) => cdr) (else #f))) (x (and s (name-of (source-name s)))))
      (cond ((not s) (let ((test (assq o standard-tests))) (and test (lambda () (cdr test)))))
            ((pair? finders) (lambda () car))
            ((eq? home-now (source-home s)) (and x (assq x defined) (later x)))
            (else (any? (lambda (k) (and (eq? s (source-of-rule (thing-rule k))) (pair? (thing-value k))
                                         (lambda () (car (thing-value k)))))
                        (append known (from-earlier-runs (lambda (k v) (eq? s (source-of-rule (thing-rule k)))))))))))
  (define (value-of o) (if (or (symbol? o) (assv o sources)) (value-of-test o) (value-of-variable o)))
  (define (value-of-variable o)         ; a thunk for what a variable holds, or #f
    (any? (lambda (b)
            (and (memq (second b) '(variable object))
                 (or (eqv? o (object-of (cdr b)))
                     (and (eq? 'variable (second b)) (eqv? o (variable-in-types (third b)))))
                 (let ((x (name-of (car b))))
                   (cond (x (and (assq x defined) (later x)))
                         ((eq? 'variable (second b)) #f)        ; a macro has made it, and nobody sees it
                         ((assq (without-number (car b)) used) => cdr)
                         (else #f)))))
          (scope-names sc)))
  ;; ((name . thing) ...).  A name that a macro has made is another one, also if it is written alike.
  (define seen (map (lambda (b k) (cons (car b) k)) (frame-names program-frame) things))
  (define (one x)
    (let ((k (cond ((assq (if (pair? finders) (third (assq x exports)) x) seen) => cdr) (else #f)))
          (place-of-it (if (pair? finders) (second (assq x exports)) (list 'export x))))
      (define (no . lines) (parameterize ((place place-of-it)) (complain lines)) '())
      (cond ((or (not k) (belief? k)) (no (code x) "is not defined here"))
            ((eq? 'macro (thing-kind k)) (no "a macro is known only in the typed form that defines it"))
            ((assigned? k)
             (no (code x) "gets other values, and the outside would never see them: export a"
                 "procedure that gives its value"))
            ((unsaid? k) (no "this is exported, so it" needs-a-line (code (list ': x '(-> ...)))))
            (else
             (let ((g (if (eq? 'type (thing-kind k)) (cons #t #f)
                          (guard-for (thing-type k) #f (lambda (id) (record-part (list id)))
                                     (lambda (id i) (record-part (cons id i))) value-of
                                     (lambda (t why)
                                       (parameterize ((place place-of-it))
                                         (complain (list (code (show t)) "cannot pass the border:") why)))))))
               (list (make-thing x (thing-kind k) (thing-type k) (thing-rule k) (thing-new? k)
                                 (and first-that-runs #t)  ; the names come after all that runs
                                 (thing-thunk k) (thing-text k) '() #f
                                 (list (lambda (names v) (set! now names) (pass g v '() x)))
                                 (thing-object k))))))))
  (if (twice? (map car exports))
      (parameterize ((place (cons 'export (map car exports)))) (complain "one name is exported twice")))
  (append-map one (map car exports)))
;; In the body, when the form has run: values are those of the exported names, and names is for all.
(define (guarded this-run values-of-them names)
  (remember-records! this-run names)
  (map (lambda (k v)
         (let ((new ((car (thing-door k)) names v)))
           (set-thing-door! k (list (car (thing-door k)) v new))
           (if (not (same-value? v new)) (set-thing-object! k #f))
           new))
       (filter thing-door (first this-run)) values-of-them))
(define (behind v)                      ; what is behind this guard, or v
  (let ((k (and (procedure? v)
                (any? (lambda (k) (let ((d (thing-door k))) (and d (pair? (cdr d)) (eq? v (third d)) k)))
                      (append known (earlier-with v))))))
    (if k (second (thing-door k)) v)))
(define (guarded? . vs) (any? (lambda (v) (not (eq? v (behind v)))) vs))
