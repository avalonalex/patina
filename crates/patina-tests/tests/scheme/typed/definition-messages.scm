;; What the checker of `(patina typed)` says about definitions, bodies and records (#1306).
;; (says (line ...) form ...) compares all that is said about this program, line by line.
(import (scheme base) (scheme write) (srfi 64) (patina typed check))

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

(test-begin "typed-definition-messages")

(test-group "where it is"
  (says ("f: in (+ 1 \"a\")"
         "   \"a\" has to be Number")
    (define (f) (+ 1 "a")))
  (says ("x: in (+ 1 \"a\")"
         "   \"a\" has to be Number")
    (define x (list (+ 1 "a"))))
  (says ("q: in (floor/ 7 \"2\")"
         "   \"2\" has to be Integer")
    (define-values (q r) (floor/ 7 "2")))
  (says ("in (+ 1 \"a\")"
         "   \"a\" has to be Number")
    (define x 5)
    (+ 1 "a"))
  (says ("f: in (+ 1 \"a\")"            ; f has it, and not g
         "   \"a\" has to be Number")
    (define (f) (define (g) (+ 1 "a")) (g)))
  ;; a definition is shown as it is written, also where it stands for a lambda
  (says ("f: in (define (f x) x)"
         "   x is Integer and has to be String")
    (: f (-> Integer String))
    (define (f x) x))
  (says ("f: in (define (f x y) \"a\")"
         "   this will be given 1 argument, and does not take that many: it has to be (-> Integer String)")
    (: f (-> Integer String))
    (define (f x y) "a"))
  (says ("f: in (define (f) 1)"
         "   f is (-> 1) and has to be Integer")
    (: f Integer)
    (define (f) 1))
  (says ("q: in (define-values (q r) (floor/ 7 2))"
         "   q is Integer and has to be String")
    (: q String)
    (define-values (q r) (floor/ 7 2)))
  (says ("x: in (define x \"a\")"
         "   \"a\" has to be Integer")
    (: x Integer)
    (define x "a"))
  ;; in the order of the program, although h is looked at when it is called
  (says ("h: in (g 1)"
         "   1 has to be String"
         "g: in (car s)"
         "   s is String and has to be (Pairof Any Any)"
         "in (+ \"a\" 1)"
         "   \"a\" has to be Number")
    (define (h) (g 1))
    (: g (-> String Integer))
    (define (g s) (car s))
    (+ "a" 1)
    (h)))

(test-group "nothing gets lost"
  ;; a form that makes no sense ends the look at this definition, and not at the others
  (says ("in (+ 1 'a)"
         "   'a has to be Number"
         "f: in (+ 1 'b)"
         "   'b has to be Number"
         "f: in (if)"
         "   this form is not written as it has to be.  It looks like this:"
         "     (if _ _) or (if _ _ _)"
         "in (+ 1 'd)"
         "   'd has to be Number")
    (+ 1 'a)
    (define (f) (define (g) (+ 1 'b) (if) (+ 1 'c)) (g))
    (f)
    (+ 1 'd))
  (says ("in (+ 1 'a)"
         "   'a has to be Number"
         "f: in (+ 1 'b)"
         "   'b has to be Number"
         "f: in (if)"
         "   this form is not written as it has to be.  It looks like this:"
         "     (if _ _) or (if _ _ _)"
         "in (+ 1 'd)"
         "   'd has to be Number")
    (+ 1 'a)
    (define (f) (+ 1 'b) (if) (+ 1 'c))
    (f)
    (+ 1 'd)))

(test-group "one mistake is one complaint"
  (says ("x: in (car 5)"
         "   5 has to be (Pairof Any Any)")
    (define x (car 5))
    (define y (+ x 1))
    (string-length x)
    (string-length y))
  (says ("f: in (car 5)"
         "   5 has to be (Pairof Any Any)")
    (define (f x) (car 5))
    (+ (f 1) 1)
    (string-length (f 2)))
  (says ("x: in (: x Intger)"
         "   there is no type with this name: Intger")
    (: x Intger)
    (define x 5)
    (string-length x))
  (says ("in (5)"                       ; so nobody gets to the body
         "   what is called here is 5 and has to be a procedure")
    (define p (make-parameter 0))
    (parameterize ((p (5))) (define x (car 6)) (begin x)))
  ;; with a type line one can go on
  (says ("f: in (car 5)"
         "   5 has to be (Pairof Any Any)"
         "in (string-length (f 2))"
         "   (f 2) is Integer and has to be String")
    (: f (-> Any Integer))
    (define (f x) (car 5))
    (+ (f 1) 1)
    (string-length (f 2))))

(test-group "too early"
  (says ("n: in (size)"
         "   size has no value yet when (define n (size)) runs")
    (define n (size))
    (define (size) 5))
  (says ("size: in (string-length name)"
         "   name has no value yet when (define n (size)) runs, and that can get here")
    (: size (-> Integer))
    (define (size) (string-length name))
    (define n (size))
    (define name "abc"))
  ;; the lambda has nothing to do with it
  (says ("l: in (list n (lambda () 5))"
         "   n has no value yet when (define l (list n (lambda () 5))) runs")
    (define l (list n (lambda () 5)))
    (define n 1))
  (says ("commands: in (length commands)"
         "   commands has no value yet when (define commands (list (cons \"help\" (lambda () (length commands))))) runs"
         "   if this is for later, define it as a procedure, with a type line")
    (define commands (list (cons "help" (lambda () (length commands))))))
  (says ("help: in (length commands)"
         "   commands has no value yet when (define commands (list (cons \"help\" help))) runs, and that can get here"
         "   with a type line for help this is looked at later, when it can be called")
    (define (help) (length commands))
    (define commands (list (cons "help" help))))
  (says ("f: in (f 0)"
         "   f can call itself, so it needs a type line")
    (define (f n) (if (eqv? n 0) 0 (f 0))))
  (says ("f: in (cdr '(1))"
         "   the systems do not agree what cdr is here, because it is defined further down: give that another name")
    (define (f) (cdr '(1)))
    (define (cdr x) 5))
  (says ("in (exit)"
         "   what comes after this is never reached")
    (exit)
    (car 5))
  ;; after a mistake, what is known may be wrong, and nobody hears more of it
  (says ("v: in (define v (ann 5 Nothing))"
         "   5 has to be Nothing"
         "   no value fits here, so somewhere it was not found out what a procedure takes: say it where it is made, with (ann ... (-> ...))"
         "in (car 5)"
         "   5 has to be (Pairof Any Any)")
    (define v (ann 5 Nothing))
    (define w v)
    (string-length w)
    (car 5))
  (says ("x: in (define x (car (list \"a\")))"
         "   (car (list \"a\")) is \"a\" and has to be Integer")
    (: x Integer)
    (define x (car (list "a")))
    (+ x 1))
  (says ("make-point: in (: make-point (-> Integer point))"
         "   there is no type with this name: Integer"
         "in (car 5)"
         "   5 has to be (Pairof Any Any)")
    (: make-point (-> Integer point))
    (define-record-type point (make-point x) point? (x Integer))
    (make-point 1)
    (car 5)))

(test-group "names"
  (says ("in (define x 2)"
         "   x is defined twice")
    (define x 1)
    (define x 2))
  (says ("in (define-type T Integer)"
         "   T is defined twice")
    (define-type (T A) (Listof A))
    (define-type T Integer))
  (says ("in (define cond 1)"
         "   cond is a word of the language, and cannot be defined")
    (define cond 1))
  (says ("in (: x Integer)"
         "   x has a type line already")
    (: x Integer)
    (: x Integer)
    (define x 1))
  (says ("in (: x Integer)"
         "   x has a type line and no definition")
    (: x Integer))
  (says ("f: in (define (f x x) x)"
         "   the same name is bound here twice")
    (define (f x x) x)))

(test-group "what has no type line"
  (says ("f: in (+ x 1)"
         "   x is Any and has to be Number"
         "   nobody has said what x is: f needs a type line, such as (: f (-> ...))")
    (define (f x) (+ x 1)))
  (says ("f: in (+ x 1)"
         "   x is Any and has to be Number"
         "   nobody has said what x is: f needs a type line, such as (: f (-> ...))")
    (define f (case-lambda (() 1) ((x) (+ x 1)))))
  (says ("f: in (+ x 1)"
         "   x is Any and has to be Number"
         "   nobody has said what x is: say what the procedure takes and gives, with (ann (lambda ...) (-> ...))")
    (define (f) (let ((g (lambda (x) (+ x 1)))) (g 1))))
  (says ("count: in (define count 0)"
         "   count is assigned somewhere, and so it needs a type line here: (: count ...)")
    (define count 0)
    (define (tick!) (set! count (+ count 1))))
  (says ("in (vector-set! v 0 \"Tom\")"
         "   \"Tom\" has to be Boolean"
         "   if it is to hold this too, say so with a type line: (: v (Vectorof ...))")
    (define v (make-vector 2 #f))
    (vector-set! v 0 "Tom"))
  ;; with a type line or without one, this is where it can be said
  (says ("in (halve! v)"
         "   v is (Vectorof Integer) and has to be (Vectorof Real)"
         "   who gets it can write into it, so its type line has to say what it may hold: (: v (Vectorof Real))")
    (: halve! (-> (Vectorof Real) Any))
    (define (halve! v) (vector-set! v 0 1/2))
    (define v (vector 1 2))
    (halve! v)))

(test-group "bodies"
  (says ("f: in (define (f) (define x 1))"
         "   a body ends with an expression")
    (define (f) (define x 1)))
  (says ("in (let () (begin))"
         "   a body ends with an expression")
    (let () (begin)))
  (says ("f: in (: x Intger)"
         "   there is no type with this name: Intger")
    (define (f) (: x Intger) (define x 5) x))
  ;; what is called first comes first
  (says ("f: in (cdr 6)"
         "   6 has to be (Pairof Any Any)"
         "f: in (car 5)"
         "   5 has to be (Pairof Any Any)")
    (define (f)
      (: g (-> Any)) (define (g) (car 5))
      (: h (-> Any)) (define (h) (cdr 6))
      (list (h) (g))))
  (says ("f: in (car 5)"
         "   5 has to be (Pairof Any Any)"
         "f: in (cdr 6)"
         "   6 has to be (Pairof Any Any)"
         "f: in (5)"
         "   what is called here is 5 and has to be a procedure")
    (define (f) (define (g) (car 5) (cdr 6) (5)) (g)))
  (says ("f: in (define y 1)"
         "   in a body the definitions come first")
    (define (f) (define x 1) (display x) (define y 1) y))
  (says ("f: in (define-type A Integer)"
         "   this stands at the top of a program, and not in a body")
    (define (f) (define-type A Integer) 5))
  (says ("in (define x 1)"
         "   definitions and type lines stand at the start of a body, or at the top of a program")
    (when #t (define x 1) x))
  (says ("f: in (define (g) 1)"
         "   this stands for a lambda, and lambda is something else here")
    (define (f lambda) (define (g) 1) (g)))
  (says ("in (define)"
         "   this form is not written as it has to be.  It looks like this:"
         "     (define name _) or (define (name . formals) _ _ ...)")
    (define))
  (says ("in (begin . 5)"
         "   this form is not written as it has to be.  It looks like this:"
         "     (begin _ _ ...)")
    (begin . 5))
  (says ("l: in (list 1 . 2)"
         "   a call is a list, and this ends with a dot and something else")
    (define l (list 1 . 2))))

(test-group "types"
  (says ("in (define-type A (U A Integer))"
         "   this type is defined by nothing but itself")
    (define-type A (U A Integer)))
  (says ("in (define-type A (Listof Foo))"
         "   there is no type with this name: Foo")
    (define-type A (Listof Foo))
    (: x A)
    (define x '()))
  (says ("in (: make-point (-> Foo point))"
         "   there is no type with this name: Foo")
    (: make-point (-> Foo point))
    (define-record-type point (make-point x) point? (x point-x)))
  (says ("in (define-record-type p (make-p test) p? (test p-test))"
         "   this type stands in a test of its own")
    (: make-p (-> (-> Any Boolean : p) p))
    (define-record-type p (make-p test) p? (test p-test))))

(test-group "record types"
  (says ("in (define-record-type point (make-point x y) point? (x point-x) ...)"
         "   the type line of the maker says what is in the fields, and has to look like this:"
         "   (: make-point (-> Any Any point))")
    (define-record-type point (make-point x y) point? (x point-x) (y point-y)))
  (says ("in (: make-point (-> Integer Integer))"
         "   the type line of the maker says what is in the fields, and has to look like this:"
         "   (: make-point (-> Any point))")
    (: make-point (-> Integer Integer))
    (define-record-type point (make-point x) point? (x point-x)))
  (says ("in (: make-point (List Integer point))"
         "   the type line of the maker says what is in the fields, and has to look like this:"
         "   (: make-point (-> Any point))")
    (: make-point (List Integer point))
    (define-record-type point (make-point x) point? (x point-x)))
  (says ("in (: make-point (All (A)))"
         "   the type line of the maker says what is in the fields, and has to look like this:"
         "   (: make-point (-> Any point))")
    (: make-point (All (A)))
    (define-record-type point (make-point x) point? (x point-x)))
  (says ("in (: make-point (All A (-> A (point . A))))"
         "   the type line of the maker says what is in the fields, and has to look like this:"
         "   (: make-point (-> Any point))")
    (: make-point (All A (-> A (point . A))))
    (define-record-type point (make-point x) point? (x point-x)))
  (says ("in (define-record-type point (make-point x) point? (x point-x) (...))"
         "   nobody knows what is in the field y at first: give it to make-point too")
    (: make-point (-> Integer point))
    (define-record-type point (make-point x) point? (x point-x) (y point-y set-point-y!)))
  (says ("in (define-record-type point (make-point x y) point? (x point-x))"
         "   y is no field, and make-point gets it")
    (: make-point (-> Integer Integer point))
    (define-record-type point (make-point x y) point? (x point-x)))
  (says ("in (: point-x (-> point Integer))"
         "   this has its type already, from the type line of make-point")
    (: make-point (-> Integer point))
    (: point-x (-> point Integer))
    (define-record-type point (make-point x) point? (x point-x)))
  (says ("in (define-record-type point (make-point x) point? (x point-x set-x! ...))"
         "   (x point-x set-x! more) is no field: that has a name, a reader and perhaps a modifier")
    (: make-point (-> Integer point))
    (define-record-type point (make-point x) point? (x point-x set-x! more)))
  ;; how many arguments its procedures take
  (says ("in (make-unit 5)"
         "   by its type this takes 0 arguments and gets 1")
    (define-record-type unit (make-unit) unit?)
    (make-unit 5))
  (says ("in (unit? 5 6)"
         "   by its type this takes 1 argument and gets 2")
    (define-record-type unit (make-unit) unit?)
    (unit? 5 6))
  (says ("in (set-point-x! (make-point 1) 2 3)"
         "   by its type this takes 2 arguments and gets 3")
    (: make-point (-> Integer point))
    (define-record-type point (make-point x) point? (x point-x set-point-x!))
    (set-point-x! (make-point 1) 2 3))
  (says ("in (set! point-x car)"
         "   point-x belongs to a record type, and cannot be assigned")
    (: make-point (-> Integer point))
    (define-record-type point (make-point x) point? (x point-x))
    (set! point-x car))
  (says ("f: in (+ 1 (cell-v c))"
         "   (cell-v c) can be #f and has to be Number"
         "   each reading can give another value: give this one a name with let, and test that")
    (: make-cell (-> (U Integer #f) cell))
    (define-record-type cell (make-cell v) cell? (v cell-v set-cell-v!))
    (: f (-> cell Integer))
    (define (f c) (if (cell-v c) (+ 1 (cell-v c)) 0)))
  (says ("fill!: in (set-box-value! b 1)"
         "   b is Box and has to be (Box 1)"
         "   nobody has said what this Box was made for, so nothing can be written into it")
    (: make-box (All (A) (-> A (Box A))))
    (define-record-type Box (make-box value) box? (value box-value set-box-value!))
    (: fill! (-> Box Void))
    (define (fill! b) (set-box-value! b 1)))
  (says ("in (a-it (make-b))"
         "   (make-b) is b and has to be a")
    (: make-a (-> Integer a))
    (define-record-type a (make-a it) a? (it a-it))
    (define-record-type b (make-b) b?)
    (a-it (make-b))))
(test-end)
