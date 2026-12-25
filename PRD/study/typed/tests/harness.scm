;;; Programs with what is expected of them.  Each is checked, and then run, so that a program which
;;; is said to go wrong really does.
;;;   (good name form ... value)     accepted, and its last expression gives the value
;;;   (bad name form ...)            refused, and running it raises an error
;;;   (strict name form ...)         refused, although it runs: what the checker cannot see
;;;   (refused name form ...)        refused, and not run here: it would not end, or only some
;;;                                  systems raise an error
;;;   (says "words" form ...)        refused, and the complaint has these words in it; not run
(define env
  (environment '(scheme base) '(scheme char) '(scheme cxr) '(scheme lazy) '(scheme case-lambda)
               '(scheme inexact) '(scheme write) '(scheme eval) '(patina typed)))
(define wrong 0)
(define count 0)
(define (say . l) (for-each display l) (newline))
(define (fails! name why) (set! wrong (+ wrong 1)) (say "*** " name ": " why))
(define crashed (list 'crashed))
(define (run-it forms) (guard (e (#t crashed)) (eval (cons 'let (cons '() forms)) env)))
(define (complaints-about forms)        ; #f if there are none
  (let* ((p (open-output-string))
         (fine? (parameterize ((current-output-port p)) (forget-program!) (check-forms forms))))
    (and (not fine?) (get-output-string p))))
(define show? #f)
(define (judge name forms kind expected)
  (set! count (+ count 1))
  (let ((said (complaints-about forms)) (result (if (eq? kind 'refused) crashed (run-it forms))))
    (if (and show? said) (say "-- " name ": " said))
    (case kind
      ((good) (if said (fails! name (string-append "is refused: " said))
                  (if (not (complaints-about (append forms '((car 5)))))
                      (fails! name "is accepted, because its end is thought to be out of reach")))
       (if (not (equal? result expected))
           (begin (fails! name "gives another value: ") (write result) (newline))))
      ((bad refused) (if (not said) (fails! name "is ACCEPTED, and goes wrong"))
       (if (not (eq? result crashed))
           (begin (fails! name "does not go wrong: ") (write result) (newline))))
      (else (if (not said) (fails! name "is accepted, good news"))
            (if (eq? result crashed) (fails! name "goes wrong"))))))
(define-syntax good
  (syntax-rules () ((_ name form ... value) (judge 'name '(form ...) 'good 'value))))
(define-syntax bad (syntax-rules () ((_ name form ...) (judge 'name '(form ...) 'bad #f))))
(define-syntax refused (syntax-rules () ((_ name form ...) (judge 'name '(form ...) 'refused #f))))
(define-syntax strict (syntax-rules () ((_ name form ...) (judge 'name '(form ...) 'strict #f))))
(define (has? text words)
  (let ((n (string-length words)))
    (let loop ((i 0))
      (and (<= (+ i n) (string-length text))
           (or (string=? words (substring text i (+ i n))) (loop (+ i 1)))))))
(define (says-it words forms)
  (set! count (+ count 1))
  (let ((said (complaints-about forms)))
    (if (not (and said (has? said words))) (fails! words (list "it says " said)))))
(define-syntax says (syntax-rules () ((_ words form ...) (says-it words '(form ...)))))
;; as says, and there is no other complaint: each begins with a line that is not moved in
(define (only-says-it words forms)
  (says-it words forms)
  (let look ((cs (string->list (or (complaints-about forms) ""))) (last #\newline) (n 0))
    (cond ((pair? cs)
           (look (cdr cs) (car cs)
                 (if (and (char=? last #\newline) (not (memv (car cs) '(#\space #\newline))))
                     (+ n 1) n)))
          ((not (= n 1)) (fails! words (list "there are" n "complaints"))))))
(define-syntax only (syntax-rules () ((_ words form ...) (only-says-it words '(form ...)))))
(define (finish) (say count " programs, " wrong " surprises") (exit (if (= wrong 0) 0 1)))
