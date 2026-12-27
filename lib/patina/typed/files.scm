;;; (check-files file ...): programs and libraries in files.  A file with type lines, whose name ends
;;; in .types, is for the file before it.
(define library-folders (make-parameter '()))
(define (check-file file . type-files) (apply check-files file type-files))
(define (check-files . files)
  (define (types? file) (equal? ".types" (end-of file 6)))
  (dynamic-wind
   (lambda () (begin-files! standard-names) (set! libraries-seen '()) (set! files-read 0)
           (splice! (list (list 'include included) (list 'cond-expand chosen)
                          (list 'typed without-use))))
   (lambda ()
     (let next ((files files) (fine? #t))
       (if (null? files) fine?
           (let more ((types '()) (others (cdr files)))
             (if (and (pair? others) (types? (car others)))
                 (more (cons (car others) types) (cdr others))
                 (let ((ok? (check-one (car files) (reverse types))))
                   (next others (and ok? fine?))))))))
   (lambda () (end-files!) (splice! '()))))
(define libraries-seen '())             ; ((name . what) ...): a library, or `refused`, or `open` while
                                        ; we are in the middle of it

;;; Names of files.
(define (end-of s n) (string-copy s (max 0 (- (string-length s) n))))
(define (folder file)                   ; with the / at its end
  (let next ((n (string-length file)))
    (if (or (= n 0) (char=? #\/ (string-ref file (- n 1)))) (string-copy file 0 n) (next (- n 1)))))
(define (types-beside file)             ; area.types next to area.sld, which can stay as it is
  (let ((name (string-append (string-copy file 0 (max 0 (- (string-length file) 4))) ".types")))
    (if (and (member (end-of file 4) '(".sld" ".scm")) (there? name)) (list name) '())))
(define (path-of name)                  ; (a b 1) is a/b/1.sld
  (define (part x) (if (symbol? x) (symbol->string x) (number->string x)))
  (fold (lambda (x path) (string-append path "/" (part x))) (part (car name)) (cdr name)))
(define (library-name? x)
  (and (list? x) (pair? x)
       (every? (lambda (p) (or (symbol? p) (and (exact-integer? p) (<= 0 p)))) x)))
(define (root file name)                ; where others are looked for that this library imports, or a
  (let ((end (if name (string-append (path-of name) ".sld") ""))) ; program, if name is #f
    (if (and name (equal? end (end-of file (string-length end))))
        (string-copy file 0 (- (string-length file) (string-length end)))
        (folder file))))
(define (file-with name root)           ; the library with this name, or #f
  (any? (lambda (folder)
          (let ((file (string-append folder (path-of name) ".sld"))) (and (there? file) file)))
        (cons root (map (lambda (f) (string-append f "/")) (library-folders)))))

;;; Reading.
(define files-read 0)                   ; by an include
(define (forms-in file)
  (if (not (there? file)) (wrong (string-append file ": there is no such file")))
  (let ((x (guard (e ((error-object? e) (error-object-message e)))
             (list (read-file file (lambda (x line column) (note-place! x file line column)))))))
    (if (string? x) (wrong x) (car x))))
;; What stands in the place of (include name ...).  The files are looked for beside the one in which
;; this stands, as Patina and Gauche do; chibi does that where it was started.
(define (included names)
  (let ((here (place-now)))
    (if (not here) (wrong "a macro makes this, and the systems do not agree where the file is then"))
    (append-map (lambda (name)
                  (if (not (string? name)) (wrong "I want the name of a file, a string"))
                  (set! files-read (+ files-read 1))
                  (if (> files-read 500)
                      (wrong "these files include each other, or there are too many"))
                  (forms-in (if (equal? "/" (string-copy name 0 (min 1 (string-length name)))) name
                                (string-append (folder (first here)) name))))
                names)))
;; What stands in (typed (use x ...) form ...).  In a file everybody knows where x comes from.
(define (without-use forms)
  (if (and (pair? forms) (pair? (car forms)) (eq? 'use (caar forms))) (cdr forms) forms))
;; And of (cond-expand clause ...): the first one that this system would take.
(define root-now (make-parameter ""))
(define (chosen clauses)
  (define (has-library? name)
    (or (and (library-name? name)
             (or (assoc name libraries-seen) (file-with name (root-now))))
        (eval (list 'cond-expand (list (list 'library name) #t) '(else #f))
              (environment '(scheme base)))))
  (define (so? r)
    (cond ((symbol? r) (or (eq? r 'else) (memq r (features))))
          ((not (and (list? r) (pair? r))) (wrong "this is no name of a feature:" (list (code r))))
          ((eq? (car r) 'and) (every? so? (cdr r)))
          ((eq? (car r) 'or) (any? so? (cdr r)))
          ((not (and (= 2 (length r)) (memq (car r) '(library not))))
           (wrong "I do not know this condition:" (list (code r))))
          ((eq? (car r) 'not) (not (so? (second r))))
          (else (has-library? (second r)))))
  (let ((c (any? (lambda (c) (and (so? (as-data (car c))) c)) clauses)))
    (if c (cdr c) (wrong "no clause fits this system, and then not all systems go on"))))

;;; A file is some libraries, and perhaps a program after them.
(define (check-one file more-types)
  (let ((fine? #t) (parts '()))
    (if (not (without-complaint file #f (lambda () (set! parts (parts-of file (forms-in file))))))
        #f
        (let ((types (append (types-beside file) more-types)))
          (for-each (lambda (p) (if (not (look-at p types file)) (set! fine? #f))) parts)
          fine?))))
;; A part is (name import-sets exports forms), and the name of the program is #f.  exports: the forms
;; (export x ...).
(define (parts-of file forms)
  (define (import? f) (and (pair? f) (eq? 'import (car f)) (list? f)))
  (let next ((forms forms) (parts '()) (sets '()))
    (cond ((and (pair? forms) (null? sets) (pair? (car forms)) (eq? 'define-library (caar forms)))
           (next (cdr forms) (cons (library-part file (car forms)) parts) '()))
          ((and (pair? forms) (import? (car forms)))
           (next (cdr forms) parts (append sets (cdar forms))))
          (else (reverse (if (and (null? forms) (null? sets)) parts
                             (cons (list #f sets '() forms) parts)))))))
(define (library-part file form)
  (if (not (and (list? form) (pair? (cdr form)) (library-name? (second form))))
      (at form (lambda () (wrong "this is no library:" (list (code form))))))
  (parameterize ((root-now (root file (second form))))
    (let next ((ds (cddr form)) (sets '()) (exports '()) (forms '()))
      (if (null? ds) (list (second form) sets exports forms)
          (let ((l (at (car ds) (lambda () (declared (car ds))))))
            (next (append (first l) (cdr ds)) (append sets (second l)) (append exports (third l))
                  (append forms (fourth l))))))))
(define (declared d)                    ; (declarations import-sets exports forms), what d stands for
  (define l (if (and (list? d) (pair? d)) (cdr d) '()))
  (define (export? e)
    (or (symbol? e)
        (and (list? e) (= 3 (length e)) (every? symbol? e) (eq? 'rename (car e)))))
  (case (and (pair? d) (car d))
    ((import) (list '() l '() '()))
    ((export)
     (for-each (lambda (e) (if (not (export? e)) (wrong "this cannot be exported:" (list (code e))))) l)
     (list '() '() (list d) '()))
    ((begin) (list '() '() '() l))
    ((include) (list '() '() '() (included l)))
    ((include-library-declarations) (list (included l) '() '() '()))
    ((cond-expand) (list (chosen l) '() '() '()))
    (else (wrong "I do not know this declaration of a library"))))

;;; What is imported comes first.
(define (look-at part types file)       ; is it accepted?
  (let ((name (first part)) (sets (second part)) (lines '()) (here (root file (first part))))
    (define (seen! what) (if name (set! libraries-seen (cons (cons name what) libraries-seen))))
    (seen! 'open)
    (let ((new
           (and (without-complaint file name
                  (lambda ()
                    (for-each (lambda (set)
                                (at set (lambda () (get-ready! (library-in set) here))))
                              sets)
                    (set! lines (append-map type-lines types))))
                (parameterize ((root-now here))
                  (look-at-part name sets (third part) lines (fourth part) library-seen
                                (lambda (new wrong with without unknown believed)
                                  (summary file name wrong with without unknown believed)
                                  new))))))
      (seen! (or new 'refused))
      (and new #t))))
(define (library-seen name) (cdr (assoc name libraries-seen)))
(define (get-ready! name root)
  (define (seen! what) (set! libraries-seen (cons (cons name what) libraries-seen)))
  (if (not (library-name? name)) (wrong "this names no library"))
  (let ((old (assoc name libraries-seen)))
    (cond ((not old)
           (let ((standard (standard-library name)) (file (file-with name root)))
             (cond (standard (seen! standard))
                   ((not file) (seen! (unchecked-library name '() #f)))
                   (else (follow file name seen!)))))
          ((eq? 'open (cdr old)) (wrong "these libraries import each other")))
    (if (eq? 'refused (library-seen name))
        (wrong (list (code name) "was refused, so nobody looks at what imports it")))))
(define (follow file name seen!)        ; the file of a library that somebody imports
  (let* ((parts (quiet (lambda () (parts-of file (forms-in file)))))
         (part (and parts (any? (lambda (p) (and (equal? name (first p)) p)) parts)))
         (types (types-beside file)))
    (cond ((not part) (seen! (unchecked-library name '() #f)))
          ((or (pair? types)
               (any? (lambda (set)
                       (member (library-in set) '((patina typed) (patina typed notation))))
                     (second part)))
           (separate-look (lambda () (look-at part types file))))
          ;; if it defines no variable, then it needs no types: its macros are known, if they are
          ;; made with syntax-rules
          ((and (every? (lambda (f) (and (pair? f) (eq? 'define-syntax (car f)))) (fourth part))
                (let ((said (open-output-string)) (before libraries-seen) (ok? #f))
                  (parameterize ((current-output-port said))
                    (separate-look (lambda () (set! ok? (look-at part types file)))))
                  (if ok? (display (get-output-string said)) (set! libraries-seen before))
                  ok?)))
          (else (seen! (unchecked-library name (names-of-unchecked part) #t))))))
;; The names that a library exports which nobody has checked.  What it only passes on from standard
;; Scheme is known.
(define (names-of-unchecked part)
  (define forms (fourth part))
  (define (defines? x f)                ; is there a form such as (define x ...), or
    (and (pair? f)                      ; (define-it (x ...) ...)?
         (or (and (symbol? (car f)) (pair? (cdr f)) (equal? "def" (start-of (car f) 3))
                  (or (eq? x (second f)) (and (pair? (second f)) (eq? x (car (second f))))))
             (any-part? (lambda (f) (defines? x f)) f))))
  (define standard
    (append-map (lambda (set)
                  (or (and (standard-library (library-in set))
                           (quiet (lambda () (import-names set standard-library #f))))
                      '()))
                (second part)))
  (map (lambda (e)
         (let* ((x (if (pair? e) (second e) e)) (old (assq x standard)))
           (cons (if (pair? e) (third e) e)
                 (if (and old (not (defines? x forms))) (cdr old) (unchecked-meaning x (first part))))))
       (append-map cdr (third part))))
(define (start-of x n) (let ((s (symbol->string x))) (string-copy s 0 (min n (string-length s)))))
(define (any-part? p l) (and (pair? l) (or (p (car l)) (any-part? p (cdr l)))))
;; A file of types can use three words, which the program itself may not know.
(define (type-lines file)
  (map (lambda (form)
         (if (not (and (list? form) (pair? form) (memq (car form) '(: define-type believe))))
             (at form
               (lambda ()
                 (wrong (list "in" file "I want type lines, define-type and believe, and not")
                        (list (code form))))))
         (set-car! form (typed-word (car form)))
         form)
       (forms-in file)))

;;; What is said in the end.
(define (without-complaint file name thunk)     ; or it is refused at once
  (let ((n (complaints-of thunk file)))
    (if (> n 0) (begin (verdict file name n) (newline)))
    (= n 0)))
(define (verdict file name n)
  (display file)
  (if name (begin (display " ") (write name)))
  (if (= n 0) (display ": accepted")
      (for-each display (list ": refused, " n (if (= n 1) " complaint" " complaints")))))
(define (summary file name wrong with without unknown believed)
  (define (count n one many)
    (if (> n 0) (for-each display (list "; " n (if (= n 1) one many)))))
  (verdict file name wrong)
  (count with " procedure with a type line" " procedures with type lines")
  (count without " without" " without")
  (count unknown " exported name that nobody has checked" " exported names that nobody has checked")
  (newline)
  (if (pair? believed)
      (begin
        (display "  nobody has checked this:") (newline)
        (for-each (lambda (b)
                    (display "    ") (print-place (any? place-in-a-file b)) (print (last b) 60)
                    (newline))
                  believed))))
