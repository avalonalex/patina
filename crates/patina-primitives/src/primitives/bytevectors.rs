//! Bytevector primitive operations (R7RS Section 6.9)
//!
//! Implements R7RS bytevector operations.
//! Bytevectors are vectors of exact integers in the range 0-255.
//!
//! Each takes the context (#706). The argument helpers that read no heap,
//! the index and byte extractors, take a value alone.
use super::make_room;
use patina_core::{Cx, Value};
use patina_runtime::EvalError;

// ========== Argument Extraction Helpers ==========

/// The length of the bytevector `tv`, refused where it is none.
fn get_bv_len<'gc>(cx: &Cx<'gc>, tv: Value<'gc>, fn_name: &str) -> Result<usize, EvalError> {
    cx.bytevector_len(tv)
        .ok_or_else(|| EvalError::TypeError(format!("{fn_name}: argument must be a bytevector")))
}

/// Extract a non-negative integer from a value
fn get_index(tv: Value<'_>, fn_name: &str) -> Result<usize, EvalError> {
    if tv.is_fixnum() {
        let n = tv.as_fixnum_unchecked();
        if n >= 0 {
            return Ok(n as usize);
        }
        return Err(EvalError::TypeError(format!(
            "{}: index must be non-negative, got {}",
            fn_name, n
        )));
    }
    Err(EvalError::TypeError(format!(
        "{}: index must be an exact integer",
        fn_name
    )))
}

/// Extract a byte (0-255) from a value
fn get_byte(tv: Value<'_>, fn_name: &str) -> Result<u8, EvalError> {
    get_byte_in(tv, fn_name, false)
}

/// Extract a *fill* byte, which may also be written as a signed byte.
///
/// R7RS §6.9 defines a byte as an exact integer in 0..255, so `-1` is outside
/// what it describes — but it prescribes nothing for the error situation, and
/// R6RS's `make-bytevector` (Standard Libraries §2.1) *requires* a fill in
/// -128..255 stored as `fill + 256`. chibi and Gauche both accept a negative
/// fill here, so this widening only stops rejecting what the field already
/// takes; the two-argument spelling of one byte is the whole of it.
///
/// Deliberately not shared with the other byte arguments. `bytevector` and
/// `bytevector-u8-set!` reject a negative byte in chibi and in Gauche, so
/// widening [`get_byte`] itself would move Patina away from both oracles at
/// two sites to reach one. The ceiling stays 255 either way: Gauche rejects
/// 256 and -129, and chibi's truncation is not a behaviour to copy.
fn get_fill_byte(tv: Value<'_>, fn_name: &str) -> Result<u8, EvalError> {
    get_byte_in(tv, fn_name, true)
}

/// The shared body of [`get_byte`] and [`get_fill_byte`]: the same extraction,
/// differing only in whether the signed spelling of a byte is accepted.
fn get_byte_in(tv: Value<'_>, fn_name: &str, signed_ok: bool) -> Result<u8, EvalError> {
    if tv.is_fixnum() {
        let n = tv.as_fixnum_unchecked();
        if (0..=255).contains(&n) {
            return Ok(n as u8);
        }
        if signed_ok && (-128..0).contains(&n) {
            // The byte `n` denotes in two's complement, which is what R6RS
            // asks for and what a caller writing -1 for 255 means.
            return Ok((n + 256) as u8);
        }
        return Err(EvalError::TypeError(format!(
            "{}: byte must be in range {}-255, got {}",
            fn_name,
            if signed_ok { "-128" } else { "0" },
            n
        )));
    }
    Err(EvalError::TypeError(format!(
        "{}: byte must be an exact integer",
        fn_name
    )))
}

// ========== Bytevector Primitives ==========

/// (bytevector? obj) - Type predicate
pub(super) fn bytevector_p<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "1".to_string(),
            actual: args.len(),
        });
    }
    if cx.is_any_bytevector(args[0]) {
        Ok(Value::TRUE)
    } else {
        Ok(Value::FALSE)
    }
}

