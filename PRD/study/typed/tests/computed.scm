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
(type-rule! 'format-type
  (lambda (arguments)
    (if (and (pair? arguments) (string? (car arguments)))
        `(-> String ,@(types-in (car arguments)) String)
        '(-> String String))))          ; a text that is only known at run time can have no holes

(typed
  (believe format (-> String Any * String) by format-type)
  (write (format "~a is ~d years old, ~~100%" "Tom" 9)) (newline))

(define (try . forms)
  (forget-program!)
  (display (if (check-forms (cons '(believe format (-> String Any * String) by format-type) forms))
               "accepted" "refused"))
  (newline)
  (newline))
(try '(format "~a is ~d years old" "Tom" "nine"))
(try '(format "~a is ~d years old" "Tom"))
(try '(format "nothing" 1))
(try '(define (greet name) (string-append "<" (format "Hello ~s" name) ">")) '(greet "Tom")
     '(greet 'tom))
(try '(: line (-> String String)) '(define (line text) (format text)))
(try '(: line (-> String Integer String)) '(define (line text n) (format text n)))

;; The names in the answer mean what they mean where `believe` stands.  What was shown to the rule
;; is still the same type.
(define (pick n . xs) (list-ref xs n))
(define (size x) (if (string? x) (string-length x) 0))
(type-rule! 'pick-type
  (lambda (arguments)
    (let ((n (car arguments)) (xs (cdr arguments)))
      (and (exact-integer? n) (< -1 n (length xs))
           `(-> Integer ,@(map (lambda (x) 'Any) xs) ,(list-ref xs n))))))
(type-rule! 'size-type (lambda (arguments) '(-> Any Integer)))
(typed
  (define-type tree Integer)
  (believe pick (-> Integer Any * Any) by pick-type)
  (believe size (-> Any Integer) by size-type))
(define-syntax attempt
  (syntax-rules ()
    ((_ form ...)
     (begin
       (newline)
       (write (parameterize ((current-error-port (current-output-port)))
                (guard (e (#t (error-object-message e))) (typed form ...))))
       (newline)))))
(attempt (use pick)
  (define-record-type leaf (make-leaf a) leaf? (a leaf-a))
  (: make-leaf (-> String leaf))
  (string-append (leaf-a (pick 0 (make-leaf "a") 1)) (pick 1 5 "b")))
(attempt (use pick)
  (define-record-type tree (make-tree a) tree? (a tree-a))
  (: make-tree (-> String tree))
  (tree-a (pick 0 (make-tree "a"))))
(attempt (use size) (define-type Integer String) (string-append (size "abc") "!"))
(attempt (believe size (-> Any Any)) (+ 1 (size "abc")))
(attempt (believe size (-> Any Any) by a-rule-that-is-not-there) (size "abc"))
