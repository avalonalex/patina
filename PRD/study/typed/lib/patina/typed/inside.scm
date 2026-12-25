;;; Is every value of the type a also in the type b?  Asked in a scope, because types mention
;;; objects; o is an object for the value, or #f.  Some type variables may be open: those of a
;;; polymorphic procedure that is being called.  The list s has (variable lowers uppers) for each,
;;; the types that must be inside it and those it must be inside.  The answer is the list s with
;;; what this question adds, or #f for no.  A named type can contain itself, so a question can come
;;; back to itself.  Then there was no reason to say no, and there will be none: the answer is yes.
;;; `asked` has the questions that are being answered.  But a question about one object may have
;;; been answered with what is known of that object.  If the same types come back with another one,
;;; the question is asked once more for a value of which nothing is known.  And where another
;;; question comes up on the way, about a condition or a text, those that are open say nothing
;;; about it: `ask` is for such a question.
(define asked '())
(define give-up #f)                     ; says no to the question that was asked first
;; a type like (define-type (T A) (U Null (Pairof A (T (Listof A))))) is another type at each step
(define nesting-limit 60)
;; and one that takes a number can lead from question to question, each about another number
(define waiting 0)                      ; how many wait for the answer to another one; mostly 0 or 1
(define waiting-limit 3)
(define (ask a b sc o) (separately (lambda () (sub a b sc '() o))))
(define (separately thunk)
  (if (null? asked) (thunk)
      (let ((outer asked) (up give-up))
        (set! asked '()) (set! waiting (+ waiting 1))
        (let ((x (if (< waiting waiting-limit) (thunk) (begin (work!) #f))))
          (set! asked outer) (set! give-up up) (set! waiting (- waiting 1))
          x))))
(define (sub a b sc s o)
  (work!)
  (cond ((or (none? a) (equal? a b)) s)
        ((eq? b 'any) (and (one-value? a) s))
        ((and (open? a s) (open? b s)) (bound a b #f sc s))
        ((open? b s) (bound b a #t sc s))
        ((and (open? a s) (not (and (tagged? b 'or) (open-in? b s)))) (bound a b #f sc s))
        ((tagged? a 'or) (fold (lambda (m s) (and s (sub m b sc s o))) s (cdr a)))
        ((or (and (number-with-condition? a) (no-number? b))    ; often asked, and easy
             (and (no-number? a) (number-with-condition? b)))
         #f)
        ((tagged? a 'such)
         (let* ((x (or o (fresh (spelling (such-name a))))) (inner (assume (list 'is x a) sc)))
           (cond ((not inner) s) ((sub (such-type a) b inner s x))
                 ((and (list-type? (such-type a)) (not-empty? x inner))
                  (sub (minus (such-type a) 'null) b inner s x))
                 ;; perhaps the condition cannot be here, for what is known of other values
                 (else (and (pair? (scope-sums sc)) (impossible? inner sc 1 4) s)))))
        ((tagged? b 'such)
         (let* ((x (or o (fresh (spelling (such-name b)))))
                (sc (if o sc (assume (list 'is x a) sc))) (s (sub a (such-type b) sc s x)))
           (and s (prove (such-fact-of b x) sc) s)))
        ((and (list-type? a) (list-type? b)) (sub (third a) (third b) sc s #f))
        ((same-numbers a b sc) => (lambda (b) (sub a b sc s o)))
        ((tagged? a 'use) (once a b o s (lambda (a b o) (sub (unfold a) b sc s o))))
        ((tagged? b 'use) (once a b o s (lambda (a b o) (sub a (unfold b) sc s o))))
        ((tagged? b 'or) (sub-of-union a (cdr b) sc s o))
        ;; it was known to be a b before a test told more
        ((and o (tagged? b 'var 'own) (member (cons o b) (scope-types sc))) s)
        ((eq? a 'any) #f)
        (else (sub-of-one a b sc s o))))
(define (not-empty? o sc) (prove (less (constant 0) (part-of 'length o)) sc))     ; a list
(define (number-with-condition? t) (and (tagged? t 'such) (eq? (such-type t) 'int)))
(define (no-number? t) (tagged? t 'pair 'vec 'rec 'sym 'text 'fn 'both 'param))
(define (once a b o s ask)              ; (ask a b o) looks at what the types are made of
  (define pattern (let ((p (numbers-in (list a b)))) (and (pair? (cdr p)) (car p))))
  (define (same-types? q) (and (equal? a (first (car q))) (equal? b (second (car q)))))
  (define (same-pattern? q) (equal? pattern (second q)))
  (more-work! (length asked))           ; it is compared with all of them
  (cond ((assoc (list a b o) asked) s)
        ((and pattern (any? (lambda (q) (and (third q) (same-pattern? q))) asked)) s)
        ((null? asked)
         (call-with-current-continuation
          (lambda (k)
            (set! give-up (lambda () (set! asked '()) (k #f))) (ask-once a b o pattern #f ask))))
        ((> (length asked) nesting-limit) (give-up))
        ((and o (any? same-types? asked)) (once a b #f s ask))
        ((and pattern (tagged? a 'use) (any? same-pattern? asked))
         (let* ((new (any-numbers a b)) (ts (car new))
                (answer (ask-once (first ts) (second ts) #f pattern #t ask)))
           (and answer (not (holds-one? answer (map cdr (cdr new)))) answer)))
        ((and pattern (> (length (filter same-pattern? asked)) 2)) #f)
        (else (ask-once a b o pattern #f ask))))
(define (ask-once a b o pattern any-numbers? ask)
  (let ((outer asked))
    (set! asked (cons (list (list a b o) pattern any-numbers?) asked))
    (let ((answer (ask a b o))) (set! asked outer) answer)))
;; A type that takes a number can ask about itself with another one at each step: every (Vec A n) is
;; a list if every (Vec A (- n 1)) is one, and so on without end.  So the second time the question
;; is asked for numbers of which nothing is known, but how far they are from each other.  If it
;; comes back from there, there was no reason to say no, whatever the numbers.
(define (for-any-numbers ts new-one)    ; (ts . ((sum . number) ...)): what stands for what
  (define new '())
  (define (other s)                     ; s: a sum
    (let ((n (find? (lambda (n) (null? (terms-of (difference s (car n))))) new)))
      (if (not n) (set! new (cons (cons s (new-one (length new))) new)))
      (let ((n (or n (car new)))) (plus (->sum (cdr n)) (difference s (car n))))))
  (let ((ts (map (lambda (t) (with-numbers t other)) ts))) (cons ts new)))
(define (numbers-in ts) (for-any-numbers ts (lambda (i) (list 'number i))))
(define (any-numbers . ts) (for-any-numbers ts (lambda (i) (fresh 'n))))
(define (which-numbers t) (third (definition (second t))))
(define (with-numbers t change)         ; t, with other numbers for the types in it that take some
  (define (go t)
    (case (tag t)
      ((use) (cons 'use (cons (second t) (map (lambda (x number?) (if number? (change x) (go x)))
                                              (cddr t) (which-numbers t)))))
      ((pair or) (cons (car t) (map go (cdr t))))
      (else t)))
  (go t))
(define (same-numbers a b sc)           ; b with the numbers of a, if they are the same all the same
  (and (tagged? a 'use 'own) (tagged? b (car a)) (eqv? (second a) (second b))
       (let ((new (cons (car b) (cons (second b) (map (lambda (x y) (if (sum? x) x y))
                                                      (cddr a) (cddr b))))))
         (and (not (equal? new b))
              (every? (lambda (x y) (or (equal? x y) (prove (same x y) sc))) (cddr new) (cddr b))
              new))))
(define (holds-one? x ids)
  (if (pair? x) (or (holds-one? (car x) ids) (holds-one? (cdr x) ids)) (memv x ids)))
(define (sub-of-union a bs sc s o)
  (define (one-of bs) (and (pair? bs) (or (sub a (car bs) sc s o) (one-of (cdr bs)))))
  (or (one-of (filter (lambda (b) (not (open? b s))) bs))
      (one-of (filter (lambda (b) (open? b s)) bs))
      (and (tagged? a 'pair)            ; a pair of a union is a union of pairs
           (let ((cars (taken-apart (second a))) (cdrs (taken-apart (third a))))
             (and (or (pair? (cdr cars)) (pair? (cdr cdrs)))
                  (fold (lambda (p s) (and s (sub-of-union p bs sc s o))) s
                    (append-map (lambda (x) (map (lambda (y) (list 'pair x y)) cdrs)) cars)))))))
(define (taken-apart t)
  (let ((ms (if (tagged? t 'or 'use) (members t) '()))) (if (null? ms) (list t) ms)))
;; Of the texts of a case-lambda the first one runs that takes this number of arguments.  So a
;; procedure type for any number of them is one question for each number, up to where the rest go
;; the same way: ((text . type) ...), where the text is #f if none takes so many.
(define (by-number texts b)
  (define (fixed t) (length (flatten (text-formals (text-of t)))))
  (define most (apply max (map fixed texts)))
  (define (with params rest) (make-fn (fn-vars b) params rest (fn-result b) (fn-test b)))
  (let next ((params (fn-params b)))
    (let ((n (length params)))
      (define (pair rest) (cons (find? (lambda (t) (takes? t n)) texts) (with params rest)))
      (cond ((not (fn-rest b)) (list (pair #f)))
            ((> n most) (list (pair (fn-rest b))))
            (else (cons (pair #f)
                        (next (append params (list (list (fresh 'more) (fn-rest b)))))))))))
(define (sub-of-one a b sc s o)
  (define (both-ways x y s) (let ((s (sub x y sc s #f))) (and s (sub y x sc s #f))))
  (define (all-ways as bs s)
    (cond ((or (null? as) (not s)) s)
          ((equal? (car bs) unknown) (all-ways (cdr as) (cdr bs) s))
          (else (all-ways (cdr as) (cdr bs) (both-ways (car as) (car bs) s)))))
  (define (part which) (and o (not (sum? o)) (part-of which o)))
  (case (tag a)
    ((sym) (and (eq? b 'symbol) s))
    ((text) (and (eq? b 'string) s))
    ((pair) (and (tagged? b 'pair)
                 (let ((s (sub (second a) (second b) sc s (part 'car))))
                   (and s (sub (third a) (third b) sc s (part 'cdr))))))
    ((vec) (if (eq? b 'vector) s (and (tagged? b 'vec) (both-ways (second a) (second b) s))))
    ((own) (and (tagged? b 'own) (eqv? (second a) (second b))
                ;; a promise never changes
                (if (eq? (second a) 'Promiseof)
                    (sub (seen (third a) #t) (seen (third b) #t) sc s #f)
                    (all-ways (cddr a) (cddr b) s))))
    ((many) (and (tagged? b 'many) (= (length a) (length b))
                 (fold (lambda (x y o s) (and s (sub x y sc s o))) s (cdr a) (cdr b)
                       (if (tagged? o 'values) (cdr o) (map (lambda (x) #f) (cdr a))))))
    ((rec) (cond ((eq? b 'record) s)
                 ((not (and (tagged? b 'rec) (eqv? (second a) (second b)))) #f)
                 (else                  ; what counts is what the fields hold
                  (once a b #f s
                        (lambda (a b o)
                          (define (larger x y s) (and s (sub (seen x #t) (seen y #t) sc s #f)))
                          (define (as-tested tested? x y s)      ; by a condition on the fields
                            (cond ((or (not s) (not tested?) (equal? y unknown)) s)
                                  (else (and (not (equal? x unknown)) (both-ways x y s)))))
                          (fold (lambda (xs ys s) (fold larger s xs ys))
                                (fold (lambda (changes? x y s)
                                        (let ((s (larger x y s)))
                                          (if changes?
                                              (and s (sub (seen y #f) (seen x #f) sc s #f)) s)))
                                  (fold as-tested s (record-tested (second a)) (cddr a) (cddr b))
                                  (record-changes (second a)) (field-types a)
                                  (field-types b))
                                (ways-to-make a) (ways-to-make b)))))))
    ((fn both lam rule param escape)
     (cond ((eq? b 'procedure) s)
           ((and (tagged? a 'param) (tagged? b 'param)) (both-ways (second a) (second b) s))
           ((tagged? b 'both) (fold (lambda (b s) (and s (sub a b sc s #f))) s (cdr b)))
           ((not (tagged? b 'fn)) #f)
           (else
            (case (car a)
              ((both)
               (if (text-type? a)
                   (fold (lambda (p s) (and s (car p) (sub (car p) (cdr p) sc s #f))) s
                         (by-number (cdr a) b))
                   (any? (lambda (a) (sub a b sc s #f)) (cdr a))))
              ((rule)
               (or (sub (third a) b sc s #f)
                   (and (not (fn-rest b))
                        (attempt (lambda () (text-has-type (written-out a b) b sc s))))))
              ((param) (sub (make-fn '() '() #f (second a) #f) b sc s #f))
              ((escape)
               (and (= 1 (length (fn-params b))) (not (fn-rest b))
                    (let ((given (second (car (fn-params b)))) (c (second a)))
                      (if (cell-fixed? c) (sub given (cell-type c) sc s #f)
                          (begin (escape-with a (list (value given))
                                              (if (pair? places) (car places) 'program) sc)
                            s)))))
              ((lam) (separately (lambda () (text-has-type a b sc s))))
              (else (sub-of-procedures a b sc s))))))
    (else #f)))

;;; Procedures.  What b's callers give must be good enough for a, and what a gives must be good
;;; enough for them: so the parameters are compared the other way round.
(define (sub-of-procedures a b sc s)
  (cond ((pair? (fn-vars b)) (sub-of-procedures a (with-fixed-variables b) sc s))
        ((pair? (fn-vars a))            ; what they stand for is a guess, and then it is checked
         (let* ((opened (map (lambda (v) (list (fresh (spelling v)) '() '())) (fn-vars a)))
                (with (lambda (types s) (sub-of-procedures (instance a types) b sc s)))
                (s2 (with (map (lambda (o) (list 'var (car o))) opened) (append opened s))))
           ;; For example `car` where (-> B C) is wanted, and B is not known yet.  Then B is a pair,
           ;; and nobody knows of what.  So nothing is learned now; later there can be more.
           (define (unknown-yet? o) (equal? (cdr (assv (car o) s2)) '(() ())))
           (define (waits-for-it? o)
             (any? (lambda (b)
                     (and (assv (car b) s) (any? (lambda (t) (mentions? (car o) t)) (third b))))
                   s2))
           (cond ((not s2) #f)
                 ((any? (lambda (o) (and (unknown-yet? o) (waits-for-it? o))) opened) s)
                 (else
                  (with (map cdr (solution (map (lambda (o) (assv (car o) s2)) opened) sc)) s)))))
        (else
         (let loop ((as (fn-params a)) (bs (fn-params b)) (sc sc) (s s) (na '()) (nb '()))
           (define (next name ta tb as bs)  ; one more argument: x, for both
             (let* ((x (fresh name)) (sc (assume (list 'is x (substitute nb (second tb))) sc)))
               (if (not sc) s
                   (let ((s (sub (substitute nb (second tb)) (substitute na (second ta)) sc s x)))
                     (and s (loop as bs sc s (cons (cons (first ta) x) na)
                                  (cons (cons (first tb) x) nb)))))))
           (cond ((and (pair? as) (pair? bs))
                  (next (spelling (first (car as))) (car as) (car bs) (cdr as) (cdr bs)))
                 ((pair? as) #f)
                 ((pair? bs)
                  (and (fn-rest a) (next 'argument (list 0 (fn-rest a)) (car bs) '() (cdr bs))))
                 (else
                  (let* ((s (cond ((not (fn-rest b)) s)
                                  ((not (fn-rest a)) #f)
                                  (else (sub (fn-rest b) (fn-rest a) sc s #f))))
                         (s (and s (sub (substitute na (fn-result a)) (substitute nb (fn-result b))
                                        sc s #f))))
                    (define (named names test)
                      (map (lambda (f) (substitute-in-fact names f)) test))
                    (if (not (and s (fn-test b))) s
                        (inside-tests (named na (or (fn-test a) (list yes yes)))
                                      (named nb (fn-test b)) sc s)))))))))
;; Does each answer of the test a say what this answer of b says?  If b says it with an open
;; variable, as (-> A Any : B) does, then a yes of a tells what the variable has to hold.
(define (inside-tests as bs sc s)
  (define (one f sc s)
    (or (and (eq? (car f) 'is) (open-in? (third f) s)
             (sub (type-in-cases (second f) sc 3) (third f) sc s (second f)))
        (and (prove (substitute-in-fact (solution s sc) f) sc) s)))
  (fold (lambda (a b s)
          (let ((sc (assume a sc)))     ; #f: it never gives this answer
            (if (not (and s sc)) s
                (fold (lambda (f s) (and s (one f sc s))) s (parts-of 'and b)))))
        s as bs))
(define (instance f types)              ; a polymorphic procedure type, for these types
  (substitute (map cons (fn-vars f) types) (cons 'fn (cons '() (cddr f)))))
(define (with-fixed-variables f)
  (instance f (map (lambda (v) (list 'var (fresh (spelling v)))) (fn-vars f))))

;;; Open variables.  They are found from what is asked of them.
(define (open? t s) (and (tagged? t 'var) (assv (second t) s) #t))
(define (open-in? t s)
  (and (pair? s) (any? (lambda (v) (assv v s)) (type-variables t)) #t))

(define (given-in t)                    ; those in what the procedures in it are given
  (cond ((or (not (pair? t)) (memq (car t) '(sym text lam quote))) '())
        ((eq? (car t) 'fn)
         (append (type-variables (cons (fn-rest t) (map second (fn-params t))))
                 (given-in (fn-result t))))
        (else (append (given-in (car t)) (given-in (cdr t))))))
(define (tested-in t)                   ; those in what the tests in it find out
  (cond ((or (not (pair? t)) (memq (car t) '(sym text lam quote))) '())
        ((and (eq? (car t) 'fn) (fn-test t))
         (append (type-variables (fn-test t)) (tested-in (cddr t))))
        (else (append (tested-in (car t)) (tested-in (cdr t))))))
(define (written-in t)                  ; those that stand where the program can write later
  (define (walk t follow?)
    (cond ((or (not (pair? t)) (memq (car t) '(sym text lam quote fn both))) '())
          ((or (tagged? t 'vec 'param) (and (tagged? t 'own) (not (eq? (second t) 'Promiseof)))
               (and (tagged? t 'rec) (or (pair? (ways-to-make t))
                                         (any? (lambda (c) c) (record-changes (second t))))))
           (type-variables t))
          ((and (tagged? t 'use) (not (list-type? t))) (if follow? (walk (unfold t) #f) '()))
          (else (append (walk (car t) follow?) (walk (cdr t) follow?)))))
  (walk t #t))
(define (bound v t below? sc s)      ; one more type that must be inside v, or that v must be inside
  (let* ((b (assv (second v) s)) (lowers (second b)) (uppers (third b))
         (closed (and (one-value? t) (close-in t (second v) (map car s))))
         (t (cond (below? closed) ((equal? t closed) t) (else #f))))
    (cond ((or (not t) (equal? t unknown)) #f)
          ((member t (if below? lowers uppers)) s)
          (else
           (let ((s (cons (if below? (list (car b) (cons t lowers) uppers)
                              (list (car b) lowers (cons t uppers)))
                          (filter (lambda (c) (not (eq? c b))) s))))
             (if below?
                 (fold (lambda (u s) (and s (sub t u sc s #f))) s uppers)
                 (fold (lambda (l s) (and s (sub l t sc s #f))) s lowers)))))))
;; For each the smallest type that will do.  This is a guess: where a variable comes back to itself,
;; for one thing, it is wrong.  So whoever uses it checks it.
(define (solution s sc)
  (define (solve v path)                ; path: the variables on the way here
    (let ((b (assv v s)))
      (define (types ts) (map (lambda (t) (solved t (cons v path))) ts))
      (cond ((memv v path) none)
            ((pair? (second b)) (join* (types (reverse (second b)))))
            ((pair? (third b)) (smallest (types (third b)) sc))
            (else none))))
  (define (solved t path)
    (if (open-in? t s) (substitute (map (lambda (b) (cons (car b) (solve (car b) path))) s) t) t))
  (map (lambda (b) (cons (car b) (solve (car b) '()))) s))
(define (smallest ts sc)                ; one that is inside all of them, if I find one
  (if (null? (cdr ts)) (car ts)
      (or (find? (lambda (t) (every? (lambda (u) (sub t u sc '() #f)) ts))
                 (append ts (list (fold meet 'any ts))))
          (car ts))))
(define (same-type? a b sc) (and (sub a b sc '() #f) (sub b a sc '() #f) #t))
