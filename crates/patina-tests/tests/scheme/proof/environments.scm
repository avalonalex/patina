;; Two environments of `(patina proof)` in one program, and one environment before
;; and after something that failed.
;;
;; A term has no environment of its own, so the same term can be right in one and
;; wrong in the other.  A kernel that remembers what it has found out must remember
;; it with the environment.  This one remembers nothing so far, and passes for that
;; reason.  The second kernel (scripts/proof/second/) remembers constants while it answers
;; one question.  check_kernel.py lets it keep them, and then some of these rows must fail.

(import (scheme base) (scheme cxr) (patina proof kernel) (patina proof core) (srfi 64))

(test-begin "proof environments")

(define-syntax outcome
  (syntax-rules ()
    ((_ body ...) (guard (e ((error-object? e) (error-object-message e))) body ... 'accepted))))
(define mismatch "(kernel) type mismatch:")
(define unknown "(kernel) unknown constant")

(define (start)
  (let ((env (make-environment)))
    (for-each
     (lambda (d) (run-core env d))
     '((inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
         (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
       (inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))))
    env))
(define here (start))
(define there (start))
(define (declare! env d) (outcome (run-core env d)))
;; Is (a = b) by computing, here?
(define (equals? a b)
  (declare! here `(theorem ,(string->symbol (string-append "t" (number->string (length (environment-declarations here)))))
                    () ((@ Eq 1) Nat ,a ,b) ((@ Eq.refl 1) Nat ,b))))

;; ---------------------------------------------------------------------------
;; One term, two environments that disagree about a name
;; ---------------------------------------------------------------------------

(run-core here '(def foo () Nat 1))
(run-core there '(def foo () Nat 2))
(define statement (core->term '((@ Eq 1) Nat (Nat.succ foo) 2)))
(define proof (core->term '((@ Eq.refl 1) Nat 2)))
(test-equal "foo is 1 here" 'accepted (outcome (add-theorem! here 'a1 '() statement proof)))
(test-equal "foo is 2 there" mismatch (outcome (add-theorem! there 'a1 '() statement proof)))
(test-equal "foo is 1 here, asked again" 'accepted (outcome (add-theorem! here 'a2 '() statement proof)))
(test-equal "what is declared here is not there" '(#t #f)
  (map (lambda (env) (declaration? (environment-ref env 'a1))) (list here there)))
(test-equal "a type of the other environment" '(accepted "(kernel) unknown constant")
  (begin
    (run-core here '(inductive only-here () 0 Type (oh only-here)))
    (map (lambda (env) (declare! env '(def b1 () only-here oh))) (list here there))))

;; ---------------------------------------------------------------------------
;; A type that fails half way, and then another of the same name
;; ---------------------------------------------------------------------------

(test-equal "its second constructor is wrong" "(kernel) the type occurs to the left of an arrow"
  (declare! here '(inductive two () 0 Type (ta two) (tb (-> (-> two Nat) two)))))
(test-equal "its first constructor is not there" unknown (declare! here '(def c1 () two ta)))
(run-core here '(inductive two () 0 Type (tb two) (ta (-> Nat two))))
(run-core here '(def f () (-> two Nat)
                  (fun ((t two)) ((@ two.rec 1) (fun ((t two)) Nat) 7 (fun ((n Nat)) n) t))))
(test-equal "the second type computes, and in its own order" `(accepted accepted ,mismatch)
  (list (equals? '(f tb) 7) (equals? '(f (ta 5)) 5) (equals? '(f tb) 5)))
;; The first time it is a type for each number, and the second time a type.
(test-equal "a type that fails, and then one of the same name and another kind"
  '("(kernel) the type occurs to the left of an arrow" accepted accepted)
  (let* ((first (declare! here '(inductive three () 0 (-> Nat Type) (three.a (-> (-> (three 0) Nat) (three 0))))))
         (second (declare! here '(inductive three () 0 Type (three.a three))))
         (used (declare! here '(def c2 () three three.a))))
    (list first second used)))

;; ---------------------------------------------------------------------------
;; One term before and after its name is declared
;; ---------------------------------------------------------------------------

(define type (core->term 'Type))
(define later (core->term 'later))
(test-equal "before" unknown (outcome (add-definition! here 'd1 '() type later)))
(run-core here '(def later () Type Nat))
(test-equal "after, as a value and as a type" '(accepted accepted)
  (list (outcome (add-definition! here 'd1 '() type later))
        (outcome (add-definition! here 'd2 '() later (core->term 3)))))

;; ---------------------------------------------------------------------------
;; One constant at several levels
;; ---------------------------------------------------------------------------

(run-core here '(axiom U (u v) (Type (max u v))))
(define (from-to a b)
  (outcome (infer here (core->term `((fun ((g (-> ,a ,b))) g) (fun ((x ,a)) x))))))
(test-equal "levels that are written differently and equal" '(accepted accepted)
  (list (from-to '(@ U u v) '(@ U u v)) (from-to '(@ U (max u u) v) '(@ U u v))))
(test-equal "levels that are not equal, after that" mismatch (from-to '(@ U u v) '(@ U v u)))
(test-equal "a level too few and too many, after that"
  '("(kernel) wrong number of universe levels" "(kernel) wrong number of universe levels")
  (list (outcome (infer here (core->term '(@ U u)))) (outcome (infer here (core->term '(@ U u v u))))))
;; Replaced all at once, and not one after the other: then u and v would both be v.
(run-core here '(def first (u v) (-> (Type u) (Type v) (Type u)) (fun ((A (Type u)) (B (Type v))) A)))
(test-equal "parameters that change places" 'accepted
  (declare! here '(theorem swapped (u v)
                    (forall ((A (Type v)) (B (Type u))) ((@ Eq (succ (succ v))) (Type v) ((@ first v u) A B) A))
                    (fun ((A (Type v)) (B (Type u))) ((@ Eq.refl (succ (succ v))) (Type v) A)))))

(test-end)
