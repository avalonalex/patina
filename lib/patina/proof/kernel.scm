;;; The kernel.  Everything that must be right for a theorem to be believed.

;; Lean marks its kernel's messages in the same way.
(define (refuse message . irritants)
  (apply error (string-append "(kernel) " message) irritants))

;; Every question ends: with a yes, with a refusal, or by giving up.  A short
;; term can ask for more computation than anybody wants to wait for, so steps
;; are counted.  Giving up says nothing about the truth.
(define step-limit 5000000)
(define steps-left step-limit)
(define (set-step-limit! n) (set! step-limit n))
(define (step!)
  (set! steps-left (- steps-left 1))
  (if (< steps-left 0) (refuse "gave up; steps allowed:" step-limit)))

;;;; Universe levels
;;; A level denotes a natural number that depends on the level parameters.
;;; One level can use another twice, that one a third twice, and so on, so a
;;; walk over all of it may never end.  Hence `param?`: does a parameter occur?
;;; Walks stop where none does, and they count their steps.

(define-record-type <level>
  (make-level kind a b param?)
  level?
  (kind level-kind) (a level-a) (b level-b) (param? level-has-param?))

(define level-zero (make-level 'zero #f #f #f))
(define (level-succ a) (make-level 'succ a #f (level-has-param? a)))
(define (level-param name) (make-level 'param name #f #t))
(define (level-of-two kind a b)
  (let ((in-a? (level-has-param? a)) (in-b? (level-has-param? b)))
    (make-level kind a b (or in-a? in-b?))))
(define (level-max a b) (if (eq? a b) a (level-of-two 'max a b)))
(define (level-imax a b)
  (case (level-kind b)
    ((zero) level-zero)
    ((succ) (level-max a b))
    (else (if (eq? a b) a (level-of-two 'imax a b)))))

;; The same tree, not merely the same number.
(define (level-same? a b)
  (step!)
  (or (eq? a b)
      (and (eq? (level-kind a) (level-kind b))
           (case (level-kind a)
             ((zero) #t)
             ((param) (eq? (level-a a) (level-a b)))
             ((succ) (level-same? (level-a a) (level-a b)))
             (else (and (level-same? (level-a a) (level-a b))
                        (level-same? (level-b a) (level-b b))))))))

(define (level-parameters l found)
  (step!)
  (if (not (level-has-param? l))
      found
      (case (level-kind l)
        ((param) (if (memq (level-a l) found) found (cons (level-a l) found)))
        ((succ) (level-parameters (level-a l) found))
        (else (level-parameters (level-a l) (level-parameters (level-b l) found))))))

;; With each parameter known to be zero (it is in `zeros`) or positive, `imax`
;; can be decided, and a level is the maximum of a constant and of terms
;; `parameter + offset`.  Answer that: (constant (parameter . offset) ...).
(define (level-normal l zeros)
  (step!)
  (case (level-kind l)
    ((zero) '(0))
    ((param) (if (memq (level-a l) zeros) '(0) (list 0 (cons (level-a l) 0))))
    ((succ)
     (let ((n (level-normal (level-a l) zeros)))
       (cons (+ 1 (car n))
             (map (lambda (t) (cons (car t) (+ 1 (cdr t)))) (cdr n)))))
    ((max) (normal-max (level-normal (level-a l) zeros)
                       (level-normal (level-b l) zeros)))
    ((imax)
     (let ((b (level-normal (level-b l) zeros)))
       (if (equal? b '(0))
           b
           (normal-max (level-normal (level-a l) zeros) b))))))

(define (normal-max m n)
  (let loop ((ts (cdr m)) (acc (cdr n)))
    (if (null? ts)
        (cons (max (car m) (car n)) acc)
        (let ((old (assq (caar ts) acc)))
          (loop (cdr ts)
                (cond ((not old) (cons (car ts) acc))
                      ((>= (cdr old) (cdar ts)) acc)
                      (else (cons (car ts)
                                  (let remove ((a acc))
                                    (if (eq? (car a) old)
                                        (cdr a)
                                        (cons (car a) (remove (cdr a)))))))))))))

;; m <= n for every positive value of the parameters.
(define (normal<=? m n)
  (and (or (<= (car m) (car n))
           (let any ((ts (cdr n)))
             (and (pair? ts)
                  (or (<= (car m) (+ 1 (cdar ts))) (any (cdr ts))))))
       (let every ((ts (cdr m)))
         (or (null? ts)
             (let ((t (assq (caar ts) (cdr n))))
               (and t (<= (cdar ts) (cdr t)) (every (cdr ts))))))))

;; Is a <= b whatever the parameters are?  Try each choice of which are zero.
(define (level<=? a b)
  (or (level-same? a b)
      (let split ((ps (level-parameters a (level-parameters b '()))) (zeros '()))
        (if (null? ps)
            (normal<=? (level-normal a zeros) (level-normal b zeros))
            (and (split (cdr ps) (cons (car ps) zeros))
                 (split (cdr ps) zeros))))))

(define (level=? a b)
  (or (level-same? a b) (and (level<=? a b) (level<=? b a))))

(define (level-never-zero? l) (level<=? (level-succ level-zero) l))

(define (level-substitute l params values)
  (let walk ((l l))
    (step!)
    (if (not (level-has-param? l))
        l
        (case (level-kind l)
          ((param)
           (let loop ((ps params) (vs values))
             (cond ((null? ps) l)
                   ((eq? (car ps) (level-a l)) (car vs))
                   (else (loop (cdr ps) (cdr vs))))))
          ((succ) (level-succ (walk (level-a l))))
          ((max) (level-max (walk (level-a l)) (walk (level-b l))))
          (else (level-imax (walk (level-a l)) (walk (level-b l))))))))

;;;; Terms
;;; One record type for all eight kinds.  `range` is one more than the largest
;;; bound-variable index that points outside the term, so 0 means there is
;;; none.  `flags` is 1 if a free variable occurs, 2 if a level parameter
;;; does, 3 for both.  They let a walk stop early.

(define-record-type <term>
  (make-term kind range flags a b c d)
  term?
  (kind term-kind) (range term-range) (flags term-flags)
  (a term-a) (b term-b) (c term-c) (d term-d))

(define (kind? k) (lambda (t) (eq? (term-kind t) k)))
(define bvar? (kind? 'bvar))
(define fvar? (kind? 'fvar))
(define sort? (kind? 'sort))
(define const? (kind? 'const))
(define app? (kind? 'app))
(define lam? (kind? 'lam))
(define pi? (kind? 'pi))
(define let? (kind? 'let))

(define bvar-index term-a)
(define fvar-id term-a)
(define fvar-name term-b)
(define fvar-type term-c)
(define sort-level term-a)
(define const-name term-a)
(define const-levels term-b)
(define app-fn term-a)
(define app-arg term-b)
(define binder-type term-a)
(define binder-body term-b)
(define binder-name term-c)
(define binder-info term-d)
(define let-type term-a)
(define let-body term-b)
(define let-name term-c)
(define let-value term-d)

(define (flags-or a b)
  (cond ((= a b) a) ((= a 0) b) ((= b 0) a) (else 3)))

(define (level-flags l) (if (level-has-param? l) 2 0))

(define (mk-bvar i) (make-term 'bvar (+ i 1) 0 i #f #f #f))
(define (mk-sort l) (make-term 'sort 0 (level-flags l) l #f #f #f))
(define (mk-const name levels)
  (make-term 'const 0
             (let loop ((ls levels) (f 0))
               (if (null? ls) f (loop (cdr ls) (flags-or f (level-flags (car ls))))))
             name levels #f #f))
(define (mk-app f a)
  (make-term 'app (max (term-range f) (term-range a))
             (flags-or (term-flags f) (term-flags a)) f a #f #f))
(define (binder kind name type body info)
  (make-term kind (max (term-range type) (- (term-range body) 1))
             (flags-or (term-flags type) (term-flags body)) type body name info))
(define (mk-lam name type body info) (binder 'lam name type body info))
(define (mk-pi name type body info) (binder 'pi name type body info))
(define (mk-let name type value body)
  (make-term 'let
             (max (term-range type) (term-range value) (- (term-range body) 1))
             (flags-or (term-flags type)
                       (flags-or (term-flags value) (term-flags body)))
             type body name value))

;; Does t mention a free variable or a level parameter?
(define (term-open? t) (> (term-flags t) 0))

(define next-id 0)
(define (fresh-fvar name type)
  (set! next-id (+ next-id 1))
  (make-term 'fvar 0 1 next-id name type 'explicit))
;; info is what a binder made from the variable will say: explicit or implicit.
;; The kernel never looks at it; it is for the reader and the elaborator.
(define fvar-info term-d)
(define (implicit v)
  (make-term 'fvar 0 1 (fvar-id v) (fvar-name v) (fvar-type v) 'implicit))

(define (apply-term f args)
  (if (null? args) f (apply-term (mk-app f (car args)) (cdr args))))
(define (term-head t) (if (app? t) (term-head (app-fn t)) t))
(define (term-args t)
  (let loop ((t t) (args '()))
    (if (app? t) (loop (app-fn t) (cons (app-arg t) args)) args)))

;; Rebuild t with f applied to its immediate parts.  f takes a part and how
;; many binders it is under.
(define (map-parts t depth f)
  (step!)
  (case (term-kind t)
    ((app) (mk-app (f (app-fn t) depth) (f (app-arg t) depth)))
    ((lam pi)
     (binder (term-kind t) (binder-name t)
             (f (binder-type t) depth) (f (binder-body t) (+ depth 1))
             (binder-info t)))
    ((let) (mk-let (let-name t) (f (let-type t) depth) (f (let-value t) depth)
                   (f (let-body t) (+ depth 1))))
    (else t)))

;; Put vals for the outermost loose bound variables of t: index 0 gets the
;; first.  vals have no loose variables themselves, so nothing needs shifting.
(define (instantiate* t vals)
  (if (null? vals)
      t
      (let ((n (length vals)))
        (let walk ((t t) (depth 0))
          (cond ((<= (term-range t) depth) t)
                ((bvar? t)
                 (let ((i (- (bvar-index t) depth)))
                   (if (< i n) (list-ref vals i) (mk-bvar (- (bvar-index t) n)))))
                (else (map-parts t depth walk)))))))
(define (instantiate t val) (instantiate* t (list val)))

;; The reverse: turn free variables into bound ones; the first of fvars gets
;; the largest index, as the outermost binder would.
(define (abstract* t fvars)
  (if (null? fvars)
      t
      (let ((n (length fvars)))
        (let walk ((t t) (depth 0))
          (cond ((even? (term-flags t)) t)
                ((fvar? t)
                 (let loop ((vs fvars) (i (- n 1)))
                   (cond ((null? vs) t)
                         ((eqv? (fvar-id (car vs)) (fvar-id t)) (mk-bvar (+ i depth)))
                         (else (loop (cdr vs) (- i 1))))))
                (else (map-parts t depth walk)))))))
(define (abstract t fvar) (abstract* t (list fvar)))

(define (over kind)
  (lambda (fvars body)
    (let loop ((vs (reverse fvars)) (body (abstract* body fvars)))
      (if (null? vs)
          body
          (loop (cdr vs)
                (binder kind (fvar-name (car vs))
                        (abstract* (fvar-type (car vs)) (reverse (cdr vs)))
                        body (fvar-info (car vs))))))))
(define lam-over (over 'lam))
(define pi-over (over 'pi))

(define (instantiate-level-params t params levels)
  (if (null? params)
      t
      (let walk ((t t) (depth 0))
        (cond ((< (term-flags t) 2) t)
              ((sort? t) (mk-sort (level-substitute (sort-level t) params levels)))
              ((const? t)
               (mk-const (const-name t)
                         (map (lambda (l) (level-substitute l params levels))
                              (const-levels t))))
              (else (map-parts t depth walk))))))

;;;; Environments

(define-record-type <declaration>
  (make-declaration kind name params type value height data)
  declaration?
  (kind declaration-kind) (name declaration-name) (params declaration-params)
  (type declaration-type) (value declaration-value) (height declaration-height)
  (data declaration-data))

;; log: a box holding all declarations, newest first.
(define-record-type <environment>
  (%make-environment table log)
  environment?
  (table environment-table) (log environment-log))
(define (make-environment) (%make-environment (make-hash-table eq?) (list '())))

(define (environment-ref env name)
  (hash-table-ref/default (environment-table env) name #f))
(define (environment-declarations env) (reverse (car (environment-log env))))

(define (commit! env ds)
  (for-each (lambda (d)
              (hash-table-set! (environment-table env) (declaration-name d) d)
              (set-car! (environment-log env) (cons d (car (environment-log env)))))
            ds))

;;;; Computation

(define (beta f args)
  (let loop ((f f) (args args) (vals '()))
    (if (and (lam? f) (pair? args))
        (loop (binder-body f) (cdr args) (cons (car args) vals))
        (apply-term (instantiate* f vals) args))))

;; Only definitions unfold.  What a theorem says matters, not how it was proved.
(define (constant-value env head)
  (let ((d (environment-ref env (const-name head))))
    (and d (eq? (declaration-kind d) 'definition)
         (instantiate-level-params (declaration-value d) (declaration-params d)
                                   (const-levels head)))))

;; Everything but unfolding definitions.
(define (whnf-core env t)
  (step!)
  (case (term-kind t)
    ((app)
     (let ((head (term-head t)))
       (case (term-kind head)
         ((lam) (whnf-core env (beta head (term-args t))))
         ((let) (whnf-core env (apply-term (whnf-core env head) (term-args t))))
         (else t))))
    ((let) (whnf-core env (instantiate (let-body t) (let-value t))))
    (else t)))

(define (unfold env t)
  (let ((head (term-head t)))
    (and (const? head)
         (let ((v (constant-value env head)))
           (and v (beta v (term-args t)))))))

(define (whnf env t)
  (let* ((t (whnf-core env t)) (u (unfold env t)))
    (if u (whnf env u) t)))

;;;; Typing
;;; With check? the term is not trusted and every part is checked.  Without it
;;; the term is known to have a type, and the shortest way to it is taken.

(define (infer env t check?)
  (step!)
  (case (term-kind t)
    ((fvar) (fvar-type t))
    ((sort) (mk-sort (level-succ (sort-level t))))
    ((const)
     (let ((d (environment-ref env (const-name t))))
       (if (not d) (refuse "unknown constant" (const-name t)))
       (if (not (= (length (const-levels t)) (length (declaration-params d))))
           (refuse "wrong number of universe levels" (const-name t)))
       (instantiate-level-params (declaration-type d) (declaration-params d)
                                 (const-levels t))))
    ((app) (infer-app env t check?))
    ((lam)
     (if check? (infer-sort env (binder-type t) #t))
     (let* ((x (fresh-fvar (binder-name t) (binder-type t)))
            (body (infer env (instantiate (binder-body t) x) check?)))
       (mk-pi (binder-name t) (binder-type t) (abstract body x) (binder-info t))))
    ((pi)
     (let* ((l1 (infer-sort env (binder-type t) check?))
            (x (fresh-fvar (binder-name t) (binder-type t)))
            (l2 (infer-sort env (instantiate (binder-body t) x) check?)))
       (mk-sort (level-imax l1 l2))))
    ((let)
     (if check?
         (begin (infer-sort env (let-type t) #t)
                (check env (let-value t) (let-type t))))
     (infer env (instantiate (let-body t) (let-value t)) check?))
    (else (refuse "loose bound variable" t))))

(define (infer-app env t check?)
  (let loop ((type (infer env (term-head t) check?)) (args (term-args t)) (vals '()))
    (cond ((null? args) (instantiate* type vals))
          ((pi? type)
           (if check? (check env (car args) (instantiate* (binder-type type) vals)))
           (loop (binder-body type) (cdr args) (cons (car args) vals)))
          (else
           (let ((type (whnf env (instantiate* type vals))))
             (if (pi? type)
                 (loop type args '())
                 (refuse "applied, but not a function" t type)))))))

(define (infer-sort env t check?)
  (let ((s (whnf env (infer env t check?))))
    (if (sort? s) (sort-level s) (refuse "not a type" t s))))

(define (check env t type)
  (let ((found (infer env t #t)))
    (if (not (def-eq? env found type))
        (refuse "type mismatch:" t "has type" found "but is expected to have type" type))))

;; Is this type a proposition?  Something that is no type at all is an error,
;; not a no: Lean's kernel once answered no, and that proved False.
(define (prop? env type) (level=? (infer-sort env type #f) level-zero))
(define (proof? env t) (prop? env (infer env t #f)))

;;;; Definitional equality

;; Same shape?  Two proofs of one thing?  If neither, compute, but unfold
;; definitions one at a time and only when nothing else helps.
(define (def-eq? env a b)
  (step!)
  (let ((quick (quick-eq env a b)))
    (cond ((boolean? quick) quick)
          ((proof-eq env a b) => (lambda (r) (eq? r 'yes)))
          (else (def-eq-again env a b)))))

;; #t, #f, or 'unknown when the two must be computed further.
(define (quick-eq env a b)
  (cond ((eq? a b) #t)
        ((not (eq? (term-kind a) (term-kind b))) 'unknown)
        (else
         (case (term-kind a)
           ((sort) (level=? (sort-level a) (sort-level b)))
           ((fvar) (if (eqv? (fvar-id a) (fvar-id b)) #t 'unknown))
           ((const) (if (same-constant? a b) #t 'unknown))
           ((lam pi) (binders-eq? env a b))
           (else 'unknown)))))

(define (same-constant? a b)
  (and (eq? (const-name a) (const-name b))
       (let loop ((x (const-levels a)) (y (const-levels b)))
         (or (null? x) (and (level=? (car x) (car y)) (loop (cdr x) (cdr y)))))))

(define (binders-eq? env a b)
  (and (def-eq? env (binder-type a) (binder-type b))
       (let ((x (fresh-fvar (binder-name a) (binder-type a))))
         (def-eq? env (instantiate (binder-body a) x)
                  (instantiate (binder-body b) x)))))

;; Two proofs of one proposition are equal.  #f: these are not proofs.
(define (proof-eq env a b)
  (let ((type (infer env a #f)))
    (and (prop? env type)
         (if (def-eq? env type (infer env b #f)) 'yes 'no))))

(define (delta-height env t)
  (let* ((head (term-head t))
         (d (and (const? head) (environment-ref env (const-name head)))))
    (and d (eq? (declaration-kind d) 'definition) (declaration-height d))))

(define (lazy-delta env a b)
  (let ((ha (delta-height env a)) (hb (delta-height env b)))
    (cond ((and (not ha) (not hb)) (stuck-eq? env a b))
          ((or (not hb) (and ha (> ha hb))) (def-eq-again env (unfold env a) b))
          ((or (not ha) (< ha hb)) (def-eq-again env a (unfold env b)))
          ((and (app? a) (app? b) (same-spine? env a b)) #t)
          (else (def-eq-again env (unfold env a) (unfold env b))))))

(define (def-eq-again env a b)
  (let* ((a (whnf-core env a)) (b (whnf-core env b)) (quick (quick-eq env a b)))
    (if (boolean? quick) quick (lazy-delta env a b))))

(define (same-spine? env a b)
  (let ((f (term-head a)) (g (term-head b)))
    (and (eq? (term-kind f) (term-kind g))
         (case (term-kind f)
           ((const) (same-constant? f g))
           ((fvar) (eqv? (fvar-id f) (fvar-id g)))
           (else #f))
         (let loop ((x (term-args a)) (y (term-args b)))
           (cond ((null? x) (null? y))
                 ((null? y) #f)
                 (else (and (def-eq? env (car x) (car y)) (loop (cdr x) (cdr y)))))))))

;; Neither side computes.
(define (stuck-eq? env a b)
  (or (same-spine? env a b)
      (eta-eq? env a b)
      (eta-eq? env b a)))

;; f = (fun x (f x))
(define (eta-eq? env a b)
  (and (lam? a) (not (lam? b))
       (let ((type (whnf env (infer env b #f))))
         (and (pi? type)
              (def-eq? env a
                       (mk-lam (binder-name type) (binder-type type)
                               (mk-app b (mk-bvar 0)) (binder-info type)))))))

;;;; Declarations

(define (check-header env name params type)
  (if (not (symbol? name)) (refuse "a name must be a symbol" name))
  (if (environment-ref env name) (refuse "already declared" name))
  (let loop ((ps params))
    (cond ((null? ps))
          ((not (and (pair? ps) (symbol? (car ps))))
           (refuse "universe parameters must be a list of symbols" name params))
          ((memq (car ps) (cdr ps)) (refuse "universe parameter given twice" name (car ps)))
          (else (loop (cdr ps)))))
  (check-closed name params type)
  (infer-sort env type #t))

;; No loose or free variable, and no undeclared universe parameter.
(define (check-closed name params t)
  (if (> (term-range t) 0) (refuse "loose bound variable" name t))
  (let walk ((t t) (depth 0))
    (define (check-level l)
      (for-each (lambda (p)
                  (if (not (memq p params))
                      (refuse "undeclared universe parameter" name p)))
                (level-parameters l '())))
    (cond ((= (term-flags t) 0) t)
          ((fvar? t) (refuse "free variable" name (fvar-name t)))
          ((sort? t) (check-level (sort-level t)) t)
          ((const? t) (for-each check-level (const-levels t)) t)
          (else (map-parts t depth walk)))))

(define (term-height env t)
  (let walk ((t t) (h 0))
    (case (term-kind t)
      ((const) (max h (or (delta-height env t) 0)))
      ((app) (walk (app-fn t) (walk (app-arg t) h)))
      ((lam pi) (walk (binder-type t) (walk (binder-body t) h)))
      ((let) (walk (let-type t) (walk (let-value t) (walk (let-body t) h))))
      (else h))))

(define (add! env kind name params type value height data)
  (let ((d (make-declaration kind name params type value height data)))
    (commit! env (list d))
    d))

(define (add-axiom! env name params type)
  (check-header env name params type)
  (add! env 'axiom name params type #f 0 #f))

(define (add-definition! env name params type value)
  (check-header env name params type)
  (check-closed name params value)
  (check env value type)
  (add! env 'definition name params type value (+ 1 (term-height env value)) #f))

(define (add-theorem! env name params type value)
  (let ((l (check-header env name params type)))
    (if (not (level=? l level-zero))
        (refuse "the type of a theorem must be a proposition" name type)))
  (check-closed name params value)
  (check env value type)
  (add! env 'theorem name params type value 0 #f))

;;;; The door: what other libraries get
;;; Whoever holds a pair can change it.  So no list of the kernel's own goes
;;; out and none from outside comes in: each is copied on the way.  Otherwise a
;;; theorem could be checked, and its levels changed afterwards.  And every
;;; question starts with a full supply of steps.
;;; One thing the door cannot see to: threads.  The kernel counts variables and
;;; steps, so only one thread may use it at a time.

(define (question f)
  (lambda args (set! steps-left step-limit) (apply f args)))

(define (door:mk-const name levels) (mk-const name (list-copy levels)))
(define (door:const-levels t) (list-copy (const-levels t)))
(define (door:declaration-params d) (list-copy (declaration-params d)))

(define door:level-substitute (question level-substitute))
(define door:level=? (question level=?))
(define door:level<=? (question level<=?))
(define door:instantiate (question instantiate))
(define door:instantiate* (question instantiate*))
(define door:abstract (question abstract))
(define door:abstract* (question abstract*))
(define door:lam-over (question lam-over))
(define door:pi-over (question pi-over))
(define door:instantiate-level-params (question instantiate-level-params))
;; Two questions.  The second believes that t has a type and only looks which:
;; quick, but its answer proves nothing.
(define door:infer (question (lambda (env t) (infer env t #t))))
(define type-of-checked (question (lambda (env t) (infer env t #f))))
(define door:whnf (question whnf))
(define door:whnf-core (question whnf-core))
(define door:def-eq? (question def-eq?))
(define door:prop? (question prop?))
(define door:add-axiom!
  (question (lambda (env name params type) (add-axiom! env name (list-copy params) type))))
(define door:add-definition!
  (question (lambda (env name params type value)
              (add-definition! env name (list-copy params) type value))))
(define door:add-theorem!
  (question (lambda (env name params type value)
              (add-theorem! env name (list-copy params) type value))))
