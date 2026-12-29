;;; Is every value of the type a also in the type b?
(define (fits? a b) (question (lambda () (inside? a b))))
(define (inside? a b) (and (sub a b '()) #t))

;;; Every question has an answer.  Types can be so large, or grow so much while they are looked at,
;;; that nobody would wait for the exact one.  So the steps are counted, and when there were too
;;; many, what is left to ask is answered with the careful answer: "no" here, and in `meet` and
;;; `minus` what is left of the first type stays as it is.
(define step-limit 30000)               ; two grammars with 100 kinds of nodes need 11000
(define steps #f)                       ; since the question began, or #f between two questions
(define all-steps 0)                    ; of all questions until now
(define (steps-so-far) (+ all-steps (or steps 0)))
(define (step!) (set! steps (+ steps 1)) (<= steps step-limit))
(define (in-a-question?) (and steps #t)) ; then new numbers do not last
(define (weigh x)                       ; one step for each word in x, or #f if that is too much
  (if (pair? x) (and (weigh (car x)) (weigh (cdr x))) (step!)))
;; A question can come up inside of another one, as `sub` asks what two types have in common.  Then
;; it has no steps of its own.  And what the other one takes for granted at that moment, in `asked`,
;; does not count for it.  If somebody stops the program in the middle of a question, the next one
;; must begin from nothing all the same: that is what `dynamic-wind` is for.
(define (question ask)
  (let ((number counter) (names spellings) (first? (not steps)))
    (dynamic-wind
     (lambda () #f)
     (lambda () (question-that-keeps ask))
     (lambda ()                         ; the variables that it makes end with it
       (if first? (begin (set! counter number) (set! spellings names)))))))
(define (question-that-keeps ask)       ; if the answer can mention variables that it makes
  (let ((outer asked) (first? (not steps)))
    (dynamic-wind
     (lambda () (set! asked '()) (if first? (begin (set! steps 0) (set! refused '()))))
     ask
     (lambda ()
       (set! asked outer)
       (if first? (begin (set! all-steps (steps-so-far)) (set! steps #f)))))))

;;; A named type can contain itself, so a question can come back to itself.  Then there was no
;;; reason to say no, and there will be none: the answer is yes.  `asked` has the questions that are
;;; being answered now, and those with the answer yes.  Such a yes can depend on a question around
;;; it that has no answer yet, and if that one becomes a no, it is forgotten.  `refused` has those
;;; with the answer no, as many come up again and again.
;;;
;;; Some type variables can be open: those of a procedure for all types, where one for some types is
;;; wanted.  s has (variable lowers uppers) for each, the types that have to be inside it and those
;;; that it has to be inside.  The answer is s with what this question adds, or #f for no.  What is
;;; a no with one s can be a yes with another, so both lists have (a b . s): with this s it is so.
;;; And a yes can rest on a guess while variables are open.  So nobody may ask with s = '() then,
;;; except in a new `question`: such a yes would count for ever.
(define asked '())
(define refused '())
(define (sub a b s)
  (cond ((not (and s (step!))) #f)      ; s is #f when something before was a no
        ((member a (parts b)) s)
        ((eq? b 'any) (and (one-value? a) s))
        ((open? a s) (bound a b #f s))
        ((open? b s) (bound b a #t s))
        ((tagged? a 'or) (fold (lambda (m s) (sub m b s)) s (cdr a)))
        ((tagged? b 'such)
         (let ((s (sub a (third b) s))) (and s (conditions-hold? a (second b) (fourth b)) s)))
        ((and (tagged? a 'such) (tagged? b 'nat 'byte 'num))
         (or (sub (third a) b s) (sub a (as-condition b) s)))
        ((and (tagged? a 'such) (not (tagged? b 'or 'use))) (sub (third a) b s))
        ((tagged? a 'use) (once a b s (lambda () (sub (unfold a) b s))))
        ((tagged? b 'use) (once a b s (lambda () (sub a (unfold b) s))))
        ((eq? a 'any) (once a b s (lambda () (sub (cons 'or everything) b s))))
        ((tagged? b 'or) (sub-of-union a (cdr b) s))
        (else (sub-of-one a b s))))
;; The condition for being in the type t of numbers, about x.
(define (condition-for x)
  (lambda (t) (let ((c (as-condition t))) (with-objects (list (cons (second c) x)) (fourth c)))))
;; Does the condition p hold for each x that is an a, with all that is known at the place where the
;; question came up?  During one question that is always the same, or more, see `sub-of-dependent`.
(define known-here (make-parameter #f))
(define (fits-here? a b sc) (parameterize ((known-here sc)) (fits? a b)))
(define (conditions-hold? a x p)
  (define (only? y f) (and (eq? 'ge (car f)) (equal? (list y) (map car (terms-of (second f))))))
  (define (range t)                     ; (lowest highest all?).  all?: a condition says nothing more
    (if (not (tagged? t 'such)) (append (range-of t) (list (memq (tag t) '(nat int num byte))))
        (fold (lambda (f r)
                (let* ((s (and (only? (second t) f) (second f))) (k (and s (cdar (terms-of s)))))
                  (cond ((eqv? k 1) (list (tighter max (first r) (- (constant-of s))) (second r) (third r)))
                        ((eqv? k -1) (list (first r) (tighter min (second r) (constant-of s)) (third r)))
                        (else (list (first r) (second r) #f)))))
              (range (third t)) (if (eq? 'and (car (fourth t))) (cdr (fourth t)) (list (fourth t))))))
  (define (tighter which a b) (if a (which a b) b))
  (let ((r (and (only? x p) (range a))))        ; a question about one number needs no proof
    (or (and r (let* ((k (cdar (terms-of (second p)))) (worst (if (> k 0) (first r) (second r))))
                 (and worst (<= 0 (+ (* k worst) (constant-of (second p)))))))
        (and (not (and r (third r))) (conditions-prove? a x p)))))
(define (range-of t)                    ; (lowest highest) of these numbers; #f if there is none
  (case (tag t) ((num) (list (second t) (second t))) ((nat) '(0 #f)) ((byte) '(0 255)) (else '(#f #f))))
(define (conditions-prove? a x p)
  (or (and (tagged? a 'such)            ; it says so itself
           (every? (lambda (f) (member f (all-of (fourth a)))) (all-of (with-objects (list (cons x (second a))) p))))
      (parameterize ((looks 0)) (conditions-prove-it? a x p))))
(define (all-of p) (if (eq? 'and (car p)) (cdr p) (list p)))
(define (conditions-prove-it? a x p)
  (let ((o (fresh 'x)) (sc (or (known-here) nothing-known)))
    (parameterize ((known-here #f))     ; or this proof would ask for the next one, and so on
      (let ((sc (assume (list 'is o a) sc)))
        (or (not sc) (prove (with-objects (list (cons x o)) p) sc))))))
(define (once a b s ask)                ; (ask) looks at what the types are made of
  ;; A pair type is compared with eq? and not weighed, because it is a part of a type that has been
  ;; weighed.  Otherwise a long list would be read again at each of its pairs.
  (let ((now (list a b)) (outer asked) (pair-type? (tagged? a 'pair)))
    (define (in? questions s)
      (let ((q (cons a (cons b s))))
        (if pair-type? (equal? (assq a questions) q) (member q questions))))
    (cond ((or (in? asked '()) (in? asked s)) s)
          ((or (in? refused s) (not (weigh (if pair-type? b (cons a b))))) #f)
          (else
           (set! asked (cons now asked))        ; until there is an answer it is so with any s
           (let ((answer (ask)))
             (if answer (set-cdr! (cdr now) answer)
                 (begin (set! asked outer) (set! refused (cons (cons a (cons b s)) refused))))
             answer)))))
;; Is a in one of the bs?  Open variables come last: they get only what has no other place, and
;; first comes one that has it already.  (They can stand behind a name, so all names are opened
;; before.)  And a type of pairs can be in several of the bs together, as (Pairof Boolean Any) is in
;; one with #t and one with #f.
(define (sub-of-union a bs s)
  (define (one-of bs) (any? (lambda (b) (sub a b s)) bs))
  (define (one-that-has-it bs) (any? (lambda (b) (sub a (lowers b s) s)) bs))
  (let* ((bs (append-map members bs)) (open (filter (lambda (b) (open? b s)) bs)))
    (or (one-of (filter (lambda (b) (not (open? b s))) bs))
        (one-that-has-it open)
        (one-of open)
        (and (tagged? a 'such)
             (or (sub (third a) (cons 'or bs) s)
                 (let ((ns (filter (lambda (b) (tagged? b 'nat 'byte 'num)) bs)))       ; 0 or 1
                   (and (pair? ns) (sub (third a) 'int s)
                        (conditions-hold? (third a) (second a)
                          (disj (opposite (fourth a)) (apply disj (map (condition-for (second a)) ns))))
                        s))))
        (and (tagged? a 'pair) (sub-of-several a bs s)))))
(define (sub-of-several a bs s)         ; those that have no part in it are left out
  ;; Can something be in both, or is nothing in a, and so everything of it in b?  `meet` knows more,
  ;; but it would ask with s = '(), see above.
  (define (meet? depth a b)
    (define (members-meet? a b)
      (cond ((not (step!)) #f)
            ((not (and (tagged? a 'pair) (tagged? b 'pair))) (not (apart? a b)))
            ((= depth 0) #t)
            (else (and (meet? (- depth 1) (second a) (second b))
                       (meet? (- depth 1) (third a) (third b))))))
    (let ((as (members a)) (bs (members b)))
      (or (null? as) (any? (lambda (a) (any? (lambda (b) (members-meet? a b)) bs)) as))))
  (let ((bs (filter (lambda (b) (and (tagged? b 'pair) (meet? 3 a b))) bs)))
    (and (pair? bs) (pair? (cdr bs))
         (covered (second a) (third a) (by-car bs) '() '() s))))
;; Is each pair of an a and a d in one of the pairs bs?  One that is in none of them has, for each
;; b, a car that is not in b's car or a cdr that is not in b's cdr.  Go through all the ways to say
;; which: `cars` has the cars of those bs where it is the car, and `cdrs` the cdrs of the others.
;; No way may leave a pair: every a has to be in one of `cars`, or every d in one of `cdrs`.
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
  (define (both-ways x y s) (sub y x (sub x y s)))
  (define (can-be-read x y s) (sub (seen x #t) (seen y #t) s))
  (define (can-be-written x y s) (sub (seen y #f) (seen x #f) s))
  (define (each ask as bs s)
    (if (null? as) s (each ask (cdr as) (cdr bs) (ask (car as) (car bs) s))))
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
           ((tagged? b 'both) (fold (lambda (b s) (sub a b s)) s (cdr b)))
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
         (let* ((ids (new-variables b)) (b (instance b ids)))
           ;; often the two are the same; but this could ask too much of other open variables
           (or (and (null? s) (= (length (fn-vars a)) (length ids))
                    (sub-of-procedures (instance a ids) b s))
               (sub-of-procedures a b s))))
        ((pair? (fn-vars a))
         (let* ((ids (new-variables a)) (a (instance a ids))
                (s2 (sub-of-procedures a b (append (map (lambda (v) (list v '() '())) ids) s))))
           (cond ((not s2) #f)
                 ((pair? s) s2)         ; whoever has opened the others asks once more
                 (else (sub-of-procedures (solved a s2) b '())))))
        ((or (pair? (fn-names a)) (pair? (fn-names b))) (sub-of-dependent a b s))
        (else
         (let ((s (sub (fn-result a) (fn-result b)
                       (sub-of-parameters (fn-params a) (fn-params b) (fn-rest a) (fn-rest b) s))))
           (if (and s (fn-test b))
               (sub-of-tests (fn-test a) (fn-test b) (first (fn-params b)) s)
               s)))))
;; Conditions mention the parameters.  So each argument gets a name, and is what b's callers give.
;; What is a no without knowing that can stay one, but no yes may be used where it is not known.
(define (sub-of-dependent a b s)
  (let* ((ids (map (lambda (p) (fresh 'argument)) (append (fn-params a) (fn-params b))))
         (named (lambda (f)
                  (let ((names (map cons (fn-names f) ids)))
                    (define (in t) (with-objects-in-type names t))
                    (make-fn '() (map in (fn-params f)) (in (fn-rest f)) (in (fn-result f))
                             (and (fn-test f) (map in (fn-test f)))))))
         (b (named b)) (yeses asked) (noes refused)
         (sc (fold assume (or (known-here) nothing-known)
                   (map (lambda (o t) (list 'is o t)) ids (fn-params b)))))
    (if (not sc) s                      ; nobody can call it
        (let ((answer (parameterize ((known-here sc)) (sub-of-procedures (named a) b s))))
          (set! asked yeses) (set! refused noes)
          answer))))
;; Does the procedure a take all that b lets in, whatever it gives?  What it calls its arguments with, that
;; it gives as well.
(define (takes-enough? a b sc)
  (define (each new f) (if (tagged? f 'both) (cons 'both (map new (cdr f))) (new f)))
  (define (gives-nothing f)
    (make-fn (fn-vars f) (fn-params f) (fn-rest f) none (list none 'any) (fn-names f)))
  (define (calls-with-anything f)
    (define (argument t)
      (cond ((tagged? t 'both) (cons 'both (map argument (cdr t))))
            ((and (tagged? t 'fn) (null? (fn-vars t)))
             (make-fn '() (map (lambda (p) 'any) (fn-params t)) (and (fn-rest t) 'any)
                      (fn-result t) (fn-test t) (fn-names t)))
            (else t)))
    (define (new t) (question (lambda () (changed argument t))))
    (make-fn (fn-vars f) (map new (fn-params f)) (and (fn-rest f) (new (fn-rest f)))
             (fn-result f) (fn-test f) (fn-names f)))
  (fits-here? (each gives-nothing a) (each calls-with-anything b) sc))
(define (instance f ids)                ; without its All, and with the variables ids for its own
  (substitute (map (lambda (v id) (list v 'var id)) (fn-vars f) ids)
              (cons 'fn (cons '() (cddr f)))))
(define (sub-of-parameters as bs rest-a rest-b s)
  (cond ((and (pair? as) (pair? bs))
         (sub-of-parameters (cdr as) (cdr bs) rest-a rest-b (sub (car bs) (car as) s)))
        ((pair? as) #f)
        ((pair? bs)
         (and rest-a (sub-of-parameters as (cdr bs) rest-a rest-b (sub (car bs) rest-a s))))
        ((not rest-b) s)
        (else (and rest-a (sub rest-b rest-a s)))))
;; Does each answer of the test a, that is (A A2), say what this answer of b says, that is (B B2)?
;; Both are given a t.  A yes of a means that it is an A, and then it has to be a B.  And where b's
;; no says that it is no B2, every B2 has to be an A2, because to one of those a does not say no.
(define (sub-of-tests a b t s)
  (define (both-in a b c s)             ; `meet` can be too large, and one of the two may do then
    (and s (or (sub (meet a b) c s) (sub a c s) (sub b c s))))
  (let ((a (or a (list 'any none))) (b2 (solved (second b) s)))
    (both-in t (first a) (first b) (both-in t b2 (second a) s))))

;;; Open variables.  They are found from what is asked of them.  Whoever is looking for the types of
;;; a call begins with (list (list id '() '()) ...), and asks for one argument after the other:
;;; (fit a b s) is s with what has to be so in order that a is in b, or #f if that cannot be.
(define (fit a b s) (question-that-keeps (lambda () (sub a b s))))
(define (solution t s)                  ; `solved`, or #f: it is so large that nobody would wait
  (question (lambda () (let ((t (solved t s))) (and (<= steps step-limit) t)))))
(define (uppers-of id s) (third (assv id s)))
(define (open? t s) (and (tagged? t 'var) (assv (second t) s) #t))
(define (lowers v s) (cons 'or (second (assv (second v) s))))
(define (bound v t below? s)            ; t has to be inside v, or v inside t
  (let* ((t (forgotten (second v) t below?))    ; a variable cannot mention what is younger
         (b (assv (second v) s)) (lowers (second b)) (uppers (third b)))
    (cond ((not (one-value? t)) #f)
          ((member t (if below? lowers uppers)) s)
          (below? (fold (lambda (u s) (sub t u s))
                        (cons (list (car b) (cons t lowers) uppers) s) uppers))
          (else (fold (lambda (l s) (sub l t s))
                      (cons (list (car b) lowers (cons t uppers)) s) lowers)))))
;; With the smallest type that will do in the place of each open variable.  This is a guess, and has
;; to be checked.  It may be wrong where a variable comes back to itself, for one thing.
(define (solved t s)
  (let next ((t t) (path '()))          ; path: the variables on the way here
    (define (solve v)
      (let ((t (if (or (memv v path) (not (step!))) none
                   (join* (map-in-order (lambda (t) (next t (cons v path)))
                                        (reverse (second (assv v s))))))))
        (weigh t)                       ; what is large takes long to put together
        (cons v t)))
    (substitute (map-in-order solve (filter (lambda (v) (assv v s)) (type-variables t))) t)))
