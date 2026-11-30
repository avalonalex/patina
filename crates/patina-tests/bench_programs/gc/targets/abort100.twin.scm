;; abort100's twin: the same prompt around the same 100 frames, which
;; return through them instead of aborting. Its per-op figure is "an abort
;; and a delimited capture, less 100 returns", so the report shows this
;; twin's own ratio beside the probe's (ruling 5 on #782).
(import (scheme base) (scheme write))
(define tag (make-continuation-prompt-tag 'p))
(define (deep d) (if (= d 0) 1 (+ 1 (deep (- d 1)))))
(define (run n acc) (if (= n 0) acc (run (- n 1) (+ acc (call-with-continuation-prompt (lambda () (deep 100)) tag (lambda (v k) v))))))
(display (run 20000 0))
