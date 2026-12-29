;; What a library macro's expansion *relinks*: a template identifier that
;; means a binding the program cannot name — the library's private variable
;; or keyword, a definition an expansion introduced — or a name the program
;; means something else by. Such an identifier is given a spelling of its own
;; in the expansion, and what that spelling is bound to is the subject here.
;;
;; **This file is a scoreboard, landed before the change it scores** (#837's
;; second PR). Every row but those the switch, #1285, #1295, #887 and #1394
;; added (listed below) passed when it was written, on both backends, and says
;; "nothing about this shape changes": the rows are the relinking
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
;;
;; It added six more, which #887 took out: that the spelling a relinked
;; identifier is given is no name a program can read, assign, expand, define
;; over or match as a literal. They read the spelling from a quoting macro,
;; which answers the name the template wrote since #887, as it does under
;; chibi and Gauche. They are Rust tests now, which read the spelling from
;; what a generated macro carries: `macro_definition_env.rs`'s
;; `a_relinked_spelling_is_no_name_in_the_programs_text` and
;; `a_definition_of_a_relinked_spelling_captures_nothing`, and
;; `hygiene_matrix.rs`'s
;; `a_program_identifier_spelled_as_a_relinked_literal_does_not_match`. What
;; two of them staged beside the spelling is the row "and in a library that
;; imports another binding of the name", which #887 did not change.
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
;; **#887 added eleven rows that failed before it**, on both backends: those
;; under "A template's name used as data". The comments there say what they
;; answered. Gauche and chibi answer all eleven as asserted.
;;
;; **#1394 added ten rows that failed before it**, on both backends: those
;; under "A name inside a quote that a template writes".
;; Gauche and chibi answer all ten as asserted.
;;
;; **#1406 added two rows that failed before it**, on both backends: those
;; under "A private name that a body defines". Gauche and chibi answer both as
;; asserted.
;;
;; **#1508 added two rows that failed before it**, on both backends, after those
;; of #1406: `(outside outside outside outside (the-librarys the-librarys))`.
;; Gauche answers both as asserted; chibi does not (below).
;;
;; **#1296 added one row that failed before it**, on both backends, after those
;; of #1508. Gauche and chibi answer it as asserted.
;;
;; **#1448 added seven rows**, those under "A keyword that an expansion defines
;; at top level". Six failed before it on both backends, and the last on the VM.
;; Gauche answers all seven as asserted, and chibi six (below).
;;
;; **#889 added two rows that failed before it**, on both backends, after that
;; of #1296: a body took the library's keyword for what the expansion had
;; defined. Gauche answers both as asserted, and chibi the first (below).
;;
;; ── Why this file needs libraries, and what that costs ─────────────────────
;;
;; Relinking applies to a macro from *another* library, so the macros are
;; defined in libraries inline. **chibi 0.12 cannot run this file** — it does
;; not take `define-library` in a script; `expansion/template-references.scm`
;; has the measurement — and is registered `*` / `incomplete` in
;; `DIVERGENCES.tsv`. Gauche 0.9.15 runs it and answers all ninety-one rows as
;; asserted.
;;
;; Every row was also run under chibi 0.12 with the libraries as `.sld`
;; files and the rest of this file as the program (2026-11-16; the second
;; batch's four rows, the definer row, and the whole file again,
;; 2026-11-17; the row on a definer's keyword beside an earlier generated
;; macro, and the whole file again, 2026-11-20; the rows of #1285, #1295,
;; #887 and #1394, and the whole file again, 2026-12-26; the rows of #1406,
;; and the whole file again, 2026-12-27; those of #1508, then that of #1296,
;; then those of #1448, then those of #889, and the whole file again each time,
;; 2026-12-29). It
;; agrees on seventy-eight of the ninety-one. The thirteen it does not are seven
;; of the nine rows on a keyword an expansion introduces under its library's
;; private spelling, the generated definer's row, the row on a
;; definer's keyword beside an earlier generated macro, the two of
;; #1508, the second of #889 and the second of #1448; the comment above the first of
;; those rows counts them. chibi's top-level `define-syntax` lands on the
;; *library's* keyword, so the library's own macro and every earlier
;; generated macro expand the newest definition: `((introduced 2)
;; (introduced 3))`, `((one 4) (one 5))`, `((one 6) (one 7))`, `((two 8)
;; (two 8) ((one 6) (one 7)))`, `((late 9) (late 9) (late 9))`,
;; `((from-l3-again 1) (from-l3-again 2) (from-l3-again 3))`,
;; `((from-l3-again 4) (from-l3-again 5))`, for the generated definer
;; `(((one 1) (one 2)) ((two 3) (two 4) (two 5)))` and for the definer
;; beside a generated macro `((kc-tag 1) (kc-tag 2) (kc-tag 3))`, in the
;; file's order. A body's `define-syntax` does the same there, so the #1508
;; rows have `(inside outside outside outside (the-librarys inside))`: right
;; for the library's variable, and not for its keyword. The row of #889 has
;; `(the-bodys 2)` for the library's own keyword, and that of #1448
;; `(two 1)`, and for the first definer's too. Gauche keeps each
;; expansion's keyword its own, as Patina does, and it is the arbiter of these
;; rows.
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