/// (make-bytevector k [byte]) - Create bytevector of k bytes
pub(super) fn make_bytevector<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.is_empty() || args.len() > 2 {
        return Err(EvalError::WrongArity {
            expected: "1 or 2".to_string(),
            actual: args.len(),
        });
    }

    let k = get_index(args[0], "make-bytevector")?;
    let fill = if args.len() == 2 {
        get_fill_byte(args[1], "make-bytevector")?
    } else {
        0
    };

    make_room(cx, k, 1)?;
    Ok(cx.alloc_bytevector_fill(k, fill))
}

/// (bytevector byte ...) - Construct bytevector from arguments
pub(super) fn bytevector<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    let mut bytes = Vec::with_capacity(args.len());
    for (i, &arg) in args.iter().enumerate() {
        let byte = get_byte(arg, &format!("bytevector argument {}", i))?;
        bytes.push(byte);
    }

    Ok(cx.alloc_bytevector_from(&bytes))
}

/// (bytevector-length bytevector) - Get length
pub(super) fn bytevector_length<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "1".to_string(),
            actual: args.len(),
        });
    }

    match cx.bytevector_len(args[0]) {
        Some(len) => Ok(Value::fixnum(len as i64)),
        None => Err(EvalError::TypeError(
            "bytevector-length: argument must be a bytevector".to_string(),
        )),
    }
}

/// (bytevector-u8-ref bytevector k) - Get byte at index k
pub(super) fn bytevector_u8_ref<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::WrongArity {
            expected: "2".to_string(),
            actual: args.len(),
        });
    }

    let bv_len = cx.bytevector_len(args[0]).ok_or_else(|| {
        EvalError::TypeError("bytevector-u8-ref: argument must be a bytevector".to_string())
    })?;

    let index = get_index(args[1], "bytevector-u8-ref")?;
    if index >= bv_len {
        return Err(EvalError::TypeError(format!(
            "bytevector-u8-ref: index {} out of bounds (length {})",
            index, bv_len
        )));
    }

    match cx.bytevector_u8_ref(args[0], index) {
        Some(byte) => Ok(Value::fixnum(byte as i64)),
        None => Err(EvalError::TypeError(
            "bytevector-u8-ref: argument must be a bytevector".to_string(),
        )),
    }
}

/// (bytevector-u8-set! bytevector k byte) - Set byte at index k
pub(super) fn bytevector_u8_set<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 3 {
        return Err(EvalError::WrongArity {
            expected: "3".to_string(),
            actual: args.len(),
        });
    }

    let bv_len = cx.bytevector_len(args[0]).ok_or_else(|| {
        EvalError::TypeError("bytevector-u8-set!: argument must be a bytevector".to_string())
    })?;

    let index = get_index(args[1], "bytevector-u8-set!")?;
    if index >= bv_len {
        return Err(EvalError::TypeError(format!(
            "bytevector-u8-set!: index {} out of bounds (length {})",
            index, bv_len
        )));
    }

    let byte = get_byte(args[2], "bytevector-u8-set!")?;

    if !cx.bytevector_u8_set(args[0], index, byte) {
        return Err(EvalError::TypeError(
            "bytevector-u8-set!: argument must be a bytevector".to_string(),
        ));
    }
    Ok(Value::UNSPECIFIED)
}

/// (bytevector-copy bytevector [start [end]]) - Copy bytevector
pub(super) fn bytevector_copy<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.is_empty() || args.len() > 3 {
        return Err(EvalError::WrongArity {
            expected: "1 to 3".to_string(),
            actual: args.len(),
        });
    }

    let len = get_bv_len(cx, args[0], "bytevector-copy")?;

    let start = if args.len() >= 2 {
        let s = get_index(args[1], "bytevector-copy")?;
        if s > len {
            return Err(EvalError::TypeError(format!(
                "bytevector-copy: start index out of bounds: {}",
                s
            )));
        }
        s
    } else {
        0
    };

    let end = if args.len() >= 3 {
        let e = get_index(args[2], "bytevector-copy")?;
        if e < start || e > len {
            return Err(EvalError::TypeError(format!(
                "bytevector-copy: end index out of bounds or less than start: {}",
                e
            )));
        }
        e
    } else {
        len
    };

    make_room(cx, end - start, 1)?;
    let copied = cx.bytevector_copy(args[0], start..end);
    Ok(copied.expect("a bytevector, by its length"))
}

