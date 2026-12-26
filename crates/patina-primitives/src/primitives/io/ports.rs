//! Port operations and predicates
//!
//! This module implements:
//! - Port predicates: port?, input-port?, output-port?, etc.
//! - String ports: open-input-string, open-output-string, get-output-string
//! - Bytevector ports: open-input-bytevector, open-output-bytevector, get-output-bytevector
//! - The current ports' converters (the ports themselves are parameter objects)
//! - Port closing: close-port, close-input-port, close-output-port
//!
//! Each takes the context (#706), and finds a port argument through it
//! (`Cx::get_port`, an `Rc` of the port, holding no borrow of the heap).
use crate::primitives::{make_room, make_room_for_text};
use patina_core::{CurrentPort, Cx, Value};
use patina_runtime::EvalError;
use patina_runtime::{Port, PortDirection};
use std::rc::Rc;

// =============================================================================
// Helper functions for getting ports from arguments
// =============================================================================

/// Helper to get the output port from tagged args or use current-output-port
/// The output port at `arg_index`, or the current output port.
pub(super) fn get_output_port<'gc>(
    cx: &Cx<'gc>,
    args: &[Value<'gc>],
    arg_index: usize,
) -> Result<Rc<Port>, EvalError> {
    if args.len() > arg_index {
        match cx.get_port(args[arg_index]) {
            Some(p) => {
                if !p.is_output() {
                    return Err(EvalError::TypeError("expected an output port".to_string()));
                }
                Ok(p)
            }
            None => Err(EvalError::TypeError("expected a port".to_string())),
        }
    } else {
        Ok(cx.instance().current_port(CurrentPort::Output))
    }
}

/// The input port at `arg_index`, or the current input port.
pub(super) fn get_input_port<'gc>(
    cx: &Cx<'gc>,
    args: &[Value<'gc>],
    arg_index: usize,
) -> Result<Rc<Port>, EvalError> {
    if args.len() > arg_index {
        match cx.get_port(args[arg_index]) {
            Some(p) => {
                if !p.is_input() {
                    return Err(EvalError::TypeError("expected an input port".to_string()));
                }
                Ok(p)
            }
            None => Err(EvalError::TypeError("expected a port".to_string())),
        }
    } else {
        Ok(cx.instance().current_port(CurrentPort::Input))
    }
}

/// What a read does before it reads anything of `port`. If `port` has
/// nothing for it yet and an idle collection is due (5e.6, #1057), the
/// error asks the machine to collect and then call the read again
/// ([`Cx::idle_first`]); so a primitive that comes here is registered as
/// one that may block (`PrimClass::Transfer`).
#[inline]
pub(super) fn before_reading(cx: &Cx<'_>, port: &Port) -> Result<(), EvalError> {
    if port.may_wait() && cx.idle_first(|| port.would_wait()) {
        return Err(EvalError::ContinuationEscape);
    }
    Ok(())
}

/// [`before_reading`], for a read of a datum: whitespace is nothing for it.
pub(super) fn before_reading_datum(cx: &Cx<'_>, port: &Port) -> Result<(), EvalError> {
    if port.may_wait() && cx.idle_first(|| port.would_wait_for_datum()) {
        return Err(EvalError::ContinuationEscape);
    }
    Ok(())
}

/// What a write does before it gives `port` `bytes` bytes. If that grows the
/// buffer of a port in memory by more than the heap has room for, the error
/// asks the machine to collect and then call the write again
/// ([`make_room`]).
#[inline]
pub(super) fn before_writing(cx: &Cx<'_>, port: &Port, bytes: usize) -> Result<(), EvalError> {
    match port.growth(bytes) {
        0 => Ok(()),
        growth => make_room(cx, growth, 1),
    }
}

/// What a read of up to `count` characters, if `text`, or bytes does before it takes anything from `port`: [`make_room`] for what it will
/// answer. A program that reads a whole file asks for far more than there
/// is, so where `count` may not fit, what is there is looked at first
/// ([`Port::ahead`]).
pub(super) fn make_room_to_read(
    cx: &Cx<'_>,
    port: &Port,
    count: usize,
    text: bool,
) -> Result<(), EvalError> {
    let unit = if text { size_of::<char>() } else { 1 };
    if !cx.may_lack_room(count.saturating_mul(unit)) {
        return Ok(());
    }
    let ahead = port.ahead(count, text);
    let ahead = ahead.map_err(|e| EvalError::IOError(e.to_string()))?;
    make_room(cx, count.min(ahead), unit)
}

