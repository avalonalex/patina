;;; Types.  A type is a set of values.  Here it is an S-expression, so that types can be compared
;;; with equal? and printed.
;;;   any                          every value
;;;   int nat byte                 the whole numbers; those from 0 on; those from 0 to 255
;;;   frac float complex           other exact reals; inexact reals; other numbers
;;;   true false null char string symbol bytes eof port error      one kind of value each
;;;   void                         what expressions give that have nothing to say
;;;   other                        everything of a kind that is not in this list, promises for one
;;;   procedure vector record      any procedure, any vector, any record
;;;   (num 7) (sym tea)            this number, and this symbol
;;;   (text "tea")                 a string that is written in a program
;;;   (pair A D)  (vec A)          a pair; a vector of As
;;;   (fn vars params rest result test)      a procedure, see below
;;;   (both F ...)                 a procedure that has all these types
;;;   (param A)                    a parameter object
;;;   (rec name A ...)             a record type, with what it takes; (rec name): nobody knows what
;;;   (own name A ...)             a type that somebody else defines; (own name) as for a record
;;;   (use name A ...)             a type with a definition, which may mention itself
;;;   (var a)                      a type variable
;;;   (many A ...)                 several values at once, as a procedure can give them
;;;   (such x A P)                 the values x in A for which the fact P holds, see below
;;;   (or A ...)                   a union: flat, and no member is plainly inside another
;;; In a procedure type, vars are the variables of an (All (A ...) ...), params is a list of types,
;;; and rest is a type or #f.  test is #f, or (A B) for a procedure that tests its first argument:
;;; when it gives a true value the argument is an A, and when it gives #f it is no B.  A last part,
;;; the numbers of the parameters, is there if a condition in the type mentions one of them.

