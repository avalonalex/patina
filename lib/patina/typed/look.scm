;;; What a look at an expression finds out: the type of its value; what is so where the value counts
;;; as true, and where it is #f; what is so as soon as there is a value at all; and an object that
;;; is a name for the value, or #f.
(define-record-type result
  (make-result type then else after object) result?
  (type result-type) (then result-then) (else result-else) (after result-after)
  (object result-object))
(define (value t)
  (let ((t (if (larger-than? 5000 t) (roughly t) t)))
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
(define (value-of o sc)                 ; of what has a name
  (make-result (type-of o sc) (list 'isnt o 'false) (list 'is o 'false) yes o))
(define (as-a t r)
  (make-result t (result-then r) (result-else r) (result-after r) (result-object r)))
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
          (cond ((symbol? e) (reference e sc))
                ((pair? e) (parameterize ((place e)) (look-inside e sc want)))
                ((null? e) (wrong "() is no expression; the empty list is written '()"))
                (else (constant e want)))))))
(define (look-for want e sc thunk)      ; the thunk looks at e, and what e gives has to be in want
  (let* ((before complaints) (r (thunk)))
    (cond ((or (not want) (fits? (result-type r) want)) r)
          ((good? r want (learn r sc)) (as-a want r))
          ((eq? before complaints) (mismatch e r sc want want))
          (else (value want)))))        ; something is wrong in e, and has been said
(define (look-inside e sc want)
  (let ((b (lookup (car e) sc)))
    (cond ((and b (eq? (car b) 'word)) (well-formed! e) ((second b) e sc want))
          ((not (list? e)) (wrong "a call is a list, and this ends with a dot and something else"))
          (else (call e sc want)))))
(define (good? r want sc)               ; sc: with all that is known once there is a value
  (or (not sc) (fits? (result-type r) want)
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
;;; procedure; (word look), a word of the language; or (type n meaning), as `parse` wants it.
(define (lookup x sc) (cond ((assq x (scope-names sc)) => cdr) (else #f)))
(define (reference x sc)
  (let ((b (lookup x sc)))
    (case (and b (car b))
      ((variable)
       (let* ((v (second b)) (d (variable-definition v)))
         (if d (use! x d))
         (cond ((variable-holds v) => value)
               ((variable-object v) => (lambda (o) (value-of o sc)))
               ((and d (or (definition-line d) (definition-type d))) => value)  ; a procedure
               (else (as-a none (value 'any))))))       ; there is a complaint about its value
      ((standard) (value (second b)))
      ((word) (wrong (list (code x) "is a word of the language, and not a value")))
      ((type) (wrong (list (code x) "is a type, and not a value")))
      (else (wrong (list "I do not know" (code x) "- it is no variable here, and of the standard"
                         "procedures I know only some")
                   (list "if it is one of them, say what it takes and gives:"
                         (code (list 'trust x '(-> ...)))))))))
(define (word? x word sc) (and (eq? x word) (eq? 'word (car (lookup x sc)))))
(define (type-names sc)                 ; for `parse`; a variable can hide a type
  (let ((names (scope-names sc)))
    (map (lambda (b) (cons (car b) (cddr b)))
         (filter (lambda (b) (and (eq? 'type (second b)) (eq? b (assq (car b) names)))) names))))
(define (type-written t names)          ; t: as a program writes it
  (if (larger-than? 2000 t) (wrong "this type is too large"))
  (reading-types (lambda () (parse t names)) wrong-in-type))
(define (wrong-in-type message parts) (wrong (list message (code (car parts)))))
(define (reading-types read k)          ; k gets the message and a list: the part that makes no
                                        ; sense, and the definition in which it stands, if it does
  (let ((x (call-with-current-continuation
            (lambda (out)
              (with-exception-handler (lambda (x) (out (vector x))) (lambda () (list (read))))))))
    (if (vector? x)
        (k (error-object-message (vector-ref x 0)) (error-object-irritants (vector-ref x 0)))
        (car x))))

;;; What is written in a program never changes.  So a vector there is good for every type that its
;;; elements have, as a list is.
(define (constant d want)
  (let ((t (type-of-datum d)))
    (value (if (and want (not (fits? t want)) (constant-in? d want)) want t))))
(define (constant-in? d t)              ; part by part
  (define (in? m)
    (cond ((eq? m 'any) #t)
          ((pair? d) (and (tagged? m 'pair) (constant-in? (car d) (second m))
                          (constant-in? (cdr d) (third m))))
          ((tagged? m 'vec)
           (every? (lambda (d) (constant-in? d (second m))) (vector->list d)))
          (else (eq? m 'vector))))
  (work!)
  (if (or (pair? d) (vector? d)) (any? in? (kinds-in t)) (fits? (type-of-datum d) t)))

;;; The value of e can be outside of want.  After the complaint we go on as if it was in there.  If
;;; what is known of it says the opposite, it has no name any more, and this way has `failed`.
;;; shown is want too, but with the names of the type variables that are not known.
(define (mismatch e r sc want shown)
  (let* ((sc (learn r sc)) (o (result-object r)) (t (type-now r sc))
         (rest (unfit t want)) (fact (list 'is o want)))
    (make-again e r sc want)            ; if it can be made for this, the look ends here
    (if (not (and (eq? t 'any) (said-in? e)))   ; then nobody knows what this would be without
        (complain                               ; the first mistake
          (append (if (and (tagged? t 'fn 'both) (none? (meet 'procedure want)))
                      (list (code e) "is a procedure and")      ; which one says nothing here
                      (told e rest t))
                  (list "has to be" (code (show shown))))
          (hint e r t rest want sc)))
    (cond ((and o (assume fact sc)) (make-result want yes yes (conj (result-after r) fact) o))
          ((or o (none? (meet t want))) (also failed (as-a want (value 'any))))
          (else (as-a want (value 'any))))))
(define (said-in? e)                    ; is there a complaint about e, or a part of it?
  (and (pair? e) (list? complaints)
       (or (any? (lambda (c) (eq? e (complaint-place c))) complaints)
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
(define (standard? x name sc) (and (eq? x name) (eq? 'standard (car (lookup x sc)))))
(define (last l) (if (null? (cdr l)) (car l) (last (cdr l))))
