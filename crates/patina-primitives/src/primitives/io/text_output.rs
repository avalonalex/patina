//! Text output operations
//!
//! This module implements R7RS text output procedures:
//! - display, write, write-shared, write-simple
//! - newline, write-char, write-string
//!
//! Each takes the context (#706), and formats through the datum writer's
//! context entry points.

use super::datum_writer::{format_display, format_write, format_write_shared, format_write_simple};
use super::ports::{before_writing, get_output_port};
use patina_core::{Cx, Value};
use patina_runtime::EvalError;

/// (display obj [port]) - Write obj in human-readable format
/// Handles circular structures using datum labels (#n= and #n#)
pub(super) fn display<'gc>(cx: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
    if args.is_empty() || args.len() > 2 {
        return Err(EvalError::WrongArity {
            expected: "display expects 1 or 2 arguments".to_string(),
            actual: args.len(),
        });
    }

    let port = get_output_port(cx, args, 1)?;
    let output = format_display(cx, args[0]);

    before_writing(cx, &port, output.len())?;
    port.write_string(&output)
        .map_err(|e| EvalError::IOError(e.to_string()))?;

    Ok(Value::UNSPECIFIED)
}

/// (write obj [port]) - Write obj in machine-readable format
/// Handles circular structures using datum labels (#n= and #n#)
pub(super) fn write<'gc>(cx: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
    if args.is_empty() || args.len() > 2 {
        return Err(EvalError::WrongArity {
            expected: "write expects 1 or 2 arguments".to_string(),
            actual: args.len(),
        });
    }

    let port = get_output_port(cx, args, 1)?;
    let output = format_write(cx, args[0]);

    before_writing(cx, &port, output.len())?;
    port.write_string(&output)
        .map_err(|e| EvalError::IOError(e.to_string()))?;

    Ok(Value::UNSPECIFIED)
}

/// (write-shared obj [port]) - Write obj with datum labels for all shared structures
/// Labels both circular and shared (multiply-referenced) structures
pub(super) fn write_shared<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.is_empty() || args.len() > 2 {
        return Err(EvalError::WrongArity {
            expected: "write-shared expects 1 or 2 arguments".to_string(),
            actual: args.len(),
        });
    }

    let port = get_output_port(cx, args, 1)?;
    let output = format_write_shared(cx, args[0]);

    before_writing(cx, &port, output.len())?;
    port.write_string(&output)
        .map_err(|e| EvalError::IOError(e.to_string()))?;

    Ok(Value::UNSPECIFIED)
}

/// (write-simple obj [port]) - Write obj without datum labels. A datum that
/// contains itself has a text without an end (R7RS §6.13.3 lets the procedure
/// not terminate); it is an error here, and nothing is written.
pub(super) fn write_simple<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.is_empty() || args.len() > 2 {
        return Err(EvalError::WrongArity {
            expected: "write-simple expects 1 or 2 arguments".to_string(),
            actual: args.len(),
        });
    }

    let port = get_output_port(cx, args, 1)?;
    let output = format_write_simple(cx, args[0]).ok_or_else(|| {
        EvalError::TypeError(
            "write-simple: the datum contains itself, and has no end without datum labels \
             (write uses them)"
                .to_string(),
        )
    })?;

    before_writing(cx, &port, output.len())?;
    port.write_string(&output)
        .map_err(|e| EvalError::IOError(e.to_string()))?;

    Ok(Value::UNSPECIFIED)
}

/// (newline [port]) - Write a newline character
pub(super) fn newline<'gc>(cx: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
    if args.len() > 1 {
        return Err(EvalError::WrongArity {
            expected: "newline expects 0 or 1 arguments".to_string(),
            actual: args.len(),
        });
    }

    let port = get_output_port(cx, args, 0)?;
    before_writing(cx, &port, 1)?;
    port.write_string("\n")
        .map_err(|e| EvalError::IOError(e.to_string()))?;

    Ok(Value::UNSPECIFIED)
}

/// (write-char char [port]) - Write a single character
pub(super) fn write_char<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.is_empty() || args.len() > 2 {
        return Err(EvalError::WrongArity {
            expected: "write-char expects 1 or 2 arguments".to_string(),
            actual: args.len(),
        });
    }

    // Extract the char
    let ch = if args[0].is_char() {
        args[0].as_char_unchecked()
    } else {
        return Err(EvalError::TypeError(
            "write-char expects a character".to_string(),
        ));
    };

    let port = get_output_port(cx, args, 1)?;
    before_writing(cx, &port, ch.len_utf8())?;
    port.write_char(ch)
        .map_err(|e| EvalError::IOError(e.to_string()))?;

    Ok(Value::UNSPECIFIED)
}

/// (write-string string [port [start [end]]]) - Write a string
pub(super) fn write_string<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.is_empty() || args.len() > 4 {
        return Err(EvalError::WrongArity {
            expected: "write-string expects 1 to 4 arguments".to_string(),
            actual: args.len(),
        });
    }

    if !args[0].is_string() {
        return Err(EvalError::TypeError(
            "write-string expects a string".to_string(),
        ));
    }
    let len = cx.string_char_len(args[0]);

    // Extract port
    let port = get_output_port(cx, args, 1)?;

    // Handle optional start/end indices
    let start = if args.len() > 2 {
        if args[2].is_fixnum() {
            args[2].as_fixnum_unchecked() as usize
        } else {
            return Err(EvalError::TypeError(
                "write-string: start must be an integer".to_string(),
            ));
        }
    } else {
        0
    };

    let end = if args.len() > 3 {
        if args[3].is_fixnum() {
            args[3].as_fixnum_unchecked() as usize
        } else {
            return Err(EvalError::TypeError(
                "write-string: end must be an integer".to_string(),
            ));
        }
    } else {
        len
    };

    // Get substring by character indices (not byte indices)
    if start > len || end > len || start > end {
        return Err(EvalError::IndexOutOfBounds(format!(
            "write-string: index {} out of range for string of length {len}",
            if start > len { start } else { end },
        )));
    }

    let substr = cx.string_chars(args[0]).view().range(start..end).to_utf8();
    before_writing(cx, &port, substr.len())?;
    port.write_string(&substr)
        .map_err(|e| EvalError::IOError(e.to_string()))?;

    Ok(Value::UNSPECIFIED)
}
