;; The programs of appendix A of docs/TYPED_LIBRARY.md (#1315): small ones, which are also asked in Typed Racket
;; and in TypeScript.  PRD/study/typed/compared.txt has them for these two, and what is said to them there.
;;
;; (good "name" form ... value)   is accepted and gives the value.  With (car 5) at its end it is refused.
;; (bad "name" form ...)          is refused, and an error when it runs.
(import (scheme base) (scheme write) (scheme eval) (srfi 64) (patina typed check))

(define env (environment '(scheme base) '(patina typed words)))
(define (run forms) (guard (e (#t 'an-error)) (eval (cons 'let (cons '() forms)) env)))
(define (accepted? forms)
  (parameterize ((current-output-port (open-output-string))) (check-forms forms)))
(define (outcome forms)
  (list (cond ((not (accepted? forms)) 'refused)
              ((accepted? (append forms '((car 5)))) 'end-not-seen)
              (else 'accepted))
        (run forms)))
(define-syntax good
  (syntax-rules ()
    ((_ name form ... value) (test-equal name '(accepted value) (outcome '(form ...))))))
(define-syntax bad
  (syntax-rules () ((_ name form ...) (test-equal name '(refused an-error) (outcome '(form ...))))))

(test-begin "typed-compared")

(bad "forgot-a-case"
  (: size (-> Any Integer))
  (define (size x) (if (string? x) (string-length x) (string-length (symbol->string x))))
  (size 5))
(bad "index"
  (: pick (-> (Vectorof Integer) Integer Integer))
  (define (pick v i) (vector-ref v i))
  (pick (vector 1 2 3) 3))
(bad "first"
  (: first-or-0 (-> (Listof Integer) Integer))
  (define (first-or-0 l) (car l))
  (first-or-0 '()))
(bad "loop-index"
  (: sum (-> (Vectorof Integer) Integer))
  (define (sum v)
    (let loop ((i 0) (s 0))
      (if (<= i (vector-length v)) (loop (+ i 1) (+ s (vector-ref v i))) s)))
  (sum (vector 1 2 3)))
(bad "zero"
  (: share (-> Integer Integer Integer))
  (define (share a b) (quotient a b))
  (share 1 0))
(bad "shared-vector"
  (: spoil! (-> (Vectorof (U Integer String)) Void))
  (define (spoil! v) (vector-set! v 0 "gone"))
  (: v (Vectorof Integer))
  (define v (vector 1 2))
  (spoil! v)
  (+ 1 (vector-ref v 0)))
(bad "assigned"
  (: f (-> Integer))
  (define (f)
    (: x (U String Integer))
    (define x "abc")
    (define (change!) (set! x 5))
    (if (string? x) (begin (change!) (string-length x)) 0))
  (f))
(good "no-type-line"
  (define (inc x) (+ x 1))
  (inc 5)
  6)
(good "own-test"
  (define (text? x) (string? x))
  (: size (-> Any Integer))
  (define (size x) (if (text? x) (string-length x) 0))
  (size "abc")
  3)
(good "loop-with-a-list"
  (: count-down (-> Natural (Listof Integer)))
  (define (count-down n)
    (let loop ((i 0) (acc '()))
      (if (= i n) acc (loop (+ i 1) (cons i acc)))))
  (count-down 3)
  (2 1 0))
(good "two-lists"
  (define pairs (map cons '(a b c d) '(1 2 3 4)))
  pairs
  ((a . 1) (b . 2) (c . 3) (d . 4)))
(good "local-helper"
  (: fold-left (All (A B) (-> (-> A B B) B (Listof A) B)))
  (define (fold-left f b l) (if (null? l) b (fold-left f (f (car l) b) (cdr l))))
  (: total (-> (Listof Integer) Integer))
  (define (total l)
    (define (add a b) (+ a b))
    (fold-left add 0 l))
  (total '(1 2 3))
  6)

(test-end)
