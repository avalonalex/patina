;;; Continuations that somebody keeps.  When (call/cc (lambda (k) ...)) is over, nobody can call this k
;;; any more, if the program has only called it inside.  But if it has stored it or handed it on, then
;;; k can come back to this place at any time, and all that stands after it runs once more:
;;;
;;;   (define x (call/cc (lambda (k) (set! back (lambda (v) (k v))) "a")))
;;;   (define y (if first? 1 "b"))
;;;
;;; The variables of a let are new ones then.  But x and y are the same as before, and get another
;;; value, although no set! stands anywhere.  So they are variables that somebody assigns, see
;;; cells.scm.  And a record type is made again, and the old records are none of the new type.
;;;
;;; If this call/cc stands in a procedure, then k can be taken wherever something calls a procedure.  If not,
;;; then only there where it stands.  A typed form can stand in a procedure, and then all that is in it does.
(define kept '())                       ; ((call/cc . in-a-procedure?) ...): those of this program that
                                        ; keep their k; or ((elsewhere . in-a-procedure?)), if only other
                                        ; code does that was checked, and that this program can call
(define kept-elsewhere '())             ; the same for that code
(define kept-in-a-form '())             ; and for all forms that `typed` has accepted
(define loaded '())                     ; for each library that was checked: (library those-that-it-imports
                                        ; kept calls?).  All of them, also what these import
(define calls-at-the-top? #f)           ; does this program call something of which nobody knows what it does?
(define (in-a-procedure? kept) (any? cdr kept))
(define in-a-procedure-itself? #f)      ; can this typed form stand in one?  See `runs-first?` in known.scm
(define groups #f)                      ; of a file: the items of each of its forms.  Of a typed form #f
(define loads? #f)                      ; is it a library, which somebody loads?

;; Here all names are different, see expand.scm, so k is this k everywhere.
(define (find-kept e sc)
  (define (call/cc? e)
    (any? (lambda (name) (standard? e name sc)) '(call/cc call-with-current-continuation)))
  (define (look e inside?)              ; inside?: in a procedure
    (cond ((call/cc? e) (list (cons e #t)))     ; it has another name, or goes somewhere
          ((not (pair? e)) '())
          ((form-of? e 'quote ': 'define-type) '())
          ((form-of? e 'ann 'trust) (look (second e) inside?))
          ((form-of? e 'quasiquote 'case) (each (code-in e) inside?))
          ((and (not inside?) (or (form-of? e 'lambda 'case-lambda 'delay 'delay-force)
                                  (and (form-of? e 'define) (pair? (cdr e)) (pair? (second e)))))
           (each (cdr e) #t))
          ;; a loop whose name goes somewhere is a procedure too
          ((and (not inside?) (form-of? e 'let) (pair? (cdr e)) (symbol? (second e)) (pair? (cddr e))
                (not (only-called-in? (list (second e)) (cdr (cddr e)) sc)))
           (append (look (third e) #f) (each (cdr (cddr e)) #t)))
          ((and (call/cc? (car e)) (list? e) (= 2 (length e)) (form-of? (second e) 'lambda)
                (list? (second (second e))) (= 1 (length (second (second e)))))
           (if (only-called-in? (second (second e)) (cddr (second e)) sc)
               (each (cddr (second e)) inside?)
               (list (cons e inside?))))
          (else (each e inside?))))
  (define (each es inside?)
    (if (pair? es) (append (look (car es) inside?) (each (cdr es) inside?)) (look es inside?)))
  (look e in-a-procedure-itself?))
(define (code-in e)                     ; the rest of a template, or of a `case`, is data
  (define (in-template d depth)
    (cond ((vector? d) (in-template (vector->list d) depth))
          ((not (pair? d)) '())
          ((form-of? d 'quasiquote) (in-template (cdr d) (+ depth 1)))
          ((not (form-of? d 'unquote 'unquote-splicing))
           (append (in-template (car d) depth) (in-template (cdr d) depth)))
          ((= depth 1) (cdr d))
          (else (in-template (cdr d) (- depth 1)))))
  (if (form-of? e 'case) (cons (second e) (append-map cdr (cddr e))) (in-template (second e) 1)))
;; For the top of a program.  This comes before all else: a test in a type can read these variables.
(define (look-for-kept! items sc)
  (define inside
    (with-names (append (map (lambda (x) (list x 'own)) (append-map item-names items)) (scope-names sc)) sc))
  (define with-code (filter (lambda (i) (not ((kind? 'line 'belief) i))) items))   ; the others have types
  (set! kept (append (append-map (lambda (i) (find-kept (item-expression i) inside)) with-code)
                     (map (lambda (k) (cons 'elsewhere (cdr k))) kept-elsewhere)))
  (set! calls-at-the-top? (any? (calling-items items inside) items))
  (mark-at-the-top! items inside))
;; Is each k of ks only called in e, and this before e is over?  What stands in a lambda is for later, but
;; not if it goes to a procedure that calls it now.  A loop that calls k is like k itself.
(define (only-called-in? ks body sc)    ; an (ann k T) that is not the last of it is only a line about k
  (every? (lambda (e) (or (and (form-of? e 'ann) (memq (second e) ks) (not (eq? e (last body))))
                          (only-called? ks e sc)))
          body))
(define (only-called? ks e sc)
  (define (fine? e) (only-called? ks e sc))
  (define (all? es) (every? fine? es))
  (define (body? es) (only-called-in? ks es sc))
  (define (none-of-them? e) (not (any? (lambda (k) (mentions? k e)) ks)))
  (define (now? e)                      ; e is called before the call around it is over
    (cond ((memq e ks) #t)
          ((form-of? e 'lambda) (body? (cddr e)))
          (else (fine? e))))
  (define (bindings bs more) (and (all? (map second bs)) (body? more)))
  (define (clauses cs)                  ; of a cond: a test that stands alone is the value, too
    (every? (lambda (c) (all? c)) cs))
  (cond ((none-of-them? e) #t)
        ((not (and (pair? e) (list? e))) #f)
        (else
         (case (car e)
           ((if and or when unless set! assert) (all? (cdr e)))
           ((begin) (body? (cdr e)))
           ((ann trust) (fine? (second e)))
           ((define) (and (symbol? (second e)) (fine? (third e))))
           ((define-values) (fine? (third e)))
           ((let let* let-values let*-values)
            (if (symbol? (second e))    ; a loop
                (and (all? (map second (third e)))
                     (only-called-in? (cons (second e) ks) (cdr (cddr e)) sc))
                (bindings (second e) (cddr e))))
           ((parameterize) (and (every? all? (second e)) (all? (cddr e))))
           ((cond) (clauses (cdr e)))
           ((case) (and (fine? (second e)) (clauses (map cdr (cddr e)))))
           ((quasiquote) (all? (code-in e)))
           ((guard) (and (clauses (cdr (second e))) (all? (cddr e))))
           (else
            (let ((n (and (symbol? (car e)) (any? (lambda (p) (and (standard? (car e) (car p) sc) (cdr p)))
                                                  called-now))))
              (cond (n (and (every? now? (first-ones (cdr e) (min n (length (cdr e)))))
                            (all? (list-tail (cdr e) (min n (length (cdr e)))))))
                    ((memq (car e) ks) (all? (cdr e)))
                    ((and (symbol? (car e)) (eq? 'word (car (or (lookup (car e) sc) '(#f))))) #f)
                    (else (all? e)))))))))
(define called-now                      ; so many of the first arguments are called, and not kept
  '((for-each . 1) (map . 1) (vector-for-each . 1) (vector-map . 1) (string-for-each . 1)
    (string-map . 1) (apply . 1) (dynamic-wind . 3) (with-exception-handler . 2) (call-with-values . 2)))

;;; Can this call something of which nobody knows what it does?  All is well if it only calls simple
;;; procedures of standard Scheme.
(define (calls-something? e makers sc)  ; makers: they make the records of this block
  (define (none? . es) (not (any? (lambda (e) (calls-something? e makers sc)) es)))
  (define (first-order? t)
    (case (tag t) ((fn) (not (mentions? 'fn (cdr t)))) ((both) (every? first-order? (cdr t))) (else #f)))
  (define (simple? f)
    (and (assq f standard-procedures) (standard? f f sc) (first-order? (type-in-table f))
         (not (memq f '(force eval load environment exit emergency-exit raise raise-continuable)))))
  (not (or (not (pair? e))
           (form-of? e 'quote 'lambda 'case-lambda 'delay 'delay-force)
           (and (list? e)
                (cond ((form-of? e 'if 'begin 'and 'or 'when 'unless) (apply none? (cdr e)))
                      ((form-of? e 'ann 'trust) (none? (second e)))
                      ((form-of? e 'set!) (none? (third e)))
                      ((form-of? e 'define) (or (pair? (second e)) (none? (third e))))
                      ((form-of? e 'let 'let*)
                       (and (not (symbol? (second e)))
                            (apply none? (append (map second (second e)) (cddr e)))))
                      ((symbol? (car e))
                       (and (or (memq (car e) makers) (simple? (car e)) (makes-record? (car e) sc))
                            (apply none? (cdr e))))
                      (else #f))))))

;;; Those items of a block that can run again are marked.  Of a program in a file, only the one form comes
;;; back in which the continuation was taken: the system reads one form after the other, and goes on
;;; with the first that it has not read.  So the one that has called the continuation is never finished.
;; In a library Patina does the same, and in chibi and Gauche all the rest of the library runs again.
(define (mark-at-the-top! items sc)
  (define calls? (calling-items items sc))
  (define (takes? i)                    ; can a continuation be taken here that is kept?
    (if (in-a-procedure? kept) (calls? i)
        (and ((kind? 'expression 'value 'values) i) (pair? (find-kept (item-expression i) sc)))))
  (define (mark-from! items how)
    (for-each (lambda (i)
                (if (and ((kind? 'value 'values 'record) i) (not (same-each-time? i)))
                    (set-item-again! i how)))
              items))
  (define (left-for-ever! items)        ; from the first that calls something
    (let ((left (from calls? items)))
      (if (pair? left)
          (for-each (lambda (i) (if (pair? (item-names i)) (set-item-again! i 'never)))
                    (if ((kind? 'expression) (car left)) (cdr left) left)))))
  (if (and (pair? kept) (or loads? (not groups))) (mark-from! (from takes? items) 'again))
  ;; who goes back to a place outside of a library leaves all of it, and nobody gets what it exports: not
  ;; what stands before the call either, and no macro
  (if (and loads? (pair? kept-elsewhere))
      (let ((left (from calls? items))) (if (pair? left) (set-item-again! (car left) 'outside))))
  (if (and (pair? kept) groups)
      (let next ((gs groups) (before? (pair? kept-elsewhere)))
        (if (pair? gs)
            (let* ((these (filter (lambda (i) (memq (item-form i) (car gs))) items))
                   (taken (from takes? these)))
              (mark-from! taken 'again)
              (if (and before? (not (and loads? (pair? kept-elsewhere)))) (left-for-ever! these))
              (next (cdr gs) (or before? (pair? taken))))))))
;; In a body nobody knows who calls the procedure, and what it gets from there: the code that keeps a
;; continuation can come later, in another form or another file.  So it is always looked at as if somebody
;; did.  But the second value of x does no harm if x is only read before something else is called.  Then
;; all that was found out about the first value is found out again.
(define (mark-in-a-body! items sc)
  (define calls? (calling-items items sc))
  (define makers (makers-in items))
  (define (elsewhere? x later)          ; in a procedure above, or in its own definition?
    (any? (lambda (j) (and (not (memq j later)) (mentions? x (item-expression j)))) items))
  (let next ((l (from calls? items)))
    (if (pair? l)
        (let ((i (car l)))
          (if (or ((kind? 'record) i)
                  (and ((kind? 'value 'values) i) (not (same-each-time? i))
                       (any? (lambda (x) (or (elsewhere? x (cdr l))
                                             (read-later? x (map item-expression (cdr l)) makers sc)))
                             (item-names i))))
              (set-item-again! i 'again))
          (next (cdr l))))))
;; Can one of these expressions, which run one after the other, read x when something was called before?
(define (read-later? x es makers sc)
  (define (mentioned? e) (mentions? x e))
  (define (calls? e) (calls-something? e makers sc))
  (define (all es called?)              ; #f if x is read too late, or else: has something been called?
    (cond ((null? es) (if called? 'called 'nothing))
          ((not (pair? es)) #f)
          (else (let ((r (one (car es) called?))) (and r (all (cdr es) (eq? r 'called)))))))
  (define (each-of ess called?)         ; one of these runs
    (let ((rs (map (lambda (es) (all es called?)) ess)))
      (and (every? (lambda (r) r) rs) (if (memq 'called rs) 'called 'nothing))))
  (define (one e called?)
    (cond ((not (mentioned? e)) (if (or called? (calls? e)) 'called 'nothing))
          (called? #f)
          ((eq? x e) 'nothing)
          ((not (list? e)) #f)
          ((form-of? e 'if)
           (let ((r (one (second e) #f))) (and r (each-of (map list (cddr e)) (eq? r 'called)))))
          ((form-of? e 'begin 'and 'or 'when 'unless) (all (cdr e) #f))
          ((form-of? e 'cond) (clauses (cdr e) #f))
          ((form-of? e 'ann 'trust) (one (second e) #f))
          ((form-of? e 'define) (if (pair? (second e)) #f (one (third e) #f)))
          ((and (form-of? e 'let 'let*) (not (symbol? (second e))))
           (let ((values (map second (second e))))
             (if (or (form-of? e 'let*) (null? values) (null? (cdr values)))
                 (all (append values (cddr e)) #f)
                 (let ((r (in-any-order values))) (and r (all (cddr e) (eq? r 'called)))))))
          ((or (not (symbol? (car e))) (eq? 'word (car (or (lookup (car e) sc) '(#f))))) #f)
          (else (and (in-any-order e) (if (calls? e) 'called 'nothing))))) ; and then the call
  (define (in-any-order es)             ; chibi begins with the last
    (cond ((not (any? calls? es)) (and (every? (lambda (e) (one e #f)) es) 'nothing))
          ((any? mentioned? es) #f)
          (else 'called)))
  (define (clauses cs called?)
    (cond ((null? cs) (if called? 'called 'nothing))
          ((or (not (list? (car cs))) (null? (car cs)) (memq '=> (car cs))) #f)
          ((eq? 'else (caar cs)) (all (cdar cs) called?))
          (else (let ((r (one (caar cs) called?)))
                  (and r
                       (let ((this (all (cdar cs) (eq? r 'called))) (rest (clauses (cdr cs) (eq? r 'called))))
                         (and this rest (if (memq 'called (list this rest)) 'called 'nothing))))))))
  (not (all es #f)))
(define (from p items) (cond ((null? items) '()) ((p (car items)) items) (else (from p (cdr items)))))
(define (makers-in items) (map (lambda (i) (maker-of (item-form i))) (filter (kind? 'record) items)))
(define (calling-items items sc)
  (define makers (makers-in items))
  (lambda (i) (and ((kind? 'expression 'value 'values) i) (calls-something? (item-expression i) makers sc))))
(define (same-each-time? i)
  (let ((e (item-expression i)))
    (and ((kind? 'value) i) (or (form-of? e 'quote) (not (or (pair? e) (symbol? e)))))))
(define (gets-another-value? i) (and (item-again i) ((kind? 'value 'values) i)))
;; What is wrong with an item that was marked, if it stands at the top or makes a record type.
(define (look-at-the-mark! i b)
  (define x (if (pair? (item-names i)) (car (item-names i)) #f))
  (define (where)
    (let ((k (or (any? (lambda (k) (and (cdr k) k)) kept) (and (pair? kept) (car kept)))))
      (cond ((not k) "nobody knows who keeps one, and what is called here")
            ((eq? 'elsewhere (car k)) "it is kept by other code that was checked")
            (else (list "it is kept by" (code (car k)))))))
  (define (comes-back . line)
    (wrong (append '("a continuation can come back to a place before this, and then") line) (where)))
  (cond ((not (item-again i)))
        ((eq? 'outside (item-again i))
         (wrong (list "this can call a continuation that goes back to a place outside of this library, and then the"
                      "library is never loaded to its end: nobody gets what it exports")
                (where) "do not call anything that can do this while the library is loaded"))
        ((eq? 'never (item-again i))
         (wrong (list "a continuation can leave this form for ever, and"
                      (list-of-names (item-names i)) "has no value then: a system goes on with the next form of the"
                      (if loads? "library" "file"))
                (where)
                (if loads? "do not call anything that can do this while the library is loaded"
                    "put this and all that needs it into one (let () ...)")))
        ((eq? 'record (item-kind i)) (comes-back "this makes another type: define it further up"))
        ((block-top? b)
         (for-each (lambda (x)
                     (if (not (definition-line (definition-of x b)))
                         (comes-back (code x) "gets another value:" needs-a-line (code (list ': x '...)))))
                   (item-names i)))))
;; Is there no set! for the variable x, and it gets another value all the same?
(define (only-again? x sc)
  (let ((d (defined-in-program x sc)))
    (and d (item-again (definition-item d)) (not (memq x assigned)))))

;;; Libraries.  While b is loaded it calls a procedure of c, and a has put something into c that calls the
;;; continuation which a keeps.  Then b is left, and never loaded to its end.  Neither a nor b can know
;;; that, but who imports both can.
(define (note-loaded! library imported)
  (define own (filter (lambda (l) (assq l loaded)) imported))
  (set! loaded
        (cons (list library (once-each-item (append own (append-map (lambda (l) (second (assq l loaded))) own)))
                    kept calls-at-the-top?)
              loaded)))
(define (look-at-loading! imported)
  (define all
    (once-each-item (append-map (lambda (l) (let ((e (assq l loaded))) (if e (cons l (second e)) '()))) imported)))
  (define (uses a) (second (assq a loaded)))
  (define (bad? a b)                    ; what have the two in common?
    (and (not (eq? a b)) (pair? (third (assq a loaded))) (fourth (assq b loaded))
         (not (memq b (uses a))) (not (memq a (uses b)))
         (any? (lambda (c) (and (memq c (uses b)) c)) (uses a))))
  (for-each (lambda (b)
              (any? (lambda (a)
                      (let ((c (bad? a b)))
                        (if c (complain (list (code (library-name a)) "keeps a continuation, and" (code (library-name b))
                                              "calls something while it is loaded.  Both use" (code (library-name c))
                                              "so it can happen that" (code (library-name b)) "is left for ever")
                                        "do not call anything in a library while it is loaded"))
                        c))
                    all))
            all))
