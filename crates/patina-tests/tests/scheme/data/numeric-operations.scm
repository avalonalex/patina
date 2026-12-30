;; R7RS numeric operations — §6.2.6's procedures, and what they print.
;;
;; Migrated whole from `crates/patina-tests/tests/numeric_operations.rs`
;; (#193 Phase 1). 39 `#[test]` functions over 145 assertions there; **38 rows
;; here** (37 of them, plus Larceny family 8's `rationalize` row,
;; moved in from `larceny_families.rs`), roughly one per operation, each carrying that test's cases as a list
;; so the expected value names which case drifted. Fewer rows than tests
;; because `sin`, `cos` and `tan` had a one-case test each and share a row
;; here, and because the six substring tests collapse into value assertions.
;;
;; **Extended from `compliance/numbers.rs` and `compliance/numeric_edge_cases.rs`**
;; (#193), both deleted: 53 tests over 186 assertions, which are the sections
;; from "Arithmetic" to "Integer algorithms" and the one on complex equality,
;; printing and `angle`. Their exact rationals went to `data/rationals.scm`
;; with `compliance/rationals.rs`. Two tail-call rows at depth — a countdown
;; from 100 000 and mutual `even?`/`odd?` recursion to 10 000 — are not
;; numeric, and moved to `control/tail-recursion.scm`.
;;
;; ── Two things the migration fixes, not just relocates ──────────────────────
;;
;; **These assertions had never run on the VM.** The `.rs` file carried its own
;; `assert_eval_to` built on `TreeWalkInterpreter::new_tree_walker()`, so all
;; 145 ran on the tree-walker alone — and the VM has been the default backend
;; since Phase 2. The driver runs every file on both, so the migration doubles
;; their coverage. Measured before writing this file: the VM agrees with the
;; tree-walker on all 143 of them, so nothing here was hiding a
;; divergence — but nothing was looking, either.
;;
;; **Seven tests asserted on substrings of the printed form** — `result
;; .contains("1.17")`, `contains("+")`, `contains("i")` — because a Rust string
;; comparison was the only tool to hand for a value that is only approximately
;; known. Those are now tolerance assertions on the *value*
;; (`(< (abs (- x expected)) 1e-10)`), which is both stronger and portable:
;; `contains("+")` passes on any complex number at all, and on `"+inf.0"`.
;;
;; ── Why `written` and not bare `test-equal` ────────────────────────────────
;;
;; The `.rs` helper compared `display_tagged`, which is `format_write_tagged` —
;; the datum writer. Several rows are *about* the printed form and would say
;; much less as value comparisons: `-0.0` against `0.0`, `1/10` against `0.1`,
;; the elided real part of `+i`. So the rows keep the writer under test, with
;; the helper `docs/TEST_ORGANIZATION.md` records.
;;
;; ── Measured 2026-09-07 (chibi 0.12, Gauche via `gosh -r7`) ────────────────
;;
;; Recorded in `DIVERGENCES.tsv`, not here, now that the register exists and
;; `scripts/run_suite_oracles.sh` checks it. Run that rather than trusting a
;; comment: it is the file's tallies that went stale twice during Phase 1.

(import (scheme base) (scheme read) (scheme write) (scheme inexact) (scheme complex) (srfi 64))

(define (written x) (let ((p (open-output-string))) (write x p) (get-output-string p)))

;; A tolerance check, for the values that are only approximately known. Note
;; before copying this one elsewhere: `magnitude` puts it in `(scheme complex)`,
;; so a file that imports only `(scheme base)` and `(scheme inexact)` gets an
;; undefined variable — and on Patina not even that, until it reaches an oracle
;; (issue #211). `1e-10`
;; is far tighter than the two or three digits the `.rs` substring assertions
;; managed, and unlike them it cannot be satisfied by an unrelated number that
;; happens to contain the digits.
;;
;; `magnitude`, not `abs`: R7RS defines `abs` on reals only, and one caller
;; passes a whole complex number — chibi's `(make-polar 1 0)` is `1.0+0.0i`,
;; where ours collapses to a real. The first draft used `abs` and chibi failed
;; that row for the helper's reason rather than the implementation's.
(define (close? x y) (< (magnitude (- x y)) 1e-10))

(test-begin "numeric-operations")

;; ── Arithmetic ─────────────────────────────────────────────────────────────
;;
;; This section down to "Rounding", and the complex rows marked below, came
;; from `compliance/numbers.rs` and `compliance/numeric_edge_cases.rs`
;; (#193), both deleted. Those helpers compared the written form too. Most
;; results here are exact integers or booleans, which print only one way, so
;; a value comparison is the same test; a ratio or a float whose spelling is
;; the point is written.

(test-equal "+, including no arguments" '(7 6 0) (list (+ 3 4) (+ 1 2 3) (+)))
(test-equal "-, including negation" '(7 5 -5) (list (- 10 3) (- 10 3 2) (- 5)))
(test-equal "*, including no arguments" '(6 24 1) (list (* 2 3) (* 2 3 4) (*)))
(test-equal "/ of exact integers is exact, and a ratio when it must be" '("5" "5/2")
  (map written (list (/ 20 4) (/ 20 4 2))))

;; An exact zero divisor is an error. An inexact one gives an infinity.
(test-error "exact division by zero is an error" #t (/ 1 0))
(test-error "exact division of a negative by zero is an error" #t (/ -5 0))
(test-equal "an inexact zero divisor gives an infinity" '(+inf.0 -inf.0)
  (list (/ 1 0.0) (/ -1 0.0)))
;; R7RS §6.2.6: "It is an error if any argument of / other than the first is
;; an exact zero." So an inexact dividend over an exact zero is Patina's
;; choice, and Gauche's; chibi raises (registered as latitude).
(test-equal "an inexact dividend over an exact zero gives an infinity" +inf.0
  (/ 1.0 0))

;; A zero divisor is *signed*, and IEEE 754 §6.3 makes the quotient's sign the
;; exclusive-or of the two. `-0.0` is not less than zero, so taking the
;; numerator's sign alone answered `+inf.0` for all four of these.
(test-equal "the sign of a zero divisor counts" '(-inf.0 +inf.0 -inf.0 -inf.0)
  (list (/ 1.0 -0.0) (/ -1.0 -0.0) (/ 1 -0.0) (/ -0.0)))

;; ── Comparisons ────────────────────────────────────────────────────────────

(test-equal "=" '(#t #f #t #f) (list (= 5 5) (= 5 6) (= 5 5 5) (= 5 5 6)))
(test-equal "<" '(#t #f #t #f) (list (< 1 2) (< 2 1) (< 1 2 3) (< 1 2 2)))
(test-equal ">" '(#t #f #t) (list (> 2 1) (> 1 2) (> 3 2 1)))
(test-equal "<=" '(#t #t #f) (list (<= 1 2) (<= 2 2) (<= 2 1)))
(test-equal ">=" '(#t #t #f) (list (>= 2 1) (>= 2 2) (>= 1 2)))

;; Every comparison involving a NaN is false, including with itself.
(test-equal "every comparison with a NaN is false" '(#f #f #f #f #f #f)
  (list (< +nan.0 0) (> +nan.0 0) (<= +nan.0 0) (>= +nan.0 0)
        (= +nan.0 0) (= +nan.0 +nan.0)))

(test-equal "an infinity is equal to itself and beyond every finite number"
  '(#f #f #t #t #t #t #t)
  (list (< +inf.0 +inf.0) (> +inf.0 +inf.0) (= +inf.0 +inf.0)
        (< 100 +inf.0) (> +inf.0 100) (< -inf.0 0) (> 0 -inf.0)))

;; ── Integer division, abs, max and min ─────────────────────────────────────

(test-equal "quotient truncates toward zero" '(3 -3)
  (list (quotient 10 3) (quotient -10 3)))
(test-equal "remainder takes the sign of the dividend" '(1 -1)
  (list (remainder 10 3) (remainder -10 3)))
(test-equal "modulo takes the sign of the divisor" '(1 2)
  (list (modulo 10 3) (modulo -10 3)))
(test-equal "abs" '(5 5 0) (list (abs 5) (abs -5) (abs 0)))
(test-equal "max and min of exact integers" '(3 3 1 1)
  (list (max 1 2 3) (max 3 2 1) (min 1 2 3) (min 3 2 1)))

;; R7RS §6.2.6: if any argument is inexact, so is the result — even when the
;; winner is the exact one.
(test-equal "max is inexact when any argument is" '(4.0 4.0 5.0)
  (list (max 3.9 4) (max 4 3.9) (max 5 3.9 4)))
(test-equal "min is inexact when any argument is" '(3.9 3.9)
  (list (min 3.9 4) (min 4 3.9)))
(test-equal "max against an infinity" '(+inf.0 +inf.0 0.0)
  (list (max 100 +inf.0) (max +inf.0 100) (max -inf.0 0)))
(test-equal "min against an infinity" '(100.0 -inf.0)
  (list (min 100 +inf.0) (min -inf.0 0)))

;; A NaN anywhere makes the result a NaN, as Chez does. R7RS says nothing
;; about NaN here; Gauche agrees, and chibi returns the other argument unless
;; the NaN comes first (registered as spec-silent). `nan?` because `equal?`
;; on two NaNs is not something R7RS pins down.
(test-equal "max with a NaN argument is a NaN" '(#t #t #t #t #t)
  (map nan? (list (max +nan.0 5) (max 1 +nan.0 3) (max 5 +nan.0)
                  (max 1 2 3 +nan.0) (max +nan.0))))
(test-equal "min with a NaN argument is a NaN" '(#t #t #t #t #t)
  (map nan? (list (min +nan.0 5) (min 1 +nan.0 3) (min 5 +nan.0)
                  (min 1 2 3 +nan.0) (min +nan.0))))

;; A NaN is a real number (§6.2.4), and so is what these four make of one,
;; though they answer a complex number for some other reals (#1289). Gauche's
;; `log` raises instead (registered as spec-silent), so it has its own row.
(define (nan-and-real x) (list (nan? x) (real? x)))
(test-equal "sqrt, asin and acos of a NaN are real NaNs"
  '((#t #t) (#t #t) (#t #t))
  (map nan-and-real (list (sqrt +nan.0) (asin +nan.0) (acos +nan.0))))
(test-equal "log of a NaN is a real NaN" '((#t #t) (#t #t) (#t #t))
  (map nan-and-real (list (log +nan.0) (log +nan.0 2) (log 8 +nan.0))))

;; ── Predicates ─────────────────────────────────────────────────────────────

(test-equal "number? and integer?" '(#t #f #t #f)
  (list (number? 42) (number? 'a) (integer? 42) (integer? 3.14)))
(test-equal "zero?, positive? and negative?" '(#t #f #t #f #f #t #f #f)
  (list (zero? 0) (zero? 1) (positive? 5) (positive? -5) (positive? 0)
        (negative? -5) (negative? 5) (negative? 0)))
(test-equal "odd? and even?" '(#t #f #t #f)
  (list (odd? 3) (odd? 4) (even? 4) (even? 3)))

;; ── Exactness and contagion ────────────────────────────────────────────────

(test-equal "exact integers are exact, bignums included" '(#t #t #t #t #t #t)
  (list (exact? 42) (exact? -17) (exact? 0) (exact? 9223372036854775808)
        (exact? (- (+ 1 10000000000000000000000000000000000)
                   10000000000000000000000000000000000))
        (exact? 10000000000000000000)))
(test-equal "decimals are inexact" '(#t #t #t #t)
  (list (inexact? 3.14) (inexact? 2.0) (inexact? 0.0) (inexact? -5.5)))

;; Exactness is syntactic: 123 and 123.0 are the same point on the line and
;; different numbers. The `.rs` test asserted `(exact? 123)` and
;; `(exact? 123.0)` twice each; the repeats are dropped. It also carried
;; `(= 123 123.0)` commented out, waiting on mixed comparison — which holds
;; now, so it is a case here.
(test-equal "a decimal point makes a literal inexact, not a different number"
  '(#t #f #f #t #t)
  (list (exact? 123) (inexact? 123) (exact? 123.0) (inexact? 123.0)
        (= 123 123.0)))

(test-equal "+ is inexact when any argument is" '(#t #t #t #t)
  (list (exact? (+ 1 2)) (inexact? (+ 1.0 2.0))
        (inexact? (+ 1 2.0)) (inexact? (+ 1.0 2))))
(test-equal "* is inexact when any argument is" '(#t #t #t #t)
  (list (exact? (* 3 4)) (inexact? (* 3.0 4.0))
        (inexact? (* 3 4.0)) (inexact? (* 3.0 4))))
(test-equal "- is inexact when any argument is" '(#t #t #t #t)
  (list (exact? (- 10 3)) (inexact? (- 10.0 3.0))
        (inexact? (- 10 3.0)) (inexact? (- 10.0 3))))
(test-equal "/ is inexact when any argument is" '(#t #t #t)
  (list (inexact? (/ 10.0 3.0)) (inexact? (/ 10 3.0)) (inexact? (/ 10.0 3))))
(test-equal "one inexact operand makes a whole expression inexact" '(#t #t #t)
  (list (exact? (+ (* 2 3) (- 10 5)))
        (inexact? (+ (* 2 3.0) (- 10 5)))
        (inexact? (+ (* 2 3) (- 10.0 5)))))

;; ── Bignums ────────────────────────────────────────────────────────────────

(test-equal "bignum arithmetic stays exact" '(#t #t #t)
  (list (exact? (+ 10000000000000000000 10000000000000000000))
        (exact? (* 10000000000000000000 2))
        (exact? (+ 9223372036854775807 1))))
(test-equal "overflowing a machine word promotes rather than wrapping"
  '(9223372036854775808 10000000000000000000)
  (list (+ 9223372036854775807 1) (* 1000000000 10000000000)))

;; Each result passes a 64-bit word, and 2^100 is built by repeated
;; multiplication rather than `expt`.
(test-equal "an iterative fib 100 is a bignum" 354224848179261915075
  (let ()
    (define (fib n)
      (define (fib-iter a b count)
        (if (= count 0) a (fib-iter b (+ a b) (- count 1))))
      (fib-iter 0 1 n))
    (fib 100)))
(test-equal "a recursive 25! is a bignum" 15511210043330985984000000
  (let ()
    (define (factorial n) (if (= n 0) 1 (* n (factorial (- n 1)))))
    (factorial 25)))
(test-equal "2^100 by repeated multiplication" 1267650600228229401496703205376
  (let ()
    (define (power base exp)
      (define (power-iter base exp acc)
        (if (= exp 0) acc (power-iter base (- exp 1) (* acc base))))
      (power-iter base exp 1))
    (power 2 100)))

;; ── Integer algorithms through multiple values ─────────────────────────────
;;
;; The `.rs` tests defined `gcd` at the top level of their own programs. Here
;; that would redefine an imported binding, so the helper is `euclid`, bound
;; locally. Their two programs are one row: the cases are the same algorithm.

(test-equal "Euclid's gcd, stepping with values" '(6 5 6 21)
  (let ()
    (define (quotient-and-remainder a b)
      (values (quotient a b) (remainder a b)))
    (define (euclid a b)
      (if (= b 0)
          a
          (let-values (((q r) (quotient-and-remainder a b)))
            (euclid b r))))
    (list (euclid 48 18) (euclid 100 35) (euclid 54 24) (euclid 1071 462))))

;; 48*(-1) + 18*3 = 6.
(test-equal "the extended Euclidean algorithm returns three values" '(6 -1 3)
  (let ()
    (define (extended-gcd a b)
      (if (= b 0)
          (values a 1 0)
          (let-values (((g x1 y1) (extended-gcd b (remainder a b))))
            (let ((q (quotient a b)))
              (values g y1 (- x1 (* q y1)))))))
    (call-with-values (lambda () (extended-gcd 48 18)) list)))

(test-equal "a = b*q + r for quotient and remainder" '((3 2 17) #t)
  (list (let-values (((q r) (values (quotient 17 5) (remainder 17 5))))
          (list q r (+ (* 5 q) r)))
        (let-values (((q r) (values (quotient 100 7) (remainder 100 7))))
          (= 100 (+ (* 7 q) r)))))

;; ── Rounding ───────────────────────────────────────────────────────────────
;;
;; An exact integer argument stays exact in all four; the inexact cases keep
;; the sign of a zero, which is why these are written rather than compared.

(test-equal "floor" '("3.0" "-4.0" "3.0" "-1.0" "5")
  (map written (list (floor 3.7) (floor -3.7) (floor 3.0) (floor -0.5) (floor 5))))

(test-equal "ceiling" '("4.0" "-3.0" "3.0" "-0.0" "5")
  (map written (list (ceiling 3.2) (ceiling -3.2) (ceiling 3.0) (ceiling -0.5) (ceiling 5))))

(test-equal "truncate rounds toward zero" '("3.0" "-3.0" "3.0" "-0.0" "5")
  (map written (list (truncate 3.7) (truncate -3.7) (truncate 3.0) (truncate -0.5) (truncate 5))))

;; Banker's rounding: 3.5 and 4.5 both go to 4.0, not 4.0 and 5.0.
(test-equal "round goes to even" '("4.0" "4.0" "4.0" "-4.0" "3.0" "5")
  (map written (list (round 3.5) (round 4.5) (round 3.7) (round -3.7) (round 3.2) (round 5))))

(test-equal "round goes to even from every half"
  '(0 2 2 0 -2 -2 4503599627370494 4503599627370496)
  (map (lambda (x) (exact (round x)))
       '(0.5 1.5 2.5 -0.5 -1.5 -2.5 4503599627370494.5 4503599627370495.5)))

;; But only from the half itself. A number near it has a nearest integer, and
;; within 1e-10 of a half `round` went to the even one (#1318). The second line
;; has the flonums next to a half.
(test-equal "round goes to the nearest integer however close to a half"
  '(1.0 1.0 3.0 -3.0
    1.0 1.0 2.0 3.0 -1.0 -3.0)
  (map round '(0.50000000001 1.49999999999 2.50000000001 -2.50000000001
               0.5000000000000001 1.4999999999999998 2.4999999999999996
               2.5000000000000004 -0.5000000000000001 -2.5000000000000004)))

;; To add a half and take the floor would answer the next even number: the sum
;; is no flonum any more.
(test-equal "round leaves a large odd integer as it is"
  '(4503599627370497 -4503599627370497)
  (map (lambda (x) (exact (round x)))
       '(4503599627370497.0 -4503599627370497.0)))

(test-equal "round keeps the sign of a zero" '("-0.0" "0.0")
  (map written (list (round -0.3) (round 0.3))))

;; ── Rational accessors ─────────────────────────────────────────────────────

(test-equal "numerator, and that 6/8 is already simplified" '("3" "3" "5" "-2" "0")
  (map written (list (numerator 3/4) (numerator 6/8) (numerator 5)
                     (numerator -2/3) (numerator 0))))

(test-equal "denominator, and that an integer's is 1" '("4" "4" "1" "3")
  (map written (list (denominator 3/4) (denominator 6/8) (denominator 5)
                     (denominator -2/3))))

;; ── Exactness conversion ───────────────────────────────────────────────────

(test-equal "exact, including the ratio a float really is" '("3" "5/2" "1/4" "5" "1/2")
  (map written (list (exact 3.0) (exact 2.5) (exact 0.25) (exact 5) (exact 1/2))))

(test-equal "inexact" '("3.0" "2.5" "0.25" "3.0")
  (map written (list (inexact 3) (inexact 5/2) (inexact 1/4) (inexact 3.0))))

;; ── Roots and powers ───────────────────────────────────────────────────────
;;
(test-equal "sqrt preserves exact squares" '("2" "3" "1.4142135623730951" "0")
  (map written (list (sqrt 4) (sqrt 9) (sqrt 2) (sqrt 0))))

(test-equal "sqrt preserves exact rational squares" '("2/3" "3/2" "1/10")
  (map written (list (sqrt 4/9) (sqrt 9/4) (sqrt 1/100))))

(test-equal "sqrt preserves large exact squares without floating-point conversion" '(#t #t)
  (let* ((n (+ (expt 2 2000) 1)) (root (sqrt (* n n))))
    (list (= root n) (exact? root))))

(test-equal "sqrt preserves tiny exact rational squares" '(#t #t)
  (let* ((n (/ 1 (expt 2 2000))) (root (sqrt (* n n))))
    (list (= root n) (exact? root))))

(test-equal "sqrt does not mistake a rounded nonsquare for an exact square" '(#f #f #f)
  (let ((n (+ (expt 2 53) 1)))
    (map exact? (list (sqrt (- (* n n) 1)) (sqrt (+ (* n n) 1))
                      (sqrt 4/3)))))

(test-equal "sqrt of exact negative squares is exact" '(#t #t #t #t)
  (let ((unit (sqrt -1)) (ratio (sqrt -4/9)))
    (list (= unit +i) (exact? unit)
          (= ratio (make-rectangular 0 2/3)) (exact? ratio))))

(test-equal "sqrt selects the exact principal root in all complex quadrants"
  '((#t #t) (#t #t) (#t #t) (#t #t) (#t #t))
  (map (lambda (input expected)
         (let ((root (sqrt input))) (list (= root expected) (exact? root))))
       '(3+4i 3-4i -3+4i -3-4i 5/36+1/3i)
       (list 2+i 2-i 1+2i 1-2i (make-rectangular 1/2 1/3))))

(test-equal "sqrt keeps inexact inputs and irrational roots inexact"
  '(#t #t #t #t #t)
  (map inexact? (list (sqrt 4.0) (sqrt 0.0) (sqrt -1.0)
                      (sqrt 2) (sqrt 2+2i))))

;; #418: a negative real has a purely imaginary principal root. Its known
;; zero real component is exact, as in Chibi; the imaginary component can
;; still be inexact. This agrees with the reader's implicit zero in +inf.0i.
;; Gauche uses inexact components throughout, so only the exact-zero row
;; below differs. Infinity itself is inexact in all three implementations.
(test-equal "sqrt of negative infinity agrees with its imaginary literal" #t
  (equal? (sqrt -inf.0) +inf.0i))

(define negative-real-root-inputs '(-inf.0 -4.0 -2 -2.0 -0.25))

(test-equal "sqrt of negative reals has an exact zero real part"
  '(#t #t #t #t #t)
  (map (lambda (x) (eqv? (real-part (sqrt x)) 0)) negative-real-root-inputs))

(test-equal "negative-real roots retain inexact imaginary parts"
  '((#t #t #t) (#t #t #t) (#t #t #t) (#t #t #t) (#t #t #t))
  (map (lambda (x)
         (let ((root (sqrt x)))
           (list (inexact? root) (inexact? (imag-part root))
                 (> (imag-part root) 0))))
       negative-real-root-inputs))

(test-equal "negative-real roots round-trip through both writers"
  '((#t #t) (#t #t) (#t #t) (#t #t) (#t #t))
  (map (lambda (x)
         (let ((root (sqrt x)))
           (list (equal? root (read (open-input-string (written root))))
                 (equal? root (string->number (number->string root))))))
       negative-real-root-inputs))

(test-equal "sqrt preserves signed real zero and positive infinity"
  '("-0.0" "0.0" "+inf.0")
  (map (lambda (x) (number->string (sqrt x))) '(-0.0 0.0 +inf.0)))

(test-equal "infinity and its square roots remain inexact"
  '(#t #t #t #t)
  (map inexact? (list +inf.0 -inf.0 (sqrt +inf.0) (imag-part (sqrt -inf.0)))))

;; An explicitly complex input stays on the complex path, including both
;; signs of zero at the branch cut. Chibi and Gauche agree on these results.
(test-equal "sqrt keeps explicit complex zero real parts inexact"
  '((#t #t #t) (#t #t #t))
  (map (lambda (x)
         (let ((root (sqrt x)))
           (list (= root +2.0i) (inexact? (real-part root)) (inexact? root))))
       '(-4.0+0.0i -4.0-0.0i)))

(test-equal "expt, including a negative exponent giving a ratio"
  '("8" "25" "1" "1/10" "8.0" "8.0" "1" "1")
  (map written (list (expt 2 3) (expt 5 2) (expt 2 0) (expt 10 -1)
                     (expt 2.0 3) (expt 2 3.0)
                     (expt 0 0)      ; 1 by convention
                     (expt 1 1000))))

(test-equal "square" '("16" "25" "0" "2.25")
  (map written (list (square 4) (square -5) (square 0) (square 1.5))))

;; ── Number theory ──────────────────────────────────────────────────────────
;;
;; Both take any number of arguments, including none, and both ignore the sign.

(test-equal "gcd" '("4" "6" "1" "5" "5" "4" "6" "0")
  (map written (list (gcd 12 8) (gcd 18 24) (gcd 7 13) (gcd 0 5) (gcd 5 0)
                     (gcd -12 8) (gcd 12 18 24) (gcd))))

(test-equal "lcm" '("12" "36" "91" "0" "12" "12" "1")
  (map written (list (lcm 4 6) (lcm 12 18) (lcm 7 13) (lcm 0 5) (lcm -4 6)
                     (lcm 2 3 4) (lcm))))

;; An argument equal to the last one is not the last one (#1197).
(test-equal "lcm of repeated arguments" '(60 210 12 60.0)
  (list (lcm 3 4 5 4) (lcm 2 3 5 7 3) (lcm 4 6 4) (lcm 3. 4 5 4)))

;; §6.2.6: the result is never negative, and that holds of one argument too,
;; a bignum or a flonum as well as a fixnum (#1297). chibi answers one
;; argument as it is (registered as oracle-defect).
(test-equal "gcd of one argument is not negative" '(4 4611686018427387904 5.0)
  (list (gcd -4) (gcd (- (expt 2 62))) (gcd -5.0)))

;; What an operation on small integers answers need not be one: on Patina
;; `(- (expt 2 60))` is the smallest fixnum and its negation is none (#1197).
(test-equal "an answer past the fixnums" '(#t #t #t #t #t #t #t)
  (let* ((big (expt 2 60)) (least (- big)))
    (list (= big (abs least))
          (= big (quotient least -1))
          (= big (truncate-quotient least -1))
          (= big (floor-quotient least -1))
          (= big (gcd least 0))
          (= big (lcm least 1))
          (= (* 3 (expt 2 59)) (lcm (expt 2 59) 3)))))

;; Integers past an `i64`, given as flonums (#1197).
(test-equal "integer division of large flonums" '(2.5e19 2. 5. 2. 3e20)
  (list (quotient 1e20 4.) (remainder 1e20 7.) (modulo -1e20 7.)
        (gcd 1e20 6.) (lcm 1e20 3.)))

(test-equal "expt with an exponent past 32 bits" '(0 1 -1)
  (list (expt 0 (expt 2 32)) (expt -1 (expt 2 32)) (expt -1 (+ 1 (expt 2 32)))))

;; Such an exponent is an infinity as a flonum, and the power of a real number is still real (#1565).
(test-equal "expt of a negative flonum with an exponent past the flonums" '(+inf.0 0.0 1.0 +inf.0 0.0 +inf.0)
  (let ((n (expt 2 1024)))
    (list (expt -1.5 n) (expt -0.5 n) (expt -1.0 n) (expt -inf.0 n) (expt -1.5 (- n)) (expt -0.5 (- n)))))
(test-equal "expt of a negative flonum with a flonum that is an integer" '(4.0 -8.0 0.25 1.0)
  (list (expt -2.0 2.0) (expt -2 3.0) (expt -2.0 -2.0) (expt -1.0 1e300)))

;; R7RS §6.2.6: the ordering predicates are transitive, so a flonum and an
;; exact number are compared exactly, not as flonums (#1198).
(test-equal "ordering a flonum and an exact number" '(#t #f #f #f #t #t #t #t)
  (let ((f 9007199254740992.) (n 9007199254740993))
    (list (< f n) (= f n) (> f n) (<= n f) (> n f)
          (< f n 9007199254740994.)
          (< (expt 10 400) +inf.0)
          (> (- (expt 10 400)) -inf.0))))

;; Two values, s and r, with k = s² + r. The `.rs` rows compared the two
;; joined by a newline, which was `display_tagged`'s rendering of a values
;; object rather than anything a program can see; `call-with-values` is the
;; portable way to ask.
(define (isqrt k) (call-with-values (lambda () (exact-integer-sqrt k)) list))
(test-equal "exact-integer-sqrt returns s and r with k = s*s + r"
  '((2 0) (2 1) (3 0) (3 1) (0 0))
  (list (isqrt 4) (isqrt 5) (isqrt 9) (isqrt 10) (isqrt 0)))

;; Just below the square of a number from 2^26 + 1 on, the root was one too
;; large and the remainder negative, up to the largest fixnum (#1317).
(test-equal "exact-integer-sqrt just below a square"
  '((67108864 134217728) (1073741823 2147483646) (1073741824 0))
  (map isqrt (list 4503599761588224 (- (expt 2 60) 1) (expt 2 60))))
;; The answer is the numbers with a wrong root. The squares go past the fixnums
;; of all three implementations.
(test-equal "exact-integer-sqrt around the squares of large numbers" '()
  (let next-root ((root 67108861) (wrong '()))
    (if (> root (expt 2 33))
        wrong
        (let next ((k (- (* root root) 3)) (wrong wrong))
          (cond ((> k (+ (* root root) 1))
                 (next-root (+ root (quotient root 7)) wrong))
                ((let ((s (car (isqrt k))) (r (cadr (isqrt k))))
                   (and (= k (+ (* s s) r)) (<= 0 r (* 2 s))))
                 (next (+ k 1) wrong))
                (else (next (+ k 1) (cons k wrong))))))))

;; R7RS: an inexact argument gives an inexact result, an exact one an exact
;; result — so the same approximation appears twice in different clothes.
;; `(rationalize 314159/100000 1/100)` is the classic 22/7.
(test-equal "rationalize keeps the exactness of its argument"
  '("3.142857142857143" "1.5" "0.3333333333333333" "22/7" "3/2" "1/3")
  (map written (list (rationalize 3.14159 0.01) (rationalize 1.5 0.1)
                     (rationalize 0.333 0.01)
                     (rationalize 314159/100000 1/100) (rationalize 3/2 1/10)
                     (rationalize 333/1000 1/100))))

;; The simplest number of a range is the one with the numerator and the
;; denominator closest to zero. Below zero that is its highest integer; the
;; lowest was the answer until #1333.
(test-equal "rationalize answers the simplest number in the range"
  '(4 -4 1/3 -1/3 2 -2)
  (list (rationalize 5 1) (rationalize -5 1)
        (rationalize 3/10 1/10) (rationalize -3/10 1/10)
        (rationalize 5/2 1) (rationalize -5/2 1)))

;; Exact numbers went through flonums, and only denominators to 100 were tried
;; (#1333): 355/113 answered 884279794090999/281474976710656. The last one is
;; the ratio of two Fibonacci numbers, whose continued fraction has 200 terms.
(define golden
  (let next ((a 1) (b 1) (n 200))
    (if (= n 0) (/ b a) (next b (+ a b) (- n 1)))))
(test-equal "rationalize of exact numbers is computed exactly"
  (list 355/113 -661/482 1/1001 117/686 12345678901234567890
        (- (expt 10 400) 1) golden)
  (list (rationalize 355/113 0) (rationalize -661/482 0)
        (rationalize 1/1001 1/10000000) (rationalize 117/686 1/749796)
        (rationalize 12345678901234567890 0) (rationalize (expt 10 400) 1)
        (rationalize golden (/ 1 (expt 10 100)))))
(test-equal "rationalize of flonums, from small to large"
  (list -4.0 (inexact 1/810) 1e19 1e300 (- 1.7e308 1e308) (- 1e308 1.7e308))
  (list (rationalize -5.0 1.0) (rationalize 0.001234 1e-6) (rationalize 1e19 1)
        (rationalize 1e300 1e-300) (rationalize 1.7e308 1e308)
        (rationalize -1.7e308 1e308)))
(test-equal "rationalize of a flonum and an exact number beyond the flonums"
  '(+inf.0 -inf.0 1.0000000000000006e307 0.0)
  (list (rationalize (expt 10 400) 1.0) (rationalize (- (expt 10 400)) 1.0)
        (rationalize (* 18 (expt 10 307)) 1.7e308)
        (rationalize 1.0 (expt 10 400))))
;; The flonum 1.1 is a little more than 1 + 0.1, but `(- 1.1 0.1)` is 1.0.
(test-equal "rationalize rounds the ends of a range of flonums" 1.0
  (rationalize 1.1 0.1))
;; `(- 3959.77 0.02)` is 3959.75, which a search in flonums steps over.
(test-equal "rationalize searches a range of flonums exactly" 3959.75
  (rationalize 3959.77 0.02))
(test-equal "rationalize takes the size of a negative distance" '(4 -4.0)
  (list (rationalize 5 -1) (rationalize -5.0 -1.0)))
(test-equal "rationalize answers 0 when it is in the range" '(0 0 0 0 0 0)
  (list (rationalize 1/2 1/2) (rationalize -1/2 1/2) (rationalize 0 1)
        (rationalize 1/2 3/2) (rationalize -1/2 3/2) (rationalize 1/2 2)))

;; The lowest denominator with a numerator in the range, by trying them all.
(define (simplest-by-search x y)
  (let next ((d 1))
    (let ((low (ceiling (* d (- x y)))) (high (floor (* d (+ x y)))))
      (cond ((> low high) (next (+ d 1)))
            ((positive? low) (/ low d))
            (else (/ high d))))))
(test-equal "rationalize agrees with a search through the denominators" '()
  (let next ((n -50) (d 1) (ys '(0 1/1000 1/50 1/7 2/5 3)) (wrong '()))
    (cond ((> n 50) wrong)
          ((> d 9) (next (+ n 1) 1 ys wrong))
          (else
           (let ((x (/ n d)))
             (next n (+ d 1) ys
                   (let check ((ys ys) (wrong wrong))
                     (cond ((null? ys) wrong)
                           ((or (<= (abs x) (car ys))       ; 0 is in the range
                                (= (rationalize x (car ys))
                                   (simplest-by-search x (car ys))))
                            (check (cdr ys) wrong))
                           (else (check (cdr ys)
                                        (cons (list x (car ys)) wrong)))))))))))

;; **Larceny family 8** (`scheme_tests/reports/larceny_triage.md`), moved here
;; from `larceny_families.rs` to sit beside the `rationalize` rows above.
;;
;; R7RS §6.2.6 at the infinities: `(rationalize +inf.0 3)` is `+inf.0`, and
;; `(rationalize 3 +inf.0)` is `0.0` — inexact, because the tolerance is. The
;; exactness is the point of writing these rather than comparing them: an exact
;; `0` would be a different answer. Fixed 2026-08-24.
(test-equal "rationalize at the infinities" '("+inf.0" "0.0" "-inf.0")
  (map written (list (rationalize +inf.0 3) (rationalize 3 +inf.0)
                     (rationalize -inf.0 1))))

;; ── Float predicates ───────────────────────────────────────────────────────

(test-equal "finite?" '(#t #t #t #f #f #f)
  (list (finite? 3) (finite? 3.14) (finite? 1/2)
        (finite? +inf.0) (finite? -inf.0) (finite? +nan.0)))

(test-equal "infinite?" '(#f #f #t #t #f)
  (list (infinite? 3) (infinite? 3.14) (infinite? +inf.0)
        (infinite? -inf.0) (infinite? +nan.0)))

(test-equal "nan?, including the one you have to compute" '(#f #f #f #f #t #t)
  (list (nan? 3) (nan? 3.14) (nan? +inf.0) (nan? -inf.0) (nan? +nan.0)
        (nan? (/ 0.0 0.0))))

;; `6/2` is the interesting one: it simplifies to an exact 3 and so qualifies,
;; where `3.0` and `3/2` do not.
(test-equal "exact-integer?" '(#t #f #f #t)
  (list (exact-integer? 3) (exact-integer? 3.0)
        (exact-integer? 3/2) (exact-integer? 6/2)))

;; ── Complex accessors ──────────────────────────────────────────────────────
;;
;; Exact parts stay exact and inexact parts stay inexact, which is why these
;; are written: `3` and `3.0` are the same point on the line and different
;; numbers here.

(test-equal "real-part" '("3" "3.0" "5" "0" "-2")
  (map written (list (real-part 3+4i) (real-part 3.0+4.0i) (real-part 5)
                     (real-part +i) (real-part -2-3i))))

(test-equal "imag-part, and that a real number has an exact zero one"
  '("4" "4.0" "0" "1" "-3")
  (map written (list (imag-part 3+4i) (imag-part 3.0+4.0i) (imag-part 5)
                     (imag-part +i) (imag-part -2-3i))))

(test-equal "magnitude preserves exact real and Pythagorean results" '("5" "5" "5" "1")
  (map written (list (magnitude 3+4i) (magnitude 5) (magnitude -5) (magnitude +i))))

(test-equal "magnitude preserves exact rational results" '("2/3" "2/3" "1" "0")
  (map written (list (magnitude 2/3) (magnitude -2/3)
                     (magnitude 3/5+4/5i) (magnitude 0))))

(test-equal "magnitude handles the most negative fixnum exactly" '(#t #t)
  (let* ((n (- (expt 2 60))) (result (magnitude n)))
    (list (= result (- n)) (exact? result))))

(test-equal "magnitude preserves huge exact real and complex results" '(#t #t #t #t)
  (let* ((n (expt 2 2000))
         (real (magnitude (- n)))
         (complex (magnitude (make-rectangular (* 3 n) (* 4 n)))))
    (list (= real n) (exact? real) (= complex (* 5 n)) (exact? complex))))

(test-equal "magnitude keeps inexact inputs and irrational results inexact" '(#t #t #t #t)
  (map inexact? (list (magnitude 5.0) (magnitude 3.0+4.0i)
                      (magnitude 1+i) (magnitude 0.0))))

;; A zero imaginary part collapses to a real; a zero real part is elided.
(test-equal "make-rectangular" '("3+4i" "5" "+i" "-2-3i")
  (map written (list (make-rectangular 3 4) (make-rectangular 5 0)
                     (make-rectangular 0 1) (make-rectangular -2 -3))))

;; The `.rs` row accepted `"1"` or `"1.0"` because it could not say "either
;; exactness, but the right number". A value comparison can.
(test-assert "make-polar at angle zero is 1, of whichever exactness"
  (close? (make-polar 1 0) 1))

;; ── Complex equality, printing and angle ───────────────────────────────────
;;
;; From `compliance/numeric_edge_cases.rs` and `compliance/numbers.rs`.

;; `1+0i` reads as the exact real 1, so it equals 1 and 1.0. The `.rs` file had
;; a second test, meant for ordering on complex numbers, that asserted only
;; `(= 1+2i 1+2i)` again; it is the first case here.
(test-equal "= on complex numbers, where a zero imaginary part is real"
  '(#t #f #t #t #t #f)
  (list (= 1+2i 1+2i) (= 1+2i 3+4i) (= 1+0i 1.0) (= 1+0i 1) (= 1.0 1+0i 1)
        (= 1+2i 1.0)))

;; §6.2.6: `(string->number (number->string z))` must be equivalent to `z`,
;; which a complex with a zero real part did not satisfy. R7RS 7.1.1 spells an
;; imaginary part `<sign> <ureal R> i`, so the sign is syntax and not
;; decoration: `number->string` produced `"2.0i"`, which is not a number at
;; all. And a bare `<imaginary R>` reads with an *exact* zero real part, so
;; `+2.0i` cannot stand for `(make-rectangular 0.0 2.0)` — the inexact zero
;; has to be written.
(test-equal "number->string writes an inexact zero real part"
  '("0.0+2.0i" "0.0-2.0i" "0.0+1.0i" "1.0-1.0i")
  (map number->string
       (list (make-rectangular 0.0 2.0) (make-rectangular 0.0 -2.0)
             (make-rectangular 0.0 1.0) (make-rectangular 1.0 -1.0))))

;; An infinite or NaN part formats with its own sign, so it needs the same
;; guard as the pure-imaginary case — it used to concatenate a second `+` and
;; produce `1.0++inf.0i`, which is not a number.
(test-equal "number->string with an infinite imaginary part"
  '("1.0+inf.0i" "0.0+inf.0i")
  (map number->string
       (list (make-rectangular 1.0 +inf.0) (make-rectangular 0.0 +inf.0))))

;; With an *exact* zero real part, which R7RS lets the writer elide. chibi
;; writes it as `0`, which reads back just as well, and Gauche has no
;; mixed-exactness complex numbers to write, so the spelling is Patina's —
;; the same call as "how complex results are written" below. A unit imaginary
;; part is its own case: `+i` reads back *exact*, so collapsing an inexact 1.0
;; to it would lose the inexactness.
(cond-expand (patina) (else (test-skip 1)))
(test-equal "Patina elides an exact zero real part"
  '("+2.0i" "-2.0i" "+1.0i" "+i")
  (map number->string
       (list (make-rectangular 0 2.0) (make-rectangular 0 -2.0)
             (make-rectangular 0 1.0) (make-rectangular 0 1))))

;; An inexact zero *imaginary* part is the mirror image: R7RS §6.2.6 has
;; `(real? -2.5+0.0i)` answer #f, so writing it as a real would name a
;; different number. Gauche reads `1.0+0.0i` as the real 1.0 (registered as
;; latitude: it has no such complex number to keep).
(test-equal "number->string keeps an inexact zero imaginary part" "1.0+0.0i"
  (number->string (string->number "1.0+0.0i")))

;; The round trip R7RS actually requires, across the shapes that exercise each
;; arm above rather than only the easy one.
(test-equal "complex numbers round-trip through number->string"
  '(#t #t #t #t #t #t #t)
  (let ((round-trips? (lambda (z) (equal? z (string->number (number->string z))))))
    (map round-trips?
         (list (make-rectangular 0.0 2.0) (make-rectangular 0 2.0)
               (make-rectangular 1.0 2.0) (make-rectangular 0.0 1.0)
               (make-rectangular 1.0 -1.0) (make-rectangular 1.0 +inf.0)
               (make-rectangular 0.0 +inf.0)))))

;; Family 43: each exact component must use the requested radix, with no
;; radix prefix in the result (R7RS 6.2.7). Check both explicit-radix reads
;; and reads with a single prefix, preserving exactness as well as value.
(define (exact-complex-radix-round-trips? z)
  (let loop ((radices '(2 8 10 16)) (prefixes '("#b" "#o" "#d" "#x")))
    (if (null? radices)
        #t
        (let* ((radix (car radices))
               (text (number->string z radix))
               (plain (string->number text radix))
               (prefixed (string->number (string-append (car prefixes) text))))
          (and (not (char=? (string-ref text 0) #\#))
               (eqv? z plain) (exact? plain)
               (eqv? z prefixed) (exact? prefixed)
               (loop (cdr radices) (cdr prefixes)))))))

;; Exact non-real complex numbers are optional; Gauche has none.
(unless (exact? 1+2i) (test-skip 4))
(test-equal "exact complex radix round-trips preserve signs and unit parts"
  '(#t #t #t #t #t #t #t #t #t #t)
  (map exact-complex-radix-round-trips?
       '(14+15i -14+15i 14-15i -14-15i +15i -15i +i -i 14+i -14-i)))
(test-equal "exact complex radix round-trips preserve rational components"
  '(#t #t #t #t #t)
  (map exact-complex-radix-round-trips?
       '(7/13+11/17i -7/13+11/17i 7/13-11/17i +11/17i -11/17i)))
(test-equal "exact complex radix round-trips preserve bignum components"
  '(#t #t #t)
  (let ((n (+ (expt 2 200) 15)))
    (map exact-complex-radix-round-trips?
         (list (make-rectangular n (- n))
               (make-rectangular (- n) 1)
               (make-rectangular (/ n 13) (/ (- n) 17))))))

(test-equal "the reader shares radix and exactness across complex components"
  '(#t #t #t #t #t)
  (map (lambda (text expected)
         (eqv? (read (open-input-string text)) expected))
       '("#xE+Fi" "#E#X-E/Di" "#X#E1+Fi" "#i#b10+11i" "#o#i-10-11i")
       '(14+15i -14/13i 1+15i 2.0+3.0i -8.0-9.0i)))
(test-equal "complex radix reads reject invalid component digits and syntax"
  '(#f #f #f #f)
  (map string->number '("#b1+2i" "#o1+8i" "#x1/+fi" "#x1+2+3i")))

;; Patina's existing non-decimal restriction for inexact parts is unchanged.
(cond-expand (patina) (else (test-skip 1)))
(test-equal "non-decimal complex formatting still rejects inexact components"
  '(#t #t #t)
  (map (lambda (radix)
         (let loop ((values '(1.0+2i 1+2.0i 1.0+2.0i 0.0+2i 1+0.0i)))
           (or (null? values)
               (and (guard (e (#t #t))
                      (number->string (car values) radix) #f)
                    (loop (cdr values))))))
       '(2 8 16)))

;; `write` must agree with `number->string`; it used to omit the inexact zero
;; too, which is how the `sqrt` inexactness stayed invisible. The `.rs` row
;; compared both against Patina's spelling; agreement is the claim, and it is
;; one every implementation can be asked.
(test-equal "write agrees with number->string on complex numbers" '(#t #t #t #t)
  (map (lambda (z) (string=? (written z) (number->string z)))
       (list (make-rectangular 0.0 2.0) (make-rectangular 0 2.0)
             (make-rectangular 0.0 1.0) (make-rectangular 0 1))))

;; §6.2.6: `angle` of a negative real is pi, and of a positive one zero —
;; inexact, as every implementation here answers even for exact arguments.
;; Bignums reach it through a conversion to a float, so they are cases.
(test-equal "angle of a negative real is pi"
  '(3.141592653589793 3.141592653589793 3.141592653589793 3.141592653589793
    3.141592653589793)
  (list (angle -1.0) (angle -5) (angle -1/2) (angle -inf.0)
        (angle (- (expt 2 5000)))))
(test-equal "angle of a positive real or zero is 0.0" '(0.0 0.0 0.0 0.0 0.0 0.0)
  (list (angle 0.0) (angle 1.0) (angle 5) (angle (expt 2 5000)) (angle +inf.0)
        (angle 0)))
(test-equal "angle of i is pi/2" 1.5707963267948966 (angle +i))

;; `-0.0` is negative by its *sign bit*, not by ordering — `(negative? -0.0)`
;; is #f and must stay so — and asking the ordering question answered 0.0. A
;; real is the complex number with a +0.0 imaginary part, so the answer is
;; `atan2(+0.0, -0.0)`, which IEEE 754 §9.2 makes pi, as C's `carg` and
;; chibi do. Gauche answers 0.0 (registered as spec-silent).
(test-equal "angle of -0.0 is pi" 3.141592653589793 (angle -0.0))
(test-equal "-0.0 is zero and not negative" '(#f #t)
  (list (negative? -0.0) (zero? -0.0)))

;; `+nan.0` used to answer 0.0, and a non-number did too, because the
;; predicate this replaced was documented total. Gauche answers pi for the
;; NaN (registered as spec-silent).
(test-assert "angle of a NaN is a NaN" (nan? (angle +nan.0)))
(test-error "angle of a non-number is an error" #t (angle "x"))

;; ── Trigonometric ──────────────────────────────────────────────────────────

(test-equal "sin, cos and tan at zero" '("0.0" "1.0" "0.0")
  (map written (list (sin 0) (cos 0) (tan 0))))

(test-equal "asin" '("0.0" "1.5707963267948966")     ; the second is pi/2
  (map written (list (asin 0) (asin 1))))

(test-equal "acos" '("0.0" "1.5707963267948966")     ; pi/2 again
  (map written (list (acos 1) (acos 0))))

;; Including the two-argument form, which is the one that knows its quadrant.
(test-equal "atan" '("0.0" "0.7853981633974483" "0.0" "1.5707963267948966")
  (map written (list (atan 0) (atan 1) (atan 0 1) (atan 1 0))))

;; ── Exponential and logarithmic ────────────────────────────────────────────

(test-equal "exp" '("1.0" "2.718281828459045")
  (map written (list (exp 0) (exp 1))))

;; Two-argument `log` takes a base, so these are log_2(8) and log_10(100).
(test-equal "log, including the two-argument form" '("0.0" "1.0" "3.0" "2.0")
  (map written (list (log 1) (log 2.718281828459045) (log 8 2) (log 100 10))))

;; ── Complex results from real arguments ────────────────────────────────────
;;
(test-equal "sqrt of a negative, and both branch cuts" '(#t #t #t #t #t #t)
  (map close? (list (sqrt -1) (sqrt -1.0)
                    (sqrt -1.0-0.0i)   ; approaching the cut from below
                    (sqrt -1.0+0.0i)   ; and from above
                    (inexact (sqrt -1)) (sqrt 2+2i))
       (list +i +i +i +i +i 1.5537739740300374+0.6435942529055827i)))

;; The six rows below replace substring assertions. Each `.rs` row checked
;; that the printed form contained a `+`, an `i`, or two or three digits —
;; which `"+inf.0"` would also satisfy. The identities are exact, so the
;; values can simply be named.
(test-assert "exp of i is cos 1 + i sin 1"
  (let ((z (exp 0+1i)))
    (and (close? (real-part z) (cos 1)) (close? (imag-part z) (sin 1)))))

(test-assert "log of -1 is i*pi"
  (let ((z (log -1)))
    (and (close? (real-part z) 0) (close? (imag-part z) (atan 0 -1)))))

(test-assert "sin of i is i*sinh 1"
  (let ((z (sin 0+1i)))
    (and (close? (real-part z) 0)
         (close? (imag-part z) (/ (- (exp 1) (exp -1)) 2)))))

(test-assert "cos of i is cosh 1"
  (close? (real-part (cos 0+1i)) (/ (+ (exp 1) (exp -1)) 2)))

;; asin of a real greater than 1 leaves the real line: pi/2 - i*arcosh(2), and
;; arcosh(2) is ln(2+sqrt 3), which is portable arithmetic rather than a
;; constant to paste. Named rather than asserted to be merely non-zero: "not
;; close to 0" is satisfied by any wrong value, and by +nan.0, since `close?`
;; answers #f there and the `not` then passes the row.
(test-assert "asin of 2 is pi/2 minus i arcosh 2"
  (let ((z (asin 2)))
    (and (close? (real-part z) (/ (atan 0 -1) 2))
         (close? (imag-part z) (- (log (+ 2 (sqrt 3))))))))

;; `(atan 0+1i)` is a pole of the principal branch, where R7RS defines no
;; value. Measured 2026-09-07, the four implementations do four things:
;;
;;   patina   0.0+inf.0i
;;   Gauche   +nan.0+inf.0i
;;   Chez     raises — "Exception in atan: undefined for 0+1i"
;;   chibi    **segfaults** — exit 139, not a catchable error
;;
;; chibi's answer is why this row is scoped, and its crash is *not* about the
;; pole: `(atan 0+2i)` is an ordinary point and crashes too. The trigger is an
;; exact complex with an exact zero real part — `0+1i`, `0-1i`, `0+2i`, `0+3i`,
;; `(make-rectangular 0 2)` all die, while `1+1i`, `2+0i` and the inexact
;; `0.0+2.0i` all answer normally. Reproduced on chibi's master at
;; 0.12-201-g6991e209, not only on the 0.12 release. Tracked in issue #227 and
;; filed upstream as ashinn/chibi-scheme#1197, where it was **fixed 2026-09-09**
;; by commit cd989e2e4439, "account for normalization to non-complex in
;; sexp_complex_atan" (bignum.c). The scope stays until the chibi the lane runs
;; carries that fix — 0.12.0 as installed does not — and comes off when it does,
;; at which point chibi arbitrates a 37th row here.
;;
;; Without the skip it takes the whole file down and chibi reports nothing at
;; all, because SRFI 64's summary only prints at `test-end` and never arrives —
;; 36 passing rows lost to one that asserts almost nothing. A **reported skip**
;; rather than a bare `cond-expand` so the row cannot vanish quietly, and
;; verified that `test-skip` prevents *evaluation* rather than merely discarding
;; the result, which is the property this depends on.
;;
;; The `.rs` row asserted only that the call returned. Since this one is scoped
;; to Patina anyway, it can name our answer instead — a scope, a register entry
;; and an upstream report have all been spent on this row, and `#t` would be
;; satisfied by any regression that still returned something.
(cond-expand (patina) (else (test-skip 1)))
(test-equal "atan of i is our 0.0+inf.0i" "0.0+inf.0i" (written (atan 0+1i)))

;; ── Complex arithmetic ─────────────────────────────────────────────────────
;;
;; Moved from `crates/patina-tests/tests/complex_numbers.rs` (#193 Phase 2),
;; which is deleted. It built a `TreeWalkInterpreter` by hand for every one of
;; its 25 tests, so none had run on the VM, and it compared printed text.
;; Here arithmetic is compared as numbers — `equal?` where every result is a
;; non-real complex, `=` where a result collapses to a real, since Gauche has
;; no exact complex numbers and answers 0.0 where the rest answer 0 — and the
;; two claims that are *not* about value get rows of their own: that a zero
;; imaginary part leaves an exact real, and how Patina writes the results.

(test-equal "complex addition and subtraction"
  '(4+6i 3+2i 6+6i 8+4i 12+3i 3+4i 3+4i 3+4i)
  (list (+ 1+2i 3+4i) (+ 5+3i -2-1i) (+ 1+1i 2+2i 3+3i)
        (+ 3+4i 5) (+ 10 2+3i) (- 5+7i 2+3i)
        (+ 0 3+4i) (+ 3+4i 0)))

(test-equal "complex multiplication and negation"
  '(5+i 4+6i 3+6i -3-4i 5-2i -i +2i -2i +12i)
  (list (* 2+3i 1-1i) (* 2+3i 2) (* 3 1+2i)
        (- 3+4i) (- -5+2i) (- +i)
        (* 1+1i 1+1i) (* 1-1i 1-1i)
        (* (+ 1+i 2+2i) (- 3+3i 1+1i))))

;; Results whose imaginary part cancels, compared as numbers.
(test-equal "products and differences that cancel to reals"
  '(#t #t #t #t #t #t #t #t)
  (map = (list (* 1+i 1-i) (* +i +i) (* -i -i) (* (* +i +i) +i)
               (* (* +i +i) (* +i +i)) (* 3+4i 3-4i)
               (- 10+5i 10+5i) (+ 3+4i -3-4i))
       '(2 -1 -1 -i 1 25 0 0)))

;; With exact parts, a zero imaginary part leaves an exact *real*: R7RS
;; §6.2.6 has `(real? -2.5+0i)` answer #t. Gauche has no exact complex
;; numbers, so its results are inexact (registered as latitude).
(test-equal "an exact complex whose imaginary part cancels is an exact real"
  '((#t #t) (#t #t) (#t #t) (#t #t) (#t #t))
  (map (lambda (x) (list (real? x) (exact? x)))
       (list (* 1+i 1-i) (* +i +i) (- 10+5i 10+5i) (* 3+4i 3-4i) (* 0 3+4i))))

;; The algebra holds: a difference of squares, distribution, association.
(test-equal "complex arithmetic obeys the field identities" '(#t #t #t)
  (let ((z 3+4i) (w 1+2i) (a 2+3i) (b 1+1i) (c 4-2i))
    (list (= (* (- z w) (+ z w)) (- (* z z) (* w w)))
          (= (* a (+ b c)) (+ (* a b) (* a c)))
          (= (* (* 1+2i 3-1i) 2+2i) (* 1+2i (* 3-1i 2+2i))))))

;; Iterations that stay complex, or pass through the reals and back.
(test-equal "iterated complex arithmetic" '(#t #t #t #t #t #t #t #t #t)
  (let ()
    (define (complex-fib n a b)
      (if (= n 0) a (if (= n 1) b (complex-fib (- n 1) b (+ a b)))))
    (define (julia z c n)
      (if (= n 0) z (julia (+ (* z z) c) c (- n 1))))
    (map = (list (complex-fib 0 0+0i 0+1i) (complex-fib 1 0+0i 0+1i)
                 (complex-fib 3 0+0i 0+1i) (complex-fib 5 0+0i 0+1i)
                 (complex-fib 2 1+1i 1-1i) (complex-fib 5 1+1i 1-1i)
                 (julia 2+0i 0+0i 1) (julia 2+0i 0+0i 2) (julia 0+1i 0+0i 1))
         '(0 +i +2i +5i 2 8-2i 4 16 -1))))

;; Literal syntax with inexact and rational parts, and in polar form.
(test-equal "complex literals with inexact and rational parts"
  '(3.5 2.7 1.0 -0.5 #t #t)
  (list (real-part 3.5+2.7i) (imag-part 3.5+2.7i)
        (real-part 1.0-0.5i) (imag-part 1.0-0.5i)
        (= (real-part 1/2+3/4i) 1/2) (= (imag-part 1/2+3/4i) 3/4)))

(test-equal "polar literals" '(#t #t #t)
  (let ((close? (lambda (a b) (< (abs (- a b)) 1e-4))))
    (list (close? (real-part 1@0) 1)
          (close? (imag-part 1@1.5708) 1)
          (close? (magnitude (+ 1 (+ -0.5+0.866i -0.5-0.866i))) 0))))

;; How Patina writes these results — the elided unit and zero parts, and the
;; collapse to a plain real. R7RS leaves the spelling to the writer, and the
;; oracles elide differently (see "make-rectangular" above), so this row is
;; Patina's.
(cond-expand (patina) (else (test-skip 1)))
(test-equal "how complex results are written"
  '("-1-i" "+i" "-i" "+5i" "-3i" "3+i" "5-i" "3.5+2.7i" "1.0-0.5i"
    "+2i" "-2i" "+12i" "8-2i" "0" "25")
  (map written (list -1-1i +i -i +5i -3i 3+i 5-i 3.5+2.7i 1.0-0.5i
                     (* 1+1i 1+1i) (* 1-1i 1-1i) (* (+ 1+i 2+2i) (- 3+3i 1+1i))
                     8-2i (- 10+5i 10+5i) (* 3+4i 3-4i))))

;; #369: one scanner records the grammar before any numeric conversion. The
;; decimal exponent sign belongs to that real component, not to the split
;; between real and imaginary parts. The frontend tests also cover positions,
;; streamed tokens, conversion limits, and the SRFI 169 extension from #364.
(test-equal "signed exponents belong to their complex components"
  '(#t #t #t #t #t #t)
  (let ((texts '("1e-2+3e+4i" "1E+2-2E-1i" "#i1e-2+i"))
        (expected '(0.01+30000.0i 100.0-0.2i 0.01+1.0i)))
    (append (map = (map string->number texts) expected)
            (map = (map (lambda (s) (read (open-input-string s))) texts) expected))))

(unless (exact? 1+2i) (test-skip 1))
(test-equal "exact complex decimal components are converted from their digits"
  '(#t #t #t #t)
  (map (lambda (n) (and (exact? n) (= n 1/100+3/4i)))
       (list (string->number "#e1e-2+0.75i")
             (string->number "#e1e-2+7.5e-1i")
             (read (open-input-string "#e1e-2+0.75i"))
             (read (open-input-string "#e1e-2+7.5e-1i")))))

;; R7RS 7.1.1 defines <infnan> and polar syntax for every radix. Chibi 0.12
;; rejects the non-decimal forms; Gauche 0.9.15 accepts them (register below).
(test-equal "infinity and NaN syntax works in every radix"
  '(#t #t #t #t)
  (map (lambda (radix)
         (let ((p (string->number "+inf.0" radix))
               (n (string->number "-inf.0" radix))
               (nan (string->number "+NaN.0" radix)))
           (and p n nan (infinite? p) (positive? p)
                (infinite? n) (negative? n) (nan? nan))))
       '(2 8 10 16)))
(test-equal "non-decimal complex components accept infinity and NaN"
  '(#t #t #t)
  (let ((z (string->number "#x+inf.0+ai"))
        (w (string->number "#b1+nan.0i"))
        (v (read (open-input-string "#o+inf.0i"))))
    (list (and z (infinite? (real-part z)) (= (imag-part z) 10))
          (and w (= (real-part w) 1) (nan? (imag-part w)))
          (infinite? (imag-part v)))))
(test-equal "non-decimal polar literals share a radix"
  '(#t #t #t)
  (map (lambda (text expected)
         (let ((n (string->number text))) (and n (close? n expected))))
       '("#b10@1" "#o10@1" "#x10@1")
       (list (make-polar 2 1) (make-polar 8 1) (make-polar 16 1))))

;; Preserve a known exact zero angle before inexact coercion. This follows
;; Chibi; Gauche instead makes all polar results inexact. An inexact zero
;; angle retains the inexact imaginary zero, including its sign.
(test-equal "an exact zero polar angle preserves the magnitude"
  '(#t #t #t #t #t)
  (map eqv? (map string->number '("1@0" "1/2@0" "1.0@0" "#i1@0" "-0.0@0"))
       '(1 1/2 1.0 1.0 -0.0)))
(test-equal "an inexact zero polar angle retains its imaginary zero"
  '(#f #f -inf.0)
  (list (real? (string->number "1@0.0"))
        (real? (string->number "1@-0.0"))
        (/ 1.0 (imag-part (string->number "1@-0.0")))))
(unless (exact? 1+2i) (test-skip 1))
(test-equal "polar exactness prefixes are honored"
  '(#t #t #f)
  (let ((n (string->number "#e1@2")))
    (list (and n (exact? n) (close? n (make-polar 1 2)))
          (eqv? 1 (string->number "#e1@0.0"))
          (string->number "#e1@+inf.0"))))

(test-equal "number grammar rejects signed denominators and duplicate prefixes"
  '(#f #f #f #f #f #f)
  (map string->number '("1/-2" "1/+2" "#x#x1" "#d#b1" "#e#i1" "#i#i1")))
(test-equal "zero denominators in complex components return false"
  '(#f #f #f #f #f #f)
  (map string->number '("1/0" "1/0+2i" "1+2/0i" "+1/0i" "1@1/0" "1/0@1")))
(test-equal "zero denominators in complex components raise read errors"
  '(#t #t #t #t)
  (map (lambda (text)
         (guard (e ((read-error? e) #t) (else #f))
           (read (open-input-string text)) #f))
       '("#d1/0+2i" "#d1+2/0i" "#d1@1/0" "#d1/0@1")))

;; ── Small parts, NaNs, and numbers beyond the flonums ──────────────────────
;;
;; #1319, #1320, #1324, #1337, #1365 and #1393. A result is compared by its
;; size here: `close?` takes any two small numbers for the same.
(define (near? x y) (<= (abs (- x y)) (* 1e-14 (abs y))))
(define (parts-near? z re im)
  (and (near? (real-part z) re) (near? (imag-part z) im)))
(define (raises? thunk) (guard (e (#t #t)) (thunk) #f))

;; Patina made a number real when its imaginary part was below 1e-15, next to
;; a real part however small.
(test-equal "a small imaginary part is kept" '(#t #t #t #t #t #t)
  (let ((r (sqrt (make-rectangular 0. 1e-40))))
    (list (parts-near? r 7.071067811865475e-21 7.071067811865475e-21)
          (near? (imag-part (* r r)) 1e-40)
          (near? (magnitude (make-polar 1e-20 1)) 1e-20)
          (parts-near? (log (make-rectangular 1. 1e-20)) 0 1e-20)
          (parts-near? (exp (make-rectangular 0. 1e-300)) 1 1e-300)
          (parts-near? (cos (make-rectangular .5 1e-20))
                       0.8775825618903728 -4.79425538604203e-21))))
(test-equal "the root of a number next to the negative axis" '(#t #t)
  (list (parts-near? (sqrt (make-rectangular -1. 1e-20)) 5e-21 1)
        (parts-near? (sqrt (make-rectangular -1. -1e-20)) 5e-21 -1)))
;; Half of the smallest flonum is 0, and 4 times 1e308 an infinity.
(test-equal "sqrt and atan of complex numbers at the ends of the flonums" '(#t #t #t #t #t #t #t)
  (let ((least (inexact (expt 2 -1074))) (root (inexact (expt 2 -537))))
    (list (parts-near? (sqrt (make-rectangular 0. least))
                       (* root (sqrt .5)) (* root (sqrt .5)))
          (parts-near? (sqrt (make-rectangular (- (* 3 least)) (* 4 least))) root (* 2 root))
          (parts-near? (asin (make-rectangular 1. least)) 1.5707963267948966 root)
          (parts-near? (atan (make-rectangular .5 1e308)) 1.5707963267948966 1e-308)
          (parts-near? (atan (make-rectangular .5 -1e308)) 1.5707963267948966 -1e-308)
          (parts-near? (atan (make-rectangular 1e-200 1.))
                       0.7853981633974483 230.60508288968455)
          (parts-near? (atan (make-rectangular 1e-160 -1.))
                       0.7853981633974483 -184.55338102980363))))
(test-equal "asin, acos and atan of a complex number near the axis or far away"
  '(#t #t #t #t #t #t #t)
  (list (parts-near? (asin (make-rectangular .5 1e-20))
                     0.5235987755982989 1.1547005383792516e-20)
        (parts-near? (acos (make-rectangular .5 1e-20))
                     1.0471975511965979 -1.1547005383792516e-20)
        (parts-near? (atan (make-rectangular .5 1e-20)) 0.4636476090008061 8e-21)
        (parts-near? (asin (make-rectangular 1e-20 1e-20)) 1e-20 1e-20)
        (parts-near? (asin (make-rectangular -1e8 1.))
                     -1.5707963167948966 19.11382792451231)
        (parts-near? (acos (make-rectangular 1e8 1.)) 1e-8 -19.11382792451231)
        (parts-near? (asin (make-rectangular 1e200 1e200))
                     0.7853981633974483 461.55673936964905)))
(test-equal "magnitude where the squares are no flonums" '(#t #t)
  (list (near? (magnitude (make-rectangular 3e200 4e200)) 5e200)
        (near? (magnitude (make-rectangular 3e-200 4e-200)) 5e-200)))

;; One part of a complex number says nothing about the other.
(test-equal "a NaN in one part leaves the other part" '(3. -1. 2. .5 0. #t)
  (let* ((z (make-rectangular 1. +nan.0))
         (all (list (+ z 2.) (- z 2.) (* z 2.) (/ z 2.) (- z z))))
    (append (map real-part all)
            (list (not (memv #f (map (lambda (z) (nan? (imag-part z))) all)))))))
(test-equal "a complex number with a NaN in it is in no order" '(#t #t #t)
  (let ((z (make-rectangular 1. +nan.0)))
    (list (raises? (lambda () (< z 1))) (raises? (lambda () (>= 1. z)))
          (raises? (lambda () (max z 1))))))
(test-equal "a complex number over zero is infinite in both parts"
  '(+inf.0 -inf.0 +inf.0 -inf.0)
  (let ((a (/ (make-rectangular 1. -2.) 0.)) (b (/ (make-rectangular 1 -2) 0.)))
    (list (real-part a) (imag-part a) (real-part b) (imag-part b))))

;; "It is an error" (§6.2.6), so an implementation may answer; but a wrong
;; operand that is let through turns up somewhere else.
(test-equal "arithmetic refuses what is no number, beside a NaN too"
  '(#t #t #t #t #t #t #t #t #t)
  (map raises?
       (list (lambda () (+ +nan.0 'a)) (lambda () (- 'a +nan.0))
             (lambda () (* +nan.0 "1")) (lambda () (/ +nan.0 'a))
             (lambda () (/ 'a 0.)) (lambda () (min 'a +nan.0))
             (lambda () (lcm 0 4 'a)) (lambda () (lcm 0 4. 2.5))
             (lambda () (make-rectangular 'a 0)))))
(test-equal "a comparison refuses what is no number, beside a NaN too"
  '(#t #t #t #t #t)
  (map raises?
       (list (lambda () (= +nan.0 'a)) (lambda () (= 1+2i 'a))
             (lambda () (< +nan.0 'a)) (lambda () (> 'a +nan.0))
             (lambda () (max +nan.0 'a)))))
(test-equal "lcm with a zero among its arguments is zero" '(0 0. 0.)
  (list (lcm 0 4 6) (lcm 0 4.) (lcm 4 0. 3)))

;; pi/2 is where both formulas cross the line; `(asin x)` for x above 1 is
;; pi/2 - i*arcosh(x), and arcosh(1e8) is log(2e8) in all the digits there are.
(test-equal "asin and acos of large real numbers, up to the infinities"
  '(#t #t #t #t #t #t -inf.0 +inf.0 +inf.0 -inf.0 #t)
  (let* ((pi (acos -1)) (l (log 2e8))
         (at-infinity (append (map asin '(+inf.0 -inf.0)) (map acos '(+inf.0 -inf.0)))))
    (append (list (parts-near? (acos 1e8) 0 l) (parts-near? (acos -1e8) pi (- l))
                  (parts-near? (asin 1e8) (/ pi 2) (- l))
                  (parts-near? (asin -1e8) (/ pi -2) l)
                  (parts-near? (acos 1e5) 0 12.206072645505174)
                  (parts-near? (asin 1e300) (/ pi 2) (- (log 2e300))))
            (map imag-part at-infinity)
            (list (equal? '(#t #t #t #t)
                          (map near? (map real-part at-infinity)
                               (list (/ pi 2) (/ pi -2) 0 pi)))))))

;; An exact number that no flonum is near has a logarithm and a root that are.
(define googols (expt 10 400))
(test-equal "log of an exact number that is no flonum's size" '(#t #t #t #t #t #t)
  (let ((ten (log 10)))
    (list (near? (log googols) (* 400 ten)) (near? (log googols 10) 400)
          (parts-near? (log (- googols)) (* 400 ten) (acos -1))
          (near? (log (/ 1 googols)) (* -400 ten))
          (near? (log (/ 1 (+ 1 (expt 10 320)))) (* -320 ten))
          (near? (log (/ (+ 1 googols) (* 2 googols))) (- (log 2))))))
(test-equal "sqrt of an exact number that is no flonum's size" '(#t #t #t #t #t #t #t)
  (list (near? (sqrt (+ googols 1)) 1e200)
        (near? (sqrt (* 2 (expt 10 616))) 1.4142135623730951e308)
        (near? (imag-part (sqrt (- (+ googols 1)))) 1e200)
        (= (sqrt (* 2 (expt 10 620))) +inf.0)
        (near? (sqrt (/ 1 (+ googols 1))) 1e-200)
        (near? (sqrt (/ 1 (+ 1 (expt 10 320)))) 1e-160)
        (near? (imag-part (sqrt (/ -1 (+ googols 1)))) 1e-200)))

;; The formula divides by c² + d², which is 0 or an infinity here (#1526).
(define (over a b c d) (/ (make-rectangular a b) (make-rectangular c d)))
(test-equal "division by a very large or a very small complex number"
  '(#t #t #t #t #t #t)
  (list (parts-near? (/ 1. (make-rectangular 1e-200 1e-200)) 5e199 -5e199)
        (parts-near? (/ (make-rectangular 1e200 1e200)) 5e-201 -5e-201)
        (= (over 1e200 1e200 1e200 1e200) 1) (= (over 1e-200 1e-200 1e-200 1e-200) 1)
        (parts-near? (over 3e-200 4e-200 1e-200 2e-200) 2.2 -.4)
        (parts-near? (/ -1 (make-rectangular 0. 1e-200)) 0 1e200)))
(test-equal "division where only one of the products is out of range"
  '(#t #t #t #t)
  (let ((least (inexact (expt 2 -1074))))
    (list (parts-near? (over 1e-100 2e-250 1e-100 1e-250) 1 1e-150)
          (parts-near? (over 1.5e308 1.5e308 1.5e308 -1.5e308) 0 1)
          (parts-near? (/ 1e308 (make-rectangular 1e-160 1e154)) 1e-160 -1e154)
          (parts-near? (over least least least .5) (* 2 least) (* -2 least)))))
(test-equal "a quotient that is itself out of range" '(+inf.0 -inf.0 0.)
  (let ((large (/ 1e200 (make-rectangular 1e-200 1e-200))))
    (list (real-part large) (imag-part large)
          (magnitude (/ 1e-200 (make-rectangular 1e200 1e200))))))
(test-equal "a number over an infinite complex number is zero" '(#t #t #t #t)
  (list (= 0 (/ 1. (make-rectangular 1. +inf.0)))
        (= 0 (over 1 2 -inf.0 +inf.0))
        (nan? (over 1. 2. +nan.0 1e200))
        (nan? (over +inf.0 1. +inf.0 1.))))
(test-equal "an exact number beyond the flonums over a complex number" '(#t #t #t #t)
  (list (parts-near? (/ googols (make-rectangular 1e200 1e200)) 5e199 -5e199)
        (parts-near? (/ (/ 1 googols) (make-rectangular 1e-200 1e-200)) 5e-201 -5e-201)
        (= 1 (over googols 1. googols 1.))
        ;; Seconds, if all of its digits were worked with.
        (let ((n (expt 3 300000))) (= 3 (over (* 3 n) 2. n 1.)))))
(test-equal "the zero in a quotient keeps its sign" '("-0.0" "-0.0")
  (map (lambda (d) (written (real-part (/ -1. (make-rectangular 0. d))))) '(2. 1e-200)))

;; `real?` said yes to these, and everything that wants a real number no.
(test-equal "a number written with an exact zero as its imaginary part is real"
  '(1 1/2 -3 0 1 1. 0. #t #f #t 6 (1 2))
  (let ((one (string->number "1+0i")))
    (append (map string->number
                 '("1+0i" "1/2-0i" "-3+0/5i" "+0i" "#e1+0.0i" "#i1+0i" "#i+0i"))
            (list (< one 2) (even? one) (eqv? 1 (exact (string->number "1+0.0i")))
                  (vector-ref (vector 5 6) one) (memv one '(0 1 2))))))

(test-equal "a power of an exact complex number is exact"
  '(-1 #t #t #t #t)
  (list (expt +i 2) (eqv? (expt 1+i 2) +2i) (eqv? (expt 1+2i -1) 1/5-2/5i)
        (eqv? (expt 1/2+1/3i 3) -1/24+23/108i) (eqv? (expt -i (+ 1 (expt 2 80))) -i)))
;; An exact power that is too long to have is no infinity and no 0.0. chibi
;; and Gauche work on some of these until they are stopped, so they do not get
;; to see them.
(cond-expand (patina) (else (test-skip 1)))
(test-equal "a power that no memory holds is an error" '(#t #t #t #t #t)
  (map raises?
       (list (lambda () (expt 2 (expt 2 32))) (lambda () (expt 3 (expt 10 30)))
             (lambda () (expt 1/2 (expt 2 40))) (lambda () (expt googols (expt 2 31)))
             (lambda () (expt 2 (- (expt 2 40)))))))

(test-end)
