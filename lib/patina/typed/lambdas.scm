;;; Procedures.  If it is known what a lambda is needed for, then its parameters are what it will be
;;; given, and its body has to give what is needed.  Otherwise it can be given anything.
(define (look-at-lambda e sc want) (look-at-clauses (list (cdr e)) sc want look-at-body))
(define (look-at-case-lambda e sc want) (look-at-clauses (cdr e) sc want look-at-body))
(define (look-at-clauses cs sc want read)       ; cs: ((formals form ...) ...)
  (let* ((ms (if want (filter (lambda (m) (tagged? m 'fn 'both)) (kinds-in want)) '()))
         (fs (cond ((or (null? ms) (pair? (cdr ms)))
                    (map (lambda (c) (for-anything (car c))) cs))
                   ((tagged? (car ms) 'both) (cdar ms))
                   (else ms)))
         (ts (map-in-order (lambda (f) (look-as f cs sc read)) fs)))
    (value (if (null? (cdr ts)) (car ts) (cons 'both ts)))))
(define (for-anything formals)          ; its result, #f, says that nobody knows what is needed
  (let ((params (map (lambda (x) 'any) (names-of formals))) (rest? (not (list? formals))))
    (make-fn '() (if rest? (cdr params) params) (and rest? 'any) #f
             (and (pair? formals) (list 'any none)))))

;; The type of the procedure, when it is used as an f.  If f is an (All (A) ...), then A is the name
;; of a type inside of the procedure.  read looks at a clause: `look-at-body`, or see `text-value`.
(define (look-as f cs sc read)
  (let* ((names (map spelling (fn-vars f))) (ids (map fresh names)) (f (instance f ids))
         (params (fn-params f)) (rest (fn-rest f))
         (sc (fold (lambda (b sc) (with-name (car b) (cdr b) sc)) sc
                   (map (lambda (name id) (list name 'type 0 (list 'var id))) names ids))))
    (let next ((left cs) (found '()))   ; found: what each of these gives, and what its test says
      (cond ((null? left)
             (complain
              (list (string-append "this has to take "
                                   (cond ((not rest) (counted (length params) "argument"))
                                         ((null? params) "any number of arguments")
                                         (else (string-append (counted (length params) "argument")
                                                              " or more")))
                                   ", and does not.  The type for it is")
                    (code (show f))))
             f)
            ((types-for (caar left) params rest)
             => (lambda (ts)
                  (let ((found (cons (read (car left) ts f sc) found)))
                    (if (not (takes-all? (caar left) params rest)) (next (cdr left) found)
                        (make-fn ids params rest (join* (map first found))
                                 (if (null? (cdr found)) (second (car found)) (fn-test f)))))))
            (else (next (cdr left) found))))))
(define (types-for formals params rest)         ; of the names, or #f if it takes another number
  (cond ((null? formals) (and (null? params) '()))
        ((symbol? formals) (list (fold pair-type (if rest (list-of rest) 'null) (reverse params))))
        ((or (pair? params) rest)
         (let ((more (types-for (cdr formals) (if (pair? params) (cdr params) '()) rest)))
           (and more (cons (if (pair? params) (car params) rest) more))))
        (else #f)))
(define (takes-all? formals params rest)        ; and so the next clauses are not needed
  (cond ((symbol? formals) #t) ((null? formals) (not rest))
        (else (and (pair? params) (takes-all? (cdr formals) (cdr params) rest)))))

(define (look-at-body c ts f sc)        ; c: (formals form ...), and ts the types of the names
  (let* ((xs (names-of (car c))) (forms (map (lambda (x) (cdr c)) xs))
         (untyped? (and (not (fn-result f)) (or (name-of-clause c) (loop-of-clause c) #t)))
         (vs (map (lambda (x) (new-variable x (cdr c) untyped?)) xs))
         (rs (map (lambda (x t) (with-object x (value t))) xs ts))
         (r (begin
              (settled vs
                (lambda ()
                  (with-variables xs vs forms rs (map result-after rs) sc
                    (lambda (sc) (body (cdr c) sc (fn-result f)))))))))
    (define (says)                      ; the test
      (let-values (((o x) (if (pair? (car c)) (values (result-object (car rs)) (caar c))
                              (values (list 'car (result-object (car rs))) (list 'car (car c))))))
        (parameterize ((place (last c))) (tested r o x (fn-test f) (learn r sc)))))
    (list (result-type r) (and (fn-test f) (says)))))
;; The body has the result r.  Does it say of the first argument, that is o, that it is an A after a
;; true value, and no B after #f?  The answer says as much as is known.
(define (tested r o x test sc)          ; or it is #f, if the answer says nothing
  (let* ((a (first test)) (b (second test))
         (yes-scope (assume (result-then r) sc)) (no-scope (assume (result-else r) sc))
         (t (if yes-scope (type-of o yes-scope) none))
         (b2 (if (assume (list 'is o t) no-scope) b (join t b))))
    (if (assume (list 'isnt o a) yes-scope)     ; if this can be, then nobody can be sure
        (complain (list "this can say yes, and I cannot see that" (code x) "is" (code (show a))
                        "then")))
    (if (assume (list 'is o b) no-scope)
        (complain (list "this can say no, and I cannot see that" (code x) "is not" (code (show b))
                        "then")
                  "if a no is to say nothing, write / Nothing at the end of the type"))
    (and sc (not (and (none? b2) (equal? t (type-of o sc)))) (list t b2))))
