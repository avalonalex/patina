//! What compiled code calls: the four opcodes that are not in line, and the
//! slow path of one that is. Each is a C function of the machine's shared
//! words, from which it finds the machine (`Mutator::machine`, set where the
//! loop enters compiled code), and none collects, calls back or touches a
//! frame but to read its registers.

use crate::runtime::vm_state::VmState;
use crate::types::Reg;
use crate::types::code_object::{Arity, CodeRef};
use crate::types::frame_stack::HEADER_WORDS;
use crate::types::instruction::{Instruction, PrimitiveEntry};
use patina_core::{LinkTable, Mutator};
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

/// The most arguments an instruction's own entry takes.
pub(super) const MAX_ARGS: usize = 8;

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
    unsafe { *fp.add(HEADER_WORDS + reg as usize) }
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
    if !state.enters_primitive(func_id.0 as usize) {
        return NOT_DONE;
    }
    // SAFETY: the instruction's operands.
    let read = |&arg: &Reg| unsafe { reg(fp, arg) };
    let called = match *entry {
        PrimitiveEntry(Some(handler)) => {
            let mut buffer = [const { MaybeUninit::uninit() }; MAX_ARGS];
            let staged = &mut buffer[..args.len()];
            for (slot, arg) in staged.iter_mut().zip(args.iter()) {
                slot.write(read(arg));
            }
            // SAFETY: each was just written.
            let staged = unsafe { staged.assume_init_ref() };
            catch_unwind(AssertUnwindSafe(|| state.call_cx(handler, staged)))
        }
        // More arguments than the instruction's entry takes.
        PrimitiveEntry(None) => {
            let (index, registry) = (func_id.0 as usize, state.primitive_registry());
            let takes = registry.check_arity(index, args.len()).is_ok();
            let Some(handler) = registry.cx_handler(index).filter(|_| takes) else {
                return NOT_DONE;
            };
            let staged: Vec<_> = args.iter().map(read).collect();
            catch_unwind(AssertUnwindSafe(|| state.call_cx(handler, &staged)))
        }
    };
    answer(state, called)
}

type Called = std::thread::Result<Result<TaggedValue, EvalError>>;

/// What a primitive answered, for compiled code.
fn answer(state: &VmState, called: Called) -> u64 {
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

/// Where a call that [`call`] made goes on: the address, with the frame's
/// header and `word`; or no address, and one of the two answers in `word`.
#[repr(C)]
pub(super) struct Next {
    address: u64,
    word: u64,
}

impl Next {
    fn stay(word: u64) -> Next {
        Next { address: 0, word }
    }
}

/// The most arguments [`call`] takes.
const MOST_ARGS: usize = 32;

/// `Call`, `TailCall`, `Apply` and `TailApply` of anything the code in line has
/// no path for: a procedure with a rest list, a list's elements as arguments, a
/// primitive, or a parameter that is read. It writes the callee's arguments in
/// the frame at `new` (this one's own for a tail call), whose header's other
/// words compiled code writes, and allocates before it writes any. A primitive's
/// value goes where the callee's would have returned to: `back`, or for a tail
/// call what this frame's header has.
pub(super) unsafe extern "C" fn call(
    vm: *const Mutator,
    fp: *mut TaggedValue,
    instruction: *const Instruction,
    new: *mut TaggedValue,
    back: u64,
) -> Next {
    use Instruction::*;
    // SAFETY: as in `call_primitive`.
    let (state, instruction) = unsafe { (machine(vm), &*instruction) };
    let (func, args, spreads) = match instruction {
        Call { func, args, .. } | TailCall { func, args } => (*func, args, false),
        Apply { func, args, .. } | TailApply { func, args } => (*func, args, true),
        _ => unreachable!("{instruction:?} is no call"),
    };
    let tail = matches!(instruction, TailCall { .. } | TailApply { .. });
    // SAFETY: the instruction's operands.
    let callee = unsafe { reg(fp, func) };
    let heap = state.reach_heap();

    let mut buffer = [TaggedValue::NULL; MOST_ARGS];
    if args.len() > MOST_ARGS {
        return Next::stay(NOT_DONE);
    }
    for (slot, &arg) in buffer.iter_mut().zip(args.iter()) {
        // SAFETY: as above.
        *slot = unsafe { reg(fp, arg) };
    }
    let mut count = args.len();
    if spreads {
        count -= 1;
        let mut rest = buffer[count];
        while rest.is_pair() {
            let (car, cdr) = heap.get_pair(rest);
            if count == MOST_ARGS {
                return Next::stay(NOT_DONE);
            }
            buffer[count] = car;
            (count, rest) = (count + 1, cdr);
        }
        if rest != TaggedValue::NULL {
            return Next::stay(NOT_DONE);
        }
    }
    let staged = &buffer[..count];

    if let Some(desc) = heap.get_vm_closure_code(callee) {
        // SAFETY: a closure's code, which the closure keeps, and whose tier's
        // words were written as it was loaded.
        let (code, entry) = unsafe {
            let code = CodeRef::of_word(heap, desc).expect("a closure's code word");
            (code, heap.vm_code_tier(desc, patina_core::CODE_ENTRY).get())
        };
        // SAFETY: compiled code's machine.
        let limit = unsafe { (*vm).limit() };
        let end = new.addr() + 8 * (HEADER_WORDS + usize::from(code.num_regs));
        if !code.arity.accepts(count) || end >= limit {
            return Next::stay(NOT_DONE);
        }
        let (fixed, rest) = match code.arity {
            Arity::Fixed(_) => (count, None),
            Arity::Variadic(fixed) => {
                let fixed = usize::from(fixed);
                (fixed, Some(heap.list_from_iter(staged[fixed..].iter().copied())))
            }
        };
        // SAFETY: the callee's window, which the limit has room for, and which
        // has a register for each parameter.
        unsafe {
            let window = new.add(HEADER_WORDS);
            window.copy_from_nonoverlapping(staged.as_ptr(), fixed);
            if let Some(rest) = rest {
                window.add(fixed).write(rest);
            }
        }
        return Next {
            address: entry,
            word: callee.raw(),
        };
    }

    // SAFETY: this frame's header.
    let back = if tail { unsafe { (*fp).raw() } } else { back };
    if back == 0 {
        return Next::stay(NOT_DONE);
    }
    let word = if let Some(handler) = state.plain_primitive(callee, count) {
        let called = catch_unwind(AssertUnwindSafe(|| state.call_cx(handler, staged)));
        answer(state, called)
    } else if count == 0 && let Some((current, _)) = heap.parameter_parts(callee) {
        current.raw()
    } else if state.is_values(callee) {
        heap.values_of(staged).raw()
    } else {
        NOT_DONE
    };
    match word {
        NOT_DONE | FAILED => Next::stay(word),
        _ => Next {
            address: back,
            word,
        },
    }
}

/// `StoreGlobal`, of `value`: not done where the name has no cell of its own,
/// or holds a primitive.
pub(super) unsafe extern "C" fn store_global(
    vm: *const Mutator,
    fp: *const TaggedValue,
    link: u64,
    value: TaggedValue,
) -> u64 {
    // SAFETY: compiled code calls it.
    let state = unsafe { machine(vm) };
    let heap = state.reach_heap();
    // SAFETY: the frame's code word, which holds its unit's link table.
    let links = unsafe { &*heap.vm_code_parts_unchecked(*fp.add(2)).links };
    match links.assignee(heap, link as _) {
        Some((cell, old)) if !heap.is_primitive(old) => {
            LinkTable::assign(heap, cell, value);
            0
        }
        _ => NOT_DONE,
    }
}