/// (bytevector-copy! to at from [start [end]]) - Copy bytes from one bytevector to another
pub(super) fn bytevector_copy_mut<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() < 3 || args.len() > 5 {
        return Err(EvalError::WrongArity {
            expected: "3 to 5".to_string(),
            actual: args.len(),
        });
    }

    let at = get_index(args[1], "bytevector-copy!")?;

    let from_len = get_bv_len(cx, args[2], "bytevector-copy!")?;

    let start = if args.len() >= 4 {
        let s = get_index(args[3], "bytevector-copy!")?;
        if s > from_len {
            return Err(EvalError::TypeError(format!(
                "bytevector-copy!: start index out of bounds: {}",
                s
            )));
        }
        s
    } else {
        0
    };

    let end = if args.len() >= 5 {
        let e = get_index(args[4], "bytevector-copy!")?;
        if e < start || e > from_len {
            return Err(EvalError::TypeError(format!(
                "bytevector-copy!: end index out of bounds or less than start: {}",
                e
            )));
        }
        e
    } else {
        from_len
    };

    let copy_len = end - start;

    // Validate destination has enough space
    let to_len = cx.bytevector_len(args[0]).ok_or_else(|| {
        EvalError::TypeError("bytevector-copy!: first argument must be a bytevector".to_string())
    })?;

    if at + copy_len > to_len {
        return Err(EvalError::TypeError(format!(
            "bytevector-copy!: not enough space in destination (need {}, have {})",
            at + copy_len,
            to_len
        )));
    }

    // Straight from one to the other, right where the ranges overlap.
    if !cx.bytevector_copy_from(args[0], at, args[2], start..end) {
        return Err(EvalError::TypeError(
            "bytevector-copy!: first argument must be a bytevector".to_string(),
        ));
    }

    Ok(Value::UNSPECIFIED)
}

/// (bytevector-append bytevector ...) - Concatenate bytevectors
pub(super) fn bytevector_append<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    let len = args.iter().filter_map(|&arg| cx.bytevector_len(arg)).sum();
    make_room(cx, len, 1)?;
    if let Some(appended) = cx.bytevector_append(args) {
        return Ok(appended);
    }
    let other = args.iter().position(|&arg| !cx.is_bytevector(arg));
    let i = other.expect("one of them is no bytevector");
    Err(EvalError::TypeError(format!(
        "bytevector-append argument {i}: argument must be a bytevector"
    )))
}

/// (utf8->string bytevector [start [end]]) - Decode UTF-8 bytevector to string
pub(super) fn utf8_to_string<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.is_empty() || args.len() > 3 {
        return Err(EvalError::WrongArity {
            expected: "1 to 3".to_string(),
            actual: args.len(),
        });
    }

    let len = get_bv_len(cx, args[0], "utf8->string")?;

    let start = if args.len() >= 2 {
        let s = get_index(args[1], "utf8->string")?;
        if s > len {
            return Err(EvalError::TypeError(format!(
                "utf8->string: start index out of bounds: {}",
                s
            )));
        }
        s
    } else {
        0
    };

    let end = if args.len() >= 3 {
        let e = get_index(args[2], "utf8->string")?;
        if e < start || e > len {
            return Err(EvalError::TypeError(format!(
                "utf8->string: end index out of bounds or less than start: {}",
                e
            )));
        }
        e
    } else {
        len
    };

    // Where every byte is a character of its own.
    make_room(cx, end - start, size_of::<char>())?;
    let bytes = cx.bytevector_range(args[0], start..end);
    match std::str::from_utf8(&bytes.expect("a bytevector, by its length")) {
        Ok(s) => Ok(cx.alloc_str(s)),
        Err(e) => Err(EvalError::TypeError(format!(
            "utf8->string: invalid UTF-8 sequence at byte {}",
            e.valid_up_to()
        ))),
    }
}

