;;; What `typed` does at a prompt or in a program: check, then run; or refuse, and run nothing.
(import (scheme base) (scheme write) (patina typed))
(define (try thunk)
  (call-with-current-continuation
   (lambda (k)
     (with-exception-handler (lambda (e) (k (begin (display (error-object-message e)) (newline))))
                             (lambda () (write (thunk)) (newline))))))
(define said (open-output-string))
(define-syntax quietly
  (syntax-rules () ((_ e) (parameterize ((current-error-port said)) (try (lambda () e))))))

(typed
  (: double (-> Integer Integer))
  (define (double n) (* 2 n))
  (write (double 21)) (newline))
(typed
  (define-type Pair (Pairof Integer Integer))
  (: swap (-> Pair Pair))
  (define (swap p) (cons (cdr p) (car p)))
  (write (swap '(1 . 2)))
  (newline))
(typed (write (double (car (swap (cons 1 2))))) (newline))
(define-syntax refused
  (syntax-rules ()
    ((_ form ...)
     (begin (display (if (check-forms '(form ...)) "accepted" "refused")) (newline) (newline)))))
(refused (double "x"))
(refused (define (double n) n))        ; the type line of double stands, and other code relies on it
(refused (: double (-> Any Any)) (define (double n) n))
(refused (: double (-> Integer Integer)) (define (double n) (+ n n)))   ; this is fine
(refused (define pi 3) (define pi 4))
(refused (define (unused x) (car x)))
(refused (define (never-ends x) (never-ends x)) (never-ends 1) (display "after"))
(refused (trust (car '()) Integer))
(refused (ann 5 String))
(quietly (typed (display "not shown") (car 5)))
(write (string? (get-output-string said))) (newline)
