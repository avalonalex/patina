;; Programs and libraries in files, chapter 19 of docs/TYPED_LIBRARY.md (#1310): what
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
(import (scheme base) (scheme write) (srfi 64) (patina typed files)
        (only (patina typed check) type-rule!))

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
         (ok? (parameterize ((text-of text) (library-folders '("lib" "/lib")) (current-output-port out))
                (apply check-files names))))
    (cons ok? (split (get-output-string out)))))
(define-syntax accepted
  (syntax-rules ()
    ((_ name names files line ...) (test-equal name '(#t line ...) (answer 'names 'files)))))
(define-syntax refused
  (syntax-rules ()
    ((_ name names files line ...) (test-equal name '(#f line ...) (answer 'names 'files)))))

(test-begin "typed-files")

(type-rule! 'one-type (lambda (types) '(-> Any Integer)))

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
       "(vector-length (trust (list->vector (iota 3)) (Vectorof Integer)))"))
     "main.scm: accepted"
     "  nobody has checked this:"
     "    main.scm:2:1: (believe iota (-> Integer (Listof Integer)))"
     "    main.scm:3:16: (trust (list->vector (iota 3)) (Vectorof Integer))"
     "    the library (scheme list)")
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
     "main.scm: refused, 1 complaint")
  (refused "nor more than the type line of a variable says" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define f (let ((n 1)) (lambda (x) (if (integer? x) (+ x n) 0))))"
       "(f 1)")
      ("main.types" "(: f (-> Integer Integer))"
       "(believe f (-> Any Integer))"))
     "main.types:2:1: in (believe f (-> Any Integer))"
     "   more than its type line says can be believed only of a procedure, and this is none"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.types:2:1: (believe f (-> Any Integer))")
  (refused "it cannot give another value to what it imports" ("main.scm")
     (("data.sld" "(define-library (data) (export l) (import (scheme base)) (begin (define l (list 1 2))))")
      ("data.types" "(: l (Listof Integer))")
      ("a.sld" "(define-library (a) (export f) (import (scheme base) (data))"
       "  (begin (define (f x) (set! l '()) x)))")
      ("a.types" "(believe f (-> Integer Integer))")
      ("main.scm" "(import (scheme base) (data) (a))"
       "(if (pair? l) (begin (f 1) (car l)))"))
     "data.sld (data): accepted"
     "a.sld:2:24: f: in (set! l '())"
     "   l is defined outside, and cannot be assigned here"
     "a.sld (a): refused, 1 complaint"
     "  nobody has checked this:"
     "    a.types:1:1: (believe f (-> Integer Integer))"
     "main.scm:1:30: in (a)"
     "   (a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint"))

(test-group "two tests of a library that no type asks for"                       ; #1548
  (refused "their answers are two" ("main.scm")
     (("a.sld" "(define-library (a) (export small? tiny?) (import (scheme base) (patina typed notation))"
       "  (begin (: small? (-> Integer Boolean)) (define (small? n) (< n 3))"
       "         (: tiny? (-> Integer Boolean)) (define (tiny? n) (< n 1))))")
      ("main.scm" "(import (scheme base) (a) (patina typed notation))"
       "(: f (-> Integer Integer))"
       "(define (f n) (if (small? n) (if (tiny? n) 1 (car '())) 0))"))
     "a.sld (a): accepted; 2 procedures with type lines"
     "main.scm:3:46: f: in (car '())"
     "   '() has to be (Pairof Any Any)"
     "main.scm: refused, 1 complaint; 1 procedure with a type line"))

(test-group "what a library lets others see"
  (refused "no type line" ("main.scm")
     (("a.sld" "(define-library (a) (export f) (import (scheme base) (patina typed notation))"
       "  (begin (define (f x) (car x))))")
      ("main.scm" "(import (scheme base) (a))"
       "(f 5)"))
     "a.sld:2:24: f: in (car x)"
     "   x is Any and has to be (Pairof Any Any)"
     "   nobody has said what x is: f needs a type line, such as (: f (-> ...))"
     "a.sld (a): refused, 1 complaint; 1 procedure without a type line"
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
     "a.sld (a): refused, 1 complaint; 1 procedure without a type line"
     "main.scm:1:23: in (a)"
     "   (a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "it takes everything, so it needs no line, and gives anything" ("main.scm")
     (("a.sld" "(define-library (a) (export f) (import (scheme base) (patina typed notation)) (begin (define (f x) x)))")
      ("main.scm" "(import (scheme base) (a))"
       "(f 5)"
       "(+ 1 (f 5))"))
     "a.sld (a): accepted; 1 procedure without a type line"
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
     "main.scm: accepted; 1 procedure without a type line")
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
     "    main.scm:2:1: (believe f (-> Number Number))"
     "    the library (a)")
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
     "    main.scm:2:1: (believe here (-> Number))"
     "    the library (nowhere at all)")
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
     "main.scm: refused, 1 complaint; 1 procedure without a type line")
  (accepted "only macros, so no types are needed" ("main.scm")
     (("a.sld" "(define-library (a) (export while) (import (scheme base))"
       "  (begin (define-syntax while"
       "    (syntax-rules () ((_ c e ...) (let loop () (if c (begin e ... (loop)))))))))")
      ("main.scm" "(import (scheme base) (a))"
       "(define (f) (let ((x 5)) (while (> x 0) (set! x (- x 1)))))"
       "(f)"))
     "a.sld (a): accepted"
     "main.scm: accepted; 1 procedure without a type line")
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
       "(include \"parts/one.scm\" \"parts/two.scm\" \"three.scm\")"
       "(string-length n)")
      ("three.scm" "(include \"four.scm\")")
      ("four.scm" "(string-length (+ m k))")
      ("parts/one.scm" "(define k 1)")
      ("parts/two.scm" "(define n 1)"
       "(define m 2)"))
     "four.scm:1:1: in (string-length (+ m k))"
     "   (+ m k) is 3 and has to be String"
     "main.scm:3:1: in (string-length n)"
     "   n is 1 and has to be String"
     "main.scm: refused, 2 complaints")
  (refused "an included file includes another, and is in another folder: chibi looks for that where it was started" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(include \"parts/one.scm\")")
      ("parts/one.scm" "(include \"two.scm\")")
      ("parts/two.scm" "(define n 1)"))
     "parts/one.scm:1:1: in (include \"two.scm\")"
     "   this file is included itself, from another folder, and the systems do not agree in which of the two they look then"
     "main.scm: refused, 1 complaint")
  (refused "in a library all look beside the library, for this one: v is a text then" ("main.scm")
     (("l.sld" "(define-library (l) (export v) (import (scheme base) (patina typed notation))"
       "  (include-library-declarations \"sub/d.scm\"))")
      ("sub/d.scm" "(include \"b.scm\")")
      ("sub/b.scm" "(: v Integer) (define v 1)")
      ("b.scm" "(define v \"one\")")
      ("main.scm" "(import (scheme base) (l))"
       "(+ 1 v)"))
     "sub/d.scm:1:1: in (include \"b.scm\")"
     "   this file is included itself, from another folder, and the systems do not agree in which of the two they look then"
     "l.sld (l): refused, 1 complaint"
     "main.scm:1:23: in (l)"
     "   (l) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "include in a body, with definitions" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define (f) (include \"body.scm\") x)"
       "(+ 1 (f))")
      ("body.scm" "(define x \"body\")"))
     "main.scm:3:1: in (+ 1 (f))"
     "   (f) is \"body\" and has to be Number"
     "main.scm: refused, 1 complaint; 1 procedure without a type line")
  (refused "and with the value of the body: #f in chibi" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define (f) (include \"body.scm\"))"
       "(string-length (f))")
      ("body.scm" "(define x \"body\")"
       "x"))
     "main.scm:2:13: f: in (include \"body.scm\")"
     "   in chibi an include has no value: in a body, or where a value is wanted, only definitions can come from it"
     "main.scm: refused, 1 complaint")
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
     "main.scm: refused, 1 complaint")
  (refused "only what all systems read alike" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(vector-ref '#(1 2) 1@0)"))
     "   main.scm:2:21: I cannot read this: 1@0"
     "main.scm: refused, 1 complaint")
  (refused "a complex number that is whole is an index on some systems, and none on others" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(vector-ref '#(1 2) 1+0i)"))
     "   main.scm:2:21: I cannot read this: 1+0i"
     "main.scm: refused, 1 complaint")
  (refused "a name ends before a bar on some systems" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "'(a|b|)"))
     "   main.scm:2:4: there has to be a blank after a"
     "main.scm: refused, 1 complaint")
  (refused "a character that some systems do not know" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "#\\x+41"))
     "   main.scm:2:1: I do not know this character: x+41"
     "main.scm: refused, 1 complaint")
  (refused "numbers and names that all systems read" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "'(-1/2 .5 5. +5 -1.5e-3 #xFF #e15 #i1/2 #b-101 +i 1+2i -0.5e1i 1/2+1/3i -inf.0 -nan.0 ... .a - + -> <=? a.b a@b @ λ ~ ^ _)"
       "(string-length 5)"))
     "main.scm:3:1: in (string-length 5)"
     "   5 has to be String"
     "main.scm: refused, 1 complaint")
  (refused "nothing in a file" ("main.scm")
     (("main.scm" "; to do"))
     "   main.scm: there is nothing in this file"
     "main.scm: refused, 1 complaint")
  (refused "too deep" ("main.scm")
     (("main.scm" "(((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((((("))
     "   main.scm:1:5001: there are too many lists in each other"
     "main.scm: refused, 1 complaint"))

(test-group "what does not count twice, and what has to be said"
  (refused "an empty list has no place, but the form around it has" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "()"
       "(let ((x '())) ())"))
     "main.scm:2:1: in ()"
     "   () is no expression; the empty list is written '()"
     "main.scm:3:1: in (let ((x '())) ())"
     "   () is no expression; the empty list is written '()"
     "main.scm: refused, 2 complaints")
  (refused "what follows from another mistake is not counted" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define v (car 3))"
       "(define w v)"))
     "main.scm:2:11: v: in (car 3)"
     "   3 has to be (Pairof Any Any)"
     "main.scm: refused, 1 complaint")
  (accepted "one trust that a macro uses twice" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed notation))"
       "(define-syntax twice (syntax-rules () ((_ x) (+ x x))))"
       "(twice (trust (car '(1)) Integer))"))
     "main.scm: accepted"
     "  nobody has checked this:"
     "    main.scm:3:8: (trust (car '(1)) Integer)")
  (accepted "a procedure that is no lambda" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed notation))"
       "(: next (-> Integer))"
       "(define next (let ((n 0)) (lambda () (set! n (+ n 1)) n)))"))
     "main.scm: accepted; 1 procedure with a type line")
  (accepted "types that are given and stand beside the file too" ("area.sld" "area.types")
     (("area.sld" "(define-library (area) (export twice) (import (scheme base)) (begin (define (twice x) (* 2 x))))")
      ("area.types" "(: twice (-> Number Number))"))
     "area.sld (area): accepted; 1 procedure with a type line")
  (accepted "types beside the library are not for the program with its name" ("area.scm")
     (("area.sld" "(define-library (area) (export twice) (import (scheme base)) (begin (define (twice x) (* 2 x))))")
      ("area.types" "(: twice (-> Number Number))")
      ("area.scm" "(import (scheme base) (area))"
       "(twice 5)"))
     "area.sld (area): accepted; 1 procedure with a type line"
     "area.scm: accepted"))