// =============================================================================
// Port Predicates
// =============================================================================

/// (port? obj) - Returns #t if obj is a port
pub(super) fn port_p<'gc>(cx: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "port? expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    Ok(Value::boolean(cx.is_port(args[0])))
}

/// (input-port? obj) - Returns #t if obj is an input port
pub(super) fn input_port_p<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "input-port? expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    let result = cx.get_port(args[0]).map(|p| p.is_input()).unwrap_or(false);
    Ok(Value::boolean(result))
}

/// (output-port? obj) - Returns #t if obj is an output port
pub(super) fn output_port_p<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "output-port? expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    let result = cx.get_port(args[0]).map(|p| p.is_output()).unwrap_or(false);
    Ok(Value::boolean(result))
}

/// (textual-port? obj) - Returns #t if obj is a port.
///
/// Every port is textual, because the textual operations work on every port:
/// a binary port reads and writes text as UTF-8 (`decode_utf8_at` and
/// `Port::write_string` in `patina-core`'s `port.rs`). R7RS §6.13.1 leaves
/// whether the textual and binary port types are disjoint to the
/// implementation, and an implementation that reads and writes text through
/// a port cannot coherently call it non-textual. chibi 0.12 and Gauche 0.9.15
/// both answer `#t` for bytevector ports and for binary file ports (#404).
///
/// `binary-port?` also accepts file and standard ports regardless of opening
/// mode (#412), matching both references. String ports remain textual-only,
/// matching chibi where the references differ.
pub(super) fn textual_port_p<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "textual-port? expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    port_p(cx, args)
}

/// (binary-port? obj) - Returns #t if obj is a binary port
pub(super) fn binary_port_p<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "binary-port? expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    let result = cx.get_port(args[0]).map(|p| p.is_binary()).unwrap_or(false);
    Ok(Value::boolean(result))
}

/// (input-port-open? port) - Returns #t if port is open for input
pub(super) fn input_port_open_p<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "input-port-open? expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    match cx.get_port(args[0]) {
        Some(p) => {
            // R7RS 6.13.1: "#t if port is still open and capable of
            // performing input" — an output-only port is simply not, rather
            // than a type error. Larceny's file suite maps every port
            // predicate over a fresh binary port and expects (#f ...) here.
            if p.direction != PortDirection::Input {
                return Ok(Value::FALSE);
            }
            Ok(Value::boolean(p.is_open()))
        }
        None => Err(EvalError::TypeError(
            "input-port-open? expects a port".to_string(),
        )),
    }
}

/// (output-port-open? port) - Returns #t if port is open for output
pub(super) fn output_port_open_p<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "output-port-open? expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    match cx.get_port(args[0]) {
        Some(p) => {
            // Mirror of input-port-open?: an input-only port is not capable
            // of output, so #f, not an error.
            if p.direction != PortDirection::Output {
                return Ok(Value::FALSE);
            }
            Ok(Value::boolean(p.is_open()))
        }
        None => Err(EvalError::TypeError(
            "output-port-open? expects a port".to_string(),
        )),
    }
}

// =============================================================================
// String Ports
// =============================================================================

/// (open-input-string string) - Create an input port from a string
pub(super) fn open_input_string<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "open-input-string expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    match cx.get_string_contents(args[0]) {
        Some(content) => Ok(cx.alloc_port(Port::new_input_string(content))),
        None => Err(EvalError::TypeError(
            "open-input-string expects a string".to_string(),
        )),
    }
}

/// (open-output-string) - Create an output port that accumulates to a string
pub(super) fn open_output_string<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if !args.is_empty() {
        return Err(EvalError::WrongArity {
            expected: "open-output-string expects 0 arguments".to_string(),
            actual: args.len(),
        });
    }
    Ok(cx.alloc_port(Port::new_output_string()))
}

