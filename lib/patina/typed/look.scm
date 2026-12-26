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
(define never (value none))             ; of what does not return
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
                     (cons 'values (map (lambda (t) (fresh name)) (cdar (parts t)))))))
          (make-result t then else
            (conj (result-after r) (list 'is o t)
                  (if (every? (lambda (f) (or (equal? f yes) (equal? f no))) (list then else)) yes
                      (disj (conj (list 'isnt o 'false) then) (conj (list 'is o 'false) else))))
            o)))))

;;; (look e sc want) is the result of the expression e, where all is known that is in sc.  If want
;;; is a type, the value has to be in it, and this is the one place that looks whether it is.  It
;;; also helps: a lambda learns from it what its parameters are.  If sc is #f, the program never
;;; gets there, and nothing is wrong.
(define (look e sc want)
  (work!)
  (if (not sc) never
      (look-for want e sc
        (lambda ()
          (cond ((symbol? e) (reference e sc))
                ((pair? e) (parameterize ((place e)) (look-inside e sc want)))
                ((null? e) (wrong "() is no expression; the empty list is written '()"))
                (else (constant e want)))))))
(define (look-for want e sc look)   ; the look at e, and then what it gives has to be in want
  (let* ((before complaints) (r (look)))
    (cond ((or (not want) (fits? (result-type r) want)) r)
          ((good? r want (learn r sc)) (as-a want r))
          ((eq? before complaints) (mismatch e r sc want want))
          (else (value want)))))        ; something is wrong in e, and has been said
(define (look-inside e sc want)
  (let ((b (lookup (car e) sc)))
    (cond ((and b (eq? (car b) 'word)) (well-formed! e) ((second b) e sc want))
          ((not (list? e)) (wrong "a call is a list, and this ends with a dot and something else"))
          (else (call e sc want)))))
(define (good? r want sc)               ; sc: where r is there
  (or (not sc) (fits? (result-type r) want)
      (and (result-object r) (has-type? (result-object r) want sc))))
(define (one-value-of e r)              ; the systems do not agree what several values do in a
  (if (one-value? (result-type r)) r    ; variable, an argument or a test
      (wrong (append (told e "is" (result-type r)) '("has to be one value")))))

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
               (else (value (or (definition-line d) (definition-type d)))))))   ; a procedure
      ((standard) (value (second b)))
      ((word) (wrong (list (code x) "is a word of the language, and not a value")))
      ((type) (wrong (list (code x) "is a type, and not a value")))
      (else (wrong (list "I know no type for" (code x)))))))
(define (word? x word sc) (and (eq? x word) (eq? 'word (car (lookup x sc)))))
(define (type-names sc)                 ; for `parse`; a variable can hide a type
  (let ((names (scope-names sc)))
    (map (lambda (b) (cons (car b) (cddr b)))
         (filter (lambda (b) (and (eq? 'type (second b)) (eq? b (assq (car b) names)))) names))))
(define (type-written t names)          ; t: as a program writes it
  (reading-types (lambda () (parse t names)) wrong-in-type))
(define (wrong-in-type message part) (wrong (list message (code part))))
(define (reading-types read k)          ; k gets the message and the part that makes no sense
  (let ((x (call-with-current-continuation
            (lambda (out)
              (with-exception-handler (lambda (x) (out (vector x))) (lambda () (list (read))))))))
    (if (vector? x)
        (k (error-object-message (vector-ref x 0)) (car (error-object-irritants (vector-ref x 0))))
        (car x))))

;;; What is written in a program never changes.  So a vector there is good for every type that its
;;; elements have, as a list is.
(define (constant d want)
  (let ((t (type-of-datum d)))
    (value (if (and want (not (fits? t want)) (constant-in? d want)) want t))))
(define (constant-in? d t)
  (define (each? d m)
    (cond ((and (pair? d) (tagged? m 'pair))
           (and (constant-in? (car d) (second m)) (constant-in? (cdr d) (third m))))
          ((and (vector? d) (tagged? m 'vec))
           (every? (lambda (d) (constant-in? d (second m))) (vector->list d)))
          (else #f)))
  (work!)
  (or (fits? (type-of-datum d) t)
      (and (or (pair? d) (vector? d)) (any? (lambda (m) (each? d m)) (kinds-in t)))))

;;; The value of e does not have to be in want.  After the complaint we go on as if it was.  shown
;;; is want too, but with the names of the type variables that are not known.
(define (mismatch e r sc want shown)
  (let* ((sc (learn r sc)) (o (result-object r)) (t (type-now r sc))
         (rest (unfit t want)) (fact (list 'is o want)))
    (make-again e r sc want)            ; if it can be made for this, the look ends here
    (complain
      (append (told e (if (equal? rest t) "is" "can be") rest)
              (list "has to be" (code (show shown))))
      (hint e t rest want sc))
    (make-result want yes yes (if (and o (assume fact sc)) (conj (result-after r) fact) yes) o)))
(define (told e is t)                   ; how a line begins that says what e has to be
  (if (equal? (show t) e) (list (code e))       ; 7 is 7, and need not be told so
      (list (code e) is (code (show t)) "and")))
(define (unfit t want)                  ; what of t is not in want
  (cond ((fits? t want) none)
        ((tagged? t 'or) (join* (map (lambda (t) (unfit t want)) (cdr t))))
        ((and (tagged? t 'use) (any? (lambda (m) (fits? m want)) (kinds-in t)))
         (join* (filter (lambda (m) (not (fits? m want))) (kinds-in t))))
        (else t)))
(define (hint e t rest want sc)         ; something that helps, for what cannot be seen in the types
  (let ((b (and (symbol? e) (lookup e sc))) (call (place)))
    (cond ((and b (eq? (car b) 'variable) (variable-holds (second b)) (not (none? (meet t want))))
           (list (code e) "is assigned somewhere, so a test does not tell what it is later: give"
                 "the value a name with let, and test that"))
          ((and b (eq? (car b) 'variable) (variable-untyped? (second b)))
           => (lambda (f)               ; its procedure, or #t
                (cons "nobody has said what"
                      (cons (code e)
                            (if (symbol? f) (list "is:" (code f) "needs a type line, such as"
                                                  (code (list ': f '(-> ...))))
                                '("is: say what the procedure takes and gives, with"
                                  "(ann (lambda ...) (-> ...))"))))))
          ((and (pair? e) (or (standard? (car e) 'vector-ref sc) (reads-a-place? (car e) sc))
                (not (none? (meet t want))))
           "each reading can give another value: give this one a name with let, and test that")
          ((and (pair? call) (standard? (car call) 'vector-set! sc) (eq? e (last call)))
           (let ((v (second call)))
             (if (defined-in-program v sc)
                 (list "if it is to hold this too, say so with a type line:"
                       (code (list ': v '(Vectorof ...))))
                 (string-append "if the vector is to hold this too, say so where it is made: "
                                "(ann ... (Vectorof T))"))))
          ((and (eq? want 'void) (not (fits? t 'void)))
           "if nobody needs the value, its type can be Any")
          ((and (tagged? t 'rec 'own) (null? (cddr t)) (tagged? want (car t)))
           (list "nobody has said what this" (code (show t)) "was made for, so nothing can be"
                 "written into it"))
          ((equal? (show rest) (show want))
           '("two types have this name: there are two definitions, or one that means another type"
             "at each call"))
          (else #f))))
(define (standard? x name sc) (and (eq? x name) (eq? 'standard (car (lookup x sc)))))
(define (last l) (if (null? (cdr l)) (car l) (last (cdr l))))
