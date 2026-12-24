;;; Bodies and programs: definitions, type lines and expressions.  Every form of a body becomes an item:
;;;   (line x T)                       (: x T)
;;;   (type head T)                    a type, by define-type; without T it is one that nobody here can look into
;;;   (record name maker test fields)
;;;   (believed x T)                   a name from somewhere else, with the type that it is believed to have
;;;   (proved x T t)                   the same, but the theorem t of (patina proof) says it
;;;   (procedure x (formals form ...) ...)      a procedure; more than one, if it is a case-lambda
;;;   (value x e)  (values formals e)  another definition
;;;   (expression e)
;;;   (macro m)                        for define-syntax; the scope knows it by then
;;; All but the last two kinds are looked at first.  So they can be used further up.
(define (body forms sc want) (items forms sc (lambda (items sc) (type-items items forms sc want))))
(define (items forms sc k)              ; k gets the items, and the scope with the macros that are defined here
  (define words '())                    ; what stood in front of a form, and is no procedure
  (define (no-word x forms) (if (memq x words) (wrong forms (list x "is a word of the language in this body, and defined in it"))))
  (let next ((forms forms) (sc sc) (out '()))
    (if (null? forms) (begin (for-each (lambda (x) (no-word x (list 'define x))) (append-map defined-names out)) (k (reverse out) sc))
        (let* ((f (car forms)) (b (and (pair? f) (identifier? (car f)) (lookup (car f) sc))) (form (and b (eq? (car b) 'special) (cdr b))))
          (define (item i) (next (cdr forms) sc (cons i out)))
          (if form (well-formed! f form))
          (if (and b (memq (car b) '(special syntax))) (set! words (cons (car f) words)))
          (cond ((and b (eq? (car b) 'syntax)) (next (cons (expand f (cdr b) sc) (cdr forms)) sc out))
                ((not form) (item (list 'expression f)))
                ((eq? form type-begin) (next (append (cdr f) (cdr forms)) sc out))
                ((eq? form type-form) (next (append (without-exports (cdr f)) (cdr forms)) sc out))
                ((eq? form type-cond-expand) (next (append (chosen-clause f (lambda (name) (wrong f (list "I cannot tell whether there is a library" name)))) (cdr forms)) sc out))
                ((eq? form type-line-form) (item (list 'line (second f) (third f))))
                ((eq? form type-type) (item (cons 'type (cdr f))))
                ((eq? form type-belief) (item (list 'believed (second f) (third f))))
                ((eq? form type-lemma) (item (list 'proved (second f) (third f) (list-ref f 4))))
                ((eq? form type-record) (item (cons 'record (list (second f) (third f) (fourth f) (cddr (cddr f))))))
                ((eq? form type-values) (item (list 'values (second f) (third f))))
                ((eq? form type-syntax)
                 (no-word (second f) f)
                 (let ((m (make-macro (third f) sc))) (next (cdr forms) (with-name (second f) (cons 'syntax m) sc) (cons (list 'macro m) out))))
                ((eq? form type-define)
                 (item (if (pair? (second f)) (list 'procedure (car (second f)) (cons (cdr (second f)) (cddr f))) (value-item (second f) (third f) f sc))))
                (else (item (list 'expression f))))))))
(define (without-exports forms) (if (and (pair? forms) (pair? (car forms)) (eq? 'export (strip (caar forms)))) (cdr forms) forms))
(define (value-item x e f sc)
  (cond ((and (pair? e) (is-form? (car e) type-lambda sc)) (list 'procedure x (cdr e)))
        ((and (pair? e) (is-form? (car e) type-case-lambda sc)) (cons 'procedure (cons x (cdr e))))
        (else (list 'value x e))))
(define (type-line-items forms) (append-map (lambda (f) (if (and (pair? f) (eq? (car f) ':)) (list (list 'line (second f) (third f))) '())) forms))
(define (type-line-form e sc want) (value 'void))
(define (type-type e sc want) (type-definition e sc want))
(define (type-belief e sc want) (type-definition e sc want))
(define (type-lemma e sc want) (type-definition e sc want))
(define (type-record e sc want) (type-definition e sc want))
(define (type-values e sc want) (type-definition e sc want))
(define (type-syntax e sc want) (type-definition e sc want))
(define (type-define e sc want) (type-definition e sc want))

;;; forms is where the assignments are looked for.
(define (type-items items forms sc want)
  (define (expression? i) (eq? 'expression (car i)))
  (if (not (and (pair? items) (expression? (last items)))) (wrong forms "a body ends with an expression"))
  (let ((rest (find-tail expression? items))) (if (not (every? expression? rest)) (wrong forms "in a body the definitions come first")))
  (if (every? (lambda (i) (memq (car i) '(expression line))) items)     ; the lines are those of parameters
      (sequence (map first (kind-of-items 'expression items)) sc want)
      (declare items forms sc
        (lambda (sc ps) (run-items items forms ps sc want (lambda (x thunk otherwise) (thunk)) (lambda (sc r) r))))))

;;; First everything whose value does not have to be computed.
(define-record-type definition-of-a-procedure
  (make-procedure name number type texts) procedure-definition?
  (name procedure-name) (number procedure-number) (texts procedure-texts)
  (type procedure-type set-procedure-type!))            ; that of its type line, or #f
(define (kind-of-items kind items) (map cdr (filter (lambda (i) (eq? (car i) kind)) items)))
(define (declare items forms sc k)      ; k gets the scope, and the definitions of procedures
  (let* ((lines (kind-of-items 'line items)) (sc (fold (lambda (r sc) (name-record r lines sc)) sc (kind-of-items 'record items)))
         (sc (declare-types (kind-of-items 'type items) sc)) (sc (fold (lambda (r sc) (declare-record r lines sc)) sc (kind-of-items 'record items)))
         (sc (fold (lambda (b sc) (with-name (first b) (cons 'procedure (cons (with-type-rule (first b) (parse (second b) sc)) (fresh (first b)))) sc))
                   sc (append (kind-of-items 'believed items) (kind-of-items 'proved items))))
         (defined (append-map defined-names items)) (all (append (append-map defined-types items) defined))
         (later (append (map first (kind-of-items 'value items)) (append-map (lambda (d) (flatten (first d))) (kind-of-items 'values items))))
         (sc (fold (lambda (x sc) (with-name x '(later) sc)) sc later)) (procedures (kind-of-items 'procedure items)))
    ;; Types can use the tests that are defined here, so at first the procedures are names without a type.
    (define (named sc ps type-of)
      (fold (lambda (p sc) (with-name (procedure-name p) (cons 'procedure (cons (type-of p) (procedure-number p))) sc)) sc ps))
    (define (text-type p) (let ((ts (procedure-texts p))) (if (null? (cdr ts)) (car ts) (cons 'both ts))))
    (for-each (lambda (x) (if (memq x (cdr (memq x all))) (wrong x "this is defined twice"))) all)
    (let* ((ps (map (lambda (d)
                      (let ((texts (map (lambda (c) (procedure-of (car c) (cdr c) sc)) (cdr d))) (id (fresh (first d))))
                        (for-each (lambda (t) (set-text-name! (text-of t) (first d))) texts)
                        (make-procedure (first d) id #f texts)))
                    (filter (lambda (d) (not (assigned? (first d) forms sc))) procedures)))
           (sc (fold (lambda (d sc) (if (assigned? (first d) forms sc) (with-name (first d) '(later) sc) sc)) sc procedures))
           (sc* (named sc ps text-type)))
      (define (parameter? x) (let ((b (assq x (scope-names sc*)))) (and b (memq (second b) '(variable result assigned)))))
      (for-each (lambda (r) (for-each (lambda (x) (if (assq x lines) (wrong x (list "the type line of" (car (maker-of r)) "says what this does")))) (cdr (defined-names (cons 'record r))))) (kind-of-items 'record items))
      (for-each (lambda (l) (if (assq (first l) (cdr (memq l lines))) (wrong (first l) "this has two type lines"))) lines)
      (for-each (lambda (l) (if (not (or (memq (first l) defined) (parameter? (first l)))) (wrong (first l) "this has a type line and no definition"))) lines)
      (for-each (lambda (p)
                  (for-each (lambda (t) (set-text-scope! (text-of t) sc*)) (procedure-texts p))
                  (if (null? (cdr (procedure-texts p))) (set! predicates (cons (cons (procedure-number p) (cons (text-of (car (procedure-texts p))) p)) predicates))))
                ps)
      (for-each (lambda (p)
                  (let ((line (assq (procedure-name p) lines))) (if line (set-procedure-type! p (procedure-type-of (parse (second line) sc*) (second line))))))
                ps)
      (set! looked-at '())              ; now more is known
      (for-each (lambda (l) (let ((why (prover (strip (second l)) (strip (third l))))) (if (not (eq? why #t)) (apply wrong (first l) why)))) (kind-of-items 'proved items))
      (k (named sc ps (lambda (p) (or (procedure-type p) (text-type p)))) ps))))
(define prover                          ; does this theorem say what this type says?  #t, or what to say
  (lambda (type theorem) '("a lemma needs (import (patina typed proof))")))
(define (set-prover! p) (set! prover p))

;;; A type that is computed.  (type-rule! 'f compute): at a call of f, compute gets the types of the arguments,
;;; written as in a program, and gives the type that f has for this call; or #f, if it has nothing to add to
;;; what (believe f type) says.
(define type-rules '())
(define (type-rule! name compute) (set! type-rules (cons (cons name compute) type-rules)))
(define (with-type-rule name type)
  (define rule (assq (strip name) type-rules))
  (define (apply-rule e sc want)
    (let* ((rs (map named (type-all (cdr e) sc))) (inside (learn* rs sc))
           (t (and inside (every? (lambda (r) (not (never? r))) rs) ((cdr rule) (map (lambda (r) (show (type-now r inside))) rs)))))
      (call-with (value (if t (parse t sc) type)) rs e sc want)))
  (if rule (make-rule apply-rule type #f) type))
(define predicates '())                 ; ((id text . definition) ...)
(define (predicate-type p) (let ((t (procedure-type (cddr p)))) (and t (tagged? t 'fn) t)))

(define (procedure-type-of t line)       ; what a type line of a procedure says, without a name for it
  (cond ((tagged? t 'use) (procedure-type-of (unfold t) line)) ((tagged? t 'fn 'both) t)
        (else (wrong line "this is defined as a procedure, and its type line says something else"))))

;;; Then from top to bottom.  A procedure with a type line is checked when it can be called for the first
;;; time, with what is known there: ps are those that have not been checked.  try calls a thunk; at the
;;; top of a program it catches the complaints, and then gives its last argument.
(define (run-items items forms ps sc want try finish)
  (define lines (kind-of-items 'line items))
  (define all ps)
  (define (line-of x sc) (let ((l (assq x lines))) (and l (parse (second l) sc))))
  (define (see! sc)
    (for-each (lambda (m) (set-macro-scope! (car m) sc)) (kind-of-items 'macro items))
    (for-each (lambda (p) (for-each (lambda (t) (set-text-scope! (text-of t) sc)) (procedure-texts p))) all))
  (define (check-now ps sc)
    (for-each (lambda (p) (if (procedure-type p) (try (procedure-name p) (lambda () (check-procedure p sc)) #f))) ps))
  (define (waits? i) (or (memq (car i) '(line type record believed proved macro)) (and (eq? (car i) 'procedure) (not (assigned? (second i) forms sc)))))
  (let next ((items items) (ps ps) (sc sc) (known yes))
    (see! sc)
    (cond ((null? items) (check-now ps sc) (finish sc (also (value 'void) known)))
          ((waits? (car items)) (next (cdr items) ps sc known))
          (else
           (let* ((i (car items)) (last? (null? (cdr items))) (needed (if last? ps (reachable (cdr i) ps sc))) (ps (filter (lambda (p) (not (memq p needed))) ps)))
             (define (names xs rs sc more) ; from here on the xs stand for the values of rs
               (let ((entries (map (lambda (x r) (try x (lambda () (entry x r (line-of x sc) (assigned? x forms sc) sc)) '(broken))) xs rs)))
                 (settle (append-map (lambda (b) (if (eq? (car b) 'assigned) (list (cdr b)) '())) entries)
                         (lambda () (next (cdr items) ps (fold with-name sc xs entries) (conj known more))))))
             (define (stops e sc)       ; this does not return
               (try #f (lambda () (wrong e "what comes after this is never reached")) #f)
               (finish sc never))
             (define (broken xs) (next (cdr items) ps (fold (lambda (x sc) (with-name x '(broken) sc)) sc xs) known))
             (check-now needed sc)
             (case (car i)
               ((expression)
                (let* ((r (try #f (lambda () (type-it (second i) sc (and last? want))) (value 'any))) (after (learn r sc)))
                  (cond (last? (finish (or after sc) (also r known)))
                        (after (next (cdr items) ps after (conj known (result-after r))))
                        (else (stops (second i) sc)))))
               ((values)
                (let* ((xs (flatten (second i))) (r (try (car xs) (lambda () (type-it (third i) sc #f)) #f)))
                  (cond ((not r) (broken xs))
                        ((never? r) (stops (third i) sc))
                        (else
                         (let* ((r (named r)) (sc (learn r sc)) (rs (values-for (second i) r sc (third i))))
                           (names xs rs (learn* rs sc) (conj (result-after r) (afters rs))))))))
               (else                    ; (value x e), or a procedure that is assigned somewhere
                (let* ((x (second i)) (t (line-of x sc))
                       (e (if (eq? (car i) 'value) (third i) (lambda (sc want) (accept x (value (procedure-of (car (third i)) (cdr (third i)) sc)) sc want))))
                       (r (try x (lambda () (named (type-it e sc t))) #f)))
                  (cond (r (let ((after (learn r sc))) (if after (names (list x) (list r) after (result-after r)) (stops e sc))))
                        (t (names (list x) (list (named (value t))) sc yes))
                        (else (broken (list x))))))))))))
(define (reachable x ps sc)             ; those of ps that x can call
  (define (called? p x) (uses? (procedure-name p) x sc))
  (let find ((seen '()) (new (filter (lambda (p) (called? p x)) ps)))
    (if (null? new) seen
        (let ((seen (append new seen)))
          (find seen (filter (lambda (p) (and (not (memq p seen)) (any? (lambda (q) (any? (lambda (t) (called? p (text-forms (text-of t)))) (procedure-texts q))) new))) ps))))))
(define (check-procedure p sc)          ; against each arrow of its type line
  (for-each (lambda (arrow)
              (let ((text (find? (lambda (t) (takes? t (length (fn-params arrow)))) (procedure-texts p))))
                (text-has-type (or text (car (procedure-texts p))) arrow sc '())))
            (if (tagged? (procedure-type p) 'both) (cdr (procedure-type p)) (list (procedure-type p)))))

;;; Types.  All names come first, because the types can mention each other.
(define (declare-types ts sc)
  (let* ((heads (map (lambda (t) (if (pair? (first t)) (first t) (list (first t)))) ts))
         (names (map (lambda (h) (fresh (car h))) heads))
         (ids (map (lambda (h) (map (lambda (p) (fresh (if (pair? p) (car p) p))) (cdr h))) heads))
         (kind (lambda (p) (if (pair? p) 'value 'type)))
         (sc (fold (lambda (t h name sc) (with-name (car h) (list 'type (map kind (cdr h)) (list (if (null? (cdr t)) 'own 'use) name)) sc)) sc ts heads names)))
    (for-each (lambda (t h name ids)
                (if (pair? (cdr t))
                    (let ((sc (fold (lambda (p id sc) (if (pair? p) (with-name (car p) (cons 'variable id) sc) (with-name p (list 'type '() (list 'var id)) sc))) sc (cdr h) ids)))
                      (define-name! name ids (parse (second t) sc)))))
              ts heads names ids)
    (for-each (lambda (t name) (if (and (pair? (cdr t)) (bottomless? (list 'use name) '())) (wrong (first t) "this type is defined by nothing but itself"))) ts names)
    sc))
(define (bottomless? t path)            ; would `members` go on for ever?
  (case (tag t)
    ((or) (any? (lambda (t) (bottomless? t path)) (cdr t))) ((such) (bottomless? (such-type t) path))
    ((use) (or (and (memv (second t) path) #t) (bottomless? (second (definition (second t))) (cons (second t) path))))
    (else #f)))

;;; Records: (record name (maker field ...) test ((field reader modifier) ...)).  The type line of the maker
;;; says what the fields hold.  It may have several arrows, one for each way to make such a record, and
;;; conditions on the fields.  They are known of every record, as long as the fields cannot change.
(define (maker-of r) (if (pair? (second r)) (second r) (list (second r))))
(define (fields-of r) (map (lambda (f) (if (pair? f) f (list f))) (fourth r)))
(define (changes? field) (= 3 (length field)))
(define (reader-of field) (and (pair? (cdr field)) (strip (second field))))
(define (field? f) (or (identifier? f) (and (list? f) (<= 1 (length f) 3) (every? identifier? f))))
(define (name-record r lines sc)        ; the type takes the type variables of the maker
  (if (not (and (every? field? (fourth r)) (or (not (third r)) (identifier? (third r))))) (wrong (first r) "this record type is not written as it has to be"))
  (let* ((line (assq (car (maker-of r)) lines)) (name (fresh (first r)))
         (vars (if (and line (pair? (second line)) (eq? 'All (car (second line)))) (second (second line)) '())))
    (define-name! name '() (map (lambda (f) 'any) (fields-of r)) (map changes? (fields-of r)) (third r) (map reader-of (fields-of r)))
    (with-name (first r) (list 'type (map (lambda (v) 'type) vars) (list 'rec name)) sc)))
(define (declare-record r lines sc)
  (let* ((maker (maker-of r)) (test (third r)) (fields (fields-of r)) (numbers (count-from 0 fields)) (line (assq (car maker) lines))
         (name (second (third (lookup (first r) sc)))) (me (fresh 'this)))
    (define (number-of x) (let find ((fs fields) (i 0)) (cond ((null? fs) (wrong x "this is not a field")) ((eq? x (first (car fs))) i) (else (find (cdr fs) (+ i 1))))))
    (define places (map number-of (cdr maker)))
    (define readers (map (lambda (f) (fresh (if (pair? (cdr f)) (second f) (first f)))) fields))
    (define (object i o) (list 'field i o (list-ref readers i)))
    (if (not (or line (null? (cdr maker)))) (wrong (car maker) "the type line of this procedure has to say what the fields hold"))
    (let* ((made (if line (procedure-type-of (parse (second line) sc) (second line)) (make-fn '() '() #f (list 'rec name) #f))) (arrows (if (tagged? made 'both) (cdr made) (list made))) (ids (fn-vars (car arrows)))
           (self (cons 'rec (cons name (map (lambda (v) (list 'var v)) ids)))))
      (define (known arrow)             ; of the fields, if the record was made in this way
        (let ((names (map (lambda (p i) (cons (first p) (object i me))) (fn-params arrow) places)))
          (conj* (append-map (lambda (p i) (if (changes? (list-ref fields i)) '() (list (list 'is (object i me) (substitute names (second p)))))) (fn-params arrow) places))))
      (define (type-of-field i)
        (let ((ts (append-map (lambda (arrow) (append-map (lambda (p j) (if (= i j) (list (plain (second p))) '())) (fn-params arrow) places)) arrows)))
          (if (null? ts) 'any (join* ts))))
      (define types (map type-of-field numbers))
      (define always
        (if (or (pair? (cdr arrows)) (any? (lambda (p) (tagged? (second p) 'such)) (fn-params (car arrows)))) (disj* (map known arrows)) yes))
      (define (add x type id sc) (with-name x (cons 'procedure (cons type id)) sc))
      (for-each (lambda (a) (if (not (equal? (fn-result a) self)) (wrong (car maker) (list "this has to give" (show self)))) (if (not (= (length (fn-params a)) (length places))) (wrong (car maker) "one type for each field"))) arrows)
      (define-name! name ids types (map changes? fields) test (map reader-of fields))
      (fold (lambda (f t i sc)
              (let ((get (make-fn ids (list (list me self)) #f t #f)) (fixed? (not (changes? f))))
                (define (read e sc want) (read-field get (and fixed? (lambda (o) (object i o))) me always e sc want))
                (let ((sc (if (null? (cdr f)) sc (add (second f) (make-rule read get (and fixed? i)) (list-ref readers i) sc))))
                  (if fixed? sc (add (third f) (make-fn ids (list (list me self) (list (fresh 'new) t)) #f 'void #f) (fresh (third f)) sc)))))
            (let ((x (fresh 'x)) (is (cons 'rec (cons name (map (lambda (v) 'any) ids)))))
              (define (make e sc want) (make-record made (map (lambda (i) (and (not (changes? (list-ref fields i))) (lambda (o) (object i o)))) places) e sc want))
              (add (car maker) (make-rule make made #f) (fresh (car maker)) (if test (add test (make-fn '() (list (list x 'any)) #f boolean (list (list 'is x is) (list 'isnt x is))) (fresh test) sc) sc)))
            fields types numbers))))
(define (make-rule f type i) (list 'rule f type i))
(define (make-record made objects e sc want)    ; a new record; its fields are what it is given
  (let* ((rs (type-all (cdr e) sc)) (r (named (call-with (value made) rs e sc want))))
    (if (never? r) r
        (and-then r (conj* (map (lambda (object a)
                              (if (not object) yes
                                  (let ((o (object (result-object r))) (t (result-type a))) (conj (list 'is o t) (if (fits? t 'int) (same o (result-object a)) yes)))))
                            objects rs))))))
(define (read-field get object me always e sc want)
  (let* ((rs (type-all (cdr e) sc)) (r (call-with (value get) rs e sc want)))
    (if (never? r) r
        (let* ((it (result-object (car rs))) (r (also r (substitute-in-fact (list (cons me it)) always))))
          (if (not object) r
              (let* ((o (object it)) (inside (learn r sc)) (t (if inside (type-of o inside) none)))
                (make-result (if (none? t) (result-type r) t) (list 'isnt o 'false) (list 'is o 'false) o (result-after r))))))))
