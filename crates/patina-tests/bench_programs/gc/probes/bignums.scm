;; Numbers past a fixnum (#1056, 5d.4): a factorial, whose operands grow to
;; 2,568 digits, Fibonacci numbers, all small bignums, the digits of pi by
;; Gibbons' spigot, and a harmonic sum, whose terms are ratnums.
(import (scheme base) (scheme write))
(define (fact n acc) (if (= n 0) acc (fact (- n 1) (* n acc))))
(define (fib n a b) (if (= n 0) a (fib (- n 1) b (+ a b))))
(define (repeat n thunk last) (if (= n 0) last (repeat (- n 1) thunk (thunk))))
(define (pi-digits count)
  (let loop ((q 1) (r 0) (t 1) (k 1) (n 3) (l 3) (left count) (digits '()))
    (cond
      ((= left 0) (reverse digits))
      ((< (- (+ (* 4 q) r) t) (* n t))
       (let ((nr (* 10 (- r (* n t)))))
         (loop (* q 10) nr t k
               (- (quotient (* 10 (+ (* 3 q) r)) t) (* 10 n))
               l (- left 1) (cons n digits))))
      (else
       (let ((nr (* (+ (* 2 q) r) l)))
         (loop (* q k) nr (* t l) (+ k 1)
               (quotient (+ (* q (+ (* 7 k) 2)) (* r l)) (* t l))
               (+ l 2) left digits))))))
(define (harmonic n acc) (if (= n 0) acc (harmonic (- n 1) (+ acc (/ 1 n)))))
(display (modulo (repeat 60 (lambda () (fact 1000 1)) 0) 1000003)) (newline)
(display (modulo (repeat 400 (lambda () (fib 1000 0 1)) 0) 1000003)) (newline)
(display (apply + (pi-digits 600))) (newline)
(display (modulo (numerator (repeat 40 (lambda () (harmonic 400 0)) 0)) 1000003)) (newline)