(test-group "which library is it"
  (refused "a standard procedure that is defined again, in a library without types: (assq 1 '((1 . 2))) stops everywhere" ("main.scm")
     (("a.sld" "(define-library (a) (export assq) (import (scheme base))"
       "  (begin (define-record-type t (assq x) t? (x t-x))))")
      ("main.scm" "(import (except (scheme base) assq) (a))"
       "(assq 1 '((1 . 2)))"))
     "main.scm:2:1: in (assq 1 '((1 . 2)))"
     "   I do not know assq"
     "   it comes from (a) and nobody has checked that.  Say what it is, with (believe assq ...)"
     "main.scm: refused, 1 complaint")
  (refused "a standard procedure that is only passed on" ("main.scm")
     (("a.sld" "(define-library (a) (export (rename car head)) (import (scheme base)) (begin (define x 1)))")
      ("main.scm" "(import (scheme base) (a))"
       "(head 5)"))
     "main.scm:2:1: in (head 5)"
     "   5 has to be (Pairof Any Any)"
     "main.scm: refused, 1 complaint")
  (refused "more in the file of an import: chibi and Gauche run it, and Patina does not" ("main.scm")
     (("k.sld" "(define-library (k) (export f) (import (scheme base) (patina typed notation))"
       "  (begin (: f (-> Integer)) (define (f) 1)))"
       "(car 5)")
      ("main.scm" "(import (scheme base) (k))"
       "(f)"))
     "main.scm:1:23: in (k)"
     "   in k.sld I want this library, and nothing else: some systems would run what is there besides, and some would not"
     "main.scm: refused, 1 complaint")
  (refused "two libraries with one name" ("main.scm")
     (("main.scm" "(define-library (k) (export f) (import (scheme base)) (begin (define (f) 1)))"
       "(define-library (k) (export f) (import (scheme base)) (begin (define (f) \"1\")))"
       "(import (scheme base) (k))"
       "(+ 1 (f))"))
     "main.scm:2:1: in (define-library (k) (export f) (import (scheme base)) (begin ...))"
     "   there is a library with this name already"
     "main.scm: refused, 1 complaint")
  (refused "a library that cannot be read" ("main.scm")
     (("k.sld" "(define-library (k) (export f) (import (scheme base))"
       "  (begin (define (f) 1))")
      ("main.scm" "(import (scheme base) (k))"
       "(f)"))
     "   k.sld:1:1: this list does not end"
     "k.sld (k): refused, 1 complaint"
     "main.scm:1:23: in (k)"
     "   (k) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "in two folders, the one of the program and lib: systems look into them in another order" ("main.scm")
     (("j.sld" "(define-library (j) (export f) (import (scheme base) (patina typed notation))"
       "  (begin (: f (-> String)) (define (f) \"1\")))")
      ("lib/j.sld" "(define-library (j) (export f) (import (scheme base) (patina typed notation))"
       "  (begin (: f (-> Integer)) (define (f) 1)))")
      ("lib/k.sld" "(define-library (k) (export g) (import (scheme base) (j) (patina typed notation))"
       "  (begin (: g (-> Integer)) (define (g) (+ 1 (f)))))")
      ("main.scm" "(import (scheme base) (k))"
       "(+ 1 (g))"))
     "lib/k.sld:1:54: in (j)"
     "   (j) is in two files, lib/j.sld and j.sld, and the systems do not agree which one they take"
     "lib/k.sld (k): refused, 1 complaint"
     "main.scm:1:23: in (k)"
     "   (k) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "another library with a standard name" ("main.scm")
     (("scheme/char.sld" "(define-library (scheme char) (export char-upcase) (import (scheme base))"
       "  (begin (define (char-upcase c) 5)))")
      ("main.scm" "(import (scheme base) (scheme char))"
       "(string (char-upcase #\\a))"))
     "main.scm:1:23: in (scheme char)"
     "   (scheme char) is a library of standard Scheme, and here is another one"
     "main.scm: refused, 1 complaint")
  (refused "one file leaves nothing behind for the next: here (q) is in the file itself, there it is not" ("one.scm" "two.scm")
     (("one.scm" "(define-library (q) (export f) (import (scheme base) (patina typed notation))"
       "  (begin (: f (-> Integer)) (define (f) 1)))"
       "(import (scheme base) (q))"
       "(+ 1 (f))")
      ("q.sld" "(define-library (q) (export f) (import (scheme base) (patina typed notation))"
       "  (begin (: f (-> String)) (define (f) \"1\")))")
      ("two.scm" "(import (scheme base) (q))"
       "(+ 1 (f))"))
     "one.scm (q): accepted; 1 procedure with a type line"
     "one.scm: accepted"
     "q.sld (q): accepted; 1 procedure with a type line"
     "two.scm:2:1: in (+ 1 (f))"
     "   (f) is String and has to be Number"
     "two.scm: refused, 1 complaint")
  (refused "what one file believes does not make a library for the next" ("one.scm" "two.scm")
     (("one.scm" "(import (scheme base) (only (no where) f) (patina typed notation))"
       "(believe f (-> Integer))")
      ("two.scm" "(import (scheme base))"
       "(cond-expand ((library (no where)) 1) (else (car '())))"))
     "one.scm: accepted"
     "  nobody has checked this:"
     "    one.scm:2:1: (believe f (-> Integer))"
     "    the library (no where)"
     "two.scm:2:45: in (car '())"
     "   '() has to be (Pairof Any Any)"
     "two.scm: refused, 1 complaint")
  (refused "a library in this file is there for cond-expand" ("main.scm")
     (("main.scm" "(define-library (a) (export x) (import (scheme base)) (begin (define x 1)))"
       "(define-library (b) (export y) (import (scheme base) (patina typed notation))"
       "  (cond-expand ((library (a)) (begin (: y Integer) (define y 1)))"
       "               (else (begin (: y String) (define y \"1\")))))"
       "(import (scheme base) (b))"
       "(string-length y)"))
     "main.scm (a): accepted"
     "main.scm (b): accepted"
     "main.scm:6:1: in (string-length y)"
     "   y is Integer and has to be String"
     "main.scm: refused, 1 complaint")
  (refused "else before the end" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(cond-expand (else 1) (r7rs 2))"))
     "main.scm:2:1: in (cond-expand (else 1) (r7rs 2))"
     "   else stands in the last clause"
     "main.scm: refused, 1 complaint")
  (refused "no name of a library" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(cond-expand ((library (a b . c)) 1) (else 2))"))
     "main.scm:2:1: in (cond-expand ((library (a b . c)) 1) (else 2))"
     "   this names no library:"
     "   (a b . c)"
     "main.scm: refused, 1 complaint")
  (refused "this cannot be the name of a library: how would one import it?" ("main.scm")
     (("main.scm" "(define-library (only a) (export) (import (scheme base)))"
       "(import (scheme base))"
       "1"))
     "main.scm:1:1: in (define-library (only a) (export) (import (scheme base)))"
     "   this is no library:"
     "   (define-library (only a) (export) (import (scheme base)))"
     "main.scm: refused, 1 complaint")
  (refused "an import of nothing" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(import)"
       "1"))
     "main.scm:2:1: in (import)"
     "   this imports nothing"
     "main.scm: refused, 1 complaint")
  (refused "the value of an include: #f in chibi" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(vector-ref (include \"data.scm\") 0)")
      ("data.scm" "'#(1 2 3)"))
     "main.scm:2:13: in (include \"data.scm\")"
     "   in chibi an include has no value: in a body, or where a value is wanted, only definitions can come from it"
     "main.scm: refused, 1 complaint"))

