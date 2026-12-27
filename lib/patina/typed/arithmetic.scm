;;; A sum is (c (x . k) (y . j) ...), and means c + k*x + j*y + ...  c and the factors are whole
;;; numbers, and no factor is 0.  Each unknown is there once: any data, compared with equal?, that
;;; stands for a whole number.
(define (fixed n) (list n))
(define (just x) (list 0 (cons x 1)))
(define (constant-of s) (car s))
(define (terms-of s) (cdr s))
(define (factor x s) (let ((t (assoc x (terms-of s)))) (if t (cdr t) 0)))
(define (combine j s k t)               ; j*s + k*t
  (define (times k ts)
    (if (= k 0) '() (map (lambda (t) (cons (car t) (* k (cdr t)))) ts)))
  (define (add t ts)                    ; one more term
    (let ((same (assoc (car t) ts)))
      (if (not same) (append ts (list t))
          (let ((k (+ (cdr same) (cdr t))) (others (lambda (u) (not (eq? u same)))))
            (if (= k 0) (filter others ts)
                (map (lambda (u) (if (eq? u same) (cons (car u) k) u)) ts))))))
  (cons (+ (* j (constant-of s)) (* k (constant-of t)))
        (fold add (times j (terms-of s)) (times k (terms-of t)))))
;; To the method a product of unknowns is one more unknown, (times x y ...).  Its factors stand in one
;; order, so that x*y is y*x.  The product of two sums, or #f if it is too large:
(define (multiply s t)
  (define (factors x) (if (tagged? x 'times) (cdr x) (list x)))
  (define (with x l) (if (or (null? l) (before? x (car l))) (cons x l) (cons (car l) (with x (cdr l)))))
  (define (both x y) (cons 'times (fold with (factors x) (factors y))))
  (define (times-one-more t sum)        ; and sum
    (combine 1 sum (cdr t)
             (fold (lambda (u s) (combine 1 s (cdr u) (just (both (car t) (car u)))))
                   (if (= 0 (constant-of s)) (fixed 0) (combine (constant-of s) (just (car t)) 0 '(0)))
                   (terms-of s))))
  (let* ((n (length (terms-of s))) (m (length (terms-of t)))
         (p (and (<= (* n m) 16) (not-long? s) (not-long? t)
                 (fold times-one-more
                       (if (= 0 (constant-of t)) (fixed 0) (combine (constant-of t) s 0 '(0)))
                       (terms-of t)))))
    (and p (every? (lambda (t) (<= (length (factors (car t))) 4)) (terms-of p)) p)))
(define longest-number (expt 10 1000))  ; squared a few times more, one would fill the memory
(define (not-long? s)
  (every? (lambda (k) (< (- longest-number) k longest-number)) (cons (constant-of s) (map cdr (terms-of s)))))
(define (before? a b)                   ; some order for numbers, symbols, vectors and lists of these
  (define (kind x) (cond ((number? x) 0) ((symbol? x) 1) ((null? x) 2) ((vector? x) 3) ((pair? x) 4) (else 5)))
  (cond ((not (= (kind a) (kind b))) (< (kind a) (kind b))) ((number? a) (< a b))
        ((symbol? a) (string<? (symbol->string a) (symbol->string b)))
        ((vector? a) (before? (vector->list a) (vector->list b)))
        ((pair? a) (or (before? (car a) (car b)) (and (equal? (car a) (car b)) (before? (cdr a) (cdr b)))))
        (else #f)))
(define (unknowns-in s)                 ; and the factors of those that are products
  (append-map (lambda (t) (cons (car t) (if (tagged? (car t) 'times) (cdr (car t)) '()))) (terms-of s)))
(define (mentions-one? s xs)            ; of these unknowns
  (any? (lambda (t)
          (or (member (car t) xs)
              (and (tagged? (car t) 'times) (any? (lambda (x) (member x xs)) (cdr (car t))))))
        (terms-of s)))
(define (tagged? x tag) (and (pair? x) (eq? (car x) tag)))
(define (true-in? e s)                  ; e: ((unknown . number) ...).  What has none is 0
  (<= 0 (value-in e s)))
(define (value-in e s)
  (define (value x)
    (if (tagged? x 'times) (fold (lambda (x n) (* n (value x))) 1 (cdr x))
        (let ((b (assoc x e))) (if b (cdr b) 0))))
  (fold (lambda (t n) (+ n (* (cdr t) (value (car t))))) (constant-of s) (terms-of s)))

;;; Facts are sums that are at least 0.  A proof shows that one more sum is:
;;;   (known s)            s is one of the facts
;;;   (added j p k q)      j times what p shows and k times what q shows; j and k are more than 0
;;;   (divided d p)        d divides all factors.  The constant is rounded down: all the rest is a
;;;                        whole number, so the sum is still at least 0
;;;   (product p q)        what p shows times what q shows
;;;   (square x)           x times x, which is never below 0
;;; `solve` can be wrong, and nobody has to believe it: `conclusion` reads the proof.  It gives the
;;; sum that is shown, or #f if nothing is.  A part can stand in many places, and is read once.
(define (conclusion proof facts)
  (define seen '())
  (define (shown p)
    (let ((old (assq p seen)))
      (if old (cdr old)
          (let ((s (shown-by p))) (set! seen (cons (cons p s) seen)) s))))
  (define (positive? k) (and (exact-integer? k) (< 0 k)))
  (define (shown-by p)
    (case (car p)
      ((known) (and (member (second p) facts) (second p)))
      ((added)
       (let ((j (second p)) (s (shown (third p))) (k (fourth p)) (t (shown (list-ref p 4))))
         (and s t (positive? j) (positive? k) (combine j s k t))))
      ((divided)
       (let ((d (second p)) (s (shown (third p))))
         (and s (positive? d) (every? (lambda (t) (= 0 (floor-remainder (cdr t) d))) (terms-of s))
              (divided d s))))
      ((product) (let ((s (shown (second p))) (t (shown (third p)))) (and s t (multiply s t))))
      ((square) (multiply (just (second p)) (just (second p))))
      (else #f)))
  (shown proof))
(define (divided d s)
  (cons (floor-quotient (constant-of s) d)
        (map (lambda (t) (cons (car t) (floor-quotient (cdr t) d))) (terms-of s))))
(define (absurd? s)                     ; a number below 0 that has to be at least 0
  (and s (null? (terms-of s)) (< (constant-of s) 0)))

;;; Can all facts be true at once?  The answer is (no . proof), where the proof shows something
;;; absurd; or (yes . find), see `example`; or (unknown), after `limit` steps.  The method is
;;; Fourier's, printed in 1827: choose an unknown, add every fact that bounds it from below to every
;;; fact that bounds it from above, and go on without it.  For fractions this is exact.  For whole
;;; numbers a yes can be wrong, and a no never is.
(define steps-taken 0)                  ; by the last question
(define (solve facts limit)
  (define rows (map (lambda (s) (cons s (list 'known s))) facts))
  (set! steps-taken 0)
  (let* ((answer (solve-rows rows facts limit))
         (more (if (eq? 'no (car answer)) '() (products rows))))
    (if (null? more) answer (solve-rows (append rows more) facts (+ limit steps-taken)))))
;; What a product has to do with its factors: a fact about one, times a fact about the other, is a
;; fact.  Which of them help?  All are tried, but not more than these, and each product has its share.
;; If there are too many, then only the facts with few terms.
(define product-limit 80)
(define (products rows)
  (define strong                        ; the other ones say less than one of these
    (fold (lambda (r l)
            (define (more? a b)
              (and (<= (constant-of (car a)) (constant-of (car b)))
                   (every? (lambda (t) (= (cdr t) (factor (car t) (car a)))) (terms-of (car b)))
                   (= (length (terms-of (car a))) (length (terms-of (car b))))))
            (if (any? (lambda (q) (more? q r)) l) l
                (cons r (filter (lambda (q) (not (more? r q))) l))))
          '() rows))
  (define (new x l) (if (and (tagged? x 'times) (not (member x l))) (cons x l) l))
  (define all (fold new '() (append-map (lambda (r) (unknowns-in (car r))) rows)))
  (define share (quotient product-limit (max 1 (length all))))
  (define (known-of xs longest)         ; one fact about each of xs, multiplied, in all ways
    (let ((ps (filter (lambda (r) (and (not (= 0 (factor (car xs) (car r))))
                                       (<= (length (terms-of (car r))) longest)))
                      strong)))
      (if (null? (cdr xs)) ps
          (let ((qs (known-of (cdr xs) longest)))
            (if (> (* (length ps) (length qs)) share) (known-of xs (- longest 1))
                (append-map (lambda (p) (append-map (lambda (q) (one-product p q)) qs)) ps))))))
  (define (one-product p q)
    (let ((s (multiply (car p) (car q)))) (if s (list (cons s (list 'product (cdr p) (cdr q)))) '())))
  (define (about x)
    (append (if (equal? (second x) (third x))
                (list (cons (multiply (just (second x)) (just (second x))) (list 'square (second x)))) '())
            (known-of (cdr x) 9)))
  (append-map about all))
(define (solve-rows rows facts limit)   ; a row is (sum . proof)
  (define unknowns
    (list->vector
     (fold (lambda (r xs)
             (fold (lambda (t xs) (if (member (car t) xs) xs (append xs (list (car t)))))
                   xs (terms-of (car r))))
           '() rows)))
  (define (number-of x)
    (let next ((n 0)) (if (equal? x (vector-ref unknowns n)) n (next (+ n 1)))))
  (define (numbered r)                  ; here an unknown is its number
    (cons (cons (constant-of (car r))
                (map (lambda (t) (cons (number-of (car t)) (cdr t))) (terms-of (car r))))
          (cdr r)))
  (define (named e)
    (filter (lambda (b) (not (tagged? (car b) 'times)))
            (map (lambda (b) (cons (vector-ref unknowns (car b)) (cdr b))) e)))
  (define (step! n)                     ; are these still to be made?
    (let ((all (+ steps-taken n))) (and (<= all limit) (begin (set! steps-taken all) #t))))
  (let ((answer (without-unknowns (map numbered rows) '() step!)))
    (if (not (eq? 'yes (car answer))) answer
        (cons 'yes (lambda () (find? (lambda (e) (every? (lambda (s) (true-in? e s)) facts))
                                     (map named ((cdr answer)))))))))
(define (find? p l) (any? (lambda (x) (and (p x) x)) l))
(define (example answer)                ; numbers for a yes, that make all facts true; or #f
  ((cdr answer)))
(define (without-unknowns new old step!)        ; old: rows that have been here before
  (let* ((rows (tidy (map rounded new) old)) (wrong (find? (lambda (r) (absurd? (car r))) rows)))
    (cond (wrong (cons 'no (cdr wrong)))
          ((null? rows) (cons 'yes (lambda () '(()))))
          (else
           (let* ((x (next-unknown rows)) (those (lambda (test)
                                                   (filter (lambda (r) (test (factor x (car r)) 0))
                                                           rows)))
                  (lows (those >)) (highs (those <)))
             (if (not (step! (+ (length rows) (* (length lows) (length highs))))) '(unknown)
                 (let ((answer (without-unknowns (sums-of-pairs x lows highs) (those =) step!)))
                   (if (not (eq? 'yes (car answer))) answer
                       (cons 'yes (lambda () (with-values-for x lows highs
                                                              ((cdr answer)))))))))))))
(define (rounded r)
  (let ((d (fold (lambda (t d) (gcd (cdr t) d)) 0 (terms-of (car r)))))
    (if (<= d 1) r (cons (divided d (car r)) (list 'divided d (cdr r))))))
;; Without what says nothing.  Of rows with the same terms only the strongest one stays.
(define (tidy new old)
  (define groups (make-vector 61 '()))  ; so that a row is compared with few others
  (define (place r)
    (floor-remainder (fold (lambda (t n) (+ n (* (+ 7 (* 3 (car t))) (cdr t)))) 0 (terms-of (car r)))
                     61))
  (define (same-terms? a b)             ; their order can be another one
    (let ((ts (terms-of (car a))) (us (terms-of (car b))))
      (and (= (length ts) (length us)) (every? (lambda (t) (member t us)) ts))))
  (define (add! r)
    (let* ((rows (vector-ref groups (place r))) (same (find? (lambda (q) (same-terms? q r)) rows)))
      (define (put! rows) (vector-set! groups (place r) (cons r rows)))
      (cond ((and (null? (terms-of (car r))) (>= (constant-of (car r)) 0)))
            ((not same) (put! rows))
            ((< (constant-of (car r)) (constant-of (car same)))
             (put! (filter (lambda (q) (not (eq? q same))) rows))))))
  (for-each add! old)
  (for-each add! new)
  (append-map (lambda (rows) rows) (vector->list groups)))
(define (sums-of-pairs x lows highs)    ; so that x is gone
  (append-map
   (lambda (low)
     (map (lambda (high)
            (let* ((k (factor x (car low))) (j (- (factor x (car high)))) (d (gcd j k))
                   (j (quotient j d)) (k (quotient k d)))
              (cons (combine j (car low) k (car high)) (list 'added j (cdr low) k (cdr high)))))
          highs))
   lows))
;; The unknown whose departure makes the fewest new rows.  But if it has a factor of 2 or more in a
;; low row and in a high one, their sum forgets that it is a whole number.  So it goes last.
(define (next-unknown rows)
  (define found '())                    ; ((x lows highs largest-factor largest-below-0) ...)
  (define (count! t)
    (let ((c (or (assv (car t) found)
                 (begin (set! found (cons (list (car t) 0 0 1 1) found)) (car found))))
          (k (cdr t)))
      (define (one-more! c) (set-car! c (+ 1 (car c))))
      (define (larger! c) (set-car! c (max (abs k) (car c))))
      (if (> k 0) (begin (one-more! (cdr c)) (larger! (list-tail c 3)))
          (begin (one-more! (cddr c)) (larger! (list-tail c 4))))))
  (define (cost c)
    (let ((n (second c)) (m (third c)))
      (+ (- (* n m) n m)
         (if (or (= n 0) (= m 0) (= 1 (fourth c)) (= 1 (list-ref c 4))) 0 1000000))))
  (for-each (lambda (r) (for-each count! (terms-of (car r)))) rows)
  (car (fold (lambda (c best)
               (if (or (< (cost c) (cost best))
                       (and (= (cost c) (cost best)) (< (car c) (car best)))) c best))
             (car found) (cdr found))))
;; Each of these examples, with whole numbers for x that all rows allow, near 0 if possible.
(define (with-values-for x lows highs examples)
  (define (extended e)
    (define (bound r round)             ; k*x + rest >= 0.  x has no number in e, so it counts as 0
      (round (- (value-in e (car r))) (factor x (car r))))
    (define (largest which l) (and (pair? l) (fold which (car l) (cdr l))))
    (let* ((low (largest max (map (lambda (r) (bound r ceiling-quotient)) lows)))
           (high (largest min (map (lambda (r) (bound r floor-quotient)) highs)))
           (start (cond ((and low (> low 0)) low) ((and high (< high 0)) high) (else 0))))
      (map (lambda (n) (cons (cons x n) e))
           (filter (lambda (n) (and (or (not low) (<= low n)) (or (not high) (<= n high))))
                   (map (lambda (n) (+ start n)) '(0 1 -1 2 -2))))))
  (first-ones (append-map extended (first-ones examples 12)) 12))
(define (ceiling-quotient a b) (- (floor-quotient (- a) b)))
