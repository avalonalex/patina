;;; How the values of a type look in Scheme.  Each entry:
;;; (constructor fields test make part ...), where fields says of each part that is there at run
;;; time whether it must be of the type itself, `self`, or can be `any`.
(define representations (make-hash-table eq?))
(define (represent! type . constructors) (hash-table-set! representations type constructors))
(represent! 'Nat
            (list 'Nat.zero '() (lambda (x) (list '= x 0)) (lambda () 0))
            (list 'Nat.succ '(self) (lambda (x) (list '< 0 x)) (lambda (n) (if (number? n) (+ n 1) (list '+ n 1)))
                  (lambda (x) (list '- x 1))))
(represent! 'List
            (list 'List.nil '() (lambda (x) (list 'null? x)) (lambda () ''()))
            (list 'List.cons '(any any) (lambda (x) (list 'pair? x)) (lambda (h t) (list 'cons h t))
                  (lambda (x) (list 'car x)) (lambda (x) (list 'cdr x))))
(represent! 'Bool
            (list 'Bool.false '() (lambda (x) (list 'not x)) (lambda () #f))
            (list 'Bool.true '() (lambda (x) x) (lambda () #t)))
;; Any other type: a list headed by the constructor's name.
(define (as-list cname nfields)
  (cons* cname #f
         (lambda (x) (list 'eq? (list 'car x) (list 'quote cname)))
         (lambda fields (cons* 'list (list 'quote cname) fields))
         (let parts ((i 1))
           (if (> i nfields) '()
               (cons (lambda (x) (list 'list-ref x i)) (parts (+ i 1)))))))

;; The code needs these names for itself, so nothing else may be called so.
(define needed '(define lambda let if quote not eq? = < + - car cdr cons null? pair? list list-ref))

;; A type, a family of types or a proof: nothing at run time depends on it.
(define (no-value-type? env type)
  (let ((w (whnf env type)))
    (or (sort? w) (prop? env w)
        (and (pi? w)
             (no-value-type? env (instantiate (binder-body w) (fresh-fvar '_ (binder-type w))))))))
;; For each argument that a type asks for: is there anything to pass?
(define (relevance env type)
  (let ((w (whnf env type)))
    (if (pi? w)
        (cons (not (no-value-type? env (binder-type w)))
              (relevance env (instantiate (binder-body w) (fresh-fvar '_ (binder-type w)))))
        '())))
(define (keep xs flags)
  (cond ((or (null? xs) (null? flags)) xs)
        ((car flags) (cons (car xs) (keep (cdr xs) (cdr flags))))
        (else (keep (cdr xs) (cdr flags)))))

;; The representation of one constructor.  One that was given counts only if the type has
;; the constructors that it was made for: anybody can declare another `Nat`.
(define (representation env type cname)
  (define constructors (inductive-constructors (declaration-data (environment-ref env type))))
  (define (fields cname)                ; self or any, for each part that is there
    (let ((d (environment-ref env cname)))
      (let loop ((t (declaration-type d)) (skip (constructor-nparams (declaration-data d))))
        (let ((w (whnf env t)))
          (if (not (pi? w)) '()
              (let* ((part (whnf env (binder-type w))) (h (term-head part))
                     (more (loop (instantiate (binder-body w) (fresh-fvar '_ (binder-type w))) (- skip 1))))
                (cond ((or (> skip 0) (no-value-type? env part)) more)
                      ((and (const? h) (eq? (const-name h) type)) (cons 'self more))
                      (else (cons 'any more)))))))))
  (define (fit? wanted have)
    (cond ((or (null? wanted) (null? have)) (and (null? wanted) (null? have)))
          (else (and (or (eq? (car wanted) 'any) (eq? (car have) 'self)) (fit? (cdr wanted) (cdr have))))))
  (let ((known (hash-table-ref/default representations type '())))
    (if (and (= (length known) (length constructors))
             (every (lambda (c) (let ((k (assq c known))) (and k (fit? (cadr k) (fields c))))) constructors))
        (assq cname known)
        (as-list cname (length (fields cname))))))

(define (cons* a . rest) (if (null? rest) a (cons a (apply cons* rest))))
(define (every p xs) (or (null? xs) (and (p (car xs)) (every p (cdr xs)))))
(define (any p xs) (and (pair? xs) (or (p (car xs)) (any p (cdr xs)))))
(define (take xs n) (if (= n 0) '() (cons (car xs) (take (cdr xs) (- n 1)))))
(define (beta f x) (if (lam? f) (instantiate (binder-body f) x) (mk-app f x)))
(define (mentions-symbol? x s)
  (if (pair? x) (or (mentions-symbol? (car x) s) (mentions-symbol? (cdr x) s)) (eq? x s)))
(define (find-var p t)                  ; is there a free variable in t with the property p?
  (let walk ((t t))
    (cond ((not (term-open? t)) #f)
          ((fvar? t) (p t))
          ((app? t) (or (walk (app-fn t)) (walk (app-arg t))))
          ((or (lam? t) (pi? t)) (or (walk (binder-type t)) (walk (binder-body t))))
          ((let? t) (or (walk (let-type t)) (walk (let-value t)) (walk (let-body t))))
          ((proj? t) (walk (proj-struct t)))
          (else #f))))
(define (mentions? t v) (find-var (lambda (x) (eqv? (fvar-id x) (fvar-id v))) t))
(define (mentions-twice? t v)
  (let ((n 0))
    (find-var (lambda (x) (if (eqv? (fvar-id x) (fvar-id v)) (set! n (+ n 1))) (> n 1)) t)))

;; The definitions that name needs, each after those it uses.
(define (extract-definitions env name)
  (let ((done '()) (output '()))

    (define (need! name)
      (if (not (memq name done))
          (begin
            (set! done (cons name done))
            (let ((code (definition name))) (set! output (cons code output))))))

    ;; What had arguments stays a procedure, also if none of them is left: its body may only
    ;; make sense where they were given, as with a proof of False.
    (define (definition name)
      (let ((d (environment-ref env name)))
        (if (not (and d (eq? (declaration-kind d) 'definition)))
            (error "not a definition, so there is nothing to run" name))
        (if (no-value-type? env (declaration-type d))
            (error "a type or a proof, so there is nothing to run" name))
        (if (memq name needed) (error "the code needs this name for itself" name))
        (let ((flags (relevance env (declaration-type d))))
          (let loop ((t (declaration-value d)) (left flags) (names '()) (params '()))
            (cond ((null? left)
                   (list 'define (if (null? flags) name (cons name (reverse params))) (compile t names)))
                  ((lam? t)
                   (let ((v (fresh-fvar (binder-name t) (binder-type t))) (n (new-name (binder-name t) params)))
                     (loop (instantiate (binder-body t) v) (cdr left)
                           (cons (cons (fvar-id v) (and (car left) n)) names)
                           (if (car left) (cons n params) params))))
                  (else (loop (eta t) left names params)))))))

    (define (eta t)                     ; a function that is not written as one
      (let* ((w (whnf env (type-of-checked env t))) (v (fresh-fvar (binder-name w) (binder-type w))))
        (mk-lam (binder-name w) (binder-type w) (abstract (mk-app t v) v) 'explicit)))

    (define (new-name name used)
      (let ((name (if (eq? name '_) 'x name)))
        (let loop ((n name) (i 1))
          (if (or (memq n used) (memq n needed) (environment-ref env n))
              (loop (string->symbol (string-append (symbol->string name) (number->string i))) (+ i 1))
              n))))
    (define (used names)
      (let walk ((x (map cdr names)) (acc '()))
        (cond ((symbol? x) (cons x acc)) ((pair? x) (walk (car x) (walk (cdr x) acc))) (else acc))))

    ;; names: for each variable, the Scheme expression that has its value.
    (define (compile t names)
      (cond
       ((no-value-type? env (type-of-checked env t)) #f)
       ((fvar? t) (cdr (assv (fvar-id t) names)))
       ((lam? t)
        (let ((v (fresh-fvar (binder-name t) (binder-type t))) (n (new-name (binder-name t) (used names))))
          (list 'lambda (list n)
                (compile (instantiate (binder-body t) v) (cons (cons (fvar-id v) n) names)))))
       ((let? t) (bind (let-name t) (let-type t) (let-value t) (let-body t) '() names))
       ((lit? t) (number (lit-value t)))
       ((proj? t) (compile (by-recursor t) names))
       (else (application (term-head t) (term-args t) names))))

    ;; n, if Nat has the representation above.
    (define (number n)
      (if (not (eqv? 0 ((cadddr (representation env 'Nat 'Nat.zero)))))
          (error "a number, but Nat is not represented by numbers" n)
          n))
    ;; A field of s is what the recursor makes of s with (fun (fields ...) field).
    (define (by-recursor t)
      (let* ((s (proj-struct t)) (type (whnf env (type-of-checked env s))) (x (fresh-fvar 'x type))
             (c (car (inductive-constructors (declaration-data (environment-ref env (proj-of t))))))
             (level (sort-level (whnf env (type-of-checked env (type-of-checked env t)))))
             (levels (const-levels (term-head type)))
             (minor (let open ((c-type (type-of-checked env (apply-term (mk-const c levels) (term-args type)))) (vs '()))
                      (if (pi? c-type)
                          (let ((v (fresh-fvar (binder-name c-type) (binder-type c-type))))
                            (open (instantiate (binder-body c-type) v) (cons v vs)))
                          (lam-over (reverse vs) (list-ref (reverse vs) (proj-index t)))))))
        (apply-term (mk-const (inductive-recursor (declaration-data (environment-ref env (proj-of t))))
                              (cons level levels))
                    (append (term-args type)
                            (list (lam-over (list x) (type-of-checked env (mk-proj (proj-of t) (proj-index t) x)))
                                  minor s)))))

    ;; body, which may use the value, and what it is applied to.  The value is computed once.
    ;; If body only has a type because of what the value is, it goes into its place.
    (define (bind name type value body args names)
      (let ((code (and (> (term-range body) 0) (compile value names))))
        (if (or (not (pair? code)) (eq? (car code) 'quote)
                (not (guard (e (#t #f)) (infer env (mk-lam name type body 'explicit)) #t)))
            (compile (apply-term (instantiate body value) args) names)
            (let ((v (fresh-fvar name type)) (n (new-name name (used names))))
              (list 'let (list (list n code))
                    (compile (apply-term (instantiate body v) args) (cons (cons (fvar-id v) n) names)))))))

    ;; A value that is a function is a procedure of one argument at a time, and gets #f where
    ;; there is nothing to pass.  A definition gets all its arguments at once, without those.
    (define (apply-values f args names)
      (if (null? args) f (apply-values (list f (compile (car args) names)) (cdr args) names)))
    (define (compile-all ts names) (map (lambda (t) (compile t names)) ts))

    (define (application head args names)
      (cond
       ((lam? head) (bind (binder-name head) (binder-type head) (car args) (binder-body head) (cdr args) names))
       ((not (const? head)) (apply-values (compile head names) args names))
       (else
        (let* ((name (const-name head)) (d (environment-ref env name)) (data (declaration-data d))
               (flags (relevance env (declaration-type d))) (n (length flags)))
          (cond
           ((< (length args) n) (compile (eta (apply-term head args)) names))
           ((constructor-info? data)
            (let ((np (constructor-nparams data)))
              (apply (cadddr (representation env (constructor-inductive data) name))
                     (compile-all (keep (list-tail args np) (list-tail flags np)) names))))
           ((recursor-info? data) (recursion head data args names))
           ((eq? (declaration-kind d) 'definition)
            (need! name)
            (apply-values (if (null? flags) name (cons name (compile-all (keep (take args n) flags) names)))
                          (list-tail args n) names))
           ;; A class is one of its members, and all functions on classes take them alike.
           ((eq? name 'Quot.mk) (compile (caddr args) names))
           ((eq? name 'Quot.lift) (apply-values (compile (cadddr args) names) (list-tail args 5) names))
           (else (error "rests on an axiom, so there is nothing to run" name)))))))

    ;; A recursor becomes a loop over what it takes apart.
    (define (recursion head data args names)
      (let* ((ind (environment-ref env (recursor-inductive data))) (d (environment-ref env (const-name head)))
             (constructors (inductive-constructors (declaration-data ind)))
             (np (recursor-nparams data)) (nm (recursor-nminors data)) (ni (recursor-nindices data))
             (minors (take (list-tail args (+ np 1)) nm))
             (major (list-ref args (+ np 1 nm ni))) (rest (list-tail args (+ np 1 nm ni 1)))
             (motive (list-ref args np))
             (m (fresh-fvar 'motive (type-of-checked env motive))) ; to see where it is used
             (type (let loop ((t (instantiate-level-params (declaration-type d) (declaration-params d) (const-levels head)))
                              (xs (append (take args np) (list m))))
                     (if (null? xs) t (loop (instantiate (binder-body t) (car xs)) (cdr xs)))))
             (cases (let loop ((t type) (cs constructors) (ms minors))
                      (if (null? cs) '()
                          (cons (open-case (car cs) (binder-type t) (car ms) m motive)
                                (loop (instantiate (binder-body t) (car ms)) (cdr cs) (cdr ms))))))
             (looped? (any (lambda (c) (any (lambda (ih) (mentions? (caddr c) (car ih))) (cadr c))) cases))
             (value (compile major names)))
        (define (body names loop x)     ; of one case
          (lambda (c cname)
            (let* ((rep (and x (representation env (declaration-name ind) cname)))
                   (flags (list-tail (relevance env (declaration-type (environment-ref env cname))) np))
                   (names (let fields ((vs (car c)) (flags flags) (parts (if rep (cddddr rep) '())) (names names))
                            (cond ((null? vs) names)
                                  ((and x (car flags))
                                   (fields (cdr vs) (cdr flags) (cdr parts)
                                           (cons (cons (fvar-id (car vs)) ((car parts) x)) names)))
                                  (else (fields (cdr vs) (cdr flags) parts
                                                (cons (cons (fvar-id (car vs)) #f) names))))))
                   (t (caddr c)))
              ;; An answer that is used twice is computed once, or f k + f k would take 2^k calls.
              (let hyps ((ihs (cadr c)) (names names) (twice '()))
                (if (pair? ihs)
                    (let* ((ih (car ihs)) (code (and loop (again loop (cadr ih) (caddr ih) names))))
                      (if (and code (null? (cadr ih)) (mentions-twice? t (car ih)))
                          (let ((n (new-name 'ih (used names))))
                            (hyps (cdr ihs) (cons (cons (fvar-id (car ih)) n) names) (cons (list n code) twice)))
                          (hyps (cdr ihs) (cons (cons (fvar-id (car ih)) code) names) twice)))
                    (let ((code (compile t names)))
                      (list (and x ((caddr rep) x)) (if (null? twice) code (list 'let (reverse twice) code)))))))))
        (cond
         ((no-value-type? env (type-of-checked env major))
          ;; Taking a proof apart, as a cast does.  Its parts are proofs too, or the kernel
          ;; would not make data of it.  From a proof of False: never reached.
          (if looped? (error "recursion on a proof, so there is nothing to run" (const-name head)))
          (if (null? cases) #f
              (apply-values (cadr ((body names #f #f) (car cases) (car constructors))) rest names)))
         ((null? cases) #f)
         (else
          (let* ((free? (lambda (v)     ; does v need what is called value now?
                          (let ((n (assv (fvar-id v) names))) (and n (mentions-symbol? (cdr n) value)))))
                 (x (if (and (symbol? value) (not (and looped? (any (lambda (t) (find-var free? t)) minors))))
                        value
                        (new-name (if (symbol? value) value 'x) (used names))))
                 (loop (new-name 'loop (cons x (used names))))
                 (names (cons (cons 'x x) names)) ; so that nothing inside is called x or loop
                 (names (if looped? (cons (cons 'loop loop) names) names))
                 (code (if-chain (map (body names loop x) cases constructors))))
            (apply-values (cond (looped? (list 'let loop (list (list x value)) code))
                                ((eq? x value) code)
                                (else (list 'let (list (list x value)) code)))
                          rest names))))))

    ;; A case without its lambdas: its fields, its induction hypotheses and what is left.  An
    ;; hypothesis is (variable (y ...) t): it stands for the answer at t, for all y.
    (define (open-case cname type minor m motive)
      (let fields ((n (constructor-nfields (declaration-data (environment-ref env cname))))
                   (type type) (t minor) (vs '()))
        (if (> n 0)
            (let ((v (fresh-fvar (binder-name type) (binder-type type))))
              (fields (- n 1) (instantiate (binder-body type) v) (beta t v) (cons v vs)))
            (let hyps ((type type) (t t) (ihs '()))
              (if (not (pi? type))
                  (list (reverse vs) (reverse ihs) t)
                  (let ((ih (fresh-fvar 'ih (instantiate (abstract (binder-type type) m) motive))))
                    (let args ((it (binder-type type)) (ys '()))
                      (if (pi? it)
                          (let ((y (fresh-fvar (binder-name it) (binder-type it))))
                            (args (instantiate (binder-body it) y) (cons y ys)))
                          (hyps (instantiate (binder-body type) ih) (beta t ih)
                                (cons (list ih (reverse ys) (car (reverse (term-args it)))) ihs))))))))))
    (define (again loop ys t names)
      (if (null? ys)
          (list loop (compile t names))
          (let ((n (new-name (fvar-name (car ys)) (cons loop (used names)))))
            (list 'lambda (list n) (again loop (cdr ys) t (cons (cons (fvar-id (car ys)) n) names))))))
    (define (if-chain cases)
      (if (null? (cdr cases)) (cadar cases)
          (list 'if (caar cases) (cadar cases) (if-chain (cdr cases)))))

    (need! name)
    (reverse output)))

(define (extract-procedure env name)
  (eval (cons 'let (cons '() (append (extract-definitions env name) (list name))))
        (environment '(scheme base))))
