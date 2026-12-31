;;; A program without its macros.
;;;
;;; Before anything else happens to a program, this puts in the place of each use of a macro what it
;;; stands for.  What comes out is an ordinary program that does the same.  And each variable that
;;; is not known in the whole program gets a name that nobody else has, as |x 12|.  So for the rest
;;; of the checker a name means the same wherever it stands, and `if` is always the word.
;;; Complaints leave the number out.
;;;
;;; What a name means is a macro, or how it is called in the new program.  This stands in frames:
;;; one for each form that binds names, one for each body, and one for the program.  An env is a
;;; list of them, and the first counts.
(define-record-type frame
  (new-frame names asked now last outside) frame?
  (names frame-names set-frame-names!)  ; ((name meaning number made) ...); made: the uses of macros
                                        ; that have made this definition, or #f
  (asked frame-asked set-frame-asked!)  ; the names that somebody has asked for, and that were not
                                        ; there yet; or #f, if no more names will come
  (now frame-now set-frame-now!)        ; the number of the form that we are in
  (last frame-last set-frame-last!)     ; in a body: `expression`, if that was the last thing,
                                        ; `nothing` for a (begin) after it, and #f before both
  (outside frame-outside set-frame-outside!))   ; of a program: what a name means that it does not
                                        ; define.  Of other frames #f
