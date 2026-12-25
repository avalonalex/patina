;;; Arithmetic with whole numbers.  A sum c + k1*o1 + k2*o2 + ... is (sum c (o1 . k1) (o2 . k2)
;;; ...).  c and the ks are integers, no k is 0, no o occurs twice, and the terms are in order.  An
;;; o is an object: a name for some integer that never changes.

(define (constant n) (list 'sum n))
(define (constant-of s) (cadr s))
(define (terms-of s) (cddr s))
(define (sum? o) (and (pair? o) (eq? (car o) 'sum)))
(define (->sum o) (if (sum? o) o (list 'sum 0 (cons o 1))))
(define (sum->object s)                 ; an object again, if the sum is one object and nothing else
  (let ((ts (terms-of s)))
    (if (and (= 0 (constant-of s)) (pair? ts) (null? (cdr ts)) (= 1 (cdar ts))) (caar ts) s)))
(define (coefficient o s)
  (let ((t (assoc o (terms-of s)))) (if t (cdr t) 0)))
(define (combine j a k b)               ; j*a + k*b
  (define (scaled k s)
    (if (= k 0) '() (map (lambda (t) (cons (car t) (* k (cdr t)))) (terms-of s))))
  (define (add ts us)
    (cond ((null? ts) us)
          ((null? us) ts)
          ((equal? (caar ts) (caar us))
           (let ((n (+ (cdar ts) (cdar us))) (rest (add (cdr ts) (cdr us))))
             (if (= n 0) rest (cons (cons (caar ts) n) rest))))
          ((before? (caar ts) (caar us)) (cons (car ts) (add (cdr ts) us)))
          (else (cons (car us) (add ts (cdr us))))))
  (cons 'sum
        (cons (+ (* j (constant-of a)) (* k (constant-of b))) (add (scaled j a) (scaled k b)))))
(define (before? a b)        ; an order of all objects, so that a sum can be written in one way only
  (define (kind x) (cond ((real? x) 0) ((symbol? x) 1) ((pair? x) 3) (else 2)))
  (cond ((not (= (kind a) (kind b))) (< (kind a) (kind b)))
        ((real? a) (< a b))
        ((symbol? a) (string<? (symbol->string a) (symbol->string b)))
        ((pair? a)
         (if (equal? (car a) (car b)) (before? (cdr a) (cdr b)) (before? (car a) (car b))))
        (else (string<? (as-text a) (as-text b)))))
(define (as-text x) (let ((p (open-output-string))) (write x p) (get-output-string p)))
(define huge (expt 10 300))             ; numbers that are squared again and again get long
(define (huge? o)
  (and (sum? o) (any? (lambda (k) (> (abs k) huge)) (cons (constant-of o) (map cdr (terms-of o))))))
(define (plus a b) (combine 1 a 1 b))
(define (difference a b) (combine 1 a -1 b))
(define (negative s) (combine -1 s 0 s))
(define (times a b)                     ; of two sums, multiplied out
  (define (size s) (fold (lambda (t n) (+ n (length (factors-of (car t))))) 0 (terms-of s)))
  (define (one-product t u)             ; of two terms (o . k)
    (list 'sum 0 (cons (cons 'times (fold in-order (factors-of (car t)) (factors-of (car u))))
                       (* (cdr t) (cdr u)))))
  (more-work! (quotient (* (size a) (size b)) 4))       ; what is squared again and again gets long
  (let ((products (append-map (lambda (t) (map (lambda (u) (one-product t u)) (terms-of b)))
                              (terms-of a))))
    (sum->object (fold plus (combine (constant-of a) b (constant-of b) (combine 1 a 0 a))
                       (cons (constant (- (* (constant-of a) (constant-of b)))) products)))))
(define (in-order o os)                 ; so that a product has one form only
  (cond ((null? os) (list o))
        ((before? o (car os)) (cons o os))
        (else (cons (car os) (in-order o (cdr os))))))

;;; Facts are sums that are at least 0.  A proof shows that one more sum is:
;;;   (known s)                 s is one of the facts
;;;   (added (k . proof) ...)   k times each, added up; every k is a positive integer
;;;   (product proof proof)     one times the other
;;;   (square s)                a sum times itself
;;;   (divided d proof)         d divides every coefficient.  The constant is rounded down, which is
;;;                             right because all the rest is a whole number
(define (conclusion proof facts)        ; the sum that a proof is about, or #f if it proves nothing
  (case (car proof)
    ((known) (and (member (cadr proof) facts) (cadr proof)))
    ((added)
     (fold (lambda (step total)
             (let ((s (conclusion (cdr step) facts)))
               (and total s (integer? (car step)) (> (car step) 0) (combine 1 total (car step) s))))
           (constant 0) (cdr proof)))
    ((product)
     (let ((a (conclusion (cadr proof) facts)) (b (conclusion (list-ref proof 2) facts)))
       (and a b (->sum (times a b)))))
    ((square) (->sum (times (cadr proof) (cadr proof))))
    ((divided)
     (let ((d (cadr proof)) (s (conclusion (list-ref proof 2) facts)))
       (and s (> d 0) (every? (lambda (t) (= 0 (modulo (cdr t) d))) (terms-of s))
            (cons 'sum (cons (floor-quotient (constant-of s) d)
                         (map (lambda (t) (cons (car t) (quotient (cdr t) d))) (terms-of s)))))))
    (else #f)))
(define (absurd? s)                     ; a number below 0 that is said to be at least 0
  (and s (null? (terms-of s)) (< (constant-of s) 0)))

;;; Can all facts be true at once?  The answer is (no . proof), with a proof of something absurd;
;;; (yes . examples), where examples is a procedure that looks for some, each ((object . integer)
;;; ...); or (unknown).  The method is Fourier's, printed in 1827: choose an unknown, add every fact
;;; that bounds it from below to every fact that bounds it from above, and go on without it.  A row
;;; is a pair (sum . proof).
(define row-limit 600)
(define (solve facts)
  (let* ((rows (map (lambda (s) (cons s (list 'known s))) facts)) (answer (solve-numbered rows))
         (more (if (eq? (car answer) 'no) '() (products facts))))
    (if (null? more) answer
        (begin (more-work! (length more)) (solve-numbered (append rows more))))))
;; The method only asks whether two unknowns are the same.  So it gets a number for each of them,
;; which is faster to compare.  Their order stays what it is.
(define (solve-numbered rows)
  (define os
    (fold (lambda (r os)
            (fold (lambda (t os) (if (member (car t) os) os (in-order (car t) os)))
                  os (terms-of (car r))))
          '() rows))
  (define (number-of o)
    (let loop ((n 0) (os os)) (if (equal? o (car os)) n (loop (+ n 1) (cdr os)))))
  (define (numbered r)
    (let ((ts (map (lambda (t) (cons (number-of (car t)) (cdr t))) (terms-of (car r)))))
      (cons (cons 'sum (cons (constant-of (car r)) ts)) (cdr r))))
  (define (named example) (map (lambda (b) (cons (list-ref os (car b)) (cdr b))) example))
  (let ((answer (solve-rows (map numbered rows) '())))
    (if (not (eq? (car answer) 'yes)) answer
        (cons 'yes (lambda () (map named ((cdr answer))))))))
;; To the method a product of unknowns is one more unknown.  What it has to do with its factors is
;; said by products of facts, one about each factor, and by squares.
(define product-limit 200)
(define (products facts)
  (define (about o)
    (map (lambda (s) (cons s (list 'known s)))
         (filter (lambda (s) (not (= 0 (coefficient o s)))) facts)))
  (define (product p q) (cons (->sum (times (car p) (car q))) (list 'product (cdr p) (cdr q))))
  (define (square o) (cons (->sum (times (->sum o) (->sum o))) (list 'square (->sum o))))
  (define (choices os)                  ; of a fact about each of them, multiplied
    (if (null? (cdr os)) (about (car os))
        (let ((others (choices (cdr os))))
          (if (> (length others) product-limit) '()
              (append-map (lambda (p) (map (lambda (q) (product p q)) others)) (about (car os)))))))
  (define (add o rows)
    (cond ((or (not (and (pair? o) (eq? (car o) 'times))) (> (length rows) product-limit)) rows)
          ((equal? (cadr o) (list-ref o 2))
           (cons (square (cadr o)) (append (choices (cdr o)) rows)))
          (else (append (choices (cdr o)) rows))))
  (let loop ((os (append-map (lambda (s) (map car (terms-of s))) facts)) (seen '()) (rows '()))
    (cond ((null? os) rows) ((member (car os) seen) (loop (cdr os) seen rows))
          (else (loop (cdr os) (cons (car os) seen) (add (car os) rows))))))
;; To the method a product can be anything, so an example of it may be none.  This one is the
;; example with what the factors say, or #f if then something is not true.
(define (factors-of o) (if (and (pair? o) (eq? (car o) 'times)) (cdr o) (list o)))
(define (value-in e o)                  ; in an example: ((object . integer) ...); or #f
  (let ((ns (map (lambda (o) (let ((b (assoc o e))) (and b (cdr b)))) (factors-of o))))
    (if (memq #f ns) (let ((b (assoc o e))) (and b (cdr b))) (apply * ns))))
(define (true-in? e s otherwise)        ; otherwise: for a sum in which something has no number
  (let loop ((ts (terms-of s)) (n (constant-of s)))
    (if (null? ts) (>= n 0)
        (let ((v (value-in e (caar ts))))
          (if v (loop (cdr ts) (+ n (* v (cdar ts))))
              (if (eq? otherwise 'zero) (loop (cdr ts) n) otherwise))))))
(define (with-products e facts)
  (and (every? (lambda (b) (every? (lambda (o) (assoc o e)) (factors-of (car b)))) e)
       (every? (lambda (s) (true-in? e s 'zero)) facts)
       (map (lambda (b) (cons (car b) (value-in e (car b)))) e)))
;; Or one in small numbers.  The unknowns get theirs one after the other, and a fact is looked at as
;; soon as all of its unknowns have one.
(define (small-example facts)
  (define os (append-map (lambda (s) (map car (terms-of s))) facts))
  (define steps 1000)
  (define (next os e)
    (set! steps (- steps 1))
    (cond ((null? os) e) ((< steps 0) #f) ((assoc (car os) e) (next (cdr os) e))
          (else (any? (lambda (n)
                        (let ((e (cons (cons (car os) n) e)))
                          (and (every? (lambda (s) (true-in? e s #t)) facts) (next (cdr os) e))))
                      '(0 1 2 3 4 -1 -2)))))
  (and (any? (lambda (o) (pair? (cdr (factors-of o)))) os) (next (append-map factors-of os) '())))
(define (solve-rows new old)            ; old: the rows that have gone through this before
  (more-work! (quotient (+ (length new) (length old)) 5))
  (let* ((rows (tidy (map rounded new) old)) (wrong (find? (lambda (r) (absurd? (car r))) rows)))
    (cond (wrong (cons 'no (cdr wrong)))
          ((null? rows) (cons 'yes (lambda () '(()))))
          ((> (length rows) row-limit) '(unknown))
          (else
           (let* ((o (cheapest rows)) (parts (parts-for o rows))
                  (new (sums-of-pairs o (second parts) (third parts)))
                  (answer (if new (solve-rows new (first parts)) '(unknown))))
             (if (eq? (car answer) 'yes)
                 (cons 'yes (lambda () (with-value-for o parts ((cdr answer))))) answer))))))
(define (rounded r)
  (let ((d (fold (lambda (t d) (gcd (cdr t) d)) 0 (terms-of (car r)))))
    (if (<= d 1) r
        (let ((proof (list 'divided d (cdr r)))) (cons (divide-sum (car r) d) proof)))))
(define (divide-sum s d)
  (cons 'sum (cons (floor-quotient (constant-of s) d)
                   (map (lambda (t) (cons (car t) (quotient (cdr t) d))) (terms-of s)))))
(define (tidy new old)    ; without what says nothing, and of rows with the same terms the strongest
  (define groups (make-vector 61 '()))  ; so that a row is compared with few others
  (define (group-of r)
    (fold (lambda (t n) (modulo (+ (* 7 n) (* 3 (car t)) (cdr t)) 61)) 0 (terms-of (car r))))
  (define (add! r new?)
    (let* ((g (group-of r)) (rows (vector-ref groups g)) (terms (terms-of (car r)))
           (same (and new? (find? (lambda (q) (equal? (terms-of (car q)) terms)) rows))))
      (cond ((not same) (vector-set! groups g (cons r rows)))
            ((> (constant-of (car same)) (constant-of (car r)))
             (vector-set! groups g (cons r (filter (lambda (q) (not (eq? q same))) rows)))))))
  (for-each (lambda (r) (add! r #f)) old)
  (for-each (lambda (r)
              (if (not (and (null? (terms-of (car r))) (>= (constant-of (car r)) 0))) (add! r #t)))
            new)
  (append-map (lambda (rows) rows) (vector->list groups)))
(define (parts-for o rows)      ; the rows without o, and those that bound it from below, from above
  (let loop ((rows rows) (none '()) (lows '()) (highs '()))
    (if (null? rows) (list none (reverse lows) (reverse highs))
        (let ((r (car rows)) (k (coefficient o (caar rows))))
          (cond ((= k 0) (loop (cdr rows) (cons r none) lows highs))
                ((> k 0) (loop (cdr rows) none (cons r lows) highs))
                (else (loop (cdr rows) none lows (cons r highs))))))))
(define pair-limit 4000)
(define (sums-of-pairs o lows highs)    ; none of them has o; #f if there are too many
  (define (pair low high)
    (let* ((k (coefficient o (car low))) (j (- (coefficient o (car high))))
           (d (gcd j k)) (j (quotient j d)) (k (quotient k d)))
      (cons (combine j (car low) k (car high))
            (list 'added (cons j (cdr low)) (cons k (cdr high))))))
  ;; two rows that say together what o is, as a sum: then these two are enough for all others
  (define (exact)
    (any? (lambda (low)
            (let ((high (and (= 1 (coefficient o (car low)))
                             (find? (lambda (high) (opposite-sums? (car low) (car high))) highs))))
              (and high (cons low high))))
          lows))
  (let ((e (exact)))
    (cond (e (append (map (lambda (low) (pair low (cdr e))) lows)
                     (map (lambda (high) (pair (car e) high)) highs)))
          ((> (* (length lows) (length highs)) pair-limit) #f)
          (else (append-map (lambda (low) (map (lambda (high) (pair low high)) highs)) lows)))))
(define (opposite-sums? a b)
  (and (= 0 (+ (constant-of a) (constant-of b)))
       (let loop ((ts (terms-of a)) (us (terms-of b)))
         (if (or (null? ts) (null? us)) (and (null? ts) (null? us))
             (and (= 0 (+ (cdar ts) (cdar us))) (equal? (caar ts) (caar us))
                  (loop (cdr ts) (cdr us)))))))
;; The unknown that goes next: the one whose departure makes the fewest new rows.  But if it occurs
;; two times or more in a low row and in a high one, their sum forgets that it is a whole number.
;; So all others go before it.
(define (cheapest rows)
  (define terms (append-map (lambda (r) (terms-of (car r))) rows))
  (define counted                ; of each unknown: its lows and highs, and the largest k of each
    (make-vector (+ 1 (fold (lambda (t n) (max (car t) n)) 0 terms)) '(0 0 1 1)))
  (define (count! t)
    (let ((c (vector-ref counted (car t))) (k (cdr t)))
      (vector-set! counted (car t)
                   (if (> k 0)
                       (list (+ (first c) 1) (second c) (max k (third c)) (fourth c))
                       (list (first c) (+ (second c) 1) (third c) (max (- k) (fourth c)))))))
  (define (cost c)
    (let ((n (first c)) (m (second c)))
      (+ (- (* n m) n m) (if (or (= n 0) (= m 0) (= 1 (third c)) (= 1 (fourth c))) 0 1000000))))
  (for-each count! terms)
  (let loop ((o 0) (best #f) (low #f))
    (if (= o (vector-length counted)) best
        (let ((c (vector-ref counted o)))
          (if (and (< 0 (+ (first c) (second c))) (or (not best) (< (cost c) low)))
              (loop (+ o 1) o (cost c))
              (loop (+ o 1) best low))))))
(define example-limit 12)
;; each example, with integers for o near 0 that all rows allow
(define (with-value-for o parts examples)
  (define (extend example)
    (define (limit r round)             ; k*o + rest >= 0
      (let ((k (coefficient o (car r)))) (round (- (value-of (without-term o (car r)) example)) k)))
    (let* ((low (fold (lambda (r m) (let ((n (limit r ceiling-quotient))) (if m (max m n) n))) #f
                      (second parts)))
           (high (fold (lambda (r m) (let ((n (limit r floor-quotient))) (if m (min m n) n))) #f
                       (third parts)))
           (start (cond ((and low (> low 0)) low) ((and high (< high 0)) high) (else 0))))
      (map (lambda (n) (cons (cons o n) example))
           (filter (lambda (n) (and (or (not low) (<= low n)) (or (not high) (<= n high))))
                   (list start (+ start 1) (- start 1) (+ start 2) (- start 2))))))
  (let loop ((examples examples) (out '()))
    (cond ((or (null? examples) (>= (length out) example-limit)) out)
          (else (loop (cdr examples) (append out (extend (car examples))))))))
(define (ceiling-quotient a b) (- (floor-quotient (- a) b)))
(define (without-term o s)
  (cons 'sum (cons (constant-of s) (filter (lambda (t) (not (equal? o (car t)))) (terms-of s)))))
(define (value-of s example)            ; an unknown that no row has left may be anything: 0
  (fold (lambda (t n) (+ n (* (cdr t) (let ((b (assoc (car t) example))) (if b (cdr b) 0)))))
        (constant-of s) (terms-of s)))
