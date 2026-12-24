;;; write-ladder.scm LADDER OUT: run the ladder, then write down every
;;; declaration it left behind, for needs.scm to check again.
(import (scheme base) (scheme file) (scheme read) (scheme eval) (scheme process-context)
        (patina proof) (patina proof file))
(define args (command-line))
(define here (environment '(scheme base) '(patina proof)))
(call-with-input-file (cadr args)
  (lambda (p)
    (read p)                            ; the import
    (let loop ((x (read p)))
      (if (not (eof-object? x)) (begin (eval x here) (loop (read p)))))))
(call-with-output-file (car (cddr args))
  (lambda (p) (write-declarations (proof-environment) p)))
