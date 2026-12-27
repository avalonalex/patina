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
          ((eq? y 'use) "(use ...) comes first in a typed form, and only once")
          ((eq? y 'typed) "a typed form cannot stand in another one")
          ((eq? y 'export) "guards, (typed (export ...) ...), are not there yet (#1312)")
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
  (make-thing name kind type rule new? late? thunk text value relied?) thing?
  (name thing-name)
  (kind thing-kind)                     ; `value`; `assigned`, a variable that gets other values;
                                        ; `belief`, that is about other code; `type` or `macro`
  (type thing-type)                     ; of a `type`: how many it takes, and what it means; it is
                                        ; `unsaid` of a procedure that has none
  (rule thing-rule)                     ; see `rule-of`
  (new? thing-new?)                     ; is it a procedure of which others know only this type?
                                        ; `read` if its own form can have read its text at a call
  (late? thing-late?)                   ; does its form do something before it defines this?
  (thunk thing-thunk set-thing-thunk!)  ; says what the value is now; or #f, if a macro has defined
                                        ; this, and so nobody can say it
  (text thing-text)                     ; the form that defines or uses it
  (value thing-value set-thing-value!)  ; (value), or () until that is known; or #f, if this is only
                                        ; another variable for a thing, see `use-of`
  (relied? thing-relied?))              ; does its own form mention it?  For others, see `use-of`
(define known '())
;; The forms that have been accepted and have not come to their end: (text uses names things), where
;; uses says how many times it is running, and names are those that mean something of standard Scheme
;; until the form defines them.  A form that is left by an error stays here.
(define running '())
(define relied-on '())                  ; the names of standard Scheme that checked code has used

;;; Is this program right, at this place?  Then it runs now, and `remember!` comes later, with what
;;; this gives.  used and defined: ((name . thunk) ...), and home is for `libraries`.
(define (accepted text names used defined home)
  (define things '())                   ; what it defines
  (define uses '())                     ; and what it uses of others
  (define standard '())
  (define replaced '())                 ; names of standard Scheme that it defines
  (set! libraries home)
  (parameterize ((current-output-port (current-error-port)))
    (let ((fine?
           (listen
            (lambda ()
              (let* ((found (map-in-order (lambda (u) (cons (car u) (used-thing u))) used))
                     (sc (look-at-program text (lambda ()
                                                 (see-outside! names found)
                                                 (fold with-used start found)))))
                (if (and sc (null? complaints))
                    (begin
                      (set! things (things-of sc defined text))
                      (set! uses (apply append (map (lambda (u f)
                                                       (use-of (car f) (cdr f) (cdr u) text))
                                                     used found)))
                      (set! standard (filter (lambda (x) (and (standard-here? x) (not (defined? x))))
                                             (frame-asked program-frame)))
                      (set! replaced (filter standard-until-now?
                                             (map thing-name (filter (lambda (k) (not (belief? k)))
                                                                     things))))
                      (for-each may-be-defined! things)
                      (for-each (lambda (r) (may-be-used! (append uses things) standard r text))
                                running)))))
            text)))
      (set! libraries '())
      (and fine?
           (let ((old (assq text running)))
             ;; if this form has run before, as one in a procedure can, then that is forgotten
             (set! known (append uses things
                                 (filter (lambda (k) (not (eq? text (thing-text k)))) known)))
             (set! relied-on
                   (append (filter (lambda (x) (not (memq x relied-on))) standard) relied-on))
             (set! running (cons (list text (+ 1 (if old (second old) 0)) replaced things)
                                 (filter (lambda (r) (not (eq? r old))) running)))
             things)))))
(define (defined? x) (assq x (frame-names program-frame)))
(define (standard-here? x) (and (symbol? x) (standard-name? (outside x)) #t))
(define (with-used f sc)                ; f: (name . thing)
  (with-outside (outside (car f)) (thing-type (cdr f)) (thing-rule (cdr f))
                (eq? 'type (thing-kind (cdr f))) sc))
(define (with-outside x t rule type? sc)        ; something that is there before the program begins
  (cond (type? (with-name x (cons 'type t) sc))
        ((tagged? t 'fn 'both) (with-name x (list 'standard t rule) sc))
        (else (let ((o (fresh x)))
                (or (assume (list 'is o t) (with-name x (list 'object o) sc))
                    (wrong "nothing has this type"))))))

;; What this program defines or believes.  sc: what is known in it
(define (things-of sc defined text)
  (map-in-order
   (lambda (b)                          ; (name meaning number made?), see expand.scm
     (let* ((x (car b)) (m (second b)) (e (if (macro? m) '(macro) (lookup m sc)))
            (thunk (cond ((and (symbol? x) (assq x defined)) => cdr) (else #f))))
       (define (thing kind type rule new? late? relied?)
         (make-thing (spelled x) kind type rule new? late? thunk text '() relied?))
       (define (new kind type relied?) (thing kind type #f #f #f relied?))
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
                   (definition-rule d)
                   (cond ((and (variable-text v) (definition-mentioned? d)) 'read)
                         (else (and ((kind? 'procedure) (definition-item d)) #t)))
                   (and first-that-runs (<= first-that-runs (item-number (definition-item d))))
                   (definition-mentioned? d))))
         ((standard) (thing 'belief (second e) #f #t #f #t))
         (else (new 'belief (type-of (second e) sc) #t)))))
   (frame-names program-frame)))
;; Now the form has run, and what it has defined has its value.  If it was left by an error, it never
;; gets here.
(define (remember! things names)
  (for-each (lambda (k)
              (let ((n (assq (thing-name k) names)))
                (if (and n (thing-thunk k))
                    (begin (set-thing-thunk! k (cdr n))
                           (set-thing-value! k (values-now (cdr n)))))))
            things)
  ;; The macro sees no definition that another macro writes.  If one is the last thing in the form,
  ;; then it comes after this, and what it runs can have others checked.  So this form has no end.
  (if (and (pair? things) (not (any? (lambda (k) (and (thing-late? k) (not (thing-thunk k)))) things)))
      (set! running
            (append-map (lambda (r)
                          (cond ((not (eq? (car r) (thing-text (car things)))) (list r))
                                ((= 1 (second r)) '())
                                (else (list (cons (car r) (cons (- (second r) 1) (cddr r)))))))
                        running))))
(define (values-now thunk)              ; none, if it has none yet
  (if thunk
      (call-with-current-continuation
       (lambda (k) (with-exception-handler (lambda (x) (k '())) (lambda () (list (thunk))))))
      '()))
(define (works? thunk) (equal? '(#t) (values-now thunk)))        ; see standard.scm
(define (same-value? a b)               ; in Gauche +nan.0 is not even the same as itself
  (or (eqv? a b) (and (real? a) (real? b) (not (= a a)) (not (= b b)))))

;;; (use x)
(define (used-thing u)
  (let* ((x (car u)) (now (values-now (cdr u))))
    (define (has-this-value? k)
      (let* ((variable? (or (assigned? k) (and (belief? k) (null? (thing-value k)))))
             (old (if variable? (values-now (thing-thunk k)) (thing-value k))))
        (and (pair? old) (same-value? (car now) (car old))
             (or (called-x? k) (not (simple? (car now)))))))
    (define (called-x? k) (eq? x (thing-name k)))
    (parameterize ((place (list 'use x)))
      (if (null? now) (wrong (list (code x) "has no value here")))
      (let* ((ks (filter has-this-value? known))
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
              ((every? (lambda (k) (equal? (show (thing-type k)) (show (thing-type (car ks))))) ks)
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
                  (if (eq? #t (thing-new? k)) (and (tagged? (thing-type k) 'fn 'both) (fits-in? new k))
                      (and (tagged? (thing-type k) 'num 'sym 'true 'false 'null)        ; one value
                           (equal? (thing-type k) (thing-type new))))))
    ((assigned) (and (assigned? k) (fits-in? new k) (fits-in? k new)))
    (else #f)))
(define (relies-on? k new)              ; can it be that checked code uses k, and gets the new one?
  (and (in-use? k new) (not (good-for? k new))
       ;; A form that runs once more defines all that it did, and in a procedure they are others.
       ;; But a continuation can go back to before a form, and then they are the same, and have
       ;; values: what comes first is new while the rest is still old, and something can be called.
       ;; A procedure that was read has this very text again, and all that the form uses of others is
       ;; still good for what was found in it.
       (not (and (eq? (thing-text k) (thing-text new))
                 (or (read-by-its-form? k)
                     (and (null? (thing-value k))
                          (equal? (show (thing-type k)) (show (thing-type new)))))))))
(define (read-by-its-form? k) (eq? 'read (thing-new? k)))
(define (in-use? k new)
  (and (thing-relied? k) (same-variable? k (thing-name new) (thing-thunk new))))
(define (may-be-defined! new)
  (define (from-others? k) (not (eq? (thing-text k) (thing-text new))))
  (define (used? k) (and (from-others? k) (in-use? k new)))
  (cond ((belief? new))
        ((and (memq (thing-name new) relied-on) (standard-until-now? (thing-name new)))
         (complain-about new (list "code that was checked before uses the" (code (thing-name new))
                                   "of standard Scheme here: give this one another name")))
        ((any? (lambda (k) (and (relies-on? k new) k)) known) => (lambda (k) (no-new-one! k new)))
        ;; on some systems the variable is new and empty from the moment when this form begins
        ((and (thing-late? new) (any? used? known))
         (complain-about new (list "code that was checked before uses this, and this form does"
                                   "something before it defines it again: define it first")))))
(define (standard-until-now? x) (or (standard-here? x) (and empty-at-first? (memq x empty))))
;; While one form runs, it can call something that has this one checked.  And this one cannot rely on
;; what the first one will change when it goes on.
(define (may-be-used! uses standard form text)  ; form: from `running`
  (define (not-while-it-runs! new)
    (parameterize ((place text))
      (complain (list "a typed form that has not come to its end defines" (code (thing-name new))
                      "in another way, and this one would rely on what it was")
                "if that one was stopped by an error, take another name here")))
  (if (not (eq? text (car form)))
      (for-each (lambda (new)
                  (if (and (not (belief? new))
                           (or (and (memq (thing-name new) standard) (memq (thing-name new) (third form)))
                               (any? (lambda (k) (relies-on? k new)) uses)))
                      (not-while-it-runs! new)))
                (list-ref form 3))))
(define (complain-about new . lines)
  (parameterize ((place (list (if (eq? 'macro (thing-kind new)) 'define-syntax 'define)
                              (thing-name new))))
    (apply complain lines)))
(define (no-new-one! k new)
  (complain-about new
                  (if (read-by-its-form? k)
                      (list "code that was checked before relies on what this did, and not only on its"
                            "type, because it had no type line")
                      (list "code that was checked before relies on what this was:"
                            (code (list ': (thing-name new) (show (thing-type k))))
                            (if (assigned? k) "and it is assigned" "and it is never assigned")))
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
                   ((pair? b) (and empty-at-first? (not (pair? (thing-value k)))))
                   (else (null? a)))))))
;; The form with this text uses the thing k as x.  From now on x has to stay what it is.  It can be
;; another variable than the one that was defined, after an import for example, and later the two can
;; have different values.  So it is a thing of its own.  (Types are gone when a program runs.)
(define (use-of x k thunk text)
  (if (eq? 'type (thing-kind k)) '()
      (list (make-thing x (thing-kind k) (thing-type k) (thing-rule k) (thing-new? k) #f thunk text #f #t))))
