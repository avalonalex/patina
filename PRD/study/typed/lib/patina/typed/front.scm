;;; Programs.
(define program (with-names (basic-names) empty-scope))      ; everything that has been checked
(define (check-program forms)           ; the complaints, each with the name of the definition that it is in
  (let ((complaints '()))
    (define (try x thunk otherwise)     ; look at one definition, or expression
      (set! collected '())
      (let ((r (catch thunk (lambda (c) (set! collected (list c)) otherwise))))
        (set! complaints (append (map (lambda (c) (cons x c)) collected) complaints))
        r))
    (set-state! (list '() #f '() #f '() 1))
    (try #f (lambda ()
              (items forms program
                (lambda (items sc)
                  (for-each (lambda (i) (if (and (eq? (car i) 'value) (assigned? (second i) forms) (not (type-line-of (second i) items)))
                                            (wrong (second i) "a variable of the whole program that is assigned needs a type line"))) items)
                  (declare items forms sc
                    (lambda (sc ps) (run-items items forms ps sc #f try (lambda (sc r) (set! program sc))))))))
         #f)
    (without-repetition (filter (lambda (c) (pair? (complaint-lines (cdr c)))) (reverse complaints)))))
(define (without-repetition cs)         ; a text that is read at two calls can have the same mistake twice
  (define (same? a b) (and (eq? (complaint-place (cdr a)) (complaint-place (cdr b))) (equal? (complaint-expression (cdr a)) (complaint-expression (cdr b)))))
  (if (null? cs) '() (cons (car cs) (without-repetition (filter (lambda (c) (not (same? c (car cs)))) (cdr cs))))))
(define (type-line-of x items) (assq x (kind-of-items 'line items)))
;; `write`, but with ' for quote on every host.
(define (print x)
  (let print ((x (strip x)))
    (define (rest x) (cond ((pair? x) (display " ") (print (car x)) (rest (cdr x))) ((not (null? x)) (display " . ") (print x))))
    (cond ((and (pair? x) (eq? (car x) 'quote) (pair? (cdr x)) (null? (cddr x))) (display "'") (print (second x)))
          ((pair? x) (display "(") (print (car x)) (rest (cdr x)) (display ")"))
          (else (write x)))))
(define (print-complaint x+c)
  (let* ((x (car x+c)) (c (cdr x+c)) (where (or (complaint-place c) (complaint-expression c))))
    (if x (begin (print x) (display ": "))) (display "in ") (print where) (newline)
    (for-each (lambda (line)
                (display "  ")
                (for-each (lambda (part) (display " ") (cond ((string? part) (display part)) ((vector? part) (print (vector-ref part 0))) (else (print part)))) (if (pair? line) line (list line)))
                (newline))
              (complaint-lines c))))
(define (check-forms forms)
  (let ((complaints (check-program forms)))
    (for-each print-complaint complaints)
    (null? complaints)))

(define-syntax : (syntax-rules () ((_ name type) (begin))))
(define-syntax define-type (syntax-rules () ((_ name type) (begin)) ((_ name) (begin))))
(define-syntax believe (syntax-rules () ((_ name type) (begin))))
(define-syntax ann (syntax-rules () ((_ e type) e)))
(define (assert ok) (if (not ok) (error "assertion failed")))
(define-syntax typed (syntax-rules () ((_ form ...) (begin (check-forms '(form ...)) form ...))))
