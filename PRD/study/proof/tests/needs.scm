;;; needs.scm DECLARATIONS: check each declaration of a file, and list those that
;;; are refused.  A refused one is believed anyway, so that what comes after it
;;; is judged for itself.  Run it with a kernel that lacks a rule to see what
;;; the rule is for.
(import (scheme base) (scheme write) (scheme file) (scheme read) (scheme process-context)
        (patina proof kernel) (patina proof file))
(define env (make-environment))
(define total 0)
(define refused '())
(call-with-input-file (cadr (command-line))
  (lambda (p)
    (read p)                            ; the version of the format
    (let loop ((x (read p)))
      (if (not (eof-object? x))
          (begin
            (set! total (+ total 1))
            (guard (e ((error-object? e)
                       (set! refused (cons (if (pair? (cdr x)) (cadr x) (car x)) refused))
                       (guard (e ((error-object? e) #f))
                         (add-datum! env (list 'axiom (cadr x) (car (cddr x)) (cadr (cddr x)))))))
              (add-datum! env x))
            (loop (read p)))))))
(display (length refused)) (display " of ") (display total) (display " refused: ")
(write (reverse refused)) (newline)
