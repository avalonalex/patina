//! Numeric operations for the Heap
//!
//! This module contains all numeric operations that work directly on TaggedValues.
//! Each method operates on a heap number's cases (`HeapNumber`: BigInt, Rational, Real, Complex)
//! directly, with inline fixnum fast paths. It computes with `num-bigint`'s
//! values, copying a bignum's digits out of its object and a result's into a
//! new one: no such value is in the heap (`heap/block_bignums.rs`).
//!
//! Operations include:
//! - Basic arithmetic: add, sub, mul, div, neg
//! - Integer division: quotient, remainder, modulo, floor-quotient, floor-remainder
//! - Comparisons: =, <, <=, >, >=
//! - Complex number operations: real-part, imag-part, magnitude, angle, make-rectangular, make-polar
//! - Number theory: numerator, denominator, exact, inexact, gcd, lcm
//! - Rounding: floor, ceiling, truncate, round
//! - Transcendentals: sin, cos, tan, asin, acos, atan, atan2, exp, log, sqrt, expt

use super::Heap;
use super::block_numbers::HeapNumber;
use crate::numeric::NumericError;
use crate::tagged_value::TaggedValue;
use num_bigint::{BigInt, BigUint};
use num_complex::Complex64;
use num_rational::BigRational;
use num_traits::{FromPrimitive, One, Pow, Signed, ToPrimitive, Zero};
use std::f64::consts::{FRAC_PI_2, LN_2, PI};

// =============================================================================
// Private Data Types
// =============================================================================

/// Extracted numeric data from a TaggedValue (non-complex only).
/// Used for type dispatch in arithmetic operations.
enum NumData {
    Fixnum(i64),
    BigInt(BigInt),
    Rational(BigRational),
    Real(f64),
}

// =============================================================================
// Free Helper Functions
// =============================================================================

/// Return a rational square root only when both integer roots are exact.
/// Testing with integer arithmetic avoids rounding a nearby nonsquare (or
/// overflowing a large square) through f64 before deciding exactness.
fn exact_rational_sqrt(value: &BigRational) -> Option<BigRational> {
    if value.is_negative() {
        return None;
    }
    let numer = value.numer().sqrt();
    if &numer * &numer != *value.numer() {
        return None;
    }
    let denom = value.denom().sqrt();
    if &denom * &denom != *value.denom() {
        return None;
    }
    Some(BigRational::new(numer, denom))
}

/// Principal root of an exact complex number, if its components are rational.
fn exact_complex_sqrt(
    real: &BigRational,
    imag: &BigRational,
) -> Option<(BigRational, BigRational)> {
    if imag.is_zero() {
        let root = exact_rational_sqrt(&real.abs())?;
        return Some(if real.is_negative() {
            (BigRational::zero(), root)
        } else {
            (root, BigRational::zero())
        });
    }
    let magnitude = exact_rational_sqrt(&(real * real + imag * imag))?;
    let real_root = exact_rational_sqrt(&((&magnitude + real) / BigInt::from(2)))?;
    let imag_root = exact_rational_sqrt(&((magnitude - real) / BigInt::from(2)))?;
    Some((
        real_root,
        if imag.is_negative() {
            -imag_root
        } else {
            imag_root
        },
    ))
}

/// GCD for i64 using Euclidean algorithm
#[inline]
fn gcd_i64(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a.abs()
}

/// The least common multiple of `args`, fixnums all, or `None` where a step
/// of it does not fit an `i64`.
fn lcm_fixnums(args: &[TaggedValue]) -> Option<i64> {
    args.iter().try_fold(1i64, |lcm, arg| {
        let n = arg.as_fixnum_unchecked().abs();
        if n == 0 || lcm == 0 {
            return Some(0);
        }
        lcm.checked_mul(n / gcd_i64(lcm, n))
    })
}

/// GCD for BigInt using Euclidean algorithm
fn gcd_bigint(a: &BigInt, b: &BigInt) -> BigInt {
    let mut a = a.abs();
    let mut b = b.abs();
    while !b.is_zero() {
        let t = b.clone();
        b = &a % &b;
        a = t;
    }
    a
}

/// Floor division for BigInt
fn floor_div_bigint(a: &BigInt, b: &BigInt) -> BigInt {
    let q = a / b;
    let r = a % b;
    if !r.is_zero() && r.sign() != b.sign() {
        q - 1
    } else {
        q
    }
}

/// The most bits that a power of exact numbers may have, about: `expt`
/// refuses a longer one ([`NumericError::TooLarge`]), where the memory for it
/// would run out or the program would not come back (#1393).
const LONGEST_POWER: u64 = 1 << 32;

/// acosh of `x`, at least 1. `f64::acosh` adds two numbers as large as `x`,
/// which overflows, and takes the logarithm of a sum near 1, which loses the
/// digits of an `x` near 1.
fn acosh(x: f64) -> f64 {
    // From here on `x * x - 1` is `x * x`.
    if x >= f64::from(1 << 28) {
        return x.ln() + LN_2;
    }
    let above_one = x - 1.0;
    (above_one + (above_one * (above_one + 2.0)).sqrt()).ln_1p()
}

// The root and the inverse functions of a complex number `z` that is off the
// real axis. `Complex64`'s root goes by the angle of `z`, whose cosine has no
// right digit near the negative axis, and its others are the formulas of R7RS
// §6.2.6 as they stand, which subtract numbers that are almost the same where
// `z` is large or near the axis. These are Kahan's ("Branch Cuts for Complex
// Elementary Functions", 1987), which do neither (#1319, #1324).

fn complex_sqrt(z: Complex64) -> Complex64 {
    if z.im.is_infinite() {
        return Complex64::new(f64::INFINITY, z.im);
    }
    // Among the smallest flonums half of a part may be 0: so the root of
    // 2¹⁰⁸·z, over 2⁵⁴.
    if z.re.abs().max(z.im.abs()) < f64::MIN_POSITIVE {
        let up = f64::from(1 << 27);
        return complex_sqrt(z * up * up * up * up) / up / up;
    }
    // The larger part, and from it the other, since 2·re·im is `z.im`.
    let larger = (z.re.abs() / 2.0 + z.re.hypot(z.im) / 2.0).sqrt();
    let smaller = z.im.abs() / larger / 2.0;
    if z.re >= 0.0 {
        Complex64::new(larger, smaller.copysign(z.im))
    } else {
        Complex64::new(smaller, larger.copysign(z.im))
    }
}

fn complex_asin(z: Complex64) -> Complex64 {
    let (below, above) = (complex_sqrt(1.0 - z), complex_sqrt(1.0 + z));
    Complex64::new(
        z.re.atan2((below * above).re),
        (below.conj() * above).im.asinh(),
    )
}

fn complex_acos(z: Complex64) -> Complex64 {
    let (below, above) = (complex_sqrt(1.0 - z), complex_sqrt(1.0 + z));
    Complex64::new(
        2.0 * below.re.atan2(above.re),
        (above.conj() * below).im.asinh(),
    )
}

/// The real part is a difference of two angles, and right as it is.
fn complex_atan(z: Complex64) -> Complex64 {
    let height = z.im.abs();
    let distance = z.re.hypot(1.0 - height);
    // ln(1 + 4·height/distance²)/4, where the square may be out of range:
    // next to i or -i that is ln(2/distance)/2.
    let im = if distance < 1e-150 {
        (LN_2 - distance.ln()) / 2.0
    } else {
        (height / distance * 4.0 / distance).ln_1p() / 4.0
    };
    Complex64::new(z.atan().re, im.copysign(z.im))
}

/// The first 128 bits of `n`, not 0, and the power of two that is left out:
/// `n` is about the one times 2 to the other.
fn leading_bits(n: &BigUint) -> (BigUint, i64) {
    let rest = n.bits() as i64 - 128;
    let bits = if rest > 0 { n >> rest } else { n << -rest };
    (bits, rest)
}

/// `x`, not 0, as m·2ᵏ, with |m| between 1/2 and 4 and `k` even.
#[cold]
fn mantissa_and_exponent(x: &BigRational) -> (f64, i64) {
    let (numer, over) = leading_bits(x.numer().magnitude());
    let (denom, under) = leading_bits(x.denom().magnitude());
    // Two integers of the same length, so the quotient is near 1.
    let quotient = BigRational::new_raw(numer.into(), denom.into());
    let mut m = quotient.to_f64().unwrap_or(f64::NAN);
    let mut k = over - under;
    if k % 2 != 0 {
        m *= 2.0;
        k -= 1;
    }
    (if x.is_negative() { -m } else { m }, k)
}

/// Checked integer power for i64
fn checked_pow_i64(base: i64, exp: u64) -> Option<i64> {
    if exp > 62 {
        return None;
    }
    let mut result: i64 = 1;
    let mut b = base;
    let mut e = exp;
    while e > 0 {
        if e & 1 == 1 {
            result = result.checked_mul(b)?;
        }
        e >>= 1;
        if e > 0 {
            b = b.checked_mul(b)?;
        }
    }
    Some(result)
}

/// Floor for BigRational
fn floor_rational(r: &BigRational) -> BigInt {
    if r.is_integer() {
        r.numer().clone()
    } else if r.is_negative() {
        r.numer() / r.denom() - 1
    } else {
        r.numer() / r.denom()
    }
}

/// Ceiling for BigRational
fn ceiling_rational(r: &BigRational) -> BigInt {
    if r.is_integer() {
        r.numer().clone()
    } else if r.is_positive() {
        r.numer() / r.denom() + 1
    } else {
        r.numer() / r.denom()
    }
}

/// Round for BigRational (banker's rounding - ties to even)
fn round_rational(r: &BigRational) -> BigInt {
    let floored = floor_rational(r);
    let frac = r - BigRational::from(floored.clone());
    let half = BigRational::new(BigInt::from(1), BigInt::from(2));
    if frac < half {
        floored
    } else if frac > half {
        floored + 1
    } else {
        // Exactly half - round to even
        if &floored % 2 == BigInt::zero() {
            floored
        } else {
            floored + 1
        }
    }
}

/// Decode f64 into mantissa, exponent, and sign (for float→rational conversion)
fn decode_float(f: f64) -> (u64, i32, i32) {
    if f == 0.0 {
        return (0, 0, if f.is_sign_negative() { -1 } else { 1 });
    }
    let bits = f.to_bits();
    let sign = if (bits >> 63) != 0 { -1 } else { 1 };
    let exponent_bits = ((bits >> 52) & 0x7FF) as i32;
    let mantissa_bits = bits & 0x000F_FFFF_FFFF_FFFF;
    if exponent_bits == 0 {
        (mantissa_bits, -1074, sign)
    } else {
        let mantissa = mantissa_bits | 0x0010_0000_0000_0000;
        let exponent = exponent_bits - 1023 - 52;
        (mantissa, exponent, sign)
    }
}

/// Convert float to exact rational representation
fn float_to_exact_rational(f: f64) -> Result<BigRational, NumericError> {
    if f.is_nan() || f.is_infinite() {
        return Err(NumericError::NoExactRepresentation {
            value: format!("{}", f),
        });
    }
    let (mantissa, exponent, sign) = decode_float(f);
    let two = BigInt::from(2);
    let numer = BigInt::from(mantissa);
    let rational = if exponent >= 0 {
        let scale = two.pow(exponent as u32);
        BigRational::new(numer * scale, BigInt::one())
    } else {
        let scale = two.pow((-exponent) as u32);
        BigRational::new(numer, scale)
    };
    if sign < 0 {
        Ok(-rational)
    } else {
        Ok(rational)
    }
}

// =============================================================================
// Heap Numeric Implementation
// =============================================================================

impl Heap {
    // =========================================================================
    // Predicate Helpers
    // =========================================================================

    /// Check if a numeric value is NaN
    #[inline]
    pub fn is_numeric_nan(&self, tv: TaggedValue) -> bool {
        if tv.is_fixnum() {
            return false;
        }
        let Some(number) = self.number(tv) else {
            return false;
        };
        match number {
            HeapNumber::Real(f) => f.is_nan(),
            HeapNumber::Complex { real, imag } => {
                self.is_numeric_nan(real) || self.is_numeric_nan(imag)
            }
            _ => false,
        }
    }

    /// Check if a numeric value is zero (exact or inexact)
    ///
    /// Total: returns `false` for non-numbers. NOT a `zero?` implementation —
    /// the primitive must raise on non-numbers (see `numeric_eq_cmp`).
    #[inline]
    pub fn is_numeric_zero_tv(&self, tv: TaggedValue) -> bool {
        if tv.is_fixnum() {
            return tv.as_fixnum_unchecked() == 0;
        }
        let Some(number) = self.number(tv) else {
            return false;
        };
        match number {
            HeapNumber::BigInt(n) => n.is_zero(),
            HeapNumber::Rational { num, .. } => self.is_numeric_zero_tv(num),
            HeapNumber::Real(f) => f == 0.0,
            HeapNumber::Complex { real, imag } => {
                self.is_numeric_zero_tv(real) && self.is_numeric_zero_tv(imag)
            }
        }
    }

