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
;;; then only there where it stands.
(define kept '())                       ; ((call/cc . in-a-procedure?) ...): those of this program that
                                        ; keep their k; or ((elsewhere . in-a-procedure?)), if only other
                                        ; code does that was checked, and that this program can call
(define kept-elsewhere '())             ; the same for that code
(define kept-in-a-form '())             ; and for all forms that `typed` has accepted
(define keepers '())                    ; ((library . kept) ...), also for what these import
(define (in-a-procedure? kept) (any? cdr kept))
(define groups #f)                      ; of a program in a file: the items of each of its forms.  Of a
                                        ; library all of them together, and of a typed form this is #f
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
  (look e #f))
;; For the top of a program.  This comes before all else: a test in a type can read these variables.
(define (look-for-kept! items sc)
  (define inside
    (with-names (append (map (lambda (x) (list x 'own)) (append-map item-names items)) (scope-names sc)) sc))
  (set! kept (append (append-map (lambda (i) (find-kept (item-expression i) inside)) items)
                     (map (lambda (k) (cons 'elsewhere (cdr k))) kept-elsewhere)))
  (mark-those-that-run-again! items #t inside))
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
         (not (memq f '(force eval load exit emergency-exit raise raise-continuable)))))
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
(define (mark-those-that-run-again! items top? sc)
  (define makers (map (lambda (i) (maker-of (item-form i))) (filter (kind? 'record) items)))
  (define (calls? i)
    (and ((kind? 'expression 'value 'values) i) (calls-something? (item-expression i) makers sc)))
  (define (takes? i)                    ; can a continuation be taken here that is kept?
    (if (in-a-procedure? kept) (calls? i)
        (and ((kind? 'expression 'value 'values) i) (pair? (find-kept (item-expression i) sc)))))
  (define (always-the-same? i)
    (let ((e (item-expression i)))
      (and ((kind? 'value) i) (or (form-of? e 'quote) (not (or (pair? e) (symbol? e)))))))
  (define (mark-from! items how)
    (for-each (lambda (i)
                (if (and ((kind? 'value 'values 'record) i) (not (always-the-same? i)))
                    (set-item-again! i how)))
              items))
  (define (from p items) (cond ((null? items) '()) ((p (car items)) items) (else (from p (cdr items)))))
  (if (and (pair? kept) (not (and top? groups))) (mark-from! (from takes? items) 'again))
  (if (and (pair? kept) top? groups)
      (let next ((gs groups) (before? (pair? kept-elsewhere)))
        (if (pair? gs)
            (let* ((these (filter (lambda (i) (memq (item-form i) (car gs))) items))
                   (taken (from takes? these)) (left (from calls? these)))
              (mark-from! taken 'again)
              (if (and before? (pair? left))
                  (for-each (lambda (i) (if (pair? (item-names i)) (set-item-again! i 'never)))
                            (if ((kind? 'expression) (car left)) (cdr left) left)))
              (next (cdr gs) (or before? (pair? taken))))))))
(define (gets-another-value? i) (and (item-again i) ((kind? 'value 'values) i)))
;; What is wrong with an item that was marked, if it stands at the top or makes a record type.
(define (look-at-the-mark! i b)
  (define x (if (pair? (item-names i)) (car (item-names i)) #f))
  (define (where)
    (let ((k (or (any? (lambda (k) (and (cdr k) k)) kept) (car kept))))
      (if (eq? 'elsewhere (car k)) "it is kept by other code that was checked"
          (list "it is kept by" (code (car k))))))
  (define (comes-back . line)
    (wrong (append '("a continuation can come back to a place before this, and then") line) (where)))
  (cond ((not (item-again i)))
        ((eq? 'never (item-again i))
         (wrong (list "a continuation can leave this" (if loads? "library" "form") "for ever, and"
                      (list-of-names (item-names i)) "has no value then: a system goes on with the next form of the"
                      (if loads? "program" "file"))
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
    (and d (item-again (definition-item d)) (not (any? (lambda (p) (eq? x (cdr p))) assigned)))))
