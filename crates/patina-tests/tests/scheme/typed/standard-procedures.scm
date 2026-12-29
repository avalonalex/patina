;; The standard procedures, chapter 19 of PRD/typed/TYPED_DESIGN.md (#1307).  Has each of them a
;; type, and is that type right?
;;
;; Each one is called with values of all types that it says it takes: with those at the borders,
;; such as 0, the empty list and the largest byte.  It has to give what its type says, and so has
;; every procedure that it calls.  A type does not say everything.  So a call can fail, and then
;; `left-open` has to know why: that is the list of all that the types leave open.
(import (scheme base) (scheme case-lambda) (scheme char) (scheme complex) (scheme cxr)
        (scheme eval) (scheme inexact) (scheme lazy) (scheme write) (srfi 64)
        (patina typed check))

;;; The names of appendix A of R7RS that are no words of the language.
(define names
  '((scheme base)
    * + - / < <= = > >= abs append apply assoc assq assv binary-port? boolean=? boolean?
    bytevector bytevector-append bytevector-copy bytevector-copy! bytevector-length
    bytevector-u8-ref bytevector-u8-set! bytevector? caar cadr call-with-current-continuation
    call-with-port call-with-values call/cc car cdar cddr cdr ceiling char->integer char-ready?
    char<=? char<? char=? char>=? char>? char? close-input-port close-output-port close-port
    complex? cons current-error-port current-input-port current-output-port denominator
    dynamic-wind eof-object eof-object? eq? equal? eqv? error error-object-irritants
    error-object-message error-object? even? exact exact-integer-sqrt exact-integer? exact? expt
    features file-error? floor floor-quotient floor-remainder floor/ flush-output-port for-each
    gcd get-output-bytevector get-output-string inexact inexact? input-port-open? input-port?
    integer->char integer? lcm length list list->string list->vector list-copy list-ref list-set!
    list-tail list? make-bytevector make-list make-parameter make-string make-vector map max
    member memq memv min modulo negative? newline not null? number->string number? numerator odd?
    open-input-bytevector open-input-string open-output-bytevector open-output-string
    output-port-open? output-port? pair? peek-char peek-u8 positive? procedure? quotient raise
    raise-continuable rational? rationalize read-bytevector read-bytevector! read-char
    read-error? read-line read-string read-u8 real? remainder reverse round set-car! set-cdr!
    square string string->list string->number string->symbol string->utf8 string->vector
    string-append string-copy string-copy! string-fill! string-for-each string-length string-map
    string-ref string-set! string<=? string<? string=? string>=? string>? string? substring
    symbol->string symbol=? symbol? textual-port? truncate truncate-quotient truncate-remainder
    truncate/ u8-ready? utf8->string values vector vector->list vector->string vector-append
    vector-copy vector-copy! vector-fill! vector-for-each vector-length vector-map vector-ref
    vector-set! vector? with-exception-handler write-bytevector write-char write-string write-u8
    zero?
    (scheme char)
    char-alphabetic? char-ci<=? char-ci<? char-ci=? char-ci>=? char-ci>? char-downcase
    char-foldcase char-lower-case? char-numeric? char-upcase char-upper-case? char-whitespace?
    digit-value string-ci<=? string-ci<? string-ci=? string-ci>=? string-ci>? string-downcase
    string-foldcase string-upcase
    (scheme complex) angle imag-part magnitude make-polar make-rectangular real-part
    (scheme cxr)
    caaaar caaadr caaar caadar caaddr caadr cadaar cadadr cadar caddar cadddr caddr cdaaar cdaadr
    cdaar cdadar cdaddr cdadr cddaar cddadr cddar cdddar cddddr cdddr
    (scheme eval) environment eval
    (scheme file)
    call-with-input-file call-with-output-file delete-file file-exists? open-binary-input-file
    open-binary-output-file open-input-file open-output-file with-input-from-file
    with-output-to-file
    (scheme inexact) acos asin atan cos exp finite? infinite? log nan? sin sqrt tan
    (scheme lazy) force make-promise promise?
    (scheme load) load
    (scheme process-context)
    command-line emergency-exit exit get-environment-variable get-environment-variables
    (scheme read) read
    (scheme repl) interaction-environment
    (scheme time) current-jiffy current-second jiffies-per-second
    (scheme write) display write write-shared write-simple
    (scheme r5rs) exact->inexact inexact->exact null-environment scheme-report-environment))
