;; reenter1000's twin: the same capture 10 frames above the same 1,000
;; frames, then the same counter loop at the bottom with no re-entry.
(import (scheme base) (scheme write))
(define k #f)
(define count 0)
(define (dive d) (if (= d 0) (call/cc (lambda (c) (set! k c) 0)) (+ 0 (dive (- d 1)))))
(define (bottom)
  (dive 10)
  (let again ()
    (set! count (+ count 1))
    (if (< count 20000) (again) count)))
(define (deep d) (if (= d 0) (bottom) (+ 0 (deep (- d 1)))))
(display (deep 1000))
