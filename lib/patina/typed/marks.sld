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
(define-library (patina typed marks)
  (export marks-in names-inside)
  (cond-expand
    (patina
     (import (rename (only (patina internal syntax) %identifier-marks) (%identifier-marks marks-in))))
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
     (begin (define-syntax names-inside (syntax-rules () ((_ x ...) '())))))))
