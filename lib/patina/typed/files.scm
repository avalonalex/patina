;;; (check-files file ...): programs and libraries in files.  A file with type lines, whose name ends
;;; in .types, is for the file before it.  Nothing that one file leaves behind can change what is said
;;; of the next, so libraries of both are looked at twice; what is said of them comes only once.
(define library-folders (make-parameter '()))
(define (check-file file . type-files) (apply check-files file type-files))
(define (check-files . files)
  (define (types? file) (equal? ".types" (end-of file 6)))
  (no-rule-runs!)
  (dynamic-wind
   (lambda () (set! said '())
           (splice! (list (list 'include included) (list 'cond-expand chosen)
                          (list 'typed what-is-typed))))
   (lambda ()
     (let next ((files files) (fine? #t))
       (if (null? files) fine?
           (let more ((types '()) (others (cdr files)))
             (if (and (pair? others) (types? (car others)))
                 (more (cons (car others) types) (cdr others))
                 (let ((ok? (begin (begin-files! standard-names)
                                   (set! libraries-seen '()) (set! libraries-here '())
                                   (set! files-read 0)
                                   (with-nothing-asked
                                    (lambda () (check-one (car files) (reverse types)))))))
                   (next others (and ok? fine?))))))))
   (lambda () (end-files!) (splice! '()))))
(define libraries-seen '())             ; ((name . what) ...): a library, or `refused`, or `open` while
                                        ; we are in the middle of it
(define libraries-here '())             ; the names of those that stand in the file itself
(define said '())                       ; of libraries that are imported
(define file-now (make-parameter ""))   ; of the part that we look at
(define roots-now (make-parameter '())) ; where it looks for libraries, before the library-folders

;; Each of them once.  l has names of libraries, or forms, which are the same if they are eq?.
(define (each-once l)
  (fold (lambda (x out) (if (or (memq x out) (and (library-name? x) (member x out))) out (append out (list x))))
        '() l))

;;; Names of files.
(define (end-of s n) (string-copy s (max 0 (- (string-length s) n))))
(define (folder file)                   ; with the / at its end
  (let next ((n (string-length file)))
    (if (or (= n 0) (char=? #\/ (string-ref file (- n 1)))) (string-copy file 0 n) (next (- n 1)))))
(define (types-beside file)             ; area.types next to area.sld, which can stay as it is
  (let ((name (string-append (string-copy file 0 (max 0 (- (string-length file) 4))) ".types")))
    (if (and (there? name)
             (or (equal? ".sld" (end-of file 4))
                 (and (equal? ".scm" (end-of file 4))   ; or they are for the library
                      (not (there? (string-append (string-copy name 0 (- (string-length name) 6)) ".sld"))))))
        (list name) '())))
(define (short path)                    ; without ./ and x/../
  (let next ((n 0) (from 0) (out '()))
    (define (part) (string-copy path from n))
    (cond ((= n (string-length path)) (apply string-append (reverse (cons (part) out))))
          ((not (char=? #\/ (string-ref path n))) (next (+ n 1) from out))
          ((or (equal? (part) ".") (and (= n from) (pair? out))) (next (+ n 1) (+ n 1) out))
          ((and (equal? (part) "..") (pair? out) (not (member (car out) '("../" "/"))))
           (next (+ n 1) (+ n 1) (cdr out)))
          (else (next (+ n 1) (+ n 1) (cons (string-append (part) "/") out))))))
(define (path-of name)                  ; (a b 1) is a/b/1.sld
  (define (part x) (if (symbol? x) (symbol->string x) (number->string x)))
  (fold (lambda (x path) (string-append path "/" (part x))) (part (car name)) (cdr name)))
(define (library-name? x)
  (and (list? x) (pair? x) (not (memq (car x) '(only except prefix rename)))
       (every? (lambda (p) (or (symbol? p) (and (exact-integer? p) (<= 0 p)))) x)))
(define (root file name)                ; where others are looked for that this library imports, or a
  (let ((end (if name (string-append (path-of name) ".sld") ""))) ; program, if name is #f
    (if (and name (equal? end (end-of file (string-length end))))
        (string-copy file 0 (- (string-length file) (string-length end)))
        (folder file))))
(define (absolute? f) (equal? "/" (string-copy f 0 (min 1 (string-length f)))))
(define (same-file? a b)                ; as far as one can see: the text is the same, and that of
  (define seen '())                     ; every file with a name in it, as in (include name)
  (define (strings x)
    (cond ((pair? x) (append (strings (car x)) (strings (cdr x)))) ((string? x) (list x)) (else '())))
  (define (names file)
    (guard (e (#t '()))
      (read-file file (lambda (x line column) #f) (lambda (data forms) (strings data)))))
  (define (same? a b)
    (or (member a seen) (and (not (there? a)) (not (there? b)))
        (and (there? a) (there? b) (equal? (text-in a) (text-in b))
             (begin
               (set! seen (cons a seen))
               (every? (lambda (name)
                         (or (absolute? name)
                             (same? (string-append (folder a) name) (string-append (folder b) name))))
                       (filter (lambda (name) (< 0 (string-length name) 200)) (names a)))))))
  (or (equal? (short a) (short b))
      (and (not (eq? (absolute? a) (absolute? b))) (there? a) (there? b) (same? a b))))
(define (all-roots) (append (roots-now) (map (lambda (f) (string-append f "/")) (library-folders))))
(define (files-called name end)
  (filter there? (map (lambda (folder) (short (string-append folder (path-of name) end))) (all-roots))))
;; The file of the library with this name, or #f.  Systems do not look into the folders in the same
;; order, so there may be only one.
(define (file-with name)
  (let ((files (files-called name ".sld")))
    (cond ((null? files) #f)
          ((any? (lambda (f) (and (not (same-file? f (car files))) f)) files)
           => (lambda (other)
                (wrong (list (code name) "is in two files," (car files) "and" (string-append other ",")
                             "and the systems do not agree which one they take"))))
          ((and (pair? files)           ; in one folder a.sld comes first
                (any? (lambda (end)
                        (any? (lambda (f)
                                (and (not (there? (string-append (string-copy f 0 (- (string-length f) 4)) ".sld")))
                                     f))
                              (files-called name end)))
                      '(".scm" ".sci")))
           => (lambda (f) (wrong (list "Gauche can take" f "for the library" (code name)))))
          (else (car files)))))
;; A system has libraries of its own from the start, and does not open a file for one of these.
(define (taken? name)
  (or (memq (car name) '(chibi gauche r7rs))
      (member name '((user) (scheme) (keyword) (null) (util match) (file util) (meta) (auto)))
      (and (pair? (cdr name)) (equal? '(patina internal) (list (car name) (second name))))))
(define (patinas-own? file name) (there? (string-append (root file name) "patina/typed/files.sld")))
;; Nobody can put another library in the place of a standard one, but in Patina's own folder it is.
(define (standard-one name)
  (let ((l (standard-library name)))
    (if (and l (or (member name libraries-here)
                   (let ((file (file-with name))) (and file (not (patinas-own? file name))))))
        (wrong (list (code name) "is a library of standard Scheme, and here is another one")))
    l))

;;; Reading.
(define files-read 0)                   ; by an include
(define (forms-in file) (car (contents file)))
(define (contents file)                 ; (forms data), see `read-everything`
  (if (not (there? file)) (wrong (string-append file ": there is no such file")))
  (let ((x (guard (e ((error-object? e) (error-object-message e)))
             (read-file file (lambda (x line column) (note-place! x file line column))
                        (lambda (data forms)        ; the begin of (begin x) nobody has to import
                          (for-each (lambda (d f) (if (not (pair? d)) (set-car! f (typed-word 'begin))))
                                    data forms)
                          (list forms data))))))
    (if (string? x) (wrong x) x)))
;; What stands in the place of (include name ...).  The files are looked for beside the one in which
;; this stands, as Patina and Gauche do for a program; chibi does that where it was started.
(define (included names use?)
  (if (library-now)
      (wrong (list "chibi looks for this where the program was started: in a library, put the include"
                   "outside of the begin, as a declaration")))
  (append-map car (contents-of names)))
(define library-now (make-parameter #f))
(define (contents-of names)
  (let ((here (place-now)))
    (if (not here) (wrong "a macro makes this, and the systems do not agree where the file is then"))
    (map-in-order
     (lambda (name)
       (if (not (string? name)) (wrong "I want the name of a file, a string"))
       (set! files-read (+ files-read 1))
       (if (> files-read 500) (wrong "these files include each other, or there are too many"))
       (if (equal? "/" (string-copy name 0 (min 1 (string-length name)))) (contents name)
           (let ((beside (folder (first here))))
             (if (not (equal? (short beside) (short (folder (file-now)))))
                 (wrong (list "this file is included itself, from another folder, and the systems do"
                              "not agree in which of the two they look then")))
             (let ((file (string-append beside name)))
               (cond ((and (library-read)
                           (any? (lambda (f) (and (there? f) (not (same-file? f file)) f))
                                 (map (lambda (root) (string-append root (folder (path-of (library-read))) name))
                                      ;; if the library is there too, then who imports it hears of that
                                      (filter (lambda (root)
                                                (not (there? (string-append root (path-of (library-read)) ".sld"))))
                                              (all-roots)))))
                      => (lambda (other)
                           (wrong (list "chibi looks for this in the folders of all libraries, and there is another one,"
                                        (string-append other ":") "give this one another name")))))
               (contents file)))))
     names)))
(define library-read (make-parameter #f))       ; the name of the library whose declarations we read
;; What stands in (typed (use x ...) form ...).  In a file everybody knows where x comes from.  With
;; (export x ...) others see only these, and a procedure in front says so.
(define (what-is-typed forms means?)
  (define (word? w form) (and (pair? form) (means? (car form) w)))
  (define (first-is? w forms) (and (pair? forms) (word? w (car forms))))
  (define (typed-in form)
    (cond ((not (pair? form)) #f) ((eq? 'quote (car form)) #f)
          ((and (eq? 'typed (car form)) (word? 'typed form)) form)  ; to ask for every name says too much
          (else (or (typed-in (car form)) (typed-in (cdr form))))))
  (let* ((used? (first-is? 'use forms)) (rest (if used? (cdr forms) forms)))
    (cond ((and used? (let twice? ((l (cdar forms)))
                        (and (pair? l) (or (memq (car l) (cdr l)) (twice? (cdr l))))))
           (wrong (list "one name stands here twice:" (code (car forms)))))
          ((typed-in rest)
           => (lambda (form)
                (wrong (list "a typed form cannot stand in another one:" (code form)))))
          ((begin (if used? (note-behind! (map as-data (cdar forms)))) (not (first-is? 'export rest))) rest)
          ((not (list? (car rest))) (wrong "I want (export name ...)"))
          (else
           (note-behind! '())
           (cons car (cons (cdar rest)
                           (if (and (not used?) (first-is? 'use (cdr rest))) (cddr rest) (cdr rest))))))))
;; And of (cond-expand clause ...): the first one that this system would take.
(define (chosen clauses use?)
  (define (has-library? name)
    (if (not (library-name? name)) (wrong "this names no library:" (list (code name))))
    (if (eq? 'patina (car name))
        (wrong (list "the systems do not agree whether" (code name) "is there")))
    (or (member name libraries-here)
        (and (if (file-with name) (not (patinas-own? (file-with name) name))
                 (or (pair? (files-called name ".scm")) (pair? (files-called name ".sci"))))  ; for Gauche
             (wrong (list "the systems do not agree whether" (code name) "is there: Gauche looks for it in"
                          "another way")))
        (eval (list 'cond-expand (list (list 'library name) #t) '(else #f))
              (environment '(scheme base)))))
  (define (so? r)
    (if (and (pair? r) (not (symbol? (car r))))
        (wrong "a macro makes this condition, and some systems do not know its words then"))
    (cond ((and (symbol? (as-data r)) (equal? "srfi-" (start-of (symbol->string (as-data r)) 5)))
           (wrong (list "Gauche imports this library when it is asked for it:" (code r))
                  (list "ask for a library:" (code '(library (srfi n))))))
          ((symbol? (as-data r)) (or (eq? (as-data r) 'else) (memq (as-data r) (features))))
          ((not (and (list? r) (pair? r))) (wrong "this is no name of a feature:" (list (code r))))
          ((eq? (car r) 'and) (every? so? (cdr r)))
          ((eq? (car r) 'or) (any? so? (cdr r)))
          ((not (and (= 2 (length r)) (memq (car r) '(library not))))
           (wrong "I do not know this condition:" (list (code r))))
          ((eq? (car r) 'not) (not (so? (second r))))
          (else (has-library? (second r)))))
  (if (not (every? (lambda (c) (and (pair? c) (list? c))) clauses))
      (wrong "a clause looks like this:" (list " " (code '(condition form ...)))))
  (if (memq 'else (map (lambda (c) (as-data (car c))) (if (pair? clauses) (cdr (reverse clauses)) '())))
      (wrong "else stands in the last clause"))
  (let ((c (any? (lambda (c) (and (so? (car c)) c)) clauses)))
    (if c (cdr c) (wrong "no clause fits this system, and then not all systems go on"))))

;;; A file is some libraries, and perhaps a program after them.
(define (check-one file more-types)
  (let ((fine? #t) (parts '()))
    (if (not (without-complaint file #f
               (lambda ()
                 (parameterize ((roots-now (list (folder file))))
                   (set! parts (parts-of file (forms-in file) #t))
                   (if (null? parts) (wrong (string-append file ": there is nothing in this file")))))))
        #f
        (let ((types (fold (lambda (f l) (if (any? (lambda (g) (same-file? f g)) l) l (append l (list f))))
                           '() (append (types-beside file) more-types))))
          (for-each (lambda (p) (if (not (look-at p types file)) (set! fine? #f))) parts)
          fine?))))
;; A part is (name import-sets exports forms late), and the name of the program is #f.  exports: the
;; forms (export x ...).  late: an import that comes after some of the forms, or #f.  here?: is this the file itself, or that of a library which is imported?
(define (parts-of file forms here?)
  (define (import? f) (and (pair? f) (eq? 'import (car f)) (list? f)))
  (let next ((forms forms) (parts '()) (sets '()))
    (cond ((and (pair? forms) (null? sets) (pair? (car forms)) (eq? 'define-library (caar forms)))
           (let ((p (library-part file (car forms))))
             (if (assoc (first p) parts)
                 (at (car forms) (lambda () (wrong "there is a library with this name already"))))
             (if here? (set! libraries-here (cons (first p) libraries-here)))
             (next (cdr forms) (cons p parts) '())))
          ((and (pair? forms) (import? (car forms)))
           (if (null? (cdar forms)) (at (car forms) (lambda () (wrong "this imports nothing"))))
           (next (cdr forms) parts (append sets (cdar forms))))
          (else (reverse (if (and (null? forms) (null? sets)) parts
                             (cons (list #f sets '() forms #f) parts)))))))
(define (library-part file form)
  (if (not (and (list? form) (pair? (cdr form)) (library-name? (second form))))
      (at form (lambda () (wrong "this is no library:" (list (code form))))))
  (if (taken? (second form))
      (at form (lambda () (wrong (list "one of the systems has a library" (code (second form))
                                       "of its own, and does not look for another one")))))
  (parameterize ((roots-now (cons (root file (second form)) (roots-now))) (file-now file)
                 (library-read (second form)))
    (define late #f)
    (let next ((ds (cddr form)) (sets '()) (exports '()) (forms '()))
      (if (null? ds) (list (second form) sets exports forms late)
          (let ((l (at (car ds) (lambda () (declared (car ds))))))
            (if (and (pair? (second l)) (pair? forms)) (set! late (car ds)))
            (next (append (first l) (cdr ds)) (append sets (second l)) (append exports (third l))
                  (append forms (fourth l))))))))
(define (declared d)                    ; (declarations import-sets exports forms), what d stands for
  (define l (if (and (list? d) (pair? d)) (cdr d) (wrong "I do not know this declaration of a library")))
  (define (export? e)
    (or (symbol? e)
        (and (list? e) (= 3 (length e)) (every? symbol? e) (eq? 'rename (car e)))))
  (case (and (pair? d) (car d))
    ((import) (list '() l '() '()))
    ((export)
     (for-each (lambda (e) (if (not (export? e)) (wrong "this cannot be exported:" (list (code e))))) l)
     (list '() '() (list d) '()))
    ((begin) (list '() '() '() l))
    ((include) (list '() '() '() (append-map car (contents-of l))))
    ((include-library-declarations) (list (append-map second (contents-of l)) '() '() '()))
    ((cond-expand) (list (chosen l #f) '() '() '()))
    (else (wrong "I do not know this declaration of a library"))))

;;; What is imported comes first.
(define (look-at part types file)       ; is it accepted?
  (let ((name (first part)) (sets (second part)) (lines '()))
    (define (seen! what) (if name (set! libraries-seen (cons (cons name what) libraries-seen))))
    (seen! 'open)
    (let ((new
           (parameterize ((roots-now (cons (root file name) (roots-now))) (file-now file) (library-now name))
            (and (without-complaint file name
                  (lambda ()
                    (for-each (lambda (set)
                                (at set (lambda () (get-ready! (library-in set)))))
                              sets)
                    (if (list-ref part 4)
                        (at (list-ref part 4)
                          (lambda ()
                            (wrong (list "this comes after a part of the library, and in Gauche that does"
                                         "not know the names yet: put it before that")))))
                    (set! lines (append-map type-lines types))))
                 (look-at-part name sets (third part) lines (fourth part) library-seen
                               (lambda (new wrong with without unknown believed)
                                 (summary file name wrong with without unknown believed
                                          (if new
                                              (filter (lambda (name)
                                                        (let ((l (library-seen name)))
                                                          (and (library? l) (library-unchecked? l))))
                                                      (each-once (map library-in sets)))
                                              '()))
                                 new))))))
      (seen! (or new 'refused))
      (and new #t))))
(define (library-seen name) (cdr (assoc name libraries-seen)))
(define (refused? set)
  (let ((seen (assoc (library-in set) libraries-seen))) (and seen (eq? 'refused (cdr seen)))))
(define (get-ready! name)
  (define (seen! what) (set! libraries-seen (cons (cons name what) libraries-seen)))
  (if (not (library-name? name)) (wrong "this names no library"))
  (let ((old (assoc name libraries-seen)))
    (cond ((and (not old) (member name libraries-here))
           (wrong "this library comes further down in this file"))
          ((not old)
           (let* ((standard (standard-one name)) (file (and (not standard) (file-with name))))
             (cond (standard (seen! standard))
                   ((not file) (seen! (unchecked-library name '() #f)))
                   (else (follow file name seen!)))))
          ((eq? 'open (cdr old)) (wrong "these libraries import each other")))
    (if (eq? 'refused (library-seen name))
        (wrong (list (code name) "was refused, so nobody looks at what imports it")))))
(define (follow file name seen!)        ; the file of a library that somebody imports
  (define (listen look)                 ; what it says, and is it accepted?
    (let ((out (open-output-string)) (ok? #f))
      (parameterize ((current-output-port out)) (separate-look (lambda () (set! ok? (look)))))
      (values (get-output-string out) ok?)))
  (define (say-once text)
    (if (not (member text said)) (begin (set! said (cons text said)) (display text))))
  (let* ((parts #f)
         (readable?
          (let-values (((text ok?) (listen (lambda ()
                                             (without-complaint file name
                                               (lambda () (set! parts (parts-of file (forms-in file) #f))))))))
            (say-once text)
            ok?))
         (part (and (pair? parts) (car parts)))
         (types (types-beside file)))
    (define (look) (look-at part types file))
    (if (and readable? (not (and part (null? (cdr parts)) (equal? name (first part)))))
        (wrong (list "in" file "I want this library, and nothing else: some systems would run what is"
                     "there besides, and some would not")))
    (cond ((not readable?) (seen! 'refused))
          ((or (pair? types)
               (any? (lambda (set)
                       (member (library-in set) '((patina typed) (patina typed notation))))
                     (second part)))
           (let-values (((text ok?) (listen look))) (say-once text)))
          ;; if it defines no variable, then it needs no types: its macros are known, if they are
          ;; made with syntax-rules
          ((and (every? (lambda (f) (and (pair? f) (eq? 'define-syntax (car f)))) (fourth part))
                (let ((before libraries-seen) (said-before said))
                  (let*-values (((text ok?) (listen look)) ((ok?) (or ok? (any? refused? (second part)))))
                    (if ok? (say-once text)
                        (begin (set! libraries-seen before) (set! said said-before)))
                    ok?))))
          (else (seen! (unchecked-library name (names-of-unchecked part) #t))))))
;; The names that a library exports which nobody has checked.  What it only passes on from standard
;; Scheme is known, if nothing else is imported, and if the name is nowhere in the library: there it
;; could be defined again, or get another value, and a macro can hide that.
(define (names-of-unchecked part)
  (define (in? x f)
    (cond ((pair? f) (or (in? x (car f)) (in? x (cdr f)))) ((vector? f) (in? x (vector->list f)))
          (else (eq? x f))))
  (define (hides? x)                    ; what an include brings nobody has read
    (any? (lambda (b) (and (memq (cdr b) '(include include-ci)) (in? (car b) (fourth part)))) x))
  (define standard
    (or (and (every? (lambda (set) (standard-library (library-in set))) (second part))
             (let ((all (quiet (lambda () (import-all (second part) standard-library)))))
               (and all (not (hides? all)) all)))
        '()))
  (map (lambda (e)
         (let* ((x (if (pair? e) (second e) e)) (old (assq x standard)))
           (cons (if (pair? e) (third e) e)
                 (if (and old (not (in? x (fourth part)))) (cdr old) (unchecked-meaning x (first part))))))
       (append-map cdr (third part))))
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
;; Each b of believed is a trust or a believe, and the macro uses that it comes from.  The first of
;; these with a place is the one that somebody has written.
(define (summary file name wrong with without unknown believed unchecked)
  (define written
    (each-once (map (lambda (b) (or (any? (lambda (x) (and (place-in-a-file x) x)) b) (last b))) believed)))
  (define (count n one many)
    (if (> n 0) (for-each display (list "; " n (if (= n 1) one many)))))
  (verdict file name wrong)
  (count with " procedure with a type line" " procedures with type lines")
  (if (> with 0) (count without " without" " without")
      (count without " procedure without a type line" " procedures without type lines"))
  (count unknown " exported name that nobody has checked" " exported names that nobody has checked")
  (newline)
  (if (pair? (append written unchecked))
      (begin
        (display "  nobody has checked this:") (newline)
        (for-each (lambda (x)
                    (display "    ") (print-place (place-in-a-file x)) (print x 60) (newline))
                  written)
        (for-each (lambda (name) (display "    the library ") (write name) (newline)) unchecked))))
