;;; The first datum is (patina-proof 1), which gives the version of the format.
;;; Then comes one datum for each declaration.  Bound variables are de Bruijn
;;; indices, and names of binders are for the reader only.  What the kernel makes
;;; itself (recursors) is not written: it is made again.
;;;
;;;   (var i)  (sort l)  (const name l ...)  (app f a)
;;;   (fun x A b)  (forall x A B)  (let x A v b)  (lit n)  (proj name i s)
;;;
;;; (claims (feature ...) (inductive ...)) is a type that has these features (kernel.scm) and
;;; no others, though the kernel might allow more.

;; x, if it is a list of n parts (or more, if more? is given).  What is
;; written must be all there is: nothing is passed over in silence.  Operands
;; have no order in Scheme, so this comes before what takes x apart.  And each
;; call counts, since a datum can hold one part many times over, and even
;; itself: #0=(app #0# #0#).  What is written is counted too, twice for each part
;; as it is read, so that the reader takes whatever the writer lets out.
(define calls-allowed 200000)
(define calls-left 0)
(define (set-parts-limit! n) (set! calls-allowed (* 2 n)))      ; for one declaration
(define (count!)
  (set! calls-left (- calls-left 1))
  (if (< calls-left 0) (error "too large for a file")))
(define (parts x n . more?)
  (count!)
  (if (and (list? x) ((if (pair? more?) >= =) (length x) n)) x (error "malformed" x)))

;; `write` and `read` need the host's stack for what is nested, and some hosts end
;; without a word when that is used up.  So there is a limit for the depth as well.
(define depth-allowed 5000)
(define (count-written! depth)
  (count!) (count!)
  (if (> depth depth-allowed) (error "nested too deeply for a file")))
