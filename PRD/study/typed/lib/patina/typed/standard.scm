;;; The names of standard Scheme, and whether a name in a program is one of them.
;;; A checker that gets the text of a program sees names.  But `car` can be the program's own `car`,
;;; and `exp` can be nothing at all, because (scheme inexact) was not imported.  A macro can find
;;; out: a literal of syntax-rules fits a name only if both mean the same thing.  (meanings-in text)
;;; is a list with an entry for each name in the text: (name standard . thunk) or (name standard)
;;; if it is that standard name here, under its own name or, after an import with `rename` or
;;; `prefix`, under another one; and (name) for everything else.  On some systems a name that means
;;; nothing at all fits its literal as well; so the thunk uses the name, and fails if it is nothing.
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
;; For each library: the words that are always there, words with an example of their use, and the
;; procedures.  Each group becomes a macro, which asks the next one if it does not know the name;
;; one macro for all of them would be slow to make on some systems.
(define-syntax define-standard          ; (define-standard table found group ...)
  (syntax-rules ()
    ((_ table found) (define table (by-library 'found)))
    ((_ table found (this (library (word ...) ((special . use) ...) (name ...)) ...) . more)
     (begin
       (define-group this more () () () ((word ...) ((special . use) ...) (name ...)) ...)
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
    ((_ this next (word ...) ((special . use) ...) (name ...))
     (define-syntax this
       (syntax-rules (word ... special ... name ...)
         ((_ word x) '((x word))) ...
         ((_ special x) (list (cons 'x (cons 'special (lambda () (x . use)))))) ...
         ((_ name x) (list (cons 'x (cons 'name (lambda () x))))) ...
         ((_ x y) (next x y)))))))
(define-syntax no-meaning (syntax-rules () ((_ x y) '((x)))))
(define (by-library entries)            ; one entry for each library
  (let next ((es entries) (found '()))
    (if (null? es) found
        (let ((old (assoc (car (car es)) found)))
          (if old (begin (set-cdr! old (append (cdr old) (cdr (car es)))) (next (cdr es) found))
              (next (cdr es) (cons (cons (car (car es)) (cdr (car es))) found)))))))
(define-standard standard-names ()
  (base-word
   ((scheme base)
    (=> _ ... else and begin case cond cond-expand define define-record-type define-syntax
        define-values
        do guard if include include-ci lambda let let* let*-values let-syntax let-values letrec
        letrec* letrec-syntax or parameterize quasiquote quote set! syntax-error unless unquote
        unquote-splicing when syntax-rules)
    () ()))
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
   ((scheme case-lambda) () ((case-lambda (() 0))) ())
   ((scheme eval) () ()
    (environment eval))
   ((scheme file) () ()
    (call-with-input-file call-with-output-file delete-file file-exists? open-binary-input-file
      open-binary-output-file open-input-file open-output-file with-input-from-file
      with-output-to-file))
   ((scheme inexact) () ()
    (acos asin atan cos exp finite? infinite? log nan? sin sqrt tan))
   ((scheme lazy) () ((delay 0) (delay-force 0))
    (force make-promise promise?))
   ((scheme process-context) () ()
    (command-line emergency-exit exit get-environment-variable get-environment-variables))
   ((scheme read) () ()
    (read))
   ((scheme time) () ()
    (current-jiffy current-second jiffies-per-second))
   ((scheme write) () ()
    (display write write-shared write-simple)))
  (typed-word
   ((patina typed) (: define-type believe define-lemma ann trust) () (assert))))
