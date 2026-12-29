;; SRFI 33: Integer Bitwise Operations (withdrawn)
;;
;; Withdrawn in favour of SRFI 151, but 19 packages in the vendored corpus still
;; import it, so it is bundled as a rename over the same primitives rather than
;; a second implementation.
;;
;; The renames come from (srfi 142), not (srfi 151), because of one argument
;; order. SRFI 33 defines `bitwise-merge` as "RESULT[k] := if MASK[k] = 0 then
;; I0[k] else I1[k]", which is 142's `bitwise-if` and the reverse of 151's.
;; This file used to rename 151's, so `(bitwise-merge 3 1 8)` answered 9
;; instead of 0 and `copy-bit-field`, whose body below is chibi's and assumes
;; the SRFI 33 order, copied the field the wrong way. chibi's (srfi 33) renames
;; (srfi 142) too, and answers 0 and 15 for the two rows in
;; `crates/patina-tests/tests/scheme/srfi/bitwise.scm`.
;;
;; The five field operations take `size position` first and the number last. 142's
;; take `(n start end)`, so its bit-field-any? and bit-field-clear under other
;; names, which is what this file used to export and chibi's still does, are not
;; SRFI 33's test-bit-field? and clear-bit-field (#1498). And the new field of
;; replace-bit-field is cut to `size` bits, as the document's own formula does.

(define-library (srfi 33)
  (import (scheme base)
          (rename (srfi 142)
                  (bitwise-if bitwise-merge)
                  (any-bit-set? any-bits-set?)
                  (every-bit-set? all-bits-set?)))
  (export bitwise-not bitwise-and bitwise-ior bitwise-xor bitwise-eqv
          bitwise-nand bitwise-nor bitwise-andc1 bitwise-andc2
          bitwise-orc1 bitwise-orc2
          arithmetic-shift bit-count integer-length
          bitwise-merge bit-set? any-bits-set? all-bits-set? first-set-bit
          extract-bit-field test-bit-field? clear-bit-field
          replace-bit-field copy-bit-field)
  (begin
    (define (mask len)
      (- (arithmetic-shift 1 len) 1))
    (define (extract-bit-field size position n)
      (bitwise-and (arithmetic-shift n (- position)) (mask size)))
    (define (test-bit-field? size position n)
      (bit-field-any? n position (+ position size)))
    (define (clear-bit-field size position n)
      (bit-field-clear n position (+ position size)))
    (define (replace-bit-field size position newfield n)
      (bit-field-replace n newfield position (+ position size)))
    ;; SRFI 33's signature is (size position from to) — the (to from start end)
    ;; shape belongs to SRFI 60, and this library's other field ops already use
    ;; the size/position convention. Body verbatim from chibi's (srfi 33), the
    ;; implementation the corpus packages were written against.
    (define (copy-bit-field size position from to)
      (bitwise-merge (arithmetic-shift (mask size) position) to from))))
