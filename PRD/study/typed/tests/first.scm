(import (scheme base) (scheme write) (patina typed))
(typed
  (: f (-> Integer Integer))
  (define (f x) (+ x 1))
  (: g (-> (U Integer String) Integer))
  (define (g x) (if (string? x) (string-length x) x)))
(display (list (f 1) (g "abc"))) (newline)
(display (check-forms '((: h (-> (U Integer String) Integer)) (define (h x) (if (string? x) x (string-length x)))))) (newline)
