;; What the checker of `(patina typed)` says (#1306): each complaint once, with all its words, in a
;; program that is as small as it can be.  (says (line ...) form ...) compares them.  Chapter 19
;; of PRD/typed/TYPED_DESIGN.md is about what helps.
(import (scheme base) (scheme write) (srfi 64) (patina typed check) (patina typed core))

(define (output-of thunk)
  (let ((out (open-output-string)))
    (parameterize ((current-output-port out)) (thunk))
    (get-output-string out)))
(define (lines text)
  (let next ((chars (string->list text)) (line '()) (found '()))
    (cond ((null? chars) (reverse found))
          ((char=? (car chars) #\newline)
           (next (cdr chars) '() (cons (list->string (reverse line)) found)))
          (else (next (cdr chars) (cons (car chars) line) found)))))
(define-syntax says
  (syntax-rules ()
    ((_ (line ...) form ...)
     (test-equal (output-of (lambda () (write '(form ...)))) '(line ...)
       (lines (output-of (lambda () (check-forms '(form ...)))))))))

(test-begin "typed-check-messages")

(test-group "values and types"
  (says ("in (+ 1 \"a\")"
         "   \"a\" has to be Number")
    (+ 1 "a"))
  (says ("in (+ 1 (string-append \"a\" \"b\"))"
         "   (string-append \"a\" \"b\") is String and has to be Number")
    (+ 1 (string-append "a" "b")))
  (says ("in (+ x 1)"
         "   x can be String and has to be Number")
    ((ann (lambda (x) (+ x 1)) (-> (U Integer String) Integer)) 5))
  (says ("in (string-length (if x 5 \"a\"))"
         "   (if x 5 \"a\") can be 5 and has to be String")
    (ann (lambda (x) (string-length (if x 5 "a"))) (-> Any Integer)))
  (says ("in (lambda (n) (number->string n))"
         "   (number->string n) is String and has to be Void"
         "   if nobody needs the value, its type can be Any")
    (ann (lambda (n) (number->string n)) (-> Integer Void)))
  (says ("in (+ 1 (floor/ 7 2))"
         "   (floor/ 7 2) is (Values Integer Integer) and has to be one value")
    (+ 1 (floor/ 7 2)))
  (says ("in (cadr l)"
         "   l can be '() and has to be (Pairof Any Any)"
         "in (cadr l)"
         "   (cdr l) can be '() and has to be (Pairof Any Any)")
    ((ann (lambda (l) (cadr l)) (-> (Listof Integer) Integer)) '(1 2)))
  (says ("in (cdr entry)"
         "   entry can be #f and has to be (Pairof Any Any)")
    (let ((entry (assv 3 '((1 . "one") (2 . "two"))))) (string-length (cdr entry))))
  (says ("in (cond ((eq? x 'a) 1) ((eq? x 'b) 2))"
         "   it can be that no clause applies, and the value has to be Integer"
         "   then x is Symbol")
    (ann (lambda (x) (cond ((eq? x 'a) 1) ((eq? x 'b) 2))) (-> Symbol Integer)))
  (says ("in (case x ((a) 1) ((b) 2))"
         "   it can be that no clause applies, and the value has to be Integer"
         "   then x is 'c")
    (ann (lambda (x) (case x ((a) 1) ((b) 2))) (-> (U 'a 'b 'c) Integer)))
  (says ("in (cond ((eq? x 5) 1))"      ; x is assigned, and there is nothing to say about it
         "   it can be that no clause applies, and the value has to be Integer")
    (let ((x 1)) (set! x 2) (ann (cond ((eq? x 5) 1)) Integer))))

(test-group "several complaints about one program"
  (says ("in (+ x 1)"
         "   x is \"5\" and has to be Number"
         "in (string-append x 1)"
         "   1 has to be String")
    (let ((x "5")) (+ x 1) (string-append x 1)))
  (says ("in (+ 1 \"a\" \"b\")"
         "   \"a\" has to be Number"
         "in (+ 1 \"a\" \"b\")"
         "   \"b\" has to be Number")
    (+ 1 "a" "b"))
  ;; the same mistake in two places
  (says ("in (+ 1 \"a\")"
         "   \"a\" has to be Number"
         "in (+ 1 \"a\")"
         "   \"a\" has to be Number")
    (begin (+ 1 "a") (+ 1 "a")))
  ;; and here it is one place, although it is read for each of the two types
  (says ("in (string-length x)"
         "   x is Integer and has to be String")
    (ann (case-lambda ((x . l) (string-length x)))
         (case-> (-> Integer Integer) (-> Integer Integer Integer))))
  ;; after a complaint about x the look goes on as if x was right
  (says ("in (string-length x)"
         "   x is Any and has to be String"
         "in (car x)"
         "   x is String and has to be (Pairof Any Any)")
    (ann (lambda (x) (string-length x) (string-append x "!") (car x)) (-> Any Any)))
  ;; what nobody knows after a complaint can be anything, and the look goes on
  (says ("in (list-ref 5 0)"
         "   5 has to be (Listof A)"
         "in (string-length 6)"
         "   6 has to be String")
    (begin (list-ref 5 0) (string-length 6)))
  (says ("in (car y)"
         "   y is (U 1 2) and has to be (Pairof Any Any)"
         "in (string-length x)"
         "   x is (Listof Any) and has to be String")
    (let ((x (map (lambda (y) (car y)) '(1 2)))) (string-length x)))
  ;; in some systems a promise is a pair
  (says ("in (car x)"
         "   x is (Promiseof 5) and has to be (Pairof Any Any)"
         "in (+ 1 (car x))"
         "   (car x) is Any and has to be Number")
    (let ((x (delay 5))) (if (pair? x) (+ 1 (car x)) 0))))

(test-group "what changes"
  (says ("in (string-length x)"
         "   x can be Natural and has to be String"
         "   x is assigned somewhere, so a test does not tell what it is later: give the value a name with let, and test that")
    (let ((x 1))
      (set! x "a")
      (if (string? x) (string-length x) 0)))
  (says ("in (+ 1 (vector-ref v 0))"
         "   (vector-ref v 0) can be #f and has to be Number"
         "   each reading can give another value: give this one a name with let, and test that")
    (ann (lambda (v) (if (vector-ref v 0) (+ 1 (vector-ref v 0)) 0))
         (-> (Vectorof (U #f Integer)) Integer)))
  (says ("in (vector-set! v 0 \"one\")"
         "   \"one\" has to be Integer"
         "   if the vector is to hold this too, say so where it is made: (ann ... (Vectorof T))")
    (let ((v (ann (vector 1 2) (Vectorof Integer))))
      (vector-set! v 0 "one")))
  ;; no such advice where it would not help
  (says ("in (string-length x)"
         "   x is Natural and has to be String")
    (let ((x 1)) (set! x 2) (string-length x)))
  (says ("in (string-length (vector-ref v 0))"
         "   (vector-ref v 0) is Integer and has to be String")
    (ann (lambda (v) (string-length (vector-ref v 0))) (-> (Vectorof Integer) Integer)))
  (says ("in (vector-set! v \"0\" 1)"
         "   \"0\" has to be Integer")
    (let ((v (ann (vector 1 2) (Vectorof Integer)))) (vector-set! v "0" 1)))
  (says ("in (lambda (n) (display n))"
         "   (display n) is Void and has to be Integer")
    (ann (lambda (n) (display n)) (-> Integer Integer)))
  (says ("in (spoil! v)"
         "   v is (Vectorof Integer) and has to be (Vectorof (U Integer String))")
    (let ((spoil! (ann (lambda (v) (vector-set! v 0 "s")) (-> (Vectorof (U Integer String)) Void)))
          (v (ann (vector 1) (Vectorof Integer))))
      (spoil! v)))
  (says ("in (set-car! l 5)"
         "   here a pair never changes, because what a test said about it must stay true: make a new list, or use a vector or a record")
    (let ((l (list 1 2))) (set-car! l 5)))
  (says ("in (set! x (floor/ 7 2))"
         "   (floor/ 7 2) is (Values Integer Integer) and has to be one value")
    (let ((x 1)) (set! x (floor/ 7 2)) x))
  (says ("in (set! x (list x))"
         "   the type of this grows and grows: give it a name with define-type, and say it with ann")
    (let ((x 1)) (set! x (list x)) x))
  (says ("in (parameterize ((p 5)) (p))"
         "   5 has to be Boolean")
    (let ((p (make-parameter #f)))
      (parameterize ((p 5)) (p)))))

(test-group "calls"
  (says ("in (5 6)"
         "   what is called here is 5 and has to be a procedure")
    (5 6))
  (says ("in (f 5)"
         "   what is called here can be #f and has to be a procedure")
    ((ann (lambda (f) (f 5)) (-> (U #f (-> Integer Integer)) Any)) #f))
  (says ("in (f 5)"
         "   what is called here is Procedure and nobody knows what it takes")
    (let ((f (ann car Procedure))) (f 5)))
  (says ("in (string-length \"a\" \"b\")"
         "   this takes 1 argument and gets 2")
    (string-length "a" "b"))
  (says ("in (= 5)"
         "   this takes 2 arguments or more and gets 1")
    (= 5))
  (says ("in (vector-ref (vector 1))"
         "   this does not take 1 argument")
    (vector-ref (vector 1)))
  (says ("in ((ann (lambda (x . l) x) (-> Integer Integer Integer * Integer)) ...)"
         "   this takes 2 arguments or more and gets 1")
    ((ann (lambda (x . l) x) (-> Integer Integer Integer * Integer)) 1))
  (says ("in (p 2)"
         "   a parameter object takes no arguments")
    (let ((p (make-parameter 1))) (p 2)))
  (says ("in (parameterize ((5 6)) 7)"
         "   5 has to be a parameter object")
    (parameterize ((5 6)) 7))
  (says ("in (let-values (((a b) (values 1 2 3))) a)"
         "   the number of values of (values 1 2 3) is not right here")
    (let-values (((a b) (values 1 2 3))) a))
  (says ("in (let-values (((a b c) (values 1 2))) a)"
         "   the number of values of (values 1 2) is not right here")
    (let-values (((a b c) (values 1 2))) a))
  (says ("in (let-values (((a b) (if x (values 1 2) 3))) a)"
         "   (if x (values 1 2) 3) does not always give the same number of values")
    (ann (lambda (x) (let-values (((a b) (if x (values 1 2) 3))) a)) (-> Any Any))))

(test-group "procedures"
  (says ("in (+ x 1)"
         "   x is Any and has to be Number"
         "   nobody has said what x is: say what the procedure takes and gives, with (ann (lambda ...) (-> ...))")
    (let ((f (lambda (x) (+ x 1)))) (f 5)))
  (says ("in (lambda (x) x)"
         "   this does not take as many arguments as it will be given: it has to be (-> Integer Integer Integer)")
    (ann (lambda (x) x) (-> Integer Integer Integer)))
  (says ("in (case-lambda ((x) x) ((x y) y))"
         "   this does not take as many arguments as it will be given: it has to be (-> Integer Integer * Integer)")
    (ann (case-lambda ((x) x) ((x y) y)) (-> Integer Integer * Integer)))
  (says ("in (or (string? x) (symbol? x))"
         "   this can say yes, and I cannot see that x is String then")
    (ann (lambda (x) (or (string? x) (symbol? x))) (-> Any Boolean : String)))
  (says ("in (string? x)"
         "   this can say no, and I cannot see that x is not (U String Symbol) then")
    (ann (lambda (x) (string? x)) (-> Any Boolean : (U String Symbol))))
  (says ("in (map string-length '(\"a\" b))"
         "   string-length is (-> String Natural) and has to be (-> (U \"a\" 'b) B)")
    (map string-length '("a" b)))
  (says ("in (string-length x)"
         "   x can be 'b and has to be String")
    (map (lambda (x) (string-length x)) '("a" b)))
  (says ("in (+ 1 (first-or '() \"none\"))"
         "   (first-or '() \"none\") is \"none\" and has to be Number")
    (let ((first-or (ann (lambda (l other) (if (null? l) other (car l)))
                         (All (A) (-> (Listof A) A A)))))
      (+ 1 (first-or '() "none"))))
  (says ("in (if (string? x) 5 x)"
         "   5 has to be A")
    (ann (lambda (x) (if (string? x) 5 x)) (All (A) (-> A A))))
  (says ("in (both string-length vector-length \"a\")"
         "   vector-length is (-> Vector Natural) and has to be (-> \"a\" Any)")
    (let ((both (ann (lambda (f g x) (f x) (g x)) (All (A) (-> (-> A Any) (-> A Any) A Any)))))
      (both string-length vector-length "a")))
  (says ("in (twice (lambda (x) (vector x)) 1)"
         "   the type of this grows and grows: give it a name with define-type, and say it with ann")
    (let ((twice (ann (lambda (f x) (f (f x))) (All (A) (-> (-> A A) A A)))))
      (twice (lambda (x) (vector x)) 1)))
  (says ("in (call/cc (lambda (k) (k 5)))"
         "   nobody has said what this can give, and so not what its procedure may be given: say it with (ann (call/cc ...) type)")
    (+ 1 (call/cc (lambda (k) (k 5))))))

(test-group "names"
  (says ("in (list size)"
         "   I know no type for size")
    (list size))
  (says ("in (set! size 5)"
         "   I know no variable size")
    (set! size 5))
  (says ("in (set! car cdr)"
         "   car is defined outside, and cannot be assigned here")
    (set! car cdr))
  (says ("in (list if)"
         "   if is a word of the language, and not a value")
    (list if))
  (says ("in (list Integer)"
         "   Integer is a type, and not a value")
    (list Integer))
  (says ("in (ann \"a\" String)"
         "   there is no type with this name: String")
    (let ((String 5)) (ann "a" String)))
  (says ("in (let ((x 1) (x 2)) x)"
         "   a name begins here twice")
    (let ((x 1) (x 2)) x)))

(test-group "how it is written"
  (says ("in (if)"
         "   this form is not written as it has to be.  It looks like this:"
         "     (if _ _) or (if _ _ _)")
    (if))
  (says ("in (let ((x)) x)"
         "   this form is not written as it has to be.  It looks like this:"
         "     (let ((name _) ...) _ _ ...) or (let name ((name _) ...) _ _ ...)")
    (let ((x)) x))
  (says ("in (lambda (x . 5) x)"
         "   this form is not written as it has to be.  It looks like this:"
         "     (lambda formals _ _ ...)")
    (lambda (x . 5) x))
  (says ("in (cond (else))"
         "   else needs something to do, and it comes last")
    (cond (else)))
  (says ("in (cond (else 1) (#t 2))"
         "   else needs something to do, and it comes last")
    (cond (else 1) (#t 2)))
  (says ("in (cond (5 => - -))"
         "   after => comes one procedure")
    (cond (5 => - -)))
  (says ("in (case 5 (5 1))"
         "   a clause of case begins with a list of data")
    (case 5 (5 1)))
  (says ("in ()"
         "   () is no expression; the empty list is written '()")
    ())
  (says ("in (+ 1 . 2)"
         "   a call is a list, and this ends with a dot and something else")
    (+ 1 . 2))
  (says ("in `#(1 unquote 5)"
         "   the systems do not agree what such a word does as an element of a vector")
    (quasiquote #(1 unquote 5)))
  (says ("in `(1 (unquote 2 3))"
         "   (unquote 2 3) is not right: it takes one expression")
    (quasiquote (1 (unquote 2 3))))
  (says ("in `,@(list 1)"
         "   ,@ belongs into a list")
    (quasiquote (unquote-splicing (list 1))))
  (says ("in (+ 1 'a)"
         "   'a has to be Number")
    (list `(1 ,(+ 1 'a) ,@(list 2)) 5))
  ;; what makes no sense ends the look at this expression, but what was wrong before it is said too
  (says ("in (+ 1 'a)"
         "   'a has to be Number"
         "in (if)"
         "   this form is not written as it has to be.  It looks like this:"
         "     (if _ _) or (if _ _ _)")
    (let ((x (+ 1 'a))) (if) (+ 1 'b)))
  (says ("in ,5"
         "   this word belongs into another form")
    ,5)
  (says ("in (ann 5 Foo)"
         "   there is no type with this name: Foo")
    (ann 5 Foo))
  (says ("in (ann 5 (Listof))"
         "   this name takes 1 type, and gets 0: (Listof)")
    (ann 5 (Listof)))
  (says ("in (ann 5 (-> . Integer))"
         "   a type is a list, and this ends with a dot and something else: (-> . Integer)")
    (ann 5 (-> . Integer)))
  (test-equal "the program is no list" '("in 5" "   I want a list of expressions")
    (lines (output-of (lambda () (check-forms 5))))))

(test-group "what has to wait"
  (says ("in (let loop ((i 0)) (loop i))"
         "   this is a loop, and I do not know loops yet")
    (let loop ((i 0)) (loop i)))
  (says ("in (define x 5)"
         "   define is a word of the language that I do not know yet")
    (define x 5))
  (says ("in (do ((i 0 (+ i 1))) ((= i 5) i))"
         "   do is a word of the language that I do not know yet")
    (do ((i 0 (+ i 1))) ((= i 5) i))))

(test-group "long and deep"
  (says ("in (string-append \"a long string, and after it comes something that does not fit in here any more\" ...)"
         "   'and-this has to be String")
    (string-append "a long string, and after it comes something that does not fit in here any more"
                   'and-this))
  (says ("in (car (vector (vector (vector (vector (vector (vector (vector ...))))))))"
         "   (vector (vector (vector (vector (vector (vector (vector (vector (vector 1))))))))) is (Vectorof (Vectorof (Vectorof (Vectorof (Vectorof (Vectorof (Vectorof (Vectorof (Vectorof Integer))))))))) and has to be (Pairof Any Any)")
    (car (vector (vector (vector (vector (vector (vector (vector (vector (vector 1)))))))))))
  (says ("in (symbol->string '((a . b) (c #(d) \"e\" #\\f . 1/2) '() `(g ,h ,@i) ...))"
         "   '((a . b) (c #(d) \"e\" #\\f . 1/2) '() `(g ,h ,@i) (j quote k)) is (List (Pairof 'a 'b) (Pairof 'c (Pairof (Vectorof Symbol) (Pairof \"e\" (Pairof Char Fraction)))) (List 'quote '()) (List 'quasiquote (List 'g (List 'unquote 'h) (List 'unquote-splicing 'i))) (List 'j 'quote 'k)) and has to be Symbol")
    (symbol->string '((a . b) (c #(d) "e" #\f . 1/2) '() `(g ,h ,@i) (j . 'k))))
  ;; what is deep in the first element of the first element is cut too
  (let* ((deep (let next ((n 1000) (x 'a)) (if (= n 0) x (next (- n 1) (list x)))))
         (form (list 'symbol->string (list 'quote deep))))
    (test-equal "how long the lines are" #t
      (every? (lambda (line) (< (string-length line) 2000))
              (lines (output-of (lambda () (check-forms (list form)))))))))

;; A mistake in the checker itself is a complaint too, and never a yes.  So here is one: from now on
;; it stumbles where it wants to know what a list is.
(test-group "a mistake inside"
  (define (answer form)
    (let ((answer 'none)) (output-of (lambda () (set! answer (check-forms (list form))))) answer))
  (test-equal "before" #t (answer '(ann '() (Listof Eof))))
  (define-name! 'Listof)
  (test-equal "after" #f (answer '(ann '() (Listof Port))))
  (test-equal "where" "in '()"
    (car (lines (output-of (lambda () (check-forms '((ann '() (Listof Port)))))))))
  (test-equal "the next form is looked at" 2
    (let ((said (output-of (lambda () (check-forms '((ann '() (Listof Port)) (+ 1 "a")))))))
      (length (filter (lambda (line) (string=? "in " (substring line 0 3))) (lines said))))))
(test-end)
