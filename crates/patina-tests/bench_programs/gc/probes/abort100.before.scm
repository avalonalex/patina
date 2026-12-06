;; What a binary before #1029's handler protocol runs for abort100: there a
;; prompt's handler receives the abort's values and a continuation. A side
;; whose binary lacks the feature features/prompt-handler-values.scm checks
;; runs this text (gbs.json and targets.json, "before").
;; 20,000 aborts to a prompt 100 frames down: the frames between are cut
;; each time.
(import (scheme base) (scheme write))
(define tag (make-continuation-prompt-tag 'p))
(define (deep d) (if (= d 0) (abort-current-continuation tag 1) (+ 1 (deep (- d 1)))))
(define (run n acc) (if (= n 0) acc (run (- n 1) (+ acc (call-with-continuation-prompt (lambda () (deep 100)) tag (lambda (v k) v))))))
(display (run 20000 0))
