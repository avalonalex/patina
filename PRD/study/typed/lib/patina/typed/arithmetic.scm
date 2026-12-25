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
  (define (kind x) (cond ((number? x) 0) ((symbol? x) 1) ((pair? x) 3) (else 2)))
  (cond ((not (= (kind a) (kind b))) (< (kind a) (kind b)))
        ((number? a) (< a b))
        ((symbol? a) (string<? (symbol->string a) (symbol->string b)))
        ((pair? a)
         (if (equal? (car a) (car b)) (before? (cdr a) (cdr b)) (before? (car a) (car b))))
        (else (string<? (as-text a) (as-text b)))))
(define (as-text x) (let ((p (open-output-string))) (write x p) (get-output-string p)))
(define (plus a b) (combine 1 a 1 b))
(define (difference a b) (combine 1 a -1 b))
(define (negative s) (combine -1 s 0 s))

;;; Facts are sums that are at least 0.  A proof shows that one more sum is:
;;;   (known s)                 s is one of the facts
;;;   (added (k . proof) ...)   k times each, added up; every k is a positive integer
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
(define (solve facts) (solve-rows (map (lambda (s) (cons s (list 'known s))) facts) '()))
(define (solve-rows new old)            ; old: the rows that have gone through this before
  (let* ((rows (tidy (map rounded new) old)) (wrong (find? (lambda (r) (absurd? (car r))) rows)))
    (cond (wrong (cons 'no (cdr wrong)))
          ((null? rows) (cons 'yes (lambda () '(()))))
          ((> (length rows) row-limit) '(unknown))
          (else
           (let* ((o (cheapest rows)) (parts (parts-for o rows))
                  (answer (solve-rows (sums-of-pairs o (second parts) (third parts))
                                      (first parts))))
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
  (let loop ((rows new) (out old))
    (cond ((null? rows) out)
          ((and (null? (terms-of (caar rows))) (>= (constant-of (caar rows)) 0))
           (loop (cdr rows) out))
          (else
           (let* ((r (car rows))
                  (old (find? (lambda (q) (equal? (terms-of (car q)) (terms-of (car r)))) out)))
             (cond ((not old) (loop (cdr rows) (cons r out)))
                   ((<= (constant-of (car old)) (constant-of (car r))) (loop (cdr rows) out))
                   (else (loop (cdr rows)
                               (cons r (filter (lambda (q) (not (eq? q old))) out))))))))))
(define (parts-for o rows)      ; the rows without o, and those that bound it from below, from above
  (let loop ((rows rows) (none '()) (lows '()) (highs '()))
    (if (null? rows) (list none (reverse lows) (reverse highs))
        (let ((r (car rows)) (k (coefficient o (caar rows))))
          (cond ((= k 0) (loop (cdr rows) (cons r none) lows highs))
                ((> k 0) (loop (cdr rows) none (cons r lows) highs))
                (else (loop (cdr rows) none lows (cons r highs))))))))
(define (sums-of-pairs o lows highs)    ; none of them has o
  (append-map
   (lambda (low)
     (map (lambda (high)
            (let* ((k (coefficient o (car low))) (j (- (coefficient o (car high))))
                   (d (gcd j k)) (j (quotient j d)) (k (quotient k d)))
              (cons (combine j (car low) k (car high))
                    (list 'added (cons j (cdr low)) (cons k (cdr high))))))
          highs))
   lows))
(define (cheapest rows)                 ; the unknown whose departure makes the fewest new rows
  (define (counted o k cs)              ; cs: ((unknown lows highs) ...)
    (cond ((null? cs) (list (if (> k 0) (list o 1 0) (list o 0 1))))
          ((equal? o (caar cs))
           (let ((n (second (car cs))) (m (third (car cs))))
             (cons (if (> k 0) (list o (+ n 1) m) (list o n (+ m 1))) (cdr cs))))
          (else (cons (car cs) (counted o k (cdr cs))))))
  (define (cost c) (let ((n (second c)) (m (third c))) (- (* n m) n m)))
  (let loop ((cs (fold (lambda (r cs)
                         (fold (lambda (t cs) (counted (car t) (cdr t) cs)) cs (terms-of (car r))))
                       '() rows))
             (best #f) (low #f))
    (cond ((null? cs) best)
          ((or (not best) (< (cost (car cs)) low)) (loop (cdr cs) (caar cs) (cost (car cs))))
          (else (loop (cdr cs) best low)))))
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
