//! Numeric operations for the Heap
//!
//! This module contains all numeric operations that work directly on TaggedValues.
//! Each method operates on a heap number's cases (`HeapNumber`: BigInt, Rational, Real, Complex)
//! directly, with inline fixnum fast paths.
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
use num_bigint::{BigInt, Sign};
use num_complex::Complex64;
use num_rational::BigRational;
use num_traits::{FromPrimitive, One, Pow, Signed, ToPrimitive, Zero};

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

/// Banker's rounding for f64 (ties to even)
fn bankers_round(x: f64) -> f64 {
    let rounded = x.round();
    let frac = x - x.floor();
    let is_midpoint = (frac - 0.5).abs() < 1e-10;
    if is_midpoint {
        let floor_val = x.floor();
        let ceil_val = x.ceil();
        if floor_val % 2.0 == 0.0 {
            floor_val
        } else {
            ceil_val
        }
    } else {
        rounded
    }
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
            HeapNumber::BigInt(n) => n.sign() == Sign::NoSign,
            HeapNumber::Rational(r) => r.is_zero(),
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
            HeapNumber::BigInt(n) => Ok(n.to_f64().unwrap_or(f64::INFINITY)),
            HeapNumber::Rational(r) => Ok(r.to_f64().unwrap_or(f64::INFINITY)),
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
    fn i64_to_tagged(&mut self, n: i64) -> TaggedValue {
        if TaggedValue::fits_fixnum(n) {
            return TaggedValue::fixnum(n);
        }
        self.alloc_bigint(BigInt::from(n))
    }

    /// Convert BigInt to tagged, using fixnum if it fits
    #[inline]
    fn bigint_to_tagged(&mut self, n: BigInt) -> TaggedValue {
        if let Some(i) = n.to_i64()
            && TaggedValue::fits_fixnum(i)
        {
            return TaggedValue::fixnum(i);
        }
        self.alloc_bigint(n)
    }

    /// Convert BigRational to tagged, simplifying to integer if possible
    #[inline]
    fn rational_to_tagged(&mut self, r: BigRational) -> TaggedValue {
        if r.is_integer() {
            return self.bigint_to_tagged(r.numer().clone());
        }
        self.alloc_rational(r)
    }

    /// Convert Complex64 to tagged, simplifying if imaginary is near zero
    #[inline]
    fn complex64_to_tagged(&mut self, c: Complex64) -> TaggedValue {
        if c.im.abs() < 1e-15 {
            self.alloc_real(c.re)
        } else {
            let real = self.alloc_real(c.re);
            let imag = self.alloc_real(c.im);
            self.alloc_complex(real, imag)
        }
    }

    /// Simplify complex: if imag is exact zero return real; if imag is inexact
    /// zero return real as inexact; otherwise alloc complex.
    fn simplify_complex_tagged(&mut self, real: TaggedValue, imag: TaggedValue) -> TaggedValue {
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
    fn to_inexact_tagged(&mut self, tv: TaggedValue) -> TaggedValue {
        if tv.is_fixnum() {
            return self.alloc_real(tv.as_fixnum_unchecked() as f64);
        }
        let Some(number) = self.number(tv) else {
            return tv;
        };
        match number {
            HeapNumber::BigInt(n) => {
                let f = n.to_f64().unwrap_or(f64::INFINITY);
                self.alloc_real(f)
            }
            HeapNumber::Rational(r) => {
                let f = r.to_f64().unwrap_or(f64::INFINITY);
                self.alloc_real(f)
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
    fn apply_contagion_tagged(&mut self, result: TaggedValue, inexact: bool) -> TaggedValue {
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

    /// The flonum `result`, an operation's answer for `x` and `y`: the one
    /// NaN [`f64::NAN`] where either operand is a NaN, as on the general
    /// path.
    #[inline(always)]
    fn alloc_flonum_result(&mut self, x: f64, y: f64, result: f64) -> TaggedValue {
        if x.is_nan() || y.is_nan() {
            return self.alloc_real(f64::NAN);
        }
        self.alloc_real(result)
    }

    // =========================================================================
    // Data Extraction Helpers
    // =========================================================================

    /// Extract non-complex numeric data from a TaggedValue (clones BigInt/Rational)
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
            HeapNumber::BigInt(n) => Ok(NumData::BigInt(n.clone())),
            HeapNumber::Rational(r) => Ok(NumData::Rational(r.clone())),
            HeapNumber::Real(f) => Ok(NumData::Real(f)),
            _ => Err(NumericError::NotANumber {
                got: "non-numeric".into(),
            }),
        }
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
            HeapNumber::BigInt(n) => Ok(n.clone()),
            HeapNumber::Rational(r) if r.is_integer() => Ok(r.numer().clone()),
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

    /// Extract integer value from exponent if it's an exact integer
    fn exponent_as_integer_tv(&self, tv: TaggedValue) -> Option<i64> {
        if tv.is_fixnum() {
            return Some(tv.as_fixnum_unchecked());
        }
        let number = self.number(tv)?;
        match number {
            HeapNumber::BigInt(n) => n.to_i64(),
            HeapNumber::Rational(r) if r.is_integer() => r.numer().to_i64(),
            _ => None,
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
            HeapNumber::BigInt(n) => Ok(BigRational::from(n.clone())),
            HeapNumber::Rational(r) => Ok(r.clone()),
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

        if let Some((x, y)) = self.two_flonums(a, b) {
            return Ok(x == y);
        }

        // NaN is never equal to anything
        if self.is_numeric_nan(a) || self.is_numeric_nan(b) {
            return Ok(false);
        }

        self.numeric_eq_impl(a, b)
    }

    /// Equality implementation (no NaN check)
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
                Ok(self.is_numeric_zero_tv(ai) && self.numeric_eq_impl(ar, b)?)
            }
            (None, Some((br, bi))) => {
                Ok(self.is_numeric_zero_tv(bi) && self.numeric_eq_impl(a, br)?)
            }
            (None, None) => self.eq_real_values(a, b),
        }
    }

    /// Equality for non-complex values
    fn eq_real_values(&self, a: TaggedValue, b: TaggedValue) -> Result<bool, NumericError> {
        // fixnum vs fixnum (already handled above, but just in case)
        if a.is_fixnum() && b.is_fixnum() {
            return Ok(a.as_fixnum_unchecked() == b.as_fixnum_unchecked());
        }

        // fixnum vs object
        if a.is_fixnum() {
            return self.eq_fixnum_vs_object(a.as_fixnum_unchecked(), b);
        }
        if b.is_fixnum() {
            return self.eq_fixnum_vs_object(b.as_fixnum_unchecked(), a);
        }

        // Both should be objects at this point
        let (Some(x), Some(y)) = (self.number(a), self.number(b)) else {
            return Err(NumericError::NotANumber {
                got: "non-numeric".into(),
            });
        };
        match (x, y) {
            (HeapNumber::BigInt(x), HeapNumber::BigInt(y)) => Ok(x == y),
            (HeapNumber::Rational(x), HeapNumber::Rational(y)) => Ok(x == y),
            (HeapNumber::Real(x), HeapNumber::Real(y)) => Ok(x == y),

            // BigInt vs Rational
            (HeapNumber::BigInt(x), HeapNumber::Rational(y))
            | (HeapNumber::Rational(y), HeapNumber::BigInt(x)) => {
                Ok(BigRational::from(x.clone()) == *y)
            }

            // Real vs exact types
            (HeapNumber::Real(x), HeapNumber::BigInt(y))
            | (HeapNumber::BigInt(y), HeapNumber::Real(x)) => Self::compare_real_exact_bigint(x, y),
            (HeapNumber::Real(x), HeapNumber::Rational(y))
            | (HeapNumber::Rational(y), HeapNumber::Real(x)) => {
                // An infinity equals no exact number, one whose own flonum is
                // an infinity among them.
                Ok(BigRational::from_float(x).is_some_and(|x| x == *y))
            }

            _ => Err(NumericError::NotANumber {
                got: "non-numeric".into(),
            }),
        }
    }

    /// Compare fixnum to an object for equality
    fn eq_fixnum_vs_object(&self, n: i64, obj: TaggedValue) -> Result<bool, NumericError> {
        let Some(number) = self.number(obj) else {
            return Err(NumericError::NotANumber {
                got: "non-numeric".into(),
            });
        };
        match number {
            HeapNumber::BigInt(y) => Ok(BigInt::from(n) == *y),
            HeapNumber::Rational(y) => Ok(BigRational::from(BigInt::from(n)) == *y),
            HeapNumber::Real(y) => Self::compare_real_exact_bigint(y, &BigInt::from(n)),
            _ => Err(NumericError::NotANumber {
                got: "non-numeric".into(),
            }),
        }
    }

    /// Compare a Real (f64) to an exact integer (BigInt)
    fn compare_real_exact_bigint(real: f64, exact: &BigInt) -> Result<bool, NumericError> {
        if real.fract() != 0.0 || !real.is_finite() {
            return Ok(false);
        }
        if let Some(real_as_bigint) = num_bigint::BigInt::from_f64(real) {
            Ok(real_as_bigint == *exact)
        } else {
            Ok(real == exact.to_f64().unwrap_or(f64::INFINITY))
        }
    }

    /// Check if a < b numerically
    pub fn numeric_lt(&self, a: TaggedValue, b: TaggedValue) -> Result<bool, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            return Ok(a.as_fixnum_unchecked() < b.as_fixnum_unchecked());
        }
        self.compare_ordered(a, b, |x, y| x < y, |x, y| x < y)
    }

    /// Check if a <= b numerically
    pub fn numeric_le(&self, a: TaggedValue, b: TaggedValue) -> Result<bool, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            return Ok(a.as_fixnum_unchecked() <= b.as_fixnum_unchecked());
        }
        self.compare_ordered(a, b, |x, y| x <= y, |x, y| x <= y)
    }

    /// Check if a > b numerically
    pub fn numeric_gt(&self, a: TaggedValue, b: TaggedValue) -> Result<bool, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            return Ok(a.as_fixnum_unchecked() > b.as_fixnum_unchecked());
        }
        self.compare_ordered(a, b, |x, y| x > y, |x, y| x > y)
    }

    /// Check if a >= b numerically
    pub fn numeric_ge(&self, a: TaggedValue, b: TaggedValue) -> Result<bool, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            return Ok(a.as_fixnum_unchecked() >= b.as_fixnum_unchecked());
        }
        self.compare_ordered(a, b, |x, y| x >= y, |x, y| x >= y)
    }

    /// Ordered comparison helper (rejects complex, handles NaN)
    fn compare_ordered(
        &self,
        a: TaggedValue,
        b: TaggedValue,
        f64_cmp: impl Fn(f64, f64) -> bool,
        rat_cmp: impl Fn(&BigRational, &BigRational) -> bool,
    ) -> Result<bool, NumericError> {
        if let Some((x, y)) = self.two_flonums(a, b) {
            return Ok(f64_cmp(x, y));
        }
        // NaN comparisons always return false
        if self.is_numeric_nan(a) || self.is_numeric_nan(b) {
            return Ok(false);
        }
        // Complex numbers can't be ordered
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
        // Both exact - use BigRational for precision
        let ar = self.to_bigrational(a)?;
        let br = self.to_bigrational(b)?;
        Ok(rat_cmp(&ar, &br))
    }

    /// The sign of `exact - flonum`, no NaN, as -1, 0 or 1. Exactly, so that
    /// the ordering predicates are transitive (R7RS §6.2.6, #1198): rounding
    /// `exact` to a flonum keeps the order of what it tells apart, and what
    /// it does not is compared as it is.
    fn exact_minus_flonum(&self, exact: TaggedValue, flonum: f64) -> Result<f64, NumericError> {
        let rounded = self.numeric_to_f64(exact)?;
        let order = if flonum.is_infinite() {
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
    pub fn numeric_add(
        &mut self,
        a: TaggedValue,
        b: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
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

        if let Some((x, y)) = self.two_flonums(a, b) {
            return Ok(self.alloc_flonum_result(x, y, x + y));
        }

        // NaN propagation
        if self.is_numeric_nan(a) || self.is_numeric_nan(b) {
            return Ok(self.alloc_real(f64::NAN));
        }

        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let result = self.add_impl(a, b)?;
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    /// Add implementation without contagion (for complex recursion)
    fn add_impl(&mut self, a: TaggedValue, b: TaggedValue) -> Result<TaggedValue, NumericError> {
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
    fn add_real(&mut self, a: NumData, b: NumData) -> Result<TaggedValue, NumericError> {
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

            (NumData::Real(x), NumData::Real(y)) => Ok(self.alloc_real(x + y)),
            (NumData::Real(x), NumData::Fixnum(y)) | (NumData::Fixnum(y), NumData::Real(x)) => {
                Ok(self.alloc_real(x + y as f64))
            }
            (NumData::Real(x), NumData::BigInt(y)) | (NumData::BigInt(y), NumData::Real(x)) => {
                Ok(self.alloc_real(x + y.to_f64().unwrap_or(f64::INFINITY)))
            }
            (NumData::Real(x), NumData::Rational(y)) | (NumData::Rational(y), NumData::Real(x)) => {
                Ok(self.alloc_real(x + y.to_f64().unwrap_or(f64::INFINITY)))
            }
        }
    }

    /// Subtract: a - b
    pub fn numeric_sub(
        &mut self,
        a: TaggedValue,
        b: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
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

        if let Some((x, y)) = self.two_flonums(a, b) {
            return Ok(self.alloc_flonum_result(x, y, x - y));
        }

        if self.is_numeric_nan(a) || self.is_numeric_nan(b) {
            return Ok(self.alloc_real(f64::NAN));
        }

        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let result = self.sub_impl(a, b)?;
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    /// Subtract implementation without contagion
    fn sub_impl(&mut self, a: TaggedValue, b: TaggedValue) -> Result<TaggedValue, NumericError> {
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
    fn sub_real(&mut self, a: NumData, b: NumData) -> Result<TaggedValue, NumericError> {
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

            (NumData::Real(x), NumData::Real(y)) => Ok(self.alloc_real(x - y)),
            (NumData::Real(x), NumData::Fixnum(y)) => Ok(self.alloc_real(x - y as f64)),
            (NumData::Fixnum(x), NumData::Real(y)) => Ok(self.alloc_real(x as f64 - y)),
            (NumData::Real(x), NumData::BigInt(y)) => {
                Ok(self.alloc_real(x - y.to_f64().unwrap_or(f64::INFINITY)))
            }
            (NumData::BigInt(x), NumData::Real(y)) => {
                Ok(self.alloc_real(x.to_f64().unwrap_or(f64::INFINITY) - y))
            }
            (NumData::Real(x), NumData::Rational(y)) => {
                Ok(self.alloc_real(x - y.to_f64().unwrap_or(f64::INFINITY)))
            }
            (NumData::Rational(x), NumData::Real(y)) => {
                Ok(self.alloc_real(x.to_f64().unwrap_or(f64::INFINITY) - y))
            }
        }
    }

    /// Multiply: a * b
    pub fn numeric_mul(
        &mut self,
        a: TaggedValue,
        b: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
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

        if let Some((x, y)) = self.two_flonums(a, b) {
            return Ok(self.alloc_flonum_result(x, y, x * y));
        }

        if self.is_numeric_nan(a) || self.is_numeric_nan(b) {
            return Ok(self.alloc_real(f64::NAN));
        }

        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let result = self.mul_impl(a, b)?;
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    /// Multiply implementation without contagion
    fn mul_impl(&mut self, a: TaggedValue, b: TaggedValue) -> Result<TaggedValue, NumericError> {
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
    fn mul_real(&mut self, a: NumData, b: NumData) -> Result<TaggedValue, NumericError> {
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

            (NumData::Real(x), NumData::Real(y)) => Ok(self.alloc_real(x * y)),
            (NumData::Real(x), NumData::Fixnum(y)) | (NumData::Fixnum(y), NumData::Real(x)) => {
                Ok(self.alloc_real(x * y as f64))
            }
            (NumData::Real(x), NumData::BigInt(y)) | (NumData::BigInt(y), NumData::Real(x)) => {
                Ok(self.alloc_real(x * y.to_f64().unwrap_or(f64::INFINITY)))
            }
            (NumData::Real(x), NumData::Rational(y)) | (NumData::Rational(y), NumData::Real(x)) => {
                Ok(self.alloc_real(x * y.to_f64().unwrap_or(f64::INFINITY)))
            }
        }
    }

    /// Divide: a / b
    pub fn numeric_div(
        &mut self,
        a: TaggedValue,
        b: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        if let Some((x, y)) = self.two_flonums(a, b) {
            return Ok(self.alloc_flonum_result(x, y, x / y));
        }

        // NaN propagation
        if self.is_numeric_nan(a) || self.is_numeric_nan(b) {
            return Ok(self.alloc_real(f64::NAN));
        }

        // Division by zero.
        if self.is_numeric_zero_tv(b) {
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
                return Ok(self.alloc_real(x / y));
            }

            // A complex operand has no single f64. It cannot fall through
            // either: `div_impl`'s complex path divides by the exact zero it
            // computes for the denominator, which panics in `BigRational`.
            return Ok(self.alloc_real(f64::INFINITY));
        }

        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let result = self.div_impl(a, b)?;
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    /// Divide implementation without contagion
    fn div_impl(&mut self, a: TaggedValue, b: TaggedValue) -> Result<TaggedValue, NumericError> {
        let a_complex = self.get_complex(a);
        let b_complex = self.get_complex(b);
        match (a_complex, b_complex) {
            (Some((ar, ai)), Some((br, bi))) => {
                // (a+bi)/(c+di) = (ac+bd)/(c²+d²) + (bc-ad)/(c²+d²)i
                let c2 = self.mul_impl(br, br)?;
                let d2 = self.mul_impl(bi, bi)?;
                let denom = self.add_impl(c2, d2)?;
                let ac = self.mul_impl(ar, br)?;
                let bd = self.mul_impl(ai, bi)?;
                let num_real = self.add_impl(ac, bd)?;
                let real = self.div_impl(num_real, denom)?;
                let bc = self.mul_impl(ai, br)?;
                let ad = self.mul_impl(ar, bi)?;
                let num_imag = self.sub_impl(bc, ad)?;
                // Re-compute denom (since div_impl consumed the first one)
                let c2b = self.mul_impl(br, br)?;
                let d2b = self.mul_impl(bi, bi)?;
                let denom2 = self.add_impl(c2b, d2b)?;
                let imag = self.div_impl(num_imag, denom2)?;
                return Ok(self.simplify_complex_tagged(real, imag));
            }
            (Some((ar, ai)), None) => {
                let real = self.div_impl(ar, b)?;
                let imag = self.div_impl(ai, b)?;
                return Ok(self.simplify_complex_tagged(real, imag));
            }
            (None, Some((br, bi))) => {
                // a / (c+di) = a(c-di) / (c²+d²)
                let c2 = self.mul_impl(br, br)?;
                let d2 = self.mul_impl(bi, bi)?;
                let denom = self.add_impl(c2, d2)?;
                let ac = self.mul_impl(a, br)?;
                let ad = self.mul_impl(a, bi)?;
                let neg_ad = self.neg_impl(ad)?;
                let real = self.div_impl(ac, denom)?;
                let c2b = self.mul_impl(br, br)?;
                let d2b = self.mul_impl(bi, bi)?;
                let denom2 = self.add_impl(c2b, d2b)?;
                let imag = self.div_impl(neg_ad, denom2)?;
                return Ok(self.simplify_complex_tagged(real, imag));
            }
            (None, None) => {}
        }

        let a_data = self.extract_num_data(a)?;
        let b_data = self.extract_num_data(b)?;
        self.div_real(a_data, b_data)
    }

    /// Divide two non-complex numeric values
    fn div_real(&mut self, a: NumData, b: NumData) -> Result<TaggedValue, NumericError> {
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

            (NumData::Real(x), NumData::Real(y)) => Ok(self.alloc_real(x / y)),
            (NumData::Real(x), NumData::Fixnum(y)) => Ok(self.alloc_real(x / y as f64)),
            (NumData::Fixnum(x), NumData::Real(y)) => Ok(self.alloc_real(x as f64 / y)),
            (NumData::Real(x), NumData::BigInt(y)) => {
                Ok(self.alloc_real(x / y.to_f64().unwrap_or(f64::INFINITY)))
            }
            (NumData::BigInt(x), NumData::Real(y)) => {
                Ok(self.alloc_real(x.to_f64().unwrap_or(f64::INFINITY) / y))
            }
            (NumData::Real(x), NumData::Rational(y)) => {
                Ok(self.alloc_real(x / y.to_f64().unwrap_or(f64::INFINITY)))
            }
            (NumData::Rational(x), NumData::Real(y)) => {
                Ok(self.alloc_real(x.to_f64().unwrap_or(f64::INFINITY) / y))
            }
        }
    }

    /// Negate: -a
    pub fn numeric_neg(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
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
    fn neg_impl(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            let n = a.as_fixnum_unchecked();
            if let Some(neg) = n.checked_neg()
                && TaggedValue::fits_fixnum(neg)
            {
                return Ok(TaggedValue::fixnum(neg));
            }
            return Ok(self.alloc_bigint(-BigInt::from(n)));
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
        &mut self,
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
        &mut self,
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
        &mut self,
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
        &mut self,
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
        &mut self,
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
    pub fn real_part(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            return Ok(a);
        }
        let Some(number) = self.number(a) else {
            return Err(NumericError::NotANumber {
                got: "non-numeric".into(),
            });
        };
        match number {
            HeapNumber::BigInt(_) | HeapNumber::Rational(_) | HeapNumber::Real(_) => Ok(a),
            HeapNumber::Complex { real, .. } => Ok(real),
        }
    }

    /// Extract imaginary part of a number
    pub fn imag_part(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            return Ok(TaggedValue::fixnum(0));
        }
        let Some(number) = self.number(a) else {
            return Err(NumericError::NotANumber {
                got: "non-numeric".into(),
            });
        };
        match number {
            HeapNumber::BigInt(_) | HeapNumber::Rational(_) | HeapNumber::Real(_) => {
                Ok(TaggedValue::fixnum(0))
            }
            HeapNumber::Complex { imag, .. } => Ok(imag),
        }
    }

    /// Compute magnitude (|z|), preserving an exactly representable result.
    pub fn magnitude(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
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
            return Ok(self.alloc_real((r * r + i * i).sqrt()));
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
    pub fn angle(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        // A real is the complex number with a `+0.0` imaginary part, so both
        // cases are one `atan2` over the components. That is also what makes
        // `-0.0` come out at pi: `atan2` reads the sign bit, where the
        // ordering test this replaced could not see one.
        let (real, imag) = self.get_complex(a).unwrap_or((a, TaggedValue::fixnum(0)));
        self.numeric_atan2(imag, real)
    }

    /// Construct complex from rectangular coordinates
    pub fn make_rectangular(
        &mut self,
        real: TaggedValue,
        imag: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        // If imag is fixnum 0, return real directly
        if imag.is_fixnum() && imag.as_fixnum_unchecked() == 0 {
            return Ok(real);
        }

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
        &mut self,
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
        let real = r * theta.cos();
        let imag = r * theta.sin();

        if imag.abs() < 1e-15 {
            Ok(self.alloc_real(real))
        } else {
            let rv = self.alloc_real(real);
            let iv = self.alloc_real(imag);
            Ok(self.alloc_complex(rv, iv))
        }
    }

    // =========================================================================
    // Number Theory Operations
    // =========================================================================

    /// Get numerator of a rational number
    pub fn numerator(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            return Ok(a);
        }
        // Extract data before mutable ops
        let data = self.extract_num_data(a)?;
        match data {
            NumData::Fixnum(n) => Ok(TaggedValue::fixnum(n)),
            NumData::BigInt(_) => Ok(a),
            NumData::Rational(r) => Ok(self.bigint_to_tagged(r.numer().clone())),
            NumData::Real(f) => {
                let r = float_to_exact_rational(f)?;
                Ok(self.alloc_real(r.numer().to_f64().unwrap_or(f64::INFINITY)))
            }
        }
    }

    /// Get denominator of a rational number
    pub fn denominator(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            return Ok(TaggedValue::fixnum(1));
        }
        let data = self.extract_num_data(a)?;
        match data {
            NumData::Fixnum(_) => Ok(TaggedValue::fixnum(1)),
            NumData::BigInt(_) => Ok(TaggedValue::fixnum(1)),
            NumData::Rational(r) => Ok(self.bigint_to_tagged(r.denom().clone())),
            NumData::Real(f) => {
                let r = float_to_exact_rational(f)?;
                Ok(self.alloc_real(r.denom().to_f64().unwrap_or(f64::INFINITY)))
            }
        }
    }

    /// Convert to exact representation
    pub fn to_exact(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            return Ok(a);
        }

        let complex = self.get_complex(a);
        if let Some((real, imag)) = complex {
            let exact_real = self.to_exact(real)?;
            let exact_imag = self.to_exact(imag)?;
            return Ok(self.alloc_complex(exact_real, exact_imag));
        }

        let data = self.extract_num_data(a)?;
        match data {
            NumData::Fixnum(n) => Ok(TaggedValue::fixnum(n)),
            NumData::BigInt(_) | NumData::Rational(_) => Ok(a),
            NumData::Real(f) => {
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
        }
    }

    /// Convert to inexact representation
    pub fn to_inexact(&mut self, a: TaggedValue) -> TaggedValue {
        if a.is_fixnum() {
            return self.alloc_real(a.as_fixnum_unchecked() as f64);
        }
        self.to_inexact_tagged(a)
    }

    /// Compute GCD of multiple tagged values
    pub fn gcd_many(&mut self, args: &[TaggedValue]) -> Result<TaggedValue, NumericError> {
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
        for arg in &args[1..] {
            let bi = self.extract_bigint(*arg)?;
            result = gcd_bigint(&result, &bi);
        }
        let tv = self.bigint_to_tagged(result);
        Ok(self.apply_contagion_tagged(tv, inexact))
    }

    /// Compute LCM of multiple tagged values
    pub fn lcm_many(&mut self, args: &[TaggedValue]) -> Result<TaggedValue, NumericError> {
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
                let tv = TaggedValue::fixnum(0);
                return Ok(self.apply_contagion_tagged(tv, inexact));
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

    /// Floor: rounds toward negative infinity
    pub fn numeric_floor(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            return Ok(a);
        }
        let data = self.extract_num_data(a)?;
        match data {
            NumData::Fixnum(n) => Ok(TaggedValue::fixnum(n)),
            NumData::BigInt(_) => Ok(a),
            NumData::Rational(r) => {
                let floored = floor_rational(&r);
                Ok(self.bigint_to_tagged(floored))
            }
            NumData::Real(f) => {
                if f.is_nan() || f.is_infinite() {
                    Ok(a)
                } else {
                    Ok(self.alloc_real(f.floor()))
                }
            }
        }
    }

    /// Ceiling: rounds toward positive infinity
    pub fn numeric_ceiling(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            return Ok(a);
        }
        let data = self.extract_num_data(a)?;
        match data {
            NumData::Fixnum(n) => Ok(TaggedValue::fixnum(n)),
            NumData::BigInt(_) => Ok(a),
            NumData::Rational(r) => {
                let ceiled = ceiling_rational(&r);
                Ok(self.bigint_to_tagged(ceiled))
            }
            NumData::Real(f) => {
                if f.is_nan() || f.is_infinite() {
                    Ok(a)
                } else {
                    Ok(self.alloc_real(f.ceil()))
                }
            }
        }
    }

    /// Truncate: rounds toward zero
    pub fn numeric_truncate(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            return Ok(a);
        }
        let data = self.extract_num_data(a)?;
        match data {
            NumData::Fixnum(n) => Ok(TaggedValue::fixnum(n)),
            NumData::BigInt(_) => Ok(a),
            NumData::Rational(r) => {
                let truncated = r.numer() / r.denom();
                Ok(self.bigint_to_tagged(truncated))
            }
            NumData::Real(f) => {
                if f.is_nan() || f.is_infinite() {
                    Ok(a)
                } else {
                    Ok(self.alloc_real(f.trunc()))
                }
            }
        }
    }

    /// Round: rounds to nearest integer (banker's rounding for ties)
    pub fn numeric_round(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            return Ok(a);
        }
        let data = self.extract_num_data(a)?;
        match data {
            NumData::Fixnum(n) => Ok(TaggedValue::fixnum(n)),
            NumData::BigInt(_) => Ok(a),
            NumData::Rational(r) => {
                let rounded = round_rational(&r);
                Ok(self.bigint_to_tagged(rounded))
            }
            NumData::Real(f) => {
                if f.is_nan() || f.is_infinite() {
                    Ok(a)
                } else {
                    Ok(self.alloc_real(bankers_round(f)))
                }
            }
        }
    }

    /// Absolute value
    pub fn numeric_abs(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() {
            let n = a.as_fixnum_unchecked();
            return Ok(self.i64_to_tagged(n.abs()));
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
    pub fn numeric_max(
        &mut self,
        a: TaggedValue,
        b: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            let x = a.as_fixnum_unchecked();
            let y = b.as_fixnum_unchecked();
            return Ok(TaggedValue::fixnum(x.max(y)));
        }

        // NaN propagation
        if self.is_numeric_nan(a) || self.is_numeric_nan(b) {
            return Ok(self.alloc_real(f64::NAN));
        }

        // Complex can't be compared
        if self.get_complex(a).is_some() || self.get_complex(b).is_some() {
            return Err(NumericError::NotReal {
                got: "complex".into(),
            });
        }

        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let result = if self.numeric_gt(a, b)? { a } else { b };
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    /// Minimum of two values
    pub fn numeric_min(
        &mut self,
        a: TaggedValue,
        b: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        if a.is_fixnum() && b.is_fixnum() {
            let x = a.as_fixnum_unchecked();
            let y = b.as_fixnum_unchecked();
            return Ok(TaggedValue::fixnum(x.min(y)));
        }

        if self.is_numeric_nan(a) || self.is_numeric_nan(b) {
            return Ok(self.alloc_real(f64::NAN));
        }

        if self.get_complex(a).is_some() || self.get_complex(b).is_some() {
            return Err(NumericError::NotReal {
                got: "complex".into(),
            });
        }

        let inexact = self.is_inexact_number(a) || self.is_inexact_number(b);
        let result = if self.numeric_lt(a, b)? { a } else { b };
        Ok(self.apply_contagion_tagged(result, inexact))
    }

    // =========================================================================
    // Transcendental Operations
    // =========================================================================

    /// Square root
    pub fn numeric_sqrt(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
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
            return Ok(self.complex64_to_tagged(c.sqrt()));
        }

        let x = self.numeric_to_f64(a)?;
        if x >= 0.0 {
            Ok(self.alloc_real(x.sqrt()))
        } else {
            let abs_sqrt = (-x).sqrt();
            // A negative real's principal root has a known exact zero real
            // component, as Chibi returns and imaginary literals read (#418).
            // NaN also reaches this arm, but has no known exact component.
            let rv = if x < 0.0 {
                TaggedValue::fixnum(0)
            } else {
                self.alloc_real(0.0)
            };
            let iv = self.alloc_real(abs_sqrt);
            Ok(self.alloc_complex(rv, iv))
        }
    }

    /// Square (x * x)
    pub fn numeric_square(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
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
        &mut self,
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
        if base.is_fixnum() && base.as_fixnum_unchecked() == 1 {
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

        // Exact base with exact integer exponent → exact result. An exponent
        // past a `u32`, whose power no memory holds, goes through floating
        // point, as one past an `i64` does.
        if self.is_exact_number(base)
            && self.is_exact_number(power)
            && let Some(exp_int) = self.exponent_as_integer_tv(power)
            && let Ok(exp) = u32::try_from(exp_int.unsigned_abs())
        {
            let positive = self.exact_integer_power(base, exp)?;
            if exp_int >= 0 {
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
                // Negative base with non-integer exponent → complex
                if b < 0.0 && exp.fract() != 0.0 {
                    let bc = Complex64::new(b, 0.0);
                    Ok(self.complex64_to_tagged(bc.powf(exp)))
                } else {
                    Ok(self.alloc_real(b.powf(exp)))
                }
            }
        }
    }

    /// Compute exact integer power: base^exp where exp is non-negative
    fn exact_integer_power(
        &mut self,
        base: TaggedValue,
        exp: u32,
    ) -> Result<TaggedValue, NumericError> {
        if exp == 0 {
            return Ok(TaggedValue::fixnum(1));
        }
        if exp == 1 {
            return Ok(base);
        }

        if base.is_fixnum() {
            let b = base.as_fixnum_unchecked();
            if let Some(result) = checked_pow_i64(b, u64::from(exp)) {
                if TaggedValue::fits_fixnum(result) {
                    return Ok(TaggedValue::fixnum(result));
                }
                return Ok(self.alloc_bigint(BigInt::from(result)));
            }
            let big = BigInt::from(b).pow(exp);
            return Ok(self.bigint_to_tagged(big));
        }

        let data = self.extract_num_data(base)?;
        match data {
            NumData::BigInt(n) => {
                let result = n.pow(exp);
                Ok(self.bigint_to_tagged(result))
            }
            NumData::Rational(r) => {
                let numer = r.numer().pow(exp);
                let denom = r.denom().pow(exp);
                Ok(self.rational_to_tagged(BigRational::new(numer, denom)))
            }
            _ => {
                let f = self.numeric_to_f64(base)?;
                Ok(self.alloc_real(f.powi(exp as i32)))
            }
        }
    }

    /// Sine
    pub fn numeric_sin(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((real, imag)) = self.get_complex(a) {
            let c = Complex64::new(self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?);
            return Ok(self.complex64_to_tagged(c.sin()));
        }
        let x = self.numeric_to_f64(a)?;
        Ok(self.alloc_real(x.sin()))
    }

    /// Cosine
    pub fn numeric_cos(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((real, imag)) = self.get_complex(a) {
            let c = Complex64::new(self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?);
            return Ok(self.complex64_to_tagged(c.cos()));
        }
        let x = self.numeric_to_f64(a)?;
        Ok(self.alloc_real(x.cos()))
    }

    /// Tangent
    pub fn numeric_tan(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((real, imag)) = self.get_complex(a) {
            let c = Complex64::new(self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?);
            return Ok(self.complex64_to_tagged(c.tan()));
        }
        let x = self.numeric_to_f64(a)?;
        Ok(self.alloc_real(x.tan()))
    }

    /// Arc sine (returns complex for |x| > 1)
    pub fn numeric_asin(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((real, imag)) = self.get_complex(a) {
            let c = Complex64::new(self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?);
            return Ok(self.complex64_to_tagged(c.asin()));
        }
        let x = self.numeric_to_f64(a)?;
        if x.abs() <= 1.0 {
            Ok(self.alloc_real(x.asin()))
        } else {
            let c = Complex64::new(x, 0.0);
            Ok(self.complex64_to_tagged(c.asin()))
        }
    }

    /// Arc cosine (returns complex for |x| > 1)
    pub fn numeric_acos(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((real, imag)) = self.get_complex(a) {
            let c = Complex64::new(self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?);
            return Ok(self.complex64_to_tagged(c.acos()));
        }
        let x = self.numeric_to_f64(a)?;
        if x.abs() <= 1.0 {
            Ok(self.alloc_real(x.acos()))
        } else {
            let c = Complex64::new(x, 0.0);
            Ok(self.complex64_to_tagged(c.acos()))
        }
    }

    /// Arc tangent (single argument)
    pub fn numeric_atan(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((real, imag)) = self.get_complex(a) {
            let c = Complex64::new(self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?);
            return Ok(self.complex64_to_tagged(c.atan()));
        }
        let x = self.numeric_to_f64(a)?;
        Ok(self.alloc_real(x.atan()))
    }

    /// Arc tangent (two arguments - atan2)
    pub fn numeric_atan2(
        &mut self,
        y: TaggedValue,
        x: TaggedValue,
    ) -> Result<TaggedValue, NumericError> {
        let y_val = self.numeric_to_f64(y)?;
        let x_val = self.numeric_to_f64(x)?;
        Ok(self.alloc_real(y_val.atan2(x_val)))
    }

    /// Exponential (e^x)
    pub fn numeric_exp(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((real, imag)) = self.get_complex(a) {
            let c = Complex64::new(self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?);
            return Ok(self.complex64_to_tagged(c.exp()));
        }
        let x = self.numeric_to_f64(a)?;
        Ok(self.alloc_real(x.exp()))
    }

    /// Natural logarithm (returns complex for negative reals)
    pub fn numeric_log(&mut self, a: TaggedValue) -> Result<TaggedValue, NumericError> {
        if let Some((real, imag)) = self.get_complex(a) {
            let c = Complex64::new(self.numeric_to_f64(real)?, self.numeric_to_f64(imag)?);
            return Ok(self.complex64_to_tagged(c.ln()));
        }
        let x = self.numeric_to_f64(a)?;
        if x > 0.0 {
            Ok(self.alloc_real(x.ln()))
        } else if x == 0.0 {
            Ok(self.alloc_real(f64::NEG_INFINITY))
        } else {
            // Negative: log(x) = log(|x|) + πi
            let c = Complex64::new(x, 0.0);
            Ok(self.complex64_to_tagged(c.ln()))
        }
    }

    /// Logarithm with base: log_base(x) = log(x) / log(base)
    pub fn numeric_log_base(
        &mut self,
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
        let mut heap = Heap::new();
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
        type Op = fn(&mut Heap, TaggedValue, TaggedValue) -> Result<TaggedValue, NumericError>;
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
        let mut heap = Heap::new();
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
    }

    /// An exact 0, 1 or -1 to an integer past a `u32`, or past an `i64`, is
    /// exact, and another number's power there no truncated exponent's
    /// (#1197).
    #[test]
    fn a_power_reads_its_whole_exponent() {
        let mut heap = Heap::new();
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
            for (exponent, expected) in [(exponent, f64::INFINITY), (-exponent, 0.0)] {
                let power = TaggedValue::fixnum(exponent);
                let answer = heap.numeric_expt(TaggedValue::fixnum(2), power).unwrap();
                assert_eq!(heap.get_real(answer), Some(expected), "(expt 2 {exponent})");
            }
        }
    }

    /// The ordering predicates put a flonum among the exact numbers where it
    /// is, not where they round to it, and an infinity past them all (#1198).
    #[test]
    fn a_flonum_compares_exactly_with_an_exact_number() {
        use std::cmp::Ordering;
        let mut heap = Heap::new();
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
}
