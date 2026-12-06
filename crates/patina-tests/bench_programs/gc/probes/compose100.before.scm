;; What a binary before #1029's handler protocol runs for compose100: there a
;; prompt's handler receives the abort's values and a continuation. A side
;; whose binary lacks the feature features/prompt-handler-values.scm checks
;; runs this text (gbs.json and targets.json, "before").
;; One delimited continuation of 100 frames, taken once by an abort, then
;; applied 20,000 times: each application appends its 100 frames to the
;; live stack and returns through them (append_delimited; 4e.4, 4e.5).
(import (scheme base) (scheme write))
(define tag (make-continuation-prompt-tag 'p))
(define (deep d) (if (= d 0) (abort-current-continuation tag 1) (+ 1 (deep (- d 1)))))
(define k (call-with-continuation-prompt (lambda () (deep 100)) tag (lambda (v k) k)))
(define (run n acc) (if (= n 0) acc (run (- n 1) (+ acc (k 1)))))
(display (run 20000 0))
