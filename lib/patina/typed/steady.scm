;;; Tests that a program defines, in types: (l : (Listof Integer) where (sorted? l)).
;;;
;;; Two questions are asked about such a procedure, and the answers are found by reading its text.  Is
;;; it steady?  Then it gives the same answer for the same arguments, because it looks at nothing that
;;; can change, and so its answer can be a fact, (is (ask test o ...) true).  And does it always come
;;; to an answer?  Then the checker also uses what the answer means.  Without that, a test that calls
;;; itself for ever could be said to say yes, and everything would follow.
;;;
;;; A source is a procedure at the top of a program, as somebody has written it.  It is kept when the
;;; program has been checked, since a type in a later one can ask for it.
(define-record-type source
  (new-source item lines home id type asked? calls verdict meaning tries replaced?) source?
  (item source-item) (lines source-lines)       ; the formals and the body
  (home source-home)                    ; the program
  (id source-id set-source-id!)         ; its number in facts, if a type asks for it
  (type source-type set-source-type!)   ; from its type line; `open` while that is being read; or #f
  (asked? source-asked? set-source-asked?!)     ; does a type ask for it?
  (calls source-calls set-source-calls!)        ; from one look at the text, see `walk-through`
  (verdict source-verdict set-source-verdict!)  ; see `judged`
  (meaning source-meaning set-source-meaning!)  ; ((id ...) yes . no)
  (tries source-tries set-source-tries!)        ; so often it could not be read
  (replaced? source-replaced? set-source-replaced?!))   ; has another form defined its variable again?
(define-record-type home
  (new-home items outside sources names scope assigned) home?
  (items home-items)
  (outside home-outside)                ; what is there before the program
  (sources home-sources set-home-sources!)      ; ((name . source) ...), as far as somebody asked
  (names home-names set-home-names!)    ; what its names stand for, or #f while its types are read
  (scope home-scope set-home-scope!)    ; the same, when all has a definition
  (assigned home-assigned set-home-assigned!))  ; the names that it assigns, or #f if nobody has looked
