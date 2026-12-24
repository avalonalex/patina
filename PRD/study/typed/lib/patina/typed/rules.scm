;;; Procedures of Scheme for which a type alone would say too little.  f gets the call, the results of the
;;; arguments, a scope that knows them, and the wanted type.
(define (rule-of least most f)          ; most: how many arguments it takes, or #f
  (lambda (e sc want)
    (let ((n (length (cdr e))))
      (if (or (< n least) (and most (> n most))) (wrong e (list "this takes" least (if (= least 1) "argument" "arguments") (if (eqv? least most) "and gets" "or more, and gets") n)))
      (let* ((rs (type-all (cdr e) sc)) (inside (learn* rs sc)))
        (if inside (also (f e rs inside want) (afters rs)) never)))))
(define (all-are? t rs sc) (every? (lambda (r) (fits? (type-now r sc) t)) rs))
(define (need t e rs sc)                ; those that are in t; a complaint about each other one
  (append-map (lambda (r i) (if (good? r t sc) (list r) (begin (mismatch (argument e i) r t sc) '()))) rs (count-from 0 rs)))
(define (sum-now r) (->sum (result-object r)))

;;; Pairs.
(define (made-pair a b sc)
  (make-result (list 'pair (type-now a sc) (type-now b sc)) yes no (list 'cons (result-object a) (result-object b)) yes))
(define (path-rule . steps)             ; (cadr x) is (car (cdr x))
  (rule-of 1 1 (lambda (e rs sc want) (take-parts (reverse steps) (car rs) (argument e 0) sc))))
(define (take-parts steps r e sc)       ; e: the expression whose value is r
  (if (null? steps) r
      (let* ((o (result-object r)) (p (part-of (car steps) o)) (inside (learn (as-pair r e sc) sc)))
        (if (not inside) never
            (take-parts (cdr steps)
                        (make-result (type-of-object p inside) (list 'isnt p 'false) (list 'is p 'false) p (result-after (as-pair r e sc)))
                        (list (car steps) e) inside)))))
(define (as-pair r e sc)
  (let ((t (type-now r sc)) (o (result-object r)))
    (cond ((fits? t '(pair any any)) (still r sc))
          ((and (not (sum? o)) (fits? t any-list) (prove (less (constant 0) (part-of 'length o)) sc)) (also (still r sc) (list 'isnt o 'null))) ; its length is not 0
          (else (mismatch e r '(pair any any) sc) (also (still r sc) (list 'is o '(pair any any)))))))
(define (never-changes e sc want)
  (wrong e "here a pair never changes, because what a test said about it must stay true: make a new list, or use a vector or a record"))
(define (type-of-object o sc) (if (sum? o) 'int (type-of o sc)))
(define (element-of t) (join* (map (lambda (m) (if (tagged? m 'pair) (second m) none)) (members t))))

;;; Tests.
(define (same-value a b)                ; what (eqv? a b) says, a result
  (define (one? t) (or (memq t '(null true false eof)) (tagged? t 'sym)))
  (let ((ta (result-type a)) (tb (result-type b)) (a (result-object a)) (b (result-object b)))
    (define (is o t) (list (list 'is o t) (list 'isnt o t)))
    (cond ((and (fits? ta 'int) (fits? tb 'int)) (let ((f (same a b))) (list f (opposite f))))
          ((one? tb) (is a tb)) ((one? ta) (is b ta))
          ((and (fits? tb 'int) (null? (terms-of (->sum b)))) (list (list 'is a 'int) yes))
          (else (list yes yes)))))
(define (same-rule)
  (rule-of 2 2 (lambda (e rs sc want) (let ((facts (same-value (still (car rs) sc) (still (cadr rs) sc)))) (answer (first facts) (second facts))))))
(define (member-rule name)              ; (memv x '(a b c)) tells which one x is
  (lambda (e sc want)
    (let* ((rs (type-all (cdr e) sc)) (inside (learn* rs sc)) (r (call-with (value (type-named name)) rs e sc want)) (l (and (= 2 (length rs)) (result-object (second rs)))))
      (if (or (never? r) (not (and (pair? l) (eq? (car l) 'quote) (list? (second l))))) r
          (let ((facts (map (lambda (d) (same-value (still (first rs) inside) (constant-result d))) (second l))))
            (make-result (result-type r) (conj (result-then r) (disj* (map first facts))) (conj (result-else r) (conj* (map second facts))) (result-object r) (result-after r)))))))
(define (compare-rule op)
  (rule-of 2 #f
    (lambda (e rs sc want)
      (need (if (eq? op '=) number real) e rs sc)
      (let ((f (compare op (map result-object rs) (lambda (o) (fits? (type-of-object o sc) 'int))))) (answer f (opposite f))))))
(define (compare-with op k swapped?)    ; (zero? n) is (= n 0)
  (rule-of 1 1
    (lambda (e rs sc want)
      (need (if (eq? op '=) number real) e rs sc)
      (let* ((o (result-object (car rs))) (os (if swapped? (list (constant k) o) (list o (constant k)))) (f (compare op os (lambda (o) (fits? (type-of-object o sc) 'int))))) 
        (answer f (opposite f))))))

;;; Numbers.
(define (kind-of-number rs sc)          ; of a sum or a difference
  (define (all? t) (all-are? t rs sc))
  (cond ((all? 'int) 'int) ((all? '(or int frac)) '(or int frac))
        ((all? real) (if (any? (lambda (r) (fits? (type-now r sc) 'float)) rs) 'float real)) (else number)))
(define (number-rule least f)           ; f: the sums of the arguments => a sum or an object
  (rule-of least #f
    (lambda (e rs sc want)
      (let* ((good (need number e rs sc)) (k (kind-of-number good sc)))
        (if (and (eq? k 'int) (= (length good) (length rs))) (value k (sum->object (f (map sum-now rs)))) (value k))))))
(define plus-rule (number-rule 0 (lambda (sums) (fold plus (constant 0) sums))))
(define minus-rule
  (number-rule 1 (lambda (sums) (if (null? (cdr sums)) (negative (car sums)) (fold (lambda (s d) (difference d s)) (car sums) (cdr sums))))))
(define times-rule
  (rule-of 0 #f
    (lambda (e rs sc want)
      (need number e rs sc)
      (cond ((all-are? 'int rs sc)
             (let ((o (fold (lambda (r o) (times (->sum o) (sum-now r))) (constant 1) rs)))
               (value 'int o (if (every? (lambda (r) (prove (list 'ge (sum-now r)) sc)) rs) (list 'ge (->sum o)) yes))))    ; lost when it is multiplied out
            ((find? (lambda (t) (all-are? t rs sc)) (list 'float '(or int frac) real)) => value) (else (value number))))))    ; (* 0 1.5) may be 0
(define divide-rule
  (rule-of 1 #f
    (lambda (e rs sc want)
      (define (check r i)
        (let ((t (type-now r sc)) (o (result-object r)))
          (if (not (none? (meet t 'int)))
              (let ((f (opposite (if (fits? t 'int) (same o (constant 0)) (list 'holds '= o (constant 0)))))) (if (not (prove f sc)) (unproved (argument e i) f sc))))))
      (need number e rs sc)
      (if (null? (cdr rs)) (check (car rs) 0) (for-each check (cdr rs) (map (lambda (i) (+ i 1)) (count-from 0 (cdr rs)))))
      (value (if (all-are? '(or int frac) rs sc) '(or int frac) (kind-of-number rs sc))))))
(define (quotient-rule name floor?)     ; q with a = k*q + r, for a known k
  (lambda (e sc want)
    (let* ((rs (type-all (cdr e) sc)) (r (named (call-with (value (type-named name)) rs e sc want))))
      (if (never? r) r
          (let* ((sc (learn* rs sc)) (a (sum-now (first rs))) (b (sum-now (second rs))) (q (->sum (result-object r))) (k (constant-of b)) (least (- 1 (abs k)))
                 (up? (prove (list 'ge a) sc)))
            (define (between low x high) (conj (at-most (constant low) x) (at-most x (constant high))))
            (also r (cond ((pair? (terms-of b)) (if (and up? (prove (less (constant 0) b) sc)) (conj (list 'ge q) (at-most q a)) yes))
                          (else (between (if (and (> k 0) (or floor? up?)) 0 least) (combine 1 a (- k) q) (- (abs k) 1))))))))))
(define (extreme-rule bound)
  (rule-of 1 #f
    (lambda (e rs sc want)
      (need real e rs sc)
      (if (not (all-are? 'int rs sc)) (value (kind-of-number rs sc))
          (let ((x (fresh #f)))
            (value 'int x (conj* (list (list 'is x 'int) (conj* (map (lambda (r) (bound x (result-object r))) rs)) (disj* (map (lambda (r) (same x (result-object r))) rs))))))))))

;;; Vectors, control, several values.
(define vector-rule
  (rule-of 0 #f
    (lambda (e rs sc want)
      (let* ((x (fresh 'vector)) (wanted (filter (lambda (m) (tagged? m 'vec)) (if want (members (plain want)) '())))
             (t (if (and (pair? wanted) (all-are? (second (car wanted)) rs sc)) (car wanted) (list 'vec (join* (map (lambda (r) (general (type-now r sc))) rs))))))
        (value t x (conj (list 'is x t) (same (part-of 'vector-length x) (constant (length rs)))))))))
(define (type-assert e sc want)         ; (assert e): it stops if e is #f
  (let ((r (type-it (second e) sc #f))) (accept e (value 'void #f (conj (result-after r) (result-then r))) sc want)))
(define apply-rule                      ; the elements of the last argument, a list, are arguments
  (rule-of 2 #f
    (lambda (e rs sc want)
      (let* ((f (type-now (car rs) sc)) (front (all-but-last (cdr rs))) (l (last rs)) (t (type-now l sc)))
        (define (elements t) (cond ((eq? t 'null) '()) ((tagged? t 'pair) (let ((d (elements (third t)))) (and d (cons (named (value (second t))) d)))) (else #f)))
        (define (arrows t) (case (tag t) ((rule) (arrows (third t))) ((both) (append-map arrows (cdr t))) ((fn) (list t)) (else '())))
        (if (not (fits? t any-list)) (mismatch (last e) l any-list sc))
        (if (elements t) (apply-type f (append front (elements t)) e sc want)
            (let ((one (named (value (element-of t)))))
              (or (any? (lambda (f) (and (fn-rest f) (<= (length (fn-params f)) (length front)) (attempt (lambda () (apply-type f (append front (list one)) e (learn one sc) want))))) (arrows f))
                  (wrong e "this list can have any number of elements, and I do not see that the procedure takes that"))))))))
(define (escape-rule e sc want)         ; call/cc: the continuation takes what the whole expression gives
  (let* ((f (type-it (second e) sc #f)) (c (new-cell (or want none) (and want #t)))
         (r (settle (list c) (lambda () (call-with f (list (named (value (list 'escape c)))) e sc want)))))
    (if want (begin (if (not (good? r want (learn r sc))) (mismatch e r want sc)) (value want))
        (let ((t (join (if (never? r) none (type-now r (learn r sc))) (cell-type c)))) (value t)))))
(define (escape-with t rs e sc)
  (put-in-cell! (second t) e (if (= 1 (length rs)) (car rs) (named (value (cons 'many (map result-type rs))))) sc)
  never)
(define values-rule
  (rule-of 0 #f (lambda (e rs sc want) (if (= 1 (length rs)) (still (car rs) sc) (value (cons 'many (map (lambda (r) (type-now r sc)) rs)))))))
(define (receive-rule e sc want)        ; call-with-values
  (let* ((r (call-with (type-it (second e) sc #f) '() e sc #f)) (inside (learn r sc)))
    (if (not inside) never
        (let ((t (type-now r inside)))
          (also (call-with (type-it (third e) sc #f) (map (lambda (t) (named (value t))) (if (tagged? t 'many) (cdr t) (list t))) e inside want) (result-after r))))))
