//! String primitive operations with O(1) character access (R7RS Section 6.7)
//!
//! A string holds its characters as UTF-32 units, in the collector's blocks
//! (`patina-core`'s `heap/block_strings.rs`), so:
//! - Character indexing is O(1)
//! - Mutation via string-set! is O(1)
//! - Comparison operations (case-sensitive and case-insensitive)
//!
//! Note: UTF-8 conversion happens at I/O boundaries.
//!
//! Each takes the context (#706). A read takes one character, or a view of
//! them that borrows the `Cx`, so a view held across an allocation does not
//! compile; the mutators write through the context's string stores
//! (`Cx::string_set_char`, `string_fill`, `string_copy_from`), and a copy or
//! an append is written straight from its sources (`Cx::string_copy`,
//! `Cx::string_append`), with no buffer between.

use super::{PAIR_BYTES, make_room, make_room_for_text};
use patina_core::{Chars, Cx, Value};
use patina_runtime::EvalError;
use std::cmp::Ordering;

// ========== Argument Extraction Helpers ==========

/// `tv`, refused where it is no string.
fn expect_string(tv: Value<'_>, fn_name: &str) -> Result<(), EvalError> {
    if tv.is_string() {
        return Ok(());
    }
    Err(EvalError::TypeError(format!("{fn_name} expects a string")))
}

/// A string's characters, read in place.
///
/// Viewed, not copied: a per-call copy of the whole string turned the
/// `(scheme base)` higher-order loops quadratic. The view borrows the
/// context, so one held across an allocation does not compile (#706), and a
/// caller that allocates copies what it needs out of it.
fn get_string_as_chars<'a, 'gc>(
    cx: &'a Cx<'gc>,
    tv: Value<'gc>,
    fn_name: &str,
) -> Result<Chars<'a>, EvalError> {
    expect_string(tv, fn_name)?;
    Ok(cx.string_chars(tv))
}

/// Extract an integer from a value
fn get_integer<'gc>(cx: &Cx<'gc>, tv: Value<'gc>, fn_name: &str) -> Result<i64, EvalError> {
    if tv.is_fixnum() {
        return Ok(tv.as_fixnum_unchecked());
    }
    // BigInt on heap (convert to i64 if possible)
    if let Some(n) = cx.get_bigint(tv) {
        use num_traits::ToPrimitive;
        if let Some(i) = n.to_i64() {
            return Ok(i);
        }
        return Err(EvalError::TypeError(format!(
            "{}: integer too large",
            fn_name
        )));
    }

    Err(EvalError::TypeError(format!(
        "{} expects an integer",
        fn_name
    )))
}

/// Extract a character from a value
fn get_char(tv: Value<'_>, fn_name: &str) -> Result<char, EvalError> {
    if tv.is_char() {
        return Ok(tv.as_char_unchecked());
    }
    Err(EvalError::TypeError(format!(
        "{} expects a character",
        fn_name
    )))
}

pub(super) fn string_length<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "1".to_string(),
            actual: args.len(),
        });
    }

    expect_string(args[0], "string-length")?;
    Ok(Value::fixnum(cx.string_char_len(args[0]) as i64))
}

pub(super) fn string_ref<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::WrongArity {
            expected: "2".to_string(),
            actual: args.len(),
        });
    }

    expect_string(args[0], "string-ref")?;
    let k = get_integer(cx, args[1], "string-ref")?;

    if k < 0 {
        return Err(EvalError::IndexOutOfBounds(format!(
            "string-ref index must be non-negative, got {}",
            k
        )));
    }

    match cx.string_char(args[0], k as usize) {
        Some(ch) => Ok(Value::character(ch)),
        None => Err(EvalError::IndexOutOfBounds(format!(
            "string-ref index {} out of bounds for string of length {}",
            k,
            cx.string_char_len(args[0])
        ))),
    }
}

pub(super) fn string_set<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 3 {
        return Err(EvalError::WrongArity {
            expected: "3".to_string(),
            actual: args.len(),
        });
    }

    // Extract index and char with immutable borrow
    let (k, ch) = {
        let k = get_integer(cx, args[1], "string-set!")?;
        let ch = get_char(args[2], "string-set!")?;
        (k, ch)
    };

    if k < 0 {
        return Err(EvalError::IndexOutOfBounds(format!(
            "string-set! index must be non-negative, got {}",
            k
        )));
    }

    let idx = k as usize;

    // Native heap string path
    if args[0].is_string() {
        let len = cx.string_char_len(args[0]);
        if idx >= len {
            return Err(EvalError::IndexOutOfBounds(format!(
                "string-set! index {} out of bounds for string of length {}",
                k, len
            )));
        }
        cx.string_set_char(args[0], idx, ch);
        return Ok(Value::UNSPECIFIED);
    }

    Err(EvalError::TypeError(
        "string-set! expects a string".to_string(),
    ))
}