    /// Convert a numeric TaggedValue to f64 (rejects Complex)
    #[inline]
    pub fn numeric_to_f64(&self, tv: TaggedValue) -> Result<f64, NumericError> {
        if tv.is_fixnum() {
            return Ok(tv.as_fixnum_unchecked() as f64);
        }
        let Some(number) = self.number(tv) else {
            return Err(NumericError::NotReal {
                got: "non-numeric".into(),
            });
        };
        match number {
            HeapNumber::BigInt(n) => Ok(n.to_f64()),
            HeapNumber::Rational { num, den } => {
                let r = self.rational_of(num, den);
                Ok(r.to_f64().unwrap_or(f64::INFINITY))
            }
            HeapNumber::Real(f) => Ok(f),
            _ => Err(NumericError::NotReal {
                got: "complex or non-numeric".into(),
            }),
        }
    }

    // =========================================================================
    // Conversion Helpers
    // =========================================================================

    /// The integer `n`, a fixnum where it is one. What an operation on
    /// fixnums answers need not be: the smallest one's negation is not
    /// (#1197).
    #[inline]
    fn i64_to_tagged(&self, n: i64) -> TaggedValue {
        if TaggedValue::fits_fixnum(n) {
            return TaggedValue::fixnum(n);
        }
        self.alloc_bigint(BigInt::from(n))
    }

    /// Convert BigInt to tagged, using fixnum if it fits
    #[inline]
    pub(super) fn bigint_to_tagged(&self, n: BigInt) -> TaggedValue {
        if let Some(i) = n.to_i64()
            && TaggedValue::fits_fixnum(i)
        {
            return TaggedValue::fixnum(i);
        }
        self.alloc_bigint(n)
    }

    /// Convert BigRational to tagged, simplifying to integer if possible
    #[inline]
    fn rational_to_tagged(&self, r: BigRational) -> TaggedValue {
        if r.is_integer() {
            return self.bigint_to_tagged(r.numer().clone());
        }
        self.alloc_rational(r)
    }

    /// Convert Complex64 to tagged, a real number if the imaginary part is
    /// zero. Not if it is only small: next to a small real part it may be
    /// the larger one (#1319).
    #[inline]
    fn complex64_to_tagged(&self, c: Complex64) -> TaggedValue {
        if c.im == 0.0 {
            self.alloc_result(c.re)
        } else {
            let real = self.alloc_result(c.re);
            let imag = self.alloc_result(c.im);
            self.alloc_complex(real, imag)
        }
    }

    /// Simplify complex: if imag is exact zero return real; if imag is inexact
    /// zero return real as inexact; otherwise alloc complex.
    fn simplify_complex_tagged(&self, real: TaggedValue, imag: TaggedValue) -> TaggedValue {
        if self.is_exact_zero(imag) {
            return real;
        }
        if let Some(f) = self.get_real(imag)
            && f == 0.0
        {
            if self.is_inexact_number(real) {
                return real;
            }
            return self.to_inexact_tagged(real);
        }
        self.alloc_complex(real, imag)
    }

    /// Convert exact to inexact (Real)
    #[allow(clippy::wrong_self_convention)]
    fn to_inexact_tagged(&self, tv: TaggedValue) -> TaggedValue {
        if tv.is_fixnum() {
            return self.alloc_real(tv.as_fixnum_unchecked() as f64);
        }
        let Some(number) = self.number(tv) else {
            return tv;
        };
        match number {
            HeapNumber::BigInt(n) => {
                let f = n.to_f64();
                self.alloc_real(f)
            }
            HeapNumber::Rational { num, den } => {
                let f = self.rational_of(num, den).to_f64();
                self.alloc_real(f.unwrap_or(f64::INFINITY))
            }
            HeapNumber::Real(_) => tv,
            HeapNumber::Complex { real, imag } => {
                let ir = self.to_inexact_tagged(real);
                let ii = self.to_inexact_tagged(imag);
                self.alloc_complex(ir, ii)
            }
        }
    }

    /// Apply inexact contagion: if `inexact` is true and result is exact, convert
    fn apply_contagion_tagged(&self, result: TaggedValue, inexact: bool) -> TaggedValue {
        if !inexact {
            return result;
        }
        if self.is_inexact_number(result) {
            return result;
        }
        self.to_inexact_tagged(result)
    }

    /// The values of `a` and `b` where both are flonums: the operations' one
    /// read of each on what most floating-point code gives them. The general
    /// path asks each operand's kind anew at every step, about ten reads of
    /// a header an operation, which cost more once a flonum moved out of the
    /// arena (5c.10, #1055).
    #[inline(always)]
    fn two_flonums(&self, a: TaggedValue, b: TaggedValue) -> Option<(f64, f64)> {
        Some((self.get_real(a)?, self.get_real(b)?))
    }

    /// The flonum `result`, which an operation worked out: [`f64::NAN`] where
    /// it is a NaN, whatever NaN the processor or its library made. An x86
    /// processor makes one of the other sign, so that `(/ 0. 0.)` and
    /// `(/ 0. 0. 0.)` were not `eqv?` there, as they are on arm64 (#634).
    #[inline(always)]
    fn alloc_result(&self, result: f64) -> TaggedValue {
        if result.is_nan() {
            return self.alloc_real(f64::NAN);
        }
        self.alloc_real(result)
    }

    // The operations on two flonums, and `None` for any other operands: the
    // general operations below answer by them, and so does the VM's dispatch
    // loop, with no call (5f.2, #1058). So the two answer alike.

    /// `a + b` of two flonums.
    #[inline]
    pub fn flonum_add(&self, a: TaggedValue, b: TaggedValue) -> Option<TaggedValue> {
        let (x, y) = self.two_flonums(a, b)?;
        Some(self.alloc_result(x + y))
    }

    /// `a - b` of two flonums.
    #[inline]
    pub fn flonum_sub(&self, a: TaggedValue, b: TaggedValue) -> Option<TaggedValue> {
        let (x, y) = self.two_flonums(a, b)?;
        Some(self.alloc_result(x - y))
    }

    /// `a * b` of two flonums.
    #[inline]
    pub fn flonum_mul(&self, a: TaggedValue, b: TaggedValue) -> Option<TaggedValue> {
        let (x, y) = self.two_flonums(a, b)?;
        Some(self.alloc_result(x * y))
    }

    /// Whether `a < b`, of two flonums; no for a NaN.
    #[inline]
    pub fn flonum_lt(&self, a: TaggedValue, b: TaggedValue) -> Option<bool> {
        let (x, y) = self.two_flonums(a, b)?;
        Some(x < y)
    }

    /// Whether `a <= b`, of two flonums; no for a NaN.
    #[inline]
    pub fn flonum_le(&self, a: TaggedValue, b: TaggedValue) -> Option<bool> {
        let (x, y) = self.two_flonums(a, b)?;
        Some(x <= y)
    }

    /// Whether `a = b`, of two flonums; no for a NaN.
    #[inline]
    pub fn flonum_eq(&self, a: TaggedValue, b: TaggedValue) -> Option<bool> {
        let (x, y) = self.two_flonums(a, b)?;
        Some(x == y)
    }

    // =========================================================================
    // Data Extraction Helpers
    // =========================================================================

    /// Extract non-complex numeric data from a TaggedValue (copies a BigInt's or a Rational's digits out)
    fn extract_num_data(&self, tv: TaggedValue) -> Result<NumData, NumericError> {
        if tv.is_fixnum() {
            return Ok(NumData::Fixnum(tv.as_fixnum_unchecked()));
        }
        let Some(number) = self.number(tv) else {
            return Err(NumericError::NotANumber {
                got: "non-numeric".into(),
            });
        };
        match number {
            HeapNumber::BigInt(n) => Ok(NumData::BigInt(n.to_bigint())),
            HeapNumber::Rational { num, den } => Ok(NumData::Rational(self.rational_of(num, den))),
            HeapNumber::Real(f) => Ok(NumData::Real(f)),
            _ => Err(NumericError::NotANumber {
                got: "non-numeric".into(),
            }),
        }
    }

    /// The flonum `tv`, where every other kind of real number has been
    /// answered.
    fn real_operand(&self, tv: TaggedValue) -> Result<f64, NumericError> {
        self.get_real(tv).ok_or_else(|| NumericError::NotANumber {
            got: "non-numeric".into(),
        })
    }

    /// Extract BigInt from a TaggedValue (for integer division operations)
    fn extract_bigint(&self, tv: TaggedValue) -> Result<BigInt, NumericError> {
        if tv.is_fixnum() {
            return Ok(BigInt::from(tv.as_fixnum_unchecked()));
        }
        let Some(number) = self.number(tv) else {
            return Err(NumericError::NotInteger {
                got: "non-numeric".into(),
            });
        };
        match number {
            HeapNumber::BigInt(n) => Ok(n.to_bigint()),
            HeapNumber::Rational { num, den } if den == TaggedValue::fixnum(1) => {
                self.extract_bigint(num)
            }
            // `from_f64` answers none only for a flonum that is not finite.
            HeapNumber::Real(f) if f.fract() == 0.0 && f.is_finite() => BigInt::from_f64(f)
                .ok_or_else(|| NumericError::NotInteger {
                    got: "non-integer".into(),
                }),
            _ => Err(NumericError::NotInteger {
                got: "non-integer".into(),
            }),
        }
    }

    /// Convert to BigRational for exact comparisons
    fn to_bigrational(&self, tv: TaggedValue) -> Result<BigRational, NumericError> {
        if tv.is_fixnum() {
            return Ok(BigRational::from(BigInt::from(tv.as_fixnum_unchecked())));
        }
        let Some(number) = self.number(tv) else {
            return Err(NumericError::NotReal {
                got: "non-numeric".into(),
            });
        };
        match number {
            HeapNumber::BigInt(n) => Ok(BigRational::from(n.to_bigint())),
            HeapNumber::Rational { num, den } => Ok(self.rational_of(num, den)),
            _ => Err(NumericError::NotReal {
                got: "non-exact-real".into(),
            }),
        }
    }

    // =========================================================================
    // Numeric Comparisons
    // =========================================================================

    /// Check if a == b numerically (handles NaN correctly)
    pub fn numeric_eq_cmp(&self, a: TaggedValue, b: TaggedValue) -> Result<bool, NumericError> {
        // Fast path: both fixnums
        if a.is_fixnum() && b.is_fixnum() {
            return Ok(a.as_fixnum_unchecked() == b.as_fixnum_unchecked());
        }

        if let Some(equal) = self.flonum_eq(a, b) {
            return Ok(equal);
        }

        self.numeric_eq_impl(a, b)
    }

    /// Equality implementation. A NaN is equal to nothing, and what stands
    /// beside it has to be a number all the same (#1320).
    fn numeric_eq_impl(&self, a: TaggedValue, b: TaggedValue) -> Result<bool, NumericError> {
        // Handle complex cases
        let a_complex = self.get_complex(a);
        let b_complex = self.get_complex(b);
        match (a_complex, b_complex) {
            (Some((ar, ai)), Some((br, bi))) => {
                Ok(self.numeric_eq_impl(ar, br)? && self.numeric_eq_impl(ai, bi)?)
            }
            (Some((ar, ai)), None) => {
                // Complex equals real iff imaginary is zero and real parts equal
                Ok(self.numeric_eq_impl(ar, b)? && self.is_numeric_zero_tv(ai))
            }
            (None, Some((br, bi))) => {
                Ok(self.numeric_eq_impl(a, br)? && self.is_numeric_zero_tv(bi))
            }
            (None, None) => self.eq_real_values(a, b),
        }
    }

    /// Equality for non-complex values: two flonums as flonums,
    /// and an exact number with any other by what each is, not by the
    /// flonum it rounds to.
    fn eq_real_values(&self, a: TaggedValue, b: TaggedValue) -> Result<bool, NumericError> {
        let not_a_number = || NumericError::NotANumber {
            got: "non-numeric".into(),
        };
        let (exact, flonum) = match (self.get_real(a), self.get_real(b)) {
            (Some(x), Some(y)) => return Ok(x == y),
            (Some(x), None) => (b, x),
            (None, Some(y)) => (a, y),
            (None, None) => {
                // In lowest terms, so equal part by part.
                let (an, ad) = self.exact_parts(a).ok_or_else(not_a_number)?;
                let (bn, bd) = self.exact_parts(b).ok_or_else(not_a_number)?;
                return Ok(self.values_eqv(an, bn) && self.values_eqv(ad, bd));
            }
        };
        if self.exact_parts(exact).is_none() {
            return Err(not_a_number());
        }
        Ok(self.exact_minus_flonum(exact, flonum)? == 0.0)
    }

