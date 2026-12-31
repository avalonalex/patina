;; A call/cc stands in no procedure of its typed form, but the form stands in one (#1561); chapter 16 of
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

(test-begin "typed-kept-in-a-procedure")

;; At the top this k is taken once, and goes back to this place only.
(test-equal "at the top" '(1 . "")
  (run '(typed (: old (U #f (-> Integer Nothing))) (define old #f)
               (: one Integer) (define one (call/cc (lambda (k) (set! old k) 1))) one)))
(run '(define (three) 3))
(test-equal "so a later form needs no line for what a call gives" '(3 . "")
  (run '(typed (believe three (-> Integer)) (define also-three (three)) also-three)))
;; This one is taken whenever somebody calls `go`.
(run '(define (go)
        (typed (: saved (U #f (-> (U Integer String) Nothing))) (define saved #f)
               (: v (U Integer String)) (define v (call/cc (lambda (k) (set! saved k) "abc"))))
        (if (string? v) (string-copy v) v)))
(test-equal "abc" (car (run '(go))))
(run '(typed (believe go (-> (U Integer String))) (: x (U Integer String)) (define x (go))))
(let ((answer (run '(typed (use x) (define s? (string? x)) (: h (-> Integer)) (define (h) (if s? (string-length x) 0))))))
  (test-equal "x can get another value" "typed: this program is refused, and was not run" (car answer))
  (test-equal "and that is the reason" #t
    (says? "x gets other values, and only the form that defines it sees when" answer)))

(test-end "typed-kept-in-a-procedure")
