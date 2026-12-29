;;; Standard procedures for which a type alone would say too little.
(define (rule least most f)             ; (f es rs sc): the arguments, and a scope that knows them
  (lambda (e sc want)
    (count-arguments! e least most)
    (let* ((rs (side-by-side (lambda (e sc) (one-value-of e (look e sc #f))) (cdr e) sc))
           (inside (fold learn sc rs)))
      (if inside (also (apply conj (map result-after rs)) (f (cdr e) rs inside)) never))))
(define (count-arguments! e least most) ; most: or #f, if it takes any number
  (let ((n (length (cdr e))))
    (if (or (< n least) (and most (> n most)))
        (wrong (string-append "this takes " (counted least "argument")
                              (if (eqv? least most) "" " or more") " and gets "
                              (number->string n))))))

;; (path 'cdr 'car) is for cadr, as (cadr x) is (car (cdr x)).  Reading a field of a record is a
;; path with one step.  If the field can be changed, the next reading can give something else, and
;; so what is read gets no name.
(define (path . steps)
  (rule 1 1
    (lambda (es rs sc)
      (let next ((steps steps) (x (car es)) (r (car rs)) (sc sc))
        (if (null? steps) r
            (let* ((r (with-object x r)) (step (car steps)) (needed (owner step))
                   (r (if (good? r needed (learn r sc)) r
                          (with-object x (mismatch x r sc needed needed))))
                   (sc (learn r sc)) (part (list step (result-object r))))
              (if (not sc) never
                  (also (result-after r)
                    (next (cdr steps) (list step x)
                          (if (and (vector? step) (vector-ref step 2)) (value (type-of part sc))
                              (value-of part sc))
                          sc)))))))))
(define (pairs-never-change n)
  (rule n n
    (lambda (es rs sc)
      (wrong (list "here a pair never changes, because what a test said about it must stay true:"
                   "make a new list, or use a vector or a record")))))

;;; What tests say.
(define (answer then else) (make-result '(or true false) then else yes #f))
(define not-rule
  (rule 1 1 (lambda (es rs sc) (answer (result-else (car rs)) (result-then (car rs))))))
(define assert-rule (rule 1 1 (lambda (es rs sc) (also (result-then (car rs)) (value 'void)))))
(define (same-rule name)
  (rule 2 (if (eq? name '=) #f 2)
    (lambda (es rs sc)
      (if (eq? name '=)
          (for-each (lambda (e r) (if (not (good? r number sc)) (mismatch e r sc number number)))
                    es rs))
      (let ((answers (map (lambda (a b) (compared name a b))
                          (first-ones rs (- (length rs) 1)) (cdr rs))))
        (answer (apply conj (map result-then answers)) (apply disj (map result-else answers)))))))
(define number '(or int frac float complex))
;; name says that a and b are the same, or not.  If they are, one has all types that the other has,
;; as far as this name can tell.  If they are not, and one is known exactly, then the other is
;; something else.
(define (compared name a b)
  (define (one-way a b)                 ; what this says about a: (then else)
    (let ((o (result-object a)) (t (result-type b)))
      (if (not o) (list yes yes)
          (list (list 'is o (like name t))
                (if (known-exactly? name t) (list 'isnt o t) yes)))))
  (let ((x (one-way a b)) (y (one-way b a)) (s (whole-ones-compared '= a b (eq? name '=))))
    (answer (conj (first x) (first y) s)        ; eq? may say no to the same large number
            (conj (second x) (second y) (if (or (equal? s yes) (eq? name 'eq?)) yes (opposite s))))))
(define (whole-ones-compared op a b by-name?)    ; what a yes says about two whole numbers that have names
  (define (sum? r) (and (result-object r) (fits? (result-type r) 'int)))
  (cond ((and (sum? a) (sum? b)) (compare op (->sum (result-object a)) (->sum (result-object b))))
        ((and by-name? (result-object a) (result-object b))
         (compared-as op (result-object a) (result-object b)))
        (else yes)))
(define (answer-rule name)              ; what this test says of a value is all that is known of it
  (typed-rule name
    (lambda (r rs sc)
      (let ((f (apply yes-to name (map result-object rs))))
        (make-result (result-type r) (conj (result-then r) f) (conj (result-else r) (opposite f))
                     (result-after r) #f)))))
(define (known-exactly? name t)
  (case (tag t)
    ((null true false sym) #t)
    ((num) (not (eq? name 'eq?)))       ; a large number can be there twice, and then this says no
    ((text) (eq? name 'equal?))
    (else #f)))
(define (like name t)                   ; the type of all that can be the same as a t
  (define (same-number m)
    (if (tagged? m 'num 'nat 'byte 'int 'frac) (list 'or m 'float 'complex) number))
  (case name
    ((equal?) (roughly t))              ; what is in them can change later
    ((=) (join* (map same-number (kinds-in t))))
    (else t)))

;;; Whole numbers.  Each of these does what its type says, and then more is said of the result.
(define (typed-rule name more)          ; (more r rs sc): r is the result, and rs those of the
                                        ; arguments, and they all have names
  (lambda (e sc want)
    (let* ((args (map-in-order with-a-name (read-arguments (cdr e) sc)))
           (rs (map argument-result args)) (r (apply-to (value (type-in-table name)) args sc want)))
      (if (or (never? r) (memq #f rs)) r (more r rs (fold learn sc rs))))))
(define (compare-rule name op . other)  ; other: what the argument is compared with
  (typed-rule name
    (lambda (r rs sc)
      (let* ((rs (append rs other))
             (fs (map (lambda (a b) (whole-ones-compared op a b #t)) (first-ones rs (- (length rs) 1))
                      (cdr rs))))
        (if (member yes fs) r
            (make-result (result-type r) (apply conj (result-then r) fs)
                         (conj (result-else r) (opposite (apply conj fs))) (result-after r) #f))))))
(define zero (named-sum '(num 0) (fixed 0) (value '(num 0))))
(define (sum-rule name f)               ; f: from the sums of the arguments to a sum, or #f
  (typed-rule name
    (lambda (r rs sc)
      (let* ((ss (map (lambda (r) (->sum (result-object r))) rs))
             (s (and (every? (lambda (r) (fits? (result-type r) 'int)) rs) (f ss))))
        (cond ((not s) r)
              ((and (eq? f product) (= 2 (length ss)) (equal? (first ss) (second ss)))
               (also (at-most (fixed 0) s) (named-sum 'nat s r)))         ; a square
              ((and (fits? 'nat (result-type r)) (prove (list 'ge s) sc)) (named-sum 'nat s r))
              (else (named-sum (result-type r) s r)))))))
(define (sum-of-all ss) (fold (lambda (a s) (combine 1 s 1 a)) (fixed 0) ss))
(define (difference ss)
  (if (null? (cdr ss)) (combine -1 (car ss) 0 (fixed 0))
      (fold (lambda (a s) (combine 1 s -1 a)) (car ss) (cdr ss))))
(define (product ss) (fold (lambda (a s) (and s (multiply s a))) (fixed 1) ss))
(define (size-rule name)
  (typed-rule name
    (lambda (r rs sc) (named-sum (result-type r) (just (list name (result-object (car rs)))) r))))
;; q is the whole part of a/b, and b is more than 0.  So a - b*q is between 0 and b - 1; or, if a is
;; below 0 and q is not rounded down, between 1 - b and 0.
(define (quotient-rule name)
  (lambda (e sc want) ((quotient-named e name) e sc want)))
(define (quotient-named e name)
  (typed-rule name
    (lambda (r rs sc)
      (let* ((r (with-object e r)) (o (result-object r))
             (a (->sum (result-object (car rs)))) (b (->sum (result-object (cadr rs))))
             (whole (multiply b (just o))))
        (if (not (and whole (every? (lambda (r) (fits? (result-type r) 'int)) (first-ones rs 2))
                      (prove (less (fixed 0) b) sc)))
            r
            (let ((rest (combine 1 a -1 whole)))
              (also (conj (less rest b)
                          (if (or (eq? name 'floor-quotient) (prove (list 'ge a) sc))
                              (at-most (fixed 0) rest)
                              (less (combine -1 b 0 b) rest)))
                r)))))))
(define (sized-rule name size f)        ; f: from the arguments to a sum, or #f
  (typed-rule name (lambda (r rs sc) (of-that-size size (f size rs) r))))
(define (of-that-size size s r)         ; r, where the size of the value is s
  (if (or (not s) (never? r)) r
      (let ((x (fresh 'x)))
        (as-a (make-such x (plain (result-type r)) (compare '= (->sum (list size x)) s)) r))))
(define (one-more size rs)              ; of (cons x l), if l is a list
  (let ((s (all-together size (cdr rs)))) (and s (combine 1 s 1 (fixed 1)))))
(define (as-many-as-arguments name size)
  (lambda (e sc want)
    (of-that-size size (fixed (length (cdr e)))
                  (apply-to (value (type-in-table name)) (read-arguments (cdr e) sc) sc want))))
(define (all-together size rs)
  (and (every? (lambda (r) (and (result-object r) (fits? (result-type r) (cdr (assq size sizes))))) rs)
       (sum-of-all (map (lambda (r) (just (list size (result-object r)))) rs))))

;;; Procedures whose type depends on the arguments: on their number, or on what they are.
(define (type-rule least most type-for) ; type-for: from the arguments to the type
  (lambda (e sc want)
    (count-arguments! e least most)
    (let ((args (read-arguments (cdr e) sc)))
      (apply-to (as-a (type-for args) (value 'procedure)) args sc want))))
(define (for-each-of args result)       ; something of each of them.  result: from their types
  (let* ((ids (map (lambda (a) (fresh 'A)) args)) (ts (map (lambda (id) (list 'var id)) ids)))
    (make-fn ids ts #f (result ts) #f)))
(define (list-rule e sc want)
  (let* ((args (map-in-order with-a-name (read-arguments (cdr e) sc)))
         (rs (first-ones (map argument-result args) (min 8 (length args)))))
    (with-its-parts
     (with-known-parts e
       (apply-to (value (for-each-of args (lambda (ts) (fold pair-type 'null (reverse ts))))) args sc want)
       rs sc)
     rs)))
;; What tests have said of the values of rs is so of the first elements of the list r, too; and of
;; the rest of it, if that is another result, (with-known-parts e r (r1 . r2) sc).  That is said of
;; each once more, so with (cons x x) it doubles.  Hence only the first twenty facts of each.
(define (with-known-parts e r rs sc)
  (if (or (not meaning-of) (never? r)) r
      (let ((r (with-object e r)))
        (let next ((o (result-object r)) (rs rs) (fs '()))
          (define (about part r)
            (if r (cons (same-parts part (result-object r) (type-now r sc) 3)
                        (first-ones (facts-about (result-object r) part sc) 20))
                  '()))
          (cond ((null? rs) (also (apply conj fs) r))
                ((pair? rs) (next (list 'cdr o) (cdr rs) (append (about (list 'car o) (car rs)) fs)))
                (else (next o '() (append (about o rs) fs))))))))
(define (same-parts o p t depth)        ; o is p, a t.  Then the numbers in them are equal
  (cond ((none? t) yes)
        ((fits? t 'int) (compare '= (->sum o) (->sum p)))
        ((or (= depth 0) (not (fits? t '(pair any any)))) yes)
        (else (apply conj (map (lambda (step)
                                 (same-parts (list step o) (list step p) (part-type step t) (- depth 1)))
                               '(car cdr))))))
(define (cons-rule e sc want)
  ((typed-rule 'cons
     (lambda (r rs sc)
       (let* ((d (second rs)) (r (of-that-size 'length (one-more 'length rs) r))
              (r (with-its-parts (with-known-parts e r (cons (car rs) d) sc) (list (car rs)))))
         (if (or (never? r) (not (fits? (result-type d) 'int))) r
             (let ((r (with-object '(cons ...) r)))
               (with-this-part (list 'cdr (result-object r)) d r))))))
   e sc want))
(define (with-its-parts r rs)           ; the list r begins with the values of rs: the numbers among them
  (if (or (never? r) (not (any? measured? rs))) r       ; and the sizes are known by these names, too
      (let ((r (with-object '(list ...) r)))    ; see `new?` in calls.scm
        (let next ((o (result-object r)) (rs rs) (r r))
          (if (null? rs) r
              (next (list 'cdr o) (cdr rs) (with-this-part (list 'car o) (car rs) r)))))))
(define (measured? r) (and r (result-object r) (measures-of (result-type r))))
(define (with-this-part o p r)          ; the part o of r is the value of p, as far as numbers can say it
  (cond ((measured? p)
         => (lambda (fs)
              (also (apply conj (map (lambda (f) (compare '= (f o) (f (result-object p)))) fs)) r)))
        (else r)))
(define (values-rule e sc want)         ; the names of the arguments are good for the values too
  (let* ((args (map-in-order with-a-name (read-arguments (cdr e) sc))) (rs (map argument-result args))
         (one? (= 1 (length args)))
         (r (apply-to (value (for-each-of args (lambda (ts) (if one? (car ts) (cons 'many ts)))))
                      args sc want)))
    (if (or (never? r) (memq #f rs)) r
        (make-result (result-type r) (result-then r) (result-else r) (result-after r)
                     (if one? (result-object (car rs)) (cons 'values (map result-object rs)))))))
;; (map f l ...) and its relatives: f gets one element of each l.  read gives for an argument the
;; type of its elements, and that of the argument itself.  given is what f has to give, or #f if
;; that can be anything; and result is a procedure from this to the type of the result.
(define (each-rule read given result)
  (type-rule 2 #f
    (lambda (args)
      (if (< 50 (length args)) (wrong "so many lists at once take too long"))
      (let* ((ls (map read (cdr args))) (b (or given (list 'var (fresh 'B))))
             (f (make-fn '() (map first ls) #f b #f)))
        (define r (result b))
        (define size (find-size r))
        (define ids (map (lambda (l) (fresh 'l)) args))
        (if (not size)
            (make-fn (type-variables (list b ls)) (cons f (map second ls)) #f r #f)
            ;; what comes of it is as long as the shortest of them
            (let* ((x (fresh 'x)) (each (lambda (op)
                                          (map (lambda (id) (compare op (just (list size x))
                                                                        (just (list size id))))
                                               (cdr ids)))))
              (make-fn (type-variables (list b ls)) (cons f (map second ls)) #f
                       (make-such x r (conj (apply conj (each '<=)) (apply disj (each '>=)))) #f ids)))))))
(define (find-size t) (any? (lambda (s) (and (fits? t (cdr s)) (car s))) sizes))
(define (elements-of-list a) (let ((v (list 'var (fresh 'A)))) (list v (list-of v))))
(define (elements-of-string a) '(char string))
(define (elements-of-vector a)          ; it is only read, so it can be any vector
  (let ((ms (if (argument-result a) (kinds-in (result-type (argument-result a))) '())))
    (if (and (pair? ms) (every? (lambda (m) (tagged? m 'vec 'vector)) ms))
        (list (join* (map (lambda (m) (if (eq? m 'vector) 'any (second m))) ms)) 'vector)
        (let ((v (list 'var (fresh 'A)))) (list v (list 'vec v))))))
;; If it is known what is in the vector, a complaint about the index does not change that.
(define vector-ref-rule
  (type-rule 2 2
    (lambda (args)
      (let* ((t (type-in-table 'vector-ref)) (r (argument-result (car args)))
             (ms (if r (kinds-in (result-type r)) '())))
        (if (and (= 1 (length ms)) (tagged? (car ms) 'vec)) (second t) t)))))
;; A promise is given back as it is.
(define make-promise-rule
  (type-rule 1 1
    (lambda (args)
      (let* ((r (argument-result (car args))) (ms (if r (kinds-in (result-type r)) '()))
             (id (fresh 'A)) (a (list 'var id)))
        (define (gives p a) (make-fn (list id) (list p) #f (list 'own 'Promiseof a) #f))
        (cond ((and (not r) (not (form-of? (argument-expression (car args)) 'lambda 'case-lambda)))
               (gives 'any 'any))       ; a lambda is in it, and nobody knows what else it can be
              ((every? (lambda (m) (apart? m '(own Promiseof))) ms) (gives a a))
              ((every? promise-type? ms) (gives (list 'own 'Promiseof a) a))
              (else (gives 'any 'any)))))))

;; (call/cc f): f gets a procedure that never comes back.  What it is given becomes the value of
;; this expression, and that is all it may be given.
(define (escape-rule e sc want)
  (if (not (= 2 (length e)))
      (wrong (string-append "this takes 1 argument and gets " (number->string (- (length e) 1)))))
  (if (not want)
      (wrong (list "nobody has said what this can give, and so not what its continuation may be"
                   "given: say it with (ann (call/cc ...) type)")))
  (let ((escape (make-fn '() (if (tagged? want 'many) (cdr want) (list want)) #f none #f)))
    (also (result-after (look (second e) sc (make-fn '() (list escape) #f want #f)))
      (value want))))
;; (append l ...).  What is known of the lists stays known: how they begin, and that one of them is
;; not empty.
(define (append-rule e sc want) (appended (read-arguments (cdr e) sc) sc want))
(define (appended args sc want)
  (define (onto t rest)                 ; the type of a list of type t, and then one of type rest
    (let* ((l (beginning t)) (more (second l)) (all (join more (elements rest))))
      (fold pair-type
            (cond ((none? more) rest)
                  ((none? (meet rest 'null)) (pair-type all (list-of all)))
                  (else (list-of all)))
            (reverse (first l)))))
  (define (list? r) (and r (fits? (result-type r) any-list)))
  (let* ((args (map-in-order with-a-name args)) (rs (reverse (map argument-result args)))
         (r (apply-to (value (type-in-table 'append)) args sc want)))
    (if (or (never? r) (null? rs) (not (every? list? rs))) r
        (let ((t (fold onto (result-type (car rs)) (map result-type (cdr rs)))))
          (of-that-size 'length (all-together 'length rs)
                        (if (fits? t (result-type r)) (as-a t r) r))))))
(define any-list (list-of 'any))
;; What is known of a list of type t: (types more).  It begins with elements of these types, and all
;; others are of the type more, which is none if there are no others.
(define (beginning t)
  (let next ((t t) (front '()))
    (let ((ms (kinds-in t)))
      (if (and (= 1 (length ms)) (tagged? (car ms) 'pair) (< (length front) 100))
          (next (third (car ms)) (cons (second (car ms)) front))
          (list (reverse front) (elements t))))))
(define (elements t)                    ; of any list of the type t
  (define a (fresh 'A))
  (result-type (apply-type (make-fn (list a) (list (list-of (list 'var a))) #f (list 'var a) #f)
                           (list (make-argument 'list #f (value t))) start #f)))
;; (apply f x ... l) calls f with each x and with each element of l.  If nobody knows how many that
;; are, f has to take any number of them.
(define (apply-rule e sc want)
  (count-arguments! e 2 #f)
  (let* ((args (read-arguments (cdr e) sc)) (before complaints)
         (l (held-against any-list (last args) '() sc)) (after (learn l sc)))
    (cond ((not (eq? before complaints)) (value (or want 'any)))
          ((not after) (for-each look-at-it-too args) never)
          (else (also (result-after l) (apply-to-list e args l after want))))))
(define (apply-to-list e args l sc want)        ; l: the result for the list, the last of the args
  (let* ((b (beginning (counted-list (result-type l) (result-object l) sc)))
         (more (second b)) (n (length (first b)))
         (element (lambda (i t o)
                    (make-argument (let ((x (last e)))
                                     (cond ((= i 0) (list 'car x)) ((= i 1) (list 'cadr x))
                                           (else (list 'list-ref x i))))
                                   #f (if o (named o t) (value t)))))
         (known (append (first-ones (cdr args) (- (length args) 2))
                        (map element (numbers-below n) (first b)
                             (places-in (result-object l) (numbers-below n)))))
         (f (made-for-arguments (car args) known (if (none? more) #f more) want)))
    (if (none? more) (apply-to f known sc want)
        (apply-to (as-a (open-ended (result-type f) (length known) (last e) more) f)
                  (append known (list (element n more #f))) sc want))))
;; The type t of the list o, or a better one if a test has said how many elements there are.
(define (counted-list t o sc)
  (let* ((b (beginning t)) (more (second b)))
    (define (with k)                    ; so many of the others
      (fold pair-type 'null (append (map (lambda (i) more) (numbers-below k)) (reverse (first b)))))
    (or (and o (not (none? more)) (length-known? o sc)
             (any? (lambda (k) (and (has-type? o (with k) sc) (with k))) (numbers-below 6)))
        t)))
(define (places-in l is)                ; what is there in the list l, or #f if that has no name
  (define (place l i) (if (= i 0) (list 'car l) (place (list 'cdr l) (- i 1))))
  (map (lambda (i) (and l (place l i))) is))
(define (numbers-below n) (if (= n 0) '() (append (numbers-below (- n 1)) (list (- n 1)))))
;; The result for a procedure that gets these arguments, and maybe more of a type.  If a lambda
;; makes it, that learns from them what its parameters are.
(define (made-for-arguments f args more want)
  (define (type a)
    (result-type (or (argument-result a) (look (argument-expression a) (argument-scope a) #f))))
  (or (argument-result f)
      (look (argument-expression f) (argument-scope f)
            (make-fn '() (map type args) more (or want 'any) #f))))
;; What of the procedure type t takes n arguments and then any number more.
(define (open-ended t n l more)
  (define (needed f) (- (length (fn-params f)) n))      ; so many elements l has to have
  (define (of m)
    (let* ((fs (filter fn-rest (case (tag m) ((fn) (list m)) ((both) (cdr m)) (else '()))))
           (open (filter (lambda (f) (<= (needed f) 0)) fs)))
      (cond ((not (tagged? m 'fn 'both)) m)
            ((pair? open) (if (null? (cdr open)) (car open) (cons 'both open)))
            ((pair? fs)
             (let ((k (apply min (map needed fs))))
               (wrong (list (code l) "has to have at least" (counted k "element")
                            "here, and nobody knows whether it does")
                      (list "a test helps:" (code (at-least k l))))))
            (else
             (wrong (list "nobody knows how many elements" (code l) "has, and this does not take"
                          "any number of" (code (show more))))))))
  (join* (map of (kinds-in t))))
(define (at-least k l)                  ; the test whether the list l has k elements
  (let next ((k k) (l l) (tests '()))
    (cond ((> k 0) (next (- k 1) (list 'cdr l) (cons (list 'pair? l) tests)))
          ((null? (cdr tests)) (car tests))
          (else (cons 'and (reverse tests))))))
(define (receive-rule e sc want)        ; (call-with-values giver taker)
  (count-arguments! e 2 2)
  (let* ((args (read-arguments (cdr e) sc)) (taker (second args)))
    (define (procedure a look-at)
      (or (argument-result a) (text-of (argument-expression a) (argument-scope a)) (look-at a)))
    (define (giver a) (look (argument-expression a) (argument-scope a) #f))
    (let ((r (with-object 'value (apply-to (procedure (first args) giver) '() sc #f))))
      (if (never? r) (begin (look-at-it-too taker) never)
          (also (result-after r)
            (let ((args (map (lambda (v) (make-argument (list (second e)) sc v))
                             (each-value r (second e)))))
              (apply-to (procedure taker (lambda (a) (made-for-arguments a args #f want)))
                        args (learn r sc) want)))))))
;; (exact (round x)) is a whole number, but the type of (round x) does not say so.
(define (exact-rule e sc want)
  (count-arguments! e 1 1)
  (let ((x (second e)))
    (apply-to (value (if (and (pair? x) (any? (lambda (name) (standard? (car x) name sc))
                                              '(floor ceiling truncate round)))
                         '(fn () ((or int frac float)) #f int #f)
                         (type-in-table 'exact)))
              (read-arguments (cdr e) sc) sc want)))
