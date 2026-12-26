//! Primitive procedure implementations

mod arithmetic;
mod bitwise;
mod bytevectors;
mod characters;
mod continuations;
mod conversion;
mod debug;
mod ephemeron;
pub(crate) mod equality;
mod eval;
mod exceptions;
mod gc;
pub mod io;
mod lazy;
mod lists;
mod parameters;
mod predicates;
mod process_context;
mod records;
mod strings;
mod symbols;
mod system;
mod time;
mod values;
mod vectors;

use crate::registry::PrimitiveRegistry;
use patina_core::{Cx, Room};
use patina_runtime::EvalError;

/// The heap bytes of one element of a list.
const PAIR_BYTES: usize = 2 * size_of::<u64>();

/// What a primitive does before it makes something of `count` units of
/// `unit` bytes, as many as the program asks for. If the heap has no room
/// for them, the error asks the machine to collect and then make the call
/// again (5e.8, #1057; [`Cx::room_for`]): so nothing has been changed yet,
/// and a primitive that comes here is registered as [`sized`]. If there is
/// still none, the call raises `&heap-exhausted` (5e.9).
///
/// [`sized`]: crate::PrimitiveFn::sized
#[inline]
fn make_room(cx: &Cx<'_>, count: usize, unit: usize) -> Result<(), EvalError> {
    match cx.room_for(count.saturating_mul(unit)) {
        Room::Enough => Ok(()),
        no_room => Err(refused(cx, no_room)),
    }
}

/// What a call that has no room answers.
#[cold]
#[inline(never)]
fn refused(cx: &Cx<'_>, room: Room) -> EvalError {
    match room {
        Room::None => EvalError::heap_exhausted(cx.heap_limit()),
        _ => EvalError::ContinuationEscape,
    }
}

/// [`make_room`] for a string of `text`, which is UTF-8. A character is one
/// to four bytes of it and four of the heap's, so they are counted where
/// there may be no room.
#[inline]
fn make_room_for_text(cx: &Cx<'_>, text: &[u8]) -> Result<(), EvalError> {
    if cx.may_lack_room(text.len().saturating_mul(size_of::<char>())) {
        return make_room(cx, patina_core::port::utf8_chars(text), size_of::<char>());
    }
    Ok(())
}

pub fn register_all(registry: &mut PrimitiveRegistry) {
    bitwise::register(registry);
    arithmetic::register(registry);
    bytevectors::register(registry);
    characters::register(registry);
    continuations::register(registry);
    conversion::register(registry);
    lists::register(registry);
    predicates::register(registry);
    equality::register(registry);
    strings::register(registry);
    symbols::register(registry);
    vectors::register(registry);
    values::register(registry);
    io::register(registry);
    ephemeron::register(registry);
    lazy::register(registry);
    parameters::register(registry);
    system::register(registry);
    time::register(registry);
    process_context::register(registry);
    records::register(registry);
    eval::register(registry);
    exceptions::register(registry);
    gc::register(registry);
    // Last, where the tree-walker registered these before #742, so that every
    // other primitive keeps its index. Registered after `io`, they moved the
    // tree-walker's instructions by 0.3% on `tw-fib` and `tw-nboyer`.
    debug::register(registry);
    // Primitives added since go after them, for the same reason: an index
    // shift of one cost `string-ports` about 1% in cycles (#608).
    parameters::register_last(registry);
    // After that one, for the same reason (#907).
    exceptions::register_last(registry);
    // And after that (5e.6, #1057): a later primitive goes after this.
    gc::register_last(registry);
}
