;; Programs and libraries in files, chapter 19 of PRD/typed/TYPED_DESIGN.md (#1310): what
;; `(patina typed files)` says to them.  The files are not on the disk, but in the test.
;; `crates/patina-repl/tests/typed_check.rs` has the same with real files and real libraries.
;;
;; (accepted name (file ...) ((name line ...) ...) answer ...)
;;     these files are looked at, where those are there, and this is what one can read then
;; (refused ...)   the same, and something is wrong
;;
;; Where a program is refused though Patina runs it, other systems do something else.  If a library
;; defines `car` after a procedure that uses it, and has it imported too, then Patina calls the new
;; one, Gauche the old one, and chibi stops: see `defined though imported`.
(import (scheme base) (scheme write) (srfi 64) (patina typed files))

(define (joined lines) (apply string-append (map (lambda (l) (string-append l "\n")) lines)))
(define (split text)                    ; the lines of a text
  (let next ((cs (string->list text)) (line '()) (lines '()))
    (cond ((null? cs) (reverse lines))
          ((char=? #\newline (car cs))
           (next (cdr cs) '() (cons (list->string (reverse line)) lines)))
          (else (next (cdr cs) (cons (car cs) line) lines)))))
(define (answer names files)            ; (is everything accepted?  line ...)
  (define (text name) (let ((f (assoc name files))) (and f (joined (cdr f)))))
  (let* ((out (open-output-string))
         (ok? (parameterize ((text-of text) (current-output-port out)) (apply check-files names))))
    (cons ok? (split (get-output-string out)))))
(define-syntax accepted
  (syntax-rules ()
    ((_ name names files line ...) (test-equal name '(#t line ...) (answer 'names 'files)))))
(define-syntax refused
  (syntax-rules ()
    ((_ name names files line ...) (test-equal name '(#f line ...) (answer 'names 'files)))))

(test-begin "typed-files")

(test-group "what a program and a library say"
  (refused "a program" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed notation))"
       "(: twice (-> Number Number))"
       "(define (twice x) (* 2 x))"
       "(twice \"three\")"))
     "main.scm:4:1: in (twice \"three\")"
     "   \"three\" has to be Number"
     "main.scm: refused, 1 complaint; 1 procedure with a type line")
  (refused "a library is checked first, and once" ("main.scm")
     (("area.sld" "(define-library (area)"
       "  (export area rectangle)"
       "  (import (scheme base) (patina typed notation))"
       "  (begin"
       "    (: rectangle (-> Number Number <rectangle>))"
       "    (define-record-type <rectangle> (rectangle width height) rectangle?"
       "      (width width) (height height))"
       "    (: area (-> <rectangle> Number))"
       "    (define (area r) (* (width r) (height r)))))")
      ("two.sld" "(define-library (two) (export two) (import (scheme base) (area) (patina typed notation))"
       "  (begin (: two <rectangle>) (define two (rectangle 1 2))))")
      ("main.scm" "(import (scheme base) (area) (two))"
       "(area two)"
       "(area (rectangle 3 \"4\"))"))
     "area.sld (area): accepted; 1 procedure with a type line"
     "two.sld (two): accepted"
     "main.scm:3:7: in (rectangle 3 \"4\")"
     "   \"4\" has to be Number"
     "main.scm: refused, 1 complaint")
  (refused "types in a file of their own" ("main.scm")
     (("area.sld" "(define-library (area) (export twice) (import (scheme base))"
       "  (begin (define (twice x) (* 2 x))))")
      ("area.types" "(: twice (-> Number Number))")
      ("main.scm" "(import (scheme base) (area))"
       "(string-length (twice 5))"))
     "area.sld (area): accepted; 1 procedure with a type line"
     "main.scm:2:1: in (string-length (twice 5))"
     "   (twice 5) is Number and has to be String"
     "main.scm: refused, 1 complaint")
  (refused "three words only in a file of types" ("main.scm")
     (("area.sld" "(define-library (area) (export twice) (import (scheme base))"
       "  (begin (define (twice x) (* 2 x))))")
      ("area.types" "(: twice (-> Number Number))"
       "(define (thrice x) (* 3 x))")
      ("main.scm" "(import (scheme base) (area))"
       "(twice 5)"))
     "area.types:2:1: in (define (thrice x) (* 3 x))"
     "   in area.types I want type lines, define-type and believe, and not"
     "   (define (thrice x) (* 3 x))"
     "area.sld (area): refused, 1 complaint"
     "main.scm:1:23: in (area)"
     "   (area) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "a name for a type comes along" ("main.scm")
     (("points.sld" "(define-library (points) (export start) (import (scheme base) (patina typed notation))"
       "  (begin (define-type Point (Pairof Integer Integer)) (: start Point) (define start '(0 . 0))))")
      ("main.scm" "(import (scheme base) (points) (patina typed notation))"
       "(: right (-> Point Point))"
       "(define (right p) (cons (+ 1 (car p)) (cdr p)))"
       "(right start)"
       "(right 5)"))
     "points.sld (points): accepted"
     "main.scm:5:1: in (right 5)"
     "   5 has to be Point"
     "main.scm: refused, 1 complaint; 1 procedure with a type line")
  (accepted "what was only believed is in the summary" ("main.scm")
     (("main.scm" "(import (scheme base) (only (scheme list) iota) (patina typed notation))"
       "(believe iota (-> Integer (Listof Integer)))"
       "(vector-ref (trust (list->vector (iota 3)) (Vectorof Integer)) 1)"))
     "main.scm: accepted"
     "  nobody has checked this:"
     "    main.scm:2:1: (believe iota (-> Integer (Listof Integer)))"
     "    main.scm:3:13: (trust (list->vector (iota 3)) (Vectorof Integer))")
  (accepted "a procedure of its own can be believed" ("main.scm")
     (("a.sld" "(define-library (a) (export f g) (import (scheme base))"
       "  (begin (define (f x) (car x)) (define (g) (+ 1 (f 5)))))")
      ("a.types" "(believe f (-> Any Number))"
       "(: g (-> Number))")
      ("main.scm" "(import (scheme base) (a))"
       "(g)"))
     "a.sld (a): accepted; 1 procedure with a type line"
     "  nobody has checked this:"
     "    a.types:1:1: (believe f (-> Any Number))"
     "main.scm: accepted")
  (refused "but no variable" ("main.scm")
     (("a.sld" "(define-library (a) (export v) (import (scheme base)) (begin (define v (car '(5)))))")
      ("a.types" "(believe v String)")
      ("main.scm" "(import (scheme base) (a))"
       "(string-length v)"))
     "a.types:1:1: in (believe v String)"
     "   this is defined here, and it is no procedure: give it a type line"
     "a.sld (a): refused, 1 complaint"
     "  nobody has checked this:"
     "    a.types:1:1: (believe v String)"
     "main.scm:1:23: in (a)"
     "   (a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint"))

(test-group "what a library lets others see"
  (refused "no type line" ("main.scm")
     (("a.sld" "(define-library (a) (export f) (import (scheme base) (patina typed notation))"
       "  (begin (define (f x) (car x))))")
      ("main.scm" "(import (scheme base) (a))"
       "(f 5)"))
     "a.sld:2:24: f: in (car x)"
     "   x is Any and has to be (Pairof Any Any)"
     "   nobody has said what x is: f needs a type line, such as (: f (-> ...))"
     "a.sld (a): refused, 1 complaint; 1 without"
     "main.scm:1:23: in (a)"
     "   (a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "it is right where the library uses it, and what others will do nobody has said" ("main.scm")
     (("a.sld" "(define-library (a) (export f five) (import (scheme base) (patina typed notation))"
       "  (begin (define (f x) (+ 1 x)) (: five Number) (define five (f 4))))")
      ("main.scm" "(import (scheme base) (a))"
       "(f \"five\")"))
     "a.sld:2:10: f: in (define (f x) (+ 1 x))"
     "   this is exported, so it needs a type line, such as (: f (-> ...))"
     "a.sld (a): refused, 1 complaint; 1 without"
     "main.scm:1:23: in (a)"
     "   (a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "it takes everything, so it needs no line, and gives anything" ("main.scm")
     (("a.sld" "(define-library (a) (export f) (import (scheme base) (patina typed notation)) (begin (define (f x) x)))")
      ("main.scm" "(import (scheme base) (a))"
       "(f 5)"
       "(+ 1 (f 5))"))
     "a.sld (a): accepted; 1 without"
     "main.scm:3:1: in (+ 1 (f 5))"
     "   (f 5) is Any and has to be Number"
     "main.scm: refused, 1 complaint")
  (refused "not exported" ("main.scm")
     (("a.sld" "(define-library (a) (export f) (import (scheme base) (patina typed notation))"
       "  (begin (: f (-> Number)) (define (f) secret) (define secret 5)))")
      ("main.scm" "(import (scheme base) (a))"
       "(+ (f) secret)"))
     "a.sld (a): accepted; 1 procedure with a type line"
     "main.scm:2:1: in (+ (f) secret)"
     "   I do not know secret - it is no variable here"
     "   if it comes from a library, say what it takes and gives: (believe secret (-> ...))"
     "main.scm: refused, 1 complaint")
  (refused "exported and not there" ("main.scm")
     (("a.sld" "(define-library (a) (export f) (import (scheme base) (patina typed notation)))")
      ("main.scm" "(import (scheme base) (a))"))
     "a.sld:1:21: in (export f)"
     "   f is not defined here, and not imported"
     "a.sld (a): refused, 1 complaint"
     "main.scm:1:23: in (a)"
     "   (a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "exported twice" ("main.scm")
     (("a.sld" "(define-library (a) (export f (rename g f)) (import (scheme base) (patina typed notation))"
       "  (begin (: f (-> Number)) (define (f) 1) (: g (-> Number)) (define (g) 2)))")
      ("main.scm" "(import (scheme base) (a))"))
     "a.sld:1:21: in (export f (rename g f))"
     "   one name is exported twice"
     "a.sld (a): refused, 1 complaint; 2 procedures with type lines"
     "main.scm:1:23: in (a)"
     "   (a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "it gets other values" ("main.scm")
     (("a.sld" "(define-library (a) (export n next!) (import (scheme base) (patina typed notation))"
       "  (begin (: n Any) (define n 0) (: next! (-> Void)) (define (next!) (set! n \"one\"))))")
      ("main.scm" "(import (scheme base) (a))"
       "(next!)"
       "(+ n 1)"))
     "a.sld (a): accepted; 1 procedure with a type line"
     "main.scm:3:1: in (+ n 1)"
     "   I do not know n"
     "   it gets other values, and only its own library sees when: a procedure there can give its value"
     "main.scm: refused, 1 complaint")
  (refused "assigned from outside" ("main.scm")
     (("a.sld" "(define-library (a) (export n) (import (scheme base) (patina typed notation))"
       "  (begin (: n Number) (define n 0)))")
      ("main.scm" "(import (scheme base) (a))"
       "(set! n 5)"))
     "a.sld (a): accepted"
     "main.scm:2:1: in (set! n 5)"
     "   n is defined outside, and cannot be assigned here"
     "main.scm: refused, 1 complaint")
  (refused "two names for one thing, and one name for two things" ("main.scm")
     (("a.sld" "(define-library (a) (export (rename f fa) f) (import (scheme base) (patina typed notation))"
       "  (begin (: f (-> Number)) (define (f) (helper)) (define (helper) 5)))")
      ("b.sld" "(define-library (b) (export (rename f fb)) (import (scheme base) (patina typed notation))"
       "  (begin (: f (-> String)) (define (f) (helper)) (define (helper) \"five\")))")
      ("main.scm" "(import (scheme base) (a) (b))"
       "(+ (fa) (f))"
       "(string-length (fb))"
       "(+ (fb) 1)"))
     "a.sld (a): accepted; 1 procedure with a type line; 1 without"
     "b.sld (b): accepted; 1 procedure with a type line; 1 without"
     "main.scm:4:1: in (+ (fb) 1)"
     "   (fb) is String and has to be Number"
     "main.scm: refused, 1 complaint")
  (refused "types of two libraries with one name" ("main.scm")
     (("a.sld" "(define-library (a) (export a) (import (scheme base) (patina typed notation))"
       "  (begin (: make (-> Number point)) (define-record-type point (make x) point? (x x))"
       "         (: a point) (define a (make 1))))")
      ("b.sld" "(define-library (b) (export show) (import (scheme base) (patina typed notation))"
       "  (begin (: make (-> String point)) (define-record-type point (make x) point? (x x))"
       "         (: show (-> point String)) (define (show p) (x p))))")
      ("main.scm" "(import (scheme base) (a) (b))"
       "(show a)"))
     "a.sld (a): accepted"
     "b.sld (b): accepted; 1 procedure with a type line"
     "main.scm:2:1: in (show a)"
     "   a is point and has to be point"
     "   two types have this name: there are two definitions or two (All (A) ...), or one that means another type at each call"
     "main.scm: refused, 1 complaint"))

(test-group "imports"
  (refused "only, except, prefix, rename" ("main.scm")
     (("a.sld" "(define-library (a) (export f g) (import (scheme base) (patina typed notation))"
       "  (begin (: f (-> Number)) (define (f) 1) (: g (-> String)) (define (g) \"g\")))")
      ("main.scm" "(import (scheme base) (prefix (only (a) f) a:) (rename (except (a) f) (g h)))"
       "(+ (a:f) (string-length (h)))"
       "(f)"
       "(+ (a:f) (h))"))
     "a.sld (a): accepted; 2 procedures with type lines"
     "main.scm:3:1: in (f)"
     "   I do not know f - it is no variable here"
     "   if it comes from a library, say what it takes and gives: (believe f (-> ...))"
     "main.scm:4:1: in (+ (a:f) (h))"
     "   (h) is String and has to be Number"
     "main.scm: refused, 2 complaints")
  (refused "names that are not there" ("main.scm")
     (("a.sld" "(define-library (a) (export f) (import (scheme base) (patina typed notation))"
       "  (begin (: f (-> Number)) (define (f) 1)))")
      ("main.scm" "(import (scheme base) (only (a) h))"))
     "a.sld (a): accepted; 1 procedure with a type line"
     "main.scm:1:23: in (only (a) h)"
     "   h is not exported there"
     "main.scm: refused, 1 complaint")
  (refused "rename two into one" ("main.scm")
     (("main.scm" "(import (scheme base) (rename (scheme write) (write show) (display show)))"))
     "main.scm:1:23: in (rename (scheme write) (write show) (display show))"
     "   two things get the name show here"
     "main.scm: refused, 1 complaint")
  (refused "standard names under another name" ("main.scm")
     (("main.scm" "(import (rename (scheme base) (car first)))"
       "(first '())"
       "(car '(1))"))
     "main.scm:2:1: in (first '())"
     "   '() has to be (Pairof Any Any)"
     "main.scm:3:1: in (car '(1))"
     "   I do not know car"
     "   it is not the one of (scheme base) here: that is not imported, or something hides it"
     "main.scm: refused, 2 complaints")
  (refused "not imported" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(display 5)"))
     "main.scm:2:1: in (display 5)"
     "   I do not know display"
     "   it is not the one of (scheme write) here: that is not imported, or something hides it"
     "main.scm: refused, 1 complaint")
  (accepted "the last one counts" ("main.scm")
     (("a.sld" "(define-library (a) (export list) (import (except (scheme base) list) (patina typed notation))"
       "  (begin (: list (-> Number)) (define (list) 5)))")
      ("main.scm" "(import (scheme base) (a))"
       "(+ 1 (list))"))
     "a.sld (a): accepted; 1 procedure with a type line"
     "main.scm: accepted")
  (refused "and here too" ("main.scm")
     (("a.sld" "(define-library (a) (export list) (import (except (scheme base) list) (patina typed notation))"
       "  (begin (: list (-> Number)) (define (list) 5)))")
      ("main.scm" "(import (a) (scheme base))"
       "(+ 1 (list))"))
     "a.sld (a): accepted; 1 procedure with a type line"
     "main.scm:2:1: in (+ 1 (list))"
     "   (list) is '() and has to be Number"
     "main.scm: refused, 1 complaint")
  (refused "defined though imported" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define (car x) x)"))
     "main.scm:2:1: in (define (car x) x)"
     "   car is imported, and the systems do not agree what it is if it is defined here too: leave it out of the import, with (except ...)"
     "main.scm: refused, 1 complaint")
  (accepted "left out of the import" ("main.scm")
     (("main.scm" "(import (except (scheme base) list))"
       "(define (list) 5)"
       "(+ 1 (list))"))
     "main.scm: accepted; 1 without")
  (refused "a library that nobody has checked" ("main.scm")
     (("a.sld" "(define-library (a) (export f (rename car first)) (import (scheme base)) (begin (define (f x) x)))")
      ("main.scm" "(import (scheme base) (a))"
       "(first '(5))"
       "(f 5)"))
     "main.scm:3:1: in (f 5)"
     "   I do not know f"
     "   it comes from (a) and nobody has checked that.  Say what it is, with (believe f ...)"
     "main.scm: refused, 1 complaint")
  (accepted "believed" ("main.scm")
     (("a.sld" "(define-library (a) (export f) (import (scheme base)) (begin (define (f x) x)))")
      ("main.scm" "(import (scheme base) (a) (patina typed notation))"
       "(believe f (-> Number Number))"
       "(+ 1 (f 5))"))
     "main.scm: accepted"
     "  nobody has checked this:"
     "    main.scm:2:1: (believe f (-> Number Number))")
  (refused "not found" ("main.scm")
     (("main.scm" "(import (scheme base) (nowhere at all))"))
     "main.scm:1:23: in (nowhere at all)"
     "   I do not find this library, so I do not know what names it has.  Say it:"
     "     (only (nowhere at all) ...)"
     "main.scm: refused, 1 complaint")
  (accepted "not found, and its names said" ("main.scm")
     (("main.scm" "(import (scheme base) (only (nowhere at all) here) (patina typed notation))"
       "(believe here (-> Number))"
       "(+ 1 (here))"))
     "main.scm: accepted"
     "  nobody has checked this:"
     "    main.scm:2:1: (believe here (-> Number))")
  (refused "in a ring" ("main.scm")
     (("a.sld" "(define-library (a) (export f) (import (scheme base) (b) (patina typed notation)) (begin (define f 1)))")
      ("b.sld" "(define-library (b) (export g) (import (scheme base) (a) (patina typed notation)) (begin (define g 1)))")
      ("main.scm" "(import (scheme base) (a))"))
     "b.sld:1:54: in (a)"
     "   these libraries import each other"
     "b.sld (b): refused, 1 complaint"
     "a.sld:1:54: in (b)"
     "   (b) was refused, so nobody looks at what imports it"
     "a.sld (a): refused, 1 complaint"
     "main.scm:1:23: in (a)"
     "   (a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "a refused library" ("main.scm")
     (("a.sld" "(define-library (a) (export f) (import (scheme base) (patina typed notation))"
       "  (begin (: f (-> Number)) (define (f) \"one\")))")
      ("main.scm" "(import (scheme base) (a))"
       "(f)"))
     "a.sld:2:28: f: in (define (f) \"one\")"
     "   \"one\" has to be Number"
     "a.sld (a): refused, 1 complaint; 1 procedure with a type line"
     "main.scm:1:23: in (a)"
     "   (a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (accepted "folders" ("lib/main.scm")
     (("lib/a/b.sld" "(define-library (a b) (export x) (import (scheme base) (a c) (patina typed notation))"
       "  (begin (: x Number) (define x y)))")
      ("lib/a/c.sld" "(define-library (a c) (export y) (import (scheme base) (patina typed notation))"
       "  (begin (: y Number) (define y 5)))")
      ("lib/main.scm" "(import (scheme base) (a b))"
       "(+ x 1)"))
     "lib/a/c.sld (a c): accepted"
     "lib/a/b.sld (a b): accepted"
     "lib/main.scm: accepted")
  (refused "only the words of the notation, and only if they are imported" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(: x Number)"
       "(define x 5)"))
     "main.scm:2:1: in (: x Number)"
     "   I do not know :"
     "   it is not the one of (patina typed) here: that is not imported, or something hides it"
     "main.scm: refused, 1 complaint"))

(test-group "macros of libraries"
  (refused "they use what is not exported" ("main.scm")
     (("a.sld" "(define-library (a) (export half) (import (scheme base) (patina typed notation))"
       "  (begin (define-syntax half (syntax-rules () ((_ x) (by-two x))))"
       "         (: by-two (-> Number Number)) (define (by-two x) (/ x 2))))")
      ("main.scm" "(import (scheme base) (a))"
       "(define (by-two x) \"mine\")"
       "(+ 1 (half 5))"
       "(half \"five\")"))
     "a.sld (a): accepted; 1 procedure with a type line"
     "main.scm:4:1: in (half \"five\")"
     "   this stands for (by-two \"five\")"
     "   \"five\" has to be Number"
     "main.scm: refused, 1 complaint; 1 without")
  (accepted "only macros, so no types are needed" ("main.scm")
     (("a.sld" "(define-library (a) (export while) (import (scheme base))"
       "  (begin (define-syntax while"
       "    (syntax-rules () ((_ c e ...) (let loop () (if c (begin e ... (loop)))))))))")
      ("main.scm" "(import (scheme base) (a))"
       "(define (f) (let ((x 5)) (while (> x 0) (set! x (- x 1)))))"
       "(f)"))
     "a.sld (a): accepted"
     "main.scm: accepted; 1 without")
  (refused "a word of the macro that is defined here" ("main.scm")
     (("a.sld" "(define-library (a) (export is) (import (scheme base))"
       "  (begin (define-syntax is (syntax-rules (in) ((_ x in l) (member x l)) ((_ x y l) 5)))))")
      ("main.scm" "(import (scheme base) (a))"
       "(is 1 in '(1 2))"
       "(define in 5)"))
     "a.sld (a): accepted"
     "main.scm:3:1: in (define in 5)"
     "   a macro has looked for in before, as a name that means nothing: give this one another name"
     "main.scm: refused, 1 complaint")
  (refused "a word that only the library defines" ("main.scm")
     (("a.sld" "(define-library (a) (export is) (import (scheme base) (patina typed notation))"
       "  (begin (: in Number) (define in 5) (define-syntax is (syntax-rules (in) ((_ in) 1) ((_ x) 2)))))")
      ("main.scm" "(import (scheme base) (a))"
       "(define (f in) (is in))"
       "(is in)"))
     "a.sld (a): accepted"
     "main.scm:2:16: f: in (is in)"
     "   a macro looks for the in of its library here, and this is another one: the systems do not agree whether it finds it"
     "main.scm:3:1: in (is in)"
     "   a macro looks for the in of its library here, and this is another one: the systems do not agree whether it finds it"
     "main.scm: refused, 2 complaints")
  (refused "a word that is exported with it" ("main.scm")
     (("a.sld" "(define-library (a) (export is in) (import (scheme base) (patina typed notation))"
       "  (begin (: in Number) (define in 5)"
       "    (define-syntax is (syntax-rules (in) ((_ in) 1) ((_ x) \"two\")))))")
      ("main.scm" "(import (scheme base) (rename (a) (in into)))"
       "(+ 1 (is into))"
       "(+ 1 (is 5))"))
     "a.sld (a): accepted"
     "main.scm:3:1: in (+ 1 (is 5))"
     "   \"two\" has to be Number"
     "main.scm: refused, 1 complaint"))

(test-group "files in files"
  (refused "include" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(include \"parts/one.scm\")"
       "(string-length n)")
      ("parts/one.scm" "(include \"two.scm\")"
       "(string-length m)")
      ("parts/two.scm" "(define n 1)"
       "(define m 2)"))
     "parts/one.scm:2:1: in (string-length m)"
     "   m is 2 and has to be String"
     "main.scm:3:1: in (string-length n)"
     "   n is 1 and has to be String"
     "main.scm: refused, 2 complaints")
  (refused "include in a body" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define (f) (include \"body.scm\"))"
       "(+ 1 (f))")
      ("body.scm" "(define x \"body\")"
       "x"))
     "main.scm:3:1: in (+ 1 (f))"
     "   (f) is \"body\" and has to be Number"
     "main.scm: refused, 1 complaint; 1 without")
  (refused "includes itself" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(include \"main.scm\")"))
     "main.scm:2:1: in (include \"main.scm\")"
     "   these files include each other, or there are too many"
     "main.scm: refused, 1 complaint")
  (refused "no such file" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(include \"gone.scm\")"))
     "main.scm:2:1: in (include \"gone.scm\")"
     "   gone.scm: there is no such file"
     "main.scm: refused, 1 complaint")
  (refused "a macro that includes" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define-syntax load-it (syntax-rules () ((_) (include \"one.scm\"))))"
       "(load-it)")
      ("one.scm" "5"))
     "main.scm:3:1: in (load-it)"
     "   this stands for (include \"one.scm\")"
     "   a macro makes this, and the systems do not agree where the file is then"
     "main.scm: refused, 1 complaint")
  (accepted "a library with everything" ("main.scm")
     (("a.sld" "(define-library (a)"
       "  (cond-expand ((and r7rs (not nowhere)) (export f)) (else (export g)))"
       "  (include-library-declarations \"more.scm\")"
       "  (include \"a.scm\"))")
      ("more.scm" "(import (scheme base) (patina typed notation))")
      ("a.scm" "(: f (-> Number))"
       "(define (f) (cond-expand ((library (scheme base)) 1) (else \"one\")))")
      ("main.scm" "(import (scheme base) (a))"
       "(cond-expand ((library (nowhere at all)) (car 5)) ((or full-unicode r7rs) (+ (f) 1)))"))
     "a.sld (a): accepted; 1 procedure with a type line"
     "main.scm: accepted")
  (refused "no clause" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(cond-expand (nowhere 5))"))
     "main.scm:2:1: in (cond-expand (nowhere 5))"
     "   no clause fits this system, and then not all systems go on"
     "main.scm: refused, 1 complaint")
  (refused "a condition that is none" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(cond-expand ((maybe r7rs) 5))"))
     "main.scm:2:1: in (cond-expand ((maybe r7rs) 5))"
     "   I do not know this condition:"
     "   (maybe r7rs)"
     "main.scm: refused, 1 complaint")
  (refused "a declaration that is none" ("main.scm")
     (("main.scm" "(define-library (a) (import (scheme base)) (define x 5))"
       "(import (scheme base))"))
     "main.scm:1:44: in (define x 5)"
     "   I do not know this declaration of a library"
     "main.scm: refused, 1 complaint")
  (refused "a typed form" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(define n \"n\")"
       "(typed (use n) (define m 5) (+ n m))"))
     "main.scm:3:29: in (+ n m)"
     "   n is \"n\" and has to be Number"
     "main.scm: refused, 1 complaint")
  (accepted "libraries and a program in one file" ("main.scm")
     (("main.scm" "(define-library (a) (export f) (import (scheme base) (patina typed notation))"
       "  (begin (: f (-> Number)) (define (f) 1)))"
       "(define-library (b) (export g) (import (scheme base) (a) (patina typed notation))"
       "  (begin (: g (-> Number)) (define (g) (f))))"
       "(import (scheme base) (b))"
       "(+ 1 (g))"))
     "main.scm (a): accepted; 1 procedure with a type line"
     "main.scm (b): accepted; 1 procedure with a type line"
     "main.scm: accepted")
  (refused "another file in the same call" ("main.scm" "other.scm")
     (("main.scm" "(import (scheme base) (a))"
       "(f)")
      ("other.scm" "(import (scheme base) (a))"
       "(car (f))")
      ("a.sld" "(define-library (a) (export f) (import (scheme base) (patina typed notation))"
       "  (begin (: f (-> Number)) (define (f) 1)))"))
     "a.sld (a): accepted; 1 procedure with a type line"
     "main.scm: accepted"
     "other.scm:2:1: in (car (f))"
     "   (f) is Number and has to be (Pairof Any Any)"
     "other.scm: refused, 1 complaint")
  (refused "an import further down" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define x 5)"
       "(import (scheme write))"
       "(display x)"))
     "main.scm:3:1: in (import (scheme write))"
     "   import belongs to the beginning of a file"
     "main.scm: refused, 1 complaint")
  (refused "no imports at all" ("main.scm")
     (("main.scm" "(display 5)"))
     "main.scm:1:1: in (display 5)"
     "   I do not know display"
     "   it is not the one of (scheme write) here: that is not imported, or something hides it"
     "main.scm: refused, 1 complaint")
  (refused "there is no file" ("gone.scm")
     ()
     "   gone.scm: there is no such file"
     "gone.scm: refused, 1 complaint")
  (refused "types that somebody gives" ("main.scm" "x.types")
     (("main.scm" "(import (scheme base))"
       "(define (f x) x)"
       "(f 5)")
      ("x.types" "(: f (-> String String))"))
     "main.scm:3:1: in (f 5)"
     "   5 has to be String"
     "main.scm: refused, 1 complaint; 1 procedure with a type line"))

