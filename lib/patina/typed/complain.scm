;;; What the checker says when something is wrong.  A complaint knows in which form of the program
;;; it is, it has the expression that was being looked at, and lines of text.  In a line the strings
;;; are words, and (code x) is x as a program would write it.
(define-record-type complaint
  (make-complaint whose place uses calls lines) complaint?
  (whose complaint-whose) (place complaint-place) (uses complaint-uses)
  (calls complaint-calls)               ; of procedures without a type line, that lead here
  (lines complaint-lines))
(define (code x) (vector x 400))         ; and how much of it is printed
(define whose (make-parameter '(0 . #f)))       ; the number of the form, and what it defines
(define place (make-parameter #f))      ; the expression that is being looked at
(define uses (make-parameter '()))      ; and the uses of macros that it comes from, the last first

;; If the program comes from files: ((form file line . column) ...), for each list that stands there.
(define places '())
(define (place-in-a-file x) (cond ((assq x places) => cdr) (else #f)))

;;; `complain` is for what may not be so.  Then the look goes on as if it was, because there can be
;;; more to complain about.  `wrong` is for what makes no sense, and ends the look.  In both, a line
;;; that is #f is left out.  (A name with a ! at its end says that something is changed, or that
;;; there is a complaint if something is not so, as in `different!`.)
;;;
;;; `complaints` says who listens.  For the reader of the program it is a list, the newest one
;;; first.  In an `attempt` it is #f, and the first complaint ends the attempt.  And in a look that
;;; is only there to find out something, see `quietly`, it says how many there were.
(define complaints '())
(define (complain . lines) (report (new-complaint lines)))
(define (report c)
  (cond ((not complaints) (raise c))
        ((list? complaints) (set! complaints (cons c complaints)))
        (else (set! complaints (+ 1 complaints)))))
(define (wrong . lines) (raise (new-complaint lines)))
(define (new-complaint lines)
  (make-complaint (whose) (place) (uses) (readings) (filter (lambda (l) l) lines)))

;; The value of the thunk, or what k makes of the complaint that has ended it.  A mistake in the
;; checker itself is a complaint too: a program is never accepted because of one.
(define (message-of x)                  ; (error 'who "...") is possible, and then it can be a symbol
  (let ((m (error-object-message x))) (if (string? m) m (code m))))
(define (catch thunk k)
  (let ((x (call-with-current-continuation
            (lambda (out)
              (with-exception-handler
               (lambda (x)
                 (cond ((complaint? x) (out x))
                       ((or (variable? x) (round? x))  ; see `settled`, and `read-text`
                        (raise-continuable x))
                       (else
                        (out (new-complaint
                              (list (list "this is a mistake of the checker, not of the program:"
                                          (if (error-object? x) (message-of x)
                                              (code x)))))))))
               (lambda () (list (thunk))))))))
    (if (complaint? x) (k x) (car x))))
;; The value of the thunk, or what somebody has raised in it, if that is one of mine.  (`guard` would
;; do, but hundreds of them inside one another take very long.)
(define (stopped-by mine? thunk)
  (call-with-current-continuation
   (lambda (out)
     (with-exception-handler (lambda (x) (if (mine? x) (out x) (raise-continuable x))) thunk))))
(define (with-complaints start thunk)
  (let ((outer complaints))
    (set! complaints start)
    (let ((x (thunk))) (set! complaints outer) x)))
;; Is anything wrong in there?  Then #f, and nothing else is left of it.
(define (attempt thunk) (with-complaints #f (lambda () (catch thunk (lambda (c) #f)))))
;; For a look that is there to find out something for the next one.  k gets its value, and #t if
;; nothing is wrong.  If something makes no sense, the answer is #f, and k gets nothing.
(define (quietly thunk k)
  (with-complaints 0
    (lambda ()
      (catch (lambda () (let ((x (thunk))) (k x (eqv? 0 complaints)))) (lambda (c) #f)))))
;; How many complaints are there in it?  What makes no sense counts as very many.
(define (faults-in thunk)
  (with-complaints 0 (lambda () (catch (lambda () (thunk) complaints) (lambda (c) 1000)))))

;;; There always is an answer, and nobody has to wait long for it.  So the work is counted, for one
;;; expression of the program: 1 for each look at a part of it and for each fact that is learned,
;;; and 1 for 10 steps of the questions about types.  And `depth` says how many of the looks at new
;;; variables, see `settled`, are inside one another.  In a chain of procedures without type lines,
;;; where each calls the next one, all of them can be, and they would need too much memory.
(define work 0)
(define steps-before 0)
(define work-limit 100000)
(define depth (make-parameter 0))
(define depth-limit 300)
(define all-work 0)                     ; for the whole program, without what we are doing now
(define all-work-limit 200000)
(define (begin-work!)
  (set! all-work (+ all-work (work-so-far))) (set! work 0) (set! steps-before (steps-so-far)))
(define (work!)
  (set! work (+ work 1))
  (if (> (work-so-far) work-limit) (too-long)))
(set-worker! work!)
(define (all-work-done?) (> all-work all-work-limit))
(define (if-there-is-time thunk)
  (if (all-work-done?)
      (wrong "what stands before this has taken too long, so nobody looks at the rest:"
             "type lines for the procedures that it uses will help")
      (thunk)))
(define (work-so-far) (+ work (quotient (- (steps-so-far) steps-before) 10)))
(define (separately thunk)              ; its work is not counted for what we are in the middle of
  (let ((before (work-so-far)))
    (begin-work!)
    (let ((x (thunk))) (begin-work!) (set! work before) (set! all-work (- all-work before)) x)))
;; For an extra look, that nobody has to wait long for.  It can be left in the middle, see `once-more`.
(define (with-little-time thunk) (with-steps 20000 thunk))
(define (with-steps n thunk)
  (let ((less (- work-limit n)))
    (dynamic-wind (lambda () (set! work (+ work less))) thunk (lambda () (set! work (- work less))))))
(define work-aside 0)
(define (aside thunk)                   ; the same, if it only helps to say what is wrong: nobody counts it.
  (if (> work-aside 15000) #f           ; But if very much is wrong, there is no such help for the rest
      (let ((counted all-work) (before (work-so-far)))
        (dynamic-wind
         begin-work!
         (lambda () (with-steps 5000 thunk))
         (lambda ()
           (set! work-aside (+ work-aside (work-so-far)))
           (begin-work!) (set! work before) (set! all-work counted))))))
(define (too-long)
  (wrong (list "this takes too long: type lines for the procedures that it uses will help, or"
               (code 'ann) "around a" (code 'lambda))))
(define (larger-than? n x) (> (size x n) n))
(define (size x limit)                  ; how many pairs does it have?  It can be a circle, and
  (let next ((todo (list x)) (n 0))     ; nobody counts far beyond the limit
    (cond ((or (null? todo) (> n limit)) n)
          ((pair? (car todo)) (next (cons (caar todo) (cons (cdar todo) (cdr todo))) (+ n 1)))
          ((vector? (car todo)) (next (append (vector->list (car todo)) (cdr todo))
                                      (+ n 1 (vector-length (car todo)))))
          (else (next (cdr todo) n)))))
(define (deeper-than? n x)              ; are there lists in lists in lists, more than n of them?
  (let next ((l (if (vector? x) (vector->list x) x)))
    (and (pair? l) (or (= n 0) (deeper-than? (- n 1) (car l)) (next (cdr l))))))
