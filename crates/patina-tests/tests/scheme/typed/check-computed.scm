;; Types that a program computes, for `(patina typed)` (#1313): (believe format ... by format-type).
;; See PRD/typed/TYPED_DESIGN.md, chapter 13.  The checker asks the rule at each call.  Most of these
;; are about names: what a rule is shown and what it answers mean the same wherever the call is.
;;
;; (gives value form ...)       is a typed form that is accepted and gives this value.
;; (says (line ...) form ...)   is one that is refused with these words.
(import (scheme base) (scheme write) (srfi 64) (patina typed))

(define (lines text)
  (let ((in (open-input-string text)))
    (let next ((l '()))
      (let ((line (read-line in))) (if (eof-object? line) (reverse l) (next (cons line l)))))))
(define (run thunk)                     ; the value, or what the checker says
  (let* ((said (open-output-string))
         (value (parameterize ((current-error-port said))
                  (guard (e ((error-object? e) (error-object-message e))) (thunk)))))
    (if (equal? value "typed: this program is refused, and was not run") (lines (get-output-string said))
        (list 'it-gives value))))
(define-syntax gives
  (syntax-rules ()
    ((_ name value form ...) (test-equal name '(it-gives value) (run (lambda () (typed form ...)))))))
(define-syntax says
  (syntax-rules ()
    ((_ name (line ...) form ...) (test-equal name '(line ...) (run (lambda () (typed form ...)))))))

(test-begin "typed-check-computed")

;;; The string says how many arguments there are, and of what kind.
(define (format text . arguments)       ; ~a: anything; ~d: a whole number; ~s: a string
  (let ((out (open-output-string)))
    (let next ((cs (string->list text)) (as arguments))
      (cond ((null? cs) (get-output-string out))
            ((and (char=? (car cs) #\~) (pair? (cdr cs)))
             (cond ((char=? (cadr cs) #\~) (write-char #\~ out) (next (cddr cs) as))
                   (else (display (car as) out) (next (cddr cs) (cdr as)))))
            (else (write-char (car cs) out) (next (cdr cs) as))))))
(define (types-in text)
  (let next ((cs (string->list text)))
    (cond ((or (null? cs) (null? (cdr cs))) '())
          ((not (char=? (car cs) #\~)) (next (cdr cs)))
          (else (case (cadr cs)
                  ((#\a) (cons 'Any (next (cddr cs)))) ((#\d) (cons 'Integer (next (cddr cs))))
                  ((#\s) (cons 'String (next (cddr cs))))
                  (else (next (cddr cs))))))))
(type-rule! 'format-type
  (lambda (arguments)
    (if (and (pair? arguments) (string? (car arguments)))
        `(-> String ,@(types-in (car arguments)) String)
        '(-> Nothing Any * String))))
(typed (believe format (-> Nothing Any * String) by format-type))
(gives "a text that is there" "Tom is 9 years old, ~100%"
  (use format) (format "~a is ~d years old, ~~100%" "Tom" 9))
(says "one of the wrong kind"
  ("in (format \"~a is ~d years old\" \"Tom\" \"nine\")" "   \"nine\" has to be Integer")
  (use format) (format "~a is ~d years old" "Tom" "nine"))
(says "one is missing"
  ("in (format \"~a is ~d years old\" \"Tom\")" "   by its type this takes 3 arguments and gets 2")
  (use format) (format "~a is ~d years old" "Tom"))
(says "one too many"
  ("in (format \"nothing\" 1)" "   by its type this takes 1 argument and gets 2")
  (use format) (format "nothing" 1))
(gives "a text with a name" "7" (use format) (define t "~d") (format t 7))
(gives "inside of a procedure" "<Hello Tom>"
  (use format) (: greet (-> String String))
  (define (greet name) (string-append "<" (format "Hello ~s" name) ">")) (greet "Tom"))
(says "a procedure without a type line is read for each call"
  ("greet: in (format \"Hello ~s\" name)" "   name is 'tom and has to be String"
   "   this is what it does for (greet 'tom)")
  (use format) (define (greet name) (string-append "<" (format "Hello ~s" name) ">")) (greet 'tom))
(says "a text that is not known"
  ("line: in (format text n)" "   text is String and has to be Nothing")
  (use format) (: line (-> String Integer String)) (define (line text n) (format text n)))
(says "where nobody asks the rule, the line counts"
  ("in (map format l)" "   format is (-> Nothing Any * String) and has to be (-> String B)"
   "   no value fits here.  If nobody has written Nothing, it was not found out what a procedure takes: say it where it is made, with (ann ... (-> ...))")
  (use format) (define l (list (symbol->string 'a))) (map format l))

;;; What the rule is shown is the same type in its answer.
(define (pick n . xs) (list-ref xs n))
(type-rule! 'pick-type
  (lambda (arguments)
    (let ((n (car arguments)) (xs (cdr arguments)))
      (and (exact-integer? n) (< -1 n (length xs))
           `(-> Integer ,@(map (lambda (x) 'Any) xs) ,(list-ref xs n))))))
(define (size x) (if (string? x) (string-length x) 0))
(type-rule! 'size-type (lambda (arguments) '(-> Any Integer)))
(define (same x) x)
(define shown #f)
(type-rule! 'same-type (lambda (types) (set! shown (car types)) `(-> ,(car types) ,(car types))))
(typed
  (define-type tree Integer)
  (believe pick (-> Integer Any * Any) by pick-type)
  (believe size (-> Any Integer) by size-type)
  (believe same (-> Any Any) by same-type))
(gives "a record of the caller" "ab"
  (use pick)
  (define-record-type leaf (make-leaf a) leaf? (a leaf-a)) (: make-leaf (-> String leaf))
  (string-append (leaf-a (pick 0 (make-leaf "a") 1)) (pick 1 5 "b")))
(gives "its name means something else where `believe` stands" "a"
  (use pick)
  (define-record-type tree (make-tree a) tree? (a tree-a)) (: make-tree (-> String tree))
  (tree-a (pick 0 (make-tree "a"))))
(says "and so it is no number"
  ("in (+ 1 (pick 0 (make-tree \"a\")))" "   (pick 0 (make-tree \"a\")) is tree and has to be Number")
  (use pick)
  (define-record-type tree (make-tree a) tree? (a tree-a)) (: make-tree (-> String tree))
  (+ 1 (pick 0 (make-tree "a"))))
(says "Integer is what it is where `believe` stands"
  ("in (string-append (size \"abc\") \"!\")" "   (size \"abc\") is Integer and has to be String")
  (use size) (define-type Integer String) (string-append (size "abc") "!"))
(says "a program that has an Integer of its own beside `believe`"
  ("in (believe size (-> Any Integer) by size-type)"
   "   this program has a type of its own with the name Integer"
   "   so nobody knows which of the two a type rule means: call it something else")
  (define-type Integer String) (believe size (-> Any Integer) by size-type) (size 1))
(gives "any type" (1 3)
  (use pick) (: f (All (A) (-> A Integer (Listof A) (Listof A))))
  (define (f a n l) (cons (pick 0 a) (pick 1 n l))) (f 1 2 '(3)))
(says "and A is no B"
  ("f: in (define (f a b) (pick 0 a b))" "   (pick 0 a b) is A and has to be B")
  (use pick) (: f (All (A B) (-> A B B))) (define (f a b) (pick 0 a b)))
(gives "a type of the caller with parameters" 1
  (use same) (define-type (Tree A) (U #f (Pairof A (Tree A))))
  (: f (-> (Tree Integer) (Tree Integer))) (define (f x) (same x)) (car (or (f '(1 . #f)) '(0))))
(define (without-numbers t)             ; what the caller calls n is shown as |n 7|, so that the answer
  (cond ((pair? t) (cons (without-numbers (car t)) (without-numbers (cdr t))))  ; can have another n
        ((symbol? t)
         (let next ((l (string->list (symbol->string t))) (new '()))
           (if (or (null? l) (char=? #\space (car l))) (string->symbol (list->string (reverse new)))
               (next (cdr l) (cons (car l) new)))))
        (else t)))
(define-syntax shows
  (syntax-rules ()
    ((_ type form ...) (test-equal 'type (begin (typed (use same) form ...) (without-numbers shown))))))
(shows (Vectorof Integer) (: f (-> (Vectorof Integer) Any)) (define (f v) (same v)) (f (vector 1)))
(shows (List 'a "b" Fraction #t '() Char) (same '(a "b" 1/2 #t () #\a)))
(shows (n : Integer where (<= 0 n) (<= n 5)) (: f (-> (n : Integer where (<= 0 n 5)) Any)) (define (f n) (same n)) (f 1))
(shows Natural                          ; at another place nobody knows v
  (: f (-> (v : (Vectorof Any)) (i : Natural where (< i (vector-length v))) Any)) (define (f v i) (same i))
  (f (vector 1) 0))
(shows Vector                           ; so a vector of such numbers is some vector
  (: f (-> (v : (Vectorof Any)) (Vectorof (i : Natural where (< i (vector-length v)))) Any))
  (define (f v is) (same is)))
(shows (U '() (Pairof 1 (Listof Integer)))    ; nobody else knows the test
  (: s? (-> (Listof Integer) Boolean)) (define (s? l) (or (null? l) (= 1 (car l))))
  (: f (-> (l : (Listof Integer) where (s? l)) Any)) (define (f l) (same l)) (f '()))
(shows Procedure (same (lambda (x) x)))
(shows Any (same (list (lambda (x) x))))
(says "what was not shown cannot be wanted"
  ("f: in (define (f v is) (same is))"
   "   (same is) is Vector and has to be (Vectorof (i : Natural where (< i (vector-length v))))")
  (use same)
  (: f (-> (v : (Vectorof Any)) (is : (Vectorof (i : Natural where (< i (vector-length v)))))
           (Vectorof (i : Natural where (< i (vector-length v))))))
  (define (f v is) (same is)))

;;; Answers.
(define-syntax answers                  ; for (same ...), after a rule that gives this
  (syntax-rules ()
    ((_ type how name what form ...)
     (begin (type-rule! 'it (lambda (types) 'type))
            (how name what (believe same (-> Any Any) by it) form ...)))))
(answers #f gives "nothing to add" 1 (same 1))
(answers (-> "a" Integer) gives "a constant" "a" (same "a"))
(answers (-> "b" Integer) says "another constant" ("in (same \"a\")" "   \"a\" has to be \"b\"") (same "a"))
(answers (-> (n : Integer where (= n 1)) (r : Integer where (= r 1))) gives "a condition" 1 (: one 1) (define one (same 1)) one)
(answers (-> (n : Integer where (even? n)) Integer) says "and nobody has tested it"
  ("in (same 3)" "   I cannot see that (even? 3)") (same 3))
(answers (All (A) (-> A A)) gives "for all types" 2 (+ 1 (same 1)))
(answers (case-> (-> String String) (-> Integer Integer)) gives "several" 2
  (+ (same 1) (string-length (same "a"))))
(answers (-> Any Intger) says "a type that is not there"
  ("in (same 1)" "   the type rule it gives (-> Any Intger)" "   there is no type with this name: Intger")
  (same 1))
(answers Integer says "no type of a procedure"
  ("in (same 1)" "   the type rule it gives Integer" "   and that is not the type of a procedure") (same 1))
(answers (-> (n : Integer where (small? n)) Integer) says "a test of the program"
  ("in (same 1)" "   a type rule can only ask for tests of standard Scheme, and not for small?"
   "   give the type a name, with define-type beside the believe, and use that")
  (: small? (-> Integer Boolean)) (define (small? n) (< n 5)) (same 1))
(answers (-> Small Small) gives "a type that has it" 1
  (: small? (-> Integer Boolean)) (define (small? n) (< n 5)) (define-type Small (n : Integer where (small? n)))
  (same 1))
(answers (-> Small Small) says "and it is not small" ("in (same 6)" "   I cannot see that (small? 6)")
  (: small? (-> Integer Boolean)) (define (small? n) (< n 5)) (define-type Small (n : Integer where (small? n)))
  (same 6))
(answers (-> (n : Integer where (< n limit)) Integer) says "a variable of the program"
  ("in (same 1)" "   the type rule it gives (-> (n : Integer where (< n limit)) Integer)"
   "   nothing with this name is known here: limit")
  (define limit 5) (same 1))
(type-rule! 'fails (lambda (types) (error "I do not know" types)))
(says "a rule with an error"
  ("in (same 1)" "   the type rule fails ends with an error for (1)" "   I do not know (1)")
  (believe same (-> Any Any) by fails) (same 1))
(type-rule! 'circle (lambda (types) (let ((l (list '-> 'Any))) (set-cdr! (cdr l) l) l)))
(says "a rule that gives a circle"
  ("in (same 1)" "   the type rule circle gives a circle, or far too much")
  (believe same (-> Any Any) by circle) (same 1))
(type-rule! 'changes (lambda (types) (string-set! (car types) 0 #\b) `(-> ,(car types) Any)))
(says "a rule cannot change what it is shown" ("in (same \"a\")" "   \"a\" has to be \"b\"")
  (believe same (-> Any Any) by changes) (same "a"))

;;; The line.
(says "no such rule"
  ("in (believe size (-> Any Any) by not-there)" "   there is no type rule with this name: not-there"
   "   before this form runs, give it one: (type-rule! 'not-there ...)")
  (believe size (-> Any Any) by not-there) (size "abc"))
(says "another word"
  ("in (believe size (-> Any Any) with size-type)"
   "   this form is not written as it has to be.  It looks like this:"
   "     (believe name type) or (believe name type by name)")
  (believe size (-> Any Any) with size-type) (size 1))
(says "no procedure"
  ("in (believe size Any by size-type)" "   a type rule is for the calls of a procedure, and this is none: Any")
  (believe size Any by size-type) (size 1))
(says "a new line without a rule" ("in (+ 1 (size \"abc\"))" "   (size \"abc\") is Any and has to be Number")
  (believe size (-> Any Any)) (+ 1 (size "abc")))
(typed (believe size (-> Any Any)))
(says "two forms that do not agree"
  ("in (use size)"
   "   one typed form believes (-> Any Any) of it, and another one something else: say here what it is, with (believe size ...)")
  (use size) (size 1))
(define (new x) x)
(type-rule! 'new-type (lambda (types) '(-> Any Integer)))
(typed (believe new (-> Any Any) by new-type))
(type-rule! 'new-type (lambda (types) '(-> Any String)))
(gives "a rule stays what it was where `believe` stood" 2 (use new) (+ 1 (new 1)))


;;; Names that the caller and the answer both have.
(define (first-of a b) a)
(type-rule! 'all-type (lambda (types) `(All (A) (-> Any A ,(car types)))))
(typed (believe first-of (-> Any Any Any) by all-type))
(says "an A in the answer, and one of the caller"
  ("h: in (+ 1 (first-of a n))" "   (first-of a n) is A and has to be Number")
  (use first-of) (: h (All (A) (-> A Integer Integer))) (define (h a n) (+ 1 (first-of a n))) (h "s" 1))
(gives "a record of the caller with this name" 3
  (use first-of) (define-record-type A (make-a b) a? (b a-b)) (: make-a (-> Integer A))
  (a-b (first-of (make-a 3) 1)))
(define (first-of-numbers a b) a)
(type-rule! 'number-type (lambda (types) `(-> (n : Integer) ,(cadr types) (r : Integer where (= r n)))))
(typed (believe first-of-numbers (-> Integer Any Integer) by number-type))
(says "an n in the answer, and one of the caller"
  ("f: in (vector-ref (vector 5 6) (first-of-numbers 100 n))"
   "   I cannot see that (< (first-of-numbers 100 n) (vector-length (vector 5 6)))"
   "   it is not so if (= (vector-length (vector 5 6)) 2) and (= (first-of-numbers 100 n) 100)")
  (use first-of-numbers)
  (: f (-> (n : Integer where (<= 0 n 1)) Integer))
  (define (f n) (vector-ref (vector 5 6) (first-of-numbers 100 n))))
(gives "and what the answer says of its own n" 6
  (use first-of-numbers)
  (: f (-> (n : Integer where (<= 0 n 1)) Integer))
  (define (f n) (vector-ref (vector 5 6) (first-of-numbers 1 n))) (f 0))
(define (itself x) x)
(typed (believe itself (-> Any Any) by same-type))
(gives "a condition about a field, which nobody else knows" 5
  (use itself) (: make-rod (-> Integer rod)) (define-record-type rod (make-rod n) rod? (n rod-length))
  (: f (-> (p : rod where (< 2 (rod-length p))) Any)) (define (f p) (rod-length (itself p)))
  (define r (make-rod 5)) (if (< 2 (rod-length r)) (f r) 0))
(define (again x) x)
(let () (typed (define (vector-length v) 1) (believe again (-> Any Any) by same-type)) #t)
(gives "beside `believe` vector-length is another procedure" 2
  (use again) (vector-length (again (vector 1 2))))

;;; What a rule does besides.
(type-rule! 'checks (lambda (types) (check-forms '((car 5))) '(-> Any Any)))
(type-rule! 'runs (lambda (types) (typed (define (z x) x) (z 1)) '(-> Any Any)))
(type-rule! 'fails (lambda (types) (error "I do not know this:" types)))
(type-rule! 'raises (lambda (types) (raise 'no)))
(define (id x) x)
(says "it asks the checker, and what was wrong before is not forgotten"
  ("in (car 5)" "   5 has to be (Pairof Any Any)" "in (id 1)" "   the type rule checks ends with an error for (1)"
   "   typed: a type rule cannot use the checker, since that waits for its answer")
  (believe id (-> Any Any) by checks) (car 5) (id 1))
(says "it runs a typed form"
  ("in (id 1)" "   the type rule runs ends with an error for (1)"
   "   typed: a type rule cannot use the checker, since that waits for its answer")
  (believe id (-> Any Any) by runs) (id 1))
(says "it ends with an error"
  ("in (id 1)" "   the type rule fails ends with an error for (1)" "   I do not know this: (1)")
  (believe id (-> Any Any) by fails) (id 1))
(says "or with something else"
  ("in (id 1)" "   the type rule raises ends with an error for (1)" "   no")
  (believe id (-> Any Any) by raises) (id 1))
(define buffer (string #\~ #\?))
(define (pattern n) (if (= n 1) "~d" "~a"))
(type-rule! 'pattern-type
  (lambda (types) (string-set! buffer 1 (if (eqv? 1 (car types)) #\d #\a)) `(-> Integer ,buffer)))
(says "it writes into a string that it has answered with"
  ("in (format d \"x\")" "   \"x\" has to be Integer")
  (use format) (believe pattern (-> Integer String) by pattern-type)
  (define d (pattern 1)) (define a (pattern 2)) (format d "x"))

(define saved #f)
(type-rule! 'jumps
  (lambda (types)
    (call-with-current-continuation (lambda (k) (if (not saved) (set! saved k)) '(-> Any Any)))))
(test-equal "it answers once more when the check is over: nothing is accepted then" '(#f #f)
  (let* ((answers '())
         (answer (parameterize ((current-output-port (open-output-string)))
                   (check-forms '((believe id (-> Any Any) by jumps) (car 5) (id 1))))))
    (set! answers (cons answer answers))
    (if (null? (cdr answers)) (saved '(-> Any Any)) answers)))
(define (same-kind a b) a)
(type-rule! 'kind-type
  (lambda (types)
    (if (equal? (car types) (cadr types)) `(-> ,(car types) ,(car types) ,(car types))
        '(-> Nothing Nothing Any))))
(typed (believe same-kind (-> Nothing Nothing Any) by kind-type))
(gives "it can see that two types with conditions are the same" 1
  (use same-kind)
  (: f (-> (Listof (k : Integer where (< k 5))) (Listof (k : Integer where (< k 5))) Any))
  (define (f a b) (same-kind a b)) (if (pair? (f '(1) '(2))) 1 2))
(says "or not"
  ("f: in (same-kind a b)" "   a is (Listof (k : Integer where (<= k 4))) and has to be Nothing"
   "f: in (same-kind a b)" "   b is (Listof (k : Integer where (<= k 5))) and has to be Nothing")
  (use same-kind)
  (: f (-> (Listof (k : Integer where (< k 5))) (Listof (k : Integer where (< k 6))) Any))
  (define (f a b) (same-kind a b)))

(test-end)
