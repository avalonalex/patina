;; One call/cc capture 10 frames above a 1,000-frame non-tail stack,
;; re-entered 19,999 times: each re-entry reinstates the ~1,010 frames and
;; returns through the 10 above the bottom before the next (4e.5; decision
;; 18's reinstatement at depth, D8 on #782).
(import (scheme base) (scheme write))
(define k #f)
(define count 0)
(define (dive d) (if (= d 0) (call/cc (lambda (c) (set! k c) 0)) (+ 0 (dive (- d 1)))))
(define (bottom)
  (dive 10)
  (set! count (+ count 1))
  (if (< count 20000) (k 0) count))
(define (deep d) (if (= d 0) (bottom) (+ 0 (deep (- d 1)))))
(display (deep 1000))
