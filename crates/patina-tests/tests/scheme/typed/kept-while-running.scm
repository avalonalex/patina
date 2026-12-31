;; A typed form is still running when another one is checked that keeps a continuation (#1561); chapter 16 of
;; docs/TYPED_LIBRARY.md.  The checker notes for all later forms that one keeps a continuation, so this needs a
;; process of its own, and stands not in again.scm.
(import (scheme base) (scheme write) (scheme eval) (scheme repl) (srfi 64))

(define here                            ; see again.scm
  (cond-expand (gauche (eval '(find-module 'r7rs.user) (interaction-environment)))
               (else (interaction-environment))))
(for-each (lambda (form) (eval form here)) '((import (scheme base)) (import (patina typed))))
(define (run form)                      ; the value or the message, and whether the checker has said this
  (let* ((said (open-output-string))
         (value (parameterize ((current-error-port said))
                  (guard (e ((error-object? e) (error-object-message e)) ((symbol? e) (list 'raised e)))
                    (eval form here)))))
    (cons value (get-output-string said))))
(define (says? line answer)
  (let next ((n 0))
    (cond ((> (+ n (string-length line)) (string-length (cdr answer))) (cdr answer))
          ((string=? line (string-copy (cdr answer) n (+ n (string-length line)))) #t)
          (else (next (+ n 1))))))

(test-begin "typed-kept-while-running")

(run '(define (go)
        (typed (: saved (U #f (-> (U Integer String) Nothing))) (define saved #f)
               (: keep (-> (U Integer String))) (define (keep) (call/cc (lambda (k) (set! saved k) "abc")))
               (: again (-> Void)) (define (again) (let ((k saved)) (set! saved #f) (if k (k 5) (if #f #f)))))
        (set! back again)
        (keep)))
(run '(define back #f))
;; Five forms are running when that happens: the one below, one that exports something else than what it gets from a
;; call, and one that stands in a procedure and runs three times, each inside of the last one.  The one that keeps the
;; continuation is refused, and all the others come to their end (#1573).
(run '(define refused '()))
(run '(define (note! message) (set! refused (cons message refused)) "abc"))
(run '(define (below n)
        (guard (e ((error-object? e) (note! (error-object-message e))))
          (cond ((= n 0) (go)) ((= n 4) (with-a-door)) (else (inside n))))))
(run '(define (inside n)
        (typed (believe n Integer) (believe below (-> Integer (U Integer String)))
               (: w (U Integer String)) (define w (below (- n 1))))
        w))
(run '(define (with-a-door)
        (typed (export size-of-it) (believe below (-> Integer (U Integer String)))
               (: v (U Integer String)) (define v (below 3))
               (: size-of-it (-> Integer)) (define (size-of-it) (let ((v v)) (if (string? v) (string-length v) 0))))
        "abc"))
(let ((answer (run '(begin (typed (believe below (-> Integer (U Integer String))) (: x (U Integer String)) (define x (below 4)))
                           (list x refused)))))
  (test-equal "the others come to their end" '("abc" ("typed: this program is refused, and was not run")) (car answer))
  (test-equal "and that is the reason" #t
    (says? "a typed form that has not come to its end defines w after a call, and this continuation can come back there: then w gets another value"
           answer)))
(test-equal "so what they have defined can be used" 3
  (car (run '(begin (typed (use x) (define s? (string? x)) (: h (-> Integer)) (define (h) (if s? (string-length x) 0)))
                    (typed (use h) (h))))))
;; A form with no such variable is no reason.  But then it is not known at its end what comes back into it (#1574).
(run '(define (keep-one)
        (typed (: k-of-it (U #f (-> Integer Nothing))) (define k-of-it #f)
               (: one Integer) (define one (call/cc (lambda (k) (set! k-of-it k) 1))))
        one))
(test-equal "what it defines are procedures and constants" '(#t . "")
  (run '(begin (typed (believe keep-one (-> Integer)) (: first (-> Integer)) (define (first) 1) (keep-one)
                      (: size (-> Integer)) (define (size) 3) (define name "abc"))
               #t)))
(let ((answer (run '(typed (define name (list 1 2)) (: g (-> Integer)) (define (g) (length name))))))
  (test-equal "one of them cannot be defined anew" #t
    (says? "a continuation can come back to the form that has defined this before, and then it is again what it was there"
           answer)))
(test-end "typed-kept-while-running")