(define home-now #f)
(define sources '())                    ; ((id . source) ...): those that a type has asked for
(define rules-of-sources '())           ; ((rule . source) ...): how others know them
(define asked-in-types '())             ; the names in the conditions of this program, see expand.scm
(define (note-asked! x) (if (not (memq x asked-in-types)) (set! asked-in-types (cons x asked-in-types))))

(define (begin-sources! items sc)       ; before the types of the program are read
  (set! home-now (new-home items (scope-names sc) '() #f #f #f))
  (if guards-near? (set! guarded-homes (cons home-now guarded-homes)))
  (for-each (lambda (x) (let ((s (source-of x home-now))) (if s (ask-for! s)))) asked-in-types))
(define (source-of x home)              ; of this name in that program, or #f
  (define (item-of x)
    (any? (lambda (i) (and (memq x (item-names i)) (not ((kind? 'line 'belief) i)) i)) (home-items home)))
  (define (new i)
    (let ((e (item-expression i)))
      (and ((kind? 'procedure) i) (form-of? e 'lambda) (new-source i (cdr e) home #f #f #f #f #f #f 0 #f))))
  ;; (define y x) is a second name for it, as what a typed form in a file exports is one for what is
  ;; behind the guard
  (define (first-name x n)
    (let* ((i (item-of x)) (e (and i (item-expression i))))
      (if (and (symbol? e) (< n 5) (item-of e) (not (assigned-in-home? x home))) (first-name e (+ n 1)) x)))
  (define (found x)
    (cond ((assq x (home-sources home)) => cdr)
          ((item-of x)
           => (lambda (i)
                (let ((s (new i))) (set-home-sources! home (cons (cons x s) (home-sources home))) s)))
          ((assq x (home-outside home))
           => (lambda (b) (and (eq? 'standard (second b)) (source-of-rule (fourth b)))))
          (else #f)))
  (found (first-name x 0)))
(define (source-name s) (car (item-names (source-item s))))
(define (source-form s) (item-form (source-item s)))
(define (source-of-item i)              ; if a type asks for it
  (define second-name? (symbol? (item-expression i)))
  (any? (lambda (l)
          (let ((s (cdr l)))
            (and (or (eq? i (source-item s))
                     (and second-name? (memq i (home-items (source-home s)))
                          (eq? s (source-of (car (item-names i)) (source-home s)))))
                 s)))
        sources))
(define (source-of-rule rule) (cond ((and rule (assq rule rules-of-sources)) => cdr) (else #f)))
(define (ask-for! s)
  (if (not (source-asked? s))
      (begin (set-source-asked?! s #t) (set-source-id! s (fresh (source-name s)))
             (asked! (cons (cons (source-id s) s) sources)))))
(define (asked! l) (set! sources l) (set-meaning-of! (and (pair? l) answer-means)))
;; What stands alone does not see what others have asked for.
(define (with-nothing-asked thunk)
  (let ((before sources) (rules rules-of-sources))
    (dynamic-wind
     (lambda () (asked! '()) (set! rules-of-sources '()))
     thunk
     (lambda () (asked! before) (set! rules-of-sources rules)))))
;; A form that is refused has asked for nothing.
(define (as-asked-before before thunk)  ; before: `sources` then.  thunk: was it accepted?
  (let ((fine? (thunk)))
    (if (not fine?)
        (let next ()
          (if (not (eq? sources before))
              (let ((s (cdar sources)))
                (set-source-asked?! s #f) (set-source-id! s #f) (set-source-verdict! s #f)
                (set-source-meaning! s #f) (set-source-tries! s 0)
                (asked! (cdr sources)) (next)))))
    fine?))
;; Code that calls the procedure of this rule gets a new one from now on, and s is the old text.
(define (note-replaced! rule)
  (let ((s (source-of-rule rule)))
    (if s
        (begin
          (set-source-replaced?! s #t)
          (for-each (lambda (l)         ; those looks say nothing now
                      (let ((v (source-verdict (cdr l))))
                        (if (and v (memq s (cddr v)))
                            (begin (set-source-calls! (cdr l) #f) (set-source-verdict! (cdr l) #f)))))
                    sources)
          (set-source-calls! s #f) (set-source-verdict! s #f)))))
(define (assigned-in-home? x home)
  (define (assigned e)
    (cond ((vector? e) (assigned (vector->list e)))
          ((or (not (pair? e)) (eq? 'quote (car e))) '())
          ((and (form-of? e 'set!) (pair? (cdr e))) (cons (second e) (assigned (cddr e))))
          (else (append (assigned (car e)) (assigned (cdr e))))))
  (if (not (home-assigned home))
      (set-home-assigned! home (append-map (lambda (i) (assigned (item-expression i))) (home-items home))))
  (or (memq x (home-assigned home))
      (any? (lambda (i) (and (gets-another-value? i) (memq x (item-names i)))) (home-items home))))

;;; Its type line can be needed before all others are read, as the type of l above is needed for the
;;; line of a procedure that stands before it.
(define (type-of-source s names)        ; names: what they mean where it is asked for
  (define (outer names)                 ; without the parameters there
    (if (and (pair? names) (or (eq? 'object (second (car names)))
                               (and (eq? 'type (second (car names))) (tagged? (fourth (car names)) 'var))))
        (outer (cdr names))
        names))
  (define line (line-of (source-name s) (filter (kind? 'line) (home-items (source-home s)))))
  (cond ((eq? 'open (source-type s))
         (wrong (list "the type line of" (code (source-name s)) "asks for" (code (source-name s)) "itself")))
        ((source-type s) => (lambda (t) t))
        ((not line) #f)
        (else
         (set-source-type! s 'open)
         (let ((t (stopped-by (lambda (x) #t)   ; if there is something wrong with it
                    (lambda ()
                      (parameterize ((reading-scope #f))
                        (list (parse (item-expression line)
                                     (or (home-names (source-home s)) (outer names)))))))))
           (set-source-type! s (and (pair? t) (car t)))
           (if (pair? t) (car t) (raise t))))))
(define (for-any-type f)                ; the type f, where each A of an (All (A) ...) is Any
  (if (null? (fn-vars f)) f
      (substitute (map (lambda (v) (cons v 'any)) (fn-vars f)) (cons 'fn (cons '() (cddr f))))))
;; For the types, see `test-in`.  p: (test term ...)
(define in-an-answer? (make-parameter #f))      ; see computed.scm
(set-own-test!
 (lambda (p names)
   (let* ((x (car p)) (b (assq x names)))
     (define (no . lines) (apply wrong lines))
     (define (its-source)
       (cond ((and b (eq? 'standard (second b))) (source-of-rule (fourth b)))
             ((or (not b) (eq? 'variable (second b))) (source-of x home-now))
             (else #f)))
     (let ((s (and home-now (its-source))))
       (if (and s (in-an-answer?))
           (no (list "a type rule can only ask for tests of standard Scheme, and not for" (code x))
               "give the type a name, with define-type beside the believe, and use that"))
       (cond (s (ask-for! s)
                (let* ((t (type-of-source s names)) (bad (first (judge s))))
                  ;; and what an answer means can be that another one is so
                  (for-each (lambda (s) (if (type-of-source s names) (ask-for! s))) (cdr (judge s)))
                  (cond ((not t) (no (list "a type asks for" (code x) "- then it" needs-a-line
                                           (code (list ': x '(-> ... Boolean))))))
                        ((or (not (tagged? t 'fn)) (fn-rest t))
                         (no (list "a type can ask for a procedure with one arrow and a fixed number of"
                                   "arguments, and" (code x) "is" (code (show t)))))
                        (bad (no (list "I do not see that" (code x) "always gives the same answer for the same"
                                       "arguments, so a type cannot speak of it")
                                 (append (list "this is in the way:" (code (car bad)))
                                         (if (and (form-of? (car bad) 'define) (equal? '(...) (cddr (car bad))))
                                             '("in a later typed form") '()))))
                        ((and (near-guards? s) (sees-guards? s))
                         => (lambda (e)
                              (no (list (code x) "asks whether two things are the same, with" (code e) "- and what"
                                        "has a procedure in it is another thing behind a guard")
                                  (list "so where something is exported, or used that was, a type can only ask for"
                                        "it if no procedure fits its type line, and" (code 'Any) "fits all"))))
                        (else (list (source-id s) (for-any-type t))))))
             ((and b (eq? 'variable (second b)) (not (reads-a-field? x (with-names names nothing-known))))
              (no (list "a type can only ask for a procedure that is defined at the top of a program, with"
                        "define, and" (code x) "is none")))
             (else #f))))))

;;; Through the text once.  What is found: the first thing that makes it unsteady, or #f; does all in
;;; it come to an end that is no call of a procedure of the program; the sources that it calls; and for
;;; each call of itself what the arguments are.
(define (walk-through s)
  (define compares #f)                  ; a call that asks whether two things are the same object
  (define wrong-place #f) (define ends? #t) (define callees '()) (define own-calls '())
  (define home (source-home s))
  (define (bad! e) (if (not wrong-place) (set! wrong-place (list e))))
  ;; env: ((name . what) ...).  what: (parameter . smaller?), this is it, or a part of it; #f, or `loop`
  (define (each es env) (for-each (lambda (e) (walk e env)) es))
  (define (with xs env) (append (map (lambda (x) (cons x #f)) xs) env))
  (define (walk e env)
    (cond ((symbol? e)
           (cond ((assq e env) => (lambda (b) (if (eq? 'loop (cdr b)) (bad! e))))
                 ((not (value-there? e)) (bad! e))))
          ((pair? e) (if (not (pair? (cdr e))) (call e env) (form e env)))
          (else #t)))
  (define (form e env)
    (case (car e)
      ((quote) #t)
      ((if and or when unless begin) (each (cdr e) env))
      ((ann) (walk (second e) env))
      ((trust) (set! ends? #f) (walk (second e) env))
      ((cond) (for-each (lambda (c) (clause c env)) (cdr e)))
      ((case) (walk (second e) env)
              (for-each (lambda (c) (if (memq '=> c) (bad! c) (each (cdr c) env))) (cddr e)))
      ((let)
       (if (symbol? (second e))
           (begin (set! ends? #f) (each (map second (third e)) env)
                  (body (cddr (cdr e)) (cons (cons (second e) 'loop) (with (map first (third e)) env))))
           (begin (each (map second (second e)) env)
                  (body (cddr e) (append (map (lambda (b) (cons (first b) (part-of (second b) env))) (second e))
                                         env)))))
      ((let*)
       (let next ((bs (second e)) (env env))
         (if (null? bs) (body (cddr e) env)
             (begin (walk (second (car bs)) env)
                    (next (cdr bs) (cons (cons (first (car bs)) (part-of (second (car bs)) env)) env))))))
      ((let-values let*-values)
       (let next ((bs (second e)) (env env))
         (if (null? bs) (body (cddr e) env)
             (begin (walk (second (car bs)) env) (next (cdr bs) (with (names-of (first (car bs))) env))))))
      (else (call e env))))
  (define (clause c env)
    (if (memq '=> c) (bad! c)
        (each (if (eq? 'else (car c)) (cdr c) c) env)))
  (define (body forms env)
    (define items (items-of forms))
    (define inside
      (append (append-map (lambda (i)
                            (map (lambda (x) (cons x (if ((kind? 'procedure) i) 'loop #f)))
                                 (if ((kind? 'line) i) '() (item-names i))))
                          items)
              env))
    (for-each (lambda (i)
                (case (item-kind i)
                  ((line type) #t)
                  ((expression value values) (walk (item-expression i) inside))
                  ((procedure)
                   (set! ends? #f)
                   (let ((l (item-expression i)))
                     (if (form-of? l 'lambda) (body (cddr l) (with (names-of (second l)) inside))
                         (bad! (item-form i)))))
                  (else (bad! (item-form i)))))
              items))
  (define (value-there? x)              ; a variable of the program that stays what it is
    (cond ((item-of x) => (lambda (i) (and ((kind? 'value 'values) i) (not (assigned-in-home? x home)))))
          ((assq x (home-outside home))     ; of what is only believed, nobody knows that it stays
           => (lambda (b) (and (eq? 'object (second b)) (null? (cdr (cddr b))))))
          (else #f)))
  (define (item-of x)
    (any? (lambda (i) (and (memq x (item-names i)) (not ((kind? 'line 'belief) i)) i)) (home-items home)))
  (define (standard? f)                 ; and not one of the program with this name
    (let ((o (assq f (home-outside home))))
      (and o (not (item-of f)) (eq? 'standard (second o)) (standard-name-of f))))
  (define (call e env)
    (let* ((f (car e)) (b (and (symbol? f) (assq f env))) (i (and (symbol? f) (not b) (item-of f))))
      (define (arguments) (each (cdr e) env))
      (cond ((not (list? e)) (bad! e))
            (b (if (eq? 'loop (cdr b)) (begin (set! ends? #f) (arguments)) (bad! e)))
            ((not (symbol? f)) (bad! e))
            ((assigned-in-home? f home) (bad! e))
            ((eq? f (source-name s))
             (set! own-calls (cons (map (lambda (e) (part-of e env)) (cdr e)) own-calls)) (arguments))
            ((and i ((kind? 'record) i))
             (let ((field (field-read-by f i)))
               (if (or (and field (null? (cddr field)))
                       (memq f (list (maker-of (item-form i)) (list-ref (item-form i) 3))))
                   (arguments)
                   (bad! e))))
            ((source-of f home)
             => (lambda (other) (if (not (memq other callees)) (set! callees (cons other callees)))
                                (arguments)))
            (i (bad! e))
            (else
             (cond ((not (and (standard? f) (steady-call? e))) (bad! e))
                   (else (if (not (ends-for-sure? e)) (set! ends? #f))
                         (if (compares-objects? e) (set! compares e))
                         (arguments)))))))
  ;; what e is a part of, and how: by `tail`, only with cdr, or `part`, or `less`
  (define (part-of e env)
    (cond ((symbol? e) (let ((b (assq e env))) (and b (pair? (cdr b)) (cdr b))))
          ((not (and (pair? e) (list? e) (pair? (cdr e)))) #f)
          ((let ((i (item-of (car e))))
             (if i (and ((kind? 'record) i) (field-read-by (car e) i))
                 (and (path-name? (car e)) (standard? (car e)))))
           (let ((p (part-of (second e) env)))
             (and p (cons (car p) (if (and (memq (car e) '(cdr cddr cdddr cddddr)) (memq (cdr p) '(#f tail)))
                                      'tail 'part)))))
          ((and (eq? '- (car e)) (standard? '-) (= 3 (length e)) (whole? (third e)) (> (third e) 0))
           (let ((p (part-of (second e) env))) (and p (memq (cdr p) '(#f less)) (cons (car p) 'less))))
          (else #f)))
  (define formals (first (source-lines s)))
  (define xs (names-of formals))
  (if (assigned-in-home? (source-name s) home) (bad! (list 'set! (source-name s) '...)))
  (if (source-replaced? s) (bad! (list 'define (source-name s) '...)))
  (body (cdr (source-lines s)) (append (map (lambda (x) (cons x (cons x #f))) xs) '()))
  (list wrong-place ends? callees own-calls (and (list? formals) formals) compares))
;; What has a procedure in it is another object behind a guard.  A test that compares objects can have
;; one answer there, and another one here; and in a form that uses something with a guard, a definition
;; has what is behind it, and an expression has not.  So where there are guards, no type can speak of
;; such a test, if it can get a procedure at all.  And its text can come from another program.
(define guards-near? #f)                ; does this program export something, or use what has a guard?
(define guarded-homes '())              ; the programs that do
(define (near-guards? s)
  (or guards-near? (any? (lambda (s) (memq (source-home s) guarded-homes)) (cdr (judge s)))))
(define (sees-guards? s)                ; the call that compares, or #f
  (define (secret? t)
    (somewhere? (lambda (t) (cond ((tagged? t 'fn 'both 'any 'void 'procedure 'var) #t)
                                  ((tagged? t 'rec 'own 'vec) #f) (else 'inside)))
                t))
  (and (not (first (judge s))) (tagged? (source-type s) 'fn 'both)
       (or (tagged? (source-type s) 'both) (any? secret? (fn-params (source-type s))))
       (any? (lambda (s) (list-ref (source-calls s) 5)) (cdr (judge s)))))
(define (field-read-by x i)             ; the field of this record type that x reads
  (any? (lambda (field) (and (eq? x (second field)) field)) (fields-of (item-form i))))
(define (path-name? x) (and (assq x standard-procedures) (memq x names-of-paths) #t))
(define (standard-name-of f) (assq f standard-procedures))

;; A list, a pair and a number never change here.  Strings and vectors do, but their length does not.
(define always-ends
  '(null? pair? list? string? symbol? char? boolean? vector? procedure? bytevector? eof-object? number? complex?
    real? rational? integer? exact-integer? exact? inexact? not finite? infinite? nan? even? odd?
    boolean=? symbol=?
    length append reverse list-copy gcd lcm abs square floor ceiling truncate round char=? char<? char>? char<=?
    char>=? char-alphabetic? char-numeric? char-whitespace? char-upper-case? char-lower-case? char-upcase
    char-downcase digit-value char->integer string-length vector-length bytevector-length cons list + - *
    < <= = > >= zero? positive? negative? eq? eqv? equal? memq memv member assq assv assoc max min
    remainder modulo quotient floor-quotient floor-remainder truncate-quotient truncate-remainder))
(define can-fail '(list-tail list-ref / exact inexact numerator denominator integer->char floor/ truncate/))
(define (steady-call? e)
  (define f (car e))
  (define (constant e)                  ; (datum), or ()
    (cond ((symbol? e) '()) ((not (pair? e)) (list e)) ((eq? 'quote (car e)) (list (second e))) (else '())))
  (define (one? d)                      ; is there only one of it?
    (or (symbol? d) (boolean? d) (null? d) (and (not (memq f '(eq? memq assq))) (or (number? d) (char? d)))))
  (define (each? l)
    (and (list? l) (every? (if (memq f '(assq assv assoc))
                               (lambda (d) (and (pair? d) (one? (car d)))) one?) l)))
  (cond ((path-name? f) #t)
        ((memq f '(eqv? memv assv)) (= 3 (length e)))
        ;; eq? can say no to the same number, and equal? looks into strings and vectors
        ((memq f '(eq? equal? memq member assq assoc))
         (and (= 3 (length e))
              (let ((a (constant (second e))) (b (constant (third e))))
                (or (and (pair? a) (one? (car a)))
                    (and (pair? b) ((if (memq f '(eq? equal?)) one? each?) (car b)))))))
        (else (or (memq f always-ends) (memq f can-fail)))))
(define (compares-objects? e)
  (define (constant? e) (if (pair? e) (eq? 'quote (car e)) (not (symbol? e))))
  (and (memq (car e) '(eqv? memv assv)) (not (any? constant? (cdr e)))))
(define (ends-for-sure? e)              ; without an error, if the arguments are what it takes
  (cond ((path-name? (car e)) #t)
        ((memq (car e) '(remainder modulo quotient floor-quotient
                         floor-remainder truncate-quotient truncate-remainder))
         (and (= 3 (length e)) (whole? (third e)) (not (= 0 (third e)))))
        (else (memq (car e) always-ends))))

;;; All that s calls, directly or not, has to be steady.  And it ends if all of these do, if none leads
;;; back to s, and if there is one argument that is, at every call of itself, a part of what it was, or
;;; a smaller natural number.  (judge s) is (what-is-wrong source ...), and what is wrong is (e) or #f.
(define (judge s) (cdr (judged s)))
(define (judged s)                      ; (do-the-texts-end? what-is-wrong source ...)
  (or (source-verdict s)
      (let ((seen '()) (bad #f) (ends? #t))
        (define (visit! s path)
          (cond ((memq s path) (set! ends? #f))
                ((not (memq s seen))
                 (set! seen (cons s seen))
                 (if (not (source-calls s)) (set-source-calls! s (walk-through s)))
                 (let ((l (source-calls s)))
                   (if (and (first l) (not bad)) (set! bad (first l)))
                   (if (not (second l)) (set! ends? #f))
                   (for-each (lambda (other) (visit! other (cons s path))) (third l))))
                ((leads-back? s path) (set! ends? #f))))
        (define (leads-back? s path)    ; it was looked at before; does it come to one of these?
          (let next ((todo (list s)) (done '()))
            (cond ((null? todo) #f) ((memq (car todo) path) #t) ((memq (car todo) done) (next (cdr todo) done))
                  (else (next (append (third (source-calls (car todo))) (cdr todo)) (cons (car todo) done))))))
        (visit! s '())
        (set-source-verdict! s (cons (and (not bad) ends?) (cons bad seen)))
        (source-verdict s))))
(define (ends? s)                       ; for this the type lines have to be known
  (and (first (judged s))
       (every? (lambda (s) (or (null? (fourth (source-calls s))) (falling-argument s))) (cdr (judge s)))))
(define (falling-argument s)            ; its number, or #f
  (let* ((l (source-calls s)) (formals (list-ref l 4)) (t (source-type s)))
    (and formals
         (any? (lambda (i)
                 (let* ((x (list-ref formals i)) (ps (and (tagged? t 'fn) (fn-params t)))
                        (p (and ps (< i (length ps)) (list-ref ps i)))
                        (natural? (and p (fits? (plain p) 'nat)))
                        (tails-end? (and p (no-circle? p #t))) (parts-end? (and tails-end? (no-circle? p #f))))
                   (and (every? (lambda (call)
                                  (and (= (length call) (length formals))
                                       (let ((p (list-ref call i)))
                                         (and p (eq? x (car p))
                                              (case (cdr p)
                                                ((tail) tails-end?) ((part) parts-end?) ((less) natural?)
                                                (else #f))))))
                                (fourth l))
                        i)))
               (numbers-below (length formals))))))

;; A list can contain itself: code outside can make such a one, and `read` can.  Then its cdr is no
;; smaller, and a test that goes down it never ends.  But a (Listof T) comes to an end, and so does
;; what a type describes down to its last part.  tails-only?: if one only takes the cdr.
(define (no-circle? t tails-only?)
  (let next ((t t) (inside '()))        ; inside: the types with a name that we are in
    (define (all? ts inside) (every? (lambda (t) (next t inside)) ts))
    (cond ((no-parts? t) (not (tagged? t 'any 'void 'record)))
          ((list-type? t) (or tails-only? (next (third t) inside)))
          ((member t inside) #t)
          ((> (length inside) 40) #f)
          (else
           (case (car t)
             ((pair) (and (or tails-only? (next (second t) inside)) (next (third t) inside)))
             ((or) (all? (cdr t) inside))
             ((such) (next (third t) inside))
             ((use) (next (unfold t) (cons t inside)))
             ((rec) (or tails-only? (all? (field-types t) (cons t inside))))
             ((vec fn both param) #t)   ; one cannot go down there
             (else #f))))))

;;; What an answer means: what is known if the test says yes, and what if it says no.  This is read
;;; once, for any arguments of the types in its type line.
(define nothing-runs? (make-parameter #f))      ; then nobody calls what is mentioned, see `use!`
(define being-read (make-parameter '()))
(define (what-it-says s)                ; ((id ...) yes . no), or #f
  (define (read)
    (let* ((f (for-any-type (source-type s))) (formals (first (source-lines s))) (ids (map fresh formals))
           (places (map cons (if (null? (fn-names f)) ids (fn-names f)) ids))
           (names (home-scope (source-home s)))
           (sc (fold (lambda (id+t sc) (assume (list 'is (car id+t) (with-objects-in-type places (cdr id+t)))
                                               sc))
                     (with-names names nothing-known) (map cons ids (fn-params f))))
           (last-id (fresh 'limit))
           (text (parameterize ((whose (cons 0 (source-name s))))
                   (make-text #f (cons 'lambda (source-lines s)) (with-names names nothing-known))))
           (r (and sc (apply-text text (map (lambda (x id) (make-argument x sc (value-of id sc)))
                                            formals ids) sc #f))))
      (cons ids
            (if (not r) (cons no no)
                (cons (as-far-as (result-then r) last-id) (as-far-as (result-else r) last-id))))))
  (cond ((source-meaning s))
        ((or (in-a-question?) (memq s (being-read)) (not (tagged? (source-type s) 'fn)) (not (ends? s))
             (not (home-scope (source-home s)))
             (not (list? (first (source-lines s))))
             (not (= (length (fn-params (source-type s))) (length (first (source-lines s)))))
             (> (source-tries s) 20))
         #f)
        (else
         (let ((m (let ((watched watching?))
                    (set! watching? #f)
                    (let ((m (parameterize ((nothing-runs? #t) (being-read (cons s (being-read)))
                                            (place (source-form s)) (active '()) (readings '())
                                            (insides '()) (exactly? #f) (looks 0))
                               (quietly read (lambda (m fine?) (and fine? m))))))
                      (set! watching? watched)
                      m))))
           (if m (set-source-meaning! s m) (set-source-tries! s (+ 1 (source-tries s))))
           m))))
;; Without what it says of values that were made on the way.  Then it says less, and is still true.
(define (as-far-as f last-id)
  (case (car f)
    ((and) (apply conj (map (lambda (f) (as-far-as f last-id)) (cdr f))))
    ((or) (apply disj (map (lambda (f) (as-far-as f last-id)) (cdr f))))
    (else (if (any? (lambda (o) (and (integer? o) (> o last-id))) (objects-in-fact f)) yes f))))

;; See `meaning-of` in facts.scm.  An answer about a constant is followed to its end.
(define deep (make-parameter 0))
(define (read-meanings!)                ; before there is a question, as nothing is read in one
  (for-each (lambda (x)
              (what-it-says (cdr x)))
            sources))
(define (answer-means a yes? sc)        ; (m k) gives what k makes of the fact
  (let* ((s (cond ((assv (second a) sources) => cdr) (else #f))) (os (cddr a))
         (again? (and s (source-calls s) (pair? (fourth (source-calls s)))))
         (known? (and again? (let ((i (falling-argument s)))
                               (and i (all-there? (type-of (list-ref os i) sc))))))
         (left (if (or (not again?) known?) (looks) (- (looks) 1))))
    (and s (<= 0 left) (< (deep) 200)
         (let ((m (what-it-says s)))
           (and m (= (length os) (length (car m)))
                (let* ((f (for-any-type (source-type s)))
                       (places (append (map cons (car m) os)
                                       (if (null? (fn-names f)) '() (map cons (fn-names f) os)))))
                  (and (every? (lambda (o+t) (has-type? (car o+t) (with-objects-in-type places (cdr o+t)) sc))
                               (map cons os (fn-params f)))
                       (lambda (k)
                         (parameterize ((looks left) (deep (+ 1 (deep))))
                           (k (with-objects places ((if yes? cadr cddr) m))))))))))))
(define (all-there? t)                  ; is its whole shape known?  Then the test comes to an end in it
  (let ((t (plain t)))
    (case (tag t)
      ((use any var) #f) ((or) (every? all-there? (cdr t)))
      ((pair) (and (all-there? (third t)) (all-there? (second t)))) (else #t))))

;;; A call: what its type says, and that this is the answer for these arguments.
(define (rule-for s)
  (lambda (e sc want)
    (let* ((f (look (car e) sc #f)) (args (map-in-order with-a-name (read-arguments (cdr e) sc)))
           (r (apply-to f args sc want)) (rs (map argument-result args)))
      (if (or (never? r) (memq #f rs)) r
          (let ((answer (apply yes-to (source-id s) (map result-object rs))))
            (make-result (result-type r) (conj (result-then r) answer) (conj (result-else r) (opposite answer))
                         (result-after r) (result-object r)))))))
(define (rule-of-source s type)         ; one for each source, so that it can be found again
  (set-source-type! s type)
  (or (any? (lambda (l) (and (eq? s (cdr l)) (car l))) rules-of-sources)
      (let ((rule (rule-for s))) (set! rules-of-sources (cons (cons rule s) rules-of-sources)) rule)))
(define (rule-if-asked x d rule)        ; for a call of x: d is its definition, or it has this rule
  (let ((s (cond ((not meaning-of) #f) (d (source-of-item (definition-item d))) (else (source-of-rule rule)))))
    (if s (and (source-asked? s) (not (first (judge s))) (not (and (near-guards? s) (sees-guards? s))) (tagged? (source-type s) 'fn) (rule-for s))
        (if d (definition-rule d) rule))))
(define (rule-for-others x type)        ; so that the types of other programs can ask for it
  (let ((s (and (tagged? type 'fn 'both) (not (assigned-in-home? x home-now)) (source-of x home-now))))
    (and s (rule-of-source s type))))
(define (tests-for t)                   ; those that the types of this program ask for, and what these
  (define asked                         ; call, about one value like that
    (fold (lambda (x l)
            (let ((s (source-of x home-now)))
              (fold (lambda (s l) (if (memq s l) l (cons s l))) l
                    (if (and s (source-asked? s)) (reverse (cdr (judge s))) '()))))
          '() (if home-now (first-ones asked-in-types (min 20 (length asked-in-types))) '())))
  (define (about-one? s)
    (let ((f (source-type s)))
      (and (source-asked? s) (tagged? f 'fn) (= 1 (length (fn-params f))) (not (first (judge s)))
           (fits? t (plain (first (fn-params (for-any-type f))))))))
  (map source-id (filter about-one? (reverse asked))))

;;; A hint, if (sorted? l) is missing: why its text does not help.
(define (why-not-read f)
  (let* ((a (and (memq (car f) '(is isnt)) (tagged? (second f) 'ask) (second f)))
         (s (and a (assv (second a) sources))))
    (and s (not (ends? (cdr s)))
         (list "I do not see that" (code (source-name (cdr s)))
               "always ends, so I do not read what its answer means"))))
