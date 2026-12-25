;;; Types.  A type is a set of values.  Here it is an S-expression, so that types can be compared
;;; with equal? and printed.
;;;   any                          every value
;;;   int frac float complex       exact integers; other exact reals; inexact reals; other numbers
;;;   true false null char string symbol bytes eof void port error other      one kind of value each
;;;   procedure vector record      any procedure, any vector, any record
;;;   (sym s) (text s)             the symbol s alone; a string that is written in the program
;;;   (pair A D)  (vec A)          a pair; a vector of As
;;;   (fn vars params rest result test)      a procedure, see below
;;;   (both F ...)                 a procedure that has all these types
;;;   (lam key)                    a procedure whose text is known, and that has no type line
;;;   (rule f T i)                 a procedure of type T with a rule f for its calls; i is #f, or it
;;;                                reads the i-th field of a record, which never changes
;;;   (param A)  (escape cell)     a parameter object; the procedure that call/cc gives
;;;   (rec name A ...)             a record type, with its parameters
;;;   (own name A ...)             a type that somebody else defines, of which nothing is known here
;;;   (use name A ...)             a type with a definition, which may mention itself
;;;   (var a)                      a type variable; (var 0) is a type that nobody knows, see `seen`
;;;   (such x A P)                 the values x in A for which the fact P holds
;;;   (many A ...)                 several values at once
;;;   (or A ...)                   a union: flat, and no member is plainly inside another
;;; In a procedure type, params is ((x A) ...), and later types may mention x.  rest is a type or
;;; #f.  test is #f, or two facts, (yes no): what is known when the result is not #f, and when it
;;; is.

