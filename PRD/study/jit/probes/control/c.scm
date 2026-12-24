(define (p x) (let ((a (car x)) (b (cdr x))) (if (pair? b) (list a b) (let ((c (+ a 1))) (vector a c)))))
(define (q x) (if (car x) (list (list 1 x) (list 2 x) (list 3 x)) (begin (f x) (g x) (h x))))
(define (w n) (let loop ((i 0)) (if (= i n) 'ok (loop (+ i 1)))))