(define (make-frame names asked now last) (new-frame names asked now last #f))
(define forms-seen 0)
(define (own-name x)
  (string->symbol (string-append (symbol->string (spelled x)) " " (number->string (next-number!)))))
(define (without-number x)              ; the name x, as it was written
  (let next ((l (reverse (string->list (symbol->string x)))))
    (cond ((null? l) x) ((char<=? #\0 (car l) #\9) (next (cdr l)))
          ((char=? #\space (car l)) (string->symbol (list->string (reverse (cdr l)))))
          (else x))))
;; What a name means that the program does not define: itself, unless the program stands in a `typed`
;; form, see known.scm, or in a file, see imports.scm.  These are for one program.
(define (outside x) ((frame-outside program-frame) x))
(define (set-outside! f) (set-frame-outside! program-frame f))
(define reserved '())                   ; ((name . line) ...): it cannot be defined, and the line why
(define hidden '())                     ; the names that are standard elsewhere, and not here
(define called '())                     ; ((standard name . its name here) ...), where they differ
(define program-frame #f)
;; A name from a template that nothing has bound since means what its old name means where the macro
;; stands.  But if this old name comes from a template too, so if a macro has made the macro, then
;; Gauche looks for it where the macro is used.
(define (meaning x env)
  (let ((m (look-up x env #f)))
    (if (and (alias? x) (alias? (alias-name x)) (not (eq? m (look-up x env #t))))
        (wrong (list "a macro that comes from a macro mentions" (code x) "and where it is used there is"
                     "another" (code x) "that Gauche takes for it")))
    m))
(define (look-up x env as-gauche?)
  (let next ((frames env))
    (let ((f (car frames)))
      (cond ((assq x (frame-names f))
             => (lambda (b)
                  ;; In a body it is what the body defines, also before that.  But not in a (begin)
                  ;; at the top; and a typed form that exports something, when it runs, takes its
                  ;; forms one after the other too.
                  (if (and (or (null? (cdr frames)) (behind? frames)) (> (third b) (frame-now f))
                           (or (macro? (second b)) (names-macro? x (cdr frames))))
                      (wrong (list "the systems do not agree what" (code x) "is before its definition")))
                  (second b)))
            (else
             (ask! x f)
             (cond ((pair? (cdr frames)) (next (cdr frames)))
                   ((not (alias? x)) ((frame-outside f) x))
                   ((and as-gauche? (alias? (alias-name x))) (look-up (alias-name x) env #t))
                   (else (look-up (alias-name x) (alias-env x) as-gauche?))))))))
(define (names-macro? x env)            ; here, or anywhere further out?  It does not count as asking
  (if (null? env)
      (and (alias? x) (names-macro? (alias-name x) (alias-env x)))
      (let ((b (assq x (frame-names (car env)))))
        (or (and b (macro? (second b))) (names-macro? x (cdr env))))))
(define (ask! x f)
  (if (and (frame-asked f) (not (memq x (frame-asked f))))
      (begin
        (if (not (eq? (spelled x) (without-number (spelled x))))
            (wrong "a name that ends in a space and a number is for the checker itself"))
        (set-frame-asked! f (cons x (frame-asked f))))))
;; The names that stand for two variables in this form, see `told-apart` in known.scm.  A definition at the top,
;; or a (use x), is known to others by its name, so there it has to be one.
(define two-in-one '())
(define one-outside '())
(define (not-two! x from-outside?)
  (if (and (memq (spelled x) two-in-one) (not (and from-outside? (memq (spelled x) one-outside))))
      (wrong (list "a macro has written this form, and" (code x) "stands for two variables in it")
             "give one of them another name")))
;; Something is defined here: x is the macro m, or if that is #f a variable.
(define (define! x m env)
  (let* ((f (car env)) (global? (and (null? (cdr env)) (symbol? x)))
         (new (or m (if global? (outside x) (own-name x))))
         ;; Is x a variable of the form too whose body this is?
         (of-this-form? (and (pair? (cdr env)) (not (frame-asked (cadr env)))
                             (assq x (frame-names (cadr env))))))
    (if (and (memq x believed-here) (assq x (frame-names f)))
        (begin (set! believed-here (filter (lambda (y) (not (eq? x y))) believed-here))
               (set-frame-names! f (filter (lambda (b) (not (eq? x (car b)))) (frame-names f)))))
    (if (assq x (frame-names f)) (wrong (list (code x) "is defined twice")))
    (if (memq (spelled x) all-words)
        (wrong (list (code x) "is a word of the language, and cannot be defined")))
    ;; If a template defines it, chibi changes the other one too, also at the top of a program, and
    ;; also if there is a variable of that name between the two.  But not if that is a variable of
    ;; the form whose body this is: chibi has both in one place.
    (if (and m (alias? x) (not of-this-form?) (names-macro? x env))
        (wrong (list "outside there is a macro" (code x) "too, and with both of them the systems do"
                     "not agree: give this one another name")))
    (if (null? (cdr env)) (not-two! x (eq? 'believe (head (place) env))))
    (if global? (cond ((assq x reserved) => (lambda (l) (set! called '()) (wrong (cdr l))))))
    (if (and (memq x (frame-asked f)) (or m (not global?)))
        (wrong (list (code x) "is used before this, and there it is something else")))
    (if (and global? (not m)) (ask! x f))
    (set! hidden (filter (lambda (h) (not (eq? h new))) hidden))
    (set-frame-names! f (cons (list x new forms-seen (and (pair? (uses)) (uses))) (frame-names f)))))
;; A file of types can believe something of a procedure that the library itself defines, further down.
(define believed-here '())
;; If the name comes from a template, then it is a new one for `define!`.  But nothing is defined by this when
;; the program runs: the macro means what has this name where it stands.  So that may be no variable that is
;; defined here, also further down, and none that comes from another form.
(define believed-by-macros '())         ; ((name place uses) ...)
(define believed-in-libraries '())      ; the same as `believed-behind`, for all that have been looked at
(define (not-believed-and-defined! b)
  (define (known-as x env)              ; (name meaning ...) of what defines it where the macro stands, or one of `reserved`
    (or (any? (lambda (f) (assq x (frame-names f))) env)
        (if (alias? x) (known-as (alias-name x) (alias-env x)) (assq x reserved))))
  (define (imported-there? x env)       ; by the library of the macro, from one that has been checked
    (let ((f (last env)))
      (and (not (eq? f program-frame)) (not (standard-name? x))
           (let ((m ((frame-outside f) x))) (not (or (eq? m x) (memq m unchecked)))))))
  (let* ((x (first b)) (k (known-as (alias-name x) (alias-env x))))
    (parameterize ((place (second b)) (uses (third b)))
      (cond ((memq k reserved) (complain (cdr k)))
            ((and (not k) (imported-there? (alias-name x) (alias-env x)))
             (complain (list "a macro of a library believes something of" (code x) "here, and that comes from a library"
                             "that has been checked: what it is, is known")))
            ((and k (not (memq (second k) believed-behind)) (not (memq (second k) believed-in-libraries)))
             (complain (list (code x) "is defined twice") "a macro believes something of it, and this program defines it"))))))
(define (mixed-up? xs)                  ; are two of these names written alike, but not the same?
  (and (any? alias? xs)
       (any? (lambda (x)
               (any? (lambda (y) (and (eq? (spelled x) (spelled y)) (not (eq? x y)))) xs))
             xs)))
(define (bind xs env)                   ; new variables, for what is inside of a form
  (different! xs)
  (for-each (lambda (x)
              (if (char=? #\: (string-ref (string-append (symbol->string (spelled x)) " ") 0))
                  (wrong (list "a variable of a procedure cannot begin with a colon, as" (code x)
                               "does: Gauche has words that look like this"))))
            xs)
  (cons (make-frame (map-in-order (lambda (x) (list x (own-name x) 0 #f)) xs) #f 0 #f) env))
(define (as-variable x env)            ; how the variable x is called in the new program
  (let ((m (meaning x env)))
    (cond ((macro? m) (wrong (list (code x) "is a macro, and not a value")))
          ((memq m all-words) (wrong (list (code x) "is a word of the language, and not a value")))
          (else m))))
(define (new-names formals env)
  (cond ((null? formals) '())
        ((pair? formals) (cons (new-names (car formals) env) (new-names (cdr formals) env)))
        (else (as-variable formals env))))
(define (means? x word env) (and (identifier? x) (eq? word (meaning x env))))
(define (head e env) (and (pair? e) (identifier? (car e)) (meaning (car e) env)))

;;; Complaints show what somebody has written.  So for all that comes out of a macro it is known
;;; from what form it comes, and by which uses of macros: ((new form use ...) ...), the last use
;;; first.
(define origins '())
(define (noted form new)
  (if (or (pair? (uses)) (pair? places)) (set! origins (cons (cons new (cons form (uses))) origins)))
  new)
(define (as-it-was new) (let ((o (assq new origins))) (if o (second o) new)))

;;; (expand e env) is the expression e without macros.
(define (expand e env)
  (cond ((identifier? e) (as-variable e env))
        ((null? e) (wrong "() is no expression; the empty list is written '()"))
        ((not (pair? e))
         (if (and (vector? e) (not (equal? e (as-data e))))
             (wrong (list "a macro makes this vector.  Then it needs a ' before it:" (code e))))
         e)
        (else
         (parameterize ((place e))
           (let ((m (head e env)))
             (cond ((macro? m)
                    (parameterize ((uses (cons e (uses)))) (expand (expansion e m env) env)))
                   ((or (hidden-word? m) (nobody-knows? m)) (unknown! m))
                   ((in-its-place m e env)
                    => (lambda (new)
                         (if (eq? m 'include) (wrong no-value-in-chibi))
                         (if (list? (car new))
                             (wrong "a typed form with (export ...) defines something, and has no value"))
                         (if (null? (cdr new)) (wrong "there is nothing in this, and so no value"))
                         (noted e (cons 'begin (each (cdr new) env)))))
                   ((and m (assq m expanders))
                    => (lambda (l)
                         (well-formed! m e)
                         (let ((new ((second l) (cdr e) env)))
                           (case m
                             ((do) (car new))
                             ((letrec letrec*) (instead e (cons 'let new)))
                             (else (noted e (cons m new)))))))
                   ((and (eq? m 'syntax-error) (list? e) (pair? (cdr e)))
                    (wrong (map (lambda (x) (if (string? x) x (code x))) (cdr e))))
                   ((and m (assq m definers))
                    (well-formed! m e)
                    (wrong (list "definitions and type lines stand at the start of a body, or at"
                                 "the top of a program")))
                   ((memq m parts-of-forms) (wrong (list (code m) "belongs into another form")))
                   ((memq m words-for-later)
                    (wrong (cons (code m)
                                 (cond ((memq m '(define-library import))
                                        '("belongs to the beginning of a file"))
                                       ((memq m '(include cond-expand))
                                        '("is a word that I know in files only, see check-files"))
                                       (else
                                        '("is a word of the language that I do not know yet"))))))
                   ((not (list? e))
                    (wrong "a call is a list, and this ends with a dot and something else"))
                   (else (noted e (each e env)))))))))
(define (each es env) (map-in-order (lambda (e) (expand e env)) es))
;; Of all but the last one nobody wants the value, so a cond-expand can stand there for nothing.
(define (in-a-row es env)
  (define (nothing? e)
    (parameterize ((place e))
      (and (eq? 'cond-expand (head e env)) (assq 'cond-expand finders)
           (null? (cdr (in-its-place 'cond-expand e env))))))
  (cond ((null? es) '()) ((null? (cdr es)) (each es env))
        ((nothing? (car es)) (in-a-row (cdr es) env))
        (else (let ((new (expand (car es) env))) (cons new (in-a-row (cdr es) env))))))
;; What comes after the word.  Each of these gets the rest of the form, and gives the new one.
(define expanders
  (append
   (map (lambda (word) (list word each))
        '(if and or delay delay-force))
   (list
    (list 'begin in-a-row)
    (list 'when (lambda (l env) (let ((test (expand (car l) env))) (cons test (in-a-row (cdr l) env)))))
    (list 'unless (lambda (l env) (let ((test (expand (car l) env))) (cons test (in-a-row (cdr l) env)))))
    (list 'quote (lambda (l env) (quoted l env)))
    (list 'quasiquote (lambda (l env) (list (expand-template (first l) 1 env))))
    (list 'set! (lambda (l env)
                  (let ((x (as-variable (first l) env)))
                    (set! assigned (cons x assigned))
                    (cons x (each (cdr l) env)))))
    (list 'lambda (lambda (l env) (expand-clause l env)))
    (list 'case-lambda
          (lambda (l env) (map-in-order (lambda (c) (expand-clause c env)) l)))
    (list 'let (lambda (l env)
                 (if (identifier? (first l)) (expand-named-let l env) (expand-together l env))))
    (list 'do (lambda (l env) (expand-do l env)))
    (list 'letrec (lambda (l env) (expand-letrec l env #t)))
    (list 'letrec* (lambda (l env) (expand-letrec l env #f)))
    (list 'let-values (lambda (l env) (expand-together l env)))
    (list 'let* (lambda (l env) (expand-one-by-one l env)))
    (list 'let*-values (lambda (l env) (expand-one-by-one l env)))
    (list 'cond (lambda (l env) (expand-clauses l expand env)))
    (list 'case
          (lambda (l env)
            (define (data d env)
              (if (list? d) (quoted d env) (wrong "a clause of case begins with a list of data")))
            (cons (expand (first l) env) (expand-clauses (cdr l) data env))))
    (list 'guard                        ; (guard (x clause ...) form ...)
          (lambda (l env)
            (if (eq? 'else (spelled (car (first l))))   ; in Gauche and Chez it is the word (#1465)
                (wrong (list "the systems do not agree what" (code 'else)
                             "is in this form: give it another name")))
            (let ((inside (bind (list (car (first l))) env)))
              (cons (cons (as-variable (car (first l)) inside)
                          (expand-clauses (cdr (first l)) expand inside))
                    (expand-body (cdr l) env)))))
    (list 'parameterize
          (lambda (l env)
            (let* ((new (map-in-order (lambda (b) (each b env)) (first l))) (f (make-frame '() '() 0 #f))
                   (body (expand-body-in f (cdr l) env)))
              (if (and (null? new) (pair? (frame-names f))) ; Patina then defines it for what is around
                  (wrong "a parameterize without parameters is no body in Patina: write (let () ...)"))
              (cons new body))))
    (list 'ann (lambda (l env) (list (expand (first l) env) (as-type (second l) env))))
    (list 'trust (lambda (l env)
                   (believed!) (list (expand (first l) env) (as-type (second l) env)))))))
;; For the summary of a file: ((form use ...) ...) for each `trust` and `believe`, the last one first.
(define only-believed '())
(define (believed!) (set! only-believed (cons (cons (place) (uses)) only-believed)))
(define (quoted x env)                  ; the datum x
  (define (check! x)
    (cond ((pair? x) (check! (car x)) (check! (cdr x)))
          ((vector? x) (check! (vector->list x)))
          ((made-for-all x env)
           (wrong (list "a macro makes a variable" (code x) "at the top of the program: in Gauche"
                        "this symbol is not" (code x) "then")))))
  (check! x) (as-data x))
;; If a macro defines the name x for the whole program: ((name meaning ...).  The x here can come
;; from another macro, that this one has made.
(define (made-for-all x env)
  (and (alias? x)
       (or (assq x (frame-names (last env))) (made-for-all (alias-name x) env))))
(define (expand-clause c env)           ; of a lambda: (formals form ...)
  (let ((inside (bind (names-of (car c)) env)))
    (cons (new-names (car c) inside) (expand-body (cdr c) inside))))
(define (expand-together l env)         ; ((names e) ...) form ..., and in no e they are known
  (let* ((bs (first l)) (es (each (map second bs) env))
         (inside (bind (append-map (lambda (b) (names-of (first b))) bs) env)))
    (cons (map (lambda (b e) (list (new-names (first b) inside) e)) bs es)
          (expand-body (cdr l) inside))))
;; name ((x start) ...) form ...
(define (expand-named-let l env)
  (different! (cons (first l) (map first (second l))))          ; chibi calls the loop then
  (let* ((bs (second l)) (starts (each (map second bs) env)) (around (bind (list (first l)) env))
         (inside (bind (map first bs) around)))
    (cons (as-variable (first l) around)
          (cons (map (lambda (b e) (list (as-variable (first b) inside) e)) bs starts)
                (expand-body (cddr l) inside)))))
;; What stands for a do or a letrec consists of ordinary forms.  Complaints about these show the form
;; that is in the program.
(define (instead form new) (set! origins (cons (cons new (cons form (uses))) origins)) new)
;; ((x start step) ...) (test value ...) form ...   That is a named let.
(define (expand-do l env)
  (let* ((bs (first l)) (end (second l)) (inside (bind (map first bs) env)) (loop (own-name 'do)))
    (define (new . form) (instead (place) form))
    (define (step b) (if (null? (cddr b)) (first b) (third b)))
    (define starts (each (map second bs) env))
    (define test (expand (first end) inside))
    (define values (each (cdr end) inside))
    (define forms (each (cddr l) inside))
    (define steps (each (map step bs) inside))
    (list (new 'let loop (map (lambda (b e) (list (as-variable (first b) inside) e)) bs starts)
               (new 'if test (if (null? values) (new 'if #f #f) (apply new 'begin values))
                    (apply new 'begin (append forms (list (apply new loop steps)))))))))
;; ((x e) ...) form ...   Those are definitions at the start of a body.  If it is no letrec*, then
;; nobody knows which e comes first.
;;
;; In Patina and chibi the variables and what the body defines are in one body.  So if the body defines
;; n, then this is the n that the expressions before it see, and in Scheme it is not.
(define (expand-letrec l env together?)
  (define (procedure? e)                ; with a type around it or not
    (memq (car (if (and (eq? 'ann (car e)) (pair? (second e))) (second e) e)) '(lambda case-lambda)))
  (let* ((bs (first l)) (inside (bind (map first bs) env)) (es (each (map second bs) inside))
         (xs (map (lambda (b) (as-variable (first b) inside)) bs)))
    (if together?
        (for-each (lambda (e)
                    (let ((x (any? (lambda (x) (and (mentions? x e) x)) xs)))
                      (if (and x (not (procedure? e)))
                          (wrong (list (code x) "may have no value yet when" (code e)
                                       "is computed: write letrec* if they come in this order")))))
                  (map (lambda (e) (if (pair? e) e (list e))) es)))
    (cons '() (append (map (lambda (x e b) (instead b (list 'define x e))) xs es bs)
                      (let* ((f (make-frame '() '() 0 #f)) (body (expand-body-in f (cdr l) inside)))
                        (for-each (lambda (b)
                                    (let ((x (spelled (car b))))
                                      (if (or (any? (lambda (y) (eq? x (spelled y))) (map first bs))
                                              (written-in? x (map second bs)) (written-in? x es))
                                          (wrong (list "the body defines a" (code x) "and there is one before it, too:"
                                                       "Patina and chibi take them for one"
                                                       "put what comes after the variables into (let () ...)")))))
                                  (frame-names f))
                        body)))))
(define (written-in? x e)               ; x is a name without its number
  (cond ((pair? e) (or (written-in? x (car e)) (written-in? x (cdr e))))
        ((identifier? e) (eq? x (without-number (spelled e))))
        ((vector? e) (written-in? x (vector->list e)))
        (else #f)))
(define (expand-one-by-one l env)       ; each e knows the names before it
  (let next ((bs (first l)) (env env) (done '()))
    (if (null? bs) (cons (reverse done) (expand-body (cdr l) env))
        (let* ((b (car bs)) (e (expand (second b) env)) (inside (bind (names-of (first b)) env)))
          (next (cdr bs) inside (cons (list (new-names (first b) inside) e) done))))))
(define (expand-clauses cs test env)    ; of a cond, a case or a guard; test is for how they begin
  (let next ((cs cs) (done '()))
    (if (null? cs) (reverse done)
        (let* ((c (car cs)) (else? (means? (car c) 'else env))
               (start (if else? 'else (test (car c) env)))
               (arrow? (and (pair? (cdr c)) (means? (second c) '=> env))))
          (if (and else? (or (pair? (cdr cs)) (null? (cdr c))))
              (wrong "else needs something to do, and it comes last"))
          (if (and arrow? (not (= 3 (length c)))) (wrong "after => comes one procedure"))
          (if (and arrow? else? (eq? test expand)) (wrong "only in a case can => come after else"))
          (next (cdr cs)
                (cons (cons start (if arrow? (list '=> (expand (third c) env)) (each (cdr c) env)))
                      done))))))
(define words-of-templates '(unquote unquote-splicing quasiquote))
(define (expand-template d depth env)   ; the text after a `
  (define (word-of x)                   ; does a form begin with x, that has a word here?
    (let ((word (and (identifier? x) (memq (spelled x) words-of-templates) (spelled x))))
      (cond ((and word (not (means? x word env)))
             (wrong (list "the systems do not agree what" (code word)
                          "does in a template when it means something else here")))
            ((and (identifier? x) (not word)
                  (any? (lambda (word) (and (means? x word env) word)) words-of-templates))
             => (lambda (word)
                  (wrong (list "the systems do not agree what" (code word)
                               "does in a template under another name")))))
      word))
  (define (go d depth in-list?)         ; in-list?: is d an element of a list?
    (let ((word (and (pair? d) (word-of (car d)))))
      (cond ((vector? d)
             (if (any? (lambda (x) (memq (spelled x) words-of-templates)) (vector->list d))
                 (wrong (list "the systems do not agree what such a word does as an element of a"
                              "vector")))
             (list->vector (go (vector->list d) depth #f)))
            ((not (pair? d)) (quoted d env))
            ((not word)
             (let ((next-word (and (pair? (cdr d)) (word-of (cadr d)))))
               (if (or (eq? next-word 'quasiquote)
                       (and (eq? next-word 'unquote-splicing) (> depth 1)))
                   (wrong (list "if one template is in another one, the systems do not agree what"
                                "` and ,@ mean after a dot")))
               (let ((first-one (go (car d) depth #t))) (cons first-one (go (cdr d) depth #f)))))
            ((not (and (list? d) (= 2 (length d))))
             (wrong (list (code d) "is not right: it takes one expression")))
            ((and (alias? (car d)) (or (eq? word 'quasiquote) (> depth 1)))
             (wrong (list "if a macro makes one template in another one, the systems do not agree"
                          "what comes out")))
            ((eq? word 'quasiquote) (list word (go (second d) (+ depth 1) #f)))
            ((> depth 1) (list word (go (second d) (- depth 1) #f)))
            ((or in-list? (eq? word 'unquote)) (list word (expand (second d) env)))
            (else (wrong ",@ belongs into a list")))))
  (go d depth #f))
;; Types are no code.  But a template can bring in the name of a record type, and a condition can
;; mention variables.  bound: the names that mean something in this type alone.
(define (as-type t env) (type-with '() t env))
(define (as-type-for letters t env)     ; in t, or a list of types, these letters stand for some type
  (let ((l (as-data letters))) (no-types! l env) (type-with (if (list? l) l '()) t env)))
(define (type-with bound t env)
  (define (part t) (type-with bound t env))
  (define (each f t) (if (pair? t) (cons (f (car t)) (each f (cdr t))) (if (null? t) t (f t))))
  (define (item? t)                     ; (x : A), or (x : A where test ...)
    (and (pair? t) (identifier? (car t)) (pair? (cdr t)) (eq? ': (spelled (second t)))))
  (define (test bound)
    (lambda (t)
      (cond ((pair? t) (if (eq? 'quote (spelled (car t))) (as-data t) (each (test bound) t)))
            ((not (identifier? t)) (as-data t))
            ((memq (spelled t) bound) (spelled t))
            (else (let ((m (meaning t env)))
                    (if (macro? m) (wrong (list (code t) "is a macro, and not a value")))
                    (note-asked! m)
                    m)))))
  (define (procedure ts bound)          ; each parameter can be mentioned by all that is after it
    (if (not (pair? ts)) (as-data ts)
        (let ((new (type-with bound (car ts) env)))
          (if (item? (car ts)) (own-letters! (list (caar ts)) (cdr ts)))
          (cons new (procedure (cdr ts) (if (item? (car ts)) (cons (spelled (caar ts)) bound) bound))))))
  (cond ((and (pair? t) (eq? 'quote (spelled (car t)))) (as-data t))
        ((and (pair? t) (eq? 'All (spelled (car t))) (pair? (cdr t)))
         (own-letters! (second t) (cddr t))
         (let ((l (as-data (second t))))
           (no-types! l env)
           (cons 'All (cons l (each (lambda (t) (type-with (if (list? l) (append l bound) bound) t env))
                                    (cddr t))))))
        ((item? t)
         (own-letters! (list (car t)) (cdr t))
         (let ((x (spelled (car t))) (l (cddr t)))
           (cons x (cons ': (if (and (pair? l) (pair? (cdr l)) (eq? 'where (spelled (second l))))
                                (cons (part (car l)) (cons 'where (each (test (cons x bound)) (cddr l))))
                                (each part l))))))
        ((and (pair? t) (eq? '-> (spelled (car t)))) (cons '-> (procedure (cdr t) bound)))
        ((pair? t) (each part t))
        ((and (identifier? t) (memq (spelled t) bound)) (spelled t))
        ((and (symbol? t) (in-a-definition?) (assq t standard-types) (hidden-behind? t env))
         (only-the-standard! t)
         t)
        ((or (made-for-all t env) (made-behind t env))
         => (lambda (b)
              (if (macro? (second b)) (wrong (list (code t) "is a macro, and not a type")))
              (second b)))
        ((alias? t)                     ; it means what it means where the macro stands
         (let ((m (meaning t env)) (x (spelled t)))
           (cond ((standard-name? m) x)
                 ((and (in-a-definition?) (assq x standard-types)
                       (any? (lambda (v) (eq? m (cdr v))) private-variables))
                  (only-the-standard! x)
                  x)
                 ((not (memq m nothing-there)) m)
                 ((or (memq x words-in-types) (assq x standard-types)) x)
                 (else (wrong (list "a macro has the type" (code x) "in its template, and the library"
                                    "of the macro defines no such type"))))))
        ;; a name that is hidden here can be the name of a type of this program
        ((and (symbol? t) (not (memq t '(* :))))
         (let ((m (outside t))) (if (standard-name? m) t m)))
        (else (as-data t))))
(define (made-behind t env)             ; by a form that exports something, see `prepare-behind`
  (and (symbol? t)
       (any? (lambda (f)
               (let ((b (assq t (frame-names f))))
                 (and b (or (memq (second b) types-behind)
                            (and (eq? 'behind (frame-outside f)) (not (memq t words-in-types))))
                      b)))
             env)))
;; In the definition of a type nothing but another type hides one of the standard.  But if the program has a type
;; of this name itself, then the name stands for that one here, and when the form runs it does not.
(define in-a-definition? (make-parameter #f))
(define only-standard '())              ; the names of types for which this was so
(define (hidden-behind? t env)          ; by a variable or a macro
  (let ((b (made-behind t env))) (and b (not (memq (second b) types-behind)))))
(define (only-the-standard! x)
  (set! only-standard (cons x only-standard))
  (not-both! x))
(define (note-type! x)                  ; x: as others know it
  (set! types-behind (cons x types-behind))
  (not-both! x))
(define (not-both! x)
  (if (and (memq x only-standard) (memq x types-behind))
      (wrong (list "a typed form defines" (code x) "for itself and means the standard type of this name, and"
                   "the program has a type" (code x) "too")
             "give one of them another name")))
(define (no-types! letters env)         ; of these, see `with-variables`
  (for-each (lambda (x)
              (let ((b (made-behind x env)))
                (if (and b (memq (second b) types-behind))
                    (wrong (list "this is a type already, so the variable needs another name:" (code x))))))
            (if (list? letters) letters '())))
(define words-in-types '(U List Values -> case-> All * : / where))
(define (own-letters! letters t)        ; the A of a template is not the A that somebody gives it
  (for-each (lambda (x)
              (if (any? (lambda (y) (and (eq? (spelled x) (spelled y)) (not (eq? x y)))) (written-names t))
                  (wrong (list "a macro has a" (code x) "of its own in this type, and gets another"
                               "one: call it something else"))))
            (names-of letters)))
(define (written-names t)
  (cond ((pair? t) (append (written-names (car t)) (written-names (cdr t))))
        ((identifier? t) (list t)) (else '())))

;;; A body, or a program.  First `prepare` finds out what a form defines.  It gives a thunk that
;;; makes the new form: in a body, this happens when the names of the whole body are known.
(define (expand-body forms env) (expand-body-in (make-frame '() '() 0 #f) forms env))
(define (expand-body-in f forms env)    ; afterwards f has the names that it defines
  (let* ((env (cons f env))
         (thunks (map-in-order (lambda (form) (prepare form env)) forms)))
    ;; Gauche passes over a (begin) at the end, so that the value is that of the expression before
    ;; it.  In Patina and chibi nobody knows what comes out then.
    (if (not (eq? 'expression (frame-last f))) (wrong "a body ends with an expression"))
    (set-frame-asked! f #f)
    (map-in-order (lambda (thunk) (thunk)) thunks)))
(define runs-in-a-body? #f)              ; does this program, because it exports something?
(define (prepare form env)
  (define here (if (pair? form) form (place)))  ; only lists have a place in a file
  (set! forms-seen (+ forms-seen 1))
  (let ((f (car env)) (n forms-seen) (from (uses)) (in-body? (and (pair? (cdr env)) (not (behind? env)))))
    (define (later thunk)
      (lambda () (set-frame-now! f n) (parameterize ((place here) (uses from)) (thunk))))
    (set-frame-now! f n)
    (parameterize ((place here))
      (let ((m (head form env)))
        (cond ((macro? m)
               (parameterize ((uses (cons form from))) (prepare (expansion form m env) env)))
              ((hidden-word? m) (unknown! m))
              ((or (in-its-place m form env) (and (eq? m 'begin) (list? form) form))
               => (lambda (new)
                    (if (list? (car new)) (prepare-behind (car new) (cdr new) form env later)
                        (begin
                          (if (and (null? (cdr new)) (frame-last f)) (set-frame-last! f 'nothing))
                          (let ((thunks (map-in-order (lambda (form) (prepare form env)) (cdr new))))
                            (if (and in-body? (eq? m 'include) (eq? 'expression (frame-last f)))
                                (wrong no-value-in-chibi))
                            (later (lambda ()
                                     (noted form (cons 'begin (map-in-order (lambda (thunk) (thunk)) thunks))))))))))
              ((and m (assq m definers))
               => (lambda (l)
                    (well-formed! m form)
                    (if (and in-body? (memq m '(define-type define-record-type believe define-lemma)))
                        (wrong "this stands at the top of a program, and not in a body"))
                    (if (and (or in-body? runs-in-a-body? (behind? env)) (frame-last f))
                        (wrong (if in-body?
                                   (list "in a body the definitions come first: put this and what comes"
                                         "after it into (let () ...)")
                                   (list "with (export ...) all of this stands in a body, and there the"
                                         "definitions come first: put the expressions behind them"))))
                    (let ((thunk ((second l) (cdr form) env)))
                      (later (lambda () (noted form (thunk)))))))
              (else (set-frame-last! f 'expression) (later (lambda () (expand form env)))))))))
;; In a file: (typed (export name ...) form ...).  The forms stand in a body, so they have a frame of
;; their own, and others get the names when the form has come to its end: then there is a
;; (define name name) for each, and the first is another variable than the second.
(define guarded-in-files '())           ; ((name form its variable in the body) ...)
(define (behind? env) (eq? 'behind (frame-outside (car env))))
(define (prepare-behind exports forms form env later)
  (define f (car env))
  (define inner (new-frame '() '() (frame-now f) #f 'behind))
  (define (say-that-it-is-hidden! x)
    (if (not (assq x not-known))
        (set! not-known (cons (list x "the typed form that defines it does not export it") not-known))))
  (if (pair? (cdr env))
      (wrong "a typed form with (export ...) stands at the top of a file, not in a body"))
  (if (not (every? identifier? exports)) (wrong "only names can be exported"))
  (different! exports)
  (let* ((n (frame-now f))
         (thunks (map-in-order (lambda (form) (prepare form (cons inner env))) forms))
         (mine (map (lambda (x)
                      (let ((b (assq x (frame-names inner))))
                        (cond ((or (not b) (memq (second b) believed-behind))
                               (wrong (list (code x) "is not defined here")))
                              ((macro? (second b))
                               (wrong "a macro is known only in the typed form that defines it")))
                        (define! x (and (memq (second b) types-behind) (second b)) env)
                        (list x form (second b))))
                    exports)))
    ;; it is about the outside, so if that is this file, then there is nothing to believe
    (for-each (lambda (b)
                (if (memq (second b) believed-behind)
                    (let ((line (list (code (car b)) "is defined twice")) (o (assq (car b) (frame-names f))))
                      (if (and o (not (memq (second o) believed-behind)))
                          (wrong line)
                          (reserve! (car b) line)))))
              (frame-names inner))
    (for-each (lambda (b)
                (if (and (symbol? (car b)) (symbol? (second b)) (not (memq (second b) types-behind)))
                    (set! private-variables (cons (cons (car b) (second b)) private-variables)))
                (if (symbol? (second b))    ; made: has a macro done it that stands in this form?
                    (let ((made (not (eq? (or (fourth b) '()) (uses)))))
                      (set-frame-names! f (cons (list (second b) (second b) (third b) made) (frame-names f)))))
                (if (and (symbol? (car b)) (not (memq (car b) exports))) (say-that-it-is-hidden! (car b))))
              (frame-names inner))
    (set! guarded-in-files (append mine guarded-in-files))
    (later
     (lambda ()
       (let* ((new (map-in-order (lambda (thunk) (thunk)) thunks))
              (lines (lines-in new)))
         (define (others-get l)
           (let ((x (as-variable (car l) env)) (inside (third l)))
             (if (eq? x inside) '()
                 (append (map (lambda (line) (noted (as-it-was line) (cons ': (cons x (cddr line)))))
                              (filter (lambda (line) (eq? inside (second line))) lines))
                         (list (noted form (list 'define x inside)))))))
         (noted form (cons 'begin (append new (append-map others-get mine)))))))))
(define (lines-in forms)                ; the type lines
  (append-map (lambda (form)
                (cond ((not (pair? form)) '()) ((eq? 'begin (car form)) (lines-in (cdr form)))
                      ((eq? ': (car form)) (list form)) (else '())))
              forms))
(define private-variables '())          ; ((name . its variable in the body) ...), see `look-as`
(define (private-variables-of name)
  (map cdr (filter (lambda (v) (eq? name (car v))) private-variables)))
(define types-behind '())               ; what names in such a form mean: those of types,
(define believed-behind '())            ; and those of which it only believes something
;; What comes after the word, again.  Each of these defines its names, and gives a thunk.
(define definers
  (list
   (list 'define
         (lambda (l env)
           (let* ((procedure? (pair? (first l))) (x (if procedure? (car (first l)) (first l))))
             (define! x #f env)
             (for-name x env
               (lambda ()
                 (if (not procedure?) (list 'define (as-variable x env) (expand (second l) env))
                     (let ((c (expand-clause (cons (cdr (first l)) (cdr l)) env)))
                       (cons 'define (cons (cons (as-variable x env) (car c)) (cdr c))))))))))
   (list 'define-values
         (lambda (l env)
           (define-all! (names-of (first l)) env)
           (lambda () (list 'define-values (new-names (first l) env) (expand (second l) env)))))
   (list ': (lambda (l env)
              (lambda () (list ': (as-variable (first l) env) (as-type (second l) env)))))
   (list 'believe                       ; a procedure of standard Scheme can be believed to be
         (lambda (l env)                ; something else, and then it gets a number
           (let ((x (first l)))
             (believed!)
             (if (or (standard-name? x) (memq (outside x) unchecked))   ; this can be imported
                 (set! reserved (filter (lambda (r) (not (eq? x (car r)))) reserved)))
             (define! x (and (assq (spelled x) standard-procedures) (own-name x)) env)
             (set! believed-behind (cons (just-defined x env) believed-behind))
             (if (alias? x) (set! believed-by-macros (cons (list x (place) (uses)) believed-by-macros)))
             (if (and (null? (uses)) (null? two-in-one) (alias? (car (place)))) (set! believed-here (cons x believed-here)))
             (lambda ()
               (let ((new (list 'believe (as-variable x env) (as-type (second l) env))))
                 (if (null? (cddr l)) new
                     (let ((form (append new (list 'by (as-data (fourth l))))))
                       (to-compute! (second form) form (last form) env) form)))))))
   (list 'define-lemma                  ; its type means nothing of this program, see lemmas.scm
         (lambda (l env)
           (believed!) (define! (first l) #f env)
           (lambda ()
             (list 'define-lemma (as-variable (first l) env) (as-data (second l)) 'by (as-data (fourth l))))))
   (list 'define-type
         (lambda (l env)
           (let* ((head (first l)) (x (if (pair? head) (car head) head)))
             (define! x #f env)
             (note-type! (just-defined x env))
             (if (pair? head) (own-letters! (cdr head) (cdr l)))
             (lambda ()
               (let ((x (as-variable x env)))
                 (parameterize ((in-a-definition? #t))
                   (cons 'define-type
                         (if (pair? head)
                             (cons (cons x (as-data (cdr head))) (as-type-for (cdr head) (cdr l) env))
                             (cons x (as-type (cdr l) env))))))))))
   (list 'define-record-type            ; name (maker field ...) test (field reader modifier) ...
         (lambda (l env)
           (let ((maker (second l)) (fields (list-tail l 3)))
             (if (mixed-up? (append (cdr maker) (map car fields)))
                 (wrong "a macro makes two fields here that have one name: chibi mixes them up"))
             (define-all! (append (list (first l) (car maker) (third l)) (append-map cdr fields))
                          env)
             (note-type! (just-defined (first l) env))
             (lambda ()
               (append (list 'define-record-type (as-variable (first l) env)
                             (cons (as-variable (car maker) env) (as-data (cdr maker)))
                             (as-variable (third l) env))
                       (map (lambda (f) (cons (as-data (car f)) (new-names (cdr f) env)))
                            fields))))))
   (list 'define-syntax
         (lambda (l env)
           (define! (first l) (macro-from (second l) env) env)
           (if (and (pair? (uses)) (pair? (cdr env))) (names-are-used! (second l) (car env)))
           (lambda () (list 'begin))))))
;; A macro has made this macro in a body.  In Gauche it does not see what the body defines later.
(define (names-are-used! rules f)
  (define (all-of x) (if (alias? x) (cons x (all-of (alias-name x))) (list x)))
  (set-frame-asked! f (append (append-map all-of (written-names rules)) (frame-asked f))))
(define parts-of-forms '(else => unquote unquote-splicing ... _ syntax-rules))
(define words-for-later
  '(define-library let-syntax letrec-syntax syntax-error cond-expand include
    include-ci import begin-for-syntax))
(define all-words
  (append (map first expanders) (map first definers) parts-of-forms words-for-later))
(define (hidden-word? m) (and (memq m hidden) (memq (without-number m) all-words)))
;; The names for what a macro of a library mentions and that is nothing there, see imports.scm.
(define nothing-there '())
;; This comes from a library that nobody has checked, so it can be a macro.
(define unchecked '())                  ; see imports.scm
(define known-by-others '())
(define (nobody-knows? m)
  (and (memq m unchecked) (not (memq m known-by-others))
       (not (memq m (map second (frame-names program-frame))))))
;; In a file there are words for which other forms have to be found: ((include find) ...), see
;; imports.scm.  Such a form is a (begin form ...), or ((name ...) form ...) if others see only these
;; names, and find gets what comes after the word, and a
;; procedure that says what a word there means, `use` or `export` or something else.
(define finders '())
(define no-value-in-chibi
  '("in chibi an include has no value: in a body, or where a value is wanted, only definitions can"
    "come from it"))
(define (in-its-place m e env)
  (let ((l (and m (assq m finders))))
    (and l (begin (well-formed! m e) (let ((new ((second l) (cdr e) (lambda (x word) (means? x word env)))))
                         (if (and (pair? new) (procedure? (car new))) (cdr new) (cons 'begin new)))))))
(define (just-defined x env) (second (assq x (frame-names (car env)))))
(define (define-all! xs env) (for-each (lambda (x) (define! x #f env)) xs))
(define (for-name x env thunk)          ; complaints begin with the name, if x is known everywhere
  (if (and (pair? (cdr env)) (not (behind? env))) thunk
      (lambda ()
        (parameterize ((whose (cons (car (whose)) (as-variable x env)))) (thunk)))))
(define (macro-from e env)              ; e: what comes after the name of a macro
  (if (not (eq? 'syntax-rules (head e env)))
      (wrong "I know only macros that are made with syntax-rules"))
  (catch (lambda () (macro-of e env))
         (lambda (c) (report c) (make-macro '() #f #f env))))

;; What this program takes, by (use x ...), from forms that export something: see `with-behind`.
(define names-behind '())
(define (note-behind! names) (set! guards-near? #t) (set! names-behind (append names names-behind)))

;;; What may the input be for a literal of a macro?  The same name, and this is the only thing that
;;; counts: it has to mean here what the literal means where the macro stands.
(define (literal? p m x env)
  (let ((a (meaning p (macro-env m))) (b (meaning x env)))
    (cond ((and (eq? a b) (memq (spelled x) names-behind))
           (wrong (list "a macro looks for" (code p) "here.  That comes from another typed form, and where it"
                        "has a guard, a definition gets what is behind it: then the macro does not find it")))
          ((and (eq? a b) (not (eq? p x)) (memq (spelled x) two-in-one) (not (memq (spelled x) one-outside)))
           (wrong (list "a macro has written this form, and" (code x) "stands for two variables in it, so a macro"
                        "that looks for one of them may not find the other")
                  "give one of them another name"))
          ((and (memq a nothing-there) (eq? b (without-number a))
                (not (assq b (frame-names program-frame))))
           ;; `in` for example, in (for x in l), if neither the library nor this program defines it
           (reserve! b (list "a macro has looked for" (code b) "before, as a name that means nothing:"
                             "give this one another name"))
           #t)
          ((and (not (eq? a b)) (alias? p) (eq? p x))
           (wrong (list "a macro that comes from a macro looks for" (code p) "here, and this is another" (code x)
                        "that Gauche takes for it")
                  "give one of them another name"))
          ((and (not (eq? a b)) (eq? (spelled p) (spelled x))
                (not (eq? program-frame (last (macro-env m)))))
           (wrong (list "a macro looks for the" (code p) "of its library here, and this is another"
                        "one: the systems do not agree whether it finds it")))
          (else (eq? a b)))))

;;; The program without macros, or #f if something is wrong in the way it is written.  Then it says
;;; what.  see! finds out what is there before it begins.
(define (expand-program forms see!)
  (set! forms-seen 0) (set! names-made names-of-others) (set! macro-steps-of-all 0) (set! origins '())
  (set! reserved '()) (set! hidden '()) (set! only-believed '()) (set! guarded-in-files '())
  (set! private-variables '()) (set! only-standard '())
  (set! types-behind '()) (set! believed-behind '()) (set! believed-here '()) (set! believed-by-macros '())
  (set! asked-in-types '()) (set! computed-here '())
  (set! proved '()) (set! names-behind '()) (set! guards-near? #f)
  (set! called '()) (set! empty '()) (set! assigned '()) (set! first-that-runs #f)
  (set! program-frame (make-frame '() '() 0 #f)) (set-outside! (lambda (x) x))
  (see!)
  (let* ((f program-frame) (env (list f)) (before complaints)
         (new (map-in-order
               (lambda (form)
                 (set! macro-steps 0)
                 (parameterize ((whose (cons forms-seen #f)) (place form))
                   (let ((new (catch (lambda ()
                                       (let ((new ((prepare form env))))
                                         (if (or (larger-than? 100000 new) (deeper-than? 1000 new))
                                             (too-many-macros))
                                         new))
                                     (lambda (c) (report c) '(begin)))))
                     (set-frame-asked! f (filter symbol? (frame-asked f)))
                     new)))
               forms)))
    (for-each not-believed-and-defined! believed-by-macros)
    (and (eq? before complaints) new)))
