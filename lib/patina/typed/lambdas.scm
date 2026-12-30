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
;; of a type inside of the procedure, and not that of a variable from outside.  In a file such a one
;; can have another name than it was written with.  read looks at a clause: `look-at-body`, or see
;; `text-value`.
(define (look-as f cs sc read)
  (let* ((names (map spelling (fn-vars f))) (ids (map fresh names)) (f (instance f ids))
         (params (fn-params f)) (rest (fn-rest f))
         (sc (fold (lambda (b sc) (with-name (car b) (cdr b) sc)) sc
                   (apply append (map (lambda (name id)
                                        (map (lambda (x) (list x 'type 0 (list 'var id)))
                                             (cons name (private-variables-of name))))
                                      names ids)))))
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
                                 (if (null? (cdr found)) (second (car found)) (fn-test f))
                                 (fn-names f))))))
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
  (let* ((limit (fresh 'body)) (xs (names-of (car c)))
         (untyped? (and (not (fn-result f)) (or (name-of-clause c) (loop-of-clause c) #t)))
         (vs (map (lambda (x) (new-variable x untyped?)) xs))
         (rs (values-given (car c) xs ts f)) (places (places-of (car c) rs f))
         (r (begin
              (settled vs
                (lambda ()
                  (with-variables xs vs rs (map result-after rs) sc
                    (lambda (sc)
                      (body (cdr c) sc (with-objects-in-type places (fn-result f))))))))))
    (define (says)                      ; the test
      (let-values (((o x) (if (pair? (car c)) (values (result-object (car rs)) (caar c))
                              (values (list 'car (result-object (car rs))) (list 'car (car c))))))
        (parameterize ((place (last c)))
          (tested r o x (map (lambda (t) (with-objects-in-type places t)) (fn-test f))
                  (learn r sc)))))
    (define (outside t) (seen-from-outside t places limit))
    (list (outside (result-type r)) (let ((test (and (fn-test f) (says)))) (and test (map outside test))))))
;; What the names in the type of a procedure stand for in its body: ((id . object) ...).  A type
;; can mention the parameters before it, so they are given one after the other.
(define (values-given formals xs ts f)
  (let next ((xs xs) (ts ts) (rs '()))
    (if (null? xs) (reverse rs)
        (let* ((o (result-object (with-object (car xs) (value 'any)))) (rs (cons (named o 'any) rs))
               (t (with-objects-in-type (places-of formals (reverse rs) f) (car ts))))
          (next (cdr xs) (cdr ts) (cons (named o t) (cdr rs)))))))
(define (named o t)
  (let ((r (value t))) (make-result t (result-then r) (result-else r) (list 'is o t) o)))
(define (places-of formals rs f)        ; what the name of the rest has no room for is in its list
  (let next ((ids (fn-names f)) (formals formals) (os (map result-object rs)))
    (cond ((null? ids) '())
          ((null? os) (map (lambda (id) (cons id (fresh 'argument))) ids))
          ((pair? formals) (cons (cons (car ids) (car os)) (next (cdr ids) (cdr formals) (cdr os))))
          (else (map cons ids (places-in (car os) (numbers-below (length ids))))))))
;; And back: of what else was in the body, nobody outside knows what it is at the next call.
(define (seen-from-outside t places limit)
  (forgotten limit
    (with-objects-in-type (map (lambda (p) (cons (cdr p) (car p))) places) t) #t))
;; The body has the result r.  Does it say of the first argument, that is o, that it is an A after a
;; true value, and no B after #f?  The answer says as much as is known.
(define (tested r o x test sc)          ; or it is #f, if the answer says nothing
  (let* ((a (first test)) (b (second test))
         (yes-scope (assume (result-then r) sc)) (no-scope (assume (result-else r) sc))
         (t (if yes-scope (type-of o yes-scope) none))
         (b2 (if (assume (list 'is o t) no-scope) b (join t b)))
         (never-else? (not (assume (list 'isnt o a) yes-scope)))    ; if it can be, only a size can say more
         (sure? (or never-else? (has-type? o a yes-scope)))
         (then (if (and sure? (not never-else?)) a t)))
    (if (not sure?)
        (complain (list "this can say yes, and I cannot see that" (code x) "is" (code (show a))
                        "then")))
    (if (assume (list 'is o b) no-scope)
        (complain (list "this can say no, and I cannot see that" (code x) "is not" (code (show b))
                        "then")
                  "if a no is to say nothing, write / Nothing at the end of the type"))
    (and sc (not (and (none? b2) (equal? then (type-of o sc)))) (list then b2))))
