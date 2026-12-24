;;; What is known at one place of a program.
(define-record-type scope
  (make-scope names types sums choices said)
  scope?
  (names scope-names)                   ; what each name stands for: ((name kind . more) ...)
  (types scope-types)                   ; ((object . type) ...)
  (sums scope-sums)                     ; the sums that are at least 0
  (choices scope-choices)               ; the facts (or P ...) that are not decided
  (said scope-said))                    ; the facts `holds` and `fails`
(define empty-scope (make-scope '() '() '() '() '()))
(define (with-names names sc) (make-scope names (scope-types sc) (scope-sums sc) (scope-choices sc) (scope-said sc)))
(define (with-name name entry sc) (with-names (cons (cons name entry) (scope-names sc)) sc))
(define (with-type o t sc) (make-scope (scope-names sc) (cons (cons o t) (scope-types sc)) (scope-sums sc) (scope-choices sc) (scope-said sc)))
(define (with-sum s sc)
  (if (member s (scope-sums sc)) sc
      (make-scope (scope-names sc) (scope-types sc) (cons s (scope-sums sc)) (scope-choices sc) (scope-said sc))))
(define (with-choices cs sc) (make-scope (scope-names sc) (scope-types sc) (scope-sums sc) cs (scope-said sc)))
(define (with-said f sc) (make-scope (scope-names sc) (scope-types sc) (scope-sums sc) (scope-choices sc) (cons f (scope-said sc))))
(define (both-scopes names a b)         ; everything that one of the two knows
  (define (together part)               ; most of it they have in common, and once is enough
    (let ((l (part a))) (append l (filter (lambda (x) (not (memq x l))) (part b)))))
  (make-scope names (together scope-types) (together scope-sums) (together scope-choices) (together scope-said)))

;;; The type of an object.
(define (type-of o sc)
  (let ((known (assoc o (scope-types sc))))
    (cond ((integer? o) (if known (cdr known) 'any))
          ((eq? (car o) 'quote) (type-of-datum (second o)))
          ((eq? (car o) 'cons) (list 'pair (type-of (second o) sc) (type-of (third o) sc)))
          ((eq? (car o) 'values) (cons 'many (map (lambda (o) (type-of o sc)) (cdr o))))
          ((memq (car o) '(car cdr field))
           (let ((t (case (car o)
                      ((car) (part-type second (type-of (second o) sc)))
                      ((cdr) (part-type third (type-of (second o) sc)))
                      (else (field-type (second o) (type-of (third o) sc))))))
             (if known (meet (cdr known) t) t)))
          (else 'int))))
(define (part-type which t)             ; which: `second` for the car, `third` for the cdr
  (part-of-each (lambda (m) (if (tagged? m 'pair) (which m) none)) t))
(define (field-type i t)
  (part-of-each (lambda (m) (cond ((tagged? m 'rec) (list-ref (field-types m) i)) ((eq? m 'record) 'any) (else none))) t))
(define (part-of-each f t)              ; of a type that is not known here nobody knows the parts
  (join* (map (lambda (m) (if (tagged? m 'own 'var) 'any (f m))) (members t))))
(define (type-of-datum d)
  (cond ((null? d) 'null) ((eq? d #t) 'true) ((eq? d #f) 'false)
        ((symbol? d) (list 'sym d)) ((string? d) (list 'text d)) ((char? d) 'char) ((bytevector? d) 'bytes)
        ((number? d) (cond ((not (real? d)) 'complex) ((inexact? d) 'float) ((integer? d) 'int) (else 'frac)))
        ((vector? d) (list 'vec (join* (map (lambda (d) (general (type-of-datum d))) (vector->list d)))))
        ((and (list? d) (> (length d) 8)) (list-of (join* (map type-of-datum d))))
        ((pair? d) (list 'pair (type-of-datum (car d)) (type-of-datum (cdr d))))
        (else 'other)))
(define (general t)                     ; for a place that can be written to later: #f may become #t
  (cond ((tagged? t 'true 'false) boolean) ((tagged? t 'sym) 'symbol) ((tagged? t 'text) 'string)
        ((tagged? t 'such) (general (such-type t))) ((tagged? t 'or) (join* (map general (cdr t)))) (else t)))

;;; What two types have in common, and what is left of a type without another.  Where the exact answer
;;; is not a type here the answer is too large, never too small.
(define (fits? a b) (and (sub a b empty-scope '() #f) #t))
(define (meet a b) (meet-to 4 a b))
(define (meet-to depth a b)
  (cond ((eq? a 'any) b) ((eq? b 'any) a) ((fits? a b) a) ((fits? b a) b) ((= depth 0) a)
        (else (join* (append-map (lambda (x) (map (lambda (y) (meet-members depth x y)) (members b))) (members a))))))
(define (meet-members depth a b)
  (define (inside t u rebuild) (let ((t (meet-to depth t u))) (if (none? t) t (rebuild t))))
  (cond ((fits? a b) a) ((fits? b a) b)
        ((tagged? a 'such) (inside (such-type a) b (lambda (t) (list 'such (such-name a) t (such-fact a)))))
        ((tagged? b 'such) (inside a (such-type b) (lambda (t) (list 'such (such-name b) t (such-fact b)))))
        ((tagged? a 'var) b) ((tagged? b 'var) a)
        ((tagged? a 'own) a) ((tagged? b 'own) a)      ; nobody knows what such a value is made of
        ((and (tagged? a 'pair) (tagged? b 'pair))
         (pair-type (meet-to (- depth 1) (second a) (second b)) (meet-to (- depth 1) (third a) (third b))))
        ((or (and (tagged? a 'vec) (tagged? b 'vec)) (and (procedure-type? a) (procedure-type? b))
             (and (tagged? a 'rec 'own) (tagged? b 'rec 'own) (eqv? (second a) (second b)))) a)
        (else none)))
(define (pair-type a d) (if (or (none? a) (none? d)) none (list 'pair a d)))
(define (procedure-type? t) (tagged? t 'fn 'both 'lam 'rule 'param 'escape))
(define (minus a b)
  (let* ((ms (members a)) (left (map (lambda (m) (minus-member m b)) ms)))
    (if (equal? left ms) a (join* left))))
(define (minus-member a b)
  (cond ((fits? a b) none)
        ((and (tagged? a 'pair) (tagged? b 'pair))
         (cond ((fits? (second a) (second b)) (pair-type (second a) (minus (third a) (third b))))
               ((fits? (third a) (third b)) (pair-type (minus (second a) (second b)) (third a)))
               (else a)))
        (else a)))

;;; Learning a fact: the new scope, or #f if the fact cannot be, so that this place is never reached.
(define (assume f sc)
  (and sc
       (case (car f)
         ((and) (fold assume sc (cdr f)))
         ((or) (let ((left (filter (lambda (g) (sensible? g sc)) (cdr f))))
                 (cond ((null? left) #f) ((null? (cdr left)) (assume (car left) sc))
                       ((member (cons 'or left) (scope-choices sc)) sc)
                       (else (with-choices (cons (cons 'or left) (scope-choices sc)) sc)))))
         ((is) (let ((o (second f)) (t (third f)))
                 (cond ((tagged? t 'such) (assume (such-fact-of t o) (assume (list 'is o (such-type t)) sc)))
                       ((tagged? o 'values)
                        (if (not (eqv? (how-many t) (length (cdr o)))) sc
                            (assume (disj* (map (lambda (m) (conj* (map (lambda (o t) (list 'is o t)) (cdr o) (cdr m)))) (parts t))) sc)))
                       (else (narrow o (lambda (u) (meet u t)) sc)))))
         ((isnt) (if (tagged? (second f) 'values) sc (narrow (second f) (lambda (u) (minus u (third f))) sc)))
         ((ge) (let ((s (second f))) (if (null? (terms-of s)) (and (>= (constant-of s) 0) sc) (with-sum s sc))))
         ((zero) (assume (list 'ge (second f)) (assume (list 'ge (negative (second f))) sc)))
         ((holds fails)
          (if (member f (scope-said sc)) sc
              (let ((sc (fold (lambda (f sc) (and sc (not (member (opposite f) (scope-said sc))) (with-said f sc))) sc (cons f (consequences f))))
                    (m (and (> look-ahead 0) (meaning (second f) (cddr f)))))
                (if m (looking (- look-ahead 1) (lambda () (assume ((if (eq? (car f) 'holds) car cdr) m) sc))) sc)))))))
;; The answer of a test that the program defines also says what its text says.  That mentions other
;; answers, perhaps of the same test for a part of the data; this is how many of those are looked up in turn.
(define look-ahead 1)
(define (looking n thunk) (let ((outer look-ahead)) (set! look-ahead n) (let ((x (thunk))) (set! look-ahead outer) x)))
;; Of numbers that need not be whole only this much is known.  From a no nothing follows, because of NaN.
(define (consequences f)
  (if (not (and (eq? (car f) 'holds) (memq (second f) '(< <= =)))) '()
      (let ((a (third f)) (b (fourth f)))
        (case (second f)
          ((<) (list (list 'holds '<= a b) (list 'fails '< b a) (list 'fails '<= b a) (list 'fails '= a b) (list 'fails '= b a)))
          ((<=) (list (list 'fails '< b a)))
          (else (list (list 'holds '= b a) (list 'holds '<= a b) (list 'holds '<= b a) (list 'fails '< a b) (list 'fails '< b a)))))))
(define (such-fact-of t o) (substitute-in-fact (list (cons (such-name t) o)) (such-fact t)))
(define (sensible? f sc)                ; can it be, as far as one can see at once?
  (let ((new (looking 0 (lambda () (assume f sc)))) (sums (sums-said f)))
    (and new (or (null? sums) (possible? (related sums new))))))
(define (sums-said f)
  (case (car f) ((ge zero) (list (second f))) ((and) (append-map sums-said (cdr f))) (else '())))
(define (possible? sums) (not (eq? 'no (car (checked-solve sums)))))
(define (checked-solve sums)            ; nothing is believed because `solve` says so: its proof is checked
  (let ((answer (solve sums)))
    (if (and (eq? (car answer) 'no) (not (absurd? (conclusion (cdr answer) sums)))) (error "the arithmetic gave a wrong proof" answer))
    answer))
;; A value of a type that is not known here can be found to be a string, say.  It is still of that type:
;; both are kept, and `sub` looks at the older one too.
(define (remembered o sc) (let ((t (type-of o sc))) (if (tagged? t 'var 'own) (with-type o t sc) sc)))
(define (narrow o change sc)
  (cond ((or (sum? o) (and (pair? o) (memq (car o) '(length vector-length string-length bytevector-length times))))
         (and (not (none? (change 'int))) sc))
        ((and (pair? o) (eq? (car o) 'cons))
         (let ((t (change (type-of o sc))))
           (and (not (none? t))
                (fold (lambda (part t sc) (and sc (narrow part (lambda (u) (meet u t)) sc))) sc (cdr o) (list (part-type second t) (part-type third t))))))
        ((and (pair? o) (memq (car o) '(car cdr)) (every? (lambda (m) (tagged? m 'pair)) (members (type-of (second o) sc))))
         (narrow (second o)             ; so the whole pair is known better
                 (lambda (t)
                   (join* (map (lambda (m)
                                 (cond ((not (tagged? m 'pair)) none)   ; it is one, so this cannot be
                                       ((eq? (car o) 'car) (pair-type (change (second m)) (third m)))
                                       (else (pair-type (second m) (change (third m))))))
                               (members t))))
                 (remembered o sc)))
        (else
         (let* ((old (type-of o sc)) (t (change old)) (sc (if (equal? t old) sc (remembered o sc))))
           (cond ((none? t) #f)
                 ((equal? t old) sc)
                 ((tagged? t 'such) (assume (such-fact-of t o) (decide o (with-type o (such-type t) sc))))
                 (else (decide o (with-type o t sc))))))))
(define (decide o sc)                   ; an open choice may be decided now that something new is known of o
  (define (about? f) (case (car f) ((and or) (any? about? (cdr f))) ((is isnt) (equal? o (second f))) (else #f)))
  (let ((near (filter about? (scope-choices sc))))
    (if (null? near) sc
        (fold assume (with-choices (filter (lambda (c) (not (memq c near))) (scope-choices sc)) sc) near))))

;;; Can it be shown?  A fact is proved by showing that its opposite cannot be.  So there is one question:
;;; can all these facts not be true at once?  Types and answers that do not go together are seen when they
;;; are learned, the numbers are left to `solve`, and where one of several things must be so, each is tried.
(define (prove f sc)
  (or (not sc)
      (case (car f)
        ((and) (every? (lambda (g) (prove g sc)) (cdr f)))
        ((is) (and (sub (type-of (second f) sc) (third f) sc '() (second f)) #t))
        (else (impossible? (looking (if (= look-ahead 0) 0 3) (lambda () (assume (opposite f) sc))) sc 3 8)))))
(define (impossible? new old cases rounds)      ; new: all that is known in old, and more
  (or (not new)
      (let ((sums (related (added scope-sums new old) new)))
        (or (and (pair? sums) (not (possible? sums)))
            (and (pair? (scope-choices new)) (> rounds 0)
                 (let ((next (fold assume (with-choices '() new) (reverse (scope-choices new)))))
                   (cond ((not next) #t)
                         ((not (equal? (scope-choices next) (scope-choices new))) (impossible? next old cases (- rounds 1)))
                         ((= cases 0) #f)
                         ((open-choice sums new old)
                          => (lambda (c)
                               (let ((rest (with-choices (filter (lambda (d) (not (eq? c d))) (scope-choices new)) new)))
                                 (every? (lambda (g) (impossible? (assume g rest) old (- cases 1) (- rounds 1))) (cdr c)))))
                         (else #f))))))))
(define (added part new old)            ; what was learned since: it stands in front
  (let ((end (part old))) (let loop ((l (part new)) (out '())) (if (or (eq? l end) (null? l)) out (loop (cdr l) (cons (car l) out))))))
(define (open-choice sums new old)      ; one that is new, or one that has to do with something new
  (or (find? (lambda (c) (not (memq c (scope-choices old)))) (scope-choices new))
      (let ((about (append (append-map variables-of sums) (append-map (lambda (b) (variables-of (car b))) (added scope-types new old))
                           (append-map variables-of-fact (added scope-said new old)))))
        (find? (lambda (c) (any? (lambda (v) (memv v about)) (variables-of-fact c))) (scope-choices new)))))
;; These sums, and all that is known about the unknowns in them, and about the unknowns in that.
(define (related sums sc)
  (let loop ((new sums) (out '()) (left (scope-sums sc)) (seen '()))
    (if (null? new) out
        (let* ((objects (fold (lambda (t os) (if (or (member (car t) seen) (member (car t) os)) os (cons (car t) os))) '() (append-map terms-of new)))
               (near (filter (lambda (s) (any? (lambda (t) (member (car t) objects)) (terms-of s))) left)))
          (loop (append near (append-map (lambda (o) (about-size o sc)) objects))
                (append new out)
                (filter (lambda (s) (not (memq s near))) left)
                (append objects seen))))))
;; What is always true of a length: it is not negative; that of () is 0, and that of a pair is one more
;; than that of its cdr.  Of a product: it is not negative if no factor is.
(define (about-size o sc)
  (define (both-ways s) (list s (negative s)))
  (define (one-more p) (both-ways (difference (->sum (part-of 'length p)) (plus (constant 1) (->sum (part-of 'length (part-of 'cdr p)))))))
  (define (size? o) (and (pair? o) (memq (car o) '(length vector-length string-length bytevector-length))))
  (if (not (size? o))
      (if (and (pair? o) (eq? (car o) 'times) (every? (lambda (o) (or (size? o) (member (->sum o) (scope-sums sc)))) (cdr o))) (list (->sum o)) '())
      (let* ((l (second o)) (ms (if (eq? (car o) 'length) (members (type-of l sc)) '(vector))) (size (->sum o)))
        (append (cond ((every? (lambda (m) (eq? m 'null)) ms) (both-ways size))
                      ((every? (lambda (m) (tagged? m 'pair)) ms) (one-more l))
                      (else (list size)))
                (if (and (eq? (car o) 'length) (tagged? l 'cdr)) (one-more (second l)) '())))))
