;; Typed forms of `(patina typed)` one after the other, as at a prompt; chapter 16 of
;; docs/TYPED_LIBRARY.md (#1308).  What was checked before relies on what a name was then.  So
;; if the name is defined again, the new thing has to be good for the old code.  And a refused form
;; defines nothing, runs nothing, and changes nothing that the checker remembers.
;;
;; (gives value form)          evaluates the form in the environment of the prompt.
;; (says (line ...) form ...)  is a typed form that is refused with these words.
(import (scheme base) (scheme write) (scheme eval) (scheme repl) (srfi 64))

(define here                            ; in Gauche programs are not at the place of its prompt
  (cond-expand (gauche (eval '(find-module 'r7rs.user) (interaction-environment)))
               (else (interaction-environment))))
(for-each (lambda (form) (eval form here))
          '((import (scheme base)) (import (scheme write)) (import (patina typed))
            (import (prefix (only (scheme base) vector-fill!) base:))
            (import (prefix (only (patina typed marks) hold held) weak:))
            (import (prefix (only (islands one) total) one:))))
(define (as-text x) (let ((out (open-output-string))) (write x out) (get-output-string out)))
(define (not-of-chibi? line)            ; which says this if a definition comes after an expression
  (not (and (< 7 (string-length line)) (string=? "WARNING" (string-copy line 0 7)))))
