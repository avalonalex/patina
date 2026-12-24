;;; Programs and libraries in files.  Here the checker sees the imports, so it knows where each name
;;; comes from, and it can say where in the file a mistake stands.
(define standard-libraries
  '(((scheme base) => else and begin case cond cond-expand define define-record-type define-syntax
     define-values do guard if include include-ci lambda let let*
     let*-values let-syntax let-values letrec letrec* letrec-syntax or parameterize quasiquote quote
     set! syntax-error unless unquote unquote-splicing when
     * + - / < <= = > >= abs append apply assoc assq assv binary-port? boolean=? boolean? bytevector
     bytevector-append bytevector-copy bytevector-copy!
     bytevector-length bytevector-u8-ref bytevector-u8-set! bytevector? caar cadr
     call-with-current-continuation call-with-port call-with-values call/cc car
     cdar cddr cdr ceiling char->integer char-ready? char<=? char<? char=? char>=? char>? char?
     close-input-port close-output-port close-port complex? cons
     current-error-port current-input-port current-output-port denominator dynamic-wind eof-object
     eof-object? eq? equal? eqv? error error-object-irritants
     error-object-message error-object? even? exact exact-integer-sqrt exact-integer? exact? expt
     features file-error? floor floor-quotient floor-remainder
     floor/ flush-output-port for-each gcd get-output-bytevector get-output-string inexact inexact?
     input-port-open? input-port? integer->char integer? lcm
     length list list->string list->vector list-copy list-ref list-set! list-tail list?
     make-bytevector make-list make-parameter make-string make-vector map
     max member memq memv min modulo negative? newline not null? number->string number? numerator
     odd? open-input-bytevector open-input-string
     open-output-bytevector open-output-string output-port-open? output-port? pair? peek-char
     peek-u8 port? positive? procedure? quotient raise
     raise-continuable rational? rationalize read-bytevector read-bytevector! read-char read-error?
     read-line read-string read-u8 real? remainder reverse
     round set-car! set-cdr! square string string->list string->number string->symbol string->utf8
     string->vector string-append string-copy string-copy!
     string-fill! string-for-each string-length string-map string-ref string-set! string<=? string<?
     string=? string>=? string>? string? substring
     symbol->string symbol=? symbol? textual-port? truncate truncate-quotient truncate-remainder
     truncate/ u8-ready? utf8->string values vector
     vector->list vector->string vector-append vector-copy vector-copy! vector-fill! vector-for-each
     vector-length vector-map vector-ref vector-set! vector?
     with-exception-handler write-bytevector write-char write-string write-u8 zero?)
    ((scheme case-lambda) case-lambda)
    ((scheme char) char-alphabetic? char-ci<=? char-ci<? char-ci=? char-ci>=? char-ci>?
     char-downcase char-foldcase char-lower-case? char-numeric? char-upcase
     char-upper-case? char-whitespace? digit-value string-ci<=? string-ci<? string-ci=? string-ci>=?
     string-ci>? string-downcase string-foldcase string-upcase)
    ((scheme complex) angle imag-part magnitude make-polar make-rectangular real-part)
    ((scheme cxr) caaar caadr cadar caddr cdaar cdadr cddar cdddr caaaar caaadr caadar caaddr cadaar
     cadadr caddar cadddr cdaaar cdaadr cdadar cdaddr cddaar
     cddadr cdddar cddddr)
    ((scheme eval) environment eval)
    ((scheme file) call-with-input-file call-with-output-file delete-file file-exists?
     open-binary-input-file open-binary-output-file open-input-file
     open-output-file with-input-from-file with-output-to-file)
    ((scheme inexact) acos asin atan cos exp finite? infinite? log nan? sin sqrt tan)
    ((scheme lazy) delay delay-force force make-promise promise?)
    ((scheme process-context) command-line emergency-exit exit get-environment-variable
     get-environment-variables)
    ((scheme read) read) ((scheme time) current-jiffy current-second jiffies-per-second)
    ((scheme write) display write write-shared write-simple)
    ((srfi 151) bitwise-and bitwise-ior bitwise-xor bitwise-not arithmetic-shift)
    ((patina typed) : define-type believe ann trust assert typed)))

;; exports: ((name . entry) ...)
(define-record-type library
  (make-library name exports scope) library?
  (name library-name) (exports library-exports) (scope library-scope))