(define (level->datum l depth)
  (define (part x) (level->datum x (+ depth 1)))
  (count-written! depth)
  (case (level-kind l)
    ((zero) 0)
    ((param) (level-a l))
    ((succ) (list 'succ (part (level-a l))))
    (else (list (level-kind l) (part (level-a l)) (part (level-b l))))))
(define (datum->level x)
  (cond ((eqv? x 0) (count!) level-zero)
        ((symbol? x) (count!) (level-param x))
        (else
         (case (car (parts x 2 'more))
           ((succ) (level-succ (datum->level (cadr (parts x 2)))))
           ((max) (parts x 3) (level-max (datum->level (cadr x)) (datum->level (caddr x))))
           ((imax) (parts x 3) (level-imax (datum->level (cadr x)) (datum->level (caddr x))))
           (else (error "not a level" x))))))

;; A name, if it is one.  (A host may read #:False as a symbol that is not the same as False
;; and has the same letters: what was printed could not be told from something else.)
(define (a-name x)
  (if (and (symbol? x) (not (eq? x (string->symbol (symbol->string x))))) (error "not a name" x) x))

(define (term->datum t)
  (set! calls-left calls-allowed)
  (write-term t 0))
(define (write-term t depth)
  (define (part x) (write-term x (+ depth 1)))
  (define (level l) (level->datum l (+ depth 1)))
  (count-written! depth)
  (cond ((bvar? t) (list 'var (bvar-index t)))
        ((sort? t) (list 'sort (level (sort-level t))))
        ((const? t) (cons* 'const (const-name t) (map level (const-levels t))))
        ((app? t) (list 'app (part (app-fn t)) (part (app-arg t))))
        ((let? t) (list 'let (let-name t) (part (let-type t)) (part (let-value t)) (part (let-body t))))
        ((lit? t) (list 'lit (lit-value t)))
        ((proj? t) (list 'proj (proj-of t) (proj-index t) (part (proj-struct t))))
        (else (list (if (lam? t) 'fun 'forall) (binder-name t)
                    (part (binder-type t)) (part (binder-body t))))))
(define (cons* a b rest) (cons a (cons b rest)))
(define (datum->term x)
  (case (car (parts x 2 'more))
    ((var)
     (parts x 2)
     (if (not (and (exact-integer? (cadr x)) (>= (cadr x) 0))) (error "malformed" x))
     (mk-bvar (cadr x)))
    ((sort) (mk-sort (datum->level (cadr (parts x 2)))))
    ((const) (mk-const (cadr x) (map datum->level (cddr x))))
    ((app) (parts x 3) (mk-app (datum->term (cadr x)) (datum->term (caddr x))))
    ((fun forall)
     (parts x 4)
     ((if (eq? (car x) 'fun) mk-lam mk-pi)
      (a-name (cadr x)) (datum->term (caddr x)) (datum->term (cadddr x)) 'explicit))
    ((let) (parts x 5) (mk-let (a-name (cadr x)) (datum->term (caddr x)) (datum->term (cadddr x))
                               (datum->term (list-ref x 4))))
    ((lit) (mk-lit (cadr (parts x 2))))
    ((proj) (parts x 4) (mk-proj (a-name (cadr x)) (caddr x) (datum->term (cadddr x))))
    (else (error "not a term" x))))

(define (declaration->datum env d)
  (set! calls-left calls-allowed)
  (let ((head (list (declaration-name d) (declaration-params d)))
        (type (write-term (declaration-type d) 0)))
    (case (declaration-kind d)
      ((axiom) (cons 'axiom (append head (list type))))
      ((definition theorem opaque)
       (cons (declaration-kind d)
             (append head (list type (write-term (declaration-value d) 0)))))
      ((inductive)
       (let* ((data (declaration-data d))
              (x (cons 'inductive
                       (append head (list (inductive-nparams data) type)
                               (map (lambda (c)
                                      (list c (write-term (declaration-type (environment-ref env c)) 0)))
                                    (inductive-constructors data))))))
         (if (inductive-claimed? data) (list 'claims (inductive-features data) x) x)))
      ((quotient) (and (eq? (declaration-name d) 'Quot) '(quotient)))
      (else #f))))

(define header '(patina-proof 1))
(define (write-declarations env port)
  (write header port) (newline port)
  (for-each (lambda (d)
              (let ((x (guard (e ((error-object? e) (refused (declaration-name d) e)))
                         (declaration->datum env d))))
                (if x (begin (write x port) (newline port)))))
            (environment-declarations env)))

(define (add-datum! env x)
  (set! calls-left calls-allowed)
  (if (and (pair? x) (eq? (car x) 'claims))
      (begin (parts x 3) (parts (caddr x) 5 'more)
             (if (not (eq? (car (caddr x)) 'inductive)) (error "malformed" x))
             (add-declaration! env (caddr x) (parts (cadr x) 0 'more)))
      (add-declaration! env x)))
(define (add-declaration! env x . claims)
  (if (pair? (cdr (parts x 1 'more)))
      (begin (a-name (cadr x)) (for-each a-name (parts (caddr (parts x 3 'more)) 0 'more))))    ; the parameters
  (case (car x)
    ((axiom) (parts x 4) (add-axiom! env (cadr x) (caddr x) (datum->term (cadddr x))))
    ((definition)
     (parts x 5)
     (add-definition! env (cadr x) (caddr x) (datum->term (cadddr x)) (datum->term (list-ref x 4))))
    ((opaque)
     (parts x 5)
     (add-opaque! env (cadr x) (caddr x) (datum->term (cadddr x)) (datum->term (list-ref x 4))))
    ((theorem)
     (parts x 5)
     (add-theorem! env (cadr x) (caddr x) (datum->term (cadddr x)) (datum->term (list-ref x 4))))
    ((inductive)
     (parts x 5 'more)
     (apply add-inductive! env (cadr x) (caddr x) (cadddr x) (datum->term (list-ref x 4))
            (map (lambda (c) (parts c 2) (cons (a-name (car c)) (datum->term (cadr c)))) (list-tail x 5))
            claims))
    ((quotient) (parts x 1) (add-quotient! env))
    (else (error "not a declaration" x))))

;; Raise the error e again, with the name of the declaration first.
(define (refused name e)
  (apply error (string-append "refused: " (error-object-message e)) name
         (map (lambda (i)
                (if (term? i) (guard (e (#t "a term that is too large to show")) (term->datum i)) i))
              (error-object-irritants e))))

;; Check everything a port has to say in a new environment, and answer it.
(define (check-declarations port)
  (let ((env (make-environment)))
    (define (next last)
      (guard (e (#t (error "refused: what follows this declaration cannot be read" last))) (read port)))
    (if (not (equal? (next 'nothing) header)) (error "refused: not a file of declarations, version 1" 'nothing))
    (let loop ((x (next 'nothing)) (last 'nothing))
      (if (eof-object? x)
          env
          (let ((name (cond ((equal? x '(quotient)) 'Quot)
                            ((and (list? x) (= (length x) 3) (eq? (car x) 'claims) (list? (caddr x))
                                  (pair? (cdr (caddr x))) (symbol? (cadr (caddr x)))) (cadr (caddr x)))
                            ((and (pair? x) (pair? (cdr x)) (symbol? (cadr x))) (cadr x))
                            (else (list 'after last)))))
            (guard (e ((error-object? e) (refused name e)))
              (add-datum! env x))
            (loop (next name) name))))))

;;; ---------------------------------------------------------------------------
;;; What a file says
;;; ---------------------------------------------------------------------------

;; The prelude's definitions in an environment of their own.
(define prelude #f)
(define (prelude-ref name)
  (if (not prelude)
      (let ((env (make-environment)))
        (for-each (lambda (d) (run-core env d)) standard)
        (set! prelude env)))
  (environment-ref prelude name))

;; A declaration without the names of its variables and universe parameters.
(define (nameless env d)
  (define (walk x)
    (cond ((not (pair? x)) (cond ((memq x (declaration-params d)) => length) (else x)))
          ((memq (car x) '(fun forall let)) (cons* (car x) '_ (map walk (cddr x))))
          ((eq? (car x) 'const) (cons* 'const (cadr x) (map walk (cddr x))))
          (else (cons (car x) (map walk (cdr x))))))
  (let* ((x (declaration->datum env d)) (x (if (eq? (car x) 'claims) (caddr x) x)))
    (cons (length (caddr x)) (map walk (cdddr x)))))

;; Is d what the prelude has under this name?  Of a theorem only the statement counts, and what
;; the kernel makes for a type is right if the type is.
(define (as-in-prelude? env d)
  (let ((p (prelude-ref (declaration-name d))) (kind (declaration-kind d)))
    ;; what cannot be written into a file is not in the prelude either
    (define (same? part)
      (guard (e ((error-object? e) #f)) (equal? (part (nameless env d)) (part (nameless prelude p)))))
    (define (of-the-type inductive-of)
      (as-in-prelude? env (environment-ref env (inductive-of (declaration-data d)))))
    (and p (eq? kind (declaration-kind p))
         (case kind
           ((constructor) (of-the-type constructor-inductive))
           ((recursor) (of-the-type recursor-inductive))
           ((quotient) #t)
           ((theorem) (same? cadr))
           ((inductive) (and (equal? (inductive-features (declaration-data d))
                                     (inductive-features (declaration-data p)))
                             (same? (lambda (x) x))))
           (else (same? (lambda (x) x)))))))

;; What has to be read to know what these terms say, beside the prelude: the names of all
;; definitions, types and axioms that they mention, and that these mention.  Not theorems:
;; what a term says does not depend on how something was proved.
(define (to-be-read env terms)
  (let ((seen (make-hash-table eq?)) (found '()))       ; names, and terms: one can stand in many places
    (define (new? x) (and (not (hash-table-exists? seen x)) (begin (hash-table-set! seen x #t) #t)))
    (define (walk t)
      (cond ((not (new? t)) #f)
            ((const? t) (visit (const-name t)))
            ((app? t) (walk (app-fn t)) (walk (app-arg t)))
            ((let? t) (walk (let-type t)) (walk (let-value t)) (walk (let-body t)))
            ((or (lam? t) (pi? t)) (walk (binder-type t)) (walk (binder-body t)))
            ((lit? t) (visit 'Nat))
            ((proj? t) (visit (proj-of t)) (walk (proj-struct t)))
            (else #f)))
    (define (visit name)
      (if (and (new? name) (not (eq? (declaration-kind (environment-ref env name)) 'theorem)))
          (let* ((d (environment-ref env name)) (kind (declaration-kind d)) (data (declaration-data d)))
            (if (not (or (as-in-prelude? env d) (memq kind '(constructor recursor))))
                (set! found (cons name found)))
            (case kind
              ((constructor) (visit (constructor-inductive data)))
              ((recursor) (visit (recursor-inductive data)))
              (else
               (walk (declaration-type d))
               (if (eq? kind 'definition) (walk (declaration-value d)))
               (if (eq? kind 'inductive)
                   (for-each (lambda (c) (walk (declaration-type (environment-ref env c))))
                             (inductive-constructors data))))))))
    (for-each walk terms)
    (reverse found)))

;; With all that is not ASCII between bars: a letter of another alphabet can look like one of ours.
(define (show x) (show-datum x #f))
(define (line text xs)
  (display text)
  (for-each (lambda (x) (display " ") (show x)) xs)
  (newline))
(define (select ok? xs)
  (cond ((null? xs) '()) ((ok? (car xs)) (cons (car xs) (select ok? (cdr xs)))) (else (select ok? (cdr xs)))))

;; A term in core notation, or #f if that is too large.  In memory one part can stand in many places,
;; and a small file that Lean wrote can say what nobody could print.
(define (in-print t)
  (guard (e ((error-object? e) #f)) (term->datum t) (term->core t)))

;; Say what is in an environment that was made from a file, and more about the theorems of
;; these names.  The answer is #f if one of them is not there, or cannot be printed.
(define (report env names)
  (let* ((ds (environment-declarations env))
         (theorems (select (lambda (d) (eq? (declaration-kind d) 'theorem)) ds))
         (others (select (lambda (d) (and (prelude-ref (declaration-name d)) (not (as-in-prelude? env d)))) ds)))
    (define (about name)
      (let ((d (environment-ref env name)))
        (if (not (memq d theorems))
            (begin (line "There is no theorem of this name:" (list name)) #f)
            (let* ((statement (lambda (name) (declaration-type (environment-ref env name))))
                   (axioms (axioms-used env name)) (whole? #t)
                   (mentioned (to-be-read env (map statement (cons name axioms)))))
              (define (what-it-says name)
                (or (in-print (statement name)) (begin (set! whole? #f) "(too large to be printed)")))
              (line "Theorem" (list name))
              (line " " (list (what-it-says name)))
              (line (if (null? axioms) "  It does not depend on any axioms." "  It depends on axioms:") '())
              (for-each (lambda (a) (line "   " (list a (what-it-says a)))) axioms)
              (let ((others (select (lambda (n) (not (memq n axioms))) mentioned)))
                (if (pair? others) (line "  To know what this says, read also:" others)))
              whole?))))
    (line (string-append "Checked: " (number->string (length ds)) " declarations, "
                         (number->string (length theorems)) " of them theorems.") '())
    (if (pair? others) (line "Not what the prelude has under these names:" (map declaration-name others)))
    (if (null? names)
        (let ((axioms (select (lambda (d) (eq? (declaration-kind d) 'axiom)) ds)))
          (if (pair? axioms) (line "Axioms:" (map declaration-name axioms)))
          (line "Theorems:" (map declaration-name theorems))
          #t)
        (let loop ((names names) (all? #t))
          (if (null? names) all? (loop (cdr names) (and (about (car names)) all?)))))))

;; Check what a port has to say, and print what is in it.  The answer is #f if anything is
;; refused or missing.
(define (check-port port . names)
  (let ((env (guard (e (#t (if (error-object? e)
                               (line (error-object-message e)
                                     (let ((xs (error-object-irritants e))) (if (pair? xs) (list (car xs)) '())))
                               (line "refused" '()))
                           #f))
               (check-declarations port))))
    (and env (report env names))))

;; The second check: the same for a file, and the end of the program, with an error, if the
;; answer is #f.  A program for it is
;;   (import (scheme base) (patina proof file))
;;   (check-file "theorems.txt" 'Nat.zero_add)
;; in a process of its own, started with --isolated-libraries.  Without that a directory
;; lib/patina/proof in the working directory would be taken in place of this library.
(define (check-file file . names)
  (if (not (call-with-input-file file (lambda (port) (apply check-port port names)))) (exit 1)))
