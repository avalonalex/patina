;;; Procedures without a type line.  Such a procedure has no type of its own: its text is read again
;;; at every call, for the arguments there and with all that is known there.
(define-record-type text
  (make-text-record name loop? formals forms scope run read?) text?
  (name text-name set-text-name!) (loop? text-loop?) (formals text-formals) (forms text-forms)
  (scope text-scope set-text-scope!)    ; where it stands
  (run text-run)                        ; scope, wanted type => result: the body
  (read? text-read? set-text-read?!))   ; has anybody looked at it?
(define texts '())                      ; ((key . text) ...)
(define (text-of t) (cdr (assv (second t) texts)))
(define (make-text name formals forms sc run)     ; name: that of a loop, or #f
  (let ((key (fresh name)))
    (set! texts
          (cons (cons key (make-text-record name (and name #t) formals forms sc run #f)) texts))
    (list 'lam key)))
;; A standard procedure for which a type says too little, where a b is wanted: (map cdr l) means
;; (map (lambda (x) (cdr x)) l).
(define (written-out rule b)
  (let ((e (cons 'it (map (lambda (p i) (if (= i 0) 'x (list-ref '(x y z u v w) (modulo i 6))))
                          (fn-params b) (count-from 0 (fn-params b))))))
    (make-text #f (cdr e) (list e) empty-scope
      (lambda (sc want) (accept e ((second rule) e sc want) sc want)))))
;; the names of the place where the text stands, and all that is known here or there
(define (inside text sc)
  (both-scopes (scope-names (text-scope text)) sc (text-scope text)))
(define (flatten formals)
  (cond ((null? formals) '())
        ((pair? formals) (cons (car formals) (flatten (cdr formals))))
        (else (list formals))))
(define (type-line x forms)             ; (: x T) at the start of a body
  (and (pair? forms) (pair? (car forms)) (memq (word-of (caar forms)) '(: define-type))
       (if (and (word? (caar forms) ':) (list? (car forms)) (= 3 (length (car forms)))
                (eq? x (second (car forms))))
           (begin (note-line! (car forms)) (third (car forms)))
           (type-line x (cdr forms)))))
;; Each line in a body has to be one of those: then it is about a variable that begins there.
(define lines-read '())
(define (note-line! line)
  (if (not (line-read? line)) (set! lines-read (cons (original line) lines-read))))
(define (line-read? line) (memq (original line) lines-read))
;; A line sees the variables that begin with it, and not what their names mean outside.  Of those
;; that have no value yet it cannot speak.
(define (hiding xs sc) (fold (lambda (x sc) (with-name x (list 'beside) sc)) sc xs))
;; the type that a line says, if a value of type t has it; without a line, t
(define (declared x text names t o sc) ; names: a scope to read the line in
  (let ((line (type-line x (text-forms text))))
    (if (not line) t
        (let ((d (parse line names)))
          (if (not (sub t d sc '() o)) (mismatch x (value t o) d sc))
          d))))
(define (with-parameter x id t forms sc)
  (if (assigned? x forms sc) (with-name x (cons 'assigned (new-cell t #t)) sc)
      (assume (list 'is id t) (with-name x (cons 'variable id) sc))))

;;; Against a type: the question of `sub`, for a text a and a procedure type b.  A loop can hand
;;; itself to another procedure, as in (for-each walk l).  Then the question comes back to itself
;;; while it is being answered, and as with a type that mentions itself there was no reason to say
;;; no.  `claims` has the questions that are being answered.
(define claims '())                     ; ((key . type) ...)
(define (text-has-type a b sc s)
  (let* ((known (solution (filter (lambda (o) (or (pair? (second o)) (pair? (third o)))) s) sc))
         (out (fn-result b)) (limits (if (open? out s) (third (assv (second out) s)) '()))
         (wanted (cond ((not (open-in? out s)) out) ((pair? limits) (car limits)) (else none)))
         (type (make-fn (fn-vars b)
                 (map (lambda (p) (list (first p) (substitute known (second p)))) (fn-params b))
                 (and (fn-rest b) (substitute known (fn-rest b))) wanted (fn-test b)))
         (claim (cons (second a) type)) (outer claims)
         (unclear? (or (pair? (fn-vars b)) (open-in? type s))) (busy (assv (second a) active)))
    (cond ((and (not (or unclear? (fn-rest b) (fn-test b)))
                (if busy (not (procedure? (cdr busy)))
                    (and (none? wanted) (uses-itself? (text-of a)))))
           (as-called a type out sc s))
          ((and (not (or (none? wanted) unclear?)) (member claim claims))
           (if (open? out s) (sub wanted out sc s #f) s))
          (else (deeper! claims) (set! claims (cons claim claims))
                (let ((s (read-as-type a b sc s))) (set! claims outer) s)))))
;; What a text says of its parameters in type lines, for the open variables that they will get.
(define (lines-say a b sc s)
  (define names (hiding (flatten (text-formals (text-of a))) (text-scope (text-of a))))
  (let next ((xs (text-formals (text-of a))) (ps (fn-params b)) (s s))
    (if (not (and (pair? xs) (pair? ps))) s
        (let* ((line (type-line (car xs) (text-forms (text-of a)))) (v (second (car ps)))
               (t (and line (open? v s) (attempt (lambda () (parse line names))))))
          (next (cdr xs) (cdr ps) (or (and t (sub v t sc s #f)) s))))))
;; A loop that hands itself on, or one of which nobody knows what it will give.  Then this counts as
;; a call of it, with arguments of the types that it will get.
(define (as-called a b out sc s)
  (let next ((ps (fn-params b)) (names '()) (rs '()) (sc sc))
    (cond ((not sc) s)
          ((pair? ps)
           (let ((r (named (value (substitute names (second (car ps)))))))
             (next (cdr ps) (cons (cons (first (car ps)) (result-object r)) names) (cons r rs)
                   (learn r sc))))
          (else
           (let* ((text (text-of a)) (e (cons (text-name text) (flatten (text-formals text))))
                  (r (named (apply-text a (reverse rs) e sc #f))) (sc (learn r sc)))
             (cond ((not sc) s)
                   ((sub (with-naturals r sc) (substitute names out) sc s (result-object r)))
                   (else (mismatch e r (substitute (solution s sc) out) sc) s)))))))
(define (uses-itself? text) (and (text-name text) (uses? (text-name text) text)))
(define (uses? x text) (looking-in text (named? x (text-scope text))))
(define (looking-in text test)          ; the names that begin there hide what is outside
  (let ((forms (text-forms text)) (sc (hiding (flatten (text-formals text)) (text-scope text))))
    (somewhere? test forms (scope-inside forms sc))))
(define (read-as-type a b sc s)
  (let* ((text (text-of a)) (vars (fn-vars b))
         (fixed (map (lambda (v) (list 'var (fresh (spelling v)))) vars))
         (b (if (pair? vars) (instance b fixed) b)) (rest (fn-rest b))
         ;; the text can use the names of the type variables
         (names (fold (lambda (v t sc)
                        (if (eq? 'type (car (or (lookup (spelling v) sc) '(type))))
                            (with-name (spelling v) (list 'type '() t) sc) sc))
                      (text-scope text) vars fixed)))
    (define (known t s sc)
      (substitute (solution (filter (lambda (o) (or (pair? (second o)) (pair? (third o)))) s) sc)
                  t))
    (define (add x more t sc s k)       ; one parameter: k gets its number, and the scope with it
      (let* ((line (type-line x (text-forms text))) (names (hiding (cons x (flatten more)) sc))
             (s (or (and line (open-in? (known t s sc) s)
                         (sub (parse line names) t sc s #f))
                    s))
             (t (known t s sc)) (clear (filter (lambda (m) (not (open-in? m s))) (members t)))
             (t (if (and (tagged? t 'or) (pair? clear)) (join* clear) t)))
        (if (open-in? t s)
            (wrong x (list "I cannot tell what type this has; say it with" (list ': x 'T))))
        (let ((id (fresh x)) (o (fresh x)))
          (k id (with-parameter x id (declared x text names t o (assume (list 'is o t) sc))
                                (text-forms text) sc)
             s))))
    (define (counts-differ)
      (wrong (text-formals text)
             (list "this is given" (if rest "any number of" (length (fn-params b)))
                   (if (and (not rest) (= 1 (length (fn-params b)))) "argument, and takes"
                       "arguments, and takes")
                   (length (flatten (text-formals text))))))
    (define (finish sc names s)
      (let* ((out (substitute names (fn-result b))) (open? (open-in? out s))
             (want (cond ((not open?) out)
                         ((and (tagged? out 'var) (pair? (third (assv (second out) s))))
                          (car (third (assv (second out) s))))
                         (else #f)))
             (r ((text-run text) sc want))
             (s (cond ((not (and (fn-test b) (learn r sc))) s)
                      ((inside-tests (list (result-then r) (result-else r))
                                     (map (lambda (f) (substitute-in-fact names f)) (fn-test b))
                                     (learn r sc) s))
                      (else (check-test (last (text-forms text)) r
                                        (map (lambda (f) (substitute-in-fact names f)) (fn-test b))
                                        sc)
                            s))))
        (if (or (never? r) (not open?)) s
            (let* ((r (named r)) (sc (learn r sc)))
              (if (not sc) s
                  (or (sub (with-naturals r sc) out sc s (result-object r))
                      ;; it is as wanted, though its type alone does not say so
                      (and want (good? r want sc) (sub want out sc s #f))
                      (begin
                        (mismatch (last (text-forms text)) r (substitute (solution s sc) out) sc)
                        s)))))))
    (set-text-read?! text #t)
    (let loop ((formals (text-formals text)) (ps (fn-params b))
               (sc (both-scopes (scope-names names) sc (text-scope text))) (names '()) (s s))
      (cond ((not sc) s)
            ((and (pair? formals) (pair? ps))
             (add (car formals) (cdr formals) (substitute names (second (car ps))) sc s
                  (lambda (id sc s)
                    (loop (cdr formals) (cdr ps) sc (cons (cons (first (car ps)) id) names) s))))
            ((pair? formals) (counts-differ))
            ((and (null? formals) (or (pair? ps) rest)) (counts-differ))
            ((null? formals) (finish sc names s))
            (else                       ; a rest parameter
             (add formals '() (fold (lambda (p d) (list 'pair (second p) d))
                                (if rest (list-of rest) 'null) (reverse ps))
                  sc s
                  (lambda (id sc s) (finish sc names s))))))))
(define (check-test e r facts sc)       ; a procedure that is declared a test must be one
  (let ((sc (learn r sc)))
    (for-each (lambda (known f)
                (if (not (prove f (assume known sc)))
                    (complain e
                      (list (if (eq? f (first facts)) "this can say yes," "this can say no,")
                            "and I cannot see that then" (show-fact f)))))
              (list (result-then r) (result-else r)) facts)))

;;; For a call.  A text that does not call itself is read as if it stood at the call.  Otherwise one
;;; look has to do for any number of rounds.  The types of the arguments are a first guess, and grow
;;; with every call that needs more.  The other way round with facts: many are guessed, and each one
;;; that a call breaks is dropped.  What is left when nothing changes any more holds in every round.
;; ((key . round) ...); instead of a round, a procedure to call if it is called again
(define active '())
;; the object that every round gives, if it is older than the loop; or #f
(define-record-type one-round
  (make-round* ids lines want types kept facts out out-id out-facts changed? number same) one-round?
  (ids round-ids) (lines round-lines)   ; which variables have a type line
  (want round-want)                     ; what the value of the loop has to be, or #f
  (types round-types set-round-types!) (facts round-facts set-round-facts!)
  (kept round-kept set-round-kept!)     ; the values at the start that no call has changed yet
  (out round-out set-round-out!) (out-id round-out-id)
  (out-facts round-out-facts set-round-out-facts!)          ; the type of the result, facts about it
  (changed? round-changed? set-round-changed!) (number round-number set-round-number!)
  (same round-same set-round-same!))
(define (make-round ids lines want types kept facts out-id)
  (make-round* ids lines want types kept facts none out-id '() #f 0 'unknown))
(define (standard-call? e sc)           ; the text is an argument of call/cc, say, and stands there
  (let ((b (and (pair? e) (identifier? (car e)) (lookup (car e) sc))))
    (and b (eq? (car b) 'procedure) (symbol? (cddr b)))))
(define (apply-text t rs e sc want . taken)   ; taken: there is already one of rs for each parameter
  (let* ((key (second t)) (text (text-of t))
         (rs (if (pair? taken) rs (gather rs (text-formals text) e sc))) (busy (assv key active))
         (outer (state)))
    (define (read f)     ; f looks at the text; then nearly everything is as before
      (if (not (or (text-loop? text) (standard-call? e sc))) (set! readings (cons e readings)))
      (let* ((r (f)) (new collected) (defined since))
        (set-state! outer) (set! collected new) (set! since defined) r))
    (set-text-read?! text #t)
    (deeper! active)
    (cond ((and busy (procedure? (cdr busy))) ((cdr busy) #f))
          (busy (again (cdr busy) rs e sc))
          ((and (not (uses-itself? text))
                (read (lambda ()
                        (call-with-current-continuation
                         (lambda (k)
                           (set! active (cons (cons key k) active))
                           (bind (flatten (text-formals text)) rs (text-forms text) (inside text sc)
                                 (lambda (sc) ((text-run text) sc want)))))))))
          (else (read (lambda () (in-rounds key text rs e sc want)))))))
(define natural (let ((n (fresh 'n))) (list 'such n 'int (list 'ge (->sum n)))))
;; the type of r, where every number in it that is not negative says so
(define (with-naturals r sc)
  (let go ((t (type-now r sc)) (o (result-object r)) (sc sc))
    (define (each m)
      (let ((sc (assume (list 'is o m) sc)))
        (cons 'many (map (lambda (o t) (go t o sc)) (cdr o) (cdr m)))))
    (cond ((not (and o sc)) t)
          ((eq? t 'int) (if (prove (list 'ge (->sum o)) sc) natural t))
          ((and (tagged? o 'values) (how-many t)) (join* (map each (parts t))))
          ((and (tagged? o 'cons) (tagged? t 'pair))
           (pair-type (go (second t) (second o) sc) (go (third t) (third o) sc)))
          (else t))))
(define (gather rs formals e sc)        ; the arguments of a rest parameter become one list
  (let next ((left rs) (fs formals))
    (cond ((and (null? left) (null? fs)) '())
          ((and (pair? left) (pair? fs)) (cons (car left) (next (cdr left) (cdr fs))))
          ((or (pair? fs) (null? fs))
           (wrong e (wrong-count (- (length (flatten formals)) (if (list? formals) 0 1))
                                 (list? formals) (length rs))))
          (else (list (list-of-results left sc))))))

;; A loop often collects something and gives it back at the end, as it is or turned round.  If it is
;; refused, it is read again as if the variables that start with a constant, such as (), had the
;; type that is wanted of the loop in a type line, or the one that the constant has in its own.
(define (in-rounds key text rs e sc want)
  (define (look supposed) (lambda () (rounds key text rs e sc want supposed)))

  (define wanted (if (and want (not (eq? 'any (plain want)))) (list want (plain want)) '()))
  (define (line-of e)                   ; what the type line of a constant says
    (let ((b (and (identifier? e) (lookup e sc))))
      (if (and b (eq? (car b) 'result)) (list (result-type (cdr b))) '())))
  (define supposed
    (map (lambda (r)
           (let ((o (result-object r)))
             (and (or (known-number o) (and (pair? o) (eq? 'quote (car o))))
                  (find? (lambda (t) (good? r t sc))
                         (append wanted (line-of (source-of r)))))))
         rs))
  (define as-they-are (map (lambda (r) #f) rs))
  (if (not (any? (lambda (t) t) supposed)) ((look as-they-are))
      (best-of (look as-they-are) (look supposed))))
(define (rounds key text rs e sc want supposed)
  (let* ((limit counter) (forms (text-forms text)) (formals (flatten (text-formals text)))
         (ids (map fresh formals)) (out-id (fresh 'result))
         (here (inside text sc)) (at-start (map (lambda (id r) (cons id (result-object r))) ids rs))
         (outer active)
         (lines (let ((sc (with-parameters formals ids here)))
                  (parameterize ((types-known? #f))
                    (map (lambda (x t) (or (line-for x forms sc) t)) formals supposed))))
         (types (map (lambda (line r i)
                       (cond ((not line) (widen none (with-naturals r sc) limit e))
                             (else (let ((t (substitute at-start line)))
                                     (if (not (good? r t sc)) (mismatch (argument e i) r t sc)))
                                   line)))
                     lines rs (count-from 0 rs)))
         (typed (fold (lambda (id t sc) (or (assume (list 'is id t) sc) sc))
                  (with-parameters formals ids here) ids types))
         (sizes (sizes-in forms typed)) (compared (guesses-from-text ids forms typed))
         (round (make-round ids lines want types
                  (map (lambda (x line r)
                         (and (not line) (not (assigned? x forms here)) (handed-on? x text) r))
                       formals lines rs)
                  (first-ones (filter (still-true at-start sc)
                                      (append compared (guesses ids types rs sizes)))
                              150)
                  out-id)))
    (define (look)                      ; one round
      (set-round-changed! round #f)
      (set! active (cons (cons key round) outer))
      (let* ((names (append-map (lambda (id r) (if r (list (cons id (result-object r))) '())) ids
                                (round-kept round)))
             (inner (fold (lambda (x id t r sc)
                            (and sc (if r (with-name x (cons 'result r) sc)
                                        (with-parameter x id (substitute names t) forms sc))))
                          here formals ids (round-types round) (round-kept round)))
             (inner (begin (if watching? (show-round formals round inner))
                           (if inner (for-each (lambda (x) (line-for x forms inner)) formals))
                           (fold (lambda (f sc) (assume (substitute-in-fact names f) sc)) inner
                                 (round-facts round))))
             ;; without inner: nobody can call it so
             (r (if inner (named ((text-run text) inner want)) never)) (after (learn r inner)))
        (if after
            (let* ((old (round-out round)) (first? (none? old))
                   ;; where a type grows and grows, it is enough to know that it is what is wanted
                   (new (if (and want (equal? old want)) old
                            (widen old (with-naturals r after) limit e)))
                   (out (if (and want (> (round-number round) 3) (not (equal? new old))) want new)))
              (define same
                (let ((o (result-object r)) (old (round-same round)))
                  (and o old (every? (lambda (id) (<= id limit)) (variables-of o))
                       (or (eq? old 'unknown) (equal? o old)) o)))
              (if (not (equal? same (round-same round)))
                  (begin (set-round-same! round same) (set-round-changed! round #t)))
              (if (not (equal? out (round-out round)))
                  (begin (set-round-out! round out) (set-round-changed! round #t)))
              (let ((facts (filter (still-true (cons (cons out-id (result-object r)) names) after)
                                   (if first?
                                       (guesses-about-result out out-id ids (round-types round)
                                                             sizes compared)
                                       (round-out-facts round)))))
                (if (< (length facts) (length (round-out-facts round)))
                    (set-round-changed! round #t))
                (set-round-out-facts! round facts))))
        (set! active outer)))
    (last-look look
      (lambda (x)
        (set-round-number! round (+ 1 (round-number round)))
        (if (> (round-number round) round-limit) (wrong e grows))
        (round-changed? round)))
    (if (none? (round-out round)) never (result-of-rounds round at-start))))
;; names: what the variables are where the loop is called.  That the value is what is wanted is seen
;; to wherever a round ends without calling the loop again; so it is true of every call.
(define (result-of-rounds round names)
  (let* ((out (round-out round)) (same (round-same round)) (want (round-want round))
         (r (if (and same (not (eq? same 'unknown))) (value out same) (named (value out)))))
    (and-then r (conj* (list (list 'is (result-object r) out)
                             (if want (list 'is (result-object r) want) yes)
                             (substitute-in-fact
                               (cons (cons (round-out-id round) (result-object r)) names)
                               (conj* (round-out-facts round))))))))
(define (still-true names sc) (lambda (f) (prove (substitute-in-fact names f) sc)))
(define (again round rs e sc)           ; the text calls itself
  (let ((names (map (lambda (id r) (cons id (result-object r))) (round-ids round) rs))
        (limit (- (apply min (round-out-id round) (round-ids round)) 1)))
    (set-round-types! round
      (map (lambda (t line r i)
             (let ((now (type-now r sc)) (want (substitute names t)))
               (cond ((sub now want sc '() (result-object r)) t)
                     (line (if (not (good? r want sc)) (mismatch (argument e i) r want sc)) t)
                     (else (set-round-changed! round #t) (widen t (with-naturals r sc) limit e)))))
           (round-types round) (round-lines round) rs (count-from 0 rs)))
    (set-round-kept! round
      (map (lambda (old r)
             (if (or (not old) (equal? (result-object old) (result-object r))) old
                 (begin (set-round-changed! round #t) #f)))
           (round-kept round) rs))
    (set-round-facts! round
      (filter (lambda (f) (or ((still-true names sc) f) (begin (set-round-changed! round #t) #f)))
              (round-facts round)))
    (if (none? (round-out round)) never (result-of-rounds round names))))

;; Does every call inside hand x on as it is?  A first guess; `again` sees what is really given.
(define (handed-on? x text)
  (define name (text-name text))
  (define place (length (memq x (reverse (flatten (text-formals text))))))
  (define (changes? e sc)
    (and (pair? e) (eq? (car e) name) (list? e) (> (length e) place)
         (not (eq? x (list-ref e place)))))
  (define forms (text-forms text))
  (if (and (eq? name 'do) (eq? (car forms) 'do)) (null? (cddr (assq x (second forms))))
      (not (looking-in text changes?))))

;;; Guesses, for whole numbers and for the lengths of lists: that a variable never falls below, or
;;; rises above, what it starts with; the comparisons that stand in the text; that the sum or the
;;; difference of two variables stays what it was; that one of two is never larger than the other.
(define (number-in o t)                 ; o, or its length, or #f
  (cond ((none? t) #f)
        ((fits? t 'int) o)
        ((fits? t any-list) (list 'length o))
        (else #f)))
(define (with-parameters formals ids sc)
  (fold (lambda (x id sc) (with-name x (cons 'variable id) sc)) sc formals ids))
(define (guesses ids types rs sizes)
  (let ((numbers (append-map (lambda (p)
                               (let ((n (number-in (first p) (second p))))
                                 (if n (list (cons n (number-at-start n (third p)))) '())))
                             (map list ids types (map result-object rs)))))
    (append
     (append-map (lambda (n)
                   (cons (list 'ge (->sum (car n)))
                         (if (integer? (car n))
                             (list (at-most (cdr n) (car n)) (at-most (car n) (cdr n))) '())))
                 numbers)
     (append-map (lambda (n) (if (integer? (car n)) (inside-sizes (car n) sizes) '())) numbers)

     (let pairs ((ns numbers))
       (if (null? ns) '()
           (append (append-map (lambda (m)
                                 (let ((a (->sum (caar ns))) (b (->sum (car m)))
                                       (a0 (->sum (cdar ns))) (b0 (->sum (cdr m))))
                                   (list (same (plus a b) (plus a0 b0))
                                         (same (difference a b) (difference a0 b0))
                                         (at-most a b) (at-most b a))))
                               (cdr ns))
                   (pairs (cdr ns))))))))
(define (number-at-start n o) (if (integer? n) o (part-of 'length o)))
(define (inside-sizes n sizes) (append-map (lambda (s) (list (at-most n s) (less n s))) sizes))
;; What is guessed about a variable alone may be true of the result, too.
(define (guesses-about-result out out-id ids types sizes compared)
  (let ((r (number-in out-id out)))
    (define (instead id t)
      (append-map (lambda (f)
                    (if (equal? (list id)
                                (filter (lambda (v) (memv v ids)) (variables-of (second f))))
                        (list (substitute-in-fact (list (cons id r)) f)) '()))
                  (if (fits? t 'int) compared '())))
    (if (not r) '()
        (cons (list 'ge (->sum r))
              (append (if (integer? r) (inside-sizes r sizes) '())
                (if (integer? r) (append-map instead ids types) '())
                (let pairs ((ns (filter (lambda (n) n) (map number-in ids types))))
                  (if (null? ns) '()
                      (append (list (same r (car ns)) (at-most r (car ns)) (at-most (car ns) r))
                              (map (lambda (n) (same r (plus (->sum (car ns)) (->sum n)))) (cdr ns))
                              (pairs (cdr ns))))))))))
(define (guesses-from-text ids e sc)
  (append-map (lambda (d)
                (map (lambda (s) (list 'ge s)) (list d (plus d (constant 1)) (negative d)
                                                     (plus (negative d) (constant 1)))))
              (filter (lambda (d) (any? (lambda (id) (memv id ids)) (variables-of d)))
                      (comparisons e sc))))
;; those of the vectors, strings and bytevectors that are read or written there with an index
(define (sizes-in e sc)
  (let ((found '()))
    (somewhere?
     (lambda (e here)
       (let* ((which (and (pair? e) (list? e) (> (length e) 2)
                          (assq (car e) '((vector-ref . vector-length) (vector-set! . vector-length)
                                          (string-ref . string-length) (string-set! . string-length)
                                          (bytevector-u8-ref . bytevector-length)
                                          (bytevector-u8-set! . bytevector-length)))))
              (size (and which (identifier? (second e))
                         (attempt (lambda () (parse-term (list (cdr which) (second e)) sc))))))
         (if (and size (not (member size found))) (set! found (cons size found))))
       #f)
     e (scope-inside e sc))
    (reverse found)))
(define (comparisons e sc)    ; b - a for every (< a b) and the like, if a and b can stand in a type
  (let ((found '()))
    (somewhere?
     (lambda (e here)
       (if (and (pair? e) (memq (car e) '(< <= = > >=)) (list? e) (= 3 (length e)))
           (let ((d (attempt (lambda ()
                               (difference (->sum (parse-term (third e) sc))
                                           (->sum (parse-term (second e) sc)))))))
             (if d (set! found (cons d found)))))
       #f)
     e (scope-inside e sc))
    (reverse found)))
