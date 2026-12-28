;;; The names of standard Scheme, and whether a name in a program is one of them.
;;;
;;; A checker that gets the text of a program sees names.  But `car` can be the program's own `car`,
;;; and `exp` can be nothing at all, because (scheme inexact) was not imported.  A macro can find
;;; out: a literal of syntax-rules fits a name only if both mean the same thing.  (meanings-in text)
;;; is a list with an entry for each name in the text: (name standard . thunk) or (name standard)
;;; if it is that standard name here, under its own name or, after an import with `rename` or
;;; `prefix`, under another one; and (name) for everything else.  On some systems a name that means
;;; nothing at all fits its literal as well.  It can mean something later, when the program runs and
;;; the check begins.  So the thunk gives #t if the name means what it should at that moment: the
;;; same procedure, or a word that does what the word does.
(define-syntax meanings-in
  (syntax-rules ()
    ((_ (part x)) (meanings-in-two part part x))
    ((_ (part ...)) (append (meanings-in part) ...))
    ((_ (part . rest)) (append (meanings-in part) (meanings-in rest)))
    ((_ #(part ...)) (append (meanings-in part) ...))
    ((_ x) (base-word x x))))
(define-syntax meanings-in-two          ; (first first second); in a constant there are no names
  (syntax-rules (quote unquote)
    ((_ quote word (unquote x)) (append (base-word word word) (meanings-in (unquote x))))
    ((_ quote word x) (base-word word word))
    ((_ part same x) (append (meanings-in part) (meanings-in x)))))
;; Each group has, for each library in it: words that are taken as they are, words with a macro that
;; tries them, and the procedures.  It becomes a macro, which asks the next one if it does not know
;; the name; one macro for all of them would be slow to make on some systems.
(define-syntax define-standard          ; (define-standard table found group ...)
  (syntax-rules ()
    ((_ table found) (define table 'found))
    ((_ table found (this (library (word ...) ((special . try) ...) (name ...)) ...) . more)
     (begin
       (define-group this more () () () ((word ...) ((special . try) ...) (name ...)) ...)
       (define-standard table ((library word ... special ... name ...) ... . found) . more)))))
(define-syntax define-group
  (syntax-rules ()
    ((_ this more (word ...) (special ...) (name ...) ((w ...) (s ...) (n ...)) . entries)
     (define-group this more (word ... w ...) (special ... s ...) (name ... n ...) . entries))
    ((_ this ((next . entries) . more) words specials names)
     (define-meaning this next words specials names))
    ((_ this () words specials names) (define-meaning this no-meaning words specials names))))
(define-syntax define-meaning
  (syntax-rules ()
    ((_ this next (word ...) ((special try) ...) (name ...))
     (define-syntax this
       (syntax-rules (word ... special ... name ...)
         ((_ word x) '((x word))) ...
         ((_ special x) (list (cons 'x (cons 'special (lambda () (try x)))))) ...
         ((_ name x) (list (cons 'x (cons 'name (lambda () (eqv? x name)))))) ...
         ((_ x y) (next x y)))))))
(define-syntax no-meaning (syntax-rules () ((_ x y) '((x)))))
;; Each of these gives #t if w is the word.  If it is a procedure, or nothing, then it is an error, or
;; something else comes out.
(define (never) (error "this is not reached"))
(define-syntax define-tries
  (syntax-rules () ((_ (try w e) ...) (begin (define-syntax try (syntax-rules () ((_ w) e))) ...))))
(define-tries
  (try-arrow w (cond (#t w (lambda (x) x))))
  (try-else w (cond (w #t)))
  (try-and w (begin (w #f (never)) #t))
  (try-or w (begin (w #t (never)) #t))
  (try-begin w (w #f #t))
  (try-case w (w 1 ((1) #t) (else (never))))
  (try-cond w (w (#t #t)))
  (try-cond-expand w (w (else #t)))
  (try-define w (let () (w x #t) x))
  (try-record w (let () (w x (make-x) x?) #t))
  (try-define-values w (let () (w (x) #t) x))
  (try-do w (w ((x #t)) (#t x)))
  (try-guard w (w (x (#t #t)) (never)))
  (try-if w (w #t #t (never)))
  (try-lambda w ((w (x) x) #t))
  (try-let w (w ((x #t)) x))
  (try-let-values w (w (((x) #t)) x))
  (try-parameterize w (w (((make-parameter 0) 1)) #t))
  (try-quote w (equal? '(1) (w (1))))
  (try-unquote w (equal? '(1) (quasiquote ((w 1)))))
  (try-splicing w (equal? '(1) (quasiquote ((w '(1))))))
  (try-set w (let ((x 1)) (w x #t) x))
  (try-case-lambda w ((w ((x) x)) #t))
  (try-delay w (promise? (w (never))))
  (try-line w (let () (w x Any) #t))
  (try-lemma w (let () (w x Any by y) #t))
  (try-ann w (w #t (never))))
(define-standard standard-names ()
  (base-word
   ((scheme base)
    (_ ... define-syntax include include-ci let-syntax letrec-syntax syntax-error syntax-rules)
    ((=> try-arrow) (else try-else) (and try-and) (begin try-begin) (case try-case)
     (cond try-cond) (cond-expand try-cond-expand) (define try-define)
     (define-record-type try-record) (define-values try-define-values) (do try-do)
     (guard try-guard) (if try-if) (lambda try-lambda) (let try-let) (let* try-let)
     (letrec try-let) (letrec* try-let) (let-values try-let-values) (let*-values try-let-values)
     (or try-or) (parameterize try-parameterize) (quasiquote try-quote) (quote try-quote)
     (set! try-set) (unless try-or) (unquote try-unquote) (unquote-splicing try-splicing)
     (when try-and))
    ()))
  (base-name-1
   ((scheme base) () ()
    (* + - / < <= = > >= abs append apply assoc assq assv binary-port? boolean=? boolean?
       bytevector bytevector-append bytevector-copy bytevector-copy! bytevector-length
       bytevector-u8-ref bytevector-u8-set! bytevector? caar cadr call-with-current-continuation
       call-with-port call-with-values call/cc car cdar cddr cdr ceiling char->integer char-ready?
       char<=? char<? char=? char>=? char>? char? close-input-port close-output-port close-port
       complex? cons)))
  (base-name-2
   ((scheme base) () ()
    (current-error-port current-input-port current-output-port denominator dynamic-wind eof-object
      eof-object? eq? equal? eqv? error error-object-irritants error-object-message error-object?
      even? exact exact-integer-sqrt exact-integer? exact? expt features file-error? floor
      floor-quotient floor-remainder floor/ flush-output-port for-each gcd get-output-bytevector
      get-output-string inexact inexact? input-port-open? input-port? integer->char integer? lcm
      length list list->string list->vector list-copy list-ref list-set! list-tail list?
      make-bytevector make-list make-parameter)))
  (base-name-3
   ((scheme base) () ()
    (make-string make-vector map max member memq memv min modulo negative? newline not null?
      number->string number? numerator odd? open-input-bytevector open-input-string
      open-output-bytevector open-output-string output-port-open? output-port? pair? peek-char
      peek-u8 port? positive? procedure? quotient raise raise-continuable rational? rationalize
      read-bytevector read-bytevector! read-char read-error? read-line read-string read-u8 real?
      remainder reverse round set-car! set-cdr! square string string->list)))
  (base-name-4
   ((scheme base) () ()
    (string->number string->symbol string->utf8 string->vector string-append string-copy
      string-copy! string-fill! string-for-each string-length string-map string-ref string-set!
      string<=? string<? string=? string>=? string>? string? substring symbol->string symbol=?
      symbol? textual-port? truncate truncate-quotient truncate-remainder truncate/ u8-ready?
      utf8->string values vector vector->list vector->string vector-append vector-copy vector-copy!
      vector-fill! vector-for-each vector-length vector-map vector-ref vector-set! vector?
      with-exception-handler write-bytevector write-char write-string write-u8 zero?)))
  (char-name
   ((scheme char) () ()
    (char-alphabetic? char-ci<=? char-ci<? char-ci=? char-ci>=? char-ci>? char-downcase
      char-foldcase char-lower-case? char-numeric? char-upcase char-upper-case? char-whitespace?
      digit-value string-ci<=? string-ci<? string-ci=? string-ci>=? string-ci>? string-downcase
      string-foldcase string-upcase)))
  (part-name
   ((scheme complex) () ()
    (angle imag-part magnitude make-polar make-rectangular real-part))
   ((scheme cxr) () ()
    (caaar caadr cadar caddr cdaar cdadr cddar cdddr caaaar caaadr caadar caaddr cadaar cadadr
           caddar cadddr cdaaar cdaadr cdadar cdaddr cddaar cddadr cdddar cddddr)))
  (other-name
   ((scheme case-lambda) () ((case-lambda try-case-lambda)) ())
   ((scheme eval) () ()
    (environment eval))
   ((scheme file) () ()
    (call-with-input-file call-with-output-file delete-file file-exists? open-binary-input-file
      open-binary-output-file open-input-file open-output-file with-input-from-file
      with-output-to-file))
   ((scheme inexact) () ()
    (acos asin atan cos exp finite? infinite? log nan? sin sqrt tan))
   ((scheme lazy) () ((delay try-delay) (delay-force try-delay))
    (force make-promise promise?))
   ((scheme load) () ()
    (load))
   ((scheme process-context) () ()
    (command-line emergency-exit exit get-environment-variable get-environment-variables))
   ((scheme r5rs) () ()
    (exact->inexact inexact->exact null-environment scheme-report-environment))
   ((scheme read) () ()
    (read))
   ((scheme repl) () ()
    (interaction-environment))
   ((scheme time) () ()
    (current-jiffy current-second jiffies-per-second))
   ((scheme write) () ()
    (display write write-shared write-simple)))
  (typed-word
   ((patina typed) ()
    ((: try-line) (believe try-line) (define-type try-line) (define-lemma try-lemma) (ann try-ann) (trust try-ann)) (assert))))
