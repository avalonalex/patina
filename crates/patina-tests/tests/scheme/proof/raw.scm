;; Terms no reader would make: loose bound variables, free variables and universe
;; parameters that nobody declared, in every place that a declaration has for a
;; term.  `(patina proof)`'s kernel must refuse each of them.
;;
;; Such a term has no meaning of its own, and more than one proof of `False` in the
;; history of proof checkers came from letting one in.

(import (scheme base) (scheme cxr) (patina proof kernel) (patina proof core) (srfi 64))

(test-begin "proof raw terms")

(define env (make-environment))
(run-core env '(axiom Nat () Type))
(define nat (core->term 'Nat))
(define prop (core->term 'Prop))
(define zero (mk-const 'Nat.zero '()))
(define (arrow a b) (mk-pi 'x a b 'explicit))
(define free (fresh-fvar 'x nat))
(define false (fresh-fvar 'p prop))
(define proof (fresh-fvar 'h false))

(define-syntax outcome
  (syntax-rules ()
    ((_ body) (guard (e ((error-object? e) (error-object-message e))) body 'accepted))))
(define loose-variable "(kernel) loose bound variable")
(define free-variable "(kernel) free variable")
(define unknown-level "(kernel) undeclared universe parameter")

;; ---------------------------------------------------------------------------
;; In each kind of declaration
;; ---------------------------------------------------------------------------

(test-equal "loose, in an axiom" loose-variable
  (outcome (add-axiom! env 'a '() (arrow nat (mk-bvar 1)))))
(test-equal "loose, in a definition's type" loose-variable
  (outcome (add-definition! env 'a '() (mk-bvar 0) nat)))
(test-equal "loose, in a definition's value" loose-variable
  (outcome (add-definition! env 'a '() nat (mk-bvar 0))))
(test-equal "loose, under a binder" loose-variable
  (outcome (add-definition! env 'a '() (arrow nat nat) (mk-lam 'x nat (mk-bvar 1) 'explicit))))
;; Lean 4 keeps this number in 20 bits, and until 2025 it read one too large for
;; them as "none" (lean4#8554).  This kernel makes none above a million.
(test-equal "loose, a million binders out, and 2^64" (list loose-variable "(kernel) not an index")
  (map (lambda (i) (outcome (add-definition! env 'a '() nat (mk-bvar i)))) '(1000000 18446744073709551616)))
(test-equal "loose, in a theorem's proof" loose-variable
  (outcome (add-theorem! env 'a '() (core->term '(forall ((p Prop)) (-> p p))) (mk-bvar 0))))
(test-equal "free, in an axiom" free-variable (outcome (add-axiom! env 'a '() false)))
(test-equal "free, in a definition's type" free-variable
  (outcome (add-definition! env 'a '() false proof)))
(test-equal "free, in a definition's value" free-variable
  (outcome (add-definition! env 'a '() nat free)))
;; The hypothesis h : p proves p.  Without its context that is a proof of anything.
(test-equal "free, in a theorem and its proof" free-variable
  (outcome (add-theorem! env 'a '() false proof)))
(test-equal "an undeclared level, in a theorem's proof" unknown-level
  (outcome (add-theorem! env 'a '() (core->term '(forall ((p Prop)) (-> p p)))
                         (core->term '((fun ((A (Type u)) (p Prop) (h p)) h) (Sort u))))))
(test-equal "type-of-checked, on a loose variable" loose-variable
  (outcome (type-of-checked env (mk-bvar 0))))

;; ---------------------------------------------------------------------------
;; In every place in a term
;; ---------------------------------------------------------------------------

;; A place: its name, how many binders it is under, and the term around it.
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

;; The places where one of these is let in, or refused for another reason: in an
;; axiom's statement, and in a definition's value.
(define (let-in message culprit)
  (let loop ((ps places) (bad '()))
    (if (null? ps)
        bad
        (let* ((t ((caddr (car ps)) (culprit (cadr (car ps)))))
               (said (list (outcome (add-axiom! env 'a '() t))
                           (outcome (add-definition! env 'a '() prop t)))))
          (loop (cdr ps) (if (equal? said (list message message)) bad (cons (cons (caar ps) said) bad)))))))

(test-equal "places" 90 (length places))
(test-equal "a free variable" '() (let-in free-variable (lambda (depth) free)))
(test-equal "a loose variable" '() (let-in loose-variable mk-bvar))
(define u (level-param 'u))
(test-equal "an undeclared level" '() (let-in unknown-level (lambda (depth) (mk-sort u))))
(test-equal "an undeclared level, the first of a constant" '()
  (let-in unknown-level (lambda (depth) (mk-const 'c (list u level-zero)))))
(test-equal "an undeclared level, the last of a constant" '()
  (let-in unknown-level (lambda (depth) (mk-const 'c (list level-zero u)))))
;; Whether there is such a level at all is kept in a flag beside each term.
(test-equal "an undeclared level beside a free variable's place" '()
  (let-in unknown-level (lambda (depth) (mk-app nat (mk-sort (level-succ u))))))

(test-end)
