;;; Facts are (is o A), (isnt o A), (and f ...) and (or f ...).  Here o is an object, a name for a
;;; value that never changes: the number of a variable that nobody assigns; (car o) or (cdr o),
;;; because a pair never changes here; or (values o ...) for several values.  So a fact stays true.
;;; One about (car o) also says that o is a pair, as somebody has just taken its car.
(define yes '(and))                     ; what is always so
(define no '(or))                       ; what never is
(define (conj . fs) (combined 'and no fs))
(define (disj . fs) (combined 'or yes fs))
(define (combined tag decides fs)
  (let* ((fs (append-map (lambda (f) (if (eq? (car f) tag) (cdr f) (list f))) fs))
         (fs (reverse (fold (lambda (f out) (if (member f out) out (cons f out))) '() fs))))
    (cond ((member decides fs) decides)
          ((and (pair? fs) (null? (cdr fs))) (car fs))
          (else (cons tag fs)))))
(define (opposite f)
  (case (car f)
    ((is) (cons 'isnt (cdr f))) ((isnt) (cons 'is (cdr f)))
    ((and) (apply disj (map opposite (cdr f)))) (else (apply conj (map opposite (cdr f))))))

;;; All that is known at one place of a program.
(define-record-type scope
  (make-scope names types nots choices) scope?
  (names scope-names)                   ; what the names stand for: ((name kind . more) ...)
  (types scope-types)                   ; ((variable type ...) ...): it has all these types, and the
                                        ; first of them says most
  (nots scope-nots)                     ; ((variable . type) ...): it is none of these, and there
                                        ; is no type that says so
  (choices scope-choices))              ; the facts (or f ...) of which nobody knows which f is so
(define (with-names names sc)
  (make-scope names (scope-types sc) (scope-nots sc) (scope-choices sc)))
(define (with-name x entry sc) (with-names (cons (cons x entry) (scope-names sc)) sc))
(define (with-types o ts sc)
  (make-scope (scope-names sc) (cons (cons o ts) (scope-types sc)) (scope-nots sc)
              (scope-choices sc)))
(define (with-nots nots sc)
  (make-scope (scope-names sc) (scope-types sc) nots (scope-choices sc)))
(define (with-choices choices sc)
  (make-scope (scope-names sc) (scope-types sc) (scope-nots sc) choices))

;;; The types of an object.  There can be several after a test: a value of a type A that is a string
;;; is both, and there is no other way to say it.
(define (types-of o sc)
  (cond ((tagged? o 'car 'cdr)
         (map (lambda (t) (part-type (car o) t)) (types-of (second o) sc)))
        ((tagged? o 'values) (list (cons 'many (map (lambda (o) (type-of o sc)) (cdr o)))))
        ((assv o (scope-types sc)) => cdr)
        (else '(any))))
(define (type-of o sc) (car (types-of o sc)))
(define (has-type? o t sc) (any? (lambda (u) (fits? u t)) (types-of o sc)))
(define (part-type which t) (join* (map (if (eq? which 'car) second third) (pairs-in t))))
(define (pairs-in t)                    ; t, as far as the values are pairs; what is in a type that
  (map (lambda (m) (if (tagged? m 'pair) m '(pair any any)))    ; is not known here, nobody knows
       (kinds-in (meet t '(pair any any)))))

;;; Learning: (assume f sc) is the scope where f is so as well.  Or it is #f, if that cannot be with
;;; all that is known: then the program never gets there.
(define (assume f sc)
  (work!)
  (cond ((not sc) #f)
        ((eq? (car f) 'and) (fold assume sc (cdr f)))
        ((eq? (car f) 'or) (assume-one (cdr f) sc))
        ((tagged? (second f) 'values)
         (if (eq? (car f) 'is) (assume (for-each-value (cdr (second f)) (third f)) sc) sc))
        ((eq? (car f) 'is) (narrow (second f) (lambda (t) (meet t (third f))) sc))
        (else (assume-not (second f) (third f) sc))))
(define (for-each-value os t)           ; the values os together are a t: so some go with others
  (apply disj (map (lambda (m)
                     (if (and (tagged? m 'many) (= (length (cdr m)) (length os)))
                         (apply conj (map (lambda (o t) (list 'is o t)) os (cdr m)))
                         yes))
                   (parts t))))
(define (narrow o change sc)            ; change: from the type of o to a smaller one
  (if (tagged? o 'car 'cdr)
      (narrow (second o)
        (lambda (t)
          (join* (map (lambda (p)
                        (if (eq? (car o) 'car) (pair-type (change (second p)) (third p))
                            (pair-type (second p) (change (third p)))))
                      (pairs-in t))))
        sc)
      (let* ((ts (types-of o sc))
             (t (fold (lambda (n t) (if (eqv? o (car n)) (minus t (cdr n)) t)) (change (car ts))
                      (scope-nots sc))))
        (cond ((none? t) #f)
              ((equal? t (car ts)) sc)
              (else (decide o (with-types o (cons t (filter (lambda (u) (not (fits? t u))) ts))
                                          sc)))))))
(define (assume-not o t sc)
  (define (for-the-variable o t)        ; what this says about the variable that o is a part of
    (case (tag o)
      ((car) (for-the-variable (second o) (list 'pair t 'any)))
      ((cdr) (for-the-variable (second o) (list 'pair 'any t)))
      (else (cons o t))))
  (let ((new (narrow o (lambda (u) (minus u t)) sc)) (n (for-the-variable o t)))
    (if (or (not new) (none? (meet (type-of o new) t)) (member n (scope-nots new))) new
        (decide (car n) (with-nots (cons n (scope-nots new)) new)))))

;;; One of these is so.  What they all say about a variable is known at once.  The rest is kept, and
;;; is looked at again as soon as more is known about one of its variables.
(define (assume-one fs sc)
  (let* ((alone (with-choices '() sc))  ; the other choices are not looked at: there are too many
         (tried (filter cdr (map-in-order (lambda (f) (cons f (assume f alone))) fs)))  ; ways to
         (choice (cons 'or (map car tried))) (scopes (map cdr tried)))                  ; choose
    (cond ((null? tried) #f)
          ((null? (cdr tried)) (assume (caar tried) sc))
          ((or (memq alone scopes) (member choice (scope-choices sc))) sc)      ; nothing new
          (else
           (let* ((about (map (lambda (s) (learned-about s alone)) scopes))
                  (all (filter (lambda (o) (every? (lambda (os) (memv o os)) about)) (car about)))
                  (new (fold (lambda (o sc) (and sc (narrow o (in-one-of o scopes) sc))) sc all)))
             (cond ((not new) #f)
                   ((every? (lambda (os+s)
                              (and (= 1 (length (car os+s))) (memv (caar os+s) all)
                                   (eq? (scope-nots (cdr os+s)) (scope-nots sc))
                                   (null? (scope-choices (cdr os+s)))))
                            (map cons about scopes))
                    new)                ; this was all that it says
                   (else (with-choices (cons choice (scope-choices new)) new))))))))
(define (learned-about new old)         ; the variables that have better types in the scope new
  (let next ((l (scope-types new)) (os '()))
    (cond ((eq? l (scope-types old)) os)
          ((memv (caar l) os) (next (cdr l) os))
          (else (next (cdr l) (cons (caar l) os))))))
(define (in-one-of o scopes)
  (lambda (t)
    (let ((u (join* (map (lambda (sc) (type-of o sc)) scopes)))) (if (fits? t u) t u))))
(define (decide o sc)
  (define (about? f)
    (if (memq (car f) '(and or)) (any? about? (cdr f)) (mentions-o? (second f))))
  (define (mentions-o? x) (if (pair? x) (any? mentions-o? (cdr x)) (eqv? x o)))
  (let ((near (filter about? (scope-choices sc))))
    (if (null? near) sc
        (fold assume (with-choices (filter (lambda (f) (not (about? f))) (scope-choices sc)) sc)
              near))))

;;; Is f so, wherever all is so that sc knows?  Yes, if the opposite cannot be.
(define (proved? f sc)
  (cond ((not sc) #t)
        ((eq? (car f) 'and) (every? (lambda (f) (proved? f sc)) (cdr f)))
        (else (or (and (eq? (car f) 'is) (has-type? (second f) (third f) sc))
                  (not (assume (opposite f) sc))))))
