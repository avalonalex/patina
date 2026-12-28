;; Lemmas of `(patina typed)` that are theorems of `(patina proof)` (#1313):
;;
;;   (define-lemma name type by theorem)
;;
;; This library asks the kernel whether the theorem proves what the type says.  Without it, no lemma is
;; accepted, and nobody pays for the proofs of others.  (statement-of '(-> (n : Natural) ...)) shows what
;; a theorem has to prove.  See PRD/typed/TYPED_DESIGN.md, chapter 15, and lemmas.scm.
;;
;; An experiment: until #1315 is finished, names here may change without notice.
(define-library (patina typed proof)
  (import (scheme base) (only (patina typed check) statement-of set-prover! code)
          (only (patina proof) declare! proof-environment)
          (prefix (patina proof kernel) k:))    ; chibi does not find all of them with `only`
  (export statement-of)
  (begin
    ;; The prover gets no names.  Nobody can declare Nat.add again, but a program can write
    ;; (notation! '+ 'Nat.mul), or tell the kernel of a constant with the name _root_.Nat.add.
    (define (word x)
      (cond ((assq x '((Nat . Nat) (Nat.succ . Nat.succ) (+ . Nat.add) (* . Nat.mul) (and . And) (or . Or)
                       (not . Not)))
             => (lambda (p) (k:mk-const (cdr p) '())))
            (else (k:mk-const 'Eq (list (k:level-succ k:level-zero))))))      ; of numbers
    (define (the-theorem x)             ; the same one that is asked for its axioms
      (let ((d (k:environment-ref (proof-environment) x)))
        (cond ((not d) (error "unknown name" x))
              ((pair? (k:declaration-params d)) (error "it is about more than numbers"))
              (else (k:mk-const x '())))))
    (set-prover!
     (lambda (statement-with as-written theorem)
       (guard (e ((error-object? e)
                  (list (list "the theorem" (code theorem) "has to prove" (code as-written))
                        (cons (error-object-message e)
                              (map (lambda (x) (code (if (k:term? x) theorem x))) (error-object-irritants e))))))
         (declare! 'example (list (statement-with word) (the-theorem theorem)))
         ;; The one axiom of the library itself is Lean's.  What else a proof rests on, somebody believes.
         (let next ((l (k:axioms-used (proof-environment) theorem)))
           (cond ((null? l) #t)
                 ((eq? 'Quot.sound (car l)) (next (cdr l)))
                 ((eq? 'sorry (car l)) (list (list "the proof of" (code theorem) "has a hole: sorry")))
                 (else (list (list "the theorem" (code theorem) "rests on the axiom" (code (car l)))
                             "if you believe it, say so: define a procedure that does nothing, and"
                             "write (believe ...) for its type")))))))))
