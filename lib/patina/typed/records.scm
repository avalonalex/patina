;;; Record types.  The type line of the maker says what is in the fields, and with that all is said:
;;;   (: make-box (All (A) (-> A (Box A))))
;;;   (define-record-type Box (make-box it) box? (it box-it set-box-it!))
(define (maker-of f) (car (third f)))   ; f: the form
(define (given-to f) (cdr (third f)))   ; the names of the fields that the maker gets
(define (fields-of f) (cddr (cddr f)))  ; ((name reader modifier) ...), perhaps without a modifier
(define (record-names f)                ; of its procedures
  (cons (maker-of f) (cons (list-ref f 3) (append-map cdr (fields-of f)))))

;; For the scope: the types and record types of a program, which can mention each other.
(define (types-of-program items sc)     ; sc: what is there before
  (define lines (filter (kind? 'line) items))
  (define types (filter (kind? 'type 'record) items))
  (define new
    (map-in-order (lambda (i)
                    (parameterize ((place (item-form i)))
                      (not-too-large! (item-form i))
                      (if ((kind? 'type) i) (item-form i) (as-a-type (item-form i) lines))))
                  types))
  (define (complain-about message parts)        ; the last one is one of the new forms
    (let* ((whole? (eq? (car parts) (last parts)))
           (i (any? (lambda (p) (and (eq? (last parts) (car p)) (cdr p))) (map cons new types)))
           ;; what is in the fields of a record stands in the type line of its maker
           (line (and ((kind? 'record) i) (line-of (maker-of (item-form i)) lines))))
      (parameterize ((place (item-form (if whole? i (or line i)))))
        (if whole?                      ; then there is no need to show it twice
            (wrong (string-copy message 0 (- (string-length message) 1)))     ; without the colon
            (wrong-in-type message parts)))))
  (if (> (length types) 1000) (wrong "one program can have up to 1000 types"))
  (first-ones (reading-types (lambda () (define-types new (scope-names sc))) complain-about)
              (length new)))
(define (line-of x lines) (any? (lambda (l) (and (eq? x (car (item-names l))) l)) lines))
(define (as-a-type f lines)             ; (record (Box A) (A #t)), as `define-types` wants it
  (let* ((name (second f)) (maker (maker-of f)) (given (given-to f)) (fields (fields-of f))
         (line (line-of maker lines))
         (type (cond (line (item-expression line)) ((null? given) (list '-> name)) (else #f)))
         (all? (and (list? type) (= 3 (length type)) (eq? 'All (car type)) (list? (second type))))
         (vars (if all? (second type) '())) (arrow (if all? (third type) type)))
    (define (type-given x)              ; to the field x
      (cond ((assq x (map cons given (cdr arrow))) => cdr)
            (else (wrong (list "nobody knows what is in the field" (code x) "at first: give it to"
                               (code maker) "too")))))
    (different! given) (different! (map car fields))
    (for-each (lambda (x) (if (not (assq x fields))
                              (wrong (list (code x) "is no field, and" (code maker) "gets it"))))
              given)
    (for-each (lambda (field)
                (if (not (memv (length field) '(2 3)))
                    (wrong (list (code field) "is no field: that has a name, a reader and perhaps a"
                                 "modifier"))))
              fields)
    (parameterize ((place (if line (item-form line) f)))
      (check-line-of-maker! maker name given vars arrow))
    (for-each (lambda (x)
                (let ((l (line-of x lines)))
                  (if l (parameterize ((place (item-form l)))
                          (wrong (list "this has its type already, from the type line of"
                                       (code maker))
                                 "take this line away")))))
              (cdr (record-names f)))
    (cons 'record
          (cons (cons name vars)
                (map (lambda (field) (list (type-given (car field)) (pair? (cddr field))))
                     fields)))))

;; The type line of the maker is (: maker (-> type ... name)), with one type for each field that is
;; given to it, or (: maker (All (A ...) (-> type ... (name A ...)))).  If it is not, the complaint
;; has one that is.
(define (check-line-of-maker! maker name given vars arrow)
  (let* ((ts (if (and (list? arrow) (pair? arrow) (eq? '-> (car arrow))) (cdr arrow) '()))
         (n (length given)) (end (if (pair? ts) (last ts) name))
         (letters (if (and (null? vars) (pair? end) (list? end) (eq? name (car end))
                           (every? letter? (cdr end)))
                      (cdr end) vars))  ; those of (-> A (Box A)), where the All is missing
         (new (if (null? letters) name (cons name letters))))
    (define (with types)
      (let ((arrow (append '(->) types (list new))))
        (code (list ': maker (if (null? letters) arrow (list 'All letters arrow))))))
    (define for-anything (map (lambda (x) 'Any) given))
    (cond ((null? ts)
           (wrong (list (code maker) "needs a type line like this, with the types of" (code given)
                        "in the place of Any:")
                  (with for-anything)))
          ((not (= n (- (length ts) 1)))
           (wrong (list (code maker) "gets" (counted n "value") "and this has types for"
                        (code (- (length ts) 1)) "of them.  It has to look like this:")
                  (with for-anything)))
          ((not (eq? letters vars))
           (wrong (list "to say this for all types" (code letters) "write:")
                  (with (first-ones ts n))))
          ((not (equal? end new))
           (wrong "the last type has to be that of the record itself:" (with (first-ones ts n)))))))

;; The types of its procedures, in the order of `record-names`: ((type rule) ...).  The maker has a
;; type line, or no fields.
(define (record-procedures f types sc)
  (let* ((some (third (lookup (second f) sc))) (id (second some))       ; some is (rec id)
         (given (given-to f)) (fields (fields-of f)) (line (assq (maker-of f) types))
         (maker (if line (cdr line) (make-fn '() '() #f some #f))) (self (fn-result maker)))
    (define (number-of x l) (if (eq? x (car l)) 0 (+ 1 (number-of x (cdr l)))))
    (define (procedure params result) (make-fn (fn-vars maker) params #f result #f))
    (define (of-field field)
      (let ((t (list-ref (fn-params maker) (number-of (car field) given)))
            (step (step-to field f some)))
        (cons (list (procedure (list self) t) (rule-of-reader step))
              (map (lambda (modifier) (list (procedure (list self t) 'void) #f)) (cddr field)))))
    (cons (list maker #f)
          (cons (list (make-fn '() '(any) #f '(or true false) (list some some)) #f)
                (append-map of-field fields)))))
;; Types can read the fields that nobody can write to.  A reader that comes from elsewhere is known by
;; its rule.
(define rules-of-readers '())           ; ((step . rule) ...)
(define (rule-of-reader step)
  (cond ((assoc step rules-of-readers) => cdr)
        (else (let ((rule (path step)))
                (set! rules-of-readers (cons (cons step rule) rules-of-readers))
                rule))))
(define (rule-of-reader? rule)          ; of a field that nobody can write to
  (any? (lambda (r) (and (eq? rule (cdr r)) (not (vector-ref (car r) 2)))) rules-of-readers))
(set-field-read!
 (lambda (b names)
   (define (known-as x)                 ; an argument can have the same name
     (any? (lambda (b) (and (eq? 'type (second b)) (eq? x (car b)) (fourth b))) names))
   (let* ((f (and b (eq? 'variable (second b)) (< 3 (length b)) (fourth b)))
          (field (and (form-of-record? f)
                      (any? (lambda (field) (and (eq? (car b) (second field)) field)) (fields-of f))))
          (step (cond (field (step-to field f (known-as (second f))))
                      ((and b (eq? 'standard (second b)))
                       (any? (lambda (r) (and (eq? (fourth b) (cdr r)) (car r))) rules-of-readers))
                      (else #f))))
     (and step (or (vector-ref step 2) (list step (owner step)))))))
(define (form-of-record? f)
  (and (list? f) (< 3 (length f)) (eq? 'define-record-type (spelled (car f)))))
(define (step-to field f some)
  (vector (second some) (- (length (fields-of f)) (length (memq field (fields-of f))))
          (pair? (cddr field)) (second field)))
(define (defined-in-program x sc)       ; the definition of x, if it has one
  (let ((b (lookup x sc))) (and b (eq? 'variable (car b)) (variable-definition (second b)))))
(define (record-definition x sc)        ; if it belongs to a record type
  (let ((d (defined-in-program x sc))) (and d ((kind? 'record) (definition-item d)) d)))
(define (reads-a-field? x sc)
  (let ((d (record-definition x sc))) (and d (definition-rule d) #t)))
(define (says-any? x sc)                ; if x reads a field that can hold anything: the name of the
  (let ((d (record-definition x sc)))   ; maker, whose type line says so
    (and d (definition-rule d) (eq? 'any (fn-result (definition-line d)))
         (maker-of (item-form (definition-item d))))))
(define (makes-record? x sc)
  (let ((d (record-definition x sc)))
    (and d (eq? x (maker-of (item-form (definition-item d)))))))
