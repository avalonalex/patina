;;; Definitions: those of a program, and those at the start of a body.
;;;
;;; Everything runs from top to bottom.  A name is known in the whole program or body, but it has no
;;; value before its definition has run.  And when the definition of a procedure runs, nothing of
;;; what is inside does.  So a procedure is looked at when it can be called for the first time, with
;;; what is known then: when something runs that mentions it, or that can call another one that
;;; does.  All that it mentions has to have a value by then.  To put it into a list that gets a
;;; name is no call yet.  Then it can be called when something runs that mentions this name.

;;; An item is a form of a program or a body, and it knows its number.  The kinds are `expression`,
;;; `value`, `procedure`, `values` (of define-values), `record`, `type`, `belief` and `line`, a type
;;; line.
(define-record-type item
  (new-item kind form names expression number again line) item?
  (kind item-kind) (form item-form) (names item-names)
  (expression item-expression set-item-expression!)     ; #f for a procedure that is only believed, or a lemma
  (number item-number set-item-number!)
  (again item-again set-item-again!)    ; can it run again?  See kept.scm
  (line item-line set-item-line!))      ; of a procedure: the item of its type line, if that is only
                                        ; what it is checked against, and all others believe more
(define (make-item kind form names expression) (new-item kind form names expression 0 #f #f))
(define (kind? . kinds) (lambda (i) (memq (item-kind i) kinds)))
(define (items-of forms)
  (append-map
   (lambda (f)
     (define (one kind names e) (list (make-item kind f names e)))
     (define (of-value x e)
       (define (plain e)
         (one (if (form-of? e 'lambda 'case-lambda) 'procedure 'value) (list x) e))
       (if (form-of? e 'ann)            ; the same as a type line
           (append (one 'line (list x) (third e)) (plain (second e)))
           (plain e)))
     (cond ((and (form-of? f 'begin) (pair? (cdr f)) (null? (cddr f)) (not (pair? (second f))))
            (one 'expression '() (second f)))   ; its place is that of the begin
           ((form-of? f 'begin) (items-of (cdr f)))
           ((form-of? f ':) (one 'line (list (second f)) (third f)))
           ((form-of? f 'define-type) (one 'type '() #f))
           ((form-of? f 'believe) (one 'belief (list (second f)) (third f)))
           ((form-of? f 'define-lemma)
            (append (one 'line (list (second f)) (third f)) (one 'procedure (list (second f)) #f)))
           ((form-of? f 'define-record-type) (one 'record (record-names f) #f))
           ((form-of? f 'define-values) (one 'values (names-of (second f)) (third f)))
           ((not (form-of? f 'define)) (one 'expression '() f))
           ((symbol? (second f)) (of-value (second f) (third f)))
           (else (of-value (car (second f)) (cons 'lambda (cons (cdr (second f)) (cddr f)))))))
   forms))

;;; A body.
(define (body forms sc want)
  (if (not sc) never                    ; the program does not get there
      (let ((items (items-of forms)))
        (if (every? (kind? 'expression) items)  ; as for most, and this is faster
            (sequence (map item-expression items) sc want)
            (begin (check-lines! items sc) (look-at-block items sc want #f))))))
;; Each type line belongs to one definition.
(define (check-lines! items sc)
  (define defined (append-map item-names
                              (filter (lambda (i) (not ((kind? 'line 'belief) i))) items)))
  (fold (lambda (i names)
          (let ((x (car (item-names i))))
            (parameterize ((place (item-form i)))
              (if (memq x names) (wrong (list (code x) "has a type line already")))
              (if (not (memq x defined))
                  (wrong (list (code x) "has a type line and no definition here")
                         (and (eq? 'variable (car (or (lookup x sc) '(#f))))
                              (list "a parameter gets its type in the type line of the procedure,"
                                    "and a variable of a let with ann:"
                                    (code (list 'let (list (list x '(ann ... type))) '...)))))))
            (cons x names)))
        '() (filter (kind? 'line) items)))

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
  (make-definition item block line type rule state inside mentioned?) definition?
  (item definition-item) (block definition-block)
  (line definition-line)                ; the type that somebody has said, or #f
  (type definition-type set-definition-type!)   ; or the one that a procedure turned out to have
  (rule definition-rule)                ; for reading a field, as for a standard procedure, or if a
                                        ; program computes the type
  (state definition-state set-definition-state!)        ; `waiting`: a procedure that nobody has
                                        ; looked at; `believed`: nobody will; `broken`: do not use it;
                                        ; there is a complaint; or #f, as for most
  (inside definition-inside set-definition-inside!)     ; definitions of what is in its value
  (mentioned? definition-mentioned? set-definition-mentioned!))         ; does somebody need it?
(define (look-at-block items sc want top?)
  (let* ((forms (filter (lambda (i) (not ((kind? 'line 'type 'belief) i))) items))
         (entries                       ; for the scope
          (append-map (lambda (i)
                        (map (lambda (x)
                               (list x 'variable (new-variable x (item-form i) #f) (item-form i)))
                             (item-names i)))
                      forms))
         (vs (map third entries)) (sc (with-names (append entries (scope-names sc)) sc)))
    (define (new-block)                 ; for each round.  What the variables have learned stays, but
      (for-each (lambda (v) (set-variable-object! v #f)) vs)    ; not which value they had
      (let ((b (make-block top? #f '() sc '() '() #f))
            (types (types-of-lines (filter (kind? 'line) items) sc top?)))
        (for-each (lambda (v d) (define-variable! v d sc))
                  vs (append-map (lambda (i) (definitions-of i b types)) forms))
        (if top? (set-home-scope! home-now (scope-names sc)))
        b))
    (if (not top?) (mark-in-a-body! items sc))
    (for-each (lambda (e v)
                (if (and (any? (lambda (i) (and (memq (car e) (item-names i)) (gets-another-value? i))) forms)
                         (not (variable-holds v)))
                    (set-variable-holds! v none)))
              entries vs)
    (if top? (set-home-names! home-now (scope-names sc)))
    (let number ((l items) (n 1))
      (if (pair? l) (begin (set-item-number! (car l) n) (number (cdr l) (+ n 1)))))
    (let ((r (settled vs (lambda () (run-items forms (new-block) want))))) (if top? sc r))))
(define (can-be-assigned! x d)          ; if it cannot be, that is a complaint
  (if ((kind? 'record) (definition-item d))
      (wrong (list (code x) "belongs to a record type, and cannot be assigned")))
  (if (assq (definition-rule d) computed-rules)
      (wrong (list (code x) "has a type that a rule computes, and what is assigned here is another procedure")))
  (if (and (block-top? (definition-block d)) (not (definition-line d)))
      (parameterize ((whose (whose-item (definition-item d)))
                     (place (item-form (definition-item d))))
        (wrong (list (code x) "is assigned somewhere, and so it needs a type line here:"
                     (code (list ': x '...)))))))
(define (types-of-lines lines sc top?)  ; ((name . type) ...), and #f for a type that is wrong
  (map-in-order
   (lambda (i)
     (parameterize ((place (item-form i)) (whose (if top? (whose-item i) (whose))))
       (define (type)
         (if (form-of? (item-form i) 'define-lemma) (type-of-lemma (item-form i))
             (type-written (item-expression i) sc)))
       (cons (car (item-names i)) (if top? (catch type (lambda (c) (report c) #f)) (type)))))
   lines))
(define (definitions-of i b types)
  (define (wrong-line? x) (let ((line (assq x types))) (and line (not (cdr line)))))
  (if (and ((kind? 'record) i) (not (wrong-line? (car (item-names i)))))
      (map (lambda (p) (make-definition i b (first p) #f (second p) #f '() #f))
           (record-procedures (item-form i) types (block-scope b)))
      (map (lambda (x)
             (let ((line (assq x types)))
               (make-definition i b (and line (cdr line)) #f
                                (and line (cdr line) (computed-by x (cdr line) (block-scope b)))
                                (cond ((or ((kind? 'record) i) (wrong-line? x)) 'broken)
                                      ((not ((kind? 'procedure) i)) #f)
                                      ((item-expression i) 'waiting) (else 'believed))
                                '() #f)))
           (item-names i))))
;; A variable that is assigned holds what its type line says.  If it has none, then it is no
;; procedure that could wait: its value is needed to know what it holds.
(define (define-variable! v d sc)
  (let ((i (definition-item d)) (line (definition-line d)))
    (set-variable-definition! v d)
    (set-variable-text! v
      (and ((kind? 'procedure) i) (item-expression i) (not line) (not (variable-holds v))
           (parameterize ((whose (if (block-top? (definition-block d)) (whose-item i) (whose))))
             (make-text (car (item-names i)) (item-expression i) sc))))
    (if (and (variable-text v) (not (block-top? (definition-block d))))
        (look-in-the-end! (variable-text v) (lambda () (look-for-anything d))))
    (if (variable-holds v)
        (cond (line (set-variable-holds! v line))
              ((eq? 'waiting (definition-state d)) (set-definition-state! d #f))))))

;;; From top to bottom.  The answer is the result of the last item.
(define (run-items items b want)
  (define (finish r)
    (set-block-now! b #f)
    (for-each report (reverse (block-said b)))
    (if (block-again b) (once-more (block-again b)))
    r)
  (let next ((l items))
    (if (null? l) (finish (value 'void))
        (let* ((i (car l)) (last? (null? (cdr l))) (sc (block-scope b)))
          (set-block-now! b i)
          (others-can-call! b items i)
          (let ((r (alone b i (lambda () (run-item i b (and last? want))))))
            (look-at-called! b)
            (let ((after (learn r sc)))
              (if (and after            ; after a mistake we go on, and nothing is out of reach then
                       (not (and (block-top? b) (pair? complaints) (nobody-gets-here? after))))
                  (set-block-scope! b after))
              (cond (last? (look-at-the-rest! b items) (finish r))
                    ((not (block-top? b))
                     (if after (also (result-after r) (next (cdr l))) (finish r)))
                    ((or after (pair? complaints)) (next (cdr l)))
                    (else (parameterize ((place (item-form i)))
                            (complain "what comes after this is never reached"))
                          (finish r)))))))))
(define (variable-of x b) (second (lookup x (block-scope b))))
(define (definition-of x b) (variable-definition (variable-of x b)))
;; At a prompt a form can define something again that code of other forms uses.  Whatever runs then can
;; get to that code, and from there to the new procedure.  So this one needs all that is in it by then.
(define called-by-others? (lambda (x) #f))      ; see `accepted`
(define (others-can-call! b items i)
  (define (called-now! j x)
    (define late (and (not (definition-line (definition-of x b)))       ; without a line it is not looked at
                      (any? (lambda (k) (and (>= (item-number k) (item-number i)) k)) (needed-by j items))))
    (if late (parameterize ((place (item-form j)) (whose (whose-item j)))
               (complain (list (code (item-form i)) "can get here, and then" (list-of-names (item-names late))
                               "has no value yet"))))
    (called! (definition-of x b)))
  (if (and (block-top? b) (not (quiet? (item-expression i) (block-scope b))))
      (for-each (lambda (j)
                  (if ((kind? 'procedure 'value 'values) j)
                      (for-each (lambda (x) (if (called-by-others? x) (called-now! j x))) (item-names j))))
                (first-ones items (- (length items) (length (memq i items)))))))
;; The number of the first item of the program that can call something of others, or #f.
(define first-that-runs #f)
(define (quiet? e sc)                   ; this one cannot
  (or (not (pair? e)) (form-of? e 'quote 'lambda 'case-lambda)
      (and (list? e)
           (or (makes-record? (car e) sc)
               (any? (lambda (name) (standard? (car e) name sc))
                     '(cons list vector append make-vector make-string string-append + - * /)))
           (every? (lambda (e) (quiet? e sc)) (cdr e)))))
(define (run-item i b want)
  (let ((sc (block-scope b)) (e (item-expression i)))
    (if (and (block-top? b) (not (quiet? e sc)))
        (set! first-that-runs (min (item-number i) (or first-that-runs (item-number i)))))
    (if (item-again i) (parameterize ((place (item-form i))) (look-at-the-mark! i b)))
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
         (t (and (symbol? e) (not line) (not (variable-holds v)) (text-named e sc))))
    (if t                               ; another name for a procedure without a type line
        (begin (must-be-there! e sc) (set-variable-text! v t) (value 'void))
        (let ((r (one-value-of e (look e sc (or line (contents-wanted v))))))
          (if (not (or line (block-top? b))) (note-new-vector! v e r sc))
          (gets x r b)))))
(define (gets x r b)                    ; the variable x gets the value of r
  (let* ((v (variable-of x b)) (line (definition-line (variable-definition v)))
         (sc (learn r (block-scope b)))
         (r (with-object x (cond ((not line) r) ((good? r line sc) (as-a line r))
                                 (else (mismatch x r sc line line)))))    ; of define-values
         (o (variable-in-types v))
         (r (if (and o (result-object r)) (also (same-value o (result-object r) (result-type r)) r) r)))
    (if line (set-variable-object! v (result-object r)) (give-value! v r))
    (if (and (block-top? b) (result-object r))  ; for other typed forms
        (set-definition-type! (variable-definition v) (result-type r)))
    r))
(define (keeps e sc)                    ; the calls in e that only put things into its value
  (define (puts-into? . names) (any? (lambda (name) (standard? (car e) name sc)) names))
  (cond ((not (and (pair? e) (list? e))) '())
        ((form-of? e 'quasiquote) (list e))
        ((or (puts-into? 'cons 'list 'vector 'append) (makes-record? (car e) sc))
         (cons e (append-map (lambda (e) (keeps e sc)) (cdr e))))
        (else '())))

;;; Somebody mentions the name x, that is defined by d, and so needs its value.  Or it is only put
;;; into something that is not used yet, and then the answer is #t.
(define (use! x d) (if (nothing-runs?) #f (use-it! x d)))
(define (use-it! x d)
  (let* ((b (definition-block d)) (now (block-now b)) (n (item-number (definition-item d)))
         (kept? (and now (memq (place) (block-keeps b)))))
    (set-definition-mentioned! d #t)
    (cond ((and now (>= n (item-number now))) (too-early x (item-form now)))
          ((and (block-top? b) (< (car (whose)) n)
                (or (assq x standard-procedures) (memq x standard-procedures-for-later)))
           (wrong (list "the systems do not agree what" (code x) "is here, because it is defined"
                        "further down: give that another name"))))
    (if kept? (keep! d (definition-of (car (item-names now)) b)) (called! d))
    (if (eq? 'broken (definition-state d)) (wrong))     ; no words: there is a complaint already
    kept?))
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
(define (look-at-it! d)                 ; later, when this item has run
  (if (and (definition-line d) (eq? 'waiting (definition-state d)))
      (let ((b (definition-block d)))
        (set-definition-state! d #f)
        (set-block-called! b (cons d (block-called b))))))
(define (look-at-called! b)
  (let ((ds (reverse (block-called b))))
    (set-block-called! b '())
    (for-each (lambda (d)
                (alone b (definition-item d)
                       (lambda ()
                         (look-at-procedure (definition-item d) (block-scope b)
                                            (line-to-check (definition-item d) (definition-line d) (block-scope b))))))
              ds)
    (if (pair? ds) (look-at-called! b))))
(define (line-to-check i line sc)
  (let ((i (item-line i)))
    (if i (parameterize ((place (item-form i))) (type-written (item-expression i) sc)) line)))
(define (look-at-the-rest! b items)     ; nobody has called these yet, but now everything is there
  (set-block-now! b #f)
  (for-each (lambda (i)
              (for-each (lambda (x)
                          (look-at-it! (definition-of x b)))
                        (item-names i)))
            items)
  (look-at-called! b)
  (if (block-top? b) (look-at-the-unread! b items)))
;; Procedures without a type line.  If nobody has read one yet, then nobody in the program calls it.
;; First come those that no other item mentions: they can call the others.  And of the rest others
;; may want to know a type, if there is one that is good for everything.
(define (look-at-the-unread! b items)
  (define ds (map (lambda (i) (definition-of (car (item-names i)) b))
                  (filter (kind? 'procedure) items)))
  (define (waits? d) (and (not (definition-line d)) (eq? 'waiting (definition-state d))))
  (define (name d) (car (item-names (definition-item d))))
  (define (unread? d) (and (waits? d) (not (read? (variable-text (variable-of (name d) b))))))
  (define (nobody-mentions? d)
    (not (any? (lambda (i) (and (not (eq? i (definition-item d))) (mentions? (name d) (item-form i))))
               items)))
  (define (look-at-those-that! p) (for-each (lambda (d) (if (p d) (look-now-at! d))) ds))
  (look-at-those-that! (lambda (d) (and (unread? d) (nobody-mentions? d))))
  (look-at-those-that! unread?)
  (look-at-the-inner-ones!)
  (look-at-called! b)
  (if (pair? libraries)                 ; this is a typed form, so there can be others
      (separately                       ; for all of them together, as each reads those that it calls
       (lambda ()
         (define watched watching?)
         (define said (block-said b))
         (set! work (- work-limit 20000))
         (set! watching? #f)
         (for-each (lambda (d)
                     (let ((r (and (waits? d)
                                   (quietly (lambda () (look-for-anything d))
                                            (lambda (r fine?) (and fine? r))))))
                       (if r (set-definition-type! d (result-type r)))))
                   ds)
         (set-block-said! b said)
         (set! watching? watched)))))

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
      (let ((r (catch (lambda () (if-there-is-time (lambda () (look-for-anything d))))
                      (lambda (c) (report c) #f))))
        (set! said (most-important complaints))
        r))
    (define late? (all-work-done?))
    (if (memq d (looking-at))
        (needs-a-line-as-it-calls-itself (car (item-names i))))
    (let ((r (with-complaints '() (if top? (lambda () (separately look-at-it)) look-at-it))))
      ;; what is broken has no type, as an extra look for other forms can lose what is said here
      (if (and r (not (and top? (pair? said)))) (set-definition-type! d (result-type r)))
      (if (not (and late? (pair? (block-said b)))) (set-block-said! b (append said (block-said b))))
      (set-definition-state! d (if (and top? (pair? said)) 'broken #f)))))
(define (look-for-anything d)           ; that it may be given
  (let* ((i (definition-item d)) (b (definition-block d)) (top? (block-top? b)))
    (parameterize ((looking-at (cons d (looking-at))) (exactly? #f)
                   (active '()) (readings '())
                   (whose (if top? (whose-item i) (whose))))
      (look-at-procedure i (block-scope b) #f))))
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
  (define (look)                        ; it is enough to say this once
    (if (and (all-work-done?) (pair? complaints)) (value 'any) (if-there-is-time thunk)))
  (if (not (block-top? b)) (thunk)
      (let* ((before complaints)
             (r (parameterize ((whose (whose-item i)) (place (item-form i)))
                  (begin-work!)
                  (catch look (lambda (c) (report c) (value 'any))))))
        (begin-work!)                   ; if this has taken too long, then only this
        (if (not (eq? before complaints))
            (for-each (lambda (x)
                        (let ((d (definition-of x b)))
                          (if (not (definition-line d)) (set-definition-state! d 'broken))))
                      (item-names i)))
        r)))
