;;; Olin Shivers' insertion sort and heap sort, from SRFI 132, as they are.
(define-library (sorts)
  (export vector-insert-sort! vector-insert-sort vector-heap-sort! vector-heap-sort)
  (import (except (scheme base) vector-copy vector-copy!))
  (include "../../../../../lib/srfi/132/vector-util.scm" "../../../../../lib/srfi/132/visort.scm"
           "../../../../../lib/srfi/132/vhsort.scm"))
