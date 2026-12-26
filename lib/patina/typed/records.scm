;;; Record types.  The type line of the maker says what is in the fields, and with that all is said:
;;;   (: make-box (All (A) (-> A (Box A))))
;;;   (define-record-type Box (make-box it) box? (it box-it set-box-it!))
(define (maker-of f) (car (third f)))   ; f: the form
(define (given-to f) (cdr (third f)))   ; the names of the fields that the maker gets
(define (fields-of f) (cddr (cddr f)))  ; ((name reader modifier) ...), perhaps without a modifier
(define (record-names f)                ; of its procedures
  (cons (maker-of f) (cons (list-ref f 3) (append-map cdr (fields-of f)))))

;; For the scope: the types and record types of a program, which can mention each other.
(define (types-of-program items)
  (define lines (filter (kind? 'line) items))
  (define types (filter (kind? 'type 'record) items))
  (define new
    (map-in-order (lambda (i)
                    (parameterize ((place (item-form i)))
                      (if ((kind? 'type) i) (item-form i) (as-a-type (item-form i) lines))))
                  types))
  (define (inside? part form)
    (or (eq? part form)
        (and (pair? form) (or (inside? part (car form)) (inside? part (cdr form))))))
  (define (complain-about message part) ; with the form where it stands
    (let ((whole (any? (lambda (p) (and (eq? part (car p)) (item-form (cdr p))))
                       (map cons new types))))
      (if whole                         ; then there is no need to show it twice
          (parameterize ((place whole))
            (wrong (string-copy message 0 (- (string-length message) 1))))  ; without the colon
          (parameterize ((place (any? (lambda (i) (and (inside? part (item-form i)) (item-form i)))
                                      (append types lines))))
            (wrong-in-type message part)))))
  (map (lambda (l) (cons (car l) (cons 'type (cdr l))))
       (first-ones (reading-types (lambda () (define-types new standard-types)) complain-about)
                   (length new))))
(define (as-a-type f lines)             ; (record (Box A) (A #t)), as `define-types` wants it
  (let* ((name (second f)) (maker (maker-of f)) (given (given-to f)) (fields (fields-of f))
         (line-of (lambda (x) (any? (lambda (l) (and (eq? x (car (item-names l))) l)) lines)))
         (line (line-of maker))
         (type (cond (line (item-expression line)) ((null? given) (list '-> name)) (else #f)))
         (all? (and (list? type) (= 3 (length type)) (eq? 'All (car type)) (list? (second type))))
         (vars (if all? (second type) '())) (arrow (if all? (third type) type)))
    (define (type-given x)              ; to the field x
      (let next ((given given) (ts (cdr arrow)))
        (cond ((null? given)
               (wrong (list "nobody knows what is in the field" (code x) "at first: give it to"
                            (code maker) "too")))
              ((eq? x (car given)) (car ts))
              (else (next (cdr given) (cdr ts))))))
    (different! given) (different! (map car fields))
    (for-each (lambda (x) (if (not (assq x fields))
                              (wrong (list (code x) "is no field, and" (code maker) "gets it"))))
              given)
    (for-each (lambda (field)
                (if (not (memv (length field) '(2 3)))
                    (wrong (list (code field) "is no field: that has a name, a reader and perhaps a"
                                 "modifier"))))
              fields)
    (if (not (and (list? arrow) (= (length arrow) (+ 2 (length given))) (eq? '-> (car arrow))
                  (equal? (if (null? vars) name (cons name vars)) (last arrow))))
        (parameterize ((place (if line (item-form line) f)))
          (wrong "the type line of the maker says what is in the fields, and has to look like this:"
                 (code (list ': maker (append '(->) (map (lambda (x) 'Any) given)
                                              (list name)))))))
    (for-each (lambda (x)
                (let ((l (line-of x)))
                  (if l (parameterize ((place (item-form l)))
                          (wrong (list "this has its type already, from the type line of"
                                       (code maker)))))))
              (cdr (record-names f)))
    (cons 'record
          (cons (cons name vars)
                (map (lambda (field) (list (type-given (car field)) (pair? (cddr field))))
                     fields)))))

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
            (step (vector id (number-of field fields) (pair? (cddr field)))))
        (cons (list (procedure (list self) t) (path step))
              (map (lambda (modifier) (list (procedure (list self t) 'void) #f)) (cddr field)))))
    (cons (list maker #f)
          (cons (list (make-fn '() '(any) #f '(or true false) (list some some)) #f)
                (append-map of-field fields)))))
(define (defined-in-program x sc)       ; the definition of x, if it has one
  (let ((b (lookup x sc))) (and b (eq? 'variable (car b)) (variable-definition (second b)))))
(define (record-definition x sc)        ; if it belongs to a record type
  (let ((d (defined-in-program x sc))) (and d ((kind? 'record) (definition-item d)) d)))
(define (reads-a-place? x sc)           ; a field that can be changed?
  (let ((d (record-definition x sc))) (and d (definition-rule d) #t)))
(define (makes-record? x sc)
  (let ((d (record-definition x sc)))
    (and d (eq? x (maker-of (item-form (definition-item d)))))))
