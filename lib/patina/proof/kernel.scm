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
