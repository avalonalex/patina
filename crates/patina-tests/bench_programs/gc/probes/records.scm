; Records and multiple values, in the collector's blocks since GC stage 5d.5
; (#1056): a tree of records kept across every collection, rebuilt node by
; node, its fields read and written; and values made and taken apart.
(import (scheme base) (scheme write))

(define-record-type node
  (make-node key left right)
  node?
  (key node-key)
  (left node-left set-node-left!)
  (right node-right set-node-right!)
  (visits node-visits set-node-visits!))

(define (build key depth)
  (let ((n (if (= depth 0)
               (make-node key #f #f)
               (make-node key
                          (build (* 2 key) (- depth 1))
                          (build (+ 1 (* 2 key)) (- depth 1))))))
    (set-node-visits! n 0)
    n))

(define (visit! n)
  (if (node? n)
      (begin
        (set-node-visits! n (+ 1 (node-visits n)))
        (+ (node-visits n) (visit! (node-left n)) (visit! (node-right n))))
      0))

(define (extent n)
  (if (node? n)
      (call-with-values
       (lambda () (extent (node-left n)))
       (lambda (count low high)
         (call-with-values
          (lambda () (extent (node-right n)))
          (lambda (count* low* high*)
            (values (+ 1 count count*)
                    (min (node-key n) low low*)
                    (max (node-key n) high high*))))))
      (values 0 1000000000 0)))

(define tree (build 1 16))

(define (loop i total)
  (if (= i 12)
      total
      (begin
        (set-node-left! tree (build 2 15))
        (call-with-values
         (lambda () (extent tree))
         (lambda (count low high)
           (loop (+ i 1) (+ total (visit! tree) count low high)))))))

(write (loop 0 0))
(newline)