(test-group "what the second attack has found"
  (refused "a type in a template is that of the library of the macro: (string-length (num 5)) stops everywhere" ("main.scm")
     (("a.sld" "(define-library (a) (export num) (import (scheme base) (patina typed notation))"
       "  (begin (define-type T Number) (define-syntax num (syntax-rules () ((_ e) (trust e T))))))")
      ("b.sld" "(define-library (b) (export s) (import (scheme base) (patina typed notation))"
       "  (begin (define-type T String) (: s T) (define s \"s\")))")
      ("main.scm" "(import (scheme base) (a) (b))"
       "(string-length (num 5))"))
     "a.sld (a): accepted"
     "b.sld (b): accepted"
     "main.scm:2:1: in (string-length (num 5))"
     "   (trust 5 T) is T and has to be String"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.scm:2:16: (num 5)")
  (refused "and one that it does not have" ("main.scm")
     (("a.sld" "(define-library (a) (export num) (import (scheme base) (patina typed notation))"
       "  (begin (define-syntax num (syntax-rules () ((_ e) (trust e T))))))")
      ("main.scm" "(import (scheme base) (a) (patina typed notation))"
       "(define-type T Number)"
       "(num 5)"))
     "a.sld (a): accepted"
     "main.scm:3:1: in (num 5)"
     "   this stands for (trust 5 T)"
     "   a macro has the type T in its template, and the library of the macro defines no such type"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.scm:3:1: (num 5)")
  (refused "a type with letters in a template" ("main.scm")
     (("a.sld" "(define-library (a) (export same) (import (scheme base) (patina typed notation))"
       "  (begin (define-syntax same (syntax-rules () ((_ f) (begin (: f (All (A) (-> A (Listof A) (U A #f)))) (define (f x l) x)))))))")
      ("main.scm" "(import (scheme base) (a))"
       "(same f)"
       "(string-length (f 5 '()))"))
     "a.sld (a): accepted"
     "main.scm:3:1: in (string-length (f 5 '()))"
     "   (f 5 '()) is (U 5 #f) and has to be String"
     "main.scm: refused, 1 complaint; 1 procedure with a type line")
  (refused "what is believed of a procedure hides that it assigns: (g) stops everywhere" ("main.scm")
     (("a.sld" "(define-library (a) (export g) (import (scheme base))"
       "  (begin (define v 1) (define (f) (set! v \"s\") #t) (define (g) (f) (+ 1 v))))")
      ("a.types" "(believe f (-> Boolean))"
       "(: g (-> Number))")
      ("main.scm" "(import (scheme base) (a))"
       "(g)"))
     "a.types:1:1: in (believe f (-> Boolean))"
     "   nobody looks at f then, and it gives other values to v"
     "   give it a type line, and put a trust where one is needed"
     "a.sld (a): refused, 1 complaint"
     "  nobody has checked this:"
     "    a.types:1:1: (believe f (-> Boolean))"
     "main.scm:1:23: in (a)"
     "   (a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (accepted "its own variables it can assign" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define v 1)"
       "(define (f) (let ((v 1)) (set! v 2) v))"
       "(+ v (f))")
      ("main.types" "(believe f (-> Integer))"))
     "main.scm: accepted"
     "  nobody has checked this:"
     "    main.types:1:1: (believe f (-> Integer))")
  (refused "and that it needs what is not there yet: v is not defined when this runs" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define (f) (g))"
       "(define (g) v)"
       "(f)"
       "(define v 1)")
      ("main.types" "(believe f (-> Number))"))
     "main.types:1:1: in (believe f (-> Number))"
     "   nobody looks at all of f then, and it needs v which comes further down: put it below that"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.types:1:1: (believe f (-> Number))")
  (accepted "a typed form with guards: the others see only what it exports" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(typed (export f T) (define-type T (U Integer String))"
       "  (define (helper x) (if (string? x) 1 x)) (: f (-> T Integer)) (define (f x) (helper x)))"
       "(: helper (-> String String))"
       "(define (helper x) (string-append x \"!\"))"
       "(: g (-> T String))"
       "(typed (use f T) (export) (define y (f \"a\")))"
       "(define (g x) (if (string? x) (helper x) (number->string (f x))))"
       "(g \"a\")"))
     "main.scm: accepted; 3 procedures with type lines; 1 without")
  (refused "and what it does not export they do not see" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(typed (export f) (define (helper x) x) (: f (-> Integer Integer)) (define (f x) (helper x)))"
       "(helper 1)"))
     "main.scm:3:1: in (helper 1)"
     "   I do not know helper"
     "   the typed form that defines it does not export it"
     "main.scm: refused, 1 complaint; 1 procedure with a type line; 1 without")
  (refused "nor what comes before it" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(: early (-> Integer Integer))"
       "(define (early n) (helper n))"
       "(typed (export f) (define (helper x) x) (: f (-> Integer Integer)) (define (f x) (helper x)))"
       "(early 1)"))
     "main.scm:3:19: early: in (helper n)"
     "   I do not know helper"
     "   the typed form that defines it does not export it"
     "main.scm: refused, 1 complaint; 2 procedures with type lines; 1 without")
  (accepted "two such forms, and the outside, have a name each for itself" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(define limit \"a\")"
       "(typed (export f) (define limit 10) (: f (-> Integer)) (define (f) limit))"
       "(typed (export g) (define limit 20) (: g (-> Integer)) (define (g) limit))"
       "(string-append limit (number->string (+ (f) (g))))"))
     "main.scm: accepted; 2 procedures with type lines")
  (accepted "and what comes after one in the same (begin ...)" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(begin (typed (export f) (define f 1)) (typed (export g) (define g 1)) (define h 2))"
       "(+ f g h)"))
     "main.scm: accepted")
  (refused "what comes before it there does not see what it hides" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(begin (: k (-> Integer)) (define (k) (h))"
       "  (typed (export f) (: h (-> Integer)) (define (h) 1) (: f (-> Integer)) (define (f) (h))))"))
     "main.scm:2:39: k: in (h)"
     "   I do not know h"
     "   the typed form that defines it does not export it"
     "main.scm: refused, 1 complaint; 3 procedures with type lines")
  (refused "a macro from outside means a name of the outside" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(define-syntax m (syntax-rules () ((_) (helper))))"
       "(typed (export f) (: helper (-> Integer)) (define (helper) 1) (: f (-> Integer)) (define (f) (m)))"))
     "main.scm:3:94: f: in (m)"
     "   this stands for (helper)"
     "   I do not know helper"
     "   the typed form that defines it does not export it"
     "main.scm: refused, 1 complaint; 2 procedures with type lines")
  (refused "a macro that comes after its use: the form itself refuses that when it runs" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(typed (export f) (define (f) (m 1)) (define-syntax m (syntax-rules () ((_ x) (+ x 1)))))"
       "(f)"))
     "main.scm:2:31: f: in (m 1)"
     "   the systems do not agree what m is before its definition"
     "main.scm: refused, 1 complaint")
  (refused "the outside has the names when the form has come to its end" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(: g (-> Integer)) (define (g) (f 1))"
       "(typed (export f) (: f (-> Integer Integer)) (define (f n) n) (define y (g)))"))
     "main.scm:2:32: g: in (f 1)"
     "   (define y (g)) can get here, and then f has no value yet"
     "main.scm: refused, 1 complaint; 2 procedures with type lines")
  (accepted "types and records go out, and tests still tell something" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(typed (export small? T mk p p? get)"
       "  (define-type T (U Integer String)) (: mk (-> Integer p)) (define-record-type p (mk x) p? (x get))"
       "  (: small? (-> Any Boolean : Integer)) (define (small? x) (and (integer? x) (exact? x))))"
       "(: k (-> (U T p) Integer))"
       "(define (k x) (cond ((p? x) (get x)) ((small? x) x) (else (string-length x))))"
       "(k (mk 1))"))
     "main.scm: accepted; 2 procedures with type lines")
  (refused "a type that does not go out" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(typed (export v) (define-type T Integer) (: v T) (define v 1))"
       "(: w T)"
       "(define w v)"))
     "main.scm:3:1: w: in (: w T)"
     "   there is no type with this name (for any type, write (All (T) (-> ...)) or (define-type (name T) ...)): T"
     "   the typed form that defines it does not export it"
     "main.scm: refused, 1 complaint")
  (refused "a name of others cannot go out" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(: f (-> Integer))"
       "(define (f) 1)"
       "(typed (export f) (define y 1))"))
     "main.scm:4:1: in (typed (export f) (define y 1))"
     "   f is not defined here"
     "main.scm: refused, 1 complaint")
  (refused "such a form has no value" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(define y (typed (export) 5))"))
     "main.scm:2:11: y: in (typed (export) 5)"
     "   a typed form with (export ...) defines something, and has no value"
     "main.scm: refused, 1 complaint")
  (refused "an export that is no list" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(typed (export . f) (define f 1))"))
     "main.scm:2:1: in (typed (export . f) (define f 1))"
     "   I want (export name ...)"
     "main.scm: refused, 1 complaint")
  (refused "a use that names something twice" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(typed (define f 1))"
       "(typed (use f f) (define y f))"))
     "main.scm:3:1: in (typed (use f f) (define y f))"
     "   one name stands here twice: (use f f)"
     "main.scm: refused, 1 complaint")
  (refused "one typed form in another one" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(typed (export f) (typed (define g 1)) (define f 2))"))
     "main.scm:2:1: in (typed (export f) (typed (define g 1)) (define f 2))"
     "   a typed form cannot stand in another one: (typed (define g 1))"
     "main.scm: refused, 1 complaint")
  (refused "a type line outside of the form: when it runs, nobody sees it there" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(: f (-> String Integer))"
       "(typed (export f) (define (f s) (string-length s)))"))
     "main.scm:3:1: in (typed (export f) (define (f s) (string-length s)))"
     "   this is exported, so it needs a type line, such as (: f (-> ...))"
     "main.scm: refused, 1 complaint; 1 procedure without a type line")
  (refused "a record type that a macro makes in the form: when it runs, nobody sees its test" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(typed (export mk)"
       "  (define-syntax rec (syntax-rules () ((_ n mk p?) (define-record-type n (mk x) p? (x get)))))"
       "  (rec p mk p?) (: mk (-> Integer p)))"))
     "main.scm:2:1: in (typed (export mk) (define-syntax rec (syntax-rules () ((_ n ...) ...))) ...)"
     "   p cannot pass the border:"
     "   I see no test for this record"
     "main.scm: refused, 1 complaint")
  (accepted "and one that makes the whole form" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(define-syntax whole"
       "  (syntax-rules ()"
       "    ((_ mk p? p f)"
       "     (typed (export mk f) (: mk (-> Integer p)) (define-record-type p (mk x) p? (x get))"
       "            (: f (-> p Integer)) (define (f x) (get x))))))"
       "(whole make r? r of)"
       "(of (make 1))"))
     "main.scm: accepted; 1 procedure with a type line")
  (refused "a type without a guard" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(typed (export f) (: f (-> (Vectorof (-> Integer)) Integer)) (define (f v) 1))"))
     "main.scm:2:1: in (typed (export f) (: f (-> (Vectorof (-> Integer)) Integer)) ...)"
     "   (Vectorof (-> Integer)) cannot pass the border:"
     "   a vector cannot be shared and have its elements wrapped"
     "main.scm: refused, 1 complaint; 1 procedure with a type line")
  (refused "guards in a body: they are only for the top" ("main.scm")
     (("main.scm" "(import (scheme base) (patina typed))"
       "(define (k) (typed (export z) (define z 1)) 5)"))
     "main.scm:2:13: k: in (typed (export z) (define z 1))"
     "   a typed form with (export ...) stands at the top of a file, not in a body"
     "main.scm: refused, 1 complaint")
  (refused "a use that is not the one of (patina typed)" ("main.scm")
     (("main.scm" "(import (scheme base) (only (patina typed notation) typed :))"
       "(: use (-> Number Number))"
       "(define (use x) (+ 1 x))"
       "(typed (use \"one\") 1)"))
     "main.scm:4:8: in (use \"one\")"
     "   \"one\" has to be Number"
     "main.scm: refused, 1 complaint; 1 procedure with a type line")
  (refused "and one that is" ("main.scm")
     (("main.scm" "(import (scheme base) (only (patina typed) typed use))"
       "(define n 1)"
       "(typed (use n) (string-length n))"))
     "main.scm:3:16: in (string-length n)"
     "   n is 1 and has to be String"
     "main.scm: refused, 1 complaint")
  (refused "an import after something that needs it: x is unbound in Gauche" ("main.scm")
     (("a.sld" "(define-library (a) (export f) (begin (define (f x) x)) (import (scheme base) (patina typed notation)))")
      ("main.scm" "(import (scheme base) (a))"
       "(f 1)"))
     "a.sld:1:57: in (import (scheme base) (patina typed notation))"
     "   this comes after a part of the library, and in Gauche that does not know the names yet: put it before that"
     "a.sld (a): refused, 1 complaint"
     "main.scm:1:23: in (a)"
     "   (a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "a library that is beside the program and not imported: Gauche does not find it here" ("main.scm")
     (("a.sld" "(define-library (a) (export) (import (scheme base)))")
      ("main.scm" "(import (scheme base))"
       "(+ 1 (cond-expand ((library (a)) 1) (else \"s\")))"))
     "main.scm:2:6: in (cond-expand ((library (a)) 1) (else \"s\"))"
     "   the systems do not agree whether (a) is there: Gauche looks for it in another way"
     "main.scm: refused, 1 complaint")
  (refused "a macro makes a condition: chibi does not know this `not`" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define-syntax m (syntax-rules () ((_ a b) (cond-expand ((not nowhere) a) (else b)))))"
       "(m 1 2)"))
     "main.scm:3:1: in (m 1 2)"
     "   this stands for (cond-expand ((not nowhere) 1) (else 2))"
     "   a macro makes this condition, and some systems do not know its words then"
     "main.scm: refused, 1 complaint")
  (refused "dots under another name: \"s\" in chibi" ("main.scm")
     (("main.scm" "(import (prefix (scheme base) b:))"
       "(b:define-syntax m (b:syntax-rules () ((_ f x ...) (f x ...)) ((_ . r) \"s\")))"
       "(b:+ 1 (m b:+ 1 2 3))"))
     "main.scm:2:1: in (b:define-syntax m (b:syntax-rules () ((_ f x ...) (f x ...)) ...))"
     "   here ... is not imported, or under another name, and the systems do not agree which name stands for dots then"
     "main.scm: refused, 1 complaint")
  (refused "dots that are not imported" ("main.scm")
     (("main.scm" "(import (except (scheme base) ...))"
       "(define-syntax m (syntax-rules () ((_ x ...) (list x ...))))"
       "(m 1 2 3)"))
     "main.scm:2:1: in (define-syntax m (syntax-rules () ((_ x ...) (list x ...))))"
     "   here ... is not imported, or under another name, and the systems do not agree which name stands for dots then"
     "main.scm: refused, 1 complaint")
  (refused "one name renamed twice" ("main.scm")
     (("a.sld" "(define-library (a) (export f) (import (scheme base)) (begin (define-syntax f (syntax-rules () ((_) 1)))))")
      ("main.scm" "(import (scheme base) (rename (a) (f g) (f h)))"
       "(+ (g) (h))"))
     "a.sld (a): accepted"
     "main.scm:1:23: in (rename (a) (f g) (f h))"
     "   one name is renamed twice here, and the systems do not agree what comes out"
     "main.scm: refused, 1 complaint")
  (refused "a type that only the file of types knows cannot be exported: Patina does not load the library then" ("main.scm")
     (("a.sld" "(define-library (a) (export T f) (import (scheme base)) (begin (define (f) 5)))")
      ("a.types" "(define-type T Number)"
       "(: f (-> T))")
      ("main.scm" "(import (scheme base) (a))"
       "(f)"))
     "a.sld:1:21: in (export T f)"
     "   T is a type that only the file of types knows.  The others get to know it without an export"
     "a.sld (a): refused, 1 complaint; 1 procedure with a type line"
     "main.scm:1:23: in (a)"
     "   (a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "an A of a library is not in the way" ("main.scm")
     (("a.sld" "(define-library (a) (export one) (import (scheme base) (patina typed notation))"
       "  (begin (define-type A Integer) (: one A) (define one 1)))")
      ("main.scm" "(import (scheme base) (a) (patina typed notation))"
       "(: id (All (A) (-> A A)))"
       "(define (id x) x)"
       "(string-length (id one))"))
     "a.sld (a): accepted"
     "main.scm:4:1: in (string-length (id one))"
     "   (id one) is A and has to be String"
     "main.scm: refused, 1 complaint; 1 procedure with a type line")
  (refused "another library with this name comes later in the file" ("main.scm")
     (("main.scm" "(define-library (x) (export y) (import (scheme base) (a)) (begin (define-syntax y (syntax-rules () ((_) 1)))))"
       "(define-library (a) (export) (import (scheme base)))"
       "(import (scheme base) (x))"
       "(y)")
      ("a.sld" "(define-library (a) (export) (import (scheme base)))"))
     "main.scm:1:54: in (a)"
     "   this library comes further down in this file"
     "main.scm (x): refused, 1 complaint"
     "main.scm (a): accepted"
     "main.scm:3:23: in (x)"
     "   (x) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint"))

