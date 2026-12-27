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
(define (true-in? e s)                  ; e: ((unknown . number) ...).  What has none is 0
  (<= 0 (value-in e s)))
(define (value-in e s)
  (fold (lambda (t n) (let ((b (assoc (car t) e))) (if b (+ n (* (cdr t) (cdr b))) n)))
        (constant-of s) (terms-of s)))

;;; Facts are sums that are at least 0.  A proof shows that one more sum is:
;;;   (known s)            s is one of the facts
;;;   (added j p k q)      j times what p shows and k times what q shows; j and k are more than 0
;;;   (divided d p)        d divides all factors.  The constant is rounded down: all the rest is a
;;;                        whole number, so the sum is still at least 0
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
  (define unknowns
    (list->vector (fold (lambda (s xs)
                          (fold (lambda (t xs) (if (member (car t) xs) xs (append xs (list (car t)))))
                                xs (terms-of s)))
                        '() facts)))
  (define (number-of x)
    (let next ((n 0)) (if (equal? x (vector-ref unknowns n)) n (next (+ n 1)))))
  ;; here an unknown is its number, and a row is (sum . proof)
  (define (row s)
    (cons (cons (constant-of s)
                (map (lambda (t) (cons (number-of (car t)) (cdr t))) (terms-of s)))
          (list 'known s)))
  (define (named e) (map (lambda (b) (cons (vector-ref unknowns (car b)) (cdr b))) e))
  (define (step! n)                     ; are these still to be made?
    (let ((all (+ steps-taken n))) (and (<= all limit) (begin (set! steps-taken all) #t))))
  (set! steps-taken 0)
  (let ((answer (without-unknowns (map row facts) '() step!)))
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
