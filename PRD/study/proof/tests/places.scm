;;; A term has parts, and whatever is done to terms must look into all of them.
;;; Two things can stand in each part here, a variable and something with a level
;;; parameter, and one part stands in another.  The questions: does the door notice
;;; what does not belong there, and do binding, filling in and changing levels reach
;;; the place?  A kernel that forgets one place looks healthy for a long time.
(import (scheme base) (scheme cxr) (scheme write) (scheme process-context) (patina proof kernel))
(define nat (mk-const 'Nat '()))
(define zero (mk-const 'Nat.zero '()))
;; A part: its name, how many binders it is under, and the term around it.
(define parts
  (list (list "a function" 0 (lambda (x) (mk-app x zero)))
        (list "an argument" 0 (lambda (x) (mk-app zero x)))
        (list "the type of a fun" 0 (lambda (x) (mk-lam 'y x zero 'explicit)))
        (list "the body of a fun" 1 (lambda (x) (mk-lam 'y nat x 'explicit)))
        (list "the type of a forall" 0 (lambda (x) (mk-pi 'y x zero 'explicit)))
        (list "the body of a forall" 1 (lambda (x) (mk-pi 'y nat x 'explicit)))
        (list "the type of a let" 0 (lambda (x) (mk-let 'y x zero zero)))
        (list "the value of a let" 0 (lambda (x) (mk-let 'y nat x zero)))
        (list "the body of a let" 1 (lambda (x) (mk-let 'y nat zero x)))))
(define places
  (append parts
          (apply append
                 (map (lambda (p)
                        (map (lambda (q)
                               (list (string-append (car q) " in " (car p))
                                     (+ (cadr p) (cadr q))
                                     (lambda (x) ((caddr p) ((caddr q) x)))))
                             parts))
                      parts))))

;; Equal as written.
(define (same? a b)
  (and (= (term-range a) (term-range b)) (eq? (term-open? a) (term-open? b))
       (cond ((bvar? a) (and (bvar? b) (= (bvar-index a) (bvar-index b))))
             ((fvar? a) (and (fvar? b) (eqv? (fvar-id a) (fvar-id b))))
             ((sort? a) (and (sort? b) (level=? (sort-level a) (sort-level b))))
             ((const? a) (and (const? b) (eq? (const-name a) (const-name b))
                              (let loop ((x (const-levels a)) (y (const-levels b)))
                                (or (null? x) (and (level=? (car x) (car y))
                                                   (loop (cdr x) (cdr y)))))))
             ((app? a) (and (app? b) (same? (app-fn a) (app-fn b)) (same? (app-arg a) (app-arg b))))
             ((let? a) (and (let? b) (same? (let-type a) (let-type b))
                            (same? (let-value a) (let-value b)) (same? (let-body a) (let-body b))))
             (else (and (eq? (lam? a) (lam? b)) (same? (binder-type a) (binder-type b))
                        (same? (binder-body a) (binder-body b)))))))

(define env (make-environment))
;; What the door says to a term, in a definition's type and in its value.
(define (says message t)
  (define (refusal thunk)
    (guard (e ((error-object? e) (error-object-message e))) (thunk) "accepted"))
  (and (equal? message (refusal (lambda () (add-axiom! env 'a '() t))))
       (equal? message (refusal (lambda () (add-definition! env 'a '() (mk-sort level-zero) t))))))

(define wrong 0)
(define (expect place what ok?)
  (if (not ok?)
      (begin (set! wrong (+ wrong 1))
             (display "WRONG: ") (display what) (display ", ") (display place) (newline))))
(define x (fresh-fvar 'x nat))
(define two (level-succ (level-succ level-zero)))
(define u (level-param 'u))
(define (at-u l) (mk-app x (mk-sort l)))                ; with a variable beside it
(define (first-u l) (mk-const 'c (list l level-zero)))
(define (last-u l) (mk-const 'c (list level-zero l)))
(for-each
 (lambda (p)
   (let ((place (car p)) (depth (cadr p)) (around (caddr p)))
     (define (loose i) (around (mk-bvar (+ depth i))))
     (define (level-changed term)
       (same? (around (term two))
              (instantiate-level-params (around (term u)) '(v u) (list level-zero two))))
     (expect place "a free variable is let in" (says "(kernel) free variable" (around x)))
     (expect place "a loose variable is let in" (says "(kernel) loose bound variable" (loose 0)))
     (expect place "an unknown level is let in"
             (and (says "(kernel) undeclared universe parameter" (around (mk-sort u)))
                  (says "(kernel) undeclared universe parameter" (around (first-u u)))
                  (says "(kernel) undeclared universe parameter" (around (last-u u)))))
     (expect place "how far out a variable points" (= (term-range (loose 2)) 3))
     (expect place "binding" (same? (loose 0) (abstract (around x) x)))
     (expect place "binding, another variable stays"
             (same? (around x) (abstract (around x) (fresh-fvar 'x nat))))
     (expect place "filling in" (same? (around x) (instantiate (loose 0) x)))
     (expect place "filling in the second of three"
             (same? (around x) (instantiate* (loose 1) (list nat x zero))))
     (expect place "changing a level" (level-changed mk-sort))
     (expect place "changing a level beside a variable" (level-changed at-u))
     (expect place "changing the first of two levels" (level-changed first-u))
     (expect place "changing the last of two levels" (level-changed last-u))))
 places)
(display (length places)) (display " places in terms, ")
(display wrong) (display " mistakes") (newline)
(if (> wrong 0) (exit 1))
