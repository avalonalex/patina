;;; Standard procedures for which a type alone would say too little.
(define (rule least most f)             ; (f es rs sc): the arguments, and a scope that knows them
  (lambda (e sc want)
    (let ((n (length (cdr e))))
      (if (or (< n least) (and most (> n most)))
          (wrong (string-append "this takes " (counted least "argument")
                                (if (eqv? least most) "" " or more") " and gets "
                                (number->string n))))
      (let* ((rs (map-in-order (lambda (e) (one-value-of e (look e sc #f))) (cdr e)))
             (inside (fold learn sc rs)))
        (if inside (also (apply conj (map result-after rs)) (f (cdr e) rs inside)) never)))))

;; (path 'cdr 'car) is for cadr, as (cadr x) is (car (cdr x)).
(define (path . steps)
  (rule 1 1
    (lambda (es rs sc)
      (let next ((steps steps) (x (car es)) (r (car rs)) (sc sc))
        (if (null? steps) r
            (let* ((r (with-object 'it r)) (o (result-object r)) (sc (learn r sc))
                   (is-pair (list 'is o '(pair any any)))
                   (r (if (good? r '(pair any any) sc) r
                          (mismatch x r sc '(pair any any) '(pair any any))))
                   (inside (assume is-pair sc)))
              (if (not inside) never
                  (also (conj (result-after r) is-pair)
                    (next (cdr steps) (list (car steps) x)
                          (value-of (list (car steps) o) inside) inside)))))))))
(define pairs-never-change
  (rule 2 2
    (lambda (es rs sc)
      (wrong (list "here a pair never changes, because what a test said about it must stay true:"
                   "make a new list, or use a vector or a record")))))

;;; What tests say.
(define (answer then else)              ; the result of a test
  (make-result (cond ((equal? else no) 'true) ((equal? then no) 'false) (else '(or true false)))
               then else yes #f))
(define not-rule (rule 1 1 (lambda (es rs sc) (answer (result-else (car rs)) (result-then (car rs))))))
(define assert-rule (rule 1 1 (lambda (es rs sc) (also (result-then (car rs)) (value 'void)))))
(define (same-rule name)
  (rule 2 (if (eq? name '=) #f 2)
    (lambda (es rs sc)
      (if (eq? name '=)
          (for-each (lambda (e r) (if (not (good? r number sc)) (mismatch e r sc number number)))
                    es rs))
      (let ((answers (map (lambda (a b) (compared name a b))
                          (first-ones rs (- (length rs) 1)) (cdr rs))))
        (answer (apply conj (map result-then answers)) (apply disj (map result-else answers)))))))
(define number '(or int frac float complex))
;; name says that a and b are the same, or not.  If they are, one has all types that the other has,
;; as far as this name can tell.  If they are not, and one is known exactly, then the other is
;; something else.
(define (compared name a b)
  (define (one-way a b)                 ; what this says about a: (then else)
    (let ((o (result-object a)) (t (result-type b)))
      (if (not o) (list yes yes)
          (list (list 'is o (like name t))
                (if (known-exactly? name t) (list 'isnt o t) yes)))))
  (let ((x (one-way a b)) (y (one-way b a)))
    (answer (conj (first x) (first y)) (conj (second x) (second y)))))
(define (known-exactly? name t)
  (case (tag t)
    ((null true false sym) #t)
    ((num) (not (eq? name 'eq?)))       ; a large number can be there twice, and then this says no
    ((text) (eq? name 'equal?))
    (else #f)))
(define (like name t)                   ; the type of all that can be the same as a t
  (define (equal-to m)                  ; equal? looks only at how things are now
    (case (tag m)
      ((text) 'string) ((pair) '(pair any any)) ((vec) 'vector) ((rec) (list 'rec (second m)))
      ((fn both param) 'procedure) ((var own void other any) 'any) (else m)))
  (define (same-number m)
    (if (tagged? m 'num 'nat 'byte 'int 'frac) (list 'or m 'float 'complex) number))
  (case name
    ((equal?) (join* (map equal-to (kinds-in t)))) ((=) (join* (map same-number (kinds-in t))))
    (else t)))

;;; Procedures that take any number of arguments, and give something of each of them.
(define (for-each-argument result)      ; result: from the types of the arguments
  (lambda (e sc want)
    (let* ((ids (map (lambda (e) (fresh 'A)) (cdr e)))
           (types (map (lambda (id) (list 'var id)) ids)))
      (apply-to (value (make-fn ids types #f (result types) #f))
                (map-in-order (lambda (e) (read-argument e sc)) (cdr e)) sc want))))
(define list-rule (for-each-argument (lambda (ts) (fold pair-type 'null (reverse ts)))))
(define values-rule
  (for-each-argument (lambda (ts) (if (= 1 (length ts)) (car ts) (cons 'many ts)))))

;; (call/cc f): f gets a procedure that never comes back.  What it is given becomes the value of
;; this expression, and that is all it may be given.
(define (escape-rule e sc want)
  (if (not (= 2 (length e))) (wrong "this takes 1 argument"))
  (if (not want)
      (wrong (list "nobody has said what this can give, and so not what its procedure may be given:"
                   "say it with (ann (call/cc ...) type)")))
  (let ((escape (make-fn '() (if (tagged? want 'many) (cdr want) (list want)) #f none #f)))
    (also (result-after (look (second e) sc (make-fn '() (list escape) #f want #f)))
      (value want))))
