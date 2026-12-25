(import (scheme base) (scheme write) (scheme eval) (scheme process-context) (patina typed))
(include "harness.scm")
;;; What is known to get through: each program is accepted, and goes wrong.  Chapter 17 of the
;;; course has the reasons.  If one of them is refused one day, that is good news, and the table
;;; there has to change.
;;;   (hole name (untyped form ...) form ...)
(define-syntax hole
  (syntax-rules () ((_ name (other ...) form ...) (gets-through 'name '(other ...) '(form ...)))))
(define (gets-through name others forms)
  (set! count (+ count 1))
  (let ((said (complaints-about forms)))
    (if said (fails! name (string-append "is refused, good news: " said)))
    (if (not (eq? crashed (run-it (append others forms)))) (fails! name "does not go wrong"))))

(hole other-code-changes-a-list
  ((define (spoil! l) (set-car! l "two")))
  (believe spoil! (-> (Listof Integer) Void))
  (: first+1 (-> (Listof Integer) Integer))
  (define (first+1 l) (if (pair? l) (begin (spoil! l) (+ 1 (car l))) 0))
  (first+1 (list 1 2 3)))
(hole trust () (string-length (trust 5 String)))
(hole believe
  ((define (answer) "42"))
  (believe answer (-> Integer))
  (+ 1 (answer)))
(hole eval () (eval '(car 5) (environment '(scheme base))))
;; `set-car!` has no type here, because a pair never changes.  One can believe it all the same.
(hole a-belief-that-lists-can-change
  ()
  (believe set-car! (-> (Pairof Any Any) Any Void))
  (: f (-> (Listof (Listof Integer)) Integer))
  (define (f l) (if (and (pair? l) (pair? (car l))) (begin (set-car! l '()) (car (car l))) 0))
  (f (list (list 1))))
;; Another program can do this with a name that a typed form takes with `use`.
(hole a-name-gets-another-value
  ((define (size x) (string-length x)) (define (change!) (set! size (lambda (x) "three"))))
  (believe size (-> String Integer))
  (believe change! (-> Void))
  (change!)
  (+ 1 (size "abc")))
;; There is one type for all ports, and no type says that a port is still open.
(hole a-port-of-the-other-kind () (read-char (open-output-string)))
(hole a-port-that-is-closed ()
      (let ((p (open-input-string "abc"))) (close-port p) (read-char p)))
;; What goes out as Any has no guard, and here nobody has read the inner text, because nobody
;; inside calls it.
(hole a-text-that-nobody-has-read
  ((define (call l) ((car l) 5)))
  (believe call (-> Any Any))
  (call (list (lambda (x) (car x)))))
;; An internal definition is one place.  If a continuation enters its right side again, the place
;; gets another value, and the procedures that were made before see that.  Standard Scheme forbids
;; it: "it is an error to invoke the continuation of an <init> more than once".
(hole a-definition-that-is-entered-again
  ()
  (: f (-> Integer))
  (define (f)
    (: k (U #f (-> Any Nothing)))
    (define k #f)
    (: old (U #f (-> Integer)))
    (define old #f)
    (: x Any)
    (define x (call-with-current-continuation (lambda (c) (set! k c) "abc")))
    (define g (if (string? x) (lambda () (string-length x)) (lambda () 0)))
    (let ((o old) (c k))
      (if o (o)
          (begin (set! old g)
                 (if c (c 5) 0)))))
  (f))
;; with let* there is a new variable each time, and nothing goes wrong
(good the-same-with-let*
  (: f (-> Integer))
  (define (f)
    (: k (U #f (-> Any Nothing)))
    (define k #f)
    (: old (U #f (-> Integer)))
    (define old #f)
    (let* ((x (ann (call-with-current-continuation (lambda (c) (set! k c) "abc")) Any))
           (g (if (string? x) (lambda () (string-length x)) (lambda () 0))))
      (let ((o old) (c k))
        (if o (o)
            (begin (set! old g)
                   (if c (c 5) 0))))))
  (f)
  3)
(finish)