(define env
  (apply environment
         (map (lambda (part) (list 'scheme part))
              '(base char complex cxr eval file inexact lazy load process-context read repl time
                write r5rs))))

;;; Small things.
(define (filter keep? l)
  (cond ((null? l) '()) ((keep? (car l)) (cons (car l) (filter keep? (cdr l))))
        (else (filter keep? (cdr l)))))
(define (any? p l) (and (pair? l) (or (p (car l)) (any? p (cdr l)))))
(define (every? p l) (or (null? l) (and (p (car l)) (every? p (cdr l)))))
(define (append-map f l) (apply append (map f l)))
(define (first-ones l n)
  (if (or (= n 0) (null? l)) '() (cons (car l) (first-ones (cdr l) (- n 1)))))
(define (as-text x) (let ((out (open-output-string))) (write x out) (get-output-string out)))

;;; Values.  A port is made anew for each call, by a recipe that knows what kind of port it will be.
(define-record-type recipe (make-recipe kind maker) recipe? (kind recipe-kind) (maker recipe-maker))
(define (closed port) (close-port port) port)
(define ports
  (list (make-recipe '(in text) (lambda () (open-input-string "a (b) c\nd")))
        (make-recipe '(out text) open-output-string)
        (make-recipe '(in bytes) (lambda () (open-input-bytevector (bytevector 1 2 3))))
        (make-recipe '(out bytes) open-output-bytevector)
        (make-recipe '(in text closed) (lambda () (closed (open-input-string "a"))))
        (make-recipe '(out bytes closed) (lambda () (closed (open-output-bytevector))))))
(define (fresh x)                       ; some procedures change what they get
  (cond ((recipe? x) ((recipe-maker x))) ((promise? x) x)       ; in chibi it is a pair
        ((string? x) (string-copy x)) ((bytevector? x) (bytevector-copy x))
        ((vector? x) (vector-map fresh x))
        ((pair? x) (cons (fresh (car x)) (fresh (cdr x)))) (else x)))
(define (error-of thunk) (guard (e (#t e)) (thunk)))
(define large (expt 2 70))
(define atoms                           ; ((type test value ...) ...), the most useful values first
  (list (list 'Integer exact-integer? 0 1 2 -1 3 10 255 256 -2 16 55296 1114111 1114112 large
              (- large))
        (list 'Natural (lambda (x) (and (exact-integer? x) (<= 0 x)))
              0 1 2 3 10 255 256 55296 57343 1114111 1114112 large)
        (list 'Byte (lambda (x) (and (exact-integer? x) (<= 0 x 255))) 0 65 255)
        (list 'Rational (lambda (x) (and (real? x) (exact? x))) 0 1 2 -1 1/2 -3/2 large)
        (list 'Fraction (lambda (x) (and (real? x) (exact? x) (not (integer? x)))) 1/2 -3/2)
        (list 'Float (lambda (x) (and (real? x) (inexact? x)))
              0.0 1.0 1.5 -2.0 -0.0 +nan.0 +inf.0 -inf.0 1e300)
        (list 'Real real? 0 1.5 -1 1/2 -2.0 2 0.0 1 +nan.0 +inf.0 -inf.0 -3/2 large)
        (list 'Number number? 0 1.5 (make-rectangular 0 1) -1 1/2 2 0.0 -2.0
              (make-rectangular 1.5 -2.0) 1 +nan.0 +inf.0 large)
        (list 'Char char? #\a #\A #\0 #\space #\x0 #\x3bb #\x10FFFF)
        (list 'Boolean boolean? #t #f)
        (list 'String string? "abc" "" "a" "12" "\x3bb;" "1/2" "#t" " ")
        (list 'Symbol symbol? 'a 'b (string->symbol ""))
        (list 'Bytevector bytevector? (bytevector 65 66 67) (bytevector) (bytevector 255))
        (list 'Null null? '())
        (list 'Any (lambda (x) #t) 5 "a" '() 'a #f '(1 2) (vector 1) #\a 1.5 #t car
              (bytevector 1) (car ports) (eof-object))
        (list 'Vector vector? (vector 1 "a" 'b) (vector))
        (list 'Procedure procedure?) (list 'Promiseof promise?)
        (list 'Complex (lambda (x) (and (number? x) (not (real? x)))) (make-rectangular 0 1)
              (make-rectangular 1.5 -2.0))
        (list 'Void (lambda (x) #t)) (list 'Nothing (lambda (x) #f))
        (cons 'Port (cons port? ports))
        (list 'Eof eof-object? (eof-object))
        (list 'Error error-object? (error-of (lambda () (error "a message" 1 'b)))
              (error-of (lambda () (error "" ))) (error-of (lambda () (vector-ref (vector 1) 5))))
        (list 'Environment (lambda (x) #t) (environment '(scheme base)))))
;; A type can have a name and conditions, as in (i : Natural where (< i (vector-length v))).  The
;; names are those of the arguments before it, and `known` holds their values: ((name value) ...).
(define (named? t) (and (pair? t) (pair? (cdr t)) (eq? ': (cadr t))))
(define (conditions t) (if (pair? (cdddr t)) (cddddr t) '()))
(define (holds? c known)
  (define (value-of c)
    (cond ((assq c known) => cadr) ((not (pair? c)) c)
          (else (case (car c)
                  ((or) (any? value-of (cdr c)))
                  ((and) (every? value-of (cdr c)))
                  ((not) (not (value-of (cadr c))))
                  (else (apply (eval (car c) env) (map value-of (cdr c))))))))
  (value-of c))
(define (about-itself? t)               ; no other name is in the conditions
  (define (only? c) (if (pair? c) (every? only? (cdr c)) (or (eq? c (car t)) (not (symbol? c)))))
  (every? only? (conditions t)))
;; Types as `standard-type` gives them, with other types in the place of the variables.
(define (examples t)
  (define (of-list ts)                  ; one value for each of ts, in some ways
    (if (null? ts) '(())
        (let ((xs (first-ones (examples (car ts)) 3)) (more (of-list (cdr ts))))
          (append (map (lambda (l) (cons (car xs) l)) more)
                  (map (lambda (x) (cons x (car more))) (cdr xs))))))
  (cond ((assq t atoms) => cddr)
        ((not (pair? t)) (list t))
        ((named? t) (if (about-itself? t) (filter (lambda (x) (in? x t)) (examples (list-ref t 2)))
                        (examples (list-ref t 2))))
        (else
         (case (car t)
           ((quote) (cdr t)) ((U) (append-map examples (cdr t)))
           ((List) (of-list (cdr t)))
           ((Pairof) (map (lambda (l) (cons (car l) (cadr l))) (of-list (cdr t))))
           ((Listof) (let ((xs (first-ones (examples (cadr t)) 3)))
                       (list xs '() (first-ones xs 1))))
           ((Vectorof) (map list->vector (examples (list 'Listof (cadr t)))))
           ((Promiseof) (map make-promise (first-ones (examples (cadr t)) 2)))
           ((->) (list (made-up-procedure t)))
           (else (error "no examples for this type:" t))))))
(define (in? x t)
  (cond ((assq t atoms) => (lambda (l) ((cadr l) x)))
        ((not (pair? t)) (eqv? x t))
        ((named? t) (and (known-after (list x) (list t) '()) #t))
        (else
         (case (car t)
           ((quote) (equal? x (cadr t))) ((U) (any? (lambda (t) (in? x t)) (cdr t)))
           ((List) (and (list? x) (each-in? x (cdr t))))
           ((Pairof) (and (pair? x) (in? (car x) (cadr t)) (in? (cdr x) (list-ref t 2))))
           ((Listof) (and (list? x) (every? (lambda (x) (in? x (cadr t))) x)))
           ((Vectorof) (and (vector? x) (in? (vector->list x) (list 'Listof (cadr t)))))
           ((Promiseof) (and (promise? x) (in? (force x) (cadr t))))
           ((Parameterof) (and (procedure? x) (in? (x) (cadr t))))
           ((->) (procedure? x))
           (else (error "no test for this type:" t))))))
(define (known-after xs ts known)       ; what is known after them, or #f if one is not in its type
  (cond ((or (null? xs) (null? ts)) (and (null? xs) (null? ts) known))
        ((not (named? (car ts)))
         (and (in? (car xs) (car ts)) (known-after (cdr xs) (cdr ts) known)))
        (else (let ((known (cons (list (caar ts) (car xs)) known)))
                (and (in? (car xs) (list-ref (car ts) 2))
                     (every? (lambda (c) (holds? c known)) (conditions (car ts)))
                     (known-after (cdr xs) (cdr ts) known))))))
(define (each-in? xs ts) (and (known-after xs ts '()) #t))

;;; Procedure types.  An arrow is (parameters rest result test).
(define (arrows t)
  (define (after-result l)              ; the test: (A B), or #f
    (cond ((null? l) #f) ((null? (cddr l)) (list (cadr l) (cadr l)))
          (else (list (cadr l) (list-ref l 3)))))
  (case (and (pair? t) (car t))
    ((case->) (append-map arrows (cdr t)))
    ((All) (arrows (put (map cons (cadr t) '(Natural String Symbol Char Boolean)) (list-ref t 2))))
    ((->)
     (let next ((l (cdr t)) (params '()))
       (cond ((or (null? (cdr l)) (eq? ': (cadr l)))
              (list (list (reverse params) #f (car l) (after-result (cdr l)))))
             ((eq? '* (cadr l))
              (list (list (reverse params) (car l) (list-ref l 2) (after-result (list-tail l 3)))))
             (else (next (cdr l) (cons (car l) params))))))
    (else '())))
(define (put names t)
  (cond ((pair? t) (cons (put names (car t)) (put names (cdr t)))) ((assq t names) => cdr)
        (else t)))
(define (parameters-for arrow n)
  (append (car arrow) (make-list (- n (length (car arrow))) (cadr arrow))))

;; For a parameter that is a procedure.  It gives all kinds of values, one after the other, and it
;; looks at what it gets.
(define given #f)                       ; what it has got, if that was wrong
(define turn 0)
(define (made-up-procedure t)
  (let* ((arrow (car (arrows t))) (results (examples (list-ref arrow 2))))
    (lambda args
      (set! turn (+ turn 1))
      (if (not (each-in? args (parameters-for arrow (length args)))) (set! given args))
      (fresh (list-ref results (modulo turn (length results)))))))

;;; What the types leave open: ((name ...) what (parameters ...) => is nothing wrong?).  Ports are
;;; recipes here.
(define (port? p . kinds)               ; p: () or (port ...).  The one that is there otherwise is
  (let ((kind (if (pair? p) (recipe-kind (car p)) (list (car kinds) 'text))))   ; for text
    (and (not (memq 'closed kind)) (every? (lambda (k) (memq k kind)) kinds))))
(define (finite . xs) (every? finite? xs))
(define (no-zero . xs) (not (any? (lambda (x) (eqv? x 0)) xs)))
(define (in-text . p) (port? p 'in 'text))
(define (in-bytes . p) (port? p 'in 'bytes))
(define left-open
  (list
    (list '(lcm) 'more-zeros-than-chibi-can-take
          (lambda xs (or (null? xs) (null? (cdr xs)) (apply no-zero xs))))
    (list '(exact inexact->exact numerator denominator) 'an-infinite-number finite)
    (list '(rationalize) 'a-number-below-zero (lambda (x y) (<= 0 y)))
    (list '(log) 'an-infinite-number (lambda xs (not (any? nan? xs))))
    (list '(vector-map) 'vectors-of-different-length
          (lambda (f v . more) (every? (lambda (w) (= (vector-length v) (vector-length w))) more)))
    (list '(utf8->string) 'bytes-that-are-no-text
          (lambda (b . limits) (not (equal? b (bytevector 255)))))
    (list '(read-char peek-char read-line char-ready? read) 'the-kind-of-port in-text)
    (list '(read-u8 peek-u8 u8-ready?) 'the-kind-of-port in-bytes)
    (list '(read-string) 'the-kind-of-port (lambda (n . p) (port? p 'in 'text)))
    (list '(read-bytevector) 'the-kind-of-port (lambda (n . p) (port? p 'in 'bytes)))
    (list '(read-bytevector!) 'the-kind-of-port
          (lambda (b . more) (port? more 'in 'bytes)))
    (list '(newline) 'the-kind-of-port (lambda p (port? p 'out 'text)))
    (list '(display write write-shared write-simple write-char) 'the-kind-of-port
          (lambda (x . p) (port? p 'out 'text)))
    (list '(write-u8) 'the-kind-of-port (lambda (b . p) (port? p 'out 'bytes)))
    (list '(write-string) 'the-kind-of-port
          (lambda (s . more) (port? more 'out 'text)))
    (list '(write-bytevector) 'the-kind-of-port
          (lambda (b . more) (port? more 'out 'bytes)))
    (list '(flush-output-port) 'the-kind-of-port (lambda p (port? p 'out)))
    (list '(get-output-string) 'the-kind-of-port (lambda p (port? p 'out 'text)))
    (list '(get-output-bytevector) 'the-kind-of-port (lambda p (port? p 'out 'bytes)))
    (list '(close-input-port) 'the-kind-of-port (lambda p (port? p 'in)))
    (list '(close-output-port) 'the-kind-of-port (lambda p (port? p 'out)))
    (list '(eval) 'code-that-nobody-has-checked
          (lambda (x env) (or (number? x) (string? x) (boolean? x) (char? x))))
    (list '(environment) 'whether-there-is-such-a-library (lambda sets (null? sets)))
    (list '(raise-continuable) 'whether-somebody-answers (lambda (x) #f))))
(define not-called                      ; they end the program, or need files
  '(exit emergency-exit call-with-input-file call-with-output-file delete-file
    open-binary-input-file open-binary-output-file open-input-file open-output-file
    with-input-from-file with-output-to-file))
(define only-elsewhere '(lcm rationalize log vector-map))         ; Patina has an answer there
(define (not-now? name args)
  (define (one-is? test) (any? test args))
  (define (complex? x) (and (number? x) (not (real? x))))
  (case name
    ;; Gauche 0.9.15 does not see this zero.  On some processors it is stopped by it, and gives 0 on
    ;; others
    ((quotient remainder modulo truncate-quotient truncate-remainder floor-quotient floor-remainder
      floor/ truncate/)
     (and (eqv? 0 (cadr args)) (< 1000000000000000000 (abs (car args)))))
    ;; there would be no room, or no time
    ((make-list make-vector make-string make-bytevector read-string read-bytevector)
     (one-is? (lambda (x) (and (exact-integer? x) (< 1000 (abs x))))))
    ;; chibi 0.12 dies of (- 1/2 +i), (atan +i) and (expt +i 0), and with 1.5 a very large number
    ;; keeps it busy for ever
    ((expt) (or (complex? (car args)) (one-is? (lambda (x) (< 1000 (abs x))))))
    ((-) (and (one-is? complex?) (one-is? (lambda (x) (memv x '(1/2 -3/2))))))
    ((atan) (one-is? complex?))
    (else #f)))

;;; The calls.
(define limit 800)                      ; for one arrow
(define (argument-lists params)
  (define (way k choices)
    (if (null? choices) '()
        (let ((n (length (car choices))))
          (cons (list-ref (car choices) (modulo k n)) (way (quotient k n) (cdr choices))))))
  (let* ((n (length params)) (few (cond ((< n 3) 100) ((= n 3) 7) (else 4)))
         (choices (map (lambda (t) (first-ones (examples t) few)) params))
         (total (apply * (map length choices))))
    (let next ((i 0) (out '()))
      (if (= i (min limit total)) (reverse out)
          (let ((l (way (if (<= total limit) i (modulo (* i 7919) total)) choices)))
            ;; what the conditions do not allow is not tried
            (next (+ i 1) (if (each-in? (map fresh l) params) (cons l out) out)))))))
(define (values-of f args)              ; or #f, if it fails
  (guard (e (#t #f))
    (parameterize ((current-input-port (open-input-string "a (b) c\nd"))
                   (current-output-port (open-output-string)))
      (call-with-values (lambda () (apply f args)) list))))
(define reasons-used '())
(define (wrong-with name f arrow params recipes) ; what is wrong with this call, or #f
  (let* ((args (map fresh recipes)) (result (list-ref arrow 2)) (test (list-ref arrow 3))
         (open (any? (lambda (l) (and (memq name (car l)) l)) left-open))
         (fine? (or (not open) (apply (list-ref open 2) recipes)))
         (known (known-after args params '()))
         (vs (begin (set! given #f) (values-of f args))))
    (cond ((not fine?)                  ; then it can also give anything: (vector-copy '#(1) -1) is
           (if (not (or vs (memq name reasons-used)))   ; #(#<undef> 1) in Gauche
               (set! reasons-used (cons name reasons-used)))
           #f)
          ((not vs) (and (not (eq? result 'Nothing)) 'fails))
          ((eq? result 'Nothing) 'comes-back)
          (given (list 'gives-to-a-procedure given))
          ((not (known-after vs (if (and (pair? result) (eq? 'Values (car result))) (cdr result)
                                    (list result))
                             known))
           (list 'gives vs))
          ((and test (if (car vs) (not (in? (car args) (car test))) (in? (car args) (cadr test))))
           (list 'says (car vs)))
          ((not (each-in? args params)) (list 'leaves args))
          (else #f))))
(define (what-is-wrong name)            ; the first calls that go wrong
  (define t (standard-type name))
  (define f (eval name env))
  (define (with-arrow arrow n)
    (let ((params (parameters-for arrow n)))
      (append-map (lambda (recipes)
                    (let ((what (and (not (not-now? name recipes))
                                     (wrong-with name f arrow params recipes))))
                      (if what (list (cons name recipes) what) '())))
                  (argument-lists params))))
  (cond ((not t) '(it has no type))
        ((memq name not-called) '())
        ((null? (arrows t)) (if (in? f t) '() (list 'is-no t)))
        (else
         (first-ones
          (append-map (lambda (arrow)
                        (let ((n (length (car arrow))))
                          (append-map (lambda (n) (with-arrow arrow n))
                                      (if (cadr arrow) (list n (+ n 1) (+ n 2)) (list n)))))
                      (arrows t))
          6))))

(test-begin "typed-standard-procedures")
(define procedures (filter symbol? names))
(test-equal "names without a type" '(load interaction-environment)
  (filter (lambda (name) (not (standard-type name))) procedures))
(for-each (lambda (name)
            (if (standard-type name)
                (test-equal (symbol->string name) '() (what-is-wrong name))))
          procedures)
(cond-expand
 (patina
  ;; and nothing is said to be left open that is not
  (test-equal "what is left open" '()
    (filter (lambda (name) (not (or (memq name reasons-used) (memq name only-elsewhere))))
            (append-map car left-open))))
 (else))
(test-end)
