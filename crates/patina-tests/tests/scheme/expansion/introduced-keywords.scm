;; A keyword that a macro's expansion defines at top level, under a name that
;; the macro's template writes (#1448).
;;
;; R7RS §4.3.2 renames a binding that a template inserts, so the keyword is
;; private to that use of the macro. The program does not reach it by its name,
;; a second use has a second one, and a macro that the same expansion defines
;; reaches its own. Variables have been held so since #427, and keywords in a
;; body since #269 (`introduced-definitions.scm` has both). A keyword at top
;; level was bound by its plain name until 2026-12-29: the last use won, and
;; what the program or an import had under that name was lost.
;;
;; The rows were written before the repair and failed then on both backends,
;; except those that say otherwise. What it does in a library, and for the
;; programs that import from one, is in `relinked-names.scm`.
;;
;; Rows that share a name do so on purpose: that they do not meet is the claim.
;;
;; ── Measured 2026-12-29 (chibi 0.12, Gauche 0.9.15) ─────────────────────────
;;
;;   patina VM / tree-walker   27 pass
;;   chibi                     25 pass, 2 fail: a use after the program has a
;;                             macro of the name takes that macro's place
;;   Gauche                    27 pass
;;
;; Both differences are recorded in DIVERGENCES.tsv.

(import (scheme base) (scheme eval) (scheme repl) (srfi 64))

(test-begin "introduced-keywords")

;; ── Private to its use ──────────────────────────────────────────────────────

