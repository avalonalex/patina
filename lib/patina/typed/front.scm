;;; (check-forms '(form ...)) says what is wrong with a program, and nothing else happens to it.
;;; The answer is #t if nothing is wrong.
(define (check-forms forms)
  (listen (lambda () (look-at-program forms (lambda () start))) forms))
(define (listen look forms)             ; prints the complaints of this look.  Were there none?
  (= 0 (complaints-of look forms)))
(define (complaints-of look forms)      ; how many were there?
  (set! complaints '()) (set! assigned '()) (set! read-already '())
  (set! for-the-end '())
  (parameterize ((place forms)) (catch look report))
  (let* ((said (in-order (once-each (reverse complaints))))
         (shown (filter (lambda (c) (pair? (complaint-lines c))) said)))
    (set! complaints '())
    (for-each print-complaint shown)
    (if (null? said) 0 (max 1 (length shown)))))
;;; (expand-forms '(form ...)) is the same program without macros.  It is #f if something is not
;;; written as it has to be, and then it says what.
(define (expand-forms forms)
  (define new #f)
  (and (listen (lambda () (check-size! forms) (set! new (expand-program forms (lambda () #t)))) forms)
       (filter (lambda (form) (not (equal? form '(begin)))) new)))
;; What is known in the end, or #f if something is not written as it has to be.  see! gives what is
;; known before the program begins.
(define (look-at-program forms see!)
  (define sc #f)
  (check-size! forms) (begin-work!) (set! all-work 0)
  (let ((new (expand-program forms (lambda () (set! sc (see!))))))
    (and new
         (let ((items (as-lines (items-of new))))
           (check-lines! items sc)
           (let ((names (append (types-of-program items sc) (scope-names sc))))
             (look-at-block items
                            (fold believe-in (with-names names sc) (filter (kind? 'belief) items))
                            #f #t))))))
;; What is only believed of a procedure of this program is its type line, and then nobody looks at it.
(define (as-lines items)
  (define (defines? i j) (and (memq (car (item-names i)) (item-names j)) (not ((kind? 'line 'belief) j))))
  (map (lambda (i)
         (let ((d (and ((kind? 'belief) i) (any? (lambda (j) (and (defines? i j) j)) items))))
           (cond ((not d) i)
                 ((not ((kind? 'procedure) d))
                  (parameterize ((place (item-form i)))
                    (wrong "this is defined here, and it is no procedure: give it a type line")))
                 (else (set-item-expression! d #f)
                       (make-item 'line (item-form i) (item-names i) (item-expression i))))))
       items))
(define (believe-in i sc)
  (parameterize ((place (item-form i)))
    (with-outside (car (item-names i)) (type-written (item-expression i) sc) #f #f sc)))
(define (check-size! forms)
  (if (larger-than? 300000 forms)       ; that would be about 30,000 lines
      (wrong "this is a circle, or far too long"))
  (if (deeper-than? 1000 forms) (wrong "in this there are too many lists in each other"))
  (if (not (list? forms)) (wrong "I want a list of definitions and expressions")))
(define (in-order cs)                   ; those of the first form come first
  (let next ((cs cs) (out '()))
    (define (put c out)
      (if (or (null? out) (>= (car (complaint-whose c)) (car (complaint-whose (car out)))))
          (cons c out)
          (cons (car out) (put c (cdr out)))))
    (if (null? cs) (reverse out) (next (cdr cs) (put (car cs) out)))))
(define (once-each cs)                  ; a clause of a case-lambda can be read for several types,
                                        ; and a procedure without a type line at several calls
  (define (same? a b)
    (and (eq? (complaint-place a) (complaint-place b))
         (or (and (pair? (complaint-calls a)) (pair? (complaint-calls b)))
             (equal? (complaint-lines a) (complaint-lines b)))))
  (if (null? cs) '()
      (cons (car cs) (once-each (filter (lambda (c) (not (same? (car cs) c))) (cdr cs))))))

(define (print-complaint c)
  (define (print-part part) (if (string? part) (display part) 
                                 (print (vector-ref part 0) (vector-ref part 1))))
  (let* ((place (complaint-place c)) (name (cdr (complaint-whose c)))
         (from (or (assq place origins) (cons place (cons place (complaint-uses c)))))
         (form (second from)) (place (without-begin (as-written form (cddr from)))))
    (print-place (or (any? place-in-a-file (append (cdr from) (complaint-uses c)))
                     (any? place-in-a-file
                          (if (and (pair? places) (pair? form)) (filter pair? (pairs-on-top form)) '()))))
    (if name (begin (print name 60) (display ": ")))
    (if (not (string? place)) (begin (display "in ") (print place 60) (newline)))   ; a whole file
    (for-each (lambda (line)
                (display "  ")
                (for-each (lambda (part) (display " ") (print-part part))
                          (if (pair? line) line (list line)))
                (newline))
              (append
               (if (eq? (without-begin form) place) '() (list (list "this stands for" (vector form 60))))
               (complaint-lines c)
               (map (lambda (call) (list "this is what it does for" (vector (written call) 60)))
                    (first-ones (complaint-calls c) 3))))))
;; What stands for itself in a file, as x, comes as (begin x) from the reader.
(define (without-begin x)
  (if (and (pair? x) (eq? 'begin (car x)) (pair? (cdr x)) (null? (cddr x)) (not (pair? (second x))))
      (second x) x))
(define (print-place p)                 ; (file line . column), or #f
  (if p (for-each display (list (first p) ":" (second p) ":" (cddr p) ": "))))
(define (pairs-on-top l) (if (pair? l) (cons (car l) (pairs-on-top (cdr l))) '()))
(define (written form)                  ; as it stands in the program
  (cond ((assq form origins) => (lambda (from) (as-written (second from) (cddr from)))) (else form)))
;;; (watch-loops! #t): from now on one can see how the types of a loop are found.
(define watching? #f)
(define (watch-loops! on?) (set! watching? on?))
(define (show-round number xs types)
  (display "round ") (display number) (display ":")
  (for-each (lambda (x t i)
              (display (if (= i 0) " " "; ")) (print x 60) (display " is ")
              (print (show (if (text? t) 'procedure t)) 200))
            xs types (numbers-below (length xs)))
  (newline))
;; Of a form that comes out of these uses of macros: what of it somebody has written in the program.
(define (as-written form uses)
  (if (null? uses) form
      (any? (lambda (x) (and (part-of? x (last uses)) x)) (cons form uses))))
;; Like `write`, but with ' for quote on all systems, and the others like it.  What comes after
;; room characters is cut.
(define signs-before '((quote "'") (quasiquote "`") (unquote ",") (unquote-splicing ",@")))
(define (print x room)
  (define (out write x)
    (let ((p (open-output-string)))
      (write x p)
      (let ((s (get-output-string p))) (set! room (- room (string-length s))) (display s))))
  (let next ((x x))
    (define (in-brackets x) (out display "(") (next (car x)) (rest (cdr x)) (out display ")"))
    (define (rest x)
      (cond ((null? x)) ((<= room 0) (display " ..."))
            ((pair? x) (out display " ") (next (car x)) (rest (cdr x)))
            (else (out display " . ") (next x))))
    (cond ((identifier? x)
           (let ((x (spelled x)))
             (out write (cond ((assq x called) => cdr) (else (without-number x))))))
          ((and (pair? x) (pair? (cdr x)) (null? (cddr x)) (assq (spelled (car x)) signs-before))
           => (lambda (l) (out display (second l)) (next (second x))))
          ((and (or (pair? x) (vector? x)) (<= room 0)) (display "(...)"))
          ((pair? x) (in-brackets x))
          ((and (vector? x) (< 0 (vector-length x)))
           (out display "#") (in-brackets (vector->list x)))
          (else (out write x)))))
