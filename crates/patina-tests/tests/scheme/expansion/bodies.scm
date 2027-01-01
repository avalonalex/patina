;; What a body defines, and in which order it is read.
;;
;; A definition in a body binds over all of it, the forms before it included
;; (R7RS 5.3.2), and what a form defines shows once it is expanded. So a body is
;; read from left to right: each form is expanded until its head is no macro, a
;; `define` binds its name and a `define-syntax` its keyword, and the right side
;; of a `define` waits, as an expression does, until the whole body has been
;; read. chibi, Gauche and Chez answer so, and Patina does since 2026-12-29
;; (#889, #1515). `docs/MACRO_SYSTEM.md`, "A body", has the rule.
;;
;; Before, Patina looked for the names that a body defines first, and then
;; expanded it form by form. Two things came out wrong. A name that a macro use
;; defines under a name of its own template was not found, so a macro of that
;; name from outside of the body took its place. And a procedure of the body did
;; not see a macro that the body defines after it.
;;
;; What a body's own macros named `define`, `begin` and so on do to its
;; definitions is in `keyword-bindings.scm`, and what is private to an expansion
;; in `introduced-definitions.scm`. A library's private names are in
;; `relinked-names.scm`, and included files in `include_syntax.rs`. An expression
;; above a definition, which R7RS does not allow and Gauche refuses, is in
;; `core_syntax_bindings.rs`.
;;
;; ── Measured 2026-12-29, and the last three 2027-01-01 (chibi 0.12, Gauche 0.9.15, Chez 10.4.1)
;;
;;   patina VM / tree-walker   all pass; 5 of the first 23 passed before #889,
;;                             and 1 of the next 7 before #1464 (2 on the
;;                             tree-walker); the next 3, on the tree-walker
;;                             alone, since #1539; the 34th since #885, and the
;;                             36th since #1629
;;   chibi                     32: DIVERGENCES.tsv has the other six
;;   Gauche                    36, and two are skipped
;;   Chez, by hand             25 of the first 30. It refuses the programs of
;;                             the other five: a definition in a `let-syntax`
;;                             that is an operand, a body with no expression,
;;                             `cond-expand`, and R7RS's record form

(import (scheme base) (scheme eval) (srfi 64))

(test-begin "bodies")

