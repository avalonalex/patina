;; A call/cc stands in no procedure of its typed form, but the form stands in one (#1561); chapter 16 of
;; docs/TYPED_LIBRARY.md.  The checker notes for all later forms that one keeps a continuation, so this needs a
;; process of its own, and stands not in again.scm.
(import (scheme base) (scheme write) (scheme eval) (scheme repl) (srfi 64))

(define here                            ; see again.scm
  (cond-expand (gauche (eval '(find-module 'r7rs.user) (interaction-environment)))
               (else (interaction-environment))))
(for-each (lambda (form) (eval form here)) '((import (scheme base)) (import (patina typed))))
(define (run form)                      ; the value or the message, and whether the checker has said this
  (let* ((said (open-output-string))
         (value (parameterize ((current-error-port said))
                  (guard (e ((error-object? e) (error-object-message e)) ((symbol? e) (list 'raised e)))
                    (eval form here)))))
    (cons value (get-output-string said))))
(define (says? line answer)
  (let next ((n 0))
    (cond ((> (+ n (string-length line)) (string-length (cdr answer))) (cdr answer))
          ((string=? line (string-copy (cdr answer) n (+ n (string-length line)))) #t)
          (else (next (+ n 1))))))

(test-begin "typed-kept-in-a-procedure")

;; At the top this k is taken once, and goes back to this place only.
(test-equal "at the top" '(1 . "")
  (run '(typed (: old (U #f (-> Integer Nothing))) (define old #f)
               (: one Integer) (define one (call/cc (lambda (k) (set! old k) 1))) one)))
(run '(define (three) 3))
(test-equal "so a later form needs no line for what a call gives" '(3 . "")
  (run '(typed (believe three (-> Integer)) (define also-three (three)) also-three)))
;; This one is taken whenever somebody calls `go`.
(run '(define (go)
        (typed (: saved (U #f (-> (U Integer String) Nothing))) (define saved #f)
               (: v (U Integer String)) (define v (call/cc (lambda (k) (set! saved k) "abc"))))
        (if (string? v) (string-copy v) v)))
(test-equal "abc" (car (run '(go))))
(run '(typed (believe go (-> (U Integer String))) (: x (U Integer String)) (define x (go))))
(let ((answer (run '(typed (use x) (define s? (string? x)) (: h (-> Integer)) (define (h) (if s? (string-length x) 0))))))
  (test-equal "x can get another value" "typed: this program is refused, and was not run" (car answer))
  (test-equal "and that is the reason" #t
    (says? "x gets other values, and only the form that defines it sees when" answer)))

;; Now a continuation can come back into each form that calls something, also when the form has come to its end, and
;; then all that it has defined after that call is there again (#1574).
(run '(typed (believe go (-> (U Integer String))) (: before (-> Integer)) (define (before) 1)
             (: called Any) (define called (go)) (define z "abc") (: f (-> Integer Integer)) (define (f n) n)
             (: count Integer) (define count (begin (go) 1))))
(define (no-new-one? answer)
  (if (equal? (car answer) "typed: this program is refused, and was not run")
      (says? "a continuation can come back to the form that has defined this before, and then it is again what it was there"
             answer)
      answer))
(test-equal "a constant that stands behind it" #t
  (no-new-one? (run '(typed (define z (list 1 2)) (: g (-> Integer)) (define (g) (length z))))))
(test-equal "a procedure that takes less" #t
  (no-new-one? (run '(typed (: f (-> Any Integer)) (define (f x) 1)))))
(test-equal "a variable that gets a number again" #t
  (no-new-one? (run '(typed (: count String) (define count "abc")))))
(test-equal "a procedure that is as good, both ways" "" (cdr (run '(typed (: f (-> Integer Integer)) (define (f n) (+ n 1))))))
(test-equal "and one that stands before it" "" (cdr (run '(typed (: before (-> String)) (define (before) "a")))))
(test-equal "the same text once more" '("" "")
  (let ((form '(typed (believe go (-> (U Integer String))) (: last Any) (define last (go))
                      (define end 7) (: at-the-end (-> Integer)) (define (at-the-end) 1))))
    (let ((once (cdr (run form)))) (list once (cdr (run form))))))

;; Something was defined again, and that was as good as before.  But then a form relies on more than a type, and a
;; continuation can still bring the old one back (#1586).
(define (once-more? x answer)
  (if (equal? (car answer) "typed: this program is refused, and was not run")
      (says? (string-append "a continuation can come back to a form that has defined " x
                            " in another way, and then it is again what it was there")
             answer)
      answer))
(run '(typed (believe go (-> (U Integer String))) (: called-20 Any) (define called-20 (go))
             (: ok-20? (-> Integer Boolean)) (define (ok-20? n) (< n 10))
             (: small-20? (-> Integer Boolean)) (define (small-20? n) (< n 10))
             (: size-20 (-> String Integer)) (define (size-20 s) (string-length s))))
(test-equal "the new ones are as good" ""
  (cdr (run '(typed (: ok-20? (-> Integer Boolean)) (define (ok-20? n) (< n 3))
                    (: small-20? (-> Integer Boolean)) (define (small-20? n) (< n 3))
                    (: size-20 (-> String Integer)) (define (size-20 s) 1)))))
(test-equal "what the test does is needed" #t
  (once-more? "ok-20?"
    (run '(typed (use ok-20?) (define v-20 (make-vector 3 0))
                 (: at-20 (-> Natural Integer)) (define (at-20 n) (if (ok-20? n) (vector-ref v-20 n) 0))))))
(run '(typed (use small-20?) (: fits-20? (-> Integer Boolean)) (define (fits-20? n) (small-20? n))
             (: pick-20 (-> (n : Integer where (fits-20? n)) Integer)) (define (pick-20 n) n)))
(test-equal "a type asks for a test, and that one calls it" #t
  (once-more? "small-20?"
    (run '(typed (use small-20?) (: fits-20? (-> Integer Boolean)) (define (fits-20? n) (small-20? n))
                 (: pick-20 (-> (n : Integer where (fits-20? n)) Integer)) (define (pick-20 n) n)))))
(test-equal "it is only believed, and it is more than it was" #t
  (once-more? "size-20"
    (run '(begin (define (size-20 x) 1)
                 (typed (believe size-20 (-> Any Integer)) (: get-20 (-> Integer)) (define (get-20) (size-20 5)))))))
(test-equal "only the type is needed" '(2 . "")
  (run '(begin (typed (: size-20 (-> String Integer)) (define (size-20 s) 2))
               (typed (use size-20) (: got-20 (-> Integer)) (define (got-20) (size-20 "a")))
               (got-20))))
;; A procedure in a body has its own variables, and what a continuation gives them again is nobody else's.
(test-equal "a name of standard Scheme, in a body" '("s5" . "")
  (let ((answer (run '(begin (define (p-22)
                               (define (in-22)
                                 (typed (: keep-22 Any) (define keep-22 (call/cc (lambda (k) k)))
                                        (: exact-integer-sqrt (-> Integer String)) (define (exact-integer-sqrt n) "s"))
                                 (exact-integer-sqrt 1))
                               (in-22))
                             (define one-22 (p-22))
                             (typed (: h-22 (-> Integer)) (define (h-22) (let-values (((a b) (exact-integer-sqrt 17))) (+ a b))))
                             (string-append one-22 (number->string (h-22)))))))
    answer))
;; And a name of standard Scheme.  chibi and Gauche do not take such a one for that of the standard any more.
(run '(typed (believe go (-> (U Integer String))) (: called-21 Any) (define called-21 (go))
             (: square (-> Integer String)) (define (square n) "s")))
(test-equal "a name of standard Scheme" #t
  (let ((answer (run '(begin (import (only (scheme base) square))
                             (typed (: h-21 (-> Integer)) (define (h-21) (+ 1 (square 2))))))))
    (cond-expand ((or chibi gauche) (equal? "typed: this program is refused, and was not run" (car answer)))
                 (else (once-more? "square" answer)))))

;; What a procedure gives that keeps a continuation (#1490).
(test-equal "it is accepted" ""
  (cdr (run '(typed (: back-15 (-> Any Any)) (define back-15 (lambda (v) 0))
                    (: go-15 (-> Any Any)) (define (go-15 v) (back-15 v))
                    (: ask-15 (-> Any)) (define (ask-15) (call/cc (lambda (k) (set! back-15 (lambda (v) (k v))) 0)))))))
(test-equal "without a type line" #t
  (says? "a continuation can come back to a place before this, and then y-15 gets another value: needs a type line, such as (: y-15 ...)"
         (run '(typed (use ask-15) (define y-15 (ask-15))))))
(test-equal "with one" ""
  (cdr (run '(typed (use ask-15) (: z-15 Any) (define z-15 (ask-15)) (define six 6) (define (seven) (+ six 1))))))
(test-equal "for others it is a variable that gets other values" #t
  (says? "z-15 gets other values, and only the form that defines it sees when: define a procedure there that gives its value"
         (run '(typed (use z-15) z-15))))
;; An error has left the form, and a continuation comes back into it.
(run '(define back-17 #f))
(run '(define (put-17! k) (set! back-17 k)))
(run '(define (fails-17) (car '())))
(run '(define (left-17)
        (typed (believe put-17! (-> Any Void)) (believe fails-17 (-> Any))
               (: x Integer) (define x (call/cc (lambda (k) (put-17! k) 1)))
               (if (= x 1) (fails-17)))
        x))
(test-equal "back into a form that was left" '(2 . "")
  (run '(let ((first (guard (e (#t 'left)) (left-17)))) (if (eq? first 'left) (back-17 2) first))))

(test-end "typed-kept-in-a-procedure")
