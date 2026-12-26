;;; Facts are (is o A), (isnt o A), (and f ...) and (or f ...).  Here o is an object, a name for a
;;; value that never changes: the number of a variable that nobody assigns; (step o), a part of it;
;;; or (values o ...) for several values.  So a fact stays true.  A step is car or cdr, because a
;;; pair never changes here, or #(record field changes?), a field that cannot be changed.  A fact
;;; about (car o) also says that o is a pair, as somebody has just taken its car.
(define yes '(and))                     ; what is always so
(define no '(or))                       ; what never is
(define failed '(failed #f))            ; what is so after something that surely goes wrong.  There
                                        ; one goes on as if nothing was known.  But where two ways
                                        ; meet again, only the other one counts
(define (conj . fs) (combined 'and no fs))
(define (disj . fs)
  (let ((others (filter (lambda (f) (not (or (eq? f failed) (memq failed f)))) fs)))
    (combined 'or yes (if (null? others) fs others))))
(define (combined tag decides fs)       ; each of them once
  (define (add f all)                   ; what is in one f is different already
    (fold (lambda (f new) (if (member f all) new (cons f new))) all
          (if (eq? (car f) tag) (cdr f) (list f))))
  (let ((fs (reverse (fold add '() fs))))
    (cond ((member decides fs) decides)
          ((and (pair? fs) (null? (cdr fs))) (car fs))
          (else (cons tag fs)))))

;;; All that is known at one place of a program.
(define-record-type scope
  (make-scope names types nots choices) scope?
  (names scope-names)                   ; what the names stand for: ((name kind . more) ...)
  (types scope-types)                   ; ((o type ...) ...): the variable or field o has all these
                                        ; types, and the first of them says most
  (nots scope-nots)                     ; ((o type ...) ...): o is none of these, and there is no
                                        ; type that says so.  The first entry for o counts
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
  (cond ((and (not (tagged? o 'car 'cdr)) (assoc o (scope-types sc))) => cdr)
        ((pair? o) (map (lambda (t) (part-type (car o) t)) (types-of (second o) sc)))
        (else '(any))))
(define (type-of o sc) (car (types-of o sc)))
(define (nots-of o sc) (cond ((assoc o (scope-nots sc)) => cdr) (else '())))
(define (has-type? o t sc) (any? (lambda (u) (fits? u t)) (types-of o sc)))
;; A step is car, cdr or #(record field changes?).  If nobody knows what a record was made for, its
;; parts can be anything.
(define (part-type step t)
  (define (field m)
    (if (tagged? m 'rec) (seen (list-ref (field-types m) (vector-ref step 1)) #t) 'any))
  (join* (if (vector? step) (map field (kinds-in (meet t (owner step))))
             (map (if (eq? step 'car) second third) (pairs-in t)))))
(define (owner step)                    ; what has such a part
  (if (vector? step) (list 'rec (vector-ref step 0)) '(pair any any)))
;; t, as far as the values are pairs.  In some systems a promise is one, and nobody knows what is
;; in it.
(define (pairs-in t)
  (map (lambda (m) (if (tagged? m 'pair) m '(pair any any)))
       (kinds-in (meet t '(pair any any)))))

;;; Learning: (assume f sc) is the scope where f is so as well.  Or it is #f, if that cannot be with
;;; all that is known: then the program never gets there.
(define (assume f sc)
  (work!)
  (cond ((or (not sc) (eq? f failed)) sc)
        ((eq? (car f) 'and) (fold assume sc (cdr f)))
        ((eq? (car f) 'or) (assume-one (cdr f) sc))
        ((tagged? (second f) 'values)
         (if (eq? (car f) 'is) (assume (for-each-value (cdr (second f)) (third f)) sc) sc))
        ((eq? (car f) 'is) (narrow (second f) (lambda (t) (meet t (third f))) sc))
        (else (assume-not (second f) (third f) sc))))
(define (for-each-value os t)           ; the values os are a t.  A (many A ...) in it says which
  (apply disj (map (lambda (m)          ; types come together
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
      (let* ((ts (types-of o sc)) (t (change (car ts))))
        (if (equal? t (car ts)) sc
            ;; the type says more now, and so may what is known not to be
            (let ((t (minus t (cons 'or (append-map parts (nots-of o sc))))))
              (if (none? t) #f
                  (decide o (with-types o (cons t (filter (lambda (u) (not (fits? t u))) ts))
                                        sc))))))))
(define (assume-not o t sc)
  (define (for-the-variable o t)        ; what this says about the variable that o is a part of
    (case (tag o)
      ((car) (for-the-variable (second o) (list 'pair t 'any)))
      ((cdr) (for-the-variable (second o) (list 'pair 'any t)))
      (else (cons o t))))
  (let* ((new (narrow o (lambda (u) (minus u t)) sc)) (n (for-the-variable o t))
         (nots (if new (nots-of (car n) new) '())))
    (if (or (not new) (none? (meet (type-of o new) t)) (member (cdr n) nots)) new
        (decide (car n) (with-nots (cons (cons (car n) (cons (cdr n) nots)) (scope-nots new))
                                   new)))))

;;; One of these is so.  What they all say about a variable is known at once.  The rest is kept,
;;; and is looked at again as soon as more is known about one of its variables.  How one choice goes
;;; with another is not looked at: there are too many ways to choose.
(define (assume-one fs sc)
  (let* ((alone (with-choices '() sc))
         (tried (filter cdr (map-in-order (lambda (f) (cons f (assume f alone))) fs)))
         (choice (cons 'or (map car tried))) (scopes (map cdr tried)))
    (cond ((null? tried) #f)
          ((null? (cdr tried)) (assume (caar tried) sc))
          ((or (memq alone scopes) (member choice (scope-choices sc))) sc)      ; nothing new
          (else
           (let* ((about (map (lambda (s) (learned-about s alone)) scopes))
                  (all (car about))     ; if another one says nothing of o, `in-one-of` sees that
                  (new (fold (lambda (o sc) (and sc (narrow o (in-one-of o scopes) sc))) sc all)))
             (cond ((not new) #f)
                   (else (with-choices (cons choice (scope-choices new)) new))))))))
(define (learned-about new old)         ; the variables that have better types in the scope new
  (let next ((l (scope-types new)) (os '()))
    (cond ((eq? l (scope-types old)) os)
          ((member (caar l) os) (next (cdr l) os))
          (else (next (cdr l) (cons (caar l) os))))))
(define (in-one-of o scopes)
  (lambda (t)
    (let ((u (join* (map (lambda (sc) (type-of o sc)) scopes)))) (if (fits? t u) t u))))
;; More is known about the variable o.  So the choices that mention it are looked at again.
(define (decide o sc)
  (define (about? f)
    (if (memq (car f) '(and or)) (any? about? (cdr f)) (mentions-o? (second f))))
  (define (mentions-o? x) (or (equal? x o) (and (pair? x) (any? mentions-o? (cdr x)))))
  (let ((near (filter about? (scope-choices sc))))
    (if (null? near) sc
        (fold assume (with-choices (filter (lambda (f) (not (about? f))) (scope-choices sc)) sc)
              near))))
