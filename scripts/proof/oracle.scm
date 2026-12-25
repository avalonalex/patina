;;; The kernel's side of oracle.py.  Reads cases from a file, and answers every declaration
;;; in them with one line.
;;;
;;;   (name declaration ...)   checked in the environment of that name, which is made when
;;;                            it is first used; `new` is another one each time
;;;   (levels a b)             the answers are a <= b, b <= a and a = b
;;;
;;; An answer is (ok constant ...), (refused message), (slow) or (crash message).  The
;;; constants are those that the kernel made by itself: (name parameters type), and for a
;;; recursor also (number ...), ((constructor rule) ...) and what the type may do.

(import (scheme base) (scheme cxr) (scheme file) (scheme read) (scheme write)
        (scheme process-context) (patina proof kernel) (patina proof core))

(set-step-limit! 300000)

(define (constant env name)
  (let* ((d (environment-ref env name)) (r (declaration-data d)))
    `(,name ,(declaration-params d) ,(term->core (declaration-type d))
      ,@(if (recursor-info? r)
            (list (list (recursor-nparams r) 1 (recursor-nminors r)     ; one motive
                        (recursor-nindices r) (recursor-k? r) (recursor-proofs? r) (recursor-eta r))
                  (map (lambda (rule) (list (car rule) (term->core (cdr rule)))) (recursor-rules r))
                  (inductive-features (declaration-data (environment-ref env (recursor-inductive r)))))
            '()))))

(define (made-by d)
  (case (car d)
    ((inductive) (list (string->symbol (string-append (symbol->string (cadr d)) ".rec"))))
    ((quotient) '(Quot Quot.mk Quot.lift Quot.ind))
    (else '())))

;; Whatever is neither the kernel's own refusal nor the reader's is a crash.
(define (complaint e)
  (let* ((m (if (error-object? e) (error-object-message e) "no error object"))
         (starts-with? (lambda (s) (and (>= (string-length m) (string-length s))
                                        (string=? (substring m 0 (string-length s)) s)))))
    (cond ((starts-with? "(kernel) gave up") '(slow))
          ((or (starts-with? "(kernel) ") (member m '("malformed" "not a level" "unknown declaration")))
           (list 'refused m))
          (else (list 'crash m)))))

(define-syntax say
  (syntax-rules ()
    ((_ answer) (begin (write (guard (e (#t (complaint e))) answer)) (newline) (flush-output-port)))))

(define environments '())
(define (environment-named name)
  (cond ((eq? name 'new) (make-environment))
        ((assq name environments) => cdr)
        (else (set! environments (cons (cons name (make-environment)) environments))
              (environment-named name))))

(define (run-case x)
  (if (eq? (car x) 'levels)
      (say (let ((a (core->level (cadr x))) (b (core->level (caddr x))))
             (list (level<=? a b) (level<=? b a) (level=? a b))))
      (let ((env (environment-named (car x))))
        (for-each (lambda (d) (say (begin (run-core env d)
                                          (cons 'ok (map (lambda (n) (constant env n)) (made-by d))))))
                  (cdr x)))))

(call-with-input-file (cadr (command-line))
  (lambda (port)
    (let loop ((x (read port)))
      (if (not (eof-object? x)) (begin (run-case x) (loop (read port)))))))