(test-group "reading"
  (refused "not closed" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define (f x)"
       "  (car x)"))
     "   main.scm:2:1: this list does not end"
     "main.scm: refused, 1 complaint")
  (refused "closed too often" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(car '(1)))"))
     "   main.scm:2:11: there is a ) too many"
     "main.scm: refused, 1 complaint")
  (refused "a text without an end" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(display \"abc)"))
     "   main.scm:2:10: this does not end"
     "main.scm: refused, 1 complaint")
  (refused "something that only some systems read" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(vector-length #vu8(1 2))"))
     "   main.scm:2:16: I cannot read this: #vu8"
     "main.scm: refused, 1 complaint")
  (refused "comments, characters, texts and dots" ("main.scm")
     (("main.scm" "#!/usr/bin/env patina"
       ";; a comment ("
       "(import (scheme base)) #| one #| in |# another |# #;(car 5)"
       "(define l '(#\\( #\\) #\\space #\\x41 #\\; \"a\\\"b\\x41;c\\"
       "     d\" |a b| . (1 #;2 . 3)))"
       "(define v '#(1 #u8(1 2) 1.5e3 #xFF -1/2 +inf.0 #t #false))"
       "`(1 ,(car l) ,@(cdr '(1 2)))"
       "(string-length (vector-ref v 0))"))
     "main.scm:8:1: in (string-length (vector-ref v 0))"
     "   (vector-ref v 0) is (U Real Bytevector Boolean) and has to be String"
     "main.scm: refused, 1 complaint")
  (refused "a tab counts as one column, and a letter as one" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "	\"äöü\" (car 5)"))
     "main.scm:2:8: in (car 5)"
     "   5 has to be (Pairof Any Any)"
     "main.scm: refused, 1 complaint"))
(test-end)
