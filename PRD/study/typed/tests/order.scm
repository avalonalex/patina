;;; What is computed when.  Nothing can be used before its definition, but a procedure may mention
;;; what comes later, as long as nobody calls it before that.  And where the standard leaves the
;;; order open, no part of an expression knows what another one has shown.
(import (scheme base) (scheme eval) (scheme write) (scheme process-context) (patina typed))
(include "harness.scm")

;;; Too early.  Not run here, because Gauche goes on with some of them.
(refused a-procedure (define n (size)) (define (size) 5) n)
(refused a-procedure-with-a-type-line
  (define n (size)) (: size (-> Integer)) (define (size) 5) n)
(refused through-another-procedure (define (h) (g)) (define x (h)) (define (g) 1) x)
(refused through-one-with-a-type-line
  (: h (-> Integer)) (define (h) (g)) (define x (h)) (define (g) 1) x)
(refused handed-to-another-procedure
  (define (h n) (g n)) (define x (map h '(1))) (define (g n) n) x)
(refused put-into-a-list (define x (list g)) (define (g) 1) ((car x)))
(refused assigned
  (: h (-> Integer)) (define h (lambda () 0)) (set! h (lambda () (g))) (define x (h))
  (define (g) 1) x)
(refused in-several-values (define-values (a b) (g)) (define (g) (values 1 2)) (+ a b))
(refused in-a-clause-of-guard (define x (guard (e (#t (g))) (raise 1))) (define (g) 1) x)
(refused in-an-expression (display "") (g) (define (g) 1) (g))
(refused a-record (define b (make-box 1)) (: make-box (-> Integer box))
  (define-record-type box (make-box n) box? (n box-n)) (box-n b))
(refused a-test-of-a-record (define b (box? 1)) (: make-box (-> Integer box))
  (define-record-type box (make-box n) box? (n box-n)) b)
(refused a-test-that-a-type-mentions
  (: ok? (-> Any Boolean)) (: f (-> (x : Any where (ok? x)) Integer))
  (define (f x) 1) (define y (if (ok? 1) (f 1) 0)) (define (ok? x) #t) y)
(refused a-macro (define (f x) (my-or x 1))
  (define-syntax my-or (syntax-rules () ((_ a b) (let ((t a)) (if t t b))))) (f #f))
(refused a-macro-from-another-macro
  (define-syntax twice (syntax-rules () ((_ a) (my-or a a)))) (define (f x) (twice x))
  (define-syntax my-or (syntax-rules () ((_ a b) (let ((t a)) (if t t b))))) (f 1))
(refused a-macro-of-a-body-that-hides-another-one
  (define-syntax big (syntax-rules () ((_ a) a)))
  (define (g) (define x (big "a")) (define-syntax big (syntax-rules () ((_ a) 1))) (+ x 1))
  (g))
(refused a-macro-and-a-variable (define-syntax big (syntax-rules () ((_ a) a))) (define big 1) big)
(refused two-macros-of-one-name
  (define-syntax big (syntax-rules () ((_ a) a))) (define x (big 1))
  (define-syntax big (syntax-rules () ((_ a) "a"))) (+ 1 (big x)))
(refused a-procedure-from-a-macro
  (define-syntax use (syntax-rules () ((_ a) (g a)))) (define x (use 1)) (define (g a) a) x)
;; the variable x is assigned, so the checker looks at the rest of this body several times
(refused looked-at-twice
  (define (f) (define x 0) (define a (g)) (define (g) 1) (set! x "a") a) (f))
(bad looked-at-twice-a-value
  (define (f) (define x 0) (define a (car y)) (define y (list 1)) (set! x "a") a) (f))
(bad looked-at-twice-in-a-procedure
  (define (f)
    (define x 0) (define l (list (lambda () (car y)))) (define a ((car l))) (define y (list 1))
    (set! x "a") a)
  (f))

;;; In time.
(good later-in-a-procedure (define (f) (g)) (define (g) 1) (f) 1)
(good later-in-a-list (define x (list (lambda () (g)))) (define (g) 1) ((car x)) 1)
(good a-later-value-in-a-list (define x (list (lambda () y))) (define y 1) ((car x)) 1)
(good a-later-value-looked-at-twice
  (define (f)
    (define x 0) (define l (list (lambda () (car y)))) (define y (list 1)) (define a ((car l)))
    (set! x "a") a)
  (f)
  1)
(good a-later-value-that-is-assigned
  (define (f)
    (define l (list (lambda () (set! y (+ y 1))))) (define y 5) ((car l)) (+ y 1))
  (f)
  7)
(good a-table-that-mentions-itself
  (define commands (list (cons "help" (lambda () (length commands))))) ((cdr (car commands))) 1)
(good a-later-value-outside
  (define (f) (define l (list (lambda () y))) (define y 5) l) (+ 1 ((car (f)))) 6)
(bad a-later-value-of-another-type
  (define (f) (define l (list (lambda () y))) (define y "a") l) (+ 1 ((car (f)))))
(good a-later-record
  (define (f) (make-box 1)) (: make-box (-> Integer box))
  (define-record-type box (make-box n) box? (n box-n)) (box-n (f)) 1)
(good a-parameter-with-the-name-of-a-later-macro
  (define (f big) (+ big 1)) (define-syntax big (syntax-rules () ((_ a) a))) (f (big 1)) 2)
(good a-symbol-with-the-name-of-a-later-macro
  (define (f x) (memv x '(big #(big)))) (define-syntax big (syntax-rules () ((_ a) a)))
  (pair? (f 'big))
  #t)
(good a-local-macro-with-the-name-of-a-later-one
  (define (f x) (define-syntax big (syntax-rules () ((_ a) (+ a 1)))) (big x))
  (define-syntax big (syntax-rules () ((_ a) a)))
  (f (big 3))
  4)
(good a-macro-of-a-macro
  (define-syntax twice (syntax-rules () ((_ a) (my-or a a))))
  (define-syntax my-or (syntax-rules () ((_ a b) (let ((t a)) (if t t b)))))
  (twice 1)
  1)

;;; What the checker cannot see: that nobody calls these too early.
(strict in-a-procedure-that-has-a-type
  (: table (Listof (-> Integer))) (define table (list (lambda () (g)))) (define (g) 1)
  ((car table)))
(strict in-a-promise (define p (delay (g))) (define (g) 1) (force p))

;;; In which order the values of `letrec` and `let-values` are computed, the standard does not say.
(good letrec-procedures
  (letrec ((g (lambda (x) (+ x 1))) (l (list (lambda () (g 1)) (lambda () 2)))) ((car l))) 2)
(good letrec-values (letrec ((y 5) (l (list (lambda () y)))) (+ 1 ((car l)))) 6)
(good letrec-in-order
  (: f (-> Any Any)) (define (f x) (letrec* ((a (assert (pair? x))) (b (car x))) b))
  (f '(1))
  1)
(good let-values-in-order
  (: f (-> Any Any)) (define (f x) (let*-values (((a) (assert (pair? x))) ((b) (car x))) b))
  (f '(1))
  1)
(strict letrec-a-procedure-too-early (letrec ((g (lambda (x) (+ x 1))) (y (g 1))) y))
(strict letrec-a-value-too-early (letrec ((x 1) (y (+ x 1))) y))
(strict letrec-what-another-one-shows
  (: f (-> Any Any)) (define (f x) (letrec ((a (assert (pair? x))) (b (car x))) b))
  (f '(1)))
(strict let-values-what-another-one-shows
  (: f (-> Any Any)) (define (f x) (let-values (((a) (assert (pair? x))) ((b) (car x))) b))
  (f '(1)))
(finish)
