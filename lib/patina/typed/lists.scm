;;; Small things that R7RS leaves out.
(define (first l) (car l))
(define (second l) (cadr l))
(define (third l) (list-ref l 2))
(define (fourth l) (list-ref l 3))
(define (filter keep? l)
  (cond ((null? l) '())
        ((keep? (car l)) (cons (car l) (filter keep? (cdr l))))
        (else (filter keep? (cdr l)))))
(define (fold f seed l) (if (null? l) seed (fold f (f (car l) seed) (cdr l))))
(define (any? p l)                      ; what p gives for the first that it does not refuse, or #f
  (and (pair? l) (or (p (car l)) (any? p (cdr l)))))
(define (every? p l) (or (null? l) (and (p (car l)) (every? p (cdr l)))))
(define (map-in-order f l)              ; `map` may begin anywhere, which matters if f counts steps
  (if (null? l) '() (let ((x (f (car l)))) (cons x (map-in-order f (cdr l))))))
(define (append-map f l) (apply append (map-in-order f l)))
(define (first-ones l n)
  (if (or (= n 0) (null? l)) '() (cons (car l) (first-ones (cdr l) (- n 1)))))
