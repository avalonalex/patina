;;; A mistake at every place.  The accepted programs of the other tests are taken apart, and a
;;; mistake is put before one of their expressions: at every place, one after the other.  What comes
;;; out has to be refused.  Or if it is accepted, it has to give the same value as before: then
;;; nobody ever gets to that place.
;;;   planted.scm [NAME...]   the names of the tests that the programs are taken from
;;;   EFFORT=3                how many of a thousand mistakes are tried; 1000 is all of them
(import (scheme base) (scheme write) (scheme read) (scheme file) (scheme eval)
        (scheme process-context) (patina typed))
(include "harness.scm")
(define effort
  (let ((e (get-environment-variable "EFFORT"))) (or (and e (string->number e)) 3)))
(define seed 7)
(define (random n)
  (set! seed (modulo (+ (* seed 1103515245) 12345) 2147483648))
  (modulo (quotient seed 65536) n))
;; the checker complains of each in another way
(define mistakes
  '((car 5) (5) (string-length "a" "b") (vector-ref (vector 1) 1) a-name-that-nobody-defines))

;; (in-... e k) calls k with each version of e that has a mistake in it
(define mistake (car mistakes))
(define (in-expression e k)
  (k (list 'begin mistake e))
  (if (pair? e) (inside e k)))
(define (in-part l n in k)              ; the element n of a list, with the procedure for it
  (let ((before (first-ones l n)) (after (list-tail l n)))
    (if (pair? after) (in (car after) (lambda (new) (k (append before (cons new (cdr after)))))))))
(define (first-ones l n) (if (= n 0) '() (cons (car l) (first-ones (cdr l) (- n 1)))))
(define (in-parts l from in k)          ; all elements from that one on
  (let loop ((n from))
    (if (and (list? l) (< n (length l))) (begin (in-part l n in k) (loop (+ n 1))))))
(define (in-expressions l from k) (in-parts l from in-expression k))
(define (in-body l from k) (in-parts l from in-form k))
(define (in-binding b k) (in-expressions b 1 k))
(define (in-clause c k)                 ; of cond
  (in-parts c 0 (lambda (e k) (if (not (memq e '(else =>))) (in-expression e k))) k))
(define (in-later-parts c k) (in-expressions c 1 k))
(define (inside e k)
  (case (car e)
    ((quote quasiquote let-syntax letrec-syntax) #f)
    ((if and or begin when unless assert delay delay-force) (in-expressions e 1 k))
    ((set!) (in-expressions e 2 k))
    ((ann trust) (in-part e 1 in-expression k))
    ((lambda) (in-body e 2 k))
    ((let let* letrec letrec* let-values let*-values parameterize)
     (let ((n (if (pair? (cdr e)) (if (symbol? (cadr e)) 2 1) 1)))
       (in-part e n (lambda (bs k) (in-parts bs 0 in-binding k)) k)
       (in-body e (+ n 1) k)))
    ((do)
     (in-part e 1 (lambda (bs k) (in-parts bs 0 in-binding k)) k)
     (in-part e 2 (lambda (l k) (in-expressions l 0 k)) k)
     (in-expressions e 3 k))
    ((cond) (in-parts e 1 in-clause k))
    ((case) (in-part e 1 in-expression k) (in-parts e 2 in-later-parts k))
    ((case-lambda) (in-parts e 1 (lambda (c k) (in-body c 1 k)) k))
    ((guard) (in-part e 1 (lambda (l k) (in-parts l 1 in-clause k)) k) (in-body e 2 k))
    (else (if (not (memq (car e) macros)) (in-expressions e (if (pair? (car e)) 0 1) k)))))
(define (in-form e k)                   ; of a body, or of a program
  (if (not (pair? e)) (in-expression e k)
      (case (car e)
        ((define) (if (pair? (cdr e)) (if (pair? (cadr e)) (in-body e 2 k) (in-expressions e 2 k))))
        ((define-values) (in-expressions e 2 k))
        ((begin) (in-body e 1 k))
        ((: define-type define-record-type define-syntax define-lemma believe use export) #f)
        (else (in-expression e k)))))
(define macros '())                     ; the names of those that a program defines itself
(define (macros-in e)
  (cond ((not (pair? e)) '())
        ((and (eq? (car e) 'define-syntax) (pair? (cdr e))) (list (cadr e)))
        (else (append (macros-in (car e)) (macros-in (cdr e))))))

(define seen 0)
(define never-reached 0)
(define (try-all name forms expected)
  ;; some of the programs need what stands before them in their file
  (define alone 'not-asked)
  (define (alone?)
    (if (eq? alone 'not-asked) (set! alone (not (complaints-about forms))))
    alone)
  (define (look forms)
    (set! count (+ count 1))
    (cond ((complaints-about forms) (set! seen (+ seen 1)))
          ((equal? (run-it forms) expected) (set! never-reached (+ never-reached 1)))
          (else (fails! name "goes wrong and is accepted, with a mistake in it:")
                (write forms) (newline))))
  (set! macros (macros-in forms))
  (in-body forms 0
           (lambda (new)
             (for-each
              (lambda (m)
                (if (and (< (random 1000) effort) (alone?)) (look (with-mistake new m))))
              mistakes))))
(define (with-mistake e m)              ; m where the first of the mistakes was put
  (cond ((eq? e mistake) m)
        ((pair? e) (cons (with-mistake (car e) m) (with-mistake (cdr e) m)))
        (else e)))
(define (forms-of file)
  (call-with-input-file file
    (lambda (p)
      (let loop ((l '()))
        (let ((x (read p))) (if (eof-object? x) (reverse l) (loop (cons x l))))))))
(define (from-file name)
  (for-each
   (lambda (form)
     (if (and (pair? form) (eq? (car form) 'good))
         (let* ((l (reverse (cddr form))) (forms (reverse (cdr l))))
           (try-all (cadr form) forms (car l)))))
   (forms-of (string-append name ".scm"))))
(for-each from-file
          (let ((names (cdr (command-line))))
            (if (pair? names) names
                '("changes" "conditions" "everyday" "exercises" "found" "good-1" "good-2" "larger"
                  "loops" "macros" "named-types" "names" "numbers" "order" "predicates"
                  "procedures" "products" "refused-once" "values" "variables" "vectors"))))
(say seen " are refused, and in " never-reached " nobody gets to the mistake")
(finish)
