;; What the checker of `(patina typed)` says (#1306): each complaint once, with all its words, in a
;; program that is as small as it can be.  (says (line ...) form ...) compares them.  Those
;; about definitions are in definition-messages.scm.  Chapter 19 of docs/TYPED_LIBRARY.md is
;; about what helps.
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
         "   if nobody needs the value, write Any in the place of Void")
    (ann (lambda (n) (number->string n)) (-> Integer Void)))
  (says ("in (+ 1 (floor/ 7 2))"
         "   (floor/ 7 2) is (Values Integer Integer) and has to be one value")
    (+ 1 (floor/ 7 2)))
  (says ("in (cadr l)"
         "   l can be '() and has to be (Pairof Any Any)"
         "in (cadr l)"
         "   (cdr l) can be '() and has to be (Pairof Any Any)")
    ((ann (lambda (l) (cadr l)) (-> (Listof Integer) Integer)) '(1 2)))
  ;; what is known of x would be a long list
  (says ("in (string-length x)"
         "   x can be anything but '() and has to be String")
    (ann (lambda (x) (if (null? x) 0 (string-length x))) (-> Any Integer)))
  (says ("in (ann '(1 2 3) (List Integer))"
         "   '(1 2 3) is (List 1 2 3) and has to be (List Integer)"
         "   (List Integer) is for lists with exactly 1 element and (Listof ...) for those of any length")
    (ann '(1 2 3) (List Integer)))
  (says ("in (ann '(1 a) (List Integer Integer))"        ; the length is right
         "   '(1 a) is (List 1 'a) and has to be (List Integer Integer)")
    (ann '(1 a) (List Integer Integer)))
  (says ("in (cdr entry)"
         "   entry can be #f and has to be (Pairof Any Any)")
    (let ((entry (assv 3 '((1 . "one") (2 . "two"))))) (string-length (cdr entry))))
  (says ("in (cond ((eq? x 'a) 1) ((eq? x 'b) 2))"
         "   it can be that no clause applies, and the value has to be Integer"
         "   then x is Symbol and not (U 'a 'b)")
    (ann (lambda (x) (cond ((eq? x 'a) 1) ((eq? x 'b) 2))) (-> Symbol Integer)))
  (says ("in (case x ((a) 1) ((b) 2))"
         "   it can be that no clause applies, and the value has to be Integer"
         "   then x is 'c")
    (ann (lambda (x) (case x ((a) 1) ((b) 2))) (-> (U 'a 'b 'c) Integer)))
  (says ("in (cond ((eq? x 'b) \"c\"))"  ; and it is not 5, but nobody would think so
         "   it can be that no clause applies, and the value has to be String"
         "   then x is Symbol and not 'b")
    (ann (lambda (x) (if (eqv? x 5) "a" (if (symbol? x) (cond ((eq? x 'b) "c")) "d")))
         (-> Any String)))
  (says ("in (cond ((eq? x 5) 1))"      ; x is assigned, and there is nothing to say about it
         "   it can be that no clause applies, and the value has to be Integer")
    (let ((x 1)) (set! x 2) (ann (cond ((eq? x 5) 1)) Integer)))
  ;; and in an argument
  (says ("in (+ 1 (if x 5))"
         "   (if x 5) can be Void and has to be Number"
         "   it does not always give a value: an else is missing")
    (ann (lambda (x) (+ 1 (if x 5))) (-> Any Any)))
  (says ("in (+ 1 (when x 5))"
         "   (when x 5) can be Void and has to be Number"
         "   it does not always give a value: an else is missing")
    (ann (lambda (x) (+ 1 (when x 5))) (-> Any Any)))
  (says ("in (+ 1 (unless x 5))"
         "   (unless x 5) can be Void and has to be Number"
         "   it does not always give a value: an else is missing")
    (ann (lambda (x) (+ 1 (unless x 5))) (-> Any Any)))
  (says ("in (+ 1 (cond ((pair? x) 5) ((null? x) 6)))"
         "   (cond ((pair? x) 5) ((null? x) 6)) can be Void and has to be Number"
         "   it does not always give a value: an else is missing")
    (ann (lambda (x) (+ 1 (cond ((pair? x) 5) ((null? x) 6)))) (-> Any Any)))
  (says ("in (+ 1 (case x ((a) 5)))"
         "   (case x ((a) 5)) can be Void and has to be Number"
         "   it does not always give a value: an else is missing")
    (ann (lambda (x) (+ 1 (case x ((a) 5)))) (-> Any Any)))
  (says ("in (+ 1 (case x ((a) 5) (else (newline))))"     ; here it is there
         "   (case x ((a) 5) (else (newline))) can be Void and has to be Number")
    (ann (lambda (x) (+ 1 (case x ((a) 5) (else (newline))))) (-> Any Any)))
  (says ("in (+ 1 (if x 5 (newline)))"
         "   (if x 5 (newline)) can be Void and has to be Number")
    (ann (lambda (x) (+ 1 (if x 5 (newline)))) (-> Any Any))))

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
  ;; no case fits, and the complaint is about the one that is nearest, wherever it stands
  (says ("in (f 1 2 \"c\")"
         "   \"c\" has to be Integer")
    (ann (lambda (f) (f 1 2 "c"))
         (-> (case-> (-> Integer Integer Integer Any) (-> String String String Any)) Any)))
  (says ("in (f 1 \"b\" \"c\")"
         "   1 has to be String")
    (ann (lambda (f) (f 1 "b" "c"))
         (-> (case-> (-> Integer Integer Integer Any) (-> String String String Any)) Any)))
  ;; of two that are as near, the last one
  (says ("in (f 1 \"b\")"
         "   1 has to be String")
    (ann (lambda (f) (f 1 "b")) (-> (case-> (-> Integer Integer Any) (-> String String Any)) Any)))
  ;; and where only a condition is not true, that is what to say
  (says ("in (f v 7)"
         "   I cannot see that (< 7 (vector-length v))"
         "   it is not so if (= (vector-length v) 0)")
    (ann (lambda (f v) (f v 7))
         (-> (case-> (-> String String Any)
                     (-> (v : Vector) (i : Natural where (< i (vector-length v))) Any)
                     (-> Vector String Any))
             Vector Any)))
  ;; the arguments are looked at for each case, and a mistake inside of one is still said once
  (says ("in (string-length 5)"
         "   5 has to be String")
    (ann (lambda (f) (f (string-length 5) 2))
         (-> (case-> (-> String Integer Any) (-> Integer Integer Any)) Any)))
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
  ;; what is wanted here nobody knows, as the look has ended before
  (says ("in (car 5)"
         "   5 has to be (Pairof Any Any)")
    (list (begin (car 5) (lambda () 5)) 2))
  ;; where l is '() this surely fails.  So when the test has an answer, l is a pair, and there is
  ;; nothing to say about (car l)
  (says ("in (cdr l)"
         "   l is '() and has to be (Pairof Any Any)")
    (ann (lambda (l) (if (or (pair? l) (pair? (cdr l))) (car l) 0)) (-> (Listof Integer) Integer)))
  (says ("in (string-length 5)"
         "   5 has to be String")
    (ann (lambda (l f) (if (f) (assert (pair? l)) (string-length 5)) (car l))
         (-> (Listof Integer) (-> Any) Integer)))
  ;; what only can fail has an answer too
  (says ("in (car x)"
         "   x can be '() and has to be (Pairof Any Any)"
         "in (car l)"
         "   l can be '() and has to be (Pairof Any Any)")
    (ann (lambda (l x) (if (or (pair? l) (even? (car x))) (car l) 0))
         (-> (Listof Integer) (Listof Integer) Integer)))
  ;; and after what surely fails there can be more to say
  (says ("in (car l)"
         "   l is '() and has to be (Pairof Any Any)"
         "in (string-length 5)"
         "   5 has to be String")
    (ann (lambda (l) (if (null? l) (begin (car l) (string-length 5)) (car l)))
         (-> (Listof Integer) Any)))
  (says ("in (car 5)"
         "   5 has to be (Pairof Any Any)"
         "in (cdr 6)"
         "   6 has to be (Pairof Any Any)"
         "in (string-length 7)"
         "   7 has to be String")
    (ann (lambda (x) (if x (car 5) (cdr 6)) (string-length 7)) (-> Any Any)))
  ;; in some systems a promise is a pair
  (says ("in (car x)"
         "   x is (Promiseof 5) and has to be (Pairof Any Any)")
    (let ((x (delay 5))) (if (pair? x) (+ 1 (car x)) 0)))
  ;; the arguments are the wrong way round, and nobody knows what the right ones would give
  (says ("in (vector-ref 0 v)"
         "   0 has to be Vector"
         "in (vector-ref 0 v)"
         "   v is (Vectorof Integer) and has to be Natural")
    (let ((v (vector 1 2))) (+ 1 (vector-ref 0 v))))
  ;; but this is certain
  (says ("in (string-append \"a\" 5)"
         "   5 has to be String"
         "in (+ 1 (string-append \"a\" 5))"
         "   (string-append \"a\" 5) is String and has to be Number")
    (+ 1 (string-append "a" 5)))
  ;; how large a number is
  (says () (ann (lambda (n) (if (< n 256) n 255)) (-> Natural Byte)))
  (says ("in (if (< n 257) n 255)"
         "   n is Natural and has to be Byte"
         "   it is not so if (= n 256)")
    (ann (lambda (n) (if (< n 257) n 255)) (-> Natural Byte)))
  (says ("in (lambda (x) x)"
         "   x can be Integer and has to be (U Natural #f)")
    (ann (lambda (x) x) (-> (U Integer #f) (U Natural #f))))
  ;; the example knows how long it is
  (says ("in (ann \"ab\" (s : String where (= 3 (string-length s))))"
         "   I cannot see that (< 2 (string-length \"ab\"))"
         "   it is not so if (= (string-length \"ab\") 2)")
    (ann "ab" (s : String where (= 3 (string-length s)))))
  ;; no test helps here
  (says ("in (lambda (v) (vector-ref v 0))"
         "   (vector-ref v 0) is Integer and has to be Natural"
         "   it is not so if (= (vector-ref v 0) -1)")
    (ann (lambda (v) (vector-ref v 0))
                  (-> (v : (Vectorof Integer) where (< 0 (vector-length v))) Natural))))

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
         (-> (v : (Vectorof (U #f Integer)) where (< 0 (vector-length v))) Integer)))
  ;; the test and the call are two calls
  (says ("in (cdr (assq 'a l))"
         "   (assq 'a l) can be #f and has to be (Pairof Any Any)"
         "   each call can give another value: give this one a name with let, and test that")
    (let ((l '((a . 1) (b . 2)))) (if (assq 'a l) (cdr (assq 'a l)) 0)))
  (says ("in (cdr (if (pair? x) x #f))"
         "   (if (pair? x) x #f) can be #f and has to be (Pairof Any Any)")
    (ann (lambda (x) (cdr (if (pair? x) x #f))) (-> Any Any)))
  (says ("in (+ 1 (car l))"             ; here a test would help, wherever it is
         "   (car l) can be #f and has to be Number")
    (ann (lambda (l) (+ 1 (car l))) (-> (Pairof (U #f Integer) Null) Any)))
  (says ("in (vector-set! v 0 \"one\")"
         "   \"one\" has to be Integer"
         "   if the vector is to hold this too, say so in the type line that it comes from or where it is made: (ann ... (Vectorof T))")
    (let ((v (ann (vector 1 2) (Vectorof Integer))))
      (vector-set! v 0 "one")))
  ;; no such advice where it would not help
  (says ("in (string-length x)"
         "   x is Natural and has to be String")
    (let ((x 1)) (set! x 2) (string-length x)))
  (says ("in (string-length (vector-ref v 0))"
         "   (vector-ref v 0) is Integer and has to be String")
    (ann (lambda (v) (string-length (vector-ref v 0)))
                  (-> (v : (Vectorof Integer) where (< 0 (vector-length v))) Integer)))
  (says ("in (vector-set! v \"0\" 1)"
         "   \"0\" has to be Natural")
    (let ((v (ann (vector 1 2) (Vectorof Integer)))) (vector-set! v "0" 1)))
  (says ("in (lambda (n) (display n))"
         "   (display n) is Void and has to be Integer")
    (ann (lambda (n) (display n)) (-> Integer Integer)))
  (says ("in (spoil! v)"
         "   v is (Vectorof Integer) and has to be (Vectorof (U Integer String))"
         "   who gets it can write into it, so say what it may hold, in the type line that it comes from or where it is made: (ann ... (Vectorof (U Integer String)))")
    (let ((spoil! (ann (lambda (v) (vector-set! v 0 "s"))
                  (-> (v : (Vectorof (U Integer String)) where (< 0 (vector-length v))) Void)))
          (v (ann (vector 1) (Vectorof Integer))))
      (spoil! v)))
  (says ("in (set-car! l 5)"
         "   here a pair never changes, because what a test said about it must stay true: make a new list, or use a vector or a record")
    (let ((l (list 1 2))) (set-car! l 5)))
  (says ("in (set! x (floor/ 7 2))"
         "   (floor/ 7 2) is (Values Integer Integer) and has to be one value")
    (let ((x 1)) (set! x (floor/ 7 2)) x))
  ;; made for one of the two, it is wrong for the other
  (says ("in (halve! v)"
         "   v is (Vectorof Integer) and has to be (Vectorof Real)"
         "   who gets it can write into it, so say what it may hold, in the type line that it comes from or where it is made: (ann ... (Vectorof Real))")
    (let ((v (vector 1))
          (halve! (ann (lambda (v) (vector-set! v 0 1/2))
                        (-> (v : (Vectorof Real) where (< 0 (vector-length v))) Void)))
          (first-even? (ann (lambda (v) (even? (vector-ref v 0)))
                        (-> (v : (Vectorof Integer) where (< 0 (vector-length v))) Boolean))))
      (halve! v)
      (first-even? v)))
  ;; here it would not help
  (says ("in (sum v)"
         "   v is (Vectorof String) and has to be (Vectorof Integer)")
    (let ((sum (ann (lambda (v) (+ (vector-ref v 0) 1))
                  (-> (v : (Vectorof Integer) where (< 0 (vector-length v))) Integer)))
          (v (ann (vector "a") (Vectorof String))))
      (sum v)))
  (says ("in (set! x (list x))"
         "   the type of this grows and grows: give it a name with define-type, and say it with ann or a type line")
    (let ((x 1)) (set! x (list x)) x))
  (says ("in (vector-set! v 0 (list 'node (vector-ref v 0) (vector-ref v 0)))"
         "   the type of this grows and grows: give it a name with define-type, and say it with ann or a type line")
    (let ((v (vector 'leaf)))
      (vector-set! v 0 (list 'node (vector-ref v 0) (vector-ref v 0)))))
  (says ("in (parameterize ((p 5)) (p))"
         "   5 has to be Boolean"
         "   if the parameter is to hold this too, say so where it is made: (ann ... (Parameterof T))")
    (let ((p (make-parameter #f)))
      (parameterize ((p 5)) (p))))
  (says ("in (car 6)"
         "   6 has to be (Pairof Any Any)")
    (let ((p (make-parameter 1)))
      (parameterize ((p 5)) (car 6)))))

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
  (says ("in (f 5)"
         "   what is called here is Any and nobody knows what it takes"
         "   nobody has said what f is: say what the procedure takes and gives, with (ann (lambda ...) (-> ...))")
    (lambda (f) (f 5)))
  (says ("in (string-length \"a\" \"b\")"
         "   by its type this takes 1 argument and gets 2")
    (string-length "a" "b"))
  (says ("in (= 5)"
         "   this takes 2 arguments or more and gets 1")
    (= 5))
  (says ("in (vector-ref (vector 1))"
         "   this takes 2 arguments and gets 1")
    (vector-ref (vector 1)))
  (says ("in ((ann (lambda (x . l) x) (-> Integer Integer Integer * Integer)) ...)"
         "   by its type this takes 2 arguments or more and gets 1")
    ((ann (lambda (x . l) x) (-> Integer Integer Integer * Integer)) 1))
  (says ("in (p 2)"
         "   a parameter object takes no arguments")
    (let ((p (make-parameter 1))) (p 2)))
  (says ("in (parameterize ((5 6)) 7)"
         "   5 has to be a parameter object")
    (parameterize ((5 6)) 7))
  (says ("in (let-values (((a b) (values 1 2 3))) a)"
         "   (values 1 2 3) gives 3 values and has to give 2")
    (let-values (((a b) (values 1 2 3))) a))
  (says ("in (let-values (((a b c) (values 1 2))) a)"
         "   (values 1 2) gives 2 values and has to give 3")
    (let-values (((a b c) (values 1 2))) a))
  (says ("in (let-values (((a b . c) 5)) a)"
         "   5 gives 1 value and has to give 2 or more")
    (let-values (((a b . c) 5)) a))
  (says ("in (let-values ((all (if x '() (values 1 2)))) all)"
         "   (if x '() (values 1 2)) does not always give the same number of values")
    (ann (lambda (x) (let-values ((all (if x '() (values 1 2)))) all)) (-> Any Any)))
  (says ("in (let-values (((a b) (if x (values 1 2) 3))) a)"
         "   (if x (values 1 2) 3) does not always give the same number of values")
    (ann (lambda (x) (let-values (((a b) (if x (values 1 2) 3))) a)) (-> Any Any))))

(test-group "procedures"
  (says ("in (+ x 1)"
         "   x is Any and has to be Number"
         "   nobody has said what x is: say what the procedure takes and gives, with (ann (lambda ...) (-> ...))")
    (let ((f (lambda (x) (+ x 1)))) (list f)))
  (says ("in (+ x 1)"
         "   x is Any and has to be Number"
         "   nobody has said what x is: say what the procedure takes and gives, with (ann (lambda ...) (-> ...))")
    (list (lambda (x) (+ x 1))))
  (says ("in (+ balance n)"             ; that it is assigned is not what matters
         "   balance is Any and has to be Number"
         "   nobody has said what balance is: say what the procedure takes and gives, with (ann (lambda ...) (-> ...))"
         "in (+ balance n)"
         "   n is Any and has to be Number"
         "   nobody has said what n is: say what the procedure takes and gives, with (ann (lambda ...) (-> ...))")
    (lambda (balance) (lambda (n) (set! balance (+ balance n)) balance)))
  (says ("in (+ n 1)"                   ; a test has said it: the branches are the wrong way round
         "   n is String and has to be Number")
    (lambda (n) (if (string? n) (+ n 1) 0)))
  (says ("in (lambda (x) x)"
         "   this has to take 2 arguments, and does not.  The type for it is (-> Integer Integer Integer)")
    (ann (lambda (x) x) (-> Integer Integer Integer)))
  (says ("in (case-lambda ((x) x) ((x y) y))"
         "   this has to take 1 argument or more, and does not.  The type for it is (-> Integer Integer * Integer)")
    (ann (case-lambda ((x) x) ((x y) y)) (-> Integer Integer * Integer)))
  (says ("in (or (string? x) (symbol? x))"
         "   this can say yes, and I cannot see that x is String then")
    (ann (lambda (x) (or (string? x) (symbol? x))) (-> Any Boolean : String)))
  (says ("in (string? x)"
         "   this can say no, and I cannot see that x is not (U String Symbol) then"
         "   if a no is to say nothing, write / Nothing at the end of the type")
    (ann (lambda (x) (string? x)) (-> Any Boolean : (U String Symbol))))
  (says ("in (map string-length '(\"a\" b))"
         "   string-length is (-> (s : String) (n : Natural where (= n (string-length s)))) and has to be (-> (U \"a\" 'b) B)"
         "   it takes String and may be given 'b")
    (map string-length '("a" b)))
  (says ("in (map string-ref '(\"a\" \"b\"))"
         "   string-ref is (-> (s : String) (i : Natural where (< i (string-length s))) Char) and has to be (-> (U \"a\" \"b\") B)"
         "   it has to take 1 argument and does not")
    (map string-ref '("a" "b")))
  (says ("in (map car '(1 2 3))"
         "   car is (All (A A2) (-> (Pairof A A2) A)) and has to be (-> (U 1 2 3) B)"
         "   it takes (Pairof Any Any) and may be given (U 1 2 3)")
    (map car '(1 2 3)))
  (says ("in (ann map (-> (-> Integer Integer) Integer Any))"    ; the first one is right
         "   map is (case-> (All (A B) (-> (-> A B) (Listof A) (Listof B))) (All (A B) (-> (-> A * B) (Listof A) (Listof A) * (Listof B)))) and has to be (-> (-> Integer Integer) Integer Any)"
         "   it takes (Listof Any) and may be given Integer")
    (ann map (-> (-> Integer Integer) Integer Any)))
  (says ("in (ann string-length (-> String String))"      ; one can see what is wrong
         "   string-length is (-> (s : String) (n : Natural where (= n (string-length s)))) and has to be (-> String String)")
    (ann string-length (-> String String)))
  ;; nobody has said what n is, and twice does not know it
  (says ("in ((twice (lambda (n) n)) 5)"
         "   5 has to be Nothing"
         "   no value fits here.  If nobody has written Nothing, it was not found out what a procedure takes: say it where it is made, with (ann ... (-> ...))")
    (let ((twice (ann (lambda (f) (lambda (x) (f (f x)))) (All (A) (-> (-> A A) (-> A A))))))
      ((twice (lambda (n) n)) 5)))
  (says ("in (map (twice (lambda (n) n)) '(1 2))"
         "   (twice (lambda (n) n)) is (-> Nothing Nothing) and has to be (-> (U 1 2) B)"
         "   no value fits here.  If nobody has written Nothing, it was not found out what a procedure takes: say it where it is made, with (ann ... (-> ...))")
    (let ((twice (ann (lambda (f) (lambda (x) (f (f x)))) (All (A) (-> (-> A A) (-> A A))))))
      (map (twice (lambda (n) n)) '(1 2))))
  ;; v is not talked about again, but what comes after it is
  (says ("in (ann 5 Nothing)"
         "   5 has to be Nothing"
         "   no value fits here.  If nobody has written Nothing, it was not found out what a procedure takes: say it where it is made, with (ann ... (-> ...))"
         "in (car 5)"
         "   5 has to be (Pairof Any Any)")
    (let ((v (ann 5 Nothing)))
      (string-length v)
      (car 5)))
  (says ("in (ann (car (list \"a\")) Integer)"
         "   (car (list \"a\")) is \"a\" and has to be Integer")
    (let ((x (ann (car (list "a")) Integer)))
      (+ x 1)))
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
         "   vector-length is (-> (v : Vector) (n : Natural where (= n (vector-length v)))) and has to be (-> String Any)"
         "   it takes Vector and may be given String")
    (let ((both (ann (lambda (f g x) (f x) (g x)) (All (A) (-> (-> A Any) (-> A Any) A Any)))))
      (both string-length vector-length "a")))
  (says ("in (twice (lambda (x) (vector x)) 1)"
         "   the type of this grows and grows: give it a name with define-type, and say it with ann or a type line")
    (let ((twice (ann (lambda (f x) (f (f x))) (All (A) (-> (-> A A) A A)))))
      (twice (lambda (x) (vector x)) 1)))
  ;; the same with vector itself, twice.  To find that out has once taken 100 seconds
  (says ("in (both vector vector 1)"
         "   the type of this grows and grows: give it a name with define-type, and say it with ann or a type line")
    (let ((both (ann (lambda (f g x) (f (g x))) (All (A) (-> (-> A A) (-> A A) A A)))))
      (both vector vector 1)))
  (says ("in (call/cc (lambda (k) (k 5)))"
         "   nobody has said what this can give, and so not what its continuation may be given: say it with (ann (call/cc ...) type)")
    (+ 1 (call/cc (lambda (k) (k 5)))))
  (says ("in (call/cc)"
         "   this takes 1 argument and gets 0")
    (call/cc)))

(test-group "names"
  (says ("in (list size)"
         "   I do not know size - it is no variable here"
         "   if it comes from a library, say what it takes and gives: (believe size (-> ...))")
    (list size))
  (says ("in (load \"tea.scm\")"
         "   I do not know load yet"
         "   say what it takes and gives: (believe load (-> ...))")
    (load "tea.scm"))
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
  (says ("in (let ((x 1) (x 2)) x)"
         "   the same name is bound here twice")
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
  (says ("in (cond (#f 1) (else => (lambda (x) x)))"
         "   only in a case can => come after else")
    (cond (#f 1) (else => (lambda (x) x))))
  (says ("in (guard (e (else => (lambda (x) x))) 1)"
         "   only in a case can => come after else")
    (guard (e (else => (lambda (x) x))) 1))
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
  (says ("in `(1 ,(+ 1 1))"
         "   the systems do not agree what unquote does in a template when it means something else here")
    (let ((unquote list)) `(1 ,(+ 1 1))))
  (says ("in `(1 `(2 unquote-splicing (3 ,(+ 1 1))))"
         "   if one template is in another one, the systems do not agree what ` and ,@ mean after a dot")
    `(1 `(2 . ,@(3 ,(+ 1 1)))))
  (says ("in `(1 (unquote 2 3))"
         "   (unquote 2 3) is not right: it takes one expression")
    (quasiquote (1 (unquote 2 3))))
  (says ("in `,@(list 1)"
         "   ,@ belongs into a list")
    (quasiquote (unquote-splicing (list 1))))
  (says ("in (+ 1 'a)"
         "   'a has to be Number")
    (list `(1 ,(+ 1 'a) ,@(list 2)) 5))
  ;; first all forms have to be written as it has to be, and only then the checker asks for types
  (says ("in (if)"
         "   this form is not written as it has to be.  It looks like this:"
         "     (if _ _) or (if _ _ _)"
         "f: in (let ((x)) x)"
         "   this form is not written as it has to be.  It looks like this:"
         "     (let ((name _) ...) _ _ ...) or (let name ((name _) ...) _ _ ...)")
    (let ((x (+ 1 'a))) (if) (+ 1 'b))
    (define (f) (let ((x)) x))
    (+ 1 'c))
  (says ("in ,5"
         "   unquote belongs into another form")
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
  (test-equal "the program is no list" '("in 5" "   I want a list of definitions and expressions")
    (lines (output-of (lambda () (check-forms 5))))))

(test-group "how many arguments, how many values"
  (says ("in (memq 1 5)"
         "   5 has to be (Listof A)")
    (apply + (if (pair? 1) '(5) (memq 1 5))))
  (says ("in (lambda (a b) (+ a b))"
         "   this has to take any number of arguments, and does not.  The type for it is (-> Integer * Any)")
    (map (ann (lambda (a b) (+ a b)) (-> Integer * Any)) '(1)))
  (says ("in (lambda (x) (values))"
         "   (values) is (Values) and has to be one value")
    (for-each (lambda (x) (values)) '(1 2))))

(test-group "a list of which nobody knows how long it is"
  (says ("most: in (apply max l)"
         "   l has to have at least 1 element here, and nobody knows whether it does"
         "   a test helps: (pair? l)")
    (: most (-> (Listof Integer) Integer))
    (define (most l) (apply max l)))
  (says ("f: in (apply (ann (lambda (a b . more) a) (-> Integer Integer Integer ...)) ...)"
         "   l has to have at least 2 elements here, and nobody knows whether it does"
         "   a test helps: (and (pair? l) (pair? (cdr l)))")
    (: f (-> (Listof Integer) Integer))
    (define (f l) (apply (ann (lambda (a b . more) a) (-> Integer Integer Integer * Integer)) l))))

;; What somebody has written comes first, then what the macros in it stand for, one after the other,
;; and then what is wrong.
(test-group "macros"
  (says ("in (m 5)"
         "   this stands for (syntax-error \"not so:\" 5)"
         "   not so: 5")
    (define-syntax m (syntax-rules () ((_ x) (syntax-error "not so:" x))))
    (m 5))
  (says ("in (add 1 \"2\")"
         "   this stands for (+ 1 \"2\")"
         "   \"2\" has to be Number")
    (define-syntax add (syntax-rules () ((_ a b) (+ a b))))
    (add 1 2)
    (add 1 "2"))
  (says ("in (add 2 \"3\")"
         "   this stands for (+ 2 \"3\")"
         "   \"3\" has to be Number")
    (define-syntax add (syntax-rules () ((_ a ...) (+ a ...))))
    (add 1 (add 2 "3") 4))
  (says ("in (first-of (list) 5)"
         "   this stands for (car x)"
         "   x is '() and has to be (Pairof Any Any)")
    (define-syntax first-of
      (syntax-rules () ((_ l other) (let ((x l)) (if (null? x) (car x) other)))))
    (first-of (list) 5))
  ;; what is wrong stands in the program, and no macro has to be named
  (says ("in (string-length x)"
         "   x is Any and has to be String")
    (define-syntax my-or
      (syntax-rules () ((_ e) e) ((_ e more ...) (let ((x e)) (if x x (my-or more ...))))))
    (ann (lambda (x) (my-or #f (string-length x) 5)) (-> Any Any)))
  (says ("five: in (car 5)"
         "   5 has to be (Pairof Any Any)")
    (define-syntax def (syntax-rules () ((_ name value) (define (name) value))))
    (def five (car 5)))
  (says ("f: in (def f)"
         "   this stands for (define (f n) \"a\")"
         "   \"a\" has to be Integer")
    (define-syntax def
      (syntax-rules () ((_ name) (begin (: name (-> Integer Integer)) (define (name n) "a")))))
    (def f))
  (says ("in (m 5)"
         "   no rule of this macro fits here.  It has rules for:"
         "     (m) (m a b)")
    (define-syntax m (syntax-rules () ((_) 1) ((_ a b) 2)))
    (m 5))
  (says ("in (define-syntax m (syntax-rules (x) (() 5)))"
         "   the rules of a macro look like this:"
         "     (syntax-rules (literal ...) ((_ pattern ...) template) ...)")
    (define-syntax m (syntax-rules (x) (() 5)))
    (m)
    (m 5)))

;; One test is missing in each of these, so there is one complaint.  What stands side by side cannot
;; rely on each other, but after a mistake the rest is looked at as if it was right.
(test-group "one mistake"
  (says ("in (car l)"
         "   l can be '() and has to be (Pairof Any Any)")
    (ann (lambda (l) (append (car l) (cdr l))) (-> (Listof (Listof Integer)) Any)))
  (says ("in (car l)"
         "   l can be '() and has to be (Pairof Any Any)")
    (ann (lambda (l) (list (car l) (cdr l))) (-> (Listof Integer) Any)))
  (says ("in (car l)"
         "   l can be '() and has to be (Pairof Any Any)")
    (ann (lambda (l) (eq? (car l) (cdr l))) (-> (Listof Integer) Any)))
  (says ("in (car l)"
         "   l can be '() and has to be (Pairof Any Any)")
    (ann (lambda (l) (let ((a (car l)) (b (cdr l))) (cons a b))) (-> (Listof Integer) Any)))
  (says ("in (car l)"
         "   l can be '() and has to be (Pairof Any Any)")
    (ann (lambda (l) (let-values (((a b) (values 1 (car l))) ((c) (cdr l))) (list a b c)))
         (-> (Listof Integer) Any)))
  (says ("in (car l)"
         "   l can be '() and has to be (Pairof Any Any)")
    (ann (lambda (l) `(,(car l) and ,(cdr l))) (-> (Listof Integer) Any)))
  ;; these are two.  That the first one never comes back is no reason to stop here
  (says ("in (car 5)"
         "   5 has to be (Pairof Any Any)"
         "in (car 6)"
         "   6 has to be (Pairof Any Any)")
    (list (raise (car 5)) (car 6))))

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
  (says ("in (car '#(1 #() (a . #(b)) #(quote c)))"
         "   '#(1 #() (a . #(b)) #(quote c)) is (Vectorof (U Integer (Vectorof Nothing) (Pairof 'a (Vectorof Symbol)) (Vectorof Symbol))) and has to be (Pairof Any Any)")
    (car '#(1 #() (a . #(b)) #(quote c))))
  ;; what is deep in the first element of the first element is cut too
  (let* ((deep (let next ((n 900) (x 'a)) (if (= n 0) x (next (- n 1) (list x)))))
         (shared (let next ((n 40) (x 'a)) (if (= n 0) x (next (- n 1) (vector x x))))))
    (define (short? x)
      (every? (lambda (line) (< (string-length line) 2000))
              (lines (output-of (lambda ()
                                  (check-forms (list (list 'symbol->string (list 'quote x)))))))))
    (test-equal "how long the lines are" #t (short? deep))
    (test-equal "and for a vector that is twice in a vector that is twice in a vector" #t
      (short? shared))))

(test-group "more than one can look at"
  (define (says-of name what forms)
    (test-equal name what (lines (output-of (lambda () (check-forms forms))))))
  (define (nested n make) (let next ((n n) (x 1)) (if (= n 0) x (next (- n 1) (make x)))))
  (define circle (list 1 2))
  (set-cdr! (cdr circle) circle)
  (says-of "a circle"
    '("in (1 2 1 2 1 2 1 2 1 2 1 2 1 2 1 2 1 2 1 2 1 2 1 2 1 2 1 2 1 2 ...)"
      "   this is a circle, or far too long")
    circle)
  (says-of "very deep"
    '("in ((begin (begin (begin (begin (begin (begin (begin (begin (begin ...))))))))))"
      "   in this there are too many lists in each other")
    (list (nested 2000 (lambda (x) (list 'begin x)))))
  (says-of "a large type"
    '("in (ann 5 (U 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 ...))"
      "   this type is too large")
    (list (list 'ann 5 (cons 'U (nested 2100 (lambda (l) (cons 1 l)))))))
  ;; There are 8 numbers for each of the five, and a hint would be one of the combinations.  Nobody looks at all
  ;; of them (#1566): that took more than 20 seconds in chibi.
  (says ("f: in (need (+ a b c d e))" "   I cannot see that (< 4 (+ a b c d e))")
    (define-type Size (n : Integer where (or (= n 1) (= n 4) (= n 7) (= n 10) (= n 13) (= n 16) (= n 19) (= n 22))))
    (: need (-> (n : Integer where (<= 5 n)) Integer)) (define (need n) n)
    (: f (-> (a : Size) (b : Size) (c : Size) (d : Size) (e : Size) Integer))
    (define (f a b c d e) (need (+ a b c d e))))
  ;; Each question about types has steps, and they are counted.  A program that takes too long takes
  ;; long to test.  So here each step is as good as many.  (By the standard one must not assign a name
  ;; that is imported.  All of our systems do it.)
  (let ((right steps-so-far) (steps 0))
    (set! steps-so-far (lambda () (set! steps (+ steps 25000)) steps))
    (says ("in (+ 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1)"
           "   this takes too long: type lines for the procedures that it uses will help, or ann around a lambda"
           "in (car 5)"                 ; and the look goes on with what comes after it
           "   5 has to be (Pairof Any Any)")
      (+ 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1)
      (+ 1 1)
      (car 5))
    ;; there is a limit for all forms together, and each program begins at 0
    (says ("in (+ 5 1)"
           "   what stands before this has taken too long, so nobody looks at the rest:"
           "   type lines for the procedures that it uses will help")
      (+ 1 1) (+ 2 1) (+ 3 1) (+ 4 1) (+ 5 1) (+ 6 1) (+ 7 1) (+ 8 1))
    (says () (+ 1 1) (+ 2 1) (+ 3 1))
    (set! steps-so-far right)))

;; A mistake in the checker itself is a complaint too, and never a yes.  So here is one: from now on
;; it stumbles where it wants to know what a list is.
(test-group "a mistake inside"
  (define (answer form)
    (let ((answer 'none)) (output-of (lambda () (set! answer (check-forms (list form))))) answer))
  (test-equal "before" #t (answer '(ann '() (Listof Eof))))
  (define-name! 'Listof)
  (test-equal "after" #f (answer '(ann '() (Listof Port))))
  (let ((said (lines (output-of (lambda () (check-forms '((ann '() (Listof Port)))))))))
    (test-equal "where" "in '()" (car said))
    (test-equal "what" "   this is a mistake of the checker, not of the program:"
      (substring (cadr said) 0 56)))
  (test-equal "the next form is looked at" 2
    (let ((said (output-of (lambda () (check-forms '((ann '() (Listof Port)) (+ 1 "a")))))))
      (length (filter (lambda (line) (string=? "in " (substring line 0 3))) (lines said))))))
(test-end)
