;; Declarations of `(patina proof)` in a file, and the second check, `(patina proof file)`.
;;
;; A theorem in memory is as safe as the program around it is honest.  A theorem in a
;; file has to convince the kernel again, so for this check the reader of the file has to
;; be right as well as the kernel.  Two processes, one that forges a theorem and one that
;; refuses it, are in crates/patina-repl/tests/proof_file.rs.

(import (scheme base) (scheme cxr) (scheme read) (scheme write) (patina proof kernel) (patina proof core)
        (patina proof file) (srfi 64))

(test-begin "proof files")

(define-syntax outcome
  (syntax-rules ()
    ((_ body) (guard (e ((error-object? e) (error-object-message e))) body))))
(define (environment-of . ds)
  (let ((env (make-environment))) (for-each (lambda (d) (run-core env d)) ds) env))
(define (text-of env)
  (let ((p (open-output-string))) (write-declarations env p) (get-output-string p)))
(define (joined lines) (apply string-append (map (lambda (l) (string-append l "\n")) lines)))

;; What a program that calls check-port prints, with the answer behind it.
(define (said text . names)
  (let* ((out (open-output-string))
         (answer (parameterize ((current-output-port out)) (apply check-port (open-input-string text) names))))
    (list (get-output-string out) answer)))

;; ---------------------------------------------------------------------------
;; What a file looks like
;; ---------------------------------------------------------------------------

