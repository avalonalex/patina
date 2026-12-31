;;; A hole is a kernel free variable that somebody has promised to fill in.
;;; (Lean calls it a metavariable and gives it a term constructor of its own.)

;; The environment terms are read in: the front end sets it.
(define the-env #f)
(define (current-env) the-env)
(define (set-current-env! env) (set! the-env env))
(define (proof-error message . irritants) (apply error message irritants))

;; goal?: only a tactic may fill it; unification leaves it alone.
(define-record-type <hole>
  (make-hole var context value goal?)
  hole?
  (var hole-var) (context hole-locals) (value hole-value set-hole-value!)
  (goal? hole-goal? set-hole-goal!))

(define holes (make-hash-table eqv?))
(define level-holes (make-hash-table eq?))
(define trail '())                      ; what to undo when backtracking
(define postponed '())                  ; level equations nobody could solve yet
(define deferred '())                   ; `by` blocks, run when types are known
(define counter 0)

(define (reset-holes!)
  (set! attempts-left attempts-allowed)
  (set! holes (make-hash-table eqv?)) (set! late-types? #f)
  (set! level-holes (make-hash-table eq?))
  (set! trail '()) (set! postponed '()) (set! deferred '()) (set! counter 0))

(define (gensym prefix)
  (set! counter (+ counter 1))
  (string->symbol (string-append prefix (number->string counter))))

;; context: a list of (name . term), innermost first.
(define (new-hole type context . name)
  (let ((v (fresh-fvar (if (pair? name) (car name) (gensym "?m")) type)))
    (hash-table-set! holes (fvar-id v) (make-hole v context #f #f))
    v))
(define (new-goal type context)
  (let ((v (fresh-fvar (gensym "?g") type)))
    (hash-table-set! holes (fvar-id v) (make-hole v context #f #t))
    v))
(define (hole-of t) (and (fvar? t) (hash-table-ref/default holes (fvar-id t) #f)))
(define (hole-solved? v) (and (hole-value (hole-of v)) #t))
(define (hole-type v) (resolve (fvar-type v)))
;; value: a term, or a procedure that makes one once other holes are filled
;; (Lean's "delayed assignment").
(define (hole-assign! v value)
  (let ((h (hole-of v)))
    (set! trail (cons h trail))
    (set-hole-value! h value)))

(define (new-level-hole)
  (let ((name (gensym "?u")))
    (hash-table-set! level-holes name #f)
    (level-param name)))
(define (level-hole? l)
  (and (eq? (level-kind l) 'param) (hash-table-exists? level-holes (level-a l))))
(define (level-assign! l value)
  (set! trail (cons (level-a l) trail))
  (hash-table-set! level-holes (level-a l) value))

(define (mark) (list trail postponed deferred))
(define (undo! m)
  (let loop ()
    (if (not (eq? trail (car m)))
        (let ((x (car trail)))
          (if (hole? x) (set-hole-value! x #f) (hash-table-set! level-holes x #f))
          (set! trail (cdr trail))
          (loop))))
  (set! postponed (cadr m))
  (set! deferred (caddr m)))

;; Run thunk; if it answers #f or signals an error, put everything back.  Two
;; errors are handed on: that the kernel gave up is not a no, and a tactic that
;; does not exist is a slip of the pen.
(define (handed-on? e)
  (member (error-object-message e)
          '("(kernel) gave up; steps allowed:" "gave up comparing terms; attempts allowed:" "unknown tactic")))
;; The same for something that nobody asked for: here giving up is a no as well.
(define (attempt-freely thunk)
  (let ((m (mark)) (left attempts-left))
    (guard (e ((error-object? e) (undo! m) (set! attempts-left left) #f)) (attempt thunk))))
(define (attempt thunk)
  (let* ((m (mark))
         (r (guard (e ((and (error-object? e) (not (handed-on? e))) #f)) (thunk))))
    (if (not r) (undo! m))
    r))

(define (resolve-level l)
  (case (level-kind l)
    ((zero) l)
    ((param)
     (let ((v (hash-table-ref/default level-holes (level-a l) #f)))
       (if v (resolve-level v) l)))
    ((succ) (level-succ (resolve-level (level-a l))))
    ((max) (level-max (resolve-level (level-a l)) (resolve-level (level-b l))))
    (else
     (let ((a (resolve-level (level-a l))) (b (resolve-level (level-b l))))
       (if (level<=? a (level-succ level-zero)) b (level-imax a b))))))   ; imax 1 u is u

;; The kernel's `instantiate` wants a value with no loose bound variables.
;; `resolve` works under binders, where a value may have some: they must be
;; raised by the number of binders they are carried under.
(define (raise-indices t n)
  (let walk ((t t) (depth 0))
    (cond ((<= (term-range t) depth) t)
          ((bvar? t) (mk-bvar (+ (bvar-index t) n)))
          (else (rebuild t depth walk)))))
(define (rebuild t depth f)
  (define (binder make)
    (make (binder-name t) (f (binder-type t) depth) (f (binder-body t) (+ depth 1)) (binder-info t)))
  (cond ((app? t) (mk-app (f (app-fn t) depth) (f (app-arg t) depth)))
        ((lam? t) (binder mk-lam))
        ((pi? t) (binder mk-pi))
        ((let? t) (mk-let (let-name t) (f (let-type t) depth) (f (let-value t) depth)
                          (f (let-body t) (+ depth 1))))
        ((proj? t) (mk-proj (proj-of t) (proj-index t) (f (proj-struct t) depth)))
        (else t)))
(define (instantiate-open body v)
  (if (= 0 (term-range v))
      (instantiate body v)
      (let walk ((t body) (depth 0))
        (cond ((<= (term-range t) depth) t)
              ((bvar? t)
               (if (= (bvar-index t) depth) (raise-indices v depth) (mk-bvar (- (bvar-index t) 1))))
              (else (rebuild t depth walk))))))

(define (beta-apply f args)
  (if (and (lam? f) (pair? args))
      (beta-apply (instantiate-open (binder-body f) (car args)) (cdr args))
      (apply-term f args)))

;; Put in the values of all filled holes.
(define (resolve t)
  (if (not (term-open? t))
      t
      (cond
       ((fvar? t)
        (let* ((h (hole-of t)) (v (and h (hole-value h))))
          (cond ((not v) t)
                ((procedure? v) (or (v) t))
                (else (resolve v)))))
       ((app? t)
        (let* ((head (term-head t)) (f (resolve head)) (args (map resolve (term-args t))))
          (if (eq? f head) (apply-term f args) (beta-apply f args))))
       ((sort? t) (mk-sort (resolve-level (sort-level t))))
       ((const? t) (mk-const (const-name t) (map resolve-level (const-levels t))))
       (else (rebuild t 0 (lambda (part depth) (resolve part)))))))

;; The holes still open in t, each once, in order of appearance.
(define (holes-in t)
  (let ((found '()))
    (let walk ((t t))
      (cond ((not (term-open? t)))
            ((fvar? t) (if (and (hole-of t) (not (memv (fvar-id t) (map fvar-id found))))
                           (set! found (cons t found))))
            ((app? t) (walk (app-fn t)) (walk (app-arg t)))
            ((or (lam? t) (pi? t)) (walk (binder-type t)) (walk (binder-body t)))
            ((let? t) (walk (let-type t)) (walk (let-value t)) (walk (let-body t)))
            ((proj? t) (walk (proj-struct t)))))
    (reverse found)))

;; Ask the kernel for a type or a normal form.  It knows nothing of holes, and a variable keeps
;; the type that it was made with: a hole, if none was written, also when the hole has long been
;; filled.  So the kernel gets a twin of each variable, with what is known about its type now,
;; and in its answer the twins are taken back.
(define late-types? #f)                                 ; has a variable been made with a hole in its type?
(define (new-local name type)
  (if (pair? (holes-in type)) (set! late-types? #t))
  (fresh-fvar name type))
(define (ask question t)                                ; t has been resolved
  (let ((twins '()))
    (define (twin v)
      (cond ((assv (fvar-id v) twins) => cddr)
            (else (let ((w (fresh-fvar (fvar-name v) (replace-variables (resolve (fvar-type v)) twin))))
                    (set! twins (cons (cons (fvar-id v) (cons v w)) twins))
                    w))))
    (define (original w)
      (let find ((ts twins))
        (cond ((null? ts) w) ((eqv? (fvar-id (cddar ts)) (fvar-id w)) (cadar ts)) (else (find (cdr ts))))))
    (if late-types?
        (let* ((asked (replace-variables t twin)) (answer (question (current-env) asked)))
          (cond ((eq? answer asked) t)                  ; `unify*` stops at the same term
                ((boolean? answer) answer)
                (else (replace-variables answer original))))
        (question (current-env) t))))
(define (replace-variables t new)
  (cond ((not (term-open? t)) t)
        ((fvar? t) (new t))
        (else (rebuild t 0 (lambda (part depth) (replace-variables part new))))))
(define (type-of t) (ask type-of-checked (resolve t)))
(define (whnf-r t) (ask whnf (resolve t)))
(define (statement? type)
  (let ((s (whnf-r (type-of type)))) (and (sort? s) (level=? (sort-level s) level-zero))))

;;;; Unification: make two terms equal by filling holes.

(define (unify a b) (unify* (resolve a) (resolve b)))

(define (open-hole t) (let ((h (hole-of t))) (and h (not (hole-value h)) h)))
(define (flex t) (open-hole (term-head t)))

;; To find out that two terms differ can take twice as long with each step of a computation.  So
;; one command may only compare so many; no proof of the suite needs more than 1,300.
(define attempts-allowed 100000)
(define attempts-left attempts-allowed)
(define (set-attempts-limit! n) (set! attempts-allowed n))
(define (unify* a b)
  (set! attempts-left (- attempts-left 1))
  (if (< attempts-left 0) (proof-error "gave up comparing terms; attempts allowed:" attempts-allowed))
  (let ((a (if (flex a) a (resolve-head a))) (b (if (flex b) b (resolve-head b))))
    (cond
     ((eq? a b) #t)
     ;; nothing to find out: the kernel knows best
     ((not (or (term-open? a) (term-open? b) (not unfolding?))) (def-eq? (current-env) a b))
     ((and (sort? a) (sort? b)) (unify-level (sort-level a) (sort-level b)))
     ((and (fvar? a) (fvar? b) (eqv? (fvar-id a) (fvar-id b))) #t)
     ((or (flex a) (flex b)) (unify-flex a b))
     ((or (and (lam? a) (lam? b)) (and (pi? a) (pi? b)))
      (and (unify* (binder-type a) (binder-type b))
           (let ((x (fresh-fvar (binder-name a) (binder-type a))))
             (unify* (instantiate (binder-body a) x) (instantiate (binder-body b) x)))))
     (else (unify-rigid a b)))))

(define (resolve-head t)
  (let ((h (hole-of (term-head t)))) (if (and h (hole-value h)) (resolve t) t)))

;; Rewriting looks for its pattern without unfolding definitions, or it would
;; find (n + succ k) inside anything that computes to a successor.
(define unfolding? #t)
(define (without-unfolding thunk)
  (let ((old unfolding?))
    (dynamic-wind (lambda () (set! unfolding? #f)) thunk (lambda () (set! unfolding? old)))))

(define (unify-rigid a b)
  (cond ((and unfolding? (nothing-open? a) (nothing-open? b)) (equal-now? a b))
        ((attempt (lambda () (same-head-unify a b))) #t)
        (unfolding?
         (let ((a1 (ask whnf-core a)) (b1 (ask whnf-core b)))
           (if (not (and (eq? a a1) (eq? b b1)))
               (unify* a1 b1)
               (or (attempt (lambda () (unify-proofs a b)))
                   (unify-unfold a b)))))
        (else #f)))
;; With variables but no holes there is again nothing to find out.
(define (nothing-open? t)
  (define (all? ok? xs) (or (null? xs) (and (ok? (car xs)) (all? ok? (cdr xs)))))
  (define (settled? l) (not (level-open? l)))
  (let walk ((t t))
    (cond ((not (term-open? t)) #t)
          ((fvar? t) (not (hole-of t)))
          ((sort? t) (settled? (sort-level t)))
          ((const? t) (all? settled? (const-levels t)))
          ((app? t) (and (walk (app-arg t)) (walk (app-fn t))))
          ((let? t) (and (walk (let-type t)) (walk (let-value t)) (walk (let-body t))))
          ((proj? t) (walk (proj-struct t)))
          (else (and (walk (binder-type t)) (walk (binder-body t)))))))
(define (equal-now? a b)
  (ask (lambda (env pair) (def-eq? env (app-fn pair) (app-arg pair))) (mk-app a b)))

(define (same-head-unify a b)
  (let ((f (term-head a)) (g (term-head b)))
    (and (or (and (const? f) (const? g) (eq? (const-name f) (const-name g))
                  (unify-levels (const-levels f) (const-levels g)))
             (and (fvar? f) (fvar? g) (eqv? (fvar-id f) (fvar-id g)))
             (and (proj? f) (proj? g) (eq? (proj-of f) (proj-of g)) (= (proj-index f) (proj-index g))
                  (unify* (proj-struct f) (proj-struct g))))
         (unify-lists (term-args a) (term-args b)))))
(define (unify-lists xs ys)
  (cond ((null? xs) (null? ys)) ((null? ys) #f)
        (else (and (unify* (car xs) (car ys)) (unify-lists (cdr xs) (cdr ys))))))
(define (unify-levels xs ys)
  (or (null? xs) (and (unify-level (car xs) (car ys)) (unify-levels (cdr xs) (cdr ys)))))

(define (unify-proofs a b)
  (let ((ta (type-of a)))
    (and (statement? ta) (unify ta (type-of b)))))

(define (unfold-head t)
  (let* ((f (term-head t))
         (d (and (const? f) (environment-ref (current-env) (const-name f)))))
    (and d (eq? (declaration-kind d) 'definition)
         (beta-apply (instantiate-level-params (declaration-value d) (declaration-params d)
                                               (const-levels f))
                     (term-args t)))))
(define (head-height t)
  (let* ((f (term-head t))
         (d (and (const? f) (environment-ref (current-env) (const-name f)))))
    (if (and d (eq? (declaration-kind d) 'definition)) (declaration-height d) -1)))

(define (unify-unfold a b)
  (let ((ha (head-height a)) (hb (head-height b)))
    (cond ((and (< ha 0) (< hb 0)) (unify-eta a b))
          ((> ha hb) (unify* (unfold-head a) b))
          ((< ha hb) (unify* a (unfold-head b)))
          (else (unify* (unfold-head a) (unfold-head b))))))

(define (unify-eta a b)
  (define (expand l t)
    (let ((x (fresh-fvar (binder-name l) (binder-type l))))
      (unify* (instantiate (binder-body l) x) (mk-app t x))))
  (cond ((and (lam? a) (not (lam? b))) (expand a b))
        ((and (lam? b) (not (lam? a))) (expand b a))
        (else #f)))

(define (unify-flex a b)
  (cond
   ((and (flex a) (flex b) (eq? (flex a) (flex b)))
    (unify-lists (map resolve (term-args a)) (map resolve (term-args b))))
   ((attempt (lambda () (solve a b))) #t)
   ((attempt (lambda () (solve b a))) #t)
   (else
    (let ((a1 (if (flex a) a (ask whnf-core a)))
          (b1 (if (flex b) b (ask whnf-core b))))
      (cond ((not (and (eq? a a1) (eq? b b1))) (unify* a1 b1))
            ;; last resort: match the last arguments, then what is before them;
            ;; a guess, so not while the arguments are still unknown
            ((and (app? a) (app? b) (null? (holes-in (app-arg a))) (null? (holes-in (app-arg b))))
             (and (unify* (app-fn a) (app-fn b))
                  (unify* (resolve (app-arg a)) (resolve (app-arg b)))))
            (else #f))))))

;; ?h x1 ... xn = t, with x1 ... xn different local variables, has the one
;; solution  ?h = (fun (x1 ... xn) t),  if t mentions nothing else that ?h
;; may not see.
(define (solve a t)
  (let* ((h (flex a)) (args (and h (map resolve (term-args a)))))
    (and h (not (hole-goal? h))
         (let distinct ((as args))
           (or (null? as)
               (and (fvar? (car as)) (not (hole-of (car as)))
                    (not (memv (fvar-id (car as)) (map fvar-id (filter-fvars (cdr as)))))
                    (distinct (cdr as)))))
         (let ((t (resolve t)))
           (and (in-scope! t h args)
                (let ((value (if (null? args) t (lam-over args t))))
                  (and (unify (fvar-type (hole-var h)) (type-of value))
                       (or (hole-value h) (begin (hole-assign! (hole-var h) value) #t))
                       #t)))))))
(define (filter-fvars ts)
  (cond ((null? ts) '()) ((fvar? (car ts)) (cons (car ts) (filter-fvars (cdr ts))))
        (else (filter-fvars (cdr ts)))))

;; A context also holds terms (from let) and procedures (recursive calls).
(define (local? x) (and (term? x) (fvar? x)))
(define (visible? v context)
  (let loop ((c context))
    (and (pair? c)
         (or (and (local? (cdar c)) (eqv? (fvar-id (cdar c)) (fvar-id v))) (loop (cdr c))))))

;; Every variable of t must be one the hole can see; the hole itself may not
;; occur; and another hole in t may see no more than this one does.
(define (in-scope! t h extra)
  (let ((context (hole-locals h)))
    (define (ok? v)
      (or (visible? v context) (memv (fvar-id v) (map fvar-id extra))))
    (let walk ((t t))
      (cond
       ((not (term-open? t)) #t)
       ((fvar? t)
        (let ((other (hole-of t)))
          (cond ((not other) (and (ok? t) #t))
                ((eq? other h) #f)
                (else
                 (let ((v (resolve t)) (shared (filter-context (hole-locals other) ok?)))
                   (cond ((not (eq? v t)) (walk v))
                         ((= (length shared) (length (hole-locals other))) #t)
                         ;; it waits for a goal, and that may use what it sees
                         ((hole-value other) #f)
                         (else (hole-assign! t (new-hole (fvar-type t) shared)) #t)))))))
       ((app? t) (and (walk (app-fn t)) (walk (app-arg t))))
       ((or (lam? t) (pi? t)) (and (walk (binder-type t)) (walk (binder-body t))))
       ((let? t) (and (walk (let-type t)) (walk (let-value t)) (walk (let-body t))))
       ((proj? t) (walk (proj-struct t)))
       (else #t)))))
(define (filter-context c ok?)
  (cond ((null? c) '())
        ((or (not (local? (cdar c))) (ok? (cdar c))) (cons (car c) (filter-context (cdr c) ok?)))
        (else (filter-context (cdr c) ok?))))

(define (unify-level a b)
  (let ((a (resolve-level a)) (b (resolve-level b)))
    (cond ((level=? a b) #t)
          ((and (level-hole? a) (not (level-occurs? a b))) (level-assign! a b) #t)
          ((and (level-hole? b) (not (level-occurs? b a))) (level-assign! b a) #t)
          ((and (eq? (level-kind a) 'succ) (eq? (level-kind b) 'succ))
           (unify-level (level-a a) (level-a b)))
          ((eq? (level-kind b) 'zero) (level-zero! a))
          ((eq? (level-kind a) 'zero) (level-zero! b))
          ((or (level-open? a) (level-open? b))
           (set! postponed (cons (cons a b) postponed)) #t)
          (else #f))))
;; max u v is 0 if both are, and imax u v if v is.
(define (level-zero! l)
  (case (level-kind l)
    ((max) (and (unify-level (level-a l) level-zero) (unify-level (level-b l) level-zero)))
    ((imax) (unify-level (level-b l) level-zero))
    (else #f)))
(define (level-find l pred)
  (case (level-kind l)
    ((zero) #f) ((param) (and (pred l) l))
    ((succ) (level-find (level-a l) pred))
    (else (or (level-find (level-a l) pred) (level-find (level-b l) pred)))))
(define (level-occurs? h l) (level-find l (lambda (x) (eq? (level-a x) (level-a h)))))
(define (level-open? l) (level-find l level-hole?))

;; Level equations that waited: once more, as long as one of them says something new.  What
;; still waits has more than one answer.  In two cases Lean takes one all the same, and so do
;; we: max u 1 = max v 1 makes u = v, and u = max u 1 makes u the maximum of 1 and something.
(define (settle-levels!)
  (let ((ps postponed) (before trail))
    (set! postponed '())
    (for-each (lambda (p) (unify-level (car p) (cdr p))) ps)
    (if (or (not (eq? trail before)) (settle-max!)) (settle-levels!))))
(define (settle-max!)
  (let find ((ps postponed) (others '()))
    (if (null? ps)
        #f
        (let* ((l (resolve-level (caar ps))) (r (resolve-level (cdar ps)))
               (rest (or (other-parts l r) (above-itself l r) (above-itself r l))))
          (if rest
              (begin (set! postponed (append others (cdr ps)))
                     (unify-level (car rest) (cdr rest))
                     #t)
              (find (cdr ps) (cons (car ps) others)))))))
;; The one part of each maximum that is left without those they share.  A part that is itself
;; still open does not count: to take the others for equal would be a guess.
(define (other-parts l r)
  (define (shared? x ys)
    (and (pair? ys) (or (and (not (level-open? x)) (level=? x (car ys))) (shared? x (cdr ys)))))
  (define (rest xs ys)
    (cond ((null? xs) '()) ((shared? (car xs) ys) (rest (cdr xs) ys)) (else (cons (car xs) (rest (cdr xs) ys)))))
  (let* ((ls (max-parts l)) (rs (max-parts r)) (l1 (rest ls rs)) (r1 (rest rs ls)))
    (and (< (length l1) (length ls)) (= 1 (length l1) (length r1)) (cons (car l1) (car r1)))))
(define (max-parts l)
  (if (eq? (level-kind l) 'max) (append (max-parts (level-a l)) (max-parts (level-b l))) (list l)))
(define (above-itself h l)
  (and (level-hole? h) (eq? (level-kind l) 'max)
       (let loop ((parts (max-parts l)) (there? #f) (others (new-level-hole)))
         (cond ((null? parts) (and there? (cons h others)))
               ((and (level-hole? (car parts)) (eq? (level-a (car parts)) (level-a h))) (loop (cdr parts) #t others))
               ((level-occurs? h (car parts)) #f)
               (else (loop (cdr parts) there? (level-max (car parts) others)))))))
;; For a statement that must be enough: a guess could make it say less than was written.
(define (settle-all-levels!)
  (settle-levels!)
  (if (pair? postponed)
      (proof-error "stuck at solving universe constraint" (show-level (resolve-level (caar postponed)))
                   '= (show-level (resolve-level (cdar postponed))))))
;; For a proof or a value any answer will do that the kernel accepts.
(define (guess-levels!)
  (settle-levels!)
  (if (pair? postponed)
      (let* ((p (car postponed)) (l (resolve-level (car p))) (r (resolve-level (cdr p)))
             (h (or (level-open? l) (level-open? r))))
        (if h
            (let ((other (if (level-open? l) r l)))
              (level-assign! h (if (level-occurs? h other) level-zero other))
              (if (not (or (level-open? l) (level=? (resolve-level l) (resolve-level r))))
                  (hash-table-set! level-holes (level-a h) level-zero))))
        (guess-levels!))))

;;;; Elaboration

;; what: the name of a constant, which `name` then stands for, when read and
;; when printed, even where a variable has the constant's name; or a procedure
;; from the whole form to what it means.
(define notations '())
(define (notation! name what)
  (if (not (assq name notations)) (free-name name))
  (if (and (current-env) (constant-term name)) (proof-error "this name means something else" name))
  (set! notations (cons (cons name what) notations)))
(define (expand-notation n x)
  (let ((what (cdr n)))
    (if (procedure? what) (what x)
        (let ((c (or (constant-term what) (proof-error "unknown name" what))))
          (if (pair? x) (cons c (cdr x)) c)))))
;; A declaration must not take a name that already means something else: nobody
;; could ever mention what was declared.
(define words
  '(Prop Type Sort @ _ : -> → forall ∀ fun λ exists ∃ let the have by match implicit proj))
(define (taken? x) (or (memq x words) (assq x notations)))
(define (numeral-name? x) (and (symbol? x) (string->number (symbol->string x)) #t))     ; |1|
(define (free-name x)
  (if (or (taken? x) (numeral-name? x) (rooted x)) (proof-error "this name means something else" x) (a-name x)))
;; As in Lean `_root_.x` is the constant x, also where a variable is called x.  It is always that one:
;; if the kernel has been told of a constant called `_root_.x`, then `_root_._root_.x` is that.
(define (rooted x)                                      ; x, if this is _root_.x
  (let ((s (if (symbol? x) (symbol->string x) "")))
    (and (> (string-length s) 7) (string=? (string-copy s 0 7) "_root_.") (string->symbol (string-copy s 7)))))
(define (without-root x) (or (rooted x) x))
(define (notation-for constant)
  (let loop ((ns (reverse notations)))
    (cond ((null? ns) #f)
          ;; unless the notation has got another meaning since
          ((and (eq? (without-root (cdar ns)) constant) (eq? (assq (caar ns) notations) (car ns))) (caar ns))
          (else (loop (cdr ns))))))

(define (constant-term name) (constant-of (environment-ref (current-env) (without-root name))))
(define (constant-of d)
  (and d (mk-const (declaration-name d) (map (lambda (p) (new-level-hole)) (declaration-params d)))))
;; The declaration of the constant that x means where no variable is called x, or #f: the one with this
;; name, or what it is a notation for.  Who asks about a name has to ask here, or the answer may be
;; about another constant than the one that a proof means.
(define (declaration-meant env x)
  (let* ((n (assq x notations)) (name (if n (cdr n) x)))
    (and (symbol? name) (not (memq x words)) (environment-ref env (without-root name)))))

(define (sort-hole) (mk-sort (new-level-hole)))
(define (type-hole context) (new-hole (sort-hole) context))

;; x, if it is a list of n parts (or more, if more? is given).  Whatever is
;; written counts: a part too many is an error and never passed over.  Operands
;; have no order in Scheme, so this comes before what takes x apart.
(define (parts x n . more?)
  (if (and (list? x) ((if (pair? more?) >= =) (length x) n)) x (proof-error "malformed" x)))
(define (a-name x) (if (and (symbol? x) (interned? x)) x (proof-error "not a name" x)))
;; Some hosts can read or make a symbol that is not the same as any other of its name.
(define (interned? x) (eq? x (string->symbol (symbol->string x))))
;; In a variable's place `_` says that it needs no name.  The other words are no names, as in Lean.
(define (a-variable x)
  (if (or (and (memq x words) (not (eq? x '_))) (rooted x)) (proof-error "this name means something else" x) (a-name x)))
;; Forms of the language with a fixed number of parts, their name included.
(define shapes
  '((Type 2) (Sort 2) (forall 3) (∀ 3) (fun 3) (λ 3) (exists 3) (∃ 3) (let 3) (the 3)
    (have 4) (proj 4)))

(define (read-level x)
  (cond ((and (exact-integer? x) (>= x 0))
         (if (= x 0) level-zero (level-succ (read-level (- x 1)))))
        ((eq? x '_) (new-level-hole))
        ;; ?u1 is a level hole's name, and |0| would be printed like the level 0
        ((and (symbol? x) (not (numeral-name? x))
              (not (string=? (symbol->string x) "")) (not (char=? (string-ref (symbol->string x) 0) #\?)))
         (level-param x))
        ((symbol? x) (proof-error "not a universe level" x))
        (else
         (case (car (parts x 2 'more))
           ((succ) (level-succ (read-level (cadr (parts x 2)))))
           ((max) (parts x 3) (level-max (read-level (cadr x)) (read-level (caddr x))))
           ((imax) (parts x 3) (level-imax (read-level (cadr x)) (read-level (caddr x))))
           (else (proof-error "not a universe level" x))))))

;; A term whose type is `expected`.
(define (elaborate-in x context expected)
  (let* ((t (elab x context expected)) (found (type-of t)))
    (if (unify found expected)
        t
        (proof-error "type mismatch" x 'has 'type (show-in context found)
                     'but 'is 'expected 'to 'have 'type (show-in context expected)))))
(define (elab-type x context) (elaborate-in x context (sort-hole)))

(define (special? x context)
  (and (symbol? (car x)) (not (assq (car x) context))))

(define (elab x context expected)
  (cond
   ((symbol? x) (elab-app x '() context expected #f))
   ((and (exact-integer? x) (>= x 0))
    (let loop ((n x) (t (mk-const 'Nat.zero '())))
      (if (= n 0) t (loop (- n 1) (mk-app (mk-const 'Nat.succ '()) t)))))
   ((term? x) x)                        ; a tactic may hand back a term it was given
   ((not (pair? x)) (proof-error "not a term" x))
   ((not (special? x context)) (elab-app (car x) (cdr x) context expected #f))
   (else
    (let ((shape (assq (car x) shapes))) (if shape (parts x (cadr shape))))
    (case (car x)
      ((Type) (mk-sort (level-succ (read-level (cadr x)))))
      ((Sort) (mk-sort (read-level (cadr x))))
      ((-> →)
       (if (null? (cddr (parts x 2 'more)))
           (elab-type (cadr x) context)
           (let* ((a (elab-type (cadr x) context))
                  (b (elab-type (cons '-> (cddr x)) context)))
             (mk-pi '_ a b 'explicit))))
      ((forall ∀) (elab-forall (expand-binders (cadr x)) (caddr x) context))
      ((fun λ) (elab-fun (expand-binders (cadr x)) (caddr x) context expected))
      ((exists ∃)
       (let loop ((bs (expand-binders (cadr x))))
         (if (null? bs)
             (elab (caddr x) context expected)
             (elab (let wrap ((bs bs))
                     (if (null? bs)
                         (caddr x)
                         (let* ((b (car bs)) (b (if (pair? (cdr b)) (list (car b) ': (cadr b)) (car b))))
                           ;; the constant, whatever variables there are
                           (list (constant-term 'Exists) (list 'fun (list b) (wrap (cdr bs)))))))
                   context expected))))
      ((let)
       (let loop ((bs (parts (cadr x) 0 'more)) (context context))
         (if (null? bs)
             (elab (caddr x) context expected)
             (let ((b (parts (car bs) 2)))
               (loop (cdr bs) (cons (cons (a-variable (car b)) (elab (cadr b) context #f)) context))))))
      ((the) (elaborate-in (caddr x) context (elab-type (cadr x) context)))
      ((proj) (mk-proj (cadr x) (caddr x) (elab (cadddr x) context #f)))    ; Lean's x.1, but from 0
      ;; (have (h : p) proof body): like let, but body may not look at proof
      ((have)
       (let* ((b (one-binder (cadr x))) (type (elab-type (cadr b) context))
              (proof (elaborate-in (caddr x) context type))
              (v (new-local (car b) (resolve type))) (inner (cons (cons (car b) v) context))
              (body (if expected (elaborate-in (cadddr x) inner expected) (elab (cadddr x) inner #f))))
         (mk-app (close mk-lam v body 'explicit) proof)))
      ((by) (let ((h (new-goal (or expected (type-hole context)) context)))
              (set! deferred (cons (cons h (cdr x)) deferred))
              h))
      ((match)
       (for-each (lambda (clause) (parts clause 2)) (cddr (parts x 2 'more)))
       (elab-match (cadr x) (cddr x) context expected))
      ((@) (parts x 2 'more) (elab-app (cadr x) (cddr x) context expected #t))
      (else
       (let ((n (assq (car x) notations)))
         (if n
             (elab (expand-notation n x) context expected)
             (elab-app (car x) (cdr x) context expected #f))))))))

(define (elab-head x context)
  (cond
   ((symbol? x)
    (cond ((eq? x '_) (new-hole (type-hole context) context)) ; also under (fun (_) ...)
          ((assq x context) => cdr)
          ((eq? x 'Prop) (mk-sort level-zero))
          ((eq? x 'Type) (mk-sort (level-succ level-zero)))
          ((assq x notations) => (lambda (n) (elab-head (expand-notation n x) context)))
          ((constant-of (declaration-meant (current-env) x)))
          (else (proof-error "unknown name" x))))
   (else (elab x context #f))))

;; Functions first, then the arguments, each with the type the function wants.
;; A hole stands for every argument until it is known.
(define (elab-app f args context expected explicit?)
  (let ((recursive (and (symbol? f) (assq f context))))
    (if (and recursive (procedure? (cdr recursive)))
        ((cdr recursive) args context expected)
        (let ((head (elab-head f context)))
          (let loop ((type (type-of head)) (args args) (term head) (todo '()))
            (let ((type (if (pi? type) type (whnf-r type))))
              (cond
               ((and (pi? type) (eq? (binder-info type) 'implicit) (not explicit?))
                (let ((h (new-hole (binder-type type) context)))
                  (loop (instantiate (binder-body type) h) args (mk-app term h) todo)))
               ((null? args)
                (if expected (attempt (lambda () (unify type expected))))
                (fill-all (reverse todo) context)
                term)
               ((pi? type)
                (let ((h (new-hole (binder-type type) context)))
                  (loop (instantiate (binder-body type) h) (cdr args) (mk-app term h)
                        (cons (cons (car args) h) todo))))
               ((pair? todo)            ; its type may depend on arguments not read yet
                (fill-all (reverse todo) context)
                (loop (resolve type) args term '()))
               (else (proof-error "applied to too many arguments" f
                                  'of 'type (show-in context type))))))))))

(define (fill p context)
  (let ((v (elaborate-in (car p) context (fvar-type (cdr p)))))
    (if (not (unify (cdr p) v))
        (proof-error "argument mismatch" (car p) 'expected (show-in context (cdr p))))))

;; In order; but an argument that cannot be read yet waits for the others,
;; and unification may not guess it meanwhile.  It is tried again when a hole
;; that it could see has been filled.  Without that the answer would be the same,
;; and since an argument has arguments, to ask twice at each level takes for ever.
(define (fill-all ps context)
  (define (try p k)                     ; k gets #f, or the error and the holes
    (let ((h (hole-of (cdr p))) (seen (holes-around p context)) (m (mark)))
      (set-hole-goal! h #f)
      (let ((e (guard (e ((and (error-object? e) (not (hopeless? e))) e)) (fill p context) #f)))
        (if e (begin (undo! m) (set-hole-goal! h #t)))
        (k (and e (cons e seen))))))
  ;; waiting: (argument error hole ...), the last one first
  (let loop ((ps (map list ps)) (waiting '()))
    (cond
     ((pair? ps)
      (if (and (pair? (cdar ps)) (not (any-solved? (cddar ps))))
          (loop (cdr ps) (cons (car ps) waiting))
          (try (caar ps)
               (lambda (failed)
                 (loop (cdr ps) (if failed (cons (cons (caar ps) failed) waiting) waiting))))))
     ((null? waiting) #t)
     ((any-solved? (apply append (map cddr waiting))) (loop (reverse waiting) '()))
     (else (raise (cadr (car (reverse waiting))))))))
(define (any-solved? hs) (and (pair? hs) (or (hole-solved? (car hs)) (any-solved? (cdr hs)))))
;; The open holes that decide how an argument is read: those of the type that is
;; wanted, of the context, and of terms that stand in it already.
(define (holes-around p context)
  (append (holes-in (hole-type (cdr p)))
          (apply append (map (lambda (e)
                               (cond ((local? (cdr e)) (holes-in (hole-type (cdr e))))
                                     ((term? (cdr e)) (holes-in (resolve (cdr e))))
                                     (else '())))
                             context))
          (let walk ((x (car p)))
            (cond ((term? x) (holes-in (resolve x)))
                  ((pair? x) (append (walk (car x)) (walk (cdr x))))
                  (else '())))))
;; Nothing that another argument says could cure these.
(define (hopeless? e)
  (or (handed-on? e)
      (member (error-object-message e) '("unknown name" "malformed" "not a name" "not a term" "not a universe level"))))
;; ((x y : A) z (implicit w : B)) -> ((x A) (y A) (z) (w B implicit))
(define (expand-binders bs)
  (let loop ((bs (parts bs 0 'more)) (acc '()))
    (if (null? bs)
        (begin (for-each (lambda (b) (a-variable (car b))) acc) (reverse acc))
        (let ((b (car bs)))
          (if (not (symbol? b)) (parts b 1 'more))
          (if (symbol? b)
              (loop (cdr bs) (cons (list b) acc))
              (let* ((implicit? (eq? (car b) 'implicit)) (b (if implicit? (cdr b) b)))
                (if (and (= 1 (length b)) (not implicit?))
                    (loop (cdr bs) (cons b acc))
                    (let-values (((names type) (split-colon b)))
                      (loop (cdr bs)
                            (append (reverse
                                     (map (lambda (n)
                                            (cons n (cons type (if implicit? '(implicit) '()))))
                                          names))
                                    acc))))))))))
(define (split-colon b)
  (let loop ((b b) (names '()))
    (cond ((null? b) (proof-error "binder without a type" (reverse names)))
          ((not (eq? (car b) ':)) (loop (cdr b) (cons (car b) names)))
          ((null? names) (proof-error "binder without a name" b))
          (else (values (reverse names) (cadr (parts b 2)))))))
(define (split-binders bs) (expand-binders bs))
;; (x : A) and nothing else -> (x A)
(define (one-binder b) (parts (car (parts (expand-binders (list b)) 1)) 2))

(define (elab-forall bs body context)
  (if (null? bs)
      (elab-type body context)
      (let* ((b (car bs))
             (type (if (pair? (cdr b)) (elab-type (cadr b) context) (type-hole context)))
             (x (new-local (car b) type))
             (rest (elab-forall (cdr bs) body (cons (cons (car b) x) context))))
        (close mk-pi x rest (if (and (pair? (cdr b)) (pair? (cddr b))) 'implicit 'explicit)))))

(define (elab-fun bs body context expected)
  (if (null? bs)
      (if expected (elaborate-in body context expected) (elab body context #f))
      (let* ((b (car bs))
             (want (and expected (let ((e (resolve expected))) (if (pi? e) e (whnf-r e)))))
             (want (and want (pi? want) want))
             (type (if (pair? (cdr b)) (elab-type (cadr b) context) (type-hole context))))
        (if want (unify type (binder-type want)))
        (let* ((x (new-local (car b) (resolve type)))
               (rest (elab-fun (cdr bs) body (cons (cons (car b) x) context)
                               (and want (instantiate (binder-body want) x)))))
          (close mk-lam x rest 'explicit)))))

;; Bind x in body.  A hole in body that can see x becomes  (?h' x)  with ?h'
;; outside the binder, since a later solution could mention x.
(define (close make x body info)
  (let ((body (lift-holes (resolve body) (list x))))
    (make (fvar-name x) (resolve (fvar-type x)) (abstract body x) info)))
(define (close-lam xs body)
  (if (null? xs) (resolve body)
      (close mk-lam (car xs) (close-lam (cdr xs) body) 'explicit)))

(define (lift-holes t xs)
  (let loop ((hs (holes-in t)) (replaced '()))
    (if (null? hs)
        (replace-holes t replaced)
        (let* ((h (car hs)) (context (hole-locals (hole-of h)))
               (seen (let keep ((xs xs))
                       (cond ((null? xs) '())
                             ((visible? (car xs) context) (cons (car xs) (keep (cdr xs))))
                             (else (keep (cdr xs)))))))
          (if (null? seen)
              (loop (cdr hs) replaced)
              (let* ((ids (map fvar-id seen))
                     (outer (filter-context context (lambda (v) (not (memv (fvar-id v) ids)))))
                     (goal? (hole-goal? (hole-of h)))
                     (h2 ((if goal? new-goal new-hole)
                          (pi-over seen (lift-holes (resolve (fvar-type h)) seen)) outer)))
                (if goal?
                    ;; a goal keeps its own hole and context, so wait for it
                    (hole-assign! h2 (lambda ()
                                       (let ((v (resolve h)))
                                         (and (null? (holes-in v)) (close-lam seen v)))))
                    (hole-assign! h (apply-term h2 seen)))
                (loop (cdr hs) (cons (cons h (apply-term h2 seen)) replaced))))))))
(define (replace-holes t map-)
  (if (null? map-)
      t
      (let walk ((t t))
        (cond ((not (term-open? t)) t)
              ((fvar? t) (let ((p (assq t map-))) (if p (cdr p) t)))
              (else (rebuild t 0 (lambda (part depth) (walk part))))))))

;;;; match: a use of the recursor that ignores the induction hypotheses

(define (inductive-type-of t)
  (let* ((type (whnf-r (type-of t))) (head (term-head type))
         (d (and (const? head) (environment-ref (current-env) (const-name head)))))
    (if (and d (inductive-info? (declaration-data d)))
        (values type d)
        (proof-error "not a member of an inductive type" (show-term t)
                     'of 'type (show-term type)))))

;; The constructor of d that x names, or #f: in full, or without the type's name and the dot.
;; A full name comes first, since T can have a constructor `a` beside `T.a`.
(define (constructor-named x d)
  (define (full) (string->symbol (string-append (symbol->string (declaration-name d)) "." (symbol->string x))))
  (let ((cs (inductive-constructors (declaration-data d))))
    (cond ((memq x cs) x) ((memq (full) cs) => car) (else #f))))
;; ((succ zero) ...) would fit every number but 0, with a variable called zero.
;; Who writes that means the constructor.
(define (not-a-constructor name type)
  (let* ((head (term-head (whnf-r type)))
         (d (and (const? head) (environment-ref (current-env) (const-name head)))))
    (if (and d (inductive-info? (declaration-data d)) (constructor-named name d))
        (proof-error "only a variable can stand here, not a constructor" name))
    name))
(define (clause-name clause) (if (pair? (car clause)) (caar clause) (car clause)))
(define (pattern-variables clause) (if (pair? (car clause)) (cdar clause) '()))
(define (clause-variables clause fields)
  (let ((names (pattern-variables clause)))
    (if (not (= (length names) (length fields)))
        (proof-error "wrong number of pattern variables" (car clause)))
    (let check ((ns names))
      (if (pair? ns)
          (begin (if (and (memq (car ns) (cdr ns)) (not (eq? (car ns) '_)))
                     (proof-error "this name stands in the pattern twice" (car ns)))
                 (check (cdr ns)))))
    names))
(define (clause-for cname clauses d)
  (let loop ((cs clauses))
    (cond ((null? cs) (proof-error "no clause for" cname))
          ((eq? (constructor-named (clause-name (car cs)) d) cname) (car cs))
          (else (loop (cdr cs))))))
;; A clause for no constructor of d, or a second one for the same, would never
;; be read.
(define (check-clauses clauses d)
  (for-each (lambda (c)
              (let ((pattern (car (parts c 1 'more))))
                (if (not (symbol? pattern)) (for-each a-variable (cdr (parts pattern 1 'more))))
                (a-name (clause-name c))))
            clauses)
  (let next ((cs clauses) (seen '()))
    (if (pair? cs)
        (let ((c (constructor-named (clause-name (car cs)) d)))
          (if (or (not c) (memq c seen)) (proof-error "a clause too many" (caar cs)))
          (next (cdr cs) (cons c seen))))))

(define (elab-match x clauses context expected)
  (let* ((t (elab x context #f)) (goal (or expected (type-hole context))))
    (let-values (((type d) (inductive-type-of t)))
      (check-clauses clauses d)
      (let* ((goal (resolve goal)) (t (resolve t)))
        (eliminate t type d (lambda (indices major) (generalize goal t type d indices major))
                   (type-of goal)
                   (lambda (cname) (pattern-variables (clause-for cname clauses d)))
                   (lambda (cname fields hyps result)
                     (let ((c (clause-for cname clauses d)))
                       (elaborate-in (cadr c)
                                     (append (map cons (clause-variables c fields) fields) context)
                                     result))))))))

;; goal, with t and the indices of its type replaced by new variables.
(define (generalize goal t type d indices major)
  (let* ((old (list-tail (term-args type) (inductive-nparams (declaration-data d)))))
    (let loop ((g goal) (olds (append old (list t))) (news (append indices (list major))))
      (if (null? olds)
          g
          (loop (if (and (fvar? (car olds)) (not (hole-of (car olds))))
                    (instantiate (abstract g (car olds)) (car news))
                    g)
                (cdr olds) (cdr news))))))

;; Apply d's recursor to t.  motive-body: indices, major -> type.
;; names: constructor name -> names for its fields and hypotheses.
;; branch: constructor name, fields, hypotheses, result type -> term.
(define (eliminate t type d motive-body goal-sort names branch)
  (let* ((info (declaration-data d)) (env (current-env))
         (rec (environment-ref env (inductive-recursor info)))
         (r (declaration-data rec))
         (params (list-head (term-args type) (inductive-nparams info)))
         (indices (list-tail (term-args type) (inductive-nparams info)))
         (levels (const-levels (term-head type)))
         (large? (> (length (declaration-params rec)) (length levels)))
         (s (whnf-r goal-sort))
         (rec-const (mk-const (declaration-name rec)
                              (if large? (cons (sort-level s) levels) levels)))
         (rt (let skip ((rt (type-of rec-const)) (ps params))
               (if (null? ps) rt (skip (instantiate (binder-body rt) (car ps)) (cdr ps)))))
         ;; the motive's own binders give the types of indices and major
         (motive (let open ((mt (binder-type rt)) (vars '()))
                   (if (pi? mt)
                       (let ((x (fresh-fvar (binder-name mt) (binder-type mt))))
                         (open (instantiate (binder-body mt) x) (cons x vars)))
                       (let ((vs (reverse vars)))
                         (close-lam vs (motive-body (list-head vs (- (length vs) 1))
                                                    (car vars))))))))
    (if (not (or large? (unify-level (sort-level s) level-zero)))
        (proof-error "a proof may only be taken apart to make another proof, and this is not one:"
                     (motive-body indices t)))
    (let loop ((rt (instantiate (binder-body rt) motive)) (cs (inductive-constructors info))
               (minors '()))
      (if (null? cs)
          (apply-term rec-const (append params (list motive) (reverse minors) indices (list t)))
          (let* ((cd (declaration-data (environment-ref env (car cs))))
                 (n (constructor-nfields cd)))
            (let open ((mt (binder-type rt)) (i 0) (fields '()) (hyps '()) (ns (names (car cs))))
              (let ((mt (if (or (pi? mt) (>= i n)) mt (whnf-r mt))))
                (if (and (pi? mt) (or (< i n) (hypothesis? mt motive)))
                    (let ((x (fresh-fvar (if (pair? ns)
                                             (not-a-constructor (car ns) (binder-type mt))
                                             (binder-name mt))
                                         (head-beta (binder-type mt)))))
                      (open (instantiate (binder-body mt) x) (+ i 1)
                            (if (< i n) (cons x fields) fields)
                            (if (< i n) hyps (cons x hyps))
                            (if (pair? ns) (cdr ns) '())))
                    (let* ((fields (reverse fields)) (hyps (reverse hyps))
                           (body (branch (car cs) fields hyps (head-beta mt))))
                      (loop (instantiate (binder-body rt) motive) (cdr cs)
                            (cons (close-lam (append fields hyps) body) minors)))))))))))

;; After the fields come the induction hypotheses, one for each recursive
;; field, and nothing else: their types end in the motive, not yet reduced.
(define (hypothesis? mt motive)
  (let loop ((t (binder-type mt)))
    (if (pi? t) (loop (binder-body t)) (eq? (term-head t) motive))))
(define (head-beta t)
  (cond ((pi? t)
         (mk-pi (binder-name t) (binder-type t) (head-beta (binder-body t)) (binder-info t)))
        ((lam? (term-head t)) (beta-apply (term-head t) (term-args t)))
        (else t)))
(define (list-head l n) (if (= n 0) '() (cons (car l) (list-head (cdr l) (- n 1)))))

;;;; Whole terms

;; What runs a `by` block: set by the tactic library.
(define deferred-runner (lambda (hole tactics) (proof-error "no tactics loaded")))
(define (set-deferred-runner! p) (set! deferred-runner p))
(define (run-deferred!)
  (if (pair? deferred)
      (let ((d (car (reverse deferred))))
        (set! deferred (let drop ((ds deferred))
                         (if (eq? (car ds) d) (cdr ds) (cons (car ds) (drop (cdr ds))))))
        (deferred-runner (car d) (cdr d))
        (run-deferred!))))

;; What thunk answers, once the `by` blocks that it left are done.  Those that waited
;; before go on waiting: they may be about something that is being made just now.
(define (with-own-blocks thunk)
  (let ((older deferred))
    (set! deferred '())
    (let ((t (thunk))) (run-deferred!) (set! deferred older) t)))

(define (finish t what . statement?)
  (run-deferred!)
  (if (pair? statement?) (settle-all-levels!) (guess-levels!))
  (let* ((t (resolve t)) (open (holes-in t)))
    (if (pair? open)
        (proof-error "cannot work out a part of" what
                     (map (lambda (h) (list (fvar-name h) ': (show-term (hole-type h)))) open)))
    t))
(define (elaborate x context expected)
  (finish (if expected (elaborate-in x context expected) (elab x context #f)) x))
(define (elaborate-type x context) (finish (elab-type x context) x 'statement))
