;;; Lemmas: (define-lemma name type by theorem).
;;;
;;; A lemma is a procedure that does nothing, and whose type says something about its arguments.  Its
;;; type is not checked against a text.  It is translated into a statement of `(patina proof)`, and the
;;; kernel there says whether the theorem proves this statement.  So what one has to believe is the
;;; translation, and `(patina typed proof)` asks the kernel.  In a file nothing runs, and a lemma is
;;; one of the things that nobody has checked.
;;;
;;; Both sides have to read the line in the same way.  So it means what it would mean in an empty
;;; program, and its tests mention nothing but its own arguments.

;; type: (-> (x : Natural where test ...) ... (y : Void where test ...)).  In the statement each word of
;; `(patina proof)` is (word x): a program can give another meaning to the notation +, but not to
;; what the kernel calls _root_.Nat.add.  (no why x) does not come back.
(define (statement type word no)
  (define (term names)
    (lambda (e)
      (cond ((memq e names) e) ((and (exact-integer? e) (>= e 0)) e)
            ((symbol? e) (no "a test in it can only mention what the lemma takes, and not" e))
            ((and (list? e) (pair? e) (memq (car e) '(+ *)) (pair? (cdr e)))
             (fold (lambda (b a) (list (word (car e)) a b)) ((term names) (second e))
                   (map (term names) (cddr e))))
            (else (no "numbers are 0, 1, 2 ... there, with + and *, and this is something else:" e)))))
  (define (some names)                  ; a name for a number that is there
    (let try ((x 'k))
      (if (memq x names) (try (string->symbol (string-append (symbol->string x) "1"))) x)))
  (define (first-of t) (and (pair? t) (car t)))
  (define (test names)
    (lambda (t)
      (define (there-is what) (list 'exists (list (list (some names) ': (word 'Nat))) what))
      (define (same a b) (list (word '=) a b))
      (define (at-most a b) (there-is (same (list (word '+) a (some names)) b)))
      (define (less a b) (there-is (same (list (word '+) a (list (word 'Nat.succ) (some names))) b)))
      (define (all name l) (if (null? (cdr l)) (car l) (list (word name) (car l) (all name (cdr l)))))
      (define (compare is)              ; each with the next one
        (let ((es (map (term names) (cdr t))))
          (all 'and (map is (first-ones es (- (length es) 1)) (cdr es)))))
      (if (not (and (list? t) (< (if (memq (first-of t) '(<= < = >= >)) 2 1) (length t))))
          (no "a test in it compares numbers, and this does not:" t))
      (case (car t)
        ((<=) (compare at-most)) ((<) (compare less)) ((=) (compare same))
        ((>=) (compare (lambda (a b) (at-most b a)))) ((>) (compare (lambda (a b) (less b a))))
        ((and or) (all (car t) (map (test names) (cdr t))))
        ((not) (if (= 2 (length t)) (list (word 'not) ((test names) (second t)))
                   (no "not is about one test:" t)))
        (else (no "a test in it compares numbers, and this does not:" t)))))
  (if (not (and (list? type) (< 1 (length type)) (eq? '-> (car type))))
      (no "it is a type with ->, and not" type))
  (let next ((items (cdr type)) (names '()) (conditions '()))
    (let* ((i (car items)) (named? (and (list? i) (<= 3 (length i)) (symbol? (car i)) (eq? ': (second i))))
           (tests (if (and named? (< 4 (length i)) (eq? 'where (fourth i))) (cddr (cddr i)) '())))
      (cond ((null? (cdr items))
             (if (or (null? tests) (not (eq? 'Void (third i))))
                 (no "it ends with (y : Void where test ...), and not with" i))
             (if (memq (car i) names) (no "two things in it have one name:" (car i)))
             (let ((then ((test names) (cons 'and tests))))
               (list 'forall (map (lambda (x) (list x ': (word 'Nat))) (reverse names))
                     (if (null? conditions) then (append '(->) (reverse conditions) (list then))))))
            ((not (and named? (eq? 'Natural (third i)) (or (pair? tests) (= 3 (length i)))))
             (no "each argument is (x : Natural) or (x : Natural where test ...), and not" i))
            ((memq (car i) names) (no "two things in it have one name:" (car i)))
            (else (let ((names (cons (car i) names)))
                    (next (cdr items) names (append (reverse (map (test names) tests)) conditions))))))))
(define (statement-of type)             ; as one would write it
  (statement type (lambda (x) x)
             (lambda (why x) (error (string-append "typed: this type cannot be a lemma: " why) x))))
(define (rooted x)                      ; and what it means, whatever the program has done to the names
  (cdr (assq x '((Nat . _root_.Nat) (Nat.succ . _root_.Nat.succ) (+ . _root_.Nat.add) (* . _root_.Nat.mul)
                 (= . _root_.Eq) (and . _root_.And) (or . _root_.Or) (not . _root_.Not)))))

(define prover                          ; (prover statement as-written theorem): #t, or what is wrong
  (lambda (statement as-written theorem)
    '("a lemma needs (import (patina typed proof)): that asks whether its theorem says the same")))
(define (set-prover! p) (set! prover p))
(define proved '())                     ; the forms of this program that are in order
(define (type-of-lemma form)            ; (define-lemma name type by theorem)
  (define type (third form))
  (define (no why x) (wrong (list "this type cannot be a lemma:" why (code x))))
  (let* ((new (parameterize ((reading-scope #f) (in-an-answer? #t))
               (not-too-large! type)
               (reading-types (lambda () (parse type (scope-names start))) wrong-in-type)))
         (as-written (statement type (lambda (x) x) no)))
    (if (and (null? places) (not (memq form proved)))
        (let ((x (prover (statement type rooted no) as-written (last form))))
          (if (eq? x #t) (set! proved (cons form proved)) (apply wrong x))))
    new))