/// (get-output-string port) - Get the accumulated string from an output string port
pub(super) fn get_output_string<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "get-output-string expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    match cx.get_port(args[0]) {
        Some(p) => match p.get_output_string() {
            Ok(s) => {
                make_room_for_text(cx, s.as_bytes())?;
                Ok(cx.alloc_string(s))
            }
            Err(e) => Err(EvalError::IOError(e.to_string())),
        },
        None => Err(EvalError::TypeError(
            "get-output-string expects an output string port".to_string(),
        )),
    }
}

// =============================================================================
// Bytevector Ports (Binary I/O)
// =============================================================================

/// (open-input-bytevector bytevector) - Create an input port from a bytevector
pub(super) fn open_input_bytevector<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "open-input-bytevector expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    match cx.get_bytevector_bytes(args[0]) {
        Some(content) => Ok(cx.alloc_port(Port::new_input_bytevector(content))),
        None => Err(EvalError::TypeError(
            "open-input-bytevector expects a bytevector".to_string(),
        )),
    }
}

/// (open-output-bytevector) - Create an output port that accumulates to a bytevector
pub(super) fn open_output_bytevector<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if !args.is_empty() {
        return Err(EvalError::WrongArity {
            expected: "open-output-bytevector expects 0 arguments".to_string(),
            actual: args.len(),
        });
    }
    Ok(cx.alloc_port(Port::new_output_bytevector()))
}

/// (get-output-bytevector port) - Get the accumulated bytevector from an output bytevector port
pub(super) fn get_output_bytevector<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "get-output-bytevector expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    match cx.get_port(args[0]) {
        Some(p) => match p.get_output_bytevector() {
            Ok(bv) => {
                make_room(cx, bv.len(), 1)?;
                Ok(cx.alloc_bytevector(bv))
            }
            Err(e) => Err(EvalError::IOError(e.to_string())),
        },
        None => Err(EvalError::TypeError(
            "get-output-bytevector expects an output bytevector port".to_string(),
        )),
    }
}

// =============================================================================
// Current Ports
// =============================================================================

// `current-input-port`, `current-output-port` and `current-error-port` are
// parameter objects, as R7RS §6.13.1 requires, made once per heap and each
// holding one port object (`Heap::standard_port_parameters`, #608), so a read
// answers the object installed, and two reads are `eq?`. These are their
// converters: `parameterize` runs one before it installs anything
// (`%parameter-convert`), and a one-argument call runs it before it assigns
// (`%parameter-set!`). Each answers its argument itself, never a new object,
// and raises what the procedures they replace raised for a non-port or a
// port facing the wrong way.

/// `current-input-port`'s converter: its argument, if an input port.
pub(super) fn input_port_converter<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    check_current_port(cx, CurrentPort::Input, args[0])?;
    Ok(args[0])
}

/// `current-output-port`'s converter: its argument, if an output port.
pub(super) fn output_port_converter<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    check_current_port(cx, CurrentPort::Output, args[0])?;
    Ok(args[0])
}

/// `current-error-port`'s converter: its argument, if an output port.
pub(super) fn error_port_converter<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    check_current_port(cx, CurrentPort::Error, args[0])?;
    Ok(args[0])
}

/// Whether `value` may be the current port `which`: a port, facing the way
/// `which` does. The converters' check, and `%parameterize-swap!`'s and
/// `%parameter-install!`'s when they install into a standard port parameter
/// raw, so that no write leaves one holding anything else.
pub(crate) fn check_current_port<'gc>(
    cx: &Cx<'gc>,
    which: CurrentPort,
    value: Value<'gc>,
) -> Result<(), EvalError> {
    match which {
        CurrentPort::Input => get_input_port(cx, &[value], 0).map(drop),
        CurrentPort::Output | CurrentPort::Error => get_output_port(cx, &[value], 0).map(drop),
    }
}

// =============================================================================
// Port Operations
// =============================================================================

