;; What a library macro's expansion *relinks*: a template identifier that
;; means a binding the program cannot name — the library's private variable
;; or keyword, a definition an expansion introduced — or a name the program
;; means something else by. Such an identifier is given a spelling of its own
;; in the expansion, and what that spelling is bound to is the subject here.
;;
;; **This file is a scoreboard, landed before the change it scores** (#837's
;; second PR). Every row but those the switch, #1285 and #1295 added (listed
;; below) passed when it was written, on both backends, and says "nothing
;; about this shape changes": the rows are the relinking
;; shapes that no lane held — a generated macro over a private variable or
;; keyword, in the form that made it and in later ones; a relinked
;; assignment; introduced state; a keyword an expansion introduces under a
;; relinked spelling; a definition an expansion produces into a body beside
;; a reference to it; a generated macro's relinked literal; a template that
;; itself writes a name spelled like a relinked one; and, in a second batch
;; that also passed when it was written, a template's own internal
;; definitions of the private spellings and a relinked reference where a
;; call has a fast path (`apply`, an assignment beside calls of one binding,
;; a private name for `call-with-values` or `dynamic-wind`). `hygiene_matrix.rs`
;; scores the first two families and, by its own assertion, none of the
;; rest. The same shapes with a collection or a library redefinition between
;; the steps, which no oracle can stage, are Rust tests
;; (`macro_definition_env.rs`, `gc_shared_tests!`), and the splicing one is a
;; row of `expansion/splicing-libraries.scm`.
;;
;; **The rows the switch added failed before it**, each on both backends:
;;
;; - "a generated definer run twice keeps two keywords": the definer's
;;   binder of the private spelling was relinked when the definer was
;;   generated, and is bound at its own scopes in each run, where it was
;;   bound by name and the second run redefined the first's keyword,
;;   `(two 3)`. Gauche answers as asserted; chibi does not (below).
;; - "a definer's keyword captures no macro generated before it", added
;;   with the switch's review (2026-11-20): a macro the library's
;;   generator made carries the library's private keyword, and a definer
;;   run after it binds a keyword of that spelling at top level, at its
;;   own scopes. Bound by name, the definer's keyword was what the
;;   generated macro expanded, `((kc-tag 1) (kc-tag 2) (lib-kc-priv 3))`.
;;   Gauche answers as asserted; chibi does not (below).
;; - The six rows under "The spelling is no name". Until the switch the
;;   spelling a relinked identifier was given was an alias in the using
;;   namespace, a name a program could read, assign, expand, define over
;;   and match as a literal. In the file's order the rows answered `(42
;;   42)`, `(mine 42)`, `(assigned hacked)`, `((leak-kw 1) (leak-kw 9)
;;   (leak-kw 3))`, `(matched matched other other)` and `(hit miss)`.
;;
;; **#1285 added three rows**, on when a literal and a name spelled otherwise
;; are one binding. Gauche and chibi answer all three as asserted.
;;
;; - "a relinked literal is not another binding of the value it holds"
;;   failed before its fix, on both backends: `(matched matched matched
;;   matched other)`.
;; - "a relinked name is what its library exports under another name"
;;   passed before it too.
;; - "a generated macro's literal stays the library's past a later
;;   definition" is an **expected failure** on both backends. The comment
;;   there says why.
;;
;; **The rows #1295 added failed before it**, on both backends: the seven
;; under "The keywords a generator writes" and the last row of the file. The
;; head of a transformer was compared as text, so a generator's `syntax-rules`
;; was refused where it is relinked, with "Expected syntax-rules". Gauche
;; answers as asserted, and so does chibi, run as below.
;;
;; ── Why this file needs libraries, and what that costs ─────────────────────
;;
;; Relinking applies to a macro from *another* library, so the macros are
;; defined in libraries inline. **chibi 0.12 cannot run this file** — it does
;; not take `define-library` in a script; `expansion/template-references.scm`
;; has the measurement — and is registered `*` / `incomplete` in
;; `DIVERGENCES.tsv`. Gauche 0.9.15 runs it and answers all sixty-one rows
;; as asserted.
;;
;; Every row was also run under chibi 0.12 with the libraries as `.sld`
;; files and the rest of this file as the program (2026-11-16; the second
;; batch's four rows, the definer row, the six rows on the spelling, and
;; the whole file again, 2026-11-17; the row on a definer's keyword beside
;; an earlier generated macro, and the whole file again, 2026-11-20; the rows
;; of #1285 and #1295, and the whole file again, 2026-12-25). It agrees on
;; fifty-two of the sixty-one. The nine it does not are seven of the
;; nine rows on a keyword an expansion introduces under its library's
;; private spelling, the generated definer's row and the row on a
;; definer's keyword beside an earlier generated macro; the comment above
;; those rows counts them. chibi's top-level `define-syntax` lands on the
;; *library's* keyword, so the library's own macro and every earlier
;; generated macro expand the newest definition: `((introduced 2)
;; (introduced 3))`, `((one 4) (one 5))`, `((one 6) (one 7))`, `((two 8)
;; (two 8) ((one 6) (one 7)))`, `((late 9) (late 9) (late 9))`,
;; `((from-l3-again 1) (from-l3-again 2) (from-l3-again 3))`,
;; `((from-l3-again 4) (from-l3-again 5))`, for the generated definer
;; `(((one 1) (one 2)) ((two 3) (two 4) (two 5)))` and for the definer
;; beside a generated macro `((kc-tag 1) (kc-tag 2) (kc-tag 3))`, in the
;; file's order. Gauche keeps each expansion's keyword its own, as Patina
;; does, and it is the arbiter of these rows.
;;
;; A row that writes the library's variable and then reads it through
;; another path does the two in a `let*`, never as two operands of one call:
;; the order operands are evaluated in is unspecified (R7RS 4.1.3), chibi
;; takes them right to left where Gauche and Patina take them left to right,
;; and a row that leaned on the order would score that and not the write.
;;
;; Left out because chibi and Gauche disagree with each other: a generated
;; macro's private literal against the same spelling written by a program
;; that binds nothing of that name (chibi: no match; Gauche: a match).
;;
;; ── Staging ─────────────────────────────────────────────────────────────────
;;
;; The rows share one program, so each group has a library and a private
;; spelling of its own, and where a row depends on what the program has or
;; has not defined when a form is compiled, the comment says so. Three
;; places are ordered on purpose: the collision row is first, before the
;; program defines `secret`; the second definer library is defined and
;; imported only after the first one's rows; and the `else` rows and then the
;; row on the program's own `syntax-rules` are last, since what the program
;; defines there is the program's for good.

;; `(scheme char)` is imported for the rows that define `char-upcase` and
;; `char-downcase`: the program and `(probe casing)` both import the two,
;; and a program's definition over a name both sides import is the shape
;; those rows hold.
(import (scheme base) (scheme char) (srfi 64))

;; ─── The libraries ──────────────────────────────────────────────────────────

;; The template's own text: forty exported names, `secret.0` to
;; `secret.39`, beside the private `secret`, in one template. A relinked
;; `secret` was spelled so before #837's switch, numbered from 0; it now
;; carries its library's environment id, which is in the hundreds in any
;; run, so none of the forty meets it.
(define-library (probe collide)
  (export collide-all
          secret.0 secret.1 secret.2 secret.3 secret.4 secret.5 secret.6
          secret.7 secret.8 secret.9 secret.10 secret.11 secret.12 secret.13
          secret.14 secret.15 secret.16 secret.17 secret.18 secret.19
          secret.20 secret.21 secret.22 secret.23 secret.24 secret.25
          secret.26 secret.27 secret.28 secret.29 secret.30 secret.31
          secret.32 secret.33 secret.34 secret.35 secret.36 secret.37
          secret.38 secret.39)
  (import (scheme base))
  (begin
    (define secret 42)
    (define secret.0 'real-0) (define secret.1 'real-1)
    (define secret.2 'real-2) (define secret.3 'real-3)
    (define secret.4 'real-4) (define secret.5 'real-5)
    (define secret.6 'real-6) (define secret.7 'real-7)
    (define secret.8 'real-8) (define secret.9 'real-9)
    (define secret.10 'real-10) (define secret.11 'real-11)
    (define secret.12 'real-12) (define secret.13 'real-13)
    (define secret.14 'real-14) (define secret.15 'real-15)
    (define secret.16 'real-16) (define secret.17 'real-17)
    (define secret.18 'real-18) (define secret.19 'real-19)
    (define secret.20 'real-20) (define secret.21 'real-21)
    (define secret.22 'real-22) (define secret.23 'real-23)
    (define secret.24 'real-24) (define secret.25 'real-25)
    (define secret.26 'real-26) (define secret.27 'real-27)
    (define secret.28 'real-28) (define secret.29 'real-29)
    (define secret.30 'real-30) (define secret.31 'real-31)
    (define secret.32 'real-32) (define secret.33 'real-33)
    (define secret.34 'real-34) (define secret.35 'real-35)
    (define secret.36 'real-36) (define secret.37 'real-37)
    (define secret.38 'real-38) (define secret.39 'real-39)
    (define-syntax collide-all
      (syntax-rules ()
        ((_) (list secret
               secret.0 secret.1 secret.2 secret.3 secret.4 secret.5 secret.6
               secret.7 secret.8 secret.9 secret.10 secret.11 secret.12
               secret.13 secret.14 secret.15 secret.16 secret.17 secret.18
               secret.19 secret.20 secret.21 secret.22 secret.23 secret.24
               secret.25 secret.26 secret.27 secret.28 secret.29 secret.30
               secret.31 secret.32 secret.33 secret.34 secret.35 secret.36
               secret.37 secret.38 secret.39))))))

;; #837's shape: a macro that defines a macro in the program whose template
;; names the library's private variable.
(define-library (probe getter)
  (export def-getter-maker bump!)
  (import (scheme base))
  (begin
    (define secret 42)
    (define (bump!) (set! secret (+ secret 1)))
    (define-syntax def-getter-maker
      (syntax-rules ()
        ((_ name) (define-syntax name (syntax-rules () ((_) secret))))))))

;; The same under another private spelling, which the program defines only
;; after it has compiled uses.
(define-library (probe later)
  (export def-later-getter bump-hidden!)
  (import (scheme base))
  (begin
    (define hidden 42)
    (define (bump-hidden!) (set! hidden (+ hidden 1)))
    (define-syntax def-later-getter
      (syntax-rules ()
        ((_ name) (define-syntax name (syntax-rules () ((_) hidden))))))))

;; Templates that call procedures the program imports too, and then defines.
(define-library (probe casing)
  (export up-of down-of)
  (import (scheme base) (scheme char))
  (begin
    (define-syntax up-of (syntax-rules () ((_ c) (char-upcase c))))
    (define-syntax down-of (syntax-rules () ((_ c) (char-downcase c))))))

(define-library (probe mint)
  (export call-f f call-h h)
  (import (scheme base))
  (begin
    (define (f) 'lib-f)
    (define (h) 'lib-h)
    (define-syntax call-f (syntax-rules () ((_) (f))))
    (define-syntax call-h (syntax-rules () ((_) (h))))))

;; A template that assigns the library's private variable.
(define-library (probe setter)
  (export bump-secret! read-secret lib-read)
  (import (scheme base))
  (begin
    (define secret 0)
    (define (lib-read) secret)
    (define-syntax read-secret (syntax-rules () ((_) secret)))
    (define-syntax bump-secret! (syntax-rules () ((_) (set! secret (+ secret 1)))))))

;; And a generated macro whose template assigns one.
(define-library (probe genset)
  (export gen-set bump-nested! read-nested)
  (import (scheme base))
  (begin
    (define secret 42)
    (define (bump-nested!) (set! secret (+ secret 1)))
    (define (read-nested) secret)
    (define-syntax gen-set
      (syntax-rules ()
        ((_ name)
         (define-syntax name
           (syntax-rules () ((_ v) (begin (set! secret v) secret)))))))))

;; A definer of introduced state: each use introduces a `count` of its own,
;; which only its scopes select, beside the library's own `count`.
(define-library (probe intro)
  (export get1 bump1! get2 bump2! plain-count def-counter)
  (import (scheme base))
  (begin
    (define count 100)
    (define (plain-count) count)
    (define-syntax def-counter
      (syntax-rules ()
        ((_ getter bumper)
         (begin
           (define count 0)
           (define-syntax getter (syntax-rules () ((_) count)))
           (define-syntax bumper (syntax-rules () ((_) (set! count (+ count 1)))))))))
    (def-counter get1 bump1!)
    (def-counter get2 bump2!)))

;; One template reads the private spelling free; another binds it around its
;; argument.
(define-library (probe shadow)
  (export m tag-of)
  (import (scheme base))
  (begin
    (define tmp 'lib)
    (define-syntax m (syntax-rules () ((_ x) (list tmp x))))
    (define-syntax tag-of
      (syntax-rules () ((_ x) (let ((tmp 'local)) (list tmp x)))))))

;; Generated macros over the library's private keyword, one and two levels.
(define-library (probe kwgen)
  (export def-user def-user2 direct)
  (import (scheme base))
  (begin
    (define-syntax label (syntax-rules () ((_ x) (list 'lib-label x))))
    (define-syntax direct (syntax-rules () ((_ x) (label x))))
    (define-syntax def-user
      (syntax-rules ()
        ((_ name) (define-syntax name (syntax-rules () ((_ x) (label x)))))))
    (define-syntax def-user2
      (syntax-rules ()
        ((_ mid)
         (define-syntax mid
           (syntax-rules ()
             ((_ name)
              (define-syntax name (syntax-rules () ((_ x) (label x))))))))))))

;; Templates that *introduce a keyword* spelled as the library's private
;; keyword `priv`, or as its private variable `kw-secret`, at top level.
(define-library (probe kwintro)
  (export m-kw def-kw def-kw-late use-priv def-kw-var use-kw-secret)
  (import (scheme base))
  (begin
    (define-syntax priv (syntax-rules () ((_ x) (list 'lib-priv x))))
    (define-syntax use-priv (syntax-rules () ((_ x) (priv x))))
    ;; The keyword and its use in one expansion.
    (define-syntax m-kw
      (syntax-rules ()
        ((_ v x)
         (begin (define-syntax priv (syntax-rules () ((_ y) (list 'introduced y))))
                (define v (priv x))))))
    ;; Its user is a generated macro, used in later forms.
    (define-syntax def-kw
      (syntax-rules ()
        ((_ name tag)
         (begin (define-syntax priv (syntax-rules () ((_ y) (list 'tag y))))
                (define-syntax name (syntax-rules () ((_ y) (priv y))))))))
    ;; The generated macro is compiled before the keyword it uses is defined.
    (define-syntax def-kw-late
      (syntax-rules ()
        ((_ name tag)
         (begin (define-syntax name (syntax-rules () ((_ y) (priv y))))
                (define-syntax priv (syntax-rules () ((_ y) (list 'tag y))))))))
    ;; A private *variable's* spelling introduced as a keyword.
    (define kw-secret 42)
    (define-syntax use-kw-secret (syntax-rules () ((_) kw-secret)))
    (define-syntax def-kw-var
      (syntax-rules ()
        ((_ name)
         (begin (define-syntax kw-secret (syntax-rules () ((_) 'introduced-kw)))
                (define-syntax name (syntax-rules () ((_) (kw-secret))))))))))

;; A generator of definers: the definer it makes in the program defines a
;; keyword spelled as this library's private `dd-priv`, at top level, and a
;; macro that uses it.
(define-library (probe defdef)
  (export def-definer use-dd-priv)
  (import (scheme base))
  (begin
    (define-syntax dd-priv (syntax-rules () ((_ x) (list 'lib-dd-priv x))))
    (define-syntax use-dd-priv (syntax-rules () ((_ x) (dd-priv x))))
    (define-syntax def-definer
      (syntax-rules ()
        ((_ d)
         (define-syntax d
           (syntax-rules ()
             ((_ n tag)
              (begin (define-syntax dd-priv (syntax-rules () ((_ y) (list 'tag y))))
                     (define-syntax n (syntax-rules () ((_ y) (dd-priv y)))))))))))))

;; A generator and a definer over one private keyword, `kc-priv`: the
;; macro `gen-kc` makes in the program expands the library's keyword, and
;; `def-kc` defines a keyword of that spelling at top level, and a macro
;; that uses it.
(define-library (probe kwcarry)
  (export gen-kc def-kc use-kc-priv)
  (import (scheme base))
  (begin
    (define-syntax kc-priv (syntax-rules () ((_ y) (list 'lib-kc-priv y))))
    (define-syntax use-kc-priv (syntax-rules () ((_ y) (kc-priv y))))
    (define-syntax gen-kc
      (syntax-rules ()
        ((_ n) (define-syntax n (syntax-rules () ((_ x) (kc-priv x)))))))
    (define-syntax def-kc
      (syntax-rules ()
        ((_ name tag)
         (begin (define-syntax kc-priv (syntax-rules () ((_ y) (list 'tag y))))
                (define-syntax name (syntax-rules () ((_ y) (kc-priv y))))))))))

;; A definition of the private spelling beside a reference to it.
(define-library (probe settle)
  (export beside get-settled)
  (import (scheme base))
  (begin
    (define settled 42)
    (define-syntax get-settled (syntax-rules () ((_) settled)))
    (define-syntax beside
      (syntax-rules ()
        ((_ v) (begin (define settled 'introduced) (define v settled)))))))

;; Mutually recursive definitions and their use as one expansion, the library
;; having private procedures of both spellings: produced into the body the
;; use is in, and as the internal definitions of a body the template writes.
(define-library (probe fwd)
  (export m-produced m-direct)
  (import (scheme base))
  (begin
    (define (ev? n) 'lib-ev)
    (define (od? n) 'lib-od)
    (define-syntax m-direct
      (syntax-rules ()
        ((_ x)
         (let ()
           (define (ev? n) (if (= n 0) 'even (od? (- n 1))))
           (define (od? n) (if (= n 0) 'odd (ev? (- n 1))))
           (ev? x)))))
    (define-syntax m-produced
      (syntax-rules ()
        ((_ x)
         (begin
           (define (ev? n) (if (= n 0) 'even (od? (- n 1))))
           (define (od? n) (if (= n 0) 'odd (ev? (- n 1))))
           (ev? x)))))))

;; A template whose head is `apply`, a call the desugarer has a lowering for.
(define-library (probe applying)
  (export apply-of)
  (import (scheme base))
  (begin
    (define-syntax apply-of (syntax-rules () ((_ f xs) (apply f xs))))))

;; A procedure the library exports, which one template calls and another
;; assigns.
(define-library (probe setcall)
  (export sc-proc call-sc set-sc! read-sc)
  (import (scheme base))
  (begin
    (define (sc-proc x) (list 'lib x))
    (define (read-sc) sc-proc)
    (define-syntax call-sc (syntax-rules () ((_ x) (sc-proc x))))
    (define-syntax set-sc! (syntax-rules () ((_ v) (set! sc-proc v))))))

;; Private names for `call-with-values` and `dynamic-wind`, which the library
;; can point elsewhere.
(define-library (probe control)
  (export values-of wind-of repoint-control!)
  (import (scheme base))
  (begin
    (define cwv-proc call-with-values)
    (define wind-proc dynamic-wind)
    (define (repoint-control!)
      (set! cwv-proc (lambda (producer consumer) 'second))
      (set! wind-proc (lambda (before thunk after) 'third)))
    (define-syntax values-of (syntax-rules () ((_ a b) (cwv-proc a b))))
    (define-syntax wind-of (syntax-rules () ((_ a b c) (wind-proc a b c))))))

;; Generated macros with a literal: the library's private variable `lit`,
;; its private variable `priv-lit` (which the program binds nothing of), and
;; `else`.
(define-library (probe litguard)
  (export def-lit-matcher use-lit)
  (import (scheme base))
  (begin
    (define lit 'lib-lit)
    (define-syntax def-lit-matcher
      (syntax-rules ()
        ((_ name)
         (define-syntax name
           (syntax-rules (lit) ((_ lit) 'matched) ((_ x) 'other))))))
    (define-syntax use-lit (syntax-rules () ((_ g) (g lit))))))

(define-library (probe litonly)
  (export def-priv-matcher feed)
  (import (scheme base))
  (begin
    (define priv-lit 'the-library-binding)
    (define-syntax def-priv-matcher
      (syntax-rules ()
        ((_ name)
         (define-syntax name
           (syntax-rules (priv-lit)
             ((_ priv-lit) 'matched-the-literal)
             ((_ anything) 'no-match))))))
    (define-syntax feed (syntax-rules () ((_ k) (k priv-lit))))))

;; Two private variables that hold one procedure, `car`'s, the first of them
;; a generated macro's literal.
(define-library (probe litcar)
  (export def-first-matcher use-first-of use-head-of)
  (import (scheme base))
  (begin
    (define first-of car)
    (define head-of car)
    (define-syntax def-first-matcher
      (syntax-rules ()
        ((_ name)
         (define-syntax name
           (syntax-rules (first-of) ((_ first-of) 'matched) ((_ x) 'other))))))
    (define-syntax use-first-of (syntax-rules () ((_ g) (g first-of))))
    (define-syntax use-head-of (syntax-rules () ((_ g) (g head-of))))))

;; A number, a procedure and a macro that the library's own macros mention
;; by one name and that it exports under another.
(define-library (probe litrename)
  (export (rename own-n pub-n) (rename own-f pub-f) (rename own-k pub-k)
          def-own-matchers hand-own)
  (import (scheme base))
  (begin
    (define own-n 5)
    (define (own-f) 'f)
    (define-syntax own-k (syntax-rules () ((_) 'k)))
    (define-syntax def-own-matchers
      (syntax-rules ()
        ((_ n? f? k?)
         (begin
           (define-syntax n?
             (syntax-rules (own-n) ((_ own-n) 'matched) ((_ x) 'other)))
           (define-syntax f?
             (syntax-rules (own-f) ((_ own-f) 'matched) ((_ x) 'other)))
           (define-syntax k?
             (syntax-rules (own-k) ((_ own-k) 'matched) ((_ x) 'other)))))))
    (define-syntax hand-own
      (syntax-rules ()
        ((_ n? f? k?) (list (n? own-n) (f? own-f) (k? own-k)))))))

;; A generated macro whose literal is a variable the library exports.
(define-library (probe litshared)
  (export shared-lit def-shared-matcher)
  (import (scheme base))
  (begin
    (define shared-lit car)
    (define-syntax def-shared-matcher
      (syntax-rules ()
        ((_ name)
         (define-syntax name
           (syntax-rules (shared-lit)
             ((_ shared-lit) 'matched)
             ((_ x) 'other))))))))

(define-library (probe litgen)
  (export def-else-matcher use-else via-cond)
  (import (scheme base))
  (begin
    (define-syntax def-else-matcher
      (syntax-rules ()
        ((_ name)
         (define-syntax name
           (syntax-rules (else) ((_ else) 'lit) ((_ x) 'other))))))
    (define-syntax use-else (syntax-rules () ((_ g) (g else))))
    (define-syntax via-cond (syntax-rules () ((_ x) (cond (#f 1) (else x)))))))

;; Generators: templates that write a `define-syntax`, a `let-syntax` or a
;; `letrec-syntax` with the `syntax-rules` it takes. The first makes a macro,
;; the second a maker of macros and the third a maker of those.
(define-library (probe transgen)
  (export def-const def-const-maker def-const-maker-maker locally last-of)
  (import (scheme base))
  (begin
    (define-syntax def-const
      (syntax-rules ()
        ((_ name value) (define-syntax name (syntax-rules () ((_) value))))))
    (define-syntax def-const-maker
      (syntax-rules ()
        ((_ maker value)
         (define-syntax maker
           (syntax-rules ()
             ((_ name) (define-syntax name (syntax-rules () ((_) value)))))))))
    (define-syntax def-const-maker-maker
      (syntax-rules ()
        ((_ maker-maker value)
         (define-syntax maker-maker
           (syntax-rules ()
             ((_ maker)
              (define-syntax maker
                (syntax-rules ()
                  ((_ name)
                   (define-syntax name (syntax-rules () ((_) value))))))))))))
    (define-syntax locally
      (syntax-rules ()
        ((_ value) (let-syntax ((m (syntax-rules () ((_) value)))) (m)))))
    (define-syntax last-of
      (syntax-rules ()
        ((_ x ...)
         (letrec-syntax ((m (syntax-rules () ((_ y) y) ((_ y . more) (m . more)))))
           (m x ...)))))))

;; A library that uses them and can name none of the keywords they write: it
;; imports what its own text uses.
(define-library (probe transuser)
  (export one-level two-levels three-levels in-bodies in-local-syntax)
  (import (only (scheme base) define let list) (probe transgen))
  (begin
    (def-const c1 1)
    (define (one-level) (c1))
    (def-const-maker mk2 2)
    (mk2 c2)
    (define (two-levels) (c2))
    (def-const-maker-maker mkmk3 3)
    (mkmk3 mk3)
    (mk3 c3)
    (define (three-levels) (c3))
    (define (in-bodies)
      (def-const b1 4)
      (list (b1) (let () (def-const-maker mk 5) (mk b2) (b2))))
    (define (in-local-syntax) (list (locally 6) (last-of 1 2 7)))))

;; One with a `syntax-rules` of its own, a procedure.
(define-library (probe transown)
  (export own-consts own-word)
  (import (scheme base) (probe transgen))
  (begin
    (define (syntax-rules . args) (cons 'the-librarys args))
    (def-const c1 8)
    (def-const-maker mk2 9)
    (mk2 c2)
    (define (own-consts) (list (c1) (c2)))
    (define (own-word) (syntax-rules 1))))

;; A generator whose library has the two keywords under other names, and a
;; library that uses it.
(define-library (probe transrenamed)
  (export def-renamed-const)
  (import (rename (scheme base) (define-syntax defmac) (syntax-rules rules)))
  (begin
    (defmac def-renamed-const
      (rules () ((_ name value) (defmac name (rules () ((_) value))))))))

(define-library (probe transrenamed user)
  (export renamed-const)
  (import (only (scheme base) define) (probe transrenamed))
  (begin
    (def-renamed-const c 10)
    (define (renamed-const) (c))))

(import (probe collide) (probe getter) (probe later) (probe casing)
        (probe mint) (probe setter) (probe genset) (probe intro)
        (probe shadow) (probe kwgen) (probe kwintro) (probe defdef)
        (probe kwcarry) (probe settle) (probe fwd)
        (probe applying) (probe setcall) (probe control)
        (probe litguard) (probe litonly) (probe litcar) (probe litrename)
        (probe litshared) (prefix (only (probe litshared) shared-lit) their-)
        (probe litgen)
        (probe transgen) (probe transuser) (probe transown)
        (probe transrenamed) (probe transrenamed user))

(test-begin "relinked-names")

;; ─── The template's own text ────────────────────────────────────────────────

;; First in the file, while the program binds no `secret`. The private
;; `secret` reads the library's 42, and every exported `secret.k` its own
;; value: the second element lists the ones that did not. The forty no
;; longer meet the spelling a relinked `secret` is given (the library's
;; comment says why), so the row checks only that a template's own names
;; read their own values. The checks that can meet the spelling are Rust
;; tests, which read it from an expansion and write a range of names
;; around it (`macro_definition_env.rs`'s
;; `a_template_that_writes_the_relinked_spelling_*`).
(define collided (collide-all))

(test-equal "a template's own name spelled like a relinked one reads its own value"
  '(42 ())
  (list (car collided)
        (let loop ((k 0) (xs (cdr collided)) (bad '()))
          (if (null? xs)
              (reverse bad)
              (loop (+ k 1)
                    (cdr xs)
                    (if (eq? (car xs)
                             (string->symbol
                              (string-append "real-" (number->string k))))
                        bad
                        (cons (cons k (car xs)) bad)))))))

;; ─── A generated macro over a private variable ──────────────────────────────

(def-getter-maker get)
(define secret 'program)
(bump!)

(test-equal "a generated macro reads the library's private variable past the program's"
  '(43 program)
  (list (get) secret))

(define (get-later) (get))
(bump!)

(test-equal "and in a procedure compiled later, and under a local binding of the spelling"
  '(44 44)
  (list (get-later) (let ((secret 'local)) (get))))

;; The uses come first here, and the program's definition of the spelling
;; after them.
(def-later-getter get-hidden)
(define (use-in-proc) (list (get-hidden) (get-hidden)))

(test-equal "a relinked reference compiled into a procedure reads the library's"
  '(42 42)
  (use-in-proc))

(bump-hidden!)
(define-syntax wrap (syntax-rules () ((_) (list 'wrapped (get-hidden)))))
(define hidden 'program)

(test-equal "a later definition of the spelling moves neither earlier code nor later expansions"
  '((43 43) (wrapped 43) (wrapped 43))
  (list (use-in-proc) (wrap) (let ((hidden 1)) (wrap))))

(def-later-getter get-hidden-again)
(bump-hidden!)

(test-equal "a second run of the generator names the same private variable"
  '(44 44)
  (list (get-hidden) (get-hidden-again)))

;; ─── A reference in the form that defines its spelling ──────────────────────

;; The program defines a name it imported, and expands a template that
;; means the import, in one form. The template's is the library's.
(begin
  (define (char-upcase c) 'mine)
  (test-equal "a template reference beside the program's definition of the spelling, in one form"
    '(#\A mine)
    (list (up-of #\a) (char-upcase 0))))

(begin
  (define (f) 'program-f)
  (test-equal "and of a name the template's library exports"
    '(lib-f program-f)
    (list (call-f) (f))))

(test-equal "and in the forms after"
  '(#\B mine lib-f program-f)
  (list (up-of #\b) (char-upcase 0) (call-f) (f)))

;; The same definitions in forms of their own, between two procedures that
;; expand the templates.
(define (before) (list (call-h) (down-of #\A)))
(define (h) 'program-h)
(define (char-downcase c) 'program-downcase)
(define (after) (list (call-h) (down-of #\A)))

(test-equal "a definition over an import captures no template reference, before or after"
  '((lib-h #\a) (lib-h #\a) program-h program-downcase)
  (list (before) (after) (h) (char-downcase 0)))

;; ─── A relinked assignment ──────────────────────────────────────────────────

(bump-secret!)
(define (twice) (bump-secret!) (bump-secret!) (read-secret))

;; The template's write, then the library's own read of what it wrote, in
;; that order (the header says why they are sequenced).
(test-equal "a template's assignment writes the library's private variable"
  '(3 3 program)
  (let* ((template (twice)) (library (lib-read)))
    (list template library secret)))

(test-equal "and under a local binding of the spelling"
  '(local 4)
  (let ((secret 'local)) (bump-secret!) (list secret (read-secret))))

(gen-set put!)

;; `put!` reads back through the identifier that wrote, so each row also
;; reads the variable from inside the library: a write that landed anywhere
;; but the library's `secret` would show there.
(test-equal "a generated macro's assignment writes it too"
  '(7 7 program)
  (let* ((wrote (put! 7)) (library (read-nested)))
    (list wrote library secret)))

(bump-nested!)
(define (put-later v) (put! v))

(test-equal "and in a procedure compiled later"
  '(8 9 9 program)
  (let* ((before (read-nested)) (wrote (put-later 9)) (library (read-nested)))
    (list before wrote library secret)))

;; ─── Introduced definitions ─────────────────────────────────────────────────

(define count 'program)
(bump1!) (bump1!) (bump2!)

(test-equal "each run of a definer has its own introduced state"
  '(2 1 100 program)
  (list (get1) (get2) (plain-count) count))

(define (bump-later) (bump2!) (list (get1) (get2)))

(test-equal "which a procedure compiled later reaches"
  '(2 2)
  (bump-later))

(def-counter get3 bump3!)
(bump3!)

(test-equal "and a run in the program has another"
  '(2 2 1 100 program)
  (list (get1) (get2) (get3) (plain-count) count))

;; ─── A template's own binder of the spelling ────────────────────────────────

(define tmp 'program)

(test-equal "a free mention and a template's own binder of one spelling keep apart"
  '((lib 0) (lib (lib 0)) (local program) (local (lib 1)) (lib user-local))
  (list (m 0) (m (m 0)) (tag-of tmp) (tag-of (m 1))
        (let ((tmp 'user-local)) (m tmp))))

;; ─── A generated macro over a private keyword ───────────────────────────────

(def-user use)
(define-syntax label (syntax-rules () ((_ x) (list 'program-label x))))

(test-equal "a generated macro expands the library's private keyword past the program's"
  '((lib-label 1) (lib-label 2) (program-label 3))
  (list (use 1) (direct 2) (label 3)))

(define (use-later)
  (let-syntax ((label (syntax-rules () ((_ x) 'local))))
    (list (use 4) (direct 5) (label 6))))

(test-equal "and under a let-syntax of the spelling, in a procedure"
  '((lib-label 4) (lib-label 5) local)
  (use-later))

(def-user2 mid)
(mid use2)

(test-equal "and through two levels of generated macro, at top level and in a body"
  '((lib-label 7) (lib-label 8))
  (list (use2 7) (let () (mid local-use) (local-use 8))))

;; ─── The keywords a generator writes ────────────────────────────────────────

;; The `define-syntax` and the `syntax-rules` of a generator's template are its
;; own library's. `(probe transuser)` can name neither, so both are relinked
;; there, and the head of the transformer is the keyword all the same.

(test-equal "a library that imports no syntax-rules uses a generator"
  1
  (one-level))

(test-equal "and a maker of macros the generator made"
  2
  (two-levels))

(test-equal "and a maker of those"
  3
  (three-levels))

(test-equal "and in bodies"
  '(4 5)
  (in-bodies))

(test-equal "and templates that write a let-syntax and a letrec-syntax"
  '(6 7)
  (in-local-syntax))

(test-equal "a library's own syntax-rules captures no generator's"
  '((8 9) (the-librarys 1))
  (list (own-consts) (own-word)))

(def-renamed-const renamed-in-the-program 11)

(test-equal "a generator that has the keywords under other names"
  '(10 11)
  (list (renamed-const) (renamed-in-the-program)))

;; ─── An introduced keyword of a relinked spelling ───────────────────────────

;; Each template below defines a keyword spelled as its library's private
;; `priv` at top level, and the keyword is the expansion's own: `use-priv`,
;; the library's macro over its own `priv`, answers `lib-priv` throughout.
;; Gauche 0.9.15 answers every row as asserted. chibi 0.12's top-level
;; `define-syntax` lands on the library's own keyword, so it differs on five
;; of these seven rows and on the two cross-library rows: see the header.

(test-equal "the library's own keyword, before any definer has run"
  '(lib-priv 1)
  (use-priv 1))

(m-kw v1 2)

(test-equal "a keyword an expansion introduces under a relinked spelling is its own"
  '((introduced 2) (lib-priv 3))
  (list v1 (use-priv 3)))

(def-kw g one)

(test-equal "a generated macro uses the keyword its definer introduced"
  '((one 4) (lib-priv 5))
  (list (g 4) (use-priv 5)))

(define (in-proc) (list (g 6) (use-priv 7)))

(test-equal "and in a procedure compiled after the definer ran"
  '((one 6) (lib-priv 7))
  (in-proc))

(def-kw g2 two)

(test-equal "a second run of the definer introduces a second keyword"
  '((one 8) (two 8) ((one 6) (lib-priv 7)))
  (list (g 8) (g2 8) (in-proc)))

(def-kw-late gl late)

(test-equal "a generated macro compiled before the keyword it uses is defined"
  '((late 9) (one 9) (two 9))
  (list (gl 9) (g 9) (g2 9)))

(def-kw-var gv)

(test-equal "a private variable's spelling introduced as a keyword"
  '(introduced-kw 42)
  (list (gv) (use-kw-secret)))

;; A second library runs the first one's definer and exports what it made.
;; Defined and imported here, after the rows above, so that under chibi,
;; which loads a library when it is imported and whose `define-syntax` lands
;; on the first library's keyword, those rows are measured without it.
(define-library (probe kwintro3)
  (export g3 g3b)
  (import (scheme base) (probe kwintro))
  (begin
    (def-kw g3 from-l3)
    (def-kw g3b from-l3-again)))

(import (probe kwintro3))

(test-equal "a definer run in a second library, whose macros a third root uses"
  '((from-l3 1) (from-l3-again 2) (lib-priv 3))
  (list (g3 1) (g3b 2) (use-priv 3)))

(define (cross-in-proc) (list (g3 4) (g3b 5)))

(test-equal "and in a procedure of that root"
  '((from-l3 4) (from-l3-again 5))
  (cross-in-proc))

;; A definer the library's generator makes in the program, run twice. Its
;; binder of `dd-priv` was relinked with its references when the definer
;; was generated, so each run binds a keyword of its own, at that run's
;; scopes, and each generated macro expands its own run's. Gauche 0.9.15
;; answers as asserted; chibi 0.12, whose `define-syntax` lands on the
;; library's keyword, `(((one 1) (one 2)) ((two 3) (two 4) (two 5)))`. One
;; of the rows the switch added (the header lists them).
(def-definer dd)
(dd dd-g one)
(define dd-first (list (dd-g 1) (use-dd-priv 2)))
(dd dd-g2 two)

(test-equal "a generated definer run twice keeps two keywords"
  '(((one 1) (lib-dd-priv 2)) ((one 3) (two 4) (lib-dd-priv 5)))
  (list dd-first (list (dd-g 3) (dd-g2 4) (use-dd-priv 5))))

;; A macro the library's generator made, and then a definer run at top
;; level that defines a keyword spelled as the library's private
;; `kc-priv`. The generated macro's `kc-priv` is the library's, carried
;; from the form that made it; the definer's keyword is bound at its own
;; run's scopes and is its own macro's. Gauche 0.9.15 answers as asserted;
;; chibi 0.12, whose `define-syntax` lands on the library's keyword,
;; `((kc-tag 1) (kc-tag 2) (kc-tag 3))`. One of the rows the switch
;; added (the header lists them).
(gen-kc kc-k)
(def-kc kc-d kc-tag)

(test-equal "a definer's keyword captures no macro generated before it"
  '((lib-kc-priv 1) (kc-tag 2) (lib-kc-priv 3))
  (list (kc-k 1) (kc-d 2) (use-kc-priv 3)))

;; ─── The spelling is no name ────────────────────────────────────────────────

;; The rows the switch added (the header lists what each answered before).
;;
;; A relinked identifier is given a spelling of its own in the expansion,
;; and a program can learn it: a quoting macro handed the identifier
;; answers that spelling as a symbol, where chibi and Gauche answer the name
;; the template wrote (an open defect of its own: a relinked identifier as
;; data keeps the spelling relinking gave it). `(spell-…)` is that leak.
;; The rows then use the symbol as a program would a name, through `eval`,
;; and want what every implementation answers for a name the program bound
;; nowhere: the spelling is bound nowhere either.
;;
;; **Each row is right under both readings of the leak.** Under chibi and
;; Gauche the symbol is the written name, so each row has a private name of
;; its own, which the program binds nowhere in this file, before or after:
;; a row that left `leak-defined` defined would otherwise make the next
;; row's assignment succeed there. The two literal rows bind the written
;; name to something of another library's, `(probe leaknames)`, where it
;; would otherwise be unbound, since chibi and Gauche disagree on a
;; literal against an unbound name of its spelling (the header's last
;; paragraph before "Staging").
;;
;; The first four rows `eval` in `(interaction-environment)`. That is this
;; program's top level under Patina and chibi and another module under
;; Gauche (`gosh -r7` runs a script in `r7rs.user` and answers `user`), so
;; the rows ask it for nothing the program defined. The two literal rows
;; need a macro in the environment they `eval` in, and take it from a
;; library through `(environment …)`, which all three stage alike. The
;; shape those two cannot stage, a program's own identifier and the
;; generated macro in **one** namespace, is a Rust test
;; (`a_program_identifier_spelled_as_a_relinked_literal_does_not_match`,
;; `hygiene_matrix.rs`).
(define-library (probe leak)
  (export get-leak-read spell-leak-read
          get-leak-defined spell-leak-defined
          get-leak-assigned spell-leak-assigned
          use-leak-kw spell-leak-kw
          def-leak-matcher use-leak-lit spell-leak-lit
          feed-leak spell-leak-fed)
  (import (scheme base))
  (begin
    (define leak-read 42)
    (define leak-defined 42)
    (define leak-assigned 42)
    (define leak-lit 'the-library-binding)
    (define leak-fed 'the-library-binding)
    (define-syntax leak-kw (syntax-rules () ((_ x) (list 'leak-kw x))))
    (define-syntax quote-it (syntax-rules () ((_ x) 'x)))
    (define-syntax get-leak-read (syntax-rules () ((_) leak-read)))
    (define-syntax spell-leak-read
      (syntax-rules () ((_) (quote-it leak-read))))
    (define-syntax get-leak-defined (syntax-rules () ((_) leak-defined)))
    (define-syntax spell-leak-defined
      (syntax-rules () ((_) (quote-it leak-defined))))
    (define-syntax get-leak-assigned (syntax-rules () ((_) leak-assigned)))
    (define-syntax spell-leak-assigned
      (syntax-rules () ((_) (quote-it leak-assigned))))
    (define-syntax use-leak-kw (syntax-rules () ((_ x) (leak-kw x))))
    (define-syntax spell-leak-kw (syntax-rules () ((_) (quote-it leak-kw))))
    (define-syntax def-leak-matcher
      (syntax-rules ()
        ((_ name)
         (define-syntax name
           (syntax-rules (leak-lit)
             ((_ leak-lit) 'matched)
             ((_ anything) 'other))))))
    (define-syntax use-leak-lit (syntax-rules () ((_ m) (m leak-lit))))
    (define-syntax spell-leak-lit (syntax-rules () ((_) (quote-it leak-lit))))
    (define-syntax feed-leak (syntax-rules () ((_ k) (k leak-fed))))
    (define-syntax spell-leak-fed
      (syntax-rules () ((_) (quote-it leak-fed))))))

;; Another library's bindings of the two literal names.
(define-library (probe leaknames)
  (export leak-lit leak-fed)
  (import (scheme base))
  (begin
    (define leak-lit 'another-librarys)
    (define leak-fed 'another-librarys)))

;; A library that runs `(probe leak)`'s generator: `leak-match`'s literal
;; is `(probe leak)`'s private `leak-lit`, relinked here, and
;; `leak-lit-spelling` is the spelling it was given here.
(define-library (probe leakuser)
  (export leak-match leak-lit-spelling)
  (import (scheme base) (probe leak))
  (begin
    (def-leak-matcher leak-match)
    (define leak-lit-spelling (spell-leak-lit))))

(import (scheme eval) (scheme repl) (probe leak) (probe leakuser))

(test-equal "a relinked template reference leaves no name behind"
  '(no-such-name 42)
  (list (guard (e (#t 'no-such-name))
          (eval (spell-leak-read) (interaction-environment)))
        (get-leak-read)))

;; `read-leak-defined` expanded the getter before the spelling is defined.
(define (read-leak-defined) (get-leak-defined))
(eval (list 'define (spell-leak-defined) ''mine) (interaction-environment))

(test-equal "nor a name whose definition captures earlier code"
  '(42 42)
  (list (read-leak-defined) (get-leak-defined)))

(test-equal "nor one an assignment reaches"
  '(refused 42)
  (list (guard (e (#t 'refused))
          (eval (list 'set! (spell-leak-assigned) ''hacked)
                (interaction-environment))
          'assigned)
        (get-leak-assigned)))

;; #873.
(test-equal "a relinked keyword leaves no name behind"
  '((leak-kw 1) no-such-keyword (leak-kw 3))
  (list (use-leak-kw 1)
        (guard (e (#t 'no-such-keyword))
          (eval (list (spell-leak-kw) 9) (interaction-environment)))
        (use-leak-kw 3)))

;; `leak-match` and the spelling its literal was given come from
;; `(probe leakuser)`. The library's own mention matches; the spelling as a
;; program writes it, the written name bound by another library, and a
;; number do not.
(define leak-matching (environment '(probe leakuser) '(probe leaknames)))

(test-equal "a program's identifier spelled as a relinked literal does not match it"
  '(matched other other other)
  (list (use-leak-lit leak-match)
        (eval (list 'leak-match leak-lit-spelling) leak-matching)
        (eval '(leak-match leak-lit) leak-matching)
        (eval '(leak-match 7) leak-matching)))

;; The other direction: a macro whose literal is spelled as the library's
;; relinked `leak-fed`, handed the library's own. The spelling is read in
;; the environment the macro is then defined and used in.
(define leak-feeding
  (environment '(scheme base) '(probe leak) '(probe leaknames)))
(define leak-fed-spelling (eval '(spell-leak-fed) leak-feeding))

(test-equal "nor does a relinked identifier match a literal a program spelled so"
  '(miss miss)
  (eval (list 'let-syntax
              (list (list 'leak-k
                          (list 'syntax-rules (list leak-fed-spelling)
                                (list (list '_ leak-fed-spelling) ''hit)
                                '((_ x) 'miss))))
              '(list (feed-leak leak-k) (leak-k 7)))
        leak-feeding))

;; ─── A definition an expansion produces beside a reference ──────────────────

;; Into a body: when the body is desugared nothing selects the reference to
;; the definition its own expansion produced, and it reads that definition
;; all the same, where `get-settled` reads the library's.
(define (settle-in-body) (beside w) (list w (get-settled)))

(test-equal "a reference beside a definition its expansion produces into a body"
  '(introduced 42)
  (settle-in-body))

;; At top level the definition is declared at its scopes before the
;; reference is resolved.
(beside v-top)

(test-equal "and at top level"
  '(introduced 42)
  (list v-top (get-settled)))

(define (fwd-in-proc) (m-produced 4))

(test-equal "a forward reference to a definition the expansion produces into a body"
  '(odd even)
  (list (let () (m-produced 5)) (fwd-in-proc)))

(test-equal "and into a lambda body"
  'odd
  ((lambda (k) (m-produced k)) 3))

;; The same definitions as the internal definitions of a body the template
;; itself writes: the template's own binders of the private spellings, and
;; its references to them.
(test-equal "a template's own internal definitions of the private spellings"
  'odd
  (m-direct 5))

;; ─── A relinked reference where a call has a fast path ──────────────────────

;; `(apply f xs)` is lowered by the desugarer where its head is the `apply`
;; primitive. The program's definition is in a form of its own, before the
;; expansions, so the template's `apply` is relinked in each of them, and it
;; is the library's all the same.
(define (apply f xs) 'program)
(define (apply-later) (apply-of + '(1 2)))

(test-equal "a template's apply is the library's past the program's definition"
  '(3 7 program)
  (list (apply-later) (apply-of + '(3 4)) (apply + '(1 2))))

;; One binding, reached three ways. The program imports `sc-proc`, so the
;; first two calls are bound early; then, in one form, a call bound early,
;; the program's definition of the spelling, and after it a relinked
;; assignment and a relinked call; and in a later form a procedure that
;; assigns and calls, relinked both. Every template's `sc-proc` is the
;; library's variable: each write is sequenced before the reads (the header
;; says why), and the procedure compiled first and the library's own read
;; see it.
(define sc-first (call-sc 1))
(define (sc-early x) (call-sc x))
(begin
  (define sc-in-form (call-sc 2))
  (define (sc-proc x) 'mine)
  (define sc-after
    (let* ((wrote (set-sc! (lambda (y) (list 'new y)))) (called (call-sc 3)))
      called)))
(define (sc-late x)
  (let* ((wrote (set-sc! (lambda (y) (list 'newer y)))) (called (call-sc x)))
    called))

(test-equal "a relinked assignment beside calls bound early and late, of one binding"
  '((lib 1) (lib 2) (new 3) (new 4) (newer 5) (newer 6) (newer 7) mine)
  (let* ((early (sc-early 4)) (late (sc-late 5)) (early-again (sc-early 6)))
    (list sc-first sc-in-form sc-after early late early-again ((read-sc) 7)
          (sc-proc 8))))

;; The library holds `call-with-values` and `dynamic-wind` under private
;; names, and the program has procedures of those names. A template's call
;; is the library's variable, whatever it holds: the primitive, and then
;; what the library assigns.
(define (cwv-proc a b) 'program)
(define (wind-proc a b c) 'program)
(define (values-later) (values-of (lambda () 1) (lambda (x) (list 'cwv x))))
(define (wind-later) (wind-of (lambda () #f) (lambda () 'dw) (lambda () #f)))
(define control-before (list (values-later) (wind-later)))
(repoint-control!)

(test-equal "a private name for call-with-values or dynamic-wind is the library's variable"
  '(((cwv 1) dw) second third program program)
  (list control-before (values-later) (wind-later) (cwv-proc 1 2) (wind-proc 1 2 3)))

;; ─── A generated macro's relinked literal ───────────────────────────────────

;; The program's `lit` makes the library's a relinked literal of `lit-g`.
;; The library's own mention matches it; the program's `lit` is another
;; binding, and `zzz` no binding at all.
(define lit 'program-lit)
(def-lit-matcher lit-g)

(test-equal "a relinked literal matches the library's own mention and nothing of the program's"
  '(matched other other)
  (list (use-lit lit-g) (lit-g lit) (lit-g zzz)))

;; A literal the generated macro mentions in no template, of a name the
;; program binds nothing of.
(def-priv-matcher priv-g)

(test-equal "a literal-only generated macro matches its library's mention"
  'matched-the-literal
  (feed priv-g))

;; Holding one procedure makes no two bindings one (#1285): the library's
;; `first-of` is matched by its own mention alone, not by the library's
;; other name for the procedure, the program's, or `car` itself.
(define plit car)
(def-first-matcher first-g)

(test-equal "a relinked literal is not another binding of the value it holds"
  '(matched other other other other)
  (list (use-first-of first-g) (use-head-of first-g)
        (first-g plit) (first-g car) (first-g cdr)))

;; The library's `own-n`, `own-f` and `own-k` are the program's `pub-n`,
;; `pub-f` and `pub-k`: one binding each, under two names. The library's
;; name is relinked, as a generated macro's literal and as what a template
;; hands to the program's macro.
(def-own-matchers own-n? own-f? own-k?)
(define-syntax pub-n? (syntax-rules (pub-n) ((_ pub-n) 'matched) ((_ x) 'other)))
(define-syntax pub-f? (syntax-rules (pub-f) ((_ pub-f) 'matched) ((_ x) 'other)))
(define-syntax pub-k? (syntax-rules (pub-k) ((_ pub-k) 'matched) ((_ x) 'other)))

(test-equal "a relinked name is what its library exports under another name"
  '((matched matched matched other) (matched matched matched))
  (list (list (own-n? pub-n) (own-f? pub-f) (own-k? pub-k) (own-n? pub-f))
        (hand-own pub-n? pub-f? pub-k?)))

;; A literal that was *not* relinked: when `shared-g` was made, `shared-lit`
;; was one binding in the library and in the program. The program defines it
;; afterwards, and the literal should stay the library's, as chibi and Gauche
;; have it. Patina follows the name to the program's definition, `(other
;; matched)`, and does so for a template's reference in such a macro too,
;; where the macro is used after the definition. The defect is older than
;; #1285, but the first answer was right by accident before it: both
;; definitions hold one procedure, and the matcher compared values.
(def-shared-matcher shared-g)
(define shared-lit their-shared-lit)

(cond-expand (patina (test-expect-fail 1)) (else))
(test-equal "a generated macro's literal stays the library's past a later definition"
  '(matched other)
  (list (shared-g their-shared-lit) (shared-g shared-lit)))

;; Last but one in the file: the program defines `else`. The generated macro's
;; literal is the library's `else`, which is `cond`'s; the program's is not.
(define else #f)
(def-else-matcher else-g)

(test-equal "a generated macro's else is the library's, not the program's"
  '(other lit 7)
  (list (else-g else) (use-else else-g) (via-cond 7)))

(define (else-in-proc) (list (else-g else) (use-else else-g) (via-cond 8)))

(test-equal "and in a procedure, the else rows again"
  '(other lit 8)
  (else-in-proc))

;; ─── The program's own syntax-rules ─────────────────────────────────────────

;; Last in the file: the program defines `syntax-rules`, and then uses the
;; generators, whose `syntax-rules` is their library's.
(define (syntax-rules . args) (cons 'the-programs args))
(def-const past-1 12)
(def-const-maker past-maker 13)
(past-maker past-2)
(define (past-in-proc) (def-const past-3 14) (past-3))

(test-equal "a program's own syntax-rules captures no generator's"
  '(12 13 14 (the-programs 1))
  (list (past-1) (past-2) (past-in-proc) (syntax-rules 1)))

(test-end)
