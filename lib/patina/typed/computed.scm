;;; Types that are computed.
;;;
;;; After (type-rule! 'r compute) and (believe f type by r), compute is asked at each call of f.  It
;;; gets the types of the arguments, in a list, as a program writes them, and gives the type that f
;;; has for this call.  Or it gives #f, and then the type in the line counts.  That is also so where
;;; f is not called, as in (map f l).  A string or a whole number that is known stands there for its
;;; type, and compute may do the same.
;;;
;;; Most mistakes are possible with names, because three places are involved.  In the answer a name
;;; means what it means where `believe` stands, whoever calls f.  And what compute was shown is still
;;; the same type in the answer.  So a type of the caller is shown under its name only if that means
;;; the same there.  If not, it gets a name with a number, which nobody else has.  So do the letters of
;;; an All and the x in (x : Integer where ...): the answer can have such names too.
(define type-rules '())                 ; ((name . compute) ...)
(define (type-rule! name compute)
  (if (not (and (symbol? name) (procedure? compute)))
      (error "typed: I want a symbol and a procedure, as in (type-rule! 'name procedure)" name compute))
  (set! type-rules (cons (cons name compute) (filter (lambda (r) (not (eq? name (car r)))) type-rules))))

(define a-rule-runs? #f)                ; the checker cannot do two things at a time
(define (no-rule-runs!)
  (if a-rule-runs? (error "typed: a type rule cannot use the checker, since that waits for its answer"))
  (something-new!))
(define news 0)                         ; how many times a check has begun, or a form has come to its end
(define (something-new!) (set! news (+ news 1)))
(define computed-here '())              ; ((variable form rule . env) ...), of this program
(define (to-compute! x form rule env)   ; from the definer of `believe`
  (if (not (assq rule type-rules))
      (if (null? places)                ; in files nothing runs, so there the line has to do
          (wrong (list "there is no type rule with this name:" (code rule))
                 (list "before this form runs, give it one:"
                       (code (list 'type-rule! (list 'quote rule) '...))))))
  (set! computed-here (cons (cons x (cons form (cons rule env))) computed-here)))
(define computed-rules '())             ; ((rule compute . type) ...): what a rule for calls is made of
(define (computed-by x type sc)         ; the rule for calls of the variable x, or #f
  (let* ((c (assq x computed-here)) (r (and c (assq (third c) type-rules))))
    (if (and c (not (tagged? type 'fn 'both)))
        (parameterize ((place (second c)))
          (wrong (list "a type rule is for the calls of a procedure, and this is none:"
                       (code (show type))))))
    (and r
         (let* ((read (reader-of-answers (car r) (cdr (cddr c)) (second c) sc))
                (rule (lambda (e sc want)
                        (let* ((args (read-arguments (cdr e) sc))
                               (known (filter result? (map argument-result args)))
                               (inside (fold learn sc known))
                               (computed (and inside (not (any? never? known)) (read args inside (cdr r)))))
                          (parameterize ((nothing-is-written? #t))
                            (apply-to (value (or computed type)) args sc want))))))
           (set! computed-rules (cons (cons rule (cons (cdr r) type)) computed-rules))
           rule))))
(define (same-computing? a b)           ; are these two rules for calls the same, or none?
  (let ((x (assq a computed-rules)) (y (assq b computed-rules)))
    (or (and (not x) (not y)) (and x y (eq? (second x) (second y))))))

;; Names are read as they are now and there, later too, and by other programs.
(define (reader-of-answers rule env form sc)
  (define frames
    (map (lambda (f)
           (define outside (frame-outside f))
           ;; the answer is no text of that program, so < is always that of standard Scheme
           (new-frame (filter (lambda (n) (not (standard-name? (first n)))) (frame-names f))
                      #f forms-seen #f
                      (if (procedure? outside) (lambda (x) (if (standard-name? x) x (outside x))) outside)))
         env))
  (define behind types-behind)
  (define names (scope-names sc))
  (define (there thunk)                 ; as if we were there
    (let ((frame program-frame) (types types-behind) (asked asked-in-types))
      (define (exchange! a b c) (set! program-frame a) (set! types-behind b) (set! asked-in-types c))
      (dynamic-wind (lambda () (exchange! (last frames) behind asked)) thunk
                    (lambda () (exchange! frame types asked)))))
  (define (meaning-of-type x) (there (lambda () (as-type x frames))))
  (define (check! x)
    (if (not (equal? (type-named (meaning-of-type x) names) (type-named x standard-types)))
        (parameterize ((place form))
          (wrong (list "this program has a type of its own with the name" (code x))
                 "so nobody knows which of the two a type rule means: call it something else"))))
  (for-each (lambda (l) (check! (first l))) standard-types)
  (lambda (args sc compute)             ; the type for this call, or #f
    (define shown '())                  ; (((kind number) . name) ...), of types of the caller
    (define shown-here '())             ; the same for what has its name inside of this one argument
    (define names-here '())             ; ((word how-many) . name): the first k of each argument is the
                                        ; same, so that a rule can compare two types with equal?
    (define more '())                   ; and what these names, and others, mean in the answer
    (define (add! x n type) (set! more (cons (list (meaning-of-type x) 'type n type) more)) x)
    (define (type-behind known n)       ; the kind and the number that such a name stands for
      (let ((t (second known)))
        (cond ((procedure? t)
               (and (= n (first known)) (type-behind (list n (apply t (make-list n 'any))) n)))
              ((pair? t) (first-ones t (min 2 (length t)))) (else t))))
    (define (name-of t free)            ; for a type that a program defines, a type variable, or a value
      (let* ((head (list (car t) (second t))) (x (without-number (spelling (second t))))
             (here? (or (tagged? t 'here) (and (tagged? t 'var) (not (memv (second t) free)))))
             (head (if here? (list 'here (second t)) head)) (n (if (tagged? t 'var) 0 (length (cddr t))))
             (known (and (not here?) (type-named (meaning-of-type x) names))))
        (define (nth-here x)
          (let ((key (list x (length (filter (lambda (p) (eq? x (without-number (cdr p)))) shown-here)))))
            (cond ((assoc key names-here) => cdr)
                  (else (let ((name (own-name x))) (set! names-here (cons (cons key name) names-here)) name)))))
        (cond ((assoc head (if here? shown-here shown)) => cdr)
              (here? (let ((x (nth-here x))) (set! shown-here (cons (cons head x) shown-here)) x))
              ((and known (memv n (list 0 (first known))) (equal? head (type-behind known n))) x)
              (else (let ((x (own-name x)))
                      (add! x n head) (set! shown (cons (cons head x) shown)) x)))))
    (define (show-argument a)
      (let ((r (argument-result a)) (e (argument-expression a)))
        (set! shown-here '())
        (cond (r (let* ((t (blurred of-this-place? (type-now r sc) #t)) (free (type-variables t)))
                   (parameterize ((naming (lambda (t) (name-of t free))))
                     (as-copy (show t)))))
              ((or (symbol? e) (form-of? e 'lambda 'case-lambda)) 'Procedure)
              (else 'Any))))
    (define (without-strings t)
      (cond ((string? t) (add! (own-name 'text) 0 (list 'text (string-copy t))))
            ((and (pair? t) (not (eq? 'quote (car t))))
             (cons (without-strings (car t)) (without-strings (cdr t))))
            (else t)))
    (let ((answer (answer-of rule compute (map show-argument args))))
      (define (no . lines)
        (apply wrong (list "the type rule" (code rule) "gives" (code answer)) lines))
      (and answer
           (let ((t (begin
                      (if (larger-than? 1000 answer)
                          (wrong (list "the type rule" (code rule) "gives a circle, or far too much")))
                      (reading-types
                       (lambda ()
                         (let ((new (without-strings answer)))
                           (parameterize ((reading-scope #f) (in-an-answer? #t))
                             (parse (there (lambda () (as-type new frames))) (append more names)))))
                       (lambda (message parts) (no (list message (code (car parts)))))))))
             (if (every? (lambda (m) (tagged? m 'fn 'both)) (kinds-in t)) t
                 (no "and that is not the type of a procedure")))))))
(define (as-copy t)                     ; nobody can change a constant of the program then
  (cond ((pair? t) (cons (as-copy (car t)) (as-copy (cdr t)))) ((string? t) (string-copy t)) (else t)))
;; Has this type a condition about other values, about a test that the caller has defined, or about a
;; field?  At another place nobody knows them.
(define (of-this-place? t)
  (define (asks? t)
    (and (pair? t) (not (memq (car t) '(sym text)))
         (or (and (eq? 'ask (car t)) (pair? (cdr t)) (integer? (second t))) (vector? (car t))
             (asks? (car t)) (asks? (cdr t)))))
  (or (any? integer? (objects-in t)) (asks? t)))
(define (answer-of rule compute types)
  (define answered? #f)                 ; a rule can keep a continuation, and give another answer later
  (define news-before news)             ; or leave the checker, and give its first one later
  (let ((x (call-with-current-continuation
            (lambda (out)
              (with-exception-handler (lambda (x) (out (vector x))) 
                (lambda ()
                  (dynamic-wind (lambda () (set! a-rule-runs? #t))
                                (lambda () (list (compute types)))
                                (lambda () (set! a-rule-runs? #f)))))))))
    (if answered? (wrong (list "the type rule" (code rule) "gives a second answer to one question")))
    (set! answered? #t)
    (if (not (= news news-before))
        (wrong (list "the type rule" (code rule) "gives its answer when something else has been checked, or has run")))
    (if (vector? x)
        (let ((x (vector-ref x 0)))
          (apply wrong (list "the type rule" (code rule) "ends with an error for" (code types))
                 (if (error-object? x)
                     (list (cons (message-of x) (map code (error-object-irritants x))))
                     (list (list (code x)))))))
    (car x)))
