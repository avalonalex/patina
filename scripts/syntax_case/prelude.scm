;; The derived forms of the model, as macros. The model reads this file with its
;; own expander. The first form is skipped when `syntax-rules` is native.

(define-syntax syntax-rules             ; after the draft's chapter 5
  (lambda (x)
    (syntax-case x ()
      ((_ (lit ...) ((k . p) t) ...)
       (equal? (map identifier? #'(k ...)) (map (lambda (x) #t) #'(k ...)))
       #'(lambda (x)
           (syntax-case x (lit ...)
             ((_ . p) (syntax t)) ...)))
      ((_ ell (lit ...) ((k . p) t) ...)
       (equal? (map identifier? #'(ell k ...)) (map (lambda (x) #t) #'(ell k ...)))
       #'(lambda (x)
           (syntax-case (custom-ellipsis ell) x (lit ...)
             ((_ . p) (syntax (custom-ellipsis ell) t)) ...))))))

(define-syntax let-syntax
  (syntax-rules () ((_ bindings body0 body ...) (splicing-let-syntax bindings (let () body0 body ...)))))
(define-syntax letrec-syntax
  (syntax-rules () ((_ bindings body0 body ...) (splicing-letrec-syntax bindings (let () body0 body ...)))))

(define-syntax let
  (syntax-rules ()
    ((_ ((name val) ...) body1 body2 ...) ((lambda (name ...) body1 body2 ...) val ...))
    ((_ tag ((name val) ...) body1 body2 ...)
     ((letrec ((tag (lambda (name ...) body1 body2 ...))) tag) val ...))))
(define-syntax let*
  (syntax-rules ()
    ((_ () body1 body2 ...) (let () body1 body2 ...))
    ((_ (binding1 binding2 ...) body1 body2 ...) (let (binding1) (let* (binding2 ...) body1 body2 ...)))))
(define-syntax letrec*
  (syntax-rules () ((_ ((name val) ...) body1 body2 ...) (let () (define name val) ... (let () body1 body2 ...)))))
(define-syntax letrec
  (syntax-rules () ((_ bindings body1 body2 ...) (letrec* bindings body1 body2 ...))))

(define-syntax and
  (syntax-rules () ((_) #t) ((_ test) test) ((_ test1 test2 ...) (if test1 (and test2 ...) #f))))
(define-syntax or
  (syntax-rules () ((_) #f) ((_ test) test) ((_ test1 test2 ...) (let ((x test1)) (if x x (or test2 ...))))))
(define-syntax when
  (syntax-rules () ((_ test expr1 expr2 ...) (if test (begin expr1 expr2 ...)))))
(define-syntax unless
  (syntax-rules () ((_ test expr1 expr2 ...) (if test (begin) (begin expr1 expr2 ...)))))
(define-syntax cond
  (syntax-rules (else =>)
    ((_ (else result1 result2 ...)) (begin result1 result2 ...))
    ((_ (test => result)) (let ((temp test)) (if temp (result temp))))
    ((_ (test => result) clause1 clause2 ...) (let ((temp test)) (if temp (result temp) (cond clause1 clause2 ...))))
    ((_ (test)) test)
    ((_ (test) clause1 clause2 ...) (let ((temp test)) (if temp temp (cond clause1 clause2 ...))))
    ((_ (test result1 result2 ...)) (if test (begin result1 result2 ...)))
    ((_ (test result1 result2 ...) clause1 clause2 ...) (if test (begin result1 result2 ...) (cond clause1 clause2 ...)))))
(define-syntax case
  (syntax-rules (else)
    ((_ (key ...) clauses ...) (let ((atom-key (key ...))) (case atom-key clauses ...)))
    ((_ key (else result1 result2 ...)) (begin result1 result2 ...))
    ((_ key ((atoms ...) result1 result2 ...)) (if (memv key '(atoms ...)) (begin result1 result2 ...)))
    ((_ key ((atoms ...) result1 result2 ...) clause clauses ...)
     (if (memv key '(atoms ...)) (begin result1 result2 ...) (case key clause clauses ...)))))
(define-syntax do
  (syntax-rules ()
    ((_ ((var init step ...) ...) (test expr ...) command ...)
     (let loop ((var init) ...) (if test (begin (void) expr ...) (begin command ... (loop (do "step" var step ...) ...)))))
    ((_ "step" x) x)
    ((_ "step" x y) y)))

(define-syntax let-values
  (syntax-rules ()
    ((_ (binding ...) body0 body1 ...) (let-values "bind" (binding ...) () (let () body0 body1 ...)))
    ((_ "bind" () tmps body) (let tmps body))
    ((_ "bind" ((b0 e0) binding ...) tmps body) (let-values "mktmp" b0 e0 () (binding ...) tmps body))
    ((_ "mktmp" () e0 args bindings tmps body)
     (call-with-values (lambda () e0) (lambda args (let-values "bind" bindings tmps body))))
    ((_ "mktmp" (a . b) e0 (arg ...) bindings (tmp ...) body) (let-values "mktmp" b e0 (arg ... x) bindings (tmp ... (a x)) body))
    ((_ "mktmp" a e0 (arg ...) bindings (tmp ...) body)
     (call-with-values (lambda () e0) (lambda (arg ... . x) (let-values "bind" bindings (tmp ... (a x)) body))))))
(define-syntax let*-values
  (syntax-rules ()
    ((_ () body0 body1 ...) (let () body0 body1 ...))
    ((_ (binding0 binding1 ...) body0 body1 ...) (let-values (binding0) (let*-values (binding1 ...) body0 body1 ...)))))
(define-syntax define-values
  (syntax-rules ()
    ((_ () expr) (define dummy (call-with-values (lambda () expr) (lambda args #f))))
    ((_ (var0 ...) expr) (define-values "all" (var0 ...) expr))
    ((_ "all" (var) expr) (define var expr))
    ((_ "all" (var0 var1 ...) expr)
     (begin (define var0 (call-with-values (lambda () expr) list))
            (define-values "rest" var0 var1 ...)))
    ((_ "rest" var0 var1 ...) (define-values "take" var0 (var1 ...)))
    ((_ "take" var0 ()) (define dummy (set! var0 (car var0))))
    ((_ "take" var0 (var1 var2 ...))
     (begin (define var1 (cadr var0))
            (define dummy (set! var0 (cons (car var0) (cddr var0))))
            (define-values "take" var0 (var2 ...))))
    ((_ (var0 var1 ... . rest) expr)
     (begin (define-values "all" (var0 var1 ... rest*) (call-with-values (lambda () expr) (lambda (var0 var1 ... . rest) (values var0 var1 ... rest))))
            (define rest rest*)))
    ((_ var expr) (define var (call-with-values (lambda () expr) list)))))

(define-syntax guard
  (syntax-rules ()
    ((_ (var clause ...) e1 e2 ...)
     (%try (lambda () e1 e2 ...) (lambda (var) (guard-clauses (raise var) clause ...))))))
(define-syntax guard-clauses
  (syntax-rules (else)
    ((_ reraise (else result1 result2 ...)) (cond (else result1 result2 ...)))
    ((_ reraise) reraise)
    ((_ reraise clause1 clause2 ...) (guard-next clause1 (guard-clauses reraise clause2 ...)))))
(define-syntax guard-next
  (syntax-rules () ((_ clause rest) (cond clause (else rest)))))

(define-syntax syntax-error
  (lambda (x) (syntax-case x () ((_ message irritant ...) (syntax-violation #f (syntax->datum #'message) #'(irritant ...))))))
(define-syntax erroneous-syntax
  (syntax-rules ()
    ((_) (erroneous-syntax "a keyword that is only a mark"))
    ((_ message) (lambda (x) (syntax-violation #f message x)))))

(define-syntax with-syntax              ; after the draft's section 4.4, with the clause that its syntax has
  (lambda (x)
    (syntax-case x (custom-ellipsis)
      ((_ (custom-ellipsis ell) ((p e) ...) body1 body2 ...)
       #'(syntax-case (custom-ellipsis ell) (list e ...) () ((p ...) (let () body1 body2 ...))))
      ((_ ((p e) ...) body1 body2 ...)
       #'(syntax-case (list e ...) () ((p ...) (let () body1 body2 ...)))))))
(define-syntax identifier-syntax        ; after the draft's chapter 5
  (lambda (x)
    (syntax-case x (set!)
      ((_ e)
       #'(lambda (x)
           (syntax-case x ()
             (id (identifier? #'id) #'e)
             ((_ x (... ...)) #'(e x (... ...))))))
      ((_ (id exp1) ((set! var val) exp2))
       (and (identifier? #'id) (identifier? #'var))
       #'(make-variable-transformer
          (lambda (x)
            (syntax-case x (set!)
              ((set! var val) #'exp2)
              ((id x (... ...)) #'(exp1 x (... ...)))
              (id (identifier? #'id) #'exp1))))))))
