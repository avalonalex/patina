;;; Variables.  One that nobody assigns is a name for an object.  One that somebody assigns holds
;;; other values at other times, and then `holds` is a type for all of them.
;;;
;;; Some things turn out only later: that a variable is assigned, or that it is given something of
;;; another kind.  Then this is written down in the variable, and everything is looked at once more,
;;; from the form on where the variable begins.  Everybody who knows it stands in there.
(define-record-type variable
  (make-variable object holds untyped? definition made contents text rounds age in-types)
  variable?
  (object variable-object set-variable-object!)
  (holds variable-holds set-variable-holds!)
  (untyped? variable-untyped?)          ; a parameter, and nobody has said what it is.  If one
                                        ; knows whose, this is the name of the procedure, or the loop
  (definition variable-definition set-variable-definition!)     ; or #f, see definitions.scm
  (made variable-made set-variable-made!)       ; of a new vector: (expression . scope)
  (contents variable-contents set-variable-contents!)   ; and what it has to be made for, or #f
  (text variable-text set-variable-text!)       ; of a procedure without a type line, or #f
  (rounds variable-rounds set-variable-rounds!)
  (age variable-age)                    ; type variables with a larger number are younger
  (in-types variable-in-types set-variable-in-types!))  ; its object in type lines before it, or #f
