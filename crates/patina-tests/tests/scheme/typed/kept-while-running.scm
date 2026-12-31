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

(run '(define (leave) (raise 'left)))
(test-equal "a form is left before its end" '(raised left)
  (car (run '(typed (believe leave (-> Integer)) (define never (leave))))))
(run '(define (go)
        (typed (: saved (U #f (-> (U Integer String) Nothing))) (define saved #f)
               (: keep (-> (U Integer String))) (define (keep) (call/cc (lambda (k) (set! saved k) "abc")))
               (: again (-> Void)) (define (again) (let ((k saved)) (set! saved #f) (if k (k 5) (if #f #f)))))
        (set! back again)
        (keep)))
(run '(define back #f))
;; Five forms are running when that happens: the one below, one that exports something else than what it gets from a
;; call, and one that stands in a procedure and runs three times, each inside of the last one.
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
(let ((answer (run '(typed (believe below (-> Integer (U Integer String))) (: x (U Integer String)) (define x (below 4))))))
  (test-equal "it is refused at its end" "typed: this program is refused, after it has run" (car answer))
  (test-equal "and that is the reason" #t
    (says? "while this form ran, a typed form was checked that keeps a continuation: it can come back here and give x another value"
           answer)))
(test-equal "so are all the others" '(4 #t)
  (car (run '(list (length refused) (equal? refused (make-list 4 "typed: this program is refused, after it has run"))))))
(test-equal "nobody can use what it defined" "typed: this program is refused, and was not run"
  (car (run '(typed (use x) (define s? (string? x)) (: h (-> Integer)) (define (h) (if s? (string-length x) 0))))))
(test-equal "a form that comes later, and says what x can be" 3
  (car (run '(begin (typed (believe go (-> (U Integer String))) (: y (U Integer String)) (define y (go))
                           (: size (-> Integer)) (define (size) (let ((v y)) (if (string? v) (string-length v) 0))))
                    (typed (use size) (size))))))
(test-equal "the form that was left disturbs nobody" 1 (car (run '(typed (define one 1) one))))

(test-end "typed-kept-while-running")
