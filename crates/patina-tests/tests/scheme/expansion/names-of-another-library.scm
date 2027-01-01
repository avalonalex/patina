;; A name that a library's macro writes is looked up in that library: it means
;; what the library binds it to, and nothing where the library does not bind it
;; (R7RS 4.3.2, 5.6). What the program, or a library that uses the macro, has
;; under the spelling is another binding.
;;
;; Two issues, one rule:
;;
;; - #1598: a name that the library does **not** bind was looked up where the
;;   macro was used, read and assigned.
;; - #1604: in a macro that a library's macro **made** in the program, a name
;;   that the library does bind followed the program's later definition of it.
;;
;; `relinked-names.scm` has the rows on names that the library and the program
;; both bind when the macro is used, and `imported-names-in-templates.scm` those
;; on a definition that comes after a use of a library's own macro.
;;
;; **Thirteen of the first twenty-one rows failed before**, on both backends, with
;; the answer that each comment gives. The other eight are controls, and say so:
;; what was right and has to stay so.
;;
;; **#1621 added five rows**, those under "Literals": a literal means its binding
;; too, so a name that one side binds is not the other's. Four failed before it,
;; on both backends. chibi, run as below, answers all five as asserted. Gauche
;; matches a name that is bound on one side only, and is registered for the two
;; rows on that. **#1623 added two**, on `...` and `_`, which failed before it
;; and are skipped on Gauche.
;;
;; ── The other systems ───────────────────────────────────────────────────────
;;
;; Gauche 0.9.15 runs the file and answers every row but two as asserted. chibi 0.12
;; does not take `define-library` in a script (`template-references.scm` has the
;; measurement) and is registered `*` / `incomplete` in `DIVERGENCES.tsv`. With
;; the libraries as `.sld` files and the rest of this file as the program it
;; answers every row as asserted too, measured 2026-12-31.

(define-library (probe nobodys)
  (import (scheme base))
  (export read-it read-it-proc set-it! call-it use-it read-late quote-it size)
  (begin
    ;; This library binds neither `late` nor any `nobodys`.
    (define-syntax read-it (syntax-rules () ((_) nobodys)))
    (define (read-it-proc) nobodys)
    (define-syntax set-it! (syntax-rules () ((_ v) (set! nobodys-target v))))
    (define-syntax call-it (syntax-rules () ((_ x) (nobodys-procedure x))))
    (define-syntax use-it (syntax-rules () ((_ x) (nobodys-keyword x))))
    (define-syntax read-late (syntax-rules () ((_) late)))
    (define-syntax size (syntax-rules () ((_ v) (vector-length v))))
    (define-syntax quote-it
      (syntax-rules ()
        ((_) (list 'nobodys `(nobodys ,(+ 1 1)) (case 'nobodys ((nobodys) 1) (else 2))))))))

