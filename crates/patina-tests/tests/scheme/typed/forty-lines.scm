;; The checker of forty lines in chapter 3 of PRD/typed/TYPED_DESIGN.md (#1306), beside an evaluator
;; for the same little language.  If the checker does not complain about a program, it cannot fail,
;; and its value is one that the checker has named.  Here that is tried with 1,152 programs, and
;; with a value of every kind for x.
(import (scheme base) (scheme write) (scheme cxr) (srfi 64))

;; The first definitions are those of the course.  It loads them from
;; PRD/study/typed/tests/files/forty-lines.scm.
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

(define (check e)                       ; what it prints, and the type
  (let ((out (open-output-string)))
    (let ((t (parameterize ((current-output-port out)) (type-of e (list (cons 'x everything))))))
      (list (get-output-string out) t))))

;;; The evaluator.  k is where it goes when a procedure gets something that it does not take.
(define (kind v)
  (cond ((exact-integer? v) 'integer) ((string? v) 'string) ((symbol? v) 'symbol) ((null? v) 'null)
        ((pair? v) 'pair) (v 'true) (else 'false)))
(define (short? x) (and (string? x) (< (string-length x) 5)))
(define calls
  (list (list 'integer? exact-integer?) (list 'string? string?) (list 'symbol? symbol?)
        (list 'null? null?) (list 'pair? pair?) (list 'not not) (list 'short? short?)
        (list 'string-length string-length string?) (list 'symbol->string symbol->string symbol?)
        (list '+ + exact-integer? exact-integer?)))
(define (value e x k)
  (cond ((eq? e 'x) x)
        ((not (pair? e)) e)
        ((eq? (car e) 'if) (value (if (value (cadr e) x k) (caddr e) (cadddr e)) x k))
        (else
         (let ((vs (map (lambda (e) (value e x k)) (cdr e))) (call (cdr (assq (car e) calls))))
           (for-each (lambda (needed? v) (if (not (needed? v)) (k 'an-error))) (cdr call) vs)
           (apply (car call) vs)))))
(define values-of-x '(5 "a long one" "a" name #f #t () (1 2)))
(define (outcomes e)                    ; the kinds of the values, or an-error
  (map (lambda (x)
         (call-with-current-continuation (lambda (k) (kind (value e x (lambda (v) (k v)))))))
       values-of-x))

(test-begin "typed-forty-lines")
(test-group "the examples of the chapter"
  (test-equal '("" (integer))
    (check '(if (string? x) (string-length x)
                (if (symbol? x) (string-length (symbol->string x)) 0))))
  (test-equal '("x can be (integer false true null pair)\n" (integer))
    (check '(if (string? x) (string-length x) (string-length (symbol->string x)))))
  (test-equal '("" (integer string)) (check '(if x (if (integer? x) (+ x 1) "?") "nothing")))
  (test-equal '("" (false integer)) (check '(if (not x) x 5))))

(test-group "beside the evaluator"
  (define accepted 0)
  (define careful 0)                    ; refused, though it cannot fail
  (define wrong '())
  (define (try e)
    (let* ((answer (check e)) (yes? (string=? (car answer) "")) (kinds (outcomes e)))
      (cond ((not yes?) (if (not (memq 'an-error kinds)) (set! careful (+ careful 1))))
            ((null? (without kinds (cadr answer))) (set! accepted (+ accepted 1)))
            (else (set! wrong (cons e wrong))))))
  (define tests-of-x
    '(x (not x) (integer? x) (string? x) (symbol? x) (null? x) (pair? x) (if (string? x) #f x)))
  (define branches
    '(5 "?" x (string? x) (+ x 1) (string-length x) (symbol->string x)
      (string-length (symbol->string x)) (if (symbol? x) x 5) (if (not x) 5 x)
      (if x (string-length x) 0) (if (string? x) 5 x)))
  (for-each (lambda (a)
              (for-each (lambda (b)
                          (for-each (lambda (c) (try (list 'if a b c))) branches))
                        branches))
            tests-of-x)
  (test-equal "accepted, and fails" '() wrong)
  (test-equal "accepted" 441 accepted)
  (test-equal "refused, and does not fail" 7 careful))

;; Chapter 17: one wrong line in the table of tests.  From a no of `short?` nothing follows.
(test-group "one wrong line"
  (define e '(if (short? x) 0 (if (string? x) (+ x 1) 0)))
  (set! tests (cons '(short? string) tests))
  (test-equal "the checker says yes" '("" (integer)) (check e))
  (test-equal "and here it fails" 'an-error (cadr (outcomes e))))
(test-end)
