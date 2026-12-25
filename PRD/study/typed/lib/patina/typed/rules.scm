;;; Procedures of Scheme for which a type alone would say too little.  f gets the call, the results
;;; of the arguments, a scope that knows them, and the wanted type.
(define (rule-of least most f)          ; most: how many arguments it takes, or #f
  (lambda (e sc want)
    (let ((n (length (cdr e))))
      (if (or (< n least) (and most (> n most)))
          (wrong e (wrong-count least (eqv? least most) n)))
      (let* ((rs (type-all (cdr e) sc)) (inside (learn* rs sc)))
        (if inside (also (f e rs inside want) (afters rs)) never)))))
(define (all-are? t rs sc)
  (every? (lambda (r) (or (fits? (type-now r sc) t) (good-by-cases? r t sc))) rs))
(define (need t e rs sc)                ; those that are in t; a complaint about each other one
  (append-map (lambda (r i)
                (if (good? r t sc) (list r) (begin (mismatch (argument e i) r t sc) '())))
              rs (count-from 0 rs)))
(define (sum-now r) (->sum (result-object r)))

;;; Pairs.
(define (made-pair a b sc)
  (make-result (list 'pair (type-in-data a sc) (type-in-data b sc)) yes no
               (list 'cons (result-object a) (result-object b)) yes))
(define (list-of-results rs sc)
  (if (> (length rs) 30) (long-list rs sc)
      (fold (lambda (r d) (made-pair r d (learn d sc))) (constant-result '()) (reverse rs))))
(define (long-list rs sc)               ; all that is known of it: what is in it, and how many
  (let* ((x (fresh #f)) (t (type-of-many (map (lambda (r) (type-in-data r sc)) rs)))
         (t (list 'pair t (list-of t))))
    (make-result t yes no x
      (conj (list 'is x t) (same (part-of 'length x) (constant (length rs)))))))
;; rs and then end, a new list, for what is wanted.  Its type is another one than r says only if
;; there are vectors in it, which have just been made.
(define (made-for want rs end r sc)
  (define (can-be? rs t)
    (if (null? rs) (good? end t sc)
        (any? (lambda (m) (and (tagged? m 'pair) (good? (car rs) (second m) sc)
                               (can-be? (cdr rs) (third m))))
              (members t))))
  (if (and want (holds-vectors? want) (not (good? r want sc)) (can-be? rs (plain want)))
      (value (plain want)) r))
(define (path-rule . steps)             ; (cadr x) is (car (cdr x))
  (rule-of 1 1 (lambda (e rs sc want) (take-parts (reverse steps) (car rs) (argument e 0) sc))))
(define (take-parts steps r e sc)       ; e: the expression whose value is r
  (if (null? steps) r
      (let* ((o (result-object r)) (p (part-of (car steps) o)) (inside (learn (as-pair r e sc) sc)))
        (if (not inside) never
            (take-parts (cdr steps)
                        (make-result (type-of-object p inside) (list 'isnt p 'false)
                                     (list 'is p 'false) p (result-after (as-pair r e sc)))
                        (list (car steps) e) inside)))))
(define (as-pair r e sc)
  (let ((t (type-now r sc)) (o (result-object r)))
    (cond ((fits? t '(pair any any)) (still r sc))
          (else (if (not (or (and (not (sum? o)) (fits? t any-list) (not-empty? o sc))
                             (good? r '(pair any any) sc)))
                    (mismatch e r '(pair any any) sc))
                (also (still r sc) (list 'is o '(pair any any)))))))
(define (never-changes e sc want)
  (wrong e (list "here a pair never changes, because what a test said about it must stay true:"
                 "make a new list, or use a vector or a record")))
(define (type-of-object o sc) (if (sum? o) 'int (type-of o sc)))


;;; Tests.  What eq?, eqv? or equal? says about a and b, two facts: for yes and for no.  From a no
;;; of eq? nothing follows about numbers, because a large number can be there twice.
(define (same-value name a b)
  (define (one? t) (or (memq t '(null true false)) (tagged? t 'sym)))
  (let ((ta (result-type a)) (tb (result-type b)) (a (result-object a)) (b (result-object b)))
    (define (is o t) (list (list 'is o t) (list 'isnt o t)))
    (define says (answers name (list ta tb) (if (before? a b) (list a b) (list b a))))
    (define (says-too f) (list (conj f (first says)) (second says)))
    (cond ((one? tb) (is a tb)) ((one? ta) (is b ta))
          ((and (fits? ta 'int) (fits? tb 'int))
           (let ((f (same a b))) (if (eq? name 'eq?) (says-too f) (list f (opposite f)))))
          ((or (known-number b) (known-number a))
           (let ((f (conj (list 'is (if (known-number b) a b) 'int) (same a b))))
             (if (eq? name 'eq?) (says-too f) (list f (opposite f)))))
          ((and (memq name '(eq? eqv?)) (equal? (first says) yes))
           (list (conj (list 'is a tb) (list 'is b ta)) (second says)))
          (else says))))
;; That name says yes or no to these values, as two facts.  They have to have names, because what is
;; made twice, such as a pair, is not the same.  For eq? see `tells?`.
(define (answers name ts os)            ; ts: their types
  (define (one-value? o)
    (cond ((or (integer? o) (sum? o)) (or (integer? o) (memq name '(eqv? memv))))
          ((memq (car o) '(car cdr)) (one-value? (second o)))
          ((eq? (car o) 'field) (one-value? (third o))) (else #f)))
  (if (and (memq name '(eq? eqv? memq memv)) (every? one-value? os)
           (not (and (memq name '(eq? memq)) (any? (lambda (t) (fits? t number)) ts))))
      (list (cons 'holds (cons name os)) (cons 'fails (cons name os))) (list yes yes)))
(define (same-rule name)
  (rule-of 2 2 (lambda (e rs sc want)
                 (let ((facts (same-value name (still (car rs) sc) (still (cadr rs) sc))))
                   (answer (first facts) (second facts))))))
(define (member-rule name same)         ; (memv x '(a b c)) tells which one x is
  (lambda (e sc want)
    (let* ((rs (type-all (cdr e) sc)) (inside (learn* rs sc))
           (r (call-with (value (type-named name)) rs e sc want))
           (l (and (= 2 (length rs)) (result-object (second rs)))))
      (define (facts)
        (if (not (and (pair? l) (eq? (car l) 'quote) (list? (second l))))
            (let ((t (type-now (first rs) inside)))
              (answers name (list t t) (list (result-object (first rs)) l)))
            (let ((each (map (lambda (d)
                               (same-value same (still (first rs) inside) (constant-result d)))
                             (second l))))
              (list (disj* (map first each)) (conj* (map second each))))))
      (if (or (never? r) (not l)) r
          (let ((facts (facts)))
            (make-result (result-type r) (conj (result-then r) (first facts))
                         (conj (result-else r) (second facts)) (result-object r)
                         (result-after r)))))))
(define (compare-rule op)
  (rule-of 2 #f
    (lambda (e rs sc want)
      (need (if (eq? op '=) number real) e rs sc)
      (let ((f (compare op (map result-object rs) (lambda (o) (fits? (type-of-object o sc) 'int)))))
        (answer f (opposite f))))))
(define (compare-with op k swapped?)    ; (zero? n) is (= n 0)
  (rule-of 1 1
           (lambda (e rs sc want)
             (need (if (eq? op '=) number real) e rs sc)
             (let* ((o (result-object (car rs)))
                    (os (if swapped? (list (constant k) o) (list o (constant k))))
                    (f (compare op os (lambda (o) (fits? (type-of-object o sc) 'int)))))
               (answer f (opposite f))))))

;;; Numbers.
(define (kind-of-number rs sc)          ; of a sum or a difference
  (define (all? t) (all-are? t rs sc))
  (cond ((all? 'int) 'int) ((all? '(or int frac)) '(or int frac))
        ((all? real) (if (any? (lambda (r) (fits? (type-now r sc) 'float)) rs) 'float real))
        (else number)))
(define (kind-of-difference rs sc)      ; Gauche: (- 1/2 0.0) is 1/2
  (let ((k (kind-of-number rs sc)))
    (if (and (eq? k 'float) (not (all-are? 'float (list (car rs)) sc))
             (not (all-are? '(or int float) rs sc)))
        real k)))
(define (number-rule least kind f)      ; f: the sums of the arguments => a sum or an object
  (rule-of least #f
           (lambda (e rs sc want)
             (let* ((good (need number e rs sc)) (k (kind good sc)))
               (if (and (eq? k 'int) (= (length good) (length rs)))
                   (value k (sum->object (f (map sum-now rs)))) (value k))))))
(define plus-rule (number-rule 0 kind-of-number (lambda (sums) (fold plus (constant 0) sums))))
(define minus-rule
  (number-rule 1 kind-of-difference
    (lambda (sums)
      (if (null? (cdr sums)) (negative (car sums))
          (fold (lambda (s d) (difference d s)) (car sums) (cdr sums))))))
(define times-rule
  (rule-of 0 #f
    (lambda (e rs sc want)
      (need number e rs sc)
      (cond ((all-are? 'int rs sc)
             ;; that a factor is not negative is said for `products`, which looks for facts
             (let* ((sums (map sum-now rs))
                    (product (fold (lambda (s o) (times (->sum o) s)) (constant 1) sums)))
               (define (not-negative s)
                 (let ((f (list 'ge s))) (if (and (pair? (terms-of s)) (prove f sc)) f yes)))
               (if (huge? product) (value 'int) (value 'int product
                      (cond ((< (length (filter (lambda (s) (pair? (terms-of s))) sums)) 2) yes)
                            ((and (= 2 (length sums)) (equal? (first sums) (second sums)))
                             (conj (list 'ge (->sum product)) (not-negative (first sums))))
                            (else (conj* (map not-negative sums))))))))
            ((find? (lambda (t) (all-are? t rs sc)) (list 'float '(or int frac) real)) => value)
            (else (value number))))))                                           ; (* 0 1.5) may be 0

(define divide-rule
  (rule-of 1 #f
           (lambda (e rs sc want)
             (define (check r i)
               (let ((t (type-now r sc)) (o (result-object r)))
                 (if (not (none? (meet t 'int)))
                     (let ((f (opposite (if (fits? t 'int) (same o (constant 0))
                                            (list 'holds '= o (constant 0))))))
                       (cond ((equal? 0 (known-number (->sum o)))
                              (complain (argument e i)
                                        (list "this is 0 here, and nothing can be divided by 0")))
                             ((not (prove f sc)) (unproved (argument e i) f sc)))))))
             (need number e rs sc)
             (if (null? (cdr rs)) (check (car rs) 0)
                 (for-each check (cdr rs) (map (lambda (i) (+ i 1)) (count-from 0 (cdr rs)))))
             (value (if (all-are? '(or int frac) rs sc) '(or int frac) (kind-of-number rs sc))))))
(define (quotient-rule name floor?)     ; q with a = b*q + r, for a known b, or one above 0
  (lambda (e sc want)
    (let* ((rs (type-all (cdr e) sc))
           (r (named (call-with (value (type-named name)) rs e sc want))) (o (result-object r))
           (two? (tagged? o 'values)))  ; floor/ gives the remainder, too
      (if (never? r) r
          (let* ((sc (learn* rs sc)) (a (sum-now (first rs))) (b (sum-now (second rs)))
                 (q (->sum (if two? (second o) o))) (k (constant-of b)) (least (- 1 (abs k)))
                 (up? (prove (list 'ge a) sc)))
            (define (between low x high)
              (conj (at-most (constant low) x) (at-most x (constant high))))
            (also r (conj (if two? (same (third o) (difference a (->sum (times b q)))) yes)
                    (cond ((pair? (terms-of b))
                           (if (not (prove (less (constant 0) b) sc)) yes
                               (let ((left (difference a (->sum (times b q)))))
                                 (conj* (list (less left b) (if up? (list 'ge q) yes)
                                              (if (or floor? up?) (list 'ge left)
                                                  (less (negative b) left)))))))
                          (else (between (if (and (> k 0) (or floor? up?)) 0 least)
                                         (combine 1 a (- k) q) (- (abs k) 1)))))))))))
(define (power-rule e sc want)          ; of two numbers that stand there it is one, too
  (let* ((rs (type-all (cdr e) sc)) (r (call-with (value (type-named 'expt)) rs e sc want))
         (ns (map (lambda (r) (known-number (result-object r))) rs)))
    (if (or (never? r) (not (every? (lambda (n) (and n (not (huge? (constant n))))) ns))
            (not (<= 0 (last ns) 100)))
        r
        (also (constant-result (apply expt ns)) (result-after r)))))
(define (extreme-rule bound)
  (rule-of 1 #f
    (lambda (e rs sc want)
      (define good (need real e rs sc))
      (if (or (< (length good) (length rs)) (not (all-are? 'int rs sc)))
          (value (kind-of-number good sc))
          (let ((x (fresh #f)))
            (value 'int x (conj* (list (list 'is x 'int)
                                   (conj* (map (lambda (r) (bound x (result-object r))) rs))
                                   (disj* (map (lambda (r) (same x (result-object r))) rs))))))))))

;;; Vectors, control, several values.
(define vector-rule
  (rule-of 0 #f
    (lambda (e rs sc want)
      (let* ((x (fresh #f))
             (wanted (filter (lambda (m) (tagged? m 'vec))
                             (if want (members (plain want)) '())))
             (fitting (find? (lambda (t) (every? (lambda (r) (good? r (second t) sc)) rs))
                             wanted))
             (t (cond (fitting)
                      ((and (pair? wanted) (null? (cdr wanted)))
                       (need (second (car wanted)) e rs sc) (car wanted))
                      (else
                       (list 'vec (join* (map (lambda (r) (for-writing (type-now r sc))) rs)))))))
        (value t x (conj (list 'is x t)
                         (same (part-of 'vector-length x) (constant (length rs)))))))))
(define (each-rule name)                ; map and its relatives, for as many lists as there are
  (define types '())
  (define (type-for n)
    (let ((known (assv n types)))
      (if known (cdr known) (let ((t (parse (each-type name n) types-only)))
                              (set! types (cons (cons n t) types))
                              t))))
  (rule-of 2 #f
           (lambda (e rs sc want)
             (if (and (memq name '(map for-each)) (good? (car rs) 'procedure sc)
                      (any? (lambda (r) (eq? 'null (type-now r sc))) (cdr rs))
                      (every? (lambda (r) (good? r any-list sc)) (cdr rs)))
                 (if (eq? name 'map) (constant-result '()) (value 'void)) ; there is nothing to do
                 (apply-type (type-for (- (length rs) 1)) rs e sc want)))))
(define append-rule                     ; what is known of the elements stays known
  (rule-of 0 #f
    (lambda (e rs sc want)
      ;; the lists in rs, one after the other; #f if one of them has an unknown number of elements
      (define (onto rs)
        (cond ((null? rs) (constant-result '())) ((null? (cdr rs)) (still (car rs) sc))
              (else (let ((l (onto (cdr rs))) (front (known-elements (car rs) e sc)))
                      (and l front
                           (fold (lambda (r d) (made-pair r d (learn d sc))) l (reverse front)))))))
      (or (and (all-are? any-list rs sc) (onto rs))
          (apply-type (type-named 'append) rs e sc want)))))
(define (known-elements r e sc)         ; of a list; #f if nobody knows how many there are
  (work!)
  (let* ((ms (structure (type-now r sc))) (t (if (= 1 (length ms)) (car ms) none)))
    (cond ((eq? t 'null) '())
          ((tagged? t 'pair) (let ((more (known-elements (take-parts '(cdr) r e sc) e sc)))
                               (and more (cons (take-parts '(car) r e sc) more))))
          (else #f))))
(define (sized-rule t size element)     ; (string c ...) and (bytevector b ...)
  (rule-of 0 #f
           (lambda (e rs sc want)
             (let ((x (fresh #f)))
               (need (parse element types-only) e rs sc)
               (value t x (conj (list 'is x t) (same (part-of size x) (constant (length rs)))))))))
;; the source is only read, so there may be fewer kinds of elements in it than in the target
(define copy-rule
  (rule-of 3 5
    (lambda (e rs sc want)
      (define (elements t)
        (let ((ts (map (lambda (m)
                         (cond ((tagged? m 'vec) (second m)) ((eq? m 'vector) 'any) (else #f)))
                       (structure t))))
          (and (pair? ts) (every? (lambda (t) t) ts) (join* ts))))
      (let* ((from (third rs)) (a (elements (type-now (first rs) sc)))
             (b (elements (type-now from sc))) (x (fresh #f))
             (size (lambda (o) (part-of 'vector-length o))))
        (if (and a b (fits? b a) (tagged? (type-now (first rs) sc) 'vec))
            (begin (call-it! x (argument e 2))
              (apply-type (type-named 'vector-copy!)
                (append (list (first rs) (second rs) (value (list 'vec a) x)) (cdddr rs)) e
                (assume
                  (conj (list 'is x (list 'vec a)) (same (size x) (size (result-object from)))) sc)
                want))
            (apply-type (type-named 'vector-copy!) rs e sc want))))))
(define (type-assert e sc want)         ; (assert e): it stops if e is #f
  (let ((r (type-it (second e) sc #f)))
    (accept e (value 'void #f (conj (result-after r) (result-then r))) sc want)))
;; (apply f x ... l): the arguments are one list, and the parameters take it apart.  If nobody knows
;; how long it is, f has to have a rest parameter, and before that no more parameters than the list
;; surely has elements.
(define apply-rule
  (rule-of 2 #f
    (lambda (e rs sc want)
      (let ((f (type-now (car rs) sc)) (l (last rs)))
        (define (part which r) (take-parts (list which) r (last e) sc))
        (define (taken n r)             ; the first n, and a list of the others
          (if (= n 0) (list r) (cons (part 'car r) (taken (- n 1) (part 'cdr r)))))
        (define (rest-of formals) (if (pair? formals) (rest-of (cdr formals)) formals))
        (define (call-of known)         ; for messages: (f x ... (car l) (list-ref l 1) ...)
          (let ((l (last e)))
            (cons (second e)
                  (append (all-but-last (cddr e)) (list (list 'car l))
                          (map (lambda (i) (list 'list-ref l (+ i 1))) (count-from 0 known))))))
        (define (arrows t)
          (case (tag t)
            ((rule) (arrows (third t)))
            ((both) (append-map arrows (cdr t)))
            ((fn) (list t))
            (else '())))
        (define (fitting a all)         ; the result, if a is a procedure type that takes them
          (attempt (lambda ()
                     (let* ((rs (taken (length (fn-params a)) all))
                            (one (named (value (elements-of (type-now (last rs) sc))))))
                       (apply-type a (append (all-but-last rs) (list one)) e (learn one sc)
                                   want)))))
        (if (not (fits? (type-now l sc) any-list)) (mismatch (last e) l any-list sc))
        (let* ((all (fold (lambda (r d) (made-pair r d (learn d sc))) (still l sc)
                          (reverse (all-but-last (cdr rs)))))
               (known (known-elements all (last e) sc)))
          (cond (known (apply-type f known (if (tagged? f 'lam) e (call-of known)) sc want))
                ((and (tagged? f 'lam) (identifier? (rest-of (text-formals (text-of f)))))
                 (apply-text f (taken (- (length (flatten (text-formals (text-of f)))) 1) all) e sc
                             want 'taken))
                ((any? (lambda (a) (and (fn-rest a) (fitting a all))) (arrows f)))
                ((has-mistake? (last e)) (value 'any))
                (else (wrong e (list "I do not see that the procedure takes any number of arguments"
                                     "of the type"
                                     (vector (show (elements-of (type-now (last rs) sc)))))))))))))
(define (with-count n rule)             ; for a rule that does not use rule-of
  (lambda (e sc want)
    (if (not (= n (length (cdr e))))
        (wrong e (wrong-count n #t (length (cdr e))))
        (rule e sc want))))
(define (escape-rule e sc want)    ; call/cc: the continuation takes what the whole expression gives
  (let* ((f (type-it (second e) sc #f)) (c (new-cell (or want none) (and want #t)))
         (r (settle (list c)
                    (lambda () (call-with f (list (named (value (list 'escape c)))) e sc want)))))
    (if want (begin (if (not (good? r want (learn r sc))) (mismatch e r want sc)) (value want))
        (let ((t (join (if (never? r) none (type-now r (learn r sc))) (cell-type c)))) (value t)))))
(define (escape-with t rs e sc)
  (put-in-cell! (second t) e
    (if (= 1 (length rs)) (car rs) (named (value (cons 'many (map result-type rs))))) sc
    (list "this goes back into an expression that has given its value;"
          "say with ann what (call/cc ...) can give"))
  never)
(define values-rule
  (rule-of 0 #f (lambda (e rs sc want)
                  (if (= 1 (length rs)) (still (car rs) sc)
                      (value (cons 'many (map (lambda (r) (type-now r sc)) rs))
                             (cons 'values (map result-object rs)))))))
(define (receive-rule e sc want)        ; call-with-values
  (let* ((giver (type-it (second e) sc #f)) (taker (type-it (third e) sc #f))
         (r (named (call-with giver '() e sc #f))) (inside (learn r sc)))
    (if (not inside) never
        (also (call-with taker (each-value r inside e) e inside want) (result-after r)))))
