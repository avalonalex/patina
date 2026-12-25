//! Number theory operations
//!
//! This module implements:
//! - gcd, lcm - Greatest common divisor and least common multiple
//! - numerator, denominator - Rational number accessors
//! - exact, inexact - Exactness conversion
//! - exact-integer-sqrt - Integer square root with remainder
//! - rationalize - Find simplest rational within tolerance
//!
//! All operations use Heap methods which have built-in fixnum fast paths.

use super::helpers::{numeric_err, rational_to_value};
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};
use patina_core::{Cx, TaggedValue, Value};
use patina_runtime::EvalError;

// ========== GCD and LCM ==========

/// (gcd n1 n2 ...) - Greatest common divisor
/// Uses Heap::gcd_many with built-in fixnum fast path.
pub(super) fn gcd<'gc>(cx: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
    cx.gcd_many(args).map_err(|e| numeric_err(e, "gcd"))
}

/// (lcm n1 n2 ...) - Least common multiple
/// Uses Heap::lcm_many with built-in fixnum fast path.
pub(super) fn lcm<'gc>(cx: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
    cx.lcm_many(args).map_err(|e| numeric_err(e, "lcm"))
}

// ========== Rational Number Accessors ==========

/// (numerator q) - Returns the numerator of rational q
/// Uses Heap::numerator with built-in fixnum fast path.
pub(super) fn numerator<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "1".to_string(),
            actual: args.len(),
        });
    }
    cx.numerator(args[0])
        .map_err(|e| numeric_err(e, "numerator"))
}

/// (denominator q) - Returns the denominator of rational q
/// Uses Heap::denominator with built-in fixnum fast path.
pub(super) fn denominator<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "1".to_string(),
            actual: args.len(),
        });
    }
    cx.denominator(args[0])
        .map_err(|e| numeric_err(e, "denominator"))
}

// ========== Exactness Conversion ==========

/// (exact z) - Convert to exact representation (inexact->exact)
/// Uses Heap::to_exact with built-in fixnum fast path.
pub(super) fn exact<'gc>(cx: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "1".to_string(),
            actual: args.len(),
        });
    }
    cx.to_exact(args[0]).map_err(|e| numeric_err(e, "exact"))
}

/// (inexact z) - Convert to inexact representation (exact->inexact)
/// Uses Heap::to_inexact with built-in fixnum fast path.
pub(super) fn inexact<'gc>(cx: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "1".to_string(),
            actual: args.len(),
        });
    }
    Ok(cx.to_inexact(args[0]))
}

// ========== Additional Number Theory Functions ==========

/// (exact-integer-sqrt k) - Returns two values s and r where k = s^2 + r, and k < (s+1)^2
/// This is the integer square root with remainder
pub(super) fn exact_integer_sqrt<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "1".to_string(),
            actual: args.len(),
        });
    }

    // Fast path for fixnums
    if args[0].is_fixnum() {
        let n = args[0].as_fixnum_unchecked();
        if n < 0 {
            return Err(EvalError::TypeError(
                "exact-integer-sqrt expects a non-negative integer".to_string(),
            ));
        }
        // Not through an `f64`: just below a large square its root rounds up
        // to the next integer (#1317).
        let s = n.isqrt();
        let r = n - s * s;
        let s_tv = Value::fixnum(s);
        let r_tv = Value::fixnum(r);
        return Ok(cx.alloc_values(vec![s_tv, r_tv]));
    }

    // Slow path: BigInt
    let k = {
        if let Some(n) = cx.get_bigint(args[0]) {
            if n < BigInt::from(0) {
                return Err(EvalError::TypeError(
                    "exact-integer-sqrt expects a non-negative integer".to_string(),
                ));
            }
            n
        } else {
            return Err(EvalError::TypeError(format!(
                "exact-integer-sqrt expects an exact integer, got {}",
                cx.type_name(args[0])
            )));
        }
    };

    // Compute integer square root using Newton's method
    let (s, r) = if k.is_zero() {
        (BigInt::from(0), BigInt::from(0))
    } else {
        let mut s = k.clone();
        let mut s_next = (&s + &k / &s) / BigInt::from(2);

        while s_next < s {
            s = s_next.clone();
            s_next = (&s + &k / &s) / BigInt::from(2);
        }

        let r = &k - &s * &s;
        (s, r)
    };

    // Convert s and r to values directly
    let s_tv = match s.to_i64().filter(|n| TaggedValue::fits_fixnum(*n)) {
        Some(n) => Value::fixnum(n),
        None => cx.alloc_bigint(s),
    };
    let r_tv = match r.to_i64().filter(|n| TaggedValue::fits_fixnum(*n)) {
        Some(n) => Value::fixnum(n),
        None => cx.alloc_bigint(r),
    };
    Ok(cx.alloc_values(vec![s_tv, r_tv]))
}

