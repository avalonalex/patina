;;; What helps, after a complaint that an expression is not what it has to be.  The complaint names
;;; both types already.  So a hint is about what one cannot see in them, and there is one at most.
;;; t is the type of the expression e, rest is what of it is not in want, and r the whole result.
(define (nobody-has-said-it e t want sc) (and (not (none? (meet t want))) (nobody-has-said e sc)))
(define (hint e r t rest want sc)
  (let* ((b (and (symbol? e) (lookup e sc))) (v (and b (eq? 'variable (car b)) (second b)))
         (form (place))                 ; e stands in it
         (some-fit? (not (none? (meet t want)))))
    (cond
     ((and (eq? t 'any) (pair? e) (says-any? (car e) sc))
      => (lambda (maker)
           (list "the type line of" (code maker)
                 "says Any for this field: say there what it holds")))
     ((and (eq? want 'void) (not (fits? t 'void)))
      "if nobody needs the value, write Any in the place of Void")
     ((and some-fit? v (variable-holds v))
      (append (if (only-again? e sc) (list "a continuation can come back and give" (code e) "another value,")
                  (list (code e) "is assigned somewhere,"))
              '("so a test does not tell what it is later: give the value a name with let, and test that")))
     ((and (eq? rest 'void) (else-missing? e))
      "it does not always give a value: an else is missing")
     ((none? want) (and (not (nothing-is-written?)) no-value-fits))
     ((and (tagged? t 'fn 'both) (tagged? want 'fn)) (where-they-differ t want))
     ((and (tagged? want 'pair) (exact-length want) (fits? t '(use Listof any))
           (not (eqv? (exact-length t) (exact-length want))))
      (list (code (show want)) "is for lists with exactly" (counted (exact-length want) "element")
            "and (Listof ...) for those of any length"))
     ((good-for-reading? t want)
      (if (defined-in-program e sc)
          (list "who gets it can write into it, so its type line has to say what it may hold:"
                (code (list ': e (show (generally want)))))
          (list "who gets it can write into it, so say what it may hold, in the type line that it"
                "comes from or where it is made:"
                (code (list 'ann '... (show (generally want)))))))
     ((and some-fit? (call? e sc) (not (always-the-same? r sc)))
      (cond ((or (standard? (car e) 'vector-ref sc) (reads-a-field? (car e) sc))
             "each reading can give another value: give this one a name with let, and test that")
            ((eq? rest 'false)
             "each call can give another value: give this one a name with let, and test that")
            (else #f)))
     ((and (pair? form) (standard? (car form) 'vector-set! sc) (eq? e (last form)))
      (let ((x (second form)))
        (if (defined-in-program x sc)
            (list "if it is to hold this too, say so with a type line:"
                  (code (list ': x '(Vectorof ...))))
            '("if the vector is to hold this too, say so in the type line that it comes from or"
              "where it is made: (ann ... (Vectorof T))"))))
     ((and (form-of? form 'parameterize) (any? (lambda (b) (eq? e (second b))) (second form)))
      "if the parameter is to hold this too, say so where it is made: (ann ... (Parameterof T))")
     ((and (tagged? t 'rec 'own) (null? (cddr t)) (tagged? want (car t))
           (eqv? (second t) (second want)))
      (list "nobody has said what this" (code (show t)) "was made for, so nothing can be written"
            "into it"))
     ((and (not (equal? rest want)) (equal? (show rest) (show want)))
      '("two types have this name: there are two definitions or two (All (A) ...), or one that"
        "means another type at each call"))
     (else #f))))
(define (nobody-has-said e sc)          ; what e is, if it is a parameter
  (let* ((b (and (symbol? e) (lookup e sc)))
         (whose (and b (eq? 'variable (car b)) (variable-untyped? (second b)))))
    (and whose
         (append (list "nobody has said what" (code e) "is:")
                 (cond
                   ((symbol? whose) (list (code whose) needs-a-line (code (list ': whose '(-> ...)))))
                   ((text? whose)
                    (list (code (text-name whose)) needs-a-line
                          (code (list ': (text-name whose) '(-> ...))) "at the start of the loop"))
                   (else
                     '("say what the procedure takes and gives, with"
                       "(ann (lambda ...) (-> ...))")))))))
(define needs-a-line "needs a type line, such as")      ; see also `most-important`
(define nothing-is-written? (make-parameter #f))        ; as in the line of `format`, see computed.scm
(define no-value-fits
  '("no value fits here.  If nobody has written Nothing, it was not found out what a procedure"
    "takes: say it where it is made, with (ann ... (-> ...))"))
(define (good-for-reading? t want)      ; and not for writing, because its parts are not the same
  (define (parts-of t) (if (tagged? t 'vec) (cdr t) (field-types t)))
  (and (tagged? t 'vec 'rec) (tagged? want (tag t))
       (or (tagged? t 'vec) (and (eqv? (second t) (second want)) (pair? (cddr t))))
       (every? (lambda (p) (fits? (car p) (cdr p))) (map cons (parts-of t) (parts-of want)))))
(define (generally t)                   ; what can be written into a (Box 1) will not always be 1
  (if (tagged? t 'vec) (list 'vec (general-type (second t)))
      (cons 'rec (cons (second t) (map general-type (cddr t))))))
(define (call? e sc) (and (pair? e) (not (eq? 'word (car (or (lookup (car e) sc) '(#f)))))))
(define (always-the-same? r sc)         ; as (car x) is, or a field of x that nobody can write into
  (let next ((o (result-object r)))
    (if (pair? o) (next (second o))
        (and o (any? (lambda (b) (eqv? o (object-of (cdr b)))) (scope-names sc))))))
(define (object-of entry)               ; of a name, if it always has the same value, or #f
  (case (car entry)
    ((variable) (variable-object (second entry)))
    ((object) (second entry))
    (else #f)))
(define (else-missing? e)
  (or (and (form-of? e 'if) (= 3 (length e))) (form-of? e 'when 'unless)
      (and (form-of? e 'cond 'case) (not (eq? 'else (car (last e)))))))
(define (exact-length t)                ; of the lists in the type t, or #f
  (cond ((eq? t 'null) 0)
        ((tagged? t 'pair) (let ((n (exact-length (third t)))) (and n (+ n 1))))
        (else #f)))
(define (where-they-differ t want)      ; a procedure takes something else than it will be given
  (let* ((given (fn-params want)) (n (length given))
         (f (if (tagged? t 'fn) t       ; or the first that takes so many arguments
                (or (any? (lambda (f) (and (parameters-for f n) f)) (cdr t)) (second t))))
         (ids (map (lambda (v) (fresh (spelling v))) (fn-vars f)))
         (params (parameters-for (instance f ids) n)))
    (define (says-too-much? p)          ; if anything stands for its type variables
      (any? (lambda (id) (memq '- (signs id p))) ids))
    (define (differ given p)
      (let ((p (substitute (map (lambda (id) (cons id 'any)) ids) p)))
        (cond ((fits? given p) #f)
              ((none? p) (and (not (nothing-is-written?)) no-value-fits))
              (else (list "it takes" (code (show p)) "and may be given"
                          (code (show (unfit given p))))))))
    (if (not params)
        (list "it has to take" (counted n "argument") "and does not")
        (any? (lambda (g+p) (and (not (says-too-much? (cdr g+p))) (differ (car g+p) (cdr g+p))))
              (map cons given params)))))