;; The two again, from libraries: `lit-m` is generated in one, and used in
;; another that imports a third's bindings of the two private names.
(define-library (probe litmade)
  (export lit-m)
  (import (scheme base) (probe litguard))
  (begin (def-lit-matcher lit-m)))

(define-library (probe litnames)
  (export lit priv-lit)
  (import (scheme base))
  (begin
    (define lit 'another-librarys)
    (define priv-lit 'another-librarys)))

(define-library (probe lituser)
  (export lit-answers)
  (import (scheme base) (probe litguard) (probe litonly) (probe litmade)
          (probe litnames))
  (begin
    (define lit-answers
      (list (use-lit lit-m)
            (lit-m lit)
            (lit-m 7)
            (let-syntax ((k (syntax-rules (priv-lit)
                              ((_ priv-lit) 'hit)
                              ((_ x) 'miss))))
              (list (feed k) (k priv-lit) (k 7)))))))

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
        (probe litguard) (probe litonly) (probe lituser) (probe litcar)
        (probe litrename)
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
;; tests, which read it from a generated macro and write a range of names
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

;; ─── A template's name used as data ─────────────────────────────────────────

;; The rows #887 added. An identifier a template writes where it is data — a
;; `case` datum, what a macro quotes or puts in a quasiquote, a
;; `cond-expand` feature — is the name the template wrote, whatever its
;; library means by it. `(probe data)` has a binding of its own for each
;; name its templates use so: the variables `data-var` and `data-dots`, the
;; keyword `data-kw` and `full-unicode`, a feature of all three
;; implementations. So the expansion relinks them, and until #887's fix one
;; that was data kept the spelling it was given: a list read
;; `(data-var.428 …)`, no datum matched and no feature was found.
;;
;; What the references answer differently from each other here, or cannot
;; stage, is a Rust test (`macro_definition_env.rs`'s
;; `a_templates_name_is_data_past_what_the_references_agree_on`).
(define-library (probe data)
  (export classify show-names quasi-names which-feature hand-name def-namers
          def-escaper)
  (import (scheme base))
  (begin
    (define data-var 'the-librarys)
    (define-syntax data-kw (syntax-rules () ((_ x) (list 'data-kw x))))
    (define full-unicode 'the-librarys)
    (define data-dots 'the-librarys)
    (define-syntax quote-it (syntax-rules () ((_ x) 'x)))
    (define-syntax quasi-it
      (syntax-rules () ((_ x y) `(x ,(+ 1 1) (y ,@(list 3)) #(y) . x))))
    (define-syntax classify
      (syntax-rules ()
        ((_ v)
         (case v
           ((data-var) 'variable)
           ((1 data-kw) 'keyword)
           (else 'neither)))))
    (define-syntax show-names
      (syntax-rules ()
        ((_) (quote-it (data-var (data-kw #(data-var)) . data-kw)))))
    (define-syntax quasi-names
      (syntax-rules () ((_) (quasi-it data-var data-kw))))
    ;; The clause is code: its `data-var` is the library's variable.
    (define-syntax which-feature
      (syntax-rules ()
        ((_)
         (cond-expand
           (data-var 'no-feature)
           (full-unicode (list 'the-feature data-var))
           (else 'neither)))))
    (define-syntax hand-name (syntax-rules () ((_ m) (m data-var))))
    (define-syntax def-namers
      (syntax-rules ()
        ((_ sort show feature)
         (begin
           (define-syntax sort
             (syntax-rules ()
               ((_ v)
                (case v
                  ((data-var) 'variable)
                  ((data-kw) 'keyword)
                  (else 'neither)))))
           (define-syntax show
             (syntax-rules () ((_ x) (quote-it (data-var x (data-kw))))))
           (define-syntax feature
             (syntax-rules ()
               ((_)
                (cond-expand
                  (full-unicode 'the-feature)
                  (else 'neither)))))))))
    ;; What it makes has `data-dots` for its ellipsis, and escapes it.
    (define-syntax def-escaper
      (syntax-rules ()
        ((_ name)
         (define-syntax name
           (syntax-rules data-dots ()
             ((_ x data-dots)
              (quote-it ((data-dots data-dots) x data-dots))))))))))

;; The same names, relinked in a library's body: by `(probe data)`'s macros
;; there, and by the ones its generator makes there.
(define-library (probe datauser)
  (export user-names use-show)
  (import (scheme base) (probe data))
  (begin
    (def-namers user-sort user-show user-feature)
    (define user-names
      (list (classify 'data-var) (user-sort 'data-kw) (user-show 1)
            (which-feature) (user-feature)))
    (define-syntax use-show (syntax-rules () ((_ x) (user-show x))))))

;; A macro that quasiquotes, made in a library that has a `quasiquote` of its
;; own and a binding of the datum's name.
(define-library (probe datagen)
  (export def-tagged)
  (import (scheme base))
  (begin
    (define-syntax def-tagged
      (syntax-rules ()
        ((_ name)
         (define-syntax name (syntax-rules () ((_ x) `(data-tag ,x)))))))))

(define-library (probe datamid)
  (export tagged)
  (import (except (scheme base) quasiquote) (probe datagen))
  (begin
    (define-syntax quasiquote (syntax-rules () ((_ x) 'datamids-own)))
    (define data-tag 'the-librarys)
    (def-tagged tagged)))

(import (scheme eval) (probe data) (probe datauser) (probe datamid))

(define (classify-later v) (classify v))

(test-equal "a case datum is the name its template wrote"
  '(variable keyword neither variable)
  (list (classify 'data-var) (classify 'data-kw) (classify 'other)
        (classify-later 'data-var)))

(test-equal "so is a name a macro quotes"
  '(data-var (data-kw #(data-var)) . data-kw)
  (show-names))

(test-equal "and one a macro puts in a quasiquote"
  '(data-var 2 (data-kw 3) #(data-kw) . data-var)
  (quasi-names))

(define-syntax name-of (syntax-rules () ((_ x) 'x)))

(test-equal "and one a macro of the program's is handed"
  '(data-var #t)
  (list (hand-name name-of)
        (eq? (hand-name name-of) (string->symbol "data-var"))))

(define (which-feature-later) (which-feature))

(test-equal "a feature is the one its template names, and its clause is code"
  '((the-feature the-librarys) (the-feature the-librarys))
  (list (which-feature) (which-feature-later)))

(def-namers made-sort made-show made-feature)
(define (made-later) (list (made-sort 'data-kw) (made-show 2) (made-feature)))

(test-equal "a generated macro writes the names its maker wrote"
  '(variable (data-var 1 (data-kw)) the-feature
    (keyword (data-var 2 (data-kw)) the-feature))
  (list (made-sort 'data-var) (made-show 1) (made-feature) (made-later)))

(def-escaper escaped)
(define (escaped-later) (escaped 3))

(test-equal "and escapes the ellipsis its maker named"
  '((data-dots 1 2) (data-dots 3))
  (list (escaped 1 2) (escaped-later)))

(test-equal "in another library's body, and through that library's macro"
  '((variable keyword (data-var 1 (data-kw)) (the-feature the-librarys)
     the-feature)
    (data-var 2 (data-kw)))
  (list user-names (use-show 2)))

;; From here on the program has bindings of the names too.
(define data-var 'the-programs)
(define-syntax data-kw (syntax-rules () ((_ . x) 'the-programs)))
(define data-tag 'the-programs)
(define (classify-after v) (classify v))

(test-equal "where the program has the names too"
  '(variable keyword (data-var 3 (data-kw)) data-var the-programs)
  (list (classify-after 'data-var) (made-sort 'data-kw) (made-show 3)
        (hand-name name-of) data-var))

(test-equal "data under a quasiquote generated where the name is another"
  '(data-tag 1)
  (tagged 1))

(test-equal "and in an environment of its own"
  '(variable data-var (the-feature the-librarys))
  (eval '(list (classify 'data-var) (car (show-names)) (which-feature))
        (environment '(scheme base) '(probe data))))

;; ─── A name inside a quote that a template writes (#1394) ───────────────────

;; Relinking left the names inside a quote or a quasiquote alone until #1394,
;; on the ground that they are data. That is not known when the expansion is
;; made. In a macro that the expansion makes, such a name can
;; be a pattern variable or the ellipsis; another macro can take it out of its
;; quote and use it as code; and a list that begins with the name `quote` need
;; not be a quote. `(probe quoted)` has variables `q-item` and `q-dots` of its
;; own. What each row answered before is in its comment.
(define-library (probe quoted)
  (export def-quoters def-escaping def-dotted def-outer quoted-names
          quoted-set! bind-quoting)
  (import (scheme base))
  (begin
    (define q-item 'the-librarys)
    (define q-dots 'the-librarys)
    ;; What it makes has `q-item` for a pattern variable, and the last one
    ;; `vector-map`, which `(probe quoteduser)` does not import.
    (define-syntax def-quoters
      (syntax-rules ()
        ((_ quoter quasi opener importer)
         (begin
           (define-syntax quoter
             (syntax-rules () ((_ q-item) '(got q-item #((q-item . q-item))))))
           (define-syntax quasi
             (syntax-rules ()
               ((_ q-item) `(got q-item ,(list q-item 'q-item) . q-item))))
           (define-syntax opener
             (syntax-rules () ((_ 'q-item) (list q-item))))
           (define-syntax importer
             (syntax-rules () ((_ vector-map) '(got vector-map))))))))
    ;; What these make has `q-dots` for its ellipsis.
    (define-syntax def-escaping
      (syntax-rules ()
        ((_ name)
         (define-syntax name
           (syntax-rules q-dots () ((_ x q-dots) '(q-dots q-dots)))))))
    (define-syntax def-dotted
      (syntax-rules ()
        ((_ name)
         (define-syntax name
           (syntax-rules q-dots () ((_ x q-dots) '(x q-dots end)))))))
    ;; The same, with a definition of the name beside it; and the macro that
    ;; its macro makes binds what the escaped ellipsis stands for, and has it
    ;; inside a quote that the use hands in.
    (define-syntax def-outer
      (syntax-rules ()
        ((_ outer)
         (begin
           (define q-dots 'the-expansions)
           (define-syntax outer
             (syntax-rules q-dots ()
               ((_ inner quo)
                (define-syntax inner
                  (syntax-rules ()
                    ((_ (q-dots q-dots)) (quo (seen (q-dots q-dots)))))))))))))
    ;; `(open m 'x arg ...)` is `(m x arg ...)`.
    (define-syntax open
      (syntax-rules (quote) ((_ m 'x . args) (m x . args))))
    (define-syntax bind (syntax-rules () ((_ x v body) (let ((x v)) body))))
    (define-syntax item?
      (syntax-rules (q-item) ((_ q-item) 'the-item) ((_ x) 'another)))
    (define-syntax quoted-names
      (syntax-rules ()
        ((_)
         (list (open begin 'q-item)
               (open item? 'q-item)
               (open bind 'q-item 1 (list q-item 'q-item))
               (let () (open define 'q-item 2) (list q-item 'q-item))
               (let () (define q-item 3) (open list 'q-item))))))
    (define-syntax quoted-set!
      (syntax-rules () ((_ v) (begin (open set! 'q-item v) q-item))))
    (define-syntax bind-quoting
      (syntax-rules () ((_ name) (let ((name q-item)) (list name)))))))

(define-library (probe quoteduser)
  (export user-quoted outer)
  (import (only (scheme base) define list quote) (probe quoted))
  (begin
    (def-quoters user-quoter user-quasi user-opener user-importer)
    (define user-quoted
      (list (user-quoter 1) (user-quasi 2) (user-opener '3)
            (user-importer 4)))
    (def-outer outer)))

;; A library whose `quote` is a macro of its own.
(define-library (probe ownquote)
  (export twice-item)
  (import (except (scheme base) quote))
  (begin
    (define-syntax quote (syntax-rules () ((_ x) (* 2 x))))
    (define q-item 21)
    (define-syntax twice-item (syntax-rules () ((_) 'q-item)))))

(import (probe quoted) (probe quoteduser) (probe ownquote))

(def-quoters made-quoter made-quasi made-opener made-importer)
(define (quoters-later) (list (made-quoter 4) (made-quasi 5) (made-opener '6)))

;; It was `(got q-item #((q-item . q-item)))`, `(got q-item (1 q-item) .
;; q-item)`, and an error for the last, whose body had the library's
;; variable for what its pattern named.
(test-equal "a generated macro's pattern variable is one inside a quote"
  '(((got 1 #((1 . 1))) (got 2 (2 2) . 2) (3))
    ((got 4 #((4 . 4))) (got 5 (5 5) . 5) (6)))
  (list (list (made-quoter 1) (made-quasi 2) (made-opener '3))
        (quoters-later)))

(test-equal "and in a library that imports little"
  '((got 1 #((1 . 1))) (got 2 (2 2) . 2) (3) (got 4))
  user-quoted)

;; It stayed the list `(q-dots q-dots)`.
(def-escaping escaping)

(test-equal "a generated macro escapes its ellipsis inside a quote"
  'q-dots
  (escaping 1 2))

;; The macro was refused when it was made: "Pattern variable x at level 1
;; used at level 0".
(test-equal "and repeats by it there"
  '(1 2 end)
  (eval '(let () (def-dotted dotted) (dotted 1 2))
        (environment '(scheme base) '(probe quoted))))

;; It was `(seen q-dots)` since #887, and right before that.
(outer inner quote)

(test-equal "and a macro it makes binds the escaped one"
  '(seen 1)
  (inner 1))

;; Each was the program's variable, or unbound where the program has none,
;; and no `(probe quoted)` binder or literal had the other mention.
(define (quoted-names-later) (quoted-names))

(test-equal "a name a macro takes out of its quote is the library's"
  '((the-librarys the-item (1 q-item) (2 q-item) (3))
    (the-librarys the-item (1 q-item) (2 q-item) (3)))
  (list (quoted-names) (quoted-names-later)))

;; It was unbound.
(test-equal "and what a library's own quote is given"
  42
  (twice-item))

;; The binding `(quote q-item)` was taken for a quote.
(test-equal "a program's variable can have the name quote or quasiquote"
  '((the-librarys) (the-librarys))
  (list (bind-quoting quote) (bind-quoting quasiquote)))

;; From here on the program has bindings of the names too.
(define q-item 'the-programs)
(define q-dots 'the-programs)

(test-equal "a name inside a quote, where the program has it too"
  '((the-librarys the-item (1 q-item) (2 q-item) (3))
    ((got 7 #((7 . 7))) (got 8 (8 8) . 8) (9)) q-dots)
  (list (quoted-names)
        (list (made-quoter 7) (made-quasi 8) (made-opener '9))
        (escaping 1)))

;; It assigned the program's variable.
(test-equal "and an assignment to it is the library's"
  '(set-by-a-template (set-by-a-template) the-programs)
  (let* ((set (quoted-set! 'set-by-a-template))
         (read (bind-quoting name)))
    (list set read q-item)))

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

;; Both ways round: a literal that is the first library's private name, and
;; one that is the third library's, handed the first library's mention.
(test-equal "and in a library that imports another binding of the name"
  '(matched other other (miss hit miss))
  lit-answers)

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

;; ─── A private name that a body defines (#1406) ─────────────────────────────

;; The template has the library's variable `bd-item` twice, once inside a body
;; that defines a variable of that name. Patina did not find a definition
;; inside a `cond-expand`, nor one by a macro that the body
;; defines, so the mention in the body and the definition were not made one, and
;; every use was an unbound variable. The third use takes the name out of a
;; quote; it was right until #1394, by accident.
(define-library (probe bodydef)
  (export in-cond-expand by-body-macro by-quote)
  (import (scheme base))
  (begin
    (define bd-item 'the-librarys)
    (define-syntax define-quoted
      (syntax-rules (quote) ((_ 'n v) (define n v))))
    (define-syntax in-cond-expand
      (syntax-rules ()
        ((_) (list (let () (cond-expand (r7rs (define bd-item 5))) bd-item)
                   bd-item))))
    (define-syntax by-body-macro
      (syntax-rules ()
        ((_) (list (let ()
                     (define-syntax def (syntax-rules () ((_ n) (define n 6))))
                     (def bd-item)
                     bd-item)
                   bd-item))))
    (define-syntax by-quote
      (syntax-rules ()
        ((_) (list (let ()
                     (cond-expand (r7rs (define-quoted 'bd-item 7)))
                     bd-item)
                   bd-item))))))

(import (probe bodydef))

(define (body-definitions)
  (list (in-cond-expand) (by-body-macro) (by-quote)))

(test-equal "a body's definition of a private name, in a cond-expand or by its macro"
  '((5 the-librarys) (6 the-librarys) (7 the-librarys))
  (body-definitions))

(define bd-item 'the-programs)

(test-equal "and where the program has the name too"
  '((5 the-librarys) (6 the-librarys) (7 the-librarys) the-programs)
  (append (list (in-cond-expand) (by-body-macro) (by-quote))
          (list bd-item)))

;; #1508: a template defines the private name outside of a body and as a
;; keyword in it. Both are the expansion's own, and in the body the name means
;; the keyword, whether the library's is a variable or a keyword.
(define-library (probe keywordbody)
  (import (scheme base))
  (export def-kb-item def-kb-word read-kb)
  (begin
    (define kb-item 'the-librarys)
    (define-syntax kb-word (syntax-rules () ((_) 'the-librarys)))
    (define-syntax read-kb (syntax-rules () ((_) (list kb-item (kb-word)))))
    (define-syntax def-kb-item
      (syntax-rules ()
        ((_ in out)
         (begin
           (define (kb-item) 'outside)
           (define (in)
             (define-syntax kb-item (syntax-rules () ((_) 'inside)))
             (kb-item))
           (define (out) (kb-item))))))
    (define-syntax def-kb-word
      (syntax-rules ()
        ((_ in out)
         (begin
           (define (kb-word) 'outside)
           (define (in)
             (define-syntax kb-word (syntax-rules () ((_) 'inside)))
             (kb-word))
           (define (out) (kb-word))))))))

(import (probe keywordbody))

(def-kb-item kb-in-1 kb-out-1)
(def-kb-word kb-in-2 kb-out-2)

(test-equal "a body's keyword of a private name hides the definition outside"
  '(inside outside inside outside (the-librarys the-librarys))
  (list (kb-in-1) (kb-out-1) (kb-in-2) (kb-out-2) (read-kb)))

(define kb-item 'the-programs)
(define-syntax kb-word (syntax-rules () ((_) 'the-programs)))
(def-kb-item kb-in-3 kb-out-3)
(def-kb-word kb-in-4 kb-out-4)

(test-equal "and past the program's variable and keyword of that name"
  '(inside outside inside outside (the-librarys the-librarys) the-programs the-programs)
  (list (kb-in-3) (kb-out-3) (kb-in-4) (kb-out-4) (read-kb) kb-item (kb-word)))

;; #1296: a template writes a `letrec-syntax`, and a literal in it has the
;; library's private name. That is the form's keyword where the form binds one
;; of the name. The keyword that the use names is another one, though it is
;; spelled so. The first `same` was `other`.
(define-library (probe keywordform)
  (import (scheme base))
  (export kf-binds-it kf-binds-the-given)
  (begin
    (define (kf-item) 'the-librarys)
    (define-syntax kf-binds-it
      (syntax-rules ()
        ((_)
         (letrec-syntax
             ((item? (syntax-rules (kf-item) ((_ kf-item) 'same) ((_ x) 'other)))
              (kf-item (syntax-rules () ((_) 'the-forms))))
           (list (item? kf-item) (item? item?) (kf-item))))))
    (define-syntax kf-binds-the-given
      (syntax-rules ()
        ((_ given)
         (letrec-syntax
             ((item? (syntax-rules (kf-item) ((_ kf-item) 'same) ((_ x) 'other)))
              (given (syntax-rules () ((_) 'the-forms))))
           (list (item? kf-item) (item? given) (kf-item) (given))))))))

(import (probe keywordform))

(define (keyword-forms) (list (kf-binds-it) (kf-binds-the-given kf-item)))

(test-equal "a letrec-syntax keyword of a private name is what a literal beside it means"
  '((same other the-forms) (same other the-librarys the-forms))
  (keyword-forms))

;; #889: a template defines a variable in a body, and its library has a macro of
;; that name. The variable was not found, so the call was a use of the macro,
;; `(the-librarys 1)`, and the other reference was refused as a macro used as a
;; value. `bodies.scm` has the rows that need no library.
(define-library (probe bodyvariable)
  (import (scheme base))
  (export bv-call bv-read bv-below bv-own)
  (begin
    (define-syntax bv-item (syntax-rules () ((_ x) (list 'the-librarys x))))
    (define-syntax bv-own (syntax-rules () ((_ x) (bv-item x))))
    (define-syntax bv-call
      (syntax-rules ()
        ((_ v) (begin (define (bv-item x) (list 'the-bodys x))
                      (define v (bv-item 1))))))
    (define-syntax bv-read
      (syntax-rules ()
        ((_ v) (begin (define bv-item 'the-bodys) (define v bv-item)))))
    (define-syntax bv-below
      (syntax-rules ()
        ((_ v) (begin (define (v x) (bv-item x))
                      (define-syntax bv-item
                        (syntax-rules () ((_ x) (list 'the-bodys x))))))))))

(import (probe bodyvariable))

(define (body-variables)
  (define before (bv-own 0))
  (bv-call called)
  (bv-read read)
  (list before called read (bv-own 2)))

(test-equal "a body's variable of a private name is the expansion's own"
  '((the-librarys 0) (the-bodys 1) the-bodys (the-librarys 2))
  (body-variables))

(define (bv-item x) (list 'the-programs x))

(test-equal "and a keyword, which the expansion defines below its use"
  '((the-bodys 1) (the-librarys 2) (the-programs 3))
  (let () (bv-below use) (list (use 1) (bv-own 2) (bv-item 3))))

;; ─── A keyword that an expansion defines at top level (#1448) ───────────────

;; A template that defines a keyword under a name of its own defines one for
;; each use, in its library as in a program. Until 2026-12-29 the keyword was
;; bound by its plain name, and the last use won. `introduced-keywords.scm` has
;; the rows that need no library.

;; #874's shape. The library has no other binding of `kt-helper`.
(define-library (probe keywordtop)
  (import (scheme base))
  (export kt-define kt-one kt-two)
  (begin
    (define-syntax kt-define
      (syntax-rules ()
        ((_ name tag)
         (begin
           (define-syntax kt-helper (syntax-rules () ((_ x) (list 'tag x))))
           (define-syntax name (syntax-rules () ((_ x) (kt-helper x))))))))
    (kt-define kt-one one)
    (kt-define kt-two two)))

(import (probe keywordtop))

(kt-define kt-three three)
(define (kt-helper x) (list 'the-programs x))
(kt-define kt-four four)

(test-equal "each use of a definer has a keyword of its own, in a library and out of it"
  '((one 1) (two 2) (three 3) (four 4) (the-programs 5))
  (list (kt-one 1) (kt-two 2) (kt-three 3) (kt-four 4) (kt-helper 5)))

;; This library has a keyword of the name, and so has one that uses its macros.
(define-library (probe keywordtop own)
  (import (scheme base))
  (export ko-define ko-one ko-own)
  (begin
    (define-syntax ko-helper (syntax-rules () ((_ x) (list 'the-librarys x))))
    (define-syntax ko-own (syntax-rules () ((_ x) (ko-helper x))))
    (define-syntax ko-define
      (syntax-rules ()
        ((_ name tag)
         (begin
           (define-syntax ko-helper (syntax-rules () ((_ x) (list 'tag x))))
           (define-syntax name (syntax-rules () ((_ x) (ko-helper x))))))))
    (ko-define ko-one one)))

(define-library (probe keywordtop user)
  (import (scheme base) (probe keywordtop own))
  (export ku-all ku-procedure)
  (begin
    (define-syntax ko-helper (syntax-rules () ((_ x) (list 'the-users x))))
    (ko-define ku-two two)
    (define-syntax ku-all
      (syntax-rules () ((_ x) (list (ko-one x) (ku-two x) (ko-own x) (ko-helper x)))))
    (define (ku-procedure x) (ku-all x))))

(import (probe keywordtop own) (probe keywordtop user))

(define-syntax ko-helper (syntax-rules () ((_ x) (list 'the-programs x))))

(test-equal "and the libraries' and the program's own keywords of the name stay"
  '(((one 1) (two 1) (the-librarys 1) (the-users 1))
    ((one 2) (two 2) (the-librarys 2) (the-users 2))
    ((one 3) (the-librarys 3) (the-programs 3)))
  (list (ku-all 1) (ku-procedure 2) (list (ko-one 3) (ko-own 3) (ko-helper 3))))

;; The first library's template defines a keyword named `when`, which the
;; program imports as it does. The second has a macro of a third library define
;; one, under a name that only the program has.
(define-library (probe keywordtop when)
  (import (scheme base))
  (export kw-define)
  (begin
    (define-syntax kw-define
      (syntax-rules ()
        ((_ name)
         (begin
           (define-syntax when (syntax-rules () ((_ x) (list 'hidden x))))
           (define-syntax name (syntax-rules () ((_ x) (when x))))))))))

(define-library (probe keywordtop constants)
  (import (scheme base))
  (export kc-constant)
  (begin
    (define-syntax kc-constant
      (syntax-rules () ((_ name value) (define-syntax name (syntax-rules () ((_) value))))))))

(define-library (probe keywordtop through)
  (import (scheme base) (probe keywordtop constants))
  (export kc-define)
  (begin
    (define-syntax kc-define
      (syntax-rules ()
        ((_ name value)
         (begin
           (kc-constant kc-name value)
           (define-syntax name (syntax-rules () ((_) (kc-name))))))))))

(import (probe keywordtop when) (probe keywordtop through))

(define (kc-name) 'the-programs)
(kw-define kw-one)
(kc-define kc-one 1)
(kc-define kc-two 2)

(test-equal "nor does a library's macro take a name that the program imports or defines"
  '((hidden 1) 2 (1 2 the-programs))
  (list (kw-one 1) (when #t 2) (list (kc-one) (kc-two) (kc-name))))

;; The name as a literal. The literal is in the library that made it, and in
;; the program the name comes out of a macro, relinked to the same definition,
;; so the two are spelled otherwise. The answers were all `yes` before for a
;; keyword, and all `no` for a variable.
(define-library (probe keywordtop literals)
  (import (scheme base))
  (export kl-test kl-ask kl-test-2 kl-ask-2 kl-with kl-test-variable kl-ask-variable)
  (begin
    (define-syntax kl-define
      (syntax-rules ()
        ((_ test ask)
         (begin
           (define-syntax kl-name (syntax-rules () ((_ x) x)))
           (define-syntax test (syntax-rules (kl-name) ((_ kl-name) 'yes) ((_ x) 'no)))
           (define-syntax ask (syntax-rules () ((_ m) (m kl-name))))))))
    (kl-define kl-test kl-ask)
    (kl-define kl-test-2 kl-ask-2)
    (define-syntax kl-with
      (syntax-rules () ((_ x) (list (kl-ask kl-test) (kl-ask-2 kl-test) (kl-test x)))))
    (define-syntax kl-define-variable
      (syntax-rules ()
        ((_ test ask)
         (begin
           (define kl-name 5)
           (define-syntax test (syntax-rules (kl-name) ((_ kl-name) 'yes) ((_ x) 'no)))
           (define-syntax ask (syntax-rules () ((_ m) (m kl-name))))))))
    (kl-define-variable kl-test-variable kl-ask-variable)))

(import (probe keywordtop literals))

(test-equal "a literal is the name that its own expansion defines, and no other of the name"
  '((yes no no) (no yes no) (yes no no))
  (list (list (kl-ask kl-test) (kl-ask kl-test-2) (kl-ask kl-test-variable))
        (list (kl-ask-2 kl-test) (kl-ask-2 kl-test-2) (kl-ask-2 kl-test-variable))
        (kl-with kl-name)))
(test-equal "and a variable's name is held so too" '(yes no no no)
  (list (kl-ask-variable kl-test-variable) (kl-ask-variable kl-test)
        (kl-test-variable kl-name) (kl-test-variable 5)))

;; The definer's library has the name too, and another library runs the definer.
;; The literal in that library then has what the name was relinked to beside the
;; definition that its scopes select, and the definition is what it means. Every
;; answer was `no` before.
(define-library (probe keywordtop named)
  (import (scheme base))
  (export kn-define kn-define-variable kn-own)
  (begin
    (define (kn-name) 'the-librarys)
    (define-syntax kn-own (syntax-rules () ((_ m) (m kn-name))))
    (define-syntax kn-define
      (syntax-rules ()
        ((_ test ask)
         (begin
           (define-syntax kn-name (syntax-rules () ((_ x) x)))
           (define-syntax test (syntax-rules (kn-name) ((_ kn-name) 'yes) ((_ x) 'no)))
           (define-syntax ask (syntax-rules () ((_ m) (m kn-name))))))))
    (define-syntax kn-define-variable
      (syntax-rules ()
        ((_ test ask)
         (begin
           (define kn-name 5)
           (define-syntax test (syntax-rules (kn-name) ((_ kn-name) 'yes) ((_ x) 'no)))
           (define-syntax ask (syntax-rules () ((_ m) (m kn-name))))))))))

(define-library (probe keywordtop named user)
  (import (scheme base) (probe keywordtop named))
  (export kn-test kn-ask kn-test-variable kn-ask-variable)
  (begin
    (kn-define kn-test kn-ask)
    (kn-define-variable kn-test-variable kn-ask-variable)))

(import (probe keywordtop named) (probe keywordtop named user))

(test-equal "and where the definer's library has the name, and another runs the definer"
  '((yes no no) (no yes no) no)
  (list (list (kn-ask kn-test) (kn-ask-variable kn-test) (kn-own kn-test))
        (list (kn-ask kn-test-variable) (kn-ask-variable kn-test-variable)
              (kn-own kn-test-variable))
        (kn-test kn-name)))

;; A variable that the expansion defines after the keyword takes its place, for
;; the library's importers too. On the VM this was right before for the
;; library's use of the definer, and refused for the program's.
(define-library (probe keywordtop variable)
  (import (scheme base))
  (export kv-define kv-get kv-put)
  (begin
    (define-syntax kv-define
      (syntax-rules ()
        ((_ get put)
         (begin
           (define-syntax kv-name (syntax-rules () ((_) 'keyword)))
           (define kv-name 'variable)
           (define-syntax get (syntax-rules () ((_) kv-name)))
           (define-syntax put (syntax-rules () ((_ x) (set! kv-name x))))))))
    (kv-define kv-get kv-put)))

(import (probe keywordtop variable))

(kv-define kv-get-2 kv-put-2)
(kv-put 1)

(test-equal "a variable of the name, defined after the keyword, is what the name means"
  '(1 variable) (list (kv-get) (kv-get-2)))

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
