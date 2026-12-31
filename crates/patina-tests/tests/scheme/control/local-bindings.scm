;; Local variables — what a program can tell of how a `let`'s are kept.
;;
;; The VM compiles a `let` in place since #1410: its variables are registers
;; of the procedure around it, given back to the next expression when the
;; `let` ends, and an assigned one is a box. Every row here is a way in which
;; that could show, where a `let` that is a call of its own would not: a
;; register read after another `let` took it, a box shared by two evaluations
;; of one `let`, a variable seen by its own initialiser. That a `let`'s body is
;; in tail position is `tail-recursion.scm`'s to test, whose long loops the
;; zeal lane leaves out (scripts/run_gc_zeal.sh).
;;
;; A local procedure bound once has no box since then either: its register is
;; written where it is made, its own code finds it as the closure it runs, and
;; closures made later take it itself. The rows under "Procedures" are the
;; ways in which that could show.

(import (scheme base) (scheme eval) (srfi 64))

(test-begin "local-bindings")

;; ── Scope ──────────────────────────────────────────────────────────────────

(test-equal "an initialiser is outside the scope of its variables" '(2 1)
  (let ((a 1) (b 2))
    (let ((a b) (b a))
      (list a b))))

(test-equal "an inner variable hides the outer one, and no longer than its let"
  '(1 2 3 2 1)
  (let ((x 1))
    (let* ((before x)
           (inner (let ((x 2))
                    (let* ((outer x)
                           (innermost (let ((x 3)) x)))
                      (list outer innermost x)))))
      (cons before (append inner (list x))))))

