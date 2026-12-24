;;; write-recursors.scm CORPUS: check a corpus, then print every recursor the
;;; kernel made for it, for ask-lean.py to compare with Lean's.
;;;   (name (level parameter ...) type parameters indices cases K? ((constructor right-hand-side) ...))
(import (scheme base) (scheme read) (scheme file) (scheme write) (scheme process-context)
        (patina proof kernel) (patina proof core) (patina proof file))
(define env (make-environment))
(call-with-input-file (cadr (command-line))
  (lambda (p)
    (let loop ((d (read p)))
      (if (not (eof-object? d)) (begin (run-core env d) (loop (read p)))))))
(for-each
 (lambda (d)
   (if (eq? (declaration-kind d) 'recursor)
       (let ((r (declaration-data d)))
         (display
          (list (declaration-name d) (declaration-params d) (term->datum (declaration-type d))
                (recursor-nparams r) (recursor-nindices r) (recursor-nminors r)
                (if (recursor-k? r) 'K 'no)
                (map (lambda (rule) (list (car rule) (term->datum (cdr rule)))) (recursor-rules r))))
         (newline))))
 (environment-declarations env))
