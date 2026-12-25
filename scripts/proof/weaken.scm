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
    (large-elimination ("(large? (large-elimination? level nindices cs))" "(large? #t)"))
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
    (data-from-one-of-two ("(and (null? (cdr cs))" "(and #t"))
    (data-from-a-witness ("(or more? (not fits?) (mentions? s name))" "(or more? (mentions? s name))"))
    (data-from-itself ("(or more? (not fits?) (mentions? s name))" "(or more? (not fits?))"))
    (data-in-spite-of-an-index ("(and (= nindices 0) (not more?))" "(not more?)"))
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
     ("(add-inductive! env name (copy params) nparams type"
      "(add-inductive! env name params nparams type"))
    (type-not-checked
     ("(define (add-inductive! env name params nparams type constructors)\n  (check-header env name params type)"
      "(define (add-inductive! env name params nparams type constructors)"))
    (K-not-checked ("(and (def-eq? env (infer env c #f) type) c)" "c"))
    (K-for-data ("(k? (and (level=? level level-zero) (= 1 (length cs))" "(k? (and (= 1 (length cs))"))
    (K-only-at-first-sight
     ("(type (whnf env (infer env major #f)))" "(type (infer env major #f))"))
    (rule-keeps-its-levels
     ("(at-levels d (cdr rule) (const-levels head))" "(cdr rule)"))
    (arguments-after-the-major-lost ("(list-tail args (+ at 1))" "'()"))
    (fields-with-parameters
     ("(list-tail (term-args major) (recursor-nparams r))" "(term-args major)"))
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
