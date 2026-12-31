;; SRFI 254: ephemerons and guardians. This is its library of ephemerons,
;; which the SRFI names (srfi :254 ephemerons-and-guardians ephemerons), as
;; R6RS writes the number; docs/README.md, "Library bundling policy", has the
;; rule for R7RS names.
;;
;; Patina-authored, over `(srfi 124)`, whose bindings these are: an ephemeron
;; of one library is an ephemeron of the other. SRFI 254 calls the datum a
;; value, and adds `ephemeron-ref`.
;;
;; Its guardians and transport cell guardians are not here yet, and so neither
;; is `(srfi 254)`, which has all three (PRD/GC_PRD.md, §9.5).

(define-library (srfi 254 ephemerons-and-guardians ephemerons)
  (import (scheme base) (scheme case-lambda) (srfi 124))
  (export reference-barrier
          make-ephemeron ephemeron? ephemeron-key ephemeron-broken?
          (rename ephemeron-datum ephemeron-value)
          ephemeron-ref)
  (begin
    ;; The value of `ephemeron` where `key` is its key, by `eq?`, and `default`
    ;; otherwise. A broken one has no key: its key field reads `#f`, and it
    ;; answers `default` for `#f` too. The barrier comes last, so that `key`
    ;; lives, and an ephemeron that has it stays whole, until the value is read.
    (define ephemeron-ref
      (case-lambda
        ((ephemeron key) (ephemeron-ref ephemeron key #f))
        ((ephemeron key default)
         (let ((value (if (and (eq? (ephemeron-key ephemeron) key)
                               (not (ephemeron-broken? ephemeron)))
                          (ephemeron-datum ephemeron)
                          default)))
           (reference-barrier key)
           value))))))
