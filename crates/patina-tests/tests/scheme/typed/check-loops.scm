;; Procedures without a type line, and loops, in the checker of `(patina typed)` (#1309).  Such a
;; procedure is read again at each call, and one that calls itself in rounds, until nothing changes.
;;
;; (good form ... value)   is accepted and gives the value.  With (car 5) at its end it is refused:
;;                         so the checker does not think that the end is never reached.
;; (bad form ...)          is refused, and an error when it runs.
;; (strict form ... value) is refused, although it runs: what the checker cannot see.
;; (refused form ...)      is refused, and does not run here, because it would not end.
;; (endless form ...)      is accepted, and what comes after it is never reached.  It does not run here.
;; (says (line ...) form ...)      what it prints.
(import (scheme base) (scheme write) (scheme cxr) (scheme lazy) (scheme case-lambda) (scheme eval)
        (srfi 64) (patina typed check))

(define env (environment '(scheme base) '(scheme char) '(scheme cxr) '(scheme lazy)
                         '(scheme case-lambda) '(scheme write) '(patina typed words)))
(define (run forms) (guard (e (#t 'an-error)) (eval (cons 'let (cons '() forms)) env)))
(define (printed forms)                 ; a list of lines
  (let ((out (open-output-string)))
    (parameterize ((current-output-port out)) (check-forms forms))
    (let ((in (open-input-string (get-output-string out))))
      (let next ((l '()))
        (let ((line (read-line in))) (if (eof-object? line) (reverse l) (next (cons line l))))))))
(define (accepted? forms)
  (parameterize ((current-output-port (open-output-string))) (check-forms forms)))
(define (outcome forms)
  (list (cond ((not (accepted? forms)) 'refused) ((end-seen? forms) 'accepted) (else 'end-not-seen))
        (run forms)))
(define (end-seen? forms)               ; the checker is the same everywhere, and that one is slow
  (cond-expand (patina-tree-walker #t) (else (not (accepted? (append forms '((car 5))))))))
(define (as-text x) (let ((out (open-output-string))) (write x out) (get-output-string out)))
(define-syntax good
  (syntax-rules ()
    ((_ form ... value)
     (test-equal (as-text '(form ...)) '(accepted value) (outcome '(form ...))))))
(define-syntax bad
  (syntax-rules ()
    ((_ form ...) (test-equal (as-text '(form ...)) '(refused an-error) (outcome '(form ...))))))
(define-syntax strict
  (syntax-rules ()
    ((_ form ... value)
     (test-equal (as-text '(form ...)) '(refused value) (outcome '(form ...))))))
(define-syntax refused
  (syntax-rules () ((_ form ...) (test-equal (as-text '(form ...)) #f (accepted? '(form ...))))))
(define-syntax endless
  (syntax-rules ()
    ((_ form ...)
     (test-equal (as-text '(form ...)) '(#t #t)
       (list (accepted? '(form ...))
             (equal? "   what comes after this is never reached"
                     (last-of (printed '(form ... (car 5))))))))))
(define (last-of l) (if (null? l) #f (list-ref l (- (length l) 1))))
(define-syntax says
  (syntax-rules ()
    ((_ (line ...) form ...) (test-equal (as-text '(form ...)) '(line ...) (printed '(form ...))))))

(test-begin "typed-check-loops")

(test-group "read again at each call"
  (good (define (twice f x) (f (f x)))
        (list (twice (lambda (n) (* n n)) 3) (twice (lambda (s) (string-append s "!")) "hey"))
        (81 "hey!!"))
  (bad (define (twice f x) (f (f x))) (twice (lambda (s) (string-length s)) "hey"))
  (good (define (add-one x) (+ x 1)) (add-one 1) 2)
  (bad (define (add-one x) (+ x 1)) (add-one 1) (add-one "a"))
  ;; with what is known at the call
  (good (define (size) (string-length name))
        (define name (car (list "abc" 'x)))
        (if (string? name) (size) 0)
        3)
  (bad (define (size) (string-length name)) (define name (car (list 'x "abc"))) (size))
  (good (define (first-of l) (if (pair? l) (car l) #f)) (+ 1 (first-of '(1 2))) 2)
  (bad (define (first-of l) (if (pair? l) (car l) #f)) (+ 1 (first-of '())))
  ;; and what it has seen is known after it
  (good (define (check x) (if (not (string? x)) (error "no string" x)))
        (define x (car (list "abc" 'x)))
        (check x)
        (string-length x)
        3)
  ;; arguments
  (bad (define (f x) x) (f))
  (bad (define (f x) x) (f 1 2))
  (bad (define (f x . more) x) (f))
  (good (define (f x . more) (if (null? more) x (car more))) (+ (f 1) (f 1 2)) 3)
  (bad (define (f x . more) (car more)) (f 1))
  (good (define (all . l) (apply + l)) (list (all) (all 1 2)) (0 3))
  (bad (define (all . l) (apply + l)) (all 1 "a"))
  (good (define f (case-lambda (() 1) ((x) (+ x 1)) ((x . l) l))) (list (f) (f 1) (f 1 2)) (1 2 (2)))
  (bad (define f (case-lambda (() 1) ((x) (+ x 1)))) (f "a"))
  (bad (define f (case-lambda (() 1) ((x) (+ x 1)))) (f 1 2))
  (says ("in (f 1)" "   this takes 0 arguments and gets 1") (define (f) 1) (f 1))
  (says ("in (f)" "   this takes 1 argument or more and gets 0") (define (f x . l) 1) (f))
  (says ("in (f 1 2)" "   this does not take 2 arguments")
        (define f (case-lambda (() 1) ((x) x))) (f 1 2))
  ;; a lambda that is called where it stands, or has a name in a let
  (good ((lambda (x) (+ x 1)) 5) 6)
  (bad ((lambda (x) (+ x 1)) "a"))
  (good (let ((g (lambda (x) (+ x 1)))) (g (g 1))) 3)
  (bad (let ((g (lambda (x) (+ x 1)))) (g "a")))
  (good (let ((g (lambda (x) x))) (string-append (g "a") (number->string (g 1)))) "a1")
  (good (define (f x) (define (g y) (+ x y)) (g 1)) (f 2) 3)
  (bad (define (f x) (define (g y) (+ x y)) (g 1)) (f "a"))
  ;; one that gives a procedure
  (good (define (compose f g) (lambda (x) (f (g x)))) ((compose car cdr) '(1 2 3)) 2)
  (good (define (compose f g) (lambda (x) (f (g x))))
        (map (compose (lambda (x) (+ x 1)) string-length) '("a" "bc"))
        (2 3))
  (bad (define (compose f g) (lambda (x) (f (g x)))) ((compose car car) '(1 2 3)))
  (good (define (adder n) (lambda (x) (+ x n))) (: inc (-> Integer Integer)) (define inc (adder 1))
        (inc 5)
        6)
  ;; what a call has made has no text here, and so it has to be right for everything
  (strict (define (ap f x) (f x)) (define (adder n) (lambda (x) (+ x n))) (ap (adder 1) 2) 3)
  (good (define (ap f x) (f x)) (define (keep n) (lambda (x) n)) (+ 1 (ap (keep 1) "a")) 2)
  (bad (define (ap f x) (f x)) (define (adder n) (lambda (x) (+ x n))) (ap (adder 1) "a"))
  (good (define (first-of . l) ((car l))) (first-of (lambda () 5) 6) 5)
  (bad (define (first-of . l) ((car l))) (first-of 6 (lambda () 5)))
  ;; another name for it
  (good (define (f x) (+ x 1)) (define g f) (g 1) 2)
  (bad (define (f x) (+ x 1)) (define g f) (g "a"))
  (refused (define g f) (define (f) 1) (g))
  (good (define (f x) (+ x 1)) (let ((g f)) (g 1)) 2)
  (refused (define (f x) (+ x 1)) (: g (-> Any Integer)) (define g f))
  (good (define (f x) 1) (: g (-> Any Integer)) (define g f) (g 'a) 1)
  (good (define (f x) x) (define g f) (+ 1 (g 5)) 6)
  (strict (define (f x) x) (: g (-> Any Any)) (define g f) (+ 1 (g 5)) 6)      ; the line is what counts
  (bad (define (h) (define (f) 5) (define g f) (set! g (lambda () "a")) (+ 1 (g))) (h))
  (refused (define (h) (let ((g f)) (g 1))) (h) (define (f x) x)))

(test-group "as a value"
  (good (define (add-one x) (+ x 1)) (map add-one '(1 2)) (2 3))
  (bad (define (add-one x) (+ x 1)) (map add-one '(1 "a")))
  (good (define (add-one x) (+ x 1)) (: f (-> (-> Integer Integer) Integer)) (define (f g) (g 1))
        (f add-one)
        2)
  (bad (define (add-one x) (+ x 1)) (: f (-> (-> String Any) Any)) (define (f g) (g "a")) (f add-one))
  (good (define (add x y) (+ x y)) (list (apply add '(1 2)) (vector-map add #(1) #(2))) (3 #(3)))
  (bad (define (add x y) (+ x y)) (apply add '(1 2 3)))
  ;; what is in a list has to be right for everything, if nobody has said what it will be given
  (good (define (five) 5) (define l (list five)) (+ 1 ((car l))) 6)
  (strict (define (add-one x) (+ x 1)) (define l (list add-one)) ((car l) 1) 2)
  (good (define (add-one x) (+ x 1)) (: l (List (-> Integer Integer))) (define l (list add-one))
        ((car l) 1)
        2)
  (good (define (f) 5) (define g f) (define l (list g)) (+ 1 ((car l))) 6)
  (good (define (f x) (car x)) (map f '()) ())
  (says ("f: in (+ x 1)"
         "   x is Any and has to be Number"
         "   nobody has said what x is: f needs a type line, such as (: f (-> ...))")
        (define (f x) (+ x 1)) (define l (list f)) (+ 1 ((car l) 1)) (string-length ((car (list f)) 1)))
  ;; a test does not hand it on to anybody, and so nobody has to know what it takes.  But where an Any
  ;; is wanted, code that is not checked can be behind it, and call it
  (strict (define (add-one x) (+ x 1)) (: f (-> Any Integer)) (define (f x) 1) (+ (f add-one) (add-one 1))
          3)
  (refused (define x (if g 1 2)) (define (g) 1) x)
  ;; that it is just being looked at for some type does not say what it does with anything
  (refused (believe call-it (-> Any Any))
           (: use (-> (-> (U Integer String) Boolean : String) Boolean))
           (define (use g) (g "a"))
           (define (p x) (if (string? x) (let ((q p)) (call-it q)) (+ x 1)) (string? x))
           (use p))
  (refused (believe call-it (-> Any Any))
           (: use (-> (-> (U Integer String) Boolean : String) Boolean))
           (define (use g) (g "a"))
           (define v 0)
           (define (h q) (call-it q))
           (define (p x) (if (string? x) (h p) (set! v x)) (string? x))
           (use p) (+ 1 v))
  (bad (define (g) 1) (procedure? g 1))
  (good (define (ap f x) (f x)) (ap (lambda (y) (ap (lambda (g) (g)) (lambda () (+ y 5)))) 1) 6)
  (good (define (five) 5) (: f (-> Any Integer)) (define (f x) 1) (+ (f five) (five)) 6)
  (refused (believe call-it (-> Any Any))
           (define (f) (define x 5) (define (g) (set! x "a")) (call-it g) (+ x 1))
           (f))
  (refused (define (f) (define x 5) (define (g) (set! x "a")) (ann g Any) (+ x 1)) (f))
  (refused (believe call-it (-> Any Any))
           (define (f) (define x 5) (define (g) (set! x "a")) (call-it (or g 1)) (+ x 1)) (f))
  (refused (believe call-it (-> Any Any))
           (define (f) (define x 5) (define (g) (set! x "a")) (call-it (cond (g) (else 1))) (+ x 1)) (f))
  (refused (believe call-it (-> Any Any))
           (define (f) (define x 5) (define (g) (set! x "a")) (cond (g => call-it) (else 1)) (+ x 1)) (f))
  (refused (believe call-it (-> Any Any))
           (define (f) (define x 5) (define (g) (set! x "a")) (case g ((1) 1) (else => call-it)) (+ x 1)) (f))
  (refused (believe call-it (-> Any Any)) (define (g) (+ y 1)) (define x (call-it (or g 1))) (define y 5))
  (good (define (add-one x) (+ x 1)) (: f (-> (-> Integer Integer) Integer)) (define (f g) (g 1))
        (f (or add-one add-one)) 2)
  (good (define (add-one x) (+ x 1)) (: f (-> Integer Integer)) (define f (cond (add-one) (else abs)))
        (f 1) 2)
  (refused (believe call-it (-> Any Any)) (define (g) (+ y 1)) (define x (call-it g)) (define y 5))
  (refused (believe call-it (-> Any Any)) (define (ap f a) (f a)) (ap call-it (lambda () (car 5))))
  (good (define (add-one x) (+ x 1)) (add-one 1) (procedure? add-one) #t)
  (good (define (maybe f x) (if f (f x) x)) (list (maybe #f 1) (maybe (lambda (x) (+ x 1)) 1)) (1 2))
  (good (define (run f) (if (procedure? f) (f) f)) (list (run 1) (run (lambda () 2))) (1 2))
  ;; a variable that is assigned holds other procedures at other times
  (good (define (f g) (set! g (lambda (x) "a")) (string-length (g 1))) (f (lambda (x) "bc")) 1)
  (strict (define (f g) (set! g (lambda (x) (+ x 1))) (g 1)) (f (lambda (x) x)) 2)
  (bad (define (f g) (let ((r (g 1))) (set! g (lambda (x) "a")) (+ r (g 1)))) (f (lambda (x) 5)))
  (good (define (f g) (define (h) (g 1)) (h)) (f (lambda (x) (+ x 1))) 2)
  (bad (let ((f (lambda () 5))) (set! f (lambda () "a")) (+ 1 (f))))
  (bad (define (g) (define (f) 5) (set! f (lambda () "a")) (+ 1 (f))) (g))
  (bad (let ((f (lambda () 5))) (define (g) (f)) (set! f (lambda () "a")) (+ 1 (g))))
  (refused (define (f) 5) (set! f (lambda () "a")) (+ 1 (f))))

(test-group "when it runs"
  (good (define (f) (g)) (define (g) 5) (f) 5)
  (refused (define (f) (g)) (define x (f)) (define (g) 5) x)
  (refused (define (f) y) (define x (f)) (define y 5) x)
  (good (define (f) y) (define y 5) (define x (f)) x 5)
  (refused (define (f) y) (define x (map (lambda (x) (f)) '(1))) (define y 5) x)
  (refused (define (f) y) (define x (list 1 (f))) (define y 5) x)
  (good (: h (-> Integer)) (define (h) (f)) (define (f) y) (define y 5) (h) 5)
  (refused (: h (-> Integer)) (define (h) (f)) (define (f) y) (define x (h)) (define y 5) x)
  ;; an argument is needed now, also if it is a procedure and nothing is done with it
  (refused (define x (let ((h (lambda (g) (list g)))) (h g))) (define (g) 1) ((car x)))
  (refused (define (h k) 1) (define x (h g)) (define (g) 1))
  (refused (define (h j k) 1) (define x (h (raise 1) g)) (define (g) 1))
  (good (define (h k) 1) (define (f) (h g)) (define (g) 1) (f) 1)
  (refused (define (h k) 1) (define (f) (h g)) (define x (f)) (define (g) 1))
  ;; it is only in a list, but its type is needed now
  (strict (define (f) y) (define l (list f)) (define y 5) ((car l)) 5)
  (good (define (f) (define (g) x) (define x 5) (g)) (f) 5)
  (refused (define (f) (define (g) x) (define y (g)) (define x 5) y) (f)))

(test-group "nobody calls it"
  (says ("f: in (+ x 1)"
         "   x is Any and has to be Number"
         "   nobody has said what x is: f needs a type line, such as (: f (-> ...))")
        (define (f x) (+ x 1)))
  (good (define (helper x) (+ x 1)) (define (main) (helper 1)) 5 5)
  (good (define (a x) (b x)) (define (b x) (if (pair? x) (a (cdr x)) x)) 5 5)
  (refused (define (a x) (b x)) (define (b x) (a (+ x 1))))
  (strict (define (f) (define (g) (car 5)) 1) (f) 1)
  (strict (let ((g (lambda (x) (+ x 1)))) 1) 1)
  (good (define (f l) (define (g x) (+ x 1)) (if (null? l) 0 (g 1))) (list (f '()) (f '(1))) (0 2))
  (good (define (f k x) (if (null? x) 0 (k x))) (f (lambda (x) (+ x 1)) '()) 0)
  (strict (let ((n 0)) (let ((g (lambda () (set! n "a") (+ n 1)))) n)) 0)
  ;; nobody has read (clobber!), because the mistake in front of its call ends the look.  It is looked
  ;; at in the end, and only then it turns out that somebody assigns x
  (says ("f: in (car i)"
         "   I do not know i - it is no variable here"
         "   if it comes from a library, say what it takes and gives: (believe i (-> ...))"
         "f: in (car (cdr (map (lambda (y) (set! x #f)) '(1))))"
         "   (cdr (map (lambda (y) (set! x #f)) '(1))) can be '() and has to be (Pairof Any Any)")
        (define (f)
          (define x 5)
          (define (clobber!) (car (cdr (map (lambda (y) (set! x #f)) '(1)))))
          (car i)
          (clobber!)
          x)
        (f)))

(test-group "loops"
  (good (let loop ((i 0)) (if (< i 5) (loop (+ i 1)) i)) 5)
  (bad (let loop ((i 0)) (if (< i 5) (loop (+ i 1)) (car i))))
  (good (: largest (-> (Listof Real) (U Real #f)))
        (define (largest numbers)
          (let loop ((l numbers) (best #f))
            (if (null? l) best
                (loop (cdr l) (if (or (not best) (< best (car l))) (car l) best)))))
        (list (largest '(3 1/2 5)) (largest '()))
        (5 #f))
  (bad (: largest (-> (Listof Real) Real))
       (define (largest numbers)
         (let loop ((l numbers) (best #f))
           (if (null? l) best
               (loop (cdr l) (if (or (not best) (< best (car l))) (car l) best)))))
       (+ 1 (largest '())))
  ;; the first round does not show it
  (bad (let loop ((i 0) (x 1)) (if (= i 3) x (loop (+ i 1) (if (= i 1) "a" (+ x 1))))))
  (bad (let loop ((i 0) (x 1) (y 1)) (if (= i 4) (+ x 1) (loop (+ i 1) y (if (= i 1) "a" y)))))
  (bad (let loop ((i 0) (a 1) (b 1) (c 1) (d 1))
         (if (= i 9) (+ a 1) (loop (+ i 1) b c d (if (= i 1) 'x d)))))
  ;; nor does the type of the value
  (bad (define (f n) (if (= n 0) "a" (let ((r (f (- n 1)))) (if (= n 3) (+ r 1) r)))) (f 3))
  (bad (+ 1 (let loop ((i 0)) (if (= i 3) "a" (loop (+ i 1))))))
  (bad (let loop ((i 0)) (if (= i 3) "a" (begin (+ 1 (loop (+ i 1))) 5))))
  (good (let loop ((l '(4 5 6))) (if (null? l) 0 (+ 1 (loop (cdr l))))) 3)
  (good (let loop ((l '(1 2 3)) (out '())) (if (null? l) out (loop (cdr l) (cons (car l) out)))) (3 2 1))
  (bad (let loop ((l '(1 2 3)) (out '())) (if (null? l) (vector-ref out 0) (loop (cdr l) (cons (car l) out)))))
  (good (let loop ((i 0) (k #f)) (if (= i 2) (if k (k) 0) (loop (+ i 1) (lambda () 5)))) 5)
  (good (let loop ((i 0) (q #f)) (if (= i 3) (if q (+ 1 (cadr (car q))) 0) (loop (+ i 1) (list (list i i)))))
        3)
  ;; it hands a value on, from each variable to the one before it
  (good (let loop ((i 0) (a 1) (b 1) (c 1) (d 1) (e 1) (f 1) (g 1) (h 1) (j 1) (k 1) (l 1) (m 1))
          (if (= i 20) (if (string? a) 0 a) (loop (+ i 1) b c d e f g h j k l m (if (= i 1) "a" m))))
        0)
  (bad (let loop ((i 0) (a 1) (b 1) (c 1) (d 1) (e 1) (f 1) (g 1) (h 1) (j 1) (k 1) (l 1) (m 1))
         (if (= i 20) (+ a 1) (loop (+ i 1) b c d e f g h j k l m (if (= i 1) "a" m)))))
  ;; it starts with a large type
  (good (let loop ((l '(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30)) (i 0))
          (if (= i 2) (car l) (loop (cons "a" l) (+ i 1))))
        "a")
  (good (define (subsets l)
          (if (null? l) (list '())
              (let ((r (subsets (cdr l)))) (append r (map (lambda (s) (cons (car l) s)) r)))))
        (length (subsets '(1 2 3)))
        8)
  (good (define (split l)
          (if (or (null? l) (null? (cdr l))) (values l '())
              (let-values (((a b) (split (cddr l)))) (values (cons (car l) a) (cons (cadr l) b)))))
        (let-values (((a b) (split '(1 2 3)))) (+ (apply + a) (apply * b)))
        6)
  (bad (define (split l)
         (if (or (null? l) (null? (cdr l))) (values l '())
             (let-values (((a b) (split (cddr l)))) (values (cons (car l) a) (cons (cadr l) b)))))
       (let-values (((a b) (split '(1 2 3)))) (string-length (apply + a))))
  (bad (define (two-or-three n)
         (cond ((= n 0) (values 1 2)) ((= n 1) (values 1 2 3)) (else (two-or-three (- n 2)))))
       (let-values (((a b) (two-or-three 5))) (+ a b)))
  (good (: group-by (All (K A) (-> (-> A K) (Listof A) (Listof (Pairof K (Listof A))))))
        (define (group-by key l)
          (let loop ((l l) (groups '()))
            (if (null? l) groups
                (let* ((k (key (car l))) (old (assoc k groups)))
                  (loop (cdr l)
                        (if old
                            (map (lambda (g) (if (eq? g old) (cons k (cons (car l) (cdr g))) g)) groups)
                            (cons (list k (car l)) groups)))))))
        (group-by even? '(1 2 3 4))
        ((#t 4 2) (#f 3 1)))
  (says ("in (car 5)"
         "   5 has to be (Pairof Any Any)"
         "in (car 6)"
         "   6 has to be (Pairof Any Any)")
        (list (let loop ((i 0)) (if (= i 3) (car 5) (loop (+ i 1)))) (car 6)))
  (good (let loop () 5) 5)
  (bad (let loop ((i 0)) (loop)))
  (bad (let loop ((i 0)) (loop i 1)))
  (good (let loop ((i 0)) (define j (+ i 1)) (if (< j 5) (loop j) j)) 5)
  (good (let ((loop 5)) (let loop ((x loop)) x)) 5)
  (refused (let loop ((loop 5)) loop))
  ;; loops in loops
  (good (let outer ((i 0) (n 0))
          (if (= i 3) n (outer (+ i 1) (let inner ((j 0) (n n)) (if (= j i) n (inner (+ j 1) (+ n 1)))))))
        3)
  (bad (let outer ((i 0) (n 0))
         (if (= i 3) n
             (outer (+ i 1) (let inner ((j 0) (n n)) (if (= j i) (if (= i 1) "a" n) (inner (+ j 1) (+ n 1))))))))
  ;; variables that are assigned
  (good (let loop ((i 0)) (set! i (+ i 1)) (if (< i 5) (loop i) i)) 5)
  (bad (let loop ((i 0)) (if (eqv? i 0) (begin (set! i "a") (loop i)) (+ i 1))))
  (good (let ((n 0)) (let loop ((l '(1 2))) (if (pair? l) (begin (set! n (+ n (car l))) (loop (cdr l))))) n)
        3)
  (bad (let ((n 0)) (let loop ((l '(1 2))) (if (pair? l) (begin (set! n "a") (loop (cdr l))))) (+ n 1)))
  (refused (let loop ((i 0)) (set! loop (lambda (x) x)) (loop i)))
  ;; the loop itself as a value
  (good (define (leaves tree) (if (list? tree) (apply + (map leaves tree)) 1)) (leaves '(a (b (c)) d)) 4)
  (bad (define (leaves tree) (if (list? tree) (apply + (map leaves tree)) tree)) (leaves '(1 (b (c)) d)))
  (good (define (total t) (cond ((pair? t) (apply + (map total t))) ((number? t) t) (else 0)))
        (total '(1 (2 3) 4))
        10)
  (good (: leaves (-> Any Integer))
        (define (leaves t)
          (let ((n 0)) (let walk ((t t)) (if (list? t) (for-each walk t) (set! n (+ n 1)))) n))
        (leaves '(1 (2 3) 4))
        4)
  (good (: f (-> Any Any)) (define (f t) (let walk ((t t)) (if (list? t) (map walk t) 1)))
        (f '(1 (2 (3))))
        (1 (1 (1))))
  (good (define f (case-lambda (() (f 1)) ((x) x))) (+ 1 (f)) 2)
  ;; what is wanted here is a test, and what it says can only be found in the body
  (says ("p: in (q p)"
         "   p can call itself, so it needs a type line, such as (: p (-> ...))")
        (: q (-> (-> Any Any : Symbol) Boolean))
        (define (q p) #t)
        (define (p x) (if (list? x) (q p) (symbol? x)))
        (q p))
  ;; where it is mentioned in itself, it is some procedure, and nobody can call that
  (good (define (nest n) (list (list n nest))) (car (car (nest 3))) 3)
  (good (define (nest n) (if n (list nest) 5)) ((car (nest 1)) #f) 5)
  (strict (define (nest n) (if n (list nest) 5)) (+ 1 ((car (nest 1)) #f)) 6)
  (good (let loop ((i 0)) (if (eqv? i 0) (procedure? loop) (loop i))) #t)
  (good (let loop ((i 0)) (if (eq? loop loop) i (loop i))) 0)
  (says ("in (= i 3)"
         "   i is Any and has to be Number"
         "   nobody has said what i is: loop needs a type line, such as (: loop (-> ...)) at the start of the loop"
         "in (+ i 1)"
         "   i is Any and has to be Number"
         "   nobody has said what i is: loop needs a type line, such as (: loop (-> ...)) at the start of the loop")
        (let loop ((i 0)) (if (= i 3) (list loop) (loop (+ i 1)))))
  (says ("in (+ x 1)"
         "   x is Any and has to be Number"
         "   nobody has said what x is: say what the procedure takes and gives, with (ann (lambda ...) (-> ...))")
        (let loop ((i 0)) (if (eqv? i 0) (list loop (lambda (x) (+ x 1))) (loop i))))
  (good (let loop ((i 0)) (: loop (-> Integer (List Procedure))) (if (= i 3) (list loop) (list (car (loop (+ i 1))))))
        (procedure? 5) #f))

(test-group "a procedure that calls itself, or another one that calls it"
  (good (define (f n) (if (eqv? n 0) 0 (f 0))) (f 5) 0)
  (good (define (fact n) (if (= n 0) 1 (* n (fact (- n 1))))) (fact 5) 120)
  (bad (define (fact n) (if (= n 0) "1" (* n (fact (- n 1))))) (fact 5))
  (good (define (e? n) (if (= n 0) #t (o? (- n 1)))) (define (o? n) (if (= n 0) #f (e? (- n 1)))) (e? 5) #f)
  (bad (define (e? n) (if (= n 0) "a" (o? (- n 1)))) (define (o? n) (if (= n 0) 5 (e? (- n 1))))
       (+ 1 (e? 4)))
  (bad (define (e? n) (if (= n 0) "a" (o? (- n 1)))) (define (o? n) (if (= n 0) 5 (e? (- n 1))))
       (string-length (e? 5)))
  (good (define (f x) (g x)) (define (g x) (if x 5 (f 1))) (list (f 1) (f #f)) (5 5))
  (good (define (my-map f l) (if (null? l) '() (cons (f (car l)) (my-map f (cdr l)))))
        (list (apply + (my-map string-length '("a" "bc"))) (my-map (lambda (x) (+ x 1)) '(1 2)))
        (3 (2 3)))
  (bad (define (my-map f l) (if (null? l) '() (cons (f (car l)) (my-map f (cdr l)))))
       (my-map string-length '("a" b)))
  ;; another procedure at each call
  (good (define (f l k) (if (null? l) (k '()) (f (cdr l) (lambda (r) (k (cons (car l) r))))))
        (f '(1 2) (lambda (x) x))
        (1 2))
  (bad (define (f n g) (if (= n 0) (+ 1 (g)) (f (- n 1) (lambda () "a")))) (f 2 (lambda () 5)))
  (bad (define (f n g) (if (= n 0) (g 1) (f (- n 1) car))) (f 2 (lambda (x) x)))
  ;; the same lambda, and other values in it
  (bad (define (f n g) (if (= n 0) (+ 1 (g)) (f (- n 1) (let ((x (if (= n 1) "a" n))) (lambda () x)))))
       (f 2 (lambda () 5)))
  (bad (define (keep v) (lambda (h) (if h (h #f) v)))
       (define (both a b) (+ ((keep a) (keep b)) 1))
       (both 1 "a"))
  ;; it hands itself on
  (good (define (f g n) (if (= n 0) 5 (g g (- n 1)))) (f f 3) 5)
  (bad (define (f g n) (if (= n 0) (car n) (g g (- n 1)))) (f f 3))
  (endless (define (w x) (x x)) (w w))
  (endless (let loop ((i 0)) (loop (+ i 1))))
  (refused (define (f x) (f (list x))) (f 1))
  (endless (define (f . l) (apply f 1 l)) (f))
  (endless (define (f g) (f (lambda (x) (g x)))) (f car))
  (good (define (count . l) (if (null? l) 0 (+ 1 (apply count (cdr l))))) (count 1 2 3) 3))

;; A procedure is called again by what it was given.  With another procedure that is another call, and
;; it is read for itself.  With the same one it goes in rounds, and in each of them the first call
;; counts again.
(test-group "a call inside of what is given to a call"
  (bad (define (call f) (f)) (call (lambda () (string-length (call (lambda () 5))))))
  (good (define (call f) (f)) (call (lambda () (string-length (call (lambda () "abc"))))) 3)
  (bad (define (with name thunk) (let ((r (thunk))) (string-length name) r))
       (with "a" (lambda () (string-append "x" (with "b" (lambda () 5))))))
  (good (define (with name thunk) (let ((r (thunk))) (string-length name) r))
        (with "a" (lambda () (string-append "x" (number->string (with "b" (lambda () 5))))))
        "x5")
  (bad (define (twice f x) (f (f x))) (twice (lambda (y) (string-length (twice (lambda (z) z) y))) 1))
  (bad (define (bind m f) (if m (f m) #f)) (bind 1 (lambda (x) (string-length (bind x (lambda (y) y))))))
  (good (define (bind m f) (if m (f m) #f)) (bind 1 (lambda (x) (bind x (lambda (y) (+ x y))))) 2)
  (bad (define (f k) (k)) (define (g) (string-length (f (lambda () 5)))) (f g))
  (bad (define (call k) (k)) (define (t) (call (lambda () (call (lambda () 5))))) (string-length (call t)))
  (good (define (call k) (k)) (define (t) (call (lambda () (call (lambda () 5))))) (+ 1 (call t)) "x" "x")
  (bad (define (call f) (f))
       (define (h n) (if (= n 0) "a" (string-length (call (lambda () (h (- n 1)))))))
       (h 2))
  (good (define (call f) (f))
        (define (h n) (if (= n 0) 0 (+ 1 (call (lambda () (h (- n 1)))))))
        (h 2)
        2)
  (good (define (each f l) (if (null? l) '() (cons (f (car l)) (each f (cdr l)))))
        (each (lambda (x) (each (lambda (y) y) '(1 2))) '(1 2))
        ((1 2) (1 2)))
  (bad (define (each f l) (if (null? l) '() (cons (f (car l)) (each f (cdr l)))))
       (each (lambda (x) (string-length (each (lambda (y) y) '(1 2)))) '(1 2)))
  (bad (define (each f l) (if (null? l) '() (cons (f (car l)) (each f (cdr l)))))
       (map (lambda (l) (string-length (car l))) (each (lambda (x) (each (lambda (y) y) '(1 2))) '(1 2))))
  ;; the same lambda each time, and each time it is another procedure
  (bad (define (run k n) (if (= n 0) (k) (run (lambda () (string-length (k))) (- n 1)))) (run (lambda () 5) 1))
  (bad (define (run k n) (if (= n 0) (k) (run (lambda () (string-length (k))) (- n 1))))
       (run (lambda () "abc") 2))
  (good (define (run k n) (if (= n 0) (k) (run (lambda () (+ 1 (k))) (- n 1)))) (run (lambda () 5) 2) 7)
  (bad (define (go k n) (if (= n 0) (+ 1 (k 5)) (go (lambda (x) "a") (- n 1)))) (go (lambda (x) x) 1))
  (bad (define (go k n) (if (= n 0) (k 5) (go (lambda (x) (go (lambda (y) "a") 0)) (- n 1))))
       (+ 1 (go (lambda (x) x) 1)))
  (bad (define (f k) (g (lambda () (k)))) (define (g k) (if (pair? '()) (f (lambda () (k))) (k)))
       (string-length (f (lambda () 5)))))

(test-group "do, letrec and letrec*"
  (good (do ((i 0 (+ i 1)) (l '() (cons i l))) ((= i 3) l)) (2 1 0))
  (bad (do ((i 0 (+ i 1)) (l '() (cons i l))) ((= i 3) (car (car l)))))
  (good (do ((v (make-vector 3 0)) (i 0 (+ i 1))) ((= i 3) v) (vector-set! v i i)) #(0 1 2))
  (bad (do ((v (make-vector 3 0)) (i 0 (+ i 1))) ((= i 3) v) (vector-set! v "a" i)))
  (bad (let ((i 1)) (do ((i "a" i) (j i (+ i 1))) ((= j 5) j))))
  (good (let ((x 5)) (do ((x 0 (+ x 1)) (y x y)) ((= x 2) y))) 5)
  (good (begin (do ((i 0 (+ i 1))) ((= i 3))) 5) 5)
  (bad (+ 1 (do ((i 0 (+ i 1))) ((= i 3) "a"))))
  (good (do ((i 0 (+ i 1)) (n 0 (do ((j 0 (+ j 1)) (n n (+ n 1))) ((= j i) n)))) ((= i 3) n)) 3)
  (refused (do ((i 0 (+ i 1))) ((= i 5) (define x 1) x)))
  (refused (do ((i 0 1 2)) (#t)))
  (refused (do ((i 0 1)) ()))
  (refused (do ((i 0 1) (i 0 1)) (#t)))
  ;; a complaint shows what is written there, and not what it has been made into
  (says ("in (do ((i 0 (+ i 1)) (x 1 (list x))) ((= i 5) x))"
         "   the type of this grows and grows: give it a name with define-type, and say it with ann or a type line")
        (do ((i 0 (+ i 1)) (x 1 (list x))) ((= i 5) x)))
  (good (letrec ((e? (lambda (n) (if (= n 0) #t (o? (- n 1))))) (o? (lambda (n) (if (= n 0) #f (e? (- n 1))))))
          (e? 4))
        #t)
  (bad (letrec ((f (lambda (n) (if (= n 0) "a" (f (- n 1)))))) (+ 1 (f 3))))
  (good (letrec* ((a 1) (b (+ a 1))) (list a b)) (1 2))
  (refused (letrec ((a 1) (b (+ a 1))) (list a b)))
  (refused (letrec* ((b (+ a 1)) (a 1)) (list a b)))
  (refused (letrec ((a (f)) (f (lambda () 1))) a))
  (refused (letrec ((a 1) (b `#(,a))) b))         ; #1502
  (good (letrec ((f (ann (lambda (n) (if (= n 0) m (f (- n 1)))) (-> Integer Integer))) (m 7)) (f 3)) 7)
  (refused (letrec ((a (ann (f) Integer)) (f (lambda () 1))) a))
  (good (letrec ((f (lambda (n) (+ n 1)))) (: f (-> Integer Integer)) (define x 5) (f x)) 6)
  (good (letrec ((x 1)) (set! x "a") (string? x)) #t))

(test-group "type lines in a loop"
  (good (define-type Wrapped (U String (List Wrapped)))
        (: wrap (-> Natural Any))
        (define (wrap n)
          (let loop ((i 0) (x "core")) (: x Wrapped) (if (= i n) x (loop (+ i 1) (list x)))))
        (wrap 3)
        ((("core"))))
  (good (define-type Wrapped (U String (List Wrapped)))
        (: depth (-> Wrapped Natural))
        (define (depth w)
          (let loop ((w w) (n 0))
            (: loop (-> Wrapped Natural Natural))
            (if (string? w) n (loop (car w) (+ n 1)))))
        (depth '((("core"))))
        3)
  (strict (let loop ((i 0) (x 'a)) (: x Symbol) (if (= i 1) 0 (loop (+ i 1) "s"))) 0)
  (strict (let loop ((i 0) (x "a")) (: x Symbol) (if (= i 1) 0 (loop (+ i 1) 's))) 0)
  (strict (let loop ((i 0) (out '())) (: loop (-> Integer String Any)) (if (= i 1) out (loop (+ i 1) '())))
          ())
  (strict (let loop ((i 0)) (: loop (-> Integer String)) (if (= i 1) i (loop (+ i 1)))) 1)
  (refused (let loop ((i 0)) (: j Integer) (if (= i 1) i (loop (+ i 1)))))
  (refused (let loop ((i 0)) (: i Integer) (: i Real) (if (= i 1) i (loop (+ i 1)))))
  (refused (let loop ((i 0)) (: i Intger) (if (= i 1) i (loop (+ i 1)))))
  (good (let loop ((x 0) (n 0)) (: x (U Integer Null)) (if (= n 2) x (loop '() (+ n 1)))) ())
  (good (let loop ((f car) (n 0)) (: f (-> (Pairof Integer Any) Any)) (if (= n 1) (f '(5 6)) (loop cdr (+ n 1))))
        (6))
  (good (let loop ((f (lambda (x) x)) (n 0)) (: f (-> Integer Integer))
          (if (= n 1) (f 5) (loop (lambda (x) (+ x 1)) 1)))
        6)
  (strict (let loop ((f (lambda (x) "a")) (n 0)) (: f (-> Integer Integer)) (if (= n 1) 5 (loop (lambda (x) x) 1)))
          5)
  (bad (let loop ((f vector->list) (n 0)) (: f (-> (Vectorof Any) Any)) (if (= n 1) (f #(5)) (loop car 1)))))

(test-group "the programs of the issue: type lines of procedures, and none inside"
  (good (: sort! (-> (Vectorof Real) Void))
        (define (sort! v)               ; insertion sort
          (do ((i 1 (+ i 1))) ((>= i (vector-length v)))
            (let ((x (vector-ref v i)))
              (let loop ((j i))
                (if (and (> j 0) (< x (vector-ref v (- j 1))))
                    (begin (vector-set! v j (vector-ref v (- j 1))) (loop (- j 1)))
                    (vector-set! v j x))))))
        (: v (Vectorof Real))
        (define v (vector 3 1/2 5 0 2))
        (sort! v)
        v
        #(0 1/2 2 3 5))
  (good (: heap-sort! (-> (Vectorof Real) Void))
        (define (heap-sort! v)
          (define (swap! i j)
            (let ((x (vector-ref v i))) (vector-set! v i (vector-ref v j)) (vector-set! v j x)))
          (define (sift! i n)
            (let* ((l (+ (* 2 i) 1)) (r (+ l 1))
                   (big (if (and (< l n) (> (vector-ref v l) (vector-ref v i))) l i))
                   (big (if (and (< r n) (> (vector-ref v r) (vector-ref v big))) r big)))
              (if (not (= big i)) (begin (swap! i big) (sift! big n)))))
          (define n (vector-length v))
          (do ((i (quotient n 2) (- i 1))) ((< i 0)) (sift! i n))
          (do ((end (- n 1) (- end 1))) ((<= end 0)) (swap! 0 end) (sift! 0 end)))
        (: v (Vectorof Real))
        (define v (vector 3 1/2 5 0 2 9 4))
        (heap-sort! v)
        v
        #(0 1/2 2 3 4 5 9))
  (good (: search (-> (Vectorof Integer) Integer (U Integer #f)))
        (define (search v x)
          (let loop ((lo 0) (hi (vector-length v)))
            (if (>= lo hi) #f
                (let* ((mid (quotient (+ lo hi) 2)) (y (vector-ref v mid)))
                  (cond ((= x y) mid) ((< x y) (loop lo mid)) (else (loop (+ mid 1) hi)))))))
        (list (search #(1 3 5 7) 5) (search #(1 3 5 7) 4))
        (2 #f))
  (bad (: search (-> (Vectorof Integer) Integer (U Integer #f)))
       (define (search v x)
         (let loop ((lo 0) (hi (vector-length v)))
           (if (>= lo hi) "no"
               (let* ((mid (quotient (+ lo hi) 2)) (y (vector-ref v mid)))
                 (cond ((= x y) mid) ((< x y) (loop lo mid)) (else (loop (+ mid 1) hi)))))))
       (+ 1 (search #(1 3 5 7) 4))))

(test-group "limits"
  (says ("in (loop (list x))"
         "   the type of this grows and grows: give it a name with define-type, and say it with ann or a type line")
        (let loop ((x 1)) (loop (list x))))
  ;; loops in loops: the innermost form is looked at in each round of each of them.  With 12 loops
  ;; that takes too long, and the checker says so after some seconds.  That is no test for each day
  (good (: c Integer) (define c 0)
        (let a ((i 0)) (if (< i 2) (begin
          (let b ((i 0)) (if (< i 2) (begin
            (let c1 ((i 0)) (if (< i 2) (begin
              (let d ((i 0)) (if (< i 2) (begin
                (let e ((i 0)) (if (< i 2) (begin (set! c (+ c 1)) (e (+ i 1)))))
                (d (+ i 1)))))
              (c1 (+ i 1)))))
            (b (+ i 1)))))
          (a (+ i 1)))))
        c
        32))

(test-group "watching"
  (define (watched forms) (watch-loops! #t) (let ((l (printed forms))) (watch-loops! #f) l))
  ;; what is so in each round, of numbers and of sizes
  (test-equal '("round 1: l is (Listof Real); best is #f; (= (length numbers) (length l))"
                "round 2: l is (Listof Real); best is (U #f Real); (<= (length l) (length numbers))"
                "round 3: l is (Listof Real); best is (U #f Real); (<= (length l) (length numbers))")
    (watched '((: largest (-> (Listof Real) Any))
               (define (largest numbers)
                 (let loop ((l numbers) (best #f))
                   (if (null? l) best
                       (loop (cdr l) (if (or (not best) (< best (car l))) (car l) best))))))))
  (test-equal '("round 1: i is Natural; (= i 0)" "round 2: i is Natural; (<= i 5)")
    (watched '((do ((i 0 (+ i 1))) ((= i 5) i)))))
  (test-equal '("round 1: i is Natural; f is Procedure; (= i 0)"
                "round 2: i is Natural; f is Procedure; (<= i 5)")
    (watched '((let loop ((i 0) (f (lambda (x) x))) (if (= i 5) (f i) (loop (+ i 1) f))))))
  (test-equal '() (watched '((let loop ((i 0)) 5))))
  (test-equal '() (watched '((define (f x) x) (f 1))))
  (test-equal '() (printed '((do ((i 0 (+ i 1))) ((= i 5) i))))))
;; An argument that makes a procedure and never gives it: the checker stumbled over that (#1314).
(test-group "the argument never comes"
  (good (define (h g) (if #f (h g) 0))
        (guard (e (#t "caught")) (h (begin (raise "a") (lambda (x) x)))) "caught")
  (good (define (h n g) (if (< n 1) 0 (h (- n 1) (begin (raise "a") (lambda (x) x)))))
        (guard (e (#t 5)) (h 3 (lambda (x) x))) 5)
  (good (guard (e (#t 5)) (let h ((n 3) (g (begin (raise "a") (lambda (x) x)))) (if (< n 1) 0 (h (- n 1) g)))) 5))
;; A loop with a type line that is handed on as a value: what it gets then was not looked at (#1314).
(test-group "a loop is a value"
  (says ("in (for-each loop '(5))" "   I cannot see that (<= i 2)" "   it is not so if (= i 5)")
    (let loop ((i 0))
      (: i (k : Natural where (< k 3)))
      (if (= i 0) (for-each loop '(5)) (vector-ref (vector 1 2 3) i))))
  (says ("in (apply loop '(\"a\"))" "   i is \"a\" and has to be Integer")
    (let loop ((i 0))
      (: i (k : Integer where (< k 3)))
      (if (eqv? i 0) (apply loop '("a")) (+ i 1))))
  (bad (: f (-> (U #f (k : Natural where (< k 3)))))
       (define (f) (let loop ((x #f)) (if x x (apply loop '(5)))))
       (vector-ref (vector 1 2 3) (or (f) 0)))
  (bad (let ((w (vector 1 2)))
         (let loop ((v (vector 1)))
           (: v (Vectorof (U Integer String)))
           (if (< 1 (vector-length v)) (vector-set! v 0 "a") (for-each loop (list w))))
         (+ 1 (vector-ref w 0))))
  (good (let loop ((i 0))
          (: i (k : Natural where (< k 3)))
          (if (= i 0) (begin (for-each loop '(1 2)) 7) (vector-ref (vector 1 2 3) i))) 7)
  (good (let loop ((v (vector 1)))
          (: v (Vectorof (U Integer String)))
          (if (or (= 0 (vector-length v)) (string? (vector-ref v 0))) 5 (loop (vector "a")))) 5))
;; Only when the values have names it turns out that nobody gets here.
(test-group "a loop that is never reached"
  (good (: f (-> Natural Any)) (define (f j) (if (< j 0) (let lp ((a (max 0 j))) (lp a)) 0)) (f 1) 0)
  (good (: f (-> (j : Natural where (< 0 j)) Any))
        (define (f j) (if (>= (quotient j 2) j) (let lp ((a (max 0 j)) (k 0)) (if (> k 3) k (lp a (+ k 1)))) 0)) (f 1) 0))

;; A guess about the rest of a list, when there is no rest any more (#1314, #1474).
(test-group "a guess about what is not there"
  (bad (let lp ((m (list 0)))
         (if (null? m) (car 5) (begin (= (length (cdr m)) 7) (lp (cdr m))))))
  (bad (: all-but-last (-> (l : (Listof Integer) where (pair? l)) Integer))
       (define (all-but-last l)
         (let loop ((m l) (sum 0))
           (if (null? m) (symbol->string sum)
               (loop (cdr m) (if (= (length (cdr m)) 0) sum (+ sum (car m)))))))
       (all-but-last '(1 2 3)))
  (good (: all-but-last (-> (l : (Listof Integer) where (pair? l)) Integer))
        (define (all-but-last l)
          (let loop ((m l) (sum 0))
            (if (null? m) sum
                (loop (cdr m) (if (= (length (cdr m)) 0) sum (+ sum (car m)))))))
        (all-but-last '(1 2 3)) 3)
  (bad (do ((m (list 0) (cdr m))) ((null? m) (car 5)) (= (length (cdr m)) 7)))
  (bad (define (f m) (if (null? m) (car 5) (begin (= (length (cdr m)) 7) (f (cdr m))))) (f (list 0)))
  (bad (: g (-> (l : (Listof Integer) where (pair? l)) (r : (Listof Integer) where (pair? r))))
       (define (g l) (let lp ((m l) (k 0)) (if (= k 1) m (begin (< (* k (length (cdr m))) 7) (lp (cdr m) 1)))))
       (car (g '(1))))
  (bad (let lp ((m (list (list 1)))) (if (null? m) (car 5) (begin (= (length (cdr (car m))) 7) (lp (cdr m)))))))

;; A line for a variable of a loop that never goes round (#1314, #1481).
(test-group "a line in a loop that is no loop"
  (strict (let l ((w 5)) (: w String) w) 5)
  (strict (let l ((w 5)) (: w (k : Integer where (= k 7))) w) 5)
  (good (let l ((w 5)) (: w (k : Integer where (< k 7))) w) 5))

(test-end "typed-check-loops")
