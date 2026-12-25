;;; Programs.
(define-record-type outcome             ; of a check
  (make-outcome complaints scope before procedures believed trusted tests) outcome?
  (complaints outcome-complaints)  ; ((name . complaint) ...): name is that of the definition, or #f
  (scope outcome-scope)                 ; with everything that is defined
  (before outcome-before)               ; the same, as it was before the last expression
  (procedures outcome-procedures) (believed outcome-believed) (trusted outcome-trusted)
  (tests outcome-tests))                ; the program's tests whose answers something relies on
;; the entries in replaceable are of names that can be defined again
(define (check-in start replaceable forms)
  (let ((complaints '()) (end start) (before-end start) (procedures '()) (believed 0) (tests '()))
    (define (try x thunk otherwise)     ; look at one definition, or expression
      (define (itself? id)              ; that a test relies on itself does not count
        (let ((b (and x (assq x (scope-names end)))))
          (and b (eq? (second b) 'procedure) (eqv? id (cdddr b)))))
      (define outer tests-used)
      (set! collected '()) (set! tests-used '()) (start-work!)
      (let ((r (catch thunk (lambda (c) (set! collected (list c)) otherwise))))
        (set! complaints (append (map (lambda (c) (cons x c)) collected) complaints)) (start-work!)
        (set! tests (with-these (filter (lambda (id) (not (itself? id))) tests-used) tests))
        (set! tests-used outer)
        r))
    (set-state! (list '() '() '() #f '() 1 '() '() '() '() #f '() 0)) (set! trusted '())
    (set! originals '()) (set! tests-used '()) (set! names-of-program (map car (scope-names start)))
    (try #f
      (lambda ()
        (define all (begin (not-endless! forms) (without-hidden forms start)))
        (items all start
          (lambda (items sc)
            (for-each
             (lambda (m)
               (if (from-template? (second m))
                 (wrong (second m)
                   '("a macro has written this name, and the systems do not agree what it is then:"
                     "give the name to that macro"))))
             (kind-of-items 'macro items))
            (note-assignments! all sc)
            (let next ((is items) (before '()))
              (define (used-before! x)
                (let ((b (lookup x sc)))
                  (if (and b (memq (car b) '(special syntax))
                           (any? (lambda (i) (in-item? (named? x sc) i sc)) before))
                      (wrong x '("further up this is a word of the language, or a macro:"
                                 "give the new one another name")))))
              (if (pair? is)
                  (begin
                    (for-each used-before!
                              (append (defined-names (car is)) (defined-types (car is))))
                    (next (cdr is) (cons (car is) before)))))
            (let ((names (append-map defined-names items)))
                 (set! names-of-program (append names names-of-program))
                 (for-each
               (lambda (i)
                 (if (and (eq? (car i) 'value) (assigned? (second i) all sc)
                          (not (type-line-of (second i) items)))
                     (wrong (second i)
                            "a variable of the whole program that is assigned needs a type line")))
               items)
              (set! believed (length (kind-of-items 'believed items)))
              (for-each (lambda (x) (keep-old-value x start replaceable))
                        (append (map second (kind-of-items 'macro items))
                                (append-map defined-types items)))
              (declare items all sc
                (lambda (sc ps)
                  (set! procedures ps) (set! end sc)
                  (for-each (lambda (x)
                              (keep-old-type x (find? (lambda (p) (eq? x (procedure-name p))) ps)
                                             start replaceable))
                            names)
                  (run-items items all ps sc #f try
                             (lambda (sc r before)
                               (set! end sc) (set! before-end before)
                               ;; one that takes nothing can be read as if somebody called it
                               (for-each
                                 (lambda (p)
                                   (let ((x (procedure-name p)))
                                     (if (and (unread? p) (any? takes-nothing? (procedure-texts p)))
                                         (try x (lambda () (type-it (list x) sc #f)) #f))))
                                 ps)))))))))
      #f)
    (make-outcome (without-repetition (with-words (reverse complaints)))
                  end before-end procedures believed trusted tests)))
;; A complaint without words is about a name whose definition has been complained of.  If nothing
;; else is there, that one was lost, and this must not look as if all was well.
(define (with-words cs)
  (let ((said (filter (lambda (c) (pair? (complaint-lines (cdr c)))) cs)))
    (if (or (null? cs) (pair? said)) said
        (let ((c (cdar cs)))
          (list (cons (caar cs)
                      (make-complaint (complaint-places c) (complaint-readings c)
                                      (complaint-expression c)
                                      '("this relies on something that has a mistake"))))))))
(define (not-endless! forms)            ; data can hold itself: '#0=(1 . #0#)
  (let loop ((todo (list forms)) (left 1000000))
    (cond ((null? todo))
          ((< left 0)
           (wrong 'program "this text is endless, or far too long: is there a ring in it?"))
          ((pair? (car todo))
           (loop (cons (caar todo) (cons (cdar todo) (cdr todo))) (- left 1)))
          ((vector? (car todo))
           (loop (append (vector->list (car todo)) (cdr todo))
                 (- left 1 (vector-length (car todo)))))
          (else (loop (cdr todo) left)))))
(define (from-template? x)              ; the name x
  (and (alias? x) (or (pair? (macro-rules (alias-macro x))) (from-template? (alias-name x)))))
;; procedures that have no type line, and that nobody calls: nothing is known of them
(define (unread? p)
  (and (not (procedure-type p))
       (every? (lambda (t) (not (text-read? (text-of t)))) (procedure-texts p))))
(define (takes-nothing? t) (null? (text-formals (text-of t))))
(define (not-read o) (map procedure-name (filter unread? (outcome-procedures o))))

;; To see how a loop is understood: what is guessed of its variables, round by round.
(define watching? #f)
(define (watch-loops! yes?) (set! watching? yes?))
(define (show-round formals round sc)   ; sc: with the types of the variables, without the facts
  (define (say . things) (for-each (lambda (x) (display x (current-error-port))) things))
  (say "round " (+ 1 (round-number round)) ": ")
  (say-separated "; " (lambda (p) (say (first p) " is ") (write (second p) (current-error-port)))
                 (map (lambda (x t) (list x (show t))) formals (round-types round)))
  (let* ((news (filter (lambda (f) (not (prove f sc))) (round-facts round)))
         (sums (append-map (lambda (f) (append-map (lambda (l) l) (cases-of f))) news))
         (facts (paired (needed-only (fold (lambda (s l) (if (member s l) l (cons s l))) '() sums)
                                     (if sc (scope-sums sc) '())))))
    (for-each (lambda (f) (say "; ") (write (show-fact f) (current-error-port))) facts))
  (newline (current-error-port)))
(define (say-separated between say l)
  (if (pair? l)
      (begin (say (car l))
             (for-each (lambda (x) (display between (current-error-port)) (say x)) (cdr l)))))

;; check-forms adds to one program, which is only looked at and never run.
(define program #f)                     ; the scope with everything that has been checked
(define unused-basics #f)               ; its entries for standard names that nothing relies on yet
(define (forget-program!)
  (set! program (with-names (basic-names) empty-scope)) (set! unused-basics (scope-names program))
  (set! assigned-somewhere '()) (set! expansions '()))
(define (check-program forms)
  (if (not program) (forget-program!))
  (let ((o (check-in program unused-basics forms)))
    ;; what is refused does not run, so it defines nothing
    (if (null? (outcome-complaints o))
        (let* ((written (all-names forms '())) (now (scope-names (outcome-scope o)))
               (used? (lambda (b) (and (memq (car b) written) (eq? b (assq (car b) now))))))
          (set! program (outcome-scope o)) (relied-on-tests! o)
          (set! unused-basics (filter (lambda (b) (not (used? b))) unused-basics))))
    o))
(define (all-names x names)             ; these names, and those in x
  (cond ((pair? x) (all-names (cdr x) (all-names (car x) names)))
        ((vector? x) (all-names (vector->list x) names))
        ((or (not (identifier? x)) (memq x names)) names)
        (else (cons x names))))
(define relied-on-tests '())            ; their numbers
(define (relied-on-tests! o)
  (set! relied-on-tests (with-these (outcome-tests o) relied-on-tests)))
(define (defined-names i)               ; those that stand for values
  (case (car i)
    ((value procedure) (list (second i))) ((believed proved) (list (second i)))
    ((values) (flatten (second i))) ((together) (map car (second i)))
    ((record) (cons (car (maker-of (cdr i)))
                    (cons (fourth i) (append-map cdr (fields-of (cdr i))))))
    (else '())))
(define (defined-types i)
  (case (car i)
    ((type) (list (if (pair? (second i)) (car (second i)) (second i))))
    ((record) (list (second i)))
    (else '())))
;; What was checked before relies on what x was then.
(define (keep-old-type x p sc replaceable)
  (let ((old (assq x (scope-names sc))))
    (if (and old (not (memq old replaceable)))
        (keep-old-entry x (cdr old) (and p (procedure-type p))))))
(define (keep-old-entry place old type)       ; type: of the new one, #f without a type line
  (cond ((not (and (eq? (car old) 'procedure) (not (text-type? (second old)))))
         (wrong place was-something-else))
        ((memv (cddr old) relied-on-tests)
         (wrong place '("this was checked before, and other code relies on what it answers;"
                        "give the new one another name")))
        ((not (and type (sub type (second old) empty-scope '() #f)))
         (wrong place '("this was checked before with another type,"
                        "and other code may rely on that")))))
(define was-something-else
  '("this was checked before, and other code may rely on what it was;"
    "only a procedure with a type line can be defined again"))
(define (keep-old-value x sc replaceable)      ; the same for x that is a type now, or a macro
  (let ((old (assq x (scope-names sc))))
    (if (and old (not (memq old replaceable)) (not (memq (second old) '(type syntax))))
        (wrong x was-something-else))))
(define (without-repetition cs)   ; a text that is read at two calls can have the same mistake twice
  (define (same? a b)
    (and (eq? (complaint-place (cdr a)) (complaint-place (cdr b)))
         (equal? (complaint-expression (cdr a)) (complaint-expression (cdr b)))))
  (if (null? cs) '()
      (cons (car cs) (without-repetition (filter (lambda (c) (not (same? c (car cs)))) (cdr cs))))))
(define (type-line-of x items) (assq x (kind-of-items 'line items)))
;; `write`, but with ' for quote on every host.
(define (print x . room)   ; room: the number of characters after which the rest of each list is ...
  (let ((left (if (pair? room) (car room) #f)))
    (define (out write x)
      (if left (let ((p (open-output-string)))
                 (write x p)
                 (set! left (- left (string-length (get-output-string p))))))
      (write x))
    (define (full?) (and left (<= left 0)))
    (let print ((x x) (deep 0))         ; the names are stripped here: written out it may be endless
      (define (inner x) (print x (+ deep 1)))
      (define (rest x)
        (cond ((null? x))
              ((full?) (display " ..."))
              ((pair? x) (out display " ") (inner (car x)) (rest (cdr x)))
              (else (display " . ") (inner x))))
      (cond ((and (pair? x) (identifier? (car x)) (same-name? 'quote (car x))
                  (pair? (cdr x)) (null? (cddr x)))
             (out display "'") (inner (second x)))
            ((pair? x) (if (or (full?) (and left (> deep 60))) (display "(...)")
                           (begin (display "(") (inner (car x)) (rest (cdr x)) (display ")"))))
            (else (out write (strip x)))))))
(define (print-short x) (print x 60))
(define (print-complaint x+c where)     ; where: file, line and column, as a string
  (let* ((x (car x+c)) (c (cdr x+c)) (place (or (complaint-place c) (complaint-expression c))))
    (define (here? x) (and (pair? place) (equal? x place)))      ; it need not be written again
    (define (print-line line)
      (display "  ")
      (for-each (lambda (part)
                  (display " ")
                  (cond ((string? part) (display part))
                        ((here? (if (vector? part) (vector-ref part 0) part)) (display "this"))
                        ((vector? part) (print (vector-ref part 0) 400))
                        (else (print-short part))))
                (if (pair? line) line (list line)))
      (newline))
    (display where) (if x (begin (print x) (display ": "))) (display "in ") (print-short place)
    (newline)
    (for-each print-line (complaint-lines c))
    (let ((es (complaint-readings c)))  ; of many, the first ones and the last
      (define (say e) (display "   this is what it does for ") (print-short e) (newline))
      (define (say-first n es) (if (> n 0) (begin (say (car es)) (say-first (- n 1) (cdr es)))))
      (if (<= (length es) 6) (for-each say es)
          (begin (say-first 4 es) (display "   ...") (newline) (say (last es)))))))
(define (report o)                      ; says what is wrong; #t if nothing is
  (let ((complaints (outcome-complaints o)) (unread (not-read o)))
    (for-each (lambda (c) (print-complaint c "")) complaints)
    (if (pair? unread)
        (begin
          (display "not read, because nothing here calls it and it has no type line:")
          (for-each (lambda (x) (display " ") (print x)) unread)
          (newline)))
    (null? complaints)))
(define (check-forms forms) (report (check-program forms)))