(define (second l) (cadr l))
(define (third l) (list-ref l 2))
(define (fourth l) (list-ref l 3))
(define (last l) (if (null? (cdr l)) (car l) (last (cdr l))))
(define (all-but-last l) (if (null? (cdr l)) '() (cons (car l) (all-but-last (cdr l)))))
(define (count-from i l) (if (null? l) '() (cons i (count-from (+ i 1) (cdr l)))))
(define (tag t) (if (pair? t) (car t) t))
(define (tagged? t . tags) (and (memq (tag t) tags) #t))

;;; Whatever has a name in a program gets a number, so that two things of one name are never mixed
;;; up: variables, type variables, named types, predicates.  A larger number is younger.
(define counter 0)
(define spellings '())
(define (fresh name)
  (set! counter (+ counter 1))
  (set! spellings (cons (strip name) spellings))
  counter)
(define (spelling id) (if (integer? id) (or (list-ref spellings (- counter id)) 'value) id))
(define (nameless? o) (and (integer? o) (not (list-ref spellings (- counter o)))))
(define (call-it! o e)                  ; for messages: an object that has no name yet is called e
  (if (nameless? o) (set-car! (list-tail spellings (- counter o)) (strip e))))
(define (without-naming os look)        ; what look gives; names that these get there are forgotten
  (let* ((os (filter nameless? os)) (r (look)))
    (for-each (lambda (o) (set-car! (list-tail spellings (- counter o)) #f)) os)
    r))

(define (make-fn vars params rest result test) (list 'fn vars params rest result test))
(define (fn-vars f) (second f))
(define (fn-params f) (third f))
(define (fn-rest f) (fourth f))
(define (fn-result f) (list-ref f 4))
(define (fn-test f) (list-ref f 5))
;; A condition on a type with a condition is one condition.
(define (make-such x type fact)
  (if (tagged? type 'such)
      (make-such x (such-type type)
                 (conj (substitute-in-fact (list (cons (such-name type) x)) (such-fact type)) fact))
      (list 'such x type fact)))
(define (such-name t) (second t))
(define (such-type t) (third t))
(define (such-fact t) (fourth t))
(define (plain t) (let ((t (bare t))) (if (tagged? t 'such) (plain (such-type t)) t)))

(define none '(or))
(define (none? t) (equal? t none))
(define (no-value? t) (empty? t '()))   ; is it in every value of t that there is none?
(define (empty? t path)                 ; path: the names that we are looking into
  (if (and (tagged? t 'use) (not (list-type? t)))
      (or (and (member t path) #t)
          (and (< (length path) 20) (empty? (unfold t) (cons t path))))
      (every? (lambda (m)
                (and (tagged? m 'pair) (or (empty? (second m) path) (empty? (third m) path))))
              (if (tagged? t 'or) (cdr t) (members t)))))
(define real '(or int frac float))
(define number '(or int frac float complex))
(define boolean '(or true false))
(define (list-of t) (if (equal? t '(or)) 'null (list 'use 'Listof t)))   ; a list of nothing is ()
(define any-list (list-of 'any))
(define everything                      ; `any`, taken apart
  '(null (pair any any) int frac float complex true false char string symbol vector bytes procedure
    record eof void port error other))

;;; Definitions: of a named type, name -> (parameters type types-of-the-values-it-takes); of a
;;; record type, name -> (parameters field-types changes test readers numbers this ways always
;;; tested).  changes says of each field whether it has a modifier.  The types mention the record
;;; itself as `this`.  If it can be made in several ways, ways has the types of the fields for each.
;;; always is what the conditions on the fields say, and tested says of each parameter whether one
;;; of them is about it.
(define definitions '())
(define (define-name! name . definition)
  (set! unfolded '()) (set! definitions (cons (cons name definition) definitions)))
(define (definition name) (cdr (assv name definitions)))
(define unfolded '())                   ; the last answers of `unfold`, because it is often asked
(define (unfold t)                      ; a (use name A ...), one step
  (cond ((assoc t unfolded) => cdr)
        (else
         (let* ((d (definition (second t)))
                (new (substitute (map cons (first d) (cddr t)) (second d))))
           (set! unfolded (cons (cons t new) (first-ones unfolded 12)))
           new))))
(define (bare t)                        ; if t is the name of a condition, that condition
  (let loop ((u t))
    (cond ((tagged? u 'such) u) ((and (tagged? u 'use) (not (list-type? u))) (loop (unfold u)))
          (else t))))
(define (first l) (car l))

(define (field-types t . o)             ; of a (rec name A ...); o: the record, if it has a name
  (let* ((d (definition (second t))) (s (map cons (first d) (cddr t)))
         (s (if (pair? o) (cons (cons (list-ref d 6) (car o)) s) s)))
    (map (lambda (f) (substitute s f)) (second d))))
(define (ways-to-make t)                ; a list of field types for each
  (let* ((d (definition (second t))) (s (map cons (first d) (cddr t))))
    (map (lambda (fs) (map (lambda (f) (substitute s f)) fs)) (list-ref d 7))))
(define (record-changes name) (third (definition name)))
(define (record-test name) (fourth (definition name)))   ; what it is called in the program
;; the names of the procedures that read the fields
(define (record-readers name) (list-ref (definition name) 4))
(define (record-numbers name) (list-ref (definition name) 5))    ; and their numbers
(define (record-always name o)          ; what is true of the fields of each such record o
  (let ((d (definition name)))
    (if (< (length d) 9) yes
        (substitute-in-fact (list (cons (list-ref d 6) o)) (list-ref d 8)))))
(define (record-tested name)         ; of each parameter: does a condition on the fields mention it?
  (let ((d (definition name))) (if (< (length d) 10) '() (list-ref d 9))))

;;; A test like box? finds out that something is a box, and not what may be in it.  The type for
;;; that is (rec Box (var 0)), some box.  What is read from it has to have a type that is large
;;; enough for all that it can be; and what may be written into it one that is small enough: usually
;;; nothing.  (seen t #t) is the first of the two, for the type t of a field, (seen t #f) the
;;; second.
(define unknown '(var 0))
(define (seen t larger?)
  (define (part t) (seen t larger?))
  (cond ((not (memv 0 (type-variables t))) t)
        ((tagged? t 'pair) (pair-type (part (second t)) (part (third t))))
        ((tagged? t 'or) (join* (map part (cdr t))))
        ((list-type? t) (list-of (part (third t))))
        ((and (tagged? t 'fn) (or larger? (not (fn-test t))))
         (make-fn (fn-vars t)
                  (map (lambda (p) (list (first p) (seen (second p) (not larger?)))) (fn-params t))
                  (and (fn-rest t) (seen (fn-rest t) (not larger?))) (part (fn-result t)) #f))
        ((not larger?) none)
        ((tagged? t 'rec 'own)
         (cons (car t)
               (cons (second t) (map (lambda (a) (if (sum? a) a unknown)) (cddr t)))))
        ((tagged? t 'vec) 'vector)
        (else 'any)))
;; One value of such a type has something in it.  Where it is given to a procedure that has a type
;; variable for that, it gets a name.
(define (with-names-for-unknown t)
  (define (go t)
    (case (tag t)
      ((rec own) (if (equal? t '(own Promiseof (var 0))) t
                     (map (lambda (a) (if (equal? a unknown) (list 'var (fresh '?)) a)) t)))
      ((or) (join* (map go (cdr t)))) ((pair) (list 'pair (go (second t)) (go (third t))))
      ((such) (list 'such (such-name t) (go (such-type t)) (such-fact t))) (else t)))
  (if (memv 0 (type-variables t)) (go t) t))
(define (type-variables t)              ; the numbers of those that stand in it
  (cond ((or (not (pair? t)) (memq (car t) '(sym text lam quote))) '())
        ((eq? (car t) 'var) (list (second t)))
        (else (append (type-variables (car t)) (type-variables (cdr t))))))

;;; The members of a type: what a union is a union of, with the names on top unfolded.
(define (members t)
  (case (tag t)
    ((or) (append-map members (cdr t)))
    ((use) (members (unfold t)))
    ((any) everything)
    (else (list t))))

(define (structure t)                   ; the same, without conditions: what is it made of?
  (append-map (lambda (m) (if (tagged? m 'such) (structure (such-type m)) (list m))) (members t)))

;;; Unions.  Only what is plainly inside another member is left out.
(define (join a b)
  (cond ((and (none? a) (not (tagged? b 'or))) b) ; the parts of `Any` are often joined
        ((and (none? b) (not (tagged? a 'or))) a)
        ((and (several? a) (several? b))
         (union-of (fold add-values (parts a) (parts b))))
        (else (join-types a b))))
;; Several values at once: (many A B) and (many C D) become (many (join A C) (join B D)), but for
;; one case.  Where a value of the one is #f and in the other cannot be, a test tells the two apart,
;; and both stay.
(define (several? t) (and (pair? (parts t)) (every? (lambda (m) (tagged? m 'many)) (parts t))))
(define (one-value? t)                  ; never several?
  (case (tag t)
    ((many) #f) ((or) (every? one-value? (cdr t)))
    ((use) (or (list-type? t) (one-value? (unfold t)))) (else #t)))
(define (how-many t)                    ; values there are, if that is always the same number; or #f
  (and (several? t) (let ((n (length (cdar (parts t)))))
                      (and (every? (lambda (m) (= n (length (cdr m)))) (parts t)) n))))
(define (add-values m ms)
  (define (never-false? t) (none? (meet t 'false)))
  (define (told-apart? m u)
    (any? (lambda (a b)
            (or (and (eq? a 'false) (never-false? b)) (and (eq? b 'false) (never-false? a))))
          (cdr m) (cdr u)))
  (let ((u (find? (lambda (u) (and (= (length u) (length m)) (not (told-apart? m u)))) ms)))
    (if u (map (lambda (x) (if (eq? x u) (cons 'many (map join (cdr u) (cdr m))) x)) ms)
        (append ms (list m)))))
(define (join-types a b) (union-of (append (parts a) (parts b))))
(define (union-of ts)
  (define (add t out)                   ; out: none of them is inside another one
    (let ((out (if (any? (lambda (u) (plainly-inside? u t)) out)
                   (filter (lambda (u) (not (plainly-inside? u t))) out)
                   out)))
      (if (any? (lambda (u) (plainly-inside? t u)) out) out (cons t out))))
  (let ((ts (fold add '() ts)))
    (if (and (pair? ts) (null? (cdr ts))) (car ts) (cons 'or (reverse ts)))))
(define (join* ts)
  (let ((ms (append-map parts ts)))
    (if (any? (lambda (m) (tagged? m 'many)) ms) (fold (lambda (t u) (join u t)) none ts)
        (union-of ms))))
(define (parts t) (if (tagged? t 'or) (cdr t) (list t)))
(define (plainly-inside? t u)
  (or (eq? u 'any) (equal? t u)
      (case (tag t)
        ((sym) (eq? u 'symbol))
        ((text) (eq? u 'string))
        ((vec) (eq? u 'vector))
        ((rec) (eq? u 'record))
        ((such) (plainly-inside? (such-type t) u))
        ((null) (list-type? u))
        ((pair) (cond ((tagged? u 'pair) (and (plainly-inside? (second t) (second u))
                                              (plainly-inside? (third t) (third u))))
                      ((list-type? u)
                       (and (plainly-inside? (second t) (third u)) (plainly-inside? (third t) u)))
                      (else #f)))
        ((use) (and (list-type? t) (list-type? u) (plainly-inside? (third t) (third u))))
        (else #f))))
(define (list-type? t) (and (tagged? t 'use) (eq? (second t) 'Listof)))
(define (elements-of t)                 ; what the elements of a list of this type can be
  (define limit counter)
  (define (elements t path)             ; path: the names that we have looked into, for any numbers
    (define key (numbers-in (list t)))
    (define (next m)
      (if (tagged? m 'pair)
          (join (second m)
                (elements (third m) (if (tagged? t 'use) (cons (car key) path) path)))
          none))
    (cond ((list-type? t) (third t)) ((member (car key) path) none)
          ((or (eq? t 'any) (> (length path) 20)) 'any)
          (else (join* (map next (structure (if (null? (cdr key)) t (caar (any-numbers t)))))))))
  (or (close (elements t '()) limit) 'any))
;; Does found? say yes to a part of the type t?  Into each definition we go once: a type that
;; mentions itself with other arguments is another type at each step.
(define (part? found? t)
  (let in? ((t t) (names '()))
    (define (one-of? ts) (any? (lambda (t) (in? t names)) ts))
    (or (found? t)
        (case (tag t)
          ((or pair many) (one-of? (cdr t)))
          ((such) (in? (such-type t) names))
          ((use) (or (one-of? (cddr t))
                     (and (not (memv (second t) names))
                          (in? (second (definition (second t))) (cons (second t) names)))))
          (else #f)))))

;;; Facts, and the objects they are about, stand in types; so substitution is for all three.  s is a
;;; list of (id . type) for type variables and (id . object) for variables.  A type can stand inside
;;; of itself, as in the type of (f (f 1)): so what begins inside is not replaced.
(define (without ids s)
  (if (any? (lambda (b) (memv (car b) ids)) s) (filter (lambda (b) (not (memv (car b) ids))) s) s))
(define (substitute s t)
  (define (go t)
    (if (not (pair? t)) t
        (case (car t)
          ((var) (let ((b (assv (second t) s))) (if b (cdr b) t)))
          ((sym text lam) t)
          ((fn)
           (let next ((ps (fn-params t)) (s (without (fn-vars t) s)) (params '()))
             (if (pair? ps)
                 (let ((x (first (car ps))))
                   (next (cdr ps) (without (list x) s)
                         (cons (list x (substitute s (second (car ps)))) params)))
                 (make-fn (fn-vars t) (reverse params) (substitute s (fn-rest t))
                          (substitute s (fn-result t))
                          (and (fn-test t)
                               (map (lambda (f) (substitute-in-fact s f)) (fn-test t)))))))
          ((such)
           (let ((f (substitute-in-fact (without (list (such-name t)) s) (such-fact t))))
             (cond ((equal? f no) none) ((equal? f yes) (go (such-type t)))
                   (else (list 'such (such-name t) (go (such-type t)) f)))))
          ((or) (join* (map go (cdr t))))
          ((use rec own)
           (if (list-type? t) (list-of (go (third t)))
               (cons (car t)
                     (cons (second t)
                           (map (lambda (a) (if (sum? a) (->sum (substitute-in-object s a)) (go a)))
                                (cddr t))))))
          (else (cons (car t) (map go (cdr t)))))))
  (if (null? s) t (go t)))

;;; An object is a name for a value that never changes:
;;;   n                            the variable with this number
;;;   (quote d)                    what is written in the program
;;;   (cons o o)                   a pair that was made of these; pairs never change here
;;;   (car o) (cdr o)              a part of another pair
;;;   (field i o reader)           the i-th field of a record, if nothing can change it
;;;   (length o) (vector-length o) (string-length o) (bytevector-length o)
;;;   (sum c (o . k) ...)          of whole numbers
;;;   (times o o ...)              a product of whole numbers, none of which is known
;;;   (values o ...)               several values at once
(define (substitute-in-object s o)
  (cond ((integer? o) (let ((b (assv o s))) (if b (cdr b) o)))
        ((eq? (car o) 'quote) o)
        ((sum? o)
         (sum->object (fold (lambda (t l)
                              (combine 1 l (cdr t) (->sum (substitute-in-object s (car t)))))
                            (constant (constant-of o)) (terms-of o))))
        ((eq? (car o) 'times)
         (fold (lambda (o p) (times (->sum p) (->sum (substitute-in-object s o)))) (constant 1)
               (cdr o)))
        ((memq (car o) '(cons values))
         (cons (car o) (map (lambda (o) (substitute-in-object s o)) (cdr o))))
        ((eq? (car o) 'field)
         (list 'field (second o) (substitute-in-object s (third o)) (fourth o)))
        (else (part-of (car o) (substitute-in-object s (second o))))))
(define (part-of which o)               ; (car o), (length o) ...; computed, if the value is known
  (cond ((not (pair? o)) (list which o))
        ((eq? (car o) 'cons)
         (case which
           ((car) (second o))
           ((cdr) (third o))
           ((length) (sum->object (plus (constant 1) (->sum (part-of 'length (third o))))))
           (else (list which o))))
        ((eq? (car o) 'quote)
         (let ((d (second o)))
           (case which
             ((car) (if (pair? d) (literal (car d)) (list which o)))
             ((cdr) (if (pair? d) (literal (cdr d)) (list which o)))
             ((length) (if (list? d) (constant (length d)) (list which o)))
             ((string-length) (if (string? d) (constant (string-length d)) (list which o)))
             ((vector-length) (if (vector? d) (constant (vector-length d)) (list which o)))
             (else (if (bytevector? d) (constant (bytevector-length d)) (list which o))))))
        (else (list which o))))
(define (literal d) (if (whole? d) (constant d) (list 'quote d)))
(define (whole? d) (and (number? d) (exact? d) (integer? d)))

;;; Facts:
;;;   (is o A) (isnt o A)          the value is in the type; is not in it
;;;   (ge s) (zero s)              the sum is at least 0; is 0
;;;   (holds p o ...) (fails p o ...)       the predicate p, known by its number, says yes; says no
;;;   (and P ...) (or P ...)
(define yes '(and))
(define no '(or))
;; The second is written as it is where the first is known, or is not so.  The order stays: a test
;; may make no sense without the ones before it.
(define (conj f g)                      ; both
  (let ((g (where-known f g)))
    (cond ((equal? f yes) g) ((equal? g yes) f) ((or (equal? f no) (equal? g no)) no)
          (else (cons 'and (append (parts-of 'and f) (parts-of 'and g)))))))
(define (disj f g)                      ; at least one
  (let ((g (where-denied f g)))
    (cond ((equal? f no) g) ((equal? g no) f) ((or (equal? f yes) (equal? g yes)) yes)
          (else (one-or-other (append (parts-of 'or f) (parts-of 'or g)))))))
;; Where o is a T or o is a U, o is a (U T U).
(define (one-or-other ps)
  (define (kind? p)
    (and (eq? (car p) 'is) (not (tagged? (second p) 'values))
         (equal? (third p) (plain (third p)))))
  (define (add p out)
    (let ((q (and (kind? p)
                  (find? (lambda (q) (and (kind? q) (equal? (second p) (second q)))) out))))
      (if (not q) (append out (list p))
          (map (lambda (r) (if (eq? r q) (list 'is (second p) (join (third q) (third p))) r))
               out))))
  (let ((ps (fold add '() ps))) (if (null? (cdr ps)) (car ps) (cons 'or ps))))
(define (where-known f g)
  (fold (lambda (p g) (if (eq? (car p) 'or) g (given p (opposite p) g))) g (parts-of 'and f)))
(define (where-denied f g)
  (fold (lambda (p g) (if (eq? (car p) 'and) g (given (opposite p) p g))) g (parts-of 'or f)))
(define (given p not-p f)
  (cond ((equal? f p) yes) ((equal? f not-p) no)
        ((eq? (car f) 'and) (rebuilt f conj p not-p)) ((eq? (car f) 'or) (rebuilt f disj p not-p))
        (else f)))
(define (rebuilt f join p not-p)
  (let ((parts (map (lambda (g) (given p not-p g)) (cdr f))))
    (if (equal? parts (cdr f)) f (fold (lambda (g out) (join out g)) (list (car f)) parts))))
(define (parts-of tag f) (if (eq? (car f) tag) (cdr f) (list f)))
(define (conj* fs) (fold (lambda (f g) (conj g f)) yes fs))
(define (disj* fs) (fold (lambda (f g) (disj g f)) no fs))
(define (opposite f)
  (case (car f)
    ((is) (cons 'isnt (cdr f))) ((isnt) (cons 'is (cdr f)))
    ((holds) (cons 'fails (cdr f))) ((fails) (cons 'holds (cdr f)))
    ((ge) (below-zero (second f)))
    ((zero) (disj (below-zero (second f)) (below-zero (negative (second f)))))
    ((and) (disj* (map opposite (cdr f))))
    ((or) (conj* (map opposite (cdr f))))))
(define (below-zero s) (list 'ge (combine -1 s 1 (constant -1))))
(define (at-most a b) (list 'ge (difference (->sum b) (->sum a))))
(define (less a b) (below-zero (difference (->sum a) (->sum b))))
(define (same a b)
  (let ((s (difference (->sum a) (->sum b))))
    (if (null? (terms-of s)) (if (= 0 (constant-of s)) yes no) (list 'zero s))))
(define (substitute-in-fact s f)
  (case (car f)
    ((is isnt) (list (car f) (substitute-in-object s (second f)) (substitute s (third f))))
    ((ge zero)
     (let ((s (->sum (substitute-in-object s (second f)))))    ; with a number for each variable
       (cond ((pair? (terms-of s)) (list (car f) s))           ; it is decided
             (((if (eq? (car f) 'ge) >= =) (constant-of s) 0) yes) (else no))))
    ((holds fails)
     (cons (car f) (cons (second f) (map (lambda (o) (substitute-in-object s o)) (cddr f)))))
    (else (fold (lambda (g out) ((if (eq? (car f) 'and) conj disj) out (substitute-in-fact s g)))
                (list (car f)) (cdr f)))))

;;; The variables that an object is made of, and those that a fact is about.
(define (variables-of o)
  (cond ((integer? o) (list o)) ((eq? (car o) 'quote) '())
        ((sum? o) (append-map (lambda (t) (variables-of (car t))) (terms-of o)))
        ((eq? (car o) 'field) (variables-of (third o)))
        (else (append-map variables-of (cdr o)))))
(define (variables-of-fact f)
  (case (car f)
    ((is isnt ge zero) (variables-of (second f)))
    ((holds fails) (append-map variables-of (cddr f)))
    (else (append-map variables-of-fact (cdr f)))))

;;; A type may only mention what is known where it is used.  (close t limit) is t without what it
;;; says about variables younger than limit, which is a larger type; or #f, if there is no such
;;; type.  It is needed wherever one look at a text stands for many runs of it: in a loop, x is
;;; another x each time.
(define (close t limit) (close-in t limit '()))
(define (young? id limit own) (and (> id limit) (not (memv id own))))
(define (young-object? o limit own) (any? (lambda (id) (young? id limit own)) (variables-of o)))
(define (young-fact? f limit own)
  (or (any? (lambda (id) (young? id limit own)) (variables-of-fact f))
      (let mentioned ((f f))
        (case (car f)
          ((is isnt) (not (equal? (third f) (close-in (third f) limit own))))
          ((holds fails) (younger? (second f) limit))        ; a test that is defined inside
          ((and or) (any? mentioned (cdr f)))
          (else #f)))))
(define (younger? id limit) (and (integer? id) (> id limit)))
;; Does the type variable p stand in t only where a larger type for it makes t larger?  path: the
;; variables for which this is being asked
(define (only-given? p t path)
  (define (absent? x) (not (memv p (type-variables x))))
  (define (inside? t) (only-given? p t path))
  (case (tag t)
    ((var) #t) ((or pair many) (every? inside? (cdr t)))
    ((such) (and (inside? (such-type t)) (absent? (such-fact t))))
    ((fn) (and (absent? (list (fn-params t) (fn-rest t) (fn-test t))) (inside? (fn-result t))))
    ((use) (every? (lambda (a q)
                     (or (absent? a)
                         (and (inside? a)
                              (or (memv q path)
                                  (only-given? q (second (definition (second t)))
                                               (cons q path))))))
                   (cddr t) (first (definition (second t)))))
    (else (absent? t))))
(define (weaker f limit)                ; the fact without what it says about younger variables
  (case (car f)
    ((and) (conj* (map (lambda (f) (weaker f limit)) (cdr f))))
    ((or) (disj* (map (lambda (f) (weaker f limit)) (cdr f))))
    (else (if (young-fact? f limit '()) yes f))))
(define (close-in t limit own)          ; own: the variables that the type itself binds
  (define path '())                     ; the names that we are looking into
  (call-with-current-continuation
   (lambda (give-up)
     ;; where a larger type would be wrong
     (define (fixed t own) (if (equal? t (go t own)) t (give-up #f)))
     (define (go t own)
       (if (not (pair? t)) t
           (case (car t)
             ((sym text) t)
             ((var) (if (young? (second t) limit own) (give-up #f) t))
             ((lam) (if (> (second t) limit) (give-up #f) t))
             ((such)
              (let* ((own (cons (such-name t) own)) (a (go (such-type t) own))
                     (f (conj* (filter (lambda (f) (not (young-fact? f limit own)))
                                       (parts-of 'and (such-fact t))))))
                (if (equal? f yes) a (list 'such (such-name t) a f))))
             ((fn)
              (let ((own (append (fn-vars t) (map first (fn-params t)) own)))
                (make-fn (fn-vars t)
                         (map (lambda (p) (list (first p) (fixed (second p) own))) (fn-params t))
                         (and (fn-rest t) (fixed (fn-rest t) own)) (go (fn-result t) own)
                         (and (fn-test t) (map (lambda (f) (if (young-fact? f limit own) yes f))
                                               (fn-test t))))))
             ((vec param escape) (map (lambda (a) (fixed a own)) t))
             ((own)
              (map (lambda (a)
                     (cond ((not (sum? a)) (fixed a own)) ((young-object? a limit own) (give-up #f))
                           (else a)))
                   t))
             ((or) (join* (map (lambda (a) (go a own)) (cdr t))))
             ((use)
              (let* ((name (second t)) (as (cddr t)) (d (definition name))
                     (new (map (lambda (a) (if (sum? a) a (go a own))) as)))
                (cond ((list-type? t) (list-of (car new)))
                      ((and (not (younger? name limit))
                            (every? (lambda (p a+b)
                                      (let ((a (car a+b)))
                                        (if (sum? a) (not (young-object? a limit own))
                                            (or (equal? a (cdr a+b))
                                                (only-given? p (second d) (list p))))))
                                    (first d) (map cons as new)))
                       (cons 'use (cons name new)))
                      ((memv name path) (give-up #f))
                      (else (let ((outer path))
                              (set! path (cons name path))
                              (let ((t (go (unfold t) own))) (set! path outer) t))))))
             ((rec) (if (younger? (second t) limit) (give-up #f))
              (cons 'rec (cons (second t) (map (lambda (a) (fixed a own)) (cddr t)))))
             (else (cons (car t) (map (lambda (a) (go a own)) (cdr t)))))))
     (go t own))))