/// (close-port port) - Close a port
pub(super) fn close_port<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "close-port expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    match cx.get_port(args[0]) {
        Some(p) => {
            p.close();
            Ok(Value::UNSPECIFIED)
        }
        None => Err(EvalError::TypeError(
            "close-port expects a port".to_string(),
        )),
    }
}

/// (close-input-port port) - Close an input port
pub(super) fn close_input_port<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "close-input-port expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    match cx.get_port(args[0]) {
        Some(p) => {
            if !p.is_input() {
                return Err(EvalError::TypeError(
                    "close-input-port expects an input port".to_string(),
                ));
            }
            p.close();
            Ok(Value::UNSPECIFIED)
        }
        None => Err(EvalError::TypeError(
            "close-input-port expects a port".to_string(),
        )),
    }
}

/// (close-output-port port) - Close an output port
pub(super) fn close_output_port<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "close-output-port expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    match cx.get_port(args[0]) {
        Some(p) => {
            if !p.is_output() {
                return Err(EvalError::TypeError(
                    "close-output-port expects an output port".to_string(),
                ));
            }
            p.close();
            Ok(Value::UNSPECIFIED)
        }
        None => Err(EvalError::TypeError(
            "close-output-port expects a port".to_string(),
        )),
    }
}

// =============================================================================
// EOF Handling
// =============================================================================

/// (eof-object? obj) - Returns #t if obj is the EOF object
pub(super) fn eof_object_p<'gc>(
    _cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 1 {
        return Err(EvalError::WrongArity {
            expected: "eof-object? expects 1 argument".to_string(),
            actual: args.len(),
        });
    }
    // The eof object is an immediate
    Ok(Value::boolean(args[0] == Value::EOF))
}

/// (eof-object) - Returns an EOF object
pub(super) fn eof_object<'gc>(
    _cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if !args.is_empty() {
        return Err(EvalError::WrongArity {
            expected: "eof-object expects 0 arguments".to_string(),
            actual: args.len(),
        });
    }
    Ok(Value::EOF)
}

/// (flush-output-port [port]) - Flushes the output port
pub(super) fn flush_output_port<'gc>(
    cx: &mut Cx<'gc>,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() > 1 {
        return Err(EvalError::WrongArity {
            expected: "flush-output-port expects 0 or 1 argument".to_string(),
            actual: args.len(),
        });
    }

    let port = if args.is_empty() {
        cx.instance().current_port(CurrentPort::Output)
    } else {
        match cx.get_port(args[0]) {
            Some(p) => {
                if !p.is_output() {
                    return Err(EvalError::TypeError("expected an output port".to_string()));
                }
                p
            }
            None => return Err(EvalError::TypeError("expected a port".to_string())),
        }
    };
    port.flush()
        .map_err(|e| EvalError::IOError(format!("flush failed: {}", e)))?;
    Ok(Value::UNSPECIFIED)
}

// =============================================================================
// call-with-port
// =============================================================================

/// (call-with-port port proc) - Calls proc with port, then closes the port
pub(super) fn call_with_port<'gc>(
    cx: &mut Cx<'gc>,
    ctx: &dyn crate::apply_context::ApplyContext,
    args: &[Value<'gc>],
) -> Result<Value<'gc>, EvalError> {
    if args.len() != 2 {
        return Err(EvalError::WrongArity {
            expected: "call-with-port expects 2 arguments".to_string(),
            actual: args.len(),
        });
    }

    // Extract port for close() call
    let port = cx.get_port(args[0]).ok_or_else(|| {
        EvalError::TypeError("call-with-port expects a port as first argument".to_string())
    })?;

    // Reached only by importing `(patina internal io)`: the `(scheme base)`
    // version runs its procedure as a frame (#471).
    let result = ctx.apply_in(cx, args[1], &[args[0]]);

    // R7RS 6.13.1: the port is closed if `proc` returns, and "must not be
    // closed automatically" if it does not. An `Err` here is a raise or a
    // continuation escape leaving `proc`, and the code that receives it — a
    // `guard` clause runs after the escape, in the guard's own extent — may
    // still hold the port. Closing on the way out handed such a clause a
    // closed port.
    if result.is_ok() {
        port.close();
    }

    // Return the result
    result
}
