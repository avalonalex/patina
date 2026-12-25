;;; Tests that a program defines, in types.  Two questions about a procedure: Is it steady?  Then it
;;; always gives the same answer for the same arguments, because it looks at nothing that can
;;; change.  Only the answers of such procedures are facts, `holds` and `fails`.  Does it always
;;; end?  Then the checker may also read what an answer means.  Without that, a test that calls
;;; itself for ever could be said to answer yes, and everything would follow.
(define looked-at '())                  ; ((id (steady? . ends?) procedure ...) ...), see `passed`
(define passed '())                     ; the procedures that were looked at on the way
(define tests-used '())                ; if one of these is defined again, what was checked is wrong
(define (used! id)                      ; what it answers makes a difference
  (ask-about id)
  (let ((l (assv id looked-at))) (if l (set! tests-used (with-these (cddr l) tests-used)))))
(define (steady? x sc)                  ; x: a name in the scope sc
  (let ((b (lookup x sc))) (and b (eq? (car b) 'procedure) (car (ask-about (cddr b))))))
(define in-question '())                ; a type inside a test can ask about the test itself
(define (ask-about id)                  ; (steady? . ends?)
  (if (memv id in-question) '(#f . #f)
      (let ((outer passed) (others in-question))
        (set! passed '()) (set! in-question (cons id others))
        (let ((answer (look-at id '()))) (set! passed outer) (set! in-question others) answer))))
(define (with-these new l) (fold (lambda (x l) (if (memv x l) l (cons x l))) l new))
(define (look-at id path)         ; (steady? . ends?); path: the procedures that are being looked at
  (cond ((symbol? id) (if (or (memq id steady-basics) (memq id paths)) '(#t . #t) '(#f . #f)))
        ((memv id path) '(#t . #f))     ; two that call each other: that they end is not seen here
        ((assv id looked-at)
         => (lambda (l) (set! passed (append (cddr l) passed)) (second l)))
        ((assv id predicates)
         =>
         (lambda (p)
           (let* ((text (second p)) (formals (text-formals text)) (calls '()) (others-end? #t)
                  (earlier passed))
             ;; is a call harmless?  inner: names from inside the text
             (define (call callee arguments inner)
               (cond ((eqv? callee id) (set! calls (cons (cons inner arguments) calls)) #t)
                     ((eq? callee 'loop) (set! others-end? #f) #t)
                     (else (let ((l (look-at callee (cons id path))))
                             (if (not (cdr l)) (set! others-end? #f))
                             (car l)))))
             (define (answer-now)
               (let ((steady? (steady-forms? (text-forms text) (flatten formals) '() '()
                                             (text-scope text) call)))
                 (cons steady? (and steady? others-end? (list? formals)
                                    (falls? formals calls (predicate-type p) (text-scope text))))))
             ;; a badly written text gets its complaint elsewhere
             (set! passed (list id))
             (let ((answer (or (attempt answer-now) '(#f . #f))))
               (if (null? path) (set! looked-at (cons (cons id (cons answer passed)) looked-at)))
               (set! passed (append passed earlier))
               answer))))
        (else '(#f . #f))))
(define (reads-field b)            ; the entry b of a name: does it read a field that never changes?
  (and (eq? (car b) 'procedure) (tagged? (second b) 'rule) (fourth (second b)) #t))
;; in one place every call inside gets a part of what this call got, or a smaller natural number
(define (falls? formals calls type sc)
  (or (null? calls)
      (any? (lambda (i)
              (let ((x (list-ref formals i))
                    (natural? (and type (fits? (second (list-ref (fn-params type) i))
                                               (parse 'Natural types-only)))))
                (define (less? e)
                  (let ((b (and (pair? e) (identifier? (car e)) (lookup (car e) sc))))
                    (and b (eq? (car b) 'procedure)
                         (or (and (or (reads-field b) (memq (cddr b) paths))
                                  (or (eq? (second e) x) (less? (second e))))
                             (and natural? (eq? (cddr b) '-) (= 3 (length e)) (eq? (second e) x)
                                  (whole? (third e)) (> (third e) 0))))))
                (every? (lambda (c)
                          (and (not (memq x (car c))) (= (length (cdr c)) (length formals))
                               (less? (list-ref (cdr c) i))))
                        calls)))
            (count-from 0 formals))))

(define (steady-forms? es locals inner loops sc call)
  (every? (lambda (e) (steady-form? e locals inner loops sc call)) es))
;; loops: names of the loops around e, which are looked at anyway
(define (steady-form? e locals inner loops sc call)
  (define (go e) (steady-form? e locals inner loops sc call))
  (cond ((memq e loops) #f)             ; as a value; who knows what is done with it
        ((identifier? e)
         (or (memq e locals)
             (let ((b (lookup e sc)))
               (and b (or (memq (car b) '(variable result))
                          (and (eq? (car b) 'later) (cdr b))        ; it is never assigned
                          (and (eq? (car b) 'procedure) (call (cddr b) '() inner)))))))
        ((not (pair? e)) #t)
        ((not (identifier? (car e))) #f)
        ((memq (car e) loops) (and (call 'loop '() inner) (every? go (cdr e))))
        ((memq (car e) locals) #f)      ; who knows what it does
        (else
         (let ((b (lookup (car e) sc)))
           (case (and b (car b))
             ((procedure)
              (and (every? go (cdr e))
                   (cond ((reads-field b) #t)
                         ((memq (cddr b) '(eq? eqv? memq memv assq assv)) (one-of-a-kind? e sc))
                         (else (call (cddr b) (cdr e) inner)))))
             ((syntax) (go (expand e (cdr b)
                                   (fold (lambda (x sc) (with-name x '(local) sc)) sc
                                         (append loops locals)))))
             ((special)
              (let ((form (cdr b))
                    (inside (lambda (names loops es)
                              (steady-forms? es (append names locals) (append names inner)
                                             (filter (lambda (x) (not (memq x names))) loops)
                                             sc call))))
                (cond ((memq form (list type-quote type-line-form)) #t)
                      ((memq form (list type-if type-and type-or type-when type-unless type-begin))
                       (every? go (cdr e)))
                      ((eq? form type-cond)
                       (every? (lambda (c)
                                 (every? (lambda (e) (or (is-form? e type-else sc) (go e))) c))
                               (cdr e)))
                      ((and (eq? form type-let) (identifier? (second e)))
                       (and (every? go (map second (third e)))
                            (inside (map car (third e)) (cons (second e) loops) (cdddr e))))
                      ((eq? form type-let) (and (every? go (map second (second e)))
                                                (inside (map car (second e)) loops (cddr e))))
                      ((eq? form type-let*)
                       (let next ((bs (second e)) (locals locals) (inner inner) (loops loops))
                         (define (here es) (steady-forms? es locals inner loops sc call))
                         (if (null? bs) (here (cddr e))
                             (let ((x (caar bs)))
                               (and (here (cdar bs))
                                    (next (cdr bs) (cons x locals) (cons x inner)
                                          (filter (lambda (y) (not (eq? x y))) loops)))))))
                      (else #f))))
             (else #f))))))

;; eq? and its relatives.  Two pairs with the same parts can differ for them, and two large numbers
;; for eq?.  So one side has to be a constant of which there is only one.
(define (one-of-a-kind? e sc)           ; e: a call of one of them
  (define name (cddr (lookup (car e) sc)))
  (define (constant e)                  ; (datum), or ()
    (cond ((identifier? e) '()) ((not (pair? e)) (list e))
          ((and (is-form? (car e) type-quote sc) (pair? (cdr e))) (list (strip (second e))))
          (else '())))
  (define (one? d)
    (or (symbol? d) (boolean? d) (null? d)
        (and (memq name '(eqv? memv assv)) (or (number? d) (char? d)))))
  (define (each? l)                     ; the elements that it looks through, or their keys
    (define key (if (memq name '(assq assv)) (lambda (d) (and (pair? d) (one? (car d)))) one?))
    (and (list? l) (every? key l)))
  (and (= 3 (length e))
       (let ((a (constant (second e))) (b (constant (third e))))
         (or (and (pair? a) (one? (car a)))
             (and (pair? b) ((if (memq name '(eq? eqv?)) one? each?) (car b)))))))

;;; What an answer means: what is known if (p o ...) says yes, and what if it says no; from one look
;;; at the text of p.  Answers of p to other arguments, further down, are only facts.
(define meanings '())                   ; (((id o ...) yes . no) ...)
(define (meaning id os)                 ; (yes . no), or #f
  (cond ((symbol? id) #f)
        ((assoc (cons id os) meanings) => (lambda (m) (if (cdr m) (used! id)) (cdr m)))
        (else
         (let* ((p (assv id predicates)) (type (and p (predicate-type p))) (waiting not-yet)
                (m (and type (cdr (ask-about id)) (not (fn-rest type))
                        (every? (lambda (l) (same-length? l os))
                                (list (fn-params type) (text-formals (second p))))
                        (begin (set! not-yet '())
                               ;; the parameters of the test are no names for what it is asked about
                               (without-naming os (lambda () (read-meaning (second p) type os)))))))
           (set! not-yet waiting)
           (set! meanings (cons (cons (cons id os) m) meanings))
           (if m (used! id))
           m))))
(define (same-length? a b) (and (list? a) (= (length a) (length b))))
(define (read-meaning text type os)     ; type: that of its type line
  (looking 0
    (lambda ()
      (let* ((limit counter) (names (map (lambda (p o) (cons (first p) o)) (fn-params type) os))
             (sc (fold (lambda (p o sc) (assume (list 'is o (substitute names (second p))) sc))
                       (text-scope text) (fn-params type) os))
             (sc (and sc (fold (lambda (x o sc) (with-name x (cons 'variable o) sc)) sc
                               (text-formals text) os)))
             (r (and sc (parameterize ((nothing-runs? #t))
                          (attempt (lambda () ((text-run text) sc #f)))))))
        (and r (cons (weaker (conj (result-after r) (result-then r)) limit)
                     (weaker (conj (result-after r) (result-else r)) limit)))))))
