;; `typed` and `use` of `(patina typed)`, chapter 16 of PRD/typed/TYPED_DESIGN.md (#1308).  Each
;; typed form is an island: it knows standard Scheme, what stands in it, and what it takes from
;; other typed forms with `use`.  Things are found by their values, not by their names.
;;
;; (good form ... value)       is accepted, and gives the value.  It gives the same value with
;;                             `(patina typed notation)`, which has no checker.
;; (says (line ...) form ...)  is refused, before anything has run, with these words.
;;
;; Each of these is one typed form, in a body.  again.scm has forms that follow each other.  The
;; libraries (islands one) and (islands two) are in test-lib/.
(import (scheme base) (scheme write) (scheme eval) (srfi 64)
        (patina typed standard) (patina typed check))

(define with-checker
  (environment '(except (scheme base) vector-length when list-tail) '(patina typed)
               '(islands one) '(prefix (islands two) two:)
               '(rename (only (islands one) counter) (counter counted))
               '(prefix (only (scheme base) string-length string-append) s:)
               '(rename (only (scheme base) if) (if when-not-false))
               '(rename (only (islands two) cdr unless) (cdr vector-length) (unless when))))
(define without-checker
  (environment '(except (scheme base) vector-length when list-tail) '(patina typed notation)
               '(islands one) '(prefix (islands two) two:)
               '(rename (only (islands one) counter) (counter counted))
               '(prefix (only (scheme base) string-length string-append) s:)
               '(rename (only (scheme base) if) (if when-not-false))
               '(rename (only (islands two) cdr unless) (cdr vector-length) (unless when))))
(define (as-text x) (let ((out (open-output-string))) (write x out) (get-output-string out)))
;; chibi says it on this port when a definition comes after an expression, in a body.
(define (not-of-chibi? line) (not (and (< 7 (string-length line)) (string=? "WARNING" (string-copy line 0 7)))))
(define (filter ok? l)
  (cond ((null? l) '()) ((ok? (car l)) (cons (car l) (filter ok? (cdr l)))) (else (filter ok? (cdr l)))))
(define (lines text)
  (let next ((chars (string->list text)) (line '()) (found '()))
    (cond ((null? chars) (filter not-of-chibi? (reverse found)))
          ((char=? (car chars) #\newline)
           (next (cdr chars) '() (cons (list->string (reverse line)) found)))
          (else (next (cdr chars) (cons (car chars) line) found)))))
;; The value, or the message of the error, and what was said to the error port.
(define (run forms env) (run-form (list 'let '() (cons 'typed forms)) env))
(define (run-form form env)
  (let* ((said (open-output-string))
         (value (parameterize ((current-error-port said))
                  (guard (e ((error-object? e) (error-object-message e))) (eval form env)))))
    (list value (lines (get-output-string said)))))
(define-syntax good
  (syntax-rules ()
    ((_ form ... value)
     (test-equal (as-text '(form ...)) '((value ()) (value ()))
       (list (run '(form ...) with-checker) (run '(form ...) without-checker))))))
(define-syntax says
  (syntax-rules ()
    ((_ (line ...) form ...)
     (test-equal (as-text '(form ...))
       '("typed: this program is refused, and was not run" (line ...))
       (run '(form ...) with-checker)))))

(test-begin "typed-islands")

(test-group "the form"
  (good (+ 1 2) 3)
  (good (: f (-> Integer Integer)) (define (f n) (+ n 1)) (f 1) 2)
  (good (define x 1) (begin (define y 2) (+ x y)) 3)
  (good (: n Integer) (define n 1) (set! n 5) (set! n (+ n 1)) n 6)
  (good (: m Integer) (define m 1) (begin (begin (define y 2)) (set! m 5) (+ m y)) 7)
  (good (define-values (x y) (values 1 2)) (+ x y) 3)
  (good (define-values () (values)) 3 3)
  (says ("in (+ 1 \"a\")" "   \"a\" has to be Number") (+ 1 "a"))
  (says ("in (car 5)" "   5 has to be (Pairof Any Any)"
         "in (+ 1 \"a\")" "   \"a\" has to be Number")
    (car 5) (+ 1 "a"))
  (says ("in (typed (+ 1 2))" "   I do not know typed" "   a typed form cannot stand in another one")
    (typed (+ 1 2)))
  (says ("in (use total)" "   I do not know use"
         "   (use ...) comes first in a typed form, and only once")
    (define x 1) (use total) x)
  (cond-expand
   (gauche)                             ; there export is a word of Gauche, and this is no body
   (else (says ("in (export f)" "   I do not know export"
                "   guards, (typed (export ...) ...), are not there yet (#1312)")
           (export f) (+ 1 2)))))

(test-group "use: other typed forms, under any name, from any library"
  (good (use total make-item) (total (list (make-item "tea" 3) (make-item "cake" 5))) 8)
  (good (use make-item item-name) (string-append (item-name (make-item "tea" 3)) "!") "tea!")
  (good (use Basket item make-item total)
        (: with-gift (-> Basket Basket))
        (define (with-gift b) (cons (make-item "rose" 0) b))
        (total (with-gift '()))
        0)
  (good (use Two) (: swap (All (A) (-> (Two A) (Two A)))) (define (swap l) (list (cadr l) (car l)))
        (swap '(1 2)) (2 1))
  (good (use box-of) (+ 1 (vector-ref (box-of 5) 0)) 6)
  (good (use limit) (+ limit 1) 11)
  (good (use size) (if size (string-length size) 0) 0)      ; and a test says more about a value
  (good (use small?) (define x (ann 5 (U Integer String))) (if (small? x) (+ x 1) 0) 6)
  (good (use count!) (count!) (count!) 'counted counted)
  (good (use limit) (let ((limit "abc")) (string-length limit)) 3)
  (good (use) 5 5)
  (says ("in (total '(1 2))" "   '(1 2) is (List 1 2) and has to be Basket")
    (use total) (total '(1 2)))
  (says ("in (string-length size)" "   size can be #f and has to be String")
    (use size) (string-length size))
  (says ("in (item-price \"tea\")" "   \"tea\" has to be item") (use item-price) (item-price "tea"))
  ;; what is used is what it is there
  (says ("in (set! limit 5)" "   limit is defined outside, and cannot be assigned here")
    (use limit) (set! limit 5))
  (says ("in (use counter)"
         "   counter gets other values, and only the form that defines it sees when: define a procedure there that gives its value")
    (use counter) (+ counter 1)))

(test-group "what has the same name is something else"
  (good (use two:small?) (two:small? 5) #t)
  (good (use small?) (small? "a") #f)
  (says ("in (two:small? \"a\")" "   \"a\" has to be Integer") (use two:small?) (two:small? "a"))
  (good (use two:Basket) (: f (-> two:Basket Integer)) (define (f b) (string-length b)) (f "abc") 3)
  (says ("in (use two:total)" "   I see no typed form that has defined this two:total"
         "   if it is not typed, say what to expect of it: (believe two:total ...)")
    (use two:total) (string-append (two:total 1) "!"))
  ;; and it can have the same value as limit by chance
  (says ("in (use two:ten)" "   I see no typed form that has defined this two:ten"
         "   if it is not typed, say what to expect of it: (believe two:ten ...)")
    (use two:ten) (+ two:ten 1)))

(test-group "what is not used is not known"
  (says ("in (total '())" "   I do not know total"
         "   to use what another typed form defines, begin this one with (use total)")
    (total '()))
  (says ("f: in (: f (-> item String))" "   there is no type with this name: item"
         "   to use what another typed form defines, begin this one with (use item)")
    (: f (-> item String)) (define (f x) "f") (f 1))
  (says ("in (two:half 1)" "   I do not know two:half - it is no variable here"
         "   if it comes from a library, say what it takes and gives: (believe two:half (-> ...))")
    (two:half 1))
  (says ("in (use nothing-like-this)" "   nothing-like-this has no value here")
    (use nothing-like-this) 1)
  (says ("in (use if)" "   if has no value here") (use if) 1))

(test-group "believe: other code"
  (good (believe two:half (-> Integer (U Integer #f)))
        (let ((h (two:half 6))) (if h (+ h 1) 0)) 4)
  (good (believe two:total (-> Any String)) (string-append (two:total 1) "!") "a text!")
  (says ("in (+ (two:half 6) 1)" "   (two:half 6) can be #f and has to be Number"
         "   each call can give another value: give this one a name with let, and test that")
    (believe two:half (-> Integer (U Integer #f))) (+ (two:half 6) 1))
  (good (use two:half) (let ((h (two:half 6))) (if h (+ h 1) 0)) 4)     ; what another one believes
  (says ("in (+ (two:half 6) 1)" "   (two:half 6) can be #f and has to be Number"
         "   each call can give another value: give this one a name with let, and test that")
    (use two:half) (+ (two:half 6) 1))
  (good (use two:later) (two:later 1) 1)        ; it was believed before it was there
  (says ("in (use two:another-half)"
         "   one typed form believes (-> Integer Integer) of it, and another one something else: say here what it is, with (believe two:another-half ...)")
    (use two:another-half) (two:another-half 3))
  (good (use two:wrong-total) (+ 1 (two:wrong-total '())) 1)    ; what was checked comes first
  (good (believe not-there (-> Integer Integer)) 5 5)           ; also before anything is there
  (says ("in (believe two:total Nothing)" "   nothing has this type") (believe two:total Nothing) 1)
  (says ("in (believe two:total Strin)" "   there is no type with this name: Strin") (believe two:total Strin) 1)
  (says ("in (define (two:total b) 5)" "   two:total is defined twice")
    (believe two:total (-> Any String)) (define (two:total b) 5) 1))

;; In these tests vector-length is the car of islands two, when is its unless, and list-tail is not
;; imported.
(test-group "a name of standard Scheme that is something else here"
  (says ("in (vector-length (vector 1 2))" "   I do not know vector-length"
         "   it is not the one of (scheme base) here: that is not imported, or something hides it")
    (+ 1 (vector-length (vector 1 2))))
  (says ("in (when 1 2)" "   I do not know when"
         "   it is not the one of (scheme base) here: that is not imported, or something hides it")
    (when 1 2))
  (says ("in (list-tail '(1) 0)" "   I do not know list-tail"
         "   it is not the one of (scheme base) here: that is not imported, or something hides it")
    (list-tail '(1) 0))
  (says ("in (char-upcase #\\a)" "   I do not know char-upcase"
         "   it is not the one of (scheme char) here: that is not imported, or something hides it")
    (char-upcase #\a))
  (says ("v: in (vector-length '(1 . \"a\"))" "   I do not know vector-length"
         "   it is not the one of (scheme base) here: that is not imported, or something hides it")
    (define v `#(,(vector-length '(1 . "a")))) v)
  (says ("in (set! vector-length car)" "   I know no variable vector-length"
         "   it is not the one of (scheme base) here: that is not imported, or something hides it")
    (set! vector-length car))
  ;; but it can be a name for something of this form
  (good (: f (-> Integer Integer)) (define (f vector-length) (+ vector-length 1)) (f 1) 2)
  (good (let ((when 1) (exp 2)) (+ when exp)) 3)
  (good (define (vector-length v) 5) (+ 1 (vector-length "a")) 6)
  (good (define (list-tail v) 5) (list-tail "a") 5)
  (good (: list-tail (-> Any String)) (define (list-tail x) "s") (list-tail 1) "s")
  (good (define (f) (exp 1)) (: exp (-> Any String)) (define (exp x) "s") (f) "s")
  (good (define-type (exp A) (List A)) (: f (-> (exp Integer) Integer)) (define (f x) (car x))
        (f '(1)) 1)
  (good (: when-is (-> Any exp)) (define-record-type exp (when-is n) exp? (n list-tail)) (: f (-> exp Any))
        (define (f x) (list-tail x)) (f (when-is 5)) 5)
  (good '(vector-length when list-tail) (vector-length when list-tail))
  (good (believe vector-length (-> (Pairof Integer Any) Integer)) (+ 1 (vector-length '(1 2))) 2))

(test-group "a name of standard Scheme that is called something else here"
  (good (: long (-> String String Integer))
        (define (long a b) (s:string-length (s:string-append a b))) (long "ab" "c") 3)
  (says ("in (s:string-length 5)" "   5 has to be String") (s:string-length 5))
  (good (: long (-> (U String #f) Integer))
        (define (long s) (when-not-false s (s:string-length s) 0))
        (list (long "abc") (long #f)) (3 0))
  (says ("in (define (string-length s) 5)"
         "   standard Scheme has a string-length too, and here it is called s:string-length - give this one another name")
    (define (string-length s) 5) (+ (string-length "abc") (s:string-length "abc"))))

(test-group "macros"
  (good (define-syntax twice (syntax-rules () ((_ e) (begin e e))))
        (define two (twice 2)) (+ two (twice 1)) 3)
  (good (define-syntax length-of (syntax-rules () ((_ e) (s:string-length e)))) (length-of "abc") 3)
  (good (use total) (define-syntax sum (syntax-rules () ((_ e) (total e)))) (+ 1 (sum '())) 1)
  (says ("in (length-of (vector 1))" "   this stands for (vector-length (vector 1))"
         "   I do not know vector-length"
         "   it is not the one of (scheme base) here: that is not imported, or something hides it")
    (define-syntax length-of (syntax-rules () ((_ e) (vector-length e)))) (length-of (vector 1)))
  ;; a macro can take a name out of a constant
  (says ("in (call 'vector-length '(1 . 2))" "   this stands for (vector-length '(1 . 2))"
         "   I do not know vector-length"
         "   it is not the one of (scheme base) here: that is not imported, or something hides it")
    (define-syntax call (syntax-rules () ((_ (q f) x) (f x)))) (+ 1 (call 'vector-length '(1 . 2)))))

;; The checker has a type for each of the names that `typed` finds, and finds each that it has a type
;; for.  If a name was only in one of the tables, then a program could hide it, and nobody would
;; see.
(test-group "the two tables of names"
  (define found (apply append (map cdr standard-names)))
  (define (without names l)
    (cond ((null? l) '()) ((memq (car l) names) (without names (cdr l)))
          (else (cons (car l) (without names (cdr l))))))
  (test-equal "found, and without a type" '() (without all-names found))
  (test-equal "with a type, and never found" '() (without found all-names)))

(test-group "names that are no variables"
  ;; `typed` asks for the value of a name, and to ask for that of `if` would be an error
  (define all-of-scheme
    (apply environment '(patina typed)
           (filter (lambda (l) (not (equal? l '(scheme r5rs)))) (map car standard-names))))
  (define (strange? name)
    (not (equal? "typed: this program is refused, and was not run"
                 (car (run (list (list 'use name) 1) all-of-scheme)))))
  (test-equal "a word that is taken for a variable" '()
    (filter strange?
      '(=> else and begin case cond cond-expand define define-record-type define-syntax
        define-values do expand guard if include include-ci lambda let let* let*-values let-syntax
        let-values letrec letrec* letrec-syntax or parameterize quasiquote quote set!
        syntax-error unless unquote unquote-splicing when syntax-rules case-lambda delay
        delay-force define-type believe ann trust : typed use))))

;; The rest is from somebody who tried to get wrong programs accepted, and got them.
(define (said-in env form) (run-form (list 'typed form) env))
(test-group "words that are not there"
  (define only-typed (environment '(scheme base) '(only (patina typed) typed)))
  (define no-words (environment '(only (scheme base) + quote let) '(patina typed)))
  (test-equal "ann"
    '("typed: this program is refused, and was not run"
      ("in (ann 5 Integer)" "   I do not know ann"
       "   it is not the one of (patina typed) here: that is not imported, or something hides it"))
    (said-in only-typed '(ann 5 Integer)))
  (test-equal "when"
    '("typed: this program is refused, and was not run"
      ("in (when #t 5)" "   I do not know when"
       "   it is not the one of (scheme base) here: that is not imported, or something hides it"))
    (said-in no-words '(when #t 5))))

(test-group "a template needs its words"
  (define no-unquote (environment '(except (scheme base) unquote) '(patina typed)))
  (define other-unquote
    (environment '(except (scheme base) unquote) '(prefix (only (scheme base) unquote) b:) '(patina typed)))
  ;; Patina goes by how unquote is written, and so does the checker there
  (test-equal "unquote is not there"
    (cond-expand
     (patina '((1 2) ()))
     (else '("typed: this program is refused, and was not run"
             ("in `(1 ,(+ 1 1))"
              "   the systems do not agree what unquote does in a template when it means something else here"))))
    (said-in no-unquote '(quasiquote (1 (unquote (+ 1 1))))))
  (test-equal "unquote has another name"
    (cond-expand
     (patina '((1 (b:unquote (+ 1 1))) ()))
     (else '("typed: this program is refused, and was not run"
             ("in `(1 (b:unquote (+ 1 1)))"
              "   the systems do not agree what b:unquote does in a template under another name"))))
    (said-in other-unquote '(quasiquote (1 (b:unquote (+ 1 1)))))))

(test-group "what is used has the name of a word"
  (define (of-a-type . forms)           ; the parameter is a type
    (run-form (list 'let '((=> Basket)) (cons 'typed forms)) with-checker))
  (test-equal "=>"
    '("typed: this program is refused, and was not run"
      ("in (cond (5 => (lambda (x) x)))" "   => is a type, and not a value"))
    (of-a-type '(use =>) '(+ 1 (cond (5 => (lambda (x) x)))))))

;; A macro writes a form, and in it one name stands for two things.  Patina gives one of the two
;; another name.  The other systems show the same text for both, so the checker knows neither.
(test-group "one name, two meanings"
  (test-equal "two lengths"
    (cond-expand
     (patina '(5 ()))
     (else '("typed: this program is refused, and was not run"
             ("in (s:string-length (vector 1 2))" "   I do not know s:string-length"
              "   a macro has written this form, and s:string-length stands for two things in it"))))
    (run-form '(two:two-lengths (s:string-length "abc")) with-checker)))

(test-group "another name for an assigned variable"
  (says ("in (use counted)"
         "   I see no typed form that has defined this counted"
         "   if it is not typed, say what to expect of it: (believe counted ...)")
    (use counted) (+ counted 1))
  (says ("in (use (counted))" "   (counted) has no value here") (use (counted)) 5))

(test-end "typed-islands")
