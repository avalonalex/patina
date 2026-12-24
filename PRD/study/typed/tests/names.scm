(import (scheme base) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")
;;; The same name twice: what it means where.
(bad let-values-is-not-let*-values
  (: f (-> Integer Integer))
  (define (f a) (let-values (((a) "x") ((b) (string-length a))) b))
  (f 5))
(good let-values
  (: f (-> Integer Integer))
  (define (f a)
    (let-values (((a b) (values "x" a)) ((c) (+ a 1)) (l (values 1 2)))
      (+ (string-length a) b c (length l))))
  (f 5)
  14)
(good let*-values
  (: f (-> Integer Integer))
  (define (f a) (let*-values (((a) "x") ((b) (string-length a))) b))
  (f 5)
  1)
(bad let-is-not-let*
  (: f (-> Integer Integer))
  (define (f a) (let ((a "x") (b (string-length a))) b))
  (f 5))
(bad do-steps-see-the-old-values
  (define (f n) (do ((a n "x") (b 0 (+ a 1)) (i 0 (+ i 1))) ((= i 2) b)))
  (f 5))
(bad named-let-starts-outside
  (define (f loop) (let loop ((l (loop 1))) (if (null? l) 0 (loop (cdr l)))))
  (f (lambda (x) x)))
(bad a-parameter-hides-a-procedure
  (define (f car) (car '(1 2)))
  (f "x"))
(good a-parameter-hides-a-procedure-2
  (define (f car) (car "x"))
  (f string-length)
  1)
(bad a-variable-hides-a-form
  (define (f if) (if #t 1 (car '())))
  (f list))
(bad an-inner-definition-hides
  (define (f l) (define (null? x) #f) (if (null? l) 0 (car l)))
  (f '()))
(refused letrec-too-early               ; an error, but not every Scheme sees it
  (define (f) (letrec ((a (lambda () b)) (c (a)) (b 1)) c))
  (f))
(bad guard-variable-hides
  (define (f e) (guard (e (#t (string-length e))) (if (string? e) (raise 5) 0)))
  (f "x"))
(refused inner-definition-of-a-basic-name-is-seen-above
  (define (f x) (define y (abs x)) (define (abs x) (car x)) y)
  (f 3))
(good quoted-names-are-data
  (define (f x) (case x ((if car) 1) (else 2)))
  (f 'car)
  1)
(bad case-lambda-parameters
  (define f (case-lambda ((a) (car a)) ((a b) (car b))))
  (f '(1) 2))
(bad parameter-with-the-name-of-a-type
  (define (f String) (string-length String))
  (f 1))
(bad fold-of-shadowed-accumulator
  (: f (-> (Listof Integer) Integer))
  (define (f l)
    (let loop ((l l) (acc 0))
      (if (null? l) acc (let ((acc (number->string acc))) (loop (cdr l) (+ acc 1))))))
  (f '(1)))
(refused a-word-that-is-defined-here   ; an error in R7RS, and (: get T) may be a call
  (: get (-> (Listof Integer) Integer))
  (define-record-type thing (make-thing x) : (x thing-x))
  (define (get l) (car l))
  (get '(1)))
(refused a-form-that-is-defined-here
  (define (f x) (if x 1 2))
  (if #t (f 1) (f 2))
  (define (if a b c) a)
  (f 1))
(good a-form-that-is-defined-further-out
  (define (list . l) (length l))
  (define (f assert) (assert 3))
  (f (lambda (n) (list n n)))
  2)
(bad a-call-with-a-dot
  (define (f x . rest) (f x . rest))
  (f 1))
;;; One name, and a new type each time: a record type that is defined in a loop or in a procedure.
(bad a-record-type-in-a-loop
  (: f (-> Integer))
  (define (f)
    (let loop ((i 0) (old #f))
      (define-record-type box (make-box p) box? (p box-p))
      (: make-box (-> Integer box))
      (if old (box-p old) (loop (+ i 1) (make-box i)))))
  (f))
(bad two-record-types-of-one-name
  (define (make)
    (define-record-type box (make-box p) box? (p box-p))
    (: make-box (-> Integer box))
    (cons make-box box-p))
  (define a (make))
  (define b (make))
  ((cdr a) ((car b) 5)))
(good a-record-of-the-call-before
  (: keep Any)
  (define keep #f)
  (: f (-> Integer))
  (define (f)
    (define-record-type box (make-box p) box? (p box-p))
    (: make-box (-> Integer box))
    (let ((k keep))
      (if (box? k) (box-p k) (begin (set! keep (make-box 1)) 0))))
  (f)
  (f)
  0)
;;; One name, and another value each time: a loop variable in a procedure of the round before.
(bad a-procedure-from-another-round
  (: f (-> (v : (Vectorof Integer) where (= 3 (vector-length v))) Integer))
  (define (f v)
    (let loop ((i 0) (g (lambda () 0)))
      (if (< i 3) (loop (+ i 1) (lambda () (vector-ref v i)))
          (begin (g) (car 5)))))
  (f (vector 1 2 3)))
(good a-procedure-from-another-round-with-a-type
  (: f (-> (v : (Vectorof Integer) where (= 3 (vector-length v))) Integer))
  (define (f v)
    (let loop ((i 0) (g (lambda () 0)))
      (: g (-> Integer))
      (if (< i 3) (loop (+ i 1) (lambda () (vector-ref v i)))
          (g))))
  (f (vector 1 2 3))
  3)
(finish)
