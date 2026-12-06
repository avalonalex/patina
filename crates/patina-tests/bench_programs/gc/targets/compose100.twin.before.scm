;; What a binary before #1029's handler protocol runs for compose100's twin:
;; there a prompt's handler receives the abort's values and a continuation,
;; which this twin's one capture comes from. A side whose binary lacks the
;; feature features/prompt-handler-values.scm checks runs this text
;; (targets.json, "before").
;; compose100's twin: the same prompt and the same one abort, then 20,000
;; calls of a procedure that answers what an application of k answers. A
;; twin that rebuilt the 100 frames by calls would read the probe's per-op
;; figure as negative: a call costs more than appending a frame.
(import (scheme base) (scheme write))
(define tag (make-continuation-prompt-tag 'p))
(define (deep d) (if (= d 0) (abort-current-continuation tag 1) (+ 1 (deep (- d 1)))))
(define k (call-with-continuation-prompt (lambda () (deep 100)) tag (lambda (v k) k)))
(define (k2 v) (+ v 100))
(define (run n acc) (if (= n 0) acc (run (- n 1) (+ acc (k2 1)))))
(display (run 20000 0))
