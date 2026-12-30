;; Syntactic keywords are bindings, not spellings — the half of that rule a
;; portable program can observe from inside.
;;
;; Migrated from `crates/patina-tests/tests/syntax_as_a_value.rs` and
;; `core_syntax_bindings.rs` (#193 Phase 2). Both files stay, smaller, and say
;; why: what remains there is either a *rejection* the desugarer makes before
;; the program runs (no `guard` in a program can observe its own form being
;; refused), a keyword rebound at the top level (which would rebind it for
;; every row after it in a shared file), or a `define-library` (which chibi
;; cannot define in a script). What is here is what they proved *works* —
;; the false positives a binding-based keyword rule could easily have had —
;; and it is exactly what an oracle can arbitrate.
;;
;; Design and staging: `PRD/macro/SYNTAX_KEYWORD_BINDINGS_DESIGN.md`.
;;
;; Divergences are recorded in `DIVERGENCES.tsv`, not restated here.

(import (scheme base) (scheme eval)
        (rename (scheme base) (begin blk) (define-syntax defmac) (syntax-rules rules))
        (prefix (only (scheme base) define-syntax let-syntax letrec-syntax syntax-rules) s:)
        (srfi 64))

(test-begin "keyword-bindings")

;; ── A local binding shadows a keyword ──────────────────────────────────────
;;
;; A local binding is recorded in the desugarer's environment at the scopes of
;; the body that binds it, so shadowing is resolution rather than a rule of its
;; own — the part most likely to be forgotten.

(test-equal "a let-bound keyword is an ordinary variable" '(5 7 3)
  (list (let ((else 5)) else)
        ((lambda (if) if) 7)
        (let ((cond 1) (quote 2)) (+ cond quote))))

(test-equal "a let-bound keyword in head position is a call" 'shadowed
  (let ((if (lambda (a b c) 'shadowed))) (if 1 2 3)))

(define (call-begin-with begin) (begin 1 2))
(test-equal "a formal named like a keyword is the formal" '(1 2)
  (call-begin-with list))

;; A use site that rebinds `else` stops it matching as `cond`'s literal —
;; R7RS matches `syntax-rules` literals by binding, not by spelling, and this
;; is the case that tells the two apart.
(test-equal "a rebound else does not match" 2
  (let ((else #f)) (cond (else 1) (#t 2))))

;; ── An internal definition shadows a keyword over the whole body ───────────
;;
;; Like `letrec*` — over the whole body, including the forms before it
;; (R7RS §5.3.2). So a body is read for what it defines before an expression of
;; it is desugared, or the value-position check would see the core binding and
;; reject a legal program (audit C2), and head position would silently pick the
;; core form over the local binding (audit D6). `bodies.scm` has the order in
;; which it is read.

;; C2: value position. Once rejected outright.
(test-equal "an internal define over a keyword, in value position" '(4 4 4)
  (list (let () (define if 3) (+ if 1))
        (let () (define when 3) (+ when 1))
        ((lambda () (define if 3) (+ if 1)))))

;; D6: head position. The pre-existing half — silently answered 2, because
;; core `if` claimed the head over the body's own binding.
(test-equal "an internal define over a keyword, in head position"
  '(shadowed shadowed-cond)
  (list (let () (define (g) (define if (lambda (a b c) 'shadowed)) (if 1 2 3)) (g))
        (let () (define cond (lambda args 'shadowed-cond)) (cond 1 2))))

;; `begin` splices into the body it appears in, so its definitions bind there
;; too; an inner body's definitions stay inside it; and a body that defines
;; nothing of the sort is untouched.
(test-equal "begin splices into its body, and inner bodies stay inner" '(5 7 yes)
  (list ((lambda () (begin (define if 4)) (+ if 1)))
        ((lambda () (define (g) (define if 7) if) (g)))
        ((lambda () (define x 3) (if (> x 1) 'yes 'no)))))

;; A definition a macro use produces binds over the body as a written one does.
;; Patina used to find only the definitions written in a body, so these
;; had no binding while the body was desugared: each `else` was matched as
;; `cond`'s literal — the second from a procedure defined before the
;; definition — and the `when` refused the whole program as syntax used as a
;; value. Measured 2026-09-14: chibi 0.12 and Gauche 0.9.15 answer as asserted,
;; and both Patina backends answered else-arm, else-arm, a desugar-time refusal
;; and a desugar-time refusal. The `if` program in the second row is the one
;; `syntax_as_a_value.rs` pinned as a residual, asserting the refusal; it is a
;; row here now that it is accepted. A record accessor's value is a procedure, which
;; is true, so its row tells the variable from the literal with `=>`, which a
;; `cond` `else` clause does not accept.
(test-equal "an else a macro use defines is not cond's literal"
  '(fell-through fell-through variable)
  (list (let ((taken 'fell-through))
          (let ()
            (define-values (else) (values #f))
            (cond (#f 1) (else (set! taken 'else-arm))))
          taken)
        (let ((taken 'fell-through))
          (let ()
            (define (probe) (cond (#f 1) (else (set! taken 'else-arm))))
            (define-values (else) (values #f))
            (probe))
          taken)
        (let ()
          (define-record-type box (make-box v) box? (v else))
          (cond (#f 1) (else => (lambda (p) (if (procedure? p) 'variable 'odd)))))))

(test-equal "a keyword a macro use defines is an ordinary variable" '(variable 4)
  (list (let () (define-values (when) (values 'variable)) when)
        ((lambda () (define-values (if) (values 3)) (+ if 1)))))

;; The clause that a `cond-expand` takes is spliced in too, and a macro that
;; makes the definition can be one that the body itself defines (#1406).
;; Patina found neither, so the name meant until then what it means outside:
;; `when` was the macro in the first and fourth of these, with no error, and
;; the second, third and fifth were refused. Measured 2026-12-27: chibi 0.12 and Gauche 0.9.15
;; answer these five rows as asserted.
(test-equal "a cond-expand splices the clause it takes into its body"
  '((mine 3) 2 4 (mine 3) 3 kept)
  (list (let ()
          (cond-expand (r7rs (define (when x) (list 'mine x))))
          (when 3))
        (let () (cond-expand (r7rs (define else #f))) (cond (else 1) (#t 2)))
        ((lambda ()
           (cond-expand ((not r7rs) (define when 1))
                        (else (cond-expand ((library (scheme base))
                                            (begin (define if 3))))))
           (+ if 1)))
        ;; from a procedure defined before it
        (let ()
          (define (early) (when 3))
          (cond-expand (r7rs (define (when x) (list 'mine x))))
          (early))
        ;; the definitions of a macro use in it
        (let ()
          (cond-expand (r7rs (define-values (when unless) (values 1 2))))
          (+ when unless))
        ;; a clause not taken defines nothing
        (let ()
          (cond-expand ((not r7rs) (define when 1)) (else #t))
          (when #t 'kept))))

(test-equal "a keyword that a macro of the body defines is an ordinary variable"
  '((mine 3) (mine 3) 4 (3 3 9))
  (list (let ()
          (define-syntax def
            (syntax-rules () ((_ n) (define (n x) (list 'mine x)))))
          (def when)
          (when 3))
        ;; from a procedure defined before both
        ((lambda ()
           (define (early) (when 3))
           (cond-expand
            (r7rs (define-syntax def
                    (syntax-rules () ((_ n) (define (n x) (list 'mine x)))))))
           (def when)
           (early)))
        (let ()
          (define-syntax def
            (syntax-rules () ((_ n) (define-values (n) (values 3)))))
          (def if)
          (+ if 1))
        ;; what its template defines beside them stays its own
        (let ()
          (define-syntax def
            (syntax-rules ()
              ((_ n) (begin (define tmp 3) (define (n) tmp)))))
          (def when)
          (def unless)
          (define tmp 9)
          (list (when) (unless) tmp))))

(define-syntax make-definer
  (syntax-rules ()
    ((_ definer)
     (define-syntax definer (syntax-rules () ((_ n) (define n 3)))))))
(test-equal "and so is one that a macro made in the body defines" '(4 4)
  (list (let () (make-definer def) (def if) (+ if 1))
        (let ()
          (define-syntax make
            (syntax-rules ()
              ((_ definer)
               (define-syntax definer (syntax-rules () ((_ n) (define n 3)))))))
          (make def)
          (def if)
          (+ if 1))))

;; #1380: Patina asked the outer `defines-it` what the body defines, and took
;; `if` for a variable. The second is hidden by a variable that a macro defines.
(define-syntax defines-it (syntax-rules () ((_ p) (define (p) 1))))
(define-syntax define-to (syntax-rules () ((_ n v) (define n v))))
(test-equal "an outer macro that the body hides defines nothing in it" '(3 (3))
  (list (let ()
          (define-syntax defines-it (syntax-rules () ((_ y) y)))
          (defines-it (if #t 3 4)))
        (let ()
          (define-to defines-it (lambda (x) (list x)))
          (defines-it (if #t 3 4)))))

;; The same for a literal. `else` is a variable by the time of the last use,
;; which so defines nothing.
(define-syntax else-defines
  (syntax-rules (else) ((_ else (n . x)) (define (n) 1)) ((_ v x) (list v x))))
(test-equal "nor does a rule whose literal the body has defined" '(5 3)
  (let ()
    (define-to else 5)
    (else-defines else (if #t 3 4))))

;; ── define-syntax is recognized through its binding ────────────────────────
;;
;; F4: body-position `define-syntax` was recognized by its spelling until #93,
;; so a body that binds the *name* still had its call read as a macro
;; definition.

;; Shadowed by a formal, `(define-syntax foo 2)` is an ordinary call of the
;; procedure the formal is bound to. By spelling it was read as a macro
;; definition named `foo` with 2 for a transformer.
(define foo 10)
(test-equal "a formal named define-syntax is called" 12
  ((lambda (define-syntax) (define-syntax foo 2)) (lambda (a b) (+ a b))))

;; Reached under an import rename, it still defines a macro.
(test-equal "define-syntax renamed on import still defines a macro" 12
  ((lambda () (defmac m (syntax-rules () ((_ x) (* x 3)))) (m 4))))

;; ── syntax-rules is recognized through its binding ─────────────────────────
;;
;; The head of a transformer was compared with the word `syntax-rules` until
;; #1295: under another name it was refused, and the word bound to something
;; else was still the keyword. chibi 0.12 and Gauche 0.9.15 answer every row as
;; asserted. A library macro's `syntax-rules`, which the program using the
;; macro may not be able to name, is `relinked-names.scm`'s subject, and what
;; a refusal says is `core_syntax_bindings.rs`'s.

(define-syntax plus3 (rules () ((_ x) (+ x 3))))
(s:define-syntax plus4 (s:syntax-rules () ((_ x) (+ x 4))))

(test-equal "a renamed and a prefixed syntax-rules make transformers" '(13 14)
  (list (plus3 10) (plus4 10)))

;; The body of a `define` and that of a `lambda` or a `let` come to their
;; `define-syntax` by different code, so each is here.
(define (in-a-procedure x)
  (define-syntax twice (rules () ((_ e) (* 2 e))))
  (s:define-syntax thrice (s:syntax-rules () ((_ e) (* 3 e))))
  (list (twice x) (thrice x)))

(test-equal "and in a body" '((20 30) 20 30)
  (list (in-a-procedure 10)
        (let () (define-syntax twice (rules () ((_ e) (* 2 e)))) (twice 10))
        ((lambda (x)
           (s:define-syntax thrice (s:syntax-rules () ((_ e) (* 3 e))))
           (thrice x))
         10)))

(test-equal "and in let-syntax and letrec-syntax" '((let 1) (s:let 2) 3 4)
  (list (let-syntax ((m (rules () ((_ x) (list 'let x))))) (m 1))
        (s:let-syntax ((m (s:syntax-rules () ((_ x) (list 's:let x))))) (m 2))
        (letrec-syntax ((last (rules () ((_ x) x) ((_ x y ...) (last y ...)))))
          (last 1 2 3))
        (s:letrec-syntax
            ((last (s:syntax-rules () ((_ x) x) ((_ x y ...) (last y ...)))))
          (last 2 3 4))))

(define-syntax listing (rules ::: () ((_ x :::) (list x ::: '...))))

(test-equal "and with an ellipsis of its own" '(1 2 ...)
  (listing 1 2))

;; The head is the template's own in the first two, and the use's in the third.
(define-syntax def-const
  (syntax-rules ()
    ((_ name value) (define-syntax name (rules () ((_) value))))))
(define-syntax def-prefixed-const
  (syntax-rules ()
    ((_ name value) (s:define-syntax name (s:syntax-rules () ((_) value))))))
(define-syntax def-const-by
  (syntax-rules ()
    ((_ head name value) (define-syntax name (head () ((_) value))))))
(def-const seven 7)
(def-prefixed-const eight 8)
(def-const-by rules nine 9)

(test-equal "and written by a template" '((7 8 9) (10 11 12))
  (list (list (seven) (eight) (nine))
        (let ()
          (def-const ten 10)
          (def-prefixed-const eleven 11)
          (def-const-by s:syntax-rules twelve 12)
          (list (ten) (eleven) (twelve)))))

(test-equal "and in an environment that prefixes every name" '(5 5)
  (eval '(s:let ()
           (s:define-syntax two-of (s:syntax-rules () ((m x) (s:list x x))))
           (two-of 5))
        (environment '(prefix (scheme base) s:))))

;; The word bound to something else is not the keyword. A program cannot see a
;; form of its own refused, so these ask `eval`; under a name that shadows
;; nothing, each of the same programs answers 5. (A transformer *above* a
;; definition of the word is taken. `bodies.scm` has it.)
(define (five-or-refused form . import-sets)
  (guard (e (#t 'refused)) (eval form (apply environment import-sets))))
(define (fives-beside name)
  (map (lambda (form) (five-or-refused form '(scheme base)))
       (list `((lambda (,name) (define-syntax five (syntax-rules () ((_) 5))) (five))
               list)
             `(let ((,name list)) (define-syntax five (syntax-rules () ((_) 5))) (five))
             `(let ((,name list)) (let-syntax ((five (syntax-rules () ((_) 5)))) (five)))
             `(let ()
                (define ,name list)
                (define-syntax five (syntax-rules () ((_) 5)))
                (five))
             `(let ()
                (define-syntax ,name (syntax-rules () ((_ . x) 'mine)))
                (define-syntax five (syntax-rules () ((_) 5)))
                (five)))))

(test-equal "a syntax-rules bound locally is not the keyword"
  '((5 5 5 5 5) (refused refused refused refused refused))
  (list (fives-beside 'another-name) (fives-beside 'syntax-rules)))

(test-equal "nor is one that is not imported" '(5 refused refused)
  (let ((form '(let () (define-syntax five (syntax-rules () ((_) 5))) (five))))
    (list (five-or-refused form '(scheme base))
          (five-or-refused form '(except (scheme base) syntax-rules))
          (five-or-refused form '(rename (scheme base) (syntax-rules rules))))))

;; ── A body's own macro named `define` (#1426) ───────────────────────────────
;;
;; A use of it defines nothing, unless its expansion does. Patina looked for the
;; definitions written in a body (R7RS 5.3.2) before it knew the body's macros,
;; so it took `(define when 1)` for one, and `when`
;; was a variable in the whole body. Until 2026-12-27 the second row answered `#f`,
;; and the others but the last raised an error. A body's own `include` is in
;; `include_syntax.rs`.

(test-equal "a use of a body's own define is no definition" 5
  (let ()
    (define-syntax define (syntax-rules () ((_ n v) (list 'mine v))))
    (define when 1)
    (when #t 5)))

(define-syntax q? (syntax-rules (q) ((_ q) #t) ((_ x) #f)))
(test-equal "and leaves a literal of its name alone" #t
  (let ()
    (define-syntax define (syntax-rules () ((_ n v) (list 'mine v))))
    (define q 1)
    (q? q)))

(test-equal "nor is one that names the macro itself" 5
  (let ()
    (define-syntax define (syntax-rules () ((_ n v) (list 'mine v))))
    (define define 1)
    (define when 2)
    (when #t 5)))

;; What stands above the macro was a definition when it was read, and is one.
(test-equal "but one above the body's own define is" 1
  (let ()
    (define x 1)
    (define-syntax define (syntax-rules () ((_ n v) 'mine)))
    x))

(define-syntax splice (syntax-rules () ((_ form ...) (begin form ...))))
(test-equal "nor is it in one begin with the macro, or in one expansion" '(5 5)
  (list (let ()
          (begin
            (define-syntax define (syntax-rules () ((_ n v) (list 'mine v))))
            (define when 1))
          (when #t 5))
        (let ()
          (splice
            (define-syntax define (syntax-rules () ((_ n v) (list 'mine v))))
            (define when 1))
          (when #t 5))))

(define-syntax define-noting
  (syntax-rules ()
    ((_ d) (define-syntax d (syntax-rules () ((_ n v) (list 'mine v)))))))
(test-equal "nor where another macro defines it" 5
  (let ()
    (define-noting define)
    (define when 1)
    (when #t 5)))

(test-equal "a body's own begin and cond-expand hold no definitions" '(5 5)
  (list (let ()
          (define-syntax begin (syntax-rules () ((_ a) 'a)))
          (begin (define when 1))
          (when #t 5))
        (let ()
          (define-syntax cond-expand (syntax-rules () ((_ a) 'a)))
          (cond-expand (r7rs (define when 1)))
          (when #t 5))))

;; What is a definition still binds over the whole body: one that stands before
;; the macro, and one that the macro's expansion makes.
(define-syntax define-really (syntax-rules () ((_ n v) (define n v))))
(test-equal "the real definitions of such a body are seen ahead"
  '((mine 3) (own 4) 5)
  (let ()
    (define (early) (list (when 3) (unless 4) (and 5)))
    (define (when x) (list 'mine x))
    (define-syntax define (syntax-rules () ((_ n v) (define-really n v))))
    (define unless (lambda (x) (list 'own x)))
    (early)))

;; ── The macros of a body see each other (#1296) ─────────────────────────────
;;
;; A syntax definition in a body is local to the body, so what a macro of the
;; body mentions is the body's macro of that name: one that comes after it, and
;; the macro itself. Each was bound in an environment of its own, inside the one
;; before it, and a template's reference was looked up in the macro's own. It
;; found a macro from outside of the body, if there was one of that name. Until
;; 2026-12-29 the first row answered `(outer outer outer outer)`, and the second
;; one was refused, since the outer macro takes no arguments. chibi 0.12, Gauche
;; 0.9.15 and Chez 10.4.1 answer both as asserted.

(test-equal "a body's macro means one that comes after it, not an outer one"
  '(inner inner inner inner)
  (let ()
    (define-syntax step (syntax-rules () ((_) 'outer)))
    (list (let ()
            (define-syntax use (syntax-rules () ((_) (step))))
            (define-syntax step (syntax-rules () ((_) 'inner)))
            (use))
          (let ()
            (define-syntax use (syntax-rules () ((_) (step))))
            (define-syntax step (syntax-rules () ((_) 'inner)))
            (let () (use)))
          (let-syntax ()
            (define-syntax use (syntax-rules () ((_) (step))))
            (define-syntax step (syntax-rules () ((_) 'inner)))
            (use))
          (let ()
            (define-syntax use (syntax-rules () ((_) (step))))
            (define-syntax step (syntax-rules () ((_) 'inner)))
            (let ()
              (define-syntax step (syntax-rules () ((_) 'at-the-use)))
              (use))))))

(test-equal "and itself" '(one one one)
  (let ()
    (define-syntax count (syntax-rules () ((_) 'outer)))
    (let ()
      (define-syntax count
        (syntax-rules () ((_) '()) ((_ x . rest) (cons 'one (count . rest)))))
      (count 1 2 3))))

;; The keywords of a `letrec-syntax` are such a group too (R7RS §4.3.1). Its
;; macros were compiled outside of the environment that has them, and there the
;; reference found a macro of that name, if a body or a form around has one. That
;; was repaired later on 2026-12-29. Before, `inner` was `outer` throughout, and
;; the last row was refused. chibi, Gauche and Chez answer the three as asserted.

(test-equal "a letrec-syntax macro means one of its form, not an outer one"
  '(inner inner inner (inner outer))
  (let ()
    (define-syntax step (syntax-rules () ((_) 'outer)))
    (list (letrec-syntax ((use (syntax-rules () ((_) (step))))
                          (step (syntax-rules () ((_) 'inner))))
            (use))
          (letrec-syntax ((use (syntax-rules () ((_) (step))))
                          (step (syntax-rules () ((_) 'inner))))
            (let () (use)))
          (letrec-syntax ((use (syntax-rules () ((_) (step))))
                          (step (syntax-rules () ((_) 'inner))))
            (let ()
              (define-syntax step (syntax-rules () ((_) 'at-the-use)))
              (use)))
          (letrec-syntax ((step (syntax-rules () ((_) 'outer)))
                          (use-outer (syntax-rules () ((_) (step)))))
            (letrec-syntax ((use (syntax-rules () ((_) (step))))
                            (step (syntax-rules () ((_) 'inner))))
              (list (use) (use-outer)))))))

(test-equal "and so does a macro that it defines" '(inner inner)
  (let ()
    (define-syntax step (syntax-rules () ((_) 'outer)))
    (letrec-syntax ((make-use
                     (syntax-rules ()
                       ((_ n) (define-syntax n (syntax-rules () ((_) (step)))))))
                    (step (syntax-rules () ((_) 'inner))))
      (make-use here)
      (list (here) (let () (make-use further-in) (further-in))))))

(test-equal "and it can mean itself, and two of them each other"
  '((one one one) (ping pong ping))
  (let ()
    (define-syntax count (syntax-rules () ((_) 'outer)))
    (define-syntax ping (syntax-rules () ((_) 'outer)))
    (define-syntax pong (syntax-rules () ((_) 'outer)))
    (list (letrec-syntax
              ((count (syntax-rules () ((_) '()) ((_ x . rest) (cons 'one (count . rest))))))
            (count 1 2 3))
          (letrec-syntax
              ((ping (syntax-rules () ((_) '()) ((_ x . rest) (cons 'ping (pong . rest)))))
               (pong (syntax-rules () ((_) '()) ((_ x . rest) (cons 'pong (ping . rest))))))
            (ping 1 2 3)))))

;; ── Keywords travel through import sets ────────────────────────────────────

;; The keyword survives being renamed on the way in and reaching the use site
;; under the new name. The VM once loaded the library and left `blk` unbound
;; while the tree-walker rejected it; chibi and Gauche made it work.
(test-equal "a keyword renamed on import works under its new name" 2
  (blk 1 2))

;; ── The quote abbreviation is quote's binding ──────────────────────────────
;;
;; `'x` reads as `(quote x)`, and its head resolves where it is read, as the
;; written form's would. GC stage 4c moves where the reader records a location
;; and makes the abbreviation's head a written identifier (4c.6, #792); these
;; rows pin the answers that move must keep (#787). The VM, the tree-walker,
;; chibi 0.12 and Gauche 0.9.15 agree on both, measured 2026-10-24. A rebound
;; `unquote` is a different matter, recognised by its spelling today (#778).

(test-equal "a rebound quote takes the abbreviation" -5
  (let ((quote -)) '5))

;; The template's `'x` is the macro's `quote`, which the use site's binding
;; does not capture. `let-syntax.scm`'s "nor is its abbreviation" holds the
;; same under a use-site `let-syntax` of `quote`.
(define-syntax quote-template (syntax-rules () ((_ x) 'x)))

(test-equal "a template's abbreviation keeps the macro's quote" 5
  (let ((quote -)) (quote-template 5)))

;; ── Syntax that is not in value position ───────────────────────────────────

;; Quoted data is data: it desugars to a literal and never reaches the check.
(test-equal "quoted keywords are data" '((if cond else) if (a 2 else))
  (list '(if cond else) (car '(if)) `(a ,(+ 1 1) else)))

;; The derived forms are macros whose expansions the check sees. Any one of
;; them emitting a keyword in value position would fail here — the cheapest
;; guard against the rule being subtly too strict. A smoke test, deliberately:
;; each form has its own suite.
(define-record-type <p> (mk a) p? (a p-a))
(test-equal "the derived forms still expand" '(done 3 caught 7 done)
  (list (do ((i 0 (+ i 1))) ((= i 2) 'done))
        (let-values (((a b) (values 1 2))) (+ a b))
        (guard (e (#t 'caught)) (raise 1))
        (p-a (mk 7))
        (let loop ((i 0)) (if (= i 2) 'done (loop (+ i 1))))))

;; `apply` is a real procedure binding, not a keyword or a macro, so it stays
;; a value, although the desugarer has a lowering for a call of it, which asks
;; what the name is bound to (#443).
(test-assert "apply is still a value" (procedure? apply))

;; The refusal to `set!` a keyword (in `syntax_as_a_value.rs`) is about what
;; the name denotes, not about `set!`.
(test-equal "set! on an ordinary variable is untouched" 2
  (let ((x 1)) (set! x 2) x))

(test-end)