pub(super) fn make_string<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.is_empty() || args.len() > 2 {
        return Err(EvalError::WrongArity {
            expected: "1 to 2".to_string(),
            actual: args.len(),
        });
    }

    let k = get_integer(cx, args[0], "make-string")?;

    if k < 0 {
        return Err(EvalError::TypeError(format!(
            "make-string length must be non-negative, got {}",
            k
        )));
    }

    let fill_char = if args.len() == 2 {
        get_char(args[1], "make-string")?
    } else {
        ' ' // Default fill character
    };

    make_room(cx, k as usize, size_of::<char>())?;
    Ok(cx.alloc_string_fill(k as usize, fill_char))
}

pub(super) fn string<'gc>(cx: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
    let mut chars = Vec::new();

    for &arg in args {
        let ch = get_char(arg, "string")?;
        chars.push(ch);
    }

    Ok(cx.alloc_string_chars_from(&chars))
}

pub(super) fn string_equal<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() < 2 {
        return Err(EvalError::WrongArity {
            expected: "at least 2".to_string(),
            actual: args.len(),
        });
    }

    // Get first string for comparison
    let first = get_string_as_chars(cx, args[0], "string=?")?;

    // Compare all remaining strings
    for arg in &args[1..] {
        let s = get_string_as_chars(cx, *arg, "string=?")?;
        if s.view() != first.view() {
            return Ok(Value::FALSE);
        }
    }

    Ok(Value::TRUE)
}

pub(super) fn string_less<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    string_compare(cx, args, Ordering::is_lt, "string<?")
}

pub(super) fn string_greater<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    string_compare(cx, args, Ordering::is_gt, "string>?")
}

pub(super) fn string_less_equal<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    string_compare(cx, args, Ordering::is_le, "string<=?")
}

pub(super) fn string_greater_equal<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    string_compare(cx, args, Ordering::is_ge, "string>=?")
}

fn string_compare<'gc, F>(
    cx: &Cx<'gc>,
    args: &[Value<'gc>],
    cmp: F,
    fn_name: &str,
) -> Result<Value<'gc>, EvalError>
where
    F: Fn(Ordering) -> bool,
{
    if args.len() < 2 {
        return Err(EvalError::WrongArity {
            expected: "at least 2".to_string(),
            actual: args.len(),
        });
    }

    for i in 0..args.len() - 1 {
        let a = get_string_as_chars(cx, args[i], fn_name)?;
        let b = get_string_as_chars(cx, args[i + 1], fn_name)?;

        if !cmp(a.view().cmp(&b.view())) {
            return Ok(Value::FALSE);
        }
    }

    Ok(Value::TRUE)
}

pub(super) fn string_ci_equal<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    string_ci_compare(cx, args, |a, b| a == b, "string-ci=?")
}

pub(super) fn string_ci_less<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    string_ci_compare(cx, args, |a, b| a < b, "string-ci<?")
}

pub(super) fn string_ci_greater<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    string_ci_compare(cx, args, |a, b| a > b, "string-ci>?")
}

pub(super) fn string_ci_less_equal<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    string_ci_compare(cx, args, |a, b| a <= b, "string-ci<=?")
}

pub(super) fn string_ci_greater_equal<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    string_ci_compare(cx, args, |a, b| a >= b, "string-ci>=?")
}

fn string_ci_compare<'gc, F>(
    cx: &Cx<'gc>,
    args: &[Value<'gc>],
    cmp: F,
    fn_name: &str,
) -> Result<Value<'gc>, EvalError>
where
    F: Fn(&str, &str) -> bool,
{
    if args.len() < 2 {
        return Err(EvalError::WrongArity {
            expected: "at least 2".to_string(),
            actual: args.len(),
        });
    }

    for i in 0..args.len() - 1 {
        let a_chars = get_string_as_chars(cx, args[i], fn_name)?;
        let b_chars = get_string_as_chars(cx, args[i + 1], fn_name)?;

        // R7RS 6.7: string-ci=? and friends compare "as if by
        // string-foldcase" — full case folding, so "Straße" and "STRASSE"
        // are equal. Lower-casing left ß as ß and said they were not.
        use unicode_casefold::UnicodeCaseFold;
        let a_str: String = a_chars.iter().case_fold().collect();
        let b_str: String = b_chars.iter().case_fold().collect();

        if !cmp(&a_str, &b_str) {
            return Ok(Value::FALSE);
        }
    }

    Ok(Value::TRUE)
}

