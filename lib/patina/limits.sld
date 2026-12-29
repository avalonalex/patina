;; Patina's limit conditions (#907). `&stack-exhausted` is what a call
;; raises when it takes the VM's stack to within 1 MiB of its cap, which
;; `--stack-max`, `PATINA_STACK_MAX` or a host's configuration sets, and
;; which otherwise is fitted to the machine's memory. It is raised
;; non-continuably and it is an error object: `error-object?` answers #t, its
;; message is "stack exhausted" and its one irritant is the cap in bytes.
;; `stack-exhausted?` tells it from other errors. The last MiB under the cap
;; is the room its handler runs in; a handler that runs through that too
;; loses the form. The tree-walker keeps no cap.
;;
;; Both backends also raise it for calls that a host's primitive makes back
;; into the program, where 2,000 are running, each inside the one before
;; (#1520). Its irritant is then that number.
;;
;; `&heap-exhausted` (5e.9, #1057) is the same kind of condition for the
;; heap, on both backends: "heap exhausted", with three irritants (5g.3,
;; #1059). They are the heap's limit in bytes, which `--heap-max`,
;; `PATINA_HEAP_MAX` or a host's configuration sets; the bytes it holds; and
;; what grew most since it was half full, a symbol that `(gc-stats)` has,
;; `live-bytes` for the program's own data, or #f where nothing grew. It is
;; raised where the limit has no room even after a collection: by a call
;; that asks for a large object, before it has changed anything, or once what
;; the program holds comes near the limit. `heap-exhausted?` tells it from
;; other errors. Its handler runs in what is left of the memory kept in
;; reserve; a program that lets go of what it held may carry on.
(define-library (patina limits)
  (import (only (patina internal errors) stack-exhausted? heap-exhausted?))
  (export stack-exhausted? heap-exhausted?))
