(import (scheme base) (scheme write))
(define (go n acc) (if (= n 0) acc (go (- n 1) (let inner ((j 0)) (if (= j 2) j (inner (+ j 1)))))))
(display (go N 0))
