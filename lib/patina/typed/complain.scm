;;; What the checker says when something is wrong.  A complaint has the expression that was being
;;; looked at, and lines of text.  In a line the strings are words, and (code x) is x as a program
;;; would write it.
(define-record-type complaint
  (make-complaint place lines) complaint?
  (place complaint-place) (lines complaint-lines))
(define (code x) (vector x))
(define place (make-parameter #f))      ; the expression that is being looked at

;;; `complain` is for what may not be so.  Then the look goes on as if it was, because there can be
;;; more to complain about.  `wrong` is for what makes no sense, and ends the look.  In both, a line
;;; that is #f is left out.
(define complaints '())                 ; so far; or #f where the first one ends everything; or
(define (complain . lines)              ; 'nobody-listens
  (let ((c (new-complaint lines)))
    (cond ((not complaints) (raise c))
          ((list? complaints) (set! complaints (cons c complaints))))))
(define (wrong . lines) (raise (new-complaint lines)))
(define (new-complaint lines) (make-complaint (place) (filter (lambda (l) l) lines)))

;; The value of the thunk, or what k makes of the complaint that has ended it.  A mistake in the
;; checker itself is a complaint too: a program is never accepted because of one.
(define (catch thunk k)
  (let* ((outer complaints)
         (x (call-with-current-continuation
             (lambda (out)
               (with-exception-handler
                (lambda (x)
                  (cond ((complaint? x) (out x))
                        ((error-object? x)
                         (out (new-complaint
                               (list (list "I stumble over this:" (error-object-message x))))))
                        (else (raise-continuable x))))  ; see `settled`
                (lambda () (list (thunk))))))))
    (if (complaint? x) (begin (set! complaints outer) (k x)) (car x))))
(define (with-complaints start thunk)
  (let ((outer complaints))
    (set! complaints start)
    (let ((x (thunk))) (set! complaints outer) x)))
;; Is anything wrong in there?  Then #f, and nothing else is left of it.
(define (attempt thunk) (with-complaints #f (lambda () (catch thunk (lambda (c) #f)))))
;; For a look that is only there to find out something for the next one.
(define (quietly thunk otherwise)
  (with-complaints 'nobody-listens (lambda () (catch thunk (lambda (c) otherwise)))))

;;; There always is an answer: so the steps are counted, for one expression of the program.
(define work 0)
(define work-limit 100000)
(define (work!)
  (set! work (+ work 1))
  (if (> work work-limit)
      (wrong "this takes too long: say with ann what the procedures in it take and give")))
