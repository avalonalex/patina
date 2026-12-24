;;; weaken.scm NAME KERNEL OUT: copy kernel.scm with one guard or one rule
;;; switched off, or with one mistake in it.  Without a guard the kernel accepts
;;; something false (see corpus-paradox.scm); without a rule it refuses something
;;; true (see needs.scm); and each mistake must be noticed by some test.
;;; weaken.scm mistakes: list the mistakes.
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
     ("(def-eq? env (apply-term (term-head t) (list-prefix args nps)) self-ps)" "#t")
     ,recursor-check)
    (own-type
     ("(let ((indices (self-application env t name self-ps nindices)))"
      "(let ((indices (or (self-application env t name self-ps nindices) '())))")
     ,recursor-check)
    (undeclared-universe ("(refuse \"undeclared universe parameter\" name p)" "#f"))
    (declared-twice ("(if (environment-ref env name) (refuse \"already declared\" name))" "#f"))
    (standard-equality ("(if (not (standard-equality? env))" "(if #f"))
    ;; rules
    (recursors-compute ("((recursor) (reduce-recursor env d head (term-args t)))" "((recursor) #f)"))
    (quotients-compute ("((quotient) (reduce-quotient env d (term-args t)))" "((quotient) #f)"))
    (proofs-are-equal ("((proof-eq env a b) => (lambda (r) (eq? r 'yes)))" "(#f #f)"))
    (K ("(and (recursor-k? r) (nullary-constructor env r major))" "#f"))
    (eta ("(and (lam? a) (not (lam? b))" "(and #f"))
    (level-laws ("(or (level-same? a b) (and (level<=? a b) (level<=? b a)))" "(level-same? a b)"))))
;; Mistakes one could make while editing the kernel.  Three more change nothing,
;; since another check catches the same thing: to compare two applications without
;; asking whether one has more arguments, or two proofs without asking whether
;; they prove one statement, or to let a constructor name the type of a parameter
;; as it likes.
(define mistakes
  '((argument-not-checked
     ("(if check? (check env (car args) (instantiate* (binder-type type) vals)))" "#t"))
    (let-value-not-checked ("(check env (let-value t) (let-type t))" "#t"))
    (let-type-not-checked ("(infer-sort env (let-type t) #t)" "#t"))
    (binder-type-not-checked ("(if check? (infer-sort env (binder-type t) #t))" "#t"))
    (not-a-type-is-fine ("(refuse \"not a type\" t s)" "level-zero"))
    (levels-not-counted
     ("(if (not (= (length (const-levels t)) (length (declaration-params d))))" "(if #f"))
    (levels-of-constants-ignored
     ("(and (level=? (car x) (car y)) (loop (cdr x) (cdr y)))" "#t"))
    (sorts-all-equal ("((sort) (level=? (sort-level a) (sort-level b)))" "((sort) #t)"))
    (imax-is-max ("(if (equal? b '(0))" "(if #f"))
    (offsets-ignored ("(and t (<= (cdar ts) (cdr t)) (every (cdr ts)))" "(and t (every (cdr ts)))"))
    (constants-ignored ("(or (<= (car m) (car n))" "(or #t"))
    (parameters-never-zero ("(and (split (cdr ps) (cons (car ps) zeros))" "(and #t"))
    (less-is-equal ("(and (level<=? a b) (level<=? b a))" "(level<=? a b)"))
    (variables-all-equal ("(if (eqv? (fvar-id a) (fvar-id b)) #t 'unknown)" "#t"))
    (functions-all-equal ("((fvar) (eqv? (fvar-id f) (fvar-id g)))" "((fvar) #t)"))
    (binder-types-ignored ("(and (def-eq? env (binder-type a) (binder-type b))" "(and #t"))
    (arguments-ignored ("(else (and (def-eq? env (car x) (car y)) (loop (cdr x) (cdr y))))" "(else #t)"))
    (K-not-checked ("(and (def-eq? env (infer env c #f) type) c)" "c"))
    (K-for-data ("(k? (and (level=? level level-zero) (= 1 (length cs))" "(k? (and (= 1 (length cs))"))
    (lift-of-anything
     ("(and (const? c) (eq? (const-name c) 'Quot.mk) (= 3 (length (term-args q)))"
      "(and (= 3 (length (term-args q)))"))
    (theorem-of-anything ("(if (not (level=? l level-zero))" "(if #f"))
    (data-from-one-of-two ("(and (null? (cdr cs))" "(and #t"))
    (data-from-a-witness ("(null? recs) (not data?)" "(null? recs)"))
    (constructor-named-twice ("(if (memq cname seen) (refuse \"already declared\" cname))" "#t"))
    (recursor-name-taken ("(if (environment-ref env (recursor-name name))" "(if #f"))
    (free-variable-in-value
     ("((fvar? t) (refuse \"free variable\" name (fvar-name t)))" "((fvar? t) t)"))
    (hypotheses-forgotten ("(pi-over (append fields hyps)" "(pi-over (append fields '())"))
    (hypotheses-first ("(apply-term minor (append fields hyps))" "(apply-term minor (append hyps fields))"))
    (levels-kept-as-given ("(mk-const name (list-copy levels))" "(mk-const name levels)"))
    (parameters-kept-as-given
     ("(add-definition! env name (list-copy params) type value)"
      "(add-definition! env name params type value)"))
    (levels-lent-out ("(list-copy (const-levels t))" "(const-levels t)"))
    (parameters-lent-out ("(list-copy (declaration-params d))" "(declaration-params d)"))
    (rules-lent-out ("(copy-pairs (recursor-rules r))" "(recursor-rules r)"))))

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
(if (equal? (cadr args) "mistakes")
    (begin (for-each (lambda (m) (display (car m)) (newline)) mistakes) (exit 0)))
(define guard-name (string->symbol (list-ref args 1)))
(define entry (or (assq guard-name guards) (assq guard-name mistakes)
                  (error "no such guard, rule or mistake" guard-name)))
(define weakened
  (let loop ((text (read-text (list-ref args 2))) (changes (cdr entry)))
    (if (null? changes)
        text
        (loop (change text guard-name (car (car changes)) (cadr (car changes))) (cdr changes)))))
(call-with-output-file (list-ref args 3) (lambda (p) (write-string weakened p)))