(define (tag t) (if (pair? t) (car t) t))
(define (tagged? t . tags) (and (memq (tag t) tags) #t))

;;; A type variable or a named type is a number, so that two with one name are never mixed up.  Only
;;; the names that this library defines itself are symbols.  The larger number is the younger one.
(define counter 0)
(define spellings '(?))
(define (fresh name)
  (set! counter (+ counter 1))
  (set! spellings (cons name spellings))
  counter)
(define (spelling id) (if (integer? id) (list-ref spellings (- counter id)) id))

(define (make-fn vars params rest result test . names)
  (append (list 'fn vars params rest result test) (if (member names '(() (()))) '() names)))
(define (fn-names f) (if (null? (list-tail f 6)) '() (list-ref f 6)))
(define (fn-vars f) (second f))
(define (fn-params f) (third f))
(define (fn-rest f) (list-ref f 3))
(define (fn-result f) (list-ref f 4))
(define (fn-test f) (list-ref f 5))

(define none '(or))
(define (none? t) (equal? t none))
(define (pair-type a d) (if (or (none? a) (none? d)) none (list 'pair a d)))
(define (list-of t) (if (none? t) 'null (list 'use 'Listof t)))         ; a list of nothing is ()
(define (list-type? t) (and (tagged? t 'use) (eq? (second t) 'Listof)))
(define everything                      ; `any`, taken apart
  '(null (pair any any) int frac float complex true false char string symbol vector bytes procedure
    record eof void port error other))

;;; Conditions.  A fact is (ge s), the sum s is at least 0, see arithmetic.scm; (is o A) or (isnt o
;;; A); or (and P ...) or (or P ...).  An o is a name for a value that never changes: a number, as
;;; that of a variable; (step o), a part of it, or its size; or (sum . s).  The unknowns in a sum are
;;; such names too.  And (ask test o ...) is #t or #f: does this test say yes to these values?
(define (make-such x a p)
  (cond ((equal? p '(and)) a) ((or (none? a) (equal? p '(or))) none)
        ((tagged? a 'such)              ; one name is enough for both conditions
         (make-such x (third a) (list 'and (with-objects (list (cons (second a) x)) (fourth a)) p)))
        (else (list 'such x a p))))
(define (plain t) (if (tagged? t 'such) (plain (third t)) t))   ; without the condition on top
;; A kind of whole numbers, as whole numbers with a condition; or #f for any other type.
(define (as-condition t)
  (define (between low high)
    (list 'such 'n 'int (list 'and (list 'ge (combine 1 (just 'n) -1 (fixed low)))
                              (if high (list 'ge (combine -1 (just 'n) 1 (fixed high))) '(and)))))
  (case (tag t)
    ((nat) (between 0 #f)) ((byte) (between 0 255)) ((num) (between (second t) (second t)))
    ((such) t)
    ((use) (let ((t (unfold t))) (and (tagged? t 'such) t)))
    (else #f)))
(define (->sum o) (if (tagged? o 'sum) (cdr o) (just o)))
(define (sum->object s)                 ; a sum that is just one unknown is that unknown
  (if (and (= 0 (constant-of s)) (= 1 (length (terms-of s))) (= 1 (cdar (terms-of s))))
      (caar (terms-of s))
      (cons 'sum s)))
(define (no-parts? t) (or (not (pair? t)) (memq (car t) '(num sym text))))  ; (sym fn) is a symbol
(define (changed-fact new type p)       ; (new o) is the object for o, or #f if only its parts change
  (define (sum s)
    (fold (lambda (t s) (combine 1 s (cdr t) (one (car t)))) (fixed (constant-of s)) (terms-of s)))
  (define (one o)                       ; a product is multiplied again
    (if (tagged? o 'times)
        (fold (lambda (o s) (or (multiply s (one o)) (just (fresh 'x)))) (fixed 1) (cdr o))
        (->sum (object o))))
  (define (object o)
    (cond ((new o)) ((not (pair? o)) o) ((tagged? o 'sum 'times) (sum->object (sum (->sum o))))
          ((eq? 'ask (car o)) (cons 'ask (cons (second o) (map object (cddr o)))))
          (else (list (car o) (object (second o))))))
  (let next ((p p))
    (case (car p)
      ((and or) (cons (car p) (map next (cdr p))))
      ((ge) (list 'ge (sum (second p))))
      (else (list (car p) (object (second p)) (type (third p)))))))
(define (with-objects s p)              ; s: ((object . object) ...)
  (changed-fact (lambda (o) (cond ((assoc o s) => cdr) (else #f)))
                (lambda (t) (with-objects-in-type s t)) p))
(define (with-objects-in-type s t)      ; its conditions can mention what stands around them
  (define (but ids) (filter (lambda (b) (not (memv (car b) ids))) s))
  (define (each s t) (if (pair? t) (cons (with-objects-in-type s (car t)) (each s (cdr t))) t))
  (cond ((or (null? s) (no-parts? t)) t)
        ((eq? (car t) 'such)
         (list 'such (second t) (with-objects-in-type s (third t))
               (with-objects (but (list (second t))) (fourth t))))
        ((eq? (car t) 'fn) (each (but (fn-names t)) t))
        (else (each s t))))
(define (objects-in-fact p)
  (define (of-sum s) (append-map (lambda (t) (of (car t))) (terms-of s)))
  (define (of o)
    (cond ((not (pair? o)) (list o)) ((eq? (car o) 'sum) (of-sum (cdr o)))
          ((eq? (car o) 'times) (append-map of (cdr o)))
          ((eq? (car o) 'ask) (append-map of (cddr o))) (else (of (second o)))))
  (case (car p)
    ((and or) (append-map objects-in-fact (cdr p))) ((ge) (of-sum (second p)))
    (else (append (of (second p)) (objects-in (third p))))))
(define (objects-in t)                  ; the numbers of the values that conditions in t mention
  (define (but ids l) (filter (lambda (o) (not (memv o ids))) l))
  (cond ((no-parts? t) '())
        ((eq? (car t) 'such)
         (append (objects-in (third t)) (but (list (second t)) (objects-in-fact (fourth t)))))
        ((eq? (car t) 'fn) (but (fn-names t) (append-map objects-in (cdr t))))
        (else (append (objects-in (car t)) (objects-in (cdr t))))))

;;; Definitions: of a named type, name -> (parameters type); of a record type, name -> (parameters
;;; field-types changes), where changes says of each field whether it can be changed.
(define definitions '())
(define (define-name! name . definition)
  (set! definitions (cons (cons name definition) definitions)))
(define (definition name)
  (cdr (or (assv name definitions)      ; `define-types` reads first what a condition needs
           (wrong (definition-read) "this type stands in a test of its own:"))))
(define unfolded '())                   ; the last answers of `unfold`, which is often asked
(define (unfold t)                      ; a (use name A ...), one step
  (cond ((null? (cddr t)) (second (definition (second t))))
        ((assoc t unfolded) => cdr)
        (else
         (let* ((d (definition (second t)))
                (new (substitute (map cons (first d) (cddr t)) (second d))))
           (set! unfolded (cons (cons t new) (first-ones unfolded 12)))
           new))))
(let ((a (list 'var (fresh 'A))))
  (define-name! 'Listof (cdr a) (list 'or 'null (list 'pair a (list 'use 'Listof a)))))
(define (field-types t)                 ; of a (rec name A ...), or with `unknown` as every A
  (let* ((d (definition (second t)))
         (as (if (null? (cddr t)) (map (lambda (v) unknown) (first d)) (cddr t))))
    (map (lambda (f) (substitute (map cons (first d) as) f)) (second d))))
(define (as-defined name) (second (definition name)))    ; the type, or those of the fields, with its variables
(define (record-changes name) (third (definition name)))

;;; The parts of a type are what it is a union of.  Its members are the parts of its parts, when all
;;; names on top are opened.  (changed f t) puts (f m) in the place of each member m, and a name
;;; stays if all of its members do.
(define (parts t) (if (tagged? t 'or) (cdr t) (list t)))
(define (opened t)                      ; the parts of a union or of what a name stands for, or #f
  (case (tag t)                         ; for any other type, and for a name after the last step
    ((or) (cdr t))
    ((use) (and (weigh t) (parts (unfold t))))
    ((any) everything)
    (else #f)))
(define (members t) (let ((ts (opened t))) (if ts (append-map members ts) (list t))))
;; For who is not in a question.  Conditions are left out, so this can be more than what is in t.
(define (kinds-in t)
  (question (lambda ()
              (let next ((t t))
                (append-map (lambda (m) (if (tagged? m 'such) (next (plain m)) (list m)))
                            (members t))))))
(define (all-members t) (question (lambda () (members t))))    ; and here they stay
(define (changed f t)
  (let* ((ts (opened t)) (new (and ts (map-in-order (lambda (t) (changed f t)) ts))))
    (define (stays? new t) (or (none? new) (equal? new t)))
    (cond ((not ts) (f t)) ((null? ts) none) ((equal? new ts) t)
          ((not (memq #f (map stays? new ts))) (union (append-map parts new)))  ; compared already
          ((step!) (join* new))
          (else t))))                   ; to compare them would take too long now
(define (one-value? t)                  ; and not several at once?  `parse` keeps those out of names
  (not (any? (lambda (m) (tagged? m 'many)) (parts t))))

;;; What is in one or the other.  Only what is plainly inside another member is left out.
(define (join a b) (join* (list a b)))
(define (join* ts)
  (define (outside us ts)               ; those of ts that are in none of us
    (filter (lambda (t) (not (any? (lambda (u) (plainly-inside? t u)) us))) ts))
  (define (add t out)                   ; two parts of one type are never inside one another
    (let* ((ts (parts t)) (new (outside out ts)))
      (if steps                         ; in a question they count
          (set! steps (+ steps (quotient (* (length out) (length ts)) 4))))
      (append (outside new out) new)))
  (let ((ts (fold add '() ts)))
    (if (and (not (memq 'any ts))
             (every? (lambda (kind) (any? (lambda (t) (plainly-inside? kind t)) ts)) everything))
        (join* (cons 'any ts))          ; only several values at once are something else
        (union ts))))
(define (union ts) (if (and (pair? ts) (null? (cdr ts))) (car ts) (cons 'or ts)))
(define (plainly-inside? t u)
  (case (if (and (tagged? t 'such) (not (tagged? u 'or))) 'left (tag u))
    ((left) (or (equal? t u) (plainly-inside? (plain t) u)))
    ((pair) (and (tagged? t 'pair) (plainly-inside? (second t) (second u))      ; without equal?,
                 (plainly-inside? (third t) (third u))))        ; which would look at the rest again
    ((any) (one-value? t))
    ((or) (every? (lambda (t) (any? (lambda (u) (plainly-inside? t u)) (cdr u))) (parts t)))
    ((int nat byte) (or (eq? t u) (and (tagged? t 'nat 'byte 'num) (number-inside? t u))))
    ((symbol) (tagged? t 'symbol 'sym))
    ((string) (tagged? t 'string 'text))
    ((vector) (tagged? t 'vector 'vec))
    ((record) (tagged? t 'record 'rec))
    ((procedure) (tagged? t 'procedure 'fn 'both 'param))
    (else (or (equal? t u)
              (and (list-type? u)
                   (or (eq? t 'null)
                       (and (list-type? t) (plainly-inside? (third t) (third u)))
                       (and (tagged? t 'pair) (plainly-inside? (second t) (third u))
                            (plainly-inside? (third t) u))))))))
(define (number-inside? t u)            ; t is (num k), nat or byte
  (case (tag u)
    ((int) #t)
    ((nat) (or (not (pair? t)) (<= 0 (second t))))
    ((byte) (and (pair? t) (<= 0 (second t) 255)))
    (else #f)))

;;; What is in both, and what is in the first and not in the second.  Where the exact answer is no
;;; type here, or is not found, the answer is too large, never too small.  `meet` looks at pairs in
;;; pairs in pairs in pairs, and not deeper, because the exact answer may have no end.
(define (meet a b) (question (lambda () (meet-to 4 a b))))
(define (meet-to depth a b)
  (define (deeper a b) (meet-to (- depth 1) a b))
  (define (meet-union bs)               ; for one member of a
    (lambda (a)
      (let next ((bs bs) (found '()))
        (cond ((not (step!)) a)         ; after the last step nobody knows
              ((null? bs) (join* (reverse found)))
              (else (next (cdr bs) (cons (meet-members a (car bs) deeper) found)))))))
  (cond ((inside? a b) a) ((inside? b a) b)
        ((= depth 0) a)
        ((and (list-type? a) (list-type? b)) (list-of (deeper (third a) (third b))))
        (else (changed (meet-union (members b)) a))))
(define (meet-members a b deeper)
  (cond ((inside? a b) a) ((inside? b a) b)
        ((apart? a b) none)
        ((tagged? a 'such) (make-such (second a) (deeper (third a) b) (fourth a)))
        ((tagged? b 'such) (make-such (second b) (deeper a (third b)) (fourth b)))
        ((tagged? a 'many)
         (let ((ts (map-in-order (lambda (p) (deeper (car p) (cdr p)))
                                 (map cons (cdr a) (cdr b)))))
           (if (member none ts) none (cons 'many ts))))
        ((and (tagged? a 'pair) (tagged? b 'pair))
         (let ((cars (deeper (second a) (second b))))
           (pair-type cars (deeper (third a) (third b)))))
        ;; now either would do, and b is what a test says
        ((or (tagged? a 'var 'void) (tagged? b 'var)) b)
        ((and (tagged? b 'own) (not (tagged? a 'own))) b)
        (else a)))
(define (apart? a b)                    ; are the kinds of two members such that nothing is in both?
  (define (one-is? . tags) (or (memq (tag a) tags) (memq (tag b) tags)))
  (define (both-are? . tags) (and (memq (tag a) tags) (memq (tag b) tags)))
  (cond ((one-is? 'such)                ; what is inside can be a union, or have a name
         (every? (lambda (a) (every? (lambda (b) (apart? a b)) (members (plain b))))
                 (members (plain a))))
        ((one-is? 'many) (not (and (both-are? 'many) (= (length a) (length b)))))
        ((or (one-is? 'var) (both-are? 'pair) (both-are? 'vec) (both-are? 'fn 'both 'param)) #f)
        ((both-are? 'rec) (not (eqv? (second a) (second b))))
        ((or (and (promise-type? a) (known-kind? b)) (and (known-kind? a) (promise-type? b))) #t)
        ((one-is? 'void 'own) #f)       ; nobody knows what such a value is made of
        (else (not (or (plainly-inside? a b) (plainly-inside? b a))))))
;; A promise is none of these on the systems that we know.  But on one of them it is a pair, and
;; R7RS allows that it is a procedure.
(define (known-kind? m)
  (tagged? m 'num 'int 'nat 'byte 'frac 'float 'complex 'true 'false 'null 'char 'sym 'symbol
           'text 'string 'vec 'vector 'bytes 'eof 'rec))
(define (promise-type? m) (and (tagged? m 'own) (eq? (second m) 'Promiseof)))
(define (minus a b) (question (lambda () (left-of a b))))
(define (left-of a b)
  (changed (lambda (a) (fold (lambda (b a) (left-of-member a b)) a (parts b))) a))
(define (left-of-member a b)
  (cond ((inside? a b) none)
        ((tagged? a 'such) (make-such (second a) (left-of (third a) b) (fourth a)))
        ((not (and (tagged? a 'pair) (tagged? b 'pair))) a)
        ((inside? (second a) (second b)) (pair-type (second a) (left-of (third a) (third b))))
        ((inside? (third a) (third b)) (pair-type (left-of (second a) (second b)) (third a)))
        (else a)))

;;; A test like box? finds out that something is a box, and not what may be in it.  The type for
;;; that is (rec Box), some box.  In the type t of its field stands `unknown` then.  What is read
;;; from the field has to have a type that is large enough for all that it can be: (seen t #t).  And
;;; what may be written into it one that is small enough, usually nothing: (seen t #f).
;;;
;;; And a condition can only be about values that are still the same.  One look at the body of a
;;; procedure stands for many runs of it, and what is made in there is something else each time.  So
;;; (forgotten limit t #t) is t without what it says about values younger than limit.
(define unknown '(var 0))
(define (seen t larger?) (blurred (lambda (t) (memv 0 (type-variables t))) t larger?))
(define (forgotten limit t larger?)
  (blurred (lambda (t) (any? (lambda (o) (and (integer? o) (> o limit))) (objects-in t))) t larger?))
(define (blurred lost? t larger?)
  (define (part t) (blurred lost? t larger?))
  (define (given t) (blurred lost? t (not larger?)))
  (define (clear? p) (not (lost? (list 'such (second t) 'any p))))
  (cond ((not (lost? t)) t)
        ((tagged? t 'pair) (pair-type (part (second t)) (part (third t))))
        ((tagged? t 'or) (join* (map part (cdr t))))
        ((and (tagged? t 'such) larger?)
         (let ((p (fourth t)))
           (make-such (second t) (part (third t))
                      (cons 'and (filter clear? (if (eq? (car p) 'and) (cdr p) (list p)))))))
        ((tagged? t 'many) (cons 'many (map part (cdr t))))
        ((list-type? t) (list-of (part (third t))))
        ((and (tagged? t 'fn) (or larger? (not (fn-test t))))
         (make-fn (fn-vars t) (map given (fn-params t)) (given (fn-rest t))
                  (part (fn-result t)) #f (fn-names t)))
        ((not larger?) none)
        ((tagged? t 'rec 'own) (list (car t) (second t)))
        ((tagged? t 'vec) 'vector)
        (else 'any)))

;;; Type variables, and types in their place: s is a list of (variable . type).  Those of an All in
;;; t belong to it, and are left alone.  Even if an All around it has the same number: with
;;; (All (B) (-> A B)) for (K A), (K (K A)) becomes (All (B) (-> (All (B) (-> A B)) B)).
(define (type-variables t)
  (cond ((no-parts? t) '())
        ((eq? (car t) 'var) (list (second t)))
        (else (let ((ids (append (type-variables (car t)) (type-variables (cdr t)))))
                (if (eq? (car t) 'fn) (filter (lambda (v) (not (memv v (fn-vars t)))) ids) ids)))))
(define (substitute s t)
  (define (in t) (substitute s t))
  (define (in-procedure s)
    (define (in t) (substitute s t))
    (make-fn (fn-vars t) (map in (fn-params t)) (in (fn-rest t)) (in (fn-result t))
             (and (fn-test t) (map in (fn-test t))) (fn-names t)))
  (if (not (pair? t)) t
      (case (car t)
        ((var) (let ((b (assv (second t) s))) (if b (cdr b) t)))
        ((or) (join* (map in (cdr t))))
        ((such) (make-such (second t) (in (third t)) (changed-fact (lambda (o) o) in (fourth t))))
        ((pair) (pair-type (in (second t)) (in (third t))))
        ((fn) (in-procedure (filter (lambda (b) (not (memv (car b) (fn-vars t)))) s)))
        (else (if (list-type? t) (list-of (in (third t))) (cons (car t) (map in (cdr t))))))))

;;; The type of a value that is written in a program.  Whole numbers, symbols, strings, and lists
;;; of up to 8 elements say exactly what they are.  (1/2 is just a frac, and #\a a char.)  Of a
;;; longer list, and of a vector, only what its elements have in common is in the type.  A list like
;;; (sum 1 2 3 4 5 6 7 8) has a tag in front, and that is no element like the others.  A long list
;;; begins on level 1, where a number is just a number, and on level 2 a symbol is just a symbol.
;;; What is very large, or a circle, is `any` further inside.
(define (whole? d) (and (number? d) (exact? d) (integer? d)))
(define (type-of-datum d)
  (define left 100000)
  (define (too-large? depth) (or (< left 0) (> depth 1000)))
  (define (go d level depth)
    (set! left (- left 1))
    (cond ((too-large? depth) 'any)
          ((null? d) 'null) ((eq? d #t) 'true) ((eq? d #f) 'false) ((char? d) 'char)
          ((symbol? d) (if (< level 2) (list 'sym d) 'symbol))
          ((string? d) (if (< level 2) (list 'text d) 'string)) ((bytevector? d) 'bytes)
          ((whole? d) (cond ((= level 0) (list 'num d)) ((< d 0) 'int) (else 'nat)))
          ((number? d) (cond ((not (real? d)) 'complex) ((inexact? d) 'float) (else 'frac)))
          ((vector? d) (list 'vec (in-common general (vector->list d) level depth)))
          ((and (list? d) (> (length d) 8))
           (let* ((tag? (symbol? (car d)))
                  (t (in-common (lambda (t) t) (if tag? (cdr d) d) (max level 1) depth))
                  (some (list 'pair t (list-of t))))
             (if tag? (list 'pair (go (car d) level depth) some) some)))
          ((pair? d) (each d level depth))
          (else 'any)))
  (define (each d level depth)          ; of these pairs, one after the other
    (cond ((too-large? depth) 'any)
          ((pair? d) (let* ((a (go (car d) level (+ depth 1))) (d (each (cdr d) level (+ depth 1))))
                       (list 'pair a d)))
          (else (go d level depth))))
  ;; If there are more than 30 different elements, then once more on the next level.  Everything
  ;; inside can be looked at three times then, and inside of that nine times: so one long list or
  ;; vector counts as much as 100 pairs, and no more than 10 can be in each other.
  (define (in-common change ds level depth)
    (let next ((l ds) (t none))
      (cond ((null? l) t)
            ((<= (length (parts t)) 30)
             (next (cdr l) (join t (change (go (car l) level (+ depth 100))))))
            ((< level 2) (in-common change ds (+ level 1) depth))
            (else 'any))))
  (go d 0 0))
(define (general t)                     ; for a place that can be written to: #f may become #t
  (case (tag (plain t))
    ((true false) '(or true false)) ((num nat) 'int) ((sym) 'symbol) ((text) 'string)
    (else (plain t))))
