;;; Procedures without a type line, and loops.
;;;
;;; Nobody has said what such a procedure takes.  So it has no type, and its text is read again at
;;; each call: with the arguments of this call, and with all that is known there.  Where a name
;;; stands for it, the variable knows the text.  The facts of the place where it was written are
;;; still true where it is called, because it can only be called by somebody inside of that place.
(define-record-type text
  (new-text name clauses scope whose lines ids) text?
  (name text-name)                      ; that it can call itself by, or #f
  (clauses text-clauses)                ; ((formals form ...) ...)
  (scope text-scope)                    ; where it stands, with its own name
  (whose text-whose)                    ; and in which form of the program that is
  (lines text-lines)                    ; of a loop: ((variable . type) ...); and #f if it is none
  (ids text-ids))                       ; ((variable . number) ...): what these types mention
(define (make-text name e sc)           ; e: a lambda or a case-lambda
  (new-text name (if (eq? 'lambda (car e)) (list (cdr e)) (cdr e)) sc (whose) #f '()))
(define (text-named x sc)
  (let* ((b (lookup x sc)) (v (and b (eq? 'variable (car b)) (second b))))
    (and v (not (variable-holds v)) (variable-text v))))
(define (text-of e sc)                  ; if e is a lambda, or the name of one
  (if (form-of? e 'lambda 'case-lambda) (make-text #f e sc) (text-named e sc)))

;;; A name as a value.  What is wanted says what the procedure will be given.  If that says nothing, as
;;; Any does, then it is looked at for arguments of any kind.  Code that is not checked can call it,
;;; so what it assigns has to be known, and what it uses has to be there.  If it is mentioned where
;;; that is just being looked at, then all that is known is that it is a procedure.
(define insides (make-parameter '()))   ; the texts that we are in without rounds
(define for-anything? (make-parameter '()))     ; those that are looked at for anything
(define (text-value t sc want)
  (define (read c ts f sc2)             ; see `look-as`
    (if (fn-test f)                     ; what the test says, a look in rounds would not tell
        (begin
          (if (memq t (insides)) (needs-a-line-as-it-calls-itself (text-name t)))
          (parameterize ((insides (cons t (insides)))) (look-at-body c ts f sc2)))
        (let* ((limit (fresh 'body)) (xs (names-of (car c))) (rs (values-given (car c) xs ts f))
               (places (places-of (car c) rs f)) (sc (fold learn sc rs))
               (want (with-objects-in-type places (fn-result f))))
          (list (if sc (seen-from-outside (result-type (read-text t c (map cons xs rs) sc want))
                                          places limit)
                    none)
                #f))))
  (if (and (not (to-be-called? want))
           (or (memq t (for-anything?)) (and want (none? (meet want 'procedure)))))
      (value 'procedure)
      (parameterize ((whose (text-whose t))
                     (for-anything? (if (to-be-called? want) (for-anything?) (cons t (for-anything?)))))
        (for-each note-read! (text-clauses t))
        (look-at-clauses (text-clauses t) (with-names (scope-names (text-scope t)) sc) want read))))
(define (to-be-called? want)            ; and it is said with what
  (and want (any? (lambda (m) (tagged? m 'fn 'both)) (kinds-in want))))
(define (loop-of-clause c)              ; if this is being looked at
  (any? (lambda (t) (and (text-lines t) (memq c (text-clauses t)) t)) (insides)))
(define (needs-a-line-as-it-calls-itself x)
  (wrong (list (code x) "can call itself, so it" needs-a-line (code (list ': x '(-> ...))))))
(define (mentioned v d sc want)         ; the variable v of the definition d has a text
  (if (or (to-be-called? want) (not d) (not ((kind? 'procedure) (definition-item d))))
      (text-value (variable-text v) sc want)
      (begin                            ; whatever it is given
        (if (and (eq? 'waiting (definition-state d)) (not (memq d (looking-at)))) (look-now-at! d))
        (cond ((eq? 'broken (definition-state d)) (wrong))
              ((definition-type d) => value)
              ((memq d (looking-at)) (value 'procedure))
              (else (as-a none (value 'any)))))))       ; there is a complaint about it
(define (must-be-there! x sc)           ; the name x is mentioned, and gets another name
  (let ((d (defined-in-program x sc))) (if d (use! x d))))

;;; A call.  given: for each name of the clause c, (expression . result) or (expression . text).
(define (apply-text t args sc want)
  (let ((c (any? (lambda (c) (and (takes? (car c) (length args)) c)) (text-clauses t))))
    (if (not c)
        (wrong (if (pair? (cdr (text-clauses t)))
                   (string-append "this does not take " (counted (length args) "argument"))
                   (string-append "this takes " (how-many (caar (text-clauses t))) " and gets "
                                  (number->string (length args))))))
    (read-text t c (given-for (car c) args sc) sc want)))
(define (takes? formals n)
  (cond ((pair? formals) (and (> n 0) (takes? (cdr formals) (- n 1)))) ((null? formals) (= n 0))
        (else #t)))
(define (how-many formals)
  (if (list? formals) (counted (length formals) "argument")
      (string-append (counted (- (length (names-of formals)) 1) "argument") " or more")))
(define (given-for formals args sc)
  (define (typed a)
    (define e (argument-expression a))
    (or (argument-result a) (one-value-of e (look e (argument-scope a) #f))))
  (define (text a)
    (let ((e (argument-expression a)) (sc (argument-scope a)))
      (if (symbol? e) (must-be-there! e sc))
      (text-of e sc)))
  (cond ((null? formals) '())
        ((pair? formals)
         (let ((a (car args)))
           (cons (cons (argument-expression a)
                       (or (argument-result a) (text a) (typed a)))
                 (given-for (cdr formals) (cdr args) sc))))
        (else (let ((rs (map-in-order typed args)))
                (list (cons formals
                            (also (apply conj (map result-after rs))
                              (value (fold pair-type 'null
                                           (reverse (map (lambda (r) (type-now r sc)) rs)))))))))))
(define (read-once t c given sc want)
  (let* ((xs (names-of (car c))) (forms (map (lambda (x) (cdr c)) xs))
         (vs (map (lambda (x) (new-variable x (cdr c) #f)) xs)))
    (note-read! c)
    (parameterize ((whose (text-whose t)) (exactly? #f))
      (settled vs
        (lambda ()
          (let ((rs (map-in-order (lambda (l) (named-value (first l) (second l) (third l) sc))
                                  (map list vs xs (map cdr given)))))
            (with-variables xs vs forms rs (map result-after rs)
              (with-names (scope-names (text-scope t)) sc)
              (lambda (sc) (body (cdr c) sc want)))))))))
;; The result for the variable v with the name x, that gets g, a result or a text.
(define (named-value v x g sc)
  (let ((t (and (text? g) (not (variable-holds v)) g)))
    (set-variable-text! v t)
    (with-object x (cond (t (value 'procedure)) ((text? g) (text-value g sc #f)) (else g)))))

;;; If a procedure calls itself, one look has to do for any number of calls.  This goes in rounds.
;;; First the types of the arguments are what they are at the first call, and nobody knows what the
;;; procedure gives.  Then each call inside that needs more makes the types larger, and so does the
;;; value.  When a round finds nothing new, all that it has found is so in every round: it is so at
;;; the first call, and if it is so at one call, then at the next.  That is an induction.
;;;
;;; With facts it goes the other way round.  Many are guessed from what stands in the text, see
;;; guesses.scm, and each one that a call does not keep is crossed out.  The variables have names for
;;; that, the numbers in ids.  A variable that is only handed on stays the value that it was.
;;;
;;; A text that does not mention itself is read as if it stood at the call.  But it can come back to
;;; itself through others, or through a procedure that it is given.  If it is given another text then,
;;; as in (call (lambda () (call (lambda () 5)))), that is read for itself again, and this ends, as a
;;; program has only so many texts.  If not, the look is given up, and once more it goes in rounds.
(define-record-type a-round
  (new-round text clause lines given age types out changed? number ids facts kept result) round?
  (text round-text) (clause round-clause) (given round-given)
  (lines round-lines)                   ; ((variable . type) ...), said or supposed
  (age round-age)                       ; type variables with a larger number are younger
  (types round-types set-round-types!)  ; or texts, or #f if this is no round, but a single look
  (out round-out set-round-out!)        ; the type of the value
  (changed? round-changed? set-round-changed!) (number round-number set-round-number!)
  (ids round-ids) (facts round-facts set-round-facts!)
  (kept round-kept set-round-kept!)     ; for each variable the result that it always is, or #f
  (result round-result set-round-result!))      ; (id . facts): what is so of the value, if it is id
(define active (make-parameter '()))    ; those that we are in
(define (active-round t c given)
  (any? (lambda (r)
          (and (eq? t (round-text r)) (eq? c (round-clause r))
               (or (calls-itself? t c) (same-texts? (map cddr given) (map cddr (round-given r)))) r))
        (active)))
(define (calls-itself? t c) (and (text-name t) (mentions? (text-name t) (cdr c))))
(define (same-texts? as bs)             ; from one place in the program, but not always for one scope
  (or (null? as)
      (and (if (text? (car as))
               (and (text? (car bs))
                    (eq? (cdar (text-clauses (car as))) (cdar (text-clauses (car bs)))))
               (not (text? (car bs))))
           (same-texts? (cdr as) (cdr bs)))))
(define round-limit 40)
(define readings (make-parameter '()))  ; the calls that lead here, the last one first
(define (read-text t c given sc want)
  (define (inside round thunk) (parameterize ((active (cons round (active)))) (thunk)))
  (define (named given) (map cons (names-of (car c)) given))      ; ((name expression . result) ...)
  (define (rounds) (in-rounds t c (named given) sc want inside))
  (define (single)
    (let* ((round (new-round t c '() (named given) #f #f #f #f 0 '() '() '() #f)) (outer complaints)
           (r (stopped-by (lambda (x) (eq? x round))
                          (lambda () (inside round (lambda () (read-once t c given sc want)))))))
      (if (eq? r round) (begin (set! complaints outer) (rounds)) r)))
  (let ((round (active-round t c (named given))))
    ;; a procedure can be made by something that never gives it, as (begin (raise 1) (lambda () 1))
    (cond ((not (fold learn sc (filter result? (map cddr (named given))))) never)
          ((and round (round-types round)) (next-call round (named given) sc) (value-of-round round))
          (round (raise round))
          (else (parameterize ((readings (if (or (text-lines t) (null? given)) (readings)
                                               (cons (place) (readings)))))
                  (if (or (calls-itself? t c) (pair? (or (text-lines t) '()))) (rounds) (single)))))))
(define (mentions? x e)                 ; each name means one thing in the whole program
  (cond ((pair? e) (or (mentions? x (car e)) (mentions? x (cdr e))))
        ((vector? e) (mentions? x (vector->list e)))    ; in a template it can have code in it
        (else (eq? x e))))
;; A loop often collects something and gives it back at the end.  If it is refused, it is read again as
;; if a variable that starts with () or #f had the type that is wanted of the loop.
(define (in-rounds t c given sc want inside)
  (define (starts-empty? p)
    (and (result? (cddr p)) (memq (result-type (cddr p)) '(null false))
         (fits? (result-type (cddr p)) (plain want))))
  (define supposed                      ; ((variable . type) ...)
    (if (and want (not (fits? 'any want)))
        (map (lambda (p) (cons (car p) (plain want)))
             (filter (lambda (p) (and (starts-empty? p) (not (assq (car p) (or (text-lines t) '())))))
                     given))
        '()))
  (let* ((outer complaints) (r (rounds-with (or (text-lines t) '()) t c given sc want inside)))
    (or (and (not (eq? outer complaints)) (pair? supposed)
             (let ((better (quietly (lambda ()
                                      (rounds-with (append supposed (or (text-lines t) '())) t c given sc want inside))
                                    (lambda (r fine?) (and fine? r)))))
               (if better (set! complaints outer))
               better))
        r)))
(define (rounds-with lines t c given sc want inside)
  (define age (fresh 'round))
  (define xs (names-of (car c)))
  (define ids (map fresh xs))
  (define start (with-names-for-all given))
  (define sc-at-start (fold learn sc (filter result? (map cddr start))))
  ;; with names for the values it can turn out that nobody gets here
  (if sc-at-start (rounds-from sc-at-start start ids xs age lines t c given sc want inside) never))
(define (rounds-from sc-at-start start ids xs age lines t c given sc want inside)
  (define (line-of x)
    (cond ((assq x lines)
           => (lambda (l)
                (with-objects-in-type (map (lambda (b id) (cons (cdr b) id)) (text-ids t) ids)
                                      (cdr l))))
          (else #f)))
  (define (at-first p)
    (define x (car p)) (define e (cadr p)) (define g (cddr p))
    (let ((line (line-of x)))
      (cond (line (held-to (with-objects-in-type (objects-of ids start) line) e g sc-at-start) line)
            ((text? g) g)
            (else (grown age none (type-now g sc-at-start))))))
  (define types (map-in-order at-first start))
  (define guessed (guesses t c xs ids types (objects-of ids start) sc-at-start))
  (define round
    (new-round t c lines start age types none #f 0 ids
      (still-true guessed (objects-of ids start) sc-at-start)
      (map (lambda (p) (and (result? (cddr p)) (not (line-of (car p))) (handed-on? (car p) t c)
                            (cddr p)))
           start)
      (let ((id (fresh 'result))) (cons id (guesses-about-result id ids guessed)))))
  (define (now x id t kept) (cons x (cond ((text? t) t) (kept) (else (named-by id t)))))
  (define (facts-now) (map (lambda (f) (with-objects (kept-places round) f)) (round-facts round)))
  (define (see-to-result! r new)        ; which guesses about the value are still so?
    (let* ((r (with-object 'result r)) (sc (learn r (fold assume sc (facts-now)))) (old (round-result round))
           (places (cons (cons (car old) (result-object r)) (kept-places round)))
           (facts (cond ((never? r) (cdr old)) (else (filter (lambda (f) (and (without-variables? f round)
                                                       (or (fits? new 'int) (not (eq? 'ge (car f))))
                                                       (prove (with-objects places f) sc)))
                                      (cdr old))))))
      (if (not (= (length facts) (length (cdr old)))) (set-round-changed! round #t))
      (set-round-result! round (cons (car old) facts))))
  (define (larger old r)                ; the type of the value, after a look
    (let ((new (result-type r)))
      (cond ((fits? new old) old)
            ;; it is enough to know that this is what is wanted, where it would grow and grow
            ((and want (> (round-number round) 3)) want)        ; r is in it, `look` has seen to that
            (else (larger-type round old new)))))
  (let next ()
    (let ((outer complaints) (old (round-out round)))
      (set-round-number! round (+ 1 (round-number round)))
      (set-round-changed! round #f)
      (if watching? (show-round (round-number round) xs (round-types round)
                                (worth-showing (facts-now) ids (round-types round))))
      ;; if a text has become a type, then what it gives can be more in this round
      (inside round
        (lambda ()
          (for-each (lambda (p) (if (text? (cddr p)) (see-to round (car p) (cadr p) (cddr p) '() sc)))
                    given)))
      (let* ((now (map now xs ids (round-types round) (round-kept round)))
             ;; with these facts it can turn out that nobody gets here at all
             ;; (first the types, as what a test means is only read if its arguments have the right ones)
             (known (fold assume (fold learn sc (filter result? (map cdr now))) (facts-now)))
             (r (if known (inside round (lambda () (read-once t c now known want))) never))
             (new (larger old r)))
        (set-round-out! round new)
        (see-to-result! r new)
        ;; what is wrong now will be wrong with larger types too
        (if (and (eq? outer complaints) (or (round-changed? round) (not (equal? old new)))) (next)
            (value-of-round round))))))
(define (kept-places round)
  (filter cdr (map (lambda (id kept) (cons id (and kept (result-object kept))))
                   (round-ids round) (round-kept round))))
(define (without-variables? f round)    ; f says something of all rounds, and not of one
  (let ((kept (map car (kept-places round))))
    (not (any? (lambda (id) (and (memv id (round-ids round)) (not (memv id kept)))) (objects-in-fact f)))))
(define (value-of-round round)          ; with a name, and what is known of it
  (let ((r (with-object 'result (value (round-out round)))) (known (round-result round)))
    (if (never? r) r
        (also (apply conj (map (lambda (f)
                                 (with-objects (cons (cons (car known) (result-object r)) (kept-places round)) f))
                               (filter (lambda (f) (without-variables? f round)) (cdr known))))
              r))))
;; Of what stays true: not what the types say, or what another fact says better.
(define (worth-showing facts ids types)
  (define sc
    (fold assume nothing-known
          (map (lambda (id t) (if (text? t) yes (list 'is id t))) ids types)))
  (define (better? f g)                 ; f is what g says, or less
    (and (eq? 'ge (car g)) (< (constant-of (second g)) (constant-of (second f)))
         (equal? (terms-of (second g)) (terms-of (second f)))))
  (define (half-of-= f)                  ; and the other half is there too
    (any? (lambda (g) (and (eq? 'ge (car g)) (equal? (fixed 0) (combine 1 (second f) 1 (second g))))) facts))
  (filter (lambda (f)
            (or (not (eq? 'ge (car f))) (half-of-= f) (not (or (prove f sc) (any? (lambda (g) (better? f g)) facts)))))
          facts))
;; After two rounds, lists in a list, or at its end, are taken for lists of any length too, and of
;; several values those in one place go together.  40 rounds are enough for a loop that hands a value
;; on from one variable to the next, 40 times.  If a type is large after 10 rounds and still grows,
;; then it always will, and the larger it is, the longer each round takes.
(define (larger-type round old new)
  (define (rougher t)
    (let-values (((many others) (separated (lambda (m) (tagged? m 'many)) (parts t))))
      (join* (append (if (null? many) '() (list (all-in-one many))) (map part others)))))
  (define (part m)
    (cond ((list-type? m) (list-of (general-list (rougher (third m)))))
          ((tagged? m 'pair) (pair-type (rougher (second m)) (general-list (rougher (third m)))))
          (else m)))
  (define (all-in-one ms)               ; of equal length, as others are not wanted anywhere
    (if (any? (lambda (m) (not (= (length m) (length (car ms))))) ms) (join* ms)
        (cons 'many (apply map (lambda ts (general-list (rougher (widened (join* ts))))) (map cdr ms)))))
  (if (or (= (round-number round) round-limit) (and (> (round-number round) 10) (larger-than? 100 old)))
      (wrong it-grows))
  (let ((t (grown (round-age round) old new))) (if (> (round-number round) 2) (rougher t) t)))
;; Its texts are looked at for what the round knows now, and that can bring us here once more.  So each
;; variable is seen to for itself, and what it is after such a look counts.
(define (next-call round given sc)      ; the text is called inside of itself
  (let* ((given (with-names-for-all given)) (inside (fold learn sc (filter result? (map cddr given)))))
    (if inside (call-with-these round given inside))))      ; if not, then nobody gets here
(define (call-with-these round given sc)
  (let* ((places (objects-of (round-ids round) given))
         (facts (still-true (round-facts round) places sc))
         (kept (map (lambda (r id)
                      (and r (equal? (result-object r) (cdr (assv id places))) r))
                    (round-kept round) (round-ids round))))
    (if (not (and (equal? kept (round-kept round)) (= (length facts) (length (round-facts round)))))
        (set-round-changed! round #t))
    (set-round-facts! round facts)
    (set-round-kept! round kept)
    (for-each (lambda (p) (see-to round (car p) (cadr p) (cddr p) places sc)) given)))
(define (with-names-for-all given)
  (map (lambda (p)
         (cons (car p) (cons (cadr p) (if (text? (cddr p)) (cddr p) (with-object (car p) (cddr p))))))
       given))
(define (objects-of ids given)          ; ((id . object) ...)
  (map (lambda (id p) (cons id (if (text? (cddr p)) (fresh 'text) (result-object (cddr p))))) ids given))
;; Those of the facts (ge s) that are so for these objects.  Many differ in the constant alone: what is
;; so with a smaller one is so, and what is not so with a larger one is not.
(define (still-true facts places sc)
  (define (one-of? answers f more?)
    (any? (lambda (g) (and (equal? (terms-of (second f)) (terms-of (second g)))
                           (more? (constant-of (second f)) (constant-of (second g)))))
          answers))
  (let next ((l facts) (so '()) (not-so '()) (out '()))
    (if (null? l) (reverse out)
        (let ((f (with-objects places (car l))))
          (cond ((not (tagged? f 'ge)) (next (cdr l) so not-so (if (prove f sc) (cons (car l) out) out)))
                ((one-of? so f >=) (next (cdr l) so not-so (cons (car l) out)))
                ((one-of? not-so f <=) (next (cdr l) so not-so out))
                ((prove f sc) (next (cdr l) (cons f so) not-so (cons (car l) out)))
                (else (next (cdr l) so (cons f not-so) out)))))))
(define (see-to round x e g places sc)
  (define xs (names-of (car (round-clause round))))
  (define (now) (cdr (assq x (map cons xs (round-types round)))))
  (define (change! new)
    (set-round-changed! round #t)
    (set-round-types! round (map (lambda (y t) (if (eq? x y) new t)) xs (round-types round))))
  (let ((t (now)))
    (cond ((assq x (round-lines round))
           (held-to (with-objects-in-type places t) e g sc))
          ((eq? t g))                   ; a text, and it hands it on as it is
          ((text? t)                    ; from now on it is one of several
           (change! none)               ; what others put there while we look at it, stays there
           (let ((r (text-value t sc #f))) (change! (larger-type round (now) (result-type r))))
           (see-to round x e g places sc))
          (else
           (let ((r (cond ((not (text? g)) g)
                          ((attempt (lambda () (text-value g sc t)))
                           => (lambda (r) (if (fits? (result-type r) t) r (text-value g sc #f))))
                          (else (text-value g sc #f))))
                 (t (now)))
             (if (not (good? r t sc)) (change! (larger-type round t (type-now r sc)))))))))
(define (held-to line e g sc)           ; a type line for a variable of a loop
  (let ((r (if (text? g) (text-value g sc line) g)))
    (if (not (or (good? r line sc) (and (result? g) (looked-at-again e sc line))))
        (mismatch e r sc line line))))

;;; What nobody calls is looked at in the end, for arguments of any kind.
(define read-already '())               ; the bodies of all texts that somebody has read
(define (note-read! c)
  (if (not (memq (cdr c) read-already)) (set! read-already (cons (cdr c) read-already))))
(define (read? t) (any? (lambda (c) (memq (cdr c) read-already)) (text-clauses t)))
;; Those of the program come first, see `look-at-the-unread!`, and then those inside of others.
(define for-the-end '())                ; ((text . thunk) ...), and the thunk looks at it
(define (look-in-the-end! t look)       ; what is known of it now counts, and not what was before
  (define (same? l) (eq? (cdar (text-clauses (car l))) (cdar (text-clauses t))))
  (set! for-the-end
    (cons (cons t (lambda () (parameterize ((active '()) (readings '()) (whose (text-whose t))) (look))))
          (filter (lambda (l) (not (same? l))) for-the-end))))
(define (look-at-the-inner-ones!)
  (define (look thunk)                  ; it can be the first one who assigns a variable
    (let ((outer complaints))
      (if (variable? (stopped-by variable? thunk)) (begin (set! complaints outer) (look thunk)))))
  (for-each (lambda (l) (if (not (read? (car l))) (catch (lambda () (look (cdr l))) report)))
            (reverse for-the-end)))
