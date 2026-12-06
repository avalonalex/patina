;; 20,000 aborts to a prompt 100 frames down: the frames between are cut
;; each time. Each abort carries out the continuation of those frames,
;; captured by call-with-composable-continuation, the same work the earlier
;; spelling's abort did when it handed its handler a continuation (#1029).
(import (scheme base) (scheme write))
(define tag (make-continuation-prompt-tag 'p))
(define (deep d) (if (= d 0) (call-with-composable-continuation (lambda (k) (abort-current-continuation tag 1 k)) tag) (+ 1 (deep (- d 1)))))
(define (run n acc) (if (= n 0) acc (run (- n 1) (+ acc (call-with-continuation-prompt (lambda () (deep 100)) tag (lambda (v k) v))))))
(display (run 20000 0))
