; Small programs, each about one meeting of names, with the answer that the plan's rules ask for (#1620).
; compare.py adds the imports of a program and runs it with `compare.py SYSTEMS small`. ERR is an error of any kind.
; A line `;; chez: ...`, or with another system's name, says what that system answers where it answers otherwise. Where a comment follows,
; it says why, or which rule the program is about.
; "Fascicle n" names a section of the draft whose example the program follows, in other words. "A" is its appendix.

; ======== With `syntax-rules` alone: names that a macro brings

;;; an introduced variable does not catch the program's
;; want: (1 2)
(define-syntax pair-up (syntax-rules () ((_ a b) (let ((t a)) (list t b)))))
(write (let ((t 2)) (pair-up 1 t)))

;;; an introduced reference is not caught by the use's binding
;; want: 1
(define x 1)
(define-syntax outer-x (syntax-rules () ((_) x)))
(write (let ((x 2)) (outer-x)))

;;; an introduced keyword is not caught by the use's binding
;; want: yes
(define-syntax when-true (syntax-rules () ((_ c e) (if c e #f))))
(write (let ((if list)) (when-true #t 'yes)))

;;; a binder from the use catches a reference from the use
;; want: 5
(define-syntax bind (syntax-rules () ((_ v e b) (let ((v e)) b))))
(write (bind x 5 x))

;;; a binder from the use does not catch the template's reference
;; want: (outer 5)
(define x 'outer)
(define-syntax bind (syntax-rules () ((_ v e b) (let ((v e)) (list x b)))))
(write (bind x 5 x))

;;; two uses of one macro bring two variables
;; want: (1 2)
(define-syntax with (syntax-rules () ((_ e b ...) (let ((t e)) (b ... t)))))
(write (with 1 with 2 list))

;;; a recursive macro's temporaries stay apart
;; want: (1 2 3)
(define-syntax each (syntax-rules () ((_ () (t ...)) (list t ...)) ((_ (a b ...) (t ...)) (let ((tmp a)) (each (b ...) (t ... tmp))))))
(write (each (1 2 3) ()))

;;; a macro that a macro defines sees the names of both
;; want: 300
(define-syntax sum-from
  (syntax-rules ()
    ((_ start body)
     (let ((total start))
       (let-syntax ((add (syntax-rules () ((_ n) (set! total (+ total n))))))
         (add 100) (add body) total)))))
(write (sum-from 50 150))

;;; an inner macro's variable and the outer macro's of the same name
;; want: (in out)
(define-syntax outer
  (syntax-rules ()
    ((_) (let ((t 'out))
           (let-syntax ((inner (syntax-rules () ((_ e) (let ((t 'in)) (list t e))))))
             (inner t))))))
(write (outer))

;;; a macro passed to a macro
;; want: (use 3)
(define-syntax call (syntax-rules () ((_ m x) (m x))))
(define-syntax tell (syntax-rules () ((_ x) (list 'use x))))
(write (let ((x 3)) (call tell x)))

;;; a template's name under a binder that came from the use with the same spelling
;; want: (1 2)
(define t 1)
(define-syntax under (syntax-rules () ((_ v) (let ((v 2)) (list t v)))))
(write (under t))

;;; the name of a binder goes through two macros
;; want: 7
(define-syntax a (syntax-rules () ((_ v e) (b v e v))))
(define-syntax b (syntax-rules () ((_ v e body) (let ((v e)) body))))
(write (a v 7))

;;; the same spelling from two macros in one parameter list
;; want: (1 2)
(define-syntax two (syntax-rules () ((_ v e) (lambda (v t) e))))
(define-syntax mk (syntax-rules () ((_ a b) ((two t (list t 2)) a b))))
(write (mk 1 9))

;;; one parameter list with one name twice
;; want: ERR
;; gauche: 1
(define-syntax f (syntax-rules () ((_ v) (lambda (v v) v))))
(write ((f x) 1 2))

;;; a loop variable named like the template's loop
;; want: (0 1 2)
(define-syntax collect
  (syntax-rules () ((_ v n e) (let loop ((v 0) (acc '())) (if (= v n) (reverse acc) (loop (+ v 1) (cons e acc)))))))
(write (collect loop 3 loop))

;;; `do` with a variable named `loop` at top level
;; want: 3
(define loop 3)
(write (do ((i 0 (+ i 1))) ((= i loop) i)))

;;; `or` with the program's `t` and `x`
;; want: (5 6)
(write (let ((t 5) (x 6)) (list (or #f t) (or #f x))))

;;; `set!` through a macro reaches the use's variable
;; want: (2 1)
(define-syntax swap! (syntax-rules () ((_ a b) (let ((tmp a)) (set! a b) (set! b tmp)))))
(write (let ((tmp 1) (other 2)) (swap! tmp other) (list tmp other)))

;;; quoted data loses what the expander knows
;; want: (#t (a b . c) #(a))
(define-syntax q (syntax-rules () ((_ x) (list (eq? 'x 'a) '(a b . c) '#(x)))))
(write (q a))

;;; a macro's use inside its own use keeps the names of each group apart
;; want: ((1 2) (3 4))
(define-syntax lets (syntax-rules () ((_ ((v e) ...) b) ((lambda (v ...) b) e ...))))
(write (lets ((a 1) (b 2)) (lets ((c 3) (d 4)) (list (list a b) (list c d)))))

; ======== Definitions that macros make at top level

;;; an introduced variable at top level is private
;; want: (1 2)
(define-syntax def (syntax-rules () ((_ get v) (begin (define hidden v) (define (get) hidden)))))
(def a 1)
(def b 2)
(write (list (a) (b)))

;;; the program cannot name an introduced variable
;; want: ERR
(define-syntax def (syntax-rules () ((_) (define hidden 1))))
(def)
(write hidden)

;;; the program's own definition of that name is another
;; want: (mine theirs)
(define-syntax def (syntax-rules () ((_ get) (begin (define hidden 'theirs) (define (get) hidden)))))
(define hidden 'mine)
(def get)
(write (list hidden (get)))

;;; an introduced keyword at top level is private
;; want: ERR
(define-syntax def-k (syntax-rules () ((_) (define-syntax k (syntax-rules () ((_) 'made))))))
(def-k)
(write (k))

;;; two introduced keywords of one name
;; want: (1 2)
(define-syntax def
  (syntax-rules () ((_ get v) (begin (define-syntax k (syntax-rules () ((_) v))) (define-syntax get (syntax-rules () ((_) (k))))))))
(def a 1)
(def b 2)
(write (list (a) (b)))

;;; an introduced name is a variable and then a keyword
;; want: 1
;; chez: ERR
;; chibi: ERR
; As for a name that the program writes: the keyword takes effect at once, the variable when its definition runs.
(define-syntax def
  (syntax-rules () ((_ get) (begin (define t 1) (define-syntax t (syntax-rules () ((_) 'keyword))) (define-syntax get (syntax-rules () ((_) t)))))))
(def get)
(write (get))

;;; an introduced keyword, and a definition of its name that does not run
;; want: keyword
;; chez: ERR
;; chibi: ERR
;; patina: ERR
;; walk: ERR
;; tree-walker: keyword
;; gauche: ERR
(define-syntax def
  (syntax-rules ()
    ((_ get) (begin (define-syntax t (syntax-rules () ((_) 'keyword))) (if #f (define t 1)) (define-syntax get (syntax-rules () ((_) (t))))))))
(def get)
(write (get))

;;; a macro defines the name that the program gave it
;; want: 4
(define-syntax def (syntax-rules () ((_ n v) (define n v))))
(def x 4)
(write x)

;;; definitions of one step in the wrong order
;; want: (later later)
;; patina: ERR
;; chibi: ERR
;; gauche: ERR
; All that one step makes is filed before any of it is expanded, as in Chez. Stage 1 brings that.
(define-syntax def
  (syntax-rules () ((_ get) (begin (define (get) (list (k) v)) (define-syntax k (syntax-rules () ((_) v))) (define v 'later)))))
(def get)
(write (get))

;;; one step defines one name twice
;; want: 2
(define-syntax def (syntax-rules () ((_ get) (begin (define h 1) (define (get) h) (define h 2)))))
(def get)
(write (get))

;;; a macro redefines the variable it refers to
;; want: (new old)
(define v 'old)
(define-syntax def (syntax-rules () ((_ get) (begin (define v 'new) (define (get) v)))))
(def get)
(write (list (get) v))

;;; a macro assigns the variable it refers to
;; want: new
(define v 'old)
(define-syntax change (syntax-rules () ((_) (set! v 'new))))
(let ((v 'local)) (change))
(write v)

;;; a name defined later than the macro that uses it
;; want: later
(define-syntax get (syntax-rules () ((_) v)))
(define v 'later)
(write (get))

;;; a keyword defined again changes the forms after it
;; want: (1 2)
(define-syntax k (syntax-rules () ((_) 1)))
(define (f) (k))
(define-syntax k (syntax-rules () ((_) 2)))
(write (list (f) (k)))

;;; a name that a procedure reads becomes a keyword
;; want: ERR
;; chez: 5
;; chibi: 5
;; gauche: #<macro k>
; A global is looked up by its name when the code runs, and a keyword has no value.
(define k 5)
(define (f) k)
(define-syntax k (syntax-rules () ((_) 1)))
(write (f))

;;; a name that a procedure assigns becomes a keyword
;; want: ERR
;; gauche: 2
; In Gauche the name is a variable again.
(define v 1)
(define (f) (set! v 2))
(define-syntax v (syntax-rules () ((_) 'keyword)))
(f)
(write v)

;;; a standard name that a procedure uses becomes a keyword
;; want: ERR
;; chez: 1
;; chibi: 1
;; gauche: 1
(define (f) (car '(1 2)))
(define-syntax car (syntax-rules () ((_ x) 'keyword)))
(write (f))

;;; and then a variable
;; want: mine
;; chez: 1
;; chibi: 1
;; gauche: 1
(define (f) (car '(1 2)))
(define-syntax car (syntax-rules () ((_ x) 'keyword)))
(define (car x) 'mine)
(write (f))

;;; a name that an import gave another name is defined again
;; want: (1 mine 3)
;; chez: (1 1 3)
;; chibi: (1 1 3)
;; gauche: (1 1 3)
(import (rename (only (scheme base) car) (car first)))
(define (f) (first '(1 2)))
(define before (f))
(define (first x) 'mine)
(write (list before (f) (car '(3))))

;;; a part of a form reads a name that a later part makes a keyword
;; want: ERR
;; chibi: (5)
;; gauche: (#<macro v>)
; A keyword takes effect at once, and the form runs when all of it is expanded.
(define v 5)
(begin (write (list v)) (define-syntax v (syntax-rules () ((_) 1))))

;;; a name is a variable, a keyword and a variable again
;; want: (6 6)
;; chibi: (5 6)
(define k 5)
(define (f) k)
(define-syntax k (syntax-rules () ((_) 1)))
(define k 6)
(write (list (f) k))

;;; one form defines a name as a variable and then as a keyword
;; want: 1
;; chez: ERR
;; chibi: ERR
; The keyword takes effect at once, the variable when its definition runs.
(begin (define k 1) (define-syntax k (syntax-rules () ((_) 'keyword))))
(write k)

;;; and so does what one macro makes
;; want: 1
;; chez: ERR
;; chibi: ERR
(define-syntax def (syntax-rules () ((_ k) (begin (define k 1) (define-syntax k (syntax-rules () ((_) 'keyword)))))))
(def k)
(write k)

;;; a procedure finds what the program defines later under a standard name
;; want: mine
;; chez: 1
;; chibi: 1
;; gauche: 1
; As in Patina today. In the others the procedure keeps to the standard one.
(define (f) (car '(1 2)))
(define (car x) 'mine)
(write (f))

;;; and under an imported name, while the library keeps to its own
;; want: (mine mine lib)
;; chez: ERR
;; chibi: (lib mine lib)
; A program with a library is one body in Chez here, and may not define what it imports.
(define-library (a) (export g h) (import (scheme base)) (begin (define (g) 'lib) (define (h) (g))))
(import (a))
(define (f) (g))
(define (g) 'mine)
(write (list (f) (g) (h)))

;;; a procedure finds what an import binds later
;; want: (lib lib)
;; chez: ERR
;; chibi: (mine lib)
;; gauche: (mine mine)
(define-library (a) (export g) (import (scheme base)) (begin (define (g) 'lib)))
(define (g) 'mine)
(define (f) (g))
(import (a))
(write (list (f) (g)))

;;; the right side of a definition finds the old value
;; want: (mine 1)
;; chez: ERR
;; chibi: ERR
;; gauche: ERR
(define car (let ((old car)) (lambda (x) (list 'mine (old x)))))
(write (car '(1)))

;;; a definition that does not run leaves a keyword as it is
;; want: macro
;; chez: ERR
;; chibi: ERR
; Chez and chibi refuse a definition in an expression. By decision 12 of the plan it is accepted at the top level of a program.
(define-syntax k (syntax-rules () ((_) 'macro)))
(if #f (define k 1))
(write (k))

;;; and a literal
;; want: 8
;; chez: ERR
;; chibi: ERR
(define-library (times) (export times) (import (scheme base))
  (begin (define-syntax times (syntax-rules (by) ((_ a by b) (* a b)) ((_ . x) 'no)))))
(import (times))
(if #f (define by 1))
(write (times 2 by 4))

;;; a definition in an expression of a program
;; want: 1
;; chez: ERR
;; chibi: ERR
; Decision 12 of the plan.
(if #t (define x 1))
(write x)

;;; a macro in an expression makes two procedures that use each other
;; want: #f
;; chez: ERR
;; chibi: ERR
; A `begin` in an expression is taken whole.
(define-syntax def
  (syntax-rules ()
    ((_ even)
     (begin (define (even n) (if (= n 0) #t (odd (- n 1)))) (define (odd n) (if (= n 0) #f (even (- n 1))))))))
(if #t (def e))
(write (e 5))

;;; a macro in an expression makes a procedure and then a keyword that it uses
;; want: (new new)
;; chez: ERR
;; chibi: ERR
;; patina: (old new)
;; gauche: (old new)
(define-syntax k (syntax-rules () ((_) 'old)))
(define-syntax def (syntax-rules () ((_ f k) (begin (define (f) (k)) (define-syntax k (syntax-rules () ((_) 'new)))))))
(if #t (def f k))
(write (list (f) (k)))

;;; and so does a `begin` that the program wrote there
;; want: (new new)
;; chez: ERR
;; chibi: ERR
;; patina: (old new)
;; gauche: (old new)
(define-syntax k (syntax-rules () ((_) 'old)))
(if #t (begin (define (f) (k)) (define-syntax k (syntax-rules () ((_) 'new)))))
(write (list (f) (k)))

;;; a clause in an expression makes a procedure and then a variable that it uses
;; want: new
;; chez: ERR
;; chibi: ERR
;; patina: old
;; gauche: old
(define-syntax k (syntax-rules () ((_) 'old)))
(when #t (define (f) (k)) (define (k) 'new))
(write (f))

;;; a definition in an expression counts for what follows in the form, also if it does not run
;; want: ERR
;; patina: old
;; gauche: old
(define-syntax k (syntax-rules () ((_) 'old)))
(if #f (define k 1) (write (k)))

;;; a splicing form in an expression has a body of its own
;; want: (new old)
;; chez: ERR
; Also where a macro puts it into a `begin`.
(define x 'old)
(define-syntax m (syntax-rules () ((_ n) (begin (splicing-let-syntax () (define n 'new) n)))))
(write (list (m x) x))

;;; an introduced name that is defined in an expression below its use
;; want: ERR
;; patina: 1
;; gauche: 1
; Step 2 does not look into expressions, so the use is a reference by name to a global.
(define-syntax def (syntax-rules () ((_ get) (begin (define (get) t) (if #t (define t 1))))))
(def get)
(write (get))

;;; an import in an expression
;; want: ERR
;; chibi: 1
;; gauche: 1
(define-library (a) (export x) (import (scheme base)) (begin (define x 1)))
(if #t (import (a)))
(write x)

;;; a `begin` that the program wrote goes part by part
;; want: (old new)
;; chez: (new new)
; Its parts count as if the `begin` were not there. Chez takes it whole.
(define-syntax k (syntax-rules () ((_) 'old)))
(begin (define (f) (k)) (define-syntax k (syntax-rules () ((_) 'new))) (write (list (f) (k))))

;;; and so does a splicing form
;; want: (old new)
;; chez: (new new)
(define-syntax k (syntax-rules () ((_) 'old)))
(splicing-let-syntax () (define (f) (k)) (define-syntax k (syntax-rules () ((_) 'new))) (write (list (f) (k))))

;;; one step reads a name before its own definition of it has run
;; want: ERR
;; tree-walker: (old old)
;; chibi: (old old)
(define x 'old)
(define-syntax def (syntax-rules () ((_ y) (begin (define y x) (define x 'new)))))
(def y)
(write (list y x))

;;; the program defines a standard name that a macro of the program uses
;; want: mine
(define (list . x) 'mine)
(define-syntax m (syntax-rules () ((_) (list 1 2))))
(write (m))

;;; a standard macro does not see the program's definition of a name it uses
;; want: (1 2)
(define (if . x) 'mine)
(define (memv . x) 'mine)
(write (list (and #t 1) (case 3 ((3) 2) (else 0))))

; ======== Bodies

;;; a macro of a body finds the body's keyword, and not the program's of that name
;; want: inner
(define-syntax m (syntax-rules () ((_) (k))))
(define-syntax k (syntax-rules () ((_) 'outer)))
(write (let () (define-syntax m (syntax-rules () ((_) (k)))) (define-syntax k (syntax-rules () ((_) 'inner))) (m)))

;;; a macro defines a name for its body and uses it
;; want: (1 2)
(define-syntax def (syntax-rules () ((_ n v) (begin (define h v) (define (n) h)))))
(write (let () (def a 1) (def b 2) (list (a) (b))))

;;; a body's introduced definition and the program's of the same name
;; want: (mine theirs)
(define-syntax def (syntax-rules () ((_ n) (begin (define h 'theirs) (define (n) h)))))
(write (let () (define h 'mine) (def get) (list h (get))))

;;; a body's macro above the definition of its name
;; want: 10
(write (let () (define (f) (g)) (define-syntax g (syntax-rules () ((_) 10))) (f)))

;;; a macro in a body brings a definition that hides a keyword
;; want: 5
(define-syntax def-list (syntax-rules () ((_ n) (define (n . x) 5))))
(write (let () (def-list when) (when 1 2)))

;;; one name defined twice in a body
;; want: ERR
;; chibi: 2
; Decision 7 of the plan.
(write (let () (define x 1) (define x 2) x))

;;; one name defined in a body once by the program and once by a macro
;; want: (1 2)
(define-syntax def (syntax-rules () ((_ get) (begin (define x 2) (define (get) x)))))
(write (let () (define x 1) (def get) (list x (get))))

;;; a macro's name given to a definition and to a reference
;; want: 8
(define-syntax body (syntax-rules () ((_ n e b) (let () (define n e) b))))
(write (body y 8 y))

;;; mutual recursion through introduced names
;; want: #t
(define-syntax evens
  (syntax-rules () ((_ n) (let () (define (even n) (or (= n 0) (odd (- n 1)))) (define (odd n) (and (not (= n 0)) (even (- n 1)))) (even n)))))
(write (let ((even 10)) (evens even)))

;;; a body that ends with a keyword's definition
;; want: #f
;; chez: ERR
; Its value is unspecified.
(define r (let () 5 (define-syntax k (syntax-rules ()))))
(write (eqv? r 5))

;;; a body that ends with an empty `begin`
;; want: #f
;; chez: ERR
;; gauche: #t
; It counts as an expression, whose value is unspecified.
(write (eqv? (let () 5 (begin)) 5))

;;; a body that ends with an empty splicing form
;; want: #f
;; chez: ERR
;; chibi: ERR
(write (eqv? (let () 5 (splicing-let-syntax ())) 5))

;;; a definition in an operand
;; want: ERR
;; gauche: 1
(write (let () (list (define x 1)) 1))

;;; a definition in a branch of `if` inside a body
;; want: ERR
;; gauche: 2
(write (let () (if #t (define x 1)) 2))

;;; internal definitions after a macro that makes none
;; want: 3
(define-syntax nothing (syntax-rules () ((_) (begin))))
(write (let () (nothing) (define x 3) x))

;;; `define-values` in a body with an introduced name
;; want: (1 2 0)
(define-syntax dv (syntax-rules () ((_ a b) (define-values (a t b) (values 1 9 2)))))
(write (let ((t 0)) (define (get) t) (dv a b) (list a b (get))))

;;; `define-record-type` through a macro
;; want: 4
;; model: ERR
;; chez: ERR
; The model leaves records out, and Chez has the form of R6RS.
(define-syntax rec (syntax-rules () ((_ make get) (define-record-type point (make x) point? (x get)))))
(rec make get)
(write (get (make 4)))

; ======== `let-syntax` and `letrec-syntax`

;;; the right side of `let-syntax` does not see the keyword
;; want: outer
(define-syntax k (syntax-rules () ((_) 'outer)))
(write (let-syntax ((k (syntax-rules () ((_ x) (k))))) (k 1)))

;;; the right side of `letrec-syntax` does
;; want: inner
(define-syntax k (syntax-rules () ((_) 'outer) ((_ x) 'outer)))
(write (letrec-syntax ((k (syntax-rules () ((_) 'inner) ((_ x) (k))))) (k 1)))

;;; one keyword twice in one `let-syntax`
;; want: ERR
;; chibi: 2
;; gauche: 1
(write (let-syntax ((k (syntax-rules () ((_) 1))) (k (syntax-rules () ((_) 2)))) (k)))

;;; a macro of `letrec-syntax` and what the form's body defines
;; want: ERR
;; chibi: 3
; The body is one of its own, inside the form.
(write (letrec-syntax ((m (syntax-rules () ((_) v)))) (define v 3) (m)))

;;; siblings of `letrec-syntax` see each other
;; want: #t
(write (letrec-syntax ((ev? (syntax-rules () ((_) #t) ((_ x y ...) (od? y ...)))) (od? (syntax-rules () ((_) #f) ((_ x y ...) (ev? y ...))))) (ev? 1 2 3 4)))

;;; siblings of `let-syntax` do not
;; want: (b outer)
(define-syntax a (syntax-rules () ((_) 'outer)))
(write (let-syntax ((a (syntax-rules () ((_) 'inner))) (b (syntax-rules () ((_) (list 'b (a)))))) (b)))

;;; a local keyword hides a variable
;; want: 1
(write (let ((x 5)) (let-syntax ((x (syntax-rules () ((_) 1)))) (x))))

;;; a local variable hides a keyword
;; want: (1)
(define-syntax k (syntax-rules () ((_ x) 'macro)))
(write (let ((k list)) (k 1)))

;;; a local macro sees the variables around it, not those of the use
;; want: outer
(write (let ((x 'outer)) (let-syntax ((m (syntax-rules () ((_) x)))) (let ((x 'inner)) (m)))))

;;; definitions inside `let-syntax` stay inside
;; want: outer
(define x 'outer)
(let-syntax ((m (syntax-rules () ((_) 'm)))) (define x (m)) x)
(write x)

;;; definitions inside `splicing-let-syntax` go out, at top level
;; want: m
(splicing-let-syntax ((m (syntax-rules () ((_) 'm)))) (define x (m)))
(write x)

;;; definitions inside `splicing-let-syntax` go out, in a body
;; want: (m outer)
(define-syntax k (syntax-rules () ((_) 'outer)))
(write (let () (splicing-let-syntax ((k (syntax-rules () ((_) 'm)))) (define x (k))) (list x (k))))

;;; a splicing form's definition of its own keyword's name
;; want: (1 m)
;; chez: ERR
; The definition is filed outside the form. Inside, the keyword stands before it.
(write (let () (splicing-let-syntax ((k (syntax-rules () ((_) 'm)))) (define (get) (k)) (define k 1)) (list k (get))))

;;; a splicing form that a macro makes
;; want: (2 (2))
(define-syntax def (syntax-rules () ((_ n v) (splicing-let-syntax ((wrap (syntax-rules () ((_ x) (list x))))) (define h v) (define n (list h (wrap h)))))))
(write (let ((h 1)) (def r 2) r))

;;; a local macro that a macro made takes its own keyword to the use
;; want: (1 (2))
(define-syntax with-m (syntax-rules () ((_ m b) (let-syntax ((m (syntax-rules () ((_ x) (list x))))) b))))
(write (with-m wrap (cons 1 (list (wrap 2)))))

; ======== Literals

;;; a literal matches when nothing binds it on either side
;; want: 8
(define-syntax times (syntax-rules (by) ((_ a by b) (* a b))))
(write (times 2 by 4))

;;; a literal does not match a local variable
;; want: no
(define-syntax times (syntax-rules (by) ((_ a by b) (* a b)) ((_ . x) 'no)))
(write (let ((by 1)) (times 2 by 4)))

;;; `else` bound by the use in the first clause of `cond`
;; want: (7)
(write (let ((else #f)) (list (or (cond (else 1) (#f 2) (#t 7))))))

;;; `else` bound by the use in the last clause of `cond`
;; want: #f
(write (let ((else #f)) (eqv? 2 (cond (#f 1) (else 2)))))

;;; `else` bound by the use in `cond`
;; want: fell
(write (let ((else #f)) (cond (#f 1) (else 2) (#t 'fell))))

;;; `=>` bound by the use in `cond`
;; want: 3
(write (let ((=> 3)) (cond (#t => 3))))

;;; a literal in one rule where the next has a pattern variable
;; want: ((lit 1) (var 1))
(define-syntax m (syntax-rules (x) ((_ x y) (list 'lit y)) ((_ z y) (list 'var y))))
(write (list (m x 1) (m 5 1)))

;;; a literal that the program defines after the macro
;; want: 8
; Both sides are the same name of the same program.
(define-syntax times (syntax-rules (by) ((_ a by b) (* a b)) ((_ . x) 'no)))
(define by 1)
(write (times 2 by 4))

;;; a library's literal that nothing binds
;; want: 8
(define-library (times) (export times) (import (scheme base))
  (begin (define-syntax times (syntax-rules (by) ((_ a by b) (* a b)) ((_ . x) 'no)))))
(import (times))
(write (times 2 by 4))

;;; a library's unbound literal and a global of the program
;; want: no
;; gauche: 8
; Decision 4 of the plan. Chez, chibi, Racket and Guile agree with it.
(define-library (times) (export times) (import (scheme base))
  (begin (define-syntax times (syntax-rules (by) ((_ a by b) (* a b)) ((_ . x) 'no)))))
(import (times))
(define by 1)
(write (times 2 by 4))

;;; a library's literal under another name
;; want: (yes no)
; The two variables hold one value, and are two.
(define-library (key) (export key m) (import (scheme base))
  (begin (define key 1) (define-syntax m (syntax-rules (key) ((_ key) 'yes) ((_ x) 'no)))))
(import (rename (key) (key lock)))
(define key 1)
(write (list (m lock) (m key)))

;;; an introduced literal
;; want: 8
(define-syntax times (syntax-rules (by) ((_ a by b) (* a b)) ((_ . x) 'no)))
(define-syntax eight (syntax-rules () ((_) (times 2 by 4))))
(write (eight))

;;; an introduced binder of the literal's name
;; want: no
(define-syntax times (syntax-rules (by) ((_ a by b) (* a b)) ((_ . x) 'no)))
(define-syntax local (syntax-rules () ((_) (let ((by 1)) (times 2 by 4)))))
(write (local))

;;; an introduced binder beside the program's literal
;; want: 8
(define-syntax times (syntax-rules (by) ((_ a by b) (* a b)) ((_ . x) 'no)))
(define-syntax local (syntax-rules () ((_ x) (let ((by 1)) (times 2 x 4)))))
(write (local by))

; ======== The words of patterns, templates and quasiquotes

;;; `_` in a pattern matches anything, more than once
;; want: 3
(define-syntax third (syntax-rules () ((_ _ _ x) x)))
(write (third 1 2 3))

;;; `_` as a literal
;; want: (under other)
;; chez: ERR
; R6RS forbids it.
(define-syntax m (syntax-rules (_) ((m _) 'under) ((m x) 'other)))
(write (list (m _) (m 1)))

;;; `...` as a literal
;; want: (dots other)
;; chez: ERR
; R6RS forbids it.
(define-syntax m (syntax-rules (...) ((m ...) 'dots) ((m x) 'other)))
(write (list (m ...) (m 1)))

;;; an ellipsis of the macro's choice
;; want: ((1 2) ...)
;; chez: ERR
; R6RS has no such form.
(define-syntax m (syntax-rules ::: () ((_ x :::) '((x :::) ...))))
(write (m 1 2))

;;; a chosen ellipsis that is also a literal
;; want: (one 1)
;; chez: ERR
; The literal wins (Fascicle 4.2, and R7RS-small 4.3.2 for `...`).
(define-syntax m (syntax-rules ::: (:::) ((_ x :::) (list 'one x)) ((_ . x) 'no)))
(write (m 1 :::))

;;; an escaped ellipsis in a template
;; want: (1 ...)
(define-syntax m (syntax-rules () ((_ x) '(x (... ...)))))
(write (m 1))

;;; a macro that writes a macro with an ellipsis
;; want: (1 2 3)
(define-syntax def (syntax-rules () ((_ n) (define-syntax n (syntax-rules () ((_ x (... ...)) (list x (... ...))))))))
(def l)
(write (l 1 2 3))

;;; a pattern variable passed as the ellipsis of a macro
;; want: (1 2)
;; chez: ERR
; R6RS has no such form.
(define-syntax def (syntax-rules () ((_ n dots) (define-syntax n (syntax-rules dots () ((_ x dots) (list x dots)))))))
(def l ---)
(write (l 1 2))

;;; an ellipsis that the program chooses for what a macro writes, beside a variable of that spelling
;; want: (5 1)
;; chez: ERR
; A chosen ellipsis is each identifier that is `bound-identifier=?` to it, and this variable comes from another step. R6RS has no such form.
(define-syntax def (syntax-rules () ((_ n dots) (define-syntax n (syntax-rules dots () ((_ etc) '(etc 1)))))))
(def m etc)
(write (m 5))

;;; `...` bound around the macro is an ordinary name
;; want: (7 1)
;; gauche: ERR
; An ellipsis is recognised by its binding (Fascicle 4.2 and 4.3).
(write (let ((... 2)) (let-syntax ((m (syntax-rules () ((_ x ...) (list ... x))))) (m 1 7))))

;;; `_` bound around the macro is a pattern variable
;; want: 7
;; gauche: 2
(write (let ((_ 2)) (let-syntax ((m (syntax-rules () ((m _) _)))) (m 7))))

;;; `_` in a library that does not import it
;; want: (7)
;; gauche: ERR
; It is a pattern variable there, since it is recognised by its binding.
(define-library (a) (export m) (import (only (scheme base) define-syntax syntax-rules list))
  (begin (define-syntax m (syntax-rules () ((m _) (list _))))))
(import (a))
(write (m 7))

;;; `...` in a library that does not import it
;; want: (7 1)
;; gauche: ERR
(define-library (a) (export m) (import (only (scheme base) define-syntax syntax-rules list))
  (begin (define-syntax m (syntax-rules () ((m x ...) (list ... x))))))
(import (a))
(write (m 1 7))

;;; `else` in a library that does not import it
;; want: ERR
(define-library (a) (export f) (import (only (scheme base) define cond))
  (begin (define (f) (cond (#f 1) (else 2)))))
(import (a))
(write (f))

;;; a tail after an ellipsis
;; want: ((1 2) 3 4)
(define-syntax m (syntax-rules () ((_ a ... b c) '((a ...) b c))))
(write (m 1 2 3 4))

;;; a dotted tail after an ellipsis
;; want: ((1) 2 3)
;; gauche: ERR
(define-syntax m (syntax-rules () ((_ a ... b . c) '((a ...) b c))))
(write (m 1 2 . 3))

;;; a vector pattern with an ellipsis
;; want: (3 (1 2))
(define-syntax m (syntax-rules () ((_ #(a ... b)) '(b (a ...)))))
(write (m #(1 2 3)))

;;; two ellipses after one element
;; want: (1 2 3)
(define-syntax m (syntax-rules () ((_ (a ...) ...) '(a ... ...))))
(write (m (1 2) () (3)))

;;; sequences of different length under one ellipsis
;; want: ERR
;; chibi: ((1 3))
;; gauche: ((1 3))
(define-syntax m (syntax-rules () ((_ (a ...) (b ...)) '((a b) ...))))
(write (m (1 2) (3)))

;;; a variable under too few ellipses in the template
;; want: ERR
(define-syntax m (syntax-rules () ((_ a ...) 'a)))
(write (m 1 2))

;;; a variable under more ellipses than in the pattern
;; want: (((a 1) (b 2)) ((a 3) (b 4)))
;; chibi: (((a 1) (a 2)) ((b 3) (b 4)))
;; gauche: (((a 1) (a 2)) ((b 3) (b 4)))
;; patina: (((a 1) (a 2)) ((b 3) (b 4)))
;; walk: (((a 1) (a 2)) ((b 3) (b 4)))
; Decision 5 of the plan, which is open: this is the draft's way (Fascicle 4.3). SRFI 149 asks for the other.
(define-syntax m (syntax-rules () ((_ (x y ...) ...) '(((x y) ...) ...))))
(write (m (a 1 2) (b 3 4)))

;;; an ellipsis at the start of a list
;; want: ERR
(define-syntax m (syntax-rules () ((_ (... x)) 'x)))
(write (m (1 2)))

;;; an ellipsis after the keyword of a rule
;; want: 2
;; patina: ERR
;; walk: ERR
;; chibi: ERR
;; gauche: ERR
; The keyword takes no part in the matching, so R7RS gives this no meaning. The
; draft's own definition of `syntax-rules` takes it, as Chez does.
(define-syntax m (syntax-rules () ((_ ... x) 'x)))
(write (m 1 2))

;;; two ellipses after one pattern
;; want: ERR
(define-syntax m (syntax-rules () ((_ (x ... ...)) '(x ...))))
(write (m (1 2)))

;;; an ellipsis that is a literal, at the start of a list
;; want: 2
;; chez: ERR
(define-syntax m (syntax-rules (...) ((_ (... x)) 'x)))
(write (m (... 2)))

;;; a rule that does not begin with an identifier
;; want: ERR
;; chibi: 2
;; gauche: 2
(define-syntax m (syntax-rules () ((1 x) 'x)))
(write (m 2))

;;; one pattern variable twice
;; want: ERR
;; chibi: 2
(define-syntax m (syntax-rules () ((_ x x) 'x)))
(write (m 1 2))

;;; one pattern variable of two macros in one pattern
;; want: (1 2)
(define-syntax def (syntax-rules () ((_ n v) (define-syntax n (syntax-rules () ((_ v x) (list v x)))))))
(def m x)
(write (m 1 2))

;;; `syntax-rules` without rules
;; want: 1
(define-syntax never (syntax-rules ()))
(write 1)

;;; a use that no rule fits
;; want: ERR
(define-syntax one (syntax-rules () ((_ x) x)))
(write (one 1 2))

;;; `unquote` that the program binds
;; want: #t
; Decision 13: recognised by its binding.
(write (let ((unquote 5) (x 1)) (pair? (cadr `(1 (unquote x))))))

;;; `quasiquote` and `unquote` from a macro
;; want: (1 2 3)
(define-syntax q (syntax-rules () ((_ x y) `(1 ,x ,@y))))
(write (let ((list vector)) (q 2 '(3))))

;;; `quote` bound by the use
;; want: (5 x)
(define-syntax m (syntax-rules () ((_ e) (list e 'x))))
(write (let ((quote (lambda (x) 5)) (x 0)) (m 'x)))

; ======== Libraries

;;; a macro names what its library does not export
;; want: (secret 1)
(define-library (a) (export m) (import (scheme base))
  (begin (define (hidden x) (list 'secret x)) (define-syntax m (syntax-rules () ((_ x) (hidden x))))))
(import (a))
(define (hidden x) 'mine)
(write (m 1))

;;; a macro expands into a private macro of its library
;; want: (k 1)
(define-library (a) (export m) (import (scheme base))
  (begin (define-syntax k (syntax-rules () ((_ x) (list 'k x)))) (define-syntax m (syntax-rules () ((_ x) (k x))))))
(import (a))
(define-syntax k (syntax-rules () ((_ x) 'mine)))
(write (m 1))

;;; a macro names what its library does not bind
;; want: ERR
(define-library (a) (export m) (import (scheme base)) (begin (define-syntax m (syntax-rules () ((_) nowhere)))))
(import (a))
(define nowhere 'mine)
(write (m))

;;; a macro of a library defines a private name in the program
;; want: (theirs mine)
(define-library (a) (export def) (import (scheme base))
  (begin (define-syntax def (syntax-rules () ((_ get) (begin (define h 'theirs) (define (get) h)))))))
(import (a))
(define h 'mine)
(def get)
(write (list (get) h))

;;; a library uses a macro above its definition
;; want: 7
;; chibi: ERR
;; gauche: ERR
;; patina: ERR
; A library is one body.
(define-library (a) (export f) (import (scheme base)) (begin (define (f) (k 7)) (define-syntax k (syntax-rules () ((_ x) x)))))
(import (a))
(write (f))

;;; a library defines a name that it left out of an import
;; want: (mine 1)
(define-library (a) (export f) (import (except (scheme base) when) (rename (scheme base) (when base-when)))
  (begin (define (f) (when #t 1)) (define (when x y) (list 'mine y))))
(import (a))
(write (f))

;;; a library defines a keyword twice
;; want: 2
;; chez: ERR
;; patina: 1
;; chibi: 1
;; gauche: 1
; What waits is expanded when the whole library is known.
(define-library (a) (export f) (import (scheme base))
  (begin (define-syntax k (syntax-rules () ((_) 1))) (define (f) (k)) (define-syntax k (syntax-rules () ((_) 2)))))
(import (a))
(write (f))

;;; a macro of a library quotes a private name
;; want: (secret #(secret))
(define-library (a) (export m) (import (scheme base))
  (begin (define secret 1) (define-syntax m (syntax-rules () ((_) '(secret #(secret)))))))
(import (a))
(write (m))

;;; a library defines an imported keyword's name as a variable below a use
;; want: (mine 1)
;; chez: ERR
;; patina: 1
;; chibi: 1
;; gauche: 1
; Chez refuses a definition of an imported name.
(define-library (a) (export f) (import (scheme base))
  (begin (define (f) (when #t 1)) (define (when x y) (list 'mine y))))
(import (a))
(write (f))

;;; a library has no definition in an expression
;; want: ERR
;; gauche: 1
; Decision 12 of the plan.
(define-library (a) (export f) (import (scheme base)) (begin (if #t (define x 1)) (define (f) x)))
(import (a))
(write (f))

;;; a library runs a form above its own definition of an imported name
;; want: (1 mine)
;; chez: ERR
;; chibi: (1 1)
;; gauche: (1 1)
; The definition takes effect when it runs, and not before. Chez refuses it, and chibi and Gauche have put `car` itself into `f`.
(define-library (a) (export early f) (import (scheme base))
  (begin (define (f x) (car x)) (define early (f '(1))) (define (car x) 'mine)))
(import (a))
(write (list early (f '(1))))

;;; and above that of an imported keyword's name
;; want: ERR
;; patina: 1
;; chibi: 1
;; gauche: 1
; The name is the variable for the whole library, and has no value yet.
(define-library (a) (export f) (import (scheme base)) (begin (define f (when #t 1)) (define (when x y) (list 'mine y))))
(import (a))
(write f)

;;; a library runs a use of its macro above the definition
;; want: 7
;; chibi: ERR
;; gauche: ERR
;; patina: ERR
(define-library (a) (export x) (import (scheme base)) (begin (define x (k 7)) (define-syntax k (syntax-rules () ((_ x) x)))))
(import (a))
(write x)

;;; a use above the macro would be a definition
;; want: ERR
; It was no definition when the library was read.
(define-library (a) (export f) (import (scheme base))
  (begin (def x 1) (define (f) x) (define-syntax def (syntax-rules () ((_ n v) (define n v))))))
(import (a))
(write (f))

;;; one macro defines several names in a library, each of which reads the next
;; want: ((v 1) (v 2))
(define-library (a) (export f g) (import (scheme base))
  (begin
    (define-syntax def (syntax-rules () ((_ n x) (begin (define (n) (u)) (define (u) (list 'v t)) (define t x)))))
    (def f 1)
    (def g 2)))
(import (a))
(write (list (f) (g)))

;;; a name that a macro introduces in a library is a keyword and then a variable
;; want: variable
;; chez: ERR
;; chibi: ERR
;; patina: ERR
(define-library (a) (export f) (import (scheme base))
  (begin
    (define-syntax def (syntax-rules () ((_ n) (begin (define-syntax t (syntax-rules () ((_ x) 'keyword))) (define (n) t) (define t 'variable)))))
    (def f)))
(import (a))
(write (f))

;;; a name that a macro introduces in a library is a variable and then a keyword
;; want: (keyword keyword)
;; chez: ERR
;; chibi: (variable variable)
;; gauche: (variable variable)
;; patina: (variable variable)
; The keyword holds until the variable's definition runs, and both procedures stand above that.
(define-library (a) (export f g) (import (scheme base))
  (begin
    (define-syntax def
      (syntax-rules ()
        ((_ f g)
         (begin (define (f) (t)) (define (g) (t)) (define (t) 'variable) (define-syntax t (syntax-rules () ((_) 'keyword)))))))
    (def f g)))
(import (a))
(write (list (f) (g)))

;;; a library splices local keywords, and uses one above its definition
;; want: ((in 1) (in 2))
;; patina: ERR
(define-library (a) (export f g) (import (scheme base) (srfi 188))
  (begin
    (define (f) (k 1))
    (splicing-letrec-syntax ((in (syntax-rules () ((_ x) (list 'in x)))))
      (define (g) (in 2))
      (define-syntax k (syntax-rules () ((_ x) (in x)))))))
(import (a))
(write (list (f) (g)))

;;; a macro of a library defines an exported name
;; want: 3
(define-library (a) (export x) (import (scheme base))
  (begin (define-syntax def (syntax-rules () ((_ n v) (define n v)))) (def x 3)))
(import (a))
(write x)

;;; an introduced definition is not what a library exports
;; want: ERR
(define-library (a) (export x) (import (scheme base))
  (begin (define-syntax def (syntax-rules () ((_ v) (define x v)))) (def 3)))
(import (a))
(write x)

;;; a renamed macro still finds its own names
;; want: 24
(define-library (a) (export (rename fact f)) (import (scheme base))
  (begin (define-syntax fact (syntax-rules () ((_ 0) 1) ((_ 1) 1) ((_ 4) (* 4 (fact 3))) ((_ 3) (* 3 (fact 2))) ((_ 2) 2)))))
(import (a))
(define (fact x) 0)
(write (f 4))

;;; macros of two libraries with helpers of one name
;; want: ((a 1) (b 1))
(define-library (a) (export ma) (import (scheme base))
  (begin (define (help x) (list 'a x)) (define-syntax ma (syntax-rules () ((_ x) (help x))))))
(define-library (b) (export mb) (import (scheme base) (a))
  (begin (define (help x) (list (ma x) (list 'b x))) (define-syntax mb (syntax-rules () ((_ x) (help x))))))
(import (b))
(write (mb 1))

;;; a local variable of the program around a library's macro
;; want: (secret 1)
(define-library (a) (export m) (import (scheme base))
  (begin (define (hidden x) (list 'secret x)) (define-syntax m (syntax-rules () ((_ x) (hidden x))))))
(import (a))
(write (let ((hidden list) (x 1)) (m x)))

; ======== Macros that are procedures

;;; a transformer that adds at expansion time
;; want: 3
(define-syntax add (lambda (s) (syntax-case s () ((_ a b) (datum->syntax #'here (+ (syntax->datum #'a) (syntax->datum #'b)))))))
(write (add 1 2))

;;; a fender
;; want: (number other)
(define-syntax kind (lambda (s) (syntax-case s () ((_ x) (number? (syntax->datum #'x)) #''number) ((_ x) #''other))))
(write (list (kind 1) (kind a)))

;;; `datum->syntax` names what the use sees
;; want: (caught 5)
(define-syntax aif (lambda (s) (syntax-case s () ((k c e) (with-syntax ((it (datum->syntax #'k 'it))) #'(let ((it c)) (and it e)))))))
(define it 'global)
(write (aif 5 (list 'caught it)))

;;; `datum->syntax` with an identifier of the template
;; want: global
(define-syntax aif (lambda (s) (syntax-case s () ((_ c e) (with-syntax ((it (datum->syntax #'here 'it))) #'(let ((it c)) e))))))
(define it 'global)
(write (aif 5 it))

;;; `syntax-case` is hygienic as `syntax-rules` is
;; want: (1 2)
(define-syntax pair-up (lambda (s) (syntax-case s () ((_ a b) #'(let ((t a)) (list t b))))))
(write (let ((t 2)) (pair-up 1 t)))

;;; two templates of one call meet
;; want: 1
(define-syntax m (lambda (s) (syntax-case s () ((_) (let ((ref #'t)) #`(let ((t 1)) #,ref))))))
(write (m))

;;; a template's identifier that a call keeps for the next one
;; want: (2 2)
; A step marks what it returns. What the first call kept had not been returned, so it is the `t` of every later template too (Fascicle 1.2).
(define-syntax m
  (let ((kept #f))
    (lambda (s) (syntax-case s () ((_ e) (if kept #`(let ((t 2)) (list t #,kept)) (begin (set! kept #'t) #'e)))))))
(define t 1)
(m 0)
(write (m 0))

;;; templates of two steps do not meet
;; want: (2 1)
(define-syntax show (syntax-rules () ((_ x) (let ((t 2)) (list t x)))))
(define-syntax m (lambda (s) (syntax-case s () ((_) #'(show t)))))
(define t 1)
(write (m))

;;; `generate-temporaries` are fresh
;; want: ((1 2) (2 1))
(define-syntax rev (lambda (s) (syntax-case s () ((_ a ...) (with-syntax (((t ...) (generate-temporaries #'(a ...)))) #'(lambda (t ...) (list (list t ...) (list a ...))))))))
(write (let ((x 2) (y 1)) ((rev x y) 1 2)))

;;; a name that takes its context from a generated identifier
;; want: ERR
;; chez: local
; A generated identifier has the end of a step that nobody made (Fascicle 3.1) and no home, so this `t` means nothing. In Chez it is a new name
; with no mark of its own.
(define t 'global)
(define-syntax m
  (lambda (s)
    (with-syntax (((p) (generate-temporaries '(1))))
      (with-syntax ((q (datum->syntax #'p 't))) #'(let ((t 'local)) q)))))
(write (m))

;;; a raw symbol is no syntax
;; want: ERR
(define-syntax m (lambda (s) 'x))
(define x 1)
(write (m))

;;; a raw list of wrapped parts is
;; want: (1 2)
(define-syntax m (lambda (s) (syntax-case s () ((_ a b) (list #'list #'a #'b)))))
(write (m 1 2))

;;; the value of a pattern variable in a template is a list
;; want: 3
(define-syntax len (lambda (s) (syntax-case s () ((_ x ...) (datum->syntax #'here (length #'(x ...)))))))
(write (len a b c))

;;; `quasisyntax` with a splice
;; want: (0 1 2 3)
(define-syntax m (lambda (s) (syntax-case s () ((_ x ...) #`(list 0 #,@(map (lambda (y) y) #'(x ...)) 3)))))
(write (m 1 2))

;;; `bound-identifier=?` tells an introduced name from the use's
;; want: (#t #f)
(define-syntax same? (lambda (s) (syntax-case s () ((_ a b) (bound-identifier=? #'a #'b) #'#t) ((_ a b) #'#f))))
(define-syntax with-x (syntax-rules () ((_ y) (same? x y))))
(write (list (same? x x) (with-x x)))

;;; `free-identifier=?` of an introduced name and the use's
;; want: (#t #f)
(define-syntax same? (lambda (s) (syntax-case s () ((_ a b) (free-identifier=? #'a #'b) #'#t) ((_ a b) #'#f))))
(define-syntax with-list (syntax-rules () ((_ y) (same? list y))))
(write (list (with-list list) (let ((list 1)) (with-list list))))

;;; an assignment to an identifier macro
;; want: (1 2)
(define cell (vector 1))
(define-syntax x
  (make-variable-transformer
    (lambda (s) (syntax-case s (set!) ((set! _ e) #'(vector-set! cell 0 e)) (id (identifier? #'id) #'(vector-ref cell 0))))))
(write (let ((old x)) (set! x 2) (list old x)))

;;; an assignment to an ordinary keyword
;; want: ERR
;; gauche: 1
(define-syntax k (syntax-rules () ((_) 1)))
(set! k 2)
(write 1)

;;; a transformer that reports a violation
;; want: ERR
(define-syntax never (lambda (s) (syntax-case s () ((_) (syntax-violation 'never "no" s)))))
(write (list (never)))

;;; a transformer catches what its own code raises
;; want: caught
(define-syntax try (lambda (s) (syntax-case s () ((_) (guard (x (#t #''caught)) (raise 'no))))))
(write (try))

;;; a transformer's own variable hides a name for its templates
;; want: (#t #f)
;; chez: ERR
; Fascicle 3.1, the example of `identifier-defined?`: `#'x` under a local `x` is that `x`. Chez lacks the procedure.
(define-syntax m (lambda (s) (syntax-case s () ((_) (let ((fresh 1)) (if (identifier-defined? #'fresh) #'#t #'#f))) ((_ 1) (if (identifier-defined? #'fresh) #'#t #'#f)))))
(write (list (m) (m 1)))

;;; a transformer uses a variable of run time
;; want: ERR
(write (let ((n 1)) (let-syntax ((m (lambda (s) (datum->syntax #'here n)))) (m))))

;;; a template of a transformer names a variable of run time
;; want: 1
(write (let ((n 1)) (let-syntax ((m (lambda (s) #'n))) (m))))

;;; the transformer's own variable in the result
;; want: ERR
(define-syntax m (lambda (s) (let ((v 1)) #'v)))
(write (m))

;;; a library's transformer calls a procedure of the same library
;; want: ERR
; Decision 9.
(define-library (a) (export m) (import (scheme base) (rnrs syntax-case))
  (begin (define (help x) x) (define-syntax m (lambda (s) (syntax-case s () ((_ x) (help #'x)))))))
(import (a))
(write (m 1))

;;; and one that stands below the macro
;; want: ERR
(define-library (a) (export m) (import (scheme base) (rnrs syntax-case))
  (begin (define-syntax m (lambda (s) (syntax-case s () ((_ x) (help #'x))))) (define (help x) x)))
(import (a))
(write (m 1))

;;; and one that a macro introduces
;; want: ERR
(define-library (a) (export m) (import (scheme base) (rnrs syntax-case))
  (begin (define-syntax both (syntax-rules () ((_ m) (begin (define (help x) #'1) (define-syntax m (lambda (s) (help s))))))) (both m)))
(import (a))
(write (m))

;;; and one of another library
;; want: 1
(define-library (help) (export help) (import (scheme base)) (begin (define (help x) x)))
(define-library (a) (export m) (import (scheme base) (rnrs syntax-case) (help))
  (begin (define-syntax m (lambda (s) (syntax-case s () ((_ x) (help #'x)))))))
(import (a))
(write (m 1))

;;; what waits in a library is expanded one by one, each after the one before has run
;; want: ran
;; chez: not-yet
; Chez expands all of a library first.
(define-library (state) (export get put!) (import (scheme base))
  (begin (define v (vector 'not-yet)) (define (get) (vector-ref v 0)) (define (put! x) (vector-set! v 0 x))))
(define-library (a) (export x) (import (scheme base) (rnrs syntax-case) (state))
  (begin (define-syntax m (lambda (s) #`'#,(datum->syntax #'here (get)))) (define y (put! 'ran)) (define x (let () (m)))))
(import (a))
(write x)

;;; no part of a form runs before all are expanded
;; want: before
(define n 'before)
(define-syntax m (lambda (s) #`'#,(datum->syntax #'here n)))
(begin (set! n 'after) (write (m)))

;;; what a body kept is expanded from left to right
;; want: (1 2 3)
;; chez: (2 3 1)
(define-library (count) (export next) (import (scheme base))
  (begin (define v (vector 0)) (define (next) (vector-set! v 0 (+ (vector-ref v 0) 1)) (vector-ref v 0))))
(import (count))
(define-syntax number (lambda (s) (datum->syntax #'here (next))))
(write (let () (define a (let () (number))) (define b (let () (number))) (list a b (number))))

;;; the right side of `define-syntax` is inside its own scope
;; want: ERR
;; chez: (1 2)
; The name is filed first, so `when` has no transformer yet. In Chez it still means what it did outside.
(write (let () (define-syntax when (lambda (s) (syntax-case s () ((_ a b) (when #t #'(list a b)))))) (when 1 2)))

;;; and at top level
;; want: ERR
;; chez: outer
(define-syntax k (syntax-rules () ((_) 'outer)))
(define-syntax k (let ((v (k))) (lambda (s) (datum->syntax #'here (list 'quote v)))))
(write (k))

;;; a transformer walks its operands with `null?`
;; want: (3 2 1)
; What is neither symbol, pair nor vector stays as it is where it stands in a form.
(define-syntax rev
  (lambda (s)
    (syntax-case s ()
      ((_ . r)
       (let loop ((l #'r) (done '()))
         (if (null? l) #`(list #,@done) (syntax-case l () ((a . b) (loop #'b (cons #'a done))))))))))
(write (rev 1 2 3))

;;; and adds them up as they are
;; want: 6
;; chez: ERR
; Chez wraps numbers, strings and the like, and the draft leaves that open.
(define-syntax total (lambda (s) (syntax-case s () ((_ n ...) (datum->syntax #'here (apply + #'(n ...)))))))
(write (total 1 2 3))

;;; `syntax->datum` of what holds no syntax object gives the same object
;; want: same
(define-syntax m (lambda (s) (let ((p (list 1 2))) (if (eq? p (syntax->datum p)) #''same #''copied))))
(write (m))

;;; a transformer uses a macro that its own body defines
;; want: (1 1)
(define-syntax twice (lambda (s) (define-syntax dup (syntax-rules () ((_ x) #'(list x x)))) (syntax-case s () ((_ e) (dup e)))))
(write (twice 1))

; ======== Syntax parameters and properties

;;; a syntax parameter inside and outside
;; want: (out in out)
;; chez: ERR
; Fascicle 2.3. Chez has no syntax parameters in this form.
(define-syntax-parameter where (syntax-rules () ((_) 'out)))
(define-syntax inside (syntax-rules () ((_ e) (syntax-parameterize ((where (syntax-rules () ((_) 'in)))) e))))
(write (list (where) (inside (where)) (where)))

;;; a syntax parameter reaches what other macros write
;; want: in
;; chez: ERR
(define-syntax-parameter where (syntax-rules () ((_) 'out)))
(define-syntax tell (syntax-rules () ((_) (where))))
(write (syntax-parameterize ((where (syntax-rules () ((_) 'in)))) (tell)))

;;; `syntax-parameterize` of an ordinary keyword
;; want: ERR
(define-syntax k (syntax-rules () ((_) 'out)))
(write (syntax-parameterize ((k (syntax-rules () ((_) 'in)))) (k)))

;;; an identifier property
;; want: (red #f)
;; chez: ERR
; Fascicle 2.5. In Chez the lookup is a procedure that a transformer is given.
(define-syntax color (syntax-rules ()))
(define apple 1)
(define pear 2)
(define-property apple color 'red)
(define-syntax color-of (lambda (s) (syntax-case s () ((_ x) (datum->syntax #'x (list 'quote (identifier-property #'x #'color)))))))
(write (list (color-of apple) (color-of pear)))

;;; a property that follows two definitions of its name in one form
;; want: (2 red)
;; chez: ERR
; A definition takes the properties along that its name was given after it.
(define-syntax color (syntax-rules ()))
(define-syntax color-of (lambda (s) (syntax-case s () ((_ x) (datum->syntax #'x (list 'quote (identifier-property #'x #'color)))))))
(begin (define x 1) (define x 2) (define-property x color 'red))
(write (list x (color-of x)))

;;; a definition takes the properties of its name away, also of one that a macro introduced
;; want: (#f #f)
;; chez: ERR
(define-syntax color (syntax-rules ()))
(define-syntax color-of (lambda (s) (syntax-case s () ((_ x) (datum->syntax #'x (list 'quote (identifier-property #'x #'color)))))))
(define-syntax def
  (syntax-rules ()
    ((_ get x)
     (begin (define t 1) (define-property t color 'red) (define t 2) (define x 1) (define-property x color 'red) (define x 2)
            (define-syntax get (syntax-rules () ((_) (list (color-of t) (color-of x)))))))))
(def get x)
(write (get))

;;; a library is imported again after the program gave its name another property
;; want: (red blue red)
;; chez: ERR
; Both imports bring the same value, so they do not clash.
(define-library (a) (export x color) (import (scheme base) (r7rs-drafts syntax))
  (begin (define-syntax color (syntax-rules ())) (define x 1) (define-property x color 'red)))
(import (a))
(define-syntax color-of (lambda (s) (syntax-case s () ((_ x) (datum->syntax #'x (list 'quote (identifier-property #'x #'color)))))))
(define first (color-of x))
(define-property x color 'blue)
(define second (color-of x))
(import (a))
(write (list first second (color-of x)))

;;; what runs does not know of a definition that has not run, and a transformer does
;; want: (#f #t #t #t)
;; chez: ERR
(define-syntax bound? (lambda (s) (syntax-case s () ((_ x) (if (identifier-defined? #'x) #'#t #'#f)))))
(begin (define before (identifier-defined? #'x)) (define x (bound? x)) (write (list before x (bound? x) (identifier-defined? #'x))))

; ======== After the examples of the draft, by section

;;; Fascicle 2.2: a procedure and a macro that use each other
;; want: (#t #f)
(write (let ()
  (define small-even? (lambda (n) (or (= n 0) (small-odd? (- n 1)))))
  (define-syntax small-odd? (syntax-rules () ((_ n) (not (small-even? n)))))
  (list (small-even? 6) (small-odd? 6))))

;;; Fascicle 2.2: a macro defines what its use names
;; want: 0
(write (let () (define-syntax zero (syntax-rules () ((_ v) (define v 0)))) (zero n) n))

;;; Fascicle 2.2: a definition in `let-syntax` and in `splicing-let-syntax`
;; want: (21 42)
(write (let ((v 21))
  (list (let () (let-syntax ((put (syntax-rules () ((_ . x) (define . x))))) (put v 42) v) v)
        (let () (splicing-let-syntax ((put (syntax-rules () ((_ . x) (define . x))))) (put v 42)) v))))

;;; Fascicle 2.2: a recursive local macro with a temporary
;; want: (#t #f #t)
(write (let ((temp #t))
  (letrec-syntax ((one-of (syntax-rules () ((_) #f) ((_ e) (if e #t #f)) ((_ e r ...) (let ((temp e)) (if temp (not (or r ...)) (one-of r ...)))))))
    (list (one-of #t #f #f) (one-of temp #t #f) (one-of #f temp #f)))))

;;; Fascicle 2.3: a way out as a syntax parameter
;; want: (4 none)
;; chez: ERR
(define-syntax-parameter leave (erroneous-syntax "leave stands outside of proc"))
(define-syntax proc
  (syntax-rules ()
    ((_ formals b0 b ...)
     (lambda formals
       (call-with-current-continuation (lambda (k) (syntax-parameterize ((leave (identifier-syntax k))) b0 b ...)))))))
(define first-even (proc (l) (for-each (lambda (n) (if (even? n) (leave n))) l) 'none))
(write (list (first-even '(1 3 4 6)) (first-even '(1 3))))

;;; Fascicle 2.3: that parameter outside
;; want: ERR
(define-syntax-parameter leave (erroneous-syntax "leave stands outside of proc"))
(write (leave 1))

;;; Fascicle 2.4: a keyword as a reference, an assignment and a call
;; want: (reference (assignment 1) (combination 2 3))
(define-syntax how
  (make-variable-transformer
    (lambda (s) (syntax-case s (set!) (id (identifier? #'id) #''reference) ((set! _ v) #''(assignment v)) ((_ . r) #''(combination . r))))))
(write (list how (set! how 1) (how 2 3)))

;;; Fascicle 2.5: a property belongs to a name and not to its binding
;; want: (#t yes #f)
;; chez: ERR
(import (rename (only (scheme base) cons) (cons make-pair)))
(define-syntax marked? (erroneous-syntax "only the key of a property"))
(define-property make-pair marked? 'yes)
(define-syntax ask
  (lambda (s) (syntax-case s () ((_ x y) #`(list #,(datum->syntax #'x (free-identifier=? #'x #'y)) '#,(datum->syntax #'x (identifier-property #'x #'marked?))
    '#,(datum->syntax #'x (identifier-property #'y #'marked?)))))))
(write (ask make-pair cons))

;;; Fascicle 2.6: the program defines a core form's name as a variable
;; want: 4
; The draft leaves this and the next one undefined. In the plan a program goes form by form, so a name can change its meaning.
(define define 3)
(write (+ define 1))

;;; Fascicle 2.6: and inside a `begin`
;; want: (1 2)
(begin (define begin list))
(write (begin 1 2))

;;; Fascicle 2.6: a body's procedure assigns a variable defined below it
;; want: (1 2)
(define (counter) (define (up) (set! n (+ n 1)) n) (define n 0) up)
(write (let* ((c (counter)) (x (c))) (list x (c))))

;;; Fascicle 3.1: two generated identifiers of one name
;; want: (#f #t #t)
;; chez: ERR
; They are not `bound-identifier=?`. They are `free-identifier=?`, since neither is bound and the names are the same.
(define-syntax m
  (lambda (s)
    (let ((a (generate-identifier 'x)) (b (generate-identifier 'x)))
      (datum->syntax #'here (list #'list (bound-identifier=? a b) (free-identifier=? a b) (eq? (syntax->datum a) (syntax->datum b)))))))
(write (m))

;;; Fascicle 3.1: one binding under two imported names
;; want: (#t #f)
(import (rename (scheme base) (else otherwise)))
(define-syntax same? (lambda (s) (syntax-case s () ((_ a b) (free-identifier=? #'a #'b) #'#t) ((_ a b) #'#f))))
(write (list (same? else otherwise) (let ((else 1)) (same? else otherwise))))

;;; Fascicle 3.1: a bound name and a generated one
;; want: #f
(define-syntax m (lambda (s) (let ((x 1)) (if (free-identifier=? #'x (generate-identifier 'x)) #'#t #'#f))))
(write (m))

;;; Fascicle 3.2: a keyword that stands for a procedure of the same name
;; want: 0
(write (let-syntax ((car (lambda (s) (quote-syntax car)))) ((car) '(0))))

;;; Fascicle 3.2: what a transformer quotes is not caught at the use
;; want: foo
(write (let-syntax ((say (lambda (s) (quote-syntax (quote foo))))) (let ((quote (lambda (x) 'bar))) (say))))

;;; Fascicle 3.2: a macro that binds a name for its use, built from raw lists
;; want: 3
(define-syntax escaping
  (lambda (s)
    (let ((d (unwrap-syntax s)))
      `(,(quote-syntax call-with-current-continuation) (,(quote-syntax lambda) (,(datum->syntax (car d) 'out)) . ,(cdr d))))))
(write (escaping (for-each (lambda (n) (if (odd? n) (out n))) '(2 3 4 5)) 'none))

;;; Fascicle 3.2: that macro inside another one binds the name for that one alone
;; want: program
(define-syntax escaping
  (lambda (s)
    (let ((d (unwrap-syntax s)))
      `(,(quote-syntax call-with-current-continuation) (,(quote-syntax lambda) (,(datum->syntax (car d) 'out)) . ,(cdr d))))))
(define-syntax quietly (syntax-rules () ((_ b0 b ...) (escaping (out (let () b0 b ...))))))
(write (let ((out (lambda (x) 'program))) (quietly (out 'macro))))

;;; Fascicle 4.6: a transformer looks into its clauses
;; want: ERR
(define-syntax only-symbols
  (lambda (s)
    (syntax-case s ()
      ((_ k (d e) ...)
       (let check ((ds #'(d ...)))
         (cond ((null? ds) #'(case k ((d) e) ...))
               ((symbol? (syntax->datum (car ds))) (check (cdr ds)))
               (else (syntax-violation 'only-symbols "no symbol" s (car ds)))))))))
(write (only-symbols 'a (a 1) ("b" 2)))

;;; Fascicle 4.6: and finds nothing wrong
;; want: 1
(define-syntax only-symbols
  (lambda (s)
    (syntax-case s ()
      ((_ k (d e) ...)
       (let check ((ds #'(d ...)))
         (cond ((null? ds) #'(case k ((d) e) ...))
               ((symbol? (syntax->datum (car ds))) (check (cdr ds)))
               (else (syntax-violation 'only-symbols "no symbol" s (car ds)))))))))
(write (only-symbols 'a (a 1) (b 2)))

;;; Fascicle 4.6: `datum->syntax` with the keyword of the use, in `quasisyntax` and in `with-syntax`
;; want: (1 2)
(define-syntax with-out-1 (lambda (s) (syntax-case s () ((k b ...) #`(call-with-current-continuation (lambda (#,(datum->syntax #'k 'out)) b ...))))))
(define-syntax with-out-2
  (lambda (s) (syntax-case s () ((k b ...) (with-syntax ((o (datum->syntax #'k 'out))) #'(call-with-current-continuation (lambda (o) b ...)))))))
(write (list (with-out-1 (out 1) 3) (with-out-2 (out 2) 3)))

;;; Fascicle 4.6: a macro that looks for a procedure's name in its argument
;; want: ((each 1 2) (all (map 1)) proc)
(define-syntax join
  (lambda (s)
    (syntax-case s (map) ((_ (map f l ...)) #'(list 'each l ...)) ((_ l) #'(list 'all l)) (id (identifier? #'id) #''proc))))
(write (list (join (map car 1 2)) (let ((map (lambda (x) (list 'map x)))) (join (map 1))) join))

;;; Fascicle 5: an exchange beside a variable named like the macro's own
;; want: (38 37)
(define-syntax swap! (syntax-rules () ((_ a b) (let ((temp a)) (set! a b) (set! b temp)))))
(define temp 37)
(define other 38)
(swap! other temp)
(write (list temp other))

;;; Fascicle 5: where the use forbids a keyword that the macro needs
;; want: (2 1)
;; chez: ERR
; Chez has no `erroneous-syntax`.
(define-syntax swap! (syntax-rules () ((_ a b) (let ((temp a)) (set! a b) (set! b temp)))))
(write (let ((x 1) (y 2)) (let-syntax ((let (erroneous-syntax "no let here"))) (swap! x y)) (list x y)))

;;; Fascicle 5: operands from the left, with names that a helper macro collects
;; want: (1 2 3)
(define-syntax in-order (syntax-rules () ((_ x ...) (in-order* (x ...) ()))))
(define-syntax in-order*
  (syntax-rules () ((_ (x . more) (done ...)) (in-order* more (done ... (t x)))) ((_ () ((t x) ...)) (let* ((t x) ...) (list t ...)))))
(define n 0)
(define (next) (set! n (+ n 1)) n)
(write (in-order (next) (next) (next)))

;;; Fascicle 5: a constant is an identifier macro over a private variable
;; want: 3
(define-syntax constant (syntax-rules () ((_ n v) (begin (define private v) (define-syntax n (identifier-syntax private))))))
(constant three 3)
(define private 4)
(write three)

;;; Fascicle 5: and cannot be assigned
;; want: ERR
(define-syntax constant (syntax-rules () ((_ n v) (begin (define private v) (define-syntax n (identifier-syntax private))))))
(constant three 3)
(set! three 4)
(write three)

;;; Fascicle 5: a library exports a place that looks like a variable
;; want: (first second)
(define-library (place) (export here) (import (scheme base) (rnrs syntax-case))
  (begin (define contents (vector 'first))
         (define-syntax here (identifier-syntax (_ (vector-ref contents 0)) ((set! _ v) (vector-set! contents 0 v))))))
(import (place))
(write (let ((old here)) (set! here 'second) (list old here)))

;;; Fascicle 5: `syntax-error` for a use that no rule should fit
;; want: ERR
(define-syntax bind1
  (syntax-rules () ((_ ((x . y) v) b) (syntax-error "an identifier is needed" (x . y))) ((_ (x v) b) ((lambda (x) b) v))))
(write (list (bind1 (a 1) a) (bind1 ((a b) 1) 2)))

;;; Fascicle A.1: a transformer over plain data
;; want: caught
(define-library (plain) (export plain) (import (scheme base) (rnrs syntax-case))
  (begin (define (plain f) (lambda (s) (syntax-case s () ((k . r) (datum->syntax #'k (f (syntax->datum s)))))))))
(import (plain))
(define-syntax bind-it (plain (lambda (d) (list 'let (list (list 'it (cadr d))) (list-ref d 2)))))
(define it 'missed)
(write (bind-it 'caught it))

;;; Fascicle A.2: explicit renaming
;; want: ((1 2) yes no)
(define-library (renaming) (export er) (import (scheme base) (rnrs syntax-case))
  (begin
    (define (open x) (syntax-case x () ((a . b) (cons (open #'a) (open #'b))) (id (identifier? #'id) #'id) (_ (syntax->datum x))))
    (define (close k x) (cond ((pair? x) (cons (close k (car x)) (close k (cdr x)))) ((identifier? x) x) (else (datum->syntax k x))))
    (define-syntax er
      (lambda (s)
        (syntax-case s ()
          ((k f)
           #'(let ((g f))
               (lambda (s) (syntax-case s () ((m . _) (close #'m (g (open s) (lambda (n) (datum->syntax #'k n)) (lambda (x y) (free-identifier=? x y))))))))))))))
(import (renaming))
(define-syntax pair-up (er (lambda (form rename same?) (list (rename 'let) (list (list (rename 't) (cadr form))) (list (rename 'list) (rename 't) (list-ref form 2))))))
(define-syntax else? (er (lambda (form rename same?) (if (same? (cadr form) (rename 'else)) (list (rename 'quote) 'yes) (list (rename 'quote) 'no)))))
(write (let ((t 2) (list vector)) (cons (pair-up 1 t) (cons (else? else) (cons (let ((else 1)) (else? else)) '())))))

; ======== Where Racket and Chez part: the six cases of the plan

;;; part 1: templates of two procedures in one call
;; want: captured
(define-library (ref) (export ref) (import (scheme base) (rnrs syntax-case)) (begin (define (ref) #'t)))
(import (ref))
(define t 'outer)
(define-syntax m (lambda (s) #`(let ((t 'captured)) #,(ref))))
(write (m))

;;; part 2: a template written by a macro used inside the transformer
;; want: outer
(define t 'outer)
(define-syntax m
  (lambda (s)
    (define-syntax ref (syntax-rules () ((_) #'t)))
    #`(let ((t 'captured)) #,(ref))))
(write (m))

;;; part 3: a template's name under a variable of the transformer
;; want: ERR
; The name means the transformer's variable, which does not exist at run time. Racket answers 1.
(define x 1)
(define-syntax m (lambda (s) (let ((x 2)) #'x)))
(write (m))

;;; part 4: two uses in the body that defines the macro
;; want: #t
; In Racket each use leaves a scope of its own on the identifier.
(define-syntax same
  (lambda (s)
    (define-syntax save (syntax-rules () ((_ x) #'x)))
    (if (bound-identifier=? (save v) (save v)) #'#t #'#f)))
(write (same))

;;; part 5: an identifier that one call keeps for the next
;; want: outer
;; chez: inner
; Chez's one start for all steps is taken off by the end of the second call, which is not the step that put it there.
(define v 'outer)
(define-syntax m
  (let ((kept #f))
    (lambda (s) (syntax-case s () ((_ x) (if kept #`(let ((x 'inner)) #,kept) (begin (set! kept #'x) #'#f)))))))
(m v)
(write (m v))

;;; part 6: an identifier of the use under a binder of a macro that the call defines
;; want: outer
; The call hands it over through a procedure, so that it is not in what the call returns. With one mark for the start and the end of a step,
; as in Racket, it would look like a part of the call's own template.
(define-library (hand) (export hand! handed) (import (scheme base))
  (begin (define place (vector #f)) (define (hand! x) (vector-set! place 0 x)) (define (handed) (vector-ref place 0))))
(import (hand))
(define t 'outer)
(define-syntax m
  (lambda (s)
    (syntax-case s ()
      ((_ x) (begin (hand! #'x) #'(let-syntax ((put (lambda (s) #`(let ((t 'inner)) #,(handed))))) (put)))))))
(write (m t))

;;; a name of the use under a binder of a macro that the macro defines
;; want: outer
(define t 'outer)
(define-syntax m (syntax-rules () ((_ x) (let-syntax ((put (syntax-rules () ((_) (let ((t 'inner)) x))))) (put)))))
(write (m t))