(define checked '())                    ; the libraries that have been checked
(define (forget-files!) (set! checked '()))

;;; Imports.
;; a scope with these names.  note is told of libraries that nobody has checked
(define (import-all sets note)
  (let ((basics (basic-names)))
    (define (import set)                ; ((name . entry) ...)
      (define (inner) (import (second set)))
      (define (must-have x names) (or (assq x names) (wrong set (list x "is not exported there"))))
      (if (and (pair? set) (pair? (cdr set)) (pair? (second set)))
          (case (car set)
            ((only) (let ((names (inner)))
                      (if names (map (lambda (x) (must-have x names)) (cddr set)) #f)))
            ((except) (let ((names (inner)))
                        (and names (begin
                                     (for-each (lambda (x) (must-have x names)) (cddr set))
                                     (filter (lambda (b) (not (memq (car b) (cddr set)))) names)))))
            ((prefix)
             (let ((names (inner)))
               (and names (map (lambda (b)
                                 (cons (string->symbol (string-append (symbol->string (third set))
                                                                      (symbol->string (car b))))
                                       (cdr b)))
                               names))))
            ((rename) (let ((names (inner)))
                        (and names (begin
                                     (for-each (lambda (r) (must-have (first r) names)) (cddr set))
                                     (map (lambda (b)
                                            (let ((r (assq (car b) (cddr set))))
                                              (cons (if r (second r) (car b)) (cdr b))))
                                          names)))))
            (else (wrong set "I do not know this kind of import")))
          (let ((standard (assoc set standard-libraries))
                (mine (find? (lambda (l) (equal? set (library-name l))) checked)))
            (cond (mine (set! facts (both-scopes '() facts (library-scope mine)))
                        (library-exports mine))
                  (standard (append-map (lambda (x) (let ((b (assq x basics))) (if b (list b) '())))
                                        (cdr standard)))
                  (else (note set) #f)))))
    (define facts empty-scope)
    (let ((names (append-map (lambda (set) (or (import set) '())) sets)))
      (with-names (append names built-in-types) facts))))

(define (home-of x)                     ; of a standard name: the library that has it
  (let ((l (find? (lambda (l) (memq x (cdr l))) standard-libraries))) (and l (car l))))

(define (why-not x)
  (let ((home (and (symbol? x) (home-of x))))
    (if home (list x "comes from" home "and that is not imported here")
        (list "I know no type for" (vector x)
              "- if it comes from a library that nobody has checked, say its type with believe"))))

;;; Files.  A program is a file with imports and forms; a file may also have libraries, and nothing
;;; else.
(define (directory file)                ; with the / at its end
  (let loop ((i (string-length file)))
    (cond ((= i 0) "")
          ((char=? #\/ (string-ref file (- i 1))) (substring file 0 i))
          (else (loop (- i 1))))))
(define (check-files . files)   ; in the order in which they need each other; #t if nothing is wrong
  (fold (lambda (file fine?) (and (check-file file) fine?)) #t files))
(define (check-file file . type-files) ; those have more type lines for it
  (define sources '())                  ; ((file item ...) ...), for the places
  (define beside        ; area.types next to area.sld is one too, so that area.sld can stay as it is
    (let* ((n (string-length file))
           (name (if (> n 4) (string-append (substring file 0 (- n 4)) ".types") file)))
      (if (or (string=? name file) (member name type-files) (not (file-exists? name))) type-files
          (cons name type-files))))
  (define (read-source file)
    (let ((items (call-with-input-file file read-everything)))
      (set! sources (cons (cons file items) sources))
      (map car items)))
  (define (included names)
    (append-map (lambda (name) (read-source (string-append (directory file) name))) names))
  ;; file:line:column: of a complaint, for the nearest expression that stands in a file
  (define (where c)
    (define (locate e)
      (any? (lambda (s)
              (any? (lambda (x) (let ((p (place-of e x))) (and p (cons (car s) p)))) (cdr s)))
            sources))
    (let* ((e (complaint-expression c))
           (outer (any? (lambda (e) (let ((p (locate e))) (and p (cons e p))))
                        (complaint-places c)))
           (found (or (and (pair? e) (locate e))
                      (and outer (let ((p (part-at e (car outer) (cddr outer))))
                                   (cons (cadr outer) (or p (cddr outer))))))))
      (if found (string-append (car found) ":" (number->string (vector-ref (cdr found) 0)) ":"
                               (number->string (vector-ref (cdr found) 1)) ": ")
          (string-append file ": "))))
  (define (part-at x l p)               ; where the name x stands directly in the list l
    (let find ((l l) (ps (vector-ref p 2)))
      (and (pair? l) (pair? ps) (if (eqv? x (car l)) (car ps) (find (cdr l) (cdr ps))))))
  (define (complain-about cs) (for-each (lambda (c) (print-complaint c (where (cdr c)))) cs))
  (define (check name imports exports forms)   ; one library, or the program; #t if nothing is wrong
    (let* ((unknown '())
           (start (catch (lambda ()
                           (import-all (if (null? beside) imports (cons '(patina typed) imports))
                                       (lambda (l) (set! unknown (cons l unknown)))))
                         (lambda (c) (complain-about (list (cons #f c))) #f))))
      (and start
           (let* ((o (check-in start (scope-names start)
                               (append (append-map read-source beside) forms)))
                  (sc (outcome-scope o)) (complaints (outcome-complaints o)) (missing '()))
             (define (export-of x)      ; (name . entry)
               (let* ((inside (if (pair? x) (second x) x)) (outside (if (pair? x) (third x) x))
                      (b (assq inside (scope-names sc)))
                      (t (and b (eq? (second b) 'procedure) (third b))))
                 (cond ((not b)
                        (if (null? complaints)
                            (set! missing
                                  (cons (list outside "is exported and not defined here") missing)))
                        '())
                       ((and t (or (tagged? t 'lam)
                                   (and (tagged? t 'both) (tagged? (second t) 'lam))))
                        (set! missing
                              (cons (list outside "is exported, so it needs a type line") missing))
                        '())
                       ((eq? (second b) 'later) '())
                       (else (list (cons outside (cdr b)))))))
             (let ((exports (append-map export-of exports)))
               (if name (set! checked (cons (make-library name exports sc) checked)))
               (complain-about complaints)
               (for-each (lambda (m)
                           (display file)
                           (display ": ")
                           (for-each (lambda (p) (display p) (display " ")) m)
                           (newline))
                         (reverse missing))
               (summary name o unknown (+ (length complaints) (length missing))))))))
  (define (summary name o unknown wrong)
    (let* ((ps (outcome-procedures o)) (unread (not-read o))
           (lines (length (filter procedure-type ps)))
           (at-calls (- (length ps) lines (length unread))) (notes '()))
      (define (count n one many)
        (if (> n 0)
            (set! notes (cons (string-append (number->string n) " " (if (= n 1) one many)) notes))))
      (count lines "procedure with a type line" "procedures with type lines")
      (count at-calls "read where it is called" "read where they are called")
      (count (length unread) "not read" "not read")
      (count (outcome-believed o) "believed" "believed")
      (count (length (outcome-trusted o)) "trusted" "trusted")
      (display file) (if name (begin (display " ") (write name))) (display ": ")
      (if (= wrong 0) (display "accepted") (begin
                                             (display "refused, ")
                                             (display wrong)
                                             (display (if (= wrong 1) " complaint" " complaints"))))
      (for-each (lambda (n) (display "; ") (display n)) (reverse notes)) (newline)
      (if (pair? unread)
          (begin
            (display "  not read, because nothing here calls it and it has no type line:")
            (for-each (lambda (x) (display " ") (print x)) unread)
            (newline)))
      (for-each (lambda (l)
                  (display "  nobody has checked ")
                  (write l)
                  (display ": say what you use of it with (believe name type)")
                  (newline))
                (reverse unknown))
      (= wrong 0)))
  (define (check-library form)
    (let gather ((ds (cddr form)) (imports '()) (exports '()) (forms '()))
      (if (null? ds) (check (second form) imports exports forms)
          (let ((d (car ds)) (rest (cdr ds)))
            (case (car d)
              ((import) (gather rest (append imports (cdr d)) exports forms))
              ((export) (gather rest imports (append exports (cdr d)) forms))
              ((begin) (gather rest imports exports (append forms (cdr d))))
              ((include include-ci) (gather rest imports exports (append forms (included (cdr d)))))
              ((include-library-declarations)
               (gather (append (included (cdr d)) rest) imports exports forms))
              ((cond-expand)
               (gather (append (chosen-clause d known-library?) rest) imports exports forms))
              (else (error "this is not a library declaration" d)))))))
  (define (known-library? name)
    (or (and (assoc name standard-libraries) #t)
        (any? (lambda (l) (equal? name (library-name l))) checked)
        (error "cond-expand asks for a library that I do not know" name)))
  (set! why-no-type why-not)
  (let next ((forms (read-source file)) (imports '()) (program '()) (fine? #t))
    (cond ((null? forms) (if (and (null? imports) (null? program)) fine?
                             (and (check #f imports '() (reverse program)) fine?)))
          ((and (pair? (car forms)) (eq? (caar forms) 'define-library))
           (let ((ok? (check-library (car forms))))
             (next (cdr forms) imports program (and ok? fine?))))
          ((and (null? program) (pair? (car forms)) (eq? (caar forms) 'import))
           (next (cdr forms) (append imports (cdar forms)) program fine?))
          ((and (pair? (car forms)) (eq? (caar forms) 'include))
           (next (append (included (cdar forms)) (cdr forms)) imports program fine?))
          (else (next (cdr forms) imports (cons (car forms) program) fine?)))))
