;; A template's free identifiers mean what they meant where the macro was
;; *written* — R7RS §4.3.2 referential transparency — including when what they
;; meant is private to the library that wrote them.
;;
;; **Moved from `crates/patina-tests/tests/larceny_families.rs`** (families 33
;; and 35, #193 Phase 1). Six rows, and the last of the Larceny macro block
;; that a suite file can hold: what remains there is family 40, which is a
;; genuine backend divergence. Three more came with #407, which is the same
;; claim from the side nobody had looked at: the program's variable and the
;; library's holding *equal values*. Four more came with #408: what the
;; template means is a definition its own generator *introduced*, which the
;; bare name does not identify. And three with #438: a program defining a name
;; it imported, after a template that mentions it was expanded — a fourth
;; with #445, for the same reference inside a quasiquote's unquote, two
;; with #446, for a macro the program made with a library's generator, two
;; with #443, for the program's own `apply` in head position, two with
;; #441, for a template's `call/cc` and the program's own, and two with #442,
;; the same for `call-with-values` and `dynamic-wind`. Two more, last in the
;; file, came with #837: an early-bound reference leaves no name behind.
;;
;; ── Why this file needs libraries, and what that costs ──────────────────────
;;
;; Every row here turns on a template reaching something the *program* cannot
;; see, or on the program meaning something different by a name the template
;; also uses. Neither can be staged without a second library: a `let-syntax` in
;; the same program shares the program's bindings, which is the very thing
;; being distinguished. So the file defines ten `(probe …)` libraries inline.
;;
;; **chibi 0.12 cannot run this file at all.** It does not support
;; `define-library` in a script — measured 2026-09-09, the body's `define`
;; arrives at the top level and it reports "unexpected define", or the library
;; is simply never registered. Whether the report requires it to is not settled
;; here: R7RS describes how a library is written and leaves how one is *located*
;; to the implementation, and chibi loads libraries from its load path. That is
;; a reading, not a citation — nobody has checked the text against it. That is registered as `*` / `incomplete` in
;; `DIVERGENCES.tsv` rather than worked around, so the lane holds the claim and
;; reports it if chibi gains the support. Gauche runs the file and arbitrates
;; twenty-six of the twenty-seven rows. The three #407 rows, the four #408 rows and
;; the three #438 rows were also run under chibi with the libraries as files
;; (2026-09-19), the #445 row on 2026-09-22, the two #446, two #443, two
;; #441 and two #442 rows on 2026-09-23 and the two #837 rows on 2026-11-14,
;; and it answers as Gauche does.
;;
;; **The import set is the other half of the staging.** `(scheme base)`'s
;; `quote`, `car`, `cons`, `list` and `list?` are excluded and SRFI 101 supplies
;; those five names instead — its `list` builds a random-access list, which is
;; not a pair — while `(prefix (scheme base) r7:)` keeps the ordinary ones
;; reachable. So a template's `list` reaching the *library's* meaning is
;; observable as a pair, and the program's as something else. Expected values
;; are therefore built with `r7:list` and friends: an ordinary `'(1 2)` in this
;; file is a random-access list, not a pair, which is what
;; `expansion/quasiquote.scm` records learning the hard way.
;;
;; **The `except` list is long, and only five of its names carry the test** —
;; `quote`, `car`, `cons`, `list`, `list?`. The other fifteen are there because
;; SRFI 101 exports them too, and importing two bindings of one identifier is
;; an error: excluding only the five leaves `pair?`, `map`, `append`, `cdr` and
;; eleven more ambiguous, in the one file where "which `pair?` is this" is the
;; subject. Measured 2026-09-09: chibi warns ("importing already defined
;; binding: quote") and lets the later import win, Patina and Gauche say
;; nothing at all, and with the full list chibi stops warning.
;;
;; `(only (srfi 101) quote car cons list list?)` would say this far better and
;; **cannot be used while the lane runs the 0.12.0 release**: there, `only`
;; resolves against a library's *internal* names, so `(only (srfi 101) car)`
;; fails with "importing unknown binding: car" even though the export alist it
;; prints contains `(car . ra:car)`. `except` is unaffected.
;;
;; **Already fixed upstream, so nothing was filed.** Checked 2026-09-09 against
;; chibi master at `bb9b3215`, built from source: the same program answers `1`.
;; The fix is `0cf331e5`, "Allow import only on renamed identifiers." Switch
;; this import to the `only` form when the lane's chibi carries that commit —
;; it says in five names what the `except` list says in twenty.
;;
;; **What proves the staging took effect** is the relinking row's second
;; element, `(r7:pair? (r7:cadr v))` answering `#f`: that can only happen if
;; the `(list 1 2)` the program wrote really did build a random-access list.
;; Without a control like it the file would pass unchanged on an implementation
;; where the import did nothing — the first row, for instance, answers the same
;; either way. `expansion/quasiquote.scm` names its own control for the same
;; reason, and the two files share this apparatus; a correction to one belongs
;; in both.
;;
;; ── Measured 2026-09-09 (chibi 0.12, Gauche via `gosh -r7`) ─────────────────
;;
;;   patina VM / tree-walker   6 pass
;;   Gauche                    5 pass, 1 skip
;;   chibi                     does not complete — registered
;;
;; and 9 / 8 + 1 skip since the #407 rows, 13 / 12 + 1 skip since #408's, 16 /
;; 15 + 1 skip since #438's, all measured 2026-09-19; 17 / 16 + 1 skip since
;; #445's, measured 2026-09-22; 19 / 18 + 1 skip since #446's, 21 / 20 + 1
;; skip since #443's, 23 / 22 + 1 skip since #441's and 25 / 24 + 1 skip
;; since #442's, all measured 2026-09-23; 27 / 26 + 1 skip since #837's,
;; measured 2026-11-14; 29 / 28 + 1 skip since #1447's, measured 2026-12-29.
;;
;; ── One row was rewritten, and the reason is worth reading ──────────────────
;;
;; The ellipsis-escape row's `mk` used to introduce its *own* `g`:
;; `(begin (helper 0) (define-syntax g …))`, called as `(mk)`, with `(g)`
;; afterwards at top level. That works on the VM and nowhere else — Gauche says
;; "unbound variable: g", and it is precisely the leniency **Larceny family 40**
;; pins as a VM-only divergence that chibi and the tree-walker both refuse: one
;; expansion's private definition is not another expansion's to see. The row is
;; about what a reference under `(... …)` resolves to, not about that, so `mk`
;; takes the name from its caller now. The row says what it means to say, and
;; an oracle can arbitrate it.

(define-library (probe lit)
  (import (scheme base))
  (export lit)
  (begin (define-syntax lit (syntax-rules () ((_) '(1 2))))))

(define-library (probe both)
  (import (scheme base))
  (export both)
  (begin (define-syntax both (syntax-rules () ((_ e) (list 'template e))))))

(define-library (probe qq)
  (import (scheme base))
  (export qq qq2 qq3)
  (begin
    (define (helper x) (* 6 x))
    (define-syntax qq (syntax-rules () ((_ e) `(a (quote b) ,e))))
    (define-syntax qq2 (syntax-rules () ((_ e) `(a '(b ,(helper 7)) ,e))))
    (define-syntax qq3 (syntax-rules () ((_ e) `#(a 'b ,e))))))

(define-library (probe wq)
  (import (scheme base))
  (export outer)
  (begin
    (define-syntax with-q (syntax-rules () ((_ q) (q (list 1)))))
    (define-syntax outer (syntax-rules () ((_) (with-q quote))))))

(define-library (probe esc)
  (import (scheme base))
  (export mk def-tagger)
  (begin
    (define (helper x) (* 5 x))
    (define (tag . xs) (cons 'tagged xs))
    (define-syntax mk
      (syntax-rules ()
        ((_ name) (begin (helper 0)
                         (define-syntax name (syntax-rules () ((_) (... (helper 1)))))))))
    (define-syntax def-tagger
      (syntax-rules ()
        ((_ name) (define-syntax name (... (syntax-rules () ((_ x ...) (tag x ...))))))))))

;; Private state behind exported macros, for the equal-values rows. `count`
;; is exported as well, because the claim has two directions.
(define-library (probe same)
  (import (scheme base))
  (export peek-X bump-Y! get-Y count bump-count! get-count size-of size-in-a-template
          map-apply sum-of-list escape-with values-in-a-template param-in-a-template)
  (begin
    (define X 0)
    (define Y 0)
    (define count 0)
    (define (get-Y) Y)
    (define-syntax peek-X (syntax-rules () ((_) X)))
    (define-syntax bump-Y! (syntax-rules () ((_) (set! Y (+ Y 1)))))
    (define (get-count) count)
    (define-syntax bump-count! (syntax-rules () ((_) (set! count (+ count 1)))))
    ;; A template whose only free reference is to a procedure of `(scheme base)`.
    (define-syntax size-of (syntax-rules () ((_ v) (vector-length v))))
    ;; The same reference, inside a quasiquote template's unquote.
    (define-syntax size-in-a-template
      (syntax-rules () ((_ v) `(size ,(vector-length v)))))
    ;; `apply` in *value* position, which nothing recognises by its spelling.
    (define-syntax map-apply
      (syntax-rules () ((_ f l) (map apply (list f) (list l)))))
    ;; `apply` in *head* position.
    (define-syntax sum-of-list (syntax-rules () ((_ l) (apply + l))))
    ;; `call/cc` in head position.
    (define-syntax escape-with
      (syntax-rules () ((_ v) (call/cc (lambda (k) (k v) 'fell-through)))))
    ;; `call-with-values` and `dynamic-wind`, through the base macros whose
    ;; templates call them: `let-values` and `parameterize`.
    (define-syntax values-in-a-template
      (syntax-rules () ((_) (let-values (((a b) (values 1 2))) (list a b)))))
    (define p (make-parameter 1))
    (define-syntax param-in-a-template
      (syntax-rules () ((_) (parameterize ((p 2)) (p)))))))

;; Definers with private state, for the introduced-definition rows. Each
;; generated macro mentions a definition *its own generator introduced*:
;; `define-reacher`'s beside a plain `state` the library also has, and
;; `define-counter`'s beside the one a second run of it introduced.
(define-library (probe introduced)
  (import (scheme base))
  (export reach read-reached tick tock)
  (begin
    (define state 'plain)
    (define-syntax define-reacher
      (syntax-rules ()
        ((_ name reader)
         (begin
           (define state 'introduced)
           (define (reader) state)
           (define-syntax name
             (syntax-rules ()
               ((_) state)
               ((_ v) (begin (set! state v) state))))))))
    (define-reacher reach read-reached)
    (define-syntax define-counter
      (syntax-rules ()
        ((_ name)
         (begin
           (define count 0)
           (define-syntax name
             (syntax-rules () ((_) (begin (set! count (+ count 1)) count))))))))
    (define-counter tick)
    (define-counter tock)))

;; The definer owned by one library and run in another. The generated macro's
;; template mentions two things: `total`, which the definer introduced where
;; it was *run*, and `step`, which is private to the library that *wrote* it.
(define-library (probe owner)
  (import (scheme base))
  (export define-stepper)
  (begin
    (define step 10)
    (define-syntax define-stepper
      (syntax-rules ()
        ((_ name)
         (begin
           (define total 0)
           (define-syntax name
             (syntax-rules () ((_) (begin (set! total (+ total step)) total))))))))))

(define-library (probe runner)
  (import (scheme base) (probe owner))
  (export step-a step-b)
  (begin
    (define total 'runner-plain)
    (define-stepper step-a)
    (define-stepper step-b)))

;; Generators the *program* runs (#446). `define-measurer`'s macro calls a
;; procedure of `(scheme base)`; `define-tally-counter` also introduces a
;; `tally` of its own, beside the one this library exports.
(define-library (probe measurer)
  (import (scheme base))
  (export define-measurer tally define-tally-counter define-definer
          define-through-a-macro)
  (begin
    (define-syntax define-measurer
      (syntax-rules ()
        ((_ name) (define-syntax name (syntax-rules () ((_ v) (vector-length v)))))))
    (define tally 'library)
    (define-syntax define-tally-counter
      (syntax-rules ()
        ((_ name)
         (begin
           (define tally 0)
           (define-syntax name
             (syntax-rules () ((_) (begin (set! tally (+ tally 1)) tally))))))))
    ;; #1447: in the macro this makes, `given` and the `vector-length` beside it
    ;; can be spelled alike. The first is defined, the second is this library's.
    (define-syntax define-definer
      (syntax-rules ()
        ((_ name given)
         (define-syntax name
           (syntax-rules ()
             ((_ f) (begin (define given 'made)
                           (define (f v) (list given (vector-length v))))))))))
    ;; And here both are one name of this template's.
    (define-syntax define-through-a-macro
      (syntax-rules ()
        ((_ name)
         (begin
           (define vector-length 'made)
           (define-syntax get (syntax-rules () ((_) vector-length)))
           (define name (get))))))))

;; For the last two rows (#837): a template's call of a procedure the
;; program imports from the same library, which the desugarer binds early.
(define-library (probe early)
  (import (scheme base))
  (export call-f f)
  (begin
    (define (f) 'lib-f)
    (define-syntax call-f (syntax-rules () ((_) (f))))))

(import (scheme eval) (scheme repl)
        (except (scheme base)
          quote car cdr caar cadr cdar cddr cons pair? null?
          list list? make-list length append reverse
          list-tail list-ref map for-each)
        (prefix (scheme base) r7:)
        (srfi 101)
        (srfi 64)
        (probe lit) (probe both) (probe qq) (probe wq) (probe esc) (probe same)
        (probe introduced) (probe runner) (probe measurer) (probe early))

(test-begin "template-references")

;; ── A template's `quote` is the definition site's ───────────────────────────
;;
;; **Larceny family 33**, the import half. SRFI 101 exports its own `quote`,
;; which builds random-access lists. A *literal* `'(1 2)` in another library's
;; template must be a pair — that library was written against `(scheme base)`'s
;; `quote` — while the user's own `'(1 2)` here is SRFI 101's. Fixed
;; 2026-08-26: the relinker rewrites a `quote` head it used to skip, and the
;; template compiler compiles the `quote` of a literal datum as a *reference*
;; rather than emitting it verbatim with the datum.
;;
;; Three claims, and the first is about SRFI 101's `quote`, not the standard's
;; — every `'…` in this file goes through it: a quoted datum is the same object
;; each time the procedure runs, so `ra:quote` is not rebuilding the list per
;; call. Then: the program's `car` is SRFI 101's and reads a random-access
;; list; and `(lit)`, whose template holds the literal, is a pair, because the
;; library it was written in means `(scheme base)`'s `quote` by it.
(test-equal "a template's quote is the definition site's under an imported one"
  (r7:list #t 1 #t)
  (r7:list (let ((f (lambda () '(x)))) (r7:eq? (f) (f)))
           (car '(1 2))
           (r7:pair? (lit))))

;; ── The relinker rewrites the template, not the user's argument ─────────────
;;
;; **Larceny family 35.** `both`'s template uses `(scheme base)`'s `list`; the
;; program's `list` is SRFI 101's. The template's reference is relinked to the
;; definition site's — that is referential transparency — but the `(list 1 2)`
;; the user wrote *as the argument* means the program's, and it used to be
;; rewritten too, because the relinker matched by spelling. So `v` is a pair
;; and its second element is not.
;;
;; Fixed 2026-08-26: the relinker renames only identifiers carrying the
;; expansion's own scope, which the expander puts on what a template introduces
;; and on nothing that arrived through a pattern variable.
(define v (both (list 1 2)))

(test-equal "relinking leaves the user's code inside a macro call alone"
  (r7:list #t #f)
  (r7:list (r7:pair? v) (r7:pair? (r7:cadr v))))

;; Inside a quasiquote, `(quote b)` is two symbols of data, and an `unquote`
;; within it is still evaluated. The first fix rewrote such a head to the
;; relinked `quote` at any depth — leaving a `quote.N` symbol in the data — and
;; the template compiler had always inserted the quoted datum verbatim, so
;; `qq2`'s `,(helper 7)`, a library-private reference, was never relinked at
;; all. The vector case is the same claim through `list->vector`. Since #887
;; a relinked name in data reads as its template wrote it, so the row holds
;; the answer and no longer that nothing was rewritten there.
(test-equal "a quote inside a quasiquote template is data, its unquotes evaluated"
  (r7:list (r7:list 'a (r7:list 'quote 'b) 1)
           (r7:list 'a (r7:list 'quote (r7:list 'b 42)) 1)
           (r7:vector 'a (r7:list 'quote 'b) 1))
  (r7:list (qq 1) (qq2 1) (qq3 1)))

;; A `quote` that reached a template through a pattern variable and was then
;; relinked is still `quote`: the relinker classifies a head by what it
;; *resolves to*, not by its spelling, so the datum after a `quote.N` head is
;; left alone. Pre-existing — it walked the datum and renamed its `list`, so
;; the answer came back as `(list.7 1)`. Since #887 it would read `(list 1)`
;; all the same: the row holds the answer.
(test-equal "a relinked quote head still protects its datum"
  (r7:list 'list 1)
  (outer))

;; Symbols under an ellipsis escape are references like any other: a
;; library-private `helper` inside `(... (helper 1))` resolves where the macro
;; was written, and a generated macro's `(tag x ...)` reaches the library's
;; `tag`. The escape compiler used to emit every non-pattern symbol as a bare
;; literal, so nothing under `(... …)` was hygienic; the first occurrence is
;; what the by-spelling relinker had covered by accident, the second never
;; worked. See the header for why `mk` takes a name.
(mk g)
(def-tagger t)

(test-equal "references under an ellipsis escape resolve at the definition site"
  (r7:list 5 (r7:list 'tagged 1 2))
  (r7:list (g) (t 1 2)))

;; ── Two variables holding equal values are two bindings ─────────────────────
;;
;; **#407.** The relinker decides, per name a template mentions, whether the
;; use site already means the definition site's binding by it — in which case
;; the reference is left alone — and it used to decide by comparing what the
;; two *held*. The program's `X` and the library's private `X` are both `0`
;; here while `peek-X` is expanded, so they read as one binding, the reference
;; was left as the bare name `X`, and it meant the program's from then on. `0`,
;; `#f` and `'()` are what variables start as, so this was not a rare
;; coincidence, and it went away the moment the two values differed — what a
;; program answered depended on what it had already run. It asks about the
;; location now, which it can since an import became one (#406).
;;
;; A read of two equal values cannot say which was read, so the macro is
;; expanded inside a procedure while they are equal, and the program's `X` is
;; changed before the procedure runs. `hygiene_matrix.rs` has the same axis
;; across generated macros and `let`-bound use sites — its `equal` rows.
(define X 0)
(define (library-X) (peek-X))
(set! X 5)

(test-equal "a template reads the library's variable, not the program's equal one"
  (r7:list 0 5)
  (r7:list (library-X) X))

(define Y 0)
(bump-Y!)

(test-equal "and assigns the library's" (r7:list 1 0) (r7:list (get-Y) Y))

;; The other direction, which a fix must not lose: a name the program *did*
;; import from the defining library is the same binding, and the template's
;; reference to it needs no relinking to say so. Were it treated as a second
;; binding the answer here would still be right — it would cost every such
;; reference an alias — so this row guards the meaning, and the measurement in
;; the relinker guards the cost.
(bump-count!)
(bump-count!)

(test-equal "a name imported from the macro's library is the template's binding"
  2
  count)

;; ── A program's later definition does not capture an expanded template ──────
;;
;; **#438**, the other half of the row above. Where the program *did* import
;; the name, the template's reference needs no relinking — and used to be left
;; as the bare name, which is looked up when it runs. A program that defines
;; the spelling itself afterwards gets a binding of its own under it (defining
;; over an import leaves the library's alone, as it should), and the template's
;; reference followed the name there: one procedure, compiled once, bumped the
;; library's `count` before the definition and the program's after it. Such a
;; reference is bound to the import's location now, which is what chibi and
;; Gauche do with every reference a template makes.
;;
;; R7RS §5.6.1 makes redefining an import an error in a *program*, so any
;; answer conforms here; at a REPL it is ordinary, and both references keep
;; the template's meaning through it.
(define (bump-through-the-template) (bump-count!))
(bump-through-the-template)
(define count 100)
(bump-through-the-template)

(test-equal "a definition over an import leaves an expanded template's reference alone"
  (r7:list 4 100)
  (r7:list (get-count) count))

;; The same for a procedure of `(scheme base)`, which is what a program is most
;; likely to define a namesake of. `measure` is not called until after the
;; definition, so nothing about it had been resolved yet.
(define (measure v) (size-of v))
(define (measure-in-a-template v) (size-in-a-template v))
;; #446: the macro here is the program's own, made by a library's generator a
;; form before its use. The record that the generator's expansion was foreign
;; lasted only that form, so the template's `vector-length` was a bare name by
;; the time `measure-generated` was desugared.
(define-measurer size-generated)
(define (measure-generated v) (size-generated v))
;; #1447: the same, beside a definition of a name that the program gave.
(define-definer define-measured vector-length)
(define-measured measured)
(define measured-in-a-body (let () (define-measured f) f))
(define (vector-length v) 'mine)

(test-equal "and a template's call to a base procedure stays the base procedure"
  (r7:list 2 'mine)
  (r7:list (measure (vector 1 2)) (vector-length (vector 1 2))))

;; #445: the same call written inside an unquote. That expression used to be
;; desugared after the form, where the record of which expansion it came from
;; was gone, so it followed the program's definition when the plain one above
;; no longer did.
(test-equal "and so does one inside a quasiquote's unquote"
  (r7:list 'size 2)
  (measure-in-a-template (vector 1 2)))

(test-equal "and so does one a library's generator put in the program's macro"
  2 (measure-generated (vector 1 2)))

;; The other direction, which #446's fix had to keep: the generator also
;; introduced a `tally` in the program, and the template's `tally` is that one,
;; not the import it shares a spelling with.
(define-tally-counter tally-tick)
(define (tally-twice) (tally-tick) (tally-tick))
(test-equal "and one mentioning what that generator introduced keeps it"
  (r7:list 2 'library)
  (r7:list (tally-twice) tally))

;; #1447: which of the two it is had been asked with the old rule for scopes, by
;; which the definition captured the reference as well: a call of `made`.
(test-equal "and so does one beside a definition of that name from the program"
  (r7:list (r7:list 'made 2) (r7:list 'made 2))
  (r7:list (measured (vector 1 2)) (measured-in-a-body (vector 1 2))))

(define-through-a-macro what-it-made)
(test-equal "while one in a macro beside the template's definition is that one"
  (r7:list 'made 'made)
  (r7:list what-it-made (let () (define-through-a-macro here) here)))

;; `apply` was one of the procedures some part of Patina recognised by
;; spelling, a list (`patina_core::by_spelling`, gone since #442) whose names
;; were left out of this, because their recogniser looked at the very reference
;; that would be renamed. `apply`'s looked at the head of the *form*, so an
;; `apply` passed as a value was bound like any other — it was excluded with
;; the rest at first, "so that the rule stays one rule", and review measured
;; the cost: this row answered `(mine)`.
(define (sum-through-the-template l) (map-apply + l))
(define (apply . _) 'mine)

(test-equal "and an apply the template passes as a value stays the procedure"
  (r7:list 3)
  (sum-through-the-template (r7:list 1 2)))

;; #443: the program's *own* `apply`, in head position. The desugarer lowered
;; any head spelled `apply` to its built-in application, whatever the name was
;; bound to, so this answered 3; it asks whether the head is bound to the
;; `apply` primitive now. The template's `apply` in head position stays the
;; library's, as its value-position one above does.
(test-equal "and the program's own apply is the one its calls reach" 'mine
  (apply + (r7:list 1 2)))
(test-equal "while a template's apply in head position stays the procedure" 6
  (sum-of-list (r7:list 1 2 3)))

;; #441: `call/cc` came off that list when the tree-walker stopped claiming it
;; by spelling, so a template's `call/cc` is bound like any other reference.
;; Before that the VM left it a bare name, which the program's definition then
;; captured (`mine`), and the tree-walker took the program's own call below for
;; the primitive (1).
(define (escape-through-the-template) (escape-with 7))
(define (call/cc f) 'mine)

(test-equal "and a template's call/cc stays the procedure" 7
  (escape-through-the-template))
(test-equal "and the program's own call/cc is the one its calls reach" 'mine
  (call/cc (lambda (k) (k 1))))

;; #442: the last two, `call-with-values` and `dynamic-wind`, which the VM's
;; code generator recognised by spelling. Here through the base macros whose
;; templates call them, `let-values` and `parameterize`, from a library
;; template. Before that the tree-walker's template calls reached the
;; program's definitions (`(mine mine)`), and the VM's own calls never did: it
;; ran the instruction sequence, which called the `#f` below as a thunk.
(define (values-through-the-template) (values-in-a-template))
(define (param-through-the-template) (param-in-a-template))
(define (call-with-values producer consumer) 'mine)
(define (dynamic-wind before thunk after) 'mine)

(test-equal "and a template's call-with-values and dynamic-wind stay the procedures"
  (r7:list (r7:list 1 2) 2)
  (r7:list (values-through-the-template) (param-through-the-template)))
(test-equal "and the program's own are the ones its calls reach" (r7:list 'mine 'mine)
  (r7:list (call-with-values (lambda () 1) r7:list)
           (dynamic-wind #f (lambda () 'body) #f)))

;; ── A definition the macro's own generator introduced ───────────────────────
;;
;; **#408.** Relinking gave a template's reference an alias *by name*: to
;; whatever the bare spelling reaches in the library. That is the wrong thing
;; to ask for when the template was generated by a definer that also
;; introduced the definition — `(begin (define state …) (define-syntax name
;; … state …))`, the ordinary shape of private state — and something else in
;; the library has the spelling: a plain definition, or the definition a second
;; run of the definer introduced. The generated template's `state` carries its
;; generator's expansion scope, which selects the right one; the name alone
;; reaches another. #402 made that a refusal rather than a silent `plain` — and
;; a refusal only where the program had no `state` of its own; where it had
;; one, the reference landed there. The alias names the *binding* now: the
;; global the VM renamed the definition to, or the scopes the tree-walker
;; filed it under. `hygiene_matrix.rs`'s `introducing` rows are the same axis
;; across use sites.
;;
;; The program has a `state` of its own, so that both wrong answers are
;; wrong here: `plain` and `program`.
(define state 'program)

(test-equal "a generated macro reaches the definition its generator introduced"
  (r7:list 'introduced 'program)
  (r7:list (reach) state))

(test-equal "and assigns it, past the library's and the program's of that name"
  (r7:list 'assigned 'assigned 'program)
  (let* ((returned (reach 'assigned)))
    (r7:list returned (read-reached) state)))

;; Run twice is how a definer is used. `let*` because the order matters and
;; operand order is not specified.
(test-equal "a definer run twice gives each generated macro state of its own"
  (r7:list 1 2 1)
  (let* ((a (tick)) (b (tick)) (c (tock)))
    (r7:list a b c)))

;; Written in one library, run in another, used from here. `total` is where
;; the definer ran — beside a plain `total` there — and `step` where it was
;; written; the first needs the binding named, the second is ordinary
;; relinking, and one expansion needs both.
(test-equal "a definer from one library, run in a second, used from a third"
  (r7:list 10 20 10)
  (let* ((a (step-a)) (b (step-a)) (c (step-b)))
    (r7:list a b c)))

;; ── An object embedded in evaluated code is not copied ──────────────────────
;;
;; A vector reached through `(eval (list 'outer-mut vec) …)` is the object the
;; expansion mutates, not a copy. The scope flip walks vectors — so that a
;; quasiquoted `#(,(helper x))` can be relinked at all — and its first version
;; copied every vector it walked; it copies only one whose elements changed.
;;
;; **Scoped, because the premise is ours.** R7RS §6.12 makes
;; `interaction-environment`'s bindings implementation-defined, and the two
;; oracles decline for two different reasons, measured 2026-09-09: Gauche's
;; does not contain this script's macros ("unbound variable: outer-mut"), and
;; chibi refuses the mutation outright ("vector-set!: immutable vector"). A
;; **reported skip** rather than a bare `cond-expand`, so the row cannot vanish
;; quietly — and it is what keeps Gauche able to run the file, since the
;; unbound variable would otherwise take the whole thing down and cost the fifteen
;; rows above their only oracle.
;; `vector-set!` and `vector` unprefixed: SRFI 101 does not export either, so
;; these are `(scheme base)`'s without help. That matters for `inner`, whose
;; template is expanded *inside* `eval` — reaching a prefixed name there would
;; make the row depend on what `interaction-environment` carries, which is the
;; one thing about this program the report leaves open. Only the form handed to
;; `eval` needs `r7:list`, since `eval` takes a pair.
(define-syntax inner (syntax-rules () ((_ x) (vector-set! x 0 'changed))))
(define-syntax outer-mut (syntax-rules () ((_ x) (inner x))))

;; `vec` is bound by a `let` rather than defined at top level, which is the one
;; place this file departs from "keep top-level `define`s at top level": the
;; `eval` has to sit *inside* the row so that `test-skip` suppresses it too.
;; At top level it would run on every implementation and take the file down on
;; Gauche. Nothing here is recursive, so the rule the convention protects —
;; a self-reference resolving through the global environment — is not in play.
(cond-expand (patina) (else (test-skip 1)))
(test-equal "a vector object in evaluated code keeps its identity through expansion"
  (vector 'changed 2)
  (let ((vec (vector 1 2)))
    (eval (r7:list 'outer-mut vec) (interaction-environment))
    vec))

;; ── An early-bound reference leaves no name behind ──────────────────────────
;;
;; **#837.** A template's reference to a procedure the program imported from
;; the macro's library is bound to it early (#438), and until 4b.10 that was
;; done by renaming it to an alias of the program's own, `f.N`: a second name
;; for the import, in the program's namespace. A program could read it, and
;; define it, which changed what code compiled before the definition called.
;; The reference links the binding now and leaves no name, as chibi and
;; Gauche leave none. The spelling's number comes from a counter every alias
;; in the process shares, so each row scans every `f.k` below 10,000 rather
;; than guess it; the Rust tests in `macro_definition_env.rs` scan further.
;;
;; **Last in the file, on purpose.** On Patina the second row defines 10,000
;; globals `f.k` in the program's namespace, and on the VM the first leaves a
;; placeholder (#836) for each spelling it reads: a row after these that
;; minted an `f.*` alias would have its spelling moved past them. None does.
;;
;; Measured 2026-11-14: both pass under Gauche 0.9.15, and under chibi 0.12
;; with `(probe early)` as a `.sld` file on its load path. Before the change
;; Patina answered `(f.N)` (`(f.112)` with the file run on its own, measured
;; 2026-11-14) and `mine` on both backends; the number is what the process
;; minted first, so in a process that has minted more aliases first the
;; spelling can fall past the scan, and there the rows can pass without the
;; change.
(define (call-f-through-a-procedure) (call-f))
(call-f)

(define (f-spelling k) (string->symbol (string-append "f." (number->string k))))

(test-equal "an early-bound template reference leaves no name behind"
  (r7:list)
  (let loop ((k 0) (found (r7:list)))
    (if (= k 10000)
        found
        (loop (+ k 1)
              (if (guard (e (#t #f))
                    (eval (f-spelling k) (interaction-environment))
                    #t)
                  (r7:cons (f-spelling k) found)
                  found)))))

(test-equal "nor a name whose definition captures earlier code"
  'lib-f
  (begin
    (let loop ((k 0))
      (when (< k 10000)
        (eval (r7:list 'define (r7:list (f-spelling k)) (r7:list 'quote 'mine))
              (interaction-environment))
        (loop (+ k 1))))
    (call-f-through-a-procedure)))

(test-end)
