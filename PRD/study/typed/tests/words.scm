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
(typed (use double swap) (write (double (car (swap (cons 1 2))))) (newline))
(define-syntax refused
  (syntax-rules ()
    ((_ form ...)
     (begin (display (if (check-forms '(form ...)) "accepted" "refused")) (newline) (newline)))))
;; check-forms adds to one program, which is never run
(refused (: double (-> Integer Integer)) (define (double n) (* 2 n)))
(refused (double "x"))
(refused (define (double n) n))        ; the type line of double stands, and other code relies on it
(refused (: double (-> Any Any)) (define (double n) n))
(refused (: double (-> Integer Integer)) (define (double n) (+ n n)))   ; this is fine
;; a test whose answers something relies on, and one that only its own text asks
(refused (: small? (-> Integer Boolean)) (define (small? n) (< n 10))
         (: all-small? (-> (Listof Integer) Boolean))
         (define (all-small? l) (or (null? l) (and (small? (car l)) (all-small? (cdr l))))))
(refused (: small? (-> Integer Boolean)) (define (small? n) (< n 5)))
(refused (: all-small? (-> (Listof Integer) Boolean))
         (define (all-small? l) (if (pair? l) (and (small? (car l)) (all-small? (cdr l))) #t)))
(refused (define-record-type double (make-double) double?))
(refused (: later (-> (Listof Integer) Integer)) (define (later l) (if (pair? l) (car l) 0)))
(refused (: car (-> Any String)) (define (car x) "s"))
(refused (: cadr (-> Any String)) (define (cadr x) "s") (string-length (cadr 1)))
(refused (define pi 3) (define pi 4))
(refused (define (unused x) (car x)))
(refused (define (never-ends x) (never-ends x)) (never-ends 1) (display "after"))
(refused (trust (car '()) Integer))
(refused (ann 5 String))
(refused (define nothing (quote)))
(refused (: half (-> . Integer)) (define (half n) n))
(quietly (typed (display "not shown") (car 5)))
(write (string? (get-output-string said))) (newline)
;; what is guessed of a loop, round by round
(define rounds (open-output-string))
(watch-loops! #t)
(parameterize ((current-error-port rounds))
  (check-forms '((: longest (-> (Listof String) Natural))
                 (define (longest l)
                   (let loop ((l l) (n 0))
                     (if (null? l) n (loop (cdr l) (max n (string-length (car l))))))))))
(watch-loops! #f)
(display (get-output-string rounds))
