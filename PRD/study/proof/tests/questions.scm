;;; What the kernel answers when it is asked something, and no declaration can
;;; show whether the answer was right.
(import (scheme base) (scheme write) (scheme read) (scheme file) (scheme process-context)
        (patina proof kernel) (patina proof core))
(define env (make-environment))
(call-with-input-file (cadr (command-line))
  (lambda (p) (do ((d (read p) (read p))) ((eof-object? d)) (run-core env d))))
(define-syntax ask
  (syntax-rules ()
    ((_ what answer)
     (begin
       (display what) (display ": ")
       (write (guard (e ((error-object? e) (error-object-message e))) answer))
       (newline)))))
(define (normal x) (term->core (whnf env (core->term x))))
(define (same? x y) (def-eq? env (core->term x) (core->term y)))

;; Whoever asks for the statement of Quot.ind gets a proof, and all proofs are
;; equal.  So whether it computes shows only here.
(ask "Quot.ind computes"
     (normal '((@ Quot.ind 1) Nat same-parity (fun ((q z2)) True) (fun ((a Nat)) True.intro)
               ((@ Quot.mk 1) Nat same-parity 3))))
(ask "Quot.ind waits for its last argument"
     (normal '((@ Quot.ind 1) Nat same-parity (fun ((q z2)) True) (fun ((a Nat)) True.intro))))
;; A recursor without its last argument cannot begin, and equals the function that supplies one.
(define predecessor '((@ Nat.rec 1) (fun ((n Nat)) Nat) 0 (fun ((n Nat) (r Nat)) n)))
(ask "a recursor waits for its number" (normal predecessor))
(ask "a recursor without its number is a function"
     (same? predecessor `(fun ((n Nat)) ,(append predecessor '(n)))))
;; The proof never finishes, so a kernel that computes it does not answer.
(ask "a pair is taken out of a proof that never ends"
     (normal '((@ And.rec 1) True True (fun ((h (And True True))) Nat) (fun ((a True) (b True)) 3)
               (omega (And True True) two-truths))))
(ask "two proofs of one statement" (same? 'True.intro '(omega True True.intro)))
(ask "proofs of two statements" (same? 'True.intro '(fun ((p Prop) (h p)) h)))
(ask "two statements" (same? 'True '(forall ((p Prop)) (-> p p))))

;; What a declaration rests on.
(for-each (lambda (name) (run-core env `(axiom ,name () Nat)))
          '(in-statement in-function in-argument in-binder in-let-type in-let-value in-let-body))
(run-core env '(axiom some-type () Type))
(run-core env '(def Number () (-> Nat Type) (fun ((n Nat)) Nat)))      ; whatever n is
(run-core env '(theorem everywhere () ((fun ((n Nat)) True) in-statement)
                 ((fun ((n Nat) (m Nat)) True.intro)
                  (let ((x (Number in-let-type) in-let-value)) in-let-body)
                  ((fun ((n Nat) (y (Number in-binder))) in-function) 0 in-argument))))
(run-core env '(inductive holds () 0 Type (holds.mk (-> some-type holds))))
(run-core env '(def in-a-constructor () Type holds))
(ask "axioms in all places of a theorem" (axioms-used env 'everywhere))
(ask "an axiom in a constructor of a type in the value" (axioms-used env 'in-a-constructor))
(ask "an axiom rests on itself" (axioms-used env 'some-type))
(ask "no axiom" (axioms-used env 'add-comm))
(ask "a name that nothing has" (axioms-used env 'nobody))
