;;; Is every value of the type a also in the type b?
(define (fits? a b) (question (lambda () (inside? a b))))
(define (inside? a b) (and (sub a b '()) #t))

;;; Every question has an answer.  Types can be so large, or grow so much while they are looked at,
;;; that nobody would wait for the exact one.  So the steps are counted, and when there were too
;;; many, what is left to ask is answered with the careful answer: "no" here, and in `meet` and
;;; `minus` the larger of two types.
(define step-limit 100000)              ; two grammars with 30 kinds of nodes need 13000
(define steps #f)                       ; since the question began, or #f between two questions
(define (step!) (set! steps (+ steps 1)) (<= steps step-limit))
(define (weigh x) (if (pair? x) (and (weigh (car x)) (weigh (cdr x))) (step!)))
(define (question ask)
  (let ((outer asked) (first? (not steps)))     ; it can come up inside of another question
    (dynamic-wind (lambda () (set! asked '()) (if first? (set! steps 0)))
                  ask
                  (lambda () (set! asked outer) (if first? (set! steps #f))))))

;;; A named type can contain itself, so a question can come back to itself.  Then there was no
;;; reason to say no, and there will be none: the answer is yes.  `asked` has the questions that are
;;; being answered.
;;;
;;; Some type variables can be open: those of a procedure for all types, where one for some types is
;;; wanted.  s has (variable lowers uppers) for each, the types that have to be inside it and those
;;; that it has to be inside.  The answer is s with what this question adds, or #f for no.
(define asked '())
(define (sub a b s)
  (cond ((not (step!)) #f)
        ((or (none? a) (equal? a b)) s)
        ((eq? b 'any) (and (one-value? a) s))
        ((and (open? a s) (open? b s)) (bound a b #f s))
        ((open? b s) (bound b a #t s))
        ((and (open? a s) (not (and (tagged? b 'or) (open-in? b s)))) (bound a b #f s))
        ((tagged? a 'or) (fold (lambda (m s) (and s (sub m b s))) s (cdr a)))
        ((and (list-type? a) (list-type? b)) (sub (third a) (third b) s))
        ((tagged? a 'use) (once a b s (lambda () (sub (unfold a) b s))))
        ((tagged? b 'use) (once a b s (lambda () (sub a (unfold b) s))))
        ((and (eq? a 'any) (tagged? b 'or)) (sub (cons 'or everything) b s))
        ((tagged? b 'or) (sub-of-union a (cdr b) s))
        (else (sub-of-one a b s))))
(define (once a b s ask)                ; (ask) looks at what the types are made of
  (cond ((member (list a b) asked) s)
        ((not (weigh (list a b))) #f)
        (else
         (let ((outer asked))
           (set! asked (cons (list a b) asked))
           (let ((answer (ask))) (set! asked outer) answer)))))
(define (sub-of-union a bs s)
  (define (one-of bs) (and (pair? bs) (or (sub a (car bs) s) (one-of (cdr bs)))))
  (or (one-of (filter (lambda (b) (not (open? b s))) bs))
      (one-of (filter (lambda (b) (open? b s)) bs))
      (and (tagged? a 'pair)            ; it can also be in several of them together
           (covered (second a) (third a)
                    (filter (lambda (b) (tagged? b 'pair)) (append-map members bs)) s))))
(define (covered a d bs s)              ; is each pair of an a and a d in one of the pairs bs?
  (define (left t u) (cond ((not (eq? t 'any)) (left-of t u)) ((eq? u 'any) none) (else t)))
  (cond ((or (none? a) (none? d)) s)
        ((null? bs) #f)
        (else                           ; what is not in the first has to be in the others
         (let ((left-a (left a (second (car bs)))) (more (cdr bs)))
           (if (equal? left-a a) (covered a d more s)
               (let ((s (covered left-a d more s)))
                 (and s (or (sub d (third (car bs)) s)
                            (covered a (left d (third (car bs))) more s)))))))))
(define (sub-of-one a b s)
  (define (both-ways x y s) (let ((s (sub x y s))) (and s (sub y x s))))
  (define (can-be-read x y s) (sub (seen x #t) (seen y #t) s))
  (define (can-be-written x y s) (sub (seen y #f) (seen x #f) s))
  (define (each ask as bs s)
    (if (or (not s) (null? as)) s (each ask (cdr as) (cdr bs) (ask (car as) (car bs) s))))
  (define (same-name?) (and (tagged? b (tag a)) (eqv? (second a) (second b))))
  (case (tag a)
    ((num nat byte) (and (number-inside? a b) s))
    ((sym) (and (eq? b 'symbol) s))
    ((text) (and (eq? b 'string) s))
    ((pair) (and (tagged? b 'pair) (each sub (cdr a) (cdr b) s)))
    ((many) (and (tagged? b 'many) (= (length a) (length b)) (each sub (cdr a) (cdr b) s)))
    ;; what can be written to has to be the same both ways; but nobody writes to an empty vector
    ((vec) (cond ((eq? b 'vector) s)
                 ((not (tagged? b 'vec)) #f)
                 ((none? (second a)) s)
                 (else (both-ways (second a) (second b) s))))
    ((own) (and (same-name?)
                (each (if (eq? (second a) 'Promiseof) can-be-read       ; a promise never changes
                          (lambda (x y s) (if (equal? y unknown) s (both-ways x y s))))
                      (cddr a) (cddr b) s)))
    ((rec) (cond ((eq? b 'record) s)
                 ((not (same-name?)) #f)
                 (else                  ; what counts is what the fields hold
                  (once a b s
                    (lambda ()
                      (define (changing ts)
                        (map (lambda (t changes?) (if changes? t none)) ts
                             (record-changes (second a))))
                      (let ((as (field-types a)) (bs (field-types b)))
                        (each can-be-written (changing as) (changing bs)
                              (each can-be-read as bs s))))))))
    ((fn both param)
     (cond ((eq? b 'procedure) s)
           ((and (tagged? a 'param) (tagged? b 'param)) (both-ways (second a) (second b) s))
           ((tagged? b 'both) (fold (lambda (b s) (and s (sub a b s))) s (cdr b)))
           ((not (tagged? b 'fn)) #f)
           ((tagged? a 'both) (any? (lambda (a) (sub a b s)) (cdr a)))
           ((tagged? a 'param) (sub (make-fn '() '() #f (second a) #f) b s))
           (else (sub-of-procedures a b s))))
    (else #f)))

;;; Procedures.  What b's callers give must be good enough for a, and what a gives must be good
;;; enough for them: so the parameters are compared the other way round.
(define (sub-of-procedures a b s)
  (cond ((pair? (fn-vars b))            ; it has to be good for any types
         (sub-of-procedures
           a (instance b (map (lambda (v) (list 'var (fresh (spelling v)))) (fn-vars b))) s))
        ((pair? (fn-vars a)) (sub-of-instance a b s))
        (else
         (let* ((s (sub-of-parameters (fn-params a) (fn-params b) (fn-rest a) (fn-rest b) s))
                (s (and s (sub (fn-result a) (fn-result b) s))))
           (if (and s (fn-test b))
               (sub-of-tests (fn-test a) (fn-test b) (first (fn-params b)) s)
               s)))))
(define (sub-of-parameters as bs rest-a rest-b s)
  (cond ((not s) #f)
        ((and (pair? as) (pair? bs))
         (sub-of-parameters (cdr as) (cdr bs) rest-a rest-b (sub (car bs) (car as) s)))
        ((pair? as) #f)
        ((pair? bs)
         (and rest-a (sub-of-parameters as (cdr bs) rest-a rest-b (sub (car bs) rest-a s))))
        ((not rest-b) s)
        (else (and rest-a (sub rest-b rest-a s)))))
;; Does each answer of the test a say what this answer of b says?  t is what both are given.  A yes
;; of a means that it is an A, and then it has to be a B.  And where b's no says that it is no B2,
;; every B2 has to be an A2, because to one of those a does not say no.
(define (sub-of-tests a b t s)
  (let ((a (or a (list 'any none))) (b2 (substitute (solution s) (second b))))
    (and (fits? (meet t b2) (second a)) (sub (meet t (first a)) (first b) s))))
(define (instance f types)              ; a procedure type for all types, for these types
  (substitute (map cons (fn-vars f) types) (cons 'fn (cons '() (cddr f)))))
(define (sub-of-instance a b s)         ; what the variables stand for is a guess, and is checked
  (let* ((new (map (lambda (v) (list (fresh (spelling v)) '() '())) (fn-vars a)))
         (with (lambda (types s) (sub-of-procedures (instance a types) b s)))
         (s2 (with (map (lambda (o) (list 'var (car o))) new) (append new s))))
    ;; For example `car` where (-> B C) is wanted, and B is not known yet.  Then B is a pair, and
    ;; nobody knows of what.  So nothing is learned now, and whoever has opened B asks again.
    (define (waits? o)
      (and (equal? (cdr (assv (car o) s2)) '(() ()))
           (any? (lambda (b) (and (assv (car b) s) (memv (car o) (type-variables (third b))))) s2)))
    (cond ((not s2) #f)
          ((any? waits? new) s)
          (else (with (map cdr (solution (map (lambda (o) (assv (car o) s2)) new))) s)))))

;;; Open variables.  They are found from what is asked of them.
(define (open? t s) (and (tagged? t 'var) (assv (second t) s) #t))
(define (open-in? t s) (and (pair? s) (any? (lambda (v) (assv v s)) (type-variables t))))
(define (bound v t below? s)            ; t has to be inside v, or v inside t
  (let* ((b (assv (second v) s)) (lowers (second b)) (uppers (third b)))
    (define (too-young? w) (and (> w (second v)) (not (assv w s))))     ; it begins further inside
    (cond ((or (not (one-value? t)) (equal? t unknown) (any? too-young? (type-variables t))) #f)
          ((member t (if below? lowers uppers)) s)
          (else
           (let ((s (cons (if below? (list (car b) (cons t lowers) uppers)
                              (list (car b) lowers (cons t uppers)))
                          (filter (lambda (c) (not (eq? c b))) s))))
             (if below?
                 (fold (lambda (u s) (and s (sub t u s))) s uppers)
                 (fold (lambda (l s) (and s (sub l t s))) s lowers)))))))
;; For each the smallest type that will do.  This is a guess: where a variable comes back to itself,
;; for one thing, it is wrong.
(define (solution s)
  (define (solve v path)                ; path: the variables on the way here
    (let ((b (assv v s)))
      (define (types ts) (map (lambda (t) (solved t (cons v path))) ts))
      (cond ((memv v path) none)
            ((pair? (second b)) (join* (types (reverse (second b)))))
            ((pair? (third b)) (smallest (types (third b))))
            (else none))))
  (define (solved t path)
    (if (open-in? t s) (substitute (map (lambda (b) (cons (car b) (solve (car b) path))) s) t) t))
  (map (lambda (b) (cons (car b) (solve (car b) '()))) s))
(define (smallest ts)                   ; one that is inside all of them, if I find one
  (if (null? (cdr ts)) (car ts)
      (or (find? (lambda (t) (every? (lambda (u) (fits? t u)) ts))
                 (append ts (list (fold meet 'any ts))))
          (car ts))))
