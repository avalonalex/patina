;;; What a look at an expression finds out: the type of its value; what is so where the value counts
;;; as true, and where it is #f; what is so as soon as there is a value at all; and an object that
;;; is a name for the value, or #f.
(define-record-type result
  (make-result type then else after object) result?
  (type result-type) (then result-then) (else result-else) (after result-after)
  (object result-object))
(define (value t)
  (let ((t (if (larger-than? 10000 t) (roughly t) t)))
    (make-result t (if (fits? t 'false) no yes) (if (none? (meet t 'false)) no yes)
      (if (none? t) no yes) #f)))
;; Which kinds of values are in t, and nothing about what is in them.  Types are made of types, so
;; a short program can make a very large one.  This says less, and it is still true.
(define (roughly t)
  (join* (map (lambda (m)
                (case (tag m)
                  ((text) 'string) ((pair) '(pair any any)) ((vec) 'vector)
                  ((rec) (list 'rec (second m))) ((fn both param) 'procedure)
                  ((many) (cons 'many (map (lambda (t) 'any) (cdr m))))
                  ((var own use void other any) 'any) (else m)))
              (kinds-in t))))
;; Of what does not return, and of what the program never gets to.  Careful: of several arguments
;; the one that never returns may be the last, and then the others have been computed.
(define never (value none))
(define (never? r) (none? (result-type r)))
(define (named-by o t)                   ; of a value of the type t, when o is a name for it
  (make-result t (list 'isnt o 'false) (list 'is o 'false) (list 'is o t) o))
(define (value-of o sc)                 ; of what has a name
  (make-result (type-of o sc) (list 'isnt o 'false) (list 'is o 'false) yes o))
(define (named-sum t s r)               ; r, but it is a number that is known as the sum s
  (make-result t (result-then r) (result-else r) (result-after r) (sum->object s)))
(set-object-of-variable!                ; if it is never assigned.  A type can mention it then
 (lambda (b)
   (and (eq? 'variable (second b)) (not (variable-holds (third b))) (not (variable-text (third b)))
        (or (variable-object (third b)) (variable-in-types (third b))
            (let ((o (fresh (car b)))) (set-variable-in-types! (third b) o) o)))))
(define (as-a t r)                      ; what is known of its size stays known
  (define u (result-type r))
  (make-result (if (and (tagged? u 'such) (not (tagged? t 'such)) (measures-of t))
                   (make-such (second u) t (fourth u))
                   t) (result-then r) (result-else r) (result-after r) (result-object r)))
(define (also f r)                      ; f is so as well, as soon as there is a value
  (make-result (result-type r) (result-then r) (result-else r) (conj f (result-after r))
               (result-object r)))
(define (learn r sc) (assume (result-after r) sc))
(define (with-object name r)            ; the same, but its value has a name
  (let ((t (result-type r)) (then (result-then r)) (else (result-else r)))
    (if (or (result-object r) (never? r)) r
        (let ((o (if (one-value? t) (fresh name)
                     (cons 'values
                           (map (lambda (t) (fresh name))
                                (any? (lambda (m) (and (tagged? m 'many) (cdr m))) (parts t)))))))
          (make-result t then else
            (conj (result-after r) (list 'is o t)
                  (if (every? (lambda (f) (or (equal? f yes) (equal? f no))) (list then else)) yes
                      (disj (conj (list 'isnt o 'false) then) (conj (list 'is o 'false) else))))
            o)))))

;;; (look e sc want) is the result of the expression e, where all is known that is in sc.  If want
;;; is a type and the value may be outside of it, that is a complaint.  It also helps: a lambda
;;; learns from want what its parameters are.  If sc is #f, the program never gets there, and
;;; nothing is wrong.
(define (look e sc want)
  (work!)
  (if (not sc) never
      (look-for want e sc
        (lambda ()
          (cond ((symbol? e) (reference e sc want))
                ((pair? e) (parameterize ((place e)) (look-inside e sc want)))
                (else (constant e want)))))))
(define (look-for want e sc thunk)      ; the thunk looks at e, and what e gives has to be in want
  (let* ((before complaints) (r (thunk)) (less (no-more-than r want)))
    (cond ((or (not want) (fits? (result-type r) want)) less)
          ((good? r want (learn r sc)) (as-a want less))
          ((and (conditional? want) (one-value? (result-type r)) (not (result-object r))
                (let ((r (with-object e r))) (good? r want (learn r sc))))
           (as-a want r))               ; what a yes or a no says is about a value with a name
          ((and (symbol? e) (as-a-lambda? e r want sc)) (as-a want r))
          ((eq? before complaints) (mismatch e r sc want want))
          (else (value want)))))        ; something is wrong in e, and has been said
;; For a call of `<` more is known than its type says.  So `<` is also what (lambda (a b) (< a b)) is.
(define (as-a-lambda? e r want sc)
  (define fs (append-map (lambda (m) (if (tagged? m 'both) (cdr m) (list m))) (kinds-in want)))
  (define (good-for? f)
    (or (good? r f sc)
        (and (tagged? f 'fn) (not (fn-rest f))
             (let ((xs (map (lambda (i) (string->symbol (string-append "argument " (number->string i))))
                            (numbers-below (length (fn-params f))))))
               (attempt (lambda () (look-at-lambda (list 'lambda xs (cons e xs)) sc f)))))))
  (and (tagged? (or (lookup e sc) 'none) 'standard) (pair? fs) (every? good-for? fs)))
;; Who says that 5 is a Real, says that nobody has to know more.
(define (no-more-than r want)
  (if (and want (tagged? (result-object r) 'sum) (null? (terms-of (cdr (result-object r)))))
      (make-result (result-type r) (result-then r) (result-else r) (result-after r) #f)
      r))
(define (look-inside e sc want)
  (let ((b (lookup (car e) sc)))
    (cond ((and b (eq? (car b) 'word)) ((second b) e sc want))
          (else (call e sc want)))))
(define (good? r want sc)               ; sc: with all that is known once there is a value
  (if meaning-of (read-meanings!))
  (or (not sc) (fits-here? (result-type r) want sc)
      (and (result-object r) (has-type? (result-object r) want sc))))
;; For what runs in an order that nobody knows, as the arguments of a call: (each e sc) for each e.
;; None of them can rely on what another one shows.  But after a complaint the next ones are looked
;; at as if it was right, because one mistake should give one complaint: in (cons (car l) (cdr l))
;; one test is missing, and not two.
(define (side-by-side each es sc)
  (let next ((es es) (sc sc))
    (if (null? es) '()
        (let* ((before complaints) (r (each (car es) sc)))
          (cons r (next (cdr es) (if r (after-mistake before r sc) sc)))))))
(define (after-mistake before r sc)     ; before: the complaints before the look that gave r
  (if (eq? before complaints) sc (or (learn r sc) sc)))
(define (one-value-of e r)              ; the systems do not agree what several values do in a
  (if (one-value? (result-type r)) r    ; variable, an argument or a test
      (wrong (append (told e (result-type r) (result-type r)) '("has to be one value")))))

;;; Names.  An entry is (variable v form), see cells.scm; (standard type rule), a standard
;;; procedure; (word look), a word of the language; or (type n meaning), see notation.scm.  What
;;; comes from other typed forms is a `standard` one, too, if it is a procedure, and other values
;;; are (object o).  A procedure without a type line has no type, and what is wanted says what it will
;;; be given, see texts.scm.
(define (lookup x sc) (cond ((assq x (scope-names sc)) => cdr) (else #f)))
(define (reference x sc want)
  (let ((b (lookup x sc)))
    (case (and b (car b))
      ((variable)
       (let* ((v (second b)) (d (variable-definition v)) (kept? (and d (use! x d))))
         (cond ((variable-holds v) => value)
               ((variable-text v)
                (parameterize ((only-kept (if kept? x (only-kept)))) (mentioned v d sc want)))
               ((variable-object v) => (lambda (o) (value-of o sc)))
               ((and d (definition-line d)) => value)   ; a procedure
               ((nothing-runs?) (wrong (list (code x) "has no value yet")))     ; so what is asked can wait
               (else (as-a none (value 'any))))))       ; there is a complaint about its value
      ((standard) (value (second b)))
      ((object) (value-of (second b) sc))
      ((type) (wrong (list (code x) "is a type, and not a value")))
      (else
       (let ((later? (memq x standard-procedures-for-later)))
         (unknown! x (if later? "yet" "- it is no variable here")
                   (list (if later? "say" "if it comes from a library, say") "what it takes and"
                         "gives:" (code (list 'believe x '(-> ...))))))))))
(define (unknown! x . more)             ; more: what to say if nothing better is known
  (let ((line (about-unknown x)))
    (if line (wrong (list "I do not know" (code x)) line)
        (wrong (list "I do not know" (code x) (first more)) (second more)))))
(define (type-written t sc)             ; t: as a program writes it
  (not-too-large! t)
  (reading-types (lambda () (parameterize ((reading-scope sc)) (parse t (scope-names sc))))
                 wrong-in-type))
(define (not-too-large! t) (if (larger-than? 1000 t) (wrong "this type is too large")))
(define (wrong-in-type message parts)
  (wrong (list message (code (car parts)))
         (and (symbol? (car parts)) (about-unknown (car parts)))))
(define (reading-types read k)          ; k gets the message and a list: the part that makes no
                                        ; sense, and the definition in which it stands, if it does
  (let ((x (call-with-current-continuation
            (lambda (out)
              (with-exception-handler (lambda (x) (out (vector x))) (lambda () (list (read))))))))
    (if (and (vector? x)
             (not (and (error-object? (vector-ref x 0)) (pair? (error-object-irritants (vector-ref x 0))))))
        (raise (vector-ref x 0)))       ; that is no complaint about the type
    (if (vector? x)
        (k (error-object-message (vector-ref x 0)) (error-object-irritants (vector-ref x 0)))
        (car x))))

;;; What is written in a program never changes.  So a vector there is good for every type that its
;;; elements have, as a list is.
(define (constant d want)
  (let ((t (type-of-datum d)))
    (cond ((whole? d) (named-sum t (fixed d) (value t)))
          (else
           (let ((t (if (and want (not (fits? t want)) (constant-in? d want)) want t)))
             (value (cond ((and (vector? d) (tagged? t 'vec))
                           (of-size 'vector-length (vector-length d) t))
                          ((eq? t 'bytes) (of-size 'bytevector-length (bytevector-length d) t))
                          ((and (list? d) (not (length-by-type t))) (of-size 'length (length d) t))
                          (else t))))))))
(define (of-size size n t)              ; the values in t of which the size is n
  (let ((x (fresh 'x))) (make-such x t (compare '= (just (list size x)) (fixed n)))))
(define (constant-in? d t)              ; part by part
  (define (in? m)
    (cond ((eq? m 'any) #t)
          ((tagged? m 'such) (and (constant-in? d (third m)) (so-for-constant? m d)))
          ((pair? d) (and (tagged? m 'pair) (constant-in? (car d) (second m))
                          (constant-in? (cdr d) (third m))))
          ((tagged? m 'vec)
           (every? (lambda (d) (constant-in? d (second m))) (vector->list d)))
          (else (eq? m 'vector))))
  (work!)
  (if (or (pair? d) (vector? d)) (any? in? (all-members t))
      (or (fits? (type-of-datum d) t)
          (any? (lambda (m) (and (tagged? m 'such) (in? m))) (all-members t)))))
(define constants-here (make-parameter '()))    ; ((o . datum) ...), as the type of a long list does not say it
(define (so-for-constant? m d)          ; the condition of (such x A P)
  (let* ((o (fresh 'constant)) (facts (list 'is o (type-of-datum d))))
    (define (of size n) (compare '= (just (list size o)) (fixed n)))
    (parameterize ((constants-here (cons (cons o d) (constants-here))))
      (prove (condition-of m o)
             (assume (cond ((vector? d) (conj facts (of 'vector-length (vector-length d))))
                           ((bytevector? d) (conj facts (of 'bytevector-length (bytevector-length d))))
                           ((list? d) (conj facts (of 'length (length d))))
                           (else facts))
                     nothing-known)))))

;;; The value of e can be outside of want.  After the complaint we go on as if it was in there.  If
;;; what is known of it says the opposite, it has no name any more, and this way has `failed`.
;;; shown is want too, but with the names of the type variables that are not known.
(define (mismatch e r sc want shown)
  (if (nobody-gets-here? sc) never
      (mismatch-here e r sc want shown)))
(define (mismatch-here e r sc want shown)
  (let* ((sc (learn r sc)) (o (result-object r)) (now (type-now r sc))
         (t (if (fits? (plain (result-type r)) (without-conditions want)) (result-type r) now))
         ;; a condition is worth a word only where the rest is right
         (kind-of (if (fits? (without-conditions t) (without-conditions want)) (lambda (t) t)
                      without-conditions))
         (rest (unfit t want)) (fact (list 'is o want))
         (named (with-object e r)) (known (and sc (list? complaints) (learn named sc)))
         (missing (and known (gap (list 'is (result-object named) want) known))))
    (make-again e r sc want)            ; if it can be made for this, the look ends here
    (if (not (and (eq? t 'any) (said-in? e)))   ; then nobody knows what this would be without
        (complain                               ; the first mistake
          (if (and missing (conditional? want))
           (list "I cannot see that" (test-in-words missing sc))
           (append (if (and (tagged? t 'fn 'both) (none? (meet 'procedure want)))
                      (list (code e) "is a procedure and")      ; which one says nothing here
                      (told e (kind-of rest) (kind-of t)))
                  (list "has to be"
                        (if (and (tagged? t 'many) (eq? 'any shown)) "one value"
                            (code (show (in-words (kind-of shown) sc)))))))
          (or (nobody-has-said-it e t want sc) (and missing (why-not-read missing))
              (and missing (example-against missing known))
              (hint e r (without-conditions t) (without-conditions rest)
                    (without-conditions (if (none? want) shown want)) sc))))
    (cond ((and o (assume fact sc)) (make-result want yes yes (conj (result-after r) fact) o))
          ((or o (none? (meet t want))) (also failed (as-a want (value 'any))))
          (else (as-a want (value 'any))))))
(define (conditional? t) (any? (lambda (m) (tagged? m 'such)) (all-members t)))
(define (without-conditions t) (join* (map plain (parts t))))
;; Types and facts for a complaint.  A value that has a name in the program is called by it.
(define (in-program sc)                 ; ((object . one with that name) ...)
  (append-map (lambda (b)
                (let ((o (and (eq? 'variable (second b)) (variable-object (third b)))))
                  (if (integer? o) (list (cons o (fresh (car b)))) '())))
              (scope-names sc)))
(define (in-words t sc) (if sc (with-objects-in-type (in-program sc) t) t))
(define (test-in-words f sc)
  (code (let ((l (written-tests (list (with-objects (in-program sc) f)))))
          (if (null? (cdr l)) (car l) (cons 'and l)))))
(define (example-against f sc)          ; a hint: numbers for which f is not so; or #f
  (let ((e (numbers-against f sc)) (names (in-program sc)))
    (and (pair? e)
         (cons "it is not so if"
               (let next ((e e))
                 (let ((b (code (list '= (written-object (second (with-objects names (list 'is (car (car e)) 'any))))
                                      (cdr (car e))))))
                   (if (null? (cdr e)) (list b) (cons b (cons "and" (next (cdr e)))))))))))
(define (said-in? e)                    ; is there a complaint about e, or a part of it?
  (and (pair? e) (list? complaints)
       (or (any? (lambda (c) (or (eq? e (complaint-place c)) (memq e (complaint-calls c)))) complaints)
           (said-in? (car e)) (said-in? (cdr e)))))
(define (told e rest t)                 ; how a line begins that says what e has to be: it is a t,
  (let ((others (minus 'any t)))        ; and rest is what does not fit
    (cond ((equal? (show rest) e) (list (code e)))      ; 7 is 7, and need not be told so
          ((and (< 6 (length (parts rest))) (equal? t (minus 'any others)))
           (list (code e) "can be anything but" (code (show others)) "and"))
          (else (list (code e) (if (equal? rest t) "is" "can be") (code (show rest)) "and")))))
(define (unfit t want)                  ; what of t is not in want
  (cond ((fits? t want) none)
        ((tagged? t 'or) (join* (map (lambda (t) (unfit t want)) (cdr t))))
        ((and (tagged? t 'use) (any? (lambda (m) (fits? m want)) (kinds-in t)))
         (join* (filter (lambda (m) (not (fits? m want))) (kinds-in t))))
        (else t)))
;; Is e a form that begins with one of these words?  Here each name means the same everywhere, see
;; expand.scm.
(define (form-of? e . words) (and (pair? e) (memq (car e) words)))
(define (standard? x name sc) (and (eq? x name) (eq? 'standard (car (lookup x sc)))))
(define (last l) (if (null? (cdr l)) (car l) (last (cdr l))))
