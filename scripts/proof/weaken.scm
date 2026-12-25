;;; weaken.scm NAME KERNEL OUT: copy kernel.scm with one guard or one rule
;;; switched off, or with one mistake in it.  Without a guard the kernel accepts
;;; something false (see gallery.scm); without a rule it refuses something true;
;;; and each of them must be noticed by some test.  check_kernel.py tries them all.
;;; weaken.scm guards | mistakes: list the guards and rules, or the mistakes.
;;; The text to change must be there exactly once, so this fails when the kernel
;;; is edited and nobody looked at what that does.
;;;
;;; The kernel also checks the recursors it makes, and that check catches two of
;;; these mistakes a second time.  For those two it is switched off as well.
(import (scheme base) (scheme file) (scheme write) (scheme process-context))
(define recursor-check
  '("(check-recursor (with-pending env (list d)) rec type fixed ps cs rules)" "#t"))
(define guards
  `((type-in-type
     ("(mk-sort (level-succ (sort-level t)))"
      "(mk-sort (level-max (level-succ level-zero) (sort-level t)))"))
    (impredicative-type ("(mk-sort (level-imax l1 l2))" "(mk-sort l2)"))
    (field-universe
     ("(refuse \"constructor field is in too large a universe\" cname (binder-name t))" "#f"))
    (positivity
     ("(refuse \"the type occurs to the left of an arrow\" cname (fvar-name x))" "#f"))
    (large-elimination
     ("(large? (and small? (or (level-never-zero? level) (null? cs) (memq 'K fs) (memq 'eta fs))))" "(large? #t)"))
    (proof-irrelevance ("(and (prop? env type)" "(and #t"))
    (own-index ("(and (pair? is) (or (mentions? (car is) name) (any (cdr is))))" "#f"))
    (parameters
     ("(refuse \"the type occurs at parameters other than its own\" cname t)" "#f")
     ,recursor-check)
    (own-type
     ("(let ((indices (self-application t name (length ps) nindices)))"
      "(let ((indices (or (self-application t name (length ps) nindices) '())))")
     ,recursor-check)
    (undeclared-universe ("(refuse \"undeclared universe parameter\" name p)" "#f"))
    (declared-twice ("(if (environment-ref env name) (refuse \"already declared\" name))" "#f"))
    (standard-equality ("(if (not (standard-equality? env))" "(if #f"))
    (standard-numbers ("(if (and check? (not (standard-numbers? env)))" "(if #f"))
    (projection ("(projections? (and only small? (= nindices 0)))" "(projections? (and only (= nindices 0)))"))
    (one-element ("(or (prop? env (binder-type t)) (one-element? env (binder-type t)))" "#t"))
    (claimed-features
     ("(and right? (if claims (memq feature claims) wanted?))" "(if claims (memq feature claims) (and right? wanted?))"))
    ;; rules
    (beta ("((lam) (whnf-core env (beta head (term-args t))))" "((lam) t)")
          ("(and v (beta v (term-args t)))" "(and v (apply-term v (term-args t)))")
          ("(beta rhs (append " "(apply-term rhs (append "))
    (delta ("(let ((v (constant-value env head)))" "(let ((v #f))")
           ("(and d (eq? (declaration-kind d) 'definition) (declaration-height d))" "#f"))
    (zeta ("((let) (whnf-core env (apply-term (whnf-core env head) (term-args t))))" "((let) t)")
          ("((let) (whnf-core env (instantiate (let-body t) (let-value t))))" "((let) t)"))
    (congruence ("(and (eq? (term-kind f) (term-kind g))" "(and #f"))
    (recursors-compute ("((recursor) (reduce-recursor env d head (term-args t)))" "((recursor) #f)"))
    (quotients-compute ("((quotient) (reduce-quotient env d (term-args t)))" "((quotient) #f)"))
    (proofs-are-equal ("((proof-eq env a b) => (lambda (r) (eq? r 'yes)))" "(#f #f)"))
    (K ("(and (recursor-k? r) (nullary-constructor env r major))" "#f"))
    (eta ("(and (lam? a) (not (lam? b))" "(and #f"))
    (numbers-have-constructors ("(cond ((not (lit? t)) t)" "(cond (#t t)"))
    (projections-compute ("(let ((r (reduce-proj env head)))" "(let ((r #f))"))
    (records-compute ("(if (recursor-eta r) (as-record env major) (open-number major))" "(open-number major)"))
    (record-eta ("((or (made? x) (made? y))\n" "((or (made? x) (made? y)) #f)\n (#f\n"))
    (one-element-types ("(else (and (one-element? env type) (types-eq?)))" "(else #f)"))
    (recursor-that-waits ("(and (types-eq?) (def-eq-again env x1 y1))" "#f"))
    (level-laws ("(or (level-same? a b) (and (level<=? a b) (level<=? b a)))" "(level-same? a b)"))))
;; Mistakes one could make while editing the kernel.  mutate.py makes all the simple
;; ones, thousands; these are the ones that somebody thought of, or that a test had
;; to be written for.
(define mistakes
  '(
    ;; Levels.
    (imax-is-max ("(if (equal? b '(0))" "(if #f"))
    (offsets-ignored ("(and t (<= (cdar ts) (cdr t)) (every (cdr ts)))" "(and t (every (cdr ts)))"))
    (constants-ignored ("(or (<= (car m) (car n))" "(or #t"))
    (parameters-never-zero ("(and (split (cdr ps) (cons (car ps) zeros))" "(and #t"))
    (less-is-equal ("(and (level<=? a b) (level<=? b a))" "(level<=? a b)"))
    ;; Terms.
    (value-of-a-let-overlooked
     ("(flags-or (term-flags value) (term-flags body))" "(term-flags body)"))
    (first-level-overlooked
     ("(loop (cdr ls) (flags-or f (level-flags (car ls))))"
      "(loop (cdr ls) (level-flags (car ls)))"))
    (terms-with-one-hash
     ("(or (eq? a b)\n      (and (= (term-hash a) (term-hash b))"
      "(or (= (term-hash a) (term-hash b))\n      (and (eq? a b)"))
    (names-with-one-hash
     ("((const) (and (eq? (const-name a) (const-name b))" "((const) (and #t"))
    (looks-without-end ("(< (* 4 looks) (+ 4000 (- step-limit steps-left)))" "#t"))
    (no-looks-at-all ("(< (* 4 looks) (+ 4000 (- step-limit steps-left)))" "#f"))
    (looks-not-renewed ("(set! looks 0)" "#t"))
    ;; Typing.
    (argument-not-checked
     ("(if check? (check env (car args) (instantiate* (binder-type type) vals)))" "#t"))
    (function-not-checked ("(infer env (term-head t) check?)" "(infer env (term-head t) #f)"))
    (body-not-checked
     ("(body (infer env (instantiate (binder-body t) x) check?))"
      "(body (infer env (instantiate (binder-body t) x) #f))"))
    (binder-type-not-checked ("(if check? (infer-sort env (binder-type t) #t))" "#t"))
    (forall-type-not-checked
     ("(l1 (infer-sort env (binder-type t) check?))" "(l1 (infer-sort env (binder-type t) #f))"))
    (forall-body-not-checked
     ("(l2 (infer-sort env (instantiate (binder-body t) x) check?))"
      "(l2 (infer-sort env (instantiate (binder-body t) x) #f))"))
    (not-a-type-is-fine ("(refuse \"not a type\" t s)" "level-zero"))
    (type-of-types-stays ("((sort) (mk-sort (level-succ (sort-level t))))" "((sort) t)"))
    (let-value-not-checked ("(check env value (let-type t))" "(infer env value #f)"))
    (let-value-of-another-type ("(check env value (let-type t))" "(infer env value #t)"))
    (let-type-not-checked ("(infer-sort env (let-type t) #t)" "#t"))
    (let-body-not-checked
     ("(infer env (instantiate (let-body t) (let-value t)) check?)"
      "(infer env (instantiate (let-body t) (let-value t)) #f)"))
    (let-value-lost-in-typing
     ("(infer env (instantiate (let-body t) (let-value t)) check?)"
      "(infer env (instantiate (let-body t) (fresh-fvar (let-name t) (let-type t))) check?)"))
    (let-value-has-the-written-type
     ("(hash-table-set! checked value (check env value (let-type t)))"
      "(begin (check env value (let-type t)) (hash-table-set! checked value (let-type t)))"))
    (let-value-not-remembered ("(hash-table-set! checked value (check" "(begin (check"))
    (checked-in-another-question ("(set! checked #f)" "#t"))
    (levels-not-counted
     ("(if (not (= (size (const-levels t)) (size (declaration-params d))))" "(if #f"))
    (type-keeps-its-levels
     ("(at-levels d (declaration-type d) (const-levels t))" "(declaration-type d)"))
    ;; Computing.
    (arguments-after-beta-lost
     ("(apply-term (instantiate* f vals) args)" "(instantiate* f vals)"))
    (let-value-lost-in-computing
     ("((let) (whnf-core env (instantiate (let-body t) (let-value t))))"
      "((let) (whnf-core env (instantiate (let-body t) (let-type t))))"))
    (definition-keeps-its-levels
     ("(at-levels d (declaration-value d) (const-levels head))" "(declaration-value d)"))
    (copy-for-any-levels ("(and last (levels-seen-same? (cadr last) levels))" "last"))
    (copy-of-any-part
     ("(and (eq? (caar c) part) (eq? (cdar c) params))" "(eq? (cdar c) params)"))
    (copy-for-any-parameters
     ("(and (eq? (caar c) part) (eq? (cdar c) params))" "(eq? (caar c) part)"))
    (new-copy-under-the-old-levels ("(set-cdr! last new)" "(set-cdr! (cdr last) (cdr new))"))
    ;; Comparing.
    (sorts-all-equal ("((sort) (level=? (sort-level a) (sort-level b)))" "((sort) #t)"))
    (levels-of-constants-ignored
     ("(and (level=? (car x) (car y)) (loop (cdr x) (cdr y)))" "#t"))
    (second-level-ignored
     ("(and (level=? (car x) (car y)) (loop (cdr x) (cdr y)))" "(level=? (car x) (car y))"))
    (constants-by-levels-only
     ("(and (eq? (const-name a) (const-name b))\n       (let loop" "(and #t\n       (let loop"))
    (variables-all-equal ("(if (eqv? (fvar-id a) (fvar-id b)) #t 'unknown)" "#t"))
    (functions-all-equal ("((fvar) (eqv? (fvar-id f) (fvar-id g)))" "((fvar) #t)"))
    (proofs-of-anything-equal ("(if (def-eq? env type (infer env b #f)) 'yes 'no)" "'yes"))
    (binder-types-ignored ("(and (def-eq? env (binder-type a) (binder-type b))" "(and #t"))
    (arguments-ignored ("(else (and (def-eq? env (car x) (car y)) (loop (cdr x) (cdr y))))" "(else #t)"))
    (same-shape-is-the-same
     ("((not (eq? (term-kind a) (term-kind b))) 'unknown)"
      "((and (app? a) (app? b)) #t) ((not (eq? (term-kind a) (term-kind b))) 'unknown)"))
    (arguments-not-compared-first
     ("(or (same-spine? env a b) (remember-failure! a b))" "(remember-failure! a b)"))
    (different-calls-forgotten ("(or (same-spine? env a b) (remember-failure! a b))" "(same-spine? env a b)"))
    (different-calls-kept-for-ever ("(vector-fill! failed '())" "#t"))
    (different-calls-by-their-place-only
     ("(and (term-same? a (car p)) (term-same? b (cdr p)))" "#t"))
    (different-calls-by-the-first-only
     ("(and (term-same? a (car p)) (term-same? b (cdr p)))" "(term-same? a (car p))"))
    (different-calls-by-the-second-only
     ("(and (term-same? a (car p)) (term-same? b (cdr p)))" "(term-same? b (cdr p))"))
    (heights-all-equal ("(+ 1 (term-height env value))" "1"))
    (eta-without-looking
     ("(and (pi? type)\n              (def-eq? env a" "(or (pi? type)\n             (def-eq? env a"))
    ;; Declarations and the door.
    (theorem-of-anything ("(if (not (level=? l level-zero))" "(if #f"))
    (free-variable-in-value
     ("((fvar? t) (refuse \"free variable\" name (fvar-name t)))" "((fvar? t) t)"))
    (proof-not-searched-for-variables
     ("must be a proposition\" name type)))\n  (check-closed name params value)"
      "must be a proposition\" name type)))"))
    (steps-not-renewed
     ("(set! steps-left step-limit)\n    (set! looks" "(set! looks"))
    (any-number-for-an-index
     ("(and (exact-integer? i) (<= 0 i 1000000))" "#t"))
    (levels-kept-as-given ("(mk-const name (copy levels))" "(mk-const name levels)"))
    (anything-for-the-name-of-a-variable
     ("(if (symbol? name) (apply make name parts)" "(if #t (apply make name parts)"))
    (circles-let-in ("(if (list? l) l (refuse \"not a list\"))" "l"))
    (questions-about-loose-variables ("(if (> (term-range t) 0) (refuse \"loose bound variable\" t) t)" "t"))
    (parameters-kept-as-given
     ("(add-definition! env name (copy params) type value)"
      "(add-definition! env name params type value)"))
    (levels-lent-out ("(list-copy (const-levels t))" "(const-levels t)"))
    (parameters-lent-out ("(list-copy (declaration-params d))" "(declaration-params d)"))
    ;; Inductive types and their recursors.
    (data-from-one-of-two ("(and (pair? cs) (null? (cdr cs)) (car cs))" "(and (pair? cs) (car cs))"))
    (data-from-a-witness ("(small? (not (memq 'impredicative fs)))" "(small? #t)"))
    (data-from-itself ("(and (memq 'projections fs) (not (itself? only)))" "(memq 'projections fs)"))
    (data-in-spite-of-an-index ("(and only small? (= nindices 0))" "(and only small?)"))
    (second-larger-field-overlooked ("(or exceeds? (not fits?))" "(not fits?)"))
    (second-field-with-itself-overlooked ("(or itself? (mentions? s name))" "(mentions? s name)"))
    (claims-forgotten ("(or claims '())" "'()"))
    (known-before-it-is-checked
     ("(with-pending env (list (declare #f)))"
      "(with-pending env (list (declare (make-inductive-info nparams nindices (map car constructors) (recursor-name name) '(projections eta) #f #f))))"))
    (features-lent-out ("(list-copy (inductive-features i))" "(inductive-features i)"))
    (own-levels-not-compared
     ("(begins? level-same? (const-levels head) (const-levels self))" "#t"))
    (mention-in-a-parameter ("(not (mentions? (binder-type t) name))" "#t"))
    (let-overlooked
     ("((let) (or (walk (let-type t)) (walk (let-value t)) (walk (let-body t))))" "((let) #f)"))
    (second-index-overlooked
     ("(or (mentions? (car is) name) (any (cdr is)))" "(mentions? (car is) name)"))
    (constructor-named-twice ("(if (among? cname seen) (refuse \"already declared\" cname))" "#t"))
    (recursor-name-taken ("(if (environment-ref env (recursor-name name))" "(if #f"))
    (hypotheses-forgotten ("(pi-over (append fields hyps)" "(pi-over (append fields '())"))
    (hypotheses-first ("(apply-term minor (append fields hyps))" "(apply-term minor (append hyps fields))"))
    (rules-lent-out ("(copy-pairs (recursor-rules r))" "(recursor-rules r)"))
    (constructors-lent-out ("(list-copy (inductive-constructors i))" "(inductive-constructors i)"))
    (type-keeps-the-list-it-got
     ("(apply add-inductive! env name (copy params) nparams"
      "(apply add-inductive! env name params nparams"))
    (type-keeps-the-claims-it-got ("(map copy claims)" "claims"))
    (type-not-checked
     ("(define (add-inductive! env name params nparams type constructors . claimed)\n  (check-header env name params type)"
      "(define (add-inductive! env name params nparams type constructors . claimed)"))
    (K-not-checked ("(and (def-eq? env (infer env c #f) type) c)" "c"))
    (K-for-data ("(k? (and only prop? (null? (cadr only))))" "(k? (and only (null? (cadr only))))"))
    (K-with-fields ("(k? (and only prop? (null? (cadr only))))" "(k? (and only prop?))"))
    (K-only-at-first-sight
     ("(type (whnf env (infer env major #f)))" "(type (infer env major #f))"))
    (rule-keeps-its-levels
     ("(at-levels d (cdr rule) (const-levels head))" "(cdr rule)"))
    (arguments-after-the-major-lost ("(list-tail args (+ at 1))" "'()"))
    (fields-with-parameters
     ("(list-tail (term-args major) (recursor-nparams r))" "(term-args major)"))
    ;; Numbers, records and types of one element.
    (numbers-of-any-constructors
     ("(equal? (inductive-constructors (declaration-data d)) '(Nat.zero Nat.succ))" "#t"))
    (numbers-of-any-size ("(is? 'Nat (mk-sort (level-succ level-zero)))" "#t"))
    (first-number-of-another-type ("(is? 'Nat.zero nat)" "#t"))
    (next-number-of-another-type ("(is? 'Nat.succ (mk-pi '_ nat nat 'explicit))" "#t"))
    (number-before-itself ("(mk-lit (- (lit-value t) 1))" "(mk-lit (lit-value t))"))
    (numbers-all-equal ("((lit) (= (lit-value a) (lit-value b)))\n           (else 'unknown)" "((lit) #t)\n           (else 'unknown)"))
    (numbers-written-alike ("((lit) (= (lit-value a) (lit-value b)))\n             ((proj)" "((lit) #t)\n             ((proj)"))
    (any-number-for-a-number ("(and (exact-integer? n) (>= n 0))" "#t"))
    (field-of-another-type ("(eq? (const-name (term-head type)) (proj-of t))" "#t"))
    (field-without-permission ("(can? 'projections info)" "(inductive-info? info)"))
    (field-that-is-not-there ("(< (proj-index t) (field-count env info))" "#t"))
    (record-not-checked ("(infer env (proj-struct t) check?)" "(infer env (proj-struct t) #f)"))
    (parameter-for-a-field ("(+ (constructor-nparams c) (proj-index t))" "(proj-index t)"))
    (arguments-after-the-field-lost ("(apply-term r (term-args t))" "r"))
    (fields-all-equal ("(and (same-field? f g) (def-eq?" "(and #t (def-eq?"))
    (records-of-fields-ignored ("(def-eq? env (proj-struct f) (proj-struct g))" "#t"))
    (mention-in-a-record-overlooked ("((proj) (walk (proj-struct t)))   ; not of this type" "((proj) #f)   ; not of this type"))
    (two-written-records-are-equal ("((and (made? x) (made? y)) #f)" "((and (made? x) (made? y)) #t)"))
    ;; The constructor and its parameters say the type as well, if as-record makes one only for a record.
    (record-of-another-type
     ("(and (types-eq?) (same-spine? env (as-record env x) (as-record env y)))"
      "(same-spine? env (as-record env x) (as-record env y))")
     ("(if (can? 'eta info) (constructed env type t (field-count env info)) t)"
      "(constructed env type t (field-count env info))"))
    (one-element-of-another-type ("(and (one-element? env type) (types-eq?))" "(one-element? env type)"))
    (function-of-another-type ("(and (types-eq?) (def-eq-again env x1 y1))" "(def-eq-again env x1 y1)"))
    (axiom-in-a-record-overlooked ("((proj) (visit (proj-of t)) (walk (proj-struct t)))" "((proj) #t)"))
    ;; Constants that never unfold.
    (opaque-is-seen-through ("(add! env 'opaque name" "(add! env 'definition name"))
    (opaque-not-checked ("(check env value type)\n  (add! env 'opaque" "(add! env 'opaque"))
    ;; Quotients.
    (lift-of-anything
     ("(and (const? c) (eq? (const-name c) 'Quot.mk) (= 3 (length (term-args q)))"
      "(and (= 3 (length (term-args q)))"))
    (lift-gives-the-relation ("(cons (list-ref (term-args q) 2)" "(cons (list-ref (term-args q) 1)"))
    (arguments-after-lift-lost ("(list-tail args (+ position 1))" "'()"))
    (lift-only-at-first-sight
     ("(q (whnf env (list-ref args position)))" "(q (list-ref args position))"))
    (equality-of-data
     ("(def-eq? env (declaration-type d)\n                         (pi-over (list A a b) (mk-sort level-zero)))"
      "#t"))))

(define (read-text file)
  (call-with-input-file file
    (lambda (p)
      (let loop ((acc '()))
        (let ((s (read-string 4096 p)))
          (if (eof-object? s) (apply string-append (reverse acc)) (loop (cons s acc))))))))
(define (find text part from)
  (let ((n (string-length part)) (end (string-length text)))
    (let loop ((i from))
      (cond ((> (+ i n) end) #f)
            ((and (char=? (string-ref text i) (string-ref part 0))
                  (string=? (substring text i (+ i n)) part)) i)
            (else (loop (+ i 1)))))))
(define (change text guard from to)
  (let ((at (find text from 0)))
    (if (not at) (error "this text is not in the kernel" guard))
    (if (find text from (+ at 1)) (error "this text is in the kernel twice" guard))
    (string-append (substring text 0 at) to
                   (substring text (+ at (string-length from)) (string-length text)))))

(define args (command-line))
(for-each
 (lambda (what list)
   (if (equal? (cadr args) what)
       (begin (for-each (lambda (m) (display (car m)) (newline)) list) (exit 0))))
 '("guards" "mistakes") (list guards mistakes))
(define guard-name (string->symbol (list-ref args 1)))
(define entry (or (assq guard-name guards) (assq guard-name mistakes)
                  (error "no such guard, rule or mistake" guard-name)))
(define weakened
  (let loop ((text (read-text (list-ref args 2))) (changes (cdr entry)))
    (if (null? changes)
        text
        (loop (change text guard-name (car (car changes)) (cadr (car changes))) (cdr changes)))))
(call-with-output-file (list-ref args 3) (lambda (p) (write-string weakened p)))
