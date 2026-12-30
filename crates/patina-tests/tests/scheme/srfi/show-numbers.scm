;; SRFI 159's numbers: rounding to a precision, and SI suffixes.
;;
;; "If the numeric value to be written out requires more digits to represent it
;; than precision, the written representation is chosen which is closest to the
;; numeric value". The SRFI's own implementation, which Patina bundles, looked
;; at the first digit it dropped and no further, so a 5 with more behind it was
;; taken for the middle (#1336). chibi and Gauche have the same code.
;;
;; Of the two readings the SRFI allows for a flonum, this implementation has
;; the "notational" one: 2.675 is the middle between 2.67 and 2.68. The middle
;; goes to the even digit. These rows hold it to that.

(import (scheme base) (srfi 64) (srfi 159))

(test-begin "srfi 159 numbers")

(define (fixed n . args) (show #f (apply numeric n args)))

;;; Rounding (#1336)

(test-equal "a flonum with more behind the 5 is rounded up"
  '("368.11" "0.13" "2.3" "1.00" "10.00")
  (map (lambda (n p) (fixed n 10 p))
       '(368.1056 0.12500001 2.25001 0.99500001 9.99500001) '(2 2 1 2 2)))
(test-equal "a fraction with more behind the 5 is rounded up"
  '("3" "2.51" "0.13" "1")
  (map (lambda (n p) (fixed n 10 p)) '(251/100 25051/10000 1251/10000 501/1000)
       '(0 2 2 0)))
(test-equal "the middle goes to the even digit"
  '("2.68" "2.66" "0.12" "0.12" "2" "4" "0.4" "0.4")
  (map (lambda (n p) (fixed n 10 p)) '(2.675 2.665 0.125 1/8 5/2 7/2 7/20 9/20)
       '(2 2 2 2 0 0 1 1)))
(test-equal "less than the middle is rounded down"
  '("368.10" "2" "0.12" "0.3")
  (map (lambda (n p) (fixed n 10 p)) '(368.1049999 249/100 1249/10000 1/3)
       '(2 0 2 1)))
(test-equal "a negative number is rounded as the positive one"
  '("-368.11" "-3") (list (fixed -368.1056 10 2) (fixed -251/100 10 0)))
(test-equal "in other radixes all that is dropped counts"
  '("1" "0.1" "0.8" "10.0")
  (list (fixed 5/9 3 0) (fixed 4/9 3 1) (fixed 17/36 16 1) (fixed 63/32 2 1)))
(test-equal "the precision state variable rounds the same way"
  "368.11" (show #f (with ((precision 2)) 368.1056)))

;;; SI suffixes (#1326)

(test-equal "0 has no suffix"
  '("0" "0" "0 B") (list (show #f (numeric/si 0)) (show #f (numeric/si 0.0 1000))
                         (show #f (numeric/si 0 1000 " ") "B")))
(test-equal "a negative number has the suffix of the positive one"
  '("-3.9Ki" "-4k" "-1.2 µ" "-608")
  (list (show #f (numeric/si -3986)) (show #f (numeric/si -3986 1000))
        (show #f (numeric/si -1.23e-6 1000 " ")) (show #f (numeric/si -608))))
(test-equal "an infinity and a NaN are written as they are"
  '("+inf.0" "-inf.0" "+nan.0")
  (map (lambda (n) (show #f (numeric/si n))) '(+inf.0 -inf.0 +nan.0)))
(test-equal "the suffixes are in order, peta before exa"
  '("1k" "1M" "1G" "1T" "1P" "1E" "1Z" "1Y")
  (map (lambda (k) (show #f (numeric/si (expt 1000 k) 1000))) '(1 2 3 4 5 6 7 8)))
(test-equal "the suffixes for the base 1024 are in order too"
  '("1Ki" "1Mi" "1Gi" "1Ti" "1Pi" "1Ei" "1Zi" "1Yi")
  (map (lambda (k) (show #f (numeric/si (expt 1024 k)))) '(1 2 3 4 5 6 7 8)))

(test-end)