;; ── A definition under a name of the template (#889) ────────────────────────

;; The macro has the name that its template defines.
(define-syntax own-variable
  (syntax-rules () ((_ y) (begin (define own-variable 1) (define y own-variable)))))
(define-syntax own-procedure
  (syntax-rules ()
    ((_ y) (begin (define (own-procedure x) (list 'mine x))
                  (define y (own-procedure 1))))))

(define (in-a-procedure) (own-variable z) z)
(test-equal "a template can define a variable of its macro's name in a body"
  '(1 1 1 1 1)
  (list (in-a-procedure)
        ((lambda () (own-variable z) z))
        (let () (own-variable z) z)
        (let-syntax () (own-variable z) z)
        (letrec-syntax ((other (syntax-rules () ((_) 2)))) (own-variable z) z)))

(test-equal "and a procedure" '(mine 1)
  (let () (own-procedure z) z))

;; The name of another macro. Here the outer one took the call, with no error.
(define-syntax helper (syntax-rules () ((_ x) (list 'outer x))))
(define-syntax with-helper
  (syntax-rules ()
    ((_ y) (begin (define (helper x) (list 'mine x)) (define y (helper 1))))))
(test-equal "or a procedure of another macro's name, which the program keeps"
  '((mine 1) (outer 2))
  (let () (with-helper z) (list z (helper 2))))

;; A name of the language, and the use stands before the definition.
(define-syntax with-if
  (syntax-rules ()
    ((_ read) (begin (define (read) if) (define if 'variable)))))
(test-equal "or of a core form, before its definition" '(variable 1)
  (let () (with-if read) (list (read) (if #t 1 2))))

(define-syntax with-values
  (syntax-rules ()
    ((_ y) (begin (define-values (when unless) (values 1 2))
                  (define y (+ when unless))))))
(test-equal "define-values defines such names too" '(3 kept)
  (let () (with-values z) (list z (when #t 'kept))))

(define-syntax with-record
  (syntax-rules ()
    ((_ y) (begin (define-record-type when (make-when unless) when? (unless case))
                  (define y (case (make-when 3)))))))
(test-equal "and so does define-record-type" '(3 kept)
  (let () (with-record z) (list z (when #t 'kept))))

;; A literal is compared by what it means where it stands (R7RS 4.3.2). In the
;; body `list` is the variable that the expansion has defined.
(define-syntax is-list?
  (syntax-rules (list) ((_ list) 'the-literal) ((_ x) 'another)))
(define-syntax with-list
  (syntax-rules () ((_ y) (begin (define list 1) (define y (is-list? list))))))
(test-equal "a literal does not match what the expansion has defined"
  '(another the-literal)
  (let () (with-list z) (cons z (cons (is-list? list) '()))))

;; The same where the definition and the literal are written in two places
;; (#1389). `token` is bound nowhere but in these bodies.
(define-syntax is-token?
  (syntax-rules (token) ((_ token) 'the-literal) ((_ x) 'another)))
(test-equal "nor what a macro of the body has defined" 'another
  (let ()
    (define-syntax define-5 (syntax-rules () ((_ name) (define name 5))))
    (define-5 token)
    (is-token? token)))

(define-syntax with-question
  (syntax-rules ()
    ((_ ask) (begin (define token 1)
                    (define-syntax ask
                      (syntax-rules (token)
                        ((_ token) 'the-literal)
                        ((_ x) 'another)))))))
(test-equal "and a literal that is the template's variable matches no other name"
  'another
  (let () (with-question ask) (ask token)))

;; A macro that the expansion defines brings the name along.
(define-syntax with-getter
  (syntax-rules ()
    ((_ get v) (begin (define helper v)
                      (define-syntax get (syntax-rules () ((_) helper)))))))
(test-equal "a macro that the expansion defines means that variable, for each use"
  '(1 2 (outer 3))
  (let ()
    (with-getter get-1 1)
    (with-getter get-2 2)
    (list (get-1) (get-2) (helper 3))))

;; The same for a keyword, which the template defines after a procedure that
;; uses it.
(define-syntax with-keyword
  (syntax-rules ()
    ((_ call) (begin (define (call x) (helper x))
                     (define-syntax helper
                       (syntax-rules () ((_ x) (list 'mine x))))))))
(test-equal "a template can define a keyword of such a name" '((mine 1) (outer 2))
  (let () (with-keyword call) (list (call 1) (helper 2))))

(define-syntax with-new-keyword
  (syntax-rules ()
    ((_ call) (begin (define (call) (hidden))
                     (define-syntax hidden (syntax-rules () ((_) 'mine)))))))
(test-equal "or of a name that nothing else has" 'mine
  (let () (with-new-keyword call) (call)))

;; Of its own procedure's name, in the body of another one. Whether a body
;; defines anything has to be seen in a `begin` too, and above many other forms.
(define-syntax with-keyword-inside
  (syntax-rules ()
    ((_ call form ...)
     (begin (define (hidden) 'outside)
            (define (call)
              (begin (define-syntax hidden (syntax-rules () ((_) 'inside))))
              form ...
              (hidden))))))
(with-keyword-inside in-a-begin)
(with-keyword-inside above-many-forms
  0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
  0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0)
(test-equal "or of a procedure that it defines around the body"
  '(inside inside inside)
  (list (in-a-begin)
        (above-many-forms)
        (let () (with-keyword-inside call) (call))))

;; ── A use above the definition (#1515) ──────────────────────────────────────

(define-syntax step (syntax-rules () ((_) 'outer)))
(define (procedure-step) 'outer)

(define (above-in-a-procedure)
  (define (use) (step))
  (define-syntax step (syntax-rules () ((_) 'inner)))
  (use))
(test-equal "a procedure sees a macro that its body defines after it"
  '(inner inner inner inner inner inner)
  (list (above-in-a-procedure)
        (let ()
          (define (use) (step))
          (define-syntax step (syntax-rules () ((_) 'inner)))
          (use))
        ;; over an outer procedure
        (let ()
          (define (use) (procedure-step))
          (define-syntax procedure-step (syntax-rules () ((_) 'inner)))
          (use))
        ;; over nothing
        (let ()
          (define use (lambda () (new-step)))
          (define-syntax new-step (syntax-rules () ((_) 'inner)))
          (use))
        (let-syntax ()
          (define (use) (step))
          (define-syntax step (syntax-rules () ((_) 'inner)))
          (use))
        (letrec-syntax ((step (syntax-rules () ((_) 'form))))
          (define (use) (step))
          (define-syntax step (syntax-rules () ((_) 'inner)))
          (use))))

(define-syntax define-step
  (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_) 'made))))))
(test-equal "and one that a macro defines after it, or a form that splices"
  '(made made made)
  (list (let () (define (use) (step)) (define-step step) (use))
        (let ()
          (define (use) (step))
          (define-syntax define-own-step
            (syntax-rules () ((_ name) (define-step name))))
          (define-own-step step)
          (use))
        (let ()
          (define (use) (step))
          (begin (cond-expand (r7rs (define-step step))))
          (use))))

(test-equal "a variable's value sees it too, and one in a nested body"
  '((inner inner) inner)
  (list (let ()
          (define uses (lambda () (list (step) (let () (define again (step)) again))))
          (define-syntax step (syntax-rules () ((_) 'inner)))
          (uses))
        (let ()
          (define (use) (let () (define (deep) (step)) (deep)))
          (define-syntax step (syntax-rules () ((_) 'inner)))
          (use))))

;; ── A macro use is expanded where it stands ─────────────────────────────────

;; What the body defines further down is not known by then, and what has been
;; expanded stays. The use of `define-as` is the outer macro's, and defines `a`.
(define-syntax define-as (syntax-rules () ((_ name) (define name 'defined))))
(test-equal "a definition by a macro that the body then hides stays"
  '(defined 1)
  (let ()
    (define-as a)
    (define (define-as x) x)
    (list a (define-as 1))))

(define-syntax define-kind
  (syntax-rules (else)
    ((_ name else) (define name 'literal))
    ((_ name x) (define name 'other))))
(define-syntax define-one (syntax-rules () ((_ name) (define name 1))))
(test-equal "a literal is compared where the use stands"
  '((literal 1) (literal 1) (1 other))
  (list (let () (define-kind z else) (define else 1) (list z else))
        (let () (define-kind z else) (define-one else) (list z else))
        (let () (define else 1) (define-kind z else) (list else z))))

(test-equal "the right side of a definition is not expanded then" '(mine mine)
  (list (let ()
          (define (early) (if #t 1 2))
          (define (if a b c) 'mine)
          (early))
        (let ()
          (define early (lambda () (when #t 1)))
          (define-values (when) (values (lambda (a b) 'mine)))
          (early))))

(test-equal "a transformer is read before what comes after it" '(5 1)
  (let ()
    (define-syntax five (syntax-rules () ((_) 5)))
    (define syntax-rules 1)
    (list (five) syntax-rules)))

;; ── How a body may end ──────────────────────────────────────────────────────

;; With no expression at the end the value is unspecified. Until 2026-12-29
;; Patina refused a `let` that defines only a keyword, as in the second row, but
;; took a procedure that does.
(test-equal "a body that ends with a definition has a value that says nothing"
  '(#f #f #f)
  (map (lambda (value) (eqv? value 5))
       (list (let () (define x 5))
             (let () (define-syntax k (syntax-rules () ((_) 5))))
             (let () (define x 5) (begin (define-step k))))))

(test-equal "and an empty splice in the middle does nothing" 5
  (let () (begin) (define x 5) (begin) x))

;; ── The bodies of letrec, letrec* and an empty parameterize (#1464) ─────────

;; Each is a body of its own: what it defines is for it alone. Patina had the
;; body of a `letrec` in one with the inits, and that of a `parameterize` with
;; no parameters in the body around it.
(define outer 1)

(test-equal "an init of a letrec does not see what the body defines" '(2 inner)
  (letrec ((x (+ outer 1))) (define outer 'inner) (list x outer)))
(test-equal "a procedure of a letrec sees its variable and not the body's" '(2 inner)
  (letrec ((a 1) (g (lambda () (+ a 1)))) (define a 'inner) (list (g) a)))
(test-equal "nor does one of a letrec*" '(2 3 inner 5)
  (letrec* ((a 1) (b (+ a outer)) (g (lambda () (+ a b))))
    (define-values (a c) (values 'inner 5))
    (list b (g) a c)))
(test-equal "a keyword that the body of a letrec defines is for the body" '(1 keyword)
  (eval '(letrec ((m (lambda (x) x)) (g (lambda () (m 1))))
           (define-syntax m (syntax-rules () ((_ x) 'keyword)))
           (list (g) (m 1)))
        (environment '(scheme base))))

(define seen-in-parameterize
  (list (parameterize () (define outer 'inner) outer) outer))
(parameterize () (define outer 'inner) outer)
(test-equal "what an empty parameterize defines at the top of a program is for it alone"
  '((inner 1) 1)
  (list seen-in-parameterize outer))
(test-equal "and in a body" '(inner 5)
  (let ()
    (define near 5)
    (define far (parameterize () (define near 'inner) near))
    (list far near)))

;; A named let and a `do` have no body beside the procedure's: it has the name.
(test-equal "the body of a named let can define the name again" '(5 (0 1 2) 3)
  (let ((letrec 'mine) (lambda 'mine))
    (list (let f ((x 1)) (define f 4) (+ x f))
          (let f ((x 0)) (if (= x 3) '() (cons x (f (+ x 1)))))
          (do ((x 0 (+ x 1))) ((= x 3) x)))))

;; ── A definition that comes too late ────────────────────────────────────────

;; The macro is defined below its use, so the use has been taken for an
;; expression, and the names around it have been read without what it defines.
(test-equal "a macro that makes a definition has to stand above its use"
  '(refused refused refused)
  (map (lambda (form)
         (call-with-current-continuation
          (lambda (k)
            (with-exception-handler
             (lambda (e) (k 'refused))
             (lambda () (eval form (environment '(scheme base))))))))
       '((let ()
           (def z 1)
           (define-syntax def (syntax-rules () ((_ n v) (define n v))))
           z)
         (let ()
           (def z 1)
           (define-syntax def (syntax-rules () ((_ n v) (begin v (define n v)))))
           z)
         (let ()
           (def z)
           (define-syntax def
             (syntax-rules ()
               ((_ n) (define-syntax n (syntax-rules () ((_) 1))))))
           (z)))))

;; ── Before a definition has run (#1539) ─────────────────────────────────────

;; The standard calls it an error to use the variable then, so no value is
;; right: chibi and the VM have an unspecified one, and Gauche what the variable
;; gets later. But it is not the variable outside. The tree-walker read that one,
;; and a `set!` changed it.
(define outer 'outer)
(define-syntax define-early
  (syntax-rules ()
    ((_ early later)
     (begin (define (get) hidden) (define early (get)) (define hidden 'inner) (define (later) hidden)))))
(define hidden 'outer)

(test-equal "a variable of a body hides the one outside before it is defined"
  '((#f inner) (#f inner) (#f inner) (#f inner))
  (map (lambda (l) (cons (eq? 'outer (car l)) (cdr l)))
       (list (let () (define (get) outer) (define early (get)) (define outer 'inner) (list early (get)))
             (let ()
               (define (get) outer)
               (define early (get))
               (begin (begin (define more 1) (define outer 'inner)))
               (list early (get)))
             (let ()
               (define-values (early get) (values (call-with-current-continuation (lambda (k) k)) (lambda () outer)))
               (define seen (get))
               (define outer 'inner)
               (list seen (get)))
             (let () (define-early early later) (list early (later))))))

(test-equal "and a set! before it does not change the one outside"
  '(outer outer)
  (let ()
    (define (one) (define (put) (set! outer 'changed)) (define early (put)) (define outer 'inner) outer)
    (define-syntax define-put
      (syntax-rules ()
        ((_ early) (begin (define (put) (set! hidden 'changed)) (define early (put)) (define hidden 'inner)))))
    (define (two) (define-put early) early)
    (one)
    (two)
    (list outer hidden)))

;; The macro's variable is another one than the parameter of that spelling.
(define-syntax put-early
  (syntax-rules ()
    ((_ early) (begin (define (put) (set! hidden 'changed)) (define early (put)) (define hidden 'inner)))))
(test-equal "also where a parameter has the name that a macro defines"
  '((#f param inner) (param outer) (#f (param) inner))
  (list ((lambda (hidden) (define-early early later) (list (eq? 'outer early) hidden (later))) 'param)
        (list ((lambda (hidden) (put-early early) hidden) 'param) hidden)
        ((lambda hidden (define-early early later) (list (eq? 'outer early) hidden (later))) 'param)))

;; ── A definition in an expression (#885) ───────────────────────────────────

;; It is neither at top level nor a form of a body, so R7RS has no place for it
;; (5.1). In the body of a procedure Patina took it until 2026-12-31. The VM bound
;; the one of the first form by its bare name, one global for all uses. chibi and
;; Chez refuse each, and so does Gauche, asked by hand: no handler sees its error.
;; At the top level of a program Patina and Gauche take one, and a library's is in
;; `core_syntax_bindings.rs`.
(cond-expand (gauche (test-skip 1)) (else))
(test-equal "a definition in an expression of a procedure is refused"
  '(refused refused refused refused refused refused)
  (map (lambda (form)
         (call-with-current-continuation
          (lambda (k)
            (with-exception-handler
             (lambda (e) (k 'refused))
             (lambda () (eval form (environment '(scheme base))))))))
       '((let ()
           (define-syntax def-in
             (syntax-rules () ((_ v) (begin (define hid v) hid))))
           (define (f v) (when #t (def-in v)))
           (f 1))
         (let () (define (f) (if #t (define x 1)) 2) (f))
         ((lambda () (list (begin (define x 1) x))))
         ((lambda (z) (set! z (define x 1)) 2) 1)
         ((lambda () (define z (begin (define x 1) x)) z))
         ((lambda () (cond (#t (define-values (x) 1) x)))))))
(test-equal "a definition in a body within one is not"
  '(1 2 3)
  (list (if #t (let () (define x 1) x))
        (if #t (begin (let-syntax () (define x 2) x)))
        ((lambda () (begin (begin (define x 3))) x))))

;; ── One name defined twice (#1629) ──────────────────────────────────────────

(define (refused? form)
  (call-with-current-continuation
   (lambda (k)
     (with-exception-handler
      (lambda (e) (k #t))
      (lambda () (eval form (environment '(scheme base))) #f)))))

;; "It is an error to define the same identifier more than once in the same
;; <body>" (R7RS 5.3.2). Chez, Gauche, Racket and Guile say so, and Patina did
;; what chibi does until 2027-01-01: the last one counted. Gauche's error is one
;; that no handler sees.
(cond-expand (gauche (test-skip 1)) (else))
(test-equal "a body cannot define a name twice"
  '(#t #t #t #t #t)
  (map refused?
       '((let () (define x 1) (define x 2) x)
         ((lambda () (define (x) 1) (define-syntax x (syntax-rules () ((_) 2))) (x)))
         (let () (define-values (x y) (values 1 2)) (begin (define x 3)) x)
         (let ()
           (define-syntax def (syntax-rules () ((_ n) (define n 2))))
           (define x 1)
           (def x)
           x)
         (let-syntax () (define x 1) (define x 2) x))))

;; Controls. Two names of one spelling are two, and so are a body's and those of
;; the body around it. A library and a program may define a name again.
(define-syntax def-own
  (syntax-rules () ((_ get v) (begin (define x v) (define (get) x)))))
(test-equal "two names of one spelling are two definitions"
  '(1 2 3 4)
  (let ((x 0))
    (define x 1)
    (def-own two 2)
    (def-own three 3)
    (list x (two) (three) (let () (define x 4) x))))
(define again 1)
(define again 2)
(test-equal "a program may define a name again" 2 again)

(test-end "bodies")
