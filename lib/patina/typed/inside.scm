;;; Is every value of the type a also in the type b?
(define (fits? a b) (question (lambda () (inside? a b))))
(define (inside? a b) (and (sub a b '()) #t))

;;; Every question has an answer.  Types can be so large, or grow so much while they are looked at,
;;; that nobody would wait for the exact one.  So the steps are counted, and when there were too
;;; many, what is left to ask is answered with the careful answer: "no" here, and in `meet` and
;;; `minus` the larger of two types.
(define step-limit 30000)               ; two grammars with 100 kinds of nodes need 19000
(define steps #f)                       ; since the question began, or #f between two questions
(define (step!) (set! steps (+ steps 1)) (<= steps step-limit))
(define (weigh x) (if (pair? x) (and (weigh (car x)) (weigh (cdr x))) (step!)))
(define (question ask)
  (let ((outer asked) (first? (not steps))      ; it can come up inside of another question
        (number counter) (names spellings))     ; the variables that it makes end with it
    (dynamic-wind
     (lambda () (set! asked '()) (if first? (begin (set! steps 0) (set! refused '()))))
     ask
     (lambda ()
       (set! asked outer)
       (if first? (begin (set! steps #f) (set! counter number) (set! spellings names)))))))

;;; A named type can contain itself, so a question can come back to itself.  Then there was no
;;; reason to say no, and there will be none: the answer is yes.  `asked` has the questions that are
;;; being answered.  And `refused` has those with the answer no, as many come up again and again.
;;;
;;; Some type variables can be open: those of a procedure for all types, where one for some types is
;;; wanted.  s has (variable lowers uppers) for each, the types that have to be inside it and those
;;; that it has to be inside.  The answer is s with what this question adds, or #f for no.
(define asked '())
(define refused '())
(define (sub a b s)
  (cond ((not (step!)) #f)
        ((member a (parts b)) s)
        ((eq? b 'any) (and (one-value? a) s))
        ((open? a s) (bound a b #f s))
        ((open? b s) (bound b a #t s))
        ((tagged? a 'or) (fold (lambda (m s) (and s (sub m b s))) s (cdr a)))
        ((tagged? a 'use) (once a b s (lambda () (sub (unfold a) b s))))
        ((tagged? b 'use) (once a b s (lambda () (sub a (unfold b) s))))
        ((eq? a 'any) (once a b s (lambda () (sub (cons 'or everything) b s))))
        ((tagged? b 'or) (sub-of-union a (cdr b) s))
        (else (sub-of-one a b s))))
(define (once a b s ask)                ; (ask) looks at what the types are made of
  (let ((q (list a b)) (outer asked))
    (cond ((member q asked) s)
          ((or (member q refused) (not (weigh q))) #f)
          (else
           (set! asked (cons q asked))
           (let ((answer (ask)))
             (set! asked outer)
             (if (not (or answer (pair? s))) (set! refused (cons q refused)))
             answer)))))
;; Is a in one of the bs?  Open variables come last: they get only what has no other place.  And a
;; type of pairs can be in several of them together, as (Pairof Boolean Any) is in one with #t and
;; one with #f.
(define (sub-of-union a bs s)
  (define (one-of bs) (and (pair? bs) (or (sub a (car bs) s) (one-of (cdr bs)))))
  (define (meets? a b) (not (none? (meet-to 2 a b))))
  (let ((bs (append-map members bs)))
    (or (one-of (filter (lambda (b) (not (open? b s))) bs))
        (one-of (filter (lambda (b) (open? b s)) bs))
        (and (tagged? a 'pair)
             (let ((bs (filter (lambda (b) (and (tagged? b 'pair) (meets? (second a) (second b))
                                                (meets? (third a) (third b))))
                               bs)))
               (and (pair? bs) (pair? (cdr bs))
                    (covered (second a) (third a) (by-car bs) '() '() s)))))))
;; Is each pair of an a and a d in one of the pairs bs?  A pair that is in none of them has for each
;; b a car that is not in b's, or a cdr that is not in b's.  So all ways to say which of the two are
;; tried, and none may leave such a pair: each a has to be in one of `cars`, those where it is the
;; car, or each d in one of `cdrs`.
(define (covered a d bs cars cdrs s)
  (and (pair? bs)
       (let* ((cars2 (cons (second (car bs)) cars)) (cdrs2 (cons (third (car bs)) cdrs))
              (s (or (sub a (cons 'or cars2) s) (covered a d (cdr bs) cars2 cdrs s))))
         (and s (or (sub d (cons 'or cdrs2) s) (covered a d (cdr bs) cars cdrs2 s))))))
(define (by-car bs)                     ; one for all with the same car, as each b doubles the ways
  (define (same? b) (and (step!) (equal? (second b) (second (car bs)))))
  (if (null? bs) '()
      (cons (list 'pair (second (car bs))
                  (cons 'or (map third (filter same? bs))))
            (by-car (filter (lambda (b) (not (same? b))) (cdr bs))))))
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
    ((own) (cond ((not (same-name?)) #f)
                 ((null? (cddr b)) s)
                 ((eq? (second a) 'Promiseof)   ; what is in a promise never changes
                  (sub (if (null? (cddr a)) 'any (third a)) (third b) s))
                 (else (and (pair? (cddr a)) (each both-ways (cddr a) (cddr b) s)))))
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
  (define (new-variables f) (map (lambda (v) (fresh (spelling v))) (fn-vars f)))
  (cond ((pair? (fn-vars b))            ; it has to be good for any types
         (sub-of-procedures a (instance b (new-variables b)) s))
        ((pair? (fn-vars a))
         (let* ((ids (new-variables a)) (a (instance a ids))
                (s2 (sub-of-procedures a b (append (map (lambda (v) (list v '() '())) ids) s))))
           (cond ((not s2) #f)
                 ((pair? s) s2)         ; whoever has opened the others asks once more
                 (else (sub-of-procedures (solved a s2) b '())))))
        (else
         (let* ((s (sub-of-parameters (fn-params a) (fn-params b) (fn-rest a) (fn-rest b) s))
                (s (and s (sub (fn-result a) (fn-result b) s))))
           (if (and s (fn-test b))
               (sub-of-tests (fn-test a) (fn-test b) (first (fn-params b)) s)
               s)))))
(define (instance f ids)                ; without an All, for the types with these numbers
  (substitute (map (lambda (v id) (list v 'var id)) (fn-vars f) ids)
              (cons 'fn (cons '() (cddr f)))))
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
  (let ((a (or a (list 'any none))) (b2 (solved (second b) s)))
    (and (fits? (meet t b2) (second a)) (sub (meet t (first a)) (first b) s))))

;;; Open variables.  They are found from what is asked of them.
(define (open? t s) (and (tagged? t 'var) (assv (second t) s) #t))
(define (bound v t below? s)            ; t has to be inside v, or v inside t
  (let* ((b (assv (second v) s)) (lowers (second b)) (uppers (third b)))
    (cond ((not (one-value? t)) #f)
          ((member t (if below? lowers uppers)) s)
          (below? (fold (lambda (u s) (and s (sub t u s)))
                        (cons (list (car b) (cons t lowers) uppers) s) uppers))
          (else (fold (lambda (l s) (and s (sub l t s)))
                      (cons (list (car b) lowers (cons t uppers)) s) lowers)))))
;; With the smallest type that will do in the place of each open variable.  This is a guess, and has
;; to be checked: where a variable comes back to itself, for one thing, it is wrong.
(define (solved t s)
  (let next ((t t) (path '()))          ; path: the variables on the way here
    (define (solve v)
      (cons v (if (or (memv v path) (not (step!))) none
                  (join* (map (lambda (t) (next t (cons v path)))
                              (second (assv v s)))))))
    (substitute (map solve (filter (lambda (v) (assv v s)) (type-variables t))) t)))
