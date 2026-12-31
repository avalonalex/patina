;;; Facts are (is o A), (isnt o A), (and f ...), (or f ...) and (ge s), the sum s is at least 0.
;;; Here o is an object, a name for a value that never changes: the number of a variable that nobody
;;; assigns; (step o), a part of it; (length o) and the like, its size; (sum . s), a sum of these; or
;;; (values o ...) for several values; or (ask test o ...), what a test says of these, see steady.scm.
;;; So a fact stays true.  A step is car or cdr, because a pair
;;; never changes here, or #(record field changes? accessor), a field that cannot be changed.  A fact about
;;; (car o) also says that o is a pair, as somebody has just taken its car.
(define yes '(and))                     ; what is always so
(define no '(or))                       ; what never is
(define failed '(failed #f))            ; what is so after something that surely goes wrong.  There
                                        ; one goes on as if nothing was known.  But where two ways
                                        ; meet again, only the other one counts
(define (conj . fs) (combined 'and no fs))
(define (disj . fs)
  (let ((others (filter (lambda (f) (not (or (eq? f failed) (memq failed f)))) fs)))
    (if (and (null? others) (pair? fs)) failed (combined 'or yes others))))
(define (combined tag decides fs)       ; each of them once
  (define (add f all)                   ; what is in one f is different already
    (fold (lambda (f new) (if (member f all) new (cons f new))) all
          (if (eq? (car f) tag) (cdr f) (list f))))
  (let ((fs (reverse (fold add '() fs))))
    (cond ((member decides fs) decides)
          ((and (pair? fs) (null? (cdr fs))) (car fs))
          (else (cons tag fs)))))

;;; All that is known at one place of a program.
(define-record-type scope
  (make-scope names types nots choices sums) scope?
  (names scope-names)                   ; what the names stand for: ((name kind . more) ...)
  (types scope-types)                   ; ((o type ...) ...): the variable or field o has all these
                                        ; types, and the first of them says most
  (nots scope-nots)                     ; ((o type ...) ...): o is none of these, and there is no
                                        ; type that says so.  The first entry for o counts
  (choices scope-choices)               ; the facts (or f ...) of which nobody knows which f is so
  (sums scope-sums))                    ; what is at least 0, see arithmetic.scm
(define (with-names names sc)
  (make-scope names (scope-types sc) (scope-nots sc) (scope-choices sc) (scope-sums sc)))
(define (with-name x entry sc) (with-names (cons (cons x entry) (scope-names sc)) sc))
(define (with-types o ts sc)
  (make-scope (scope-names sc) (cons (cons o ts) (scope-types sc)) (scope-nots sc)
              (scope-choices sc) (scope-sums sc)))
(define (with-nots nots sc)
  (make-scope (scope-names sc) (scope-types sc) nots (scope-choices sc) (scope-sums sc)))
(define (with-choices choices sc)
  (make-scope (scope-names sc) (scope-types sc) (scope-nots sc) choices (scope-sums sc)))
(define (with-sum s sc)
  (if (member s (scope-sums sc)) sc
      (make-scope (scope-names sc) (scope-types sc) (scope-nots sc) (scope-choices sc)
                  (cons s (scope-sums sc)))))

;;; The types of an object.  There can be several after a test: a value of a type A that is a string
;;; is both, and there is no other way to say it.
(define (types-of o sc)
  (cond ((and (not (tagged? o 'car 'cdr)) (assoc o (scope-types sc))) => cdr)
        ((and (tagged? o 'sum) (null? (terms-of (cdr o)))) (list (list 'num (constant-of (cdr o)))))
        ((tagged? o 'sum 'times) (list (if (prove (list 'ge (->sum o)) sc) 'nat 'int))) ((size? o) '(nat))
        ((tagged? o 'values) (list (cons 'many (map (lambda (o) (type-of o sc)) (cdr o)))))
        ((tagged? o 'ask) '((or true false)))
        ((pair? o) (map (lambda (t) (part-type (car o) t)) (types-of (second o) sc)))
        (else '(any))))
(define (type-of o sc) (car (types-of o sc)))
(define (nots-of o sc) (cond ((assoc o (scope-nots sc)) => cdr) (else '())))
(define (has-type? o t sc)
  (if (tagged? o 'values)               ; as many as in one of the (many A ...) in t, each with its type
      (any? (lambda (m)
              (and (tagged? m 'many) (= (length m) (length o))
                   (every? (lambda (p) (has-type? (car p) (cdr p) sc)) (map cons (cdr o) (cdr m)))))
            (parts t))
      (or (not sc) (and (tagged? o 'sum 'times) (fits-here? 'int t sc)) (value-has-type? o t sc))))
(define (value-has-type? o t sc)
  (or (any? (lambda (u) (fits-here? u t sc)) (types-of o sc))
      ;; a condition is asked for this value, and not for any
      (let* ((ms (filter (lambda (m) (and m (has-type? o (third m) sc))) (map as-condition
                              (parts (if (and (tagged? t 'use) (not (as-condition t))) (unfold t) t)))))
             (fs (map (lambda (m) (with-objects (list (cons (second m) o)) (fourth m))) ms)))
        (or (any? (lambda (f) (prove f sc)) fs)
            (and (< 1 (length fs) 5) (prove (apply disj fs) sc))))    ; it is 0 or 1
      (let ((ms (parts (type-of o sc))))        ; or each of the types that it can have, one by one
        (and (pair? (cdr ms)) (or (length-known? o sc) (any? (lambda (m) (tagged? m 'such)) (parts t)))
             (every? (lambda (m)
                       (let ((sc (assume (list 'is o m) sc)))
                         (or (not sc)
                             (and (< (length (parts (type-of o sc))) (length ms))
                                  (has-type? o t sc)))))
                     ms)))
      ;; or it is a pair, and its parts have the types of the parts
      (and (short? o) (any? (lambda (u) (fits? u '(pair any any))) (types-of o sc))
           (any? (lambda (m)
                   (and (tagged? m 'pair) (has-type? (list 'car o) (second m) sc)
                        (has-type? (list 'cdr o) (third m) sc)))
                 (all-members t)))
      (let ((n (list 'length o)))       ; a list of length 0 is '(), and any other one is a pair
        (define (at-least n s) (prove (list 'ge (combine 1 s 1 (fixed (- n)))) sc))
        (and (length-known? o sc)
             (not (none? (meet (type-of o sc) 'null)))
             (cond ((at-least 1 (just n)) (has-type? o t (assume (list 'isnt o 'null) sc)))
                   ((and (fits-here? 'null t sc) (fits? (type-of o sc) (list-of 'any)))
                    (at-least 0 (combine -1 (just n) 1 (fixed 0))))
                   (else #f))))))
(define (length-known? o sc)            ; or something about it
  (or (any? (lambda (s) (assoc (list 'length o) (terms-of s)))
            (append (scope-sums sc) (append-map sums-in (append-map cdr (scope-choices sc)))))
      (and (tagged? o 'cdr) (length-known? (second o) sc))))
(define (short? o) (let next ((o o) (n 4))
                     (or (not (tagged? o 'car 'cdr)) (and (> n 0) (next (second o) (- n 1))))))
;; A step is car, cdr or #(record field changes? accessor).  If nobody knows what a record was made
;; for, its parts can be anything.
(define (part-type step t)
  (define (field m)
    (if (tagged? m 'rec) (seen (list-ref (field-types m) (vector-ref step 1)) #t) 'any))
  (join* (if (vector? step) (map field (kinds-in (meet t (owner step))))
             (map (if (eq? step 'car) second third) (pairs-in t)))))
(define (owner step)                    ; what has such a part
  (if (vector? step) (list 'rec (vector-ref step 0)) '(pair any any)))
;; t, as far as the values are pairs.  In some systems a promise is one, and nobody knows what is
;; in it.
(define (pairs-in t)
  (map (lambda (m) (if (tagged? m 'pair) m '(pair any any)))
       (kinds-in (meet t '(pair any any)))))

;;; Learning: (assume f sc) is the scope where f is so as well.  Or it is #f, if that cannot be with
;;; all that is known: then the program never gets there.
(define (assume f sc)
  (work!)
  (cond ((or (not sc) (eq? f failed)) sc)
        ((eq? (car f) 'and)
         (let ((ge? (lambda (f) (eq? 'ge (car f)))))
           (assume-sums (map second (filter ge? (cdr f)))
                        (fold assume sc (filter (lambda (f) (not (ge? f))) (cdr f))))))
        ((eq? (car f) 'or) (assume-one (cdr f) sc))
        ((eq? (car f) 'ge)
         (assume-sums (list (second f)) sc))
        ((tagged? (second f) 'values)
         (if (eq? (car f) 'is) (assume (for-each-value (cdr (second f)) (third f)) sc) sc))
        ((eq? (car f) 'is) (narrow (second f) (lambda (t) (meet t (third f))) sc))
        (else (assume-not (second f) (third f) sc))))
(define (assume-sums ss sc)             ; all at once, as `decide` takes long
  (let ((new (filter (lambda (s) (pair? (terms-of s))) ss)))
    (and sc (not (any? absurd? ss))
         (decide (map car (append-map terms-of new)) (fold with-sum sc new)))))
(define (for-each-value os t)           ; the values os are a t.  A (many A ...) in it says which
  (apply disj (map (lambda (m)          ; types come together
                     (if (and (tagged? m 'many) (= (length (cdr m)) (length os)))
                         (apply conj (map (lambda (o t) (list 'is o t)) os (cdr m)))
                         yes))
                   (parts t))))
(define (narrow o change sc)            ; change: from the type of o to a smaller one
  (if (tagged? o 'car 'cdr)
      (narrow (second o)
        (lambda (t)
          (join* (map (lambda (p)
                        (if (eq? (car o) 'car) (pair-type (change (second p)) (third p))
                            (pair-type (second p) (change (third p)))))
                      (pairs-in t))))
        sc)
      (let* ((ts (types-of o sc)) (t (change (car ts))))
        (if (equal? t (car ts)) sc
            ;; the type says more now, and so may what is known not to be
            (let ((t (minus t (cons 'or (append-map parts (nots-of o sc))))))
              (if (none? t) #f
                  (know-more o t (with-types o (cons t (filter (lambda (u) (not (fits? t u))) ts))
                                             sc))))))))
(define (know-more o t sc)              ; a condition on top becomes a fact about o
  (let ((sc (decide (list o) sc)))
    (cond ((and (or (tagged? o 'sum) (tagged? t 'such 'use)) (as-condition t))
           => (lambda (t) (assume (condition-of t o) sc)))
          ((and sc (about-order? o))
           (assume (disj (list 'isnt (third o) 'int) (list 'isnt (fourth o) 'int)
                         (if-whole o (eq? 'true (type-of o sc))))
                   sc))
          (meaning-of (what-it-means o t sc))
          (else sc))))
;;; What the answer o, (ask < a b), says if a and b are whole numbers.
(define (about-order? o) (and (tagged? o 'ask) (memq (second o) '(< <= =)) #t))
(define (if-whole o yes?)
  (let ((f (compare (second o) (->sum (third o)) (->sum (fourth o)))))
    (conj (list 'is (third o) 'int) (list 'is (fourth o) 'int) (if yes? f (opposite f)))))
;;; A test that the program defines.  (meaning-of (ask test o ...) yes? sc) says what is so if the
;;; answer is yes, or if it is no; or it is #f.  That can mention other answers, of the same test for a
;;; part of the data, and `looks` says how many of those are looked up in turn.
(define meaning-of #f)                  ; see steady.scm.  #f if no type of the program asks for a test
(define (set-meaning-of! f) (set! meaning-of f))
(define looks (make-parameter 1))
;; So many choices were settled, each by what the one before has said.  A test that goes down the numbers can
;; go on like this for ever: x is not 0, so it is about x - 1, and that is not 0 either ...
(define choices-deep (make-parameter 0))
(define supposing? (make-parameter #f)) ; are we only looking what would be if?
(define (supposed thunk) (if meaning-of (parameterize ((supposing? #t)) (thunk)) (thunk)))
(define (what-it-means o t sc)          ; the answer o is a t
  (let ((m (and sc (tagged? o 'ask) (not (supposing?)) (not (none? t))
                   (meaning-of o (eq? 'true (type-of o sc)) sc))))
    (if m (m (lambda (f) (assume f sc))) sc)))
(define (said-by-its-text? f sc)        ; f: about an answer.  It has one, so if it cannot be the other
  (let ((m (meaning-of (second f) (eq? 'isnt (car f)) sc)))
    (or (and m (m (lambda (f) (and (definite? f) (prove (opposite f) sc))))) (in-each-case? f sc))))
(define (in-each-case? f sc)            ; one of these is so, and the answer follows from each of them
  (define (about-it? g)
    (if (memq (car g) '(and or)) (any? about-it? (cdr g)) (equal? (second g) (second f))))
  (any? (lambda (c)
          (let ((sc (without-choice c sc)))
            (every? (lambda (g) (let ((sc (supposed (lambda () (assume g sc))))) (or (not sc) (prove f sc))))
                    (cdr c))))
        (filter about-it? (scope-choices sc))))
(define (definite? f) (if (memq (car f) '(and or)) (every? definite? (cdr f)) (not (eq? 'failed (car f)))))
(define (facts-about o new sc)          ; what is known of o, said of new, which is the same value
  (define (renamed f)
    (let ((g (changed-fact (lambda (x) (and (equal? x o) new)) (lambda (t) t) f)))
      (if (equal? f g) '() (list g))))
  (define (of-types tag l)
    (append-map (lambda (b)
                  (if (or (equal? o (car b)) (not (eq? b (assoc (car b) l)))) '()
                      (append-map (lambda (t) (renamed (list tag (car b) t))) (cdr b))))
                l))
  (append (of-types 'is (scope-types sc)) (of-types 'isnt (scope-nots sc))
          (append-map renamed (scope-choices sc))
          (append-map (lambda (s) (renamed (list 'ge s))) (scope-sums sc))))
(define (yes-to test . os) (list 'is (cons 'ask (cons test os)) 'true))
(define (compared-as op a b)            ; two numbers that need not be whole ones: only the answer counts
  (define (first? a b) (or (tagged? b 'sum) (and (integer? a) (integer? b) (< a b))))
  (case op
    ((>) (yes-to '< b a)) ((>=) (yes-to '<= b a))
    ((=) (if (first? a b) (yes-to '= a b) (yes-to '= b a))) (else (yes-to op a b))))
(define (condition-of t o)              ; for the value o of the type (such x A P)
  (let ((p (with-objects (list (cons (second t) o)) (fourth t)))
        (more (and (tagged? (third t) 'such 'use) (as-condition (third t)))))
    (if more (conj (condition-of more o) p) p)))
(define (assume-not o t sc)
  (define (for-the-variable o t)        ; what this says about the variable that o is a part of
    (case (tag o)
      ((car) (for-the-variable (second o) (list 'pair t 'any)))
      ((cdr) (for-the-variable (second o) (list 'pair 'any t)))
      (else (cons o t))))
  (let* ((new (narrow o (lambda (u) (minus u t)) sc)) (n (for-the-variable o t))
         (nots (if new (nots-of (car n) new) '())))
    (if (or (not new) (none? (meet (type-of o new) t)) (member (cdr n) nots)) new
        (decide (list (car n)) (with-nots (cons (cons (car n) (cons (cdr n) nots)) (scope-nots new))
                                   new)))))

;;; One of these is so.  What they all say about a variable is known at once.  The rest is kept,
;;; and is looked at again as soon as more is known about one of its variables.  How one choice goes
;;; with another is not looked at: there are too many ways to choose.
(define (assume-one fs sc)
  (let* ((alone (with-choices '() sc))
         (tried (filter (lambda (t) (and (cdr t) (possible? (car t) (cdr t))))
                        (supposed (lambda () (map-in-order (lambda (f) (cons f (assume f alone))) fs)))))
         (choice (cons 'or (map car tried))) (scopes (map cdr tried)))
    (cond ((null? tried) #f)
          ((null? (cdr tried)) (assume (caar tried) sc))
          ((or (memq alone scopes) (member choice (scope-choices sc))) sc)      ; nothing new
          (else
           (let* ((about (map (lambda (s) (learned-about s alone)) scopes))
                  (all (car about))     ; if another one says nothing of o, `in-one-of` sees that
                  (new (fold (lambda (o sc) (and sc (narrow o (in-one-of o scopes) sc))) sc all)))
             (cond ((not new) #f)
                   (else (with-choices (cons choice (scope-choices new)) new))))))))
(define (possible? f sc)                ; with the sums in f, and all that is known in sc?
  (let ((sums (sums-in f))) (or (null? sums) (not (impossible? sums sc 0)))))
(define (sums-in f)                     ; those that are at least 0 if f is so
  (case (car f) ((ge) (list (second f))) ((and) (append-map sums-in (cdr f))) (else '())))
(define (learned-about new old)         ; the variables that have better types in the scope new
  (let next ((l (scope-types new)) (os '()))
    (cond ((eq? l (scope-types old)) os)
          ((member (caar l) os) (next (cdr l) os))
          (else (next (cdr l) (cons (caar l) os))))))
(define (in-one-of o scopes)
  (lambda (t)
    (let ((u (join* (map (lambda (sc) (type-of o sc)) scopes)))) (if (fits? t u) t u))))
;; More is known about the variables os.  So the choices that mention one of them are looked at again.
(define (decide os sc)
  (define (about? f)
    (case (car f)
      ((and or) (any? about? (cdr f)))
      ((ge) (any? (lambda (t) (mentions-o? (car t))) (terms-of (second f))))
      (else (mentions-o? (second f)))))
  (define (mentions-o? x) (or (member x os) (and (pair? x) (any? mentions-o? (cdr x)))))
  (let ((near (if sc (filter about? (scope-choices sc)) '())))
    (define (again)
      (fold assume (with-choices (filter (lambda (f) (not (about? f))) (scope-choices sc)) sc) near))
    (cond ((null? near) sc)
          (meaning-of (parameterize ((choices-deep (+ 1 (choices-deep)))) (again)))
          (else (again)))))

;;; Showing: does the fact f follow from all that is known in sc?  A no only says that it was not
;;; found.  Types say it at once, or not.  And a sum is at least 0 if it cannot be below 0, with all
;;; that is known of its unknowns, and of the unknowns in that.
(define proof-steps 3000)
(define worker #f)                      ; who counts how much work this is
(define (set-worker! f) (set! worker f))
(define (work!) (if worker (worker)))
(define (at-most a b) (list 'ge (combine 1 b -1 a)))
(define (less a b) (at-most (combine 1 a 1 (fixed 1)) b))
(define (compare op a b)                ; two sums of whole numbers
  (case op
    ((<) (less a b)) ((<=) (at-most a b)) ((>) (less b a)) ((>=) (at-most b a))
    (else (conj (at-most a b) (at-most b a)))))
(define (compare-all op l)              ; each with the next one
  (if (null? (cdr l)) yes (conj (compare op (first l) (second l)) (compare-all op (cdr l)))))
(define (prove f sc)
  (work!)
  (or (not sc)
      (case (car f)
        ((and) (every? (lambda (f) (prove f sc)) (cdr f)))
        ((or) (let next ((fs (cdr f)) (sc sc))  ; one of them has to be so if the others are not
                (and (pair? fs)
                     (or (prove (car fs) sc)
                         (next (cdr fs) (supposed (lambda () (assume (opposite (car fs)) sc))))))))
        ((is) (or (has-type? (second f) (third f) sc)
                  (and (about-order? (second f))
                       (prove (if-whole (second f) (eq? 'true (third f))) sc))
                  (and meaning-of (tagged? (second f) 'ask) (eq? 'true (third f)) (said-by-its-text? f sc))))
        ((isnt) (or (none? (meet (type-of (second f) sc) (third f)))
                    (and (about-order? (second f))
                         (prove (if-whole (second f) (not (eq? 'true (third f)))) sc))
                    (and meaning-of (tagged? (second f) 'ask) (eq? 'true (third f)) (said-by-its-text? f sc))))
        ((ge) (or (not-negative? (second f) sc) (impossible? (list (second (opposite f))) sc 2)))
        (else #f))))
(define (not-negative? s sc)            ; at once: nothing in it is
  (and (<= 0 (constant-of s))
       (every? (lambda (t) (and (< 0 (cdr t)) (natural? (car t) sc))) (terms-of s))))
(define (natural? o sc)
  (cond ((size? o) #t)
        ((tagged? o 'times) (every? (lambda (o) (natural? o sc)) (cdr o)))
        (else (any? (lambda (t) (<= 0 (or (first (range-of (plain t))) -1)))
                    (cdr (or (assoc o (scope-types sc)) '(#f)))))))
(define (opposite f)
  (case (car f)
    ((and) (apply disj (map opposite (cdr f))))
    ((or) (apply conj (map opposite (cdr f))))
    ((is) (cons 'isnt (cdr f)))
    ((isnt) (cons 'is (cdr f)))
    ((ge) (list 'ge (combine -1 (second f) 1 (fixed -1))))   ; not s >= 0: then -s - 1 >= 0
    (else yes)))
(define (impossible? sums sc cases)     ; cases: so many choices are looked at both ways
  (let ((facts (related sums sc)))
    (define (either-way? c)             ; is it impossible with each part of the choice?
      (let ((sc (without-choice c sc)))
        (every? (lambda (f) (let ((sc (supposed (lambda () (assume f sc)))))
                              (or (not sc) (impossible? sums sc (- cases 1)))))
                (cdr c))))
    (define (against? s f)              ; at once: together they are a number below 0
      (and (= (length s) (length f))
           (or (null? (terms-of s))
               (and (= 0 (+ (cdar (terms-of s)) (cdar (terms-of f))))
                    (equal? (caar (terms-of s)) (caar (terms-of f)))))
           (absurd? (combine 1 s 1 f))))
    (or (any? (lambda (s) (any? (lambda (f) (against? s f)) facts)) sums)
        (let* ((answer (numbers-for facts))
               (choices (if (or (eq? 'none answer) (= cases 0)) '() (choices-about facts sc)))
               (e (or (and (pair? choices) answer (example answer)) '())))
          (or (eq? 'none answer)
              ;; if one part of a choice is so with these numbers, it does not help to look at it
              (any? either-way? (filter (lambda (c) (not (any? (lambda (f) (true-with? e f)) (cdr c))))
                                        choices)))))))
(define (true-with? e f)                ; f says something about sums, and it is so with the numbers e
  (case (car f)
    ((ge) (and (every? (lambda (o) (or (tagged? o 'times) (assoc o e))) (unknowns-in (second f)))
               (true-in? e (second f))))
    ((and) (every? (lambda (f) (true-with? e f)) (cdr f)))
    ((or) (any? (lambda (f) (true-with? e f)) (cdr f)))
    (else #f)))
(define places-asked-about '())         ; the last answers: (((sums . types) . answer) ...)
(define (nobody-gets-here? sc)
  (define (same? a) (and (eq? (caar a) (scope-sums sc)) (eq? (cdar a) (scope-types sc))))
  (let ((old (any? (lambda (a) (and (same? a) a)) places-asked-about)))
    (if old (cdr old)
        (let ((answer (impossible? (scope-sums sc) sc 0)))
          (set! places-asked-about
                (cons (cons (cons (scope-sums sc) (scope-types sc)) answer)
                      (first-ones places-asked-about (min 7 (length places-asked-about)))))
          answer))))
;; Are there numbers with which these sums are all at least 0?  `none`; or the answer of `solve`, if it
;; has found some; or #f if nobody knows.  A loop asks the same many times, so answers are kept.
(define kept-answers (make-vector 97 '()))
(define (numbers-for facts)
  (let* ((place (floor-remainder (fold (lambda (s n) (+ (* 3 n) (constant-of s) (length s))) 0 facts) 97))
         (old (assoc facts (vector-ref kept-answers place)))
         (e (and (not old) (any? (lambda (e) (and (every? (lambda (s) (true-in? e s)) facts) e))
                                 kept-examples))))
    (cond
      (old (cdr old))
      (e (set! kept-examples (cons e (filter (lambda (x) (not (eq? x e))) kept-examples)))
         (cons 'yes (lambda () e)))
      (else
        (let* ((answer (solve facts proof-steps))
               (numbers (case (car answer)
                          ((yes) answer)
                          ;; `solve` can be wrong, and its proof is read
                          ((no) (and (absurd? (conclusion (cdr answer) facts)) 'none))
                          (else #f))))
          (let next ((n (quotient steps-taken 25))) (if (> n 0) (begin (work!) (next (- n 1)))))
          (vector-set! kept-answers place
                       (cons (cons facts numbers)
                             (first-ones (vector-ref kept-answers place)
                                         (min 12 (length (vector-ref kept-answers place))))))
          (let ((e (and (pair? numbers) (example numbers))))
            (if e (set! kept-examples
                        (cons e (first-ones kept-examples (min 7 (length kept-examples)))))))
          numbers)))))
(define kept-examples '())              ; one that makes a wrong guess wrong does so for many others
(define (choices-about sums sc)         ; those that say something about these sums
  (define (in-them? x) (any? (lambda (s) (member x (unknowns-in s))) sums))
  (filter (lambda (c) (any? (lambda (s) (any? in-them? (unknowns-in s)))
                            (append-map sums-in (cdr c))))
          (scope-choices sc)))
(define (without-choice c sc)
  (with-choices (filter (lambda (d) (not (eq? c d))) (scope-choices sc)) sc))
;; For a complaint.  The first part of f that is not known in sc and is about numbers, or #f.  And
;; numbers for which all is true that is known, and f is not: ((object . number) ...), or #f.
(define (gap f sc)
  (case (car f)
    ((and) (and (pair? (cdr f))
                (or (gap (second f) sc) (gap (cons 'and (cddr f)) (assume (second f) sc)))))
    ((ge) (and (pair? (terms-of (second f))) (not (prove f sc)) f))
    ((or) (and (not (prove f sc)) f))
    ((is isnt) (if (tagged? (second f) 'ask) (and (not (prove f sc)) f) (gap-in-type f sc)))
    (else #f)))
(define (gap-in-type f sc)
  (case (car f)
    ((is) (any? (lambda (m)
                  (let ((m (as-condition m)) (o (second f)))
                    (and m (if (has-type? o (third m) sc) (gap (condition-of m o) sc)
                               (gap (list 'is o (third m)) sc)))))
                (all-members (third f))))
    (else #f)))
(define (numbers-against f sc)
  (define (all-sums f)
    (case (car f) ((ge) (list (second f))) ((and or) (append-map all-sums (cdr f))) (else '())))
  (define sums (all-sums f))
  (define (possible-with? e sc)
    (fold (lambda (b sc) (assume (list 'is (car b) (list 'num (cdr b))) sc)) sc e))
  (define tries 40)                     ; it is only a hint
  (let next ((sc (assume (opposite f) sc)) (cases 5))
    (and sc (> tries 0)
         (let* ((facts (related (append (map second (filter (lambda (f) (eq? 'ge (car f)))
                                                            (list (opposite f))))
                                        (filter (lambda (s) (any? (lambda (u) (shares? s u)) sums))
                                                (scope-sums sc)))
                                sc))
                (cs (if (> cases 0) (choices-about facts sc) '())))
           (if (pair? cs)
               (any? (lambda (g) (next (assume g (without-choice (car cs) sc)) (- cases 1)))
                     (cdr (car cs)))
               (let* ((a (begin (set! tries (- tries 1)) (solve facts proof-steps)))
                      (e (and (eq? 'yes (car a)) (example a))))
                 (and e (possible-with? e sc)
                      (fold (lambda (o e*)
                              (if (assoc o e*) e* (append e* (list (or (assoc o e) (cons o 0))))))
                            '() (filter (lambda (o) (not (tagged? o 'times)))
                                        (append-map unknowns-in sums))))))))))
(define (shares? s u) (let ((os (unknowns-in u))) (any? (lambda (o) (member o os)) (unknowns-in s))))
(define (related sums sc)               ; these, and all that has to do with their unknowns
  (let next ((new sums) (found '()) (left (scope-sums sc)) (seen '()))
    (if (null? new) found
        (let* ((os (fold (lambda (o os) (if (or (member o seen) (member o os)) os (cons o os)))
                         '() (append-map unknowns-in new)))
               (near? (lambda (s) (mentions-one? s os))))
          (next (append (filter near? left)
                        (append-map (lambda (o) (if (tagged? o 'times) '() (said-by-type o sc))) os))
                (append new found) (filter (lambda (s) (not (near? s))) left) (append os seen))))))
(define (said-by-type o sc)             ; the sums that are at least 0 because of what o is
  (define (from n) (combine 1 (just o) 1 (fixed (- n))))
  (define (up-to n) (combine -1 (just o) 1 (fixed n)))
  (define (bounds t)                    ; (lowest highest), or #f for one that nobody knows
    (case (tag t)
      ((or) (if (none? t) '(#f #f)      ; also behind a name
                (fold (lambda (t b)
                        (map (lambda (which a b) (and a b (which a b))) (list min max) (bounds t) b))
                      (bounds (second t)) (cddr t))))
      ((such) (bounds (third t))) ((use) (bounds (unfold t)))
      (else (range-of t))))
  (append (if (size? o) (about-size o sc) '())
      (append-map
       (lambda (t)
         (let ((b (bounds t)))
           (append (if (first b) (list (from (first b))) '())
                   (if (second b) (list (up-to (second b))) '())
                   (sums-of-type t o))))
       (types-of o sc))))
(define (sums-of-type t o)              ; what the conditions in t say of the value o
  (let ((c (and (tagged? t 'such 'use) (as-condition t)))) (if c (sums-in (condition-of c o)) '())))
;; The size of () is 0, and that of a pair is one more than that of its cdr.  But a type can say that each
;; cdr is a pair again, as T = (Pairof Integer T) does.  Then to count would take for ever (#1512).
(define (endless? t)                    ; does no list in t have an end?  A type can grow, so after
  (define seen '())                     ; a hundred steps the answer is yes
  (define (seen? t) (or (member t seen) (begin (set! seen (cons t seen)) (> (length seen) 100))))
  (let next ((t t))
    (let ((m (plain t)))
      (case (tag m)
        ((pair) (or (seen? m) (next (third m))))
        ((use) (or (seen? m) (next (unfold m))))
        ((or) (every? next (cdr m)))
        (else #f)))))
(define (length-by-type t)                    ; how long is a list of the type t, if all are equally long?
  (let next ((t t) (n 0))
    (let ((m (plain t)))
      (cond ((tagged? m 'pair) (next (third m) (+ n 1))) ((fits? m 'null) n) (else #f)))))
(define (about-size o sc)
  (define (is o k) (list (combine 1 (just o) -1 k) (combine -1 (just o) 1 k)))
  (define (one-more l)
    (is (list 'length l) (combine 1 (just (list 'length (list 'cdr l))) 1 (fixed 1))))
  (let* ((l (second o)) (t (type-of l sc)))
    (append (if (pair? l) (append-map (lambda (t) (sums-of-type t l)) (types-of l sc)) '())
            (cond ((tagged? t 'text) (is o (fixed (string-length (second t)))))
                  ((not (tagged? o 'length)) '())
                  ((length-by-type t) => (lambda (n) (is o (fixed n))))
                  ((and (fits? t '(pair any any)) (not (endless? t))) (one-more l))
                  (else '()))
            (if (and (tagged? o 'length) (tagged? l 'cdr)) (one-more (second l)) '()))))

(define nothing-known (make-scope '() '() '() '() '()))
