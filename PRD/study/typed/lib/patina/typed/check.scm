;;; Complaints.  places are the expressions that are being looked at, each inside the next one;
;;; readings are the calls whose procedures are being read, the innermost first.
(define-record-type complaint
  (make-complaint places readings expression lines) complaint?
  (places complaint-places) (readings complaint-readings) (expression complaint-expression)
  (lines complaint-lines))
(define (complaint-place c) (and (pair? (complaint-places c)) (car (complaint-places c))))
(define places '())
(define readings '())
;; `wrong` is for what makes no sense: it ends the look at this definition.  `complain` is for what
;; may not be so: then we go on as if it was, and there can be more complaints.  They are collected,
;; because a loop is looked at several times, and only the last look counts.
(define collected #f)                   ; a list; or #f, if the first complaint is to end everything
(define (wrong e . lines) (raise (make-complaint places readings e (filter (lambda (l) l) lines))))

(define (complaints-now) (if collected (length collected) 0))
(define (complain e . lines)
  (let ((c (make-complaint places readings e (filter (lambda (l) l) lines))))
    (if collected (set! collected (cons c collected)) (raise c))))
(define work 0)                         ; the questions and expressions so far, for one definition
(define work-limit 200000)             ; so that there always is an answer
(define (start-work!)
  (set! work 0) (set! expanded 0) (set! new-vectors '()) (set! lines-read '()))
(define (work!) (more-work! 1))
(define (more-work! n) (set! work (+ work n)) (if (> work work-limit) (too-long)))
(define (too-long)
  (wrong (if (pair? places) (car places) 'program)
    "this takes too long; type lines for the procedures and loops that are used here will help"))
(define (deeper! texts) (if (> (length texts) 100) (too-long)))  ; read because of each other
(define not-yet '())       ; the numbers of procedures that nobody can call yet: see `run-items`
(define (state)
  (list active places readings collected asked look-ahead not-yet since claims open-cells give-up
        as-if waiting))
(define (set-state! s)
  (set! active (first s)) (set! places (second s)) (set! readings (third s))
  (set! collected (fourth s)) (set! asked (list-ref s 4))
  (set! look-ahead (list-ref s 5)) (set! not-yet (list-ref s 6)) (set! since (list-ref s 7))
  (set! claims (list-ref s 8)) (set! open-cells (list-ref s 9)) (set! give-up (list-ref s 10))
  (set! as-if (list-ref s 11)) (set! waiting (list-ref s 12)))
(define (catch thunk k)                 ; k gets the complaint that ended the thunk, if one did
  (let* ((outer (state))
         (c (call-with-current-continuation
             (lambda (out)
               (with-exception-handler
                ;; a mistake in the checker, or a form it does not expect: that is a refusal too
                (lambda (c)
                  (cond ((complaint? c) (out c))
                        ((error-object? c)
                         (out (make-complaint places readings
                                (if (pair? places) (car places) 'program)
                                (list (list "I stumble over this:" (error-object-message c))))))
                        (else (raise-continuable c))))
                (lambda () (let ((x (thunk))) (lambda () x))))))))
    (if (complaint? c) (begin (set-state! outer) (k c)) (c))))
;; The value of the thunk, or #f if a complaint ends it.  Its complaints, and what is supposed after
;; them, are forgotten; so nothing may be left of it.
(define (apart complaints thunk)
  (let ((outer collected) (open open-cells) (before mismatches) (supposed as-if))
    (set! collected complaints) (set! open-cells '())
    (let ((x (catch thunk (lambda (c) #f))))
      (set! collected outer) (set! open-cells open) (set! mismatches before) (set! as-if supposed)
      x)))
(define (attempt thunk) (apart #f thunk))       ; its value, or #f if something is wrong
;; the value of the first thunk in which nothing is wrong; if there is none, that of the one with
;; the fewest complaints, and its complaints count
(define (best-of . thunks)
  (define (tried thunk)                 ; its value in a list, or the number of complaints, or #f
    (apart '() (lambda () (let ((x (list (thunk)))) (if (null? collected) x (length collected))))))
  (let next ((left thunks) (best (car thunks)) (fewest 1000))
    (if (null? left) (best)
        (let ((x (tried (car left))))
          (cond ((pair? x) (car x))
                ((and x (< x fewest)) (next (cdr left) (car left) x))
                (else (next (cdr left) best fewest)))))))
(define (at-once e thunk)               ; the thunk looks at e, and the first complaint ends it
  (let ((outer (state)))
    (set! collected #f) (set! places (cons e places)) (thunk) (set-state! outer)))
(define mismatches 0)                   ; how often a type did not fit, and not only a condition
(define (types-fit? thunk)
  (let ((before mismatches)) (apart '() (lambda () (thunk) (= before mismatches)))))
;; look, as long as it says that it has to be done again; only complaints of the last look count
(define (last-look look again?)
  (let ((outer collected) (supposed as-if))
    (set! collected '())
    (let* ((x (look)) (new collected))
      (set! collected outer)
      (cond ((again? x) (set! as-if supposed) (last-look look again?))
            ((null? new) x)
            (outer (set! collected (append new outer)) x)
            (else (raise (last new)))))))

;;; The checker.  For an expression, in a scope, it finds a result: the type of the value; what is
;;; known if the value counts as true, and if it is #f; an object that names the value, or #f; and
;;; what is known as soon as there is a value at all.  The value of an argument also says which
;;; expression has just made it, and in which scope: (expression . scope).
(define-record-type result
  (make-result* type then else object after source) result?
  (type result-type) (then result-then) (else result-else) (object result-object)
  (after result-after) (source result-source))
(define (make-result type then else object after) (make-result* type then else object after #f))
(define (value type . more)             ; a type, and perhaps the object, and what is known
  (make-result type (if (fits? type 'false) no yes) (if (none? (meet type 'false)) no yes)
    (and (pair? more) (car more)) (if (and (pair? more) (pair? (cdr more))) (second more) yes)))
(define (answer then else) (make-result boolean then else #f yes))      ; of a test
(define never (make-result none no no #f no))                           ; of what does not return
(define (never? r) (none? (result-type r)))
(define (fresh-for t)                   ; a new object for a value of this type, or for several
  (if (how-many t) (cons 'values (map (lambda (t) (fresh #f)) (cdar (parts t)))) (fresh #f)))
(define (named r)                       ; the same, with an object
  (if (or (result-object r) (never? r)) r
      (let* ((then (result-then r)) (else (result-else r)) (t (result-type r)) (x (fresh-for t))
             (t (cond ((equal? else no) (minus t 'false)) ((equal? then no) (meet t 'false))
                      (else t))))
        (if (or (equal? then no) (equal? else no))
            (make-result t then else x (conj (list 'is x t) (result-after r)))
            (make-result t (conj (list 'isnt x 'false) then) (conj (list 'is x 'false) else) x
                         (conj (list 'is x t) (result-after r)))))))
(define (still r sc)                    ; r again, where more is known of it
  (make-result (type-now r sc) (result-then r) (result-else r) (result-object r) yes))
(define (good? r t sc)
  (or (never? r) (not sc) (sub (type-now r sc) t sc '() (result-object r)) (good-by-cases? r t sc)
      (and (made-as? r (plain t) sc) (sub (plain t) t sc '() (result-object r)))))
;; Nobody else knows the vector that an argument has just made.  So it can be made for what is
;; wanted, also if it is an element of a new list.  And the vectors in a constant never change.  For
;; type variables, what is wanted is a hint.
(define (made-as? r t sc)
  (let ((e (source-of r)))
    (and (or (vector? e) (and (pair? e) (or (holds-vectors? t) (eq? (word-of (car e)) 'quote)
                                            (takes-hints? (car e) (cdr (result-source r))))))
         (let ((there (cdr (result-source r))))
           (attempt (lambda () (type-it e (both-scopes (scope-names there) sc there) t)))))))
;; Then it is no longer what it was read as: (object . what is known of it); or #f
(define (anew x r want sc)
  (if (or (sum? (result-object r)) (sub (type-now r sc) want sc '() (result-object r))
          (not (made-as? r (plain want) sc)))
      #f
      (let ((new (fresh x)) (old (result-object r)))
        (define (as-many which) (same (part-of which new) (part-of which old)))
        (cons new (conj* (list (list 'is new want) (as-many 'length) (as-many 'vector-length)))))))
(define (takes-hints? f sc)             ; (if ...), (let ...), or a procedure with type variables
  (let* ((b (and (identifier? f) (lookup f sc)))
         (t (and b (eq? (car b) 'procedure)
                 (if (tagged? (second b) 'rule) (third (second b)) (second b)))))
    (or (and b (eq? (car b) 'special))
        (any? (lambda (t) (and (tagged? t 'fn) (pair? (fn-vars t))))
              (if (tagged? t 'both) (cdr t) (list t))))))
(define (source-of r) (and (result-source r) (car (result-source r))))
(define (holds-vectors? t) (part? (lambda (t) (tagged? t 'vec)) t))
(define (good-by-cases? r t sc)
  (let ((o (result-object r))) (and o (not (sum? o)) (by-cases? (list 'is o t) sc))))
(define (good-either-way? r t sc)       ; if the answer of this test is #f, and if it is not
  (define (good-if? f)
    (let ((sc (assume-if-possible f sc))) (or (not sc) (good? r t sc))))
  (and (tells-something? r) (good-if? (result-then r)) (good-if? (result-else r))))
(define (tells-something? r) (not (and (eq? yes (result-then r)) (eq? yes (result-else r)))))
(define (also r f)                      ; f was known before
  (make-result (result-type r) (result-then r) (result-else r) (result-object r)
               (conj f (result-after r))))
(define (and-then r f)                  ; f is known as soon as r is there
  (make-result (result-type r) (result-then r) (result-else r) (result-object r)
               (conj (result-after r) f)))
;; From here on a procedure is only what t says: `car` is more than (ann car (-> (List T) T)).
(define (of-type t r)
  (make-result t (result-then r) (result-else r)
               (if (procedure-type? (bare t)) #f (result-object r)) (result-after r)))
(define (learn r sc)                    ; the scope where the value of r is there
  (let ((sc (if (never? r) #f (assume (result-after r) sc))) (o (result-object r)))
    (if (and sc o (not (sum? o))
             (any? (lambda (t) (tagged? (bare t) 'such)) (parts (result-type r))))
        (assume (list 'is o (result-type r)) sc) sc)))
(define (learn* rs sc) (fold learn sc rs))
(define (afters rs) (conj* (map result-after rs)))
(define (type-now r sc)                 ; the type of a value, with all that was learned since
  (let ((o (result-object r)) (t (result-type r)))
    (define (possible m)                ; of several values that go together, one possibility
      (let ((ts (map (lambda (o t) (meet (type-of o sc) t)) (cdr o) (cdr m))))
        (if (any? none? ts) none (cons 'many ts))))
    (cond ((or (not o) (sum? o) (not sc)) t)
          ((tagged? o 'cons) (meet t (type-of o sc)))
          ((and (tagged? o 'values) (eqv? (how-many t) (length (cdr o))))
           (join* (map possible (parts t))))
          (else (type-of o sc)))))

;; Data can be passed on, and then only the type is known: so it says whether a number is negative.
(define (type-in-data r sc)
  (let ((t (type-now r sc)))
    (if (and (eq? t 'int) (result-object r) (prove (list 'ge (->sum (result-object r))) sc)) natural
        t)))

;;; type-it: the result of the expression e in the scope sc; if want is a type, the value must have
;;; it.  A scope of #f is a place that is never reached: nothing is wrong there.
(define (type-it e sc want)
  (work!)
  (cond ((not sc) never)
        ((procedure? e) (e sc want))    ; an expression that the checker made itself
        ((identifier? e) (accept e (reference e sc) sc want))
        ((pair? e)
         (let ((outer places) (before as-if) (b (and (identifier? (car e)) (lookup (car e) sc))))
           (set! places (cons e outer))
           (set! as-if '())
           (let* ((r (case (and b (car b))
                      ((special) (well-formed! e (cdr b)) ((cdr b) e sc want))
                      ((syntax) (type-it (expand e (cdr b) sc) sc want))
                      (else (if (not (list? e))
                                (wrong e
                                  "a call is a list, and this ends with a dot and something else"))
                            (accept e (call e sc want) sc want))))
                 (now as-if))
             (set! places outer)
             (set! as-if before)
             (if (null? now) r (also r (conj* now))))))
        ((null? e) (wrong e "an empty combination"))
        (else (accept-constant e (strip e) sc want))))
;; the systems do not agree what several values do in a variable, an argument or an element
(define (one-of-it e r)
  (if (one-value? (result-type r)) r
      (wrong e (list (vector e) "is" (vector (show (result-type r))) "and has to be one value"))))
(define (type-all es sc)
  (map (lambda (e) (called e (named (one-of-it e (type-it e sc #f))) sc)) es))
(define (called e r sc . from)          ; from: the expression, where e is only the name for it
  (if (procedure? e) r
      (begin (small-enough! (result-type r) (* 10 size-limit) e)
        (call-it! (result-object r) e)
        (make-result* (result-type r) (result-then r) (result-else r) (result-object r)
                      (result-after r) (cons (if (pair? from) (car from) e) sc)))))
(define (accept e r sc want)            ; r, if it is good enough; from here on it is what is wanted
  (if (or (not want) (fits? (result-type r) want)) r
      (let* ((r (named r)) (sc (learn r sc)))
        (if (or (good? r want sc) (good-either-way? r want sc)) (of-type want r)
            ;; then we go on as if it was good, and nothing else is known of it
            (begin (mismatch e r want sc) (also (value want) (result-after r)))))))
;; If a part of e has a mistake, that is the reason why e does not fit.  And after a complaint we go
;; on as if e was what it has to be.
(define (mismatch e r want sc)
  (if (not (or (has-mistake? e) (can-grow? e r want sc)))
      (let ((f (list 'is (result-object r) want)))
        (does-not-fit e r want sc)
        (if (and (second f) (null? (type-variables want)) (assume f sc))
            (set! as-if (cons f as-if))))))
(define as-if '())                      ; what is supposed since the expression began
(define (has-mistake? e)                ; the complaint, or #f
  (and collected
       (find? (lambda (c)
                (if (pair? e) (memq e (complaint-places c))
                    (and (eq? e (complaint-expression c)) (eq? places (complaint-places c)))))
              collected)))
(define (does-not-fit e r want sc)
  (let* ((t (type-now r sc)) (o (result-object r)) (named want) (want (bare want))
         (n (and (not (number? e)) (known-number o))))
    (if (> (left-after e 12) 0) (call-it! o e)) ; a value without a name
    (if (and (tagged? want 'such)
             (or (sub t (such-type want) sc '() o) (made-as? r (plain want) sc)))
        (let ((f (such-fact-of want o)))
          (if (not (plainly-false? (settled (first-gap f sc) sc))) (unproved e f sc)
              (complain e (append (list (vector e)) (if n (list "is" n "and") '())
                                  (list "has to be" (vector (show named)))))))
        (let* ((some (unfit-part t (lambda (m) (sub m want sc '() o))))
               (unfit (if (none? some) t some)) (part? (not (equal? unfit t))))
          (set! mismatches (+ mismatches 1))
          (complain e (if (equal? e (show unfit)) (list (vector e) "has to be" (vector (show want)))
                          (list (vector e) (if part? "can be" "is") (vector (show unfit))
                                "and has to be" (vector (show want))))
            (or (why-unknown e t want sc)
                (and (equal? (show unfit) (show want))
                     '("two types have this name: there are two definitions, or one that means"
                       "another type at each call, or in each round of a loop"))))))))
(define (unfit-part t fits?)
  (cond ((fits? t) none)
        ((tagged? t 'or) (join* (map (lambda (m) (unfit-part m fits?)) (cdr t))))
        ((and (tagged? t 'use) (any? fits? (members t)))
         (join* (filter (lambda (m) (not (fits? m))) (members t))))
        (else t)))
(define (why-unknown e t want sc)       ; a hint, for what a test cannot tell
  (let ((call (and (pair? places) (car places))))
    (cond ((and (not (none? (meet t want))) (another-value e sc)))
          ((and (eq? want 'void) (not (fits? t 'void)))
           "if nobody needs the value, its type can be Any")
          ((and (tagged? want 'var) (eq? '? (spelling (second want))))
           "the ? stands for what this was made for, and nobody has said that here")
          ((and (pair? call) (list? call) (= 4 (length call)) (word? (car call) 'vector-set!)
                (eq? e (fourth call)))
           "if the vector is to hold this too, say so where it is made: (ann ... (Vectorof T))")
          ((and (pair? e) (memq (car e) '(vector-ref hash-table-ref/default)))
           (list
            "each reading can give another value: give this one a name with let, and test that"))
          (else #f))))

;; A fact that cannot be shown.  Numbers for which all that is known is true, and the fact is not,
;; say more than what is known; without them, what is known about the same things may help.
(define (unproved e f sc)
  (let ((gap (first-gap f sc)))
    (if (not (memq (car gap) '(ge zero or)))
        (complain e (list "I cannot see that" (show-fact gap))
                  (or (about-other-numbers gap) (why-not-read gap)))
        (let* ((sums (sums-of gap)) (example (example-of sums (assume (opposite gap) sc) sc 5))
               (objects (fold (lambda (o os) (if (member o os) os (cons o os))) '()
                              (append-map
                               (lambda (o)
                                 (if (and (tagged? o 'times) example
                                          (every? (lambda (o) (assoc o example)) (cdr o)))
                                     (cdr o) (list o)))
                               (map car (append-map terms-of sums))))))
          (define (in-example o)
            (list '= (show-object o) (let ((b (assoc o example))) (if b (cdr b) 0))))
          (define (what-is-known)
            (let ((known (needed-only (filter (lambda (s) (member s (scope-sums sc)))
                                              (about sums sc))
                                      '())))
              (if (null? known) (about-other-numbers gap)
                  (cons "I do see that" (separated "and" (map show-fact (paired known)))))))
          (complain e (list "I cannot see that" (show-fact gap))
            (cond ((another-value e sc))
                  ((and example (pair? objects))
                   (cons "it is not so if" (separated "and" (map in-example (reverse objects)))))
                  (else (what-is-known))))))))
;; if e can have another value each time, so that a test of it says nothing: what to do; or #f
(define (another-value e sc)
  (let* ((x (if (and (pair? e) (null? (cdr e))) (car e) e)) (b (and (identifier? x) (lookup x sc))))
    (define (because why) (list e why "give the value a name with let, and test that"))
    (case (and b (car b))
      ((assigned)
       (and (eq? x e) (because "is assigned somewhere, so a test does not tell what it is later:")))
      ((procedure result)
       (let ((t (if (eq? (car b) 'result) (result-type (cdr b)) (second b))))
         (cond ((and (pair? e) (tagged? t 'param))
                (list "say what the parameter can hold:" (list ': x '(Parameterof T))))
               ((or (pair? e) (eq? (car b) 'result) (tagged? t 'fn 'lam 'both 'rule)) #f)
               (else
                (because "can be assigned elsewhere, so a test does not tell what it is later:")))))
      (else #f))))

(define (about-other-numbers f)         ; a hint, for comparisons of numbers that may not be whole
  (define (comparison p)
    (case (car p)
      ((and or) (any? comparison (cdr p)))
      ((holds fails) (and (memq (second p) '(= < <=)) p))
      (else #f)))
  (let ((p (comparison f)))
    (cond ((not p) #f)
          ((equal? (third p) (fourth p))
           (list (show-object (third p)) "can be +nan.0, and that is not even = to itself"))
          (else (list "of numbers that need not be whole I know only what a test has said,"
                      "and of +nan.0 every comparison says no")))))
(define (why-not-read f)                ; a hint: the text of a test that the program defines
  (let ((p (and (memq (car f) '(holds fails)) (assv (second f) predicates))))
    (cond ((not p) #f)
          ((not (predicate-type p))
           (list (spelling (car p)) "has no type line, so I do not read what its answer means"))
          ((not (cdr (look-at (car p) '())))
           (list "I do not see that" (spelling (car p))
                 "always ends, so I do not read what its answer means"))
          (else #f))))
(define (plainly-false? f)
  (case (car f)
    ((ge zero) (null? (terms-of (second f)))) ((or) (every? plainly-false? (cdr f))) (else #f)))
(define (separated word l)
  (if (or (null? l) (null? (cdr l))) l (cons (car l) (cons word (separated word (cdr l))))))
;; Numbers for which all is true that is known in new.  Of each choice that has to do with them one
;; case is taken.  And 3 is no example for an n of which even? has said yes.
(define (example-of sums new old cases)
  (define (agrees? e)
    (define numbers (map (lambda (b) (cons (car b) (constant (cdr b))))
                         (filter (lambda (b) (integer? (car b))) e)))
    (every? (lambda (f) (not (equal? no (settled (substitute-in-fact numbers f) new))))
            (scope-said new)))
  (define (good e) (and e (agrees? e) e))
  (and new
       (let* ((rows (about sums new)) (c (and (> cases 0) (open-choice rows new old))))
         (if c
             (let ((rest (with-choices (filter (lambda (d) (not (eq? c d))) (scope-choices new))
                                       new)))
               (any? (lambda (g) (example-of sums (assume g rest) old (- cases 1))) (cdr c)))
             (let ((a (solve rows)))
               (and (eq? (car a) 'yes)
                    (or (good (small-example rows))
                        (any? (lambda (e) (good (with-products e rows))) ((cdr a))))))))))
;; what is known that has to do with these sums, which need not be known themselves
(define (about sums sc)
  (filter (lambda (s) (or (member s (scope-sums sc)) (not (member s sums)))) (related sums sc)))
(define (sums-of f)
  (case (car f)
    ((ge zero) (list (second f))) ((and or) (append-map sums-of (cdr f)))
    ((is) (let ((t (bare (third f))))
            (if (tagged? t 'such) (sums-of (such-fact-of t (second f))) '())))
    (else '())))
(define (cases-of f)     ; a list of lists of sums: f is true if all sums of one list are at least 0
  (case (car f)
    ((ge) (list (list (second f)))) ((zero) (list (list (second f) (negative (second f)))))
    ((or) (append-map cases-of (cdr f)))
    ((and) (fold (lambda (g out)
                   (append-map (lambda (a) (map (lambda (b) (append a b)) out)) (cases-of g)))
                 '(()) (cdr f)))
    (else '())))
(define (needed-only sums known)        ; without those that follow from the others and from known
  (let loop ((left sums) (kept '()))
    (cond ((null? left) (reverse kept))
          ((possible? (cons (second (below-zero (car left))) (append kept (cdr left) known)))
           (loop (cdr left) (cons (car left) kept)))
          (else (loop (cdr left) kept)))))
(define (paired sums)                   ; s >= 0 and -s >= 0 are s = 0
  (cond ((null? sums) '())
        ((member (negative (car sums)) (cdr sums))
         (cons (list 'zero (car sums))
               (paired (filter (lambda (s) (not (equal? s (negative (car sums))))) (cdr sums)))))
        (else (cons (list 'ge (car sums)) (paired (cdr sums))))))
(define (first-gap f sc)
  (if (eq? (car f) 'and) (first-gap (find? (lambda (g) (not (prove g sc))) (cdr f)) sc) f))

(define (reference x sc)
  (let ((b (lookup x sc)))
    (case (and b (car b))
      ((variable) (result-named (cdr b) sc))
      ((result) (still (cdr b) sc))
      ((assigned) (value (cell-type (cdr b))))
      ((procedure)
       (if (memv (cddr b) not-yet) (wrong x "this may be used before its definition"))
       (value (second b)))
      ((later)
       (if (not (and (nothing-runs?) (cdr b))) (wrong x "this may be used before it has a value"))
       (if (integer? (cdr b)) (result-named (cdr b) sc) (constant-result (second (cdr b)))))
      ((late) (wrong x "this macro is used before its definition"))
      ((broken) (if (null? (cdr b)) (wrong x) (raise (second b))))
      ((type) (wrong x "this is a type, and not a value"))
      ((special syntax) (wrong x "this is the name of a form, and not a value"))
      (else (wrong x (why-no-type x))))))
;; A test in a type is read and not run: then a variable may have its value later.
(define nothing-runs? (make-parameter #f))
;; Who knows more about a name says it with hint-for: (hint x type?) is the rest of a line, or ().
(define hint-for (make-parameter (lambda (x type?) '())))
(define (why-no-type x)
  (append (list "I know no type for" (vector x)) ((hint-for) (strip x) #f)))
(define (result-named o sc)
  (make-result (if (sum? o) 'int (type-of o sc)) (list 'isnt o 'false) (list 'is o 'false) o yes))
(define (each-value r sc e)    ; the results that r stands for: several, if it is made with `values`
  (let ((o (result-object r)) (t (type-now r sc)))
    (cond ((tagged? o 'values) (map (lambda (o) (result-named o sc)) (cdr o)))
          ((one-value? t) (list (still (named r) sc)))
          (else (wrong e "this does not always give the same number of values")))))
(define (known-number o) (and (sum? o) (null? (terms-of o)) (constant-of o)))
(define (constant-result d)
  (let ((o (literal d)) (t (type-of-datum d)))
    (make-result t (if d yes no) (if d no yes) o (if (vector? d) (list 'is o t) yes))))
;; What stands in the program never changes.  So a vector there can be taken for what is wanted,
;; element by element, as a list can.
(define (accept-constant e d sc want)
  (let ((r (constant-result d)))
    (if (and want (not (good? r want sc)) (constant-in? d want sc)) (value want)
        (accept e r sc want))))
(define (constant-in? d t sc)
  (work!)
  (cond ((tagged? t 'use) (constant-in? d (unfold t) sc))
        ((tagged? t 'or) (any? (lambda (t) (constant-in? d t sc)) (cdr t)))
        ((tagged? t 'such)
         (and (constant-in? d (such-type t) sc) (prove (such-fact-of t (literal d)) sc)))
        ((and (pair? d) (tagged? t 'pair))
         (and (constant-in? (car d) (second t) sc) (constant-in? (cdr d) (third t) sc)))
        ((and (vector? d) (tagged? t 'vec))
         (every? (lambda (d) (constant-in? d (second t) sc)) (vector->list d)))
        ((pair? d) (eq? t 'any))
        ((vector? d) (or (eq? t 'any) (eq? t 'vector)))
        (else (sub (type-of-datum d) t sc '() (literal d)))))

;;; Calls.  Here want is a hint: a type that the value will have to have.
(define (wrong-count takes exactly? gets)
  (list "this takes" takes (if (= takes 1) "argument" "arguments")
        (if exactly? "and gets" "or more, and gets") gets))
(define (call e sc want)
  (let ((f (type-it (car e) sc #f)))
    (if (tagged? (result-type f) 'rule)
        ((second (result-type f)) e sc want)
        (let* ((rs (type-all (cdr e) sc)) (r (call-with f rs e sc want)))
          (if (and (fits? 'false (result-type r)) (identifier? (car e))
                   (not (says-all? (result-type f))) (steady? (car e) sc))
              ;; this will always be its answer
              (let ((said (cons (cddr (lookup (car e) sc)) (map result-object rs))))
                (and-known r (cons 'holds said) (cons 'fails said)))
              r)))))
(define (says-all? f)                   ; does the type tell all that the answer means?
  (and (tagged? f 'fn) (fn-test f) (equal? (second (fn-test f)) (opposite (first (fn-test f))))))
(define (call-with f rs e sc want)      ; the procedure and the arguments are results
  (let* ((rs (map named rs)) (inside (learn* (cons f rs) sc)))
    (if (not inside) never
        (also (apply-type (result-type f) rs e inside want) (afters (cons f rs))))))
(define (apply-type t rs e sc want)
  (case (tag t)
    ((fn) (apply-procedure t rs e sc want))
    ((both) (apply-one-of (cdr t) rs e sc want))
    ((rule) (apply-type (third t) rs e sc want))
    ((lam) (apply-text t rs e sc want))
    ((param) (if (pair? rs) (wrong e "a parameter takes no arguments")) (value (second t)))
    ((escape) (escape-with t rs e sc))
    ((or use)
     (let ((ms (structure t)))
       (cond ((null? ms) never)
             ((null? (cdr ms)) (apply-type (car ms) rs e sc want))
             (else (value (join* (map (lambda (m) (result-type (apply-type m rs e sc want)))
                                      ms)))))))
    (else (set! mismatches (+ mismatches 1))
          (complain e (list "this is called, and it is" (vector (show t)))) never)))
;; the first that fits; if none does, the first with the right number of parameters
(define (apply-one-of fs rs e sc want)
  (define (look f) (lambda () (apply-type f rs e sc want)))
  (let* ((fitting (filter (lambda (f) (or (not (tagged? f 'fn 'lam)) (takes? f (length rs)))) fs)))
    (if (null? fitting) (wrong e (list "this does not take" (length rs)
                                       (if (= 1 (length rs)) "argument" "arguments"))))
    (let loop ((left (if (tagged? (car fitting) 'lam) '() fitting)))  ; of texts, the first one runs
      (cond ((and (null? left) (tagged? (car fitting) 'lam)) ((look (car fitting))))
            ;; If none does, the complaint is about the value of the first one that takes these
            ;; arguments; or else about the first one where only a condition is not seen; or else
            ;; about the first one that takes the values, with a mistake in a text.  That can also
            ;; make a new vector grow, which is not possible while something is only tried.  Or else
            ;; it is about the last one, which is the one that takes most.
            ((null? left)
             (or (and want (pair? (cdr fitting))
                      (any? (lambda (f) (attempt (lambda () (apply-type f rs e sc #f)))) fitting))
                 ((look (or (find? (lambda (f) (types-fit? (look f))) fitting)
                            (find? (lambda (f)
                                     (parameterize ((only-values? #t)) (attempt (look f))))
                                   fitting)
                            (last fitting))))))
            ((attempt (look (car left)))
             => (lambda (r) (if (is-wanted? r want sc) r (loop (cdr left)))))
            (else (loop (cdr left)))))))
(define only-values? (make-parameter #f))      ; are the texts among the arguments left out?
(define (is-wanted? r want sc)
  (or (not want) (let ((r (named r))) (good? r want (learn r sc)))))
(define (text-type? t)                  ; of a procedure without a type line
  (or (tagged? t 'lam) (and (tagged? t 'both) (tagged? (second t) 'lam))))
(define (can-take? t n)                 ; so many arguments
  (case (tag t)
    ((rule) (can-take? (third t) n)) ((both) (any? (lambda (t) (can-take? t n)) (cdr t)))
    ((fn lam) (takes? t n)) (else #t)))
(define (takes? f n)
  (define (count formals) (if (pair? formals) (+ 1 (count (cdr formals))) 0))
  (if (tagged? f 'lam)
      (let ((formals (text-formals (text-of f))))
        (or (= n (count formals)) (and (> n (count formals)) (not (list? formals)))))
      (or (= n (length (fn-params f))) (and (fn-rest f) (> n (length (fn-params f)))))))
(define (argument e i) (if (and (pair? e) (list? e) (> (length e) (+ i 1))) (list-ref e (+ i 1)) e))
(define (apply-procedure t rs e sc want)
  (if (not (takes? t (length rs)))
      (wrong e (wrong-count (length (fn-params t)) (not (fn-rest t)) (length rs))))
  (let* ((types (map (lambda (r)
                       (if (null? (fn-vars t)) (type-now r sc)
                           (with-names-for-unknown (type-in-data r sc))))
                     rs))
         (opened (map (lambda (v) (list (fresh (spelling v)) '() '())) (fn-vars t)))
         (t (instance t (map (lambda (o) (list 'var (car o))) opened)))
         (names (let loop ((ps (fn-params t)) (rs rs))
                  (if (null? ps) '() (cons (cons (first (car ps)) (result-object (car rs)))
                                           (loop (cdr ps) (cdr rs))))))
         (wants (let loop ((ps (fn-params t)) (rs rs))
                  (cond ((null? rs) '())
                        ((null? ps) (cons (fn-rest t) (loop ps (cdr rs))))
                        (else (cons (substitute names (second (car ps)))
                                    (loop (cdr ps) (cdr rs))))))))
    ;; What is wanted of the result says something about the variables, but not about those that a
    ;; test finds out.
    (define hinted
      (let ((s (and want (pair? opened)
                    (sub (plain (substitute names (fn-result t))) (plain want) sc opened #f)))
            (tested (tested-in (fn-params t))))
        (if s (map (lambda (b) (if (memv (car b) tested) (list (car b) '() '()) b)) s) opened)))
    (define kinds
      (map (lambda (r)
             (case (tag (type-now r sc))
               ((lam both rule) 'text) ((fn param escape) 'procedure)
               ((vec)
                (if (and (pair? (source-of r)) (not (pair? (result-object r)))) 'made 'value))
               (else 'value)))
           rs))
    (define (fit kind s)                ; all arguments of one kind
      (fold (lambda (r t want k i s)
              (cond ((or (not (eq? k kind)) (and (eq? k 'text) (only-values?))) s)
                    ((sub t want sc s (result-object r)))
                    ((good? r (substitute (solution s sc) want) sc) s)
                    (else (mismatch (argument e i) r
                                    (substitute (filter (lambda (b) (not (none? (cdr b))))
                                                        (solution s sc))
                                                want)
                                    sc)
                          s)))
            s rs types wants kinds (count-from 0 rs)))
    ;; What the type variables stand for is a guess.  The values come first, and then new vectors,
    ;; because those can be made for what is wanted; the texts come last, because they are read with
    ;; what is known by then.  A type can grow by what a procedure gives back, and that may be what
    ;; the procedure is given the next time: then all procedures are looked at again.
    (define before (complaints-now))
    (define lines-first
      (fold (lambda (r want s)
              (if (and (tagged? (type-now r sc) 'lam) (tagged? want 'fn))
                  (lines-say (type-now r sc) want sc s) s))
            hinted rs wants))
    (define values-first (fit 'made (fit 'value lines-first)))
    (define given
      (filter (lambda (v) (assv v opened))
              (append-map (lambda (want k)
                            (if (memq k '(value made)) '()
                                (filter (lambda (v) (not (only-given? v want '())))
                                        (type-variables want))))
                          wants kinds)))
    (define start values-first)
    (define rounds 0)
    (define (grown? s)
      (let* ((old (solution start sc)) (new (solution s sc))
             (more? (any? (lambda (v) (not (same-type? (cdr (assv v old)) (cdr (assv v new)) sc)))
                          given)))
        (if more?
            (begin
              (set! rounds (+ rounds 1))
              (if (> rounds 12) (wrong e grows))
              (set! start (fold (lambda (v s) (at-least v (cdr (assv v new)) rounds s sc e))
                                values-first given))))
        more?))
    (define found (last-look (lambda () (fit 'text (fit 'procedure start))) grown?))
    (define (anything? v) ; the result only takes it, and nothing says what it is: any value will do
      (let ((b (assv v found)) (with (lambda (a) (substitute (list (cons v a)) (fn-result t)))))
        (and (null? (second b)) (null? (third b)) (memv v (given-in (fn-result t)))
             (not (any? (lambda (r want)
                          (and (text-type? (type-now r sc)) (memv v (type-variables want))))
                        rs wants))
             (fits? (with 'any) (with none)))))
    (define guess
      (let ((old (solution start sc)) (written (written-in (fn-result t))))
        (map (lambda (b)
               (cond ((anything? (car b)) (cons (car b) 'any))
                     ((memv (car b) given) (assv (car b) old))
                     ;; what the program can write to later may get other values
                     ((and (memv (car b) written) (null? (third (assv (car b) found))))
                      (cons (car b) (for-writing (cdr b))))
                     (else b)))
             (solution found sc))))
    (define made-anew '())              ; what is known of what was made for this call
    (define (as-given name r want)
      (let ((new (and (mentions? (car name) (cons (fn-result t) (fn-test t)))
                      (anew (spelling (car name)) r (substitute guess want) sc))))
        (if (not new) name
            (begin (set! made-anew (cons (cdr new) made-anew)) (cons (car name) (car new))))))
    ;; and now each argument has to fit; a text has just been read with these types
    (if (= before (complaints-now))
        (for-each
         (lambda (r t want i)           ; t: its type, with names for what is in it
           (if (and (open-in? want opened) (not (text-type? (type-now r sc))))
               (let ((want (substitute guess want)))
                 (if (not (or (sub t want sc '() (result-object r)) (good? r want sc)))
                     (mismatch (argument e i) r want sc)))))
         rs types wants (count-from 0 rs)))
    (let* ((s guess) (names (map as-given names rs wants))
           (out (substitute s (substitute names (fn-result t)))) (test (fn-test t)))
      (if (any? (lambda (v) (let ((b (assv v s))) (and b (no-value? (cdr b)))))
                (given-in (fn-result t)))
          (complain e (list "I cannot tell what type the procedure takes that this gives;"
                            "say it with a type line, or with ann")))
      (also (if test
                (let ((facts (map (lambda (f) (substitute-in-fact (append s names) f)) test)))
                  (and-known (result-of-type out) (first facts) (second facts)))
                (result-of-type out))
            (conj* made-anew)))))
(define (and-known r then else)         ; what a yes and a no of r mean, too
  (make-result (result-type r) (conj then (result-then r)) (conj else (result-else r))
               (result-object r) (result-after r)))

(define (at-least v t rounds s sc e)    ; the bounds s, and v is at least t
  (small-enough! t size-limit e)
  (if (none? t) s
      (or (and (> rounds 1)
               (bound (list 'var v) (general-list (if (> rounds 2) (widened t) t)) #t sc s))
          (bound (list 'var v) t #t sc s) s)))
(define round-limit 40)
(define grows
  '("the type of this grows and grows; give it a name with define-type, and say it in a type line"))
(define size-limit 1000)
(define (small-enough! t most e)        ; one that grows and grows would double each time
  (if (<= (left-after t most) 0) (wrong e grows)))
(define (left-after x n)                ; n without the number of pairs in x; or 0, or less
  (if (pair? x) (let ((n (left-after (car x) (- n 1)))) (if (> n 0) (left-after (cdr x) n) n)) n))

(define (result-of-type t)             ; if its condition says which value it is, that is the object
  (if (not (tagged? (bare t) 'such)) (value t)
      (let* ((t (bare t)) (x (such-name t)) (facts (parts-of 'and (such-fact t)))
             (equation (find? (lambda (f)
                                (and (eq? (car f) 'zero) (memv (coefficient x (second f)) '(1 -1))
                                     (= 1
                                        (length (filter (lambda (t) (memv x (variables-of (car t))))
                                                        (terms-of (second f)))))))
                              facts)))
        (if (not equation) (named (value t))
            (let* ((s (second equation)) (k (coefficient x s))
                   (o (sum->object (combine (- k) (combine 1 s (- k) (->sum x)) 0 s))))
              (value (such-type t) o
                     (substitute-in-fact (list (cons x o))
                       (conj* (filter (lambda (f) (not (eq? f equation))) facts)))))))))

;;; A variable that is assigned somewhere has a cell, with the type of everything it is given.
(define-record-type cell
  (make-cell type fixed? age changed? state) cell?
  (type cell-type set-cell-type!)       ; fixed?: it was declared
  (fixed? cell-fixed?) (age cell-age) (changed? cell-changed? set-cell-changed!)
  (state cell-state set-cell-state!))   ; new, open, or closed: see `settle`
(define (new-cell type fixed?) (make-cell type fixed? counter #f 'new))
(define (put-in-cell! c e r sc why)
  (cond ((or (never? r) (sub (type-now r sc) (cell-type c) sc '() (result-object r))) #t)
        ((cell-fixed? c) (mismatch e r (cell-type c) sc))
        ((eq? 'closed (cell-state c)) (wrong e why))
        (else (set-cell-type! c (widen (cell-type c) (with-naturals r sc) (cell-age c) e))
              (set-cell-changed! c #t))))
(define open-cells '())                 ; those whose change is seen, and leads to another look
;; Look again, until no look puts something new into a cell.  Only the look for which a cell is new
;; does this: another name for a vector has the same cell, and must not hide the change from it.
(define (settle cells look)
  (settle-new (filter (lambda (c) (eq? 'new (cell-state c))) cells) look))
(define (settle-new cells look)
  (if (every? cell-fixed? cells) (look)
      (let ((outer open-cells))
        (set! open-cells (append cells outer))
        (for-each (lambda (c) (set-cell-state! c 'open)) cells)
        (let ((r (last-look look (lambda (r)
                                   (let ((again? (any? cell-changed? cells)))
                                     (for-each (lambda (c) (set-cell-changed! c #f)) cells)
                                     again?)))))
          (for-each (lambda (c) (set-cell-state! c 'closed)) cells) (set! open-cells outer)
          r))))
;; A new vector that gets a name has a cell too, for what it can hold.  First that is what it is
;; made with.  If it is given something else, or somebody wants a vector for something else, then it
;; is made for that, if it can be, and we look again.
(define-record-type new-vector
  (make-new-vector object cell expression scope changes) new-vector?
  (object vector-object) (cell vector-cell) (expression vector-expression) (scope vector-scope)
  (changes vector-changes set-vector-changes!))         ; how often it was made for something else
(define new-vectors '())
(define (note-new-vector! r e sc)       ; r is the value of e, and gets a name
  (let ((t (plain (result-type r))))
    (if (and (pair? e) (integer? (result-object r)) (tagged? t 'vec))
        (set! new-vectors
          (cons (make-new-vector (result-object r) (new-cell (second t) #f) e sc 0)
                new-vectors)))))
(define (new-vector-named o)
  (and o (find? (lambda (v) (eqv? o (vector-object v))) new-vectors)))
(define (new-vectors-in entries)
  (append-map (lambda (b)
                (let ((v (and (eq? (car b) 'result) (new-vector-named (result-object (cdr b))))))
                  (if v (list v) '())))
              entries))
(define (cells-in entries)
  (append (map cdr (filter (lambda (b) (eq? (car b) 'assigned)) entries))
          (map vector-cell (new-vectors-in entries))))
(define (type-by-now v) (list 'vec (cell-type (vector-cell v))))
(define (changed? v) (> (vector-changes v) 0))
(define (with-contents entries sc)
  (fold (lambda (v sc) (if (changed? v) (with-type (vector-object v) (type-by-now v) sc) sc)) sc
        (new-vectors-in entries)))
(define (true-by-now f)                ; what was known when they were made says what they were then
  (conj* (map (lambda (f)
                (let ((v (and (eq? (car f) 'is) (new-vector-named (second f)))))
                  (define (now t)       ; what is said of the size stays
                    (if (tagged? (bare t) 'such)
                        (let ((t (bare t)))
                          (list 'such (such-name t) (now (such-type t)) (such-fact t)))
                        (type-by-now v)))
                  (if (and v (changed? v)) (list 'is (second f) (now (third f))) f)))
              (parts-of 'and f))))
(define exactly? (make-parameter #f))   ; what is it made with?  #f, say, and not a Boolean
(define (for-writing t) ((if (exactly?) widened general) t))
(define (made-again v t)
  (attempt (lambda () (result-type (type-it (vector-expression v) (vector-scope v) t)))))
(define (can-grow? e r want sc)         ; e: a vector, or what is put into one
  (let ((v (new-vector-named (result-object r))) (call (if (pair? places) (car places) #f))
        (ts (filter (lambda (m) (tagged? m 'vec)) (members (plain want)))))
    ;; one change for each look: what comes after it knows only the old type, and says nothing
    (define (grow v t wanted?)
      (or (and (memq (vector-cell v) open-cells) (cell-changed? (vector-cell v)))
          (grow! v t wanted?)))
    (cond ((null? open-cells) #f)
          ((and v (pair? ts) (null? (cdr ts))) (grow v (second (car ts)) #t))
          ((and (pair? call) (list? call) (eq? e (last call))
                (or (word? (car call) 'vector-set!) (word? (car call) 'vector-fill!)))
           (let ((v (new-vector-named (result-object (type-it (second call) sc #f)))))
             (and v (grow v (type-now r sc) #f))))
          (else #f))))
(define (grow! v t wanted?)             ; wanted?: the vector is to be for just this
  (let* ((c (vector-cell v)) (old (cell-type c)) (limit (cell-age c)) (e (vector-expression v))
         (least (lambda ()
                  (let ((t (parameterize ((exactly? #t)) (made-again v #f))))
                    (if (and t (tagged? (plain t) 'vec)) (second (plain t)) old))))
         (new (and (memq c open-cells) (not (cell-changed? c))
                   (attempt (lambda ()
                              (if wanted? (or (close t limit) (wrong e))
                                  (widen (if (changed? v) old (least)) t limit e)))))))
    (cond ((or (not new) (equal? new old)) #f)
          ;; it can be wanted for less than it was given, if that can be made for less too; but not
          ;; again and again
          ((and (or (not wanted?) (< (vector-changes v) 4) (fits? old new))
                (made-again v (list 'vec new)))
           (set-cell-type! c new) (set-cell-changed! c #t)
           (set-vector-changes! v (+ 1 (vector-changes v)))
           #t)
          (else #f))))

;;; A type that has to hold for many values, made from the types of some.  What is only true of one
;;; of them goes; and a list that grows is a list of any length.
(define (widen old new limit e)
  (let* ((new (or (close (in-each general-list (widened new)) limit)
                  (wrong e (list "the type of this mentions something that is not known outside;"
                                 "say its type with ann"))))
         (t (join old new)))
    (small-enough! t size-limit e)
    (if (and (pair? old) (> (depth t) (max 10 (depth old)))) (wrong e grows))
    (if (equal? t old) old (in-each general-list t))))
(define (depth t)                       ; how many pairs are inside each other
  (if (pair? t) (+ (if (eq? (car t) 'pair) 1 0) (max (depth (car t)) (depth (cdr t)))) 0))
(define (in-each f t)                   ; f of the type t, or of each of several values
  (if (several? t) (join* (map (lambda (m) (cons 'many (map f (cdr m)))) (parts t))) (f t)))
(define (widened t)
  (cond ((not (eq? t (bare t))) (widened (bare t)))
        ((tagged? t 'such)
         (if (equal? (such-fact t) (list 'ge (->sum (such-name t)))) t (widened (such-type t))))
        ((tagged? t 'text) 'string) ((tagged? t 'many) (cons 'many (map widened (cdr t))))
        ((tagged? t 'escape) 'procedure)        ; each look at a call/cc makes another one
        ((tagged? t 'or) (join* (map widened (cdr t)))) (else t)))
;; What is being built?  () or (x . ()) or (y . (x . ())) ... is a list.  And (a . b) or (c . d) is
;; a pair of a or c and of b or d, unless different symbols stand in front, as they do in data.
(define (general-list t)
  (let* ((ms (map (lambda (m) (if (list-type? m) (list-of (general-list (third m))) m)) (parts t)))
         (t (join* ms)) (pair-type? (lambda (m) (tagged? m 'pair))) (pairs (filter pair-type? ms))
         (lists (filter (lambda (m)
                          (or (eq? m 'null) (list-type? m)
                              (and (pair-type? m) (fits? m any-list))))
                        ms))
         (symbols (filter (lambda (m) (tagged? (second m) 'sym)) pairs)))

    (define (with-the-others t these)
      (join t (join* (filter (lambda (m) (not (memq m these))) ms))))
    (define (together part) (general-list (join* (map part pairs))))
    (cond ((or (null? pairs) (null? (cdr ms))) t)
          ((and (every? pair-type? lists)
                (every? (lambda (m) (equal? (second m) (second (car symbols))))
                        (if (pair? symbols) (cdr symbols) '())))
           (if (null? (cdr pairs)) t
               (with-the-others (list 'pair (together second) (together third)) pairs)))
          ((and (pair? lists) (pair? (cdr lists)) (any? pair-type? lists))
           (with-the-others (list-of (join* (map elements-of lists))) lists))
          (else t))))