pub(super) fn string_append<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    let mut len = 0;
    for &arg in args {
        expect_string(arg, "string-append")?;
        len += cx.string_char_len(arg);
    }
    make_room(cx, len, size_of::<char>())?;

    Ok(cx.string_append(args))
}

pub(super) fn substring<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 3 {
        return Err(EvalError::WrongArity {
            expected: "3".to_string(),
            actual: args.len(),
        });
    }

    expect_string(args[0], "substring")?;
    let len = cx.string_char_len(args[0]);
    let start = get_integer(cx, args[1], "substring")?;
    let end = get_integer(cx, args[2], "substring")?;

    if start < 0 || end < 0 {
        return Err(EvalError::IndexOutOfBounds(
            "substring indices must be non-negative".to_string(),
        ));
    }

    if start > end {
        return Err(EvalError::IndexOutOfBounds(
            "substring start index must be <= end index".to_string(),
        ));
    }

    let start_idx = start as usize;
    let end_idx = end as usize;

    if end_idx > len {
        return Err(EvalError::IndexOutOfBounds(format!(
            "substring end index {end} out of bounds for string of length {len}"
        )));
    }

    make_room(cx, end_idx - start_idx, size_of::<char>())?;
    Ok(cx.string_copy(args[0], start_idx..end_idx))
}

pub(super) fn string_to_list<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.is_empty() || args.len() > 3 {
        return Err(EvalError::WrongArity {
            expected: "1 to 3".to_string(),
            actual: args.len(),
        });
    }

    // The range's characters, copied out: the list allocates as it is made.
    let chars = {
        let chars = get_string_as_chars(cx, args[0], "string->list")?;

        let start = if args.len() >= 2 {
            get_integer(cx, args[1], "string->list")? as usize
        } else {
            0
        };

        let end = if args.len() >= 3 {
            get_integer(cx, args[2], "string->list")? as usize
        } else {
            chars.len()
        };

        if start > end || end > chars.len() {
            return Err(EvalError::IndexOutOfBounds(
                "string->list indices out of bounds".to_string(),
            ));
        }

        chars.view().range(start..end).to_vec()
    };

    make_room(cx, chars.len(), PAIR_BYTES)?;
    Ok(cx.list_from_iter(chars.into_iter().map(Value::character)))
}

pub(super) fn list_to_string<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "1".to_string(),
            actual: args.len(),
        });
    }

    let elements = cx
        .list_to_vec(args[0])
        .ok_or_else(|| EvalError::TypeError("list->string expects a proper list".into()))?;
    let mut chars = Vec::with_capacity(elements.len());
    for tv in elements {
        if !tv.is_char() {
            return Err(EvalError::TypeError(
                "list->string expects a list of characters".into(),
            ));
        }
        chars.push(tv.as_char_unchecked());
    }
    make_room(cx, chars.len(), size_of::<char>())?;
    Ok(cx.alloc_string_chars_from(&chars))
}

pub(super) fn string_copy<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.is_empty() || args.len() > 3 {
        return Err(EvalError::WrongArity {
            expected: "1 to 3".to_string(),
            actual: args.len(),
        });
    }

    expect_string(args[0], "string-copy")?;
    let len = cx.string_char_len(args[0]);

    if args.len() == 1 {
        // Simple copy
        make_room(cx, len, size_of::<char>())?;
        return Ok(cx.string_copy(args[0], 0..len));
    }

    // Copy substring
    let start = get_integer(cx, args[1], "string-copy")? as usize;

    let end = if args.len() >= 3 {
        get_integer(cx, args[2], "string-copy")? as usize
    } else {
        len
    };

    if start > end || end > len {
        return Err(EvalError::IndexOutOfBounds(
            "string-copy indices out of bounds".to_string(),
        ));
    }

    make_room(cx, end - start, size_of::<char>())?;
    Ok(cx.string_copy(args[0], start..end))
}

// ========== String Case Conversion ==========

/// (string-upcase string) - Convert string to uppercase
pub(super) fn string_upcase<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "1".to_string(),
            actual: args.len(),
        });
    }

    // The whole string's text, since a letter's case can depend on those
    // around it (a final sigma's).
    let text = get_string_as_chars(cx, args[0], "string-upcase")?.to_utf8();
    let upcased = text.to_uppercase();
    make_room_for_text(cx, upcased.as_bytes())?;
    Ok(cx.alloc_string(upcased))
}

