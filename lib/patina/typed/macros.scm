;;; Macros: what (syntax-rules (literal ...) (pattern template) ...) makes of a form.
;;;
;;; The names in a template mean what they mean where the macro stands, and not where it is used.
;;; And a variable that the template makes is not one of the user, even if both are called `t`.  So
;;; each use of a macro gives new names to all that its template brings in: an alias is such a name.
;;; It is different from all others.  What it means is asked in expand.scm: if nothing has bound the
;;; alias itself, then it means what its old name means where the macro stands.
(define-record-type alias
  (make-alias name env number) alias?
  (name alias-name)                     ; the old name, and that can be an alias too
  (env alias-env)                       ; what is known where the macro stands
  (number alias-number))                ; of the use that has made it
(define names-made 0)                   ; these are counted, and the uses of macros too
(define names-of-others 0)              ; so many are in libraries that have been looked at
(define (next-number!) (set! names-made (+ names-made 1)) names-made)
(define-record-type macro
  (make-macro literals rules dots env) macro?
  (literals macro-literals)
  (rules macro-rules)                   ; ((pattern template) ...), or #f after a complaint
  (dots macro-dots)                     ; the name that stands for ... in them, or #f
  (env macro-env))
(define (identifier? x) (or (symbol? x) (alias? x)))
(define (spelled x) (if (alias? x) (spelled (alias-name x)) x))
(define (as-data x)                     ; with the names that are written in the program
  (cond ((pair? x) (cons (as-data (car x)) (as-data (cdr x))))
        ((vector? x) (vector-map as-data x))
        (else (spelled x))))

(define (outside-of x)                  ; what x means where it is written, if nothing there defines it
  (if (alias? x)
      (if (alias? (alias-name x)) (outside-of (alias-name x))
          ((frame-outside (last (alias-env x))) (alias-name x)))
      (outside x)))

