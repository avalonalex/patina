;; compose100's twin: the same prompt and the same one capture, carried out
;; by an abort, then 20,000 calls of a procedure that answers what an
;; application of k answers. A twin that rebuilt the 100 frames by calls
;; would read the probe's per-op figure as negative: a call costs more than
;; appending a frame.
(import (scheme base) (scheme write))
(define tag (make-continuation-prompt-tag 'p))
(define (deep d) (if (= d 0) (call-with-composable-continuation (lambda (k) (abort-current-continuation tag k)) tag) (+ 1 (deep (- d 1)))))
(define k (call-with-continuation-prompt (lambda () (deep 100)) tag (lambda (k) k)))
(define (k2 v) (+ v 100))
(define (run n acc) (if (= n 0) acc (run (- n 1) (+ acc (k2 1)))))
(display (run 20000 0))
