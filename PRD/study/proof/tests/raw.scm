;;; Terms no reader would make: loose bound variables and free variables, in
;;; every place a declaration has for a term.  Each must be refused.  An open
;;; term has no meaning of its own, and more than one proof of False in Lean's
;;; history came from letting one in.
(import (scheme base) (scheme write) (patina proof kernel) (patina proof core))
(define env (make-environment))
(run-core env '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat))))
(define nat (core->term 'Nat))
(define prop (core->term 'Prop))
(define (arrow a b) (mk-pi 'x a b 'explicit))
(define free (fresh-fvar 'x nat))
(define false (fresh-fvar 'p prop))
(define proof (fresh-fvar 'h false))

(define (try what thunk)
  (display what) (display ": ")
  (display (guard (e ((error-object? e) (error-object-message e))) (thunk) "*** ACCEPTED ***"))
  (newline))

(try "loose, in an axiom" (lambda () (add-axiom! env 'a '() (arrow nat (mk-bvar 1)))))
(try "loose, in a definition's type" (lambda () (add-definition! env 'a '() (mk-bvar 0) nat)))
(try "loose, in a definition's value" (lambda () (add-definition! env 'a '() nat (mk-bvar 0))))
(try "loose, under a binder"
     (lambda () (add-definition! env 'a '() (arrow nat nat) (mk-lam 'x nat (mk-bvar 1) 'explicit))))
(try "loose, 2^64 binders out"
     (lambda () (add-definition! env 'a '() nat (mk-bvar 18446744073709551616))))
(try "loose, in a theorem's proof"
     (lambda () (add-theorem! env 'a '() (core->term '(forall ((p Prop)) (-> p p))) (mk-bvar 0))))
(try "loose, in an inductive type" (lambda () (add-inductive! env 'T '() 0 (arrow (mk-bvar 0) prop) '())))
(try "loose, in a constructor"
     (lambda () (add-inductive! env 'T '() 0 (core->term 'Type)
                                (list (cons 'T.mk (arrow (mk-bvar 0) (core->term 'T)))))))
(try "free, in an axiom" (lambda () (add-axiom! env 'a '() false)))
(try "free, in a definition's value" (lambda () (add-definition! env 'a '() nat free)))
(try "free, in a theorem and its proof" (lambda () (add-theorem! env 'a '() false proof)))
;; A proof of False that is nothing but a variable of that type.  Lean let in terms of
;; this kind for a while (issue 14484), and everything could be proved.
(let ((False (core->term '(forall ((p Prop)) p))))
  (try "free, in a theorem's proof" (lambda () (add-theorem! env 'a '() False (fresh-fvar 'h False)))))
(try "free, in a constructor"
     (lambda () (add-inductive! env 'T '() 0 (core->term 'Type)
                                (list (cons 'T.mk (arrow false (core->term 'T)))))))
(try "an unknown level, in a constructor"
     (lambda () (add-inductive! env 'T '() 0 (core->term '(Type 7))
                                (list (cons 'T.mk (core->term '(-> (Sort u) T)))))))
(try "minus one parameters" (lambda () (add-inductive! env 'T '() -1 (core->term 'Type) '())))
(try "half a parameter" (lambda () (add-inductive! env 'T '() 1/2 (core->term 'Type) '())))
(display (length (environment-declarations env)))
(display " declarations: Nat, its constructors and its recursor") (newline)
;; The name of a binder is for people only, so the kernel must not stumble over one.
(let ((U (mk-const 'U '())))
  (add-inductive! env 'U '() 0 (core->term 'Type) (list (cons 'U.mk (mk-pi '_ U U 'explicit)))))
(display "a binder without a name of its own is no reason to refuse: ")
(display (map declaration-name (list-tail (environment-declarations env) 4))) (newline)
;; type-of-checked is for terms that are known to be good, so it answers here.  It must
;; not answer for a loose variable, which has no type at all.
(try "type-of-checked, on a loose variable" (lambda () (type-of-checked env (mk-bvar 0))))