(test-equal "an assignment reaches the variable it names and no other" '(1 20 (3))
  (let ((x 1) (seen '()))
    (let ((y (let ((x 2))
               (set! x (* x 10))
               (let ((x 3)) (set! seen (cons x seen)))
               x)))
      (list x y seen))))

;; ── Registers are given back ───────────────────────────────────────────────

(test-equal "lets one after another, and the operands around them"
  '(1 (2 3) (3 2) (4 5 6) 7)
  (let ((p '(1 2 3 4 5 6 7)))
    (list (let ((a (car p))) a)
          (let ((a (cadr p)) (b (car (cddr p)))) (list a b))
          (let ((b (cadr p)) (a (car (cddr p)))) (list a b))
          (let* ((r (cdr (cddr p))) (a (car r)) (b (cadr r)) (c (car (cddr r))))
            (list a b c))
          (let ((q (cddr (cddr (cddr p))))) (car q)))))

(define (later-let-takes-its-register p)
  (let* ((first (let ((x (car p))) (lambda () x)))
         (second (let ((y (cadr p))) (lambda () y)))
         (third (let ((z (car (cddr p)))) (set! z (list z)) (lambda () z))))
    (list (first) (second) (third) (first))))
(test-equal "a closure keeps a variable whose register a later let takes"
  '(a b (c) a)
  (later-let-takes-its-register '(a b c)))

(define (branches x)
  (let ((r (if (pair? x)
               (let ((a (car x)) (b (cdr x))) (list 'pair a b))
               (let ((a x)) (list 'other a)))))
    (let ((s (if (null? x) (let ((n 0)) n) (let ((m r)) (length m)))))
      (cons s r))))
(test-equal "a let in each arm of a branch"
  '((3 pair 1 2) (2 other 5) (0 other ()))
  (list (branches '(1 . 2)) (branches 5) (branches '())))

;; ── Each evaluation has variables of its own ───────────────────────────────

(define (counters n)
  (let loop ((i 0) (made '()))
    (if (= i n)
        (reverse made)
        (loop (+ i 1)
              (cons (let ((count (* 10 i)))
                      (lambda () (set! count (+ count 1)) count))
                    made)))))
(define three (counters 3))
(test-equal "a let evaluated three times makes three variables"
  '((1 11 21) (2 12 22))
  (let* ((once (map (lambda (c) (c)) three))
         (twice (map (lambda (c) (c)) three)))
    (list once twice)))

(define (shared-between-two)
  (let ((n 0))
    (cons (lambda () (set! n (+ n 1)) n)
          (lambda () n))))
(test-equal "two closures over one assigned variable share it" '(0 1 2 2)
  (let* ((c (shared-between-two))
         (before ((cdr c)))
         (one ((car c)))
         (two ((car c))))
    (list before one two ((cdr c)))))

;; ── Definitions in a body ──────────────────────────────────────────────────

(test-equal "a let's body has definitions of its own" '(3 (1 2 3) outer)
  (let ((d 'outer))
    (let ((inner (let ((x 1))
                   (define d (list x 2 3))
                   (define (len l) (if (null? l) 0 (+ 1 (len (cdr l)))))
                   (list (len d) d))))
      (append inner (list d)))))

(test-equal "definitions of a let's body that name one another" '(#t #f)
  (let ((n 11))
    (define (ev? n) (if (= n 0) #t (od? (- n 1))))
    (define (od? n) (if (= n 0) #f (ev? (- n 1))))
    (list (od? n) (ev? n))))

(test-equal "a definition assigned after a closure took it" '(1 5)
  (let ()
    (define v 1)
    (define (get) v)
    (let ((before (get)))
      (set! v 5)
      (list before (get)))))

;; R7RS 5.3.2 makes it an error to define a name twice in one body, and leaves
;; open what comes of it. Whatever does, a program is not to get hold of the box
;; that the variable is kept in, which it did by reading the name above its
;; definitions (#1580). What it finds there is what a name defined once gives.
(test-equal "a name that a body defines twice, read above, between and below"
  '(#t 1 2 2)
  (let* ((in (environment '(scheme base)))
         (once (eval '(let () (define above x) (define x 1) above) in))
         (twice (eval '(let ()
                         (define above x)
                         (define x 1)
                         (define between x)
                         (define x 2)
                         (list above between x ((lambda () x))))
                      in)))
    (cons (eq? once (car twice)) (cdr twice))))

;; ── Re-entered ─────────────────────────────────────────────────────────────

;; The first variable's value is there when the second initialiser runs. Its
;; box must not be: the first time through assigns it, and the second would
;; start from what that left.
(test-equal "an initialiser entered again finds the others as they were"
  '((1 first) (1 second) (1 third))
  (let ((k #f) (seen '()) (again '(second third)))
    (let ((a 0) (b (call-with-current-continuation (lambda (c) (set! k c) 'first))))
      (set! a (+ a 1))
      (set! seen (cons (list a b) seen))
      (if (null? again)
          (reverse seen)
          (let ((next (car again)))
            (set! again (cdr again))
            (k next))))))

(test-equal "closures of two entries keep apart" '((1 2) (1) (3))
  (let ((k #f) (kept '()))
    (let ((n 0) (tag (call-with-current-continuation (lambda (c) (set! k c) 'one))))
      (set! kept (cons (lambda () (set! n (+ n 1)) n) kept))
      (if (eq? tag 'one)
          (k 'two)
          (let* ((second (car kept))
                 (first (cadr kept))
                 (a (first))
                 (b (first))
                 (c (second)))
            (list (list a b) (list c) (list (first))))))))

(test-equal "a body entered again finds an assigned variable as it was left" '(1 2 3)
  (let ((k #f) (seen '()))
    (let ((n 0))
      (call-with-current-continuation (lambda (c) (set! k c)))
      (set! n (+ n 1))
      (set! seen (cons n seen))
      (if (< n 3) (k #f) (reverse seen)))))

(test-equal "a let entered again after its registers were given back"
  '((x 0) (x 1) (x 2))
  (let ((k #f) (seen '()) (n 0))
    (let ((r (let ((x (list 'x)))
               (let ((i (call-with-current-continuation (lambda (c) (set! k c) 0))))
                 (append x (list i))))))
      (let ((y (list 'y 'y)) (z 'z))
        (set! seen (cons r seen))
        (set! n (+ n 1))
        (if (< n 3) (k n) (reverse seen))))))

;; ── Procedures ─────────────────────────────────────────────────────────────

(test-equal "a procedure is one object, to its own code and to others" '(#t #t #t #t)
  (let ()
    (define (f) f)
    (define (g) (list f (lambda () g)))
    (let loop ((i 0) (itself #f))
      (if (= i 0)
          (loop 1 loop)
          (list (eq? itself loop)
                (eq? f (f))
                (eq? f (car (g)))
                (eq? g ((cadr (g)))))))))

(test-equal "a closure in a loop's body calls the loop" '(3 2 1 0)
  (let loop ((i 3))
    (cons i
          (if (= i 0)
              '()
              (let ((next (lambda () (loop (- i 1)))))
                (next))))))

(test-equal "a closure two deep in a loop's body calls the loop, and one around it"
  '((0 0) (1 0) (1 1) (2 0) (2 1) (2 2))
  (let ((seen '()))
    (let outer ((i 0))
      (let inner ((j 0))
        (define (note) (set! seen (cons (list i j) seen)))
        (cond ((> i 2) (reverse seen))
              ((> j i) ((lambda () ((lambda () (outer (+ i 1)))))))
              (else (note) ((lambda () ((lambda () (inner (+ j 1))))))))))))

(test-equal "procedures that call each other, defined in either order"
  '(#t #f #f #t (4 3 2 1 0))
  (let ()
    (define (even2? n) (if (= n 0) #t (odd2? (- n 1))))
    (define (odd2? n) (if (= n 0) #f (even2? (- n 1))))
    (define (down n) (if (= n 0) '(0) (cons n (down-from (- n 1)))))
    (define down-from (lambda (n) (down n)))
    (list (even2? 10) (even2? 7) (odd2? 10) (odd2? 7) (down 4))))

(test-equal "a procedure assigned again is the new one to every closure"
  '((old new) (new new) (made again))
  (let ()
    (define (f) 'old)
    (define (call-f) (f))
    (define before (list (call-f)))
    (define g #f)
    (define (call-g) (g))
    (set! f (lambda () 'new))
    (set! g (lambda () 'made))
    (let* ((after (call-f)) (made (call-g)))
      (set! g (lambda () 'again))
      (list (append before (list after)) (list (f) (call-f)) (list made (call-g))))))

(test-equal "a procedure assigned in one branch, or by another procedure"
  '((first 1) (second 2))
  (let ((f (lambda () 'first)) (g #f))
    (define (choose! n)
      (if (= n 2) (set! f (lambda () 'second)))
      (set! g (lambda () n)))
    (choose! 1)
    (let ((one (list (f) (g))))
      (choose! 2)
      (list one (list (f) (g))))))

(test-equal "a parameter that is made a procedure" '((given) (made 5) (made 5))
  (let ()
    (define (remake f x)
      (let ((before (f)))
        (set! f (lambda () (list 'made x)))
        (list before (f) ((lambda () (f))))))
    (define (replace f x)
      (set! f (lambda (n) (if (= n 0) x (f (- n 1)))))
      (f 3))
    (remake (lambda () '(given)) (replace #f 5))))

(test-equal "a variable referred to before its procedure is made" '(#f 7)
  (let ((f #f))
    (let ((before f) (call (lambda () (f))))
      (set! f (lambda () 7))
      (list before (call)))))

(test-equal "a first value that a procedure replaces is computed all the same" '(1 made)
  (let ((computed 0))
    (define (compute!) (set! computed (+ computed 1)) 'first)
    (let ((f (compute!)))
      (set! f (lambda () 'made))
      (list computed (f)))))

(test-equal "a procedure whose register a later let takes" '(1 2 3 1)
  (let* ((f (let () (define (f) 1) (lambda () (f))))
         (g (let () (define (g) 2) (lambda () (g))))
         (h (let () (define (h) 3) (lambda () (h)))))
    (list (f) (g) (h) (f))))

(test-equal "a body entered again before its procedures are made" '((0 0) (1 0) (2 1))
  (let ((k #f) (calls '()) (count 0))
    (let ()
      (define last count)
      (define now (call-with-current-continuation (lambda (c) (set! k c) 0)))
      (define (f n) (if (= n 0) (list now last) (f (- n 1))))
      (set! calls (cons (f 3) calls))
      (set! last count)
      (set! count (+ count 1))
      (if (< count 3) (k count) (reverse calls)))))

(test-equal "a body entered again after its procedures are made" '(3 3 3)
  (let ((k #f) (seen '()))
    (let ()
      (define n 0)
      (define (length-of l) (if (null? l) n (+ 1 (length-of (cdr l)))))
      (call-with-current-continuation (lambda (c) (set! k c)))
      (set! seen (cons (length-of '(a b c)) seen))
      (if (< (length seen) 3) (k #f) seen))))

(test-end)
