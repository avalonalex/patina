;; Terms of `(patina proof)`: numbers for bound variables, and the notation.
;;
;; A term has parts, and whatever is done to terms must look into all of them.  A
;; kernel that forgets one place looks healthy for a long time.  So a variable and
;; a level parameter are put into every part here, and into every part of a part,
;; and then they are looked for, bound, filled in and changed.
;;
;; The second half is about the notation: the reader refuses what has a part too
;; many or too few instead of reading it as something else, and what the printer
;; writes reads back as the same term.  Reasons are compared as well as refusals.
;; R7RS leaves the order of operands open and chibi takes the last one first, so a
;; reader that looks at a shape too late crashes on one engine and refuses on the
;; other, and `guard` cannot tell the two apart.

(import (scheme base) (scheme cxr) (scheme write)
        (patina proof kernel) (patina proof core) (srfi 64))

(test-begin "proof terms")

;; Equal as written, but for the names of variables.
(define (same? a b)
  (define (both? kind? . parts)
    (and (kind? a) (kind? b)
         (let loop ((ps parts))
           (or (null? ps) (and (same? ((car ps) a) ((car ps) b)) (loop (cdr ps)))))))
  (and (= (term-range a) (term-range b))
       (eq? (term-open? a) (term-open? b))
       (or (both? app? app-fn app-arg)
           (both? lam? binder-type binder-body)
           (both? pi? binder-type binder-body)
           (both? let? let-type let-value let-body)
           (and (bvar? a) (bvar? b) (= (bvar-index a) (bvar-index b)))
           (and (fvar? a) (fvar? b) (= (fvar-id a) (fvar-id b)))
           (and (sort? a) (sort? b) (level=? (sort-level a) (sort-level b)))
           (and (const? a) (const? b) (eq? (const-name a) (const-name b))
                (let loop ((x (const-levels a)) (y (const-levels b)))
                  (cond ((null? x) (null? y))
                        ((null? y) #f)
                        (else (and (level=? (car x) (car y)) (loop (cdr x) (cdr y))))))))))

;; ---------------------------------------------------------------------------
;; Every place in a term
;; ---------------------------------------------------------------------------

(define nat (mk-const 'Nat '()))
(define zero (mk-const 'Nat.zero '()))

;; A place: its name, how many binders it is under, and the term around it.
(define parts
  (list (list "a function" 0 (lambda (x) (mk-app x zero)))
        (list "an argument" 0 (lambda (x) (mk-app zero x)))
        (list "the type of a fun" 0 (lambda (x) (mk-lam 'y x zero 'explicit)))
        (list "the body of a fun" 1 (lambda (x) (mk-lam 'y nat x 'explicit)))
        (list "the type of a forall" 0 (lambda (x) (mk-pi 'y x zero 'explicit)))
        (list "the body of a forall" 1 (lambda (x) (mk-pi 'y nat x 'explicit)))
        (list "the type of a let" 0 (lambda (x) (mk-let 'y x zero zero)))
        (list "the value of a let" 0 (lambda (x) (mk-let 'y nat x zero)))
        (list "the body of a let" 1 (lambda (x) (mk-let 'y nat zero x)))))
(define places
  (append parts
          (apply append
                 (map (lambda (p)
                        (map (lambda (q)
                               (list (string-append (car q) " in " (car p))
                                     (+ (cadr p) (cadr q))
                                     (lambda (x) ((caddr p) ((caddr q) x)))))
                             parts))
                      parts))))
(test-equal "places" 90 (length places))

;; The places where a law does not hold.  `at` puts a term there, `loose` a bound
;; variable that points i binders further out than the term goes.
(define (failing law)
  (let loop ((ps places) (found '()))
    (if (null? ps)
        (reverse found)
        (let* ((p (car ps)) (depth (cadr p)) (at (caddr p)))
          (loop (cdr ps)
                (if (law at (lambda (i) (at (mk-bvar (+ depth i)))))
                    found
                    (cons (car p) found)))))))

(define x (fresh-fvar 'x nat))
(define y (fresh-fvar 'y nat))
(define two (level-succ (level-succ level-zero)))
(define u (level-param 'u))

(test-equal "a term without a variable is closed" '()
  (failing (lambda (at loose)
             (define (closed? t) (and (not (term-open? t)) (= 0 (term-range t))))
             (and (closed? (at nat)) (closed? (at (mk-sort two)))
                  (closed? (at (mk-const 'c (list two level-zero))))))))
(test-equal "a free variable shows, and not as a bound one" '()
  (failing (lambda (at loose) (and (term-open? (at x)) (= 0 (term-range (at x)))))))
(test-equal "a bound variable does not show as a free one" '()
  (failing (lambda (at loose) (not (term-open? (loose 0))))))
(test-equal "a level parameter shows" '()
  (failing (lambda (at loose)
             (and (term-open? (at (mk-sort u)))
                  (term-open? (at (mk-const 'c (list u level-zero))))
                  (term-open? (at (mk-const 'c (list level-zero u))))))))
(test-equal "how far out a variable points" '()
  (failing (lambda (at loose) (= (term-range (loose 2)) 3))))
(test-equal "binding" '()
  (failing (lambda (at loose) (same? (loose 0) (abstract (at x) x)))))
(test-equal "binding, another variable stays" '()
  (failing (lambda (at loose) (same? (at x) (abstract (at x) y)))))
(test-equal "binding a variable beside a level parameter" '()
  (failing (lambda (at loose)
             (let* ((t (at (mk-app (mk-app (mk-sort u) x) (mk-sort u)))) (bound (abstract t x)))
               (and (= 1 (term-range bound)) (same? t (instantiate bound x)))))))
(test-equal "binding two, the first gets the larger number" '()
  (failing (lambda (at loose)
             (and (same? (loose 1) (abstract* (at x) (list x y)))
                  (same? (loose 0) (abstract* (at x) (list y x)))))))
(test-equal "filling in" '()
  (failing (lambda (at loose) (same? (at x) (instantiate (loose 0) x)))))
(test-equal "filling in the second of three" '()
  (failing (lambda (at loose) (same? (at x) (instantiate* (loose 1) (list nat x zero))))))
(test-equal "filling in, what points further out moves closer" '()
  (failing (lambda (at loose) (same? (loose 1) (instantiate* (loose 3) (list nat x))))))
(test-equal "filling in, the first that points further out" '()
  (failing (lambda (at loose) (same? (loose 0) (instantiate* (loose 2) (list nat x))))))
(define (levels-change? around)
  (failing (lambda (at loose)
             (same? (at (around two))
                    (instantiate-level-params (at (around u)) '(v u) (list level-zero two))))))
(test-equal "changing a level" '() (levels-change? mk-sort))
(test-equal "changing a level beside a variable" '()
  (levels-change? (lambda (l) (mk-app x (mk-sort l)))))
(test-equal "changing the first of two levels" '()
  (levels-change? (lambda (l) (mk-const 'c (list l level-zero)))))
(test-equal "changing the last of two levels" '()
  (levels-change? (lambda (l) (mk-const 'c (list level-zero l)))))

;; ---------------------------------------------------------------------------
;; Binding several variables at once
;; ---------------------------------------------------------------------------

;; The type of a variable can mention the ones before it.
(define a (fresh-fvar 'A (mk-sort level-zero)))
(define b (fresh-fvar 'b a))
(test-equal "a fun over two variables" '(fun ((A Prop) (b A)) (f A b))
  (term->core (lam-over (list a b) (apply-term (mk-const 'f '()) (list a b)))))
(test-equal "a forall over two variables" '(forall ((A Prop)) (-> A (f A)))
  (term->core (pi-over (list a b) (mk-app (mk-const 'f '()) a))))
(test-equal "over none" '(f A) (term->core (pi-over '() (mk-app (mk-const 'f '()) a))))
(test-equal "head and arguments" '(f (A b))
  (let ((t (apply-term (mk-const 'f '()) (list a b))))
    (list (term->core (term-head t)) (map term->core (term-args t)))))

;; ---------------------------------------------------------------------------
;; The door: a list that went in or came out is a copy
;; ---------------------------------------------------------------------------

(test-equal "the levels given to mk-const" '(@ c 0)
  (let* ((levels (list level-zero)) (t (mk-const 'c levels)))
    (set-car! levels two)
    (term->core t)))
(test-equal "the levels const-levels answers" '(@ c 0)
  (let ((t (mk-const 'c (list level-zero))))
    (set-car! (const-levels t) two)
    (term->core t)))

;; ---------------------------------------------------------------------------
;; Every question ends, and the next one has a full supply of steps
;; ---------------------------------------------------------------------------

;; Each term uses the one before twice: a tree with 2^60 leaves.
(define (doubling start)
  (let loop ((i 0) (t start)) (if (= i 60) t (loop (+ i 1) (mk-app t t)))))
(define gave-up "(kernel) gave up; steps allowed:")
(define-syntax outcome
  (syntax-rules ()
    ((_ question) (guard (e ((error-object? e) (error-object-message e))) question))))

(set-step-limit! 2000)
(define open (mk-app nat (mk-bvar 0)))
(define questions
  (list (list 'abstract (lambda () (abstract (doubling x) x)) (lambda () (abstract (mk-app nat x) x)))
        (list 'abstract* (lambda () (abstract* (doubling x) (list x)))
              (lambda () (abstract* (mk-app nat x) (list x))))
        (list 'instantiate (lambda () (instantiate (doubling (mk-bvar 0)) x)) (lambda () (instantiate open x)))
        (list 'instantiate* (lambda () (instantiate* (doubling (mk-bvar 0)) (list x)))
              (lambda () (instantiate* open (list x))))
        (list 'lam-over (lambda () (lam-over (list x) (doubling x))) (lambda () (lam-over (list x) (mk-app nat x))))
        (list 'pi-over (lambda () (pi-over (list x) (doubling x))) (lambda () (pi-over (list x) (mk-app nat x))))
        (list 'instantiate-level-params
              (lambda () (instantiate-level-params (doubling (mk-sort u)) '(u) (list two)))
              (lambda () (instantiate-level-params (mk-app nat (mk-sort u)) '(u) (list two))))))
(test-equal "too much, for each question"
  (map (lambda (q) (list (car q) gave-up)) questions)
  (map (lambda (q) (list (car q) (outcome ((cadr q))))) questions))
(test-equal "after giving up, each question is answered"
  (map (lambda (q) (list (car q) #t)) questions)
  (map (lambda (q)
         (outcome ((cadr (car questions))))
         (list (car q) (outcome (term? ((caddr q))))))
       questions))
(test-equal "a term without variables is not walked over" '(#t #t #t)
  (let ((t (doubling nat)))
    (list (eq? t (abstract t x)) (eq? t (instantiate t x))
          (eq? t (instantiate-level-params t '(u) (list two))))))
(set-step-limit! 5000000)

;; ---------------------------------------------------------------------------
;; The notation: what is written
;; ---------------------------------------------------------------------------

(define (again x) (term->core (core->term x)))
(define as-written
  '(Prop Type (Type 1) (Type u) (Sort u) (Sort (max u v)) (Type (max u 1))
    Nat (@ Eq 1) (@ Eq u (succ v)) ((@ Eq 1) Nat a b) (f a (g b) c)
    (-> Prop Prop) (-> A B C) (-> (-> A B) C)
    (forall ((p Prop)) (-> p p)) (forall ((A Type) (a A)) (P A a))
    (fun ((x Nat)) x) (fun ((f (-> Nat Nat)) (x Nat)) (f (f x)))
    ((fun ((x Nat)) x) y) (let ((x Nat y)) (f x x))))
(test-equal "prints as it was written" as-written (map again as-written))
(test-equal "a number is a tower of successors" '(Nat.succ (Nat.succ Nat.zero)) (again 2))
(test-equal "other ways to write the same" '(Prop Type (Type 1) (-> A B) (-> A B) A f)
  (map again '((Sort 0) (Sort 1) (Sort 2) (forall ((x A)) B) (-> A (-> B)) (-> A) (f))))

;; Two different terms may not look alike.
(test-equal "a constant with the name of a variable" '(fun ((p Prop)) (@ p))
  (term->core (mk-lam 'p (mk-sort level-zero) (mk-const 'p '()) 'explicit)))
(test-equal "two variables of one name" '(fun ((x A) (x1 B)) (f x x1))
  (term->core
   (mk-lam 'x (mk-const 'A '())
           (mk-lam 'x (mk-const 'B '())
                   (apply-term (mk-const 'f '()) (list (mk-bvar 1) (mk-bvar 0)))
                   'explicit)
           'explicit)))
;; The body was read as something else: (-> 1) is an arrow with one part, 5 a number (#1245).
(test-equal "a word of the notation, or a number, is no name for a variable"
  '("not a name for a variable" -> 5 let Type (f x) 3 forall)
  (let loop ((wrong '((forall ((-> (-> Nat Nat))) ((@ Eq 1) Nat (-> 1) 1)) (forall ((5 Nat)) ((@ Eq 1) Nat 5 5))
                      (fun ((x Nat) (let Nat)) x) (fun ((Type Nat)) Type) (fun (((f x) Nat)) x)
                      (let ((3 Nat 2)) 3) (let ((forall Nat 2)) 3)))
             (names '()) (message #f))
    (if (null? wrong)
        (cons message (reverse names))
        (let ((e (guard (e ((error-object? e) e)) (core->term (car wrong)))))
          (loop (cdr wrong) (cons (car (error-object-irritants e)) names) (error-object-message e))))))
(test-equal "a variable and a constant with the name of a form" '(fun ((let1 (@ Type))) let1)
  (term->core (mk-lam 'let (mk-const 'Type '()) (mk-bvar 0) 'explicit)))
(test-equal "Type with an argument is not a universe" '((Type 0) u)
  (term->core (mk-app (mk-sort (level-succ level-zero)) (mk-const 'u '()))))
(test-equal "a variable of nobody" '(f (bvar 0)) (term->core (mk-app (mk-const 'f '()) (mk-bvar 0))))

;; ---------------------------------------------------------------------------
;; The notation: what is refused, and why
;; ---------------------------------------------------------------------------

(define (refusal thunk)
  (guard (e ((error-object? e) (cons (error-object-message e) (error-object-irritants e))))
    (thunk)))
(define (written x)
  (let ((p (open-output-string))) (write x p) (get-output-string p)))
(define (refused message culprit form)
  (test-equal (written form) (list message culprit) (refusal (lambda () (core->term form) 'accepted))))

;; Every form with a fixed number of parts, with one part less and with one more.
;; `where` puts it where such a thing can stand.
(for-each
 (lambda (form where)
   (let ((few (reverse (cdr (reverse form)))) (many (append form '(Prop))))
     (refused "malformed" few (where few))
     (refused "malformed" many (where many))))
 '((Sort u) (forall ((x A)) B) (fun ((x A)) b) (let ((x A v)) b)
   (x A) (x A) (x A v) ((x A v))
   (succ u) (max u v) (imax u v))
 (let ((itself (lambda (form) form)) (sort (lambda (form) (list 'Sort form))))
   (list itself itself itself itself
         (lambda (binder) (list 'forall (list binder) 'B))
         (lambda (binder) (list 'fun (list '(y A) binder) 'B))
         (lambda (binder) (list 'let (list binder) 'B))
         (lambda (binders) (list 'let binders 'B))
         sort sort sort)))

;; What is no form at all, alone and as a part of something.
(for-each
 (lambda (form) (refused "malformed" form form) (refused "malformed" form (list 'f form)))
 '(() (@) (->) (Type 1 2) "Nat" #t -1 1.5 2.0 1/2 (f . a) (-> A . B)))
(refused "malformed" 'x '(forall x B))
(refused "malformed" '(x . A) '(fun ((x . A)) b))
(refused "malformed" '((x A) . y) '(fun ((x A) . y) b))
(refused "malformed" '() '(let () b))
(refused "malformed" 'x '(let x b))
(refused "malformed" '() '(Sort ()))
(refused "malformed" '(u) '(Type (u)))
(refused "malformed" "u" '(@ Eq "u"))
(refused "not a level" '(plus u 1) '(Sort (plus u 1)))

;; ---------------------------------------------------------------------------
;; What the printer writes reads back as the same term
;; ---------------------------------------------------------------------------

(define seed 20261223)
(define (random n)
  (set! seed (modulo (* seed 16807) 2147483647))
  (modulo (quotient seed 8) n))
(define (one-of choices) (list-ref choices (random (length choices))))
;; Few names, so that they meet; some are what the printer makes of another, and
;; some are words of the notation.
(define names '(x x1 x11 y f _ Nat Prop let fun @ ->))
(define (random-level depth)
  (case (if (= depth 0) (random 3) (random 6))
    ((0) level-zero) ((1) (level-param 'u)) ((2) (level-param 'v))
    ((3) (level-succ (random-level (- depth 1))))
    (else (let* ((a (random-level (- depth 1))) (b (random-level (- depth 1))))
            ((if (= 0 (random 2)) level-max level-imax) a b)))))
;; A term under that many binders.
(define (random-term depth binders)
  (define (part more) (random-term (- depth 1) (+ binders more)))
  (case (if (= depth 0) (random 5) (+ 2 (random 10)))
    ((0 1 2) (if (= binders 0) (mk-const (one-of names) '()) (mk-bvar (random binders))))
    ((3) (mk-sort (random-level 2)))
    ((4) (mk-const (one-of names) (if (= 0 (random 2)) '() (list (random-level 1) (random-level 2)))))
    ((5 6 7) (let* ((f (part 0)) (a (part 0))) (mk-app f a)))
    ((8) (let* ((type (part 0)) (body (part 1))) (mk-lam (one-of names) type body 'explicit)))
    ((9 10) (let* ((type (part 0)) (body (part 1))) (mk-pi (one-of names) type body 'explicit)))
    (else (let* ((type (part 0)) (value (part 0)) (body (part 1)))
            (mk-let (one-of names) type value body)))))
(test-equal "five hundred terms, printed and read" '()
  (let loop ((i 0) (wrong '()))
    (if (or (= i 500) (= (length wrong) 3))
        wrong
        (let* ((t (random-term 5 0))
               (shown (term->core t))
               (answer (refusal (lambda () (same? t (core->term shown))))))
          (loop (+ i 1) (if (eq? answer #t) wrong (cons (list shown answer) wrong)))))))

(test-end)
