;;; Calls.  An argument whose expression makes a procedure has no result at first.  What the
;;; parameters of a lambda are, nobody can say before it is known what is wanted there.  `guessed`
;;; is what came out when it was last read for a guess, if nothing was wrong.
(define-record-type argument
  (new-argument expression scope result guessed) argument?
  (expression argument-expression) (scope argument-scope) (result argument-result)
  (guessed argument-guessed set-argument-guessed!))
(define (make-argument e sc r) (new-argument e sc r #f))
(define (call e sc want)
  (if meaning-of (read-meanings!))      ; for `map`: what it takes is looked at within one question
  (let* ((f (car e)) (t (text-of f sc)))
    (cond (t (if (symbol? f) (must-be-there! f sc))
             (apply-to t (read-arguments (cdr e) sc) sc want))
          ((rule-of f sc) => (lambda (rule) (rule e sc want)))
          ((and (standard? f 'procedure? sc) (= 2 (length e)) (text-named (second e) sc))
           (test (second e) sc) (value 'true))  ; this does not hand it on to anybody
          ((makes-procedure? f sc)      ; what it gives will be given these arguments
           (let ((args (read-arguments (cdr e) sc)))
             (apply-to (made-for-arguments (make-argument f sc #f) args #f want) args sc want)))
          (else (let ((r (look f sc #f)))
                  (apply-to r (read-arguments (cdr e) sc) sc want))))))
(define (rule-of x sc)                  ; if there is more to say of a call than the type of x says
  (let ((b (lookup x sc)) (d (defined-in-program x sc)))
    (cond (d (use! x d) (rule-if-asked x d #f))
          ((and b (eq? 'standard (car b))) (rule-if-asked x #f (third b)))
          (else #f))))
(define (read-arguments es sc)
  (define (read e sc)
    (define (it) (one-value-of e (look e sc #f)))
    (cond ((makes-procedure? e sc) #f)
          ((exactly?) (parameterize ((exactly? #f)) (it)))      ; see `best`: it is for the call
          (else (it))))
  (map (lambda (e r) (make-argument e sc r)) es (side-by-side read es sc)))
(define (makes-procedure? e sc)
  (define seen '())                     ; what the procedures without a type line give, if we were there
  (let next ((e e) (sc sc))
    (define (one? e) (next e sc))
    (cond ((symbol? e) (text-named e sc))
          ((not (and (pair? e) (list? e))) #f)
          ((form-of? e 'lambda 'case-lambda) #t)
          ((text-named (car e) sc)
           => (lambda (t)
                (any? (lambda (c)
                        (and (not (memq c seen))
                             (begin (set! seen (cons c seen)) (next (last c) (text-scope t)))))
                      (text-clauses t))))
          (else (and (or (form-of? e 'if 'begin 'let 'let* 'and 'or 'when 'unless)
                         (any? (lambda (name) (standard? (car e) name sc))
                               '(list cons vector values)))
                     (any? one? (cdr e)))))))
(define (apply-to f args sc want)       ; f: the result for the procedure, or its text
  (let* ((known (filter result? (cons f (map argument-result args)))) (inside (fold learn sc known)))
    (if inside
        (also (apply conj (map result-after known))
          (if (text? f) (apply-text f args inside want)
              (apply-type (result-type f) args inside want)))
        (begin (for-each look-at-it-too args) never))))
;; One of them never comes back, so nothing is called.  But nobody knows which one is computed
;; first.  So those that have no result yet need a look too, as here:
;; (list (begin (car 5) (lambda () 5)) (raise 1)).  Only a lambda itself does nothing.
(define (look-at-it-too a)
  (let ((e (argument-expression a)) (sc (argument-scope a)))
    (cond ((or (argument-result a) (form-of? e 'lambda 'case-lambda)))
          ((symbol? e) (must-be-there! e sc))
          (else (look e sc #f)))))

;; From here on sc knows all that is known when the arguments are there.
(define (apply-type t args sc want)
  (let* ((ms (kinds-in t)) (callable (filter (lambda (m) (tagged? m 'fn 'both 'param)) ms)))
    (define (apply-one m)
      (case (tag m)
        ((fn) (apply-procedure m args sc want))
        ((both) (apply-first (cdr m) args sc want))
        (else (if (pair? args) (wrong "a parameter object takes no arguments"))
              (value (second m)))))
    (cond ((null? ms) never)
          ((< (length callable) (length ms))
           (let ((others (filter (lambda (m) (not (memq m callable))) ms)))
             (complain (list "what is called here" (if (null? callable) "is" "can be")
                             (code (show (if (null? callable) t (join* others))))
                             (if (memq 'procedure ms) "and nobody knows what it takes"
                                 "and has to be a procedure"))
                       (and (pair? (place)) (nobody-has-said (car (place)) sc))))
           never)
          ((null? (cdr ms)) (apply-one (car ms)))
          (else (value (join* (map-in-order (lambda (m) (result-type (apply-one m))) ms)))))))
;; The first that takes these.  If there is none, the complaint is about one where only a condition is
;; not true, or about the one with the fewest complaints, and of those the last.
(define (apply-first fs args sc want)
  (let* ((n (length args)) (fs (filter (lambda (f) (parameters-for f n)) fs)))
    (define (try f) (apply-procedure f args sc want))
    (define (nearly? f) (attempt (lambda () (try (without-any-condition f)))))
    (define (least-wrong)
      (let next ((best #f) (least 2000) (fs fs))
        (let ((n (if (null? fs) 0 (faults-in (lambda () (try (car fs)))))))
          (cond ((null? fs) best) ((<= n least) (next (car fs) n (cdr fs))) (else (next best least (cdr fs)))))))
    (if (null? fs) (wrong (list "by its type this does not take" (counted n "argument"))))
    (let next ((l fs))
      (cond ((pair? (cdr l)) (or (attempt (lambda () (try (car l)))) (next (cdr l))))
            ((or (null? (cdr fs)) (not (list? complaints))) (try (car l)))
            (else (or (attempt (lambda () (try (car l))))
                      (try (or (aside (lambda () (or (any? (lambda (f) (and (nearly? f) f)) (reverse fs)) (least-wrong))))
                               (car l)))))))))
(define (parameters-for f n)            ; the types of n arguments, or #f: it does not take so many
  (let* ((ps (fn-params f)) (more (- n (length ps))))
    (cond ((< more 0) #f)
          ((fn-rest f) (append ps (make-list more (fn-rest f))))
          (else (and (= more 0) ps)))))
(define (counted n thing)
  (string-append (number->string n) " " thing (if (= n 1) "" "s")))

(define (apply-procedure f args sc want)
  (let* ((ids (map (lambda (v) (fresh (spelling v))) (fn-vars f))) (f (instance f ids))
         (params (parameters-for f (length args)))
         (args (if (null? (fn-names f)) args (map-in-order with-a-name args)))
         (places (map (lambda (id a)    ; what the names of the parameters stand for
                        (cons id (if (argument-result a) (result-object (argument-result a))
                                     (fresh 'argument))))
                      (if params (fn-names f) '()) args))
         (sc (if (null? places) sc (fold learn sc (filter result? (map argument-result args))))))
    (define (here t) (with-objects-in-type places t))
    (if (not params)
        (wrong (string-append "by its type this takes " (counted (length (fn-params f)) "argument")
                              (if (fn-rest f) " or more" "") " and gets "
                              (number->string (length args)))))
    (if (not sc) never                  ; one of the arguments has no value
     (let* ((params (map here params))
            (guess (if (null? ids) '() (guessed-types ids f (map plain params) args sc want)))
            (before complaints)
            (rs (map-in-order           ; after a mistake its value says nothing about the others
                 (lambda (a)
                   (held-against (if (eq? before complaints) (cdr a) (plain (cdr a))) (car a) guess sc))
                 (map cons args params)))
            ;; after a complaint, what is not known is anything, so that the look can go on
            (guess (if (eq? before complaints) guess
                       (map (lambda (b) (if (none? (cdr b)) (cons (car b) 'any) b)) guess)))
            (r (result-of-call (here (substitute guess (fn-result f))))))
       (also (apply conj (map result-after rs))
         (if (fn-test f)
             (answer-about r (car rs) (map (lambda (t) (here (substitute guess t))) (fn-test f)))
             r))))))
;; What a call gives.  A condition can say what a yes of it means, and what a no, and then it is about
;; a value with a name.
(define (result-of-call t)
  (let ((r (value t)))
    (if (or (not (tagged? t 'such)) (fits? t 'false) (none? (meet t 'false))) r
        (let* ((r (with-object 'answer r)) (o (result-object r)))
          (make-result t (list 'isnt o 'false) (list 'is o 'false) (result-after r) o)))))
(define (with-a-name a)
  (let ((r (argument-result a)))
    (if (not r) a
        (let ((e (argument-expression a)))
          (make-argument e (argument-scope a) (with-object e r))))))
(define (answer-about r x test)         ; r: of a test of the value that x is the result for
  (let* ((x (with-object 'it x)) (o (result-object x)))
    (make-result (result-type r) (list 'is o (first test)) (list 'isnt o (second test))
                 (result-after x) #f)))
;; The argument, held against its parameter.  A new vector that has no name is made for it.
(define (held-against p arg guess sc)
  (let ((want (substitute guess p)) (e (argument-expression arg)) (r (argument-result arg)))
    (define (made-for want) (looked-at-again e (argument-scope arg) want))
    (define (as-before again)           ; it is still the same value
      (let ((o (result-object r)) (t (result-type again)))
        (if o (make-result t yes yes (conj (result-after again) (list 'is o t)) o) again)))
    (cond ((and (argument-guessed arg) (fits? (result-type (argument-guessed arg)) want))
           (argument-guessed arg))      ; the guess was right.  Without this, twelve calls of map in
                                        ; each other take too long
          ((not r)
           (let* ((sc (argument-scope arg)) (before complaints)         ; if nobody knows what is
                  (r (and (none? want) (look e sc #f))))        ; wanted, a mistake in e comes first
             (if (eq? before complaints) (look e sc want) r)))
          ((or (good? r want sc) (not (learn r sc))) r)       ; or it never gets here
          ((made-for want) => as-before)
          ((and (tagged? want 'such) (made-for (plain want)))
           => (lambda (again)           ; the condition can be about what the other arguments show
                (let ((r (with-object e again)))
                  (if (good? r want (learn r sc)) (as-before again) (mismatch e r sc want want)))))
          (else (mismatch e r sc want
                          (substitute (filter (lambda (b) (not (none? (cdr b)))) guess) p))))))
;; What is wanted can decide what a new vector is made for, and which of the numbers in a value have to
;; be known.  sc is #f if e is no code, and only says in a complaint what is meant.
;; A name is not made here: the variable has its type.  And if a loop is a value, then what it will be
;; given has the name of its own variable, which has the type that is asked for.
(define (looked-at-again e sc want)
  (and sc (not (symbol? e)) (has-inside? want '(vec param rec own such)) (attempt (lambda () (look e sc want)))))
(define (holds-places? t) (has-inside? t '(vec param rec own)))        ; something that can be written to
(define (has-inside? t tags)
  (define seen '())                     ; each named type is opened once, or many of them take for ever
  (define (new? name) (and (not (memv name seen)) (begin (set! seen (cons name seen)) #t)))
  (let next ((t t))
    (and (pair? t) (not (eq? 'sym (car t)))     ; in (sym use) no type is called `use`
         (or (memq (car t) tags) (next (car t)) (next (cdr t))
             (and (eq? (car t) 'use) (new? (second t)) (next (as-defined (second t))))))))

;;; What do the type variables ids of the procedure f stand for in this call?  The answer is a list
;;; of (id . type), and a guess: only then each argument is held against its parameter.
;;;
;;; First come the values, and then the procedures that have a type.  A lambda is read with what is
;;; known by then.  What a procedure gives can come back to it, as the second argument of f does in
;;; (fold f x l).  So all of them are asked once more, until they get nothing new; but not more than
;;; six times.
(define (guessed-types ids f params args sc want)
  (define (open? t) (any? (lambda (id) (memv id ids)) (type-variables t)))
  (define (types arg)
    (let* ((r (argument-result arg)) (o (result-object r)))
      (if o (types-of o sc) (list (result-type r)))))
  (define (procedure? t) (tagged? t 'fn 'both 'param))
  (define pairs (map cons args params))
  (define known (filter (lambda (p) (argument-result (car p))) pairs))
  (define lambdas (filter (lambda (p) (and (not (argument-result (car p))) (open? (cdr p)))) pairs))
  (define (read p s)
    (let* ((a (car p)) (p (cdr p)) (wanted (wanted-so-far p s open?)))
      (set-argument-guessed! a #f)
      (or (quietly
           (lambda () (look (argument-expression a) (argument-scope a) wanted))
           (lambda (r fine?)
             (if fine? (set-argument-guessed! a r))
             (and (or fine? wanted)     ; if not, its own complaint says best what is missing
                  (fit (join* (map (lambda (t) (with-parameters-of p t)) (parts (result-type r))))
                       p s))))
          s)))
  (define (fine? id t s)                ; are the arguments good for t in the place of id?
    (define (changed ps)                ; those for whom this makes a difference
      (append-map (lambda (p)
                    (let ((new (substitute (list (cons id t)) (cdr p))))
                      (if (equal? new (cdr p)) '() (list (cons (car p) new)))))
                  ps))
    (and (asked (changed known) s #f)
         (every? (lambda (p)            ; those that make a procedure are read once more
                   (let ((a (car p)))
                     (define (again) (look (argument-expression a) (argument-scope a) (wanted-so-far (cdr p) s open?)))
                     (let ((r (attempt again))) (if r (set-argument-guessed! a r)) r)))
                 (changed lambdas))))
  ;; What passes a test was a value before.  So number? finds the Integers in a (U Integer String).
  ;; But something else may give the variable b too, and that has to fit as before.
  (define (passed pair guess)
    (let* ((p (cdr pair)) (test (and (tagged? p 'fn) (fn-test p))) (b (and test (first test))))
      (if (not (and (tagged? b 'var) (open? b) (not (memq '- (signs (second b) (fn-result f)))))) guess
          (let* ((new (meet (substitute guess (first (fn-params p))) (substitute guess b)))
                 (better (cons (cons (second b) new) guess)))
            (define (fits-still? pair)
              (let ((r (or (argument-result (car pair)) (argument-guessed (car pair)))))
                (or (not (memv (second b) (type-variables (cdr pair))))
                    (and r (fits? (result-type r) (substitute better (cdr pair)))))))
            (if (every? fits-still? pairs) better guess)))))
  (define-values (procedures others)
    (separated (lambda (p) (procedure? (car (types (car p))))) known))
  (define given                         ; the variables that say what a procedure gets
    (append-map (lambda (p)
                  (if (tagged? (cdr p) 'fn)
                      (type-variables (list (fn-params (cdr p)) (fn-rest (cdr p))))
                      '()))
                (append procedures lambdas)))
  (define (new? a)                      ; is it a vector that has just been made and has no name?
    (and (not (symbol? (argument-expression a)))
         (pair? (or (spelling (result-object (argument-result a))) '(no name)))      ; see `with-a-name`
         (holds-places? (result-type (argument-result a)))))
  ;; s, and what is known of the arguments ps.  If one of them does not fit, the answer is #f.  But
  ;; if careless? is true, it only says nothing then: the complaint comes in `held-against`.
  (define (asked ps s careless?)
    (define (ask p s)
      (define (each fit) (any? (lambda (t) (fit t (cdr p) s)) (types (car p))))
      (if (not (and s (open? (cdr p)))) s
          (or (and (not (new? (car p))) (each fit))
              (and (or careless? (new? (car p))) (or (each fit-elements) s)))))
    (fold ask s ps))
  (define all (append others procedures))
  (let ((nothing (map (lambda (id) (list id '() '())) ids)))
    (define (wanted want) (fit (plain (fn-result f)) want nothing))
    (let next ((s (or (and want
                           (or (asked all (wanted (plain want)) #f)
                               ;; whether a condition is so, `held-against` finds out
                               (and (has-inside? (plain want) '(such))
                                    (asked all (wanted (without-any-condition want)) #f)
                                    (wanted (plain want)))))
                      (asked all nothing #t)))
               (rounds 0))
      (let* ((new (fold read (asked procedures s #t) lambdas))
             (more (filter (lambda (id) (not (fits? (solution-now (list 'var id) new)
                                                    (solution-now (list 'var id) s))))
                           given))
             (larger (fold (lambda (id s)
                             (let ((t (solution-now (list 'var id) new)))
                               (or (fit (general-list (widened t)) (list 'var id) s)
                                   (fit t (list 'var id) s) s)))
                           s more)))
        (cond ((equal? larger s)
               (fold passed
                     (map (lambda (id) (cons id (best id (fn-result f) new (lambda (t) (fine? id t new))))) ids)
                     pairs))
              ((> rounds 6) (wrong it-grows))
              (else (next larger (+ rounds 1))))))))
;; Not the ones inside of it either.
(define (without-any-condition t)
  (cond ((no-parts? t) t) ((eq? 'such (car t)) (without-any-condition (third t)))
        (else (map without-any-condition t))))
;; A new vector can be made for more than what is in it, and only that has to go into p.
(define (fit-elements t p s)
  (let ((t (plain t)))
    (if (and (tagged? t 'vec) (tagged? p 'vec)) (fit-elements (second t) (second p) s) (fit t p s))))
;; What a lambda takes was a guess too, and does not have to stay.  What it gives is what counts.
(define (with-parameters-of p t)
  (if (and (tagged? p 'fn) (tagged? t 'fn) (null? (fn-vars t)))
      (make-fn '() (fn-params p) (fn-rest p) (fn-result t) (fn-test t))
      t))
(define (solution-now t s) (or (solution t s) (wrong it-grows)))
;; What is wanted of an expression that makes a procedure, if the parameter is a p?  Of its own
;; parameters that is what has come up for them until now, and its result may be anything.
(define (wanted-so-far p s open?)
  (define (now t) (solution-now t s))
  (cond ((and (tagged? p 'var) (open? p))
         (let ((uppers (uppers-of (second p) s)))
           (and (pair? uppers) (not (open? (car uppers))) (car uppers))))
        ((and (tagged? p 'fn) (null? (fn-vars p)))
         (make-fn '() (map now (fn-params p)) (and (fn-rest p) (now (fn-rest p)))
                  (if (open? (fn-result p)) 'any (fn-result p)) (and (fn-test p) (list 'any none))))
        (else #f)))
;; The type that says most about the result.  That is the smallest one, if the result only gives
;; such values, and the largest one, if it only takes them.  If it does both, as a vector does, then
;; it may be given other values soon.  And if nothing is known, what is wanted may say more.
;; fine? asks the arguments: they have been read with the smallest one only.
(define (best id result s fine?)
  (let* ((least (solution-now (list 'var id) s)) (signs (signs id result)) (uppers (uppers-of id s))
         (most (fold (lambda (u t) (meet (solution-now u s) t)) 'any uppers)))
    (cond ((and (pair? uppers) (or (none? least) (and (null? signs) (fine? most)))) most)
          ((not (memq '- signs)) least)
          ((not (memq '+ signs))
           (or (any? (lambda (t) (and (or (none? least) (and (fits? t most) (not (equal? t least)) (fine? t))) t))
                     (list most (general-type least)))
               least))
          ((or (pair? uppers) (exactly?)) least)
          (else (general-type least)))))
(define (signs id t)                    ; does t give the variable id (+), or take it (-)?
  (define seen '())                     ; (sign . type) for each type with a name, once
  (define (other sign) (if (eq? sign '+) '- '+))
  (let look ((t t) (sign '+) (inside '()))      ; inside: the names of the types that we look into
    (define (all ts sign) (append-map (lambda (t) (look t sign inside)) ts))
    (define (within signs)
      (let ((key (cons sign t)))
        (if (or (memv (second t) inside) (member key seen) (> (length seen) 100)) '()
            (begin (set! seen (cons key seen)) (set! inside (cons (second t) inside)) (signs)))))
    (define (field t changes?)          ; it gives, and if it can be written to, it takes too
      (append (look t sign inside) (if changes? (look t (other sign) inside) '())))
    (case (tag t)
      ((var) (if (eqv? id (second t)) (list sign) '()))
      ((or pair many both) (all (cdr t) sign))
      ((such) (look (third t) sign inside))
      ((fn) (append (all (fn-params t) (other sign)) (if (fn-rest t) (look (fn-rest t) (other sign) inside) '())
                    (look (fn-result t) sign inside)
                    (if (memv id (type-variables (fn-test t))) '(+ -) '())))
      (else
       (cond ((not (memv id (type-variables t))) '()) ; not asked above: a call can have 1,000 arguments
             ((tagged? t 'use) (within (lambda () (all (parts (unfold t)) sign))))
             ((tagged? t 'rec)
              (within (lambda () (apply append (map field (field-types t) (record-changes (second t)))))))
             ((and (tagged? t 'own) (eq? (second t) 'Promiseof)) (all (cddr t) sign))
             (else '(+ -)))))))