;;; The rules, when a macro is defined.
(define (macro-of rules env)            ; (syntax-rules ...), or (syntax-rules dots ...)
  (let* ((own? (and (list? rules) (pair? (cdr rules)) (identifier? (second rules))))
         (l (cond ((not (list? rules)) '()) (own? (cddr rules)) (else (cdr rules)))))
    (define (rule? r)
      (and (list? r) (= 2 (length r)) (pair? (first r)) (identifier? (car (first r)))))
    (if (not (and (pair? l) (list? (car l)) (every? identifier? (car l)) (every? rule? (cdr l))))
        (wrong "the rules of a macro look like this:"
               (list " " (code '(syntax-rules (literal ...) ((_ pattern ...) template) ...)))))
    (if (null? (cdr l)) (wrong "Patina wants at least one rule in a macro"))      ; #1286
    (let* ((dots (if own? (second rules) '...))
           (literal? (any? (lambda (x) (dots? x dots)) (car l)))
           (m (make-macro (car l) (cdr l) (and (not literal?) dots) env)))
      ;; chibi asks what ... means, and the others how it is written
      (if (any? (lambda (x)
                  (if (eq? '... (spelled x)) (not (or own? (means? x '... env)))
                      (eq? '... (outside-of x))))
                (written-names (cdr l)))
          (wrong (list "here" (code '...) "is not imported, or under another name, and the systems do"
                       "not agree which name stands for dots then")))
      (for-each (lambda (r) (parameterize ((place r)) (check-rule! r m))) (cdr l))
      ;; in chibi _ is a variable of the pattern then
      (if (and (part-of? '_ (as-data (map cdr (map first (cdr l))))) (not (means? '_ '_ env)))
          (wrong (list "here" (code '_) "is a variable, and the systems do not agree what it is in"
                       "a pattern then")))
      m)))
(define (check-rule! r m)
  (define dots (macro-dots m))
  (define vars (variables-in (cdr (first r)) m))
  (define (no-dots! x dots) (if (dots? x dots) (wrong "dots come after something")))
  (define (check-pattern p repeated?)
    (cond ((vector? p)
           (if (and repeated? (any? (lambda (x) (dots? x dots)) (vector->list p)))
               (wrong (list "dots after a vector that has dots in it:" (code p) "In Gauche an empty"
                            "one is lost")))
           (check-pattern (vector->list p) repeated?))
          ((pair? p) (check-list p #f repeated?))))
  (define (check-list l dots-before? repeated?)
    (cond ((not (pair? l)) (no-dots! l dots))
          (else
           (no-dots! (car l) dots)
           (check-pattern (car l) (or repeated? (< 0 (dots-after l dots))))
           (if (= 0 (dots-after l dots)) (check-list (cdr l) dots-before? repeated?)
               (begin (if dots-before? (wrong "a list in a pattern can have dots once"))
                      (if (memq (car l) (macro-literals m))
                          (wrong (list "dots after the literal" (code (car l))
                                       "- in chibi this fits everything")))
                      (check-list (cddr l) #t repeated?))))))
  (define (check-template t n dots)     ; n: how many dots there are for it
    (cond ((assq t vars)
           => (lambda (v)
                (if (not (memv (second v) (list 0 n)))
                    (wrong (list (code t) "is for other dots here than in the pattern")))))
          ((escaped? t dots) (check-template (second t) n #f))
          ((pair? t)
           (let* ((k (dots-after t dots)) (all (+ n k)))
             (define (decides? v) (and (>= (second v) all) (part-of? (first v) (car t))))
             (if (or (> k 2) (and (= k 2) (not (identifier? (car t)))))
                 (wrong (list "so many dots after" (code (car t)) "- the systems do not agree what"
                              "comes out")))
             (if (and (> k 0) (not (any? decides? vars)))
                 (wrong (list "nothing says how often to repeat" (code (car t)))))
             (check-template (car t) all dots) (check-template (list-tail t (+ k 1)) n dots)))
          ((vector? t)
           (let ((l (vector->list t)))
             (if (pair? l) (no-dots! (car l) dots))
             (check-template l n dots)))
          (else (no-dots! t dots))))
  (check-pattern (cdr (first r)) #f)
  (use-macro! (quotient (* (length vars) (length vars)) 100))   ; so long the next line takes
  (if (twice? (map first vars)) (wrong "a name stands twice in this pattern"))
  (check-template (second r) 0 dots))
(define (dots? x dots)
  (and dots (identifier? x) (or (eq? x dots) (and (eq? dots '...) (eq? (spelled x) '...)))))
(define (dots-after l dots)             ; how many of them come after the first of this list
  (let next ((l (cdr l)) (n 0)) (if (and (pair? l) (dots? (car l) dots)) (next (cdr l) (+ n 1)) n)))
(define (escaped? t dots)               ; (... t): in there ... is a name like others
  (and (pair? t) (pair? (cdr t)) (null? (cddr t)) (dots? (car t) dots)))
(define (part-of? x t)
  (cond ((eq? x t) #t)
        ((pair? t) (or (part-of? x (car t)) (part-of? x (cdr t))))
        ((vector? t) (part-of? x (vector->list t)))
        (else #f)))
(define (variables-in p m)              ; ((x n) ...): the names in the pattern p that stand for
                                        ; something, and n says how many dots there are for x
  (define dots (macro-dots m))
  (let next ((p p) (depth 0))
    (cond ((identifier? p)
           (if (or (memq p (macro-literals m)) (eq? '_ (spelled p)) (dots? p dots)) '()
               (list (list p depth))))
          ((pair? p) (let ((k (dots-after p dots)))
                       (append (next (car p) (+ depth k)) (next (list-tail p (+ k 1)) depth))))
          ((vector? p) (next (vector->list p) depth))
          (else '()))))

;;; A use of the macro.  The first rule that fits says what it stands for.  env: what is known
;;; where it is used.
(define (expansion e m env)
  (if (> (length (uses)) 400) (too-many-macros))
  (use-macro! 100)
  (if (not (macro-rules m)) (wrong))    ; there is a complaint about this macro already
  (next-number!)
  (if (not (list? e)) (wrong "this ends with a dot, and then the systems do not agree"))
  (let next ((rules (macro-rules m)))
    (if (null? rules)
        (wrong "no rule of this macro fits here.  It has rules for:"
               (cons " " (map (lambda (r) (code (cons (car e) (cdr (first r))))) (macro-rules m)))))
    (let ((found (match (cdr (first (car rules))) (cdr e) m env)) (new '()))
      (define (renamed x)               ; the same name twice in the template is one name
        (let ((b (assq x new)))
          (if b (cdr b)
              (let ((a (make-alias x (macro-env m) names-made)))
                (set! new (cons (cons x a) new))
                a))))
      (if (not found) (next (cdr rules))
          (let ((form (fill (second (car rules)) found renamed (macro-dots m))))
            (use-macro! (size form macro-limit))
            form)))))
;; What the variables of the pattern p are in the form f: ((x depth . form) ...), or #f if f does
;; not look like this.  Before dots it is not one form but the list of them.
(define (match p f m env)
  (define (in-each v fs)                ; fs: what was found in each of the parts
    (cons (first v)
          (cons (+ 1 (second v)) (map (lambda (found) (cddr (assq (first v) found))) fs))))
  (let match ((p p) (f f))
    (use-macro! 1)
    (cond ((identifier? p)
           (cond ((memq p (macro-literals m)) (and (identifier? f) (literal? p m f env) '()))
                 ((eq? '_ (spelled p)) '())
                 (else (list (cons p (cons 0 f))))))
          ((and (pair? p) (< 0 (dots-after p (macro-dots m))))
           (let ((n (- (pairs-of f) (pairs-of (cddr p)))))      ; so many parts are for the dots
             (and (>= n 0)
                  (let ((fs (map (lambda (f) (match (car p) f)) (first-ones f n)))
                        (more (match (cddr p) (list-tail f n))))
                    (and more (every? list? fs)
                         (append (map (lambda (v) (in-each v fs)) (variables-in (car p) m))
                                 more))))))
          ((pair? p)
           (and (pair? f)
                (let* ((a (match (car p) (car f))) (d (and a (match (cdr p) (cdr f)))))
                  (and d (append a d)))))
          ((vector? p) (and (vector? f) (match (vector->list p) (vector->list f))))
          (else (and (equal? p f) '())))))
(define (pairs-of l) (if (pair? l) (+ 1 (pairs-of (cdr l))) 0)) ; this list can end with a dot
(define (fill t found renamed dots)     ; the template, with all that was found
  (use-macro! 1)
  (cond ((identifier? t) (cond ((assq t found) => cddr) (else (renamed t))))
        ((escaped? t dots) (fill (second t) found renamed #f))
        ((pair? t)
         (let* ((k (dots-after t dots))
                (founds (fold (lambda (i fs) (append-map (lambda (f) (rounds (car t) f)) fs))
                              (list found) (numbers-below k))))
           (append (map (lambda (found) (fill (car t) found renamed dots)) founds)
                   (fill (list-tail t (+ k 1)) found renamed dots))))
        ((vector? t) (list->vector (fill (vector->list t) found renamed dots)))
        (else t)))
;; The part t of a template comes before dots.  So here is what was found for each round.
(define (rounds t found)
  (let-values (((here others)
                (separated (lambda (v) (and (< 0 (second v)) (part-of? (first v) t))) found)))
    (let next ((lists (map cddr here)))
      (cond ((every? null? lists) '())
            ((any? null? lists)
             (wrong "what is before the dots does not have the same number of parts everywhere"))
            (else
             (use-macro! 1)
             (cons (append (map (lambda (v l) (cons (first v) (cons (- (second v) 1) (car l))))
                                here lists)
                           others)
                   (next (map cdr lists))))))))
;; Nobody waits for a macro that uses itself again and again.  So it is counted how much the macros
;; make, for each form of the program and for all of them.
(define macro-steps 0)
(define macro-steps-of-all 0)
(define macro-limit 200000)
(define macro-limit-of-all 5000000)
(define (use-macro! n)
  (set! macro-steps (+ macro-steps n))
  (set! macro-steps-of-all (+ macro-steps-of-all n))
  (if (or (> macro-steps macro-limit) (> macro-steps-of-all macro-limit-of-all))
      (too-many-macros)))
(define (too-many-macros)
  (wrong "macros make more and more of this, and it does not seem to come to an end"))
