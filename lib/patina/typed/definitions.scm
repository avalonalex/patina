;;; Definitions: those of a program, and those at the start of a body.
;;;
;;; Everything runs from top to bottom.  A name is known in the whole program or body, but it has no
;;; value before its definition has run.  And when the definition of a procedure runs, nothing of
;;; what is inside does.  So a procedure is looked at when it can be called for the first time, with
;;; what is known then: when something runs that mentions it, or that can call another one that
;;; does.  All that it mentions has to have a value by then.  To put it into a list that gets a
;;; name is no call yet.  Then it can be called when something runs that mentions this name.

;;; An item is a form of a program or a body, and it knows its number.  The kinds are `expression`,
;;; `value`, `procedure`, `values` (of define-values), `record`, `type` and `line`, a type line.
(define-record-type item
  (new-item kind form names expression number) item?
  (kind item-kind) (form item-form) (names item-names) (expression item-expression)
  (number item-number set-item-number!))
(define (make-item kind form names expression) (new-item kind form names expression 0))
(define (kind? . kinds) (lambda (i) (memq (item-kind i) kinds)))
(define (items-of forms sc)
  (append-map
   (lambda (f)
     (define (is? word) (and (pair? f) (word? (car f) word sc)))
     (define (one kind names e) (list (make-item kind f names e)))
     (define (of-value x e)
       (define (makes? e word) (and (pair? e) (word? (car e) word sc)))
       (define (plain e)
         (one (if (or (makes? e 'lambda) (makes? e 'case-lambda)) 'procedure 'value) (list x) e))
       (if (makes? e 'ann)              ; the same as a type line
           (begin (well-formed! e) (append (one 'line (list x) (third e)) (plain (second e))))
           (plain e)))
     (parameterize ((place f))
       (if (any? is? '(define define-values define-record-type define-type :)) (well-formed! f))
       (cond ((and (is? 'begin) (list? f)) (items-of (cdr f) sc))
             ((is? ':) (one 'line (list (second f)) (third f)))
             ((is? 'define-type) (one 'type '() #f))
             ((is? 'define-record-type) (one 'record (record-names f) #f))
             ((is? 'define-values) (one 'values (names-of (second f)) (third f)))
             ((not (is? 'define)) (one 'expression '() f))
             ((symbol? (second f)) (of-value (second f) (third f)))
             ((word? 'lambda 'lambda sc)
              (of-value (car (second f)) (cons 'lambda (cons (cdr (second f)) (cddr f)))))
             (else (wrong "this stands for a lambda, and lambda is something else here")))))
   forms))

;;; A body.  If it has definitions, they come first.
(define (body forms sc want)
  (if (not sc) never                    ; the program does not get there
      (let ((items (items-of forms sc)))
        (if (or (ends-empty? forms sc) (not ((kind? 'expression) (last items))))
            (wrong "a body ends with an expression"))
        (check-order! items)
        (if (every? (kind? 'expression) items)  ; as for most, and this is faster
            (sequence (map item-expression items) sc want)
            (begin (check-names! items sc) (look-at-block items sc want #f))))))
;; Is there a (begin) at the end, with nothing in it?  Gauche passes over it, so that the value is
;; that of the expression before it.  In Patina and chibi nobody knows what comes out then.
(define (ends-empty? forms sc)
  (let ((f (last forms)))
    (and (list? f) (pair? f) (word? (car f) 'begin sc)
         (or (null? (cdr f)) (ends-empty? (cdr f) sc)))))
(define (check-order! items)
  (let next ((l items) (before 'line))
    (if (pair? l)
        (let ((kind (item-kind (car l))))
          (parameterize ((place (item-form (car l))))
            (cond ((memq kind '(type record))
                   (wrong "this stands at the top of a program, and not in a body"))
                  ((and (eq? before 'expression) (not (eq? kind 'expression)))
                   (wrong '("in a body the definitions come first: put this and what comes after"
                            "it into (let () ...)")))))
          (next (cdr l) kind)))))

;;; What is known of a program or a body while we go through it, and of a name that it defines.
;;; This is the way from a name to all that is known of it: the scope has an entry (variable v form)
;;; for it.  v is a variable, see cells.scm, and knows its definition.  The definition knows its
;;; item, and the block where that stands.  And the item has the form.
(define-record-type block
  (make-block top? now keeps scope called said again) block?
  (top? block-top?)                     ; is it a program?
  (now block-now set-block-now!)        ; the item that runs now, or #f when all have run
  (keeps block-keeps set-block-keeps!)  ; the places in it that only put things into its value
  (scope block-scope set-block-scope!)  ; what is known when it begins
  (called block-called set-block-called!)       ; procedures with a type line that can be called by
                                        ; now: they are looked at when this item has run
  (said block-said set-block-said!)     ; what is wrong in procedures without a type line
  (again block-again set-block-again!)) ; a variable that turned out to be assigned, but has a type
                                        ; line.  Then the look can go on to the end, and one more is
                                        ; enough for all variables of this kind
(define-record-type definition
  (make-definition item block line type rule state inside) definition?
  (item definition-item) (block definition-block)
  (line definition-line)                ; the type that somebody has said, or #f
  (type definition-type set-definition-type!)   ; or the one that a procedure turned out to have
  (rule definition-rule)                ; for reading a field, as for a standard procedure
  (state definition-state set-definition-state!)        ; `waiting`: a procedure that nobody has
                                        ; looked at; `broken`: do not use it, there is a complaint;
                                        ; or #f, as for most
  (inside definition-inside set-definition-inside!))    ; definitions of what is in its value
(define (look-at-block items sc want top?)
  (let* ((forms (filter (lambda (i) (not ((kind? 'line 'type) i))) items))
         (entries                       ; for the scope
          (append-map (lambda (i)
                        (map (lambda (x)
                               (list x 'variable (new-variable x (item-form i) #f) (item-form i)))
                             (item-names i)))
                      forms))
         (vs (map third entries)) (sc (with-names (append entries (scope-names sc)) sc)))
    (define (new-block)                 ; for each round.  What the variables have learned stays
      (let ((b (make-block top? #f '() sc '() '() #f))
            (types (types-of-lines (filter (kind? 'line) items) sc top?)))
        (for-each define-variable! vs (append-map (lambda (i) (definitions-of i b types)) forms))
        b))
    (let number ((l items) (n 1))
      (if (pair? l) (begin (set-item-number! (car l) n) (number (cdr l) (+ n 1)))))
    (settled vs (lambda () (run-items forms (new-block) want)))))
(define (can-be-assigned! x d)          ; if it cannot be, that is a complaint
  (if ((kind? 'record) (definition-item d))
      (wrong (list (code x) "belongs to a record type, and cannot be assigned")))
  (if (and (block-top? (definition-block d)) (not (definition-line d)))
      (parameterize ((whose (whose-item (definition-item d)))
                     (place (item-form (definition-item d))))
        (wrong (list (code x) "is assigned somewhere, and so it needs a type line here:"
                     (code (list ': x '...)))))))
(define (types-of-lines lines sc top?)  ; ((name . type) ...), and #f for a type that is wrong
  (map-in-order
   (lambda (i)
     (parameterize ((place (item-form i)) (whose (if top? (whose-item i) (whose))))
       (define (type) (type-written (item-expression i) sc))
       (cons (car (item-names i)) (if top? (catch type (lambda (c) (report c) #f)) (type)))))
   lines))
(define (definitions-of i b types)
  (define (wrong-line? x) (let ((line (assq x types))) (and line (not (cdr line)))))
  (if (and ((kind? 'record) i) (not (wrong-line? (car (item-names i)))))
      (map (lambda (p) (make-definition i b (first p) #f (second p) #f '()))
           (record-procedures (item-form i) types (block-scope b)))
      (map (lambda (x)
             (let ((line (assq x types)))
               (make-definition i b (and line (cdr line)) #f #f
                                (cond ((or ((kind? 'record) i) (wrong-line? x)) 'broken)
                                      (((kind? 'procedure) i) 'waiting) (else #f))
                                '())))
           (item-names i))))
;; A variable that is assigned holds what its type line says.  If it has none, then it is no
;; procedure that could wait: its value is needed to know what it holds.
(define (define-variable! v d)
  (set-variable-definition! v d)
  (if (variable-holds v)
      (cond ((definition-line d) => (lambda (t) (set-variable-holds! v t)))
            ((eq? 'waiting (definition-state d)) (set-definition-state! d #f)))))
(define (check-names! items sc)
  (define words (map car (filter (lambda (b) (eq? 'word (second b))) (scope-names sc))))
  (define (check x others problem) (if (memq x others) (wrong (list (code x) problem))))
  (define (types i)                     ; the name of a type or record type is a name too
    (if ((kind? 'type 'record) i)
        (let ((head (second (item-form i)))) (list (if (pair? head) (car head) head)))
        '()))
  (define (each kinds f)                ; what f gives for one is there for the next
    (fold (lambda (i names) (parameterize ((place (item-form i))) (f i names))) '()
          (filter (apply kind? kinds) items)))
  (define defined (append-map item-names (filter (lambda (i) (not ((kind? 'line) i))) items)))
  (each '(value procedure values record type)
        (lambda (i names)
          (let ((new (append (types i) (item-names i))))
            (different! new)
            (for-each (lambda (x)
                        (check x names "is defined twice")
                        (check x words "is a word of the language, and cannot be defined"))
                      new)
            (append new names))))
  (each '(line)
        (lambda (i names)
          (let ((x (car (item-names i))))
            (check x names "has a type line already")
            (if (not (memq x defined))
                (wrong (list (code x) "has a type line and no definition here")
                       (and (eq? 'variable (car (or (lookup x sc) '(#f))))
                            (list "a parameter gets its type in the type line of the procedure,"
                                  "and a variable of a let with ann:"
                                  (code (list 'let (list (list x '(ann ... type))) '...))))))
            (cons x names)))))

;;; From top to bottom.  The answer is the result of the last item.
(define (run-items items b want)
  (define (finish r)
    (for-each report (reverse (block-said b)))
    (if (block-again b) (once-more (block-again b)))
    r)
  (let next ((l items))
    (if (null? l) (finish (value 'void))
        (let* ((i (car l)) (last? (null? (cdr l))) (sc (block-scope b)))
          (set-block-now! b i)
          (let ((r (alone b i (lambda () (run-item i b (and last? want))))))
            (look-at-called! b)
            (let ((after (learn r sc)))
              (if after (set-block-scope! b after))
              (cond (last? (look-at-the-rest! b items) (finish r))
                    ((not (block-top? b))
                     (if after (also (result-after r) (next (cdr l))) (finish r)))
                    ((or after (pair? complaints)) (next (cdr l)))      ; after a mistake we go on
                    (else (parameterize ((place (item-form i)))
                            (complain "what comes after this is never reached"))
                          (finish r)))))))))
(define (variable-of x b) (second (lookup x (block-scope b))))
(define (definition-of x b) (variable-definition (variable-of x b)))
(define (run-item i b want)
  (let ((sc (block-scope b)) (e (item-expression i)))
    (set-block-keeps! b (if ((kind? 'value) i) (cons (item-form i) (keeps e sc)) '()))
    ;; a complaint about the value of a body names the whole body, as if there were no definitions
    (parameterize ((place (if (and ((kind? 'expression) i) (not (block-top? b))) (place)
                              (item-form i))))
      (case (item-kind i)
        ((expression) (look e sc want))
        ((value) (run-definition i b))
        ((procedure)                    ; nothing happens now, if it can wait
         (if (definition-state (definition-of (car (item-names i)) b)) (value 'void)
             (run-definition i b)))
        ((values)
         (let* ((r (with-object 'value (look e sc #f)))
                (rs (map-in-order
                     (lambda (p) (gets (car p) (also (result-after r) (cdr p)) b))
                     (map cons (item-names i) (taken-apart (second (item-form i)) r e)))))
           (also (apply conj (map result-after rs)) (value 'void))))
        (else (value 'void))))))        ; a record type
(define (run-definition i b)
  (let* ((x (car (item-names i))) (e (item-expression i)) (sc (block-scope b))
         (v (variable-of x b)) (line (definition-line (variable-definition v)))
         (r (one-value-of e (look e sc (or line (contents-wanted v))))))
    (if (not (or line (block-top? b))) (note-new-vector! v e r sc))
    (gets x r b)))
(define (gets x r b)                    ; the variable x gets the value of r
  (let* ((v (variable-of x b)) (line (definition-line (variable-definition v)))
         (sc (learn r (block-scope b)))
         (r (with-object x (cond ((not line) r) ((good? r line sc) (as-a line r))
                                 (else (mismatch x r sc line line))))))   ; of define-values
    (if line (set-variable-object! v (result-object r)) (give-value! v r))
    r))
(define (keeps e sc)                    ; the calls in e that only put things into its value
  (define (puts-into? . names) (any? (lambda (name) (standard? (car e) name sc)) names))
  (cond ((not (and (pair? e) (list? e))) '())
        ((word? (car e) 'quasiquote sc) (list e))
        ((or (puts-into? 'cons 'list 'vector 'append) (makes-record? (car e) sc))
         (cons e (append-map (lambda (e) (keeps e sc)) (cdr e))))
        (else '())))

;;; Somebody mentions the name x, that is defined by d, and so needs its value.
(define (use! x d)
  (let* ((b (definition-block d)) (now (block-now b)) (n (item-number (definition-item d))))
    (cond ((and now (>= n (item-number now))) (too-early x (item-form now)))
          ((and (block-top? b) (< (car (whose)) n)
                (or (assq x standard-procedures) (memq x standard-procedures-for-later)))
           (wrong (list "the systems do not agree what" (code x) "is here, because it is defined"
                        "further down: give that another name"))))
    (if (and now (memq (place) (block-keeps b)))
        (begin
          (keep! d (definition-of (car (item-names now)) b))
          (if (not (definition-line d)) (parameterize ((only-kept x)) (look-at-it! d))))
        (called! d))
    (if (eq? 'broken (definition-state d)) (wrong))))   ; no words: there is a complaint already
(define only-kept (make-parameter #f))  ; a procedure that is not called, but its type is needed
(define (too-early x running)
  (define (inside? form) (or (eq? form (place)) (any-part? inside? form)))
  (define (any-part? p form) (and (pair? form) (or (p (car form)) (p (cdr form)))))
  (define (in-a-lambda? form)
    (or (and (pair? form) (memq (car form) '(lambda case-lambda)) (inside? form))
        (any-part? in-a-lambda? form)))
  (wrong (if (inside? running) (list (code x) "has no value yet when" (code running) "runs")
             (list (code running) "can get here, and then" (code x) "has no value yet"))
         (cond ((only-kept) (list (code (only-kept)) "needs a type line: then this is looked at"
                                  "later, when it can be called"))
               ((in-a-lambda? running)
                (list "if the lambda around this is for later, define it for itself, with a type"
                      "line, and put its name here"))
               (else #f))))
(define (keep! d in) (set-definition-inside! in (cons d (definition-inside in))))
(define (called! d)                     ; it can be called now, and so can all that is in its value
  (let ((ds (definition-inside d)))
    (set-definition-inside! d '())
    (for-each called! ds)
    (look-at-it! d)))
(define (look-at-it! d)
  (if (eq? 'waiting (definition-state d))
      (if (definition-line d) (look-later-at! d) (look-now-at! d))))
(define (look-later-at! d)
  (let ((b (definition-block d)))
    (set-definition-state! d #f)
    (set-block-called! b (cons d (block-called b)))))
(define (look-at-called! b)
  (let ((ds (reverse (block-called b))))
    (set-block-called! b '())
    (for-each (lambda (d)
                (alone b (definition-item d)
                       (lambda ()
                         (look-at-procedure (definition-item d) (block-scope b)
                                            (definition-line d)))))
              ds)
    (if (pair? ds) (look-at-called! b))))
(define (look-at-the-rest! b items)     ; nobody has called these yet, but now everything is there
  (set-block-now! b #f)
  (for-each (lambda (i)
              (for-each (lambda (x)
                          (look-at-it! (definition-of x b)))
                        (item-names i)))
            items)
  (look-at-called! b))

;; For complaints: the name of the procedure that has this clause, (formals form ...), if it has one
;; and no type line.
(define (name-of-clause c)
  (any? (lambda (d)
          (let* ((i (definition-item d)) (e (item-expression i)))
            (and (or (eq? c (cdr e)) (memq c (cdr e))) (car (item-names i)))))
        (looking-at)))
(define (look-at-procedure i sc want)
  (parameterize ((place (item-form i)))
    (if (and want (or (eq? want 'void) (none? (meet want 'procedure))))
        (wrong (list "this is a procedure, and its type line says" (code (show want)))
               (list "say there what it takes and gives:"
                     (code (list ': (car (item-names i)) (list '-> '... (show want)))))))
    (look-for want (car (item-names i)) sc
              (lambda () (look-inside (item-expression i) sc want)))))
;; Without a type line, somebody has to look at it to know its type.  This happens in the middle of
;; something else, that perhaps is only tried.  What is wrong here is said in any case.
(define looking-at (make-parameter '()))        ; those that we are in the middle of
(define (look-now-at! d)
  (let* ((i (definition-item d)) (b (definition-block d)) (top? (block-top? b)) (said '()))
    (define (look-at-it)                ; the result, or #f if something has ended the look
      (parameterize ((looking-at (cons d (looking-at))) (exactly? #f)
                     (whose (if top? (whose-item i) (whose))))
        (let ((r (catch (lambda () (look-at-procedure i (block-scope b) #f))
                        (lambda (c) (report c) #f))))
          (set! said (most-important complaints))
          r)))
    (if (memq d (looking-at))
        (wrong (list (code (car (item-names i))) "can call itself, so it" needs-a-line
                     (code (list ': (car (item-names i)) '(-> ...))))))
    (let ((r (with-complaints '() look-at-it)))
      (if r (set-definition-type! d (result-type r)))
      (set-block-said! b (append said (block-said b)))
      (set-definition-state! d (if (and top? (pair? said)) 'broken #f)))))
;; If it needs a type line, then this is all to be said.  The rest may only come from that.
(define (most-important cs)
  (define (needs-one? c)
    (any? (lambda (line) (and (pair? line) (memq needs-a-line line))) (complaint-lines c)))
  (or (any? (lambda (c) (and (needs-one? c) (list c))) (reverse cs)) cs))

;; At the top each item is looked at for itself.  If something is wrong, then what has no type line
;; is broken, and the program goes on.
(define (whose-item i)
  (cons (item-number i) (and (pair? (item-names i)) (car (item-names i)))))
(define (alone b i thunk)
  (if (not (block-top? b)) (thunk)
      (let* ((before complaints)
             (r (parameterize ((whose (whose-item i)) (place (item-form i)))
                  (begin-work!)
                  (catch thunk (lambda (c) (report c) (value 'any))))))
        (begin-work!)                   ; if this has taken too long, then only this
        (if (not (eq? before complaints))
            (for-each (lambda (x)
                        (let ((d (definition-of x b)))
                          (if (not (definition-line d)) (set-definition-state! d 'broken))))
                      (item-names i)))
        r)))
