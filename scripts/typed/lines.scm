;;; lines.scm SECONDS [SEED] FILE...: do the type lines of a library say what is so?
;;;
;;; FILE is a file of types such as lib/srfi/151.types, and (srfi 151) is the library.  Each procedure
;;; that has a line there is called with random values that the line allows, for so many seconds a file.
;;; It has to give what the line promises, without an error, and it may call the procedures that it gets
;;; only as the line says.  For a line that is only believed, nobody else asks this.  For the others it
;;; is a test of the checker with real code.
;;;
;;;     patina scripts/typed/lines.scm 2 lib/srfi/151.types
;;;
;;; This sees only what the library exports.  libraries.py makes copies that export all that has a line,
;;; and runs this on them.  A line that is not asked is named, with the reason, and libraries.txt has to
;;; name it too.
;;;
;;; What a type means is written down once more here, and nothing here knows how the checker works.  A
;;; new kind of record needs an entry in `records`.  The exit status is 1 if a line is not true, or never
;;; gave an answer.
(import (scheme base) (scheme char) (scheme cxr) (scheme eval) (scheme file) (scheme process-context)
        (scheme read) (scheme time) (scheme write))

(define seed 1)
(define (random n)
  (set! seed (modulo (+ (* seed 1103515245) 12345) 2147483648))
  (modulo (quotient seed 65536) n))
