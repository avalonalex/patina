(define-library (shapes)
  (export make-circle make-box Shape area sum-of-areas)
  (import (scheme base) (patina typed))
  (begin
    (define-type Shape (U circle box))

    (: make-circle (-> Real circle))
    (define-record-type circle (make-circle radius) circle? (radius circle-radius))
    (: make-box (-> Real Real box))
    (define-record-type box (make-box width height) box? (width box-width) (height box-height))

    (: area (-> Shape Real))
    (define (area shape)
      (if (circle? shape)
          (* 3 (square (circle-radius shape)))
          (* (box-width shape) (box-height shape))))

    (: sum-of-areas (-> (Listof Shape) Real))
    (define (sum-of-areas shapes) (apply + (map area shapes)))))
