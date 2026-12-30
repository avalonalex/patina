;;; The border.  (typed (export f ...) form ...) gives f ... to code that nobody has checked.  What
;;; comes in from there is looked at when it comes in.  What goes out has been checked; but a
;;; procedure lets more come in later, so it goes out in a wrapper.  So only the outside can be at
;;; fault.  See chapter 16 of docs/TYPED_LIBRARY.md.
;;;
;;; A guard for a type is (test . wrap).  (test v env) tells whether v is in the type, as far as one
;;; can see that without a call.  (wrap v env who) is what to pass on; wrap is #f where that is v
;;; itself.  Conditions mention other values: env has those of parameters, ((number . value) ...).
;;; who is for messages, and says what v is: a name, or a list of words and names.
(define (always v env) #t)
(define nothing-to-do (cons always #f))
(define (pass g v env who) (if (cdr g) ((cdr g) v env who) v))
(define (words . parts)                 ; a message, as a string
  (define (say x) (cond ((string? x) (display x)) ((pair? x) (for-each say x)) (else (print x 400))))
  (let ((p (open-output-string)))
    (parameterize ((current-output-port p)) (say parts))
    (get-output-string p)))
(define (type-in-words t)
  (let ((p (open-output-string)))
    (parameterize ((current-output-port p)) (print (show t) 400))
    (get-output-string p)))
(define (blame who t v) (error (words "typed: " who " has to be " (type-in-words t) ", and it is") v))
(define (sealed v env who)              ; nobody knows what this procedure takes
  (if (not (procedure? v)) v
      (lambda xs
        (error (words "typed: " who " is a procedure, and no type line says what it takes, so nobody can call it")))))
(define (inside who) (if (and (pair? who) (equal? "something in " (car who))) who (list "something in " who)))

;; in?: does the value come in, or does it go out?  What a guard needs of the program it gets from
;; these: (test-of id) is the test of a record type, (reader-of id i) reads its field i, and
;; (value-of o) is a thunk for what a variable of the program holds, or for a test that a condition
;; asks for; or #f, if there is none.
;; (cannot! type why) says that there is no guard.
(define (guard-for t in? test-of reader-of value-of cannot!)
  (define whole-type t)
  (define open '())                     ; the guards of types with a name: they can mention themselves
  (define bound '())                    ; the numbers that env has a value for
  (define (test p) (cons (lambda (v env) (p v)) #f))
  (define (refuse t . why) (cannot! t why) nothing-to-do)
  ;; Record and the like have no test.  Where such a value goes out, it is known to be one of them if
  ;; it is nothing else; `as-seen` takes care that it need not be known which one.
  (define (nothing-else t in?)
    (if in? (refuse t "there is no test for it")
        (test (lambda (v) (not (or (pair? v) (procedure? v) (any? (lambda (p) ((cdr p) v)) atom-tests)))))))
  ;; The types of a union are tried one after the other, and they can have the same parts: in
  ;; (U (List E 'a) (List E 'b)) both want to know whether the car is an E.  If each looked for itself,
  ;; a tree would take twice as long for each level.  So a union puts (seen (guard value answer) ...)
  ;; in front of env, and the guards of all that can be large note there what they have found.
  (define (seen? env) (and (pair? env) (eq? 'seen (caar env))))
  (define guards '())                   ; (in? . type) for each of these
  (define too-large? (size-counter 3000))    ; all types in `open` together
  (define (noted t in? look)
    (define new (cons in? t))
    (define guard (cond ((member new guards) => car) (else (set! guards (cons new guards)) new)))
    (lambda (v env)
      (if (not (seen? env)) (look v env)
          (let ((old (any? (lambda (x) (and (eq? guard (first x)) (eqv? v (second x)) x)) (cdar env))))
            (if old (third old)
                (let ((answer (look v (cdr env))))
                  (set-cdr! (car env) (cons (list guard v answer) (cdar env)))
                  answer))))))
  (define (go t in?)
    (define (part t) (go t in?))
    (define (once wrap? make)
      (define key (cons in? t))
      (cond ((assoc key open) => cdr)
            ((too-large? t) (refuse whole-type "it has too many different parts"))
            (else
             (let* ((whole #f)
                    (g (cons (noted t in? (lambda (v env) ((car whole) v env)))
                             (and wrap? (lambda (v env who) (pass whole v env who))))))
               (set! open (cons (cons key g) open))
               (set! whole (make))
               g))))
    (case (tag t)
      ((any void) (cons always (and (not in?) sealed)))         ; a Void can be anything
      ((var) nothing-to-do)             ; it comes from the outside, and goes back as it came
      ((num sym) (test (lambda (v) (eqv? v (second t)))))
      ((text) (test (lambda (v) (and (string? v) (string=? v (second t))))))
      ((pair)
       (let* ((a (part (second t))) (d (part (third t))))
         (cons (lambda (v env) (and (pair? v) ((car a) (car v) env) ((car d) (cdr v) env)))
               (and (or (cdr a) (cdr d))
                    (lambda (v env who)
                      (let ((x (pass a (car v) env (inside who))) (y (pass d (cdr v) env (inside who))))
                        (if (and (eq? x (car v)) (eq? y (cdr v))) v (cons x y))))))))
      ((vec)
       (if (secret? (second t) in?)
           (refuse t "a vector cannot be shared and have its elements wrapped")
           (let ((a (part (second t))))
             (cons (noted t in?
                          (lambda (v env)
                            (and (vector? v)
                                 (let next ((i 0))
                                   (or (= i (vector-length v))
                                       (and ((car a) (vector-ref v i) env) (next (+ i 1))))))))
                   #f))))
      ((or) (union-guard t in?))
      ((use)
       (if (list-type? t)
           (let ((a (part (third t))))
             (cons (noted t in? (lambda (v env) (and (list? v) (every? (lambda (v) ((car a) v env)) v))))
                   (and (cdr a)
                        (lambda (v env who)
                          (let ((new (map (lambda (v) (pass a v env (inside who))) v)))
                            (if (every? (lambda (p) (eq? (car p) (cdr p))) (map cons v new)) v new))))))
           (once (wrapped? t in?) (lambda () (part (unfold t))))))
      ((rec) (record-guard t in? once))
      ((such)
       (set! bound (cons (second t) bound)) ; what goes out is looked at before it is wrapped
       (let* ((g (part (third t))) (so? (fact-test (fourth t))))
         (cons (lambda (v env) (and ((car g) v env) (so? (cons (cons (second t) v) env)))) (cdr g))))
      ((fn both)
       (let ((arrows (if (tagged? t 'fn) (list t) (cdr t))))
         ;; Outside nobody keeps the promise of a type variable: such a procedure can look at what it gets.
         (if in? (for-each (lambda (f)
                             (if (pair? (fn-vars f)) (refuse f "nobody can see that a procedure works for every type")))
                           arrows))
         (if (unclear? arrows (lambda (f g) (and (both-take? f g) (not (same-for-both? f g in?)))))
             (refuse t "one cannot see which of these types a call goes by"))
         (cons (lambda (v env) (procedure? v)) (wrapper arrows in?))))
      ((procedure) (cons (lambda (v env) (procedure? v)) (and (not in?) sealed)))
      ((param) (refuse t "one can give a parameter object other values, and no guard sees that:" "let a procedure read it"))
      ((own)
       (cond ((and (promise-type? t) (or (null? (cddr t)) (member (third t) (list 'any unknown))))
              (test promise?))
             ((and (not in?) (not (if (promise-type? t) (secret? (third t) in?) (carries? t))))
              (if (promise-type? t) (test promise?) nothing-to-do))
             ((promise-type? t) (refuse t "nobody can see what a promise will give: take a procedure without arguments"))
             (else (refuse t "there is no test for it"))))
      (else (let ((p (assq t atom-tests)))
              (if p (test (cdr p)) (nothing-else t in?))))))
  (define (union-guard t in?)
    (define (last? t) (memq t '(void any)))     ; they can look like anything
    (define ts (append (filter (lambda (t) (not (last? t))) (cdr t)) (filter last? (cdr t))))
    ;; The test must tell what to wrap, and how.
    (if (unclear? ts (lambda (t u) (and (or (wrapped? t in?) (wrapped? u in?))
                                        (wrapped? (meet (as-seen t) (as-seen u)) in?))))
        (refuse t "one cannot see which of these types a procedure has")
        (let ((gs (map-in-order (lambda (t) (go t in?)) ts)))
          ;; To look at all of a tree for each type of it, and again for each of its parts, takes too
          ;; long.  So first comes what one sees at once.  And `known` is for what has been looked at.
          (define (possible v) (map cdr (filter (lambda (p) (can-be? (car p) v)) (map cons ts gs))))
          (define (first-of gs v env)
            (let ((env (if (or (seen? env) (null? gs) (null? (cdr gs))) env (cons (list 'seen) env))))
              (any? (lambda (g) (and ((car g) v env) g)) gs)))
          (define (the-one v env) (first-of (possible v) v env))
          (define (known v env)
            (let ((left (possible v)))
              (cond ((null? left) nothing-to-do) ((null? (cdr left)) (car left)) (else (first-of left v env)))))
          (cons (lambda (v env) (and (the-one v env) #t))
                (and (any? cdr gs)
                     (lambda (v env who) (pass (or (known v env) nothing-to-do) v env who)))))))
  (define (unclear? ts two)             ; is there a pair of them for which `two` says yes?
    (and (pair? ts) (or (any? (lambda (u) (two (car ts) u)) (cdr ts)) (unclear? (cdr ts) two))))
  ;; A procedure can have several types at once.  If a call fits two of them, then what is to be done
  ;; must be the same for both.  From outside its results have to be in both, and that can be seen,
  ;; unless there is something to wrap.
  (define (both-take? f g)
    (define (nth f i) (if (< i (length (fn-params f))) (list-ref (fn-params f) i) (fn-rest f)))
    (define (takes? f n) (if (fn-rest f) (<= (length (fn-params f)) n) (= (length (fn-params f)) n)))
    (any? (lambda (n)
            (and (takes? f n) (takes? g n)
                 (every? (lambda (i) (not (none? (meet (as-seen (nth f i)) (as-seen (nth g i))))))
                         (numbers-below n))))
          (numbers-below (+ 2 (length (fn-params f)) (length (fn-params g))))))
  (define (same-for-both? f g in?)
    (define (inputs f) (cons (fn-rest f) (fn-params f)))
    (define (either? p) (or (p f) (p g)))
    (and (or (equal? (fn-result f) (fn-result g))
             (not (or (either? (lambda (f) (wrapped? (fn-result f) in?)))
                      (and in? (either? (lambda (f) (any? unseen? (inputs f))))))))
         (or (equal? (inputs f) (inputs g))
             (not (either? (lambda (f) (any? (lambda (t) (wrapped? t (not in?))) (inputs f))))))))
  (define (can-be? t v)                 ; as far as one sees at once
    (case (tag t)
      ((num sym) (eqv? v (second t)))
      ((text) (and (string? v) (string=? v (second t))))
      ((pair) (and (pair? v) (can-be? (second t) (car v)) (can-be? (third t) (cdr v))))
      ((or) (any? (lambda (t) (can-be? t v)) (cdr t)))
      ((such) (can-be? (third t) v))
      ((use) (or (not (list-type? t)) (null? v) (pair? v)))
      ((vec) (vector? v))
      ((fn both procedure) (procedure? v))
      (else (let ((p (assq t atom-tests))) (or (not p) ((cdr p) v))))))
  ;; That the fields of a record fit was seen to when it was made.  But with parameters there are
  ;; records of the same type that do not fit this one.
  (define (record-guard t in? once)
    (let* ((id (second t)) (is? (test-of id)) (types (field-types t)))
      (define (field type as-written i)
        (define reader (reader-of id i))
        (cond ((equal? type as-written) nothing-to-do)          ; it does not depend on the parameters
              ((secret? type in?)
               (refuse t "a record cannot be shared and have its fields wrapped:"
                       "write a type without variables for the procedures in it"))
              ((not reader) (refuse t "a macro has made what reads its fields"))
              (else (let ((g (go type in?))) (cons (lambda (v env) ((car g) (reader v) env)) #f)))))
      (cond ((not is?) (refuse t "I see no test for this record"))
            ((or (null? (cddr t)) (member unknown (cddr t))) (test is?))
            (else
             (once #f
               (lambda ()
                 (let ((fields (map-in-order (lambda (l) (apply field l))
                                 (map list types (as-defined id) (numbers-below (length types))))))
                   (cons (lambda (v env) (and (is? v) (every? (lambda (f) ((car f) v env)) fields)))
                         #f))))))))
  ;; A clause is what has to be done for one type of a procedure: (type guards rest results together
  ;; test).  results are ((type . guard) ...), one for each value.  together is there if several
  ;; values have to fit each other.
  (define (clause-for f in?)
    (define (other-way t) (go t (not in?)))
    (define manys (filter (lambda (m) (tagged? m 'many)) (parts (fn-result f))))
    (define (with-guard t) (cons t (go t in?)))
    (define test (and in? (fn-test f)))
    (set! bound (append (fn-names f) bound))
    (if (and (pair? manys)
             (not (and (= (length manys) (length (parts (fn-result f))))
                       (every? (lambda (m) (= (length m) (length (car manys)))) manys))))
        (refuse f "it does not always give the same number of values"))
    ;; What a type variable is, nobody knows but the outside.  So a yes can be taken as it is, and a no
    ;; would say that something is not in it.
    (cond ((and test (any? carries? test)) (refuse f "nobody can see whether this test is right"))
          ((and test (any? can-stop-being? test))
           (refuse f "this test can only see what is in it now, and somebody can write into it later"))
          ((and test (pair? (type-variables (second test))))
           (refuse f "nobody can see whether a no of this test is right.  Then let only its yes say something:"
                   (words "(-> ... Boolean : " (type-in-words (first test)) " / Nothing)"))))
    (let* ((guards (map-in-order other-way (fn-params f))) (rest (and (fn-rest f) (other-way (fn-rest f)))))
      (list f guards rest
            (map-in-order with-guard (cond ((null? manys) (list (fn-result f)))
                                           ((null? (cdr manys)) (cdar manys))
                                           (else (apply map join-all (map cdr manys)))))
            (and in? (pair? manys) (pair? (cdr manys))
                 (map-in-order (lambda (m) (map-in-order (lambda (t) (go t in?)) (cdr m))) manys))
            (and test (map-in-order (lambda (t) (go t #t)) test)))))
  (define (join-all . ts) (join* ts))
  (define (wrapper arrows in?)          ; for a procedure that has all these types
    (define clauses (map-in-order (lambda (f) (clause-for f in?)) arrows))
    (define (numbers-of c)              ; of its parameters, for env
      (let ((ids (fn-names (car c)))) (if (null? ids) (map (lambda (p) #f) (fn-params (car c))) ids)))
    (define (fits? c xs env)
      (let next ((ids (numbers-of c)) (gs (second c)) (xs xs) (env env))
        (cond ((null? gs)
               (if (third c) (every? (lambda (x) ((car (third c)) x env)) xs) (null? xs)))
              ((null? xs) #f)
              (else (and ((caar gs) (car xs) env)
                         (next (cdr ids) (cdr gs) (cdr xs) (cons (cons (car ids) (car xs)) env)))))))
    (define (takes? c n)
      (let ((k (length (second c)))) (if (third c) (<= k n) (= k n))))
    (define (call c f xs env who)
      (define (argument g t x env i)
        (let ((who (list "argument " (number->string i) " of " who)))
          (if (not (or in? ((car g) x env))) (blame who t x))
          (pass g x env who)))
      (define (number-is-wrong)
        (error (words "typed: " who " has the type " (type-in-words (car c))
                      ", and gets another number of arguments:") xs))
      (let next ((ids (numbers-of c)) (ts (fn-params (car c))) (gs (second c)) (rest xs) (env env)
                 (out '()) (i 1))
        (cond ((and (pair? gs) (pair? rest))
               (let ((new (argument (car gs) (car ts) (car rest) env i)))
                 (next (cdr ids) (cdr ts) (cdr gs) (cdr rest) (cons (cons (car ids) (car rest)) env)
                       (cons new out) (+ i 1))))
              ((or (pair? gs) (and (pair? rest) (not (third c)))) (number-is-wrong))
              ((pair? rest)
               (let ((new (argument (third c) (fn-rest (car c)) (car rest) env i)))
                 (next '() '() '() (cdr rest) env (cons new out) (+ i 1))))
              (else (give c f (reverse out) xs env (list "the result of " who))))))
    (define (give c f xs before env who)        ; before: the arguments as they came
      (define results (fourth c))
      (define test (list-ref c 5))
      (define (wrong-value v) (blame who (fn-result (car c)) v))
      (define (look-at vs)              ; at what comes in
        (if (not (= (length vs) (length results)))
            (error (words "typed: " who " has to be " (type-in-words (fn-result (car c)))
                          ", and the number of values is") (length vs)))
        (for-each (lambda (r v) (if (not ((cadr r) v env)) (blame who (car r) v))) results vs)
        (if (and (list-ref c 4)
                 (not (any? (lambda (gs) (every? (lambda (p) ((caar p) (cdr p) env)) (map cons gs vs)))
                            (list-ref c 4))))
            (wrong-value vs))
        (if test
            (let ((inside? ((car (if (car vs) (first test) (second test))) (car before) env)))
              (if (not (if (car vs) inside? (not inside?)))
                  (error (words "typed: " who " has to say whether argument 1 is"
                                " " (type-in-words (first (fn-test (car c)))) ", and for this one it is wrong:")
                         (car before))))))
      (if (and (not in?) (not (any? cddr results)))
          (apply f xs)                  ; still a tail call
          (call-with-values (lambda () (apply f xs))
            (lambda vs
              (cond ((and in? (not test) (eq? 'void (fn-result (car c)))) (if (pair? vs) (car vs)))
                    (else
                     (if in? (look-at vs))
                     (apply values (map (lambda (r v) (pass (cdr r) v env who)) results vs))))))))
    (lambda (f env who)
      ;; One from outside has to have all these types, and nobody knows for which one it is called now.
      ;; So what it gives is looked at for each type that takes the arguments.
      (define (as-all-of clauses)
        (fold (lambda (c f) (lambda xs (if (fits? c xs env) (call c f xs env who) (apply f xs)))) f
              clauses))
      (if (null? (cdr clauses)) (lambda xs (call (car clauses) f xs env who))
          (lambda xs
            (let ((c (any? (lambda (c) (and (fits? c xs env) c)) clauses)))
              (cond ((not c)
                     (let ((cs (filter (lambda (c) (takes? c (length xs))) clauses)))
                       (if (and (pair? cs) (null? (cdr cs)))
                           (call (car cs) f xs env who)     ; and that one finds what is wrong
                           (error (words "typed: " who " has the type " (type-in-words (cons 'both arrows))
                                         ", and nothing in it fits these arguments:") xs))))
                    (in? (apply (as-all-of clauses) xs))
                    (else (call c f xs env who))))))))
  ;; Conditions.  Each is read once, when the guard is made, and becomes a procedure that gets env.
  (define (fact-test p)
    (case (car p)
      ((and) (let ((ps (map-in-order fact-test (cdr p)))) (lambda (env) (every? (lambda (p) (p env)) ps))))
      ((or) (let ((ps (map-in-order fact-test (cdr p)))) (lambda (env) (any? (lambda (p) (p env)) ps))))
      ((ge) (let ((n (sum-at (second p)))) (lambda (env) (<= 0 (n env)))))
      (else
       (let* ((o (value-at (second p))) (is? (eq? 'is (car p)))
              (g (cond ((carries? (third p)) (refuse (third p) "a condition mentions it, and there is no test for it"))
                       ((and (not is?) (somewhere? (lambda (t) (or (tagged? t 'var 'void) 'inside)) (third p)))
                        (refuse (third p) "a condition says that something is not in it, and nobody can see that"))
                       ((can-stop-being? (third p))
                        (refuse (third p) "a condition can only see what is in it now, and somebody can write into it later"))
                       (else (go (third p) #t)))))
         (lambda (env) (if ((car g) (o env) env) is? (not is?)))))))
  (define (sum-at s)
    (let ((k (constant-of s)) (ts (map-in-order (lambda (t) (cons (value-at (car t)) (cdr t))) (terms-of s))))
      (lambda (env) (fold (lambda (t n) (+ n (* (cdr t) ((car t) env)))) k ts))))
  (define (value-at o)
    (define (at o) (value-at o))
    (cond ((integer? o)
           (let ((outside (and (not (memv o bound)) (value-of o))))
             (if (not (or outside (memv o bound)))
                 (refuse t "its condition mentions something that has no value outside"))
             (lambda (env) (cond ((assv o env) => cdr) (else (outside))))))
          ((tagged? o 'sum) (sum-at (cdr o)))
          ((tagged? o 'times)
           (let ((os (map-in-order at (cdr o)))) (lambda (env) (fold (lambda (o n) (* n (o env))) 1 os))))
          ((tagged? o 'ask)
           (let ((test (value-of (second o))) (os (map-in-order at (cddr o))))
             (if (not test) (refuse t "its condition asks for a test that has no value outside"))
             (if (cond ((assv (second o) sources) => (lambda (l) (sees-guards? (cdr l)))) (else #f))
                 (refuse t "its condition asks whether two things are the same, and what has a procedure in it"
                         "is another thing behind a guard"))
             (lambda (env) (if (apply (test) (map-in-order (lambda (o) (o env)) os)) #t #f))))
          (else
           (let ((inside (at (second o)))
                 (read (if (vector? (car o)) (reader-of (vector-ref (car o) 0) (vector-ref (car o) 1))
                           (cdr (assq (car o) part-readers)))))
             (if (not read) (refuse t "a macro has made what reads the field in its condition"))
             (lambda (env) (read (inside env)))))))
  (go t in?))
(define standard-tests                  ; see `tests-by-name` in notation.scm
  (list (cons 'even? even?) (cons 'odd? odd?) (cons 'finite? finite?) (cons 'infinite? infinite?)
        (cons 'nan? nan?) (cons '< <) (cons '<= <=) (cons '= =)
        (cons 'char=? char=?) (cons 'char<? char<?) (cons 'char>? char>?) (cons 'char<=? char<=?)
        (cons 'char>=? char>=?) (cons 'char-alphabetic? char-alphabetic?) (cons 'char-numeric? char-numeric?)
        (cons 'char-whitespace? char-whitespace?) (cons 'char-upper-case? char-upper-case?)
        (cons 'char-lower-case? char-lower-case?)))
(define part-readers
  (list (cons 'car car) (cons 'cdr cdr) (cons 'length length) (cons 'vector-length vector-length)
        (cons 'string-length string-length) (cons 'bytevector-length bytevector-length)))
;; A name can stand for something twice as large each time, or for one that is a little larger each time (#1564).
;; The result is a procedure: are the types that it has got so far too large, taken together?
(define (size-counter left)
  (define (count! t)
    (set! left (- left 1))
    (or (< left 0) (and (pair? t) (or (count! (car t)) (count! (cdr t))))))
  count!)
;; look gives #t, #f, or a part that is to be looked at too.
(define (somewhere? look t)
  (define seen '())
  (define too-large? (size-counter 3000))    ; all types in `seen` together
  (let next ((t t))
    (let ((answer (look t)))
      (cond ((not (eq? answer 'inside)) answer)
            ((no-parts? t) #f)
            ((and (eq? (car t) 'use) (not (list-type? t)))
             (and (not (member t seen))
                  (or (too-large? t)
                      (begin (set! seen (cons t seen)) (next (unfold t))))))
            ((eq? (car t) 'such) (next (third t)))
            (else (any? next (cdr t)))))))
(define (carries? t)                    ; can there be a procedure in it, that has a type?
  (somewhere? (lambda (t) (or (tagged? t 'fn 'both 'param) 'inside)) t))
(define (secret? t in?)                 ; or one that has none, and goes out?  Then nobody may call it
  (or (carries? t)
      (and (not in?)
           (somewhere? (lambda (t)
                         (cond ((tagged? t 'procedure) #t) ((tagged? t 'rec 'own 'vec) #f) (else 'inside)))
                       t))))
(define (wrapped? t in?)                ; is it another object behind the border?
  (if in? (carries? t)
      (somewhere? (lambda (t) (cond ((tagged? t 'fn 'both 'any 'void 'procedure) #t)
                                    ((tagged? t 'rec 'own 'vec) #f) (else 'inside)))
                  t)))
;; A (Vectorof Integer), say, that is a (Vectorof Any), too.  Or the other way round: who believes the
;; second can write anything into it.
(define (can-stop-being? t)
  (define (said? p)                     ; or a condition says so of a part
    (case (car p) ((and or) (any? said? (cdr p))) ((is isnt) (can-stop-being? (third p))) (else #f)))
  (somewhere? (lambda (t) (cond ((tagged? t 'vec) #t)
                                ((and (tagged? t 'rec) (pair? (cddr t))) #t)
                                ((and (tagged? t 'such) (said? (fourth t))) #t) (else 'inside)))
              t))
;; What can be seen of it: the other values in this type are those that look the same.
(define (as-seen t)
  (cond ((not (unseen? t)) t)
        (else
         (case (tag t)
           ((record env other) '(or record env other))
           ((pair) (pair-type (as-seen (second t)) (as-seen (third t))))
           ((or) (join* (map-in-order as-seen (cdr t))))
           ((such) (as-seen (third t)))
           ((rec) (append (list 'rec (second t)) (map (lambda (t) unknown) (cddr t))))
           ((vec) 'vector)
           ((own) (if (promise-type? t) (list 'own (second t) 'any) 'any))
           ((use) (if (list-type? t) (list-of (as-seen (third t))) 'any))
           (else 'any)))))
(define (unseen? t)
  (and t (somewhere? (lambda (t) (cond ((tagged? t 'var 'record 'env 'other) #t)
                                       ((promise-type? t) (not (eq? 'any (third t))))
                                       ((tagged? t 'own) #t) ((tagged? t 'fn 'both) #f) (else 'inside)))
                     t)))
(define atom-tests
  (list (cons 'int whole?) (cons 'nat (lambda (v) (and (whole? v) (<= 0 v))))
        (cons 'byte (lambda (v) (and (whole? v) (<= 0 v 255))))
        (cons 'frac (lambda (v) (and (real? v) (exact? v) (not (integer? v)))))
        (cons 'float (lambda (v) (and (real? v) (inexact? v))))
        (cons 'complex (lambda (v) (and (number? v) (not (real? v)))))
        (cons 'true (lambda (v) (eq? v #t))) (cons 'false not) (cons 'null null?)
        (cons 'char char?) (cons 'string string?) (cons 'symbol symbol?) (cons 'bytes bytevector?)
        (cons 'eof eof-object?) (cons 'vector vector?) (cons 'port port?) (cons 'error error-object?)))