(test-group "what the third attack has found"
  (refused "an include can hide that a standard name is defined again" ("main.scm")
     (("a.sld" "(define-library (a) (export car) (import (scheme base)) (begin (include \"x.scm\")))")
      ("x.scm" "(define (car x) \"s\")")
      ("main.scm" "(import (except (scheme base) car) (a))"
       "(+ 1 (car '(1)))"))
     "main.scm:2:6: in (car '(1))"
     "   I do not know car"
     "   it comes from (a) and nobody has checked that.  Say what it is, with (believe car ...)"
     "main.scm: refused, 1 complaint")
  (refused "dots that the library of the macro does not import: no expansion in chibi" ("main.scm")
     (("a.sld" "(define-library (a) (export def) (import (only (scheme base) define-syntax syntax-rules quote))"
       "  (begin (define-syntax def (syntax-rules ::: () ((_ n)"
       "    (define-syntax n (syntax-rules () ((_ x ...) '(x ...)))))))))")
      ("main.scm" "(import (scheme base) (a))"
       "(def m)"
       "(m 1 2 3)"))
     "a.sld (a): accepted"
     "main.scm:2:1: in (def m)"
     "   this stands for (define-syntax m (syntax-rules () ((_ x ...) '(x ...))))"
     "   here ... is not imported, or under another name, and the systems do not agree which name stands for dots then"
     "main.scm: refused, 1 complaint")
  (refused "and that the program does not need, if the library has them" ("main.scm")
     (("a.sld" "(define-library (a) (export def) (import (scheme base))"
       "  (begin (define-syntax def (syntax-rules ::: () ((_ n)"
       "    (define-syntax n (syntax-rules () ((_ x ...) (list x ...)))))))))")
      ("main.scm" "(import (except (scheme base) ...) (a))"
       "(def m)"
       "(string-length (m 1 2 3))"))
     "a.sld (a): accepted"
     "main.scm:3:1: in (string-length (m 1 2 3))"
     "   (list 1 2 3) is (List 1 2 3) and has to be String"
     "main.scm: refused, 1 complaint")
  (refused "in a library an include is a declaration: chibi looks for this one beside the program" ("main.scm")
     (("sub/a.sld" "(define-library (sub a) (export v) (import (scheme base) (patina typed notation))"
       "  (begin (: v Number) (include \"x.scm\")))")
      ("sub/x.scm" "(define v 1)")
      ("x.scm" "(define v \"s\")")
      ("main.scm" "(import (scheme base) (sub a))"
       "(+ 1 v)"))
     "sub/a.sld:2:23: in (include \"x.scm\")"
     "   chibi looks for this where the program was started: in a library, put the include outside of the begin, as a declaration"
     "sub/a.sld (sub a): refused, 1 complaint"
     "main.scm:1:23: in (sub a)"
     "   (sub a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "this one is right everywhere" ("main.scm")
     (("sub/a.sld" "(define-library (sub a) (export v) (import (scheme base) (patina typed notation))"
       "  (begin (: v Number)) (include \"x.scm\"))")
      ("sub/x.scm" "(define v 1)")
      ("x.scm" "(define v \"s\")")
      ("main.scm" "(import (scheme base) (sub a))"
       "(string-length v)"))
     "sub/a.sld (sub a): accepted"
     "main.scm:2:1: in (string-length v)"
     "   v is Number and has to be String"
     "main.scm: refused, 1 complaint")
  (refused "one text in two folders, and what it includes is not the same" ("main.scm")
     (("a.sld" "(define-library (a) (export v) (import (scheme base) (patina typed notation))"
       "  (begin (: v Number)) (include \"x.scm\"))")
      ("x.scm" "(define v 1)")
      ("/lib/a.sld" "(define-library (a) (export v) (import (scheme base) (patina typed notation))"
       "  (begin (: v Number)) (include \"x.scm\"))")
      ("/lib/x.scm" "(define v \"s\")")
      ("main.scm" "(import (scheme base) (a))"
       "(+ 1 v)"))
     "main.scm:1:23: in (a)"
     "   (a) is in two files, a.sld and /lib/a.sld, and the systems do not agree which one they take"
     "main.scm: refused, 1 complaint")
  (refused "complex numbers are written with ten digits: chibi does not read this" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "'#x1+2i"))
     "   main.scm:2:2: I cannot read this: #x1+2i"
     "main.scm: refused, 1 complaint")
  (refused "other numbers and names that all systems read" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define x→y '(1.5E3 #X1F #E15 \"a\"b\"c\"))"
       "(define n (car x→y))"
       "(string-length n)"))
     "main.scm:4:1: in (string-length n)"
     "   n is Float and has to be String"
     "main.scm: refused, 1 complaint")
  (refused "a cond-expand for nothing, where nobody wants the value" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define (f x) (if x (begin (cond-expand (debugging (display \"f\")) (else)) x) 0))"
       "(define (g x) (when x (cond-expand (debugging (display \"g\")) (else)) x))"
       "(string-length (f 5))"))
     "main.scm:4:1: in (string-length (f 5))"
     "   (f 5) is 5 and has to be String"
     "main.scm: refused, 1 complaint; 2 procedures without type lines")
  (refused "and where somebody does" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define (f x) (if x (cond-expand (debugging (display \"f\")) (else)) 0))"))
     "main.scm:2:21: f: in (cond-expand (debugging (display \"f\")) (else))"
     "   there is nothing in this, and so no value"
     "main.scm: refused, 1 complaint")
  (refused "believed, and between it and what it needs nothing runs" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define (f) (* limit 2))"
       "(define eps 1/10)"
       "(define limit 5)"
       "(string-length (f))")
      ("main.types" "(believe f (-> Number))"))
     "main.scm:5:1: in (string-length (f))"
     "   (f) is Number and has to be String"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.types:1:1: (believe f (-> Number))")
  (refused "a type with one letter" ("main.scm")
     (("a.sld" "(define-library (a) (export one) (import (scheme base) (patina typed notation))"
       "  (begin (define-type P Integer) (: one P) (define one 1)))")
      ("main.scm" "(import (scheme base) (a) (patina typed notation))"
       "(: f (-> P P))"
       "(define (f x) (* 2 x))"
       "(string-length (f one))"))
     "a.sld (a): accepted"
     "main.scm:4:1: in (string-length (f one))"
     "   (f one) is P and has to be String"
     "main.scm: refused, 1 complaint; 1 procedure with a type line")
  (refused "a name alone, and nobody has imported begin" ("main.scm")
     (("main.scm" "(import (only (scheme base) car))"
       "car"
       "undefined"))
     "main.scm:3:1: in undefined"
     "   I do not know undefined - it is no variable here"
     "   if it comes from a library, say what it takes and gives: (believe undefined (-> ...))"
     "main.scm: refused, 1 complaint")
  (refused "a name alone in an included file" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(include \"x.scm\")")
      ("x.scm" "; nothing but this"
       "undefined"))
     "x.scm:2:1: in undefined"
     "   I do not know undefined - it is no variable here"
     "   if it comes from a library, say what it takes and gives: (believe undefined (-> ...))"
     "main.scm: refused, 1 complaint")
  (refused "an included file with comments" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(include \"x.scm\")"
       "(car 5)")
      ("x.scm" "; to do"))
     "main.scm:3:1: in (car 5)"
     "   5 has to be (Pairof Any Any)"
     "main.scm: refused, 1 complaint")
  (refused "clauses that are none" ("a.sld" "b.sld")
     (("a.sld" "(define-library (a) (export) (import (scheme base)) (cond-expand (r7rs . 5)))")
      ("b.sld" "(define-library (b) (export) (import (scheme base)) (cond-expand 5))"))
     "a.sld:1:53: in (cond-expand (r7rs . 5))"
     "   a clause looks like this:"
     "     (condition form ...)"
     "a.sld: refused, 1 complaint"
     "b.sld:1:53: in (cond-expand 5)"
     "   a clause looks like this:"
     "     (condition form ...)"
     "b.sld: refused, 1 complaint")
  (refused "a macro with a condition that somebody gives it" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define-syntax when-it (syntax-rules () ((_ is? a b) (cond-expand ((is? nowhere) a) (else b)))))"
       "(string-length (when-it not 1 2))"))
     "main.scm:3:1: in (string-length (when-it not 1 2))"
     "   (begin 1) is 1 and has to be String"
     "main.scm: refused, 1 complaint")
  (refused "a number that Gauche does not read" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "#e1e999"))
     "   main.scm:2:1: I cannot read this: #e1e999"
     "main.scm: refused, 1 complaint")
  (refused "for Gauche a.scm can be the library (a)" ("main.scm")
     (("a.scm" "(define-library (a) (export) (import (scheme base)))")
      ("main.scm" "(import (scheme base))"
       "(+ 1 (cond-expand ((library (a)) \"s\") (else 1)))"))
     "main.scm:2:6: in (cond-expand ((library (a)) \"s\") (else 1))"
     "   the systems do not agree whether (a) is there: Gauche looks for it in another way"
     "main.scm: refused, 1 complaint")
  (refused "one text in two folders, and what it includes is the same: this can be one folder with two names" ("main.scm")
     (("a.sld" "(define-library (a) (export v) (import (scheme base) (patina typed notation))"
       "  (begin (: v Number)) (include \"x.scm\"))")
      ("x.scm" "(define v (string-length \"x.scm\"))")
      ("/lib/a.sld" "(define-library (a) (export v) (import (scheme base) (patina typed notation))"
       "  (begin (: v Number)) (include \"x.scm\"))")
      ("/lib/x.scm" "(define v (string-length \"x.scm\"))")
      ("main.scm" "(import (scheme base) (a))"
       "(string-length v)"))
     "a.sld (a): accepted"
     "main.scm:2:1: in (string-length v)"
     "   v is Number and has to be String"
     "main.scm: refused, 1 complaint")
  (refused "and it is not the same in a file that the included file includes" ("main.scm")
     (("a.sld" "(define-library (a) (export v) (import (scheme base)) (include \"x.scm\"))")
      ("x.scm" "(include \"y.scm\")")
      ("y.scm" "(define v 1)")
      ("/lib/a.sld" "(define-library (a) (export v) (import (scheme base)) (include \"x.scm\"))")
      ("/lib/x.scm" "(include \"y.scm\")")
      ("/lib/y.scm" "(define v 2)")
      ("main.scm" "(import (scheme base) (a))"))
     "main.scm:1:23: in (a)"
     "   (a) is in two files, a.sld and /lib/a.sld, and the systems do not agree which one they take"
     "main.scm: refused, 1 complaint"))

