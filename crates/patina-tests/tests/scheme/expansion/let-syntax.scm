;; `let-syntax` and `letrec-syntax` — R7RS §4.3.1: a body is a body, and the
;; transformers are evaluated in the environment *outside* the form (under
;; `letrec-syntax`, inside it).
;;
;; **Assembled from two migrations**, both under #193, and the sections say
;; which rows came from where:
;;
;;   - `larceny_families.rs`, families 15, 33 and 35 plus its "What `base`
;;     found once it ran" section — nine Rust tests, fifteen rows;
;;   - `hygiene.rs`, its `let-syntax` tests — ten Rust tests, ten rows.
;;
;; Nineteen tests, twenty-five rows, split so that a failure names the claim
;; rather than an element of a list.
;;
;; **This is the one file about `let-syntax`.** `let_syntax.rs` held thirteen
;; tests of its own, from before #193, all on the tree-walker only. #193 Phase
;; 2 moved its value tests into the last section below and deleted it; its
;; three rejection tests — a malformed binding, a non-symbol keyword, an empty
;; body, each refused before the program runs — are in `callability.rs`, since
;; a `.scm` file cannot state a stage. Two of its programs were already here
;; or in `hygiene.scm` byte for byte, and are not repeated.
;;
;; The file is one file on purpose: those nineteen Rust tests each had its own
;; empty top level, and Larceny's `base` is what found several of them
;; precisely because a real program has other things in it. The global `f`
;; below is that condition restored — `base` defines its own `f`, which is why
;; two rows that passed in isolation still failed there.
;;
;; ── Measured 2026-09-09 (chibi 0.12, Gauche via `gosh -r7`) ─────────────────
;;
;;   patina VM / tree-walker   25 pass
;;   chibi                     25 pass
;;   Gauche                    23 pass, 2 fail — registered as an oracle defect
;;
;; Re-measured 2026-09-11 with the last section's six rows: both backends and
;; chibi 31 pass, Gauche 29 pass and the same 2 fail. With the abbreviated
;; sibling of family 33's row (2026-10-24, #787): both backends and chibi
;; 36 pass, Gauche 32 pass and 4 fail, those 2 and two later rows, all four
;; registered. Re-measured 2026-12-29, with the rows of #1421 and the one of
;; #1508: both backends 45 pass, chibi 41 pass and 4 fail, Gauche 40 pass and
;; 5 fail, all nine registered.
;;
;; **Gauche lets a template-generated `let-syntax` capture its own sibling.**
;; The two rows it fails are the generated form; the row directly beneath them,
;; "the same shape written in source rather than generated", is the identical
;; form written by hand, and Gauche answers that one exactly as we
;; do. So it has §4.3.1's rule and loses it under expansion, which is what
;; makes this a defect claim rather than a difference of reading — see the
;; register for the evidence as recorded.
;;
;; **Gauche agreed, and fixed it.** Filed as shirok/Gauche#1326; fixed in
;; `2c392ea7f` (2026-09-14) and verified 2026-09-19 against master built from
;; source, which answers `outer-b` for both rows. The lane still pins the
;; 0.9.15 release, where they fail, and no release carries the fix yet — so
;; "Gauche fails" below is true of the oracle this file is measured against,
;; not of Gauche, and the two register rows retire at the pin bump.

(import (scheme base) (scheme eval) (srfi 64))

(test-begin "let-syntax")

;; ── A keyword is a binding, and binds where it stands ───────────────────────
;;
;; **Larceny family 15.** The spelling veto this replaced had no ordering, so
;; an enclosing variable of the same name won wherever one existed. Both
;; elements are one row: the first is the control that says the inner keyword
;; works at all, and reading them apart is what makes the second mean anything.
(test-equal "an inner keyword outranks an enclosing variable of the same name"
  '(1 1)
  (list (let-syntax ((f (syntax-rules () ((f x) x)))) (f 1))
        (let ((f (lambda (x) (+ x 1))))
          (let-syntax ((f (syntax-rules () ((f x) x)))) (f 1)))))

