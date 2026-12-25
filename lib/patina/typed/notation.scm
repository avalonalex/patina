;;; From the types that a person writes to those of this library, and back.
;;;
;;; What the names mean is a list of (name n type), or (name n make): how many types stand behind
;;; the name, and the type to whose end they go, or a procedure that makes a type of them.
(define standard-types
  (append
   (map (lambda (l) (list (first l) 0 (second l)))
        '((Any any) (Nothing (or)) (Integer int) (Natural nat) (Byte byte) (Fraction frac)
          (Rational (or int frac)) (Float float) (Real (or int frac float)) (Complex complex)
          (Number (or int frac float complex)) (Boolean (or true false)) (Null null) (Char char)
          (String string) (Symbol symbol) (Bytevector bytes) (Eof eof) (Void void) (Port port)
          (Error error) (Procedure procedure) (Vector vector) (Record record) (Other other)
          (Environment (own Environment))))
   (list '(Vectorof 1 (vec)) '(Parameterof 1 (param)) '(Promiseof 1 (own Promiseof))
         (list 'Listof 1 list-of) (list 'Pairof 2 pair-type))))

;; A type that makes no sense is an error, and the part that is wrong comes with it.
(define (wrong part . words)
  (define port (open-output-string))
  (for-each (lambda (w) (display w port)) words)
  (error (get-output-string port) part))