;; All four engines have to write the same text.  So each can read what another wrote.
(define env
  (environment-of
   '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
      (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
   '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
   '(def two () Nat (let ((x Nat 1)) (Nat.succ x)))
   '(axiom odd (u v) (Sort (max u (imax 1 v))))
   '(theorem same () ((@ Eq 1) Nat two 2) ((@ Eq.refl 1) Nat 2))
   '(quotient)))
(define lines
  '("(patina-proof 1)"
    "(inductive Eq (u) 2 (forall A (sort u) (forall _ (var 0) (forall _ (var 1) (sort 0)))) (Eq.refl (forall A (sort u) (forall a (var 0) (app (app (app (const Eq u) (var 1)) (var 0)) (var 0))))))"
    "(inductive Nat () 0 (sort (succ 0)) (Nat.zero (const Nat)) (Nat.succ (forall _ (const Nat) (const Nat))))"
    "(definition two () (const Nat) (let x (const Nat) (app (const Nat.succ) (const Nat.zero)) (app (const Nat.succ) (var 0))))"
    "(axiom odd (u v) (sort (max u (imax (succ 0) v))))"
    "(theorem same () (app (app (app (const Eq (succ 0)) (const Nat)) (const two)) (app (const Nat.succ) (app (const Nat.succ) (const Nat.zero)))) (app (app (const Eq.refl (succ 0)) (const Nat)) (app (const Nat.succ) (app (const Nat.succ) (const Nat.zero)))))"
    "(quotient)"))
(test-equal "the text of a file" (joined lines) (text-of env))
(define again (check-declarations (open-input-string (joined lines))))
(test-equal "read and written again, it is the same" (joined lines) (text-of again))
(test-equal "the same declarations, with those that the kernel makes"
  (map declaration-name (environment-declarations env))
  (map declaration-name (environment-declarations again)))

;; Types that claim less than they might, constants that never unfold, numbers and fields.
(define lines-of-lean
  '("(patina-proof 1)"
    "(inductive Nat () 0 (sort (succ 0)) (Nat.zero (const Nat)) (Nat.succ (forall _ (const Nat) (const Nat))))"
    "(claims (large-elimination projections) (inductive two () 0 (sort (succ 0)) (two.mk (forall _ (const Nat) (forall _ (const Nat) (const two))))))"
    "(claims () (inductive No () 0 (sort 0)))"
    "(opaque hidden () (const Nat) (lit 1000000000000000000000))"
    "(definition first () (forall _ (const two) (const Nat)) (fun p (const two) (proj two 0 (var 0))))"))
(define of-lean
  (environment-of '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
                  '(claims (projections large-elimination) (inductive two () 0 Type (two.mk (-> Nat Nat two)))) '(claims () (inductive No () 0 Prop))
                  '(opaque hidden () Nat (lit 1000000000000000000000)) '(def first () (-> two Nat) (fun ((p two)) (proj two 0 p)))))
(define (kinds env) (map (lambda (d) (list (declaration-name d) (declaration-kind d))) (environment-declarations env)))
(define (features env name) (inductive-features (declaration-data (environment-ref env name))))
(define lean-again (check-declarations (open-input-string (joined lines-of-lean))))
(test-equal "their text" (joined lines-of-lean) (text-of of-lean))
(test-equal "read and written again" (joined lines-of-lean) (text-of lean-again))
(test-equal "with the same declarations" (kinds of-lean) (kinds lean-again))
(test-equal "and no feature more" '((large-elimination projections) () (large-elimination))
  (list (features lean-again 'two) (features lean-again 'No) (features lean-again 'Nat)))

;; ---------------------------------------------------------------------------
;; A file that somebody changed
;; ---------------------------------------------------------------------------

(define (refusal text)
  (guard (e ((error-object? e) (list (error-object-message e) (car (error-object-irritants e)))))
    (check-declarations (open-input-string text))
    'accepted))
(define (without n l) (if (= n 0) (cdr l) (cons (car l) (without (- n 1) (cdr l)))))
(define (instead n new l) (if (= n 0) (cons new (cdr l)) (cons (car l) (instead (- n 1) new (cdr l)))))
(test-equal "without its first line" '("refused: not a file of declarations, version 1" nothing)
  (refusal (joined (without 0 lines))))
(test-equal "of another version" '("refused: not a file of declarations, version 1" nothing)
  (refusal (joined (instead 0 "(patina-proof 2)" lines))))
(test-equal "an empty file" '("refused: not a file of declarations, version 1" nothing) (refusal ""))
(test-equal "without one declaration, the next that needs it is named"
  '(("refused: (kernel) unknown constant" same) ("refused: (kernel) unknown constant" two)
    ("refused: (kernel) unknown constant" same) accepted accepted accepted)
  (map (lambda (n) (refusal (joined (without n lines)))) '(1 2 3 4 5 6)))
(test-equal "what is no declaration has no name" '(("refused: malformed" (after two)) ("refused: malformed" (after two)) ("refused: malformed" (after two)))
  (map (lambda (l) (refusal (joined (instead 4 l lines)))) '("5" "(axiom)" "(axiom (a) 5 (sort 0))")))
(test-equal "the terms of a refusal are written like the file" '(wrong (const Nat.zero) "has type" (const Nat) "but is expected to have type" (sort 0))
  (guard (e ((error-object? e) (error-object-irritants e)))
    (check-declarations (open-input-string (joined (instead 4 "(definition wrong () (sort 0) (const Nat.zero))" lines))))))
(test-equal "a definition under another name" '("refused: (kernel) unknown constant" same)
  (refusal (joined (instead 3 "(definition too () (const Nat) (const Nat.zero))" lines))))
(test-equal "a definition with another value" '("refused: (kernel) type mismatch:" same)
  (refusal (joined (instead 3 "(definition two () (const Nat) (const Nat.zero))" lines))))
(test-equal "a type with another constructor" '("refused: (kernel) quotients need the standard equality" Quot)
  (refusal (joined (instead 1 "(inductive Eq (u) 2 (forall A (sort u) (forall _ (var 0) (forall _ (var 1) (sort 0)))) (Eq.refl (forall A (sort u) (forall a (var 0) (forall b (var 1) (app (app (app (const Eq u) (var 2)) (var 1)) (var 0)))))))"
                            (instead 5 "" lines)))))
(test-equal "a declaration twice" '("refused: (kernel) already declared" two)
  (refusal (string-append (joined lines) (list-ref lines 3))))

;; Cut anywhere.  At the end of a line it is a shorter file.  Otherwise it is refused, and
;; the last declaration that was read is named.
(define short
  (joined '("(patina-proof 1)" "(inductive N () 0 (sort (succ 0)) (z (const N)))" "(definition d () (const N) (const z))"
            "(axiom e () (forall _ (const N) (sort 0)))" "(definition f () (const N) (const d))")))
(define (cut-wrong)
  (define (newline-at? i) (char=? (string-ref short i) #\newline))
  (let loop ((i 1) (names '(nothing nothing N d e f)) (wrong '()))
    (if (= i (string-length short))
        (reverse wrong)
        (let* ((names (if (newline-at? (- i 1)) (cdr names) names)) (answer (refusal (string-copy short 0 i))))
          (loop (+ i 1) names
                (if (if (or (newline-at? i) (newline-at? (- i 1)))
                        (eq? answer 'accepted)
                        (and (pair? answer) (eq? (cadr answer) (car names))))
                    wrong
                    (cons (list i answer) wrong)))))))
(test-equal "cut at any place" '() (cut-wrong))

;; ---------------------------------------------------------------------------
;; Texts that are no declarations
;; ---------------------------------------------------------------------------

(define small (environment-of '(inductive True () 0 Prop (True.intro True))))
(define (reason d) (outcome (begin (add-datum! small d) 'accepted)))
(define (written x) (let ((p (open-output-string))) (write x p) (get-output-string p)))
(define (refused message . ds) (for-each (lambda (d) (test-equal (written d) message (reason d))) ds))
(define (statement message . ts)
  (for-each (lambda (t) (test-equal (written t) message (reason (list 'axiom 'a '() t)))) ts))

(refused "malformed"
         '(axiom a () (const True) (const True)) '(axiom a ()) '(axiom a) '(axiom) '(axiom . a)
         '(axiom a 5 (const True)) '(axiom a (u . v) (const True))
         '(theorem a () (const True)) '(theorem a () (const True) (const True.intro) (const True))
         '(definition T () (sort 0)) '(definition T () (sort 0) (const True) (const True))
         '(inductive T () 0) '(inductive T () 0 (sort (succ 0)) (T.mk)) '(inductive T () 0 (sort (succ 0)) T.mk)
         '(inductive T () 0 (sort (succ 0)) ()) '(inductive T () 0 (sort (succ 0)) (T.mk (const T) (const T)))
         '(quotient Quot) '(quotient Quot ()) '() 'T 5 "axiom"
         '(opaque a () (const True)) '(opaque a () (const True) (const True.intro) (const True))
         '(claims) '(claims ()) '(claims () (axiom a () (sort 0) (sort 0))) '(claims () (inductive T () 0))
         '(claims eta (inductive T () 0 (sort 0))) '(claims (eta . K) (inductive T () 0 (sort 0))) '(claims () (inductive T () 0 (sort 0)) ()))
(refused "(kernel) the type may not have this feature"
         '(claims (impredicative) (inductive T () 0 (sort (succ 0)))) '(claims (large) (inductive T () 0 (sort 0)))
         '(claims (5) (inductive T () 0 (sort 0))))
(refused "not a declaration" '(data T () (sort 0)) '(recursor T () (sort 0)) '((axiom) a ()))
(refused "(kernel) a name must be a symbol" '(axiom 5 () (const True)) '(axiom (a) () (const True)))
(refused "(kernel) universe parameters must be a list of symbols" '(axiom a (5) (const True)))
(refused "(kernel) not a number of parameters"
         '(inductive T () () (sort (succ 0))) '(inductive T () -1 (sort (succ 0))) '(inductive T () x (sort (succ 0))))
(statement "malformed"
           '() 'x 5 "True" '(var) '(var -1) '(var x) '(var 1/2) '(var 0 0) '(sort) '(sort 0 0) '(sort ()) '(sort (succ))
           '(sort (max 0)) '(sort (max 0 0 u)) '(sort (imax)) '(sort (imax 0 0 0)) '(sort (succ 0 0)) '(sort 1) '(const)
           '(app) '(app (const True)) '(app (const True) (const True) (const True)) '(app . x)
           '(fun) '(fun p (sort 0)) '(forall p) '(forall p (sort 0)) '(forall p (sort 0) (var 0) (const True))
           '(lit) '(lit 1 2) '(proj) '(proj True 0) '(proj True 0 (const True.intro) 0)
           '(let) '(let p (sort 0) (const True)) '(let p (sort 0) (const True) (var 0) (var 0)))
(statement "(kernel) not a natural number" '(lit x) '(lit -1) '(lit 1/2) '(lit "1") '(proj True x (const True.intro)) '(proj True -1 (const True.intro)))
(statement "not a term" '(True 0) '(succ 0) '((const) 0))
(statement "not a level" '(sort (plus 0 0)) '(sort (0 0)))
(statement "(kernel) loose bound variable" '(var 0) '(forall p (sort 0) (var 1)))
(statement "(kernel) unknown constant" '(const 5) '(const (True)) '(const False))
(statement "(kernel) wrong number of universe levels" '(const True 0))
(statement "(kernel) undeclared universe parameter" '(sort u))

;; ---------------------------------------------------------------------------
;; Texts without end
;; ---------------------------------------------------------------------------

(define (doubling n x) (if (= n 0) x (doubling (- n 1) (list 'app x x))))
(define (circle . xs) (let ((l (list-copy xs))) (set-cdr! (list-tail l (- (length l) 1)) l) l))
(define (without-end x) (set-car! (cdr x) x) x)      ; its second part is itself
(define too-large "too large for a file")
(define (without-end-is label message d) (test-equal label message (reason d)))
(without-end-is "a term with 2^40 parts" too-large (list 'axiom 'a '() (doubling 40 '(const True))))
(set-parts-limit! 1000)
(without-end-is "the same, with fewer allowed" too-large (list 'axiom 'a '() (doubling 40 '(const True))))
(without-end-is "a term that is a part of itself" too-large
                (list 'axiom 'a '() (without-end (list 'app #f '(const True)))))
(without-end-is "a level that is a part of itself" too-large
                (list 'axiom 'a '() (list 'sort (without-end (list 'max #f 0)))))
(without-end-is "a list of levels without end" "malformed" (list 'axiom 'a '() (circle 'const 'u)))
(without-end-is "a list of parameters without end" "malformed" (list 'axiom 'a (circle 'u) '(const True)))
(without-end-is "a list of constructors without end" "malformed" (circle 'inductive 'T '() 0 '(sort 0)))
;; Levels count too, though a level that is 0 or a name has no parts.
(let ((wide (cons 'const (cons 'True (let loop ((i 0) (l '())) (if (= i 800) l (loop (+ i 1) (cons (if (even? i) 0 'u) l))))))))
  (without-end-is "a constant with many levels, three times" too-large (list 'axiom 'a '(u) (list 'app (list 'app wide wide) wide))))
(test-equal "the same as a text"
  '(("refused: too large for a file" a) ("refused: malformed" (after nothing)) ("refused: malformed" a))
  (map (lambda (l) (refusal (joined (list (car lines) l))))
       '("(axiom a () #0=(app #0# #0#))" "(axiom #0=(a . #0#))" "(axiom a #0=(u . #0#) (sort 0))")))
(test-equal "nothing was declared" '(True True.intro True.rec)
  (map declaration-name (environment-declarations small)))

;; ---------------------------------------------------------------------------
;; What the writer lets out the reader takes
;; ---------------------------------------------------------------------------

(define nat (mk-const 'Nat '()))
(define (tree n)
  (if (= n 1) nat (let ((half (quotient n 2))) (mk-app (tree half) (tree (- n half))))))
(define-syntax try (syntax-rules () ((_ body) (outcome (begin body 'done)))))
(test-equal "too large as a tree, though small in memory" too-large
  (try (term->datum (let loop ((i 0) (t nat)) (if (= i 60) t (loop (+ i 1) (mk-app t t)))))))
(test-equal "a level that is too large in the same way" too-large
  (try (term->datum (mk-sort (let loop ((i 0) (l level-zero)) (if (= i 60) l (loop (+ i 1) (level-max l (level-succ l)))))))))
;; With 1,000 parts allowed, a tree with 500 leaves is the largest that is written, and it is
;; read.  (Then the kernel refuses it, for Nat is no function.)
(test-equal "the largest tree" '("too large for a file" "(kernel) applied, but not a function")
  (let ((env (environment-of '(axiom Nat () Type))))
    (list (try (term->datum (tree 501)))
          (outcome (add-datum! env (list 'axiom 'a '() (term->datum (tree 500))))))))

(set-parts-limit! 100000)
(define (chain n) (let loop ((i 0) (t (mk-const 'Nat.zero '()))) (if (= i n) t (loop (+ i 1) (mk-app (mk-const 'Nat.succ '()) t)))))
(define (declared-and-written t)
  (let ((env (environment-of '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat))))))
    (add-definition! env 'n '() nat t)
    (guard (e ((error-object? e) (list (error-object-message e) (car (error-object-irritants e)))))
      (refusal (text-of env)))))
(test-equal "too deep, and the writer names the declaration" '("refused: nested too deeply for a file" n)
  (declared-and-written (chain 5001)))
(test-equal "4,990 levels deep, written, read and checked" 'accepted (declared-and-written (chain 4990)))

;; ---------------------------------------------------------------------------
;; What the program says
;; ---------------------------------------------------------------------------

(test-equal "no names: all theorems"
  '("Checked: 14 declarations, 1 of them theorems.\nAxioms: odd\nTheorems: same\n" #t)
  (said (joined lines)))
(test-equal "a theorem, and one that is not there"
  '("Checked: 14 declarations, 1 of them theorems.\nTheorem same\n  ((@ Eq 1) Nat two (Nat.succ (Nat.succ Nat.zero)))\n  It does not depend on any axioms.\n  To know what this says, read also: two\nThere is no theorem of this name: nobody\nThere is no theorem of this name: odd\n" #f)
  (said (joined lines) 'same 'nobody 'odd))
(test-equal "a missing theorem counts, though the next one is there" #f (cadr (said (joined lines) 'nobody 'same)))
;; Where a host reads #:False, it is a symbol that prints like False and is another one (#1261).
(test-equal "a name that is not the same as any other of its letters" #f
  (cadr (said (string-append (joined lines) "(theorem t () (forall #:False (sort 0) (forall _ (var 0) (var 1))) (fun #:False (sort 0) (fun _ (var 0) (var 0))))\n"))))
(test-equal "and with a plain one" #t
  (cadr (said (string-append (joined lines) "(theorem t () (forall False (sort 0) (forall _ (var 0) (var 1))) (fun False (sort 0) (fun _ (var 0) (var 0))))\n"))))
(test-equal "a file that is refused" '("refused: (kernel) unknown constant two\n" #f)
  (said (joined (without 2 lines))))
(test-equal "a file that cannot be read" '("refused: what follows this declaration cannot be read Eq\n" #f)
  (said (string-append (joined (list (car lines) (cadr lines))) "(axiom")))

;; What has to be read is found in each place of a term, and in what stands behind a name:
;; its type, its value if it is a definition, its constructors.  How something was proved, and
;; what that proves, need not be read.
(define web
  (append
   '((inductive True () 0 Prop (True.intro True))
     (def Any () (-> Type Prop) (fun ((A Type)) True)) (def Kind () (Type 1) Type))
   (map (lambda (name) (list 'def name '() 'Type 'Prop))
        '(in-forall in-argument in-let-value in-let-body in-fun in-fun-body in-the-type in-value in-constructor
          in-index in-theorem in-proof))
   '((def Typed () in-the-type True) (def Valued () Type in-value)
     (inductive T () 0 (-> in-index Type) (T.mk (-> in-constructor (T True))))
     (def Of () (-> True Prop) (fun ((h True)) True)) (theorem proved () (Any in-theorem) True.intro)
     (theorem t ()
       (forall ((x in-forall))
         (-> (Any in-argument) (Any (let ((y Kind in-let-value)) in-let-body))
             (Any ((fun ((z in-fun)) in-fun-body) True)) Typed (Any Valued) (Any (T True)) (Of proved)))
       (fun ((x Prop) (a True) (b True) (c True) (d True) (e True) (f True))
         ((fun ((unused Type)) True.intro) in-proof))))))
(test-equal "what has to be read"
  "in-forall Any in-argument Kind in-let-value in-let-body in-fun in-fun-body Typed in-the-type Valued in-value T in-index in-constructor Of"
  (let* ((out (car (said (text-of (apply environment-of web)) 't))) (label "read also: "))
    (let find ((i 0))
      (if (string=? label (string-copy out i (+ i (string-length label))))
          (string-copy out (+ i (string-length label)) (- (string-length out) 1))
          (find (+ i 1))))))

;; The file is right in itself.  But its sum is not what one thinks.
(define false-sum
  (text-of
   (environment-of
    '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
       (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
    '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
    '(def Nat.add () (-> Nat Nat Nat) (fun ((n Nat) (m Nat)) 5))
    '(theorem sum () ((@ Eq 1) Nat (Nat.add 2 2) 5) ((@ Eq.refl 1) Nat 5)))))
(test-equal "2 + 2 = 5"
  '("Checked: 9 declarations, 1 of them theorems.\nNot what the prelude has under these names: Nat.add\nTheorem sum\n  ((@ Eq 1) Nat (Nat.add (Nat.succ (Nat.succ Nat.zero)) (Nat.succ (Nat.succ Nat.zero))) (Nat.succ (Nat.succ (Nat.succ (Nat.succ (Nat.succ Nat.zero))))))\n  It does not depend on any axioms.\n  To know what this says, read also: Nat.add\n" #t)
  (said false-sum 'sum))

;; An axiom called propext need not be the one that everybody knows.
(test-equal "an axiom with a good name"
  '("Checked: 8 declarations, 1 of them theorems.\nTheorem wrong\n  False\n  It depends on axioms:\n    propext (forall ((a Prop)) (Not a))\n" #t)
  (said (text-of (environment-of '(inductive True () 0 Prop (True.intro True)) '(inductive False () 0 Prop)
                                 '(def Not () (-> Prop Prop) (fun ((a Prop)) (-> a False)))
                                 '(axiom propext () (forall ((a Prop)) (Not a)))
                                 '(theorem wrong () False (propext True True.intro))))
        'wrong))

;; Names of variables and of universe parameters may differ from the prelude's, and so may
;; proofs.  Statements may not, nor the order of constructors, nor may an axiom stand for either.
(define (line-after mark text)                       ; the rest of the line where it is found first
  (define end (string-length mark))
  (let find ((i 0))
    (cond ((> (+ i end) (string-length text)) "none")
          ((string=? mark (string-copy text i (+ i end)))
           (let line ((j (+ i end)))
             (if (char=? (string-ref text j) #\newline) (string-copy text (+ i end) j) (line (+ j 1)))))
          (else (find (+ i 1))))))
(define not-the-preludes "Not what the prelude has under these names: ")
(define (differs . ds) (line-after not-the-preludes (car (said (text-of (apply environment-of ds))))))
(define equality
  '(inductive Eq (w) 2 (forall ((X (Sort w))) (-> X X Prop)) (Eq.refl (forall ((X (Sort w)) (x X)) ((@ Eq w) X x x)))))
(test-equal "another name for a variable" "none"
  (differs equality '(inductive False () 0 Prop)
           '(def False.elim (v) (forall ((B (Sort v))) (-> False B))
              (fun ((B (Sort v)) (no False)) ((@ False.rec v) (fun ((x False)) B) no)))))
(test-equal "another proof" "none"
  (differs equality
           '(axiom any (u) (forall ((A (Sort u)) (a A) (b A)) (-> ((@ Eq u) A a b) ((@ Eq u) A b a))))
           '(theorem Eq.symm (u) (forall ((A (Sort u)) (a A) (b A)) (-> ((@ Eq u) A a b) ((@ Eq u) A b a))) (@ any u))))
(test-equal "another statement" "Eq.symm"
  (differs equality
           '(theorem Eq.symm (u) (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a)) (@ Eq.refl u))))
(test-equal "an axiom in place of a theorem" "Eq.symm"
  (differs equality '(axiom Eq.symm (u) (forall ((A (Sort u)) (a A) (b A)) (-> ((@ Eq u) A a b) ((@ Eq u) A b a))))))
(test-equal "the other constructor first, and all that belongs to the type" "Nat Nat.succ Nat.zero Nat.rec"
  (differs '(inductive Nat () 0 Type (Nat.succ (-> Nat Nat)) (Nat.zero Nat))))
(test-equal "a type of the prelude as a constructor" "True"
  (differs '(inductive T () 0 Type (True T))))
(test-equal "data in place of a proposition" "And And.intro And.rec"
  (differs '(inductive And () 2 (-> Prop Prop Type) (And.intro (forall ((a Prop) (b Prop)) (-> a b (And a b)))))))

;; A name can be any symbol.  One that holds a space or a parenthesis, or a letter of another
;; alphabet that looks the same, must not make a statement look like another.
(define (theorem-called name)
  (let ((env (environment-of '(inductive True () 0 Prop (True.intro True)))))
    (add-theorem! env name '() (mk-const 'True '()) (mk-const 'True.intro '()))
    (let ((out (open-output-string)))
      (parameterize ((current-output-port out)) (check-port (open-input-string (text-of env))))
      (let ((text (get-output-string out)) (before (string-length "Checked: 4 declarations, 1 of them theorems.\nTheorems: ")))
        (string-copy text before (- (string-length text) 1))))))
(test-equal "names" '("a.b_1'" "|a b|" "|a) (b|" "|1|" "||" "|a\\|b\\\\|" "|N\\x430;t|" "|a\\xa;b|"
                      "|+0|" "|-1|" "|-.5|" "|+i|" "|.|" "|...|" "+" "<=" "_x")
  (map (lambda (name) (theorem-called (string->symbol name)))
       (list "a.b_1'" "a b" "a) (b" "1" "" "a|b\\" (string #\N (integer->char #x430) #\t) "a\nb"
             "+0" "-1" "-.5" "+i" "." "..." "+" "<=" "_x")))
;; This axiom is about every level and gives a proof of False.  With 0 for +0, which is how
;; Scheme reads it, it would be harmless (#1255).
(define (axiom-shown name params type)
  (let ((env (environment-of '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop))
                                (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a)))))))
    (add-axiom! env name params type)
    (add-theorem! env 't params type (mk-const name (map level-param params)))
    (line-after (string-append "    " (symbol->string name) " ") (car (said (text-of env) 't)))))
(test-equal "a level called +0" "(forall ((A (Sort |+0|)) (a A) (b A)) ((@ Eq |+0|) A a b))"
  (let ((name (string->symbol "+0")))
    (axiom-shown 'irrel (list name)
      (core->term (list 'forall (list (list 'A (list 'Sort name)) '(a A) '(b A)) (list (list '@ 'Eq name) 'A 'a 'b))))))

;; Many binders of one name.  With 2,000 of them it took 13 seconds on the VM when each one
;; looked for a free name from the start; now it takes 0.2.  (On chibi still 25.)
(test-equal "five hundred binders of one name" "(-> x499 x499)"
  (let* ((forall-x (lambda (body) (mk-pi 'x (mk-sort level-zero) (mk-pi '_ (mk-bvar 0) body 'explicit) 'explicit)))
         (shown (axiom-shown 'many '()
                  (let loop ((i 1) (t (forall-x (mk-bvar 1)))) (if (= i 500) t (loop (+ i 1) (forall-x t))))))
         (end (- (string-length shown) 999)))
    (string-copy shown (- end 14) end)))

;; Too deep to be written into a file, but not to be read from one.
(test-equal "a deep term under a name of the prelude" "Nat.add"
  (let* ((n 5001) (many (lambda (s) (apply string-append (vector->list (make-vector n s))))))
    (line-after not-the-preludes
      (car (said (string-append
                  "(patina-proof 1)\n(inductive Nat () 0 (sort (succ 0)) (Nat.zero (const Nat)) "
                  "(Nat.succ (forall _ (const Nat) (const Nat))))\n(definition Nat.add () (const Nat) "
                  (many "(app (const Nat.succ) ") "(const Nat.zero)" (many ")") ")"))))))

;; In memory one part can stand in many places, and this one stands 2^60 times in a statement.  A
;; statement that nobody can read proves nothing to anybody.
(test-equal "a statement that is too large to be printed"
  '(#f "Checked: 3 declarations, 2 of them theorems.\nTheorem large\n  (too large to be printed)\n  It depends on axioms:\n    P (too large to be printed)\n"
    #f "Checked: 3 declarations, 2 of them theorems.\nTheorem small\n  (forall ((q Prop)) (-> q q))\n  It does not depend on any axioms.\nTheorem high\n  (too large to be printed)\n  It does not depend on any axioms.\n")
  (let* ((env (make-environment)) (prop (mk-sort level-zero))
         (itself (core->term '(forall ((q Prop)) (-> q q)))) (proof (core->term '(fun ((q Prop) (x q)) x)))
         (large (let loop ((i 0) (v itself) (outside (lambda (t) t)))
                  (define (with-this t) (outside (mk-let 'x prop v t)))
                  (if (= i 60) (with-this itself) (loop (+ i 1) (mk-pi 'x v v 'explicit) with-this))))
         (high (let loop ((i 0) (l level-zero)) (if (= i 60) (mk-sort l) (loop (+ i 1) (level-max (level-succ l) l)))))
         (said (lambda (env . names)
                 (let* ((out (open-output-string)) (answer (parameterize ((current-output-port out)) (report env names))))
                   (list answer (get-output-string out))))))
    (define other (make-environment))
    (add-axiom! env 'P '() large)
    (add-theorem! env 'large '() large (mk-const 'P '()))
    (add-theorem! env 'small '() itself proof)
    (add-axiom! other 'P '() prop)
    (add-theorem! other 'small '() itself proof)
    (add-theorem! other 'high '() (mk-pi 'x high itself 'explicit) (mk-lam 'x high proof 'explicit))
    (append (said env 'large) (said other 'small 'high))))

(test-end)