/// (rationalize x tolerance) - Find simplest rational within tolerance of x
///
/// R7RS: the result is inexact if either argument is inexact, exact otherwise.
pub(super) fn rationalize<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::WrongArity {
            expected: "2".to_string(),
            actual: args.len(),
        });
    }

    // Validate inputs are real numbers (number but not complex)
    {
        if !cx.is_number(args[0]) || cx.is_complex(args[0]) {
            return Err(EvalError::TypeError(
                "rationalize: expected real number".to_string(),
            ));
        }
        if !cx.is_number(args[1]) || cx.is_complex(args[1]) {
            return Err(EvalError::TypeError(
                "rationalize: expected real number for tolerance".to_string(),
            ));
        }
    }

    // R7RS 6.2.6: the result is inexact if either argument is, so
    // (rationalize 3 +inf.0) is 0.0, not 0.
    let (x_is_inexact_arg, tol_is_inexact_arg) =
        (cx.is_inexact_number(args[0]), cx.is_inexact_number(args[1]));
    let x_is_inexact = x_is_inexact_arg || tol_is_inexact_arg;

    // Helper to extract f64 from a real-valued value
    let tv_to_f64 = |tv: Value<'gc>| -> f64 {
        if tv.is_fixnum() {
            return tv.as_fixnum_unchecked() as f64;
        }
        if let Some(f) = cx.get_real(tv) {
            return f;
        }
        if let Some(n) = cx.get_bigint(tv) {
            return n.to_f64().unwrap_or(f64::INFINITY);
        }
        if let Some(r) = cx.get_rational(tv) {
            return r.to_f64().unwrap_or(f64::INFINITY);
        }
        unreachable!()
    };

    let x_f64 = tv_to_f64(args[0]);
    let tol_f64 = tv_to_f64(args[1]).abs();

    // The inexact infinities, per R6RS 11.7.4's examples (R7RS keeps the
    // procedure, not the examples): (rationalize +inf.0 3) is +inf.0 — the
    // simplest number within 3 of infinity is infinity; (rationalize 3
    // +inf.0) is 0.0 — everything is within an infinite tolerance and 0 is
    // the simplest; (rationalize +inf.0 +inf.0) is +nan.0. The interval
    // arithmetic below turned all of these into 0. Keyed on the *arguments*
    // being inexact, not on the f64 view — an exact bignum beyond f64's
    // range reads as infinite there and must stay on the exact path.
    let x_inexact_special = x_is_inexact_arg && !x_f64.is_finite();
    let tol_inexact_special = tol_is_inexact_arg && !tol_f64.is_finite();
    if (x_inexact_special && x_f64.is_nan())
        || (tol_inexact_special && tol_f64.is_nan())
        || (x_inexact_special && tol_inexact_special)
    {
        return Ok(cx.alloc_real(f64::NAN));
    }
    if x_inexact_special {
        return Ok(cx.alloc_real(x_f64));
    }
    if tol_inexact_special {
        return Ok(cx.alloc_real(0.0));
    }

    // The range, from x - tolerance to x + tolerance.
    let (lower, upper) = if x_is_inexact && x_f64.is_finite() {
        // The ends are rounded, as the program's own `(- x y)` would be. So
        // 1.1 and 0.1 answer 1.0, as in chibi and Chez; Gauche does not round
        // them and answers 1.2. An end beyond the flonums is moved to the last
        // one.
        let end = |x: f64| {
            BigRational::from_float(x.clamp(f64::MIN, f64::MAX)).expect("neither end is a NaN")
        };
        (end(x_f64 - tol_f64), end(x_f64 + tol_f64))
    } else {
        // Both are exact, or x is and lies beyond the flonums.
        let (x, tol) = (exact_value(cx, args[0]), exact_value(cx, args[1]).abs());
        (&x - &tol, x + tol)
    };
    let result = simplest_rational(&lower, &upper);
    if x_is_inexact {
        Ok(cx.alloc_real(result.to_f64().unwrap_or(f64::NAN)))
    } else {
        Ok(rational_to_value(cx, result))
    }
}

/// The exact value of a finite real number, as a fraction.
fn exact_value<'gc>(cx: &Cx<'gc>, tv: Value<'gc>) -> BigRational {
    if tv.is_fixnum() {
        BigRational::from(BigInt::from(tv.as_fixnum_unchecked()))
    } else if let Some(n) = cx.get_bigint(tv) {
        BigRational::from(n)
    } else if let Some(x) = cx.get_real(tv) {
        BigRational::from_float(x).expect("a finite flonum")
    } else {
        cx.get_rational(tv).expect("a real number")
    }
}

/// The simplest rational number from `lower` to `upper`: the one whose
/// numerator and denominator are both the closest to zero.
fn simplest_rational(lower: &BigRational, upper: &BigRational) -> BigRational {
    if lower.is_positive() {
        simplest_above_zero(lower, upper)
    } else if upper.is_negative() {
        -simplest_above_zero(&-upper, &-lower)
    } else {
        BigRational::zero()
    }
}

/// [`simplest_rational`] of a range above zero.
///
/// It is found term by term as a continued fraction. While no integer lies in
/// the range, both ends have the same integer part. That is the next term, and
/// the search goes on in the range of the reciprocals of what is above it. The
/// last term is the lowest integer in the range.
///
/// Each step makes the numbers smaller, as in Euclid's algorithm, and it is a
/// loop because long fractions have thousands of terms.
fn simplest_above_zero(lower: &BigRational, upper: &BigRational) -> BigRational {
    let (mut lower_n, mut lower_d) = (lower.numer().clone(), lower.denom().clone());
    let (mut upper_n, mut upper_d) = (upper.numer().clone(), upper.denom().clone());
    // The value of the terms so far is n/d, and without the last one it was
    // before_n/before_d.
    let (mut before_n, mut before_d) = (BigInt::zero(), BigInt::one());
    let (mut n, mut d) = (BigInt::one(), BigInt::zero());
    loop {
        let floor = &lower_n / &lower_d;
        let lower_rest = lower_n - &floor * &lower_d;
        let upper_rest = upper_n - &floor * &upper_d;
        let (term, last) = if lower_rest.is_zero() {
            (floor, true)
        } else if upper_rest >= upper_d {
            (floor + 1, true)
        } else {
            (floor, false)
        };
        (n, before_n) = (&term * &n + before_n, n);
        (d, before_d) = (term * &d + before_d, d);
        if last {
            return BigRational::new(n, d);
        }
        // The reciprocals: the ends change places.
        (lower_n, lower_d, upper_n, upper_d) = (upper_d, upper_rest, lower_d, lower_rest);
    }
}