    /// The numerator and the denominator of the exact number `tv`, or `None`
    /// for any other value.
    fn exact_parts(&self, tv: TaggedValue) -> Option<(TaggedValue, TaggedValue)> {
        if self.is_integer(tv) {
            return Some((tv, TaggedValue::fixnum(1)));
        }
        self.ratnum_parts(tv)
    }

    /// Check if a < b numerically
    pub fn numeric_lt(&self, a: TaggedValue, b: TaggedValue) -> Result<bool, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            return Ok(a.as_fixnum_unchecked() < b.as_fixnum_unchecked());
        }
        self.compare_ordered(a, b, |x, y| x < y)
    }

    /// Check if a <= b numerically
    pub fn numeric_le(&self, a: TaggedValue, b: TaggedValue) -> Result<bool, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            return Ok(a.as_fixnum_unchecked() <= b.as_fixnum_unchecked());
        }
        self.compare_ordered(a, b, |x, y| x <= y)
    }

    /// Check if a > b numerically
    pub fn numeric_gt(&self, a: TaggedValue, b: TaggedValue) -> Result<bool, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            return Ok(a.as_fixnum_unchecked() > b.as_fixnum_unchecked());
        }
        self.compare_ordered(a, b, |x, y| x > y)
    }

    /// Check if a >= b numerically
    pub fn numeric_ge(&self, a: TaggedValue, b: TaggedValue) -> Result<bool, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            return Ok(a.as_fixnum_unchecked() >= b.as_fixnum_unchecked());
        }
        self.compare_ordered(a, b, |x, y| x >= y)
    }

    /// Ordered comparison helper (rejects complex, handles NaN)
    fn compare_ordered(
        &self,
        a: TaggedValue,
        b: TaggedValue,
        f64_cmp: impl Fn(f64, f64) -> bool,
    ) -> Result<bool, NumericError> {
        if let Some((x, y)) = self.two_flonums(a, b) {
            return Ok(f64_cmp(x, y));
        }
        // Complex numbers can't be ordered, one with a NaN in it neither.
        if self.get_complex(a).is_some() || self.get_complex(b).is_some() {
            return Err(NumericError::NotReal {
                got: "complex".into(),
            });
        }
        // One flonum, and an exact number.
        if let Some(x) = self.get_real(a) {
            return Ok(f64_cmp(0.0, self.exact_minus_flonum(b, x)?));
        }
        if let Some(y) = self.get_real(b) {
            return Ok(f64_cmp(self.exact_minus_flonum(a, y)?, 0.0));
        }
        // Both exact: two integers where they are, else as rationals. The
        // order is the sign of `a - b`, and so are the predicates'.
        let order = match self.compare_integers(a, b) {
            Some(order) => order,
            None => self.to_bigrational(a)?.cmp(&self.to_bigrational(b)?),
        };
        Ok(f64_cmp(f64::from(order as i8), 0.0))
    }

    /// The sign of `exact - flonum` as -1, 0 or 1, and a NaN, which is in no
    /// order with anything, where `flonum` is one. Exactly, so that
    /// the ordering predicates are transitive (R7RS §6.2.6, #1198): rounding
    /// `exact` to a flonum keeps the order of what it tells apart, and what
    /// it does not is compared as it is.
    fn exact_minus_flonum(&self, exact: TaggedValue, flonum: f64) -> Result<f64, NumericError> {
        let rounded = self.numeric_to_f64(exact)?;
        let order = if flonum.is_nan() {
            return Ok(flonum);
        } else if flonum.is_infinite() {
            return Ok(-flonum.signum());
        } else if rounded != flonum {
            return Ok(if rounded < flonum { -1.0 } else { 1.0 });
        } else if exact.is_fixnum() {
            // The flonum is a fixnum's rounding, so an integer in an `i64`.
            exact.as_fixnum_unchecked().cmp(&(flonum as i64))
        } else {
            let Some(flonum) = BigRational::from_float(flonum) else {
                unreachable!("a finite flonum is a rational");
            };
            self.to_bigrational(exact)?.cmp(&flonum)
        };
        Ok(f64::from(order as i8))
    }

    // =========================================================================
    // Arithmetic Operations
    // =========================================================================

    /// Add two tagged values
    pub fn numeric_add(&self, a: TaggedValue, b: TaggedValue) -> Result<TaggedValue, NumericError> {
        // Fast path: both fixnums
        if a.is_fixnum() && b.is_fixnum() {
            let x = a.as_fixnum_unchecked();
            let y = b.as_fixnum_unchecked();
            if let Some(sum) = x.checked_add(y)
                && TaggedValue::fits_fixnum(sum)
            {
                return Ok(TaggedValue::fixnum(sum));
            }
            let big = BigInt::from(x) + BigInt::from(y);
            return Ok(self.alloc_bigint(big));
        }

        if let Some(real) = self.flonum_add(a, b) {
            return Ok(real);
        }
        if let Some(integer) = self.integer_sum(a, b, false) {
            return Ok(integer);
        }

        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let result = self.add_impl(a, b)?;
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    /// Add implementation without contagion (for complex recursion)
    fn add_impl(&self, a: TaggedValue, b: TaggedValue) -> Result<TaggedValue, NumericError> {
        // Handle complex cases
        let a_complex = self.get_complex(a);
        let b_complex = self.get_complex(b);
        match (a_complex, b_complex) {
            (Some((ar, ai)), Some((br, bi))) => {
                let real = self.add_impl(ar, br)?;
                let imag = self.add_impl(ai, bi)?;
                return Ok(self.simplify_complex_tagged(real, imag));
            }
            (Some((ar, ai)), None) => {
                let real = self.add_impl(ar, b)?;
                return Ok(self.simplify_complex_tagged(real, ai));
            }
            (None, Some((br, bi))) => {
                let real = self.add_impl(a, br)?;
                return Ok(self.simplify_complex_tagged(real, bi));
            }
            (None, None) => {}
        }

        // Both non-complex
        let a_data = self.extract_num_data(a)?;
        let b_data = self.extract_num_data(b)?;
        self.add_real(a_data, b_data)
    }

    /// Add two non-complex numeric values
    fn add_real(&self, a: NumData, b: NumData) -> Result<TaggedValue, NumericError> {
        match (a, b) {
            (NumData::Fixnum(x), NumData::Fixnum(y)) => match x.checked_add(y) {
                Some(sum) if TaggedValue::fits_fixnum(sum) => Ok(TaggedValue::fixnum(sum)),
                Some(sum) => Ok(self.alloc_bigint(BigInt::from(sum))),
                None => Ok(self.alloc_bigint(BigInt::from(x) + BigInt::from(y))),
            },
            (NumData::BigInt(x), NumData::Fixnum(y)) | (NumData::Fixnum(y), NumData::BigInt(x)) => {
                Ok(self.bigint_to_tagged(x + BigInt::from(y)))
            }
            (NumData::BigInt(x), NumData::BigInt(y)) => Ok(self.bigint_to_tagged(x + y)),

            (NumData::Rational(x), NumData::Rational(y)) => Ok(self.rational_to_tagged(x + y)),
            (NumData::Rational(x), NumData::Fixnum(y))
            | (NumData::Fixnum(y), NumData::Rational(x)) => {
                Ok(self.rational_to_tagged(x + BigRational::from(BigInt::from(y))))
            }
            (NumData::Rational(x), NumData::BigInt(y))
            | (NumData::BigInt(y), NumData::Rational(x)) => {
                Ok(self.rational_to_tagged(x + BigRational::from(y)))
            }

            (NumData::Real(x), NumData::Real(y)) => Ok(self.alloc_result(x + y)),
            (NumData::Real(x), NumData::Fixnum(y)) | (NumData::Fixnum(y), NumData::Real(x)) => {
                Ok(self.alloc_result(x + y as f64))
            }
            (NumData::Real(x), NumData::BigInt(y)) | (NumData::BigInt(y), NumData::Real(x)) => {
                Ok(self.alloc_result(x + y.to_f64().unwrap_or(f64::INFINITY)))
            }
            (NumData::Real(x), NumData::Rational(y)) | (NumData::Rational(y), NumData::Real(x)) => {
                Ok(self.alloc_result(x + y.to_f64().unwrap_or(f64::INFINITY)))
            }
        }
    }

    /// Subtract: a - b
    pub fn numeric_sub(&self, a: TaggedValue, b: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            let x = a.as_fixnum_unchecked();
            let y = b.as_fixnum_unchecked();
            if let Some(diff) = x.checked_sub(y)
                && TaggedValue::fits_fixnum(diff)
            {
                return Ok(TaggedValue::fixnum(diff));
            }
            let big = BigInt::from(x) - BigInt::from(y);
            return Ok(self.alloc_bigint(big));
        }

        if let Some(real) = self.flonum_sub(a, b) {
            return Ok(real);
        }
        if let Some(integer) = self.integer_sum(a, b, true) {
            return Ok(integer);
        }

        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let result = self.sub_impl(a, b)?;
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    /// Subtract implementation without contagion
    fn sub_impl(&self, a: TaggedValue, b: TaggedValue) -> Result<TaggedValue, NumericError> {
        let a_complex = self.get_complex(a);
        let b_complex = self.get_complex(b);
        match (a_complex, b_complex) {
            (Some((ar, ai)), Some((br, bi))) => {
                let real = self.sub_impl(ar, br)?;
                let imag = self.sub_impl(ai, bi)?;
                return Ok(self.simplify_complex_tagged(real, imag));
            }
            (Some((ar, ai)), None) => {
                let real = self.sub_impl(ar, b)?;
                return Ok(self.simplify_complex_tagged(real, ai));
            }
            (None, Some((br, bi))) => {
                let real = self.sub_impl(a, br)?;
                let neg_bi = self.neg_impl(bi)?;
                return Ok(self.simplify_complex_tagged(real, neg_bi));
            }
            (None, None) => {}
        }

        let a_data = self.extract_num_data(a)?;
        let b_data = self.extract_num_data(b)?;
        self.sub_real(a_data, b_data)
    }

    /// Subtract two non-complex numeric values
    fn sub_real(&self, a: NumData, b: NumData) -> Result<TaggedValue, NumericError> {
        match (a, b) {
            (NumData::Fixnum(x), NumData::Fixnum(y)) => match x.checked_sub(y) {
                Some(diff) if TaggedValue::fits_fixnum(diff) => Ok(TaggedValue::fixnum(diff)),
                Some(diff) => Ok(self.alloc_bigint(BigInt::from(diff))),
                None => Ok(self.alloc_bigint(BigInt::from(x) - BigInt::from(y))),
            },
            (NumData::BigInt(x), NumData::Fixnum(y)) => {
                Ok(self.bigint_to_tagged(x - BigInt::from(y)))
            }
            (NumData::Fixnum(x), NumData::BigInt(y)) => {
                Ok(self.bigint_to_tagged(BigInt::from(x) - y))
            }
            (NumData::BigInt(x), NumData::BigInt(y)) => Ok(self.bigint_to_tagged(x - y)),

            (NumData::Rational(x), NumData::Rational(y)) => Ok(self.rational_to_tagged(x - y)),
            (NumData::Rational(x), NumData::Fixnum(y)) => {
                Ok(self.rational_to_tagged(x - BigRational::from(BigInt::from(y))))
            }
            (NumData::Fixnum(x), NumData::Rational(y)) => {
                Ok(self.rational_to_tagged(BigRational::from(BigInt::from(x)) - y))
            }
            (NumData::Rational(x), NumData::BigInt(y)) => {
                Ok(self.rational_to_tagged(x - BigRational::from(y)))
            }
            (NumData::BigInt(x), NumData::Rational(y)) => {
                Ok(self.rational_to_tagged(BigRational::from(x) - y))
            }

            (NumData::Real(x), NumData::Real(y)) => Ok(self.alloc_result(x - y)),
            (NumData::Real(x), NumData::Fixnum(y)) => Ok(self.alloc_result(x - y as f64)),
            (NumData::Fixnum(x), NumData::Real(y)) => Ok(self.alloc_result(x as f64 - y)),
            (NumData::Real(x), NumData::BigInt(y)) => {
                Ok(self.alloc_result(x - y.to_f64().unwrap_or(f64::INFINITY)))
            }
            (NumData::BigInt(x), NumData::Real(y)) => {
                Ok(self.alloc_result(x.to_f64().unwrap_or(f64::INFINITY) - y))
            }
            (NumData::Real(x), NumData::Rational(y)) => {
                Ok(self.alloc_result(x - y.to_f64().unwrap_or(f64::INFINITY)))
            }
            (NumData::Rational(x), NumData::Real(y)) => {
                Ok(self.alloc_result(x.to_f64().unwrap_or(f64::INFINITY) - y))
            }
        }
    }

    /// Multiply: a * b
    pub fn numeric_mul(&self, a: TaggedValue, b: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            let x = a.as_fixnum_unchecked();
            let y = b.as_fixnum_unchecked();
            if let Some(prod) = x.checked_mul(y)
                && TaggedValue::fits_fixnum(prod)
            {
                return Ok(TaggedValue::fixnum(prod));
            }
            let big = BigInt::from(x) * BigInt::from(y);
            return Ok(self.alloc_bigint(big));
        }

        if let Some(real) = self.flonum_mul(a, b) {
            return Ok(real);
        }
        if let Some(integer) = self.integer_product_by_a_limb(a, b) {
            return Ok(integer);
        }

        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let result = self.mul_impl(a, b)?;
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    /// Multiply implementation without contagion
    fn mul_impl(&self, a: TaggedValue, b: TaggedValue) -> Result<TaggedValue, NumericError> {
        let a_complex = self.get_complex(a);
        let b_complex = self.get_complex(b);
        match (a_complex, b_complex) {
            (Some((ar, ai)), Some((br, bi))) => {
                // (a+bi)(c+di) = (ac-bd) + (ad+bc)i
                let ac = self.mul_impl(ar, br)?;
                let bd = self.mul_impl(ai, bi)?;
                let real = self.sub_impl(ac, bd)?;
                let ad = self.mul_impl(ar, bi)?;
                let bc = self.mul_impl(ai, br)?;
                let imag = self.add_impl(ad, bc)?;
                return Ok(self.simplify_complex_tagged(real, imag));
            }
            (Some((ar, ai)), None) => {
                let real = self.mul_impl(ar, b)?;
                let imag = self.mul_impl(ai, b)?;
                return Ok(self.simplify_complex_tagged(real, imag));
            }
            (None, Some((br, bi))) => {
                let real = self.mul_impl(a, br)?;
                let imag = self.mul_impl(a, bi)?;
                return Ok(self.simplify_complex_tagged(real, imag));
            }
            (None, None) => {}
        }

        let a_data = self.extract_num_data(a)?;
        let b_data = self.extract_num_data(b)?;
        self.mul_real(a_data, b_data)
    }

    /// Multiply two non-complex numeric values
    fn mul_real(&self, a: NumData, b: NumData) -> Result<TaggedValue, NumericError> {
        match (a, b) {
            (NumData::Fixnum(x), NumData::Fixnum(y)) => match x.checked_mul(y) {
                Some(prod) if TaggedValue::fits_fixnum(prod) => Ok(TaggedValue::fixnum(prod)),
                Some(prod) => Ok(self.alloc_bigint(BigInt::from(prod))),
                None => Ok(self.alloc_bigint(BigInt::from(x) * BigInt::from(y))),
            },
            (NumData::BigInt(x), NumData::Fixnum(y)) | (NumData::Fixnum(y), NumData::BigInt(x)) => {
                Ok(self.bigint_to_tagged(x * BigInt::from(y)))
            }
            (NumData::BigInt(x), NumData::BigInt(y)) => Ok(self.bigint_to_tagged(x * y)),

            (NumData::Rational(x), NumData::Rational(y)) => Ok(self.rational_to_tagged(x * y)),
            (NumData::Rational(x), NumData::Fixnum(y))
            | (NumData::Fixnum(y), NumData::Rational(x)) => {
                Ok(self.rational_to_tagged(x * BigRational::from(BigInt::from(y))))
            }
            (NumData::Rational(x), NumData::BigInt(y))
            | (NumData::BigInt(y), NumData::Rational(x)) => {
                Ok(self.rational_to_tagged(x * BigRational::from(y)))
            }

            (NumData::Real(x), NumData::Real(y)) => Ok(self.alloc_result(x * y)),
            (NumData::Real(x), NumData::Fixnum(y)) | (NumData::Fixnum(y), NumData::Real(x)) => {
                Ok(self.alloc_result(x * y as f64))
            }
            (NumData::Real(x), NumData::BigInt(y)) | (NumData::BigInt(y), NumData::Real(x)) => {
                Ok(self.alloc_result(x * y.to_f64().unwrap_or(f64::INFINITY)))
            }
            (NumData::Real(x), NumData::Rational(y)) | (NumData::Rational(y), NumData::Real(x)) => {
                Ok(self.alloc_result(x * y.to_f64().unwrap_or(f64::INFINITY)))
            }
        }
    }

    /// Divide: a / b
    pub fn numeric_div(&self, a: TaggedValue, b: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((x, y)) = self.two_flonums(a, b) {
            return Ok(self.alloc_result(x / y));
        }
        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);

        // Division by zero.
        if self.is_numeric_zero_tv(b) {
            if !self.is_number(a) {
                return Err(NumericError::NotANumber {
                    got: "non-numeric".into(),
                });
            }
            // A complex number by a real one is divided part by part.
            if let Some((real, imag)) = self.get_complex(a)
                && !self.is_complex(b)
            {
                let part = |part| self.numeric_div(self.apply_contagion_tagged(part, inexact), b);
                return Ok(self.simplify_complex_tagged(part(real)?, part(imag)?));
            }

            // The one case with no value to return. Everything below has an
            // inexact operand, so it has an f64 answer.
            if self.is_exact_number(a) && self.is_exact_number(b) {
                return Err(NumericError::DivisionByZero);
            }

            // Hand the rest to the hardware, which owns these rules: the
            // quotient's sign is the exclusive-or of the operand signs (IEEE
            // 754 §6.3, and `-0.0` carries a sign even though it is not *less
            // than* zero), and `0/0` is NaN. Both used to be written out here,
            // and writing the first one out is how it came to be wrong —
            // `(/ 1.0 -0.0)` answered `+inf.0`, because a hand-rolled sign
            // test asked `< 0` of a value whose sign is in its bit pattern.
            if let (Ok(x), Ok(y)) = (self.numeric_to_f64(a), self.numeric_to_f64(b)) {
                return Ok(self.alloc_result(x / y));
            }

            // `b` is the complex number `0.0+0.0i`, which has no single f64.
            return Ok(self.alloc_real(f64::INFINITY));
        }

        if inexact && self.is_complex(b) {
            return self.inexact_quotient(a, b);
        }
        let result = self.div_impl(a, b)?;
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    /// `a / b` for a complex `b`, not zero, where one of the two is inexact.
    ///
    /// By the formula of `div_impl` in flonums, unless one of its products is
    /// none: c² + d² is 0 or an infinity where `b` itself is an ordinary
    /// number (#1526). There in whole numbers, and rounded once.
    fn inexact_quotient(
        &self,
        a: TaggedValue,
        b: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        let (re, im) = self.f64_parts(a)?;
        let (c, d) = self.f64_parts(b)?;
        let norm = c * c + d * d;
        let above = if self.is_complex(a) {
            Complex64::new(re * c + im * d, im * c - re * d)
        } else {
            Complex64::new(re * c, -(re * d))
        };
        let fits = |x: f64, y: f64| {
            // Half of the largest, for the sum of two.
            let range = f64::MIN_POSITIVE..=f64::MAX / 2.0;
            x == 0.0 || y == 0.0 || range.contains(&(x * y).abs())
        };
        if ![(re, c), (im, d), (im, c), (re, d), (c, c), (d, d)]
            .into_iter()
            .all(|(x, y)| fits(x, y))
        {
            // What has no exact value is an infinity or a NaN.
            match (self.to_exact(a), self.to_exact(b)) {
                (Ok(a), Ok(b)) => {
                    let below = self.whole_parts(b)?;
                    let ([a, b], a_denom) = self.whole_parts(a)?;
                    let ([c, d], b_denom) = below;
                    let norm = (&c * &c + &d * &d) * a_denom;
                    let quotient = |part: BigInt| {
                        BigRational::new_raw(part * &b_denom, norm.clone())
                            .to_f64()
                            .unwrap_or(f64::NAN)
                    };
                    let mut real = quotient(&a * &c + &b * &d);
                    let imag = quotient(&b * &c - &a * &d);
                    if real == 0.0 && above.re == 0.0 {
                        // For its sign, which an exact zero has not.
                        real = above.re;
                    }
                    return Ok(self.complex64_to_tagged(Complex64::new(real, imag)));
                }
                (Ok(_), Err(_)) if !self.is_numeric_nan(b) => return Ok(self.alloc_real(0.0)),
                _ => {}
            }
        }
        Ok(self.complex64_to_tagged(above / norm))
    }

    /// Both parts of an exact number over one denominator, not reduced: that
    /// takes seconds for numbers of a million bits, where a product of them
    /// takes milliseconds.
    fn whole_parts(&self, a: TaggedValue) -> Result<([BigInt; 2], BigInt), NumericError> {
        let (real, imag) = self.get_complex(a).unwrap_or((a, TaggedValue::fixnum(0)));
        let (real, imag) = (self.to_bigrational(real)?, self.to_bigrational(imag)?);
        let parts = [real.numer() * imag.denom(), imag.numer() * real.denom()];
        Ok((parts, real.denom() * imag.denom()))
    }

    /// Divide implementation without contagion: a complex divisor is exact
    fn div_impl(&self, a: TaggedValue, b: TaggedValue) -> Result<TaggedValue, NumericError> {
        let a_complex = self.get_complex(a);
        if let Some((c, d)) = self.get_complex(b) {
            // (a+bi)/(c+di) = (ac+bd)/(c²+d²) + (bc-ad)/(c²+d²)i
            let (a, b) = a_complex.unwrap_or((a, TaggedValue::fixnum(0)));
            let norm = self.add_impl(self.mul_impl(c, c)?, self.mul_impl(d, d)?)?;
            let real = self.add_impl(self.mul_impl(a, c)?, self.mul_impl(b, d)?)?;
            let imag = self.sub_impl(self.mul_impl(b, c)?, self.mul_impl(a, d)?)?;
            return Ok(self
                .simplify_complex_tagged(self.div_impl(real, norm)?, self.div_impl(imag, norm)?));
        }
        if let Some((real, imag)) = a_complex {
            return Ok(
                self.simplify_complex_tagged(self.div_impl(real, b)?, self.div_impl(imag, b)?)
            );
        }

        let a_data = self.extract_num_data(a)?;
        let b_data = self.extract_num_data(b)?;
        self.div_real(a_data, b_data)
    }

    /// Divide two non-complex numeric values
    fn div_real(&self, a: NumData, b: NumData) -> Result<TaggedValue, NumericError> {
        match (a, b) {
            // Integer / Integer -> Rational
            (NumData::Fixnum(x), NumData::Fixnum(y)) => {
                Ok(self.rational_to_tagged(BigRational::new(BigInt::from(x), BigInt::from(y))))
            }
            (NumData::BigInt(x), NumData::Fixnum(y)) => {
                Ok(self.rational_to_tagged(BigRational::new(x, BigInt::from(y))))
            }
            (NumData::Fixnum(x), NumData::BigInt(y)) => {
                Ok(self.rational_to_tagged(BigRational::new(BigInt::from(x), y)))
            }
            (NumData::BigInt(x), NumData::BigInt(y)) => {
                Ok(self.rational_to_tagged(BigRational::new(x, y)))
            }

            (NumData::Rational(x), NumData::Rational(y)) => Ok(self.rational_to_tagged(x / y)),
            (NumData::Rational(x), NumData::Fixnum(y)) => {
                Ok(self.rational_to_tagged(x / BigRational::from(BigInt::from(y))))
            }
            (NumData::Fixnum(x), NumData::Rational(y)) => {
                Ok(self.rational_to_tagged(BigRational::from(BigInt::from(x)) / y))
            }
            (NumData::Rational(x), NumData::BigInt(y)) => {
                Ok(self.rational_to_tagged(x / BigRational::from(y)))
            }
            (NumData::BigInt(x), NumData::Rational(y)) => {
                Ok(self.rational_to_tagged(BigRational::from(x) / y))
            }

            (NumData::Real(x), NumData::Real(y)) => Ok(self.alloc_result(x / y)),
            (NumData::Real(x), NumData::Fixnum(y)) => Ok(self.alloc_result(x / y as f64)),
            (NumData::Fixnum(x), NumData::Real(y)) => Ok(self.alloc_result(x as f64 / y)),
            (NumData::Real(x), NumData::BigInt(y)) => {
                Ok(self.alloc_result(x / y.to_f64().unwrap_or(f64::INFINITY)))
            }
            (NumData::BigInt(x), NumData::Real(y)) => {
                Ok(self.alloc_result(x.to_f64().unwrap_or(f64::INFINITY) / y))
            }
            (NumData::Real(x), NumData::Rational(y)) => {
                Ok(self.alloc_result(x / y.to_f64().unwrap_or(f64::INFINITY)))
            }
            (NumData::Rational(x), NumData::Real(y)) => {
                Ok(self.alloc_result(x.to_f64().unwrap_or(f64::INFINITY) / y))
            }
        }
    }

    /// Negate: -a
    pub fn numeric_neg(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        // Fast path: fixnum
        if a.is_fixnum() {
            let n = a.as_fixnum_unchecked();
            if let Some(neg) = n.checked_neg()
                && TaggedValue::fits_fixnum(neg)
            {
                return Ok(TaggedValue::fixnum(neg));
            }
            return Ok(self.alloc_bigint(-BigInt::from(n)));
        }

        self.neg_impl(a)
    }

    /// Negate implementation (no fixnum check)
    fn neg_impl(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            let n = a.as_fixnum_unchecked();
            if let Some(neg) = n.checked_neg()
                && TaggedValue::fits_fixnum(neg)
            {
                return Ok(TaggedValue::fixnum(neg));
            }
            return Ok(self.alloc_bigint(-BigInt::from(n)));
        }

        if let Some(negated) = self.integer_sum(TaggedValue::fixnum(0), a, true) {
            return Ok(negated);
        }

        // Extract data to avoid borrow issues
        let complex = self.get_complex(a);
        if let Some((real, imag)) = complex {
            let neg_real = self.neg_impl(real)?;
            let neg_imag = self.neg_impl(imag)?;
            return Ok(self.alloc_complex(neg_real, neg_imag));
        }

        let data = self.extract_num_data(a)?;
        match data {
            NumData::Fixnum(n) => {
                // Unreachable due to check above, but handle gracefully
                match n.checked_neg() {
                    Some(neg) if TaggedValue::fits_fixnum(neg) => Ok(TaggedValue::fixnum(neg)),
                    Some(neg) => Ok(self.alloc_bigint(BigInt::from(neg))),
                    None => Ok(self.alloc_bigint(-BigInt::from(n))),
                }
            }
            NumData::BigInt(n) => Ok(self.bigint_to_tagged(-n)),
            NumData::Rational(r) => Ok(self.rational_to_tagged(-r)),
            NumData::Real(f) => Ok(self.alloc_real(-f)),
        }
    }

    // =========================================================================
    // Integer Division Operations
    // =========================================================================

    /// Quotient: integer division truncated toward zero
    pub fn numeric_quotient(
        &self,
        a: TaggedValue,
        b: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            let x = a.as_fixnum_unchecked();
            let y = b.as_fixnum_unchecked();
            if y == 0 {
                return Err(NumericError::DivisionByZero);
            }
            return Ok(self.i64_to_tagged(x / y));
        }

        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let ai = self.extract_bigint(a)?;
        let bi = self.extract_bigint(b)?;
        if bi.is_zero() {
            return Err(NumericError::DivisionByZero);
        }
        let q = &ai / &bi;
        let result = self.bigint_to_tagged(q);
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    /// Remainder: sign of result matches sign of dividend
    pub fn numeric_remainder(
        &self,
        a: TaggedValue,
        b: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            let x = a.as_fixnum_unchecked();
            let y = b.as_fixnum_unchecked();
            if y == 0 {
                return Err(NumericError::DivisionByZero);
            }
            return Ok(TaggedValue::fixnum(x % y));
        }

        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let ai = self.extract_bigint(a)?;
        let bi = self.extract_bigint(b)?;
        if bi.is_zero() {
            return Err(NumericError::DivisionByZero);
        }
        let r = &ai % &bi;
        let result = self.bigint_to_tagged(r);
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    /// Modulo: sign of result matches sign of divisor
    pub fn numeric_modulo(
        &self,
        a: TaggedValue,
        b: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            let x = a.as_fixnum_unchecked();
            let y = b.as_fixnum_unchecked();
            if y == 0 {
                return Err(NumericError::DivisionByZero);
            }
            let r = x % y;
            let result = if r == 0 || (r > 0) == (y > 0) {
                r
            } else {
                r + y
            };
            return Ok(TaggedValue::fixnum(result));
        }

        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let ai = self.extract_bigint(a)?;
        let bi = self.extract_bigint(b)?;
        if bi.is_zero() {
            return Err(NumericError::DivisionByZero);
        }
        let r = &ai % &bi;
        let result = if r.is_zero() || r.sign() == bi.sign() {
            r
        } else {
            r + &bi
        };
        let tv = self.bigint_to_tagged(result);
        Ok(self.apply_contagion_tagged(tv, inexact))
    }

    /// Floor quotient: floor(a/b)
    pub fn numeric_floor_quotient(
        &self,
        a: TaggedValue,
        b: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            let x = a.as_fixnum_unchecked();
            let y = b.as_fixnum_unchecked();
            if y == 0 {
                return Err(NumericError::DivisionByZero);
            }
            let q = x / y;
            let r = x % y;
            let result = if r != 0 && (r < 0) != (y < 0) {
                q - 1
            } else {
                q
            };
            return Ok(self.i64_to_tagged(result));
        }

        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let ai = self.extract_bigint(a)?;
        let bi = self.extract_bigint(b)?;
        if bi.is_zero() {
            return Err(NumericError::DivisionByZero);
        }
        let q = floor_div_bigint(&ai, &bi);
        let result = self.bigint_to_tagged(q);
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    /// Floor remainder: a - b * floor(a/b)
    pub fn numeric_floor_remainder(
        &self,
        a: TaggedValue,
        b: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            let x = a.as_fixnum_unchecked();
            let y = b.as_fixnum_unchecked();
            if y == 0 {
                return Err(NumericError::DivisionByZero);
            }
            let q = x / y;
            let r = x % y;
            let fq = if r != 0 && (r < 0) != (y < 0) {
                q - 1
            } else {
                q
            };
            return Ok(TaggedValue::fixnum(x - fq * y));
        }

        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let ai = self.extract_bigint(a)?;
        let bi = self.extract_bigint(b)?;
        if bi.is_zero() {
            return Err(NumericError::DivisionByZero);
        }
        let q = floor_div_bigint(&ai, &bi);
        let r = ai - q * &bi;
        let result = self.bigint_to_tagged(r);
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    // =========================================================================
    // Complex Number Operations
    // =========================================================================

    /// Extract real part of a number
    pub fn real_part(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            return Ok(a);
        }
        let Some(number) = self.number(a) else {
            return Err(NumericError::NotANumber {
                got: "non-numeric".into(),
            });
        };
        match number {
            HeapNumber::BigInt(_) | HeapNumber::Rational { .. } | HeapNumber::Real(_) => Ok(a),
            HeapNumber::Complex { real, .. } => Ok(real),
        }
    }

    /// Extract imaginary part of a number
    pub fn imag_part(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            return Ok(TaggedValue::fixnum(0));
        }
        let Some(number) = self.number(a) else {
            return Err(NumericError::NotANumber {
                got: "non-numeric".into(),
            });
        };
        match number {
            HeapNumber::BigInt(_) | HeapNumber::Rational { .. } | HeapNumber::Real(_) => {
                Ok(TaggedValue::fixnum(0))
            }
            HeapNumber::Complex { imag, .. } => Ok(imag),
        }
    }

    /// Compute magnitude (|z|), preserving an exactly representable result.
    pub fn magnitude(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        let complex = self.get_complex(a);
        if let Some((real, imag)) = complex {
            if self.is_exact_number(real) && self.is_exact_number(imag) {
                let r = self.to_bigrational(real)?;
                let i = self.to_bigrational(imag)?;
                if let Some(root) = exact_rational_sqrt(&(&r * &r + &i * &i)) {
                    return Ok(self.rational_to_tagged(root));
                }
            }
            let r = self.numeric_to_f64(real)?;
            let i = self.numeric_to_f64(imag)?;
            // The squares may overflow, or be 0, where the root does not.
            return Ok(self.alloc_result(r.hypot(i)));
        }

        if self.is_exact_number(a) {
            let value = self.to_bigrational(a)?.abs();
            return Ok(self.rational_to_tagged(value));
        }
        let f = self.numeric_to_f64(a)?;
        Ok(self.alloc_real(f.abs()))
    }

    /// Compute angle (argument) in radians (always returns inexact)
    ///
    /// Raises on a non-number, as `magnitude` does. It used to answer `0.0`,
    /// because the predicate it asked was documented total; going through
    /// `numeric_to_f64` makes it partial, which is what R7RS wants and what
    /// chibi does.
    pub fn angle(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        // A real is the complex number with a `+0.0` imaginary part, so both
        // cases are one `atan2` over the components. That is also what makes
        // `-0.0` come out at pi: `atan2` reads the sign bit, where the
        // ordering test this replaced could not see one.
        let (real, imag) = self.get_complex(a).unwrap_or((a, TaggedValue::fixnum(0)));
        self.numeric_atan2(imag, real)
    }

    /// Construct complex from rectangular coordinates
    pub fn make_rectangular(
        &self,
        real: TaggedValue,
        imag: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        // Reject complex components
        if self.get_complex(real).is_some() {
            return Err(NumericError::NotReal {
                got: "complex".into(),
            });
        }
        if self.get_complex(imag).is_some() {
            return Err(NumericError::NotReal {
                got: "complex".into(),
            });
        }

        // Validate both are numbers
        if !self.is_number(real) {
            return Err(NumericError::NotANumber {
                got: "non-numeric".into(),
            });
        }
        if !self.is_number(imag) {
            return Err(NumericError::NotANumber {
                got: "non-numeric".into(),
            });
        }

        // Simplify if imaginary is exact zero
        if self.is_exact_zero(imag) {
            return Ok(real);
        }

        // If imaginary is inexact zero, return real as inexact
        if let Some(f) = self.get_real(imag)
            && f == 0.0
        {
            return Ok(self.to_inexact_tagged(real));
        }

        Ok(self.alloc_complex(real, imag))
    }

    /// Construct complex from polar coordinates
    pub fn make_polar(
        &self,
        magnitude: TaggedValue,
        angle: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        // Reject complex components
        if self.get_complex(magnitude).is_some() {
            return Err(NumericError::NotReal {
                got: "complex".into(),
            });
        }
        if self.get_complex(angle).is_some() {
            return Err(NumericError::NotReal {
                got: "complex".into(),
            });
        }

        let r = self.numeric_to_f64(magnitude)?;
        let theta = self.numeric_to_f64(angle)?;
        Ok(self.complex64_to_tagged(Complex64::new(r * theta.cos(), r * theta.sin())))
    }

    // =========================================================================
    // Number Theory Operations
    // =========================================================================

    /// Get numerator of a rational number
    pub fn numerator(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((num, _)) = self.exact_parts(a) {
            return Ok(num);
        }
        let r = float_to_exact_rational(self.real_operand(a)?)?;
        Ok(self.alloc_real(r.numer().to_f64().unwrap_or(f64::INFINITY)))
    }

    /// Get denominator of a rational number
    pub fn denominator(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((_, den)) = self.exact_parts(a) {
            return Ok(den);
        }
        let r = float_to_exact_rational(self.real_operand(a)?)?;
        Ok(self.alloc_real(r.denom().to_f64().unwrap_or(f64::INFINITY)))
    }

    /// Convert to exact representation
    pub fn to_exact(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if self.is_exact_number(a) {
            return Ok(a);
        }

        let complex = self.get_complex(a);
        if let Some((real, imag)) = complex {
            let exact_real = self.to_exact(real)?;
            let exact_imag = self.to_exact(imag)?;
            return Ok(self.alloc_complex(exact_real, exact_imag));
        }

        let f = self.real_operand(a)?;
        if f.is_nan() {
            return Err(NumericError::NoExactRepresentation {
                value: "+nan.0".into(),
            });
        }
        if f.is_infinite() {
            return Err(NumericError::NoExactRepresentation {
                value: if f > 0.0 {
                    "+inf.0".into()
                } else {
                    "-inf.0".into()
                },
            });
        }
        // Handle integer case
        if f.trunc() == f && f.abs() < i64::MAX as f64 {
            let i = f as i64;
            if TaggedValue::fits_fixnum(i) {
                return Ok(TaggedValue::fixnum(i));
            }
            return Ok(self.alloc_bigint(BigInt::from(i)));
        }
        // Convert via rational
        if let Some(r) = BigRational::from_float(f) {
            if r.is_integer() {
                return Ok(self.bigint_to_tagged(r.numer().clone()));
            }
            return Ok(self.alloc_rational(r));
        }
        // Fallback
        Ok(self.alloc_rational(BigRational::new(
            BigInt::from((f * 1_000_000.0) as i64),
            BigInt::from(1_000_000),
        )))
    }

    /// Convert to inexact representation
    pub fn to_inexact(&self, a: TaggedValue) -> TaggedValue {
        if a.is_fixnum() {
            return self.alloc_real(a.as_fixnum_unchecked() as f64);
        }
        self.to_inexact_tagged(a)
    }

    /// Compute GCD of multiple tagged values
    pub fn gcd_many(&self, args: &[TaggedValue]) -> Result<TaggedValue, NumericError> {
        if args.is_empty() {
            return Ok(TaggedValue::fixnum(0));
        }

        // Fast path: all fixnums
        if args.iter().all(|a| a.is_fixnum()) {
            let mut result = args[0].as_fixnum_unchecked().abs();
            for arg in &args[1..] {
                let n = arg.as_fixnum_unchecked().abs();
                result = gcd_i64(result, n);
            }
            return Ok(self.i64_to_tagged(result));
        }

        let inexact = args.iter().any(|a| self.is_inexact_number(*a));
        let mut result = self.extract_bigint(args[0])?;
        // `gcd_bigint` drops the signs, but one argument never reaches it
        // (#1297). Negating copies no digits, as `abs` would.
        if result.is_negative() {
            result = -result;
        }
        for arg in &args[1..] {
            let bi = self.extract_bigint(*arg)?;
            result = gcd_bigint(&result, &bi);
        }
        let tv = self.bigint_to_tagged(result);
        Ok(self.apply_contagion_tagged(tv, inexact))
    }

    /// Compute LCM of multiple tagged values
    pub fn lcm_many(&self, args: &[TaggedValue]) -> Result<TaggedValue, NumericError> {
        if args.is_empty() {
            return Ok(TaggedValue::fixnum(1));
        }

        // Fast path: all fixnums, and every step within an `i64`.
        if args.iter().all(|a| a.is_fixnum())
            && let Some(lcm) = lcm_fixnums(args)
        {
            return Ok(self.i64_to_tagged(lcm));
        }

        let inexact = args.iter().any(|a| self.is_inexact_number(*a));
        let mut result = self.extract_bigint(args[0])?.abs();
        for arg in &args[1..] {
            let bi = self.extract_bigint(*arg)?.abs();
            if result.is_zero() || bi.is_zero() {
                // The answer, but the rest have to be integers too (#1320).
                result = BigInt::zero();
                continue;
            }
            let g = gcd_bigint(&result, &bi);
            result = (&result / &g) * &bi;
        }
        let tv = self.bigint_to_tagged(result);
        Ok(self.apply_contagion_tagged(tv, inexact))
    }

    // =========================================================================
    // Rounding Operations
    // =========================================================================

    /// `a` rounded to an integer: itself where it is one, by `exact` where
    /// it is a ratnum, and by `inexact` where it is a flonum, which an
    /// infinity and a NaN are not.
    fn rounded(
        &self,
        a: TaggedValue,
        exact: fn(&BigRational) -> BigInt,
        inexact: fn(f64) -> f64,
    ) -> Result<TaggedValue, NumericError> {
        if self.is_integer(a) {
            return Ok(a);
        }
        if let Some(r) = self.get_rational(a) {
            return Ok(self.bigint_to_tagged(exact(&r)));
        }
        let f = self.real_operand(a)?;
        if !f.is_finite() {
            return Ok(a);
        }
        Ok(self.alloc_real(inexact(f)))
    }

    /// Floor: rounds toward negative infinity
    pub fn numeric_floor(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        self.rounded(a, floor_rational, f64::floor)
    }

    /// Ceiling: rounds toward positive infinity
    pub fn numeric_ceiling(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        self.rounded(a, ceiling_rational, f64::ceil)
    }

    /// Truncate: rounds toward zero
    pub fn numeric_truncate(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        self.rounded(a, |r| r.numer() / r.denom(), f64::trunc)
    }

    /// Round: rounds to nearest integer (banker's rounding for ties)
    pub fn numeric_round(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        self.rounded(a, round_rational, f64::round_ties_even)
    }

    /// Absolute value
    pub fn numeric_abs(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            let n = a.as_fixnum_unchecked();
            return Ok(self.i64_to_tagged(n.abs()));
        }
        if self.is_bigint(a) {
            return match self.compare_integers(a, TaggedValue::fixnum(0)) {
                Some(std::cmp::Ordering::Less) => self.neg_impl(a),
                _ => Ok(a),
            };
        }

        // Complex: abs is magnitude
        let complex = self.get_complex(a);
        if complex.is_some() {
            return self.magnitude(a);
        }

        let data = self.extract_num_data(a)?;
        match data {
            NumData::Fixnum(n) => Ok(self.i64_to_tagged(n.abs())),
            NumData::BigInt(n) => Ok(self.bigint_to_tagged(n.abs())),
            NumData::Rational(r) => Ok(self.rational_to_tagged(r.abs())),
            NumData::Real(f) => Ok(self.alloc_real(f.abs())),
        }
    }

    /// Maximum of two values
    pub fn numeric_max(&self, a: TaggedValue, b: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            let x = a.as_fixnum_unchecked();
            let y = b.as_fixnum_unchecked();
            return Ok(TaggedValue::fixnum(x.max(y)));
        }

        // The comparison refuses what is no real number, beside a NaN too,
        // and a NaN is the answer whichever of the two it is (#1320).
        let greater = self.numeric_gt(a, b)?;
        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let result = if greater || self.is_numeric_nan(a) {
            a
        } else {
            b
        };
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    /// Minimum of two values
    pub fn numeric_min(&self, a: TaggedValue, b: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            let x = a.as_fixnum_unchecked();
            let y = b.as_fixnum_unchecked();
            return Ok(TaggedValue::fixnum(x.min(y)));
        }

        // As in `numeric_max`.
        let less = self.numeric_lt(a, b)?;
        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let result = if less || self.is_numeric_nan(a) { a } else { b };
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    // =========================================================================
    // Transcendental Operations
    // =========================================================================

    /// The number `tv` as m·2ᵏ, with |m| between 1/2 and 4 and `k` even,
    /// where it is exact and `x`, the flonum nearest to it, is an infinity or
    /// so small that it lacks digits (#1337); `None` for any other number.
    #[inline]
    fn beyond_flonums(&self, tv: TaggedValue, x: f64) -> Option<(f64, i64)> {
        if (f64::MIN_POSITIVE..=f64::MAX).contains(&x.abs())
            || tv.is_fixnum()
            || !self.is_exact_number(tv)
        {
            return None;
        }
        self.to_bigrational(tv)
            .ok()
            .map(|x| mantissa_and_exponent(&x))
    }

    /// Square root
    pub fn numeric_sqrt(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        let complex = self.get_complex(a);
        let (real, imag) = complex.unwrap_or((a, TaggedValue::fixnum(0)));
        if self.is_exact_number(real)
            && self.is_exact_number(imag)
            && let Some((real, imag)) =
                exact_complex_sqrt(&self.to_bigrational(real)?, &self.to_bigrational(imag)?)
        {
            let real = self.rational_to_tagged(real);
            let imag = self.rational_to_tagged(imag);
            return Ok(self.simplify_complex_tagged(real, imag));
        }
        if let Some((real, imag)) = complex {
            let re_in = self.numeric_to_f64(real)?;
            let im_in = self.numeric_to_f64(imag)?;
            // Negative real axis: sqrt returns principal value with non-negative imag
            if re_in < 0.0 && im_in == 0.0 {
                let abs_sqrt = (-re_in).sqrt();
                let rv = self.alloc_real(0.0);
                let iv = self.alloc_real(abs_sqrt);
                return Ok(self.alloc_complex(rv, iv));
            }
            let c = Complex64::new(re_in, im_in);
            return Ok(self.complex64_to_tagged(if im_in == 0.0 {
                c.sqrt()
            } else {
                complex_sqrt(c)
            }));
        }

        // The sign of `a`, and the root of its magnitude.
        let x = self.numeric_to_f64(a)?;
        let (x, root) = match self.beyond_flonums(a, x) {
            // In two steps: 2^(k/2) alone may be out of range where the root
            // is not.
            Some((m, k)) => {
                let half = k / 2;
                let first = half / 2;
                let root = m.abs().sqrt() * (first as f64).exp2();
                (m, root * ((half - first) as f64).exp2())
            }
            // `-0.0` is its own root.
            None => (x, if x < 0.0 { -x } else { x }.sqrt()),
        };
        if x >= 0.0 {
            Ok(self.alloc_real(root))
        } else if x < 0.0 {
            // A negative real's principal root has a known exact zero real
            // component, as Chibi returns and imaginary literals read (#418).
            let iv = self.alloc_real(root);
            Ok(self.alloc_complex(TaggedValue::fixnum(0), iv))
        } else {
            // A NaN, which is in neither range. It is a real number (R7RS
            // §6.2.4), and so is its root (#1289).
            Ok(a)
        }
    }

    /// Square (x * x)
    pub fn numeric_square(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            let n = a.as_fixnum_unchecked();
            if let Some(sq) = n.checked_mul(n)
                && TaggedValue::fits_fixnum(sq)
            {
                return Ok(TaggedValue::fixnum(sq));
            }
            let big = BigInt::from(n) * BigInt::from(n);
            return Ok(self.alloc_bigint(big));
        }
        self.numeric_mul(a, a)
    }

    /// Exponentiation (base^power)
    pub fn numeric_expt(
        &self,
        base: TaggedValue,
        power: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        let inexact = self.is_inexact_number(base) || self.is_inexact_number(power);

        // Special case: 0^0 = 1
        if self.is_numeric_zero_tv(base) && self.is_numeric_zero_tv(power) {
            let one = TaggedValue::fixnum(1);
            return Ok(self.apply_contagion_tagged(one, inexact));
        }

        // Special case: 1^anything = 1
        if base.is_fixnum() && base.as_fixnum_unchecked() == 1 && self.is_number(power) {
            let one = TaggedValue::fixnum(1);
            return Ok(self.apply_contagion_tagged(one, inexact));
        }

        // An exact 0 or -1 to an exact integer of any size is exact (#1197).
        if base.is_fixnum()
            && let base @ (0 | -1) = base.as_fixnum_unchecked()
            && self.is_exact_number(power)
            && self.is_integer(power)
        {
            let power = self.extract_bigint(power)?;
            return match (base, power.is_negative()) {
                (0, true) => Err(NumericError::DivisionByZero),
                (0, false) => Ok(TaggedValue::fixnum(0)),
                _ => Ok(TaggedValue::fixnum(if power.bit(0) { -1 } else { 1 })),
            };
        }

        // Exact base with exact integer exponent → exact result, or an error
        // where that is too long to have: an infinity would be no answer, and
        // the wrong type where the program counts on an integer (#1393).
        if self.is_number(base) && !self.is_inexact_number(base) && self.is_integer(power) {
            let exp = if power.is_fixnum()
                && let Ok(exp) = u32::try_from(power.as_fixnum_unchecked().unsigned_abs())
            {
                exp
            } else if let Some((real, imag)) = self.get_complex(base)
                && real == TaggedValue::fixnum(0)
                && [1, -1].map(TaggedValue::fixnum).contains(&imag)
            {
                // The powers of i and -i go round in a circle.
                let power = self.extract_bigint(power)?;
                u32::from(power.magnitude().bit(0)) + 2 * u32::from(power.magnitude().bit(1))
            } else {
                return Err(NumericError::TooLarge);
            };
            let positive = self.exact_integer_power(base, exp)?;
            if self.numeric_ge(power, TaggedValue::fixnum(0))? {
                return Ok(positive);
            }
            // Negative integer exponent: 1/base^|exp|
            return self.numeric_div(TaggedValue::fixnum(1), positive);
        }

        // General case: use floating point / Complex64
        let base_complex = self.get_complex(base);
        let power_complex = self.get_complex(power);
        match (base_complex, power_complex) {
            (Some((br, bi)), Some((er, ei))) => {
                let bc = Complex64::new(self.numeric_to_f64(br)?, self.numeric_to_f64(bi)?);
                let ec = Complex64::new(self.numeric_to_f64(er)?, self.numeric_to_f64(ei)?);
                Ok(self.complex64_to_tagged(bc.powc(ec)))
            }
            (Some((br, bi)), None) => {
                let bc = Complex64::new(self.numeric_to_f64(br)?, self.numeric_to_f64(bi)?);
                let exp = self.numeric_to_f64(power)?;
                Ok(self.complex64_to_tagged(bc.powf(exp)))
            }
            (None, Some((er, ei))) => {
                let b = self.numeric_to_f64(base)?;
                let ec = Complex64::new(self.numeric_to_f64(er)?, self.numeric_to_f64(ei)?);
                let bc = Complex64::new(b, 0.0);
                Ok(self.complex64_to_tagged(bc.powc(ec)))
            }
            (None, None) => {
                let b = self.numeric_to_f64(base)?;
                let exp = self.numeric_to_f64(power)?;
                // Negative base with non-integer exponent → complex. A large
                // exact integer is an infinity as a flonum, whose `fract` is
                // a NaN, and its power is real all the same (#1565).
                if b < 0.0 && !self.is_integer(power) && exp.fract() != 0.0 {
                    let bc = Complex64::new(b, 0.0);
                    Ok(self.complex64_to_tagged(bc.powf(exp)))
                } else {
                    Ok(self.alloc_result(b.powf(exp)))
                }
            }
        }
    }

    /// How many bits the longest integer in the exact number `tv` has.
    fn longest_part(&self, tv: TaggedValue) -> Result<u64, NumericError> {
        if let Some((real, imag)) = self.get_complex(tv) {
            return Ok(self.longest_part(real)?.max(self.longest_part(imag)?));
        }
        let x = self.to_bigrational(tv)?;
        Ok(x.numer().bits().max(x.denom().bits()))
    }

    /// Compute exact integer power: base^exp where exp is non-negative and
    /// base an exact number, neither 0 nor 1 nor -1
    fn exact_integer_power(
        &self,
        base: TaggedValue,
        exp: u32,
    ) -> Result<TaggedValue, NumericError> {
        if exp == 0 {
            return Ok(TaggedValue::fixnum(1));
        }
        if exp == 1 {
            return Ok(base);
        }

        if base.is_fixnum()
            && let Some(result) = checked_pow_i64(base.as_fixnum_unchecked(), u64::from(exp))
        {
            return Ok(self.i64_to_tagged(result));
        }

        // A number of n bits is at least 2^(n-1).
        if (self.longest_part(base)? - 1).saturating_mul(u64::from(exp)) >= LONGEST_POWER {
            return Err(NumericError::TooLarge);
        }
        if self.is_complex(base) {
            let mut power = TaggedValue::fixnum(1);
            let mut square = base;
            for bit in 0..=exp.ilog2() {
                if bit > 0 {
                    square = self.mul_impl(square, square)?;
                }
                if exp >> bit & 1 == 1 {
                    power = self.mul_impl(power, square)?;
                }
            }
            return Ok(power);
        }

        let data = self.extract_num_data(base)?;
        match data {
            NumData::Fixnum(n) => Ok(self.bigint_to_tagged(BigInt::from(n).pow(exp))),
            NumData::BigInt(n) => Ok(self.bigint_to_tagged(n.pow(exp))),
            NumData::Rational(r) => {
                let numer = r.numer().pow(exp);
                let denom = r.denom().pow(exp);
                Ok(self.rational_to_tagged(BigRational::new(numer, denom)))
            }
            NumData::Real(_) => unreachable!("the power of an exact number"),
        }
    }

    /// Sine
    pub fn numeric_sin(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((real, imag)) = self.get_complex(a) {
            let c = Complex64::new(self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?);
            return Ok(self.complex64_to_tagged(c.sin()));
        }
        let x = self.numeric_to_f64(a)?;
        Ok(self.alloc_result(x.sin()))
    }

    /// Cosine
    pub fn numeric_cos(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((real, imag)) = self.get_complex(a) {
            let c = Complex64::new(self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?);
            return Ok(self.complex64_to_tagged(c.cos()));
        }
        let x = self.numeric_to_f64(a)?;
        Ok(self.alloc_result(x.cos()))
    }

    /// Tangent
    pub fn numeric_tan(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((real, imag)) = self.get_complex(a) {
            let c = Complex64::new(self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?);
            return Ok(self.complex64_to_tagged(c.tan()));
        }
        let x = self.numeric_to_f64(a)?;
        Ok(self.alloc_result(x.tan()))
    }

    /// The real and the imaginary part of a number, as flonums.
    fn f64_parts(&self, a: TaggedValue) -> Result<(f64, f64), NumericError> {
        let (real, imag) = self.get_complex(a).unwrap_or((a, TaggedValue::fixnum(0)));
        Ok((self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?))
    }

    /// Arc sine (returns complex for |x| > 1)
    pub fn numeric_asin(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        let (x, y) = self.f64_parts(a)?;
        if y != 0.0 {
            return Ok(self.complex64_to_tagged(complex_asin(Complex64::new(x, y))));
        }
        if x.abs() <= 1.0 {
            Ok(self.alloc_result(x.asin()))
        } else if x.abs() > 1.0 {
            // The side of the branch cut that R7RS §6.2.6's formula is on.
            let c = Complex64::new(FRAC_PI_2, -acosh(x.abs()));
            Ok(self.complex64_to_tagged(if x > 0.0 { c } else { -c }))
        } else {
            // A NaN, as in `numeric_sqrt`.
            Ok(self.alloc_real(x))
        }
    }

    /// Arc cosine (returns complex for |x| > 1)
    pub fn numeric_acos(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        let (x, y) = self.f64_parts(a)?;
        if y != 0.0 {
            return Ok(self.complex64_to_tagged(complex_acos(Complex64::new(x, y))));
        }
        if x.abs() <= 1.0 {
            Ok(self.alloc_result(x.acos()))
        } else if x.abs() > 1.0 {
            // π/2 less the arc sine.
            Ok(self.complex64_to_tagged(if x > 0.0 {
                Complex64::new(0.0, acosh(x))
            } else {
                Complex64::new(PI, -acosh(-x))
            }))
        } else {
            // A NaN, as in `numeric_sqrt`.
            Ok(self.alloc_real(x))
        }
    }

    /// Arc tangent (single argument)
    pub fn numeric_atan(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((real, imag)) = self.get_complex(a) {
            let c = Complex64::new(self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?);
            return Ok(self.complex64_to_tagged(complex_atan(c)));
        }
        let x = self.numeric_to_f64(a)?;
        Ok(self.alloc_result(x.atan()))
    }

    /// Arc tangent (two arguments - atan2)
    pub fn numeric_atan2(
        &self,
        y: TaggedValue,
        x: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        let y_val = self.numeric_to_f64(y)?;
        let x_val = self.numeric_to_f64(x)?;
        Ok(self.alloc_result(y_val.atan2(x_val)))
    }

    /// Exponential (e^x)
    pub fn numeric_exp(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((real, imag)) = self.get_complex(a) {
            let c = Complex64::new(self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?);
            return Ok(self.complex64_to_tagged(c.exp()));
        }
        let x = self.numeric_to_f64(a)?;
        Ok(self.alloc_result(x.exp()))
    }

    /// Natural logarithm (returns complex for negative reals)
    pub fn numeric_log(&self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((real, imag)) = self.get_complex(a) {
            let c = Complex64::new(self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?);
            return Ok(self.complex64_to_tagged(c.ln()));
        }
        // The sign of `a`, and the logarithm of its magnitude: -∞ for 0.
        let x = self.numeric_to_f64(a)?;
        let (x, log) = match self.beyond_flonums(a, x) {
            Some((m, k)) => (m, m.abs().ln() + k as f64 * LN_2),
            None => (x, x.abs().ln()),
        };
        if x >= 0.0 {
            Ok(self.alloc_real(log))
        } else if x < 0.0 {
            // Negative: log(x) = log(|x|) + πi
            Ok(self.complex64_to_tagged(Complex64::new(log, PI)))
        } else {
            // A NaN, as in `numeric_sqrt`.
            Ok(a)
        }
    }

    /// Logarithm with base: log_base(x) = log(x) / log(base)
    pub fn numeric_log_base(
        &self,
        x: TaggedValue,
        base: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        let x_log = self.numeric_log(x)?;
        let base_log = self.numeric_log(base)?;
        self.numeric_div(x_log, base_log)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two flonums' answers, on the path of their own (`two_flonums`), are
    /// the general path's, bit for bit: each operation against the
    /// implementation it goes round, and a NaN operand's one NaN.
    #[test]
    fn two_flonums_answer_as_the_general_path_does() {
        let heap = Heap::new();
        let values = [
            0.0,
            -0.0,
            1.0,
            -1.5,
            0.1,
            1e308,
            -1e308,
            5e-324,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            f64::from_bits(0xFFF0_0000_0000_0001),
        ];
        let bits = |heap: &Heap, v: TaggedValue| heap.get_real(v).expect("a flonum").to_bits();
        for x in values {
            for y in values {
                let (a, b) = (heap.alloc_real(x), heap.alloc_real(y));
                let fast = [
                    heap.numeric_add(a, b),
                    heap.numeric_sub(a, b),
                    heap.numeric_mul(a, b),
                    heap.numeric_div(a, b),
                ]
                .map(|v| v.unwrap());
                let nan = x.is_nan() || y.is_nan();
                if nan {
                    for v in fast {
                        assert_eq!(bits(&heap, v), f64::NAN.to_bits(), "{x} {y}");
                    }
                } else {
                    let slow = [
                        heap.add_impl(a, b),
                        heap.sub_impl(a, b),
                        heap.mul_impl(a, b),
                        heap.div_impl(a, b),
                    ]
                    .map(|v| v.unwrap());
                    for (v, w) in fast.into_iter().zip(slow) {
                        assert_eq!(bits(&heap, v), bits(&heap, w), "{x} {y}");
                    }
                    assert_eq!(heap.numeric_eq_impl(a, b).unwrap(), x == y);
                }
                let compared = [
                    heap.numeric_eq_cmp(a, b),
                    heap.numeric_lt(a, b),
                    heap.numeric_gt(a, b),
                    heap.numeric_le(a, b),
                    heap.numeric_ge(a, b),
                ]
                .map(|v| v.unwrap());
                assert_eq!(compared, [x == y, x < y, x > y, x <= y, x >= y], "{x} {y}");
            }
        }
    }

    /// The integers at which an operation changes its path: about 0, the
    /// ends of a fixnum, of an `i64` and of a flonum's exact integers, and
    /// some past them all.
    fn edges() -> Vec<BigInt> {
        let mut edges: Vec<BigInt> = (0..=7).map(BigInt::from).collect();
        for bits in [31u32, 32, 53, 59, 60, 61, 62, 63, 64, 65, 127, 128, 200] {
            let power = BigInt::from(2).pow(bits);
            edges.extend([&power - 1, power.clone(), power + 1]);
        }
        edges.push(BigInt::from(3).pow(38u32));
        let negated: Vec<BigInt> = edges.iter().skip(1).map(|n| -n).collect();
        edges.extend(negated);
        edges
    }

    /// `value` as an integer, held to be a fixnum exactly where one fits.
    fn integer(heap: &Heap, value: TaggedValue) -> BigInt {
        if value.is_fixnum() {
            return value.as_fixnum_unchecked().into();
        }
        let n = heap.get_bigint(value).expect("an exact integer");
        assert!(
            !n.to_i64().is_some_and(TaggedValue::fits_fixnum),
            "{n} fits a fixnum"
        );
        n
    }

    /// Every integer operation on every pair of [`edges`] answers what
    /// `num-bigint` does, as a fixnum where one fits; and on flonums, where
    /// both are flonums, that answer's flonum (#1197).
    #[test]
    fn integer_operations_answer_right_at_every_edge() {
        type Op = fn(&Heap, TaggedValue, TaggedValue) -> Result<TaggedValue, NumericError>;
        /// An operation's name, the operation, and what it answers.
        type Row = (&'static str, Op, fn(&BigInt, &BigInt) -> BigInt);
        fn floor(a: &BigInt, b: &BigInt) -> BigInt {
            let (q, r) = (a / b, a % b);
            let low = !r.is_zero() && r.is_negative() != b.is_negative();
            if low { q - 1 } else { q }
        }
        fn gcd(a: &BigInt, b: &BigInt) -> BigInt {
            let (mut a, mut b) = (a.abs(), b.abs());
            while !b.is_zero() {
                (a, b) = (b.clone(), a % b);
            }
            a
        }
        fn lcm(a: &BigInt, b: &BigInt) -> BigInt {
            if a.is_zero() || b.is_zero() {
                return BigInt::zero();
            }
            a.abs() / gcd(a, b) * b.abs()
        }
        let total: [Row; 5] = [
            ("+", Heap::numeric_add, |a, b| a + b),
            ("-", Heap::numeric_sub, |a, b| a - b),
            ("*", Heap::numeric_mul, |a, b| a * b),
            ("gcd", |h, a, b| h.gcd_many(&[a, b]), gcd),
            ("lcm", |h, a, b| h.lcm_many(&[a, b]), lcm),
        ];
        let divided: [Row; 5] = [
            ("quotient", Heap::numeric_quotient, |a, b| a / b),
            ("remainder", Heap::numeric_remainder, |a, b| a % b),
            ("modulo", Heap::numeric_modulo, |a, b| a - b * floor(a, b)),
            ("floor-quotient", Heap::numeric_floor_quotient, floor),
            ("floor-remainder", Heap::numeric_floor_remainder, |a, b| {
                a - b * floor(a, b)
            }),
        ];
        let mut heap = Heap::new();
        let edges = edges();
        // The flonum that is `n`, if one is.
        let flonum = |n: &BigInt| {
            let f = n.to_f64().expect("a flonum");
            (BigInt::from_f64(f).as_ref() == Some(n)).then_some(f)
        };
        for a in &edges {
            for b in &edges {
                let ops = total
                    .iter()
                    .chain(if b.is_zero() { &[][..] } else { &divided });
                for (name, op, expected) in ops {
                    let expected = expected(a, b);
                    let (x, y) = (
                        heap.bigint_to_tagged(a.clone()),
                        heap.bigint_to_tagged(b.clone()),
                    );
                    let answer = op(&mut heap, x, y).expect("an answer");
                    assert_eq!(integer(&heap, answer), expected, "({name} {a} {b})");
                    let (Some(x), Some(y)) = (flonum(a), flonum(b)) else {
                        continue;
                    };
                    let (x, y) = (heap.alloc_real(x), heap.alloc_real(y));
                    let answer = op(&mut heap, x, y).expect("an answer");
                    assert_eq!(
                        heap.get_real(answer),
                        expected.to_f64(),
                        "({name} {a}. {b}.)"
                    );
                }
            }
            let x = heap.bigint_to_tagged(a.clone());
            let answer = heap.numeric_abs(x).expect("an answer");
            assert_eq!(integer(&heap, answer), a.abs(), "(abs {a})");
            let answer = heap.numeric_neg(x).expect("an answer");
            assert_eq!(integer(&heap, answer), -a, "(- {a})");
        }
    }

    /// `lcm` and `gcd` read every argument, the ones after one equal to the
    /// last among them (#1197).
    #[test]
    fn lcm_reads_every_argument() {
        let heap = Heap::new();
        for (args, lcm, gcd) in [
            (&[3, 4, 5, 4][..], 60, 1),
            (&[2, 3, 5, 7, 3], 210, 1),
            (&[4, 6, 4], 12, 2),
            (&[6], 6, 6),
            (&[-6], 6, 6),
            (&[4, 0, 6, 0], 0, 2),
        ] {
            let args: Vec<_> = args.iter().map(|&n| TaggedValue::fixnum(n)).collect();
            assert_eq!(heap.lcm_many(&args).unwrap(), TaggedValue::fixnum(lcm));
            assert_eq!(heap.gcd_many(&args).unwrap(), TaggedValue::fixnum(gcd));
        }
        // After a zero too, and past a second one (#1320).
        let [zero, half] = [0.0, 0.5].map(|f| heap.alloc_real(f));
        let zeros = heap.lcm_many(&[zero, TaggedValue::fixnum(0), zero]);
        assert_eq!(heap.get_real(zeros.unwrap()), Some(0.0));
        for wrong in [half, TaggedValue::NULL] {
            assert!(heap.lcm_many(&[TaggedValue::fixnum(0), wrong]).is_err());
        }
    }

    /// `gcd` and `lcm` of one argument are its magnitude, a bignum's and a
    /// flonum's as a fixnum's (#1297).
    #[test]
    fn gcd_and_lcm_of_one_argument_are_not_negative() {
        type Op = fn(&Heap, &[TaggedValue]) -> Result<TaggedValue, NumericError>;
        let heap = Heap::new();
        for n in edges() {
            let exact = heap.bigint_to_tagged(n.clone());
            let f = n.to_f64().expect("a flonum");
            let flonum = heap.alloc_real(f);
            for (name, op) in [("gcd", Heap::gcd_many as Op), ("lcm", Heap::lcm_many)] {
                let answer = op(&heap, &[exact]).expect("an answer");
                assert_eq!(integer(&heap, answer), n.abs(), "({name} {n})");
                let answer = op(&heap, &[flonum]).expect("an answer");
                assert_eq!(heap.get_real(answer), Some(f.abs()), "({name} {f:?})");
            }
        }
    }

    /// An exact 0, 1 or -1 to an integer past a `u32`, or past an `i64`, is
    /// exact, and another number's power there is refused, not a truncated
    /// exponent's (#1197) or an infinity (#1393).
    #[test]
    fn a_power_reads_its_whole_exponent() {
        let heap = Heap::new();
        for exponent in edges() {
            let power = heap.bigint_to_tagged(exponent.clone());
            for base in [0, 1, -1] {
                let answer = heap.numeric_expt(TaggedValue::fixnum(base), power);
                let expected = match base {
                    0 if exponent.is_negative() => {
                        assert!(matches!(answer, Err(NumericError::DivisionByZero)));
                        continue;
                    }
                    0 => i64::from(exponent.is_zero()),
                    -1 if exponent.bit(0) => -1,
                    _ => 1,
                };
                assert_eq!(
                    answer.unwrap(),
                    TaggedValue::fixnum(expected),
                    "(expt {base} {exponent})"
                );
            }
        }
        for exponent in [1i64 << 32, (1 << 32) + 1, 1 << 59] {
            for power in [exponent, -exponent].map(TaggedValue::fixnum) {
                let answer = heap.numeric_expt(TaggedValue::fixnum(2), power);
                assert_eq!(answer, Err(NumericError::TooLarge), "(expt 2 {exponent})");
            }
        }
        // The powers of i go round, however large the exponent.
        let i = heap.alloc_complex(TaggedValue::fixnum(0), TaggedValue::fixnum(1));
        for (exponent, expected) in [(0i64, 1), (2, -1), (1 << 40, 1), ((1 << 40) + 2, -1)] {
            for power in [exponent, -exponent].map(TaggedValue::fixnum) {
                let answer = heap.numeric_expt(i, power).unwrap();
                assert_eq!(answer, TaggedValue::fixnum(expected), "(expt i {exponent})");
            }
        }
        // By the length of the power, not by the exponent alone.
        let long = heap.bigint_to_tagged(BigInt::one() << 1000);
        let answer = heap.numeric_expt(long, TaggedValue::fixnum(1 << 23));
        assert_eq!(answer, Err(NumericError::TooLarge));
        assert!(heap.numeric_expt(long, TaggedValue::fixnum(8)).is_ok());
    }

    /// The ordering predicates put a flonum among the exact numbers where it
    /// is, not where they round to it, and an infinity past them all (#1198).
    #[test]
    fn a_flonum_compares_exactly_with_an_exact_number() {
        use std::cmp::Ordering;
        let heap = Heap::new();
        let mut exact: Vec<BigRational> = edges().into_iter().map(BigRational::from).collect();
        let huge = BigInt::from(10).pow(400u32);
        exact.extend([
            BigRational::new(1.into(), 3.into()),
            BigRational::new(1.into(), 10.into()),
            BigRational::new(1.into(), 2.into()),
            BigRational::new(BigInt::from(2).pow(80u32) + 1, 2.into()),
            BigRational::new(huge.clone(), 3.into()),
            BigRational::from(huge.clone()),
            BigRational::from(-huge),
        ]);
        let mut flonums = vec![0.0, -0.0, 0.1, 0.5, 1.0 / 3.0, f64::MAX, f64::MIN, 5e-324];
        flonums.extend([f64::INFINITY, f64::NEG_INFINITY]);
        flonums.extend(edges().iter().filter_map(ToPrimitive::to_f64));
        for number in &exact {
            let e = heap.rational_to_tagged(number.clone());
            for &f in &flonums {
                let expected = match BigRational::from_float(f) {
                    Some(f) => number.cmp(&f),
                    None if f > 0.0 => Ordering::Less,
                    None => Ordering::Greater,
                };
                let real = heap.alloc_real(f);
                let answers = |a, b| {
                    [
                        heap.numeric_lt(a, b),
                        heap.numeric_le(a, b),
                        heap.numeric_eq_cmp(a, b),
                        heap.numeric_ge(a, b),
                        heap.numeric_gt(a, b),
                    ]
                    .map(|answer| answer.expect("two reals"))
                };
                let as_answers = |order: Ordering| {
                    [
                        order.is_lt(),
                        order.is_le(),
                        order.is_eq(),
                        order.is_ge(),
                        order.is_gt(),
                    ]
                };
                assert_eq!(answers(e, real), as_answers(expected), "{number} {f:e}");
                assert_eq!(
                    answers(real, e),
                    as_answers(expected.reverse()),
                    "{f:e} {number}"
                );
            }
            let nan = heap.alloc_real(f64::NAN);
            assert!(!heap.numeric_lt(e, nan).unwrap() && !heap.numeric_ge(nan, e).unwrap());
        }
        let real = heap.alloc_real(f64::INFINITY);
        assert!(heap.numeric_lt(real, TaggedValue::NULL).is_err());
        assert!(heap.numeric_ge(TaggedValue::NULL, real).is_err());
    }

    /// A NaN an operation works out is `f64::NAN`, whatever its operands are
    /// and whatever processor runs it (#634): of operands that are no NaN,
    /// where an x86 processor makes one of the other sign, and of an operand
    /// that is a NaN of other bits, where every processor passes those on. So
    /// two such answers are `eqv?`.
    #[test]
    fn an_operations_nan_is_the_one_nan() {
        type Op = fn(&Heap, TaggedValue, TaggedValue) -> Result<TaggedValue, NumericError>;
        const INF: f64 = f64::INFINITY;
        let odd = f64::from_bits(0xFFF8_0000_0000_0001);
        let binary: [(&str, Op, f64, f64); 4] = [
            ("+", |h, a, b| h.numeric_add(a, b), INF, -INF),
            ("-", |h, a, b| h.numeric_sub(a, b), INF, INF),
            ("*", |h, a, b| h.numeric_mul(a, b), 0.0, INF),
            ("/", |h, a, b| h.numeric_div(a, b), 0.0, 0.0),
        ];
        let unary: [(&str, Op, f64); 7] = [
            ("sin", |h, a, _| h.numeric_sin(a), INF),
            ("cos", |h, a, _| h.numeric_cos(a), INF),
            ("tan", |h, a, _| h.numeric_tan(a), INF),
            ("exp", |h, a, _| h.numeric_exp(a), odd),
            ("atan", |h, a, _| h.numeric_atan(a), odd),
            ("expt", |h, a, b| h.numeric_expt(a, b), odd),
            ("atan2", |h, a, b| h.numeric_atan2(a, b), odd),
        ];
        let heap = Heap::new();
        let check = |name: &str, op: Op, x: f64, y: f64| {
            let answer = op(&heap, heap.alloc_real(x), heap.alloc_real(y)).expect(name);
            let bits = heap.get_real(answer).map(f64::to_bits);
            assert_eq!(bits, Some(f64::NAN.to_bits()), "({name} {x} {y})");
        };
        for (name, op, x, y) in binary {
            check(name, op, x, y);
            for (x, y) in [(odd, 1.0), (1.0, odd), (odd, odd)] {
                check(name, op, x, y);
            }
        }
        for (name, op, x) in unary {
            check(name, op, x, 2.0);
            check(name, op, odd, 2.0);
        }
        // A flonum with an exact number takes the general paths.
        for (name, op, _, _) in binary {
            let (odd, one) = (heap.alloc_real(odd), TaggedValue::fixnum(3));
            for (a, b) in [(odd, one), (one, odd)] {
                let answer = heap.get_real(op(&heap, a, b).expect(name));
                assert_eq!(answer.map(f64::to_bits), Some(f64::NAN.to_bits()), "{name}");
            }
        }
        let polar = heap.make_polar(heap.alloc_real(INF), heap.alloc_real(0.0));
        let (_, imag) = heap.get_complex(polar.unwrap()).expect("a part is a NaN");
        assert_eq!(
            heap.get_real(imag).map(f64::to_bits),
            Some(f64::NAN.to_bits())
        );
    }
}