/// (string->utf8 string [start [end]]) - Encode string as UTF-8 bytevector
pub(super) fn string_to_utf8<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.is_empty() || args.len() > 3 {
        return Err(EvalError::WrongArity {
            expected: "1 to 3".to_string(),
            actual: args.len(),
        });
    }

    if !args[0].is_string() {
        return Err(EvalError::TypeError(
            "string->utf8: argument must be a string".to_string(),
        ));
    }
    let char_count = cx.string_char_len(args[0]);

    let start = if args.len() >= 2 {
        let idx = get_index(args[1], "string->utf8")?;
        if idx > char_count {
            return Err(EvalError::TypeError(format!(
                "string->utf8: start index out of bounds: {}",
                idx
            )));
        }
        idx
    } else {
        0
    };

    let end = if args.len() >= 3 {
        let idx = get_index(args[2], "string->utf8")?;
        if idx < start || idx > char_count {
            return Err(EvalError::TypeError(format!(
                "string->utf8: end index out of bounds or less than start: {}",
                idx
            )));
        }
        idx
    } else {
        char_count
    };

    // Extract the substring by character indices and encode to UTF-8
    let text = cx.string_chars(args[0]).view().range(start..end).to_utf8();
    make_room(cx, text.len(), 1)?;
    Ok(cx.alloc_bytevector_from(text.as_bytes()))
}

pub(super) fn register(registry: &mut crate::registry::PrimitiveRegistry) {
    use crate::registry::PrimitiveFn;
    use patina_runtime::Arity;

    // bytevector? - Type predicate
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "bytevector?",
        Arity::Exact(1),
        "Returns #t if obj is a bytevector.",
        bytevector_p,
    ));

    // make-bytevector - Create bytevector
    registry.register(
        PrimitiveFn::new_cx(
            "scheme.base",
            "make-bytevector",
            Arity::Range(1, 2),
            "Returns a newly allocated bytevector of k bytes, optionally filled with byte.",
            make_bytevector,
        )
        .sized(),
    );

    // bytevector - Construct from arguments
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "bytevector",
        Arity::Min(0),
        "Returns a newly allocated bytevector whose elements are the given arguments.",
        bytevector,
    ));

    // bytevector-length - Get length
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "bytevector-length",
        Arity::Exact(1),
        "Returns the length of bytevector in bytes.",
        bytevector_length,
    ));

    // bytevector-u8-ref - Get byte
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "bytevector-u8-ref",
        Arity::Exact(2),
        "Returns the kth byte of bytevector.",
        bytevector_u8_ref,
    ));

    // bytevector-u8-set! - Set byte
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "bytevector-u8-set!",
        Arity::Exact(3),
        "Stores byte as the kth byte of bytevector.",
        bytevector_u8_set,
    ));

    // bytevector-copy - Copy bytevector
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "bytevector-copy",
        Arity::Range(1, 3),
        "Returns a newly allocated bytevector containing the bytes in bytevector between start and end.",
        bytevector_copy,
    ).sized());

    // bytevector-copy! - Copy bytes
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "bytevector-copy!",
        Arity::Range(3, 5),
        "Copies the bytes of from between start and end to to, starting at at.",
        bytevector_copy_mut,
    ));

    // bytevector-append - Concatenate bytevectors
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "bytevector-append",
        Arity::Min(0),
        "Returns a newly allocated bytevector whose bytes are the concatenation of the bytes in the given bytevectors.",
        bytevector_append,
    ).sized());

    // utf8->string - Decode UTF-8 bytevector to string
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "utf8->string",
        Arity::Range(1, 3),
        "Decodes the bytes of a bytevector between start and end as UTF-8 and returns the corresponding string.",
        utf8_to_string,
    ).sized());

    // string->utf8 - Encode string as UTF-8 bytevector
    registry.register(PrimitiveFn::new_cx(
        "scheme.base",
        "string->utf8",
        Arity::Range(1, 3),
        "Encodes the characters of a string between start and end as UTF-8 and returns the corresponding bytevector.",
        string_to_utf8,
    ).sized());
}
