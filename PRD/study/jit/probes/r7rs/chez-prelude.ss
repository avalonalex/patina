;; The R7RS names the benchmark programs use that Chez Scheme lacks at top level.
(define (current-jiffy) (let ((t (current-time 'time-monotonic))) (+ (* 1000000000 (time-second t)) (time-nanosecond t))))
(define (jiffies-per-second) 1000000000)
(define (current-second) (let ((t (current-time 'time-utc))) (+ (time-second t) (/ (time-nanosecond t) 1e9))))
(define (exact-integer? x) (and (integer? x) (exact? x)))
(define (square x) (* x x))
(define-syntax when1 (syntax-rules () ((_ a b ...) (if a (begin b ...)))))
