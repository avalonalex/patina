;; What is known to get through `(patina typed)`: each of these programs is accepted, and goes wrong.
;; Chapter 17 of docs/TYPED_LIBRARY.md has a table of them, with the reasons (#1315).  If one is refused one day, that
;; is good news, and the table has to change.
;;
;; (gap "what" (untyped form ...) form ...)   the checker sees only the forms after the untyped ones
;; (from-outside "what" form ...)             typed forms stand above it, and these are not checked
(import (scheme base) (scheme write) (scheme eval) (srfi 64) (patina typed) (patina typed check))

(define env (environment '(scheme base) '(scheme eval) '(patina typed words)))
(define (goes-wrong? thunk) (guard (e (#t #t)) (thunk) #f))
(define-syntax gap
  (syntax-rules ()
    ((_ what (untyped ...) form ...)
     (test-equal what '(accepted goes-wrong)
       (list (if (parameterize ((current-output-port (open-output-string))) (check-forms '(form ...)))
                 'accepted 'refused)
             (if (goes-wrong? (lambda () (eval '(let () untyped ... form ...) env))) 'goes-wrong 'runs))))))
(define-syntax from-outside
  (syntax-rules ()
    ((_ what form ...) (test-equal what #t (goes-wrong? (lambda () form ...))))))

(test-begin "typed-gaps")

(gap "untyped code changes a list"
  ((define (spoil! l) (set-car! l "two")))
  (believe spoil! (-> (Listof Integer) Void))
  (: first+1 (-> (Listof Integer) Integer))
  (define (first+1 l) (if (pair? l) (begin (spoil! l) (+ 1 (car l))) 0))
  (first+1 (list 1 2 3)))
;; here a pair never changes, but one can believe that set-car! is a procedure like others
(gap "typed code changes a list" ()
  (believe set-car! (-> (Pairof Any Any) Any Void))
  (: f (-> (Listof (Listof Integer)) Integer))
  (define (f l) (if (and (pair? l) (pair? (car l))) (begin (set-car! l '()) (car (car l))) 0))
  (f (list (list 1))))
(gap "trust" () (string-length (trust 5 String)))
;; What a procedure takes is looked at only if it stands in the trust itself.
(gap "a trust lets a procedure in a list take more" ()
  (: l (Listof (-> Integer Integer)))
  (define l (list (lambda (n) (if (integer? n) n (car n)))))
  (for-each (lambda (f) (f "a")) (trust l (Listof (-> Any Integer)))))
(gap "a trust lets more into a vector" ()
  (: v (Vectorof Integer))
  (define v (vector 1 2 3))
  (vector-fill! (trust v (Vectorof Any)) "a")
  (+ 1 (vector-ref v 0)))
(gap "believe" ((define (answer) "42")) (believe answer (-> Integer)) (+ 1 (answer)))
(gap "what is believed of a variable" ((define limit 5) (define (change!) (set! limit "five")))
  (believe limit Integer)
  (believe change! (-> Void))
  (change!)
  (+ 1 limit))
(gap "a name gets another value"
  ((define (size x) (string-length x)) (define (change!) (set! size (lambda (x) "three"))))
  (believe size (-> String Integer))
  (believe change! (-> Void))
  (change!)
  (+ 1 (size "abc")))
(gap "a procedure in a list that goes out as Any" ((define (call l) ((car l) "5")))
  (believe call (-> Any Any))
  (: add (-> Integer Integer))
  (define (add n) (+ n 1))
  (call (list add)))
(gap "eval" () (eval '(car 5) (environment '(scheme base))))
(gap "a port of the other kind" () (read-char (open-output-string)))
(gap "a port that is closed" () (let ((p (open-input-string "abc"))) (close-port p) (read-char p)))
(gap "a number that has no exact one" () (exact (/ 1. 0.)))

;; What a plain form defines has no guard.  And what is exported is guarded each time for itself.
(typed
  (: next (-> Integer Integer))
  (define (next n) (+ n 1)))
(from-outside "a plain form, called with anything" (next "5"))
(typed (export make-span width span?)
  (: make-span (-> Integer (n : Integer where (<= 0 n)) span))
  (define-record-type span (make-span from width) span? (from span-from) (width span-width))
  (: width (-> span (n : Integer where (<= 0 n))))
  (define (width s) (span-width s)))
(test-equal "the guard looks at what the maker of a record gets" #t (goes-wrong? (lambda () (make-span 10 -3))))
(typed (export keep! sum clear!)
  (: kept (Vectorof Integer))
  (define kept (vector))
  (: keep! (-> (Vectorof Integer) Void))
  (define (keep! v) (set! kept v))
  (: sum (-> Integer))
  (define (sum)
    (let ((v kept))
      (let next ((i 0) (n 0)) (if (< i (vector-length v)) (next (+ i 1) (+ n (vector-ref v i))) n))))
  (: clear! (-> (Vectorof Any) Void))
  (define (clear! v) (vector-fill! v '())))
(from-outside "one vector, as two things" (let ((v (vector 1 2))) (keep! v) (clear! v) (sum)))
(typed (export throw)
  (: add (-> Integer Integer))
  (define (add n) (+ n 1))
  (: throw (-> Nothing))
  (define (throw) (raise add)))
(from-outside "a procedure that is raised" ((guard (e ((procedure? e) e)) (throw)) "5"))

;; A continuation that untyped code keeps goes back to a definition that has finished.
(gap "untyped code goes back to a definition"
  ((define back #f)
   (define (mark x) (call-with-current-continuation (lambda (k) (set! back k) x)))
   (define rounds 0)
   (define (once-more!) (set! rounds (+ rounds 1)) (if (= rounds 1) (back "text"))))
  (believe mark (-> Integer Integer))
  (believe once-more! (-> Void))
  (define n (mark 5))
  (define m (+ n 1))
  (once-more!)
  m)

(test-end)