/// (string-downcase string) - Convert string to lowercase
pub(super) fn string_downcase<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "1".to_string(),
            actual: args.len(),
        });
    }

    // The whole string's text, since a letter's case can depend on those
    // around it (a final sigma's).
    let text = get_string_as_chars(cx, args[0], "string-downcase")?.to_utf8();
    let downcased = text.to_lowercase();
    make_room_for_text(cx, downcased.as_bytes())?;
    Ok(cx.alloc_string(downcased))
}

/// (string-foldcase string) - Case-fold string for case-insensitive comparison
///
/// R7RS requires full Unicode case folding, which differs from simple lowercasing:
/// - ß (sharp s) folds to "ss"
/// - ſ (long s) folds to "s"
/// - All forms of sigma (Σ, σ, ς) fold to σ
pub(super) fn string_foldcase<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "1".to_string(),
            actual: args.len(),
        });
    }

    use unicode_casefold::UnicodeCaseFold;

    let folded: Vec<char> = get_string_as_chars(cx, args[0], "string-foldcase")?
        .iter()
        .case_fold()
        .collect();
    make_room(cx, folded.len(), size_of::<char>())?;
    Ok(cx.alloc_string_chars_from(&folded))
}

// ========== String Mutation ==========

/// (string-fill! string fill [start [end]]) - Fill string with character
pub(super) fn string_fill<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() < 2 || args.len() > 4 {
        return Err(EvalError::WrongArity {
            expected: "2 to 4".to_string(),
            actual: args.len(),
        });
    }

    // Extract fill_char and indices with immutable borrow
    let (fill_char, start, end_arg) = {
        let fill_char = get_char(args[1], "string-fill!")?;
        let start = if args.len() >= 3 {
            let n = get_integer(cx, args[2], "string-fill!")?;
            if n < 0 {
                return Err(EvalError::TypeError(
                    "string-fill! start index must be non-negative".to_string(),
                ));
            }
            n as usize
        } else {
            0
        };
        let end_arg = if args.len() >= 4 {
            let n = get_integer(cx, args[3], "string-fill!")?;
            if n < 0 {
                return Err(EvalError::TypeError(
                    "string-fill! end index must be non-negative".to_string(),
                ));
            }
            Some(n as usize)
        } else {
            None
        };
        (fill_char, start, end_arg)
    };

    // Native heap string path
    if args[0].is_string() {
        let len = cx.string_char_len(args[0]);
        let end = end_arg.unwrap_or(len);

        if start > end || end > len {
            return Err(EvalError::IndexOutOfBounds(
                "string-fill! indices out of bounds".to_string(),
            ));
        }

        cx.string_fill(args[0], fill_char, start..end);
        return Ok(Value::UNSPECIFIED);
    }

    Err(EvalError::TypeError(
        "string-fill! expects a string".to_string(),
    ))
}

/// (string-copy! to at from [start [end]]) - Copy characters from one string to another
pub(super) fn string_copy_mutate<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() < 3 || args.len() > 5 {
        return Err(EvalError::WrongArity {
            expected: "3 to 5".to_string(),
            actual: args.len(),
        });
    }

    // Extract at, start, end
    let (at, start, end) = {
        let at = get_integer(cx, args[1], "string-copy!")?;
        if at < 0 {
            return Err(EvalError::TypeError(
                "string-copy! at index must be non-negative".to_string(),
            ));
        }
        let at = at as usize;

        expect_string(args[2], "string-copy!")?;
        let from_len = cx.string_char_len(args[2]);

        let start = if args.len() >= 4 {
            let n = get_integer(cx, args[3], "string-copy!")?;
            if n < 0 {
                return Err(EvalError::TypeError(
                    "string-copy! start index must be non-negative".to_string(),
                ));
            }
            n as usize
        } else {
            0
        };

        let end = if args.len() >= 5 {
            let n = get_integer(cx, args[4], "string-copy!")?;
            if n < 0 {
                return Err(EvalError::TypeError(
                    "string-copy! end index must be non-negative".to_string(),
                ));
            }
            n as usize
        } else {
            from_len
        };

        if start > end || end > from_len {
            return Err(EvalError::IndexOutOfBounds(
                "string-copy! source indices out of bounds".to_string(),
            ));
        }

        (at, start, end)
    };

    let copy_len = end - start;

    // Native heap string path
    if args[0].is_string() {
        if at + copy_len > cx.string_char_len(args[0]) {
            return Err(EvalError::IndexOutOfBounds(
                "string-copy! destination index out of bounds".to_string(),
            ));
        }
        cx.string_copy_from(args[0], at, args[2], start..end);
        return Ok(Value::UNSPECIFIED);
    }

    Err(EvalError::TypeError(
        "string-copy! expects a string".to_string(),
    ))
}

