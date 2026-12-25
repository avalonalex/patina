;;; Types.  A type is a set of values.  Here it is an S-expression, so that types can be compared
;;; with equal? and printed.
;;;   any                          every value
;;;   int nat byte                 the whole numbers; those from 0 on; those from 0 to 255
;;;   frac float complex           other exact reals; inexact reals; other numbers
;;;   true false null char string symbol bytes eof port error      one kind of value each
;;;   void                         what expressions give that have nothing to say
;;;   other                        everything that has no type here
;;;   procedure vector record      any procedure, any vector, any record
;;;   (num 7) (sym tea)            this number, and this symbol
;;;   (text "tea")                 a string that is written in a program
;;;   (pair A D)  (vec A)          a pair; a vector of As
;;;   (fn vars params rest result test)      a procedure, see below
;;;   (both F ...)                 a procedure that has all these types
;;;   (param A)                    a parameter object
;;;   (rec name A ...)             a record type, with what it takes
;;;   (own name A ...)             a type that somebody else defines, of which nothing is known here
;;;   (use name A ...)             a type with a definition, which may mention itself
;;;   (var a)                      a type variable; (var 0) is a type that nobody knows, see `seen`
;;;   (many A ...)                 several values at once, as a procedure can give them
;;;   (or A ...)                   a union: flat, and no member is plainly inside another
;;; In a procedure type, vars are the variables of an (All (A ...) ...), params is a list of types,
;;; and rest is a type or #f.  test is #f, or (A B) for a procedure that tests its first argument:
;;; when it gives a true value the argument is an A, and when it gives #f it is no B.