(define-library (probe nobodys maker)
  (import (scheme base))
  (export make-reader make-maker make-reader-of define-both define-own def-x read-x)
  (begin
    (define-syntax make-reader
      (syntax-rules () ((_ name) (define-syntax name (syntax-rules () ((_) nobodys))))))
    (define-syntax make-maker
      (syntax-rules ()
        ((_ name)
         (define-syntax name
           (syntax-rules ()
             ((_ made) (define-syntax made (syntax-rules () ((_) nobodys)))))))))
    (define-syntax make-reader-of
      (syntax-rules () ((_ name x) (define-syntax name (syntax-rules () ((_) x))))))
    ;; The expansion defines `further-down` itself, below its uses.
    (define-syntax define-both
      (syntax-rules ()
        ((_ proc mac)
         (begin
           (define (proc) further-down)
           (define-syntax mac (syntax-rules () ((_) further-down)))
           (define further-down 'the-expansions)))))
    ;; The expansion defines `square` itself, which this library binds too.
    (define-syntax define-own
      (syntax-rules ()
        ((_ mac proc)
         (begin
           (define (square) 'the-expansions)
           (define-syntax mac (syntax-rules () ((_) (square))))
           (define (proc) (mac))))))
    (define-syntax def-x (syntax-rules () ((_) (define one-expansions-x 1))))
    (define-syntax read-x (syntax-rules () ((_) one-expansions-x)))))

;; Binds `nobodys` itself, and runs the maker.
(define-library (probe nobodys user)
  (import (scheme base) (probe nobodys) (probe nobodys maker))
  (export made-there made-there-proc read-it-there)
  (begin
    (define nobodys 'the-users)
    (make-reader made-there)
    (define (made-there-proc) (made-there))
    (define (read-it-there) (read-it))))

;; Has no `if`, no `vector-length` and no `apply`.
(define-library (probe no-if)
  (import (only (scheme base) define-syntax syntax-rules))
  (export choose size spread make-spread)
  (begin
    (define-syntax spread (syntax-rules () ((_ f x) (apply f x))))
    (define-syntax make-spread
      (syntax-rules ()
        ((_ name) (define-syntax name (syntax-rules () ((_ f x) (apply f x)))))))
    (define-syntax choose (syntax-rules () ((_ a b c) (if a b c))))
    (define-syntax size (syntax-rules () ((_ v) (vector-length v))))))

(define-library (probe names)
  (import (scheme base))
  (export nobodys)
  (begin (define nobodys 'of-names)))

;; #1604: everything that the made macros name is bound here.
(define-library (probe bound maker)
  (import (scheme base))
  (export make-asker make-setter tick! ticks)
  (begin
    (define here 'the-librarys)
    (define count 0)
    (define (ticks) count)
    (define-syntax tick! (syntax-rules () ((_) (set! count (+ count 1)))))
    (define-syntax make-asker
      (syntax-rules ()
        ((_ name)
         (define-syntax name
           (syntax-rules ()
             ((_ v) (list here count (vector-length v) (if #t 'then 'else))))))))
    (define-syntax make-setter
      (syntax-rules ()
        ((_ name) (define-syntax name (syntax-rules () ((_) (set! count (abs -9))))))))))

;; Runs the maker, and then defines one of the names.
(define-library (probe bound user)
  (import (except (scheme base) vector-length) (probe bound maker))
  (export asker-there ask-there)
  (begin
    (make-asker asker-there)
    (define (vector-length v) 'the-users)
    (define (ask-there) (asker-there (vector 1 2)))))

(import (scheme base) (scheme eval) (srfi 64)
        (probe nobodys) (probe nobodys maker) (probe nobodys user)
        (probe bound maker) (probe bound user)
        (rename (probe no-if) (size size-without)))

(test-begin "names-of-another-library")

(define-syntax or-unbound
  (syntax-rules () ((_ e) (guard (condition (#t 'unbound)) e))))

;; ─── A name that the library does not bind (#1598) ──────────────────────────

(define (before-its-definition) (or-unbound (read-late)))
(define late 'the-programs)
(define nobodys 'the-programs)
(define nobodys-target 'the-programs)
(define (nobodys-procedure x) (list 'the-programs x))
(define-syntax nobodys-keyword (syntax-rules () ((_ x) (list 'the-programs x))))

;; Was `(the-programs unbound)`: the library's own procedure was right before.
(test-equal "a name that the library does not bind is not the program's"
  '(unbound unbound)
  (list (or-unbound (read-it)) (or-unbound (read-it-proc))))

;; Was `(done changed)`.
(test-equal "and an assignment to it leaves the program's variable alone"
  '(unbound the-programs)
  (let ((answer (or-unbound (begin (set-it! 'changed) 'done))))
    (list answer nobodys-target)))

;; Was `the-programs`.
(test-equal "nor is it what the program defines after the use"
  'unbound
  (before-its-definition))

;; Was `((the-programs 1) (the-programs 2))`.
(test-equal "nor the program's procedure, nor its keyword"
  '(unbound unbound)
  (list (or-unbound (call-it 1)) (or-unbound (use-it 2))))

;; Was `(the-programs the-programs)`: the program's, and never the local one.
(test-equal "nor a local variable around the use"
  '(unbound unbound)
  (list (or-unbound (let ((nobodys 1)) (read-it)))
        (or-unbound (let () (define nobodys 2) (read-it)))))

;; A control: a name is data wherever a template quotes it.
(test-equal "as data it is the name all the same"
  '(nobodys (nobodys 2) 1)
  (quote-it))

;; Was `then`: a keyword is a name like any other.
(test-equal "a library without `if` has none in its templates"
  'unbound
  (or-unbound (choose #t 'then 'else)))

;; Was `(2 2 2)`: two libraries write one name in one form, and one binds it.
(test-equal "though the program and another library have it"
  '(unbound 2 unbound)
  (let ((v (vector 1 2)))
    (list (or-unbound (size-without v)) (size v) (or-unbound (size-without v)))))

;; Was `(3 3)`: a call of `apply` has a way of its own through the desugarer.
(make-spread made-spread)

(test-equal "nor is a call of `apply`"
  '(unbound unbound)
  (list (or-unbound (spread + '(1 2))) (or-unbound (made-spread + '(1 2)))))

;; Was `of-names`.
(test-equal "nor is it a name that `environment` imports beside the macro"
  'unbound
  (or-unbound (eval '(read-it) (environment '(scheme base) '(probe nobodys) '(probe names)))))

;; ─── And in what a macro of the library makes ───────────────────────────────

(make-reader made)
(make-maker made-maker)
(made-maker made-twice)

;; Was `(the-programs the-programs)`.
(test-equal "a macro that the library's macro made says the same"
  '(unbound unbound)
  (list (or-unbound (made)) (or-unbound (made-twice))))

;; Was `(the-users the-users the-users)`.
(test-equal "and one that it made in a library which binds the name"
  '(unbound unbound unbound)
  (list (or-unbound (made-there)) (or-unbound (made-there-proc)) (or-unbound (read-it-there))))

;; A control: what is handed in was written by the one who hands it in.
(make-reader-of made-of nobodys)
(define-syntax own-maker (syntax-rules () ((_ name) (make-reader-of name nobodys))))
(own-maker made-of-again)

(test-equal "a name that the program hands in is the program's"
  '(the-programs the-programs)
  (list (made-of) (made-of-again)))

;; A control: the definition is in no environment yet when its uses are read.
(define further-down 'the-programs)
(define-both read-further-down read-further-down-again)

(test-equal "a definition that the expansion makes further down is found"
  '(the-expansions the-expansions the-programs)
  (list (read-further-down) (read-further-down-again) further-down))

;; A control: such a definition comes before the library's binding of the name,
;; also in the procedure that stands in the same expansion, and also where the
;; program has the name for that procedure (a first version of the repair took
;; the library's `square` there) or for one of its own.
(define-own own own-proc)
(define-own own-again square)
(define own-square square)
(define (square) 'the-programs)
(define-own own-third own-third-proc)

(test-equal "a definition of the expansion comes before the library's binding"
  '(the-expansions the-expansions the-expansions the-expansions the-expansions the-expansions
    the-programs)
  (list (own) (own-proc) (own-again) (own-square) (own-third) (own-third-proc) (square)))

;; A control: what an expansion defines under a name of its own is not there for
;; another expansion.
(def-x)

(test-equal "a definition that another expansion made is not"
  'unbound
  (or-unbound (read-x)))

;; A control: a macro of the program's own finds what the program defines later.
(define-syntax read-later (syntax-rules () ((_) later)))
(define (call-read-later) (read-later))
(define later 'the-programs)

(test-equal "a macro of the program's own finds a later definition"
  'the-programs
  (call-read-later))

;; ─── Literals (#1621) ───────────────────────────────────────────────────────

(define-library (probe literal)
  (import (scheme base))
  (export times make-times held held?)
  (begin
    ;; This library binds no `by`.
    (define-syntax times (syntax-rules (by) ((_ a by b) (* a b)) ((_ . x) 'no)))
    (define-syntax make-times
      (syntax-rules ()
        ((_ name) (define-syntax name (syntax-rules (by) ((_ a by b) (* a b)) ((_ . x) 'no))))))
    (define held 1)
    (define-syntax held? (syntax-rules (held) ((_ held) 'yes) ((_ x) 'no)))))

(define-library (probe literal user)
  (import (scheme base) (probe literal))
  (export eight)
  (begin (define-syntax eight (syntax-rules () ((_) (times 2 by 4))))))

(define-library (probe no else)
  (import (only (scheme base) define cond))
  (export second-clause)
  (begin (define (second-clause) (cond (#f 1) (else 2)))))

(import (probe literal) (probe literal user) (probe no else))
(define held-before (held? held))
(define by 1)
(define held 1)
(make-times made-times)

;; Was 8: a name bound on one side matched.
(test-equal "a literal that its library does not bind is not the program's variable"
  'no
  (times 2 by 4))

;; Was 8.
(test-equal "nor is the literal of a macro that the library's macro makes"
  'no
  (made-times 2 by 4))

;; A control: neither library binds `by`, so they mean one by it.
(test-equal "two libraries that do not bind a name mean one by it"
  8
  (eight))

;; Was `(yes yes no)`: two variables matched as long as they held one value.
(test-equal "two variables that hold one value are two"
  '(yes no no)
  (let ((same (held? held)))
    (set! held 2)
    (list held-before same (held? held))))

;; Was 2: `cond` took the name for its own.
(test-equal "a library that does not import `else` has none"
  'unbound
  (or-unbound (second-clause)))

;; `...` and `_` are names like these (#1623): in a library that imports neither
;; they are pattern variables. Both were refused before, as a template that
;; repeats nothing and as a `_` in an expression. Gauche refuses both, while it
;; compiles the library, so it gets two procedures there.
(define-library (probe no ellipsis)
  (export turned the-argument)
  (cond-expand
    (gauche
     (import (scheme base))
     (begin (define (turned . x) 'none) (define (the-argument x) 'none)))
    (else
     (import (only (scheme base) define-syntax syntax-rules list))
     (begin
       (define-syntax turned (syntax-rules () ((m x ...) (list ... x))))
       (define-syntax the-argument (syntax-rules () ((m _) (list _))))))))
(import (probe no ellipsis))

(cond-expand (gauche (test-skip 2)) (else))
(test-equal "a library that does not import `...` has no ellipsis" '(7 1)
  (turned 1 7))
(test-equal "nor a wildcard, without `_`" '(7)
  (the-argument 7))

;; ─── A name that the library binds, in a macro made in the program (#1604) ──
;;
;; Last in the file: the program defines `vector-length` and `if`.

(make-asker asker)
(make-setter set-count!)
(define (asked-before) (asker (vector 1 2)))
(define here 'the-programs)
(define count 'the-programs)
(define (vector-length v) 'the-programs)
(define (abs n) 'the-programs)
(define-syntax if (syntax-rules () ((_ a b c) 'the-programs)))
(define (asked-after) (asker (vector 1 2)))
(make-asker asker-made-after)
(tick!)

;; A control: what was expanded before the definitions was right.
(test-equal "a made macro keeps the library's names past the program's definitions"
  '(the-librarys 1 2 then)
  (asked-before))

;; Was `(the-librarys 1 the-programs the-programs)` for the first: right for the
;; two names that the library alone binds, and not for the two that both import.
(test-equal "and where it is used after them, or made after them"
  '((the-librarys 1 2 then) (the-librarys 1 2 then))
  (list (asked-after) (asker-made-after (vector 1 2))))

;; A control: the library's names in another library, which defines one of them
;; after making the macro.
(test-equal "and in a library that defines the name after making the macro"
  '((the-librarys 1 2 then) (the-librarys 1 2 then))
  (list (ask-there) (asker-there (vector 1 2))))

;; Was `(the-programs the-programs)`: the library's variable was assigned, from
;; the program's procedure.
(set-count!)

(test-equal "and assigns the library's variable, from the library's procedure"
  '(9 the-programs)
  (list (ticks) count))

(test-end)
