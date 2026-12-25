;;; gallery.scm PARADOX.SCM GUARD: run on a kernel without that guard, which weaken.scm
;;; has made.  Each proof of False that the guard is there to stop, in the list
;;; `paradoxes` of that test, must go through now.
;;;   (False (axiom ...) "what goes wrong")   it did, and rests on these axioms
;;;   (refused name "message" "what goes wrong")   it did not, and something is wrong
(import (scheme base) (scheme cxr) (scheme read) (scheme file) (scheme write) (scheme process-context)
        (patina proof kernel) (patina proof core))

(define guard-name (string->symbol (caddr (command-line))))
(define paradoxes
  (call-with-input-file (cadr (command-line))
    (lambda (p)
      (let loop ((x (read p)))
        (cond ((eof-object? x) (error "no list of paradoxes"))
              ((and (eq? (car x) 'define) (eq? (cadr x) 'paradoxes)) (cadr (caddr x)))
              (else (loop (read p))))))))
(define (declarations entry)
  (let ((ds (cdddr entry)))
    (if (symbol? ds) (declarations (assq ds paradoxes)) ds)))

(define (name-of d)
  (cond ((null? (cdr d)) (car d)) ((eq? (car d) 'claims) (name-of (caddr d))) (else (cadr d))))

;; Is `paradox` a theorem, and what it states the type without constructors?
(define (proof-of-false? env)
  (let ((d (environment-ref env 'paradox)))
    (and (declaration? d)
         (eq? (declaration-kind d) 'theorem)
         (const? (declaration-type d))
         (eq? (const-name (declaration-type d)) 'False)
         (null? (inductive-constructors (declaration-data (environment-ref env 'False)))))))
(define (try entry)
  (let ((env (make-environment)))
    (let loop ((ds (declarations entry)))
      (if (null? ds)
          (if (proof-of-false? env) (list 'False (axioms-used env 'paradox)) '(refused paradox "it is not a proof of False"))
          (or (guard (e ((error-object? e)
                         (list 'refused (name-of (car ds)) (error-object-message e))))
                (run-core env (car ds))
                #f)
              (loop (cdr ds)))))))

(define wrong #f)
(for-each
 (lambda (entry)
   (if (eq? (car entry) guard-name)
       (let ((r (try entry)))
         (if (eq? (car r) 'refused) (set! wrong #t))
         (write (append r (list (cadr entry))))
         (newline))))
 paradoxes)
(exit (not wrong))
