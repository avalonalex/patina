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

;; Some questions have a shortcut: to see that two terms are the same one, or to find
;; an answer that is known.  But whoever looks for a shortcut may look in vain.  So all
;; looks together get a quarter of the steps that the rest of the work takes, and 1,000
;; more.  If there are none left, the answer is found without.  They do not count for
;; the limit.
(define looks 0)
(define (may-look?)
  (and (< (* 4 looks) (+ 4000 (- step-limit steps-left)))
       (begin (set! looks (+ looks 1)) #t)))
(define (recall fits? known)            ; the first entry that fits
  (and (pair? known) (may-look?)
       (if (fits? (car known)) (car known) (recall fits? (cdr known)))))

;; A list can be long, so walks over lists count too: `length`, `memq` and `assq`.
(define (size l)
  (let loop ((l l) (n 0)) (if (null? l) n (begin (step!) (loop (cdr l) (+ n 1))))))
(define (among? x l)
  (and (pair? l) (begin (step!) (or (eq? x (car l)) (among? x (cdr l))))))
(define (entry x l)
  (and (pair? l) (begin (step!) (if (eq? x (caar l)) (car l) (entry x (cdr l))))))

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

;; The same tree, not merely the same number.  With may-look? a no may be a mistake.
(define (same-level? go-on?)
  (define (same? a b)
    (and (go-on?)
         (or (eq? a b)
             (and (eq? (level-kind a) (level-kind b))
                  (case (level-kind a)
                    ((zero) #t)
                    ((param) (eq? (level-a a) (level-a b)))
                    ((succ) (same? (level-a a) (level-a b)))
                    (else (and (same? (level-a a) (level-a b))
                               (same? (level-b a) (level-b b)))))))))
  same?)
(define level-same? (same-level? (lambda () (step!) #t)))
(define level-seen-same? (same-level? may-look?))
(define (levels-seen-same? x y)
  (or (eq? x y)
      (and (pair? x) (pair? y)
           (level-seen-same? (car x) (car y)) (levels-seen-same? (cdr x) (cdr y)))))

(define (level-parameters l found)
  (step!)
  (if (not (level-has-param? l))
      found
      (case (level-kind l)
        ((param) (if (among? (level-a l) found) found (cons (level-a l) found)))
        ((succ) (level-parameters (level-a l) found))
        (else (level-parameters (level-a l) (level-parameters (level-b l) found))))))

;; With each parameter known to be zero (it is in `zeros`) or positive, `imax`
;; can be decided, and a level is the maximum of a constant and of terms
;; `parameter + offset`.  Answer that: (constant (parameter . offset) ...).
(define (level-normal l zeros)
  (step!)
  (case (level-kind l)
    ((zero) '(0))
    ((param) (if (among? (level-a l) zeros) '(0) (list 0 (cons (level-a l) 0))))
    ((succ)
     (let ((n (level-normal (level-a l) zeros)))
       (cons (+ 1 (car n))
             (map (lambda (t) (step!) (cons (car t) (+ 1 (cdr t)))) (cdr n)))))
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
        (let ((old (entry (caar ts) acc)))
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
             (let ((t (entry (caar ts) (cdr n))))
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
             (step!)
             (cond ((null? ps) l)
                   ((null? vs) (refuse "wrong number of universe levels"))
                   ((eq? (car ps) (level-a l)) (car vs))
                   (else (loop (cdr ps) (cdr vs))))))
          ((succ) (level-succ (walk (level-a l))))
          ((max) (level-max (walk (level-a l)) (walk (level-b l))))
          (else (level-imax (walk (level-a l)) (walk (level-b l))))))))

;;;; Terms
;;; One record type for all ten kinds.  `range` is one more than the largest
;;; bound-variable index that points outside the term, so 0 means there is
;;; none.  `flags` is 1 if a free variable occurs, 2 if a level parameter
;;; does, 3 for both.  They let a walk stop early.
;;; hash: a number made from all its parts.  Two terms that are the same have the
;;; same hash, so if the hashes differ nobody has to look further.  Nothing is ever
;;; called equal because its hashes are.

(define (mix a b) (let ((c (+ (* 31 a) b 1))) (modulo (* c c) 16777213)))
(define (name-hash name)                ; what is no symbol is refused elsewhere
  (let* ((s (if (symbol? name) (symbol->string name) "")) (end (string-length s)))
    (let loop ((i (max 0 (- end 16))) (h 0))
      (if (= i end) h (loop (+ i 1) (mix h (char->integer (string-ref s i))))))))

(define-record-type <term>
  (make-term kind hash range flags a b c d)
  term?
  (kind term-kind) (hash term-hash) (range term-range) (flags term-flags)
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
(define lit? (kind? 'lit))
(define proj? (kind? 'proj))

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
(define lit-value term-a)
(define proj-of term-a)                 ; the name of the type that has this field
(define proj-index term-b)
(define proj-struct term-c)

(define (flags-or a b)
  (cond ((= a b) a) ((= a 0) b) ((= b 0) a) (else 3)))

(define (level-flags l) (if (level-has-param? l) 2 0))

(define (mk-bvar i) (make-term 'bvar i (+ i 1) 0 i #f #f #f))
(define (mk-sort l) (make-term 'sort 1 0 (level-flags l) l #f #f #f))
;; The hash is that of the name alone, so a copy with other levels has the same one.
(define (mk-const name levels) (const-with (name-hash name) name levels))
(define (const-with hash name levels)
  (make-term 'const hash 0
             (let loop ((ls levels) (f 0))
               (if (null? ls) f (loop (cdr ls) (flags-or f (level-flags (car ls))))))
             name levels #f #f))
(define (mk-app f a)
  (make-term 'app (mix (term-hash f) (term-hash a)) (max (term-range f) (term-range a))
             (flags-or (term-flags f) (term-flags a)) f a #f #f))
(define (binder kind name type body info)
  (make-term kind (mix (term-hash type) (term-hash body))
             (max (term-range type) (- (term-range body) 1))
             (flags-or (term-flags type) (term-flags body)) type body name info))
(define (mk-lam name type body info) (binder 'lam name type body info))
(define (mk-pi name type body info) (binder 'pi name type body info))
(define (mk-let name type value body)
  (make-term 'let (mix (term-hash value) (term-hash body))
             (max (term-range type) (term-range value) (- (term-range body) 1))
             (flags-or (term-flags type)
                       (flags-or (term-flags value) (term-flags body)))
             type body name value))

;; A natural number, in one piece.
(define (mk-lit n) (make-term 'lit (modulo n 16777213) 0 0 n #f #f #f))
;; Field number i, from 0, of s, whose type is an application of this one.
(define (mk-proj type i s)
  (make-term 'proj (mix i (term-hash s)) (term-range s) (term-flags s) type i s #f))

;; Does t mention a free variable or a level parameter?
(define (term-open? t) (> (term-flags t) 0))

(define next-id 0)
(define (fresh-fvar name type)
  (set! next-id (+ next-id 1))
  (make-term 'fvar next-id 0 1 next-id name type 'explicit))
;; info is what a binder made from the variable will say: explicit or implicit.
;; The kernel never looks at it; it is for the reader and the elaborator.
(define fvar-info term-d)
(define (implicit v)
  (make-term 'fvar (fvar-id v) 0 1 (fvar-id v) (fvar-name v) (fvar-type v) 'implicit))

;; The same term, but for the names of bound variables?  A no may be a mistake.
(define (term-same? a b)
  (or (eq? a b)
      (and (= (term-hash a) (term-hash b))
           (eq? (term-kind a) (term-kind b))
           (may-look?)
           (case (term-kind a)
             ((bvar) (= (bvar-index a) (bvar-index b)))
             ((fvar) (eqv? (fvar-id a) (fvar-id b)))
             ((sort) (level-seen-same? (sort-level a) (sort-level b)))
             ((const) (and (eq? (const-name a) (const-name b))
                           (levels-seen-same? (const-levels a) (const-levels b))))
             ((app) (and (term-same? (app-fn a) (app-fn b)) (term-same? (app-arg a) (app-arg b))))
             ((lam pi) (and (term-same? (binder-type a) (binder-type b))
                            (term-same? (binder-body a) (binder-body b))))
             ((lit) (= (lit-value a) (lit-value b)))
             ((proj) (and (same-field? a b) (term-same? (proj-struct a) (proj-struct b))))
             (else (and (term-same? (let-type a) (let-type b))
                        (term-same? (let-value a) (let-value b))
                        (term-same? (let-body a) (let-body b))))))))

(define (same-field? a b)
  (and (eq? (proj-of a) (proj-of b)) (= (proj-index a) (proj-index b))))

(define (apply-term f args)
  (if (null? args) f (begin (step!) (apply-term (mk-app f (car args)) (cdr args)))))
(define (term-head t) (if (app? t) (begin (step!) (term-head (app-fn t))) t))
(define (term-args t)
  (let loop ((t t) (args '()))
    (if (app? t) (begin (step!) (loop (app-fn t) (cons (app-arg t) args))) args)))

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
    ((proj) (mk-proj (proj-of t) (proj-index t) (f (proj-struct t) depth)))
    (else t)))

;; Put vals for the outermost loose bound variables of t: index 0 gets the
;; first.  vals have no loose variables themselves, so nothing needs shifting.
(define (instantiate* t vals)
  (if (null? vals)
      t
      (let walk ((t t) (depth 0))
        (cond ((<= (term-range t) depth) t)
              ((bvar? t)
               (let loop ((vs vals) (i (- (bvar-index t) depth)))
                 (step!)
                 (cond ((null? vs) (mk-bvar (+ depth i)))
                       ((= i 0) (car vs))
                       (else (loop (cdr vs) (- i 1))))))
              (else (map-parts t depth walk))))))
(define (instantiate t val) (instantiate* t (list val)))

;; The reverse: turn free variables into bound ones.  Index 0 is for the first
;; of vars, which is the innermost.
(define (bind t vars)
  (if (null? vars)
      t
      (let walk ((t t) (depth 0))
        (cond ((even? (term-flags t)) t)
              ((fvar? t)
               (let loop ((vs vars) (i depth))
                 (step!)
                 (cond ((null? vs) t)
                       ((eqv? (fvar-id (car vs)) (fvar-id t)) (mk-bvar i))
                       (else (loop (cdr vs) (+ i 1))))))
              (else (map-parts t depth walk))))))
(define (abstract t fvar) (bind t (list fvar)))

(define (over kind)
  (lambda (fvars body)
    (let ((vars (reverse fvars)))
      (let loop ((vs vars) (body (bind body vars)))
        (step!)
        (if (null? vs)
            body
            (loop (cdr vs)
                  (binder kind (fvar-name (car vs)) (bind (fvar-type (car vs)) (cdr vs))
                          body (fvar-info (car vs)))))))))
(define lam-over (over 'lam))
(define pi-over (over 'pi))

(define (instantiate-level-params t params levels)
  (if (null? params)
      t
      (let walk ((t t) (depth 0))
        (cond ((< (term-flags t) 2) t)
              ((sort? t) (mk-sort (level-substitute (sort-level t) params levels)))
              ((const? t)
               (const-with (term-hash t) (const-name t)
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

;; features: what the type may do beside this; see `features` below.  claimed?: did
;; somebody say which, or are they all that is allowed?  recursive?: is a field written
;; with the type itself?
(define-record-type <inductive-info>
  (make-inductive-info nparams nindices constructors recursor features claimed? recursive?)
  inductive-info?
  (nparams inductive-nparams) (nindices inductive-nindices)
  (constructors inductive-constructors) (recursor inductive-recursor)
  (features inductive-features) (claimed? inductive-claimed?)
  (recursive? inductive-recursive?))
(define-record-type <constructor-info>
  (make-constructor-info inductive nparams nfields)
  constructor-info?
  (inductive constructor-inductive)
  (nparams constructor-nparams) (nfields constructor-nfields))
;; rules: (constructor . function) for each constructor, or none if the recursor
;; only proves things.  proofs?: may what it takes apart be a proof?  eta: the number
;; of fields, if the type is a record that equals the record of its fields, or #f.
(define-record-type <recursor-info>
  (make-recursor-info inductive nparams nminors nindices rules k? proofs? eta)
  recursor-info?
  (inductive recursor-inductive) (nparams recursor-nparams)
  (nminors recursor-nminors) (nindices recursor-nindices)
  (rules recursor-rules) (k? recursor-k?) (proofs? recursor-proofs?) (eta recursor-eta))

;; log: a box holding all declarations, newest first.  `pending` holds those of
;; an inductive type that is still being checked; they reach the table only when
;; all of it has passed.
(define-record-type <environment>
  (%make-environment table log pending)
  environment?
  (table environment-table) (log environment-log) (pending environment-pending))
(define (make-environment) (%make-environment (make-hash-table eq?) (list '()) '()))

(define (environment-ref env name)
  (let ((p (entry name (environment-pending env))))
    (if p (cdr p) (hash-table-ref/default (environment-table env) name #f))))
(define (environment-declarations env) (reverse (car (environment-log env))))
;; What is known about the constant at the head of t: a constructor-info, say, or #f.
(define (head-data env t)
  (let* ((head (term-head t))
         (d (and (const? head) (environment-ref env (const-name head)))))
    (and d (declaration-data d))))
(define (can? feature info) (and (inductive-info? info) (memq feature (inductive-features info)) #t))

(define (with-pending env ds)
  (%make-environment (environment-table env) (environment-log env)
                     (append (map (lambda (d) (cons (declaration-name d) d)) ds)
                             (environment-pending env))))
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

;; A part of declaration d, its type or its value or a rule, with these levels for the
;; parameters.  A computation asks for the same rule of the same recursor at every step,
;; so the last answer for each part is kept, until the question is answered.  One term
;; can be a part of two declarations, with other parameters, so these belong to the key.
(define copies (make-vector 61 '()))    ; lists of ((part . params) levels . answer)
(define (at-levels d part levels)
  (if (< (term-flags part) 2)            ; there is no parameter in it
      part
      (let* ((params (declaration-params d)) (slot (modulo (term-hash part) 61))
             (last (recall (lambda (c) (and (eq? (caar c) part) (eq? (cdar c) params)))
                           (vector-ref copies slot))))
        (if (and last (levels-seen-same? (cadr last) levels))
            (cddr last)
            (let ((new (cons levels (instantiate-level-params part params levels))))
              (if last
                  (set-cdr! last new)
                  (vector-set! copies slot
                               (cons (cons (cons part params) new) (vector-ref copies slot))))
              (cdr new))))))

;; Only definitions unfold.  What a theorem says matters, not how it was proved.
(define (constant-value env head)
  (let ((d (environment-ref env (const-name head))))
    (and d (eq? (declaration-kind d) 'definition)
         (at-levels d (declaration-value d) (const-levels head)))))

;; Everything but unfolding definitions.
(define (whnf-core env t)
  (step!)
  (case (term-kind t)
    ((app proj)
     (let ((head (term-head t)))
       (case (term-kind head)
         ((lam) (whnf-core env (beta head (term-args t))))
         ((let) (whnf-core env (apply-term (whnf-core env head) (term-args t))))
         ((const)
          (let ((r (reduce-constant env head t)))
            (if r (whnf-core env r) t)))
         ((proj)
          (let ((r (reduce-proj env head)))
            (if r (whnf-core env (apply-term r (term-args t))) t)))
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

(define (reduce-constant env head t)
  (let ((d (environment-ref env (const-name head))))
    (and d
         (case (declaration-kind d)
           ((recursor) (reduce-recursor env d head (term-args t)))
           ((quotient) (reduce-quotient env d (term-args t)))
           (else #f)))))

(define (list-prefix l n)
  (if (= n 0) '() (cons (car l) (list-prefix (cdr l) (- n 1)))))

(define (reduce-recursor env d head args)
  (let* ((r (declaration-data d))
         (first-index (+ (recursor-nparams r) 1 (recursor-nminors r)))
         (at (+ first-index (recursor-nindices r))))
    (and (pair? (recursor-rules r)) (> (length args) at)
         (let* ((major (list-ref args at))
                (major (cond ((and (recursor-k? r) (nullary-constructor env r major)))
                             ((and (recursor-proofs? r) (proof? env major)) major)
                             (else (whnf env major))))
                (major (if (recursor-eta r) (as-record env major) (open-number major)))
                (c (term-head major))
                (rule (and (const? c) (entry (const-name c) (recursor-rules r)))))
           (and rule
                (let* ((fields (list-tail (term-args major) (recursor-nparams r)))
                       (rhs (at-levels d (cdr rule) (const-levels head))))
                  (beta rhs (append (list-prefix args first-index) fields
                                    (list-tail args (+ at 1))))))))))

;; "K": an inductive proposition with one constructor and no fields, such as
;; equality, computes on any proof whose type fits that constructor.
(define (nullary-constructor env r major)
  (let ((type (whnf env (infer env major #f))))
    (and (eq? (head-data env type) (declaration-data (environment-ref env (recursor-inductive r))))
         (let ((c (constructed env type major 0)))
           (and (def-eq? env (infer env c #f) type) c)))))

;; The constructor of this type, which has only one, applied to the first n fields of t.
(define (constructed env type t n)
  (let ((name (const-name (term-head type))) (info (head-data env type)))
    (apply-term (mk-const (car (inductive-constructors info)) (const-levels (term-head type)))
                (append (list-prefix (term-args type) (inductive-nparams info))
                        (let fields ((i 0))
                          (if (= i n) '() (cons (mk-proj name i t) (fields (+ i 1)))))))))

;; A record is the record of its fields: t = C ps t.0 t.1 ...
(define (as-record env t)
  (if (constructor-info? (head-data env t))
      t
      (let* ((type (whnf env (infer env t #f))) (info (head-data env type)))
        (if (can? 'eta info) (constructed env type t (field-count env info)) t))))
(define (field-count env info)
  (constructor-nfields (declaration-data (environment-ref env (car (inductive-constructors info))))))

;; A field of a constructor is there to be taken.
(define (reduce-proj env t)
  (let* ((s (whnf env (proj-struct t))) (c (head-data env s)) (args (term-args s)))
    (and (constructor-info? c) (eq? (constructor-inductive c) (proj-of t))
         (let ((at (+ (constructor-nparams c) (proj-index t))))
           (and (< at (length args)) (list-ref args at))))))

;; A number is Nat.zero, or Nat.succ of the number before.
(define (open-number t)
  (cond ((not (lit? t)) t)
        ((= (lit-value t) 0) (mk-const 'Nat.zero '()))
        (else (mk-app (mk-const 'Nat.succ '()) (mk-lit (- (lit-value t) 1))))))

;; Quot.lift A r B f h (Quot.mk A r a) = f a;  Quot.ind likewise.
(define (reduce-quotient env d args)
  (let ((position (case (declaration-name d) ((Quot.lift) 5) ((Quot.ind) 4) (else #f))))
    (and position (> (length args) position)
         (let* ((q (whnf env (list-ref args position))) (c (term-head q)))
           (and (const? c) (eq? (const-name c) 'Quot.mk) (= 3 (length (term-args q)))
                (apply-term (list-ref args 3)
                            (cons (list-ref (term-args q) 2)
                                  (list-tail args (+ position 1)))))))))

;;;; Typing
;;; With check? the term is not trusted and every part is checked.  Without it
;;; the term is known to have a type, and the shortest way to it is taken.

;; Terms that have been checked, each with its type: the values of `let`.  A value takes
;; the place of a variable, so one object can stand in many places.
(define checked #f)                     ; a table, once there is something in it
(define (infer env t check?)
  (step!)
  (or (and check? checked (hash-table-ref/default checked t #f))
      (infer-anew env t check?)))

(define (infer-anew env t check?)
  (case (term-kind t)
    ((fvar) (fvar-type t))
    ((sort) (mk-sort (level-succ (sort-level t))))
    ((const)
     (let ((d (environment-ref env (const-name t))))
       (if (not d) (refuse "unknown constant" (const-name t)))
       (if (not (= (size (const-levels t)) (size (declaration-params d))))
           (refuse "wrong number of universe levels" (const-name t)))
       (at-levels d (declaration-type d) (const-levels t))))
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
         (let ((value (let-value t)))
           (infer-sort env (let-type t) #t)
           (if (not checked) (set! checked (make-hash-table eq?)))
           (hash-table-set! checked value (check env value (let-type t)))))
     (infer env (instantiate (let-body t) (let-value t)) check?))
    ((lit)
     (if (and check? (not (standard-numbers? env)))
         (refuse "numbers need the standard natural numbers" 'Nat))
     (mk-const 'Nat '()))
    ((proj) (infer-proj env t check?))
    (else (refuse "loose bound variable" t))))

;; The constructor, applied to the fields before this one, wants this one next.
(define (infer-proj env t check?)
  (let* ((type (whnf env (infer env (proj-struct t) check?))) (info (head-data env type)))
    (if (not (and (can? 'projections info) (eq? (const-name (term-head type)) (proj-of t))
                  (< (proj-index t) (field-count env info))))
        (refuse "no such field" t type))
    (binder-type (infer env (constructed env type (proj-struct t) (proj-index t)) #f))))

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

;; The type of t, which must be equal to this one.
(define (check env t type)
  (let ((found (infer env t #t)))
    (if (def-eq? env found type)
        found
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
  (cond ((term-same? a b) #t)
        ((not (eq? (term-kind a) (term-kind b))) 'unknown)
        (else
         (case (term-kind a)
           ((sort) (level=? (sort-level a) (sort-level b)))
           ((fvar) (if (eqv? (fvar-id a) (fvar-id b)) #t 'unknown))
           ((const) (if (same-constant? a b) #t 'unknown))
           ((lam pi) (binders-eq? env a b))
           ((lit) (= (lit-value a) (lit-value b)))
           (else 'unknown)))))

(define (same-constant? a b)
  (and (eq? (const-name a) (const-name b))
       (let loop ((x (const-levels a)) (y (const-levels b)))
         (if (or (null? x) (null? y))
             (and (null? x) (null? y))
             (and (level=? (car x) (car y)) (loop (cdr x) (cdr y)))))))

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
          ((and (app? a) (app? b) (not (failed-before? a b))
                (or (same-spine? env a b) (remember-failure! a b)))
           #t)
          (else (def-eq-again env (unfold env a) (unfold env b))))))

;; Two calls of one function whose arguments are not equal.  Both are unfolded, and
;; what comes out often holds the same two calls again, twice.  So the kernel keeps
;; such pairs, by their hashes, until the question is answered.
(define failed (make-vector 61 '()))
(define (failure-slot a b) (modulo (mix (term-hash a) (term-hash b)) 61))
(define (failed-before? a b)
  (recall (lambda (p) (and (term-same? a (car p)) (term-same? b (cdr p))))
          (vector-ref failed (failure-slot a b))))
(define (remember-failure! a b)
  (let ((slot (failure-slot a b)))
    (vector-set! failed slot (cons (cons a b) (vector-ref failed slot)))
    #f))

(define (def-eq-again env a b)
  (let* ((a (whnf-core env a)) (b (whnf-core env b)) (quick (quick-eq env a b)))
    (if (boolean? quick) quick (lazy-delta env a b))))

(define (same-spine? env a b)
  (let ((f (term-head a)) (g (term-head b)))
    (and (eq? (term-kind f) (term-kind g))
         (case (term-kind f)
           ((const) (same-constant? f g))
           ((fvar) (eqv? (fvar-id f) (fvar-id g)))
           ((proj) (and (same-field? f g) (def-eq? env (proj-struct f) (proj-struct g))))
           (else #f))
         (let loop ((x (term-args a)) (y (term-args b)))
           (cond ((null? x) (null? y))
                 ((null? y) #f)
                 (else (and (def-eq? env (car x) (car y)) (loop (cdr x) (cdr y)))))))))

;; Neither side computes.
(define (stuck-eq? env a b)
  (or (same-spine? env (open-number a) (open-number b))
      (eta-eq? env a b)
      (eta-eq? env b a)
      (and (not (lam? a)) (not (lam? b)) (eq-by-type? env a b))))

;; f = (fun x (f x))
(define (eta-eq? env a b)
  (and (lam? a) (not (lam? b))
       (let ((type (whnf env (infer env b #f))))
         (and (pi? type)
              (def-eq? env a
                       (mk-lam (binder-name type) (binder-type type)
                               (mk-app b (mk-bvar 0)) (binder-info type)))))))

;; The form of a and b does not say that they are equal.  Their type may: it can be a
;; record, or a type with one element, or a function that makes such things.  And a
;; recursor without its last argument may compute as soon as it has one.
(define (eq-by-type? env a b)
  (define (types-eq?) (def-eq? env (infer env a #f) (infer env b #f)))
  (let loop ((x a) (y b) (type (whnf env (infer env a #f))))
    (if (pi? type)
        (let ((v (fresh-fvar (binder-name type) (binder-type type))))
          (loop (mk-app x v) (mk-app y v) (whnf env (instantiate (binder-body type) v))))
        (let ((x1 (if (eq? x a) x (whnf-core env x))) (y1 (if (eq? y b) y (whnf-core env y)))
              (made? (lambda (t) (constructor-info? (head-data env t)))))
          (cond ((not (and (eq? x x1) (eq? y y1))) (and (types-eq?) (def-eq-again env x1 y1)))
                ((not (can? 'eta (head-data env type))) #f)
                ((and (made? x) (made? y)) #f)              ; their fields have been compared
                ((or (made? x) (made? y))
                 (and (types-eq?) (same-spine? env (as-record env x) (as-record env y))))
                (else (and (one-element? env type) (types-eq?))))))))

;; No more than one element: a record of proofs and of fields with such types, or a
;; function that makes one.
(define (one-element? env type)
  (define (under t) (instantiate (binder-body t) (fresh-fvar (binder-name t) (binder-type t))))
  (let ((type (whnf env type)))
    (if (pi? type)
        (one-element? env (under type))
        (and (can? 'eta (head-data env type))
             (let loop ((t (infer env (constructed env type #f 0) #f)))
               (or (not (pi? t))
                   (and (or (prop? env (binder-type t)) (one-element? env (binder-type t)))
                        (loop (under t)))))))))

;;;; Declarations

(define (check-header env name params type)
  (if (not (symbol? name)) (refuse "a name must be a symbol" name))
  (if (environment-ref env name) (refuse "already declared" name))
  (let loop ((ps params))
    (cond ((null? ps))
          ((not (and (pair? ps) (symbol? (car ps))))
           (refuse "universe parameters must be a list of symbols" name params))
          ((among? (car ps) (cdr ps)) (refuse "universe parameter given twice" name (car ps)))
          (else (loop (cdr ps)))))
  (check-closed name params type)
  (infer-sort env type #t))

;; No loose or free variable, and no undeclared universe parameter.
(define (check-closed name params t)
  (if (> (term-range t) 0) (refuse "loose bound variable" name t))
  (let walk ((t t) (depth 0))
    (define (check-level l)
      (for-each (lambda (p)
                  (if (not (among? p params))
                      (refuse "undeclared universe parameter" name p)))
                (level-parameters l '())))
    (cond ((= (term-flags t) 0) t)
          ((fvar? t) (refuse "free variable" name (fvar-name t)))
          ((sort? t) (check-level (sort-level t)) t)
          ((const? t) (for-each check-level (const-levels t)) t)
          (else (map-parts t depth walk)))))

(define (term-height env t)
  (let walk ((t t) (h 0))
    (step!)
    (case (term-kind t)
      ((const) (max h (or (delta-height env t) 0)))
      ((app) (walk (app-fn t) (walk (app-arg t) h)))
      ((lam pi) (walk (binder-type t) (walk (binder-body t) h)))
      ((let) (walk (let-type t) (walk (let-value t) (walk (let-body t) h))))
      ((proj) (walk (proj-struct t) h))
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

;; Like a definition, but nobody will ever see the value: it never unfolds.
(define (add-opaque! env name params type value)
  (check-header env name params type)
  (check-closed name params value)
  (check env value type)
  (add! env 'opaque name params type value 0 #f))

(define (add-theorem! env name params type value)
  (let ((l (check-header env name params type)))
    (if (not (level=? l level-zero))
        (refuse "the type of a theorem must be a proposition" name type)))
  (check-closed name params value)
  (check env value type)
  (add! env 'theorem name params type value 0 #f))

;;;; Inductive types
;;; constructors: a list of (name . type).  The first nparams arguments of
;;; `type` are parameters, fixed throughout; the rest are indices.  Last can come a
;;; list of the features that the type shall have.  Else it has all that it may have.

(define (add-inductive! env name params nparams type constructors . claimed)
  (check-header env name params type)
  (if (not (and (exact-integer? nparams) (>= nparams 0)))
      (refuse "not a number of parameters" nparams))
  (if (environment-ref env (recursor-name name))
      (refuse "already declared" (recursor-name name)))
  (let*-values
      (((ps rest) (open-telescope env type nparams))
       ((indices sort) (open-telescope env rest #f))
       ((level) (if (sort? sort) (sort-level sort) (refuse "not a type" name type))))
    (let* ((levels (map level-param params))
           (self (mk-const name levels))
           (self-ps (apply-term self ps))
           (nindices (length indices))
           (declare (lambda (info) (make-declaration 'inductive name params type #f 0 info)))
           ;; the constructors may mention the type, but nothing is known about it yet
           (env1 (with-pending env (list (declare #f))))
           (claims (and (pair? claimed) (car claimed)))
           (exceed? (if claims (memq 'impredicative claims) (level=? level level-zero)))
           (cs (let loop ((cs constructors) (seen (list name (recursor-name name))))
                 (if (null? cs)
                     '()
                     (let ((cname (caar cs)))
                       (if (among? cname seen) (refuse "already declared" cname))
                       (cons (check-constructor env1 name self-ps ps level exceed? nindices
                                                cname params (cdar cs))
                             (loop (cdr cs) (cons cname seen)))))))
           (features (features-of name level nindices cs claims))
           (decl (declare (make-inductive-info nparams nindices (map car constructors)
                                               (recursor-name name) features (pair? claimed)
                                               (and (memv #t (map itself? cs)) #t))))
           (rec (make-recursor (with-pending env (cons decl (map car cs)))
                               name params ps self-ps indices level features cs))
           (all (cons decl (append (map car cs) (list rec)))))
      (commit! env all)
      all)))

(define (symbol-append a b)
  (string->symbol (string-append (symbol->string a) (symbol->string b))))
(define (recursor-name name) (symbol-append name '.rec))

;; Open the first n binders of a function type (all of them if n is #f) with
;; free variables: two values, the variables and the type under them.
(define (open-telescope env type n)
  (let loop ((type type) (n n) (vars '()))
    (let ((type (whnf env type)))
      (cond ((eqv? n 0) (values (reverse vars) type))
            ((pi? type)
             (let ((x (fresh-fvar (binder-name type) (binder-type type))))
               (loop (instantiate (binder-body type) x) (and n (- n 1)) (cons x vars))))
            (n (refuse "fewer arguments than parameters" type))
            (else (values (reverse vars) type))))))

(define (mentions? t name)
  (let walk ((t t))
    (step!)
    (case (term-kind t)
      ((const) (eq? (const-name t) name))
      ((app) (or (walk (app-fn t)) (walk (app-arg t))))
      ((lam pi) (or (walk (binder-type t)) (walk (binder-body t))))
      ((let) (or (walk (let-type t)) (walk (let-value t)) (walk (let-body t))))
      ((proj) (walk (proj-struct t)))   ; not of this type: it has no fields yet
      (else #f))))

;; The type being defined may only be mentioned at its own levels and parameters.
;; The text of t decides, before any computing can hide a mention.  Answers t.
(define (check-mentions t self-ps cname)
  (define self (term-head self-ps))
  (define (begins? same? xs ys)
    (or (null? ys)
        (and (pair? xs) (same? (car xs) (car ys)) (begins? same? (cdr xs) (cdr ys)))))
  (define (same-variable? a b) (and (fvar? a) (eqv? (fvar-id a) (fvar-id b))))
  (let walk ((t t))
    (step!)
    (case (term-kind t)
      ((const app)
       (let ((head (term-head t)) (args (term-args t)))
         (cond ((not (and (const? head) (eq? (const-name head) (const-name self))))
                (if (app? t) (walk head)))
               ((not (and (begins? level-same? (const-levels head) (const-levels self))
                          (begins? same-variable? args (term-args self-ps))))
                (refuse "the type occurs at parameters other than its own" cname t)))
         (for-each walk args)))
      ((lam pi) (walk (binder-type t)) (walk (binder-body t)))
      ((let) (walk (let-type t)) (walk (let-value t)) (walk (let-body t)))
      ((proj) (walk (proj-struct t)))
      (else #f)))
  t)

;; The indices, if t is the type being defined, with all its arguments.
(define (self-application t name nps nindices)
  (let ((args (term-args t)))
    (and (const? (term-head t)) (eq? (const-name (term-head t)) name)
         (= (length args) (+ nps nindices))
         (let ((indices (list-tail args nps)))
           (and (not (let any ((is indices))
                       (and (pair? is) (or (mentions? (car is) name) (any (cdr is))))))
                indices)))))

;; Answers (declaration fields recursive-fields result-indices exceeds? itself?), where
;; recursive-fields is a list of (field arguments indices).  A field may be no
;; larger than the type itself, but an impredicative proposition may hold anything:
;; exceed? allows it, and exceeds? says that some field does it.  itself?: some
;; field is written with the type itself.
(define (check-constructor env name self-ps ps level exceed? nindices cname params type)
  (check-header env cname params type)
  (let loop ((t (check-mentions (under-parameters env type ps name cname) self-ps cname))
             (fields '()) (recs '()) (exceeds? #f) (itself? #f))
    (cond
     ((pi? t)
      (let* ((s (binder-type t)) (fits? (level<=? (infer-sort env s #f) level)))
        (if (not (or fits? exceed?))
            (refuse "constructor field is in too large a universe" cname (binder-name t)))
        (let* ((x (fresh-fvar (binder-name t) s))
               (r (recursive-field env x s name (length ps) nindices cname)))
          (loop (instantiate (binder-body t) x) (cons x fields)
                (if r (cons r recs) recs)
                (or exceeds? (not fits?)) (or itself? (mentions? s name))))))
     (else
      (let ((indices (self-application t name (length ps) nindices)))
        (if (not indices) (refuse "constructor does not make its own type" cname t))
        (let ((fields (reverse fields)))
          (list (make-declaration
                 'constructor cname params type #f 0
                 (make-constructor-info name (length ps) (length fields)))
                fields (reverse recs) indices exceeds? itself?)))))))

;; The type of a constructor, once its first arguments are the parameters ps.
(define (under-parameters env t ps name cname)
  (cond ((null? ps) t)
        ((and (pi? t) (not (mentions? (binder-type t) name))
              (def-eq? env (binder-type t) (fvar-type (car ps))))
         (under-parameters env (instantiate (binder-body t) (car ps)) (cdr ps) name cname))
        (else (refuse "constructor does not take the type's parameters" cname))))

;; Strict positivity: the type being defined may occur in a field only as the
;; final result of a function type.
(define (recursive-field env x s name nps nindices cname)
  (let loop ((s s) (args '()))
    (let ((s (if (mentions? s name) (whnf env s) s)))
      (cond ((not (mentions? s name)) #f)
            ((pi? s)
             (if (mentions? (binder-type s) name)
                 (refuse "the type occurs to the left of an arrow" cname (fvar-name x)))
             (let ((y (fresh-fvar (binder-name s) (binder-type s))))
               (loop (instantiate (binder-body s) y) (cons y args))))
            ((self-application s name nps nindices)
             => (lambda (indices) (list x (reverse args) indices)))
            (else (refuse "the type occurs in a place it may not" cname (fvar-name x)))))))

;; What a type may do beside having constructors and a recursor:
;;   impredicative      a proposition whose fields may be larger than it is;
;;   K                  a proposition with one constructor, without fields: the
;;                      recursor computes on every proof;
;;   projections        one constructor, no indices, no larger field: the fields
;;                      can be taken out;
;;   eta                projections, and not written with itself: each element is
;;                      the record of its fields;
;;   large-elimination  the recursor may build something that is not a proof.
;; The last is right if the type is never a proposition.  Otherwise what it builds may
;; not depend on which proof it was given, since all proofs of a proposition are
;; equal.  It cannot if there is no constructor, and with K or eta.
;; Lean 4.38 writes these five into its files.  A file may claim less than is right,
;; and then the type has less, but nothing that is wrong.
(define (exceeds? c) (list-ref c 4))    ; of an answer of `check-constructor`
(define (itself? c) (list-ref c 5))
(define (features-of name level nindices cs claims)
  (define only (and (pair? cs) (null? (cdr cs)) (car cs)))
  (define prop? (level=? level level-zero))
  (define (add feature right? wanted? others)
    (if (and right? (if claims (memq feature claims) wanted?)) (cons feature others) others))
  (let* ((fs (add 'impredicative prop? (memv #t (map exceeds? cs)) '()))
         (small? (not (memq 'impredicative fs)))
         (k? (and only prop? (null? (cadr only))))
         (fs (add 'K k? k? fs))
         (projections? (and only small? (= nindices 0)))
         (fs (add 'projections projections? projections? fs))
         (eta? (and (memq 'projections fs) (not (itself? only))))
         (fs (add 'eta eta? eta? fs))
         (large? (and small? (or (level-never-zero? level) (null? cs) (memq 'K fs) (memq 'eta fs))))
         (fs (add 'large-elimination large? large? fs)))
    (for-each (lambda (f)
                (if (not (memq f fs)) (refuse "the type may not have this feature" name f)))
              (or claims '()))
    fs))

(define (fresh-parameter params)
  (let loop ((u 'u) (i 1))
    (if (among? u params)
        (loop (string->symbol (string-append "u_" (number->string i))) (+ i 1))
        u)))

(define (make-recursor env name params ps self-ps indices level features cs)
  (let* ((u (fresh-parameter params))
         (large? (memq 'large-elimination features))
         (elim (if large? (level-param u) level-zero))
         (rec-params (if large? (cons u params) params))
         (rec-name (recursor-name name))
         (rec (mk-const rec-name (map level-param rec-params)))
         (levels (map level-param params))
         (major (fresh-fvar 't (apply-term self-ps indices)))
         (motive (fresh-fvar 'motive
                             (pi-over (append indices (list major)) (mk-sort elim))))
         (minors
          (map (lambda (c)
                 (let* ((cname (declaration-name (car c)))
                        (fields (cadr c)) (recs (caddr c)) (result (cadddr c))
                        (hyps (map (lambda (r)
                                     (fresh-fvar
                                      (let ((x (fvar-name (car r))))
                                        (if (eq? x '_) 'ih
                                            (symbol-append x '_ih)))
                                      (pi-over (cadr r)
                                               (mk-app (apply-term motive (caddr r))
                                                       (apply-term (car r) (cadr r))))))
                                   recs)))
                   (fresh-fvar cname
                               (pi-over (append fields hyps)
                                        (mk-app (apply-term motive result)
                                                (apply-term (mk-const cname levels)
                                                            (append ps fields)))))))
               cs))
         (fixed (append ps (list motive) minors))
         (type (pi-over (append (map implicit ps) (list motive) minors
                                (map implicit indices) (list major))
                        (mk-app (apply-term motive indices) major)))
         ;; proofs are never evaluated, so a recursor that only proves has none
         (rules
          (if (not large?) '() (map (lambda (c minor)
                 (let* ((fields (cadr c))
                        (hyps (map (lambda (r)
                                     (lam-over (cadr r)
                                               (mk-app (apply-term rec (append fixed (caddr r)))
                                                       (apply-term (car r) (cadr r)))))
                                   (caddr c))))
                   (cons (declaration-name (car c))
                         (lam-over (append fixed fields)
                                   (apply-term minor (append fields hyps))))))
               cs minors)))
         (d (make-declaration
             'recursor rec-name rec-params type #f 0
             (make-recursor-info name (length ps) (length cs) (length indices) rules
                                 (and (memq 'K features) #t) (not (level-never-zero? level))
                                 (and (memq 'eta features) (length (cadr (car cs))))))))
    (check-recursor (with-pending env (list d)) rec type fixed ps cs rules)
    d))

;; Nobody gave us the recursor; we made it.  Check it all the same: its type is
;; a type, and the two sides of each rule, if it has rules, have one type.
(define (check-recursor env rec type fixed ps cs rules)
  (infer-sort env type #t)
  (for-each
   (lambda (c rule)
     (let* ((fields (cadr c))
            (made (apply-term (mk-const (declaration-name (car c))
                                        (map level-param (declaration-params (car c))))
                              (append ps fields)))
            (before (mk-app (apply-term rec (append fixed (cadddr c))) made))
            (after (beta (cdr rule) (append fixed fields))))
       (if (not (def-eq? env (infer env before #t) (infer env after #t)))
           (refuse "the recursor made for this type is wrong" (declaration-name (car c))))))
   cs rules))

;;;; Numbers
;;; What a number written in one piece means is fixed: so many times `Nat.succ` over
;;; `Nat.zero`.  So `Nat` must be the usual one, not something declared under that name.

(define (standard-numbers? env)
  (let ((d (environment-ref env 'Nat)) (nat (mk-const 'Nat '())))
    (define (is? name type) (def-eq? env (declaration-type (environment-ref env name)) type))
    (and d (inductive-info? (declaration-data d))
         (equal? (inductive-constructors (declaration-data d)) '(Nat.zero Nat.succ))
         (is? 'Nat (mk-sort (level-succ level-zero)))
         (is? 'Nat.zero nat)
         (is? 'Nat.succ (mk-pi '_ nat nat 'explicit)))))

;;;; Quotients: four constants, two of which compute.
;;; `Quot.lift` asks for a proof about `Eq`, so `Eq` must be the real equality
;;; and not something weaker that somebody declared under that name.

(define (standard-equality? env)
  (let ((d (environment-ref env 'Eq)) (c (environment-ref env 'Eq.refl)))
    (and d c
         (inductive-info? (declaration-data d))
         (equal? (inductive-constructors (declaration-data d)) '(Eq.refl))
         (= 1 (length (declaration-params d)))
         (let* ((l (level-param (car (declaration-params d))))
                (A (fresh-fvar 'A (mk-sort l)))
                (a (fresh-fvar 'a A)) (b (fresh-fvar 'b A)))
           (and (def-eq? env (declaration-type d)
                         (pi-over (list A a b) (mk-sort level-zero)))
                (def-eq? env (declaration-type c)
                         (pi-over (list A a)
                                  (apply-term (mk-const 'Eq (list l)) (list A a a)))))))))

(define (add-quotient! env)
  (if (not (standard-equality? env))
      (refuse "quotients need the standard equality" 'Eq))
  (for-each (lambda (n)
              (if (environment-ref env n) (refuse "already declared" n)))
            '(Quot Quot.mk Quot.lift Quot.ind))
  (let* ((u (level-param 'u)) (v (level-param 'v))
         (A (fresh-fvar 'A (mk-sort u)))
         (arrow (lambda (a b) (mk-pi '_ a b 'explicit)))
         (prop (mk-sort level-zero))
         (r (fresh-fvar 'r (arrow A (arrow A prop))))
         (quot (lambda (A r) (apply-term (mk-const 'Quot (list u)) (list A r))))
         (mk (lambda (a) (apply-term (mk-const 'Quot.mk (list u)) (list A r a))))
         (a (fresh-fvar 'a A)) (b (fresh-fvar 'b A))
         (B (fresh-fvar 'B (mk-sort v)))
         (f (fresh-fvar 'f (arrow A B)))
         (respects
          (fresh-fvar 'h (pi-over (list a b)
                                  (arrow (apply-term r (list a b))
                                         (apply-term (mk-const 'Eq (list v))
                                                     (list B (mk-app f a) (mk-app f b)))))))
         (q (fresh-fvar 'q (quot A r)))
         (P (fresh-fvar 'P (arrow (quot A r) prop)))
         (all (fresh-fvar 'h (pi-over (list a) (mk-app P (mk a)))))
         (constant (lambda (name params type)
                     (make-declaration 'quotient name params type #f 0 #f)))
         (ds (list
              ;; never a proposition, even if A is one: as in Lean 4.38
              (constant 'Quot '(u)
                        (pi-over (list (implicit A) r)
                                 (mk-sort (level-max (level-succ level-zero) u))))
              (constant 'Quot.mk '(u) (pi-over (list (implicit A) r a) (quot A r)))
              (constant 'Quot.lift '(u v)
                        (pi-over (list (implicit A) (implicit r) (implicit B) f respects q) B))
              (constant 'Quot.ind '(u)
                        (pi-over (list (implicit A) (implicit r) (implicit P) all q)
                                 (mk-app P q)))))
         (env1 (with-pending env ds)))
    (for-each (lambda (d) (infer-sort env1 (declaration-type d) #t)) ds)
    (commit! env ds)))

;;;; What a declaration rests on

(define (axioms-used env name)
  (let ((seen (make-hash-table eq?)) (found '()))       ; names, and terms: one can stand in many places
    (define (new? x) (and (not (hash-table-exists? seen x)) (begin (hash-table-set! seen x #t) #t)))
    (define (visit name)
      (let ((d (and (new? name) (environment-ref env name))))
        (if d
            (begin
              (if (eq? (declaration-kind d) 'axiom) (set! found (cons name found)))
              (walk (declaration-type d))
              (if (declaration-value d) (walk (declaration-value d)))
              (if (inductive-info? (declaration-data d))
                  (for-each visit (inductive-constructors (declaration-data d))))))))
    (define (walk t)
      (if (new? t)
          (case (term-kind t)
            ((const) (visit (const-name t)))
            ((app) (walk (app-fn t)) (walk (app-arg t)))
            ((lam pi) (walk (binder-type t)) (walk (binder-body t)))
            ((let) (walk (let-type t)) (walk (let-value t)) (walk (let-body t)))
            ((lit) (visit 'Nat))
            ((proj) (visit (proj-of t)) (walk (proj-struct t))))))
    (if (not (environment-ref env name)) (refuse "not declared" name))
    (visit name)
    (reverse found)))

;;;; The door: what other libraries get
;;; Whoever holds a pair can change it.  So no list of the kernel's own goes
;;; out and none from outside comes in: each is copied on the way.  Otherwise a
;;; theorem could be checked, and its levels changed afterwards.  For the same
;;; reason a name must be a symbol.  And every question starts with a full
;;; supply of steps.
;;; One thing the door cannot see to: threads.  The kernel counts variables and
;;; steps, so only one thread may use it at a time.

(define (question f)
  (lambda args
    (set! steps-left step-limit)
    (set! looks 0)
    (set! checked #f)
    (vector-fill! failed '())
    (vector-fill! copies '())
    (apply f args)))
;; An index says how many binders to go outwards.
(define (door:mk-bvar i)
  (if (and (exact-integer? i) (<= 0 i 1000000)) (mk-bvar i) (refuse "not an index" i)))
;; A number, from 0 on: a literal, or which field.
(define (natural n) (if (and (exact-integer? n) (>= n 0)) n (refuse "not a natural number" n)))
(define (door:mk-lit n) (mk-lit (natural n)))
(define (door:mk-proj type i s)
  (if (symbol? type) (mk-proj type (natural i) s) (refuse "a name must be a symbol" type)))
(define (proper l) (if (list? l) l (refuse "not a list")))      ; it may go round in a circle
(define (copy l) (list-copy (proper l)))
(define (copy-pairs l) (map (lambda (p) (cons (car p) (cdr p))) (proper l)))
(define (closed t) (if (> (term-range t) 0) (refuse "loose bound variable" t) t))
(define (named make)
  (lambda (name . parts)
    (if (symbol? name) (apply make name parts) (refuse "a name must be a symbol" name))))

(define door:mk-lam (named mk-lam))
(define door:mk-pi (named mk-pi))
(define door:mk-let (named mk-let))
(define door:fresh-fvar (named fresh-fvar))
(define (door:mk-const name levels) (mk-const name (copy levels)))
(define (door:const-levels t) (list-copy (const-levels t)))
(define (door:declaration-params d) (list-copy (declaration-params d)))
(define (door:inductive-constructors i) (list-copy (inductive-constructors i)))
(define (door:inductive-features i) (list-copy (inductive-features i)))
(define (door:recursor-rules r) (copy-pairs (recursor-rules r)))

(define door:level-substitute (question level-substitute))
(define door:level=? (question level=?))
(define door:level<=? (question level<=?))
(define door:apply-term (question (lambda (f args) (apply-term f (proper args)))))
(define door:term-head (question term-head))
(define door:term-args (question term-args))
(define door:instantiate* (question (lambda (t vals) (for-each closed (proper vals)) (instantiate* t vals))))
(define (door:instantiate t val) (door:instantiate* t (list val)))
(define door:abstract (question (lambda (t fvar) (abstract (closed t) fvar))))
(define door:abstract* (question (lambda (t fvars) (bind (closed t) (reverse (proper fvars))))))
(define door:lam-over (question (lambda (fvars body) (lam-over (proper fvars) (closed body)))))
(define door:pi-over (question (lambda (fvars body) (pi-over (proper fvars) (closed body)))))
(define door:instantiate-level-params (question instantiate-level-params))
;; `infer` finds out whether t has a type.  The others believe that it has one:
;; they are quick, but what they say about a term without a type means nothing.
(define door:infer (question (lambda (env t) (infer env t #t))))
(define type-of-checked (question (lambda (env t) (infer env (closed t) #f))))
(define door:whnf (question (lambda (env t) (whnf env (closed t)))))
(define door:whnf-core (question (lambda (env t) (whnf-core env (closed t)))))
(define door:def-eq? (question (lambda (env a b) (def-eq? env (closed a) (closed b)))))
(define door:prop? (question (lambda (env type) (prop? env (closed type)))))
(define door:add-quotient! (question add-quotient!))
(define door:add-axiom!
  (question (lambda (env name params type) (add-axiom! env name (copy params) type))))
(define door:add-definition!
  (question (lambda (env name params type value)
              (add-definition! env name (copy params) type value))))
(define door:add-opaque!
  (question (lambda (env name params type value)
              (add-opaque! env name (copy params) type value))))
(define door:add-theorem!
  (question (lambda (env name params type value)
              (add-theorem! env name (copy params) type value))))
(define door:add-inductive!
  (question (lambda (env name params nparams type constructors . claims)
              (apply add-inductive! env name (copy params) nparams type (copy-pairs constructors)
                     (map copy claims)))))
