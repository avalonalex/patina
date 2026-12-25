;;; The checker of chapter 3 of PRD/typed/TYPED_DESIGN.md: a type is a list of kinds.
(define everything '(integer string symbol false true null pair))

(define (both t u)
  (cond ((null? t) '())
        ((memq (car t) u) (cons (car t) (both (cdr t) u)))
        (else (both (cdr t) u))))
(define (without t u)
  (cond ((null? t) '())
        ((memq (car t) u) (without (cdr t) u))
        (else (cons (car t) (without (cdr t) u)))))
(define (either t u) (append t (without u t)))

(define tests '((integer? integer) (string? string) (symbol? symbol) (null? null) (pair? pair) (not false)))
(define procedures
  '((string-length (string) -> (integer)) (symbol->string (symbol) -> (string))
    (+ (integer) (integer) -> (integer))))

(define (type-of e known)               ; known: ((name kind ...) ...)
  (cond ((exact-integer? e) '(integer))
        ((string? e) '(string))
        ((boolean? e) (if e '(true) '(false)))
        ((symbol? e) (cdr (assq e known)))
        ((eq? (car e) 'if)
         (type-of (cadr e) known)       ; only for its complaints
         (either (type-of (caddr e) (learn (cadr e) #t known))
                 (type-of (cadddr e) (learn (cadr e) #f known))))
        ((assq (car e) tests) (type-of (cadr e) known) '(true false))
        (else
         (let next ((needs (cdr (assq (car e) procedures))) (es (cdr e)))
           (if (eq? (car needs) '->)
               (cadr needs)
               (begin (need (car es) (car needs) known) (next (cdr needs) (cdr es))))))))

(define (need e t known)                ; the value of e has to be in t
  (let ((unfit (without (type-of e known) t)))
    (if (pair? unfit)
        (begin (write e) (display " can be ") (write unfit) (newline)))))

(define (learn test yes? known)         ; what is known where the test said yes, or no
  (define (now x kinds in?)
    (cons (cons x ((if in? both without) (cdr (assq x known)) kinds)) known))
  (cond ((symbol? test) (now test '(false) (not yes?)))
        ((and (pair? test) (assq (car test) tests) (symbol? (cadr test)))
         (now (cadr test) (cdr (assq (car test) tests)) yes?))
        (else known)))
