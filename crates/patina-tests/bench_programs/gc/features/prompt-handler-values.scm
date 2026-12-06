;; Prints yes when a prompt's handler receives the abort's values alone, as
;; since #1029 (Racket's and SRFI 226's protocol), and no when it also gets
;; a continuation, as before. The runners run it once per side to choose a
;; workload's "before" program (gbs.json, targets.json).
(import (scheme base) (scheme write))
(define t (make-continuation-prompt-tag 'p))
(display (call-with-continuation-prompt
          (lambda () (abort-current-continuation t 'v))
          t
          (lambda args (if (= (length args) 1) 'yes 'no))))
(newline)
