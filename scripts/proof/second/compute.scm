;;;; Values
;;; This kernel does not substitute.  It turns a term into a Scheme procedure
;;; and runs that, so Scheme's own variables do the substituting.  What comes
;;; out is a value: the term computed as far as its head.  It is one of
;;;
;;;   a sort or a number, which is the term itself;
;;;   a closure: a function or a function type, whose body is a procedure;
;;;   a head, which is a variable, a constant or a field of something that is no
;;;   constructor, with its arguments.

;; body: takes the value of the argument and answers that of the body.
(define-record-type <closure>
  (make-closure kind name info domain body)
  closure?
  (kind closure-kind) (name closure-name) (info closure-info)
  (domain closure-domain) (body closure-body))
(define (vpi? v) (and (closure? v) (eq? (closure-kind v) 'pi)))
(define (vsort? v) (and (term? v) (sort? v)))
(define (vlit? v) (and (term? v) (lit? v)))

;; If the head is a definition, `unfolded` promises what comes out without it.
;; The short form is what is compared first and what is printed.  `unlike` lists
;; the values whose arguments have been compared with these and were different.
(define-record-type <vapp>
  (make-vapp head args unfolded unlike)
  vapp?
  (head vapp-head) (args vapp-args) (unfolded vapp-unfolded)
  (unlike vapp-unlike set-vapp-unlike!))
(define (stuck head args) (make-vapp head args #f '()))

;; term: the variable or the constant.  height: of a definition, or -1.
;; apply: takes a list of arguments, answers the value of the head with them.
;; info: what the environment knows about the constant.  part: for a type with
;; projections a promise of its constructor's head, for a field what it is a field of.
(define-record-type <head>
  (make-head term type height apply info part)
  head?
  (term head-term) (type head-type) (height head-height) (apply head-apply)
  (info head-info) (part head-part))
(define (info-of v) (and (vapp? v) (head-info (vapp-head v))))

;; What nobody has asked for yet: a term, the values of its bound variables, and
;; a promise of the code for it.  `value` keeps what came out, once it is known.
(define-record-type <later>
  (make-later term vals code value)
  later?
  (term later-term) (vals later-vals) (code later-code)
  (value later-value set-later-value!))
(define (run l args) ((force (later-code l)) (later-vals l) args))

(define (now v)
  (cond ((later? v)
         (if (not (later-value v)) (set-later-value! v (run v '())))
         (later-value v))
        ((promise? v) (now (force v)))
        (else v)))

;; Go on until the head is no definition.
(define (head-normal v)
  (let ((v (now v)))
    (if (and (vapp? v) (vapp-unfolded v)) (head-normal (vapp-unfolded v)) v)))

(define (apply-value f args)
  (let ((f (now f)))
    (cond ((null? args) f)
          ((closure? f) (step!) (run ((closure-body f) (car args)) (cdr args)))
          ((vapp-unfolded f)
           => (lambda (u)
                (make-vapp (vapp-head f) (append (vapp-args f) args)
                           (delay (apply-value u args)) '())))
          (else ((head-apply (vapp-head f)) (append (vapp-args f) args))))))

(define (variable t type)
  (letrec ((h (make-head t type -1 (lambda (args) (stuck h args)) #f #f))) (stuck h '())))
(define (new-variable name type) (variable (fresh-fvar name (read-back type)) type))
(define (variable-for c) (new-variable (closure-name c) (closure-domain c)))

;;;; From terms to values
;;; The code for a term takes the values of the bound variables, innermost first,
;;; and a list of arguments.  It answers the value of the term with them.

(define (compile env t)
  (step!)
  (case (term-kind t)
    ((app)
     (let ((f (compile env (app-fn t))) (a (compile-later env (app-arg t))))
       (lambda (vals args) (f vals (cons (a vals) args)))))
    ((bvar)
     (let ((i (bvar-index t))) (lambda (vals args) (apply-value (list-ref vals i) args))))
    ((const) (let ((h (constant env t))) (lambda (vals args) ((head-apply h) args))))
    ((lam pi)                           ; only a `lam` ever has arguments
     (let ((domain (compile-later env (binder-type t)))
           (code (delay (compile env (binder-body t)))))
       (lambda (vals args)
         (step!)
         (if (pair? args)
             ((force code) (cons (car args) vals) (cdr args))
             (make-closure (term-kind t) (binder-name t) (binder-info t) (domain vals)
                           (lambda (x) (make-later (binder-body t) (cons x vals) code #f)))))))
    ((let)
     (let ((value (compile-later env (let-value t))) (body (compile env (let-body t))))
       (lambda (vals args) (body (cons (value vals) vals) args))))
    ((sort lit) (lambda (vals args) t))
    ((proj)
     (let ((s (compile-later env (proj-struct t))))
       (lambda (vals args) (apply-value (field (proj-of t) (proj-index t) (s vals)) args))))
    (else (let ((v (free-variable env t))) (lambda (vals args) (apply-value v args))))))

;; The same for a part that may not be needed: what comes out waits.
(define (compile-later env t)
  (let ((code (delay (compile env t))))
    (cond ((bvar? t) (lambda (vals) (list-ref vals (bvar-index t))))
          ((= (term-range t) 0)         ; closed: one value serves always
           (let ((v (make-later t '() code #f))) (lambda (vals) v)))
          (else (lambda (vals) (make-later t vals code #f))))))
(define (later env t vals) ((compile-later env t) vals))

;; In each question a free variable gets its value once, and a constant with its
;; levels gets its head once.  `seen` finds them, by number and by name.
(define seen #f)

(define (free-variable env t)
  (or (hash-table-ref/default seen (fvar-id t) #f)
      (let ((v (variable t (later env (fvar-type t) '()))))
        (hash-table-set! seen (fvar-id t) v)
        v)))

(define (constant env c)
  (let ((heads (hash-table-ref/default seen (const-name c) '())))
    (let loop ((hs heads))
      (cond ((null? hs)
             (let ((h (make-constant env c (declaration-of env c))))
               (hash-table-set! seen (const-name c) (cons h heads))
               h))
            ((same-levels? c (head-term (car hs)) level-same?) (car hs))
            (else (loop (cdr hs)))))))

(define (declaration-of env c)
  (let ((d (environment-ref env (const-name c))))
    (if (not d) (refuse "unknown constant" (const-name c)))
    (if (not (= (size (const-levels c)) (size (declaration-params d))))
        (refuse "wrong number of universe levels" (const-name c)))
    d))

(define (same-levels? c d same?)
  (let loop ((x (const-levels c)) (y (const-levels d)))
    (if (or (null? x) (null? y))
        (eq? x y)
        (and (same? (car x) (car y)) (loop (cdr x) (cdr y))))))

(define (delta-height env t)
  (let* ((head (term-head t))
         (d (and (const? head) (environment-ref env (const-name head)))))
    (and d (eq? (declaration-kind d) 'definition) (declaration-height d))))

;; Only definitions unfold.  What a theorem says matters, not how it was proved.
(define (make-constant env c d)
  (define (at-levels t)
    (instantiate-level-params t (declaration-params d) (const-levels c)))
  (define (by rule) (lambda (args) (step!) (or (rule args) (stuck h args))))
  (define h
    (make-head
     c (later env (at-levels (declaration-type d)) '()) (or (delta-height env c) -1)
     (case (declaration-kind d)
       ((definition)
        (let ((code (delay (compile env (at-levels (declaration-value d))))))
          (lambda (args) (step!) (make-vapp h args (delay ((force code) '() args)) '()))))
       ((recursor) (by (recursor-rule env c (declaration-data d) at-levels)))
       ((quotient) (by (quotient-rule (declaration-name d))))
       (else (lambda (args) (stuck h args))))
     (declaration-data d)
     (and (can? 'projections (declaration-data d))
          (delay (constant env (mk-const (car (inductive-constructors (declaration-data d)))
                                         (const-levels c)))))))
  h)

;;;; Records and numbers

;; Field number i of s, a value whose type has this name.
(define (field name i s)
  (let* ((v (head-normal s)) (c (info-of v)))
    (if (constructor-info? c)
        (now (list-ref (vapp-args v) (+ (constructor-nparams c) i)))
        (letrec ((h (make-head (mk-proj name i proof-of-nothing)
                               (delay (field-type (type-after (vapp-head v) (vapp-args v)) s i))
                               -1 (lambda (args) (stuck h args)) #f s)))
          (stuck h '())))))
(define proof-of-nothing (mk-bvar 0))   ; a place in the term that nobody looks at
;; The same, but it waits like any other value.
(define (field-later name i s)
  (make-later (mk-proj name i (mk-bvar 0)) (list s)
              (delay (lambda (vals args) (apply-value (field name i s) args))) #f))
;; The constructor of this type, applied to the first n fields of s.
(define (constructed type s n)
  (let* ((t (head-normal type)) (name (const-name (head-term (vapp-head t)))))
    (stuck (force (head-part (vapp-head t)))
           (append (vapp-args t)
                   (let fields ((i 0))
                     (if (= i n) '() (cons (field-later name i s) (fields (+ i 1)))))))))
;; What the constructor wants after them.
(define (field-type type s i)
  (let ((c (constructed type s i)))
    (closure-domain (head-normal (type-after (vapp-head c) (vapp-args c))))))
(define (constructor? v) (constructor-info? (info-of v)))

(define (open-number env v)
  (let ((n (lit-value v)))
    (if (= n 0)
        (stuck (constant env (mk-const 'Nat.zero '())) '())
        (stuck (constant env (mk-const 'Nat.succ '())) (list (mk-lit (- n 1)))))))
;; Is v the number n, if it does not compute?
(define (is-number? v n)
  (case (applied-constant-name v)
    ((Nat.zero) (= n 0))
    ((Nat.succ) (and (> n 0) (same? (mk-lit (- n 1)) (car (vapp-args v)))))
    (else #f)))

;;;; What recursors and quotients compute
;;; A rule takes the arguments and answers what comes out, or #f.

(define (list-prefix l n)
  (if (= n 0) '() (cons (car l) (list-prefix (cdr l) (- n 1)))))

(define (applied-constant-name v)
  (let ((t (and (vapp? v) (head-term (vapp-head v))))) (and t (const? t) (const-name t))))

(define (recursor-rule env c r at-levels)
  (let* ((nparams (recursor-nparams r))
         (first-index (+ nparams 1 (recursor-nminors r)))
         (at (+ first-index (recursor-nindices r)))
         (rules (map (lambda (rule)
                       (cons (car rule) (delay (compile env (at-levels (cdr rule))))))
                     (recursor-rules r))))
    ;; A recursor with rules can make data, so it has one level more than its
    ;; type, in front.
    (define (applied name args)
      (stuck (constant env (mk-const name (cdr (const-levels c)))) args))
    ;; The recursor's own arguments say what it takes apart.
    (define (major-type args)
      (applied (recursor-inductive r)
               (append (list-prefix args nparams)
                       (list-prefix (list-tail args first-index) (recursor-nindices r)))))
    ;; "K": an inductive proposition with one constructor and no fields, such as
    ;; equality, computes on any proof whose type fits that constructor.
    (define (nullary-constructor args)
      (let ((v (applied (caar rules) (list-prefix args nparams))))
        (and (same? (type-after (vapp-head v) (vapp-args v)) (major-type args)) v)))
    (define (major args)
      (cond ((and (recursor-k? r) (nullary-constructor args)))
            ((and (recursor-proofs? r) (proposition? (major-type args)))
             (as-written env (list-ref args at) '()))
            (else (head-normal (list-ref args at)))))
    ;; A record is the record of its fields, and a number is made by a constructor too.
    (define (with-constructor args)
      (let ((m (major args)))
        (cond ((constructor? m) m)
              ((recursor-eta r) => (lambda (n) (constructed (major-type args) (or m (list-ref args at)) n)))
              ((vlit? m) (open-number env m))
              (else m))))
    (lambda (args)
      (and (pair? rules) (> (length args) at)
           (let* ((m (with-constructor args)) (rule (assq (applied-constant-name m) rules)))
             (and rule
                  ((force (cdr rule)) '()
                   (append (list-prefix args first-index)
                           (list-tail (vapp-args m) nparams)
                           (list-tail args (+ at 1))))))))))

;; A proof is never run.  A recursor computes on one only if the constructor is
;; there in writing: this answers it with its arguments, or #f.
(define (as-written env proof args)
  (and (later? proof)
       (let* ((t (later-term proof)) (vals (later-vals proof)) (head (term-head t))
              (args (append (map (lambda (a) (later env a vals)) (term-args t)) args)))
         (cond ((const? head) (stuck (constant env head) args))
               ((bvar? head) (as-written env (list-ref vals (bvar-index head)) args))
               (else #f)))))

;; Quot.lift A r B f h (Quot.mk A r a) = f a;  Quot.ind likewise.
(define (quotient-rule name)
  (let ((position (case name ((Quot.lift) 5) ((Quot.ind) 4) (else #f))))
    (lambda (args)
      (and position (> (length args) position)
           (let ((q (head-normal (list-ref args position))))
             (and (eq? (applied-constant-name q) 'Quot.mk) (= 3 (length (vapp-args q)))
                  (apply-value (list-ref args 3)
                               (cons (list-ref (vapp-args q) 2)
                                     (list-tail args (+ position 1))))))))))

;;;; From values to terms
;;; What waits is answered as it was written, with its variables filled in.  So
;;; messages, and everybody outside, see the terms that substitution would make.

(define (read-back v)
  (cond ((later? v) (close (later-term v) (later-vals v)))
        ((promise? v) (read-back (force v)))
        ((closure? v)
         (let ((x (variable-for v)))
           (binder (closure-kind v) (closure-name v) (read-back (closure-domain v))
                   (abstract (read-back ((closure-body v) x)) (head-term (vapp-head x)))
                   (closure-info v))))
        ((vapp? v) (apply-term (read-head (vapp-head v)) (map read-back (vapp-args v))))
        (else v)))

(define (read-head h)
  (let ((t (head-term h)))
    (if (proj? t) (mk-proj (proj-of t) (proj-index t) (read-back (head-part h))) t)))

(define (close t vals)
  (let walk ((t t) (depth 0))
    (cond ((<= (term-range t) depth) t)
          ((bvar? t) (read-back (list-ref vals (- (bvar-index t) depth))))
          (else (map-parts t depth walk)))))

;;;; Types of values

;; The type of a head with these arguments.
(define (type-after head args)
  (let loop ((type (head-type head)) (args args))
    (if (null? args)
        type
        (loop ((closure-body (head-normal type)) (car args)) (cdr args)))))

;; The level of a type, given what type that has: it must be a sort.
(define (level-of type its-type)
  (let ((s (head-normal its-type)))
    (if (vsort? s) (sort-level s) (refuse "not a type" (read-back type) (read-back s)))))

;; Is this type a proposition?  Something that is no type at all is an error,
;; not a no: Lean's kernel once answered no, and that proved False.
(define (proposition? type)
  (let ((v (now type)))
    (cond ((vapp? v)
           (level=? (level-of v (type-after (vapp-head v) (vapp-args v))) level-zero))
          ((vpi? v) (proposition? ((closure-body v) (variable-for v))))
          ((vsort? v) #f)
          (else (refuse "not a type" (read-back type))))))

;;;; Definitional equality
;;; Two values are compared at their type.  At a proposition there is nothing to
;;; compare: that is proof irrelevance.  At a function type both are applied to
;;; one new variable: that is eta.  At a record type each is the record of its fields.

(define (equal-at? type a b)
  (or (eq? a b)
      (proposition? type)
      (let loop ((type type) (a a) (b b))
        (let ((t (head-normal type)))
          (if (vpi? t)
              (let ((x (list (variable-for t))))
                (loop ((closure-body t) (car x)) (apply-value a x) (apply-value b x)))
              (or (same? a b)
                  (and (can? 'eta (info-of t)) (same-record? t a b))))))))

;; Two that are not the same as they stand.
(define (same-record? type a b)
  (let* ((a (head-normal a)) (b (head-normal b)) (n (constructor-nfields (head-info (force (head-part (vapp-head type)))))))
    (cond ((and (constructor? a) (constructor? b)) #f)
          ((constructor? a) (same-application? a (constructed type b n)))
          ((constructor? b) (same-application? (constructed type a n) b))
          (else (one-element? type)))))

;; No more than one element: a record of proofs and of fields with such types, or a
;; function that makes one.
(define (one-element? type)
  (define (under t) ((closure-body t) (variable-for t)))
  (let ((t (head-normal type)))
    (cond ((vpi? t) (one-element? (under t)))
          ((can? 'eta (info-of t))
           (let ((c (constructed t #f 0)))
             (let loop ((t (head-normal (type-after (vapp-head c) (vapp-args c)))))
               (or (not (vpi? t))
                   (and (or (proposition? (closure-domain t)) (one-element? (closure-domain t)))
                        (loop (head-normal (under t))))))))
          (else #f))))

;; Two types, or two values whose type is no proposition and no function type.
;; Definitions are unfolded one at a time, and only when nothing else helps.
(define (same? a b)
  (step!)
  (let* ((a (now a)) (b (now b))
         (ua (and (vapp? a) (vapp-unfolded a)))
         (ub (and (vapp? b) (vapp-unfolded b))))
    (cond ((eq? a b) #t)
          ((or ua ub)
           (let ((ha (if ua (head-height (vapp-head a)) -1))
                 (hb (if ub (head-height (vapp-head b)) -1)))
             (cond ((> ha hb) (same? ua b))
                   ((< ha hb) (same? a ub))
                   (else (or (same-application? a b) (same? ua ub))))))
          ((and (vapp? a) (vapp? b)) (same-application? a b))
          ((and (vpi? a) (vpi? b))
           (and (same? (closure-domain a) (closure-domain b))
                (let ((x (variable-for a)))
                  (same? ((closure-body a) x) ((closure-body b) x)))))
          ((and (vsort? a) (vsort? b)) (level=? (sort-level a) (sort-level b)))
          ((and (vlit? a) (vlit? b)) (= (lit-value a) (lit-value b)))
          ((vlit? a) (is-number? b (lit-value a)))
          ((vlit? b) (is-number? a (lit-value b)))
          (else #f))))

;; The same head, and the same arguments?  The type of the head gives the type of
;; each argument.  A no is remembered, for the same two values come back.
(define (same-application? a b)
  (and (same-head? (vapp-head a) (vapp-head b))
       (not (memq b (vapp-unlike a)))
       (or (let loop ((type (head-type (vapp-head a))) (x (vapp-args a)) (y (vapp-args b)))
             (cond ((null? x) (null? y))
                   ((null? y) #f)
                   (else
                    (let ((type (head-normal type)))
                      (and (equal-at? (closure-domain type) (car x) (car y))
                           (loop ((closure-body type) (car x)) (cdr x) (cdr y)))))))
           (begin (set-vapp-unlike! a (cons b (vapp-unlike a))) #f))))

(define (same-head? h k)
  (let ((f (head-term h)) (g (head-term k)))
    (and (eq? (term-kind f) (term-kind g))
         (case (term-kind f)
           ((const) (and (eq? (const-name f) (const-name g)) (same-levels? f g level=?)))
           ((proj) (and (same-field? f g) (same? (head-part h) (head-part k))))
           (else (eqv? (fvar-id f) (fvar-id g)))))))

;;;; Typing
;;; Types are values.  `vals` and `types` hold the value and the type of each
;;; bound variable, innermost first.  With check? the term is not trusted and
;;; every part is checked.  Without it the term is known to have a type, and the
;;; shortest way to it is taken.

(define (infer-type env t vals types check?)
  (step!)
  (case (term-kind t)
    ((fvar) (later env (fvar-type t) '()))
    ((bvar) (list-ref types (bvar-index t)))
    ((sort) (mk-sort (level-succ (sort-level t))))
    ((const) (head-type (constant env t)))
    ((app)
     (let loop ((type (infer-type env (term-head t) vals types check?)) (args (term-args t)))
       (if (null? args)
           type
           (let ((f (head-normal type)))
             (if (not (vpi? f))
                 (refuse "applied, but not a function" (close t vals) (read-back f)))
             (if check? (check-type env (car args) (closure-domain f) vals types))
             (loop ((closure-body f) (later env (car args) vals)) (cdr args))))))
    ((lam)
     (let ((domain (later env (binder-type t) vals)))
       (define (body x check?)
         (infer-type env (binder-body t) (cons x vals) (cons domain types) check?))
       (if check?
           (begin (level-of domain (infer-type env (binder-type t) vals types #t))
                  (body (new-variable (binder-name t) domain) #t)))
       ;; often nobody asks for the type of the body, so it waits
       (make-closure 'pi (binder-name t) (binder-info t) domain
                     (lambda (x) (delay (body x #f))))))
    ((pi)
     (let* ((domain (later env (binder-type t) vals))
            (l1 (level-of domain (infer-type env (binder-type t) vals types check?)))
            (vals (cons (new-variable (binder-name t) domain) vals))
            (l2 (level-of (later env (binder-body t) vals)
                          (infer-type env (binder-body t) vals (cons domain types) check?))))
       (mk-sort (level-imax l1 l2))))
    ((lit)
     (if (and check? (not (standard-numbers? env)))
         (refuse "numbers need the standard natural numbers" 'Nat))
     (head-type (constant env (mk-const 'Nat.zero '()))))
    ((proj)
     (let* ((type (head-normal (infer-type env (proj-struct t) vals types check?))) (info (info-of type)))
       (if (not (and (can? 'projections info)
                     (eq? (applied-constant-name type) (proj-of t))
                     (< (proj-index t)
                        (constructor-nfields (head-info (force (head-part (vapp-head type))))))))
           (refuse "no such field" (close t vals) (read-back type)))
       (field-type type (later env (proj-struct t) vals) (proj-index t))))
    (else                               ; let
     (let ((type (later env (let-type t) vals)))
       (if check?
           (begin (level-of type (infer-type env (let-type t) vals types #t))
                  (check-type env (let-value t) type vals types)))
       (infer-type env (let-body t) (cons (later env (let-value t) vals) vals)
                   (cons (delay (infer-type env (let-value t) vals types #f)) types)
                   check?)))))

(define (check-type env t type vals types)
  (let ((found (infer-type env t vals types #t)))
    (if (not (same? found type))
        (refuse "type mismatch:" (close t vals) "has type" (read-back found)
                "but is expected to have type" (read-back type)))))

;;;; The same questions about terms

(define (value-of env t)
  (if (> (term-range t) 0) (refuse "loose bound variable" t))
  (later env t '()))
(define (type-of env t check?)
  (if (> (term-range t) 0) (refuse "loose bound variable" t))
  (infer-type env t '() '() check?))

(define (infer env t check?) (read-back (type-of env t check?)))
(define (infer-sort env t check?) (level-of (value-of env t) (type-of env t check?)))
(define (check env t type) (check-type env t (value-of env type) '() '()))
(define (prop? env type) (level=? (infer-sort env type #f) level-zero))
(define (def-eq? env a b)
  (let ((type (type-of env a #f)))
    (and (same? type (type-of env b #f))
         (equal-at? type (value-of env a) (value-of env b)))))

;; If nothing was computed the answer is t itself: others look with eq?.
(define (whnf-core env t) (unless-same t (now (value-of env t))))
(define (whnf env t) (unless-same t (head-normal (value-of env t))))
(define (unless-same t v)
  (if (memq (term-kind t) '(sort lam pi lit))
      t
      (let ((u (read-back v))) (if (same-spine? t u) t u))))
;; What was not touched comes back as it is: the head, and each argument.
(define (same-spine? t u)
  (or (eq? t u)
      (and (app? t) (app? u)
           (eq? (app-arg t) (app-arg u)) (same-spine? (app-fn t) (app-fn u)))))
