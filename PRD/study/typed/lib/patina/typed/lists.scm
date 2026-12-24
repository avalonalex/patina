;;; Small things that R7RS leaves out.
(define (filter keep? l)
  (cond ((null? l) '()) ((keep? (car l)) (cons (car l) (filter keep? (cdr l)))) (else (filter keep? (cdr l)))))
(define (fold f seed l . more)          ; (f x seed), or (f x y seed) for two lists, and so on
  (if (null? more)
      (let loop ((l l) (seed seed)) (if (null? l) seed (loop (cdr l) (f (car l) seed))))
      (let loop ((ls (cons l more)) (seed seed))
        (if (null? (car ls)) seed (loop (map cdr ls) (apply f (append (map car ls) (list seed))))))))
(define (any? p l) (and (pair? l) (or (p (car l)) (any? p (cdr l)))))
(define (every? p l) (or (null? l) (and (p (car l)) (every? p (cdr l)))))
(define (find? p l) (and (pair? l) (if (p (car l)) (car l) (find? p (cdr l)))))
(define (find-tail p l) (cond ((null? l) '()) ((p (car l)) l) (else (find-tail p (cdr l)))))
(define (append-map f . ls) (apply append (apply map f ls)))
