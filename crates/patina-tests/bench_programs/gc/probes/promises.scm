;; Promises in bulk (#1043, the probe #1021 asked for): batches of promises
;; made by `delay` and `make-promise`, each forced and dropped, and a
;; `delay-force` chain forced iteratively (SRFI 45, R7RS 4.2.5). Since 4g.3 a
;; promise is a heap object over a shared box (`Promise`, `PromiseBox`), so
;; this is what that layout costs per promise.
(import (scheme base) (scheme lazy) (scheme write))
(define (chain n)
  (let loop ((i n))
    (if (= i 0) (delay 0) (delay-force (loop (- i 1))))))
(define (batch n)
  (let make ((i 0) (acc '()))
    (if (= i n)
        (let sum ((ps acc) (s 0))
          (if (null? ps) s (sum (cdr ps) (+ s (force (car ps))))))
        (make (+ i 1)
              (cons (if (even? i) (delay (+ i 1)) (make-promise i)) acc)))))
(let loop ((r 0) (acc 0))
  (if (< r 10)
      (loop (+ r 1) (+ acc (batch 50000) (force (chain 50000))))
      (begin (display acc) (newline))))