(define-syntax define-tagger
  (syntax-rules ()
    ((_ name tag)
     (begin
       (define-syntax helper (syntax-rules () ((_ x) (list 'tag x))))
       (define-syntax name (syntax-rules () ((_ x) (helper x))))))))
(define-tagger tag-one one)
(define-tagger tag-two two)

(test-equal "two uses of one macro keep two keywords" '((one 1) (two 2))
  (list (tag-one 1) (tag-two 2)))

(test-error "and the program reaches neither by its name" #t (helper 5))

(define (helper x) (list 'mine x))
(define-tagger tag-three three)

(test-equal "a procedure of the program's that has the name stays"
  '((one 1) (two 2) (three 3) (mine 4))
  (list (tag-one 1) (tag-two 2) (tag-three 3) (helper 4)))

(define-syntax helper (syntax-rules () ((_ x) (list 'my-macro x))))
(test-equal "so does a macro of the program's, defined after a use"
  '((one 1) (three 3) (my-macro 4))
  (list (tag-one 1) (tag-three 3) (helper 4)))

(define-tagger tag-four four)
(test-equal "and one defined before it" '((four 1) (my-macro 2))
  (list (tag-four 1) (helper 2)))

;; This nested without end: the macro that the use names called itself.
(define-syntax define-own-name
  (syntax-rules ()
    ((_ name)
     (begin
       (define-syntax own-name (syntax-rules () ((_ x) (list 'inner x))))
       (define-syntax name (syntax-rules () ((_ x) (list 'outer (own-name x)))))))))
(define-own-name own-name)

(test-equal "the use can give the macro the keyword's own name" '(outer (inner 1))
  (own-name 1))

(define-syntax define-both-helpers
  (syntax-rules ()
    ((_ value given)
     (begin
       (define-syntax given (syntax-rules () ((_ x) (list 'theirs x))))
       (define-syntax beside-given (syntax-rules () ((_ x) (list 'own x))))
       (define value (list (given 1) (beside-given 2)))))))
(define-both-helpers with-both beside-given)

(test-equal "or name a second keyword so" '(((theirs 1) (own 2)) (theirs 3))
  (list with-both (beside-given 3)))

;; #874's program.
(define-syntax define-listers
  (syntax-rules ()
    ((_ name first)
     (begin
       (define-syntax lister (syntax-rules () ((_ x) (list first x))))
       (define-syntax name (syntax-rules () ((_ x) (lister x))))))))
(define-listers list-with-1 1)
(define-listers list-with-2 2)

(test-equal "so a macro that defines a macro over a helper works for each use" '((1 a) (2 b))
  (list (list-with-1 'a) (list-with-2 'b)))

;; ── What the program imports ────────────────────────────────────────────────

(define-syntax define-over-when
  (syntax-rules ()
    ((_ name)
     (begin
       (define-syntax when (syntax-rules () ((_ x) (list 'mine x))))
       (define-syntax name (syntax-rules () ((_ x) (when x))))))))
(define-over-when via-when)

(test-equal "an imported macro of the name stays" '((mine 1) 2)
  (list (via-when 1) (when #t 2)))

(define-syntax define-over-core
  (syntax-rules ()
    ((_ with-if with-define with-quote with-set)
     (begin
       (define-syntax with-if (syntax-rules () ((_ x) (if x 1 2))))
       (define-syntax with-define (syntax-rules () ((_ x) (define x 3))))
       (define-syntax with-quote (syntax-rules () ((_ x) (quote x))))
       (define-syntax with-set (syntax-rules () ((_ x) (set! x 4))))
       (define-syntax if (syntax-rules () ((_ x y z) (list "if" x y z))))
       (define-syntax quote (syntax-rules () ((_ x) (list "quote" x))))
       (define-syntax set! (syntax-rules () ((_ x y) (list "set!" x y))))
       (define-syntax define (syntax-rules () ((_ x y) (list "define" y))))))))
(define-over-core with-if with-define with-quote with-set)
(define after-core 'defined)

(test-equal "and so do the forms of the language"
  '((("if" #f 1 2) ("define" 3) ("quote" 5) ("set!" 6 4)) (2 quoted defined))
  (list (list (with-if #f) (with-define unused) (with-quote 5) (with-set 6))
        (list (if #f 1 2) 'quoted after-core)))

(define-syntax define-over-define-syntax
  (syntax-rules ()
    ((_ name)
     (begin
       (define-syntax name (syntax-rules () ((_ x) (define-syntax x 1))))
       (define-syntax define-syntax (syntax-rules () ((_ x y) (list 'mine y))))))))
(define-over-define-syntax with-define-syntax)
(define-syntax still-defines (syntax-rules () ((_) 'defined)))

(test-equal "define-syntax itself among them" '((mine 1) defined)
  (list (with-define-syntax unused) (still-defines)))

(define-syntax define-over-car
  (syntax-rules ()
    ((_ name)
     (begin
       (define-syntax car (syntax-rules () ((_ x) (list 'mine x))))
       (define-syntax name (syntax-rules () ((_ x) (car x))))))))
(define (first-of x) (car x))
(define-over-car via-car)

(test-equal "a procedure too, as a value and where it is called" '((mine 1) 2 3 (4 5))
  (list (via-car 1) (car '(2)) (first-of '(3)) (map car '((4) (5)))))

;; ── What of the expansion reaches it ────────────────────────────────────────

(define-syntax define-counted
  (syntax-rules ()
    ((_ name tag)
     (begin
       (define-syntax each
         (syntax-rules () ((_) '(tag)) ((_ x . rest) (cons x (each . rest)))))
       (define-syntax even-many
         (syntax-rules () ((_) '(even tag)) ((_ x . rest) (odd-many . rest))))
       (define-syntax odd-many
         (syntax-rules () ((_) '(odd tag)) ((_ x . rest) (even-many . rest))))
       (define-syntax name
         (syntax-rules () ((_ . xs) (list (each . xs) (even-many . xs)))))))))
(define-counted count-one one)
(define-counted count-two two)

(test-equal "a keyword that uses itself, and two that use each other"
  '(((1 2 3 one) (odd one)) ((4 5 two) (even two)))
  (list (count-one 1 2 3) (count-two 4 5)))

(define-syntax call-with-9 (syntax-rules () ((_ m) (m 9))))
(define-syntax define-handed-on
  (syntax-rules ()
    ((_ value name tag)
     (begin
       (define-syntax handed (syntax-rules () ((_ x) (list 'tag x))))
       (define value (call-with-9 handed))
       (define-syntax name (syntax-rules () ((_ m) (m handed))))))))
(define-handed-on value-one hand-one one)
(define-handed-on value-two hand-two two)

(test-equal "a macro from elsewhere that it is handed to" '((one 9) (two 9) (one 9) (two 9))
  (list value-one value-two (hand-one call-with-9) (hand-two call-with-9)))

(define-syntax define-table
  (syntax-rules ()
    ((_ name (key value) ...)
     (begin
       (define-syntax look-up
         (syntax-rules (key ...) ((_ key) value) ... ((_ other) 'none)))
       (define-syntax name (syntax-rules () ((_ x) (look-up x))))))))
(define-table colours (red 1) (blue 2))
(define-table fruits (red 3) (green 4))

(test-equal "each with the rules that its use gave it" '((1 2 none) (3 none 4))
  (list (list (colours red) (colours blue) (colours green))
        (list (fruits red) (fruits blue) (fruits green))))

(define (call-tag-one helper) (tag-one helper))
(test-equal "and a binding of the name around the use does not take it"
  '((one 1) (one 2) (one 3))
  (list (call-tag-one 1)
        (let ((helper 2)) (tag-one helper))
        (let () (define helper 3) (tag-one helper))))

;; ── A keyword from another macro, or from a macro made by one ───────────────

(define-syntax define-constant
  (syntax-rules () ((_ name value) (define-syntax name (syntax-rules () ((_) value))))))
(define-syntax define-through
  (syntax-rules ()
    ((_ name value)
     (begin
       (define-constant through value)
       (define-syntax name (syntax-rules () ((_) (through))))))))
(define-through through-1 1)
(define-through through-2 2)

(test-equal "a keyword that another macro defines, by a name of the template's"
  '(1 2) (list (through-1) (through-2)))

(define-syntax define-definer
  (syntax-rules ()
    ((_ definer outer)
     (begin
       (define-syntax inside (syntax-rules () ((_ x) (list 'outer x))))
       (define-syntax definer
         (syntax-rules ()
           ((_ name inner)
            (begin
              (define-syntax further-inside (syntax-rules () ((_ x) (inside (list 'inner x)))))
              (define-syntax name (syntax-rules () ((_ x) (further-inside x))))))))))))
(define-definer define-by-a a)
(define-definer define-by-b b)
(define-by-a a-first first)
(define-by-a a-second second)
(define-by-b b-first first)

(test-equal "a macro that a macro made keeps both of its keywords"
  '((a (first 1)) (a (second 2)) (b (first 3)))
  (list (a-first 1) (a-second 2) (b-first 3)))

(define-syntax define-each
  (syntax-rules ()
    ((_ () all ((name keyword) ...))
     (begin
       (define-syntax keyword (syntax-rules () ((_) 'name))) ...
       (define-syntax all (syntax-rules () ((_) (list (keyword) ...))))))
    ((_ (name . rest) all (pair ...))
     (define-each rest all (pair ... (name keyword))))))
(define-each (a b c) all-three ())

(test-equal "a macro that recurs defines one for each step" '(a b c) (all-three))

(define-syntax define-in-clause
  (syntax-rules ()
    ((_ name tag)
     (begin
       (cond-expand
        (r7rs (define-syntax in-clause (syntax-rules () ((_ x) (list 'tag x)))))
        (else (define-syntax in-clause (syntax-rules () ((_ x) 'not-taken)))))
       (define-syntax name (syntax-rules () ((_ x) (in-clause x))))))))
(define-in-clause clause-one one)
(define-in-clause clause-two two)

(test-equal "one that a cond-expand of the template defines" '((one 1) (two 2))
  (list (clause-one 1) (clause-two 2)))

;; ── As a literal ────────────────────────────────────────────────────────────
;;
;; The name in a template and the literal in a macro of the same expansion are
;; the keyword. The same name in the program is not.

(define-syntax define-tester
  (syntax-rules ()
    ((_ test ask)
     (begin
       (define-syntax marked (syntax-rules () ((_ x) x)))
       (define-syntax test (syntax-rules (marked) ((_ marked) 'yes) ((_ x) 'no)))
       (define-syntax ask (syntax-rules () ((_ m) (m marked))))))))
(define-tester test-one ask-one)
(define-tester test-two ask-two)

(test-equal "a literal is the keyword of its own expansion" '((yes no) (no yes) (no no))
  (list (list (ask-one test-one) (ask-two test-one))
        (list (ask-one test-two) (ask-two test-two))
        (list (test-one marked) (test-one 1))))

(define-syntax define-over-else
  (syntax-rules ()
    ((_ name)
     (begin
       (define-syntax else (syntax-rules () ((_ x) (list 'mine x))))
       (define-syntax name
         (syntax-rules () ((_ x) (cond (#f 0) ((else x) => car) (#t 1)))))))))
(define-over-else via-else)

(test-equal "and the program's else is still that of cond" '(mine 2)
  (list (via-else 1) (cond (#f 1) (else 2))))

;; ── A variable of the same name, from the same expansion ────────────────────
;;
;; The name has one meaning in an expansion, and the later definition gives it,
;; as when a program defines one name twice. The first two rows were right
;; before the repair. The first holds the VM to removing the keyword: it files
;; the two in two places.

(define-syntax define-keyword-then-variable
  (syntax-rules ()
    ((_ get put)
     (begin
       (define-syntax redefined (syntax-rules () ((_) 'keyword)))
       (define redefined 'variable)
       (define-syntax get (syntax-rules () ((_) redefined)))
       (define-syntax put (syntax-rules () ((_ x) (set! redefined x))))))))
(define-keyword-then-variable get-a put-a)
(define-keyword-then-variable get-b put-b)
(put-a 1)

(test-equal "a variable defined after the keyword takes its place" '(1 variable)
  (list (get-a) (get-b)))

(define-syntax define-keyword-again
  (syntax-rules ()
    ((_ name)
     (begin
       (define-syntax redefined (syntax-rules () ((_) 'first)))
       (define-syntax redefined (syntax-rules () ((_) 'second)))
       (define (name) (redefined))))))
(define-keyword-again again)

(test-equal "and so does a second keyword" 'second (again))

(define-syntax define-variable-then-keyword
  (syntax-rules ()
    ((_ name)
     (begin
       (define redefined 'variable)
       (define-syntax redefined (syntax-rules () ((_) 'keyword)))
       (define (name) (redefined))))))
(define-variable-then-keyword via-variable)

(test-equal "or a keyword after the variable" 'keyword (via-variable))

;; ── Where else a definition stands at top level ─────────────────────────────

;; In a session, form by form.
(define (in-session form) (eval form (interaction-environment)))
(in-session '(import (scheme base)))
(in-session
 '(define-syntax session-tagger
    (syntax-rules ()
      ((_ name tag)
       (begin
         (define-syntax session-helper (syntax-rules () ((_ x) (list 'tag x))))
         (define-syntax name (syntax-rules () ((_ x) (session-helper x)))))))))
(in-session '(session-tagger session-one one))
(in-session '(session-tagger session-two two))

(test-equal "by eval in the interaction environment" '((one 1) (two 2))
  (in-session '(list (session-one 1) (session-two 2))))

(test-equal "in a body, beside those at top level" '((one 1) (two 2) (one 3))
  (let ()
    (define-tagger local-one one)
    (define-tagger local-two two)
    (list (local-one 1) (local-two 2) (tag-one 3))))

(test-end)
