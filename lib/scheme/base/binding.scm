;; binding.scm -- Binding constructs for (scheme base)
;;
;; Binding constructs (R7RS Section 4.2.2)

(define-syntax let
  (syntax-rules ()
    ;; Regular let (parallel bindings) — first, as in R7RS 7.3's own
    ;; definition. The named rule's `proc-name` is a pattern variable and
    ;; matches any datum, so tried first it claimed a regular let whose body
    ;; is one call with a compound operator: in `(let ((y 10)) ((f y)))` it
    ;; took `((y 10))` for the name and `((f y))` for the bindings (#456).
    ;; This rule cannot take a named let instead, since a name is an
    ;; identifier and `((var val) ...)` matches only a list.
    ;; (let ((var val) ...) body ...)
    ;; Expands to: ((lambda (var ...) body ...) val ...)
    ((let ((var val) ...) body ...)
     ((lambda (var ...) body ...) val ...))
    ;; Named let (recursive binding)
    ;; (let name ((var val) ...) body ...)
    ;; What `(letrec ((name (lambda (var ...) body ...))) name)` answers is
    ;; called with the values. The `letrec` is written out, as its body is a
    ;; name and needs no `lambda` of its own.
    ((let proc-name ((var val) ...) body ...)
     (((lambda (proc-name)
         (set! proc-name (lambda (var ...) body ...))
         proc-name)
       #f)
      val ...))))

(define-syntax let*
  (syntax-rules ()
    ((let* () body ...)
     ((lambda () body ...)))
    ((let* ((name1 val1) (name2 val2) ...) body ...)
     ((lambda (name1)
        (let* ((name2 val2) ...) body ...))
      val1))))

;; The body of a `letrec` or a `letrec*` is a body of its own: what it defines
;; is for it alone, and the inits do not see it (R7RS 4.2.2 and 5.3.2, #1464).
;; The `lambda` around it costs nothing on the VM, which compiles a call of one
;; in place.

(define-syntax letrec
  (syntax-rules ()
    ((letrec ((var init) ...) body ...)
     (let ((var #f) ...)
       (set! var init) ...
       ((lambda () body ...))))))

(define-syntax letrec*
  (syntax-rules ()
    ((letrec* ((var init) ...) body ...)
     (let ((var #f) ...)
       (set! var init) ...
       ((lambda () body ...))))))

;; Multiple value binding (R7RS Section 4.2.2)

;; let-values - bind multiple values from expressions
;; R7RS 4.2.2: every <init> is evaluated in the *outer* environment before
;; any formal is bound, so (let-values (((a b) (values x y)) ((x y) (values a
;; b))) ...) sees the outer a and b — like `let`, not `let*`. The reference
;; implementation of R7RS 7.3: each clause's values are received into fresh
;; temporaries, and one `let` binds all the formals at the end. The earlier
;; nested-call-with-values version bound each clause before evaluating the
;; next, which was `let*-values`. Larceny's base suite caught it.
(define-syntax let-values
  (syntax-rules ()
    ((let-values (binding ...) body0 body1 ...)
     (let-values "bind" (binding ...) () (begin body0 body1 ...)))
    ((let-values "bind" () tmps body)
     (let tmps body))
    ((let-values "bind" ((b0 e0) binding ...) tmps body)
     (let-values "mktmp" b0 e0 () (binding ...) tmps body))
    ((let-values "mktmp" () e0 args bindings tmps body)
     (call-with-values
       (lambda () e0)
       (lambda args (let-values "bind" bindings tmps body))))
    ((let-values "mktmp" (a . b) e0 (arg ...) bindings (tmp ...) body)
     (let-values "mktmp" b e0 (arg ... x) bindings (tmp ... (a x)) body))
    ((let-values "mktmp" a e0 (arg ...) bindings (tmp ...) body)
     (call-with-values
       (lambda () e0)
       (lambda (arg ... . x) (let-values "bind" bindings (tmp ... (a x)) body))))))

;; let*-values - sequential binding of multiple values
;; Each binding can reference values from previous bindings
(define-syntax let*-values
  (syntax-rules ()
    ((let*-values () body0 body1 ...)
     (let () body0 body1 ...))
    ((let*-values (binding0 binding1 ...) body0 body1 ...)
     (let-values (binding0)
       (let*-values (binding1 ...) body0 body1 ...)))))

;; define-values - bind multiple values from an expression
;; Full R7RS-compliant implementation with all pattern types supported
(define-syntax define-values
  (syntax-rules ()
    ;; No variables case - evaluate expr for side effects
    ((define-values () expr)
     (define dummy
       (call-with-values (lambda () expr)
         (lambda args #f))))

    ;; Single variable case - just use define
    ((define-values (var) expr)
     (define var expr))

    ;; Two variables case - most common, handle directly
    ((define-values (var0 var1) expr)
     (begin
       (define var0
         (call-with-values (lambda () expr) list))
       (define var1
         (let ((v (cadr var0)))
           (set! var0 (car var0))
           v))))

    ;; Multiple variables case (3+) - uses ellipsis-in-middle pattern
    ((define-values (var0 var1 ... varn) expr)
     (begin
       (define var0
         (call-with-values (lambda () expr) list))
       (define var1
         (let ((v (cadr var0)))
           (set-cdr! var0 (cddr var0))
           v))
       ...
       (define varn
         (let ((v (cadr var0)))
           (set! var0 (car var0))
           v))))

    ;; Dotted list pattern - last variable collects remaining values
    ;; (define-values (x y . z) (values 1 2 3 4)) => x=1, y=2, z=(3 4)
    ((define-values (var0 var1 ... . var-dot) expr)
     (begin
       (define var0
         (call-with-values (lambda () expr) list))
       (define var1
         (let ((v (cadr var0)))
           (set-cdr! var0 (cddr var0))
           v))
       ...
       (define var-dot
         (let ((v (cdr var0)))
           (set! var0 (car var0))
           v))))

    ;; Single variable without list - collects all values as a list
    ;; (define-values x (values 1 2 3)) => x is (1 2 3)
    ((define-values var expr)
     (define var
       (call-with-values (lambda () expr) list)))))
