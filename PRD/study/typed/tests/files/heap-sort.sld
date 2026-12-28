;;; Olin Shivers' insertion sort and heap sort, from SRFI 132, as they are.
(define-library (heap-sort)
  (export %vector-insert-sort! really-vector-heap-sort! vector-portion-copy vector-portion-copy!)
  (import (except (scheme base) vector-copy vector-copy!))
  (include "../../../../../lib/srfi/132/vector-util.scm" "../../../../../lib/srfi/132/visort.scm"
           "../../../../../lib/srfi/132/vhsort.scm"))
