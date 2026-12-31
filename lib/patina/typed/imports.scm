;;; Parts of files: a library, or a program with its imports.  Here the checker knows where each name
;;; comes from, and what macros it brings along.  `(patina typed files)` reads the files, and chapter
;;; 19 of the course is about this.
;;;
;;; Two parts can use one name for two things.  So what a library defines gets a name that nobody else
;;; has, as |area 17|, when the library has been checked.  This is its `meaning`, and it stays what it
;;; is under whatever name others import it.  The meaning of a standard name is the name itself, and a
;;; macro is its own.
(define-record-type library
  (make-library name exports all? things types unchecked?) library?
  (name library-name)
  (exports library-exports set-library-exports!)        ; ((name . meaning) ...)
  (all? library-all?)                   ; are there no others?
  (things library-things)               ; ((meaning type rule type? object) ...): what is known of
                                        ; its names, and of those that it imports; its macros use them
                                        ; all.  For object see known.scm
  (types library-types)                 ; those of its things that are types
  (unchecked? library-unchecked?))
(define not-known '())                  ; ((meaning . line) ...): why others know nothing of it
(define (new-meaning x)
  (set! names-made (max names-made names-of-others))
  (let ((new (own-name x))) (set! names-of-others names-made) new))
(define (begin-files! home)             ; home: ((library name ...) ...), of standard Scheme
  (set! libraries home) (set! believed-in-libraries '()) (set! names-of-others 0) (set! not-known '()) (set! unchecked '())
  (set! loaded '())
  (set! nothing-there '())
  (set! places '()))
(define (end-files!) (begin-files! '()))
(define (note-place! x file line column)
  (set! places (cons (cons x (cons file (cons line column))) places)))
(define (place-now) (place-in-a-file (place)))
(define (at x thunk) (parameterize ((place x)) (thunk)))
(define (splice! words) (set! finders words))
(define (quiet thunk) (attempt thunk))
;; A word of `(patina typed)` for a file of types.
(define (typed-word x)
  (let ((f (make-frame '() #f 0 #f))) (set-frame-outside! f (lambda (x) x)) (make-alias x (list f))))
;; Another part is looked at in the middle of something that only prepares a look.
(define (separate-look thunk)
  (let ((before complaints)) (thunk) (set! complaints before)))

;; Of `(patina proof)` a file can use the commands, and here they do nothing: a kernel checks them when the
;; program runs.  So it stays a library that nobody has checked.
(define commands-of-proof
  '(def theorem inductive axiom example check reduce print show-proof define-tactic))
(define (proof-library)
  (let ((f (make-frame '() #f 0 #f)) (before program-frame) (name '(patina proof)))
    (set-frame-outside! f (lambda (x) x)) (set! program-frame f)
    (let ((nothing (macro-from '(syntax-rules () ((_ . x) (begin))) (list f))))
      (set! program-frame before)
      (make-library name
                    (append (map (lambda (x) (cons x nothing)) commands-of-proof)
                            (map (lambda (x) (cons x (unchecked-meaning x name)))
                                 '(axioms tactic! run-tactic trace-proofs proof-environment declare!
                                   notation!)))
                    #t '() '() #t))))
(define (library-of-typed name more)    ; more: ((name type) ...)
  (let ((meanings (map (lambda (p) (new-meaning (first p))) more)))
    (make-library name (map (lambda (p m) (cons (first p) m)) more meanings) #t
                  (map (lambda (p m) (list m (parse (second p) standard-types) #f #f #f)) more meanings) '() #f)))
(define (standard-library name)         ; or #f
  (cond ((equal? name '(patina proof)) (proof-library))
        ((equal? name '(patina typed proof)) (library-of-typed name '((statement-of (-> Any Any)))))
        (else (one-in-the-table name))))
(define (one-in-the-table name)
  (let* ((typed? (member name '((patina typed) (patina typed notation))))
         (rows (filter (lambda (row) (equal? (car row) (if typed? '(patina typed) name))) libraries))
         (names (append (if typed? '(typed use export) '()) (append-map cdr rows)))
         (more (library-of-typed name (if typed? procedures-of-typed '()))))
    (and (pair? rows)
         (make-library name (append (map (lambda (x) (cons x x)) names) (library-exports more))
                       (not (equal? name '(scheme r5rs)))       ; of that one the rows have a part
                       (library-things more) '() #f))))
(define procedures-of-typed             ; its words are in standard.scm
  '((type-rule! (-> Symbol (-> (Listof Any) Any) Void)) (watch-loops! (-> Any Void))
    (check-forms (-> Any Boolean))))
;; Of a library that nobody has checked others know its names, or if all? is #f not even that.
(define (unchecked-library name exports all?) (make-library name exports all? '() '() #t))
(define (unchecked-meaning x name)
  (let ((m (new-meaning x)))
    (set! unchecked (cons m unchecked))
    (set! not-known
          (cons (cons m (list "it comes from" (code name) "and nobody has checked that.  Say what it"
                              "is, with" (code (list 'believe x '...))))
                not-known))
    m))
(define (meaning-from l x)              ; of x in a library that does not say all its names
  (cond ((assq x (library-exports l)) => cdr)
        ((and (equal? '(scheme r5rs) (library-name l)) (standard-name? x)) x)
        (else (let ((m (unchecked-meaning x (library-name l))))
                (set-library-exports! l (cons (cons x m) (library-exports l)))
                m))))

;;; Imports.
(define (changes-names? set)            ; or is it the name of a library?
  (and (pair? set) (memq (car set) '(only except prefix rename)) (pair? (cdr set))
       (pair? (second set))))
(define (library-in set) (if (changes-names? set) (library-in (second set)) set))
;; ((name . meaning) ...) for an import set.  find gives the library with some name, and only is a list
;; of names if nobody asks for others.
(define (import-names set find only)
  (define (inner only) (import-names (second set) find only))
  (define (the-one x l) (or (assq x l) (wrong (list (code x) "is not exported there"))))
  (define (all-but xs l) (filter (lambda (b) (not (memq (car b) xs))) l))
  (parameterize ((place set))
    (if (changes-names? set)
        (begin
          (well-formed! (car set) set)
          (case (car set)
            ((only) (if (let changed? ((s (second set)))
                          (and (changes-names? s) (or (memq (car s) '(prefix rename)) (changed? (second s)))))
                        (wrong "chibi does not find these names behind a new one: put the only inside"))
                    (let ((l (inner (cddr set)))) (map (lambda (x) (the-one x l)) (cddr set))))
            ((except) (let ((l (inner #f)))
                        (for-each (lambda (x) (the-one x l)) (cddr set))
                        (all-but (cddr set) l)))
            ((prefix) (map (lambda (b)
                             (cons (string->symbol (string-append (symbol->string (third set))
                                                                  (symbol->string (car b))))
                                   (cdr b)))
                           (inner #f)))
            (else (if (twice? (map first (cddr set)))
                      (wrong "one name is renamed twice here, and the systems do not agree what comes out"))
                  (let* ((l (inner #f)) (pairs (cddr set))
                         (new (append (map (lambda (p) (cons (second p) (cdr (the-one (first p) l))))
                                           pairs)
                                      (all-but (map first pairs) l))))
                    (for-each (lambda (p)
                                (if (memq (second p) (map car (all-but-one p new)))
                                    (wrong (list "two things get the name" (code (second p)) "here"))))
                              pairs)
                    new))))
        (let ((l (find set)))
          (cond ((library-all? l) (library-exports l))
                (only (map (lambda (x) (cons x (meaning-from l x))) only))
                (else (wrong "I do not find this library, so I do not know what names it has.  Say it:"
                             (list " " (code (list 'only set '...))))))))))
(define (all-but-one p l)               ; without the first that has the new name of p
  (cond ((null? l) '()) ((eq? (second p) (caar l)) (cdr l))
        (else (cons (car l) (all-but-one p (cdr l))))))
;; Of two things with one name the last one counts, on all systems.  So it stands first here.
(define (import-all sets find) (fold (lambda (set l) (append (import-names set find #f) l)) '() sets))

;;; What is there before the part begins: see! for `look-at-program`.
(define (see-imports! found libraries letters)
  (define hidden-here '())
  (for-each (lambda (b)
              (if (not (eq? (car b) (cdr b))) (set! called (cons (cons (cdr b) (car b)) called)))
              (reserve! (car b)
                        (list (code (car b)) "is imported, and the systems do not agree what it is if"
                              "it is defined here too: leave it out of the import, with"
                              (code '(except ...)))))
            found)
  (set-outside!
   (lambda (x)
     (cond ((assq x found) => cdr)
           ((assq x hidden-here) => cdr)
           ((or (standard-name? x) (memq x '(typed use export)))
            (let ((new (hidden-name x)))
              (if (memq x '(typed use export))
                  (set! not-known
                        (cons (list new "it is a word of (patina typed), and that is not imported here")
                              not-known)))
              (set! hidden-here (cons (cons x new) hidden-here))
              (set! called (filter (lambda (c) (not (eq? x (car c)))) called))  ; x is x in complaints
              new))
           (else x))))
  (let ((types (append-map library-types libraries)))   ; they come along without being asked for
    (define (with-thing t sc)
      (with-outside (first t) (second t) (third t) (if (fourth t) 'type 'value) (list-ref t 4) sc))
    (define (as-written t) (cons (without-number (car t)) (cdr t)))
    (set! known-by-others (map car (all-things libraries)))
    (fold with-thing
          (fold with-thing start
                ;; an A of another library would be in the way of (All (A) ...)
                (filter (lambda (t) (not (or (assq (car t) found) (standard-name? (car t))
                                             (assq (car t) standard-types) (memq (car t) letters)
                                             (eq? 'behind (fourth t)))))
                        (map as-written types)))
          (all-things libraries))))
(define (all-things libraries)
  (fold (lambda (t all) (if (assq (car t) all) all (cons t all))) '()
        (append-map library-things libraries)))

(define (letters-in x)                  ; the A of (All (A) ...)
  (cond ((not (pair? x)) '())
        ((and (identifier? (car x)) (eq? 'All (spelled (car x))) (pair? (cdr x)))
         (append (written-names (second x)) (letters-in (cddr x))))
        (else (append (letters-in (car x)) (letters-in (cdr x))))))

;;; A part of a file has a name if it is a library, and #f if it is the program.  exports: its forms
;;; (export x ...).  lines: more type lines for it.  The answer is what others can know of it, or #f if
;;; something is wrong.  k gets that, and what the summary says: how many complaints there are, how many
;;; procedures with a type line and without one, how many exported names nobody has checked, and all
;;; that was only believed.
(define (look-at-part name sets exports lines forms find k)
  (set! only-believed '()) (set! kept-elsewhere '()) (set! loads? (pair? name)) (set! groups '())
  (let* ((new #f) (imported-now '()) (with 0) (without 0)
         (n (complaints-of
             (lambda ()
               (let* ((found (import-all sets find))
                      (imported (map (lambda (s)
                                       (let ((l (find (library-in s))))
                                         (if (assq l loaded) (set! kept-elsewhere (append (third (assq l loaded)) kept-elsewhere)))
                                         l))
                                     sets))
                      (noted (set! imported-now imported))
                      (loading (parameterize ((place (cons 'import sets))) (look-at-loading! imported)))
                      (sc (look-at-program (append lines forms)
                                           (lambda ()
                                             (see-imports! found imported (letters-in (append lines forms)))))))
                 (if sc (for-each (lambda (b)
                                    (let ((d (and (not (assq (car b) guarded-in-files)) (its-definition b sc))))
                                      (cond ((not (and d (item-expression (definition-item d))
                                                       (or ((kind? 'procedure) (definition-item d))
                                                           (tagged? (or (definition-line d) 'any) 'fn 'both)))))
                                            ((definition-line d) (set! with (+ with 1)))
                                            (else (set! without (+ without 1))))))
                                  (frame-names program-frame)))
                 (if (and sc (null? complaints) (pair? guarded-in-files))
                     (look-at-guards! (things-of sc '() forms) sc))
                 (if (and sc (null? complaints))
                     (set! new (part-as-library name exports sc found imported forms lines)))))
             forms)))
    (set! names-of-others (max names-made names-of-others))
    (if new (note-loaded! new imported-now))
    (set! kept-elsewhere '()) (set! groups #f)
    (k (and (= n 0) new) n with without
       (if (and (= n 0) new) (length (filter nobody-knows? (map cdr (library-exports new)))) 0)
       (reverse only-believed))))
;; The guards are made when the program runs, and that is refused if there is none for a type.  And
;; then `typed` does not see what a macro defines.
(define (look-at-guards! things sc)
  (exported things sc (records-of sc) guarded-in-files
            (map list (map car (filter (lambda (b) (not (fourth b))) (frame-names program-frame))))
            (map (lambda (b) (cons (without-number (car b)) car)) (scope-names sc))))
(define (its-definition b sc) (and (symbol? (second b)) (defined-in-program (second b) sc)))

;; After this the names of the part mean the same for ever: its macros still look for them here.
(define (part-as-library name exports sc found imported forms lines)
  (define f program-frame)
  (define own                           ; ((name meaning thing) ...)
    (map (lambda (b k)
           (let* ((m (second b)) (new (if (and (symbol? m) (eq? m (without-number m))) (new-meaning m) m)))
             (if (memq m believed-behind) (set! believed-in-libraries (cons new believed-in-libraries)))
             (list (first b) new k (fourth b))))
         (frame-names f) (things-of sc '() forms)))
  (define (known-thing o)               ; () if others know nothing of it
    (let ((k (third o)))
      (define (nothing . line) (set! not-known (cons (cons (second o) line) not-known)) '())
      (cond ((macro? (second o)) '())
            ((assigned? k)
             (nothing "it gets other values, and only its own library sees when: a procedure there can"
                      "give its value"))
            ((unsaid? k) (nothing "in its library it has no type line"))
            (else (list (list (second o) (thing-type k) (thing-rule k)
                              (and (eq? 'type (thing-kind k))
                                   (if (eq? (first o) (second o)) 'behind #t))
                              (thing-object k)))))))  ; see `prepare-behind`
  (define things (append-map known-thing own))
  (define (export e form)               ; x, or (rename x name)
    (let* ((x (if (pair? e) (second e) e)) (o (assq x own)))
      (cons (if (pair? e) (third e) e)
            (cond ((and o (not (macro? (second o))) (unsaid? (third o)))
                   (parameterize ((place (item-form (definition-item (defined-in-program x sc))))
                                  (whose (cons 0 x)))
                     (complain (list "this is exported, so it" needs-a-line
                                     (code (list ': x '(-> ...)))))))
                  ((and o (any? (lambda (l) (and (eq? 'define-type (spelled (car l))) (pair? (cdr l))
                                                 (eq? x (if (pair? (second l)) (car (second l)) (second l)))))
                                lines))
                   (parameterize ((place form))
                     (complain (list (code x) "is a type that only the file of types knows.  The others"
                                     "get to know it without an export"))))
                  (o (second o))
                  ((assq x found) => cdr)
                  (else (parameterize ((place form))
                          (complain (list (code x) "is not defined here, and not imported"))))))))
  (let ((exported (append-map (lambda (form) (map (lambda (e) (export e form)) (cdr form))) exports))
        (outside (frame-outside f)))
    (if (twice? (map car exported))
        (parameterize ((place (last exports))) (complain "one name is exported twice")))
    (set-frame-names! f (map (lambda (o) (list (first o) (second o) 0 (fourth o))) own))
    (set-frame-asked! f #f)
    ;; what is nothing here is not what another part calls so
    (set-frame-outside! f
      (lambda (x)
        (let ((m (outside x)))
          (cond ((not (and (eq? m x) (not (assq x found)))) m)
                ((any? (lambda (n) (and (eq? x (without-number n)) n)) nothing-there))
                (else (let ((n (new-meaning x))) (set! nothing-there (cons n nothing-there)) n))))))
    (make-library name exported #t (append things (all-things imported))
                  ;; who gets a name of another library from this one, needs the types of that one too
                  (append (filter fourth things)
                          (append-map library-types
                                      (filter (lambda (l)
                                                (any? (lambda (b) (memq (cdr b) (map cdr exported)))
                                                      (library-exports l)))
                                              imported)))
                  #f)))
