;; Lean's own files, `(patina proof lean)`: the export format 3.2.0 of Lean 4.38.
;;
;; The files here are made by a writer of our own, a few lines below, so that each line can be
;; changed before it is read.  Files that Lean wrote are checked in crates/patina-repl/tests/proof_file.rs,
;; with the numbers that the shell gets.

(import (scheme base) (scheme cxr) (scheme write) (patina proof) (patina proof kernel) (patina proof core)
        (patina proof file) (patina proof lean) (srfi 64))

(test-begin "proof lean")

(define-syntax outcome
  (syntax-rules ()
    ((_ body) (guard (e ((error-object? e) (error-object-message e))) body))))
(define (environment-of . ds)
  (let ((env (make-environment))) (for-each (lambda (d) (run-core env d)) ds) env))

;; ---------------------------------------------------------------------------
;; A writer
;; ---------------------------------------------------------------------------
;; A line is a value: an object is a list of pairs, an array a vector.

(define (json x)
  (define (between l r xs)
    (string-append l (if (null? xs) "" (car xs))
                   (apply string-append (map (lambda (x) (string-append "," x)) (if (null? xs) '() (cdr xs)))) r))
  (cond ((string? x) (let ((p (open-output-string))) (write x p) (get-output-string p)))
        ((number? x) (number->string x))
        ((boolean? x) (if x "true" "false"))
        ((symbol? x) (symbol->string x))        ; null, and what a test puts there
        ((vector? x) (between "[" "]" (map json (vector->list x))))
        (else (between "{" "}" (map (lambda (e) (string-append (json (symbol->string (car e))) ":" (json (cdr e)))) x)))))
(define header '((meta (exporter (name . "ours") (version . "1")) (lean (version . "none") (githash . ""))
                       (format (version . "3.2.0")))))
(define (parts-of name)                 ; a.b.c, the last part first
  (let loop ((cs (string->list (symbol->string name))) (part '()) (parts '()))
    (cond ((null? cs) (cons (list->string (reverse part)) parts))
          ((char=? (car cs) #\.) (loop (cdr cs) '() (cons (list->string (reverse part)) parts)))
          (else (loop (cdr cs) (cons (car cs) part) parts)))))

(define (export env)
  (define lines '())
  (define seen '())                     ; ((key thing ...) . number)
  (define counts (list (cons 'in 1) (cons 'il 1) (cons 'ie 0)))
  (define (put! line) (set! lines (cons line lines)))
  (define (numbered table thing make)   ; the number of this thing, after its line if it is new
    (cond ((assoc (cons table thing) seen) => cdr)
          (else
           (let* ((line (make)) (c (assq table counts)) (n (cdr c)))
             (set-cdr! c (+ n 1))
             (set! seen (cons (cons (cons table thing) n) seen))
             (put! (list (cons table n) line))
             n))))
  (define (name-number parts)
    (if (null? parts)
        0
        (numbered 'in parts (lambda () (let ((pre (name-number (cdr parts)))) `(str (pre . ,pre) (str . ,(car parts))))))))
  (define (name n) (name-number (parts-of n)))
  (define (names ns) (list->vector (map name ns)))
  (define (level l)
    (if (eq? (level-kind l) 'zero)
        0
        (numbered 'il (level->core l)
          (lambda ()
            (case (level-kind l)
              ((param) (cons 'param (name (level-a l))))
              ((succ) (cons 'succ (level (level-a l))))
              (else (let* ((a (level (level-a l))) (b (level (level-b l)))) (cons (level-kind l) (vector a b)))))))))
  (define (binder key n type body info)
    (let* ((n (name n)) (type (term type)) (body (term body)))
      `(,key (name . ,n) (type . ,type) (body . ,body) (binderInfo . ,(if (eq? info 'explicit) "default" "implicit")))))
  (define (term t)
    (let ((line (cond ((bvar? t) (cons 'bvar (bvar-index t)))
                      ((sort? t) (cons 'sort (level (sort-level t))))
                      ((const? t) (let* ((n (name (const-name t))) (us (list->vector (map level (const-levels t))))) `(const (name . ,n) (us . ,us))))
                      ((app? t) (let* ((f (term (app-fn t))) (a (term (app-arg t)))) `(app (fn . ,f) (arg . ,a))))
                      ((lam? t) (binder 'lam (binder-name t) (binder-type t) (binder-body t) (binder-info t)))
                      ((pi? t) (binder 'forallE (binder-name t) (binder-type t) (binder-body t) (binder-info t)))
                      ((let? t)
                       (let* ((n (name (let-name t))) (type (term (let-type t))) (v (term (let-value t))) (body (term (let-body t))))
                         `(letE (name . ,n) (type . ,type) (value . ,v) (body . ,body) (nondep . #f))))
                      ((lit? t) (cons 'natVal (number->string (lit-value t))))
                      (else (let* ((n (name (proj-of t))) (s (term (proj-struct t)))) `(proj (typeName . ,n) (idx . ,(proj-index t)) (struct . ,s)))))))
      (numbered 'ie line (lambda () line))))
  (define (start d)
    (let* ((n (name (declaration-name d))) (ps (names (declaration-params d))) (type (term (declaration-type d))))
      `((name . ,n) (levelParams . ,ps) (type . ,type))))
  (define (inductive d)
    (let* ((i (declaration-data d)) (this (name (declaration-name d))) (type (start d)) (r (environment-ref env (inductive-recursor i)))
           (ri (declaration-data r)) (rec (start r)) (features (inductive-features i)) (has? (lambda (f) (and (memq f features) #t)))
           (cs (let loop ((cs (inductive-constructors i)) (k 0))
                 (if (null? cs)
                     '()
                     (let* ((c (environment-ref env (car cs)))
                            (x `(,@(start c) (induct . ,this) (cidx . ,k) (numParams . ,(inductive-nparams i))
                                 (numFields . ,(constructor-nfields (declaration-data c))) (isUnsafe . #f))))
                       (cons x (loop (cdr cs) (+ k 1)))))))
           (rules (map (lambda (rule)
                         (let* ((c (name (car rule))) (rhs (term (cdr rule))))
                           `((ctor . ,c) (nfields . ,(constructor-nfields (declaration-data (environment-ref env (car rule))))) (rhs . ,rhs))))
                       (recursor-rules ri))))
      (put! `((inductive
               (types . #((,@type (numParams . ,(inductive-nparams i)) (numIndices . ,(inductive-nindices i)) (all . #(,this))
                           (ctors . ,(names (inductive-constructors i))) (numNested . 0) (isRec . ,(inductive-recursive? i)) (isUnsafe . #f)
                           (isImpredicative . ,(has? 'impredicative)) (isK . ,(has? 'K)) (hasProjections . ,(has? 'projections))
                           (hasEta . ,(has? 'eta)) (hasLargeElim . ,(has? 'large-elimination)))))
               (ctors . ,(list->vector cs))
               (recs . #((,@rec (all . #(,this)) (numParams . ,(recursor-nparams ri)) (numIndices . ,(recursor-nindices ri))
                          (numMotives . 1) (numMinors . ,(recursor-nminors ri)) (rules . ,(list->vector rules)) (k . ,(recursor-k? ri))
                          (isUnsafe . #f)))))))))
  (define (declaration d)
    (define (with-value more)
      (let* ((s (start d)) (v (term (declaration-value d)))) `(,@s (value . ,v) (all . #(,(name (declaration-name d)))) ,@more)))
    (case (declaration-kind d)
      ((axiom) (put! `((axiom ,@(start d) (isUnsafe . #f)))))
      ((theorem) (put! `((thm ,@(with-value '())))))
      ((opaque) (put! `((opaque ,@(with-value '((isUnsafe . #f)))))))
      ((definition) (put! `((def ,@(with-value '((hints (regular . 1)) (safety . "safe")))))))
      ((inductive) (inductive d))
      ((quotient)
       (if (eq? (declaration-name d) 'Quot)
           (for-each put!
             (map (lambda (kind n) `((quot (kind . ,kind) ,@(start (environment-ref env n)))))
                  '("type" "ctor" "lift" "ind") '(Quot Quot.mk Quot.lift Quot.ind)))))))
  (for-each declaration (environment-declarations env))
  (cons header (reverse lines)))

(define (bytes lines)                   ; a line may be a string, and stands there as it is
  (string->utf8 (apply string-append (map (lambda (l) (string-append (if (string? l) l (json l)) "\n")) lines))))
(define (said lines . names)            ; what the check prints, and its answer
  (let* ((out (open-output-string))
         (answer (parameterize ((current-output-port out)) (apply check-lean-port (open-input-bytevector (bytes lines)) names))))
    (list answer (get-output-string out))))
(define (verdict lines) (outcome (car (said lines))))

;; ---------------------------------------------------------------------------
;; What is written is read
;; ---------------------------------------------------------------------------

(define (text-of env)
  (let ((p (open-output-string))) (write-declarations env p) (get-output-string p)))
(define small
  (environment-of
   '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop)) (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
   '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
   '(inductive two (u v) 2 (-> (Type u) (Type v) (Type (max u v))) (two.mk (forall ((A (Type u)) (B (Type v))) (-> A B ((@ two u v) A B)))))
   '(def first (u v) (forall ((A (Type u)) (B (Type v))) (-> ((@ two u v) A B) A)) (fun ((A (Type u)) (B (Type v)) (p ((@ two u v) A B))) (proj two 0 p)))
   '(def five () Nat (let ((x Nat (lit 4))) (Nat.succ x)))
   '(axiom odd (u v) (Sort (max u (imax 1 v))))
   '(opaque hidden () Nat (lit 3))
   '(theorem same () ((@ Eq 1) Nat five (lit 5)) ((@ Eq.refl 1) Nat (lit 5)))
   '(quotient)))
(define file (export small))
(define (read-again env) (read-lean (open-input-bytevector (bytes (export env)))))
;; Our kernel notes whether a type's features were asked for, and a file from Lean always asks.
(define (types env) (map (lambda (d) (list (declaration-name d) (declaration-kind d) (declaration-params d) (term->core (declaration-type d))))
                         (environment-declarations env)))
(test-equal "a small file" 'accept (verdict file))
(test-equal "the same declarations" (types small) (types (read-again small)))
(test-equal "and once more" (text-of (read-again small)) (text-of (read-again (read-again small))))
(test-equal "the whole prelude, with numbers, types and theorems" (types (proof-environment)) (types (read-again (proof-environment))))
(test-equal "what is said" '(accept "Checked: 19 declarations, 1 of them theorems.\nAxioms: odd\nTheorems: same\n")
  (said file))
(test-equal "a theorem that is not there" 'decline (car (said file 'different)))

;; ---------------------------------------------------------------------------
;; JSON
;; ---------------------------------------------------------------------------

;; The name of an axiom, whose last part stands in the file like this.
(define (name-read raw . before)
  (let* ((n (+ 1 (length before)))
         (lines `(,header ,@before
                  ,(string-append "{\"in\":" (number->string n) ",\"str\":{\"pre\":" (number->string (- n 1)) ",\"str\":" raw "}}")
                  ((ie . 0) (sort . 0)) ((axiom (name . ,n) (levelParams . #()) (type . 0) (isUnsafe . #f)))))
         (v (guard (e ((pair? e) (car e)))
              (declaration-name (car (environment-declarations (read-lean (open-input-bytevector (bytes lines)))))))))
    v))
(define (text . codes) (string->symbol (list->string (map (lambda (c) (if (char? c) c (integer->char c))) codes))))
(test-equal "a string can be written in several ways" (list 'ab 'ab 'ab (text #\a 955) (text #\a 955) (text #x1F600) (text #x1F600) (text 34 92 47 8 12 10 13 9))
  (map name-read (list "\"ab\"" "\"\\u0061b\"" "\"\\u0061\\u0062\"" (string-append "\"a" (string (integer->char 955)) "\"") "\"a\\u03bB\""
                       (string-append "\"" (string (integer->char #x1F600)) "\"") "\"\\ud83d\\uDE00\"" "\"\\\"\\\\\\/\\b\\f\\n\\r\\t\"")))
(test-equal "and these are none" (make-list 11 'reject)
  (map name-read '("\"ab" "ab" "'ab'" "\"\\x61\"" "\"\\u006\"" "\"\\u006g\"" "\"\\ud83d\"" "\"\\ud83dx\"" "\"\\ud83d\\u0061\"" "\"\\ude00\"" "\"a\tb\"")))
(define (with-bytes . bs)               ; a file whose first line has a name of these bytes
  (let ((port (open-input-bytevector
               (bytevector-append (bytes (list header)) (string->utf8 "{\"in\":1,\"str\":{\"pre\":0,\"str\":\"") (apply bytevector bs) (string->utf8 "\"}}\n")))))
    (guard (e ((pair? e) (car e))) (read-lean port) 'accept)))
(test-equal "UTF-8" '(accept accept accept accept accept)
  (map (lambda (bs) (apply with-bytes bs)) '((#x7F) (#xC2 #x80) (#xE0 #xA0 #x80) (#xEE #x80 #x80) (#xF4 #x8F #xBF #xBF))))
(test-equal "too long, half of a pair, too large, cut off, or in the wrong place" (make-list 11 'reject)
  (map (lambda (bs) (apply with-bytes bs))
       '((#xC0 #x80) (#xC1 #xBF) (#xE0 #x9F #xBF) (#xED #xA0 #x80) (#xED #xBF #xBF) (#xF0 #x8F #xBF #xBF) (#xF4 #x90 #x80 #x80) (#xF8 #x88 #x80 #x80 #x80)
         (#x80) (#xE0 #xA0) (#xCE #x61))))

(define (with-line line) (verdict (list header line)))
(test-equal "spaces and empty lines are allowed" 'accept
  (verdict (list header "" " { \"ie\" : 0 ,\t\"sort\":0 } \r" "" "{\"sort\":0,\"ie\":1}")))
(test-equal "the last line needs no end" 'accept
  (guard (e ((pair? e) (car e)))
    (read-lean (open-input-bytevector (bytevector-append (bytes (list header)) (string->utf8 "{\"ie\":0,\"sort\":0}")))) 'accept))
(test-equal "not JSON" (make-list 18 'reject)
  (map with-line '("{" "}" "{}" "[]" "0" "null" "{\"ie\":0,\"sort\":0" "{\"ie\":0,\"sort\":0}}" "{\"ie\":0 \"sort\":0}" "{\"ie\":0,\"sort\":0,}" "{ie:0,\"sort\":0}"
                   "{\"ie\":0,\"sort\":00}" "{\"ie\":0,\"sort\":+0}" "{\"ie\":0,\"sort\":.0}" "{\"ie\":0,\"sort\":0.}" "{\"ie\":0,\"sort\":0e}" "{\"ie\":0,\"sort\":nul}"
                   "{\"ie\":0,\"sort\":0} {\"ie\":1,\"sort\":0}")))
(test-equal "a key that stands there twice" 'reject (with-line "{\"ie\":0,\"ie\":0}"))
(test-equal "numbers that are not natural ones" (make-list 5 'reject)
  (map (lambda (n) (with-line (string-append "{\"ie\":0,\"bvar\":" n "}"))) '("-1" "1.0" "1e2" "\"1\"" "true")))
(test-equal "but in a note they may stand" 'accept
  (verdict (list header "{\"ie\":0,\"sort\":0}" "{\"ie\":1,\"mdata\":{\"expr\":0,\"data\":{\"a\":[-1.5E+3,null,true,{\"b\":[]}]}}}")))
(define (note keys)                     ; with so many
  (apply string-append "{\"ie\":1,\"mdata\":{\"expr\":0,\"data\":{\"0\":0"
         (let loop ((i (- keys 1)) (out '("}}}"))) (if (= i 0) out (loop (- i 1) (cons (string-append ",\"" (number->string i) "\":0") out))))))
(test-equal "a thousand keys, and one more" '(accept decline)
  (map (lambda (n) (verdict (list header "{\"ie\":0,\"sort\":0}" (note n)))) '(1000 1001)))
(test-equal "a number of many digits" #t
  (let* ((n (+ 7 (expt 10 5000)))
         (env (environment-of '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat))) `(def n () Nat (lit ,n)))))
    (= n (lit-value (declaration-value (environment-ref (read-again env) 'n))))))
(test-equal "nested too deeply for us" 'decline
  (with-line (string-append (make-string 1000 #\[) (make-string 1000 #\]))))

;; ---------------------------------------------------------------------------
;; Names
;; ---------------------------------------------------------------------------

;; In Lean a name is a list of strings and numbers, and no two lists are one name.
(define (part n pre . s) (list (cons 'in n) (if (string? (car s)) `(str (pre . ,pre) (str . ,(car s))) `(num (pre . ,pre) (i . ,(car s))))))
(define (symbol-with . parts) (string->symbol (apply string-append (map (lambda (p) (if (number? p) (string (integer->char p)) p)) parts))))
(test-equal "names" (list 'a.b (symbol-with 171 "a.b" 187) 'a.1.b (symbol-with "a." 171 "1" 187 ".b") (symbol-with 171 187)
                          (symbol-with 171 "[anonymous]" 187) (symbol-with 171 171 "a" 187 187 187))
  (list (name-read "\"b\"" (part 1 0 "a")) (name-read "\"a.b\"") (name-read "\"b\"" (part 1 0 "a") (part 2 1 1)) (name-read "\"b\"" (part 1 0 "a") (part 2 1 "1"))
        (name-read "\"\"") (name-read "\"[anonymous]\"") (name-read (json (list->string (list (integer->char 171) #\a (integer->char 187)))))))
(test-equal "what looks alike is not the same" 'reject
  (verdict `(,header ,(part 1 0 "a.b") ,(part 2 0 "a") ,(part 3 2 "b") ((ie . 0) (sort . 0)) ((axiom (name . 1) (levelParams . #()) (type . 0) (isUnsafe . #f)))
             ((ie . 1) (const (name . 3) (us . #()))) ((axiom (name . 2) (levelParams . #()) (type . 1) (isUnsafe . #f))))))

;; ---------------------------------------------------------------------------
;; Numbers of things
;; ---------------------------------------------------------------------------

(test-equal "a number that is not the next, or was there, or is not there yet" (make-list 8 'reject)
  (map (lambda (ls) (verdict (cons header ls)))
       `((((ie . 1) (sort . 0))) (((ie . 0) (sort . 0)) ((ie . 0) (sort . 0))) (((ie . 0) (sort . 1))) (((ie . 0) (lam (name . 0) (type . 0) (body . 0) (binderInfo . "default"))))
         (((in . 0) (str (pre . 0) (str . "a")))) (((in . 1) (str (pre . 1) (str . "a")))) (((il . 0) (succ . 0))) (((il . 1) (param . 1))))))

;; ---------------------------------------------------------------------------
;; Each thing in a declaration counts
;; ---------------------------------------------------------------------------

;; All places in a value: a list of keys and positions.
(define (places x)
  (cond ((vector? x) (let loop ((i 0)) (if (= i (vector-length x)) '() (append (inside i (vector-ref x i)) (loop (+ i 1))))))
        ((pair? x) (apply append (map (lambda (e) (inside (car e) (cdr e))) x)))
        (else '())))
(define (inside k x) (cons (list k) (map (lambda (p) (cons k p)) (places x))))
(define (change x place f)              ; f: value -> list of what stands there instead
  (cond ((vector? x)
         (let loop ((i 0) (xs (vector->list x)) (out '()))
           (cond ((null? xs) (list->vector (reverse out)))
                 ((not (eqv? i (car place))) (loop (+ i 1) (cdr xs) (cons (car xs) out)))
                 ((null? (cdr place)) (loop (+ i 1) (cdr xs) (append (reverse (f (car xs))) out)))
                 (else (loop (+ i 1) (cdr xs) (cons (change (car xs) (cdr place) f) out))))))
        (else
         (apply append
           (map (lambda (e)
                  (cond ((not (eq? (car e) (car place))) (list e))
                        ((null? (cdr place)) (map (lambda (v) (cons (car e) v)) (f (cdr e))))
                        (else (list (cons (car e) (change (cdr e) (cdr place) f))))))
                x)))))
(define (replace xs old new) (map (lambda (x) (if (eq? x old) new x)) xs))
(define (line-of kind n)                ; the n-th line of this kind
  (let loop ((ls file) (n n)) (cond ((not (eq? (caaar ls) kind)) (loop (cdr ls) n)) ((= n 0) (car ls)) (else (loop (cdr ls) (- n 1))))))
;; For each kind of declaration a file, as short as can be.  The last line of this kind is changed, but
;; for the quotients, of which it is the third.
(define eq '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop)) (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a)))))
(define nat '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat))))
(define short-files
  (map (lambda (x) (cons (car x) (export (apply environment-of (cdr x)))))
       `((axiom (axiom odd (u v) (Sort (max u v)))) (def (axiom N () Type) (axiom n () N) (def m () N n)) (opaque (axiom N () Type) (axiom n () N) (opaque m () N n))
         (thm (axiom P () Prop) (axiom p () P) (theorem q () P p)) (inductive ,nat) (quot ,eq (quotient)))))
;; The places where a change is accepted.
(define (accepted-places f)
  (apply append
    (map (lambda (file)
           (let* ((kind (car file)) (all (filter-lines kind (cdr file))) (line (if (eq? kind 'quot) (caddr all) (car (reverse all)))))
             (let loop ((ps (places line)))
               (if (null? ps)
                   '()
                   (let ((v (verdict (map (lambda (l) (if (eq? l line) (change l (car ps) f) l)) (cdr file)))))
                     (if (memq v '(reject decline)) (loop (cdr ps)) (cons (if (eq? v 'accept) (car ps) (list (car ps) v)) (loop (cdr ps)))))))))
         short-files)))
(define (filter-lines kind ls) (cond ((null? ls) '()) ((assq kind (car ls)) (cons (car ls) (filter-lines kind (cdr ls)))) (else (filter-lines kind (cdr ls)))))
;; Lean notes which definitions were made together.  That is for people, and nobody checks it.
(test-equal "something is missing" '((def all 0) (opaque all 0) (thm all 0)) (accepted-places (lambda (v) '())))
;; The hints are for speed, and the name that comes next is as good as any.
(test-equal "a number is one more, and everything else is null" '((axiom name) (def hints regular)) (accepted-places (lambda (v) (list (if (number? v) (+ v 1) 'null)))))
(test-equal "an unknown key" '(decline decline decline)
  (map (lambda (k) (let ((line (line-of k 0))) (verdict (replace file line (list (cons k (cons '(new . 1) (cdar line))))))))
       '(axiom def inductive)))

;; ---------------------------------------------------------------------------
;; Five facts about a type
;; ---------------------------------------------------------------------------

(define (with-flag n key value)
  (let ((line (line-of 'inductive n))) (replace file line (change line (list 'inductive 'types 0 key) (lambda (v) (list value))))))
(define (flags n)                       ; what is answered if one of them is the other way round
  (map (lambda (k)
         (let ((line (line-of 'inductive n)))
           (verdict (replace file line (change line (list 'inductive 'types 0 k) (lambda (v) (list (not v))))))))
       '(isImpredicative isK hasProjections hasEta hasLargeElim isRec)))
;; Of Eq, Nat and the pairs.  Without K, or without large elimination, the recursor is another one.
(test-equal "a flag is turned round" '((reject reject reject reject reject reject) (reject reject reject reject reject reject) (reject reject reject accept reject reject))
  (map flags '(0 1 2)))
(define said-of-two (assq 'reject (list (said (with-flag 2 'hasProjections #f)))))
(test-equal "a type without projections has none, though it might" "Rejected: (kernel) the type may not have this feature two eta\n" (cadr said-of-two))
(test-equal "with neither, the first definition that uses one is refused" '(reject "Rejected: (kernel) no such field first\n")
  (let* ((line (line-of 'inductive 2))
         (less (change (change line '(inductive types 0 hasEta) (lambda (v) '(#f))) '(inductive types 0 hasProjections) (lambda (v) '(#f)))))
    (said (replace file line less))))

;; ---------------------------------------------------------------------------
;; No, and nobody knows
;; ---------------------------------------------------------------------------

(define (terms-until kind n) (let loop ((ls file) (last 0)) (cond ((eq? (car ls) (line-of kind n)) last) ((assq 'ie (car ls)) => (lambda (e) (loop (cdr ls) (cdr e)))) (else (loop (cdr ls) last)))))
(test-equal "a theorem without its proof" '(reject "Rejected: (kernel) type mismatch: same")
  (let* ((line (line-of 'thm 0)) (other (cdr (assq 'type (cdar line)))) (a (said (replace file line (change line '(thm value) (lambda (v) (list other)))))))
    (list (car a) (string-copy (cadr a) 0 38))))
(define (before-the-end . ls) (append file ls))
(define next (+ 1 (terms-until 'quot 3)))
(define (plus . ls) (car (said (apply before-the-end ls))))
(test-equal "what we do not know" (make-list 11 'decline)
  (list (plus `((ie . ,next) (bvar . 1000001))) (plus `((ie . ,next) (strVal . "a"))) (plus `((ie . ,next) (byteVal . "a"))) (plus '((new . 1))) (plus '((in . 1000) (new . 1)))
        (verdict (list (change header '(meta format version) (lambda (v) '("3.3.0"))) '((ie . 0) (sort . 0))))
        (verdict (let ((l (line-of 'inductive 1))) (replace file l (change l '(inductive types 0) (lambda (v) (list v v))))))
        (verdict (let ((l (line-of 'inductive 1))) (replace file l (change l '(inductive types 0 numNested) (lambda (v) '(1))))))
        (verdict (let ((l (line-of 'inductive 1))) (replace file l (change l '(inductive types 0 all) (lambda (v) '(#(1 2)))))))
        (verdict (let ((l (line-of 'axiom 0))) (replace file l (change l '(axiom isUnsafe) (lambda (v) '(#t))))))
        (verdict (let ((l (line-of 'def 0))) (replace file l (change l '(def safety) (lambda (v) '("partial"))))))))
(test-equal "too much work is no no" '(decline "Declined: (kernel) gave up; steps allowed: same\n" accept)
  (let* ((env (environment-of '(inductive Eq (u) 2 (forall ((A (Sort u))) (-> A A Prop)) (Eq.refl (forall ((A (Sort u)) (a A)) ((@ Eq u) A a a))))
                              '(inductive Nat () 0 Type (Nat.zero Nat) (Nat.succ (-> Nat Nat)))
                              '(def down () (-> Nat Nat) ((@ Nat.rec 1) (fun ((n Nat)) Nat) 0 (fun ((n Nat) (ih Nat)) ih)))
                              '(theorem same () ((@ Eq 1) Nat (down (lit 1000)) 0) ((@ Eq.refl 1) Nat 0))))
         (lines (export env)))
    (set-step-limit! 2000)
    (let ((a (said lines))) (set-step-limit! 5000000) (append a (list (verdict lines))))))

;; ---------------------------------------------------------------------------
;; Quotients
;; ---------------------------------------------------------------------------

(define (without line) (let loop ((ls file)) (cond ((null? ls) '()) ((eq? (car ls) line) (cdr ls)) (else (cons (car ls) (loop (cdr ls)))))))
(test-equal "the four parts" '(reject reject decline)
  (list (verdict (without (line-of 'quot 3))) (plus (line-of 'quot 3))
        (let ((l (line-of 'quot 2))) (verdict (let loop ((ls file)) (if (eq? (car ls) l) (cons (line-of 'axiom 0) ls) (cons (car ls) (loop (cdr ls)))))))))
(test-equal "they need equality" 'reject
  (let ((quotients (list (line-of 'quot 0) (line-of 'quot 1) (line-of 'quot 2) (line-of 'quot 3))))
    (verdict (let loop ((ls file) (k 0)) (cond ((null? ls) '()) ((assq 'inductive (car ls)) (if (= k 0) (loop (cdr ls) 1) (cons (car ls) (loop (cdr ls) 2)))) (else (cons (car ls) (loop (cdr ls) k))))))))

(test-end "proof lean")
