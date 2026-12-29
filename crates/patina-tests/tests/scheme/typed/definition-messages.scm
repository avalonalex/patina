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
         "   this has to take 1 argument, and does not.  The type for it is (-> Integer String)")
    (: f (-> Integer String))
    (define (f x y) "a"))
  ;; and so it is if there are definitions in it.  Only `x` would not say where this is
  (says ("f: in (define (f x) (define y 1) x)"
         "   x is Integer and has to be String")
    (: f (-> Integer String))
    (define (f x) (define y 1) x))
  ;; which procedure it is says nothing here
  (says ("in (+ 1 (later))"
         "   (later) is a procedure and has to be Number")
    (: later (-> (-> Integer)))
    (define (later) (lambda () 5))
    (+ 1 (later)))
  (says ("f: in (define (f) 1)"
         "   this is a procedure, and its type line says Integer"
         "   say there what it takes and gives: (: f (-> ... Integer))")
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

(test-group "the type that everybody tries first"
  (says () (: fact (-> Natural Natural)) (define (fact n) (if (= n 0) 1 (* n (fact (- n 1))))))
  (says ("fact: in (fact (- n 1))"
         "   (- n 1) is Integer and has to be Natural"
         "   it is not so if (= n 0)")
    (: fact (-> Natural Natural))
    (define (fact n) (if (= n 1) 1 (* n (fact (- n 1)))))))

(test-group "nothing gets lost"
  (says ("in (+ 1 'a)"
         "   'a has to be Number"
         "f: in (+ 1 'b)"
         "   'b has to be Number"
         "in (+ 1 'd)"
         "   'd has to be Number")
    (+ 1 'a)
    (define (f) (define (g) (+ 1 'b)) (g))
    (f)
    (+ 1 'd))
  ;; before that, each definition has to be written as it has to be
  (says ("f: in (if)"
         "   this form is not written as it has to be.  It looks like this:"
         "     (if _ _) or (if _ _ _)"
         "in (g if)"
         "   if is a word of the language, and not a value")
    (+ 1 'a)
    (define (f) (define (g) (+ 1 'b) (if) (+ 1 'c)) (g))
    (define (g x) (f))
    (g if)
    (+ 1 'd)))

(test-group "one mistake is one complaint"
  (says ("x: in (car 5)"
         "   5 has to be (Pairof Any Any)")
    (define x (car 5))
    (define y (+ x 1))
    (string-length x)
    (string-length y))
  (says ("f: in (car 5)"
         "   5 has to be (Pairof Any Any)"
         "   this is what it does for (f 1)")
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
         "   (define n (size)) can get here, and then name has no value yet")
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
         "   if the lambda around this is for later, define it for itself, with a type line, and put its name here")
    (define commands (list (cons "help" (lambda () (length commands))))))
  (says ("help: in (length commands)"
         "   (define commands (list (cons \"help\" help))) can get here, and then commands has no value yet"
         "   help needs a type line: then this is looked at later, when it can be called")
    (define (help) (length commands))
    (define commands (list (cons "help" help))))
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
         "   no value fits here.  If nobody has written Nothing, it was not found out what a procedure takes: say it where it is made, with (ann ... (-> ...))"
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
         "   x has a type line and no definition here")
    (: x Integer))
  (says ("in (define-type (List A) (Listof A))"
         "   this word has a meaning in types already, and cannot be a name: List")
    (define-type (List A) (Listof A)))
  (says ("in (define-record-type U (make-u) u?)"
         "   this word has a meaning in types already, and cannot be a name: U")
    (define-record-type U (make-u) u?))
  (says ("in (: size Integer)"          ; there is no value with this name
         "   size has a type line and no definition here")
    (: size Integer)
    (define-type size Integer))
  (says ("f: in (: x Integer)"
         "   x has a type line and no definition here"
         "   a parameter gets its type in the type line of the procedure, and a variable of a let with ann: (let ((x (ann ... type))) ...)")
    (: f (-> Integer String))
    (define (f x) (: x Integer) (define y 1) "a"))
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
    (define (f) (let ((g (lambda (x) (+ x 1)))) 1)))
  ;; the first thing to do.  Of the rest nobody knows whether it is a mistake
  (says ("f: in (+ x 1)"
         "   x is Any and has to be Number"
         "   nobody has said what x is: f needs a type line, such as (: f (-> ...))")
    (define (f x y) (vector-ref '#(1) "a") (+ x 1) (string-length y)))
  (says ("f: in (define (f) 5)"
         "   this is a procedure, and its type line says Void"
         "   say there what it takes and gives: (: f (-> ... Void))")
    (: f Void)
    (define (f) 5))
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
    (: halve! (-> (v : (Vectorof Real) where (< 0 (vector-length v))) Any))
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
  (says ("f: in (define x 5)"
         "   5 has to be String")
    (define (f) (: x String) (define x 5) x))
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
         "   in a body the definitions come first: put this and what comes after it into (let () ...)")
    (define (f) (define x 1) (display x) (define y 1) y))
  (says ("f: in (define-type A Integer)"
         "   this stands at the top of a program, and not in a body")
    (define (f) (define-type A Integer) 5))
  (says ("in (define x 1)"
         "   definitions and type lines stand at the start of a body, or at the top of a program")
    (when #t (define x 1) x))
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
  ;; the first A is right, and it is the same symbol
  (says ("in (define-type Names (Listof A))"
         "   there is no type with this name (for any type, write (All (A) (-> ...)) or (define-type (name A) ...)): A")
    (define-type (Chain A) (U '() (Pairof A (Chain A))))
    (define-type Names (Listof A)))
  (says ("in (: make-names (-> List names))"
         "   a list of any length is a (Listof A), and one with two elements is a (List A B), but this is no type by itself: List")
    (define-type Two (List Integer Integer))
    (: make-names (-> List names))
    (define-record-type names (make-names l) names? (l names-l)))
  (says ("in (define-record-type p (make-p test) p? (test p-test))"
         "   this type stands in a test of its own")
    (: make-p (-> (-> Any Boolean : p) p))
    (define-record-type p (make-p test) p? (test p-test))))

(test-group "two types with one name"
  (says ("f: in (lambda (y) x)"
         "   x is A and has to be A"
         "   two types have this name: there are two definitions or two (All (A) ...), or one that means another type at each call")
    (: f (All (A) (-> A A)))
    (define (f x) ((ann (lambda (y) x) (All (A) (-> A A))) x))))

(test-group "record types"
  (says ("in (define-record-type point (make-point x y) point? (x point-x) ...)"
         "   make-point needs a type line like this, with the types of (x y) in the place of Any:"
         "   (: make-point (-> Any Any point))")
    (define-record-type point (make-point x y) point? (x point-x) (y point-y)))
  (says ("in (: make-point (-> Integer Integer))"
         "   the last type has to be that of the record itself:"
         "   (: make-point (-> Integer point))")
    (: make-point (-> Integer Integer))
    (define-record-type point (make-point x) point? (x point-x)))
  (says ("in (: make-point (List Integer point))"
         "   make-point needs a type line like this, with the types of (x) in the place of Any:"
         "   (: make-point (-> Any point))")
    (: make-point (List Integer point))
    (define-record-type point (make-point x) point? (x point-x)))
  (says ("in (: make-point (All (A)))"
         "   make-point needs a type line like this, with the types of (x) in the place of Any:"
         "   (: make-point (-> Any point))")
    (: make-point (All (A)))
    (define-record-type point (make-point x) point? (x point-x)))
  (says ("in (: make-point (All A (-> A (point . A))))"
         "   make-point needs a type line like this, with the types of (x) in the place of Any:"
         "   (: make-point (-> Any point))")
    (: make-point (All A (-> A (point . A))))
    (define-record-type point (make-point x) point? (x point-x)))
  (says ("in (: make-point ())"
         "   make-point needs a type line like this, with the types of (x) in the place of Any:"
         "   (: make-point (-> Any point))")
    (: make-point ())
    (define-record-type point (make-point x) point? (x point-x)))
  (says ("in (: make-point (-> Integer point))"
         "   make-point gets 2 values and this has types for 1 of them.  It has to look like this:"
         "   (: make-point (-> Any Any point))")
    (: make-point (-> Integer point))
    (define-record-type point (make-point x y) point? (x point-x) (y point-y)))
  (says ("in (: make-point (-> Integer Integer point))"
         "   make-point gets 1 value and this has types for 2 of them.  It has to look like this:"
         "   (: make-point (-> Any point))")
    (: make-point (-> Integer Integer point))
    (define-record-type point (make-point x) point? (x point-x)))
  (says ("in (: make-point (-> Integer point))"
         "   the last type has to be that of the record itself:"
         "   (: make-point (-> Integer <point>))")
    (: make-point (-> Integer point))
    (define-record-type <point> (make-point x) point? (x point-x)))
  (says ("in (: make-box (-> A Integer (Box A)))"
         "   to say this for all types (A) write:"
         "   (: make-box (All (A) (-> A Integer (Box A))))")
    (: make-box (-> A Integer (Box A)))
    (define-record-type Box (make-box it n) box? (it box-it) (n box-n)))
  (says ("in (: make-box (All (A) (-> A Box)))"
         "   the last type has to be that of the record itself:"
         "   (: make-box (All (A) (-> A (Box A))))")
    (: make-box (All (A) (-> A Box)))
    (define-record-type Box (make-box it) box? (it box-it)))
  (says ("in (: make-box (-> A (Box . A)))"
         "   the last type has to be that of the record itself:"
         "   (: make-box (-> A Box))")
    (: make-box (-> A (Box . A)))
    (define-record-type Box (make-box v) box? (v box-v)))
  (says ("in (: make-box (-> Integer (Box 5)))"
         "   the last type has to be that of the record itself:"
         "   (: make-box (-> Integer Box))")
    (: make-box (-> Integer (Box 5)))
    (define-record-type Box (make-box v) box? (v box-v)))
  (says ("in (: make-box (-> Integer (Box Integer)))"
         "   the last type has to be that of the record itself:"
         "   (: make-box (-> Integer Box))")
    (: make-box (-> Integer (Box Integer)))
    (define-record-type Box (make-box it) box? (it box-it)))
  (says ("in (: make-box (-> A (Listof A)))"
         "   the last type has to be that of the record itself:"
         "   (: make-box (-> A Box))")
    (: make-box (-> A (Listof A)))
    (define-record-type Box (make-box it) box? (it box-it)))
  (says ("in (: make-two (-> A Integer (Two A Integer)))"
         "   the last type has to be that of the record itself:"
         "   (: make-two (-> A Integer Two))")
    (: make-two (-> A Integer (Two A Integer)))
    (define-record-type Two (make-two x y) two? (x two-x) (y two-y)))
  (says ("in (: make-pont (-> Integer point))"
         "   make-pont has a type line and no definition here")
    (: make-pont (-> Integer point))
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
         "   this has its type already, from the type line of make-point"
         "   take this line away")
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
  (says ("make-point: in (define-record-type point (make-point x) point? (x point-x))"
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
  ;; nobody can write into this one, so a test is enough, and no name is needed
  (says ("f: in (+ 1 (cell-v c))"
         "   (cell-v c) can be #f and has to be Number")
    (: make-cell (-> (U Integer #f) cell))
    (define-record-type cell (make-cell v) cell? (v cell-v))
    (: f (-> cell Integer))
    (define (f c) (+ 1 (cell-v c))))
  ;; but who knows whether this is the same cell each time?
  (says ("in (+ 1 (cell-v (f)))"
         "   (cell-v (f)) can be #f and has to be Number"
         "   each reading can give another value: give this one a name with let, and test that")
    (: make-cell (-> (U Integer #f) cell))
    (define-record-type cell (make-cell v) cell? (v cell-v))
    (: f (-> cell))
    (define (f) (make-cell 1))
    (if (cell-v (f)) (+ 1 (cell-v (f))) 0))
  (says ("in (+ 1 (cell-v (make-cell 1)))"
         "   (cell-v (make-cell 1)) is Any and has to be Number"
         "   the type line of make-cell says Any for this field: say there what it holds")
    (: make-cell (-> Any cell))
    (define-record-type cell (make-cell v) cell? (v cell-v))
    (+ 1 (cell-v (make-cell 1))))
  ;; but not if a test has found out what it is, or if it says A
  (says ("f: in (+ 1 (cell-v c))"
         "   (cell-v c) is String and has to be Number")
    (: make-cell (-> Any cell))
    (define-record-type cell (make-cell v) cell? (v cell-v))
    (: f (-> cell Integer))
    (define (f c) (if (string? (cell-v c)) (+ 1 (cell-v c)) 0)))
  (says ("f: in (+ 1 (cell-v c))"
         "   (cell-v c) is Any and has to be Number")
    (: make-cell (All (A) (-> A (cell A))))
    (define-record-type cell (make-cell v) cell? (v cell-v))
    (: f (-> Any Integer))
    (define (f c) (if (cell? c) (+ 1 (cell-v c)) 0)))
  ;; what can be written into has to be the same, and not only good enough for reading
  (says ("in (add! c)"
         "   c is (Cell Integer) and has to be (Cell Real)"
         "   who gets it can write into it, so its type line has to say what it may hold: (: c (Cell Real))")
    (: make-cell (All (A) (-> A (Cell A))))
    (define-record-type Cell (make-cell v) cell? (v cell-v set-cell-v!))
    (: add! (-> (Cell Real) Void))
    (define (add! c) (set-cell-v! c 1/2))
    (: c (Cell Integer))
    (define c (make-cell 1))
    (add! c))
  (says ("in (push! s 1)"
         "   s is (stack Nothing) and has to be (stack 1)"
         "   who gets it can write into it, so its type line has to say what it may hold: (: s (stack Integer))")
    (: make-stack (All (A) (-> (Listof A) (stack A))))
    (define-record-type stack (make-stack items) stack? (items stack-items set-stack-items!))
    (: push! (All (A) (-> (stack A) A Void)))
    (define (push! s x) (set-stack-items! s (cons x (stack-items s))))
    (define s (make-stack '()))
    (push! s 1))
  (says ("again!: in (add! c)"
         "   c is (Cell 1) and has to be (Cell Real)"
         "   who gets it can write into it, so say what it may hold, in the type line that it comes from or where it is made: (ann ... (Cell Real))")
    (: make-cell (All (A) (-> A (Cell A))))
    (define-record-type Cell (make-cell v) cell? (v cell-v set-cell-v!))
    (: add! (-> (Cell Real) Void))
    (define (add! c) (set-cell-v! c 1/2))
    (: again! (-> (Cell 1) Void))
    (define (again! c) (add! c)))
  ;; this one would not even do for reading
  (says ("again!: in (add! c)"
         "   c is (Two 1 String) and has to be (Two Real Symbol)")
    (: make-two (All (A B) (-> A B (Two A B))))
    (define-record-type Two (make-two x y) two? (x two-x set-two-x!) (y two-y))
    (: add! (-> (Two Real Symbol) Void))
    (define (add! c) (set-two-x! c 1/2))
    (: again! (-> (Two 1 String) Void))
    (define (again! c) (add! c)))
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

(test-group "one mistake, and one complaint"
  (says ("x: in (: x Foo)" "   there is no type with this name: Foo")
    (: x Foo) (define x 1) (set! x 2))
  ;; what was counted for a look that has ended in the middle does not count for the rest
  (says ("g: in (string-length 5)" "   5 has to be String")
    (: run (case-> (-> (-> Integer Any) Any) (-> (-> String Any) Any) (-> (-> Symbol Any) Any)))
    (define (run f) #f)
    (define-syntax many
      (syntax-rules ()
        ((_ e) (begin (many e e) (many e e) (many e e) (many e e) (many e e) (many e e)))
        ((_ e f) (begin (many e f e) (many e f e) (many e f e) (many e f e) (many e f e) (many e f e)))
        ((_ e f g) (begin e f g e f g e f g e f g e f g e f g))))
    (: g (-> Integer))
    (define (g)
      (let ((x 1))
        (run (lambda (q) (string-length 5) (set! x "s")))
        (many (string-append "a" "b"))
        5))))

;; Many procedures without type lines, and each calls the next one.  Then the looks at them are
;; inside one another, and this has to end somewhere.  A type line ends it too.
(test-group "long programs"
  (define (name n) (string->symbol (string-append "f" (number->string n))))
  (define (chain n)                     ; (define (f1) (f2)) (define (f2) (f3)) ... (f1)
    (let next ((n n) (forms (list (list 'define (list (name (+ n 1))) 1) '(f1))))
      (if (= n 0) forms
          (next (- n 1) (cons (list 'define (list (name n)) (list (name (+ n 1)))) forms)))))
  (define (types n)
    (let next ((n n) (forms '()))
      (if (= n 0) forms (next (- n 1) (cons (list 'define-type (name n) 'Integer) forms)))))
  (define (said forms) (lines (output-of (lambda () (check-forms forms)))))
  (test-equal "250" '() (said (chain 250)))
  (test-equal "400"
    '("f301: in (f301)"
      "   this takes too long: type lines for the procedures that it uses will help, or ann around a lambda")
    (said (chain 400)))
  (test-equal "400, and one type line" '() (said (cons '(: f200 (-> Integer)) (chain 400))))
  (test-equal "200 types" '() (said (types 200)))
  (test-equal "1001 types"
    '("in ((define-type f1 Integer) (define-type f2 Integer) (define-type ...) ...)"
      "   one program can have up to 1000 types")
    (said (types 1001))))
(test-end)