pub(super) fn register(registry: &mut super::PrimitiveRegistry) {
    use crate::registry::PrimitiveFn;
    use patina_runtime::Arity;

    // String length
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string-length",
        Arity::Exact(1),
        "Returns the number of characters in string.",
        string_length,
    ));

    // String ref
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string-ref",
        Arity::Exact(2),
        "Returns character k of string.",
        string_ref,
    ));

    // String set!
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string-set!",
        Arity::Exact(3),
        "Stores char in element k of string.",
        string_set,
    ));

    // Make-string
    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "make-string",
            Arity::Range(1, 2),
            "Returns a newly allocated string of length k.",
            make_string,
        )
        .sized(),
    );

    // String constructor
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string",
        Arity::Min(0),
        "Returns a newly allocated string composed of the arguments.",
        string,
    ));

    // String equality
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string=?",
        Arity::Min(2),
        "Returns #t if all strings are equal.",
        string_equal,
    ));

    // String less than
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string<?",
        Arity::Min(2),
        "Returns #t if strings are monotonically increasing.",
        string_less,
    ));

    // String greater than
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string>?",
        Arity::Min(2),
        "Returns #t if strings are monotonically decreasing.",
        string_greater,
    ));

    // String less than or equal
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string<=?",
        Arity::Min(2),
        "Returns #t if strings are monotonically non-decreasing.",
        string_less_equal,
    ));

    // String greater than or equal
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string>=?",
        Arity::Min(2),
        "Returns #t if strings are monotonically non-increasing.",
        string_greater_equal,
    ));

    // String case-insensitive equality
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string-ci=?",
        Arity::Min(2),
        "Returns #t if all strings are equal (case-insensitive).",
        string_ci_equal,
    ));

    // String case-insensitive less than
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string-ci<?",
        Arity::Min(2),
        "Returns #t if strings are monotonically increasing (case-insensitive).",
        string_ci_less,
    ));

    // String case-insensitive greater than
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string-ci>?",
        Arity::Min(2),
        "Returns #t if strings are monotonically decreasing (case-insensitive).",
        string_ci_greater,
    ));

    // String case-insensitive less than or equal
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string-ci<=?",
        Arity::Min(2),
        "Returns #t if strings are monotonically non-decreasing (case-insensitive).",
        string_ci_less_equal,
    ));

    // String case-insensitive greater than or equal
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string-ci>=?",
        Arity::Min(2),
        "Returns #t if strings are monotonically non-increasing (case-insensitive).",
        string_ci_greater_equal,
    ));

    // String append
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string-append",
        Arity::Min(0),
        "Returns a newly allocated string whose characters are the concatenation of the given strings.",
        string_append,
    ).sized());

    // Substring
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "substring",
        Arity::Exact(3),
        "Returns a newly allocated string formed from the characters of string beginning with index start and ending with index end.",
        substring,
    ).sized());

    // String->list
    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "string->list",
            Arity::Range(1, 3),
            "Returns a newly allocated list of the characters of string.",
            string_to_list,
        )
        .sized(),
    );

    // List->string
    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "list->string",
            Arity::Exact(1),
            "Returns a newly allocated string formed from the characters in the list.",
            list_to_string,
        )
        .sized(),
    );

    // String-copy
    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "string-copy",
            Arity::Range(1, 3),
            "Returns a newly allocated copy of the part of the given string.",
            string_copy,
        )
        .sized(),
    );

    // String case conversion (scheme.char library)
    registry.register(
        PrimitiveFn::new_cx(
            "scheme.char",
            "string-upcase",
            Arity::Exact(1),
            "Returns a newly allocated string with all characters converted to uppercase.",
            string_upcase,
        )
        .sized(),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.char",
            "string-downcase",
            Arity::Exact(1),
            "Returns a newly allocated string with all characters converted to lowercase.",
            string_downcase,
        )
        .sized(),
    );

    registry.register(
        PrimitiveFn::new_cx(
            "scheme.char",
            "string-foldcase",
            Arity::Exact(1),
            "Returns a newly allocated string with all characters case-folded.",
            string_foldcase,
        )
        .sized(),
    );

    // String mutation (scheme.base)
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string-fill!",
        Arity::Range(2, 4),
        "Stores fill character in every element of string between start and end.",
        string_fill,
    ));

    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string-copy!",
        Arity::Range(3, 5),
        "Copies characters from source string to destination string.",
        string_copy_mutate,
    ));
}
