;;; From the types that a person writes to those of this library, and back.
;;;
;;; What the names mean is a list of (name type n meaning): how many types follow the name in
;;; (name A ...), and the type to whose end they go, or a procedure that makes a type of them.  In
;;; the checker the same list has the variables too, with another word than `type`.
(define standard-types
  (append
   (map (lambda (l) (list (first l) 'type 0 (second l)))
        '((Any any) (Nothing (or)) (Integer int) (Natural nat) (Byte byte) (Fraction frac)
          (Rational (or int frac)) (Float float) (Real (or int frac float)) (Complex complex)
          (Number (or int frac float complex)) (Boolean (or true false)) (Null null) (Char char)
          (String string) (Symbol symbol) (Bytevector bytes) (Eof eof) (Void void) (Port port)
          (Error error) (Procedure procedure) (Vector vector) (Record record) (Other other)
          (Environment (own Environment))))
   (list '(Vectorof type 1 (vec)) '(Parameterof type 1 (param))
         '(Promiseof type 1 (own Promiseof)) (list 'Listof 'type 1 list-of)
         (list 'Pairof 'type 2 pair-type))))
(define (type-named x names)            ; (n meaning), or #f
  (let ((b (assq x names))) (and b (eq? 'type (second b)) (cddr b))))

;; These have a meaning of their own in types.
(define words '(U List Values -> case-> All quote * : / where))
;; A type that makes no sense is an error, and the part that is wrong comes with it.  If it stands
;; in a definition, that comes too.
(define definition-read (make-parameter #f))
(define (wrong part . words)
  (define port (open-output-string))
  (for-each (lambda (w) (display w port)) words)
  (apply error (get-output-string port) part
         (if (memq (definition-read) (list part #f)) '() (list (definition-read)))))
(define (twice? l) (and (pair? l) (or (and (memq (car l) (cdr l)) #t) (twice? (cdr l)))))
(define (names? l)                      ; can these be the names of a definition, or of an All?
  (define (check x)
    (if (memq x words) (wrong x "this word has a meaning in types already, and cannot be a name:")))
  (and (list? l) (every? symbol? l) (not (twice? l)) (begin (for-each check l) #t)))
(define (look-through x)                ; is it a circle, or too large for any question about it?
  (define left step-limit)
  (define (tree? x)
    (or (not (pair? x))
        (and (> left 0) (begin (set! left (- left 1)) (tree? (car x))) (tree? (cdr x)))))
  (if (not (tree? x)) (wrong x "this is a circle, or much too large:")))

(define (parse t names) (look-through t) (parse-any t names))
(define (parse-any t names)
  (define (one t) (parse-one t names))
  (cond ((symbol? t) (parse-name t '() t names))
        ((null? t) 'null) ((eq? t #t) 'true) ((eq? t #f) 'false) ((whole? t) (list 'num t))
        ((not (pair? t)) (wrong t "this is not a type:"))
        ((not (list? t)) (wrong t "a type is a list, and this ends with a dot and something else:"))
        ((and (memq '-> (cdr t)) (not (eq? (car t) 'quote)))
         (wrong t "the arrow comes first, as in (-> Integer String):"))
        ((named-item? t) (parse-item t names '() (lambda (x type names) type)))
        (else
         (case (car t)
           ((quote)
            (cond ((not (= 2 (length t))) (wrong t "this is not a type:"))
                  ((symbol? (second t)) (list 'sym (second t)))
                  ((pair? (second t)) (wrong t "this is not a type:"))
                  (else (parse-any (second t) names))))
           ((U) (join* (map-in-order (lambda (t) (parse-any t names)) (cdr t))))
           ((List) (fold pair-type 'null (reverse (map-in-order one (cdr t)))))
           ((Values) (cons 'many (map-in-order one (cdr t))))
           ((->) (parse-procedure t names))
           ((case->)
            (let ((ts (map-in-order one (cdr t))))
              (if (and (pair? ts) (every? (lambda (t) (tagged? t 'fn)) ts)) (cons 'both ts)
                  (wrong t "case-> takes types that begin with ->, one or more:"))))
           ((All)
            (if (not (and (= 3 (length t)) (names? (second t))))
                (wrong t "I want (All (A ...) type), with different names:"))
            (let* ((ids (map fresh (second t)))
                   (f (parse-any (third t) (with-variables (second t) ids names))))
              (define (all f)
                (if (tagged? f 'fn) (cons 'fn (cons (append ids (fn-vars f)) (cddr f)))
                    (wrong t "All is for the type of a procedure:")))
              (if (tagged? f 'both) (cons 'both (map all (cdr f))) (all f))))
           (else (if (symbol? (car t)) (parse-name (car t) (cdr t) t names)
                     (wrong t "this is not a type:")))))))
;; What is inside of a procedure can mention the variables of its type.  So they cannot have the
;; name of a type: nobody could say which of the two is meant there.
(define (with-variables xs ids names)
  (define (check x)
    (let ((known (or (type-named x names) (type-named x standard-types))))    ; a variable can hide it
      (if (and known (not (tagged? (second known) 'var)))
          (wrong x "this is a type already, so the variable needs another name:"))))
  (for-each check xs)
  (append (map (lambda (x id) (list x 'type 0 (list 'var id))) xs ids) names))
(define (letter? x) (and (symbol? x) (= 1 (string-length (symbol->string x)))))
(define (parse-one t names)             ; where one value is, and not several at once
  (let ((new (parse-any t names)))
    (if (one-value? new) new (wrong t "here is a place for exactly one value:"))))
(define (parse-name name arguments t names)
  (let* ((meaning
          (cond ((type-named name names))
                ((eq? name 'List)
                 (wrong name "a list of any length is a (Listof A), and one with two elements is a"
                             " (List A B), but this is no type by itself:"))
                ((memq name words) (wrong name "this word is no type by itself:"))
                ((and (= 1 (length arguments)) (symbol? (car arguments))
                      (type-named (car arguments) names)
                      (char<=? #\a (string-ref (symbol->string name) 0) #\z))
                 (wrong t "there is no type with this name, and a value with a name is written"
                        " (" name " : " (car arguments) "):"))
                ((letter? name)
                 (wrong name "there is no type with this name (for any type, write (All (" name
                             ") (-> ...)) or (define-type (name " name ") ...)):"))
                (else (wrong name "there is no type with this name:"))))
         (n (first meaning)) (type (second meaning)))
    (cond ((and (null? arguments) (tagged? type 'rec 'own)) type)       ; Box: some box
          ((not (= n (length arguments)))
           (wrong t "this name takes " n (if (= n 1) " type" " types") ", and gets "
                  (length arguments) ":"))
          (else (let ((ts (map-in-order (lambda (t) (parse-one t names)) arguments)))
                  (cond ((procedure? type) (apply type ts))
                        ((null? ts) type)
                        (else (append type ts))))))))
(define (parse-procedure t names)       ; (-> A ... R), (-> A ... B * R), and a test at the end
  (let next ((ts (cdr t)) (ids '()) (params '()) (rest #f) (names names))
    (define (one t) (parse-one t names))
    (cond ((null? ts) (wrong t "the last type in it is that of the result, and there is none:"))
          ((or (null? (cdr ts)) (eq? (second ts) ':))
           (let* ((test? (pair? (cdr ts)))
                  (result ((if test? parse-one parse-any) (first ts) names)))
             (if (and test? (null? params))
                 (wrong t "this tests its first argument, and takes none:"))
             (let* ((params (reverse params)) (test (and test? (parse-test t (cddr ts) names)))
                    (inside (objects-in (list params rest result test))))
               (make-fn '() params rest result test
                        (if (any? (lambda (id) (memv id inside)) ids) (reverse ids) '())))))
          (rest (wrong t "after the * comes the type of the result, and nothing else:"))
          ((eq? (second ts) '*) (next (cddr ts) ids params (one (first ts)) names))
          ((named-item? (first ts))
           (let ((further-on (map first (filter named-item? (filter pair? (cdr ts))))))
             (parse-item (first ts) names further-on
               (lambda (x type names) (next (cdr ts) (cons x ids) (cons type params) #f names)))))
          (else (next (cdr ts) (cons (fresh 'argument) ids) (cons (one (first ts)) params) #f
                      names)))))
(define (parse-test t after names)      ; A, or A / B
  (cond ((= 1 (length after)) (let ((a (parse-one (first after) names))) (list a a)))
        ((and (= 3 (length after)) (eq? (second after) '/))
         (map-in-order (lambda (t) (parse-one t names)) (list (first after) (third after))))
        (else (wrong t "after the : I want one type, or two with a / between them:"))))

;;; Conditions: (x : A), or (x : A where test ...).  In the tests x is the value.  What comes after
;;; in a procedure type can mention x, too.  So k gets a number for it, the type, and more names.
(define (named-item? t)
  (and (pair? t) (pair? (cdr t)) (eq? ': (second t)) (not (eq? 'quote (car t)))))
(define to-come (make-parameter '()))    ; the names of parameters that come later
(define (parse-item t names further-on k)
  (if (not (and (list? t) (<= 3 (length t)) (names? (list (first t)))
                (or (= 3 (length t)) (and (eq? 'where (fourth t)) (< 4 (length t))))))
      (wrong t "I want (name : type) or (name : type where test ...):"))
  (let* ((x (first t)) (o (fresh x)) (a (parse-one (third t) names))
         (known (lambda (o a) (cons (list x 'object o (list 'is o a)) names)))
         (p (if (= 3 (length t)) yes
                (parameterize ((to-come further-on)) (parse-tests (list-tail t 4) (known o a)))))
         (own? (lambda (p) (and (eq? 'is (car p)) (eqv? o (second p)))))    ; (string? x): a type
         (ps (if (eq? 'and (car p)) (cdr p) (list p)))
         (a (fold (lambda (p a) (if (own? p) (meet a (third p)) a)) a ps))
         (type (make-such o a (apply conj (filter (lambda (p) (not (own? p))) ps))))
         (o (fresh x)))
    (k o type (known o type))))
;; Tests are written as a program would write them, and mean the same.  So their words have to be
;; those of standard Scheme, every part has to be what a procedure takes, and each test can rely on
;; those before it.  What the checker knows where the type stands is in reading-scope.
(define reading-scope (make-parameter #f))
(define object-of-variable #f)          ; from its entry in the names, or #f; see look.scm
(define (set-object-of-variable! f) (set! object-of-variable f))
(define field-read #f)                  ; from the entry of a reader: (step type), or #t if somebody can
                                        ; write into the field, or #f; see records.scm
(define (set-field-read! f) (set! field-read f))
(define own-test #f)                    ; (own-test name names): a test that the program defines, as
(define (set-own-test! f) (set! own-test f))    ; (number type), or #f; see steady.scm
;; What a condition needs to make sense, as that n is an Integer in (< i n), is a part of it, if
;; nobody can know that yet: n can be a variable of a loop, or be defined further down.
(define need! (make-parameter #f))
(define (parse-tests ps names)
  (define needed '())
  (parameterize ((need! (lambda (f) (if (not (member f needed)) (set! needed (cons f needed))))))
    (let ((p (tests-in ps names
               (fold (lambda (b sc)
                       (if (and (eq? 'object (second b)) (< 3 (length b)) (pair? (fourth b)))
                           (assume (fourth b) sc)
                           sc))
                     (or (reading-scope) nothing-known) names))))
      (apply conj (append needed (list p))))))
(define (tests-in ps names sc)
  (if (null? ps) yes
      (let ((p (test-in (car ps) names sc))) (conj p (tests-in (cdr ps) names (or (assume p sc) sc))))))
(define (standard-word x names)
  (if (memq (second (or (assq x names) '(#f #f))) '(#f standard word)) x
      (wrong x "here this is not the one of standard Scheme, and so a type cannot use it:")))
(define (test-in p names sc)
  (define (takes least most)
    (if (not (<= least (length (cdr p)) most)) (wrong p "the number of arguments is not right:")))
  (define (tests ps) (tests-in ps names sc))
  (define (x) (term-in (second p) 'any names sc))
  (define (against-0 op) (takes 1 1) (compared op (list (second p) 0)))
  (define (compared op es)
    (define (number e)                  ; (object whole?)
      (let ((o (term-in e 'any names sc)))
        (define (is? t) (prove (list 'is o t) sc))
        (cond ((is? 'int) (list o #t))
              ((not-read-yet? e o names sc) (list (term-in e 'int names sc) #t))
              ((is? '(or int frac float)) (list o #f))
              ((and (eq? op '=) (is? '(or int frac float complex))) (list o #f))
              (else (wrong e "in a condition this has to be " (if (eq? op '=) "a number:" "Real:"))))))
    (let next ((l (map-in-order number es)))
      (if (null? (cdr l)) yes
          (let ((a (first l)) (b (second l)))
            (conj (if (and (second a) (second b)) (compare op (->sum (first a)) (->sum (first b)))
                      (compared-as op (first a) (first b)))
                  (next (cdr l)))))))
  (cond ((boolean? p) (if p yes no))
        ((symbol? p) (list 'isnt (term-in p 'any names sc) 'false))
        ((not (and (pair? p) (list? p) (symbol? (car p)))) (wrong p "this is not a test:"))
        ((and own-test (own-test p names)) => (lambda (l) (answer-in p (first l) (second l) names sc)))
        (else
         (case (standard-word (car p) names)
           ((and) (tests (cdr p)))
           ((if) (takes 3 3)            ; (and (or (not a) b) (or a c))
                 (conj (opposite (tests (list (second p) (list 'not (third p)))))
                       (opposite (tests (list (list 'not (second p)) (list 'not (fourth p)))))))
           ((or) (opposite (tests (map (lambda (q) (list 'not q)) (cdr p)))))
           ((not) (takes 1 1) (opposite (test-in (second p) names sc)))
           ((< <= = > >=)
            (takes 2 100) (compared (car p) (cdr p)))
           ((:) (takes 2 2) (list 'is (x) (parse-one (third p) names)))
           ((zero?) (against-0 '=)) ((positive?) (against-0 '>)) ((negative?) (against-0 '<))
           ((eq? eqv? equal?) (takes 2 2) (list 'is (x) (constant-in-test (third p))))
           ((memq memv member)
            (takes 2 2)
            (let ((l (if (quoted? (third p)) (second (third p)) (third p))))
              (if (not (list? l)) (wrong p "this is not a test that a type can use:"))
              (list 'is (x) (join* (map (lambda (d) (constant-in-test (list 'quote d))) l)))))
           (else
            (let* ((b (assq (car p) names)) (f (and b (eq? 'standard (second b)) (third b)))
                   (test (and (tagged? f 'fn) (fn-test f))))
              (cond ((memq (car p) tests-by-name) (answer-in p (car p) f names sc))
                    ((not (and test (equal? (first test) (second test))))
                     (wrong p "this is not a test that a type can use:"))
                    (else
                     (takes 1 1)
                     (list 'is (term-in (second p) (first (fn-params f)) names sc) (first test))))))))))
;; Those of standard Scheme of which nothing else is known than what they have said.
(define tests-by-name
  '(even? odd? finite? infinite? nan? char=? char<? char>? char<=? char>=? char-alphabetic?
    char-numeric? char-whitespace? char-upper-case? char-lower-case?))
(define (answer-in p test f names sc)   ; p: a call of the test, that has the type f
  (let next ((es (cdr p)) (ts (fn-params f)) (ids (fn-names f)) (os '()) (places '()))
    (cond ((and (null? es) (null? ts)) (apply yes-to test (reverse os)))
          ((or (null? es) (null? ts)) (wrong p "the number of arguments is not right:"))
          (else
           (let ((o (term-in (car es) (with-objects-in-type places (car ts)) names sc)))
             (next (cdr es) (cdr ts) (if (null? ids) '() (cdr ids)) (cons o os)
                   (if (null? ids) '() (cons (cons (car ids) o) places))))))))
(define (quoted? e) (and (pair? e) (eq? 'quote (car e)) (list? e) (= 2 (length e))))
(define (constant-in-test e)            ; a value that all of these tests know by itself
  (let ((d (if (quoted? e) (second e) e)))
    (cond ((and (symbol? d) (quoted? e)) (list 'sym d)) ((boolean? d) (if d 'true 'false))
          ((and (null? d) (quoted? e)) 'null)
          (else (wrong e "a type can ask for symbols, #t, #f and '() this way, and not for:")))))
(define sizes '((length . (use Listof any)) (vector-length . vector) (string-length . string)
                (bytevector-length . bytes)))
(define (size? o) (and (pair? o) (assq (car o) sizes) #t))
;; car, cadr and all the others: the letters between c and r say what to take, the last one first.
(define names-of-paths
  '(car cdr caar cadr cdar cddr caaar caadr cadar caddr cdaar cdadr cddar cdddr
    caaaar caaadr caadar caaddr cadaar cadadr caddar cadddr
    cdaaar cdaadr cdadar cdaddr cddaar cddadr cdddar cddddr))
(define (steps-of name)
  (define (step c) (if (char=? c #\a) 'car 'cdr))
  (map step (cdr (reverse (cdr (string->list (symbol->string name)))))))
(define (term-in e t names sc)          ; the object that e is; it has to be a t
  (define (part i t) (term-in (list-ref e i) t names sc))
  (define (sum e) (->sum (term-in e 'int names sc)))
  (define (takes least most)
    (if (not (<= least (length (cdr e)) most)) (wrong e "the number of arguments is not right:")))
  (define (plus k) (lambda (e s) (combine 1 s k (sum e))))
  (define (path steps)
    (define (pair step t) (if (eq? step 'car) (list 'pair t 'any) (list 'pair 'any t)))
    (fold list (part 1 (fold pair 'any (reverse steps))) steps))
  (define o
    (cond ((whole? e) (cons 'sum (fixed e)))
          ((symbol? e)
           (let ((b (assq e names)))
             (cond ((and (not b) (memq e (to-come)))
                    (wrong e "this comes further on, so the condition has to stand there:"))
                   ((and (not b) (tagged? (definition-read) 'record))
                    (wrong e "the type of a field can only mention this field, and no other one:"))
                   ((not b) (wrong e "nothing with this name is known here:"))
                   ((memq (second b) '(object later)) (third b))
                   ((and object-of-variable (object-of-variable b)))
                   (else (wrong e (string-append "a type can mention the parameters before it, and"
                                                 " variables that are never assigned, and this is"
                                                 " neither:"))))))
          ((not (and (pair? e) (list? e) (symbol? (car e)))) (wrong e "this cannot stand in a type:"))
          ((field-read (assq (car e) names) names)
           => (lambda (l)
                (if (not (pair? l)) (wrong e "this field can be changed, and so a type cannot read it:"))
                (takes 1 1)
                (list (first l) (part 1 (second l)))))
          (else
           (case (standard-word (car e) names)
             ((+) (sum->object (fold (plus 1) (fixed 0) (cdr e))))
             ((-) (takes 1 100)
                  (sum->object (if (null? (cddr e)) (combine -1 (sum (second e)) 0 (fixed 0))
                                   (fold (plus -1) (sum (second e)) (cddr e)))))
             ((*) (sum->object
                   (fold (lambda (x s)
                           (let ((t (sum x)))
                             (or (multiply s t) (wrong e "this product is too large for a type:"))))
                         (fixed 1) (cdr e))))
             (else (let ((size (assq (car e) sizes)) (path? (memq (car e) names-of-paths)))
                     (if (not (or size path?)) (wrong e "this cannot stand in a type:"))
                     (takes 1 1)
                     (if path? (path (steps-of (car e))) (list (car e) (part 1 (cdr size))))))))))
  (if (or (eq? t 'any) (prove (list 'is o t) sc)) o
      (begin
        (if (not (not-read-yet? e o names sc)) (wrong e "in a condition this has to be " (show t) ":"))
        ((need!) (list 'is o t))
        o)))
(define (not-read-yet? e o names sc)    ; a variable whose type nobody knows here: it has to be what is needed
  (let ((b (and (symbol? e) (assq e names))))
    (and b (need!) (memq (second b) '(later variable)) (eq? 'any (type-of o sc)))))

;;; Named types: ((define-type name type) (define-type (name A ...) type) ...).  They can mention
;;; each other, so all the names come first.  Without a type nothing but the name is known.  And
;;; (record (name A ...) (type changes?) ...) is a record type with these fields.
(define (define-types forms names)      ; the names, and these
  (define (record? form) (eq? (car form) 'record))
  (define (head-of form)                ; (name A ...)
    (let ((head (and (list? form) (<= 2 (length form))
                     (or (record? form) (and (eq? (car form) 'define-type) (<= (length form) 3)))
                     (if (pair? (second form)) (second form) (list (second form))))))
      (parameterize ((definition-read form))
        (if (names? head) head
            (wrong form "I want (define-type name type) or (define-type (name A ...) type):")))))
  (if (list? forms) (for-each look-through forms) (wrong forms "I want a list of definitions:"))
  (let* ((heads (map-in-order head-of forms))
         (ids (map (lambda (head) (map fresh head)) heads))     ; for the name, and for each A
         (names (append (map (lambda (form head ids)
                               (list (car head) 'type (length (cdr head))
                                     (list (cond ((record? form) 'rec) ((null? (cddr form)) 'own)
                                                 (else 'use))
                                           (car ids))))
                             forms heads ids)
                        names)))
    (define all-forms (map list forms heads ids))
    (define (each-type f ls)
      (for-each (lambda (l)
                  (let ((form (first l)))
                    (if (or (record? form) (pair? (cddr form)))
                        (parameterize ((definition-read form)) (apply f l)))))
                ls))
    (if (twice? (map car heads)) (wrong (map car heads) "one of these names is defined twice:"))
    (each-type
     (lambda (form head ids)
       (define (type t) (parse-one t (with-variables (cdr head) (cdr ids) names)))
       (if (record? form)
           (define-name! (car ids) (cdr ids) (map-in-order type (map first (cddr form)))
             (map second (cddr form)))
           (define-name! (car ids) (cdr ids) (type (third form)))))
     (those-inside-first all-forms))
    (let* ((all (needed (map car ids))) (tops (tops-of all)) (tests (tests-of all))
           (steps (table all numbers-in)))
      (each-type
       (lambda (form head ids)
         (define (comes-back? first next) (leads-to? (after (car ids) first) (car ids) next))
         (if (comes-back? tops tops) (wrong form "this type is defined by nothing but itself:"))
         (if (comes-back? tests steps) (wrong form "this type stands in a test of its own:")))
       all-forms))
    names))

;; ls: ((form (name A ...) ids) ...).  A condition in one can need to know another one.
(define (those-inside-first ls)
  (define begun '())
  (define out '())
  (define (visit! l)
    (if (not (memq l begun))
        (begin (set! begun (cons l begun)) (look-in! (cddr (first l))) (set! out (cons l out)))))
  (define (look-in! x)
    (cond ((pair? x) (look-in! (car x)) (look-in! (cdr x)))
          ((symbol? x) (for-each (lambda (l) (if (eq? x (car (second l))) (visit! l))) ls))))
  (for-each visit! ls)
  (reverse out))

;;; Two kinds of definitions make no sense, because a name in them comes back to itself.  Only the
;;; names and variables are followed here, as the types behind them can grow for ever.  A table has
;;; (name number ...) for each of them: the numbers that one gets to from it in one step.
(define (body name)                     ; of a record: its fields, and they may come later
  (cond ((assv name definitions) => third) (else '())))
(define (names-in x)                    ; x: a type, or several
  (cond ((no-parts? x) '())
        ((memq (car x) '(use rec own)) (cons (second x) (append-map names-in (cddr x))))
        (else (append (names-in (car x)) (names-in (cdr x))))))
(define (numbers-in x) (append (names-in x) (type-variables x)))
(define (needed names)                  ; these, and all that their definitions need
  (let next ((todo names) (found '()))
    (cond ((null? todo) found)
          ((memv (car todo) found) (next (cdr todo) found))
          (else (next (append (numbers-in (body (car todo))) (cdr todo))
                      (cons (car todo) found))))))
(define (table names f) (map (lambda (name) (cons name (f (body name)))) names))
(define (after number table) (cond ((assv number table) => cdr) (else '())))
(define (leads-to? numbers name table)
  (let next ((todo numbers) (seen '()))
    (cond ((null? todo) #f)
          ((eqv? (car todo) name) #t)
          ((memv (car todo) seen) (next (cdr todo) seen))
          (else (next (append (after (car todo) table) (cdr todo)) (cons (car todo) seen))))))
;; What is handed to a parameter stands wherever the parameter stands, such as in a test.  So
;; (in-place type ids) gives the numbers in such a place, where the parameters in ids stand there.
(define (table-of-places names in-place)
  (let next ((ids '()))
    (let* ((table (table names (lambda (x) (in-place x ids))))
           (more (fold (lambda (l ids) (fold with ids (cdr l))) ids table)))
      (if (= (length more) (length ids)) table (next more)))))
(define (with x l) (if (memv x l) l (cons x l)))
(define (arguments-for ids t)           ; of a (use name A ...), those for the parameters in ids
  (map cdr (filter (lambda (b) (memv (car b) ids)) (map cons (parameters (second t)) (cddr t)))))
(define (parameters name) (cond ((assv name definitions) => second) (else '())))

;; Such as (define-type A (U A Integer)): nobody could say what its members are.
(define (tops-of names) (table-of-places names on-top))
(define (on-top t ids)
  (case (tag t)
    ((or) (append-map (lambda (t) (on-top t ids)) (cdr t)))
    ((var) (list (second t)))
    ((use) (cons (second t) (append-map (lambda (t) (on-top t ids)) (arguments-for ids t))))
    (else '())))

;; P = (-> Any Boolean : P) would be a paradox.  Take a procedure that says no to itself, and is
;; right about everything else.  If it is a P, its no is wrong, and so it is none.  And if it is
;; none, its no is right, and so it is one.  A condition is a test in the same way.
(define (tests-of names) (table-of-places names in-tests))
(define (in-tests x ids)
  (if (no-parts? x) '()
      (append (case (car x)
                ((fn) (numbers-in (fn-test x)))
                ((such) (numbers-in (fourth x)))
                ((use rec) (numbers-in (arguments-for ids x)))
                (else '()))
              (in-tests (car x) ids) (in-tests (cdr x) ids))))

;;; Back again.  This can be read by `parse`, and is the same type then, if no name in it has been
;;; given to something else.  (Only a string that stands for itself, "tea", has no notation.)
(define shown                           ; the types with a name, or a value, of their own
  (append '((true . #t) (false . #f) (null . '()))
          (map (lambda (l) (cons (list-ref l 3) (first l))) standard-types)))
(define (show t) (question (lambda () (written t))))    ; it can need new variables, see below
(define naming (make-parameter #f))     ; how a type that a program defines is called, see computed.scm
(define (named t) (if (naming) ((naming) t) (spelling (second t))))
(define (label id) (if (and (naming) (integer? id)) ((naming) (list 'here id)) (spelling id)))
(define (written t)
  (cond ((assoc t shown) => cdr)
        (else
         (case (car t)
           ((num text) (second t))
           ((sym) (list 'quote (second t)))
           ((pair) (let next ((d t) (ts '()))
                     (cond ((tagged? d 'pair) (next (third d) (cons (written (second d)) ts)))
                           ((eq? d 'null) (cons 'List (reverse ts)))
                           (else (fold (lambda (a d) (list 'Pairof a d)) (written d) ts)))))
           ((vec) (list 'Vectorof (written (second t))))
           ((param) (list 'Parameterof (written (second t))))
           ((or) (let ((ts (map written (grouped (cdr t)))))
                   (if (null? (cdr ts)) (car ts) (cons 'U ts))))
           ((many) (cons 'Values (map written (cdr t))))
           ((both) (cons 'case-> (map written (cdr t))))
           ((var) (named t))
           ((such) (cons (label (second t))
                         (cons ': (cons (written (third t))
                                        (cons 'where (written-tests (list (fourth t))))))))
           ((use rec own)
            (let ((name (named t)))
              (if (null? (cddr t)) name (cons name (map written (cddr t))))))
           (else
            (let* ((t (told-apart t)) (test (fn-test t)) (names (fn-names t))
                   (inside (objects-in (list (fn-params t) (fn-rest t) (fn-result t) test)))
                   (param (lambda (id a)        ; with its name, if something mentions it
                            (cond ((not (memv id inside)) (written a))
                                  ((tagged? a 'such)
                                   (written (list 'such id (third a)
                                                  (with-objects (list (cons (second a) id))
                                                    (fourth a)))))
                                  (else (list (label id) ': (written a))))))
                   (arrow (append '(->) (if (null? names) (map written (fn-params t))
                                            (map param names (fn-params t)))
                                  (if (fn-rest t) (list (written (fn-rest t)) '*) '())
                                  (list (written (fn-result t)))
                                  (cond ((not test) '())
                                        ((equal? (first test) (second test))
                                         (list ': (written (first test))))
                                        (else (list ': (written (first test)) '/
                                                    (written (second test))))))))
              (if (null? (fn-vars t)) arrow (list 'All (map label (fn-vars t)) arrow))))))))
;; With (define-type (K A) (All (B) (-> A B))), (K B) is no (All (B) (-> B B)): these are two Bs.
;; The one that belongs to the All is shown as B2.
(define (told-apart f)
  (if (null? (fn-vars f)) f
      (let next ((vars (fn-vars f)) (ids '())
                 (taken (map spelling (append (names-in f) (type-variables f)))))
        (if (null? vars)
            (cons 'fn (cons (reverse ids) (cddr (instance f (reverse ids)))))
            (let ((new (new-name (spelling (car vars)) taken)))
              (next (cdr vars) (cons (fresh new) ids) (cons new taken)))))))
(define (new-name name taken)
  (let next ((new name) (n 2))
    (if (not (memq new taken)) new
        (next (string->symbol (string-append (symbol->string name) (number->string n))) (+ n 1)))))
(define (grouped ts)                    ; what has one name together is shown as one
  (define (group g ts)                  ; at the place of the first of them
    (define (other? t) (not (member t (cdr g))))
    (if (not (every? (lambda (t) (member t ts)) (cdr g))) ts
        (let next ((ts ts))
          (if (other? (car ts)) (cons (car ts) (next (cdr ts)))
              (cons g (filter other? (cdr ts)))))))
  (fold group ts '((or int frac float complex) (or int frac float) (or int frac) (or true false))))
(define (written-one p)                 ; as one test
  (let ((l (written-tests (list p)))) (if (= 1 (length l)) (car l) (cons 'and l))))
(define (written-tests ps)              ; a <= b and b <= a is a = b
  (cond ((null? ps) '())
        ((eq? 'and (caar ps)) (written-tests (append (cdar ps) (cdr ps))))
        ((and (eq? 'ge (caar ps))
              (any? (lambda (p) (and (eq? 'ge (car p))
                                     (equal? (fixed 0) (combine 1 (second (car ps)) 1 (second p))) p))
                    (cdr ps)))
         => (lambda (q)
              (cons (let* ((s (second (car ps))) (t (two-sides s (constant-of s))))
                      (cons '= (if (number? (car t)) (reverse t) t)))
                    (written-tests (filter (lambda (p) (not (eq? p q))) (cdr ps))))))
        (else (cons (written-test (car ps)) (written-tests (cdr ps))))))
(define (written-test p)
  (case (car p)
    ((or)
     (cond ((null? (cdr p)) #f)
           ((and (= 3 (length p)) (eq? 'ge (car (second p))) (eq? 'ge (car (third p)))
                 (equal? (fixed -2) (combine 1 (second (second p)) 1 (second (third p)))))
            ;; a < b or b < a
            (list 'not (written-one (list 'and (list 'ge (combine 1 (second (third p)) 1 (fixed 1)))
                                          (list 'ge (combine 1 (second (second p)) 1 (fixed 1)))))))
           (else (cons 'or (map written-one (cdr p))))))
    ((is) (let ((o (written-object (second p))))
            (if (tagged? (second p) 'ask) (if (eq? 'true (third p)) o (list 'not o))
                (list ': o (written (third p))))))
    ((isnt) (list 'not (written-test (cons 'is (cdr p)))))
    (else
     (let* ((s (second p)) (c (constant-of s)))
       (if (< c 0) (cons '< (two-sides s (+ c 1))) (cons '<= (two-sides s c)))))))
(define (two-sides s c)                 ; what is subtracted stands on the left
  (define added? (every? (lambda (t) (< 0 (cdr t))) (terms-of s)))
  (define (side k)                      ; a number stands alone, if nothing else is on its side
    (written-sum (if added? (if (= k -1) (- c) 0) (if (> (* k c) 0) (* k c) 0))
                 (map (lambda (t) (cons (car t) (* k (cdr t))))
                      (filter (lambda (t) (> (* k (cdr t)) 0)) (terms-of s)))))
  (list (side -1) (side 1)))
(define (written-object o)
  (cond ((not (pair? o)) (label o))
        ((eq? 'sum (car o)) (written-sum (constant-of (cdr o)) (terms-of (cdr o))))
        ((eq? 'times (car o)) (cons '* (map written-object (cdr o))))
        ((eq? 'ask (car o)) (cons (label (second o)) (map written-object (cddr o))))
        ((vector? (car o)) (list (vector-ref (car o) 3) (written-object (second o))))
        (else (list (car o) (written-object (second o))))))
(define (written-sum c ts)
  (let ((all (append (map (lambda (t) (let ((o (written-object (car t))))
                                        (cond ((= 1 (cdr t)) o)
                                              ((tagged? (car t) 'times) (cons '* (cons (cdr t) (cdr o))))
                                              (else (list '* (cdr t) o)))))
                          ts)
                     (if (= c 0) '() (list c)))))
    (cond ((null? all) 0) ((null? (cdr all)) (car all)) (else (cons '+ all)))))