(define assigned '())                   ; ((form . name) ...): these are known to be assigned
(define (new-variable x form untyped?)  ; form: where it begins
  (make-variable #f (if (member-pair? form x assigned) none #f) untyped? #f #f #f #f 0
                 (fresh x) #f))
(define (member-pair? a b l)
  (any? (lambda (p) (and (eq? a (car p)) (eq? b (cdr p)))) l))
(define (give-value! v r)               ; r: the result that it begins with
  (set-variable-object! v (result-object r))
  (if (variable-holds v) (set-variable-holds! v (grown (variable-age v) (variable-holds v) (result-type r)))))
(define (settled vs thunk)              ; a look, until nothing new is found out about these
  (if (> (depth) depth-limit) (too-long))
  (let* ((outer complaints)
         (r (stopped-by (lambda (x) (memq x vs))
                        (lambda () (parameterize ((depth (+ 1 (depth)))) (thunk))))))
    (if (memq r vs) (begin (set! complaints outer) (settled vs thunk)) r)))
(define (once-more v)
  (set-variable-rounds! v (+ 1 (variable-rounds v)))
  (if (> (variable-rounds v) 20) (wrong it-grows))
  (raise v))
(define it-grows
  '("the type of this grows and grows: give it a name with define-type, and say it with ann or a"
    "type line"))

(define (look-at-set! e sc want)
  (let* ((x (second e)) (b (lookup x sc)) (v (and b (eq? 'variable (car b)) (second b)))
         (d (and v (variable-definition v))) (type (and d (definition-line d))))
    (if (not v)
        (wrong (if b (list (code x) "is defined outside, and cannot be assigned here")
                   (list "I know no variable" (code x)))
               (and (not b) (about-unknown x))))
    (if d (use! x d))
    (if (not (variable-holds v))
        (begin
          (if d (can-be-assigned! x d))
          (set! assigned (cons (cons (third b) x) assigned))
          (set-variable-holds! v (or type none))
          (if type (set-block-again! (definition-block d) v) (once-more v))))
    (let* ((r (one-value-of (third e) (new-value v type (third e) sc))) (sc (learn r sc)))
      (if (not (good? r (variable-holds v) sc))
          (begin
            (set-variable-holds! v (grown (variable-age v) (variable-holds v) (type-now r sc)))
            (once-more v)))
      (also (result-after r) (value 'void)))))

;; What a new procedure takes, nobody has to say again, if it takes what the old one took.  type: of
;; the variable, if there is a line that says it.
(define (new-value v type e sc)
  (or (and (not type) (makes-procedure? e sc)
           (attempt (lambda () (look e sc (variable-holds v)))))
      (look e sc type)))

;;; A type for what v holds: for all that is in old, and in t.  That this is a 0 says nothing, as it
;;; will be another number soon.  And of what v holds from one call to the next, nobody may say that
;;; it is an A of this call.
(define (grown age old t)               ; age: of the variable
  (let ((t (general-list (join old (widened (if (younger? t age) 'any (forgotten age t #t)))))))
    (if (larger-than? 1000 t) (wrong it-grows) t)))
(define (younger? t age) (any? (lambda (id) (> id age)) (type-variables t)))
(define (widened t)
  (join* (map (lambda (m) (cond ((tagged? m 'num) (if (< (second m) 0) 'int 'nat))
                                ((tagged? m 'text) 'string) (else m)))
              (parts t))))
;; What is being built here?  () or (x) or (x x), that is a list.  Of two pairs, one or the other,
;; the cars go together, and the cdrs.  But not if different symbols stand in front, as in data.  What
;; is known of the length of one list is not so for the longer one.
(define (general-list t)
  (define (of-list? m) (any? (lambda (m) (or (a-pair? m) (plain-list? m))) (plain-parts m)))
  (define (without-conditions ms)
    (if (< (length (filter of-list? ms)) 2) ms
        (append-map (lambda (m) (if (of-list? m) (plain-parts m) (list m))) ms)))
  (let*-values (((lists others) (separated plain-list? (without-conditions (parts t))))
                ((longer ends) (separated a-pair? lists))
                ((pairs others) (separated a-pair? others)))
    (cond ((and (null? longer) (null? pairs)) (join* (append ends others)))
          ((or (null? longer) (null? ends))
           (join* (append ends (together (append longer pairs)) others)))
          (else (join* (cons (list-of (general-list (widened (elements-of (join* lists)))))
                             (append (together pairs) others)))))))
(define (a-pair? m) (tagged? m 'pair))
(define (plain-parts t)                 ; without the conditions on top of them
  (append-map (lambda (m) (if (tagged? m 'such) (plain-parts (third m)) (list m))) (parts t)))
(define (plain-list? m)
  (or (eq? m 'null) (list-type? m) (and (a-pair? m) (every? plain-list? (plain-parts (third m))))))
(define (elements-of t)                 ; t: of plain lists
  (join* (map (lambda (m) (cond ((a-pair? m) (join (second m) (elements-of (third m))))
                                ((list-type? m) (third m)) (else none)))
              (plain-parts t))))
(define (together pairs)
  (define (front p) (and (tagged? (second p) 'sym) (second p)))
  (define (part which these) (general-list (widened (join* (map which these)))))
  (if (null? pairs) '()
      (let-values (((these others)
                    (separated (lambda (p) (equal? (front p) (front (car pairs)))) pairs)))
        (cons (if (null? (cdr these)) (car these)
                  (list 'pair (part second these) (part third these)))
              (together others)))))
(define (separated p l) (values (filter p l) (filter (lambda (x) (not (p x))) l)))

;;; A new vector.  Nobody else knows it, so it can be made for whatever is needed: the elements are
;;; there already, and only have to be good for it.  If it has a name, everybody who knows it stands
;;; in the text.  So if it is wanted for something else, or is to hold something else, it is made
;;; for that, and we look once more.  This may happen eight times, as it can be wanted for one thing
;;; here and for another one there, and then it would never end.
(define (note-new-vector! v e r sc)     ; v gets the value of e, and that is r
  (set-variable-made! v (and (memq (spelling (result-object r)) '(#f it))       ; see `either`
                             (tagged? (without-conditions (result-type r)) 'vec) (cons e sc))))
(define (contents-wanted v) (and (variable-contents v) (list 'vec (variable-contents v))))
(define (make-again e r sc want)        ; e: the vector itself, or what is put into it
  (define (make-for v t)
    (let* ((t (if (younger? t (variable-age v)) 'any t)) (made (variable-made v)) (now (variable-contents v))
           (often? (>= (variable-rounds v) 8)))
      (if (and often? (larger-than? 40 (list t now))) (wrong it-grows))
      (if (and (not often?) (not (equal? t now))
               (attempt (lambda () (look (car made) (cdr made) (list 'vec t)))))
          (begin (set-variable-contents! v t) (once-more v)))))
  (define (elements v)                  ; what is in it now.  Of #f that is only #f, and not Boolean
    (or (variable-contents v)
        (let* ((made (variable-made v))
               (r (parameterize ((exactly? #t)) (look (car made) (cdr made) #f))))
          (join* (map (lambda (m) (if (tagged? m 'true 'false) m (general m)))
                      (append-map (lambda (m) (parts (second m))) (kinds-in (result-type r))))))))
  (if (list? complaints)                ; in an attempt, or in a quiet look, nothing is made again
      (let ((v (new-vector (result-object r) sc)) (call (place))
            (ts (filter (lambda (m) (tagged? m 'vec)) (kinds-in want))))
        ;; e is an Integer and has to be a Natural.  Where may it come from?  The vectors of which
        ;; nobody has said more are for any Integer.  One after the other is made for Naturals
        ;; alone, and again for others if one of them comes
        (define (for-naturals b)
          (let* ((o (object-of (cdr b))) (v (new-vector o sc)))
            (if (and v (not (variable-contents v)) (equal? '(vec int) (plain (type-of o sc))))
                (make-for v 'nat))))
        (if (and (eq? 'nat (plain want)) (fits? (type-now r sc) 'int))
            (for-each for-naturals (scope-names sc)))
        (cond ((and v (pair? ts) (null? (cdr ts))) (make-for v (second (car ts))))
              ((and (pair? call) (eq? e (last call))
                    (any? (lambda (name) (standard? (car call) name sc))
                          '(vector-set! vector-fill!)))
               (let ((v (new-vector (result-object (look (second call) sc #f)) sc)))
                 (if v (make-for v (general-list (join (elements v)
                                                       (general-type (type-now r sc))))))))))))
(define (new-vector o sc)               ; the variable that has got it
  (and o (any? (lambda (b)
                 (and (eq? 'variable (second b)) (variable-made (third b))
                      (eqv? o (variable-object (third b))) (third b)))
               (scope-names sc))))
(define (general-type t) (join* (map general (parts t))))
(define exactly? (make-parameter #f))