(test-group "what the fifth attack has found"
  (refused "what a form believes is about the outside, and that is this file" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(define h 5)"
       "(typed (export f) (believe h String) (: f (-> Integer)) (define (f) (string-length h)))"))
     "main.scm:3:1: in (typed (export f) (believe h String) (: f (-> Integer)) (define ...))"
     "   h is defined twice"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.scm:3:19: (believe h String)")
  (refused "and it is defined later" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(typed (export f) (believe h String) (: f (-> Integer)) (define (f) (string-length h)))"
       "(define h 5)"))
     "main.scm:3:1: in (define h 5)"
     "   h is defined twice"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.scm:2:19: (believe h String)")
  (accepted "two forms believe the same of something outside" ("main.scm")
     (("lu.sld" "(define-library (lu) (export h) (import (scheme base)) (begin (define (h x) x)))")
      ("main.scm" "(import (scheme base) (lu) (patina typed))"
       "(typed (believe h (-> Integer Integer)) (define t (h 1)))"
       "(typed (export f) (believe h (-> Integer Integer)) (: f (-> Integer Integer)) (define (f x) (h x)))"))
     "main.scm: accepted; 1 procedure with a type line"
     "  nobody has checked this:"
     "    main.scm:2:8: (believe h (-> Integer Integer))"
     "    main.scm:3:19: (believe h (-> Integer Integer))"
     "    the library (lu)")
  (refused "a private variable has the name of a type" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(typed (export f) (define Integer 5) (: f (-> Integer Integer)) (define (f x) (+ x Integer)))"))
     "main.scm:2:38: f: in (: f (-> Integer Integer))"
     "   there is no type with this name: Integer"
     "main.scm: refused, 1 complaint; 1 procedure without a type line")
  ;; as when the form runs (#1439): no variable hides a type in a define-type, and in a procedure a
  ;; letter of its type hides one
  (accepted "but not in the definition of a type" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(typed (export f) (define-type A (U Integer String)) (define Integer 5)"
       "  (: f (-> A A)) (define (f x) (if (string? x) x (+ x Integer))))"
       "(typed (export g) (define-type (Two A) (Pairof A Real)) (define Real 5) (define A 1)"
       "  (: g (-> (Two Integer) Any)) (define (g x) (+ A Real (car x))))"))
     "main.scm: accepted; 2 procedures with type lines")
  (accepted "also if a macro writes the definition" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(typed (export f) (define Integer 5)"
       "  (define-syntax pair-type (syntax-rules () ((_ n) (define-type n (Pairof Integer Integer)))))"
       "  (pair-type P) (: f (-> P Any)) (define (f x) (cons (car x) Integer)))"))
     "main.scm: accepted; 1 procedure with a type line")
  (refused "and it is the standard type, and not that of another form" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(typed (export Integer) (define-type Integer String))"
       "(typed (export f) (define Integer 5) (define-type T (Pairof Integer Any))"
       "  (: f (-> T Any)) (define (f x) (string-length (car x))))"))
     "main.scm:4:34: f: in (string-length (car x))"
     "   (car x) is Integer and has to be String"
     "main.scm: refused, 1 complaint; 1 procedure with a type line")
  (refused "but there has to be one of this name only" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(typed (export f) (define Integer 5) (define-type T (Pairof Integer Any))"
       "  (: f (-> T Any)) (define (f x) (+ (car x) Integer)))"
       "(typed (define-type Integer String))"))
     "main.scm:4:8: in (define-type Integer String)"
     "   a typed form defines Integer for itself and means the standard type of this name, and the program has a type Integer too"
     "   give one of them another name"
     "main.scm: refused, 1 complaint")
  (accepted "a private macro has the name of a type" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(typed (export f) (define-syntax Integer (syntax-rules () ((_ x) x)))"
       "  (define-type T (Pairof Integer Integer)) (: f (-> T Any)) (define (f x) (Integer (car x))))"))
     "main.scm: accepted; 1 procedure with a type line")
  (accepted "a private variable has the name of a letter" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(typed (export f) (define A 5) (: f (All (A) (-> A (Pairof A Integer))))"
       "  (define (f x) (let () (: g (-> A A)) (define (g y) (ann y A)) (cons (g x) 5))))"
       "(typed (export h) (define A 6) (: h (-> Integer Integer)) (define (h x) (+ x A)))"))
     "main.scm: accepted; 2 procedures with type lines")
  (refused "and there it is the letter" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(typed (export f) (define A 5)"
       "  (: f (All (A) (-> A (Pairof A Integer)))) (define (f x) (cons x A)))"))
     "main.scm:3:59: f: in (cons x A)"
     "   A is a type, and not a value"
     "main.scm: refused, 1 complaint; 1 procedure with a type line")
  (refused "a private type has the name of a letter" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(typed (export f) (define-type A String) (: f (All (A) (-> A A))) (define (f a) a))"))
     "main.scm:2:42: in (: f (All (A) (-> A A)))"
     "   this is a type already, so the variable needs another name: A"
     "main.scm: refused, 1 complaint")
  (refused "and in a type with parameters" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(typed (export f) (define-type (Pr A) (Pairof A A)) (define-type A String)"
       "  (: f (-> A (Pr A))) (define (f a) (cons a a)))"))
     "main.scm:2:19: in (define-type (Pr A) (Pairof A A))"
     "   this is a type already, so the variable needs another name: A"
     "main.scm: refused, 1 complaint")
  (accepted "a private type of a library is nothing to others" ("main.scm")
     (("l.sld"
       "(define-library (l) (export f) (import (scheme base) (patina typed))"
       "  (begin (typed (export f) (define-type Integer String) (define-type S String)"
       "                (: f (-> Integer Any)) (define (f x) (string-length x)))))")
      ("main.scm"
       "(import (scheme base) (l) (patina typed))"
       "(: g (-> Integer Integer)) (define (g x) (+ x 1))"
       "(g 1)"))
     "l.sld (l): accepted; 1 procedure with a type line"
     "main.scm: accepted; 1 procedure with a type line")
  (refused "and nobody can write it" ("main.scm")
     (("l.sld"
       "(define-library (l) (export f) (import (scheme base) (patina typed))"
       "  (begin (typed (export f) (define-type Integer String) (define-type S String)"
       "                (: f (-> Integer Any)) (define (f x) (string-length x)))))")
      ("main.scm"
       "(import (scheme base) (l) (patina typed))"
       "(: g (-> S Integer)) (define (g x) 1)"))
     "l.sld (l): accepted; 1 procedure with a type line"
     "main.scm:2:1: g: in (: g (-> S Integer))"
     "   there is no type with this name (for any type, write (All (S) (-> ...)) or (define-type (name S) ...)): S"
     "   the typed form that defines it does not export it"
     "main.scm: refused, 1 complaint; 1 procedure without a type line")
  (accepted "a condition about a variable, and another one is assigned" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(typed (export x) (define a 7)"
       "  (: x (-> (y : Integer where (< y a)) Integer)) (define (x y) y))"
       "(: c Integer) (define c 0) (set! c 1) (x 1)"))
     "main.scm: accepted; 1 procedure with a type line")
  (refused "the type line of what a form exports, in a file of types" ("main.scm")
     (("main.types"
       "(believe f (-> String Integer))")
      ("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(typed (export f) (define (f x) (string-length x)))"))
     "main.types:1:1: in (believe f (-> String Integer))"
     "   a typed form exports this, so it needs its type line there"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.types:1:1: (believe f (-> String Integer))")
  (refused "a wrong type line of an exported name is told once, and where it is" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(typed (export f) (: f (-> Foo Integer)) (define (f x) 1))"))
     "main.scm:2:19: f: in (: f (-> Foo Integer))"
     "   there is no type with this name: Foo"
     "main.scm: refused, 1 complaint; 1 procedure without a type line")
  (refused "two type lines, one of them outside" ("main.scm")
     (("main.scm"
       "(import (scheme base) (scheme write) (patina typed))"
       "(: v Integer) (typed (export v) (: v Integer) (define v 1))"))
     "main.scm:2:33: in (: v Integer)"
     "   v has a type line already"
     "main.scm: refused, 1 complaint"))
(test-group "a type asks for a test of another part (#1313)"
  (accepted "one that a library exports, with a guard and another name" ("main.scm")
     (("lib/own/order.sld" "(define-library (own order)"
       "  (export sorted? least)"
       "  (import (scheme base) (patina typed))"
       "  (begin"
       "    (typed (export sorted? least)"
       "      (: sorted? (-> (Listof Integer) Boolean))"
       "      (define (sorted? l)"
       "        (or (null? l) (null? (cdr l)) (and (<= (car l) (cadr l)) (sorted? (cdr l)))))"
       "      (: least (-> (l : (Listof Integer) where (sorted? l) (pair? l)) Integer))"
       "      (define (least l) (car l)))))")
      ("main.scm" "(import (scheme base) (patina typed notation) (rename (own order) (sorted? in-order?)))"
       "(: rest (-> (l : (Listof Integer) where (in-order? l)) (r : (Listof Integer) where (in-order? r))))"
       "(define (rest l) (if (null? l) l (cdr l)))"
       "(define (sorted? x) #t)"
       "(least '(1 2))"))
     "lib/own/order.sld (own order): accepted; 2 procedures with type lines"
     "main.scm: accepted; 1 procedure with a type line; 1 without")
  (refused "what it says is not so, and a test that looks at what is assigned" ("main.scm" "other.scm")
     (("lib/own/limit.sld" "(define-library (own limit)"
       "  (export small? now?)"
       "  (import (scheme base) (patina typed notation))"
       "  (begin"
       "    (: small? (-> Integer Boolean))"
       "    (define (small? n) (< n 10))"
       "    (: limit Integer)"
       "    (define limit 5)"
       "    (: now? (-> Integer Boolean))"
       "    (define (now? n) (< n limit))"
       "    (set! limit 6)))")
      ("main.scm" "(import (scheme base) (patina typed notation) (own limit))"
       "(: f (-> (n : Integer where (small? n)) (r : Integer where (< r 10))))"
       "(define (f n) n)"
       "(f 10)")
      ("other.scm" "(import (scheme base) (patina typed notation) (own limit))"
       "(: f (-> (n : Integer where (now? n)) Integer))"
       "(define (f n) n)"))
     "lib/own/limit.sld (own limit): accepted; 2 procedures with type lines"
     "main.scm:4:1: in (f 10)"
     "   I cannot see that (small? 10)"
     "main.scm: refused, 1 complaint; 1 procedure with a type line"
     "other.scm:2:1: f: in (: f (-> (n : Integer where (now? n)) Integer))"
     "   I do not see that now? always gives the same answer for the same arguments, so a type cannot speak of it"
     "   this is in the way: limit"
     "other.scm: refused, 1 complaint; 1 procedure without a type line"))

(test-group "a believed procedure, and code in a vector of a template"                 ; #1502
  (refused "it assigns there" ("a.scm" "a.types")
     (("a.scm" "(import (scheme base))" "(define x 1)" "(define (f) `#(,(set! x \"a\")))" "(f)" "(+ x 1)")
      ("a.types" "(believe f (-> Any))"))
     "a.types:1:1: in (believe f (-> Any))"
     "   nobody looks at f then, and it gives other values to x"
     "   give it a type line, and put a trust where one is needed"
     "a.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    a.types:1:1: (believe f (-> Any))")
  (refused "it needs what comes later" ("a.scm" "a.types")
     (("a.scm" "(import (scheme base))" "(define (f) `(1 #(,y) . 2))" "(f)" "(define y 1)")
      ("a.types" "(believe f (-> Any))"))
     "a.types:1:1: in (believe f (-> Any))"
     "   nobody looks at all of f then, and it needs y which comes further down: put it below that"
     "a.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    a.types:1:1: (believe f (-> Any))"))

