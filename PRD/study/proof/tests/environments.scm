;;; One term can be used in two environments, or before and after a declaration
;;; that failed.  A kernel that remembers anything must remember it with the
;;; environment.  This one remembers nothing so far, and passes for that reason.
(import (scheme base) (scheme write) (scheme read) (scheme file) (scheme process-context) (patina proof kernel) (patina proof core))
(define (read-all file)
  (call-with-input-file file
    (lambda (p) (let loop ((acc '())) (let ((x (read p))) (if (eof-object? x) (reverse acc) (loop (cons x acc))))))))
(define good (read-all (cadr (command-line))))
(define (fresh-env) (let ((env (make-environment))) (for-each (lambda (d) (run-core env d)) good) env))
(define wrong 0)
(define (expect what wanted thunk)
  (let ((got (guard (e ((error-object? e) (error-object-message e))) (thunk) #t)))
    (if (not (if wanted (eq? got #t) (string? got)))
        (begin (set! wrong (+ wrong 1)) (display "WRONG: ") (display what) (display " -> ") (write got) (newline)))))
(define env1 (fresh-env)) (define env2 (fresh-env))

;; 1. The same term object in two environments that disagree about a name.
(run-core env1 '(def foo () Nat 1)) (run-core env2 '(def foo () Nat 2))
(define stmt (core->term '((@ Eq 1) Nat (Nat.add foo 1) 2)))
(define proof (core->term '((@ Eq.refl 1) Nat 2)))
(expect "foo is 1 here" #t (lambda () (add-theorem! env1 't1 '() stmt proof)))
(expect "foo is 2 there" #f (lambda () (add-theorem! env2 't1 '() stmt proof)))
(expect "foo is 1 here, again" #t (lambda () (add-theorem! env1 't2 '() stmt proof)))

;; 2. A type that fails half way, then another of the same name.
(expect "second constructor is bad" #f
        (lambda () (run-core env1 '(inductive tri () 0 Type (ta tri) (tb (-> (-> tri Nat) tri))))))
(expect "a name of the failed type is unknown" #f (lambda () (run-core env1 '(def x1 () tri ta))))
(run-core env1 '(inductive tri () 0 Type (tb tri) (ta (-> Nat tri))))
(run-core env1 '(def f () (-> tri Nat) (fun ((t tri)) ((@ tri.rec 1) (fun ((t tri)) Nat) 7 (fun ((n Nat)) n) t))))
(expect "the new tb computes" #t (lambda () (run-core env1 '(theorem x2 () ((@ Eq 1) Nat (f tb) 7) ((@ Eq.refl 1) Nat 7)))))
(expect "the new ta computes" #t (lambda () (run-core env1 '(theorem x3 () ((@ Eq 1) Nat (f (ta 5)) 5) ((@ Eq.refl 1) Nat 5)))))
(expect "the old order of constructors is gone" #f (lambda () (run-core env1 '(theorem x4 () ((@ Eq 1) Nat (f tb) 5) ((@ Eq.refl 1) Nat 5)))))

;; 3. One term object used under a failed type and then under a good one.
(define uses-quad (core->term 'quad))
(expect "quad is not there" #f (lambda () (add-definition! env1 'q1 '() (core->term 'Type) uses-quad)))
(run-core env1 '(def quad () Type Nat))
(expect "quad is there" #t (lambda () (add-definition! env1 'q1 '() (core->term 'Type) uses-quad)))
(expect "quad is nat" #t (lambda () (add-definition! env1 'q2 '() uses-quad (core->term 3))))

;; 4. One constant at several levels, equal ones written differently.
(run-core env1 '(axiom U (u v) (Type (max u v))))
(expect "max u v and max v u" #t (lambda () (run-core env1 '(def lv (u v) (-> (@ U u v) (@ U u v)) (fun ((x (@ U u v))) x)))))
(expect "U u v is not U v u" #f (lambda () (run-core env1 '(def lw (u v) (-> (@ U u v) (@ U v u)) (fun ((x (@ U u v))) x)))))
(expect "U (max u u) v is U u v" #t (lambda () (run-core env1 '(def lx (u v) (-> (@ U (max u u) v) (@ U u v)) (fun ((x (@ U u v))) x)))))
(expect "levels are counted, too few" #f (lambda () (run-core env1 '(def ly (u v) (Type (max u v)) (@ U u)))))
(expect "levels are counted, too many" #f (lambda () (run-core env1 '(def lz (u v) (Type (max u v)) (@ U u v u)))))
(expect "after a good use, too few again" #f (lambda () (run-core env1 '(def ly2 (u v) (Type (max u v)) (@ U)))))
;; 5. A definition's level parameters are replaced all at once, not one after another.
(run-core env1 '(def pick-type (u v) (-> (Type u) (Type v) (Type u)) (fun ((A (Type u)) (B (Type v))) A)))
(expect "swapped names" #t (lambda () (run-core env1 '(theorem lsw (u v) (forall ((A (Type v)) (B (Type u))) ((@ Eq (succ (succ v))) (Type v) ((@ pick-type v u) A B) A))
                                          (fun ((A (Type v)) (B (Type u))) ((@ Eq.refl (succ (succ v))) (Type v) A))))))
(display (if (= wrong 0) "environments: all as expected" "environments: TROUBLE")) (newline)
