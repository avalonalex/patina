;;; What may be true in every round of a loop?  These are the guesses, about whole numbers and about
;;; the lengths of lists: that a variable never falls below, or rises above, what it starts with;
;;; that it stays inside of a vector that is read with an index in the loop; the comparisons that
;;; stand in the text; that the sum or the difference of two variables never falls or never rises;
;;; and that one of two is never larger than the other.  And that a test which the program defines, and
;;; which its types ask for, says yes to a variable, as for a list that stays sorted.  A guess is a
;;; fact, and a wrong one does no harm: it is crossed out, see texts.scm, and `of-a-part?`.
(define guess-limit 60)
(define test-limit 20)
(define (guesses t c xs ids types places sc)    ; places: ((id . object) ...), where it starts
  (define typed (filter (lambda (l) (not (text? (third l)))) (map list xs ids types)))
  (define inside
    (fold (lambda (l sc)
            (and sc (assume (list 'is (second l) (third l))
                            (with-name (first l) (list 'object (second l)) sc))))
          (with-names (scope-names (text-scope t)) sc) typed))
  ;; A wrong guess does no harm if one can see that it is wrong.  In a later round there can be no
  ;; (cdr m) any more, and then nothing about it is wrong, but to know something of it means to know
  ;; that m is a pair.  So there is no guess about a part of a variable.
  (define (of-a-part? o)
    (let ((o (if (size? o) (second o) o)))
      (and (pair? o) (let next ((o o)) (if (pair? o) (next (second o)) (and (memv o ids) #t))))))
  (define (term e)                      ; as a sum, or #f if that cannot stand in a type
    (let ((s (reading-types (lambda () (->sum (term-in e 'int (scope-names inside) inside)))
                            (lambda more #f))))
      (and s (not (any? of-a-part? (filter (lambda (o) (not (tagged? o 'times))) (unknowns-in s)))) s)))
  (define calls (if inside (append-map calls-in (cdr c)) '()))
  (define (terms-for f) (filter (lambda (x) x) (map f calls)))
  (define sizes
    (terms-for (lambda (e)
                 (let ((size (and (list? e) (< 2 (length e)) (assq (car e) sizes-of-what-is-read))))
                   (and size (term (list (cdr size) (second e))))))))
  (define compared                      ; b - a
    (terms-for (lambda (e)
                 (and (memq (car e) '(< <= = > >=)) (list? e) (= 3 (length e))
                      (let ((a (term (second e))) (b (term (third e)))) (and a b (combine 1 b -1 a)))))))
  (define numbers                       ; ((sum now . sum at the start) ...)
    (append-map (lambda (l)
                  (define place (cdr (assv (second l) places)))
                  (cond ((none? (third l)) '())
                        ((fits? (third l) 'int) (list (cons (just (second l)) (->sum place))))
                        ((fits? (third l) any-list)
                         (list (cons (just (list 'length (second l)))
                                     (if (fits? (type-of place sc) 'null) (fixed 0)
                                         (just (list 'length place))))))
                        (else '())))
                typed))
  (define (above a b k) (combine 1 (combine 1 a -1 b) 1 (fixed k)))     ; a + k >= b
  (define (between-two n m)
    (let ((a (car n)) (b (car m)) (more (combine 1 (cdr n) 1 (cdr m))) (less (combine 1 (cdr n) -1 (cdr m))))
      (let ((sum (combine 1 a 1 b)) (rest (combine 1 a -1 b)))
        (list (above sum more 0) (above more sum 0) (above rest less 0) (above less rest 0)
              (above a b 0) (above b a 0)))))
  (define all
    (append
     (append-map (lambda (n) (list (car n) (above (car n) (cdr n) 0) (above (cdr n) (car n) 0))) numbers)
     (append-map (lambda (n) (append-map (lambda (s) (list (above s (car n) 0) (above s (car n) -1))) sizes))
                 numbers)
     (append-map (lambda (d) (list d (above d (fixed 0) 1) (above (fixed 0) d 0) (above (fixed 0) d 1)))
                 compared)
     (let next ((ns numbers))
       (if (null? ns) '()
           (append (append-map (lambda (m) (between-two (car ns) m)) (cdr ns)) (next (cdr ns)))))))
  (define (new s l) (if (or (null? (terms-of s)) (member s l)) l (cons s l)))
  (let ((ss (reverse (fold new '() all))))
    (append (let ((l (append-map (lambda (l) (map (lambda (test) (yes-to test (second l))) (tests-for (third l))))
                                 typed)))
              (first-ones l (min test-limit (length l))))
            (map (lambda (s) (list 'ge s)) (first-ones ss (min guess-limit (length ss)))))))
;; What is guessed about one variable can be true of the value, too.
(define (guesses-about-result id ids facts)
  (fold (lambda (f l)
          (fold (lambda (x l)
                  (let ((g (with-objects (list (cons x id)) f)))
                    (if (or (not (memv x (if (eq? 'ge (car f)) (map car (terms-of (second f))) (cddr (second f)))))
                            (member g l))
                        l
                        (cons g l))))
                l ids))
        '() facts))
(define sizes-of-what-is-read
  '((vector-ref . vector-length) (vector-set! . vector-length) (string-ref . string-length)
    (string-set! . string-length) (bytevector-u8-ref . bytevector-length)
    (bytevector-u8-set! . bytevector-length)))
(define (calls-in e)                    ; all forms in e that are no data
  (let ((more (append-map calls-in (code-parts e)))) (if (and (pair? e) (list? e)) (cons e more) more)))
(define (handed-on? x t c)              ; does each call of itself hand x on as it is?
  (define (place l) (let next ((l l) (i 1)) (if (eq? x (car l)) i (next (cdr l) (+ i 1)))))
  (and (text-name t) (list? (car c))
       (let ((i (place (car c))))
         (every? (lambda (e)
                   (not (and (eq? (text-name t) (car e)) (< i (length e)) (not (eq? x (list-ref e i))))))
                 (append-map calls-in (cdr c))))))
