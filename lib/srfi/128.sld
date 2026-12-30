;; SRFI 128: Comparators (reduced)
;;
;; Reference implementation from https://srfi.schemers.org/srfi-128/
;; Original author: John Cowan
;; License: MIT (see README.md in this directory)
;;
;; `128.body1.scm` and `128.body2.scm` are the SRFI repository's
;; `srfi/128.body1.scm` and `srfi/128.body2.scm` at c0a7966c with seven edits,
;; each marked `;; PATINA LOCAL EDIT:` at its site:
;;
;;   - #1290: two empty lists, and two equal lists under a list comparator, are
;;     not smaller than each other; `number-hash` takes a complex number with an
;;     infinite part; and a comparator without a hash function says so when it
;;     is asked for a hash.
;;   - #1206: objects of a type that SRFI 128 does not name, such as records and
;;     procedures, compare with `equal?` and hash to match, where they were all
;;     the same key. All types are ordered, two objects of such a type are not:
;;     `<?` is an error if they differ.
;;   - #1321: the `eq?` comparator hashes by identity, and so does the `eqv?`
;;     comparator, except for numbers.
;;   - #1322: `default-hash` walks over the elements of a list or a vector, up to
;;     a limit, and hashes each to match the default comparator. It took
;;     `equal-hash` of the whole, so (1) and (1.0), or two lists of equal sets,
;;     were equal and had different hashes.
;;
;; What #1206 has added stands before the comparator that uses it (#1315), as
;; the checker of `(patina typed)` wants it: see `128.types`.
;;
;; `bundled_provenance.rs` pins both files with these edits.
;;
;; SRFI 162's bindings are exported from here rather than from a library of
;; their own, because SRFI 162 says to: "Implementers are urged to add them to
;; their SRFI 128 libraries, for which reason they are not packaged as a
;; separate library." So there is no `(srfi 162)` to bundle — inventing one
;; would name a library the SRFI deliberately declined to define. chibi folds
;; them in the same way, which is why its SRFI 128 suite reaches them through
;; this import and runs here unadapted.
;;
;; `162-impl.scm` is the SRFI's own sample implementation, byte-identical.
;; Note it differs from chibi's copy in one line: chibi comments out
;; `default-comparator` because its `comparators.scm` already defines it, and
;; the SRFI 128 reference implementation this library uses does not.

(define-library (srfi 128)
  (export comparator? comparator-ordered? comparator-hashable?
          make-comparator
          make-pair-comparator make-list-comparator make-vector-comparator
          make-eq-comparator make-eqv-comparator make-equal-comparator
          boolean-hash char-hash char-ci-hash
          string-hash string-ci-hash symbol-hash number-hash
          make-default-comparator default-hash comparator-register-default!
          comparator-type-test-predicate comparator-equality-predicate
          comparator-ordering-predicate comparator-hash-function
          comparator-test-type comparator-check-type comparator-hash
          hash-bound hash-salt
          =? <? >? <=? >=?
          comparator-if<=>
          ;; SRFI 162 — see the note above on why they live here.
          comparator-max comparator-min
          comparator-max-in-list comparator-min-in-list
          default-comparator boolean-comparator real-comparator
          char-comparator char-ci-comparator
          string-comparator string-ci-comparator
          pair-comparator list-comparator vector-comparator
          eq-comparator eqv-comparator equal-comparator)
  (import (scheme base)
          (scheme case-lambda)
          (scheme char)
          (scheme inexact)
          (scheme complex)
          (only (patina internal predicates) equal-hash identity-hash)
          (only (patina internal lazy) promise?)
          (only (patina internal ephemeron) ephemeron?)
          (only (patina internal control) continuation-prompt-tag?)
          (only (patina internal records)
                %record? %record-type? %record-type-of %record-type-name))

  (include "128/128.body1.scm")
  (include "128/128.body2.scm")
  (include "128/162-impl.scm"))