(define (pick l) (list-ref l (random (length l))))
(define (some make)
  (let next ((n (random 4))) (if (= n 0) '() (let ((x (make))) (cons x (next (- n 1)))))))
(define (any? p l) (and (pair? l) (or (p (car l)) (any? p (cdr l)))))
(define (every? p . ls) (or (null? (car ls)) (and (apply p (map car ls)) (apply every? p (map cdr ls)))))
(define (filter p l)
  (cond ((null? l) '()) ((p (car l)) (cons (car l) (filter p (cdr l)))) (else (filter p (cdr l)))))
(define (has? text words)
  (let ((n (string-length words)))
    (let next ((i 0))
      (and (<= (+ i n) (string-length text))
           (or (string=? words (substring text i (+ i n))) (next (+ i 1)))))))

(define library #f)                     ; the library that is asked
(define conditions #f)                  ; what a condition in a type can use
(define types '())                      ; ((name parameters type) ...), of define-type
(define (of name) (eval name library))
(define (bound? name) (guard (e (#t #f)) (of name) #t))

;;; An error with one of these texts is allowed, for all procedures or for one.  No machine has room for the
;;; result; SRFI 128 does not say which of two procedures, or of two records, comes first; and the last one
;;; is there to stop a program.
(define allowed '(("exceeds the supported maximum") ("has no order for these objects")
                  ("index out of range" %check-index)))
;;; This one changes what the others do.  They never end if the default comparator is registered in itself.
(define not-asked '(comparator-register-default!))

;;; Values.  A number can be a size, or the number of places to shift.  So few integers are large, and
;;; no Natural is.
(define (a-size) (random (pick '(3 10 70))))
(define (a-number)
  (let ((n (case (random 12)
             ((0) (+ (expt 2 62) (- (random 5) 2)))
             ((1) (expt 3 (random 60)))
             (else (a-size)))))
    (if (= 0 (random 2)) n (- n))))
(define anything '(Integer Real Boolean Symbol String Char Null Vector Bytevector (Listof Integer)
                           (Pairof Symbol Integer) (Listof Any) Record (-> Any Any)))
(define-record-type point (make-point x) point? (x point-x))
(define kinds                           ; a name, its test, and how to make one
  (list (list 'Any (lambda (v) #t) (lambda () (make (pick anything) '())))
        (list 'Integer exact-integer? a-number)
        (list 'Natural (lambda (v) (and (exact-integer? v) (<= 0 v))) a-size)
        (list 'Byte (lambda (v) (and (exact-integer? v) (<= 0 v 255))) (lambda () (random 256)))
        (list 'Rational (lambda (v) (and (real? v) (exact? v))) (lambda () (/ (a-number) (+ 1 (a-size)))))
        (list 'Real real?
              (lambda () (pick (list (a-number) (/ (a-number) 4) (/ (a-number) 4.0) -0.0 +inf.0 +nan.0))))
        (list 'Number number? (lambda () (make 'Real '())))
        (list 'Boolean boolean? (lambda () (= 0 (random 2))))
        (list 'Symbol symbol? (lambda () (pick '(a b tea))))
        (list 'String string? (lambda () (string-copy (pick '("" "a" "tea" "Tea" "three words here")))))
        (list 'Char char? (lambda () (pick '(#\a #\A #\b #\space #\newline))))
        (list 'Null null? (lambda () '()))
        (list 'Vector vector? (lambda () (make '(Vectorof Any) '())))
        (list 'Bytevector bytevector? (lambda () (apply bytevector (make '(Listof Byte) '()))))
        (list 'Void (lambda (v) #t) (lambda () (if #f #f)))))

;;; Procedures that random answers do not give: these do the same with all types.
(define known
  (list (cons '(All (X) (-> (Pairof X (Listof X)) X)) car)
        (cons '(All (X) (-> (Pairof X (Listof X)) (Listof X))) cdr)
        (cons 'VectorLength vector-length)
        (cons 'VectorRef vector-ref)
        (cons 'StringRef string-ref)))

;;; Records: the name, the name of its test, how to make one, and what one is good for.  The last two
;;; get the types after the name, as in (comparator String).
(define records
  (list (list 'Record '%record? (lambda () (make-point (a-size))) (lambda (v) #t))
        (list 'RecordType '%record-type? (lambda () ((of '%record-type-of) (make-point 1))) (lambda (v) #t))
        (list '<u1vector> 'u1vector?
              (lambda ()
                (apply (of 'u1vector)
                       (let next ((n (a-size))) (if (= n 0) '() (cons (random 2) (next (- n 1)))))))
              (lambda (v) #t))
        (list 'comparator 'comparator?
              (lambda types             ; what it gets has to have the type
                (define type (if (pair? types) (car types) 'Any))
                (define (text x) (let ((p (open-output-string))) (write x p) (get-output-string p)))
                (define (checked f)
                  (lambda args
                    (if (not (every? (lambda (x) (in? x type '())) args)) (broken! (list 'comparator type) args))
                    (apply f args)))
                (if (= 0 (random 3))
                    (of 'default-comparator)
                    ((of 'make-comparator) (lambda (x) (in? x type '())) (checked equal?)
                                           (checked (lambda (a b) (string<? (text a) (text b))))
                                           (checked (lambda (x) (string-length (text x)))))))
              (lambda (c . types)
                (define (one) (make (if (pair? types) (car types) 'Any) '()))
                ((of 'comparator-test-type) c (one))
                ((of '=?) c (one) (one))
                (if ((of 'comparator-ordered?) c) ((of '<?) c (one) (one) (one)))
                (or (not ((of 'comparator-hashable?) c))
                    (exact-integer? ((of 'comparator-hash) c (one))))))))

;;; Types.  vs has the values of the names that a condition can mention: ((name . value) ...).
(define (put-in t names ts)
  (cond ((and (symbol? t) (memq t names)) => (lambda (l) (list-ref ts (- (length names) (length l)))))
        ((pair? t) (cons (put-in (car t) names ts) (put-in (cdr t) names ts)))
        (else t)))
(define (name-of t) (if (pair? t) (car t) t))
(define (rest-of-type t) (if (pair? t) (cdr t) '()))
(define (meaning t)                     ; without a name of define-type
  (let ((d (assq (name-of t) types)))
    (if d (meaning (put-in (caddr d) (cadr d) (rest-of-type t))) t)))
(define (named? t) (and (pair? t) (pair? (cdr t)) (eq? ': (cadr t)) (not (memq (car t) '(-> :)))))
(define (with t v vs)                   ; vs, and also v if t is (x : T where ...)
  (if (named? t) (cons (cons (car t) v) (filter (lambda (p) (not (eq? (car t) (car p)))) vs)) vs))
(define asked '())                      ; (((names . conditions) . procedure) ...)
(define (so? t vs)                      ; are the conditions of (x : T where P ...) so?  vs has x
  (or (null? (cdddr t))
      (let ((key (cons (map car vs) (cddddr t))))
        (define (compiled) (eval (list 'lambda (car key) (cons 'and (cdr key))) conditions))
        (if (not (assoc key asked)) (set! asked (cons (cons key (compiled)) asked)))
        (apply (cdr (assoc key asked)) (map cdr vs)))))

(define (make t vs)                     ; a value of the type t
  (let ((ready (assoc t known)) (t (meaning t)))
    (define (new t) (make t vs))
    (cond (ready (cdr ready))
          ((named? t)
           (let next ((n 100))
             (let ((v (new (caddr t))))
               (cond ((so? t (with t v vs)) v) ((= n 0) (raise 'no-value)) (else (next (- n 1)))))))
          ((assq (name-of t) kinds) => (lambda (k) ((caddr k))))
          ((assq (name-of t) records) => (lambda (r) (apply (caddr r) (rest-of-type t))))
          ((eq? t 'Nothing) (raise 'no-value))
          (else
           (case (name-of t)
             ((quote) (cadr t))
             ((U) (new (pick (cdr t))))
             ((Pairof) (cons (new (cadr t)) (new (caddr t))))
             ((List) (map new (cdr t)))
             ((Listof) (some (lambda () (new (cadr t)))))
             ((Vectorof) (list->vector (new (list 'Listof (cadr t)))))
             ((-> case->) (procedure-for t vs))
             (else (constant t)))))))
(define (constant t) (if (or (pair? t) (symbol? t)) (error "lines.scm does not know this type" t) t))

(define (in? v t vs)                    ; is v a value of the type t?
  (let ((t (meaning t)))
    (define (is? t v) (in? v t vs))
    (cond ((named? t) (and (is? (caddr t) v) (so? t (with t v vs))))
          ((assq (name-of t) kinds) => (lambda (k) ((cadr k) v)))
          ((assq (name-of t) records)
           => (lambda (r) (and ((of (cadr r)) v) (deeper (lambda () (apply (cadddr r) v (rest-of-type t)))))))
          (else
           (case (name-of t)
             ((Nothing) #f)
             ((quote) (equal? v (cadr t)))
             ((U) (any? (lambda (t) (is? t v)) (cdr t)))
             ((Pairof) (and (pair? v) (is? (cadr t) (car v)) (is? (caddr t) (cdr v))))
             ((List) (and (list? v) (= (length v) (length (cdr t))) (every? is? (cdr t) v)))
             ((Listof) (and (list? v) (every? (lambda (v) (is? (cadr t) v)) v)))
             ((Vectorof) (and (vector? v) (is? (list 'Listof (cadr t)) (vector->list v))))
             ((Parameterof) (and (procedure? v) (is? (cadr t) (v))))
             ((-> case-> All) (and (procedure? v) (deeper (lambda () (keeps? v t vs)))))
             (else (eqv? v (constant t))))))))
(define depth 0)
(define (deeper thunk)                  ; a procedure can give a procedure that gives a procedure
  (or (> depth 2)
      (dynamic-wind (lambda () (set! depth (+ depth 1))) thunk (lambda () (set! depth (- depth 1))))))

;;; (-> T ... R) and (-> T ... T * R : Yes / No) in parts.
(define-record-type parts (make-parts needs rest result yes no) parts?
  (needs needs-of) (rest rest-of) (result result-of) (yes yes-of) (no no-of))
(define (parts-of t)
  (define (before l tail) (if (eq? l tail) '() (cons (car l) (before (cdr l) tail))))
  (let* ((tail (or (memq ': (cdr t)) '()))
         (front (reverse (before (cdr t) tail)))
         (needs (cdr front))
         (rest? (and (pair? needs) (eq? '* (car needs)))))
    (make-parts (reverse (if rest? (cddr needs) needs)) (and rest? (cadr needs)) (car front)
                (and (pair? tail) (cadr tail))
                (and (pair? tail) (if (pair? (cddr tail)) (cadddr tail) (cadr tail))))))

;;; A procedure for the library.  It looks at what it gets, and gives anything that its type allows.
(define broken #f)                      ; how the library has called it, if not as its type says
(define (broken! t args) (set! broken (list t "with" args)) (raise 'broken))
(define calls 0)                        ; it could go on for ever
(define (procedure-for t vs)
  (define (wrong args) (broken! t args))
  (let ((ps (map parts-of (if (eq? (car t) 'case->) (cdr t) (list t)))))
    (lambda args
      (set! calls (+ calls 1))
      (if (> calls 2000) (raise 'enough))
      (let ((p (any? (lambda (p) (and (= (length args) (length (needs-of p))) p)) ps)))
        (let next ((as args) (needs (if p (needs-of p) (wrong args))) (vs vs))
          (cond ((pair? needs)
                 (if (in? (car as) (car needs) vs)
                     (next (cdr as) (cdr needs) (with (car needs) (car as) vs))
                     (wrong args)))
                ((yes-of p) (and (in? (car args) (yes-of p) vs)
                                 (or (in? (car args) (no-of p) vs) (= 0 (random 2)))))
                (else (make (result-of p) vs))))))))

;;; Does f do what t says?  It is called once.
(define question '())                   ; the arguments
(define answer '("something else"))     ; the values that were wrong
(define letters '(Integer String Symbol Boolean Char (U Integer Symbol) Any)) ; for the A of (All (A) ...)
(define (keeps? f t vs)
  (let ((t (meaning t)))
    (case (car t)
      ((All)
       (keeps? f (put-in (caddr t) (cadr t)
                         (map (lambda (letter) (pick letters)) (cadr t)))
               vs))
      ((case->) (keeps? f (pick (cdr t)) vs))
      (else
       (let ((p (parts-of t)))
         (let next ((needs (needs-of p)) (args '()) (vs vs))
           (if (pair? needs)
               (let ((v (make (car needs) vs))) (next (cdr needs) (cons v args) (with (car needs) v vs)))
               (let ((args (append (reverse args)
                                   (if (rest-of p) (make (list 'Listof (rest-of p)) vs) '())))
                     (ts (if (eq? 'Values (name-of (result-of p))) (cdr (result-of p)) (list (result-of p)))))
                 (if (= depth 0) (set! question args))
                 (call-with-values (lambda () (apply f args))
                   (lambda vals
                     (or (and (= (length ts) (length vals))
                              (every? (lambda (t v) (in? v t vs)) ts vals)
                              (or (not (yes-of p))
                                  (if (car vals)
                                      (in? (car args) (yes-of p) vs)
                                      (not (in? (car args) (no-of p) vs)))))
                         (begin (set! answer vals) #f))))))))))))

(define failures 0)
(define (ask kind name t)               ; one call.  Is all well?
  (define (false! . lines)
    (set! failures (+ failures 1))
    (for-each (lambda (l)
                (display "  ")
                (for-each (lambda (x) (display " ") (if (string? x) (display x) (write x))) l)
                (newline))
              (cons (list (list kind name t)) lines))
    #f)
  (set! broken #f) (set! calls 0) (set! depth 0) (set! question '()) (set! answer '("something else"))
  (guard (e ((memq e '(no-value enough)) e)
            (broken (false! (list "called with" question) (cons "it calls" broken)))
            ((not (error-object? e)) (false! (list "called with" question) (list "raises" e)))
            ((any? (lambda (a) (and (has? (error-object-message e) (car a)) (or (null? (cdr a)) (memq name (cdr a)))))
                   allowed)
             'allowed)
            (else (false! (list "called with" question) (list "fails:" (error-object-message e)))))
    (or (if (memq (name-of (meaning t)) '(-> case-> All)) (keeps? (of name) t '()) (in? (of name) t '()))
        (false! (list "called with" question) (cons "gives" answer)))))

(define (library-of file)               ; "lib/srfi/151.types": (srfi 151)
  (let next ((l (string->list file)) (word '()) (names '()))
    (define (all)
      (let ((s (list->string (reverse word)))) (cons (or (string->number s) (string->symbol s)) names)))
    (cond ((equal? l (string->list ".types")) (reverse (all)))
          ((char=? #\/ (car l)) (next (cdr l) '() (if (equal? word '(#\b #\i #\l)) '() (all))))
          (else (next (cdr l) (cons (car l) word) names)))))
(define (ask-file file seconds)
  (define (now) (/ (current-jiffy) (jiffies-per-second)))
  (define forms
    (call-with-input-file file
      (lambda (p) (let next ((x (read p))) (if (eof-object? x) '() (cons x (next (read p))))))))
  (define lines (filter (lambda (f) (memq (car f) '(: believe))) forms))
  (define (for-nobody? l)               ; no value has the type Nothing
    (let ((t (caddr l))) (and (pair? t) (eq? '-> (car t)) (memq 'Nothing (needs-of (parts-of t))) #t)))
  (define (changes-others? l) (memq (cadr l) not-asked))
  (define (not-there? l) (not (bound? (cadr l))))
  (define asked-lines '())
  (define all 0)
  (define (say why left-out?)
    (let ((l (filter left-out? lines)))
      (if (pair? l)
          (begin (for-each display (list "  not asked, for " why ":"))
                 (for-each (lambda (l) (display " ") (write (cadr l))) l)
                 (newline)))))
  (set! library (environment (library-of file)))
  (set! conditions (environment '(scheme base) '(scheme cxr) (library-of file)))
  (set! asked '())
  (set! types (map (lambda (f) (list (name-of (cadr f)) (rest-of-type (cadr f)) (caddr f)))
                   (filter (lambda (f) (and (eq? 'define-type (car f)) (pair? (cddr f)))) forms)))
  (set! asked-lines
        (filter (lambda (l) (not (or (not-there? l) (for-nobody? l) (changes-others? l)))) lines))
  (for-each
   (lambda (l)
     (define end (+ (now) (/ seconds (length asked-lines))))
     (let next ((n 0) (good 0))
       (let ((r (and (< n 5000) (or (< n 20) (= good 0) (< (now) end)) (apply ask l))))
         (cond (r (next (+ n 1) (if (eq? r #t) (+ good 1) good)))
               ((= good 0)
                (set! failures (+ failures 1))
                (display "  never an answer: ") (write (cadr l)) (newline)))
         (set! all (+ all (if r 1 0))))))
   asked-lines)
  (for-each display (list file ": " (length asked-lines) " lines asked, " all " calls"))
  (newline)
  (say "it is not exported" not-there?)
  (say "nobody may call it" for-nobody?)
  (say "it changes the others" changes-others?)
  (if (null? asked-lines) (set! failures (+ failures 1))))

(define-values (numbers files)
  (let next ((l (cdr (command-line))) (numbers '()))
    (if (and (pair? l) (string->number (car l)))
        (next (cdr l) (cons (string->number (car l)) numbers))
        (values (reverse numbers) l))))
(if (null? files) (error "lines.scm wants the names of files of types"))
(if (> (length numbers) 1) (set! seed (cadr numbers)))
(for-each (lambda (file) (ask-file file (if (pair? numbers) (car numbers) 2))) files)
(display (if (= failures 0) "each line says what is so" "not every line is true"))
(newline)
(exit (= failures 0))
