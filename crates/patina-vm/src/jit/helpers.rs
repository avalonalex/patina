//! What compiled code calls: the four opcodes that are not in line, and the
//! slow path of one that is. Each is a C function of the machine's shared
//! words, from which it finds the machine (`Mutator::machine`, set where the
//! loop enters compiled code), and none collects, calls back or touches a
//! frame but to read its registers.

use crate::runtime::vm_state::VmState;
use crate::types::instruction::{Instruction, PrimitiveEntry};
use patina_core::Mutator;
use patina_core::tagged_value::TaggedValue;
use patina_primitives::EvalError;
use std::mem::MaybeUninit;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// A helper's answers that are no values: no word of a program is one, since
/// both name an object at address 0. Nothing was done, and the interpreter is
/// to run the instruction; or it failed, and the error is in the machine.
pub(super) const NOT_DONE: u64 = 0b0111;
pub(super) const FAILED: u64 = 0b1111;
/// What the two have but for the bit they differ in.
pub(super) const NO_VALUE: (i64, i64) = (!0b1000, 0b0111);

const MAX_ARGS: usize = 8;

/// The machine whose words are at `vm`.
///
/// # Safety
/// Compiled code calls it, which the machine's loop entered.
unsafe fn machine<'a>(vm: *const Mutator) -> &'a VmState {
    // SAFETY: the loop put its machine there, and waits, holding it, until
    // compiled code comes back; it reads nothing through its own reference
    // meanwhile. The helpers only share it.
    unsafe { &*(*vm).machine().cast::<VmState>() }
}

/// Register `reg` of the frame whose header is at `fp`.
///
/// # Safety
/// `reg` is an operand of an instruction of the frame's code.
unsafe fn reg(fp: *const TaggedValue, reg: u16) -> TaggedValue {
    // SAFETY: the caller's.
    unsafe { *fp.add(crate::types::frame_stack::HEADER_WORDS + reg as usize) }
}

/// `CallPrimitive` and `CallPrimitiveDirect`.
pub(super) unsafe extern "C" fn call_primitive(
    vm: *const Mutator,
    fp: *const TaggedValue,
    instruction: *const Instruction,
) -> u64 {
    // SAFETY: compiled code's own instruction, in the body its frame holds.
    let (state, instruction) = unsafe { (machine(vm), &*instruction) };
    let (Instruction::CallPrimitive { func_id, args, entry, .. }
    | Instruction::CallPrimitiveDirect { func_id, args, entry, .. }) = instruction
    else {
        unreachable!("{instruction:?} calls no primitive")
    };
    let PrimitiveEntry(Some(handler)) = *entry else {
        return NOT_DONE;
    };
    if !state.enters_primitive(func_id.0 as usize) {
        return NOT_DONE;
    }
    let mut buffer = [const { MaybeUninit::uninit() }; MAX_ARGS];
    let staged = &mut buffer[..args.len()];
    for (slot, &arg) in staged.iter_mut().zip(args.iter()) {
        // SAFETY: the instruction's operands.
        slot.write(unsafe { reg(fp, arg) });
    }
    // SAFETY: each was just written.
    let staged = unsafe { staged.assume_init_ref() };
    let called = catch_unwind(AssertUnwindSafe(|| state.call_cx(handler, staged)));
    match called {
        Ok(Ok(value)) => value.raw(),
        Ok(Err(error)) => failed(state, Ok(error)),
        Err(panic) => failed(state, Err(panic)),
    }
}

#[cold]
fn failed(state: &VmState, why: Result<EvalError, Box<dyn std::any::Any + Send>>) -> u64 {
    *state.jit.failed.borrow_mut() = Some(why);
    FAILED
}

/// `MakeClosure`.
pub(super) unsafe extern "C" fn make_closure(
    vm: *const Mutator,
    fp: *const TaggedValue,
    instruction: *const Instruction,
) -> u64 {
    // SAFETY: as in `call_primitive`.
    let (state, instruction) = unsafe { (machine(vm), &*instruction) };
    let Instruction::MakeClosure { code, free_vars, .. } = instruction else {
        unreachable!("{instruction:?} makes no closure")
    };
    // SAFETY: the frame's code word and its closure's free variables.
    unsafe {
        let desc = *fp.add(2);
        state.make_closure(desc, code.constant_index(), free_vars.len(), |i| {
            reg(fp, free_vars[i])
        })
    }
    .raw()
}

/// `AllocCell`, of `value`.
pub(super) unsafe extern "C" fn alloc_cell(vm: *const Mutator, value: TaggedValue) -> u64 {
    // SAFETY: compiled code calls it.
    let state = unsafe { machine(vm) };
    state.reach_heap().alloc_mutable_cell(value).raw()
}

/// `Cons`, where the buffer has no room, or the build counts objects.
pub(super) unsafe extern "C" fn cons(vm: *const Mutator, car: TaggedValue, cdr: TaggedValue) -> u64 {
    // SAFETY: compiled code calls it.
    let state = unsafe { machine(vm) };
    state.reach_heap().alloc_pair(car, cdr).raw()
}

/// A counted poll of a check build that is due: post its collection.
pub(super) unsafe extern "C" fn poll_is_due(vm: *const Mutator) -> u64 {
    // SAFETY: compiled code calls it.
    let state = unsafe { machine(vm) };
    state.reach_heap().request_gc();
    0
}

/// A check build's test that `word` names an object that is still there.
pub(super) unsafe extern "C" fn check_word(vm: *const Mutator, word: TaggedValue) -> u64 {
    // SAFETY: compiled code calls it.
    let state = unsafe { machine(vm) };
    state.reach_heap().check_word(word);
    0
}