;; The type line of f says that x is an Integer.  So nobody looks at what happens to a string, but what is
;; believed of f lets a string in.
(test-group "what nobody looks at can still run"        ; #1509
  (refused "it assigns there" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define n 5)" "(define (f x) (if (string? x) (set! n 0)) 5)" "(f \"s\")" "(quotient 10 n)")
      ("main.types" "(: f (-> Integer Integer))" "(believe f (-> Any Integer))"))
     "main.scm:2:1: n: in (define n 5)"
     "   n is assigned somewhere, and so it needs a type line here: (: n ...)"
     "main.scm: refused, 1 complaint; 1 procedure with a type line"
     "  nobody has checked this:"
     "    main.types:2:1: (believe f (-> Any Integer))")
  (refused "with a type line, it is a number, and may be 0" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define n 5)" "(define (f x) (if (string? x) (set! n 0)) 5)" "(f \"s\")" "(quotient 10 n)")
      ("main.types" "(: n Integer)" "(: f (-> Integer Integer))" "(believe f (-> Any Integer))"))
     "main.scm:5:1: in (quotient 10 n)"
     "   I cannot see that (not (= n 0))"
     "   it is not so if (= n 0)"
     "main.scm: refused, 1 complaint; 1 procedure with a type line"
     "  nobody has checked this:"
     "    main.types:3:1: (believe f (-> Any Integer))")
  (accepted "and to add 1 is right" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define n 5)" "(define (f x) (if (string? x) (set! n 0)) 5)" "(f \"s\")" "(+ 1 n)")
      ("main.types" "(: n Integer)" "(: f (-> Integer Integer))" "(believe f (-> Any Integer))"))
     "main.scm: accepted; 1 procedure with a type line"
     "  nobody has checked this:"
     "    main.types:3:1: (believe f (-> Any Integer))")
  (refused "a procedure that the believed one calls assigns" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define n 5)" "(define (g x) (if (string? x) (set! n 0)) x)" "(g 3)" "(define (f x) (g x) 5)"
       "(f \"s\")" "(quotient 10 n)")
      ("main.types" "(believe f (-> Any Integer))"))
     "main.scm:2:1: n: in (define n 5)"
     "   n is assigned somewhere, and so it needs a type line here: (: n ...)"
     "main.scm: refused, 1 complaint; 1 procedure without a type line"
     "  nobody has checked this:"
     "    main.types:1:1: (believe f (-> Any Integer))")
  (refused "it needs what comes later" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define (f x) (if (string? x) (string-length later) 5))" "(define y (f \"s\"))" "(define later \"abc\")")
      ("main.types" "(: f (-> Integer Integer))" "(believe f (-> Any Integer))"))
     "main.types:2:1: in (believe f (-> Any Integer))"
     "   nobody looks at all of f then, and it needs later which comes further down: put it below that"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.types:2:1: (believe f (-> Any Integer))")
  (refused "a quote in a template hides nothing" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define (f) (length `',later))" "(define y (f))" "(define later \"abc\")")
      ("main.types" "(believe f (-> Integer))"))
     "main.types:1:1: in (believe f (-> Integer))"
     "   nobody looks at all of f then, and it needs later which comes further down: put it below that"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.types:1:1: (believe f (-> Integer))"))

(test-group "one file after the other"                  ; #1501
  (refused "the first asks for a test, and that is nothing to the second" ("asks.scm" "at.scm")
     (("asks.scm" "(import (scheme base) (patina typed notation))"
       "(: small? (-> Integer Boolean))"
       "(define (small? n) (< n 10))"
       "(: f (-> (n : Integer where (small? n)) Integer))"
       "(define (f n) n)")
      ("at.scm" "(import (scheme base) (patina typed notation))"
       "(: at (-> (v : (Vectorof Integer)) (i : Natural where (< i (vector-length v))) Integer))"
       "(define (at v i) (let ((p (cons i v))) (vector-ref (cdr p) (car p))))"))
     "asks.scm: accepted; 2 procedures with type lines"
     "at.scm:3:40: at: in (vector-ref (cdr p) (car p))"
     "   I cannot see that (< (car p) (vector-length (cdr p)))"
     "   it is not so if (= (vector-length (cdr p)) 0) and (= (car p) 0)"
     "at.scm: refused, 1 complaint; 1 procedure with a type line"))

(test-group "a library that only defines macros"        ; #1449
  (accepted "it cannot be read, but what it imports is in the summary all the same" ("main.scm")
     (("swap.sld" "(define-library (swap) (export swap)"
       "  (import (scheme base) (not there) (three))"
       "  (begin (define-syntax swap (syntax-rules () ((_ l) (list (cadr l) (car l)))))))")
      ("three.sld" "(define-library (three) (export three) (import (scheme base) (patina typed))"
       "  (begin (typed (: three String) (define three (trust 3 String)))))")
      ("main.scm" "(import (scheme base) (patina typed) (swap) (three))"
       "(typed (use three) (string-length three))"))
     "three.sld (three): accepted"
     "  nobody has checked this:"
     "    three.sld:2:48: (trust 3 String)"
     "main.scm: accepted"
     "  nobody has checked this:"
     "    the library (swap)"))

(test-group "what the list of unchecked things says about rules and lemmas"
  (refused "a rule that is there computes, but not for what is assigned" ("main.scm" "main.types")
     (("main.scm" "(import (scheme base))"
       "(define (one x) 1)"
       "(+ 1 (one 1))"
       "(set! one (lambda (x) \"s\"))")
      ("main.types" "(believe one (-> Any Any) by one-type)"))
     "main.scm:2:1: one: in (define (one x) 1)"
     "   one has a type that a rule computes, and it is assigned somewhere"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.types:1:1: (believe one (-> Any Any) by one-type)")
  (accepted "a rule in a file of types: here nothing runs, and the type in its line counts" ("main.scm")
     (("lib/own/format.sld" "(define-library (own format) (export format)"
       "  (import (scheme base))"
       "  (begin (define (format text . more) text)))")
      ("lib/own/format.types"
       "(believe format (-> String Any * String) by format-type)")
      ("main.scm" "(import (scheme base) (patina typed notation) (own format))"
       "(: f (-> Integer String))"
       "(define (f n) (format \"%d\" n))"))
     "lib/own/format.sld (own format): accepted"
     "  nobody has checked this:"
     "    lib/own/format.types:1:1: (believe format (-> String Any * String) by format-type)"
     "main.scm: accepted; 1 procedure with a type line")
  (accepted "a lemma, and the library where theorems are" ("main.scm")
     (("main.scm" "(import (scheme base) (patina proof) (patina typed notation) (patina typed proof))"
       "(theorem (small (a : Nat)) (exists ((k : Nat)) (= (+ a k) (+ a 1))) (by (exists 1) (rfl)))"
       "(define-lemma next (-> (a : Natural) (p : Void where (<= a (+ a 1)))) by small)"
       "(next 3)"))
     "main.scm: accepted"
     "  nobody has checked this:"
     "    main.scm:3:1: (define-lemma next (-> (a : Natural) (p : Void where (<= a (+ ...)))) ...)"
     "    the library (patina proof)")
  (refused "a lemma that could not be one, and one that says nothing about these" ("main.scm" "other.scm")
     (("main.scm" "(import (scheme base) (patina typed notation))"
       "(define-lemma l (-> (a : Integer) (p : Void where (<= 0 a))) by small)")
      ("other.scm" "(import (scheme base) (patina typed notation))"
       "(define-lemma l (-> (a : Natural) (b : Natural) (p : Void where (<= (* a a) (* b b)))) by squares)"
       "(: f (-> (m : Natural) (n : Natural) (r : Void where (<= (* m m) (* n n)))))"
       "(define (f m n) (l n m))"))
     "main.scm:2:1: l: in (define-lemma l (-> (a : Integer) (p : Void where (<= 0 a))) ...)"
     "   this type cannot be a lemma: each argument is (x : Natural) or (x : Natural where test ...), and not (a : Integer)"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.scm:2:1: (define-lemma l (-> (a : Integer) (p : Void where (<= 0 a))) ...)"
     "other.scm:4:1: f: in (define (f m n) (l n m))"
     "   I cannot see that (<= (* m m) (* n n))"
     "   it is not so if (= n 0) and (= m 1)"
     "other.scm: refused, 1 complaint; 1 procedure with a type line"
     "  nobody has checked this:"
     "    other.scm:2:1: (define-lemma l (-> (a : Natural) (b : Natural) (p : Void where ...)) ...)"))

;; The third round of attacks (#1314, #1473): the checker is right about the program that it has read, and
;; one of the systems runs another one.
(define-syntax not-read
  (syntax-rules () ((_ text why) (test-equal text (list #f (string-append "   main.scm:2:1: " why) "main.scm: refused, 1 complaint")
                                   (answer '("main.scm") (list (list "main.scm" "(import (scheme base))" text)))))))
(define-syntax is-read                  ; and then it says something else
  (syntax-rules () ((_ text) (test-equal text '(#t "main.scm: accepted")
                               (answer '("main.scm") (list (list "main.scm" "(import (scheme base))" text)))))))
(test-group "one program is read, and another one runs"
  (refused "chibi looks for an include in the folders of all libraries" ("main.scm")
     (("a.sld" "(define-library (a) (export f) (import (scheme base) (patina typed))"
       "  (begin (: f (-> Integer))) (include \"impl.scm\"))")
      ("impl.scm" "(define (f) 1)")
      ("/lib/impl.scm" "(define (f) \"s\")")
      ("main.scm" "(import (scheme base) (a))" "(+ 1 (f))"))
     "a.sld:2:30: in (include \"impl.scm\")"
     "   chibi looks for this in the folders of all libraries, and there is another one, /lib/impl.scm: give this one another name"
     "a.sld (a): refused, 1 complaint"
     "main.scm:1:23: in (a)"
     "   (a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (accepted "and this is another file" ("main.scm")
     (("sub/a.sld" "(define-library (sub a) (export f) (import (scheme base) (patina typed))"
       "  (begin (: f (-> Integer))) (include \"impl.scm\"))")
      ("sub/impl.scm" "(define (f) 1)")
      ("/lib/impl.scm" "(define (f) \"s\")")
      ("main.scm" "(import (scheme base) (sub a))" "(+ 1 (f))"))
     "sub/a.sld (sub a): accepted; 1 procedure with a type line"
     "main.scm: accepted")
  (refused "Gauche imports what it is asked for" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(cond-expand ((or srfi-43 r7rs) (define x 1)))"))
     "main.scm:2:1: in (cond-expand ((or srfi-43 r7rs) (define x 1)))"
     "   Gauche imports this library when it is asked for it: srfi-43"
     "   ask for a library: (library (srfi n))"
     "main.scm: refused, 1 complaint")
  (refused "a name that is taken" ("main.scm")
     (("user.sld" "(define-library (user) (export name) (import (scheme base) (patina typed))"
       "  (begin (: name (-> String)) (define (name) \"Ann\")))")
      ("main.scm" "(import (scheme base) (user))" "(name)"))
     "user.sld:1:1: in (define-library (user) (export name) (import (scheme base) (patina ...)) ...)"
     "   one of the systems has a library (user) of its own, and does not look for another one"
     "user.sld (user): refused, 1 complaint"
     "main.scm:1:23: in (user)"
     "   (user) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "is the checker there?" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(cond-expand ((library (patina typed check)) 1) (else (car '())))"))
     "main.scm:2:1: in (cond-expand ((library (patina typed check)) 1) (else (car '())))"
     "   the systems do not agree whether (patina typed check) is there"
     "main.scm: refused, 1 complaint")
  (refused "in chibi an only does not find a new name" ("main.scm")
     (("main.scm" "(import (scheme base) (only (prefix (scheme cxr) c:) c:caddr))"))
     "main.scm:1:23: in (only (prefix (scheme cxr) c:) c:caddr)"
     "   chibi does not find these names behind a new one: put the only inside"
     "main.scm: refused, 1 complaint")
  (accepted "but so it does" ("main.scm")
     (("main.scm" "(import (scheme base) (prefix (only (scheme cxr) caddr) c:))" "(c:caddr '(1 2 3))"))
     "main.scm: accepted")
  (refused "Gauche takes a.scm for the library" ("main.scm")
     (("a.scm" "(import (scheme base))")
      ("/lib/a.sld" "(define-library (a) (export) (import (scheme base)))")
      ("main.scm" "(import (scheme base) (a))"))
     "main.scm:1:23: in (a)"
     "   Gauche can take a.scm for the library (a)"
     "main.scm: refused, 1 complaint")
  (not-read "#e4.35" "I cannot read this: #e4.35")
  (not-read "#e1e3" "I cannot read this: #e1e3")
  (not-read "#e+5i" "I cannot read this: #e+5i")
  (not-read "+0/5i" "I cannot read this: +0/5i")
  (not-read "1+.0e5i" "I cannot read this: 1+.0e5i")
  (not-read "100000000000000000000e-19" "I cannot read this: 100000000000000000000e-19")
  (not-read "#\\😀" "write this character with its number: #\\x1f600")
  (is-read "'(1+1/5i -0.5i 12e3 100000000000000000000.0e-19 100000000000000000000 #e12 #\\x1F600 \"😀\" #\\λ)"))

(test-group "a believed procedure is called by what it needs"                  ; #1488
  (refused "by the definition itself" ("b.scm" "b.types")
     (("b.scm" "(import (scheme base) (scheme write))" "(define (f) (+ n 1))" "(define n (f))" "(display n)")
      ("b.types" "(believe f (-> Integer))"))
     "b.types:1:1: in (believe f (-> Integer))"
     "   nobody looks at all of f then, and it needs n which comes further down: put it below that"
     "b.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    b.types:1:1: (believe f (-> Integer))")
  (accepted "by nobody" ("b.scm" "b.types")
     (("b.scm" "(import (scheme base) (scheme write))" "(define (f) (+ n 1))" "(define n (+ 1 2))" "(display (f))")
      ("b.types" "(believe f (-> Integer))"))
     "b.scm: accepted"
     "  nobody has checked this:"
     "    b.types:1:1: (believe f (-> Integer))"))

(test-group "a type line that is checked, and more that is believed"
  ;; The checker does not see that every place of the new vector is filled.  It sees that no index is wrong.
  (accepted "both for one procedure" ("main.scm")
     (("a.sld" "(define-library (a) (export turned) (import (scheme base))"
       "  (begin (define (turned v)"
       "           (let* ((n (vector-length v)) (new (make-vector n)))"
       "             (do ((i 0 (+ i 1))) ((= i n) new) (vector-set! new i (vector-ref v (- n i 1))))))))")
      ("a.types" "(: turned (-> (v : Vector) (r : Vector where (= (vector-length r) (vector-length v)))))"
       "(believe turned (All (A) (-> (v : (Vectorof A)) (r : (Vectorof A) where (= (vector-length r) (vector-length v))))))")
      ("main.scm" "(import (scheme base) (a))" "(+ 1 (vector-ref (turned (vector 1 2 3)) 2))"))
     "a.sld (a): accepted; 1 procedure with a type line"
     "  nobody has checked this:"
     "    a.types:2:1: (believe turned (All (A) (-> (v : (Vectorof A)) (r : (Vectorof ...) ...))))"
     "main.scm: accepted")
  (refused "the type line is wrong" ("a.sld")
     (("a.sld" "(define-library (a) (export turned) (import (scheme base))"
       "  (begin (define (turned v)"
       "           (let* ((n (vector-length v)) (new (make-vector n)))"
       "             (do ((i 0 (+ i 1))) ((= i n) new) (vector-set! new i (vector-ref v (- n i))))))))")
      ("a.types" "(: turned (-> (v : Vector) (r : Vector where (= (vector-length r) (vector-length v)))))"
       "(believe turned (All (A) (-> (v : (Vectorof A)) (r : (Vectorof A) where (= (vector-length r) (vector-length v))))))"))
     "a.sld:4:67: turned: in (vector-ref v (- n i))"
     "   I cannot see that (< 0 i)"
     "   it is not so if (= i 0)"
     "a.sld (a): refused, 1 complaint; 1 procedure with a type line"
     "  nobody has checked this:"
     "    a.types:2:1: (believe turned (All (A) (-> (v : (Vectorof A)) (r : (Vectorof ...) ...))))")
  (refused "it calls itself by what is believed, and others call it so too" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define (down n) (if (= n 0) 0 (down (- n 1))))"
       "(string-append \"a\" (down 3))"
       "(down 'three)")
      ("main.types" "(: down (-> Natural Any))" "(believe down (-> Natural Natural))"))
     "main.scm:3:1: in (string-append \"a\" (down 3))"
     "   (down 3) is Natural and has to be String"
     "main.scm:4:1: in (down 'three)"
     "   'three has to be Natural"
     "main.scm: refused, 2 complaints; 1 procedure with a type line"
     "  nobody has checked this:"
     "    main.types:2:1: (believe down (-> Natural Natural))")
  (refused "it assigns, and one can see that" ("main.scm")
     (("main.scm" "(import (scheme base))"
       "(define v 1)" "(define (f) (set! v \"s\") #t)" "(define (g) (f) (+ 1 v))" "(g)")
      ("main.types" "(: f (-> Any))" "(believe f (-> Boolean))"))
     "main.scm:2:1: v: in (define v 1)"
     "   v is assigned somewhere, and so it needs a type line here: (: v ...)"
     "main.scm: refused, 1 complaint; 1 procedure with a type line; 1 without"
     "  nobody has checked this:"
     "    main.types:2:1: (believe f (-> Boolean))")
  (refused "and what it needs further down" ("main.scm")
     (("main.scm" "(import (scheme base))" "(define (f) (g))" "(define (g) v)" "(f)" "(define v 1)")
      ("main.types" "(: f (-> Any))" "(believe f (-> Number))"))
     "main.types:2:1: in (believe f (-> Number))"
     "   nobody looks at all of f then, and it needs v which comes further down: put it below that"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.types:2:1: (believe f (-> Number))")
  (refused "two type lines are one too many" ("main.scm")
     (("main.scm" "(import (scheme base))" "(define (f) 1)" "(f)")
      ("main.types" "(: f (-> Any))" "(: f (-> Integer))" "(believe f (-> Natural))"))
     "main.types:3:1: in (believe f (-> Natural))"
     "   f has a type line already"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.types:3:1: (believe f (-> Natural))")
  (refused "a type line that is no type" ("main.scm")
     (("main.scm" "(import (scheme base))" "(define (f) 1)" "(f)")
      ("main.types" "(: f (-> Something))" "(believe f (-> Natural))"))
     "main.types:1:1: f: in (: f (-> Something))"
     "   there is no type with this name: Something"
     "main.scm: refused, 1 complaint; 1 procedure with a type line"
     "  nobody has checked this:"
     "    main.types:2:1: (believe f (-> Natural))"))

(test-group "a continuation that is kept, in files"                             ; #1490
  ;; The system goes on with the next form, and x has no value.
  (refused "a form that is left for ever" ("main.scm")
     (("main.scm" "(import (scheme base) (scheme write) (patina typed notation))"
       "(: back (-> Any Any))" "(define back (lambda (v) 0))" "(: first? Boolean)" "(define first? #t)"
       "(define start (call/cc (lambda (k) (set! back k) 0)))"
       "(: x Integer)" "(define x (if first? (begin (set! first? #f) (back 1) 1) 2))" "(write (+ x 1))"))
     "main.scm:6:1: start: in (define start (call/cc (lambda (k) (set! back k) 0)))"
     "   a continuation can come back to a place before this, and then start gets another value: needs a type line, such as (: start ...)"
     "   it is kept by (call/cc (lambda (k) (set! back k) 0))"
     "main.scm:8:1: x: in (define x (if first? (begin (set! first? #f) (back 1) 1) 2))"
     "   a continuation can leave this form for ever, and x has no value then: a system goes on with the next form of the file"
     "   it is kept by (call/cc (lambda (k) (set! back k) 0))"
     "   put this and all that needs it into one (let () ...)"
     "main.scm: refused, 2 complaints; 1 procedure with a type line")
  ;; in one form all of it runs again
  (accepted "what stands in one form" ("main.scm")
     (("main.scm" "(import (scheme base) (scheme write) (patina typed notation))"
       "(let () (: back (U #f (-> Integer Nothing))) (define back #f)"
       "  (: x Integer) (define x (call/cc (lambda (k) (set! back k) 1)))"
       "  (define y (+ x 1))"
       "  (let ((k back)) (set! back #f) (if k (k 2)))"
       "  (write y))"))
     "main.scm: accepted")
  (refused "a library keeps it" ("main.scm")
     (("ask.sld" "(define-library (ask) (export ask go)"
       "(import (scheme base) (patina typed notation))"
       " (begin (: back (-> Any Any)) (define back (lambda (v) 0)) (: go (-> Any Any)) (define (go v) (back v))"
       "  (: ask (-> Any)) (define (ask) (call/cc (lambda (k) (set! back (lambda (v) (k v))) 0)))))")
      ("over.sld" "(define-library (over) (export ask) (import (ask)))")
      ("main.scm" "(import (scheme base) (over))" "(define x (ask))"))
     "ask.sld (ask): accepted; 3 procedures with type lines"
     "over.sld (over): accepted"
     "main.scm:2:1: x: in (define x (ask))"
     "   a continuation can leave this form for ever, and x has no value then: a system goes on with the next form of the file"
     "   it is kept by other code that was checked"
     "   put this and all that needs it into one (let () ...)"
     "main.scm: refused, 1 complaint")
  (refused "a library that is never loaded to its end" ("main.scm")
     (("a.sld" "(define-library (a) (export go) (import (scheme base) (patina typed notation))"
       " (begin (: back (U #f (-> Integer Nothing))) (define back #f)"
       "  (: x Integer) (define x (call/cc (lambda (k) (set! back k) 1)))"
       "  (: go (-> Void)) (define (go) (let ((k back)) (set! back #f) (if k (k 5))))))")
      ("b.sld" "(define-library (b) (export z) (import (scheme base) (a) (patina typed notation))" " (begin (go) (define z 7)))")
      ("main.scm" "(import (scheme base) (scheme write) (a))" "(import (b))" "(write (+ z 1))"))
     "a.sld (a): accepted; 1 procedure with a type line"
     "b.sld:2:9: in (go)"
     "   this can call a continuation that goes back to a place outside of this library, and then the library is never loaded to its end: nobody gets what it exports"
     "   it is kept by other code that was checked"
     "   do not call anything that can do this while the library is loaded"
     "b.sld (b): refused, 1 complaint"
     "main.scm:2:9: in (b)"
     "   (b) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "what it exports is lost too, if it stands before the call" ("main.scm")
     (("a.sld" "(define-library (a) (export go) (import (scheme base) (patina typed notation))"
       " (begin (: back (U #f (-> Integer Nothing))) (define back #f)"
       "  (: x Integer) (define x (call/cc (lambda (k) (set! back k) 1)))"
       "  (: go (-> Void)) (define (go) (let ((k back)) (set! back #f) (if k (k 5))))))")
      ("b.sld" "(define-library (b) (export z) (import (scheme base) (a) (patina typed notation))" " (begin (define z 7) (go)))")
      ("main.scm" "(import (scheme base) (scheme write) (a))" "(import (b))" "(write (+ z 1))"))
     "a.sld (a): accepted; 1 procedure with a type line"
     "b.sld:2:22: in (go)"
     "   this can call a continuation that goes back to a place outside of this library, and then the library is never loaded to its end: nobody gets what it exports"
     "   it is kept by other code that was checked"
     "   do not call anything that can do this while the library is loaded"
     "b.sld (b): refused, 1 complaint"
     "main.scm:2:9: in (b)"
     "   (b) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "a library that is loaded in the middle of a procedure" ("main.scm" "b.sld")
     (("c.sld" "(define-library (c) (export hook set-hook) (import (scheme base) (patina typed notation))"
       " (begin (: h (-> Any)) (define h (lambda () 0)) (: hook (-> Any)) (define (hook) (h))"
       "  (: set-hook (-> (-> Any) Void)) (define (set-hook f) (set! h f))))")
      ("b.sld" "(define-library (b) (export x) (import (scheme base) (c) (patina typed notation))"
       " (begin (: back (U #f (-> Integer Nothing))) (define back #f)"
       "  (: x Integer) (define x (call/cc (lambda (k) (set! back k) 1)))"
       "  (set-hook (lambda () (let ((k back)) (set! back #f) (if k (k 5) 0))))))")
      ("main.scm" "(import (scheme base) (scheme write) (scheme eval) (c) (patina typed notation))"
       "(: first? Boolean) (define first? #t)" "(: later (-> Any)) (define later (lambda () 0))"
       "(: p (-> Any))" "(define (p)" "  (define e (environment '(b)))" "  (define y (if first? \"tea\" 5))"
       "  (if (string? y) (set! later (lambda () (string-length y))))"
       "  (if first? (begin (set! first? #f) (hook)))" "  (later))" "(write (p))"))
     "c.sld (c): accepted; 3 procedures with type lines"
     "main.scm:8:42: p: in (string-length y)"
     "   y can be Natural and has to be String"
     "   a continuation can come back and give y another value, so a test does not tell what it is later: give the value a name with let, and test that"
     "main.scm: refused, 1 complaint; 2 procedures with type lines"
     "b.sld (b): accepted")
  (refused "two libraries that know nothing of each other" ("main.scm")
     (("c.sld" "(define-library (c) (export hook set-hook) (import (scheme base) (patina typed notation))"
       " (begin (: h (-> Any)) (define h (lambda () 0)) (: hook (-> Any)) (define (hook) (h))"
       "  (: set-hook (-> (-> Any) Void)) (define (set-hook f) (set! h f))))")
      ("a.sld" "(define-library (a) (export) (import (scheme base) (c) (patina typed notation))"
       " (begin (: back (U #f (-> Integer Nothing))) (define back #f)"
       "  (: x Integer) (define x (call/cc (lambda (k) (set! back k) 1)))"
       "  (set-hook (lambda () (let ((k back)) (set! back #f) (if k (k 5) 0))))))")
      ("b.sld" "(define-library (b) (export z) (import (scheme base) (c) (patina typed notation))"
       " (begin (hook) (define z 7)))")
      ("main.scm" "(import (scheme base) (scheme write) (a) (b))" "(write (+ z 1))"))
     "c.sld (c): accepted; 3 procedures with type lines"
     "a.sld (a): accepted"
     "b.sld (b): accepted"
     "main.scm:1:9: in (import (scheme base) (scheme write) (a) (b))"
     "   (a) keeps a continuation, and (b) calls something while it is loaded.  Both use (c) so it can happen that (b) is left for ever"
     "   do not call anything in a library while it is loaded"
     "main.scm: refused, 1 complaint")
  (refused "two such libraries, and both keep one" ("main.scm")
     (("c.sld" "(define-library (c) (export hook set-hook) (import (scheme base) (patina typed notation))"
       " (begin (: h (-> Any)) (define h (lambda () 0)) (: hook (-> Any)) (define (hook) (h))"
       "  (: set-hook (-> (-> Any) Void)) (define (set-hook f) (set! h f))))")
      ("a.sld" "(define-library (a) (export) (import (scheme base) (c) (patina typed notation))"
       " (begin (: back (U #f (-> Integer Nothing))) (define back #f)"
       "  (: x Integer) (define x (call/cc (lambda (k) (set! back k) 1)))"
       "  (set-hook (lambda () (let ((k back)) (set! back #f) (if k (k 5) 0))))))")
      ("b.sld" "(define-library (b) (export z) (import (scheme base) (c) (patina typed notation))"
       " (begin (: mine Any) (define mine #f) (ann (call/cc (lambda (k) (set! mine k) 1)) Any)"
       "  (hook) (define z 7)))")
      ("main.scm" "(import (scheme base) (scheme write) (a) (b))" "(write (+ z 1))"))
     "c.sld (c): accepted; 3 procedures with type lines"
     "a.sld (a): accepted"
     "b.sld (b): accepted"
     "main.scm:1:9: in (import (scheme base) (scheme write) (a) (b))"
     "   (a) keeps a continuation, and (b) calls something while it is loaded.  Both use (c) so it can happen that (b) is left for ever"
     "   do not call anything in a library while it is loaded"
     "main.scm:1:9: in (import (scheme base) (scheme write) (a) (b))"
     "   (b) keeps a continuation, and (a) calls something while it is loaded.  Both use (c) so it can happen that (a) is left for ever"
     "   do not call anything in a library while it is loaded"
     "main.scm: refused, 2 complaints")
  (refused "a form of a library that has not come to its end" ("main.scm")
     (("a.sld" "(define-library (a) (export f) (import (scheme base) (patina typed notation))"
       " (begin (: back (U #f (-> Integer Nothing))) (define back #f)"
       "  (: x Integer) (define x (call/cc (lambda (k) (set! back k) 1)))"
       "  (: z Integer) (define z (let ((k back)) (set! back #f) (if k (k 5) 7)))"
       "  (: f (-> Integer)) (define (f) (+ z 1))))")
      ("main.scm" "(import (scheme base) (scheme write) (a))" "(write (f))"))
     "a.sld:4:17: z: in (define z (let ((k back)) (set! back #f) (if k (k 5) 7)))"
     "   a continuation can leave this form for ever, and z has no value then: a system goes on with the next form of the library"
     "   it is kept by (call/cc (lambda (k) (set! back k) 1))"
     "   do not call anything that can do this while the library is loaded"
     "a.sld (a): refused, 1 complaint; 1 procedure with a type line"
     "main.scm:1:38: in (a)"
     "   (a) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "a believed procedure keeps it" ("b.scm" "b.types")
     (("b.scm" "(import (scheme base))" "(define back #f)"
       "(define (ask) (call/cc (lambda (k) (vector-set! kept 0 k) 1)))" "(define kept (vector #f))" "(define x (ask))")
      ("b.types" "(believe ask (-> Integer))" "(: back Any)" "(: kept Vector)"))
     "b.scm:5:1: x: in (define x (ask))"
     "   a continuation can come back to a place before this, and then x gets another value: needs a type line, such as (: x ...)"
     "   it is kept by (call/cc (lambda (k) (vector-set! kept 0 k) 1))"
     "b.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    b.types:1:1: (believe ask (-> Integer))")
  (accepted "nobody keeps it" ("main.scm")
     (("find.sld" "(define-library (find) (export find)"
       "(import (scheme base) (patina typed notation))"
       " (begin (: find (-> (-> Any Boolean) (Listof Integer) Integer))"
       "  (define (find p l) (call/cc (lambda (k) (for-each (lambda (x) (if (p x) (k x))) l) 0)))))")
      ("main.scm" "(import (scheme base) (find))" "(define x (find number? '(1 2)))"))
     "find.sld (find): accepted; 1 procedure with a type line"
     "main.scm: accepted"))

;; What the types of the libraries need (#1315).
(test-group "what a library hands on"
  (refused "the names of the types too" ("main.scm")
     (("shapes.sld" "(define-library (shapes) (export area make-square) (import (scheme base) (patina typed notation))"
       "  (begin (: make-square (-> Number shape)) (define-record-type shape (make-square side) shape? (side side))"
       "         (define-type Sizes (Listof Number))"
       "         (: area (-> shape Number)) (define (area s) (* (side s) (side s)))))")
      ("all.sld" "(define-library (all) (export area make-square) (import (shapes)))")
      ("main.scm" "(import (scheme base) (all) (patina typed notation))"
       "(: sizes (-> (Listof shape) Sizes))"
       "(define (sizes l) (map area l))"
       "(sizes (list (make-square 2) 3))"))
     "shapes.sld (shapes): accepted; 1 procedure with a type line"
     "all.sld (all): accepted"
     "main.scm:4:1: in (sizes (list (make-square 2) 3))"
     "   (list (make-square 2) 3) is (List shape 3) and has to be (Listof shape)"
     "main.scm: refused, 1 complaint; 1 procedure with a type line")
  (refused "but no others" ("main.scm")
     (("shapes.sld" "(define-library (shapes) (export make-square) (import (scheme base) (patina typed notation))"
       "  (begin (: make-square (-> Number shape)) (define-record-type shape (make-square side) shape? (side side))))")
      ("all.sld" "(define-library (all) (export one) (import (scheme base) (shapes)) (begin (define one 1)))")
      ("main.scm" "(import (scheme base) (all) (patina typed notation))"
       "(: s (-> shape Integer))"
       "(define (s x) one)"))
     "main.scm:2:1: s: in (: s (-> shape Integer))"
     "   there is no type with this name: shape"
     "main.scm: refused, 1 complaint; 1 procedure without a type line")
  (refused "or it says what is wrong there" ("main.scm")
     (("shapes.sld" "(define-library (shapes) (export make-square) (import (scheme base) (patina typed notation))"
       "  (begin (: make-square (-> Number Number)) (define (make-square side) (* side \"2\"))))")
      ("all.sld" "(define-library (all) (export make-square) (import (shapes)))")
      ("main.scm" "(import (scheme base) (all))" "(make-square 5)"))
     "shapes.sld:2:72: make-square: in (* side \"2\")"
     "   \"2\" has to be Number"
     "shapes.sld (shapes): refused, 1 complaint; 1 procedure with a type line"
     "all.sld:1:52: in (shapes)"
     "   (shapes) was refused, so nobody looks at what imports it"
     "all.sld (all): refused, 1 complaint"
     "main.scm:1:23: in (all)"
     "   (all) was refused, so nobody looks at what imports it"
     "main.scm: refused, 1 complaint")
  (refused "a type can read a field of its records" ("main.scm")
     (("rooms.sld" "(define-library (rooms) (export make-room (rename size room-size)) (import (scheme base) (patina typed notation))"
       "  (begin (: make-room (-> Natural room)) (define-record-type room (make-room size) room? (size size))))")
      ("main.scm" "(import (scheme base) (rooms) (patina typed notation))"
       "(: last (-> (r : room where (< 0 (room-size r))) Natural))"
       "(define (last r) (- (room-size r) 1))"
       "(define (try r) (if (= (room-size r) 0) 0 (last r)))"
       "(define (wrong r) (if (= (room-size r) 1) 0 (last r)))"
       "(list (try (make-room 3)) (wrong (make-room 0)))"))
     "rooms.sld (rooms): accepted"
     "main.scm:5:45: wrong: in (last r)"
     "   I cannot see that (< 0 (size r))"
     "   it is not so if (= (size r) 0)"
     "   this is what it does for (wrong (make-room 0))"
     "main.scm: refused, 1 complaint; 1 procedure with a type line; 2 without"))

;; A condition of a library mentions a variable that it exports: this is the one that others see (#1438).
(test-group "a condition mentions a variable of the library"
  (refused "under another name, and not every use is right" ("main.scm")
     (("plain.sld" "(define-library (plain) (export below c) (import (scheme base) (patina typed notation))"
       "  (begin (: below (-> (l : Natural where (< l c)) Integer)) (define (below l) l) (define c 4)))")
      ("two.sld" "(define-library (two) (export also (rename c limit))"
       "  (import (scheme base) (plain) (patina typed notation))"
       "  (begin (: also (-> (l : Natural where (< l c)) Integer)) (define (also l) (below l))))")
      ("main.scm" "(import (scheme base) (prefix (plain) p:) (two) (patina typed notation))"
       "(: f (-> Natural Integer))"
       "(define (f x) (if (< x limit) (+ (p:below x) (also x)) 0))"
       "(p:below 3)"
       "(: g (-> Natural Integer))"
       "(define (g x) (if (<= x limit) (also x) 0))"))
     "plain.sld (plain): accepted; 1 procedure with a type line"
     "two.sld (two): accepted; 1 procedure with a type line"
     "main.scm:6:32: g: in (also x)"
     "   I cannot see that (< x c)"
     "   it is not so if (= c 4) and (= x 4)"
     "main.scm: refused, 1 complaint; 2 procedures with type lines")
  (accepted "from a form that exports it" ("main.scm")
     (("lib.sld" "(define-library (lib) (export below c) (import (scheme base) (patina typed))"
       "  (begin (typed (export below c) (: c Natural) (define c 4)"
       "    (: below (-> (l : Natural where (< l c)) Integer)) (define (below l) l))))")
      ("main.scm" "(import (scheme base) (lib) (patina typed))"
       "(typed (use below c) (: f (-> Natural Integer)) (define (f x) (if (< x c) (below x) 0)))"))
     "lib.sld (lib): accepted; 1 procedure with a type line"
     "main.scm: accepted; 1 procedure with a type line")
  (refused "another library has a c, too" ("main.scm")
     (("one.sld" "(define-library (one) (export below) (import (scheme base) (patina typed notation))"
       "  (begin (: below (-> (l : Natural where (< l c)) Integer)) (define (below l) l) (define c 4)))")
      ("other.sld" "(define-library (other) (export c) (import (scheme base) (patina typed notation))"
       "  (begin (: c Natural) (define c 7)))")
      ("main.scm" "(import (scheme base) (one) (other) (patina typed notation))"
       "(: f (-> Natural Integer))"
       "(define (f x) (if (< x c) (below x) 0))"))
     "one.sld (one): accepted; 1 procedure with a type line"
     "other.sld (other): accepted"
     "main.scm:3:27: f: in (below x)"
     "   I cannot see that (< x c)"
     "   it is not so if (= c 4) and (= x 4)"
     "main.scm: refused, 1 complaint; 1 procedure with a type line"))

;; A macro of a library believes something of a procedure that this library keeps to itself (#1576), or that it has
;; from another one (#1591).
(test-group "a macro of a library believes something"
  (accepted "the file of types believes it too" ("main.scm")
     (("lib.sld" "(define-library (lib) (export with-help) (import (scheme base) (patina typed))"
       "  (begin (define (helper x) x)"
       "    (define-syntax with-help (syntax-rules () ((_ g)"
       "      (typed (believe helper (-> Integer Integer)) (: g (-> Integer)) (define (g) (helper 1))))))))")
      ("lib.types" "(believe helper (-> Integer Integer))")
      ("main.scm" "(import (scheme base) (patina typed) (lib))" "(with-help f)"))
     "lib.sld (lib): accepted"
     "  nobody has checked this:"
     "    lib.types:1:1: (believe helper (-> Integer Integer))"
     "main.scm: accepted; 1 procedure with a type line"
     "  nobody has checked this:"
     "    main.scm:2:1: (with-help f)")
  (refused "the file of types says something else, and that is checked" ("main.scm")
     (("lib.sld" "(define-library (lib) (export with-help) (import (scheme base) (patina typed))"
       "  (begin (define (helper x) \"a\")"
       "    (define-syntax with-help (syntax-rules () ((_ g)"
       "      (typed (believe helper (-> Integer Integer)) (: g (-> Integer)) (define (g) (helper 1))))))))")
      ("lib.types" "(: helper (-> Any String))")
      ("main.scm" "(import (scheme base) (patina typed) (lib))" "(with-help f)"))
     "lib.sld (lib): accepted; 1 procedure with a type line"
     "main.scm:2:1: in (with-help f)"
     "   this stands for (believe helper (-> Integer Integer))"
     "   helper is defined twice"
     "   a macro believes something of it, and this program defines it"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.scm:2:1: (with-help f)")
  (refused "it comes from another library, and that has been checked" ("main.scm")
     (("a.sld" "(define-library (a) (export helper) (import (scheme base) (patina typed))"
       "  (begin (typed (: helper (-> Any String)) (define (helper x) \"a\"))))")
      ("lib.sld" "(define-library (lib) (export with-help) (import (scheme base) (a) (patina typed))"
       "  (begin (define-syntax with-help (syntax-rules () ((_ g)"
       "      (typed (believe helper (-> Integer Integer)) (: g (-> Integer)) (define (g) (helper 1))))))))")
      ("main.scm" "(import (scheme base) (patina typed) (lib))" "(with-help f)"))
     "a.sld (a): accepted; 1 procedure with a type line"
     "lib.sld (lib): accepted"
     "main.scm:2:1: in (with-help f)"
     "   this stands for (believe helper (-> Integer Integer))"
     "   a macro of a library believes something of helper here, and that comes from a library that has been checked: what it is, is known"
     "main.scm: refused, 1 complaint"
     "  nobody has checked this:"
     "    main.scm:2:1: (with-help f)")
  (accepted "it comes from another library, and nobody has checked that" ("main.scm")
     (("a.sld" "(define-library (a) (export helper) (import (scheme base))"
       "  (begin (define (helper x) x)))")
      ("lib.sld" "(define-library (lib) (export with-help) (import (scheme base) (a) (patina typed))"
       "  (begin (define-syntax with-help (syntax-rules () ((_ g)"
       "      (typed (believe helper (-> Integer Integer)) (: g (-> Integer)) (define (g) (helper 1))))))))")
      ("main.scm" "(import (scheme base) (patina typed) (lib))" "(with-help f)"))
     "lib.sld (lib): accepted"
     "  nobody has checked this:"
     "    the library (a)"
     "main.scm: accepted; 1 procedure with a type line"
     "  nobody has checked this:"
     "    main.scm:2:1: (with-help f)"))

(test-end)
