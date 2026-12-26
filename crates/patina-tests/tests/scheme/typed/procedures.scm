;; The types of procedures, parameter objects and promises, held against real ones.
;;
;; As sets.scm does it, for what has to be called before one knows what it is.  A procedure is
;; an (-> Integer Symbol) if it takes every whole number of this small world and gives a symbol.
;; An error is no answer.  So there are procedures here that make one for all other arguments,
;; or else nothing would tell an (-> Integer Integer) from an (-> Any Integer).
;;
;; A "yes" of the library is a promise that no program can break.  Each "no" has to have a
;; reason too: a procedure that shows it, or a line at the end of this file.

(import (scheme base) (scheme case-lambda) (scheme lazy) (scheme write)
        (patina typed types) (srfi 64) (srfi 151))

(test-begin "typed procedures")

(define (any? p l) (and (pair? l) (or (p (car l)) (any? p (cdr l)))))
(define (every? p l) (or (null? l) (and (p (car l)) (every? p (cdr l)))))

;; ---- The values

(define (whole? v) (and (number? v) (exact? v) (integer? v)))
(define (natural? v) (and (whole? v) (<= 0 v)))
(define (known? v) (or (whole? v) (symbol? v)))
(define (whole-or-false? v) (or (not v) (whole? v)))
(define parameters (map make-parameter '(1 -1 a)))
(define (only good? f) (lambda (x) (if (good? x) (f x) (error "not for this:" x))))
(define (calls f use) (if (memq f parameters) (error "only without arguments:" f) (use f)))
(define procedures
  (append
   parameters
   (list
    (lambda () 1) (lambda () -1) (lambda () 'a) (lambda () #f)
    (lambda (x) x) (lambda (x) 1) (lambda (x) -1) (lambda (x) 'a) (lambda (x) #t) (lambda (x) #f)
    whole? natural? symbol? (lambda (x) (not (whole? x))) (lambda (x) (and (whole? x) x))
    (lambda (x) (if (whole? x) 1 'a)) (lambda (x) (if (symbol? x) 1 'a))
    (lambda (x) (if (known? x) x 0)) (lambda (x) (if (natural? x) 1 (if (whole? x) 'a 1)))
    (only whole? (lambda (x) x)) (only natural? (lambda (x) x)) (only symbol? (lambda (x) x))
    (only known? (lambda (x) x)) (only whole? (lambda (x) 'a)) (only natural? (lambda (x) 'a))
    (only whole? (lambda (x) 0)) (only symbol? (lambda (x) 0)) (only known? (lambda (x) 0))
    (only known? (lambda (x) (if (whole? x) -1 'a))) (only whole? natural?)
    (only whole-or-false? (lambda (x) x)) (only whole-or-false? natural?)
    (lambda x x) (lambda x 1) (lambda x 'a) (lambda x #f) (lambda (x . l) x) (lambda (x . l) 1)
    (lambda l (if (every? whole? l) -1 (error "whole numbers:" l)))
    (lambda (x . l) (if (every? whole? (cons x l)) -1 (error "whole numbers:" x l)))
    (lambda (x . l) (if (and (whole? x) (every? symbol? l)) -1 (error "symbols:" x l)))
    (lambda (x y) x) (lambda (x y) y) (lambda (x y) 1) (lambda (x y) 'a)
    (lambda (x y) (if (and (whole? x) (whole? y)) 1 (error "whole numbers:" x y)))
    (lambda (x y) (if (and (whole? x) (symbol? y)) 1 (error "a number and a symbol:" x y)))
    (case-lambda (() 1) ((x) x)) (case-lambda (() 1) ((x) 'a)) (case-lambda ((x) 1) ((x y) 'a))
    (lambda (f) (calls f (lambda (f) (f 1)))) (lambda (f) (calls f (lambda (f) (f -1))))
    (lambda (f) (calls f (lambda (f) (f 'a)))) (lambda (f) (calls f (lambda (f) (+ 0 (f 1)))))
    (lambda (f x) (calls f (lambda (f) (f x)))) (lambda (f x) (calls f (lambda (f) (+ x (f 'a)))))
    (lambda (f x) (calls f (lambda (f) ((only symbol? (lambda (y) y)) (f x))))) (lambda (f) (f))
    (lambda (x) (values 1 1)) (lambda (x) (values 1 'a)) car)))
(define world
  (append '(0 1 -1 a b #f () (1) (a) (1 . a)) procedures (map make-promise '(1 -1 a))))

;; ---- What the types mean

(define kinds
  (list (cons 'Any (lambda (v) #t)) (cons 'Nothing (lambda (v) #f)) (cons 'Integer whole?)
        (cons 'Natural natural?) (cons 'Number number?) (cons 'Symbol symbol?)
        (cons 'Boolean boolean?) (cons 'Procedure procedure?)
        (cons 'Fraction (lambda (v) #f)) (cons 'Float (lambda (v) #f))       ; there are none here
        (cons 'Complex (lambda (v) #f)) (cons 'Char char?) (cons 'String string?)
        (cons 'Vector vector?) (cons 'Bytevector bytevector?) (cons 'Eof eof-object?)
        (cons 'Record (lambda (v) #f)) (cons 'Void (lambda (v) #f)) (cons 'Port (lambda (v) #f))
        (cons 'Error (lambda (v) #f))
        (cons 'Other                    ; on chibi a promise is a pair, and so nothing of this kind
              (lambda (v) (not (or (number? v) (symbol? v) (boolean? v) (null? v) (pair? v)
                                   (procedure? v)))))))
(define for-all '(Nothing Integer 'a (U Integer Symbol) Any))   ; the A in an All is each of these
(define (replace what with t)
  (cond ((pair? t) (cons (replace what with (car t)) (replace what with (cdr t))))
        ((eq? t what) with) (else t)))
(define (in? v t)
  (cond ((assq t kinds) => (lambda (kind) ((cdr kind) v)))
        ((not (pair? t)) (equal? v t))
        (else
         (case (car t)
           ((quote) (eqv? v (cadr t)))
           ((U) (any? (lambda (t) (in? v t)) (cdr t)))
           ((Pairof) (and (pair? v) (in? (car v) (cadr t)) (in? (cdr v) (car (cddr t)))))
           ((Listof) (and (list? v) (every? (lambda (v) (in? v (cadr t))) v)))
           ((Promiseof) (and (promise? v) (in? (force v) (cadr t))))
           ((Parameterof) (and (memq v parameters) (in? (v) (cadr t))))
           ((case->) (every? (lambda (t) (in? v t)) (cdr t)))
           ((All) (every? (lambda (set)
                            (let ((new (replace (car (cadr t)) set (cddr t))) (more (cdr (cadr t))))
                              (in? v (if (null? more) (car new) (cons 'All (cons more new))))))
                          for-all))
           ((->) (and (procedure? v) (takes? v (cdr t) '())))
           (else (error "this test does not know the type" t))))))
(define (takes? f ts args)              ; the types that come after these args, which are backwards
  (cond ((or (null? (cdr ts)) (eq? (cadr ts) ':)) (gives? f (reverse args) (car ts) (cdr ts)))
        ((eq? (cadr ts) '*)             ; none of them, one, and two
         (let* ((none (cddr ts)) (one (cons (car ts) none)))
           (and (takes? f none args) (takes? f one args) (takes? f (cons (car ts) one) args))))
        (else (every? (lambda (v) (takes? f (cdr ts) (cons v args))) (values-in (car ts))))))
(define (gives? f args t test)          ; test: (), (: A) or (: A / B)
  (define results
    (guard (e (#t #f))
      ;; To give a parameter object an argument means nothing in R7RS.  Some systems change it then.
      (and (or (null? args) (not (memq f parameters)))
           (call-with-values (lambda () (apply f args)) list))))
  (define types (if (and (pair? t) (eq? (car t) 'Values)) (cdr t) (list t)))
  (and results (= (length types) (length results))
       (every? (lambda (p) (in? (car p) (cdr p))) (map cons results types))
       (or (null? test)
           (if (car results) (in? (car args) (cadr test))
               (not (in? (car args) (if (null? (cddr test)) (cadr test) (cadr (cddr test)))))))))
(define known '())                      ; type -> its values
(define (values-in t)
  (define (among vs) (cond ((null? vs) '()) ((in? (car vs) t) (cons (car vs) (among (cdr vs))))
                           (else (among (cdr vs)))))
  (cond ((assoc t known) => cdr)
        (else (let ((vs (among world))) (set! known (cons (cons t vs) known)) vs))))
(define sets '())                       ; the same as a number, with one bit for each value
(define (set-of t)
  (cond ((and (pair? t) (eq? (car t) 'U)) (apply bitwise-ior 0 (map set-of (cdr t))))
        ((assoc t sets) => cdr)
        (else
         (let next ((all world) (vs (values-in t)) (bit 1) (set 0))
           (if (pair? vs)
               (let ((here? (eqv? (car all) (car vs))))
                 (next (cdr all) (if here? (cdr vs) vs) (* 2 bit) (if here? (+ set bit) set)))
               (begin (set! sets (cons (cons t set) sets)) set))))))

;; ---- Every pair

(define types
  (map (lambda (t) (list t (parse t standard-types) (set-of t)))
       '(Any Nothing Integer Natural 'a (U Integer Symbol) Procedure
         (-> Integer) (-> Any) (-> Integer Integer) (-> Natural Integer) (-> Any Integer)
         (-> Integer Any) (-> Any Any) (-> Symbol Symbol)
         (-> (U Integer Symbol) Integer) (-> (U Integer Symbol) (U Integer Symbol))
         (-> Integer Integer Integer) (-> Integer Symbol Any)
         (-> Integer * Integer) (-> Any * Any) (-> Integer Symbol * Integer)
         (-> Integer (Values Integer Integer)) (-> Integer (Values Integer Any))
         (-> Any Boolean : Integer) (-> Any Any : Natural)
         (-> Any Any : Integer / Natural) (-> Any Any : Integer / Nothing)
         (-> Any Any : Any / Integer) (-> Integer Any : Natural)
         (-> (U Integer #f) Any : Integer) (-> (U Integer #f) Any : Integer / Nothing)
         (All (A) (-> (U A #f) Any : A / Nothing)) (All (A) (-> A Any : A / Nothing))
         (case-> (-> Integer Integer) (-> Symbol Symbol)) (case-> (-> Integer) (-> Integer Integer))
         (case-> (-> Integer Integer) (-> Symbol Integer))
         (All (A) (-> A A)) (All (A) (-> A Integer)) (All (A) (-> A A A))
         (All (A) (-> A * (Listof A))) (All (A) (-> (-> A) A)) (-> (-> Any) Any)
         (All (A B) (-> (Pairof A B) A)) (-> (Pairof Integer Any) Integer)
         (All (A B) (-> (-> A B) A B)) (-> (-> Integer Symbol) Integer Symbol)
         (-> (-> Symbol Integer) Integer Integer)
         (-> (-> Integer Integer) Integer) (-> (-> Any Integer) Integer)
         (-> (-> Natural Integer) Integer) (U (-> Integer) Integer)
         (Parameterof Integer) (Parameterof Any) (Promiseof Integer) (Promiseof Any))))
(define careful '())
;; (bitwise-andc2 would do this.  But that of chibi 0.12 is wrong for some numbers of 64 bits.)
(define (without as bs) (- as (bitwise-and as bs)))
(define (mistakes a b)                  ; the questions about a and b with a wrong answer
  (define-values (ta tb va vb) (values (cadr a) (cadr b) (cadr (cdr a)) (cadr (cdr b))))
  (define pair (list (car a) (car b)))
  (define inside? (= 0 (without va vb)))
  (define (enough what exact t)
    (if (= 0 (without exact (set-of (show t)))) '() (list (list what pair (show t)))))
  (let ((yes (fits? ta tb)))
    (if (and inside? (not yes)) (set! careful (cons pair careful)))
    (append (if (and yes (not inside?)) (list (cons 'inside pair)) '())
            (enough 'both (bitwise-and va vb) (meet ta tb))
            (enough 'left (without va vb) (minus ta tb)))))
(define (text x) (let ((port (open-output-string))) (write x port) (get-output-string port)))
(for-each
 (lambda (a)
   (test-equal (text (car a)) '() (apply append (map (lambda (b) (mistakes a b)) types))))
 types)

(test-equal "a no that no procedure here explains"
  '(;; One that never says #f may say of its no what it likes.  The library does not see this.
    ((-> Any Integer) (-> Any Any : Any / Integer))
    ;; An integer that is an A or #f is an A.  But for "an Integer and an A" there is no type, and
    ;; what is in both is just an Integer.
    ((-> Any Boolean : Integer) (All (A) (-> (U A #f) Any : A / Nothing)))
    ((-> Any Any : Natural) (All (A) (-> (U A #f) Any : A / Nothing)))
    ((-> Any Any : Integer / Natural) (All (A) (-> (U A #f) Any : A / Nothing)))
    ((-> Any Any : Integer / Nothing) (All (A) (-> (U A #f) Any : A / Nothing)))
    ;; Good for numbers and good for symbols is good for both.  It does not see this either.
    ((case-> (-> Integer Integer) (-> Symbol Symbol)) (-> (U Integer Symbol) (U Integer Symbol)))
    ((case-> (-> Integer Integer) (-> Symbol Integer)) (-> (U Integer Symbol) Integer))
    ((case-> (-> Integer Integer) (-> Symbol Integer))
     (-> (U Integer Symbol) (U Integer Symbol)))
    ((All (A) (-> A A)) (-> Any Any : Any / Integer))
    ((All (A) (-> A Integer)) (-> Any Any : Any / Integer))
    ((All (A) (-> A * (Listof A))) (-> Any Any : Any / Integer))
    ;; `parameterize` changes what a parameter object gives.
    ((Parameterof Integer) (Parameterof Any)))
  (reverse careful))

(test-end)