(define (tag t) (if (pair? t) (car t) t))
(define (tagged? t . tags) (and (memq (tag t) tags) #t))

;;; A type variable or a named type is a number, so that two with one name are never mixed up.  The
;;; larger number is the younger one.
(define counter 0)
(define spellings '(?))                 ; of 0, the type that nobody knows
(define (fresh name)
  (set! counter (+ counter 1))
  (set! spellings (cons name spellings))
  counter)
(define (spelling id) (if (integer? id) (list-ref spellings (- counter id)) id))

(define (make-fn vars params rest result test) (list 'fn vars params rest result test))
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

;;; Definitions: of a named type, name -> (parameters type); of a record type, name -> (parameters
;;; field-types changes), where changes says of each field whether it can be changed.
(define definitions '())
(define (define-name! name . definition)
  (set! definitions (cons (cons name definition) definitions)))
(define (definition name) (cdr (assv name definitions)))
(define unfolded '())                   ; the last answers of `unfold`, which is often asked
(define (unfold t)                      ; a (use name A ...), one step
  (cond ((assoc t unfolded) => cdr)
        (else
         (let* ((d (definition (second t)))
                (new (substitute (map cons (first d) (cddr t)) (second d))))
           (set! unfolded (cons (cons t new) (first-ones unfolded 12)))
           new))))
(let ((a (list 'var (fresh 'A))))
  (define-name! 'Listof (cdr a) (list 'or 'null (list 'pair a (list 'use 'Listof a)))))
(define (field-types t)                 ; of a (rec name A ...)
  (let ((d (definition (second t))))
    (map (lambda (f) (substitute (map cons (first d) (cddr t)) f)) (second d))))
(define (record-changes name) (third (definition name)))

;;; The members of a type: what a union is a union of, with the names on top unfolded.
(define (members t)
  (case (tag t)
    ((or) (append-map members (cdr t)))
    ((use) (if (weigh t) (members (unfold t)) everything))       ; see `step!`
    ((any) everything)
    (else (list t))))
(define (parts t) (if (tagged? t 'or) (cdr t) (list t)))        ; the same, without unfolding
(define (one-value? t) (not (any? (lambda (m) (tagged? m 'many)) (parts t))))   ; a name is for one

;;; What is in one or the other.  Only what is plainly inside another member is left out.
(define (join a b) (join* (list a b)))
(define (join* ts)
  (define (add t out)                   ; out: none of them is inside another one
    (if (any? (lambda (u) (plainly-inside? t u)) out) out
        (cons t (filter (lambda (u) (not (plainly-inside? u t))) out))))
  (let ((ts (reverse (fold add '() (append-map parts ts)))))
    (cond ((and (pair? ts) (null? (cdr ts))) (car ts))
          ((every? (lambda (kind) (any? (lambda (t) (plainly-inside? kind t)) ts)) everything) 'any)
          (else (cons 'or ts)))))
(define (plainly-inside? t u)
  (or (equal? t u)
      (case (tag u)
        ((any) (not (tagged? t 'many)))
        ((or) (every? (lambda (t) (any? (lambda (u) (plainly-inside? t u)) (cdr u))) (parts t)))
        ((int nat byte) (and (tagged? t 'nat 'byte 'num) (number-inside? t u)))
        ((symbol) (tagged? t 'sym))
        ((string) (tagged? t 'text))
        ((vector) (tagged? t 'vec))
        ((record) (tagged? t 'rec))
        ((procedure) (tagged? t 'fn 'both 'param))
        ((pair) (and (tagged? t 'pair) (plainly-inside? (second t) (second u))
                     (plainly-inside? (third t) (third u))))
        ((use)
         (and (list-type? u)
              (or (eq? t 'null)
                  (and (list-type? t) (plainly-inside? (third t) (third u)))
                  (and (tagged? t 'pair) (plainly-inside? (second t) (third u))
                       (plainly-inside? (third t) u)))))
        (else #f))))
(define (number-inside? t u)            ; t is (num k), nat or byte
  (case (tag u)
    ((int) #t)
    ((nat) (or (not (pair? t)) (<= 0 (second t))))
    ((byte) (and (pair? t) (<= 0 (second t) 255)))
    (else #f)))

;;; What is in both, and what is in the first and not in the second.  Where the exact answer is not
;;; a type here the answer is too large, never too small.
(define (meet a b) (question (lambda () (meet-to 4 a b))))
(define (meet-to depth a b)
  (define (deeper a b) (meet-to (- depth 1) a b))
  (cond ((inside? a b) a) ((inside? b a) b)
        ((or (= depth 0) (not (step!))) a)
        ((and (list-type? a) (list-type? b)) (list-of (deeper (third a) (third b))))
        (else (let ((bs (members b)))
                (join* (append-map (lambda (a) (map (lambda (b) (meet-members a b deeper)) bs))
                                   (members a)))))))
(define (meet-members a b deeper)
  (define (two-of? . tags) (and (memq (tag a) tags) (memq (tag b) tags)))
  (cond ((inside? a b) a) ((inside? b a) b)
        ((or (tagged? a 'many) (tagged? b 'many))
         (let ((ts (if (and (two-of? 'many) (= (length a) (length b)))
                       (map deeper (cdr a) (cdr b)) (list none))))
           (if (member none ts) none (cons 'many ts))))
        ((tagged? a 'var) b) ((tagged? b 'var) a)
        ((or (and (promise-type? a) (known-kind? b)) (and (known-kind? a) (promise-type? b))) none)
        ((or (eq? b 'void) (tagged? a 'own)) a)        ; nobody knows what such a value is made of
        ((or (eq? a 'void) (tagged? b 'own)) b)
        ((two-of? 'pair)
         (pair-type (deeper (second a) (second b)) (deeper (third a) (third b))))
        ((or (two-of? 'vec) (two-of? 'fn 'both 'param)
             (and (two-of? 'rec) (eqv? (second a) (second b))))
         a)
        (else none)))
;; No value is of two of these kinds, says R7RS.  A promise is of none of them on the systems that
;; we know; but on one of them it is a pair, and R7RS allows that it is a procedure.
(define (known-kind? m)
  (or (tagged? m 'num 'sym 'text 'vec 'rec)
      (memq m '(int nat byte frac float complex true false null char string symbol bytes eof
                vector))))
(define (promise-type? m) (and (tagged? m 'own) (eq? (second m) 'Promiseof)))
(define (minus a b) (question (lambda () (left-of a b))))
(define (left-of a b)
  (if (tagged? b 'or) (fold (lambda (m a) (left-of a m)) a (cdr b))
      (let* ((ms (members a)) (left (map (lambda (m) (left-of-member m b)) ms)))
        (if (equal? left ms) a (join* left)))))
(define (left-of-member a b)
  (cond ((inside? a b) none)
        ((not (and (tagged? a 'pair) (tagged? b 'pair))) a)
        ((inside? (second a) (second b)) (pair-type (second a) (left-of (third a) (third b))))
        ((inside? (third a) (third b)) (pair-type (left-of (second a) (second b)) (third a)))
        (else a)))

;;; A test like box? finds out that something is a box, and not what may be in it.  The type for
;;; that is (rec Box (var 0)), some box.  What is read from it has to have a type that is large
;;; enough for all that it can be; and what may be written into it one that is small enough: usually
;;; nothing.  (seen t #t) is the first of the two, for the type t of a field, and (seen t #f) the
;;; second.
(define unknown '(var 0))
(define (seen t larger?)
  (define (part t) (seen t larger?))
  (define (given t) (seen t (not larger?)))
  (cond ((not (memv 0 (type-variables t))) t)
        ((tagged? t 'pair) (pair-type (part (second t)) (part (third t))))
        ((tagged? t 'or) (join* (map part (cdr t))))
        ((tagged? t 'many) (cons 'many (map part (cdr t))))
        ((list-type? t) (list-of (part (third t))))
        ((and (tagged? t 'fn) (or larger? (not (fn-test t))))
         (make-fn (fn-vars t) (map given (fn-params t)) (and (fn-rest t) (given (fn-rest t)))
                  (part (fn-result t)) #f))
        ((not larger?) none)
        ((tagged? t 'rec 'own)
         (cons (car t) (cons (second t) (map (lambda (a) unknown) (cddr t)))))
        ((tagged? t 'vec) 'vector)
        (else 'any)))

;;; Type variables, and types in their place.  s is a list of (variable . type).  A type can stand
;;; inside of itself, as in the type of (f (f 1)): so what begins inside is not replaced.
(define (type-variables t)              ; those that stand in it and do not begin there
  (cond ((or (not (pair? t)) (memq (car t) '(num sym text))) '())
        ((eq? (car t) 'var) (list (second t)))
        ((eq? (car t) 'fn) (filter (lambda (v) (not (memv v (fn-vars t))))
                                   (type-variables (cddr t))))
        (else (append (type-variables (car t)) (type-variables (cdr t))))))
(define (substitute s t)
  (define (go t)
    (if (not (pair? t)) t
        (case (car t)
          ((var) (let ((b (assv (second t) s))) (if b (cdr b) t)))
          ((or) (join* (map go (cdr t))))
          ((pair) (pair-type (go (second t)) (go (third t))))
          ((fn)
           (let ((s (filter (lambda (b) (not (memv (car b) (fn-vars t)))) s)))
             (define (inside t) (substitute s t))
             (make-fn (fn-vars t) (map inside (fn-params t)) (inside (fn-rest t))
                      (inside (fn-result t)) (and (fn-test t) (map inside (fn-test t))))))
          (else (if (list-type? t) (list-of (go (third t))) (cons (car t) (map go (cdr t))))))))
  (if (null? s) t (go t)))

;;; The type of a value that is written in a program.  It says exactly what it is, but for lists of
;;; more than 8 elements only what they have in common: on level 1 a number is just a number, and on
;;; level 2 a symbol is just a symbol.  What is very large, or a circle, is `any` further inside.
(define (whole? d) (and (number? d) (exact? d) (integer? d)))
(define (type-of-datum d)
  (define left 100000)
  (define (go d level depth)
    (define (part d) (go d level (+ depth 1)))
    (set! left (- left 1))
    (cond ((or (< left 0) (> depth 1000)) 'any)
          ((null? d) 'null) ((eq? d #t) 'true) ((eq? d #f) 'false) ((char? d) 'char)
          ((symbol? d) (if (< level 2) (list 'sym d) 'symbol))
          ((string? d) (if (< level 2) (list 'text d) 'string)) ((bytevector? d) 'bytes)
          ((whole? d) (cond ((= level 0) (list 'num d)) ((< d 0) 'int) (else 'nat)))
          ((number? d) (cond ((not (real? d)) 'complex) ((inexact? d) 'float) (else 'frac)))
          ((vector? d) (list 'vec (in-common general (vector->list d) level depth)))
          ((and (list? d) (> (length d) 8))
           (let ((t (in-common (lambda (t) t) d (max level 1) depth))) (list 'pair t (list-of t))))
          ((pair? d) (let* ((a (part (car d))) (d (part (cdr d)))) (list 'pair a d)))
          (else 'any)))
  (define (in-common change ds level depth)
    (let next ((l ds) (t none))
      (cond ((null? l) t)
            ((<= (length (parts t)) 30)
             (next (cdr l) (join t (change (go (car l) level (+ depth 100))))))
            ((< level 2) (in-common change ds (+ level 1) depth))
            (else 'any))))
  (go d 0 0))
(define (general t)                     ; for a place that can be written to: #f may become #t
  (case (tag t) ((true false) '(or true false)) ((num) 'int) ((sym) 'symbol) ((text) 'string)
    (else t)))