(define (lines text)
  (let next ((chars (string->list text)) (line '()) (found '()))
    (define (all) (let ((l (list->string (reverse line)))) (if (not-of-chibi? l) (cons l found) found)))
    (cond ((null? chars) (reverse found))
          ((char=? (car chars) #\newline) (next (cdr chars) '() (all)))
          (else (next (cdr chars) (cons (car chars) line) found)))))
(define (run form)                      ; the value or the message, and what the checker said
  (let* ((said (open-output-string))
         (value (parameterize ((current-error-port said))
                  (guard (e ((error-object? e) (error-object-message e)) ((symbol? e) (list 'raised e)))
                    (eval form here)))))
    (cons value (lines (get-output-string said)))))
(define-syntax gives
  (syntax-rules () ((_ value form) (test-equal (as-text 'form) '(value) (run 'form)))))
(define-syntax fine                     ; it is accepted; nobody asks for the value
  (syntax-rules () ((_ form ...) (test-equal (as-text '(form ...)) '() (cdr (run '(typed form ...)))))))
;; When chibi compiles a definition, the name loses its value, also if the definition never runs.
;; So after a refused form at its prompt the name is nothing.  In Gauche this happens to a name that
;; was imported.  `still` is for what is as before in the others, and `still-in-patina` for that.
(define-syntax still
  (syntax-rules () ((_ value form) (cond-expand (chibi #f) (else (gives value form))))))
(define-syntax still-in-patina
  (syntax-rules () ((_ value form) (cond-expand (chibi #f) (gauche #f) (else (gives value form))))))
(define-syntax says
  (syntax-rules ()
    ((_ (line ...) form ...)
     (test-equal (as-text '(form ...))
       '("typed: this program is refused, and was not run" line ...)
       (run '(typed form ...))))))

(test-begin "typed-again")

;; One form comes back into another, and the one after it runs a second time, although it has not come to its end.
;; (It is left by an error, and after this no typed form of this file can keep a continuation, see
;; kept-while-running.scm.  So this comes first.)  #1490
(test-equal "back into another form"
  '("typed: this program is refused, and was not run"
    "in (define y-16)"
    "   code that was checked before relies on what this was: (: y-16 (U Integer String)) and it is never assigned"
    "   give the new one another name")
  (run '(begin
          (typed (: back-16 (U #f (-> Integer Nothing))) (define back-16 #f)
                 (: later-16 (-> Any)) (define later-16 (lambda () 0))
                 (: x-16 Integer) (define x-16 (call/cc (lambda (k) (set! back-16 k) 1)))
                 (: get-16 (-> Integer)) (define (get-16) x-16)
                 (: keep-16 (-> (-> Any) Void)) (define (keep-16 f) (set! later-16 f))
                 (: go-16 (-> Any)) (define (go-16) (let ((k back-16)) (set! back-16 #f) (if k (k 5) (later-16)))))
          (typed (use get-16 keep-16 go-16)
                 (: y-16 (U Integer String)) (define y-16 (if (= (get-16) 1) "tea" 5))
                 (if (string? y-16) (keep-16 (lambda () (string-length y-16))))
                 (go-16) (go-16)))))

;; A form has not come to its end, but has defined c-71, and then a continuation gives that another value.  Another
;; c-71 had the same value, and who uses this one could take it for that.  (Comes early, see below.)  #1553
(test-equal "a form that has not come to its end"
  '("typed: this program is refused, and was not run"
    "in ((: g-71 (-> Integer)) (define (g-71) (vector-ref (vector 1 2 ...) ...)))"
    "   a typed form that has not come to its end defines c-71 in another way, and this one would rely on what it was"
    "   if that one was stopped by an error, take another name here")
  (run '(begin
          (define back-71 #f) (define times-71 0) (define keep-71 #f)
          (define (ask-71) (call-with-current-continuation (lambda (c) (set! back-71 c) 2)))
          (define (q-71) (typed (: c-71 Natural) (define c-71 2)) c-71)
          (q-71)
          (define (p-71)
            (define (go)
              (if (= times-71 0)
                  (let ()
                    (typed (use c-71) (: g-71 (-> Integer)) (define (g-71) (vector-ref (vector 1 2 3) (if (< c-71 3) c-71 0))))
                    (set! keep-71 g-71)))
              0)
            (typed (believe ask-71 (-> Integer)) (believe go (-> Integer))
                   (: c-71 Integer) (define c-71 (ask-71)) (: z-71 Integer) (define z-71 (go)))
            (set! times-71 (+ times-71 1))
            (if (= times-71 1) (back-71 -9) (keep-71)))
          (p-71))))

(test-equal "the same with another name for a variable"
  '("typed: this program is refused, and was not run"
    "in ((: g-72 (-> Integer)) (define (g-72) (vector-ref (vector 1 2 ...) ...)))"
    "   a typed form that has not come to its end defines c-72 in another way, and this one would rely on what it was"
    "   if that one was stopped by an error, take another name here")
  (run '(begin
          (define back-72 #f) (define times-72 0) (define keep-72 #f)
          (define (q-72) (typed (: c-72 Natural) (define c-72 2)) c-72)
          (q-72)
          (define (p-72)
            (define m-72 (call-with-current-continuation (lambda (c) (set! back-72 c) 2)))
            (define y (if keep-72 (keep-72) 0))
            (define (go)
              (if (= times-72 0)
                  (let ()
                    (typed (use c-72) (: g-72 (-> Integer)) (define (g-72) (vector-ref (vector 1 2 3) (if (< c-72 3) c-72 0))))
                    (set! keep-72 g-72)))
              0)
            (typed (believe m-72 Integer) (believe go (-> Integer))
                   (: c-72 Integer) (define c-72 m-72) (: z-72 Integer) (define z-72 (go)))
            (set! times-72 (+ times-72 1))
            (if (= times-72 1) (back-72 -9) (keep-72)))
          (p-72))))

;; A continuation that untyped code has kept comes back into the first form, and c has another value.
;; `below` was made for the old one.  (Once typed code keeps one in a procedure, `c` cannot be used at all: this comes early.)
(test-equal "the variable has another value now"
  '("typed: this program is refused, and was not run"
    "r-18: in (below-18 7)" "   I cannot see that (< 7 c-18)" "   it is not so if (= c-18 0)")
  (run '(begin
          (define back-18 #f) (define times-18 0) (define (after-18) 0)
          (define (ask-18) (call/cc (lambda (k) (set! back-18 k) 5)))
          (typed (believe ask-18 (-> Natural)) (: c-18 Natural) (define c-18 (ask-18)))
          (after-18)
          (typed (use c-18) (define v-18 (make-vector c-18 1))
                 (: below-18 (-> (l : Natural where (< l c-18)) Integer)) (define (below-18 l) (vector-ref v-18 l)))
          (set! after-18 (lambda () (typed (use c-18 below-18) (define r-18 (if (< 7 c-18) (below-18 7) 0)) r-18)))
          (set! times-18 (+ times-18 1))
          (if (= times-18 1) (back-18 9))
          (after-18))))

(test-group "another form cannot give it a value, also where nobody looks" ; #1509
  (fine (: pair (Listof Integer)) (define pair (list 1 2)))
  (says ("change: in (set! pair '())" "   pair is defined outside, and cannot be assigned here")
    (use pair) (: change (-> Integer Integer)) (define (change x) (if (string? x) (begin (set! pair '()) 1) 1)))
  (gives 1 (typed (use pair) (if (pair? pair) (car pair) 0))))

(test-group "a procedure that is defined again"
  (gives 2 (typed (: next (-> Integer Integer)) (define (next n) (+ n 1)) (next 1)))
  (gives 3 (typed (use next) (: later (-> Integer Integer)) (define (later n) (next (next n)))
                  (later 1)))
  (says ("in (define next)"
         "   code that was checked before relies on what this was: (: next (-> Integer Integer)) and it is never assigned"
         "   give the new one another name")
    (: next (-> Integer String)) (define (next n) (number->string n)))
  (still 3 (typed (use later) (later 1)))       ; it was refused, so nothing has changed
  (gives 11 (typed (: next (-> Integer Natural)) (define (next n) (+ 10 (abs n))) (next 1)))
  (gives 21 (typed (use later) (later 1)))
  (fine (: tried (-> Integer Integer)) (define (tried n) n))
  (gives "5" (typed (: tried (-> Integer String)) (define (tried n) (number->string n)) (tried 5)))
  (gives 6 (typed (: odd-one (-> Integer Integer)) (define (odd-one n) (+ n 5)) (odd-one 1)))
  (gives #t (begin (define (odd-one n) "not typed") #t))
  (says ("in (use odd-one)" "   I see no typed form that has defined this odd-one"
         "   if it is not typed, say what to expect of it: (believe odd-one ...)")
    (use odd-one) (+ 1 (odd-one 1)))
  (cond-expand
   (chibi #f)                           ; there it has no value here, and the message says so
   (gauche #f)
   (else (says ("in (define next 5)"
                "   next comes from another typed form, by (use ...), and cannot be defined here too")
           (use next) (define next 5) next))))

(test-group "values"
  (gives 1 (typed (define numbers '(1 2 3)) (: first-number (-> Integer))
                  (define (first-number) (car numbers)) (first-number)))
  (says ("in (define numbers)"
         "   code that was checked before relies on what this was: (: numbers (List 1 2 3)) and it is never assigned"
         "   give the new one another name")
    (define numbers 5))
  (says ("in (define numbers)"
         "   code that was checked before relies on what this was: (: numbers (List 1 2 3)) and it is never assigned"
         "   give the new one another name")
    (: numbers (List Integer Integer Integer)) (define numbers '(1 2 3)) (set! numbers '(4 5 6)))
  (gives 1 (typed (: digits (Listof Natural)) (define digits '(1 2 3)) (: first-digit (-> Natural))
                  (define (first-digit) (if (pair? digits) (car digits) 0)) (first-digit)))
  ;; a test tells what digits is only because nobody assigns it
  (says ("in (define digits)"
         "   code that was checked before relies on what this was: (: digits (Listof Natural)) and it is never assigned"
         "   give the new one another name")
    (: digits (Listof Natural)) (define digits '(7)) (set! digits '()))
  ;; nor may it get another value of this type: the checked code can know more of this one
  (says ("in (define digits)"
         "   code that was checked before relies on what this was: (: digits (Listof Natural)) and it is never assigned"
         "   give the new one another name")
    (: digits (Listof Natural)) (define digits '()))
  (still 1 (typed (use first-digit) (first-digit)))
  ;; of these there can be many with the same value, so the name counts too
  (fine (define symbol 'abc) (define nothing '()) (define yes #t) (define letter-a #\a)
        (define end (eof-object)))
  (gives #t (begin (define symbol-2 'abc) (define nothing-2 '()) (define yes-2 #t)
                   (define letter-2 #\a) (define end-2 (eof-object)) #t))
  (says ("in (use symbol-2)" "   I see no typed form that has defined this symbol-2"
         "   if it is not typed, say what to expect of it: (believe symbol-2 ...)")
    (use symbol-2) symbol-2)
  (says ("in (use nothing-2)" "   I see no typed form that has defined this nothing-2"
         "   if it is not typed, say what to expect of it: (believe nothing-2 ...)")
    (use nothing-2) nothing-2)
  (says ("in (use yes-2)" "   I see no typed form that has defined this yes-2"
         "   if it is not typed, say what to expect of it: (believe yes-2 ...)")
    (use yes-2) yes-2)
  (says ("in (use letter-2)" "   I see no typed form that has defined this letter-2"
         "   if it is not typed, say what to expect of it: (believe letter-2 ...)")
    (use letter-2) letter-2)
  (says ("in (use end-2)" "   I see no typed form that has defined this end-2"
         "   if it is not typed, say what to expect of it: (believe end-2 ...)")
    (use end-2) end-2)
  (gives abc (typed (use symbol) symbol)))

(test-group "a variable that gets other values"
  (fine (define one (list 1)) (: two (U (Listof Integer) String)) (define two one)
        (: change! (-> Void)) (define (change!) (set! two "s"))
        (: in-one (-> Integer)) (define (in-one) (car one)))
  (says ("in (use one)"                         ; at this moment it has the value of two
         "   two has the same value now, and it gets others: one could be another name for it"
         "   if it is not, say so: (believe one ...)")
    (use one) (list-ref one 0))
  (says ("in (use two)"
         "   two gets other values, and only the form that defines it sees when: define a procedure there that gives its value")
    (use two change!) (change!) (list-ref two 0))
  (gives #t (begin (define another-one one) #t))
  (says ("in (use another-one)"
         "   two has the same value now, and it gets others: another-one could be another name for it"
         "   if it is not, say so: (believe another-one ...)")
    (use another-one) (car another-one))
  (gives #t (begin (change!) #t))
  (gives 1 (typed (use another-one) (car another-one)))
  ;; the old code writes into it too, so the new one has to take the same
  (gives 1 (typed (: level Integer) (define level 1) (: level-now (-> Integer))
                  (define (level-now) level) (: level-set! (-> Integer Void))
                  (define (level-set! n) (set! level n)) (level-now)))
  (says ("in (define level)"
         "   code that was checked before relies on what this was: (: level Integer) and it is assigned"
         "   give the new one another name")
    (: level Integer) (define level 5))
  (says ("in (define level)"
         "   code that was checked before relies on what this was: (: level Integer) and it is assigned"
         "   give the new one another name")
    (: level Natural) (define level 5) (set! level 6))
  (says ("in (define level)"
         "   code that was checked before relies on what this was: (: level Integer) and it is assigned"
         "   give the new one another name")
    (: level (U Integer #f)) (define level 5) (set! level 6))
  (gives 7 (typed (: level Integer) (define level 5) (set! level 7) level))
  (gives 7 (typed (use level-now) (level-now))))

(test-group "records"
  (gives 3 (typed (: make-named (-> (U String #f) named))
                  (define-record-type named (make-named name) named? (name name-of))
                  (: long (-> named Integer))
                  (define (long x) (if (and (named? x) (name-of x)) (string-length (name-of x)) 0))
                  (long (make-named "abc"))))
  ;; the reader of a field gives the same each time, and the checked code relies on that
  (says ("in (define name-of)"
         "   code that was checked before relies on what this was: (: name-of (-> named (U String #f))) and it is never assigned"
         "   give the new one another name")
    (use named) (: name-of (-> named (U String #f))) (define (name-of x) #f))
  (says ("in (define named?)"
         "   code that was checked before relies on what this was: (: named? (-> Any Boolean : named)) and it is never assigned"
         "   give the new one another name")
    (: named? (-> Any Boolean)) (define (named? x) #t)))

(test-group "names of standard Scheme"
  (gives 2 (typed (list-ref '(1 2) 1)))
  (says ("in (define list-ref)"
         "   code that was checked before uses the list-ref of standard Scheme here: give this one another name")
    (: list-ref (-> Integer Integer)) (define (list-ref n) n))
  (still-in-patina 2 (list-ref '(1 2) 1))
  (gives "abab" (typed (: square (-> String String)) (define (square s) (string-append s s))
                       (square "ab")))
  (gives 4 (typed (use square) (string-length (square "ab"))))
  (gives "a" (typed (: square (-> String String)) (define (square s) s) (square "a")))
  (gives 2 (typed (vector-ref (vector 1 2) 1)))
  (gives 2 (typed (believe vector-ref (-> Any Any Integer)) (vector-ref (vector 1 2) 1)))
  (cond-expand
   (chibi #f)                           ; these two have a new variable here, before anybody looks
   (gauche #f)
   (else (says ("in (define (base:vector-fill! v) v)"
                "   base:vector-fill! is vector-fill! of standard Scheme here, so this needs another name")
           (define (base:vector-fill! v) v))))
  (gives (1 2) (typed (append '(1) '(2))))
  (gives #t (begin (define (append x) x) #t))   ; what other code does is another matter
  (gives 5 (typed (: append (-> Integer Integer)) (define (append x) x) (append 5)))
  ;; If a macro writes the form, one name can mean two things in it.
  (gives #t (begin (define-syntax add-3 (syntax-rules () ((_ e) (typed (+ (string-length "abc") e)))))
                   #t))
  (gives 4 (add-3 1))
  (test-equal "string-length, and another string-length"
    '("typed: this program is refused, and was not run" "in (string-length \"abc\")"
      "   I do not know string-length"
      "   it is not the one of (scheme base) here: that is not imported, or something hides it")
    (run '(let ((string-length car)) (add-3 (string-length '(1 2)))))))

(test-group "types"
  (gives 1 (typed (define-type Size Natural) (: size (-> Size)) (define (size) 1) (size)))
  (gives "L" (typed (define-type Size (U 'small 'large)) (: letter (-> Size String))
                    (define (letter s) (if (eq? s 'small) "S" "L")) (letter 'large)))
  (says ("in (letter (size))" "   (size) is Size and has to be Size"
         "   two types have this name: there are two definitions or two (All (A) ...), or one that means another type at each call")
    (use letter size) (letter (size)))
  (gives "S" (typed (use letter Size) (: small Size) (define small 'small) (letter small))))

(test-group "a macro defines it, or it becomes a macro"
  (fine (: add-one (-> Integer Integer)) (define (add-one n) (+ n 1))
        (: add-two (-> Integer Integer)) (define (add-two n) (add-one (add-one n))))
  (says ("in (define add-one)"
         "   code that was checked before relies on what this was: (: add-one (-> Integer Integer)) and it is never assigned"
         "   or that was another variable with this name: where macros are at work I cannot see that, so give the new one another name")
    (define-syntax def (syntax-rules () ((_ x e) (define x e)))) (def add-one (lambda (n) "no")))
  (says ("in (define add-one)"
         "   code that was checked before relies on what this was: (: add-one (-> Integer Integer)) and it is never assigned"
         "   give the new one another name")
    (define-values (first-of . add-one) (values 1 2 3)))
  (still 3 (typed (use add-two) (add-two 1)))
  (gives "hey!!" (typed (define-syntax def (syntax-rules () ((_ x e) (define x e))))
                        (: shout (-> String String)) (def shout (lambda (s) (string-append s "!")))
                        (: shout-twice (-> String String)) (define (shout-twice s) (shout (shout s)))
                        (shout-twice "hey")))
  (says ("in (define shout)"
         "   code that was checked before relies on what this was: (: shout (-> String String)) and it is never assigned"
         "   give the new one another name")
    (: shout (-> String Integer)) (define (shout s) (string-length s)))
  (gives 2 (typed (define-syntax thrice (syntax-rules () ((_ e) (begin e e e)))) (thrice 2)))
  (says ("in (thrice 2)" "   I do not know thrice"
         "   a macro is known only in the typed form that defines it")
    (thrice 2))
  ;; Such a form is refused, too.  But a system defines a macro when it reads the form, and that is
  ;; before the checker has its say.
  (says ("in (define-syntax add-one)"
         "   code that was checked before relies on what this was: (: add-one (-> Integer Integer)) and it is never assigned"
         "   or that was another variable with this name: where macros are at work I cannot see that, so give the new one another name")
    (define-syntax add-one (syntax-rules () ((_ n) "no"))))
  (gives "no" (add-one 1)))

(test-group "what somebody believes"
  (gives #t (begin (define (believed n) (+ n 1)) #t))
  (fine (believe believed (-> Integer Integer)) (believe not-yet (-> Integer Integer))
        (: both (-> Integer Integer)) (define (both n) (believed (not-yet n))))
  (fine (: not-yet (-> Integer Natural)) (define (not-yet n) (abs n)))
  (gives 6 (typed (use both) (both -5)))
  (says ("in (define believed)"
         "   code that was checked before relies on what this was: (: believed (-> Integer Integer)) and it is never assigned"
         "   give the new one another name")
    (: believed (-> Integer String)) (define (believed n) "no"))
  (says ("in (define not-yet)"
         "   code that was checked before relies on what this was: (: not-yet (-> Integer Integer)) and it is never assigned"
         "   give the new one another name")
    (: not-yet (-> Integer String)) (define (not-yet n) "no"))
  ;; it was said of what was there then
  (gives #t (begin (define (half n) (quotient n 2)) #t))
  (fine (believe half (-> Integer Integer)))
  (gives 3 (typed (use half) (half 6)))
  (gives #t (begin (define (half n) "no") #t))
  (says ("in (use half)" "   I see no typed form that has defined this half"
         "   if it is not typed, say what to expect of it: (believe half ...)")
    (use half) (half 6)))

(test-group "another name for the same thing"
  (gives #t (begin (typed (: minus-one (-> Integer Integer)) (define (minus-one n) (- n 1)))
                   (define one-less minus-one) #t))
  (gives -2 (typed (use one-less) (: three-less (-> Integer Integer))
                   (define (three-less n) (- (one-less n) 2)) (three-less 1)))
  (says ("in (define one-less)"
         "   code that was checked before relies on what this was: (: one-less (-> Integer Integer)) and it is never assigned"
         "   give the new one another name")
    (: one-less (-> Integer String)) (define (one-less n) "no"))
  ;; the code that uses one-less does not see the variable minus-one
  (gives "x" (typed (: minus-one (-> Integer String)) (define (minus-one n) "x") (minus-one 1)))
  (still -2 (typed (use three-less) (three-less 1))))

(test-group "a refused form changes nothing"
  (gives #t (begin (define witness (vector 0)) #t))
  (gives 1 (typed (: v Integer) (define v 1) (: v-now (-> Integer)) (define (v-now) v) (v-now)))
  (says ("in (+ 1 \"a\")" "   \"a\" has to be Number")
    (: cddr (-> Any String)) (define (cddr x) "s") (define brand-new 5)
    (believe witness (v : (Vectorof Any) where (= (vector-length v) 1)))
    (vector-set! witness 0 'seen) (+ 1 "a"))
  (gives 0 (vector-ref witness 0))
  (still-in-patina () (cddr '(1 2)))
  (cond-expand
   (chibi #f)
   (else (says ("in (use brand-new)" "   brand-new has no value here"
         "   if it is a type: where it is defined, it has to be exported, too") (use brand-new) 1)))
  (says ("in (+ 1 \"a\")" "   \"a\" has to be Number")
    (: v-now (-> Natural)) (define (v-now) 5) (define-type Size String) (+ 1 "a"))
  (still 1 (typed (use v-now) (v-now)))
  (says ("in (+ 1 \"a\")" "   \"a\" has to be Number") (use v) (+ 1 "a"))
  (fine (: cadr (-> Any String)) (define (cadr x) "s"))         ; no checked code has used it
  (gives "s" (typed (use cadr) (cadr 1))))

(test-group "forms that are left before their end"
  ;; what it has defined is known before its last expression runs
  (gives (raised stop)
    (typed (: raise-it (-> Any Nothing)) (define (raise-it x) (raise x))
           (: kept (-> Integer Integer)) (define (kept n) (* n 2)) (raise-it 'stop)))
  (gives 4 (typed (use kept) (kept 2)))
  (gives #t (begin (define (stop-here) (raise 'stop)) #t))
  (gives (raised stop)
    (typed (: lost (-> Integer Integer)) (define (lost n) (* n 2)) (believe stop-here (-> Integer))
           (define v2 (stop-here)) v2))
  (says ("in (use lost)" "   I see no typed form that has defined this lost"
         "   if it is not typed, say what to expect of it: (believe lost ...)")
    (use lost) (lost 2))
  ;; an error leaves a typed form inside a procedure that another one calls, which goes on
  (gives #t
    (begin
      (define (stop) (raise 'stop))
      (define (try)
        (guard (e (#t 5)) (let () (typed (believe stop (-> Integer)) (define got (stop)) got))))
      #t))
  (fine (believe try (-> Any)) (: tried-it Any) (define tried-it (try))
        (: third (-> Integer Integer)) (define (third n) (quotient n 3)))
  (gives 2 (typed (use third) (third 7))))

(test-group "another name for it"
  (gives #t (begin (define my-total one:total) #t))
  (fine (use my-total) (: nothing (-> Integer)) (define (nothing) (my-total '())))
  (fine (: my-total (-> Any Natural)) (define (my-total b) 0))
  (says ("in (define my-total)"
         "   code that was checked before relies on what this was: (: my-total (-> Basket Natural)) and it is never assigned"
         "   give the new one another name")
    (: my-total (-> Any String)) (define (my-total b) "no")))

(test-group "a name that was imported"
  (gives 0 (typed (use one:total) (: nothing-to-pay (-> Integer)) (define (nothing-to-pay) (one:total '()))
                  (nothing-to-pay)))
  (says ("in (define one:total)"
         "   code that was checked before relies on what this was: (: one:total (-> Basket Natural)) and it is never assigned"
         "   give the new one another name")
    (: one:total (-> Any String)) (define (one:total b) "all of it")))

;; The same text runs again, and what others rely on is as before.
(test-group "a form that runs twice"
  (gives #t (begin (define form '(typed (: same (-> Integer Integer)) (define (same n) (+ n 1)))) #t))
  (test-equal "the first time" '() (cdr (run (eval 'form here))))
  (gives 2 (typed (use same) (: same-too (-> Integer Integer)) (define (same-too n) (same n))
                  (same-too 1)))
  (test-equal "and once more" '() (cdr (run (eval 'form here))))
  (says ("in (define same)"
         "   code that was checked before relies on what this was: (: same (-> Integer Integer)) and it is never assigned"
         "   give the new one another name")
    (: same (-> Integer String)) (define (same n) "no"))
  ;; and now it is the same form, because a continuation goes back to the place before it
  (gives #t (begin (define back #f) (define out #f) #t))
  (gives #t (begin (call-with-current-continuation (lambda (k) (set! back k)))
                   (typed (: once (-> Integer Integer)) (define (once n) (+ n 1)))
                   (if out (out 'again))
                   #t))
  (gives 2 (typed (use once) (: once-too (-> Integer Integer)) (define (once-too n) (once n))
                  (once-too 1)))
  (gives again (call-with-current-continuation (lambda (k) (set! out k) (back 1))))
  (says ("in (define once)"
         "   code that was checked before relies on what this was: (: once (-> Integer Integer)) and it is never assigned"
         "   give the new one another name")
    (: once (-> Integer String)) (define (once n) "no")))

(test-group "small forms"
  (fine (use kept))
  (gives 5 (typed (begin (define in-begin 5)) in-begin))
  (gives 6 (typed (use in-begin) (+ in-begin 1))))

;; The same form can run many times, and each time defines other variables.
(test-group "typed in a procedure"
  (gives (11 12 13)
    (begin
      (define (adder n)
        (typed (believe n Integer) (: add (-> Integer Integer)) (define (add m) (+ n m)) add))
      (map (lambda (n) ((adder n) 10)) '(1 2 3))))
  (gives (1 (2 3))
    (begin
      (define (first-and-rest l)
        (typed (believe l (Pairof Any Any)) (list (car l) (cdr l))))
      (first-and-rest '(1 2 3)))))

;; The rest is from somebody who tried to get wrong programs accepted, and got them.
(test-group "others can know more than a type"
  (fine (: a (Listof Integer)) (define a '()) (: b Boolean) (define b (pair? a))
        (: g (-> Integer)) (define (g) (if b (car a) 0)))
  (says ("in (define b)"
         "   code that was checked before relies on what this was: (: b Boolean) and it is never assigned"
         "   give the new one another name")
    (: b Boolean) (define b #t))
  (still 0 (typed (use g) (g)))
  (fine (define text "abc") (: same-text (U String #f)) (define same-text text)
        (: length-of-it (-> Integer)) (define (length-of-it) (string-length same-text)))
  (says ("in (define same-text)"
         "   code that was checked before relies on what this was: (: same-text (U String #f)) and it is never assigned"
         "   give the new one another name")
    (: same-text (U String #f)) (define same-text #f))
  (fine (define five 5) (: more (-> Integer Integer)) (define (more n) (+ n five)))
  (fine (define five 5))                ; this is no other value
  (says ("in (define five)"
         "   code that was checked before relies on what this was: (: five 5) and it is never assigned"
         "   give the new one another name")
    (define five 6)))

(test-group "a new version of a whole form"
  (fine (: down (-> Integer Integer)) (define (down n) (if (< n 1) n (down (- n 1)))))
  (fine (: down (-> Integer Natural)) (define (down n) (if (< n 1) 0 (down (- n 1)))))
  ;; the old one relies on itself, and somebody could still have it
  (says ("in (define down)"
         "   code that was checked before relies on what this was: (: down (-> Integer Natural)) and it is never assigned"
         "   give the new one another name")
    (: down (-> Integer String)) (define (down n) (if (< n 1) "0" (down (- n 1)))))
  (gives #t (begin (define records '(typed (: make-p (-> Integer p)) (define-record-type p (make-p x) p? (x p-x))
                                           (: get (-> p Integer)) (define (get v) (p-x v))))
                   #t))
  (test-equal "with a record" '() (cdr (run (eval 'records here))))
  (test-equal "and once more: p is another type now"
    '("in (define p-x)"
      "   code that was checked before relies on what this was: (: p-x (-> p Integer)) and it is never assigned"
      "   give the new one another name")
    (cdr (run (eval 'records here))))
  (still 4 (typed (use make-p get) (get (make-p 4))))
  (fine (define-type Amount Integer))
  (fine (use Amount) (: twice (-> Amount Amount)) (define (twice n) (* 2 n)))
  (fine (define-type Amount String))    ; when a program runs, types are gone
  (gives 4 (typed (use twice) (twice 2))))

;; `also-top` is the old one, and it calls whatever `bottom` is.
(test-group "a form that is not forgotten"
  (fine (: bottom (-> Integer)) (define (bottom) 1) (: top (-> Integer)) (define (top) (+ 1 (bottom))))
  (gives #t (begin (define also-top top) #t))
  (gives 2 (typed (use also-top) (: far (-> Integer)) (define (far) (also-top)) (far)))
  (says ("in (define bottom)"
         "   code that was checked before relies on what this was: (: bottom (-> Integer)) and it is never assigned"
         "   give the new one another name")
    (: bottom (-> String)) (define (bottom) "no") (: top (-> Integer)) (define (top) 5))
  (still 2 (typed (use far) (far)))
  (fine (: under (-> Integer)) (define (under) 1))
  (gives #t (begin (define over (typed (use under) (ann (lambda () (+ 1 (under))) (-> Integer)))) #t))
  (says ("in (define under)"            ; it is in use, and no name says so
         "   code that was checked before relies on what this was: (: under (-> Integer)) and it is never assigned"
         "   give the new one another name")
    (: under (-> String)) (define (under) "no"))
  (fine (: hook-1 (-> Integer Any)) (define (hook-1 n) n)
        (: set-hook! (-> Void)) (define (set-hook!) (set! hook-1 (lambda (n) "a text"))))
  (says ("in (define hook-1)"
         "   code that was checked before relies on what this was: (: hook-1 (-> Integer Any)) and it is assigned"
         "   give the new one another name")
    (: hook-1 (-> Integer Integer)) (define (hook-1 n) n))
  (fine (: thing Any) (define (thing) 1) (: call-it (-> Any))
        (define call? (procedure? thing)) (define (call-it) (if call? thing 0)))
  (says ("in (define thing)"
         "   code that was checked before relies on what this was: (: thing Any) and it is never assigned"
         "   give the new one another name")
    (: thing Any) (define thing 5)))

;; What a name means can change between the moment when a form is read and the one when it runs.
(test-group "later"
  (gives #t (begin (define (e-and-1) (typed (+ 1 (exp 1)))) #t))
  (gives #t (begin (define (exp x) "s") #t))
  (test-equal "exp is not imported"
    '("typed: this program is refused, and was not run" "in (exp 1)" "   I do not know exp"
      "   it is not the one of (scheme inexact) here: that is not imported, or something hides it")
    (run '(e-and-1)))
  ;; while a form runs, another one is checked that relies on what the first one is to replace
  (cond-expand
   (chibi #f)                           ; there it has no value while the form runs
   (else
    (gives #t (begin (define (hook)
                       (eval '(typed (use old) (: of-old (-> Integer)) (define (of-old) (+ 1 (old 1)))) here)
                       0)
                     #t))
    (fine (: old (-> Integer Integer)) (define (old n) n))
    (says ("in ((: of-old (-> Integer)) (define (of-old) (+ 1 (old 1))))"
           "   a typed form that has not come to its end defines old in another way, and this one would rely on what it was"
           "   if that one was stopped by an error, take another name here")
      (believe hook (-> Any)) (define waited (hook)) (: old (-> Integer String)) (define (old n) "no"))))
  ;; the same for a name of standard Scheme; in chibi and Gauche it is empty at that moment
  (cond-expand
   (chibi #f) (gauche #f)
   (else
    (gives #t (begin (define (hook-2)
                       (eval '(typed (: three (-> Integer)) (define (three) (+ 1 (truncate 3)))) here))
                     #t))
    (says ("in ((: three (-> Integer)) (define (three) (+ 1 (truncate 3))))"
           "   a typed form that has not come to its end defines truncate in another way, and this one would rely on what it was"
           "   if that one was stopped by an error, take another name here")
      (believe hook-2 (-> Any)) (define also-waited (hook-2))
      (: truncate (-> Integer String)) (define (truncate n) "no"))))
  ;; on some systems a name is empty while the form runs that defines it again
  (fine (: step (-> Integer Integer)) (define (step n) (+ n 1))
        (: two-steps (-> Integer Integer)) (define (two-steps n) (step (step n))))
  (says ("in (define step)"
         "   code that was checked before uses this, and this form does something before it defines it again: define it first")
    (use two-steps) (define three (two-steps 1))
    (: step (-> Integer Integer)) (define (step n) (+ n 2)))
  (says ("in (define step)"             ; it does something before it has a value itself
         "   code that was checked before uses this, and this form does something before it defines it again: define it first")
    (use two-steps) (: step (-> Integer Integer)) (define step (begin (two-steps 1) (lambda (n) (+ n 2)))))
  (cond-expand (chibi #f)
   (else
    (gives 5 (typed (use two-steps) (: step (-> Integer Integer)) (define (step n) (+ n 2))
                    (define five-now (two-steps 1)) five-now))
    ;; this calls nothing that others could have written
    (fine (define table (vector 1 (+ 1 1))) (: step (-> Integer Integer)) (define (step n) (+ n 3))))))

;; A form in a recursive procedure is there more than once at a time, and each run is for itself.
(test-group "a form in the middle of itself"
  (fine (: num (-> Integer Integer)) (define (num n) n) (: str (-> Integer String)) (define (str n) "s"))
  (gives #t
    (begin
      (define (island g go)
        (typed (use g) (believe go (-> Any)) (define went (go)) (define f g) f))
      #t))
  ;; the run in the middle is refused, except in Gauche: f has no value yet, so it could be the other f
  (test-equal "the first run ends last" 6
    (car (run '(begin
                 (define h (island num (lambda () (guard (e (#t 0)) (island str (lambda () (raise 'stop)))))))
                 (typed (use h) (+ 1 (h 5))))))))

;; The run in the middle is at its end, and the first one is not: it will give `found` another value.
(test-group "one of two runs has ended"
  (gives #t
    (begin
      (define runs 0)
      (define finds '(typed (believe find (-> (Listof Integer))) (: found (Listof Integer)) (define found (find))))
      (define (find)
        (set! runs (+ runs 1))
        (if (= runs 2) '(1)
            (begin (eval finds here)
                   (eval '(typed (use found) (: any-found? Boolean) (define any-found? (pair? found))) here)
                   '())))
      #t))
  (test-equal "found is not to be used yet"
    '("typed: this program is refused, and was not run"
      "in ((: any-found? Boolean) (define any-found? (pair? found)))"
      "   a typed form that has not come to its end defines found in another way, and this one would rely on what it was"
      "   if that one was stopped by an error, take another name here")
    (run '(eval finds here))))

;; A macro writes the last definition, so `typed` cannot see that it is one.
(test-group "the last definition is written by a macro"
  (fine (: last-one (-> Integer)) (define (last-one) 1))
  (gives #t
    (begin (define (at-the-end)
             (eval '(typed (use last-one) (: after-it (-> Integer)) (define (after-it) (+ (last-one) 1))) here))
           #t))
  (test-assert "its new version is still to come"
    (member "typed: this program is refused, and was not run"
      (run '(typed (believe at-the-end (-> Any))
                   (define-syntax def (syntax-rules () ((_ x e) (define x e))))
                   (: last-one (-> String)) (def last-one (begin (at-the-end) (lambda () "s"))))))))

;; A form that has a macro of its own comes to its end like others.
(test-group "a macro in one place, a procedure in another"
  (gives 2 (let () (typed (define-syntax to-ground (syntax-rules () ((_ e) (+ e 1)))) (define z (to-ground 1)) z)))
  (fine (: to-ground (-> Integer Integer)) (define (to-ground n) (if (> n 0) (to-ground (- n 1)) n))))

;; A continuation goes back to before a form, and it runs again.  In the second run spot-x is
;; new already, and the-spot is still the old one, when `fire` calls `total-of-it`.
(test-group "back to before a form"
  (gives #t (begin (define back #f) (define rounds 0) #t))
  (fine (: hooked (-> Integer)) (define hooked (lambda () 0))
        (: on! (-> (-> Integer) Void)) (define (on! f) (set! hooked f))
        (: fire (-> Integer)) (define (fire) (hooked)))
  (test-assert "the second run is refused"
    (member "typed: this program is refused, and was not run"
      (run '(begin
              (call-with-current-continuation (lambda (k) (set! back k)))
              (typed (use fire)
                     (: make-spot (-> Integer spot)) (define-record-type spot (make-spot x) spot? (x spot-x))
                     (: total-of-it (-> Integer)) (define (total-of-it) (spot-x the-spot))
                     (define the-spot (begin (fire) (make-spot 1))))
              (typed (use total-of-it on!) (on! total-of-it))
              (set! rounds (+ rounds 1))
              (if (< rounds 2) (back 1))))))
  (gives 1 rounds))

;; Its own form has read what it does, and other forms know nothing of it but a type, if one is good
;; for everything that it can be given (#1309)
(test-group "a procedure without a type line"
  (gives 3 (typed (define (grow n) (+ n 1)) (define (first-one) 5) (define other first-one)
                  (define (unread x) (list x)) (define twice-grow grow)
                  (: grown (-> Integer Integer)) (define (grown n) (grow n))
                  (: same-grown (-> Integer Integer)) (define (same-grown n) (twice-grow n))
                  (first-one) (grown 2)))
  (says ("in (use grow)"
         "   nobody has said what grow takes and gives, and without that only its own form can call it: it needs a type line, such as (: grow (-> ...))")
    (use grow) (grow 1))
  (says ("in (use twice-grow)"
         "   nobody has said what twice-grow takes and gives, and without that only its own form can call it: it needs a type line, such as (: twice-grow (-> ...))")
    (use twice-grow) (twice-grow 1))
  (gives 6 (typed (use first-one) (+ 1 (first-one))))
  (gives 7 (typed (use other) (+ 2 (other))))
  (gives ("a") (typed (use unread) (unread "a")))
  (says ("in (string-append (unread \"a\") \"b\")"
         "   (unread \"a\") is (List Any) and has to be String")
    (use unread) (string-append (unread "a") "b"))
  (says ("in (define grow)"
         "   code that was checked before relies on what this did, and not only on its type, because it had no type line"
         "   give the new one another name")
    (: grow (-> Integer String)) (define (grow n) "a"))
  (still 5 (typed (use grown) (grown 4)))
  (says ("in (define twice-grow)"
         "   code that was checked before relies on what this did, and not only on its type, because it had no type line"
         "   give the new one another name")
    (: twice-grow (-> Integer String)) (define (twice-grow n) "a"))
  (still 5 (typed (use same-grown) (same-grown 4)))
  (says ("in (define grown)"
         "   code that was checked before relies on what this was: (: grown (-> Integer Integer)) and it is never assigned"
         "   give the new one another name")
    (define (growing n) (+ n 1)) (define grown growing) (growing 1))
  ;; also if it has a type, and the new one has the same
  (says ("in (define first-one)"
         "   code that was checked before relies on what this did, and not only on its type, because it had no type line"
         "   give the new one another name")
    (define (first-one) 6))
  ;; of this one others have only seen the type, and the new one fits
  (fine (define (unread x) (list 5)))
  (says ("in (define unread)"
         "   code that was checked before relies on what this was: (: unread (-> Any (List Any) : Any)) and it is never assigned"
         "   give the new one another name")
    (define (unread) 5))
  ;; and this one nobody has seen
  (fine (define (alone x) x))
  (fine (define (alone) 5))
  (says ("alone: in (+ x 1)"
         "   x is Any and has to be Number"
         "   nobody has said what x is: alone needs a type line, such as (: alone (-> ...))")
    (define (alone x) (+ x 1)))
  ;; and if it is asked for, then what is wrong with it has not been forgotten
  (gives (3 1)
         (typed (define (one-or-that x) (if x 1 (list length-of))) (define (length-of x) (string-length x))
                (list (length-of "abc") (one-or-that #t))))
  (says ("in (use length-of)"
         "   nobody has said what length-of takes and gives, and without that only its own form can call it: it needs a type line, such as (: length-of (-> ...))")
    (use length-of) (length-of 5))
  ;; that others could not call `one-up` is not said while nobody asks for it
  (gives 2 (typed (define (one-up x) (+ x 1)) (define (up-one a) (if (pair? a) (list one-up) (one-up 1)))
                  (up-one 1)))
  ;; a form that runs once more defines the same
  (gives (1 2)
    (begin
      (define (once-more n) (typed (believe n Integer) (define (grow-2 k) (+ k 1)) (define r (grow-2 n)) r))
      (let* ((a (once-more 0)) (b (once-more 1))) (list a b)))))

;; What is printed belongs to the look at this form.  Of what is only looked at for other forms, as
;; `count-to` here, nothing is printed.
(test-group "watch-loops!"
  (test-equal '(3 "round 1: i is Natural; (= i 0)" "round 2: i is Natural")
    (run '(begin (watch-loops! #t)
                 (typed (define (count-to n) (let loop ((i 0)) (if (eqv? i n) i (loop (+ i 1))))) (count-to 3)))))
  (test-equal '(3 "round 1: i is Natural; (= i 0)" "round 2: i is Natural; (<= i 3)")
    (run '(typed (let loop ((i 0)) (if (= i 3) i (loop (+ i 1)))))))
  (gives 3 (begin (watch-loops! #f) (typed (let loop ((i 0)) (if (= i 3) i (loop (+ i 1))))))))

(test-group "a form in a procedure that calls itself"
  (gives 14
    (begin
      (define (count-up n)
        (typed (believe n Integer) (believe count-up (-> Integer Integer))
               (define before (if (= n 0) 10 (count-up (- n 1))))
               (: next-one (-> Integer)) (define (next-one) (+ 1 before))
               (next-one)))
      (count-up 3))))

(test-group "a number that is not equal to itself"
  (gives #t (typed (: q Real) (define q (/ 0. 0.)) (: is-q (-> Boolean)) (define (is-q) (= q q)) #t))
  (says ("in (define q)"
         "   code that was checked before relies on what this was: (: q Real) and it is never assigned"
         "   give the new one another name")
    (: q String) (define q "no")
    (: also-q String) (define also-q q)))

(test-group "a macro that writes typed forms"
  (gives 1
    (begin
      (define-syntax with-helper
        (syntax-rules ()
          ((_ name) (typed (: helper (-> Integer)) (define (helper) 1)
                           (: name (-> Integer)) (define (name) (helper))))))
      (with-helper from-macro)
      (typed (use from-macro) (from-macro)))))

;; In what such a macro writes, two names can be written alike and be two variables: one is from the
;; template, and one from whoever uses the macro.
(define-syntax says-in
  (syntax-rules ()
    ((_ (line ...) form)
     (test-equal (as-text 'form) '("typed: this program is refused, and was not run" line ...) (run 'form)))))
(test-group "one name and two variables, and a macro has written the form (#1434)"
  (gives 1
    (begin
      (define hidden "text")
      (define (doubled-34 n) (* 2 n))
      (define-syntax with-hidden
        (syntax-rules () ((_ name e) (typed (define hidden 1) (: name Integer) (define name (+ hidden e))))))
      (define-syntax with-parameter
        (syntax-rules () ((_ name e) (typed (: name (-> Integer Integer)) (define (name arg) (+ arg e))))))
      (define-syntax with-variable
        (syntax-rules () ((_ name e) (typed (define name (let ((tmp 1)) (+ tmp e)))))))
      (define-syntax with-use
        (syntax-rules () ((_ name e) (typed (use used-34) (define name (+ (used-34) e))))))
      (define-syntax with-belief
        (syntax-rules ()
          ((_ name d e) (typed (believe doubled-34 (-> Integer Integer)) d (define name (+ (doubled-34 1) e))))))
      (define-syntax with-type
        (syntax-rules ()
          ((_ name low) (typed (: name (-> (n : Integer) (m : Integer where (< low m)) Integer)) (define (name n m) m)))))
      (define-syntax with-export
        (syntax-rules ()
          ((_ name e)
           (typed (export name) (: hidden (-> Integer)) (define (hidden) 1)
                  (: name (-> Integer)) (define (name) (+ (hidden) e))))))
      (define-syntax with-quote
        (syntax-rules ()
          ((_ name e)
           (typed (define-syntax two-34 (syntax-rules () ((_ a) (list 'a 'e)))) (define name (+ 1 (car (two-34 5))))))))
      (define-syntax with-wrong-quote
        (syntax-rules ()
          ((_ name e)
           (typed (define-syntax pair-34 (syntax-rules () ((_ a) '(a . e)))) (define name (+ 1 (cdr (pair-34 5))))))))
      (typed (: used-34 (-> Integer)) (define (used-34) 4))
      1))
  ;; what the form defines has to be one variable
  (says-in ("in (define hidden 1)" "   a macro has written this form, and hidden stands for two variables in it"
            "   give one of them another name")
    (with-hidden sum-34 hidden))
  ;; inside of a procedure they are told apart
  (says-in ("add-34: in (+ arg arg)" "   I do not know arg - it is no variable here"
            "   if it comes from a library, say what it takes and gives: (believe arg (-> ...))")
    (with-parameter add-34 arg))
  (gives 6 (begin (with-parameter add-34 (let ((arg "text")) (string-length arg))) (add-34 2)))
  (says-in ("sum-34: in (+ tmp tmp)" "   I do not know tmp - it is no variable here"
            "   if it comes from a library, say what it takes and gives: (believe tmp (-> ...))")
    (with-variable sum-34 tmp))
  (gives 5 (begin (with-variable sum-34 (let ((tmp "text")) (string-length tmp))) sum-34))
  ;; what it uses or believes comes from outside, and there both can be one
  (gives 8 (begin (with-use both-34 (used-34)) both-34))
  (says-in ("in (use used-34)" "   a macro has written this form, and used-34 stands for two variables in it"
            "   give one of them another name")
    (let ((used-34 (lambda () "text"))) (with-use neither-34 (used-34)) neither-34))
  (gives 6 (begin (with-belief believed-34 (define one-34 1) (doubled-34 2)) believed-34))
  (says-in ("in (believe doubled-34 (-> Integer Integer))"
            "   a macro has written this form, and doubled-34 stands for two variables in it"
            "   give one of them another name"
            "in (believe doubled-34 (-> Integer String))"
            "   a macro has written this form, and doubled-34 stands for two variables in it"
            "   give one of them another name")
    (with-belief no-34 (believe doubled-34 (-> Integer String)) (string-length (doubled-34 2))))
  ;; and a parameter in a type line is not the one of whoever gives the rest of the line
  (gives 1 (begin (typed (: n Integer) (define n 5)) 1))
  (says-in ("in (: between (-> (n : Integer) (m : Integer where (< n m)) Integer))"
            "   a macro has a n of its own in this type, and gets another one: call it something else")
    (with-type between n))
  ;; others see what is exported by its name, so that has to be one variable, too
  (gives 6 (begin (with-export exported-34 (let ((shown "text")) (+ 1 (string-length shown)))) (exported-34)))
  (says-in ("in (define (hidden) 1)" "   a macro has written this form, and hidden stands for two variables in it"
            "   give one of them another name"
            "in (define (hidden) (+ (hidden) 1))"
            "   a macro has written this form, and hidden stands for two variables in it"
            "   give one of them another name")
    (with-export hidden 1))
  ;; a macro of the form puts something for its own a, behind a quote too, and not for another a
  (gives 6 (begin (with-quote quoted-34 a) quoted-34))
  (says-in ("no-34: in (+ 1 (cdr '(5 . a)))" "   (cdr '(5 . a)) is 'a and has to be Number")
    (with-wrong-quote no-34 a)))

(test-group "a variable of a procedure is not the one of that name outside (#1435)"
  ;; the systems have different things in it before its definition has run
  (gives "s"
    (begin
      (typed (: h-35 (-> Integer)) (define (h-35) 1) (: g-35 (-> Integer)) (define (g-35) (h-35)))
      (define (p-35) (typed (: h-35 (-> String)) (define (h-35) "s")) (h-35))
      (p-35)))
  (gives 1 (h-35))
  ;; a procedure that runs again has the same constants again
  (gives "x"
    (begin
      (define (q-35 n)
        (typed (define a-35 "x") (: b-35 (-> String)) (define (b-35) a-35))
        (if (= n 0) (b-35) (begin (q-35 (- n 1)) (b-35))))
      (q-35 1)))
  (gives (3 3)
    (begin
      (define (r-35)
        (typed (define c-35 "abc") (define d-35 '(1 2)) (define e-35 '#(1 2)))
        (typed (use c-35 d-35 e-35) (define f-35 (if (< 1 (vector-ref e-35 1)) (string-length c-35) (car d-35))))
        f-35)
      (list (r-35) (r-35))))
  (gives (2 2)
    (begin
      (define (s-35) (typed (define i-35 (list 1 2))) (typed (use i-35) (define j-35 (length i-35))) j-35)
      (list (s-35) (s-35))))
  ;; the form that uses k-35 is in the procedure, and then k-35 is defined at the top
  (gives "k"
    (begin (define (t-35) (typed (define k-35 "k")) (typed (use k-35) (define l-35 k-35)) l-35) (t-35)))
  (fine (: k-35 (-> Integer)) (define (k-35) 2))
  (gives 2 (k-35))
  ;; at the top another constant is still refused, and also the same one from another form
  (fine (define m-35 "m"))
  (fine (use m-35) (: n-35 (-> String)) (define (n-35) m-35))
  (says ("in (define m-35)" "   code that was checked before relies on what this was: (: m-35 \"m\") and it is never assigned"
         "   give the new one another name")
    (define m-35 '(1 2)))
  (still "m" (n-35))
  ;; what is no name is refused, and the checker says it
  (test-equal "typed: this program is refused, and was not run" (car (run '(typed (use (m-35 n-35)) 1)))))
;; Nobody could say which Integer is meant, also if a variable hides the type (#1439).
(says ("f-39: in (: f-39 (All (Integer) (-> Integer Any)))"
       "   this is a type already, so the variable needs another name: Integer")
  (export f-39) (define Integer 5) (: f-39 (All (Integer) (-> Integer Any))) (define (f-39 x) x))
;; z-36 holds what a-36 has, and a form uses it.  Then a continuation goes back, and the first form gives z-36
;; its own constant again.  That is one of the same form, but not the one that was used.
(test-equal "a constant of the same form under another name (#1435)"
  '("typed: this program is refused, and was not run" 1)
  (let ((said (run '(begin
                      (define back-36 #f) (define times-36 0) (define z-36 #f) (define sizes-36 '())
                      (call-with-current-continuation (lambda (k) (set! back-36 k)))
                      (typed (define a-36 "x") (define z-36 '(1)))
                      (if (> times-36 0) (set! sizes-36 (cons 'again sizes-36)))
                      (define z-36 a-36)
                      (typed (use z-36) (: size-36 (-> Integer)) (define (size-36) (string-length z-36)))
                      (set! sizes-36 (cons (size-36) sizes-36))
                      (set! times-36 (+ times-36 1))
                      (if (< times-36 2) (back-36 1))
                      sizes-36))))
    (list (car said) (eval '(car sizes-36) here))))

(test-group "a guard: what uses it has the procedure behind it"
  (fine (export doubled) (: doubled (-> Integer Integer)) (define (doubled n) (* 2 n)))
  (gives 8 (typed (use doubled) (: four-times (-> Integer Integer))
                  (define (four-times n) (doubled (doubled n))) (four-times 2)))
  (says ("in (define doubled)"
         "   code that was checked before has the procedure behind the guard of this one, and would not see another"
         "   give the new one another name")
    (: doubled (-> Integer Integer)) (define (doubled n) (+ n n)))
  (says ("in (define doubled)"
         "   code that was checked before has the procedure behind the guard of this one, and would not see another"
         "   give the new one another name")
    (export doubled) (: doubled (-> Integer Integer)) (define (doubled n) (+ n n)))
  ;; nothing has used this one, and what the form has besides it is nobody's business
  (fine (export tripled) (: helper (-> Integer Integer)) (define (helper n) (* 3 n))
        (: tripled (-> Integer Integer)) (define (tripled n) (helper n)))
  (fine (export tripled) (: helper (-> String String)) (define (helper s) s)
        (: tripled (-> String String)) (define (tripled s) (helper (string-append s s s))))
  (gives "aaa" (tripled "a"))
  (gives "typed: argument 1 of tripled has to be String, and it is" (tripled 1)))

(test-group "what is exported comes after all that runs"
  (fine (: number-now (-> Integer)) (define (number-now) 1) (: asks-it (-> Integer)) (define (asks-it) (number-now)))
  (says ("in (define number-now)"
         "   code that was checked before uses this, and this form does something before it defines it again: define it first")
    (use asks-it) (export number-now y)
    (: number-now (-> Integer)) (define (number-now) 2) (define y (asks-it)))
  (fine (export number-now) (: number-now (-> Integer)) (define (number-now) 2) (define y (list 1 2)))
  (gives 2 (asks-it)))

(test-group "a form that exports remembers what it believes"
  (gives #t (begin (define (hoped x) x) (define hoped-limit 5) #t))
  (fine (export hopes) (believe hoped (-> Integer Integer)) (: hopes (-> Integer)) (define (hopes) (+ 1 (hoped 1))))
  (says ("in (define hoped)"
         "   code that was checked before relies on what this was: (: hoped (-> Integer Integer)) and it is never assigned"
         "   give the new one another name")
    (: hoped (-> Integer String)) (define (hoped x) "a"))
  (still 2 (typed (use hopes) (hopes)))
  (fine (export below) (believe hoped-limit Integer)
        (: below (-> (i : Integer where (< i hoped-limit)) Integer)) (define (below i) i))
  (says ("in (define hoped-limit)"
         "   code that was checked before relies on what this was: (: hoped-limit Integer) and it is never assigned"
         "   give the new one another name")
    (export hoped-limit) (define hoped-limit "a"))
  (still 1 (below 1)))

(test-group "a test that a type asks for (#1313)"
  (fine (: tiny? (-> Integer Boolean)) (define (tiny? n) (below? n 10))
        (: below? (-> Integer Integer Boolean)) (define (below? n k) (< n k)))
  (gives 4 (typed (use tiny?) (: root (-> (n : Integer where (tiny? n)) (r : Integer where (< r 10))))
                  (define (root n) n) (root 4)))
  (says ("in (root 40)" "   I cannot see that (tiny? 40)") (use root) (root 40))
  (gives 5 (typed (use root tiny?) (: tiny-root (-> Integer Integer)) (define (tiny-root n) (if (tiny? n) (root n) 0)) (tiny-root 5)))
  (says ("in (define tiny?)"
         "   code that was checked before relies on what this test did: a type there asks for it, or for one that calls it, or what its answer means was needed there"
         "   give the new one another name")
    (: tiny? (-> Integer Boolean)) (define (tiny? n) #t))
  (says ("in (define below?)"
         "   code that was checked before relies on what this test did: a type there asks for it, or for one that calls it, or what its answer means was needed there"
         "   give the new one another name")
    (: below? (-> Integer Integer Boolean)) (define (below? n k) #t))
  (still 5 (typed (use tiny-root) (tiny-root 5)))
  (fine (: free? (-> Integer Boolean)) (define (free? n) (and (< n 10) (not (free? (+ n 1))))))
  (gives #t (typed (: free? (-> Integer Boolean)) (define (free? n) #t) (free? 5)))
  (says ("one: in (: one (-> (n : Integer where (tall? n)) Integer))"
         "   I do not see that tall? always gives the same answer for the same arguments, so a type cannot speak of it"
         "   this is in the way: (set! tall? ...)")
    (: tall? (-> Integer Boolean)) (define (tall? n) (< 10 n))
    (: one (-> (n : Integer where (tall? n)) Integer)) (define (one n) n)
    (set! tall? (lambda (n) #t)))
  (fine (believe told? (-> Integer Boolean)))
  (says ("two: in (: two (-> (n : Integer where (told? n)) Integer))"
         "   this is not a test that a type can use: (told? n)")
    (believe told? (-> Integer Boolean))
    (: two (-> (n : Integer where (told? n)) Integer)) (define (two n) n)))

(test-group "a test that calls something else now"
  (fine (: under? (-> Integer Boolean)) (define (under? n) (< -1 n 3))
        (: small? (-> Integer Boolean)) (define (small? n) (under? n)))
  (fine (: under? (-> Integer Boolean)) (define (under? n) #t))
  (says ("pick: in (: pick (-> (n : Integer where (small? n)) Integer))"
         "   I do not see that small? always gives the same answer for the same arguments, so a type cannot speak of it"
         "   this is in the way: (define under? ...) in a later typed form")
    (use small?) (: pick (-> (n : Integer where (small? n)) Integer))
    (define (pick n) (vector-ref (vector 1 2 3) n)))
  (gives 5 (typed (use under?) (: any (-> (n : Integer where (under? n)) Integer)) (define (any n) n)
                  (if (under? 5) (any 5) 0)))
  (fine (: short? (-> (Listof Integer) Boolean))
        (define (short? l) (or (null? l) (and (< (car l) 3) (short? (cdr l)))))
        (: short-too? (-> (Listof Integer) Boolean)) (define short-too? short?))
  (fine (: short? (-> (Listof Integer) Boolean)) (define (short? l) #t))
  (says ("one: in (: one (-> (l : (Listof Integer) where (short-too? l)) Integer))"
         "   I do not see that short-too? always gives the same answer for the same arguments, so a type cannot speak of it"
         "   this is in the way: (define short? ...) in a later typed form")
    (use short-too?) (: one (-> (l : (Listof Integer) where (short-too? l)) Integer)) (define (one l) 1))
  ;; one of several types is called by a test that a type asks for
  (fine (: low? (case-> (-> Integer Boolean) (-> Char Boolean))) (define (low? x) (and (number? x) (< x 3)))
        (: lowest? (-> Integer Boolean)) (define (lowest? n) (low? n))
        (: low (-> (n : Integer where (lowest? n)) Integer)) (define (low n) n))
  (says ("in (define low?)"
         "   code that was checked before relies on what this test did: a type there asks for it, or for one that calls it, or what its answer means was needed there"
         "   give the new one another name")
    (: low? (case-> (-> Integer Boolean) (-> Char Boolean))) (define (low? x) #t))
  ;; a form that was refused has asked for nothing
  (fine (: tiny-one? (-> Integer Boolean)) (define (tiny-one? n) (< n 3)))
  (says ("in (car 5)" "   5 has to be (Pairof Any Any)")
    (use tiny-one?) (: of-tiny (-> (n : Integer where (tiny-one? n)) Integer)) (define (of-tiny n) n) (car 5))
  (fine (: tiny-one? (-> Integer Boolean)) (define (tiny-one? n) (< n 4)))
  (gives 3 (typed (use tiny-one?) (: of-tiny (-> (n : Integer where (tiny-one? n)) (m : Integer where (< m 4))))
                  (define (of-tiny n) n) (of-tiny 3)))
  ;; also not that somebody looks at a text and remembers what was there
  (fine (: in-row? (-> Integer Boolean)) (define (in-row? n) (<= 0 n 2))
        (: seat? (-> Integer Boolean)) (define (seat? n) (in-row? n)))
  (says ("sit: in (define (sit n) \"no\")" "   \"no\" has to be Integer")
    (use seat?) (: sit (-> (n : Integer where (seat? n)) Integer)) (define (sit n) "no"))
  (fine (: in-row? (-> Integer Boolean)) (define (in-row? n) #t))
  (says ("sit: in (: sit (-> (n : Integer where (seat? n)) Integer))"
         "   I do not see that seat? always gives the same answer for the same arguments, so a type cannot speak of it"
         "   this is in the way: (define in-row? ...) in a later typed form")
    (use seat?) (: sit (-> (n : Integer where (seat? n)) Integer)) (define (sit n) (vector-ref (vector 1 2 3) n)))
  ;; what an older definition says to its arguments, if it does not call itself by a name that has another one now
  (fine (: ten? (-> Integer Boolean)) (define (ten? n) (< n 10)))
  (gives 5 (begin (define below-ten? ten?) 5))
  (fine (: ten? (-> Integer Boolean)) (define (ten? n) (< n 20)))
  (gives 1 (typed (use below-ten?) (: f-ten (-> (n : Integer where (below-ten? n)) Integer))
                  (define (f-ten n) (if (< n 10) n (car '()))) (f-ten 1)))
  ;; a test for which no type asks: somebody relies on it only if the form is refused without that
  (fine (: digit? (-> Integer Boolean)) (define (digit? n) (<= 0 n 9))
        (: say-it (-> Integer Integer)) (define (say-it n) (if (digit? n) n 0)))
  (fine (: digit? (-> Integer Boolean)) (define (digit? n) (<= 0 n 8)))
  (gives 1 (typed (use digit?) (: at-digit (-> Integer Integer))
                  (define (at-digit n) (if (digit? n) (vector-ref (make-vector 9 1) n) 0)) (at-digit 8)))
  (says ("in (define digit?)"
         "   code that was checked before relies on what this test did: a type there asks for it, or for one that calls it, or what its answer means was needed there"
         "   give the new one another name")
    (: digit? (-> Integer Boolean)) (define (digit? n) (<= 0 n 9)))
  ;; a variable of another form
  (fine (define a-limit-of-ten 10))
  (gives 1 (typed (use a-limit-of-ten) (: in-ten? (-> Integer Boolean)) (define (in-ten? n) (< -1 n a-limit-of-ten))
                  (: at-ten (-> (n : Integer where (in-ten? n)) Integer))
                  (define (at-ten n) (vector-ref (make-vector 10 1) n)) (at-ten 9)))
  ;; nobody knows whether what is only believed stays as it is
  (gives 5 (begin (define a-limit 5) a-limit))
  (fine (believe a-limit Integer))
  (says ("three: in (: three (-> (n : Integer where (in-it? n)) Integer))"
         "   I do not see that in-it? always gives the same answer for the same arguments, so a type cannot speak of it"
         "   this is in the way: a-limit")
    (use a-limit) (: in-it? (-> Integer Boolean)) (define (in-it? n) (< n a-limit))
    (: three (-> (n : Integer where (in-it? n)) Integer)) (define (three n) n)))

(test-group "a procedure whose type a rule computes"
  (gives (-> Any Integer) (begin (type-rule! 'one-type (lambda (types) '(-> Any Integer))) '(-> Any Integer)))
  (gives 1 (begin (define (one x) 1) (one 0)))
  (gives 2 (typed (believe one (-> Any Any) by one-type) (define (two-ones) (+ 1 (one 1))) (two-ones)))
  (says ("in (define one)"
         "   code that was checked before relies on what a type rule has said of this"
         "   give the new one another name")
    (: one (-> Any Any)) (define (one x) "s"))
  (still 2 (typed (use one) (+ 1 (one 1)))))

;; The attacks of #1314 (#1460).
(define no-same "   same-1? asks whether two things are the same, with (eqv? a b) - and what has a procedure in it is another thing behind a guard")
(define no-same-2 "   so where something is exported, or used that was, a type can only ask for it if no procedure fits its type line, and Any fits all")
(define (refused . lines) (cons "typed: this program is refused, and was not run" lines))
(test-group "a guard makes another object, and a test can see that"
  (fine (export same-1?) (: same-1? (-> (-> Integer Integer) (-> Integer Integer) Boolean))
        (define (same-1? a b) (eqv? a b)))
  (test-equal "the test itself has a guard" (refused "h-1: in (: h-1 (-> (g : (-> Integer Integer)) (x : Integer where (same-1? ...))))" no-same no-same-2)
    (run '(typed (use same-1?)
            (: h-1 (-> (g : (-> Integer Integer)) (x : Integer where (same-1? g g))))
            (define (h-1 g) (if (same-1? g g) 5 (raise 1)))
            (let* ((g (ann (lambda (x) x) (-> Integer Integer))) (y (h-1 g))) (if (same-1? g g) y (car '()))))))
  ;; definitions have what is behind the guards, and expressions have not
  (fine (export l-2 g-2) (: l-2 (-> Integer Integer)) (define (l-2 x) x) (: g-2 (-> Integer Integer)) (define g-2 l-2))
  (test-equal "of what has a guard" "typed: this program is refused, and was not run"
    (car (run '(typed (use l-2 g-2)
                 (: same-2? (-> Any Any Boolean)) (define (same-2? a b) (eqv? a b))
                 (: k-2 (x : Integer where (same-2? l-2 g-2)))
                 (define k-2 (if (same-2? l-2 g-2) 1 (raise 1)))
                 (if (same-2? l-2 g-2) 'fine (car '()))))))
  ;; the type is from a form without any guard
  (fine (: same-3? (-> Any Any Boolean)) (define (same-3? a b) (eqv? a b))
        (define-type Twins (p : (Pairof Any Any) where (same-3? (car p) (cdr p)))))
  (says ("in (export l-3)"
         "   (-> Twins Integer) cannot pass the border:"
         "   its condition asks whether two things are the same, and what has a procedure in it is another thing behind a guard")
    (export l-3) (use Twins same-3?) (: l-3 (-> Twins Integer)) (define (l-3 p) 1)))
(test-group "an assigned variable and another thing with this value"
  (fine (define-syntax def (syntax-rules () ((_ x e) (define x e))))
        (define one-4 (list 1))
        (: two-4 (U (Listof Integer) String)) (def two-4 one-4)
        (: change-4! (-> Void)) (define (change-4!) (set! two-4 "s")))
  (says ("in (use two-4)"
         "   a typed form defines a two-4 that gets other values, in a macro or in a procedure that ran twice, and I cannot see whether this is that one: define a procedure there that gives its value")
    (use two-4 change-4!) (change-4!) (+ 1 (car two-4)))
  (fine (define one-5 (list 1)))
  (test-equal "a procedure that calls itself" "typed: this program is refused, and was not run"
    (car (run '(let ()
      (define (q n)
        (typed (: two-5 (U (Listof Integer) String)) (define two-5 "s")
               (: put! (-> (U (Listof Integer) String) Void)) (define (put! x) (set! two-5 x)))
        (if (> n 0)
            (begin (q 0) (put! one-5)
              (let () (typed (use two-5) (: g (-> Integer)) (define (g) (car two-5)))
                      (put! "s") (g)))
            0))
      (q 1)))))
  (fine (: x-6 (U #f Integer)) (define x-6 1) (: clear-6! (-> Void)) (define (clear-6!) (set! x-6 #f)))
  (says ("in (believe x-6 (U #f Integer))"
         "   a typed form gives this variable other values, so it does not stay what it is:"
         "   define a procedure there that gives its value")
    (use clear-6!) (believe x-6 (U #f Integer))
    (: g-6 (-> Integer)) (define (g-6) (if x-6 (begin (clear-6!) (+ x-6 1)) 0))))
(test-group "a macro that looks for a used name"
  (fine (export f-7) (: f-7 (-> Integer Integer)) (define (f-7 x) x))
  (says ("g-7: in (m f-7)"
         "   a macro looks for f-7 here.  That comes from another typed form, and where it has a guard, a definition gets what is behind it: then the macro does not find it")
    (use f-7) (define-syntax m (syntax-rules (f-7) ((_ f-7) 1) ((_ x) "a")))
    (: g-7 (-> Integer)) (define (g-7) (m f-7)))
  (fine (: f-8 (-> Integer Integer)) (define (f-8 x) x))
  (gives 1 (typed (use f-8) (define-syntax m (syntax-rules (f-8) ((_ f-8) 1) ((_ x) "a"))) (+ 0 (m f-8)))))
(test-group "a test that is defined again"
  (fine (: ok-9? (-> Any Boolean)) (define (ok-9? x) (eqv? x 5)) (define-type Five (x : Any where (ok-9? x))))
  (fine (: ok-9? (-> Any Boolean)) (define (ok-9? x) (eqv? x 6)))
  (says ("f-9: in (car '())" "   '() has to be (Pairof Any Any)")
    (use Five ok-9?) (: f-9 (-> Five Integer)) (define (f-9 x) (if (ok-9? x) 1 (car '())))))

;; The second round of attacks (#1314, #1468).
(test-group "a test from a program with guards"
  (fine (export same-10?) (: same-10? (-> (-> Integer Integer) (-> Integer Integer) Boolean)) (define (same-10? g f) (eqv? g f)))
  (fine (use same-10?)
        (define-syntax same-too? (syntax-rules () ((_ a b) (same-10? a b))))
        (: here? (-> (-> Integer Integer) (-> Integer Integer) Boolean)) (define (here? a b) (same-10? a b))
        (: there? (-> (-> Integer Integer) (-> Integer Integer) Boolean)) (define (there? a b) (same-too? a b)))
  (test-equal "typed: this program is refused, and was not run"
    (car (run '(typed (use here? there?)
                (: h (-> (g : (-> Integer Integer)) (k : (-> Integer Integer) where (here? g k) (there? g k)) Integer))
                (define (h g k) 1))))))
(test-group "a macro with a standard name"
  (fine (: g-11 (-> (Listof Integer))) (define (g-11) (map abs '(1))))
  (says ("in (define-syntax abs)"
         "   code that was checked before uses the abs of standard Scheme here: give this one another name")
    (define-syntax abs (syntax-rules () ((_ x) x)))))

;; The fourth round (#1314, #1479): what is defined again needs all that is in it when others can call it.
(test-group "what others can call too early"
  (fine (: f-12 (-> Integer Integer)) (define (f-12 x) x)
        (: g-12 (-> Integer Integer)) (define (g-12 x) (f-12 x)))
  (says ("f-12: in (+ x w-12)" "   (define w-12 (g-12 1)) can get here, and then w-12 has no value yet")
    (use g-12) (: f-12 (-> Integer Integer)) (define (f-12 x) (+ x w-12)) (define w-12 (g-12 1)))
  (says ("f-12: in (+ x w-12)" "   (display 1) can get here, and then w-12 has no value yet")
    (: f-12 (-> Integer Integer)) (define (f-12 x) (+ x w-12)) (display 1) (define w-12 1))
  (says ("h-12: in (* v-12 2)" "   (define v-12 (g-12 1)) can get here, and then v-12 has no value yet")
    (use g-12) (: h-12 (-> Integer)) (define (h-12) (* v-12 2))
    (: f-12 (-> Integer Integer)) (define (f-12 x) (h-12)) (define v-12 (g-12 1)))
  (fine (use g-12) (define w-12 1) (: f-12 (-> Integer Integer)) (define (f-12 x) (+ x w-12)) (define u-12 (g-12 1)))
  (gives 2 (typed (use g-12) (g-12 1)))
  (fine (: f-12 (-> Integer Integer)) (define (f-12 x) (if (= x 0) 0 (k-12 (- x 1))))   ; nothing runs in between
        (: k-12 (-> Integer Integer)) (define (k-12 x) (if (= x 0) 1 (f-12 (- x 1)))) (define t-12 (f-12 2)))
  (gives 1 (typed (use g-12) (g-12 1)))
  (fine (: other-12 (-> Integer)) (define (other-12) s-12) (display "") (define s-12 1)))       ; nobody has this one yet

;; The fifth round (#1314, #1487): also without a type line, and while another form runs.
(test-group "what others can call too early, without a type line"
  (fine (: f-13 (-> Integer Integer)) (define (f-13 x) x)
        (: g-13 (-> Integer Integer)) (define (g-13 x) (f-13 x)))
  (says ("f-13: in (define (f-13 x) (if (= w-13 1) 1 2))"
         "   (define w-13 (g-13 1)) can get here, and then w-13 has no value yet")
    (use g-13) (define (f-13 x) (if (= w-13 1) 1 2)) (define w-13 (g-13 1)))
  (says ("f-13: in (define f-13 h-13)" "   (define w-13 (g-13 1)) can get here, and then w-13 has no value yet")
    (use g-13) (define (h-13 x) (if (= w-13 1) 1 2)) (define f-13 h-13) (define w-13 (g-13 1)))
  (fine (use g-13) (define w-13 1) (define (f-13 x) (if (= w-13 1) 1 2)) (define u-13 (g-13 1))))

(test-group "what comes later in a form that still runs"
  (gives #t (begin (define (hook-14)
                     (eval '(typed (: f-14 (-> Integer Integer)) (define (f-14 x) x)
                                   (: g-14 (-> Integer Integer)) (define (g-14 x) (f-14 x))) here)
                     (eval 'g-14 here))
                   #t))
  (says ("in ((: f-14 (-> Integer Integer)) (define (f-14 x) x) (: g-14 (-> ...)) ...)"
         "   a typed form that has not come to its end defines f-14 in another way, and this one would rely on what it was"
         "   if that one was stopped by an error, take another name here")
    (believe hook-14 (-> (-> Integer Integer))) (define waited-14 (hook-14))
    (: f-14 (-> Integer Integer)) (define (f-14 x) (+ x w-14)) (define w-14 (waited-14 1))))

;; The c in a type line of the first form is the c that a later form uses (#1438).
(test-group "a condition mentions a variable that another form uses, too"
  (fine (define c-17 (string-length "ab"))
        (: below-17 (-> (l : Integer where (< l c-17)) Integer)) (define (below-17 l) 1))
  (gives (1 5) (typed (use below-17 c-17) (: e-17 (-> Integer Integer))
                      (define (e-17 x) (if (< x c-17) (below-17 x) x)) (list (e-17 1) (e-17 5))))
  (says ("f-17: in (below-17 x)" "   I cannot see that (< x c-17)" "   it is not so if (= c-17 0) and (= x 0)")
    (use below-17 c-17) (: f-17 (-> Integer Integer)) (define (f-17 x) (if (<= x c-17) (below-17 x) x)))
  ;; a third form has a condition about it, and a fourth one uses both
  (fine (use c-17) (: also-17 (-> (l : Integer where (< l c-17)) Integer)) (define (also-17 l) 2))
  (gives 3 (typed (use below-17 also-17 c-17) (: g-17 (-> Integer Integer))
                  (define (g-17 x) (if (< x c-17) (+ (below-17 x) (also-17 x)) x)) (g-17 1)))
  ;; the same vector under another name, and another vector
  (fine (define v-17 (vector 1 2 3)) (define w-17 (vector 1 2 3 4))
        (: at-17 (-> (i : Natural where (< i (vector-length v-17))) Integer)) (define (at-17 i) (vector-ref v-17 i)))
  (gives #t (begin (define same-17 v-17) #t))
  (gives 3 (typed (use at-17 same-17) (: h-17 (-> Natural Integer))
                  (define (h-17 i) (if (< i (vector-length same-17)) (at-17 i) 0)) (h-17 2)))
  (says ("i-17: in (at-17 i)" "   I cannot see that (< i (vector-length v-17))"
         "   it is not so if (= (vector-length v-17) 0) and (= i 0)")
    (use at-17 w-17) (: i-17 (-> Natural Integer))
    (define (i-17 i) (if (< i (vector-length w-17)) (at-17 i) 0)))
  ;; a variable that is only believed, and what comes out of a form with a guard
  (gives #t (begin (define d-17 3) #t))
  (fine (believe d-17 Integer) (: to-17 (-> (l : Integer where (< l d-17)) Integer)) (define (to-17 l) l))
  (gives 2 (typed (use to-17 d-17) (if (< 2 d-17) (to-17 2) 0)))
  (fine (export s-17 in-17) (: s-17 Natural) (define s-17 4)
        (: in-17 (-> (l : Integer where (< l s-17)) Integer)) (define (in-17 l) l))
  (gives 3 (typed (use s-17 in-17) (if (< 3 s-17) (in-17 3) 0)))
  ;; (define-values all x) makes a list of what x is
  (fine (: l-17 (Listof Integer)) (define l-17 (list))
        (: nth-17 (-> (i : Natural where (< i (length l-17))) Integer)) (define (nth-17 i) i)
        (define-values all-17 l-17) (define-values (one-17 . more-17) l-17))
  (says ("in (nth-17 0)" "   I cannot see that (< 0 (length l-17))" "   it is not so if (= (length l-17) 0)")
    (use all-17 nth-17) (nth-17 0))
  (says ("in (nth-17 0)" "   I cannot see that (< 0 (length l-17))" "   it is not so if (= (length l-17) 0)")
    (use more-17 nth-17) (if (null? more-17) (nth-17 0) 0)))

(test-group "the answers of two tests that no type asks for"                    ; #1548
  (fine (: small-20 (-> Integer Boolean)) (define (small-20 n) (< n 3))
        (: tiny-20 (-> Integer Boolean)) (define (tiny-20 n) (< n 1))
        (: c-20 Integer) (define c-20 0)
        (: first-20 (-> Integer Boolean)) (define (first-20 n) (set! c-20 (+ c-20 1)) (= c-20 1)))
  (says ("f-20: in (car '())" "   '() has to be (Pairof Any Any)")
    (use small-20 tiny-20) (: f-20 (-> Integer Integer))
    (define (f-20 n) (if (small-20 n) (if (tiny-20 n) 1 (car '())) 0)))
  (says ("f-20: in (car '())" "   '() has to be (Pairof Any Any)")
    (use small-20 tiny-20) (: f-20 (-> Integer Integer))
    (define (f-20 n) (if (tiny-20 n) 0 (if (small-20 n) (car '()) 1))))
  (says ("f-20: in (car '())" "   '() has to be (Pairof Any Any)")      ; one test, and it changes its mind
    (use first-20) (: f-20 (-> Integer Integer))
    (define (f-20 n) (if (first-20 n) (if (first-20 n) 1 (car '())) 0)))
  (gives (1 2 3) (typed (use small-20 tiny-20) (: g-20 (-> Integer Integer))
                         (define (g-20 n) (if (small-20 n) (if (tiny-20 n) 1 2) 3))
                         (list (g-20 0) (g-20 2) (g-20 5)))))

;; One run of a procedure can stand inside the time of another one.  Both have checked the same forms, and each
;; goes on with its own variables.
(test-group "a form that has run again before others use what it made"                 ; #1461
  (gives (1 1)
    (begin (define (p-61) (typed (: v-61 Integer) (define v-61 0) (: g-61 (-> Integer)) (define (g-61) (+ 1 v-61))) (g-61))
           (list (p-61) (p-61))))
  (gives 2
    (begin
      (define (p-61 n)
        (typed (: h-61 (-> Integer)) (define (h-61) 1))
        (define r (if (> n 0) (p-61 (- n 1)) 0))
        (typed (use h-61) (: g-61 (-> Integer)) (define (g-61) (+ 1 (h-61))))
        (g-61))
      (p-61 1)))
  (gives (4 3 2 1)                      ; h-61 has a variable in it, and so is another one each time
    (begin
      (define (p-61 n)
        (typed (believe n Integer) (: h-61 (-> Integer)) (define (h-61) n))
        (define r (if (> n 0) (p-61 (- n 1)) '()))
        (typed (use h-61) (: g-61 (-> Integer)) (define (g-61) (+ 1 (h-61))))
        (cons (g-61) r))
      (p-61 3)))
  (gives 1                              ; what a run has made can be kept
    (begin
      (define (made-61 l)
        (typed (believe l (Listof Integer))
               (: h-61 (-> Integer)) (define h-61 (if (pair? l) (lambda () (car l)) (lambda () 0))))
        h-61)
      (define one-61 (made-61 '(1))) (define none-61 (made-61 '()))
      (typed (use one-61) (one-61))))
  (gives 18                             ; the same with a record type, which is another one each time
    (begin
      (define (p-61 n)
        (typed (: mk-61 (-> Integer r-61)) (define-record-type r-61 (mk-61 v) r-61? (v v-61))
               (: one-61 r-61) (define one-61 (mk-61 5)))
        (define r (if (> n 0) (p-61 (- n 1)) 0))
        (typed (use one-61 v-61) (: g-61 (-> Integer)) (define (g-61) (+ 1 (v-61 one-61))))
        (+ r (g-61)))
      (p-61 2)))
  (gives 9                              ; and with guards, that ask what is a record, or ask a test
    (begin
      (define (p-61 n)
        (typed (export mk-61 v-61 low-61? h-61) (: mk-61 (-> Integer r-61)) (define-record-type r-61 (mk-61 v) r-61? (v v-61))
               (: low-61? (-> Integer Boolean)) (define (low-61? n) (< n 9))
               (: h-61 (-> (n : Integer where (low-61? n)) Integer)) (define (h-61 n) (+ n 1)))
        (define r (if (> n 0) (p-61 (- n 1)) 0))
        (typed (use mk-61 v-61 low-61? h-61) (export g-61)
               (: g-61 (-> (n : Integer where (low-61? n)) Integer)) (define (g-61 n) (v-61 (mk-61 (h-61 n)))))
        (+ r (g-61 2)))
      (p-61 2)))
  (gives 4                              ; k-61 is 5 each time, and h-61 says which one it means
    (begin
      (define (p-61 n)
        (typed (: k-61 Integer) (define k-61 5)
               (: h-61 (-> (i : Integer where (< i k-61)) Integer)) (define (h-61 i) i))
        (define r (if (> n 0) (p-61 (- n 1)) 0))
        (typed (use k-61 h-61) (: g-61 (-> Integer)) (define (g-61) (h-61 (- k-61 1))))
        (g-61))
      (p-61 2)))
  ;; here the inner run gets h-62 of the outer one, and its own k-62 is less
  (says-in ("g-62: in (mine (- k-62 1))" "   I cannot see that (<= k-62 k-62)" "   it is not so if (= k-62 -1) and (= k-62 0)")
    (begin
      (define (p-62 n other)
        (typed (believe n Integer) (: k-62 Integer) (define k-62 n)
               (: h-62 (-> (i : Integer where (< i k-62)) Integer)) (define (h-62 i) (if (< i k-62) i (car '()))))
        (define r (if (< n 7) (p-62 (+ n 1) h-62) 0))
        (define mine (if other other h-62))
        (typed (use k-62 mine) (: g-62 (-> Integer)) (define (g-62) (mine (- k-62 1))))
        (g-62))
      (p-62 5 #f)))
  (says-in ("g-61: in (+ 1 (h-61))" "   (h-61) is String and has to be Number")
    (begin
      (define (p-61 n)
        (typed (believe n Integer) (: h-61 (-> String)) (define (h-61) (number->string n)))
        (define r (if (> n 0) (p-61 (- n 1)) 0))
        (typed (use h-61) (: g-61 (-> Integer)) (define (g-61) (+ 1 (h-61))))
        (g-61))
      (p-61 1))))

;; In Gauche a variable of a body can have its value before its definition runs.  It is a new one all the same.
;; The outer run of a form is still running when the inner one is over.  That was forgotten (#1587).
(test-group "a form that runs in itself"
  (fine (: num-93 (-> Integer Integer)) (define (num-93 n) n) (: str-93 (-> Integer String)) (define (str-93 n) "s"))
  (test-equal "and the outer one will define it" "typed: this program is refused, and was not run"
    (car (run '(begin
                 (define (p-93 g-93 go-93)
                   (define (peek-93) (typed (believe f-93 (-> Integer Integer)) (: h-93 (-> Integer)) (define (h-93) (+ 1 (f-93 1)))) h-93)
                   (typed (use g-93) (believe peek-93 (-> Any)) (believe go-93 (-> (-> Any) Any))
                          (define went-93 (go-93 peek-93)) (define f-93 g-93))
                   (if (procedure? went-93) (went-93) 0))
                 (p-93 str-93 (lambda (peek) (p-93 num-93 (lambda (peek) 0)) (peek)))))))
  (gives 5                              ; and what the inner one has defined can be used while the outer one runs
    (begin
      (define (deep-94 n-94)
        (define (inner-94) (if (= n-94 0) 0 (deep-94 (- n-94 1))))
        (typed (believe inner-94 (-> Integer)) (: r-94 Integer) (define r-94 (inner-94))
               (: late-94 (-> Integer)) (define (late-94) r-94))
        (typed (use late-94) (: up-94 (-> Integer)) (define (up-94) (+ 1 (late-94))))
        (up-94))
      (deep-94 4))))

(test-group "variables of two bodies with one name and one value"                     ; #1553
  (gives (5 5 5 5 6)
    (begin
      (define (p-65 n)
        (typed (believe n Integer) (: k-65 Integer) (define k-65 n))
        (typed (use k-65) (: g-65 (-> Integer)) (define (g-65) k-65))
        (g-65))
      (define (q-65 n)
        (typed (believe n Integer) (: k-65 Number) (define k-65 n) (: g-65 (-> Number)) (define (g-65) k-65))
        (g-65))
      (list (p-65 5) (p-65 5) (q-65 5) (q-65 5) (p-65 6))))
  (gives (6 6 6)                        ; the same with a value that a system can compute before it runs anything
    (begin
      (define (p-66) (typed (: k-66 Integer) (define k-66 (* 2 3)) (: g-66 (-> Integer)) (define (g-66) k-66)) (g-66))
      (define (q-66) (typed (: k-66 Integer) (define k-66 6)) (typed (use k-66) (: g-66 (-> Integer)) (define (g-66) k-66)) (g-66))
      (list (p-66) (p-66) (q-66))))
  (gives (5 5 5)                        ; and if the form does something before that
    (begin
      (define (p-67 n)
        (typed (believe n Integer) (: k-67 Integer) (define z-67 (vector-length (vector n))) (define k-67 n)
               (: g-67 (-> Integer)) (define (g-67) k-67))
        (g-67))
      (define (q-67 n)
        (typed (believe n Integer) (: k-67 Integer) (define k-67 n))
        (typed (use k-67) (: g-67 (-> Integer)) (define (g-67) k-67))
        (g-67))
      (list (p-67 5) (q-67 5) (p-67 5))))
  (gives 5                              ; and if it was stopped the last time
    (begin
      (define (p-68 n stop)
        (typed (believe n Integer) (believe stop (-> Integer)) (: k-68 Integer) (define k-68 n)
               (: g-68 (-> Integer)) (define (g-68) k-68) (: z-68 Integer) (define z-68 (stop)))
        (g-68))
      (call-with-current-continuation (lambda (out) (p-68 5 (lambda () (out 0)))))
      (p-68 5 (lambda () 0))))
  ;; if a continuation comes back into the body, it is the same variable
  (says-in ("in (define k-69)" "   code that was checked before relies on what this was: (: k-69 Integer) and it is never assigned"
            "   give the new one another name")
    (begin
      (define (p-69)
        (define back #f) (define times 0)
        (define n (call-with-current-continuation (lambda (c) (set! back c) 5)))
        (typed (believe n Integer) (: k-69 Integer) (define k-69 n))
        (typed (use k-69) (: g-69 (-> Integer)) (define (g-69) k-69))
        (set! times (+ times 1))
        (if (= times 1) (back 5) (g-69)))
      (p-69)))
  ;; one that is used before its definition is undefined, and that looks like the Void of another one
  (test-equal "undefined is no value" "typed: this program is refused, and was not run"
    (car (run '(begin
                 (define (p-73) (typed (: k-73 Void) (define k-73 (if #f #f))) 1)
                 (p-73)
                 (define (q-73 n)
                   (typed (use k-73) (: g-73 (-> Void)) (define (g-73) k-73))
                   (typed (believe n Integer) (: k-73 Integer) (define k-73 (+ n 1)))
                   (g-73))
                 (q-73 5)))))
  ;; in Gauche a constant was there before its definition (#1590)
  (fine (: k-95 Integer) (define k-95 5))
  (says-in ("in (use k-95)" "   I see no typed form that has defined this k-95"
            "   if it is not typed, say what to expect of it: (believe k-95 ...)")
    (begin
      (define (p-95)
        (define (q-95) (typed (use k-95) (: h-95 (-> Integer)) (define (h-95) (+ k-95 1))) h-95)
        (typed (believe q-95 (-> (-> Integer))) (: r-95 (-> Integer)) (define r-95 (q-95)))
        (typed (: k-95 (U Integer String)) (define k-95 5) (: put-95 (-> Void)) (define (put-95) (set! k-95 "s")))
        (typed (use put-95 r-95) (put-95) (r-95)))
      (p-95)))
  (says-in ("in (define k-96)" "   code that was checked before relies on what this was: (: k-96 Integer) and it is never assigned"
            "   give the new one another name")
    (begin
      (define (p-96)
        (typed (believe k-96 Integer) (: h-96 (-> Integer)) (define (h-96) (+ k-96 1)))
        (typed (: k-96 String) (define k-96 "s"))
        (h-96))
      (p-96)))
  (says-in ("in (define k-97)"
            "   code that was checked before relies on what this was: (: k-97 (-> Integer Integer)) and it is never assigned"
            "   give the new one another name")
    (begin
      (define (p-97)
        (typed (believe k-97 (-> Integer Integer)) (: h-97 (-> Integer)) (define (h-97) (+ (k-97 1) 1)))
        (typed (: k-97 (-> Integer String)) (define (k-97 n) "s"))
        (h-97))
      (p-97)))
  (says-in ("in (define k-98)" "   code that was checked before relies on what this was: (: k-98 Integer) and it is never assigned"
            "   or that was another variable with this name: where macros are at work I cannot see that, so give the new one another name")
    (begin
      (define (p-98)
        (typed (believe k-98 Integer) (: h-98 (-> Integer)) (define (h-98) (+ k-98 1)))
        (typed (define-syntax d (syntax-rules () ((_ n e) (define n e)))) (: k-98 String) (d k-98 "s"))
        (h-98))
      (p-98)))
  ;; and one at the top of the program is one variable, whoever defines it
  (fine (: k-70 Integer) (define k-70 5))
  (fine (use k-70) (: g-70 (-> Integer)) (define (g-70) k-70))
  (says ("in (define k-70)" "   code that was checked before relies on what this was: (: k-70 Integer) and it is never assigned"
         "   give the new one another name")
    (: k-70 Integer) (define k-70 (* 1 5))))

;; What nobody has any more is not kept for that.  Some systems leave some of them for later: in Gauche about 80.
(test-group "the values of earlier runs do not stay"                                  ; #1461
  (gives #t
    (begin
      (define made-63 '())
      (define (p-63)
        (typed (: v-63 (Vectorof Integer)) (define v-63 (make-vector 40000 1))
               (: size-63 (-> Integer)) (define (size-63) (vector-length v-63)))
        (set! made-63 (cons (weak:hold v-63 (size-63)) made-63)))
      (let next ((i 0)) (if (< i 200) (begin (p-63) (next (+ i 1)))))
      (let next ((l made-63) (n 0)) (if (null? l) (< n 120) (next (cdr l) (if (weak:held (car l)) (+ n 1) n))))))
  (gives #t                             ; the same with a guard, that has the procedure behind it
    (begin
      (define made-64 '())
      (define (p-64 out)
        (typed (export size-64) (believe out (-> (Vectorof Integer) Void))
               (: v-64 (Vectorof Integer)) (define v-64 (make-vector 40000 1))
               (: size-64 (-> Integer Integer)) (define (size-64 n) (+ n (vector-length v-64)))
               (out v-64))
        (size-64 1))
      (let next ((i 0))
        (if (< i 200) (begin (p-64 (lambda (v) (set! made-64 (cons (weak:hold v i) made-64)))) (next (+ i 1)))))
      (let next ((l made-64) (n 0)) (if (null? l) (< n 120) (next (cdr l) (if (weak:held (car l)) (+ n 1) n)))))))

;; To believe something of a variable is to believe that it stays what it is.
(test-group "a belief about a variable that a typed form assigns, and that is hard to see"      ; #1559
  (fine (define-syntax def-81 (syntax-rules () ((_ x e) (define x e))))
        (: n-81 Any) (def-81 n-81 1) (: put-81 (-> Any Void)) (define (put-81 x) (set! n-81 x)))
  (says ("in (believe n-81 Integer)"
         "   a typed form defines a n-81 that gets other values, in a macro or in a procedure that ran twice, and I cannot see which variable that is"
         "   and this could be that one: define a procedure there that gives its value")
    (believe n-81 Integer) (: get-81 (-> Integer)) (define (get-81) (+ 1 n-81)))
  (fine (: n-82 Any) (define n-82 1) (: put-82 (-> Any Void)) (define (put-82 x) (set! n-82 x)))
  (says ("in (believe n-82 Integer)"            ; a macro writes the line, and nobody sees which variable it means
         "   a typed form defines a n-82 that gets other values, in a macro or in a procedure that ran twice, and I cannot see which variable that is"
         "   and this could be that one: define a procedure there that gives its value")
    (define-syntax bel-82 (syntax-rules () ((_ x t) (believe x t))))
    (bel-82 n-82 Integer) (: get-82 (-> Integer)) (define (get-82) (+ 1 n-82)))
  (says ("in (believe n-82 Integer)"
         "   a typed form gives this variable other values, so it does not stay what it is:"
         "   define a procedure there that gives its value")
    (export get-82) (believe n-82 Integer) (: get-82 (-> Integer)) (define (get-82) (+ 1 n-82)))
  (test-equal "one of two runs"
    '("typed: this program is refused, and was not run" "in (believe n-83 Integer)"
      "   a typed form defines a n-83 that gets other values, in a macro or in a procedure that ran twice, and I cannot see which variable that is"
      "   and this could be that one: define a procedure there that gives its value")
    (run '(begin
            (define (p-83 v-83)
              (typed (believe v-83 Any) (: n-83 Any) (define n-83 v-83)
                     (: put-83 (-> Any Void)) (define (put-83 x) (set! n-83 x)))
              (lambda () (typed (believe n-83 Integer) (: get-83 (-> Integer)) (define (get-83) (+ 1 n-83))) (get-83)))
            (define a-83 (p-83 1)) (define b-83 (p-83 2))
            (a-83)))))

(test-group "an earlier run has relied on more"                                       ; #1560
  (fine (define-type Nat-84 Natural) (define-type Int-84 Integer))
  (gives #t
    (begin
      (define (g-84 n) 1)
      (define (p-84 Num m-84)
        (typed (use Num m-84) (believe g-84 (-> Integer Num)) (: h-84 (-> Integer))
               (define (h-84) (if (eq? m-84 5) (vector-ref (vector 1 2) (min 1 (g-84 0))) 0)))
        h-84)
      (define one-84 (let () (typed (define m-84 5)) (p-84 Nat-84 m-84)))
      (define two-84 (let () (typed (define m-84 7)) (p-84 Int-84 m-84)))
      (define three-84 (let () (typed (define m-84 7)) (p-84 Int-84 m-84)))
      #t))
  (says ("in (define g-84)"
         "   code that was checked before relies on what this was: (: g-84 (-> Integer Nat-84)) and it is never assigned"
         "   give the new one another name")
    (: g-84 (-> Integer Integer)) (define (g-84 n) -1))
  (fine (: g-84 (-> Integer Natural)) (define (g-84 n) 0))              ; good for both
  (gives 1 (typed (use one-84) (one-84)))
  ;; the two types look the same, and m-85 is another variable in each run (#1575)
  (gives #t
    (begin
      (define (g-85 n) 1)
      (define (p-85 m-85)
        (typed (use m-85) (believe g-85 (-> Natural (r : Natural where (< r m-85))))
               (define v-85 (make-vector m-85 0)) (: h-85 (-> Integer)) (define (h-85) (vector-ref v-85 (g-85 0))))
        h-85)
      (define two-85 (let () (typed (define m-85 (string-length "ab"))) m-85))
      (define nine-85 (let () (typed (define m-85 (string-length "abcdefghi"))) m-85))
      (define h1-85 (p-85 two-85))
      (define h2-85 (p-85 nine-85))
      (define m-85 nine-85)
      #t))
  (says ("in (define g-85)"
         "   code that was checked before relies on what this was: (: g-85 (-> Natural (r : Natural where (< r m-85)))) and it is never assigned"
         "   give the new one another name")
    (use m-85) (: g-85 (-> Natural (r : Natural where (< r m-85)))) (define (g-85 n) (if (< 8 m-85) 8 (g-85 n))))
  (still (0 0) (typed (use h1-85 h2-85) (list (h1-85) (h2-85))))
  (gives 40                             ; and if it is the same in each run, then nothing piles up
    (begin
      (define (g-86 n) 0)
      (define (p-86 n-86) (typed (believe n-86 Integer) (believe g-86 (-> (i : Natural) (r : Natural where (<= r i))))
                                 (: h-86 (-> Integer)) (define (h-86) (+ n-86 (g-86 1)))) (h-86))
      (let next ((i 0)) (if (< i 40) (next (+ (p-86 i) 1)) i))))
  (gives 121                            ; if it is another one in each run, then one thing stands for all of them:
    (begin                              ; else the last calls would take longer and longer, and no end would be in sight
      (define (g-94 n) 0)
      (define (p-94 m-94)
        (typed (believe m-94 (n : Integer where (< 0 n))) (believe g-94 (-> Natural (r : Natural where (< r m-94))))
               (define v-94 (make-vector m-94 1)) (: h-94 (-> Integer)) (define (h-94) (vector-ref v-94 (g-94 0)))) (h-94))
      (let next ((i 1)) (if (< i 121) (next (+ i (p-94 i))) i))))
  (says ("in (define g-94)"
         "   code that was checked before relies on what this was: (: g-94 (-> Natural (r : Natural where (< r m-94)))) and it is never assigned"
         "   give the new one another name")
    (: g-94 (-> Natural Natural)) (define (g-94 n) n)))

;; The seventh round (#1314).
(test-group "a macro of the form believes something of a variable that the form defines"        ; #1576
  (says ("in (bel-87 get-87)" "   this stands for (believe n-87 Integer)" "   n-87 is defined twice"
         "   a macro believes something of it, and this program defines it")
    (: n-87 Any) (define n-87 1) (: put-87 (-> Any Void)) (define (put-87 x) (set! n-87 x))
    (define-syntax bel-87
      (syntax-rules () ((_ get) (begin (believe n-87 Integer) (: get (-> Integer)) (define (get) (+ 1 n-87))))))
    (bel-87 get-87))
  (says ("in (bel-87 get-87)" "   this stands for (believe n-87 (-> Integer Integer))" "   n-87 is defined twice"
         "   a macro believes something of it, and this program defines it")
    (define-syntax bel-87
      (syntax-rules () ((_ get) (begin (believe n-87 (-> Integer Integer)) (: get Integer) (define get (n-87 1))))))
    (bel-87 get-87) (: n-87 (-> Integer Integer)) (define (n-87 x) (+ x 1)))
  (fine (: m-87 (U Integer String)) (define m-87 1))
  (says ("in (bel-87 get-87)" "   this stands for (believe m-87 String)"
         "   m-87 comes from another typed form, by (use ...), and cannot be defined here too")
    (use m-87)
    (define-syntax bel-87
      (syntax-rules () ((_ get) (begin (believe m-87 String) (: get (-> Integer)) (define (get) (string-length m-87))))))
    (bel-87 get-87))
  (gives #t (begin (define far-87 5) #t))       ; this one is outside
  (gives 6 (typed (define-syntax bel-87
                    (syntax-rules () ((_ get) (begin (believe far-87 Integer) (: get Integer) (define get (+ 1 far-87))))))
                  (bel-87 get-87) get-87))
  (gives 7 (typed (define-syntax bel-87         ; and here the n-87 of the form is in the place of an argument
                    (syntax-rules () ((_ x get) (begin (believe far-87 Integer) (: get Integer) (define get (+ x far-87))))))
                  (define n-87 2) (bel-87 n-87 got-87) got-87)))

(test-group "a macro looks for a name, and another used one has a guard"                        ; #1577
  (fine (export f-88) (: f-88 (-> Integer)) (define (f-88) 1))
  (fine (define n-88 1))
  (says ("m-88: in (n? n-88)"
         "   a macro looks for n-88 here.  That comes from another typed form, and where it has a guard, a definition gets what is behind it: then the macro does not find it")
    (use f-88 n-88) (define-syntax n? (syntax-rules (n-88) ((_ n-88) 1) ((_ x) "a"))) (define m-88 (+ 1 (n? n-88))))
  (gives 2 (typed (use n-88) (define-syntax n? (syntax-rules (n-88) ((_ n-88) 1) ((_ x) "a")))
                  (define m-88 (+ 1 (n? n-88))) m-88)))

;; A macro from outside has written the form, and the name for which another one looks is two variables (#1589).
(test-group "a macro looks for a name that is two variables"
  (gives #t (begin (define-syntax m-98
                     (syntax-rules ()
                       ((_ g e) (typed (define-syntax is-98 (syntax-rules (n) ((_ n) 1) ((_ x) "a")))
                                       (: g (-> Integer)) (define (g) (+ 1 (is-98 e))))))) #t))
  (says-in ("g-98: in (is-98 n)"
            "   a macro has written this form, and n stands for two variables in it, so a macro that looks for one of them may not find the other"
            "   give one of them another name")
    (let ((n 1)) (m-98 g-98 n) (g-98)))
  (gives 2 (begin (define-syntax m-99          ; and here both are the one of the macro
                    (syntax-rules ()
                      ((_ g e) (typed (define-syntax is-99 (syntax-rules (n) ((_ n) 1) ((_ x) "a")))
                                      (: g (-> Integer)) (define (g) (let ((other e)) (+ 1 (is-99 n))))))))
                  (m-99 g-99 ((lambda (n) n) 1)) (g-99))))

;; A trust says what something is, and not where it comes from.  So a form that trusts a name relies on it, too (#1593).
(test-group "a trust about a name from outside"
  (fine (: g-100 (-> Any Integer)) (define (g-100 x) 1))
  (says ("f-100: in (trust g-100 (-> Any Integer))" "   I do not know g-100"
         "   to use what another typed form defines, begin this one with (use g-100)")
    (: f-100 (-> Integer)) (define (f-100) ((trust g-100 (-> Any Integer)) "a")))
  (says ("in (trust nothing-100 Integer)" "   I do not know nothing-100 - it is no variable here"
         "   if it comes from a library, say what it takes and gives: (believe nothing-100 (-> ...))")
    (+ 1 (trust nothing-100 Integer)))
  (fine (use g-100) (: f-100 (-> Integer)) (define (f-100) ((trust g-100 (-> Any Natural)) "a")))
  (says ("in (define g-100)" "   code that was checked before relies on what this was: (: g-100 (-> Any Integer)) and it is never assigned"
         "   give the new one another name")
    (: g-100 (-> Integer Integer)) (define (g-100 n) (+ n 1))))

(test-group "a type rule leaves the checker, and answers later"                                 ; #1578
  (test-equal "something else was checked"
    '("typed: this program is refused, and was not run" "h-89: in (f-89 1)"
      "   the type rule one-89 gives its answer when something else has been checked, or has run")
    (run '(begin
            (define out-89 #f) (define answer-89 #f)
            (define (f-89 x) 1)
            (type-rule! 'one-89 (lambda (types) (call/cc (lambda (k) (set! answer-89 k) (out-89 0))) '(-> Any Integer)))
            (typed (: g-89 (-> Integer Integer)) (define (g-89 n) n))
            (define (check-89)
              (typed (use g-89) (believe f-89 (-> Any Any) by one-89)
                     (: h-89 (-> Integer)) (define (h-89) (+ (g-89 1) (f-89 1))))
              h-89)
            (define r-89 (call/cc (lambda (k) (set! out-89 k) (check-89))))
            (typed (: g-89 (-> Integer String)) (define (g-89 n) "a"))
            (if (not (procedure? r-89)) (answer-89 1)))))
  (cond-expand
   (chibi #f)                           ; there g-93 is another one from the moment when the form is compiled
   (else
    (test-equal "a form that was running has come to its end"
      '("typed: this program is refused, and was not run" "h-93: in (f-93 1)"
        "   the type rule one-93 gives its answer when something else has been checked, or has run")
      (run '(begin
              (define out-93 #f) (define answer-93 #f) (define r-93 #f)
              (define (f-93 x) 1)
              (type-rule! 'one-93 (lambda (types) (call/cc (lambda (k) (set! answer-93 k) (out-93 0))) '(-> Any Integer)))
              (typed (: g-93 (-> Integer Integer)) (define (g-93 n) n))
              (define (check-93)
                (typed (use g-93) (believe f-93 (-> Any Any) by one-93)
                       (: h-93 (-> Integer)) (define (h-93) (+ (g-93 1) (f-93 1))))
                h-93)
              (define (start-93) (set! r-93 (call/cc (lambda (k) (set! out-93 k) (check-93)))) 0)
              (typed (believe start-93 (-> Any)) (: s-93 Any) (define s-93 (start-93))
                     (: g-93 (-> Integer String)) (define (g-93 n) "a"))
              (if (not (procedure? r-93)) (answer-93 1)))))))
  (gives 2                              ; nothing was
    (begin
      (define out-90 #f) (define answer-90 #f)
      (define (f-90 x) 1)
      (type-rule! 'one-90 (lambda (types) (call/cc (lambda (k) (set! answer-90 k) (out-90 0))) '(-> Any Integer)))
      (define (check-90)
        (typed (believe f-90 (-> Any Any) by one-90) (: h-90 (-> Integer)) (define (h-90) (+ 1 (f-90 1)))) h-90)
      (define r-90 (call/cc (lambda (k) (set! out-90 k) (check-90))))
      (if (procedure? r-90) (r-90) (answer-90 1)))))

(test-group "a body defines a name twice"                                                       ; #1579
  (cond-expand
   (gauche #f)                          ; it does not compile that
   (patina                              ; nor does Patina, since #1629
    (test-equal "and is called in between" '("eval: desugar error: Invalid syntax: a body cannot define `x-91` twice")
      (run '(begin
              (define (p-91)
                (typed (: x-91 Integer) (define x-91 1))
                (typed (: x-91 String) (define x-91 "abc"))
                x-91)
              (p-91)))))
   (else
    (test-equal "and is called in between"
      '("typed: this program is refused, and was not run" "in (define x-91)"
        "   this body defines it already, and it can do that only once" "   give one of them another name")
      (run '(begin
              (define (p-91 n v-91)
                (typed (believe v-91 (Listof Integer)) (: x-91 (Listof Integer)) (define x-91 v-91)
                       (: h-91 (-> Integer)) (define (h-91) (length x-91)))
                (define r (if (procedure? n) (n 0) (call/cc (lambda (k) (p-91 k (list 1 2))))))
                (typed (: x-91 String) (define x-91 "abc"))
                (h-91))
              (p-91 0 (list 1)))))
    (test-equal "also if it is a number"                                                       ; #1588
      '("typed: this program is refused, and was not run" "in (define x-91)"
        "   this body defines it already, and it can do that only once" "   give one of them another name")
      (run '(begin
              (define (p-91 n v-91)
                (typed (believe v-91 Integer) (: x-91 Integer) (define x-91 v-91) (: h-91 (-> Integer)) (define (h-91) (+ 1 x-91)))
                (define r (if (procedure? n) (n 0) (call/cc (lambda (k) (p-91 k 2)))))
                (typed (: x-91 String) (define x-91 "abc"))
                (h-91))
              (p-91 0 1))))))
  ;; in chibi an argument is there before the definition that hides it
  (gives (2 1 2 1)
    (begin
      (define (p-92 x-92) (typed (: y-92 Integer) (define y-92 1))
                          (typed (use y-92) (: x-92 Integer) (define x-92 (+ y-92 1))) x-92)
      (define (q-92 x-92) (typed (: x-92 String) (define x-92 "a")
                                 (: g-92 (-> Integer)) (define (g-92) (string-length x-92))) (g-92))
      (list (p-92 2) (q-92 2) (p-92 2) (q-92 "a")))))

(test-end "typed-again")
