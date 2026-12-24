;;; Types that are computed: the string says how many arguments there are, and of what kind.
(import (scheme base) (scheme write) (patina typed))

(define (format text . arguments)       ; ~a: anything; ~d: a whole number; ~s: a string
  (let ((out (open-output-string)))
    (let next ((cs (string->list text)) (as arguments))
      (cond ((null? cs) (get-output-string out))
            ((and (char=? (car cs) #\~) (pair? (cdr cs)))
             (cond ((char=? (cadr cs) #\~) (write-char #\~ out) (next (cddr cs) as))
                   (else (display (car as) out) (next (cddr cs) (cdr as)))))
            (else (write-char (car cs) out) (next (cdr cs) as))))))

;; The rule is a program like any other.  It gets the types of the arguments and gives a type.
(define (types-in text)
  (let next ((cs (string->list text)))
    (cond ((or (null? cs) (null? (cdr cs))) '())
          ((not (char=? (car cs) #\~)) (next (cdr cs)))
          (else (case (cadr cs)
                  ((#\a) (cons 'Any (next (cddr cs)))) ((#\d) (cons 'Integer (next (cddr cs))))
                  ((#\s) (cons 'String (next (cddr cs))))
                  (else (next (cddr cs))))))))
(type-rule! 'format
  (lambda (arguments)
    (if (and (pair? arguments) (string? (car arguments)))
        `(-> String ,@(types-in (car arguments)) String)
        '(-> String String))))          ; a text that is only known at run time can have no holes

(typed
  (believe format (-> String Any * String))
  (write (format "~a is ~d years old, ~~100%" "Tom" 9)) (newline))

(define (try . forms)
  (forget-program!)
  (display (if (check-forms (cons '(believe format (-> String Any * String)) forms)) "accepted"
               "refused"))
  (newline)
  (newline))
(try '(format "~a is ~d years old" "Tom" "nine"))
(try '(format "~a is ~d years old" "Tom"))
(try '(format "nothing" 1))
(try '(define (greet name) (string-append "<" (format "Hello ~s" name) ">")) '(greet "Tom")
     '(greet 'tom))
(try '(: line (-> String String)) '(define (line text) (format text)))
(try '(: line (-> String Integer String)) '(define (line text n) (format text n)))