;; R7RS §4.3.1: a `let-syntax` body is a body, so its definitions are local to
;; it. `define-values` and `define-record-type` both expand to a `begin` of
;; definitions, so testing only the top level of the desugared body saw no
;; definition at all and let the names escape into the enclosing one.
;;
;; The `let-syntax` stands at **top level**, as a bare expression whose value
;; is discarded, because that is the context the escape escapes *into*: the
;; enclosing body of a top-level form is the top level, and `aa` still being
;; `outer` afterwards is how you see the definitions stayed put. Wrapping it in
;; a `(define …)` would move the enclosing body inward and let an
;; implementation splice into that instead, with this row none the wiser.
(define aa 'outer)

(let-syntax ((noop (syntax-rules () ((_ x) x))))
  (define-values (aa bb) (values 1 2))
  (noop aa))

(test-equal "a let-syntax body keeps definitions a macro wrapped in begin"
  'outer aa)

;; R7RS §5.3.2: a syntax definition inside a body is local to that body. Ours
;; installed itself in the enclosing environment, and then — once a body with
;; bindings got an environment of its own — only when the body's lambda
;; happened to bind nothing, which made the leak depend on the formals list.
;; Hence both shapes: one procedure with an argument, one without.
(define (with-args y)
  (define-syntax m-with-args (syntax-rules () ((_ v) (list 'withargs v))))
  (m-with-args y))

(define (without-args)
  (define-syntax m-without-args (syntax-rules () ((_ v) (list 'noargs v))))
  (m-without-args 1))

(test-equal "an internal define-syntax serves its own body"
  '((withargs 1) (noargs 1))
  (list (with-args 1) (without-args)))

(test-error "an internal define-syntax is not visible outside its body" #t
  (m-with-args 3))

;; ── A transformer's free identifiers ────────────────────────────────────────
;;
;; A `let-syntax` transformer's free identifier denotes the binding enclosing
;; the *form*, even where the program also defines that name at top level.
;; Larceny's `base` is what found this: the suite defines its own `f`, so the
;; assertion below still failed there after it passed in isolation — `(g 1)`
;; answered `"1"`, the suite's `number->string` wrapper, rather than 2.
;;
;; One IR below hygiene, and that is why: a template's free identifiers are
;; linked back to the macro's definition environment by *name*, for the sake of
;; a template calling a helper private to its library — and the name-only view
;; of an environment deliberately hides local variables, so it could not tell
;; this `f` from a global one. The link is asked with the macro's definition
;; scopes now, and skips a name something lexical shadows.
(define (f n) (number->string n))

(test-equal "a transformer's free reference prefers the enclosing binding"
  '(1 2)
  (let ((f (lambda (x) (+ x 1))))
    (let-syntax ((f (syntax-rules () ((f x) x)))
                 (g (syntax-rules () ((g x) (f x)))))
      (list (f 1) (g 1)))))

;; ── The three claims `base` made at once ────────────────────────────────────
;;
;; One Rust test asserting `((13 70) (1 2) (1 1))`, and three separate mistakes
;; behind it. Split, because a list of three lists says which element moved and
;; not which rule broke.
;;
;; `defs` binds `x` through a **macro**, so reading the body's source forms saw
;; no definition and let it escape: `x` stayed 13 and `y` became 70 only if the
;; `def` really did define a *local* `x` of 56.
(define (defs)
  (let ((x 13))
    (define y 14)
    (let-syntax ((def (syntax-rules () ((_ var val) (define var val)))))
      (def x 56)
      (set! y (+ x y)))
    (list x y)))

(test-equal "a definition a macro makes in a let-syntax body stays in it"
  '(13 70) (defs))

;; Under `let-syntax` the transformers are evaluated outside the form, so `g`'s
;; `f` is the enclosing *variable* and `(g 1)` is 2. A keyword bound unscoped
;; could never outrank one, so this used to answer with the outer variable in
;; both positions.
(define (scope)
  (let ((f (lambda (x) (+ x 1))))
    (let-syntax ((f (syntax-rules () ((f x) x)))
                 (g (syntax-rules () ((g x) (f x)))))
      (list (f 1) (g 1)))))

(test-equal "a let-syntax transformer does not see its siblings" '(1 2) (scope))

;; The same body under `letrec-syntax`, where the sibling *is* in scope, so
;; `(g 1)` reaches the keyword and answers 1. The pair is the point: a
;; implementation that gets `let-syntax` wrong in this direction passes the row
;; above by accident, and only differing here shows the two forms are distinct.
(define (rec-scope)
  (let ((f (lambda (x) (+ x 1))))
    (letrec-syntax ((f (syntax-rules () ((f x) x)))
                    (g (syntax-rules () ((g x) (f x)))))
      (list (f 1) (g 1)))))

(test-equal "a letrec-syntax transformer does" '(1 1) (rec-scope))

;; ── The same forms, generated by a template ─────────────────────────────────
;;
;; **Larceny family 35**, the review round of the family-33 fix. A `let-syntax`
;; puts its scope on its body *as written* and — for `letrec-syntax` — on its
;; transformers, which is what lets an introduced binder be bound at its own
;; scopes plus that one.
;;
;; `gen6`'s keyword is referenced from inside its own transformer, which the
;; unscoped binding used to satisfy by name; `gen7`'s from a transformer in the
;; body. Both were unbound after the first fix.
(define-syntax gen6
  (syntax-rules ()
    ((_ name) (letrec-syntax ((name (syntax-rules () ((_) 'done6) ((_ x . r) (name . r)))))
                (name 1)))))

(define-syntax gen7
  (syntax-rules ()
    ((_ name) (let-syntax ((name (syntax-rules () ((_) 'v))))
                (let-syntax ((g (syntax-rules () ((_) (name))))) (g))))))

(test-equal "a generated keyword is reachable from its own transformer"
  'done6 (gen6 foo))

(test-equal "and from a transformer in its body" 'v (gen7 bar))

;; Under `let-syntax` a transformer does not see its siblings, and that holds
;; when the whole form came out of a template: `a`'s `(b)` is the outer `b`.
;; The first fix bound the generated keyword at the template's scopes alone,
;; which every reference from that expansion carries — the sibling's
;; transformer included.
;;
;; **This is the row Gauche fails**, answering `sibling-b`; chibi answers as we
;; do. See the header and the register.
(define-syntax b (syntax-rules () ((_) 'outer-b)))

(define-syntax gen-siblings
  (syntax-rules ()
    ((_) (let-syntax ((a (syntax-rules () ((_) (b))))
                      (b (syntax-rules () ((_) 'sibling-b))))
           (a)))))

(test-equal "a generated let-syntax keeps siblings out of its transformers"
  'outer-b (gen-siblings))

;; The same, with the outer keyword itself bound by a `let-syntax` rather than
;; at top level — the direction where the outer binding is not simply "the
;; global one". Gauche fails this too, answering `sibling-b2`.
(test-equal "and the same where the outer keyword is itself a let-syntax one"
  'outer-b2
  (let-syntax ((b2 (syntax-rules () ((_) 'outer-b2))))
    (let-syntax ((gen2 (syntax-rules ()
                         ((_) (let-syntax ((a (syntax-rules () ((_) (b2))))
                                           (b2 (syntax-rules () ((_) 'sibling-b2))))
                                (a))))))
      (gen2))))

;; The control for the two rows above, and the reason the register calls
;; Gauche's answer a defect rather than a reading: the identical form, written
;; in source instead of generated. Measured 2026-09-09, all three answer
;; `outer-b` here — so §4.3.1's rule is present in all three and one of them
;; loses it under expansion. That measurement is dated and lives in the header
;; and the register; the row's *name* says only what the row asserts, since the
;; driver runs Patina alone and could not notice the day it stopped holding
;; elsewhere.
(test-equal "the same shape written in source rather than generated"
  'outer-b
  (let-syntax ((a (syntax-rules () ((_) (b))))
               (b (syntax-rules () ((_) 'sibling-b))))
    (a)))

;; A user's `(k)` passed into a template that wraps it in a `let-syntax`
;; binding `k` means the user's `k`: the generated keyword's binding carries
;; the template's scope, which the user's reference never does. Pre-existing —
;; the keyword used to be bound at the body's scopes alone, which every symbol
;; in the body resolves with.
(define (k) 'users-k)

(define-syntax gen-around
  (syntax-rules ()
    ((_ body) (let-syntax ((k (syntax-rules () ((_) 'captured)))) body))))

(test-equal "a user's symbol is not captured by a generated keyword"
  'users-k (gen-around (k)))

;; **Larceny family 33.** `mq`'s template writes `(quote d)`; a `let-syntax`
;; binding `quote` around the *call* has nothing to do with it. Patina used to
;; bind a `let-syntax` keyword unscoped as well as scoped, which made it
;; reachable from every reference of that spelling — including one another
;; macro introduced — and since the captured expansion introduces `quote`
;; again, the capture repeated until the stack went.
;;
;; The import half of that family, which needs a library to have anything
;; private to reach, is not here; it cannot be arbitrated by chibi, which does
;; not support `define-library` in a script.
(define-syntax mq (syntax-rules () ((mq d) (quote d))))

(test-equal "a template's quote is not captured by a use-site let-syntax"
  'hello
  (let-syntax ((quote (syntax-rules () ((_ x) 'captured))))
    (mq hello)))

;; The same with the template's quote abbreviated, which reads as the written
;; form, `(quote d)`. GC stage 4c makes the abbreviation's head a written
;; identifier (4c.6, #792); this row pins what it must keep (#787). The VM,
;; the tree-walker, chibi 0.12 and Gauche 0.9.15 answer `hello`, measured
;; 2026-10-24.
(define-syntax mq-abbreviated (syntax-rules () ((_ d) 'd)))

(test-equal "nor is its abbreviation" 'hello
  (let-syntax ((quote (syntax-rules () ((_ x) 'captured))))
    (mq-abbreviated hello)))

;; ── Where the definition-site binding comes from ────────────────────────────
;;
;; **From `hygiene.rs`** (#193). One claim — a transformer's free `x` denotes
;; the binding enclosing the `let-syntax`, not the one the use site makes — with
;; the enclosing binder arriving four different ways. The Rust file kept them as
;; four tests and that is worth preserving: family 15's shorthand-parameter row
;; in `expansion/hygiene.scm` is a case where exactly this axis mattered, the
;; binder's origin deciding whether it got scopes at all.
;;
;; The first is the canonical copy of a program that was in the tree twice —
;; `hygiene.rs` and `let_syntax.rs` ran it byte-for-byte identically, one of
;; them on a single backend. Both Rust copies are gone.
(test-equal "a transformer's free reference is its definition site's binding"
  'outer
  (let ((x 'outer))
    (let-syntax ((m (syntax-rules () ((m) x))))
      (let ((x 'inner))
        (m)))))

(define (definition-site-in-a-body)
  (let ((x 'outer))
    (let-syntax ((m (syntax-rules () ((m) x))))
      (let ((x 'inner))
        (m)))))

(test-equal "and the same inside a procedure body" 'outer
  (definition-site-in-a-body))

(test-equal "and where the binding is a lambda parameter" 'outer
  ((lambda (x)
     (let-syntax ((m (syntax-rules () ((m) x))))
       (let ((x 'inner))
         (m))))
   'outer))

;; Two enclosing `let`s rather than one, so the reference has to reach past a
;; binding that is neither its own nor the use site's.
(test-equal "and past an intervening binding of another name" 'level1
  (let ((x 'level1))
    (let ((y 'level2))
      (let-syntax ((m (syntax-rules () ((m) x))))
        (let ((x 'inner))
          (m))))))

;; ── A let-syntax body is a body ─────────────────────────────────────────────
;;
;; **From `hygiene.rs`** (#193). R7RS §4.3.1 again, from the definition side
;; rather than the transformer side: a `let-syntax` body is a body, so what it
;; defines is local to it. The section above on "the three claims `base` made at
;; once" covers the case where a *macro* makes the definition, which is how ours
;; escaped; these are the direct forms, which have to keep working too.
;; **The `(let () …)` is the test, not scaffolding.** The rule in
;; `docs/TEST_ORGANIZATION.md` says to keep top-level `define`s at top level,
;; and these five rows look like
;; violations of it; they are not. The claim is that the inner body's definition
;; does not reach the *enclosing body*, so there has to be an enclosing body
;; that is not the top level. Flatten the `let` and the row stops asking
;; anything.
(test-equal "a definition in a let-syntax body is local to it" 1
  (let ()
    (define x 1)
    (let-syntax ()
      (define x 2)
      #f)
    x))

(test-equal "and so are several of them" 3
  (let ()
    (define a 1)
    (define b 2)
    (let-syntax ()
      (define a 10)
      (define b 20)
      (+ a b))
    (+ a b)))

;; Local is not sealed: the body sees what encloses it.
(test-equal "a definition in that body can read the enclosing one" 15
  (let ()
    (define x 10)
    (let-syntax ()
      (define y (+ x 5))
      y)))

;; And a macro bound by the same `let-syntax` expands against the body's own
;; definition, not the outer one — 5 doubled, not 1.
(test-equal "a macro the form binds sees the body's definition" 10
  (let ()
    (define x 1)
    (let-syntax ((double (syntax-rules () ((double e) (+ e e)))))
      (define x 5)
      (double x))))

(test-equal "letrec-syntax bodies are bodies too" 1
  (let ()
    (define x 1)
    (letrec-syntax ()
      (define x 2)
      #f)
    x))

;; An internal `define-syntax` in a `let-syntax` body serves that body. Its
;; sibling above — "an internal define-syntax serves its own body" — is the same
;; claim for a *lambda* body, and the pair is deliberate: those were separate
;; code paths here, and the leak used to depend on which body it was.
(test-equal "and an internal define-syntax in one serves that body" 12
  (let ()
    (let-syntax ()
      (define-syntax triple (syntax-rules () ((triple e) (+ e e e))))
      (triple 4))))

;; ── The forms themselves ────────────────────────────────────────────────────
;;
;; Moved from `crates/patina-tests/tests/let_syntax.rs` (#193 Phase 2), which
;; is deleted. Those tests built a `TreeWalkInterpreter` by hand, so none of
;; them had run on the VM; they are the plain uses the subtle rows above take
;; for granted. Its three rejection tests — an empty body, a malformed
;; binding, a non-symbol keyword — are refused before the program runs, which
;; no `guard` can see, so they went to `callability.rs`. One more,
;; `test_let_syntax_nested_lexical_scoping`, was byte-identical to
;; `hygiene.scm`'s "a binder is scoped by where it stands" and is not
;; repeated.

(test-equal "let-syntax binds keywords for its body" '(42 (6 4) 12)
  (list (let-syntax ((when (syntax-rules ()
                             ((when test body ...)
                              (if test (begin body ...))))))
          (when #t 42))
        (let-syntax ((inc (syntax-rules () ((inc x) (+ x 1))))
                     (dec (syntax-rules () ((dec x) (- x 1)))))
          (list (inc 5) (dec 5)))
        (let-syntax ((outer (syntax-rules () ((outer x) (* x 2)))))
          (let-syntax ((inner (syntax-rules () ((inner y) (+ y 1)))))
            (outer (inner 5))))))

;; The body is a sequence, and its value is the last expression's.
(test-equal "a let-syntax body is a sequence" 4
  (let-syntax ((inc (syntax-rules () ((inc x) (+ x 1)))))
    (inc 1)
    (inc 2)
    (inc 3)))

(test-equal "letrec-syntax lets a transformer use itself and its siblings" '(42 42 42)
  (list (letrec-syntax ((my-or (syntax-rules ()
                                 ((my-or) #f)
                                 ((my-or e) e)
                                 ((my-or e1 e2 ...)
                                  (let ((temp e1))
                                    (if temp temp (my-or e2 ...)))))))
          (my-or #f #f 42 #f))
        (letrec-syntax
          ((macro-a (syntax-rules () ((macro-a x) (macro-b x))))
           (macro-b (syntax-rules () ((macro-b x) (* x 2)))))
          (macro-a 21))
        (letrec-syntax ((double (syntax-rules () ((double x) (* x 2)))))
          (double 21))))

;; A keyword `let-syntax` binds is visible in its body and nowhere else.
(define let-syntax-result
  (let-syntax ((local-macro (syntax-rules () ((local-macro x) (* x 2)))))
    (local-macro 5)))
(test-equal "a let-syntax keyword works inside the form" 10 let-syntax-result)
(test-error "and is unbound outside it" #t (local-macro 10))

;; A transformer's free references are its definition site's, for every one
;; of them.
(test-equal "a transformer's free references ignore the use site's bindings"
  '(outer-x outer-y)
  (let ((x 'outer-x)
        (y 'outer-y))
    (let-syntax ((m (syntax-rules () ((m) (list x y)))))
      (let ((x 'inner-x)
            (y 'inner-y))
        (m)))))

;; A body whose forms all evaluate to unspecified is still a body.
;;
;; `(begin)` is a valid expression -- Patina, chibi and Gauche all evaluate it
;; to unspecified in every other position -- so a body consisting only of one
;; is valid too, and its value is that unspecified. The desugarer used to
;; reject this: it filters `Literal(Unspecified)` out of a body to drop the
;; placeholder a `define-syntax` leaves behind, and could not tell that from a
;; real expression that happens to evaluate to unspecified. The body came back
;; empty and raised "Body must contain at least one expression".
;;
;; Reached from real code through two layers of macro: arvyy-interface's
;; `validate-signature` expands to `(let-syntax ((test ...)) (test name))`,
;; and `test` bottoms out in `validate-args-count`'s `((_ name () ()) (begin))`
;; -- so the whole let-syntax body is one macro use that expands to `(begin)`.
;; chibi and Gauche both accept it.
;; Asserted against `(if #f #f)`, the unspecified value, rather than against
;; "it compiled": a row that only proves the program loads would still pass if
;; the body came back with the wrong value, which is the other half of this
;; defect.
(test-assert "a let-syntax body that expands to an empty begin is unspecified"
  (eq? (if #f #f)
       (let-syntax ((m (syntax-rules () ((m) (begin)))))
         (m))))

;; The same, with an expression *before* the dropped one. This is the shape the
;; first fix got wrong: the filter deleted the trailing `(begin)` and left the
;; body's value as `(list 1)`, where R7RS 4.1.4 makes a body's value that of
;; its **last** expression.
(test-assert "a body's value is its last expression's, even when that is empty"
  (eq? (if #f #f)
       ((lambda ()
          (list 1)
          (let-syntax ((m (syntax-rules () ((m) (begin)))))
            (m))))))

(test-assert "and directly, without a macro in the way"
  (eq? (if #f #f) ((lambda () (list 1) (begin)))))

;; `letrec-syntax` takes the same path.
(test-assert "letrec-syntax behaves the same"
  (eq? (if #f #f)
       (letrec-syntax ((m (syntax-rules () ((m) (begin)))))
         (m))))

;; ── A definition binds over the whole body (#1421) ──────────────────────────
;;
;; R7RS §5.3.2, for this body as for a procedure's: until 2026-12-27 nothing
;; read the body for its definitions first, so a name meant what it means
;; outside until its definition was reached. The first row answered the
;; unspecified value, the third `#t`, and neither raised an error.

(test-equal "a definition in the body shadows a macro of its name" '(mine 3)
  (let-syntax ()
    (define (when x) (list 'mine x))
    (when 3)))

(test-equal "and a core form's, before the definition is reached" '(mine 3)
  (let-syntax ()
    (define (g) (if 3))
    (define (if x) (list 'mine x))
    (g)))

(define-syntax q? (syntax-rules (q) ((_ q) #t) ((_ x) #f)))
(test-equal "and is no literal of a macro's" #f
  (letrec-syntax ()
    (define q 1)
    (q? q)))

(test-equal "a definition that a keyword of the form makes does so too" '(mine 3)
  (let-syntax ((def (syntax-rules () ((_ n) (define (n x) (list 'mine x))))))
    (def when)
    (when 3)))

(test-equal "and one that a macro of the body makes" '(mine 3)
  (letrec-syntax ()
    (define-syntax def (syntax-rules () ((_ n) (define (n x) (list 'mine x)))))
    (def when)
    (when 3)))

;; The transformers are outside the body, under `letrec-syntax` too, so what
;; the body defines is none of theirs: it means what `(let () ...)` in its
;; place means.
(test-equal "a letrec-syntax transformer does not see the body's definition"
  '(outer inner)
  (let ((x 'outer))
    (letrec-syntax ((m (syntax-rules () ((_) x))))
      (define x 'inner)
      (list (m) x))))

;; The same if the body defines a keyword, written by hand and by a template.
;; The template's keyword had no scope that tells it from the name outside,
;; and `m` found it: `((outer inner) (inner inner))` until #1508.
(define-syntax write-keyword-body
  (syntax-rules ()
    ((_ k)
     (let ()
       (define (k) 'outer)
       (letrec-syntax ((m (syntax-rules () ((_) (k)))))
         (define-syntax k (syntax-rules () ((_) 'inner)))
         (list (m) (k)))))
    ((_) (write-keyword-body j))))
(test-equal "nor the body's keyword" '((outer inner) (outer inner))
  (list (write-keyword-body i) (write-keyword-body)))

(test-equal "nor is a core form in a transformer the body's" '(1 3)
  (let-syntax ((m (syntax-rules () ((_ a) (if a 1 2)))))
    (define if 3)
    (list (m #t) if)))

;; Chez refuses it. chibi takes the last one and Gauche the first, and Patina did
;; as chibi until #1629.
(test-error "one form cannot bind a keyword twice" #t
  (eval '(let-syntax ((k (syntax-rules () ((_) 1))) (k (syntax-rules () ((_) 2)))) (k))
        (environment '(scheme base))))
(test-error "nor can letrec-syntax" #t
  (eval '(letrec-syntax ((k (syntax-rules () ((_) 1))) (k (syntax-rules () ((_) 2)))) (k))
        (environment '(scheme base))))
(define-syntax bind-two
  (syntax-rules ()
    ((_ k) (let-syntax ((k (syntax-rules () ((_) 1))) (j (syntax-rules () ((_) 2))))
             (list (k) (j))))))
(test-equal "two keywords of one spelling are two" '(1 2)
  (bind-two j))

;; Evaluated, since chibi refuses it before the program runs.
(test-equal "a body may define a keyword of its form again" 2
  (eval '(let-syntax ((m (syntax-rules () ((_) 1))))
           (define (m) 2)
           (m))
        (environment '(scheme base))))

(test-end)