(define (twice? l) (and (pair? l) (or (and (memq (car l) (cdr l)) #t) (twice? (cdr l)))))

(define (parse t names)
  (define (one t) (parse-one t names))
  (cond ((symbol? t) (parse-name t '() t names))
        ((null? t) 'null) ((eq? t #t) 'true) ((eq? t #f) 'false) ((whole? t) (list 'num t))
        ((not (pair? t)) (wrong t "this is not a type:"))
        ((not (list? t)) (wrong t "a type is a list, and this ends with a dot and something else:"))
        ((and (pair? (cdr t)) (eq? (second t) ':))
         (wrong t "types with names and conditions in them are not there yet:"))
        ((assq (car t) names) (parse-name (car t) (cdr t) t names))
        (else
         (case (car t)
           ((quote)
            (cond ((not (= 2 (length t))) (wrong t "this is not a type:"))
                  ((symbol? (second t)) (list 'sym (second t)))
                  ((pair? (second t)) (wrong t "this is not a type:"))
                  (else (parse (second t) names))))
           ((U) (join* (map-in-order (lambda (t) (parse t names)) (cdr t))))
           ((List) (fold pair-type 'null (reverse (map-in-order one (cdr t)))))
           ((Values) (cons 'many (map-in-order one (cdr t))))
           ((->) (parse-procedure t names))
           ((case->)
            (let ((ts (map-in-order one (cdr t))))
              (if (and (pair? ts) (every? (lambda (t) (tagged? t 'fn)) ts)) (cons 'both ts)
                  (wrong t "case-> takes types that begin with ->, one or more:"))))
           ((All)
            (if (not (and (= 3 (length t)) (list? (second t)) (every? symbol? (second t))
                          (not (twice? (second t)))))
                (wrong t "I want (All (A ...) type), with different names:"))
            (let* ((ids (map fresh (second t)))
                   (f (parse (third t) (append (map variable-named (second t) ids) names))))
              (define (all f)
                (if (tagged? f 'fn) (cons 'fn (cons (append ids (fn-vars f)) (cddr f)))
                    (wrong t "All is for the type of a procedure:")))
              (if (tagged? f 'both) (cons 'both (map all (cdr f))) (all f))))
           (else (if (symbol? (car t)) (parse-name (car t) (cdr t) t names)
                     (wrong t "this is not a type:")))))))
(define (variable-named name id) (list name 0 (list 'var id)))
(define (parse-one t names)             ; where one value is, and not several at once
  (let ((new (parse t names)))
    (if (one-value? new) new (wrong t "here is a place for one value, and not for several:"))))
(define (parse-name name arguments t names)
  (let* ((meaning
          (or (assq name names)
              (wrong name "there is no type with this name"
                     (if (= 1 (string-length (symbol->string name)))
                         "; is an (All (A ...) ...) missing around it?" "")
                     ":")))
         (n (second meaning)) (type (third meaning)))
    (cond ((and (null? arguments) (tagged? type 'rec 'own))     ; Box: some box
           (append type (map (lambda (x) unknown) (make-list n))))
          ((not (= n (length arguments)))
           (wrong t "this name takes " n (if (= n 1) " type" " types") ", and gets "
                  (length arguments) ":"))
          (else (let ((ts (map-in-order (lambda (t) (parse-one t names)) arguments)))
                  (cond ((procedure? type) (apply type ts))
                        ((null? ts) type)
                        (else (append type ts))))))))
(define (parse-procedure t names)       ; (-> A ... R), (-> A ... B * R), and a test at the end
  (define (one t) (parse-one t names))
  (let next ((ts (cdr t)) (params '()) (rest #f))
    (cond ((null? ts) (wrong t "the last type in it is that of the result, and there is none:"))
          ((or (null? (cdr ts)) (eq? (second ts) ':))
           (let* ((result (parse (first ts) names))
                  (test (and (pair? (cdr ts)) (map-in-order one (test-of t (cddr ts))))))
             (if (and test (null? params))
                 (wrong t "this tests its first argument, and takes none:"))
             (make-fn '() (reverse params) rest result test)))
          (rest (wrong t "after the * comes the type of the result, and nothing else:"))
          ((eq? (second ts) '*) (next (cddr ts) params (one (first ts))))
          (else (next (cdr ts) (cons (one (first ts)) params) #f)))))
(define (test-of t after)               ; A, or A / B
  (cond ((= 1 (length after)) (list (first after) (first after)))
        ((and (= 3 (length after)) (eq? (second after) '/)) (list (first after) (third after)))
        (else (wrong t "after the : I want one type, or two with a / between them:"))))

;;; Named types: ((define-type name type) (define-type (name A ...) type) ...).  They can mention
;;; each other, so all the names come first.  Without a type nothing but the name is known.
(define (define-types forms names)      ; the names, and these
  (define (head-of form)                ; (name A ...)
    (let ((head (and (list? form) (<= 2 (length form) 3) (eq? (car form) 'define-type)
                     (if (pair? (second form)) (second form) (list (second form))))))
      (if (and (list? head) (every? symbol? head) (not (twice? (cdr head)))) head
          (wrong form "I want (define-type name type) or (define-type (name A ...) type):"))))
  (let* ((heads (map-in-order head-of forms))
         (ids (map (lambda (head) (map fresh head)) heads))     ; for the name, and for each A
         (names (append (map (lambda (form head ids)
                               (list (car head) (length (cdr head))
                                     (list (if (null? (cddr form)) 'own 'use) (car ids))))
                             forms heads ids)
                        names)))
    (define (each-type f)
      (for-each (lambda (form head ids) (if (pair? (cddr form)) (f form head ids)))
                forms heads ids))
    (if (twice? (map car heads)) (wrong (map car heads) "one of these names is defined twice:"))
    (each-type
     (lambda (form head ids)
       (define-name! (car ids) (cdr ids)
         (parse-one (third form) (append (map variable-named (cdr head) (cdr ids)) names)))))
    (each-type
     (lambda (form head ids)
       (if (bottomless? (car ids)) (wrong form "this type is defined by nothing but itself:"))
       (if (in-own-test? (car ids)) (wrong form "this type stands in a test of its own:"))))
    names))
;;; Two kinds of definitions make no sense.  Only names are followed here, because the types behind
;;; them can grow for ever.
(define (body name) (second (definition name)))
(define (arguments-for ids t)           ; of a (use name A ...), those for the parameters in ids
  (map cdr (filter (lambda (b) (memv (car b) ids))
                   (map cons (first (definition (second t))) (cddr t)))))

;; Such as (define-type A (U A Integer)): nobody could say what its members are.
(define (bottomless? name)
  (define (on-top found)                ; found: names and parameters that stand on top of it
    (define (add t found)
      (case (tag t)
        ((or) (fold add found (cdr t)))
        ((var) (with (second t) found))
        ((use) (fold add (with (second t) found) (arguments-for found t)))
        (else found)))
    (fold add found (map body (cons name (filter (lambda (id) (assv id definitions)) found)))))
  (and (memv name (closure on-top)) #t))
(define (with x l) (if (memv x l) l (cons x l)))
(define (closure more)                  ; from nothing on, for as long as there is more
  (let next ((found '()))
    (let ((all (more found))) (if (= (length all) (length found)) found (next all)))))

;; P = (-> Any Boolean : P) would be a paradox.  Take a procedure that says no to itself, and to
;; nothing else.  It is a P if its no is right, that is, if it is no P.  So no name may come back to
;; itself through a test.  It can also get into one by way of another name, as P does with
;; (define-type (Test A) (-> Any Boolean : A)) in (Test P).
(define (in-own-test? name)
  (define bodies (map body (mentioned (list 'use name) '())))
  (define (tests tested) (append-map (lambda (x) (tests-in x tested)) bodies))
  (define (parameters tested) (fold with tested (append-map type-variables (tests tested))))
  (any? (lambda (t) (memv name (mentioned t '()))) (tests (closure parameters))))
(define (mentioned x found)             ; the names that x needs, with all that these need
  (cond ((not (pair? x)) found)
        ((and (tagged? x 'use 'rec) (not (memv (second x) found)))
         (fold mentioned (mentioned (body (second x)) (cons (second x) found)) (cddr x)))
        (else (fold mentioned found x))))
(define (tests-in x tested)             ; the types that stand in a test there
  (if (not (pair? x)) '()
      (append (case (tag x)
                ((fn) (or (fn-test x) '())) ((use rec) (arguments-for tested x)) (else '()))
              (append-map (lambda (x) (tests-in x tested)) x))))

;;; Back again.
(define shown                           ; the types with a name, or a value, of their own
  (append '((true . #t) (false . #f) (null . '()))
          (map (lambda (l) (cons (third l) (first l))) standard-types)))
(define (show t)
  (cond ((assoc t shown) => cdr)
        (else
         (case (car t)
           ((num text) (second t))
           ((sym) (list 'quote (second t)))
           ((pair) (let next ((d t) (ts '()))
                     (cond ((tagged? d 'pair) (next (third d) (cons (show (second d)) ts)))
                           ((eq? d 'null) (cons 'List (reverse ts)))
                           (else (fold (lambda (a d) (list 'Pairof a d)) (show d) ts)))))
           ((vec) (list 'Vectorof (show (second t))))
           ((param) (list 'Parameterof (show (second t))))
           ((or) (let ((ts (map show (grouped (cdr t)))))
                   (if (null? (cdr ts)) (car ts) (cons 'U ts))))
           ((many) (cons 'Values (map show (cdr t))))
           ((both) (cons 'case-> (map show (cdr t))))
           ((var) (spelling (second t)))
           ((use rec own)
            (let ((name (spelling (second t))))
              (if (or (null? (cddr t)) (member unknown (cddr t))) name
                  (cons name (map show (cddr t))))))
           (else
            (let* ((test (fn-test t))
                   (arrow (append '(->) (map show (fn-params t))
                                  (if (fn-rest t) (list (show (fn-rest t)) '*) '())
                                  (list (show (fn-result t)))
                                  (cond ((not test) '())
                                        ((equal? (first test) (second test))
                                         (list ': (show (first test))))
                                        (else (list ': (show (first test)) '/
                                                    (show (second test))))))))
              (if (null? (fn-vars t)) arrow (list 'All (map spelling (fn-vars t)) arrow))))))))
(define (grouped ts)                    ; what has one name together is shown as one
  (define (group g ts)                  ; at the place of the first of them
    (if (not (every? (lambda (t) (member t ts)) (cdr g))) ts
        (let next ((ts ts) (seen? #f))
          (cond ((null? ts) '())
                ((not (member (car ts) (cdr g))) (cons (car ts) (next (cdr ts) seen?)))
                (seen? (next (cdr ts) #t))
                (else (cons g (next (cdr ts) #t)))))))
  (fold group ts '((or int frac float complex) (or int frac float) (or int frac) (or true false))))
