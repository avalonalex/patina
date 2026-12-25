;;; Three answers are possible, and each has its number for the shell:
;;;   accept   0   every declaration is right;
;;;   reject   1   one is wrong, or the file is not what the format says;
;;;   decline  2   nobody knows: something here is unknown to us, or was too much.
;;; A missing rule must not make a kernel say that a true thing is false.

(define (reject . why) (raise (cons 'reject why)))
(define (decline . why) (raise (cons 'decline why)))

;;;; Lines
;;; A file is a list of lines, and each line is one value in JSON.  An object becomes a list
;;; of pairs (key . value), an array a vector, and true and false are #t and #f.  A number
;;; that is not a natural one becomes the symbol `number`: only what Lean notes beside a term
;;; may have such numbers, and nobody here looks at that.

(define (digit? b) (and (exact-integer? b) (<= 48 b 57)))
(define (value-of-digits cs) (string->number (list->string cs)))        ; characters, all of them digits
;; `string->number` would take 1e3, #x10 and 1/2 as well.
(define (natural-text s)
  (let ((cs (string->list s)))
    (define (all? cs) (or (null? cs) (and (char<=? #\0 (car cs) #\9) (all? (cdr cs)))))
    (if (and (pair? cs) (all? cs) (or (null? (cdr cs)) (not (char=? (car cs) #\0))))
        (value-of-digits cs)
        (reject "not a natural number" s))))

(define (read-line-of port)             ; the next value, or an end-of-file object
  (define (next) (read-u8 port))
  (define (ahead) (peek-u8 port))
  (define (wrong) (reject "not a line of JSON"))
  (define (skip)
    (if (memv (ahead) '(32 9 13)) (begin (next) (skip))))
  (define (expect! b) (if (not (eqv? (next) b)) (wrong)))
  (define (word! s) (string-for-each (lambda (c) (expect! (char->integer c))) s))
  (define (value depth)
    (if (> depth 200) (decline "a line is nested too deeply"))
    (skip)
    (let ((b (ahead)))
      (cond ((eqv? b 123) (next) (object depth))
            ((eqv? b 91) (next) (array depth))
            ((eqv? b 34) (next) (text))
            ((eqv? b 116) (word! "true") #t)
            ((eqv? b 102) (word! "false") #f)
            ((eqv? b 110) (word! "null") 'null)
            (else (number)))))
  (define (object depth)
    (skip)
    (if (eqv? (ahead) 125)
        (begin (next) '())
        (let loop ((found '()) (n 1))
          (skip) (expect! 34)
          (let ((key (string->symbol (text))))
            (if (assq key found) (reject "a key stands there twice" key))
            (if (> n 1000) (decline "an object with more than a thousand keys"))
            (skip) (expect! 58)
            (let ((found (cons (cons key (value (+ depth 1))) found)))
              (skip)
              (case (next)
                ((44) (loop found (+ n 1))) ((125) (reverse found)) (else (wrong))))))))
  (define (array depth)
    (skip)
    (if (eqv? (ahead) 93)
        (begin (next) (vector))
        (let loop ((found '()))
          (let ((found (cons (value (+ depth 1)) found)))
            (skip)
            (case (next)
              ((44) (loop found)) ((93) (list->vector (reverse found))) (else (wrong)))))))
  (define (number)
    (define (digits)                    ; one or more
      (if (not (digit? (ahead))) (wrong))
      (let loop ((cs '()))
        (if (digit? (ahead)) (loop (cons (integer->char (next)) cs)) (reverse cs))))
    (let* ((minus? (and (eqv? (ahead) 45) (next))) (whole (digits)))
      (if (and (pair? (cdr whole)) (char=? (car whole) #\0)) (wrong))
      (let* ((point? (and (eqv? (ahead) 46) (begin (next) (digits))))
             (power? (and (memv (ahead) '(69 101))
                          (begin (next) (if (memv (ahead) '(43 45)) (next)) (digits)))))
        (if (or minus? point? power?) 'number (value-of-digits whole)))))
  (define (text)                        ; after the quotation mark
    (let loop ((cs '()))
      (let ((b (next)))
        (cond ((or (eof-object? b) (< b 32)) (wrong))
              ((= b 34) (list->string (reverse cs)))
              ((= b 92) (loop (cons (escaped) cs)))
              ((< b 128) (loop (cons (integer->char b) cs)))
              (else (loop (cons (long-character b) cs)))))))
  ;; UTF-8 has one way to write each character, and none for half of a pair.
  (define (long-character b)
    (define (more n least so-far)
      (cond ((> n 0)
             (let ((c (next)))
               (if (not (and (exact-integer? c) (<= 128 c 191))) (wrong))
               (more (- n 1) least (+ (* 64 so-far) (- c 128)))))
            ((or (< so-far least) (<= #xD800 so-far #xDFFF) (> so-far #x10FFFF)) (wrong))
            (else (integer->char so-far))))
    (cond ((<= 192 b 223) (more 1 #x80 (- b 192)))
          ((<= 224 b 239) (more 2 #x800 (- b 224)))
          ((<= 240 b 247) (more 3 #x10000 (- b 240)))
          (else (wrong))))
  (define (escaped)
    (let* ((b (next)) (e (and (exact-integer? b) (assv b '((34 . 34) (92 . 92) (47 . 47) (98 . 8) (102 . 12)
                                                           (110 . 10) (114 . 13) (116 . 9))))))
      (cond (e (integer->char (cdr e)))
            ((not (eqv? b 117)) (wrong))
            (else
             (let ((high (four-digits)))
               (cond ((not (<= #xD800 high #xDFFF)) (integer->char high))
                     ((>= high #xDC00) (wrong))
                     (else
                      (expect! 92) (expect! 117)
                      (let ((low (four-digits)))
                        (if (not (<= #xDC00 low #xDFFF)) (wrong))
                        (integer->char (+ #x10000 (* #x400 (- high #xD800)) (- low #xDC00)))))))))))
  (define (four-digits)
    (let loop ((i 0) (n 0))
      (if (= i 4)
          n
          (let* ((b (next)) (b (if (exact-integer? b) b 0)))
            (loop (+ i 1)
                  (+ (* 16 n) (cond ((digit? b) (- b 48)) ((<= 97 b 102) (- b 87)) ((<= 65 b 70) (- b 55))
                                    (else (wrong)))))))))
  (skip)
  (cond ((eof-object? (ahead)) (next))
        ((eqv? (ahead) 10) (next) (read-line-of port))
        (else
         (let ((x (value 0)))
           (skip)
           (if (not (or (eof-object? (ahead)) (eqv? (next) 10))) (wrong))
           x))))

;;;; What a line says

;; The values of these keys, in this order.  A key that is missing is an error in the file.
;; One that we do not know could mean anything.
(define (fields x . keys)
  (if (not (list? x)) (reject "an object is missing" keys))
  (for-each (lambda (e) (if (not (memq (car e) keys)) (decline "an unknown key" (car e)))) x)
  (map (lambda (k) (let ((e (assq k x))) (if e (cdr e) (reject "a key is missing" k)))) keys))
(define (natural x) (if (exact-integer? x) x (reject "not a natural number" x)))
(define (boolean x) (if (boolean? x) x (reject "neither true nor false" x)))
(define (items x) (if (vector? x) (vector->list x) (reject "not an array" x)))
(define (text-of x) (if (string? x) x (reject "not a string" x)))
(define (one-of x known)                ; a word, as a symbol
  (let ((s (string->symbol (text-of x)))) (if (memq s known) s (reject "not one of these" x known))))

;; What later lines call by a number.  The numbers go up one by one.
(define-record-type <table> (make-table what first next things) table?
  (what table-what) (first table-first) (next table-next set-table-next!)
  (things table-things set-table-things!))
(define (new-table what . first)        ; first: what number 0 is, if no line says it
  (let ((v (make-vector 64 #f)))
    (if (pair? first) (vector-set! v 0 (car first)))
    (make-table what (length first) (length first) v)))
(define (table-add! t i x)
  (if (not (eqv? i (table-next t))) (reject "a number that is not the next" (table-what t) i))
  (if (= i (vector-length (table-things t)))
      (let ((v (make-vector (* 2 i) #f)))
        (vector-copy! v 0 (table-things t))
        (set-table-things! t v)))
  (vector-set! (table-things t) i x)
  (set-table-next! t (+ i 1)))
(define (table-get t i)
  (if (< (natural i) (table-next t)) (vector-ref (table-things t) i) (reject "not there yet" (table-what t) i)))

;; In Lean a name is a list of strings and numbers.  Here it is a symbol, the parts with
;; points between them.  Two names must not become one symbol, so a part that could be
;; taken for something else stands between « and », as Lean prints it, and » is doubled.
(define anonymous '|[anonymous]|)       ; the list without parts
(define (longer-name prefix part)
  (string->symbol
   (if (eq? prefix anonymous) part (string-append (symbol->string prefix) "." part))))
(define (part-text s)
  (define (every? ok? cs) (or (null? cs) (and (ok? (car cs)) (every? ok? (cdr cs)))))
  (let ((cs (string->list s)))
    (if (or (every? (lambda (c) (char<=? #\0 c #\9)) cs)
            (string=? s (symbol->string anonymous))
            (not (every? (lambda (c) (not (memv c '(#\. #\« #\»)))) cs)))
        (string-append "«" (apply string-append (map (lambda (c) (if (char=? c #\») "»»" (string c))) cs)) "»")
        s)))

;;;; The file
;;; What the file declares goes to the kernel, one after the other.  What Lean's kernel made
;;; itself, the recursors, stands there too.  Ours makes its own, and the file must agree.

(define (read-lean port)                ; answers the environment
  (define env (make-environment))
  (define names (new-table "name" anonymous))
  (define levels (new-table "level" level-zero))
  (define terms (new-table "term"))
  (define quotient-kinds '())           ; those that have been read

  (define (name i) (table-get names i))
  (define (level i) (table-get levels i))
  (define (term i) (table-get terms i))
  (define (names-in x) (map name (items x)))
  (define (safe! unsafe?) (if (boolean unsafe?) (decline "a declaration that Lean calls unsafe")))

  (define (read-name kind x)
    (case kind
      ((str) (apply (lambda (pre s) (longer-name (name pre) (part-text (text-of s)))) (fields x 'pre 'str)))
      ((num) (apply (lambda (pre i) (longer-name (name pre) (number->string (natural i)))) (fields x 'pre 'i)))
      (else (decline "an unknown kind of name" kind))))

  (define (read-level kind x)
    (define (two make)
      (let ((x (items x)))
        (if (= (length x) 2) (make (level (car x)) (level (cadr x))) (reject "not two levels" x))))
    (case kind
      ((succ) (level-succ (level x)))
      ((max) (two level-max))
      ((imax) (two level-imax))
      ((param) (level-param (name x)))
      (else (decline "an unknown kind of level" kind))))

  (define (read-term kind x)
    (define (binder make)
      (apply (lambda (n type body info)
               (make (name n) (term type) (term body)
                     (if (eq? (one-of info '(default implicit strictImplicit instImplicit)) 'default)
                         'explicit
                         'implicit)))
             (fields x 'name 'type 'body 'binderInfo)))
    (case kind
      ((bvar) (if (> (natural x) 1000000) (decline "a variable that is bound too far outside" x) (mk-bvar x)))
      ((sort) (mk-sort (level x)))
      ((const) (apply (lambda (n us) (mk-const (name n) (map level (items us)))) (fields x 'name 'us)))
      ((app) (apply (lambda (f a) (mk-app (term f) (term a))) (fields x 'fn 'arg)))
      ((lam) (binder mk-lam))
      ((forallE) (binder mk-pi))
      ((letE)
       (apply (lambda (n type value body nondep)
                (boolean nondep)
                (mk-let (name n) (term type) (term value) (term body)))
              (fields x 'name 'type 'value 'body 'nondep)))
      ((proj) (apply (lambda (n i s) (mk-proj (name n) (natural i) (term s))) (fields x 'typeName 'idx 'struct)))
      ((natVal) (mk-lit (natural-text (text-of x))))
      ((mdata) (apply (lambda (t data) (term t)) (fields x 'expr 'data)))    ; a note, and what it is about
      ((strVal) (decline "a string"))
      (else (decline "an unknown kind of term" kind))))

  ;; What the file says about something that the kernel has made.
  (define (agree! what ours theirs)
    (if (not (equal? ours theirs)) (reject "the kernel finds something else" what ours theirs)))
  (define (agree-term! what ours theirs)
    (infer env theirs)
    (if (not (def-eq? env ours theirs)) (reject "the kernel makes another term" what)))
  (define (declared n)
    (or (environment-ref env n) (reject "the kernel makes nothing of this name" n)))

  (define (read-definition x)
    (apply (lambda (n params type value hints safety all)
             (if (not (equal? hints "abbrev"))
                 (if (pair? hints) (natural (car (fields hints 'regular))) (one-of hints '(opaque))))
             (names-in all)
             (if (not (eq? (one-of safety '(safe unsafe partial)) 'safe)) (safe! #t))
             (add-definition! env (name n) (names-in params) (term type) (term value)))
           (fields x 'name 'levelParams 'type 'value 'hints 'safety 'all)))
  (define (read-theorem x)
    (apply (lambda (n params type value all)
             (names-in all)
             (add-theorem! env (name n) (names-in params) (term type) (term value)))
           (fields x 'name 'levelParams 'type 'value 'all)))
  (define (read-opaque x)
    (apply (lambda (n params type value unsafe? all)
             (names-in all)
             (safe! unsafe?)
             (add-opaque! env (name n) (names-in params) (term type) (term value)))
           (fields x 'name 'levelParams 'type 'value 'isUnsafe 'all)))
  (define (read-axiom x)
    (apply (lambda (n params type unsafe?)
             (safe! unsafe?)
             (add-axiom! env (name n) (names-in params) (term type)))
           (fields x 'name 'levelParams 'type 'isUnsafe)))

  ;; Four lines, one after the other, and the kernel knows what they must say.
  (define (read-quotient x)
    (apply (lambda (kind n params type)
             (let ((kind (one-of kind '(type ctor lift ind))))
               (if (memq kind quotient-kinds) (reject "stands there twice" kind))
               (if (null? quotient-kinds) (add-quotient! env))
               (set! quotient-kinds (cons kind quotient-kinds))
               (agree! kind (cdr (assq kind '((type . Quot) (ctor . Quot.mk) (lift . Quot.lift) (ind . Quot.ind))))
                       (name n))
               (let ((d (declared (name n))))
                 (agree! kind (declaration-params d) (names-in params))
                 (agree-term! kind (declaration-type d) (term type)))))
           (fields x 'kind 'name 'levelParams 'type)))

  (define (read-inductive x)
    (apply (lambda (types constructors recursors)
             (if (not (= (length (items types)) 1)) (decline "types that are defined together"))
             (read-type (vector-ref types 0) (items constructors) (items recursors)))
           (fields x 'types 'ctors 'recs)))
  (define (read-type x constructors recursors)
    (apply
     (lambda (n params type nparams nindices all cs nested recursive? unsafe? impredicative? k? projections? eta? large?)
       (define this (name n))
       (define its-params (names-in params))
       (define (claims)
         (let loop ((flags (list impredicative? k? projections? eta? large?))
                    (names '(impredicative K projections eta large-elimination)))
           (cond ((null? flags) '())
                 ((boolean (car flags)) (cons (car names) (loop (cdr flags) (cdr names))))
                 (else (loop (cdr flags) (cdr names))))))
       ;; what the file says of constructor number i, and its type
       (define (constructor x i)
         (apply (lambda (n params type induct index np fields unsafe?)
                  (safe! unsafe?)
                  (agree! 'constructor (list its-params this i nparams)
                          (list (names-in params) (name induct) index np))
                  (cons (cons (name n) (term type)) (natural fields)))
                (fields x 'name 'levelParams 'type 'induct 'cidx 'numParams 'numFields 'isUnsafe)))
       (safe! unsafe?)
       (if (not (eqv? nested 0)) (decline "a type nested in another type" this))
       (if (> (length (items all)) 1) (decline "types that are defined together" this))
       (if (eq? this anonymous) (decline "a type without a name"))
       (agree! 'all (list this) (names-in all))
       (let ((made (let loop ((xs constructors) (i 0))
                     (if (null? xs) '() (let ((c (constructor (car xs) i))) (cons c (loop (cdr xs) (+ i 1))))))))
         (agree! 'constructors (map caar made) (names-in cs))
         (add-inductive! env this its-params nparams (term type) (map car made) (claims))
         (let ((info (declaration-data (declared this))))
           (agree! 'indices (inductive-nindices info) nindices)
           (agree! 'recursive (inductive-recursive? info) (boolean recursive?))
           (for-each (lambda (c)
                       (agree! 'fields (constructor-nfields (declaration-data (declared (caar c)))) (cdr c)))
                     made)
           (if (not (= (length recursors) 1)) (reject "not one recursor" this))
           (read-recursor this (car recursors)))))
     (fields x 'name 'levelParams 'type 'numParams 'numIndices 'all 'ctors 'numNested 'isRec 'isUnsafe
             'isImpredicative 'isK 'hasProjections 'hasEta 'hasLargeElim)))
  (define (read-recursor this x)
    (apply
     (lambda (n params type all nparams nindices nmotives nminors rules k? unsafe?)
       (let* ((ours (inductive-recursor (declaration-data (declared this)))) (d (declared ours))
              (r (declaration-data d)))
         (safe! unsafe?)
         (agree! 'recursor
                 (list ours (declaration-params d) (list this) (recursor-nparams r) (recursor-nindices r)
                       1 (recursor-nminors r) (recursor-k? r))
                 (list (name n) (names-in params) (names-in all) nparams nindices nmotives nminors k?))
         (agree-term! ours (declaration-type d) (term type))
         (let loop ((mine (recursor-rules r)) (theirs (items rules)))
           (if (not (= (length mine) (length theirs))) (reject "not as many rules" ours))
           (if (pair? mine)
               (begin
                 (apply (lambda (c nfields rhs)
                          (agree! 'rule (list (caar mine) (constructor-nfields (declaration-data (declared (caar mine)))))
                                  (list (name c) nfields))
                          (agree-term! (name c) (cdar mine) (term rhs)))
                        (fields (car theirs) 'ctor 'nfields 'rhs))
                 (loop (cdr mine) (cdr theirs)))))))
     (fields x 'name 'levelParams 'type 'all 'numParams 'numIndices 'numMotives 'numMinors 'rules 'k 'isUnsafe)))

  (define (read-header x)
    (let ((version (apply (lambda (exporter lean format) (text-of (car (fields format 'version))))
                          (fields (car (fields x 'meta)) 'exporter 'lean 'format))))
      (if (not (equal? version "3.2.0")) (decline "another version of the format" version))))
  (define (read-entry x table read)     ; {"in": 7, "str": ...}
    (if (not (= (length x) 2)) (reject "not a number and one thing" x))
    (let ((number (car (if (memq (caar x) '(in il ie)) x (cdr x))))
          (thing (if (memq (caar x) '(in il ie)) (cadr x) (car x))))
      (table-add! table (natural (cdr number)) (read (car thing) (cdr thing)))))
  (define (read-line x)
    (if (not (pair? x)) (reject "not an object" x))
    (cond ((assq 'in x) (read-entry x names read-name))
          ((assq 'il x) (read-entry x levels read-level))
          ((assq 'ie x) (read-entry x terms read-term))
          ((not (= (length x) 1)) (reject "more than one thing on a line" (map car x)))
          (else
           (let ((kind (caar x)) (what (cdar x)))
             (if (and (pair? quotient-kinds) (< (length quotient-kinds) 4) (not (eq? kind 'quot)))
                 (decline "something between the parts of the quotients" kind))
             (guard (e ((error-object? e) (refused (subject kind what) e)))
               (case kind
                 ((def) (read-definition what))
                 ((thm) (read-theorem what))
                 ((opaque) (read-opaque what))
                 ((axiom) (read-axiom what))
                 ((inductive) (read-inductive what))
                 ((quot) (read-quotient what))
                 (else (decline "an unknown kind of declaration" kind))))))))
  ;; What is declared here, to tell people.
  (define (subject kind what)
    (let* ((what (if (eq? kind 'inductive) (vector-ref (cdr (assq 'types what)) 0) what)))
      (name (cdr (assq 'name what)))))
  ;; Raise what the kernel says again, as a verdict.  It gives up if a question takes too
  ;; many steps, and that is no no.  What is not from the kernel is a mistake of ours.
  (define (refused subject e)
    (let ((message (error-object-message e)))
      (cond ((not (begins? message "(kernel) ")) (raise e))
            ((begins? message "(kernel) gave up") (decline message subject))
            (else
             (let ((about (error-object-irritants e)))
               (apply reject message (if (memq subject about) about (cons subject about))))))))

  (let ((first (read-line-of port)))
    (if (not (pair? first)) (reject "an empty file"))
    (read-header first))
  (let loop ()
    (let ((x (read-line-of port)))
      (if (not (eof-object? x)) (begin (read-line x) (loop)))))
  (if (memv (length quotient-kinds) '(1 2 3)) (reject "a part of the quotients is missing"))
  env)

;;;; The verdict

(define (begins? s start)
  (and (>= (string-length s) (string-length start))
       (string=? (string-copy s 0 (string-length start)) start)))

;; Read a file from Lean and answer accept, reject or decline.  If it is accepted, say what is
;; in it, and more about the theorems of these names.
(define (check-lean-port port . names)
  (guard (e ((and (pair? e) (memq (car e) '(reject decline))) (say (car e) (cdr e)))
            ((and (error-object? e) (begins? (error-object-message e) "(kernel) "))
             (say 'reject (cons (error-object-message e) (error-object-irritants e)))))  ; not a term
    (let ((env (read-lean port)))
      (if (report env names) 'accept 'decline))))
(define (say verdict why)
  (display (if (eq? verdict 'reject) "Rejected: " "Declined: "))
  (display (car why))
  (for-each (lambda (x) (if (not (term? x)) (begin (display " ") (show-datum x #f)))) (cdr why))
  (newline)
  verdict)

;; The same for a file, and the end of the program with the number of the answer.  If we
;; made a mistake or the host failed, that is no verdict, and the number is 3: a program that
;; ends with an error has the number 1 in many hosts, and here that means no.
(define (check-lean-file file . names)
  (exit
   (guard (e (#t (display "No verdict: ")
                 (if (error-object? e)
                     (begin (display (error-object-message e)) (for-each (lambda (x) (display " ") (write x)) (error-object-irritants e))))
                 (newline)
                 3))
     (cdr (assq (call-with-port (open-binary-input-file file) (lambda (port) (apply check-lean-port port names)))
                '((accept . 0) (reject . 1) (decline . 2)))))))
