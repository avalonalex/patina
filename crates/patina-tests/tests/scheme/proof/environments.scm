;; Two environments of `(patina proof)` in one program, and one environment before
;; and after something that failed.
;;
;; A term has no environment of its own, so the same term can be right in one and
;; wrong in the other.  A kernel that remembers what it has found out must remember
;; it with the environment, or only until the question is answered.  This one remembers, for one
;; question, the values of `let` that it has checked, calls that were different, and what became
;; of a part of a declaration at the levels it was last used at.  The second kernel (scripts/proof/second/) remembers constants for one
;; question.  check_kernel.py lets both keep things too long, and then some of these rows must
;; fail.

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
;; One question, asked before and after something changed
;; ---------------------------------------------------------------------------

;; `of-pair` computes on a pair of proofs that is written out, and not on one that has only a
;; name.  So these two calls are equal only if their arguments are: the numbers, and then two
;; proofs of one statement.  Whoever looks up that the arguments differed gets no second chance.
(define (with-pairs . more)
  (let ((env (start)))
    (for-each (lambda (d) (run-core env d))
              `((inductive And () 2 (-> Prop Prop Prop) (And.intro (forall ((p Prop) (q Prop)) (-> p q (And p q)))))
                (axiom T () (-> Nat Prop)) (axiom t () (forall ((i Nat)) (T i)))
                (axiom named () (forall ((i Nat)) (And (T i) (T i))))
                (def of-pair () (forall ((i Nat)) (-> (And (T i) (T i)) Nat))
                  (fun ((i Nat) (h (And (T i) (T i))))
                    ((@ And.rec 1) (T i) (T i) (fun ((h (And (T i) (T i)))) Nat) (fun ((a (T i)) (b (T i))) 0) h)))
                ,@more))
    env))
(define by-name (core->term '(of-pair 3 (named 3))))
(define written-out (core->term '(of-pair n (And.intro (T n) (T n) (t n) (t n)))))
(define (same-in? env)
  (guard (e ((error-object? e) (error-object-message e))) (def-eq? env by-name written-out)))
(test-equal "n is 2 here and 3 there" '(#f #t #f #t)
  (let ((two (with-pairs '(def n () Nat 2))) (three (with-pairs '(def n () Nat 3))))
    (map same-in? (list two three two three))))
(test-equal "n is declared after the first time" '(accepted #t)
  (let* ((env (with-pairs))
         (before (same-in? env))
         (declared (declare! env '(def n () Nat 3))))
    (list declared (same-in? env))))
(test-equal "a declaration compares the two and is refused, and another n is declared" (list mismatch 'accepted #t)
  (let* ((env (with-pairs '(def n () Nat 2)))
         (first (outcome (add-theorem! env 'a '() (core->term `((@ Eq 1) Nat ,(term->core by-name) ,(term->core written-out)))
                                       (core->term `((@ Eq.refl 1) Nat ,(term->core by-name))))))
         (env (with-pairs))
         (second (declare! env '(def n () Nat 3))))
    (list first second (same-in? env))))
;; The value of a `let` is checked once, and its type is known for the rest of the question.
(test-equal "the value of a let, before and after it is declared, and where it is something else"
  (list unknown 'Nat mismatch 'Nat)
  (let ((t (core->term '(let ((x Nat m)) x))) (env (start)) (other (start)))
    (run-core other '(axiom m () Prop))
    (let* ((ask (lambda (env) (guard (e ((error-object? e) (error-object-message e))) (term->core (infer env t)))))
           (before (ask env)))
      (run-core env '(axiom m () Nat))
      (let* ((there (ask env)) (here (ask other))) (list before there here (ask env))))))
(test-equal "the kernel gives up, and is asked again" '("(kernel) gave up; steps allowed:" #t)
  (let ((env (with-pairs '(def n () Nat 3))))
    (set-step-limit! 20)
    (let ((first (same-in? env)))
      (set-step-limit! 5000000)
      (list first (same-in? env)))))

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
;; Within a question each part of a declaration keeps the copy for the levels it was last used at.
(run-core here '(def S (u) (Sort (succ (succ u))) (Sort (succ u))))
(run-core there '(def S (u) (Sort (succ u)) (Sort u)))
(define (ask question env level)
  (guard (e ((error-object? e) (error-object-message e)))
    (term->core (question env (core->term `(@ S ,level))))))
(test-equal "one definition at two levels in turn, here and there" '((Type 1) Type (Type 1) Prop Type (Type 1))
  (map (lambda (env level) (ask whnf env level)) (list here there here there here here) '(1 1 1 0 0 1)))
(test-equal "the type and the value of one definition at one level" '((Type 2) (Type 1) (Type 2) (Type 1))
  (map (lambda (question) (ask question here 1)) (list infer whnf infer whnf)))
(define (both a b)
  (guard (e ((error-object? e) (error-object-message e))) (def-eq? here (core->term a) (core->term b))))
(test-equal "at two levels in one question" '(#f #t #f)
  (list (both '(@ S 0) '(@ S 1)) (both '(-> (@ S 0) (@ S 1) (@ S 0)) '(-> Type (Type 1) Type))
        (both '(-> (@ S 0) (@ S 1) (@ S 0)) '(-> Type (Type 1) (Type 1)))))
;; The value is one term, but u is the first parameter here and the second there.
(let ((value (core->term '(Sort u))) (type (core->term '(Sort (succ u)))))
  (add-definition! here 'S1 '(u v) type value)
  (add-definition! here 'S2 '(v u) type value))
(test-equal "one term is the value of two definitions" '(#f #t)
  (list (both '(@ S1 0 1) '(@ S2 0 1)) (both '(@ S1 0 1) '(@ S2 1 0))))
;; To find what became of a definition at other levels takes steps.  The second time it must take as
;; many, or a program would be accepted in one order of its declarations and not in another.
(run-core here '(def L0 (u) Nat 0))
(let loop ((i 1))
  (if (<= i 20)
      (let ((name (lambda (i) (string->symbol (string-append "L" (number->string i))))))
        (run-core here `(def ,(name i) (u) Nat (@ ,(name (- i 1)) (max u (succ u)))))
        (loop (+ i 1)))))
(test-equal "who gave up gives up again" '(#t "(kernel) gave up; steps allowed:" #t)
  (let ((ask (lambda (limit)
               (set-step-limit! limit)
               (let ((answer (both '(@ L20 1) 0))) (set-step-limit! 5000000) answer))))
    (let* ((enough (let loop ((limit 100)) (if (or (eq? (ask limit) #t) (> limit 100000)) limit (loop (+ limit 100)))))
           (first (ask 5000000)))
      (list first (ask (- enough 100)) (ask enough)))))
;; Replaced all at once, and not one after the other: then u and v would both be v.
(run-core here '(def first (u v) (-> (Type u) (Type v) (Type u)) (fun ((A (Type u)) (B (Type v))) A)))
(test-equal "parameters that change places" 'accepted
  (declare! here '(theorem swapped (u v)
                    (forall ((A (Type v)) (B (Type u))) ((@ Eq (succ (succ v))) (Type v) ((@ first v u) A B) A))
                    (fun ((A (Type v)) (B (Type u))) ((@ Eq.refl (succ (succ v))) (Type v) A)))))

(test-end)
