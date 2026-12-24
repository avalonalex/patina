;;; write-recursors.scm CHECK.SCM: check the list `good` in that test, then print
;;; every recursor that the kernel made for it, for ask_lean.py to compare with Lean's.
;;;   (name (level parameter ...) type parameters indices cases K? ((constructor right-hand-side) ...))
(import (scheme base) (scheme read) (scheme file) (scheme write) (scheme process-context)
        (patina proof kernel) (patina proof core))
(define env (make-environment))
(for-each
 (lambda (d) (run-core env d))
 (call-with-input-file (cadr (command-line))
   (lambda (p)
     (let loop ((x (read p)))
       (if (and (eq? (car x) 'define) (eq? (cadr x) 'good))
           (cadr (list-ref x 2))        ; (define good (quote (declaration ...)))
           (loop (read p)))))))
(for-each
 (lambda (d)
   (if (eq? (declaration-kind d) 'recursor)
       (let ((r (declaration-data d)))
         (write
          (list (declaration-name d) (declaration-params d) (term->core (declaration-type d))
                (recursor-nparams r) (recursor-nindices r) (recursor-nminors r)
                (if (recursor-k? r) 'K 'no)
                (map (lambda (rule) (list (car rule) (term->core (cdr rule)))) (recursor-rules r))))
         (newline))))
 (environment-declarations env))
