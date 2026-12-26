;;; What a program can use without defining it: words, types, and standard procedures.
(define words
  (map (lambda (l) (list (first l) 'word (second l)))
    (list (list 'quote look-at-quote) (list 'if look-at-if) (list 'lambda look-at-lambda)
          (list 'case-lambda look-at-case-lambda) (list 'set! look-at-set!)
          (list 'begin look-at-begin) (list 'let look-at-let) (list 'let* look-at-let*)
          (list 'let-values look-at-let-values) (list 'let*-values look-at-let*-values)
          (list 'and look-at-and) (list 'or look-at-or) (list 'when look-at-when)
          (list 'unless look-at-unless) (list 'cond look-at-cond) (list 'case look-at-case)
          (list 'guard look-at-guard) (list 'parameterize look-at-parameterize)
          (list 'delay look-at-delay) (list 'delay-force look-at-delay-force)
          (list 'quasiquote look-at-quasiquote) (list 'ann look-at-ann) (list 'trust look-at-trust)
          (list 'else look-at-nothing) (list '=> look-at-nothing) (list 'unquote look-at-nothing)
          (list 'unquote-splicing look-at-nothing) (list '... look-at-nothing)
          (list '_ look-at-nothing) (list 'define look-at-definition)
          (list 'define-values look-at-definition) (list 'define-record-type look-at-definition)
          (list 'define-type look-at-definition) (list ': look-at-definition))))
(define words-for-later
  (map (lambda (x) (list x 'word look-at-later))
    '(define-syntax define-library letrec letrec* do let-syntax letrec-syntax syntax-rules
      syntax-error cond-expand include include-ci import begin-for-syntax)))

;; ((name ...) type rule), and most need no rule.  Some of these types say less than the standard:
;; that `member` takes a procedure, `map` several lists, or `vector->list` and others a start.
(define standard-types-of-procedures
  (list
    ;; pairs and lists
    '((cons) (All (A B) (-> A B (Pairof A B))))
    (list '(list) '(All (A) (-> A * (Listof A))) list-rule)
    (list '(set-car! set-cdr!) '(-> Nothing Nothing Nothing) pairs-never-change)
    '((length) (-> (Listof Any) Natural))
    '((append) (All (A) (-> (Listof A) * (Listof A))))
    '((reverse list-copy) (All (A) (-> (Listof A) (Listof A))))
    '((list-tail) (All (A) (-> (Listof A) Integer (Listof A))))
    '((list-ref) (All (A) (-> (Listof A) Integer A)))
    '((memq memv) (All (A) (-> Any (Listof A) (U #f (Pairof A (Listof A))) : A / Nothing)))
    '((member) (All (A) (-> Any (Listof A) (U #f (Pairof A (Listof A))))))
    '((assq assv assoc) (All (A B) (-> Any (Listof (Pairof A B)) (U #f (Pairof A B)))))
    '((map) (All (A B) (-> (-> A B) (Listof A) (Listof B))))
    '((for-each) (All (A) (-> (-> A Any) (Listof A) Void)))
    ;; tests
    (list '(not) '(-> Any Boolean : #f) not-rule)
    (list '(eq?) '(-> Any Any Boolean) (same-rule 'eq?))
    (list '(eqv?) '(-> Any Any Boolean) (same-rule 'eqv?))
    (list '(equal?) '(-> Any Any Boolean) (same-rule 'equal?))
    '((null?) (-> Any Boolean : Null)) '((pair?) (-> Any Boolean : (Pairof Any Any)))
    '((list?) (-> Any Boolean : (Listof Any))) '((string?) (-> Any Boolean : String))
    '((symbol?) (-> Any Boolean : Symbol)) '((char?) (-> Any Boolean : Char))
    '((boolean?) (-> Any Boolean : Boolean)) '((vector?) (-> Any Boolean : Vector))
    '((procedure?) (-> Any Boolean : Procedure)) '((bytevector?) (-> Any Boolean : Bytevector))
    '((eof-object?) (-> Any Boolean : Eof)) '((port?) (-> Any Boolean : Port))
    '((error-object?) (-> Any Boolean : Error))
    '((number? complex?) (-> Any Boolean : Number)) '((real?) (-> Any Boolean : Real))
    '((rational?) (-> Any Boolean : Real / Rational))
    '((integer?) (-> Any Boolean : (U Integer Float) / Integer))
    '((exact-integer?) (-> Any Boolean : Integer))
    ;; numbers
    (list '(=) '(-> Number Number Number * Boolean) (same-rule '=))
    '((< > <= >=) (-> Real Real Real * Boolean))
    '((zero?) (-> Number Boolean : (U 0 Float Complex) / 0))
    '((positive? negative?) (-> Real Boolean)) '((even? odd?) (-> Integer Boolean))
    '((+ *) (case-> (-> Natural * Natural) (-> Integer * Integer) (-> Rational * Rational)
                    (-> Real * Real) (-> Number * Number)))
    '((-) (case-> (-> Integer Integer * Integer) (-> Rational Rational * Rational)
                  (-> Real Real * Real) (-> Number Number * Number)))
    '((/) (case-> (-> Rational Rational * Rational) (-> Real Real * Real)
                  (-> Number Number * Number)))
    '((quotient) (case-> (-> Natural Natural Natural) (-> Integer Integer Integer)))
    '((remainder) (case-> (-> Natural Integer Natural) (-> Integer Integer Integer)))
    '((modulo) (case-> (-> Integer Natural Natural) (-> Integer Integer Integer)))
    '((abs) (case-> (-> Integer Natural) (-> Rational Rational) (-> Real Real)))
    '((max min) (case-> (-> Natural Natural * Natural) (-> Integer Integer * Integer)
                        (-> Rational Rational * Rational) (-> Real Real * Real)))
    '((exact-integer-sqrt) (-> Natural (Values Natural Natural)))
    '((floor/) (-> Integer Integer (Values Integer Integer)))
    '((number->string) (-> Number String)) '((string->number) (-> String (U #f Number)))
    ;; characters, strings, symbols
    '((char=? char<?) (-> Char Char Char * Boolean)) '((char-upcase char-downcase) (-> Char Char))
    '((string-length) (-> String Natural)) '((string-ref) (-> String Integer Char))
    '((string=? string<?) (-> String String String * Boolean))
    '((string-append) (-> String * String)) '((substring) (-> String Integer Integer String))
    '((string->list) (-> String (Listof Char))) '((list->string) (-> (Listof Char) String))
    '((string->symbol) (-> String Symbol)) '((symbol->string) (-> Symbol String))
    ;; vectors
    '((vector) (All (A) (-> A * (Vectorof A)))) '((vector-length) (-> Vector Natural))
    '((make-vector) (case-> (-> Integer (Vectorof Any)) (All (A) (-> Integer A (Vectorof A)))))
    '((vector-ref) (case-> (All (A) (-> (Vectorof A) Integer A)) (-> Vector Integer Any)))
    '((vector-set!) (All (A) (-> (Vectorof A) Integer A Void)))
    '((vector-fill!) (All (A) (-> (Vectorof A) A Void)))
    '((vector->list) (case-> (All (A) (-> (Vectorof A) (Listof A))) (-> Vector (Listof Any))))
    '((list->vector) (All (A) (-> (Listof A) (Vectorof A))))
    ;; what happens next
    (list '(values) '(All (A) (-> A A)) values-rule)
    (list '(call/cc call-with-current-continuation)
          '(All (A) (-> (-> (-> A Nothing) A) A)) escape-rule)
    (list '(assert) '(-> Any Void) assert-rule)
    '((error) (-> Any Any * Nothing)) '((raise) (-> Any Nothing))
    '((exit) (case-> (-> Nothing) (-> (U Boolean Integer) Nothing)))
    '((error-object-message) (-> Error Any)) '((error-object-irritants) (-> Error (Listof Any)))
    '((make-parameter) (All (A) (-> A (Parameterof A))))
    '((force) (All (A) (-> (Promiseof A) A)))
    '((display write) (case-> (-> Any Void) (-> Any Port Void)))
    '((newline) (case-> (-> Void) (-> Port Void)))))
;; car, cadr and all the others: the letters between c and r say what to take, the last one first.
(define (path-of name)
  (define (step c) (if (char=? c #\a) 'car 'cdr))
  (map step (cdr (reverse (cdr (string->list (symbol->string name)))))))
(define (type-of-path steps)
  (let next ((steps steps) (ids '()) (wrap (lambda (t) t)))
    (let* ((id (fresh 'A)) (v (list 'var id)) (ids (cons id ids)))
      (if (null? steps) (make-fn ids (list (wrap v)) #f v #f)
          (next (cdr steps) ids
                (lambda (t)
                  (wrap (if (eq? (car steps) 'car) (list 'pair t v) (list 'pair v t)))))))))
(define standard-procedures             ; ((name standard type rule) ...)
  (append
   (append-map (lambda (l)
                 (let ((type (parse (second l) standard-types))
                       (rule (and (pair? (cddr l)) (third l))))
                   (map (lambda (name) (list name 'standard type rule)) (first l))))
               standard-types-of-procedures)
   (map (lambda (name)
          (list name 'standard (type-of-path (path-of name)) (apply path (path-of name))))
        '(car cdr caar cadr cdar cddr caaar caadr cadar caddr cdaar cdadr cddar cdddr cadddr
          cddddr))))
;; The others.  Nothing is known of them yet, except that they are there (#1307).
(define standard-procedures-for-later
  '(acos angle apply asin atan binary-port? boolean=? bytevector bytevector-append
    bytevector-copy bytevector-copy! bytevector-length bytevector-u8-ref bytevector-u8-set!
    caaaar caaadr caadar caaddr cadaar cadadr caddar call-with-input-file call-with-output-file
    call-with-port call-with-values cdaaar cdaadr cdadar cdaddr cddaar cddadr cdddar ceiling
    char->integer char-alphabetic? char-ci<=? char-ci<? char-ci=? char-ci>=? char-ci>?
    char-foldcase char-lower-case? char-numeric? char-ready? char-upper-case? char-whitespace?
    char<=? char>=? char>? close-input-port close-output-port close-port command-line cos
    current-error-port current-input-port current-jiffy current-output-port current-second
    delete-file denominator digit-value dynamic-wind emergency-exit environment eof-object eval
    exact exact? exp expt features file-error? file-exists? finite? floor floor-quotient
    floor-remainder flush-output-port gcd get-environment-variable get-environment-variables
    get-output-bytevector get-output-string imag-part inexact inexact? infinite?
    input-port-open? input-port? integer->char interaction-environment jiffies-per-second lcm
    list-set! load log magnitude make-bytevector make-list make-polar make-promise
    make-rectangular make-string nan? numerator open-binary-input-file open-binary-output-file
    open-input-bytevector open-input-file open-input-string open-output-bytevector
    open-output-file open-output-string output-port-open? output-port? peek-char peek-u8
    promise? raise-continuable rationalize read read-bytevector read-bytevector! read-char
    read-error? read-line read-string read-u8 real-part round sin sqrt square string
    string->utf8 string->vector string-ci<=? string-ci<? string-ci=? string-ci>=? string-ci>?
    string-copy string-copy! string-downcase string-fill! string-foldcase string-for-each
    string-map string-set! string-upcase string<=? string>=? string>? symbol=? tan textual-port?
    truncate truncate-quotient truncate-remainder truncate/ u8-ready? utf8->string
    vector->string vector-append vector-copy vector-copy! vector-for-each vector-map
    with-exception-handler with-input-from-file with-output-to-file write-bytevector write-char
    write-shared write-simple write-string write-u8))
(define (standard-type name) (third (assq name standard-procedures)))
(define start                           ; the scope in which a program begins
  (make-scope (append words words-for-later standard-procedures standard-types) '() '() '()))
