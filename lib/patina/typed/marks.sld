;; Which names in a text are the same, for `typed`, in `(patina typed)` (#1434).
;;
;; The checker gets the text of a form as a constant.  If a macro has written the form, then there can be
;; two names in it that are written alike and are two variables, one from the template and one from
;; whoever uses the macro, and in a constant they are one symbol.  (marks-in text) is (same . marks).  The
;; marks are the text once more, and where it has a name, they have something else for each name that is
;; another one: a number for one from a template, and for others the name itself.  same is for what is
;; one variable outside of the form: ((number . number-or-name) ...).
;;
;; No macro of standard Scheme can do that for a long text in a reasonable time.  So each system has its
;; own way, and one that is not named here takes two such names for one.
;;
;; Four more things that each system does in its own way are below: `first` (#1640), `names-inside`, `own` (#1561),
;; and `hold` (#1461).
(define-library (patina typed marks)
  (export marks-in first names-inside own hold held)
  (cond-expand
    (patina
     (import (rename (only (patina internal syntax) %identifier-marks %begin-first)
                     (%identifier-marks marks-in) (%begin-first first))))
    ((or chibi gauche)
     (import (scheme base))
     (cond-expand
       (chibi (import (only (chibi) er-macro-transformer identifier? strip-syntactic-closures)))
       (else (import (only (gauche base) er-macro-transformer identifier? unwrap-syntax :info-alist))))
     (cond-expand
       (chibi (begin (define name-of strip-syntactic-closures)))
       (else (begin (define name-of unwrap-syntax))))
     (begin
       (define-syntax marks-in
         (er-macro-transformer
          (lambda (form rename compare)
            (define found '())          ; ((identifier . number) ...)
            (define same '())
            (define others '())         ; ((name identifier ...) ...), those that are not in same
            (define (endless? x)        ; it can be a circle, and then the checker does not want it
              (let next ((todo (list x)) (n 0))
                (cond ((null? todo) #f) ((> n 1000000) #t)
                      ((pair? (car todo)) (next (cons (caar todo) (cons (cdar todo) (cdr todo))) (+ n 1)))
                      ((vector? (car todo)) (next (append (vector->list (car todo)) (cdr todo)) (+ n 1)))
                      (else (next (cdr todo) n)))))
            (define (mark x)
              (cond ((symbol? x) x)
                    ((assq x found) => cdr)
                    (else (set! found (cons (cons x (length found)) found))
                          (look-outside! x (name-of x) (cdar found))
                          (cdar found))))
            (define (look-outside! x name number)
              (define (same-as! y) (set! same (cons (cons number y) same)))
              (let ((l (or (assq name others) (begin (set! others (cons (list name) others)) (car others)))))
                (if (compare x name) (same-as! name)
                    (let next ((ys (cdr l)))
                      (cond ((null? ys) (set-cdr! l (cons x (cdr l))))
                            ((compare x (car ys)) (same-as! (cdr (assq (car ys) found))))
                            (else (next (cdr ys))))))))
            (define (marks x)
              (cond ((pair? x) (cons (marks (car x)) (marks (cdr x))))
                    ((vector? x) (vector-map marks x))
                    ((identifier? x) (mark x))
                    (else #f)))
            (let ((all (if (endless? (cadr form)) #f (marks (cadr form))))) (list (rename 'quote) (cons same all))))))))
    (else
     (import (scheme base))
     (begin (define-syntax marks-in (syntax-rules () ((_ text) '(() . text)))))))
  ;; (first form) is form.  At the top its macros find what each name meant before the definitions that come after it
  ;; in the same macro.  Patina can read all of them before it expands this, and has to be told.
  (cond-expand
    (patina)
    (else (begin (define-syntax first (syntax-rules () ((_ form) form))))))
  ;; (names-inside x ...): those that nothing has at the top of this program, so if they have a value, they
  ;; are variables of a body.  Only in Gauche does the checker need that, see `same-variable?` in known.scm.
  (cond-expand
    (gauche
     (import (only (gauche base) current-module global-variable-bound?))
     (begin
       (define (not-at-the-top module names)
         (cond ((null? names) '())
               ;; what is no name is a mistake, and the checker has the words for it
               ((or (not (symbol? (car names))) (global-variable-bound? module (car names)))
                (not-at-the-top module (cdr names)))
               (else (cons (car names) (not-at-the-top module (cdr names))))))
       (define-syntax names-inside
         (syntax-rules () ((_ x ...) (not-at-the-top (current-module) '(x ...)))))))
    (else
     (import (scheme base))
     (begin (define-syntax names-inside (syntax-rules () ((_ x ...) '()))))))
  ;; (own x) is a thunk for the variable x, which stands where the form does and is defined there later.  At the top
  ;; that is an error until then, and in a body it is not.  chibi makes no difference, but a macro can look.  And
  ;; there it is a vector of the arguments that come with this body, see `was-it?` in known.scm.
  (cond-expand
    (chibi
     (import (only (chibi) sc-macro-transformer strip-syntactic-closures)
             (only (chibi ast) env-lambda env-parent lambda-params))
     (begin
       (define (names-of l)
         (cond ((pair? l) (cons (strip-syntactic-closures (car l)) (names-of (cdr l))))
               ((null? l) '()) (else (names-of (list l)))))
       (define-syntax own
         (sc-macro-transformer
          (lambda (form env)
            (let next ((e env))
              (cond ((not e) '(lambda () '(at-the-top)))
                    ((env-lambda e)
                     => (lambda (l) (list 'lambda '() (list 'quote (list->vector (names-of (lambda-params l)))))))
                    (else (next (env-parent e))))))))))
    (else
     (import (scheme base))
     (begin (define-syntax own (syntax-rules () ((_ x) (lambda () x)))))))
  ;; (hold v x) does not keep v, and (held h) is (v . x), or #f if v is gone.  x may not mention v.  And v is
  ;; no number, and nothing else that can be in two places.  Other systems hold nothing.
  ;; Why is x not in the ephemeron?  In chibi 0.12 it is lost there while v is still used, and then another
  ;; object is in its place.  And in Gauche an ephemeron keeps v; a weak vector does not.
  (cond-expand
    (gauche
     (import (only (gauche base) make-weak-vector weak-vector-ref weak-vector-set!))
     (begin
       (define (weak v) (let ((w (make-weak-vector 1))) (weak-vector-set! w 0 v) w))
       (define (value-in w) (weak-vector-ref w 0 #f))))
    ((or patina chibi)
     (import (scheme base) (srfi 124))
     (begin
       (define (weak v) (make-ephemeron v #f))
       (define (value-in e) (let ((v (ephemeron-key e))) (and (not (ephemeron-broken? e)) v)))))
    (else
     (import (scheme base))
     (begin (define (weak v) #f) (define (value-in w) #f))))
  (begin
    (define (hold v x) (cons (weak v) x))
    (define (held h) (let ((v (value-in (car h)))) (and v (cons v (cdr h)))))))
