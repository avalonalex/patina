;;; Programs.
(define-record-type outcome             ; of a check
  (make-outcome complaints scope procedures believed trusted) outcome?
  (complaints outcome-complaints)  ; ((name . complaint) ...): name is that of the definition, or #f
  (scope outcome-scope)                 ; with everything that is defined
  (procedures outcome-procedures) (believed outcome-believed) (trusted outcome-trusted))
;; the entries in replaceable are of names that can be defined again
(define (check-in start replaceable forms)
  (let ((complaints '()) (end start) (procedures '()) (believed 0))
    (define (try x thunk otherwise)     ; look at one definition, or expression
      (set! collected '()) (start-work!)
      (let ((r (catch thunk (lambda (c) (set! collected (list c)) otherwise))))
        (set! complaints (append (map (lambda (c) (cons x c)) collected) complaints)) (start-work!)
        r))
    (set-state! (list '() '() '() #f '() 1 0)) (set! trusted '())
    (try #f
         (lambda ()
           (items forms start
             (lambda (items sc)
               (note-assignments! forms sc)
               (let ((names (append-map defined-names items)))
                 (for-each
                   (lambda (i)
                     (if (and (eq? (car i) 'value) (assigned? (second i) forms sc)
                              (not (type-line-of (second i) items)))
                         (wrong (second i)
                           "a variable of the whole program that is assigned needs a type line")))
                   items)
                 (set! believed (length (kind-of-items 'believed items)))
                 (declare items forms sc
                   (lambda (sc ps)
                     (set! procedures ps) (set! end sc)
                     (for-each (lambda (x)
                                 (keep-old-type x (find? (lambda (p) (eq? x (procedure-name p))) ps)
                                                start replaceable))
                               names)
                     (run-items items forms ps sc #f try (lambda (sc r) (set! end sc)))))))))
         #f)
    (make-outcome (without-repetition (filter (lambda (c) (pair? (complaint-lines (cdr c))))
                                              (reverse complaints)))
                  end procedures believed trusted)))
;; procedures that have no type line, and that nobody calls: nothing is known of them
(define (not-read o)
  (map procedure-name
       (filter (lambda (p)
                 (and (not (procedure-type p))
                      (every? (lambda (t) (not (text-read? (text-of t)))) (procedure-texts p))))
               (outcome-procedures o))))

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

;; `typed` and `check-forms` add to one program.
(define program #f)                     ; the scope with everything that has been checked
(define basic-entries #f)
(define (forget-program!)
  (set! program (with-names (basic-names) empty-scope)) (set! basic-entries (scope-names program))
  (set! assigned-somewhere '()) (set! expansions '()))
(define (check-program forms)
  (if (not program) (forget-program!))
  (let ((o (check-in program basic-entries forms)))
    ;; what is refused does not run, so it defines nothing
    (if (null? (outcome-complaints o)) (set! program (outcome-scope o)))
    o))
(define (defined-names i)               ; those that stand for values
  (case (car i)
    ((value procedure) (list (second i))) ((believed proved) (list (second i)))
    ((values) (flatten (second i)))
    ((record) (append (list (car (maker-of (cdr i)))) (if (fourth i) (list (fourth i)) '())
                      (append-map cdr (fields-of (cdr i)))))
    (else '())))
(define (defined-types i)
  (case (car i)
    ((type) (list (if (pair? (second i)) (car (second i)) (second i))))
    ((record) (list (second i)))
    (else '())))
(define (keep-old-type x p sc replaceable)     ; what was checked before relies on what x was then
  (let ((old (assq x (scope-names sc))))
    (define (text? t) (or (tagged? t 'lam) (and (tagged? t 'both) (any? text? (cdr t)))))
    (if (and old (not (memq old replaceable))
             (not (and p (procedure-type p) (eq? (second old) 'procedure) (not (text? (third old)))
                       (sub (procedure-type p) (third old) empty-scope '() #f))))
        (wrong x (if (and (eq? (second old) 'procedure) (not (text? (third old))))
                     "this was checked before with another type, and other code relies on that"
                     (list "this was checked before, and other code relies on what it was;"
                           "only a procedure with a type line can be defined again"))))))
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
    (let print ((x (strip x)))
      (define (rest x)
        (cond ((null? x))
              ((full?) (display " ..."))
              ((pair? x) (out display " ") (print (car x)) (rest (cdr x)))
              (else (display " . ") (print x))))
      (cond ((and (pair? x) (eq? (car x) 'quote) (pair? (cdr x)) (null? (cddr x))) (out display "'")
             (print (second x)))
            ((pair? x) (if (full?) (display "(...)")
                           (begin (display "(") (print (car x)) (rest (cdr x)) (display ")"))))
            (else (out write x))))))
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
(define (check-forms forms)             ; says what is wrong; #t if nothing is
  (let* ((o (check-program forms)) (complaints (outcome-complaints o)) (unread (not-read o)))
    (for-each (lambda (c) (print-complaint c "")) complaints)
    (if (pair? unread)
        (begin
          (display "not read, because nothing here calls it and it has no type line:")
          (for-each (lambda (x) (display " ") (print x)) unread)
          (newline)))
    (null? complaints)))
(define (check-or-stop forms)
  (if (not (parameterize ((current-output-port (current-error-port))) (check-forms forms)))
      (error "typed: this program is refused, and was not run")))

;;; (typed form ...) checks the forms, and then they are what they are.  (typed (export name ...)
;;; form ...) defines these names and no others, and guards them.
(define-syntax typed
  (syntax-rules (export)
    ((_ (export name ...) form ...)
     (begin
       (check-or-stop '(form ...))
       (define-values (name ...)
         (let ()
           form
           ...
           (know-names! (lambda () (values-named () form ...)))
           (guard-exports '(name ...) (list name ...))))))
    ((_ form ...) (begin
                    (check-or-stop '(form ...))
                    (know-names! (lambda () (values-named () form ...)))
                    form
                    ...))))
(define-syntax values-named                 ; the values that conditions at the border can mention
  (syntax-rules (define define-record-type begin)
    ((_ found) (list . found))
    ((_ found (begin form ...) more ...) (values-named found form ... more ...))
    ((_ found (define (name . formals) . body) more ...)
     (values-named ((cons 'name name) . found) more ...))
    ((_ found (define name e) more ...) (values-named ((cons 'name name) . found) more ...))
    ((_ found (define-record-type type maker test field ...) more ...)
     (fields-named ((cons 'test test) . found) (field ...) more ...))
    ((_ found form more ...) (values-named found more ...))))
(define-syntax fields-named
  (syntax-rules ()
    ((_ found () form ...) (values-named found form ...))
    ((_ found ((field reader . modifier) more ...) form ...)
     (fields-named ((cons 'reader reader) . found) (more ...) form ...))
    ((_ found (field more ...) form ...) (fields-named found (more ...) form ...))))
