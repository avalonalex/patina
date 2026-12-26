;;; What the checker says when something is wrong.  A complaint has the form of the program where it
;;; is, the expression that was being looked at, and lines of text.  In a line the strings are words,
;;; and (code x) is x as a program would write it.
(define-record-type complaint
  (make-complaint whose place lines) complaint?
  (whose complaint-whose) (place complaint-place) (lines complaint-lines))
(define (code x) (vector x))
(define whose (make-parameter '(0 . #f)))       ; the number of the form, and the name that it defines
(define place (make-parameter #f))      ; the expression that is being looked at

;;; `complain` is for what may not be so.  Then the look goes on as if it was, because there can be
;;; more to complain about.  `wrong` is for what makes no sense, and ends the look.  In both, a line
;;; that is #f is left out.
(define complaints '())                 ; so far; or #f where the first one ends everything; or
(define (complain . lines) (report (new-complaint lines)))      ; 'fine or 'wrong, where nobody
(define (report c)                                              ; listens
  (cond ((not complaints) (raise c))
        ((list? complaints) (set! complaints (cons c complaints)))
        (else (set! complaints 'wrong))))
(define (wrong . lines) (raise (new-complaint lines)))
(define (new-complaint lines) (make-complaint (whose) (place) (filter (lambda (l) l) lines)))

;; The value of the thunk, or what k makes of the complaint that has ended it.  A mistake in the
;; checker itself is a complaint too: a program is never accepted because of one.
(define (catch thunk k)
  (let* ((outer complaints)
         (x (call-with-current-continuation
             (lambda (out)
               (with-exception-handler
                (lambda (x)
                  (cond ((complaint? x) (out x))
                        ((variable? x) (raise-continuable x))   ; see `settled`
                        (else
                         (out (new-complaint
                               (list (list "I stumble over this:"
                                           (if (error-object? x) (error-object-message x)
                                               (code x)))))))))
                (lambda () (list (thunk))))))))
    (if (complaint? x) (begin (set! complaints outer) (k x)) (car x))))
(define (with-complaints start thunk)
  (let ((outer complaints))
    (set! complaints start)
    (let ((x (thunk))) (set! complaints outer) x)))
;; Is anything wrong in there?  Then #f, and nothing else is left of it.
(define (attempt thunk) (with-complaints #f (lambda () (catch thunk (lambda (c) #f)))))
;; For a look that is there to find out something for the next one.  k gets its value, and whether
;; it may stand, because nothing is wrong.  If the look came to no end, this is #f.
(define (quietly thunk k)
  (with-complaints 'fine
    (lambda ()
      (catch (lambda () (let ((x (thunk))) (k x (eq? complaints 'fine)))) (lambda (c) #f)))))

;;; There always is an answer, and nobody has to wait long for it.  So the work is counted, for one
;;; expression of the program: 1 for each look at a part of it, and 1 for 10 steps of the questions
;;; about types.
(define work 0)
(define steps-before 0)
(define work-limit 100000)
(define (begin-work!) (set! work 0) (set! steps-before (steps-so-far)))
(define (work!)
  (set! work (+ work 1))
  (if (> (+ work (quotient (- (steps-so-far) steps-before) 10)) work-limit)
      (wrong "this takes too long: say with ann what the procedures in it take and give")))
(define (larger-than? n x)              ; does it have more than n pairs?  It can be a circle
  (let next ((todo (list x)) (n n))
    (cond ((null? todo) #f) ((< n 0) #t)
          ((pair? (car todo)) (next (cons (caar todo) (cons (cdar todo) (cdr todo))) (- n 1)))
          ((vector? (car todo)) (next (append (vector->list (car todo)) (cdr todo))
                                      (- n 1 (vector-length (car todo)))))
          (else (next (cdr todo) n)))))
