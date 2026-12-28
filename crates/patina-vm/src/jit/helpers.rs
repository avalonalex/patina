//! What compiled code calls for an instruction that it does not do itself.
//!
//! Every helper is of the GC plan's class `Leaf` (`PRD/GC_PRD.md` §11.2): it
//! may allocate, but it does not collect, run Scheme or change a frame. Three
//! things hold them to it:
//!
//! - They have the machine by a shared reference, and what collects or runs
//!   Scheme takes the whole of it, by a unique one.
//! - A primitive is called only if it takes the context, which can do neither,
//!   and is not of the class that may have to wait (`PrimClass`).
//! - In a check build a poll panics while compiled code runs
//!   (`Running::run_compiled`).
//!
//! A helper answers a value, or [`NONE`]: then the instruction is the
//! interpreter's. Either nothing was done, or it failed, and [`Failure`] says
//! how. Nothing may unwind through compiled code, so a panic is a failure too.

use crate::runtime::vm_state::{INLINE_ARGS, VmState};
use crate::types::Reg;
use crate::types::code_object::CodeRef;
use crate::types::frame_stack::{HEADER_WORDS, compiled};
use crate::types::instruction::{Instruction, PrimitiveEntry};
use patina_core::{GC_CHECK, Heap, Mutator, TaggedValue, ValueSlot, compiled as heap};
use patina_primitives::EvalError;
use std::any::Any;
use std::mem::MaybeUninit;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// No value: an object at address 0.
pub(super) const NONE: u64 = heap::HEADERED;

/// How a helper failed: with an error, or with a panic.
pub(crate) type Failure = Result<EvalError, Box<dyn Any + Send>>;

/// The machine and the frame that a helper is called for.
#[derive(Clone, Copy)]
struct Caller<'a> {
    state: &'a VmState,
    frame: *const ValueSlot,
}

impl<'a> Caller<'a> {
    /// # Safety
    /// Compiled code calls the helper, with the machine's words and the header
    /// of the frame on top.
    unsafe fn new(vm: *const Mutator, frame: *const ValueSlot) -> Caller<'a> {
        // SAFETY: the loop that entered compiled code put its machine there. It
        // waits until that comes back, and has no reference by then that a
        // shared one is not allowed beside.
        let state = unsafe { &*(*vm).machine().cast::<VmState>() };
        Caller { state, frame }
    }

    fn heap(self) -> &'a Heap {
        // SAFETY: as in `Running::enter`.
        unsafe { self.state.heap().reach() }
    }

    /// # Safety
    /// `reg` is an operand of the instruction that the helper is to do.
    unsafe fn register(self, reg: Reg) -> TaggedValue {
        // SAFETY: a register of the frame, by its code's load's check.
        let value = unsafe { &*self.frame.add(HEADER_WORDS + usize::from(reg)) }.get();
        assert!(
            !GC_CHECK || value != TaggedValue::DEAD_SLOT,
            "read of a retired register r{reg} by compiled code"
        );
        value
    }

    /// What `work` answers, for compiled code.
    #[inline(always)]
    fn answer(self, work: impl FnOnce() -> Result<TaggedValue, EvalError>) -> u64 {
        match catch_unwind(AssertUnwindSafe(work)) {
            Ok(Ok(value)) => value.raw(),
            failed => self.failed(failed),
        }
    }

    #[cold]
    #[inline(never)]
    fn failed(self, failed: std::thread::Result<Result<TaggedValue, EvalError>>) -> u64 {
        let failure = match failed {
            // It has done nothing yet, and is to be called again after a
            // collection, as the interpreter's call of it will find too.
            Ok(Err(EvalError::ContinuationEscape)) | Ok(Ok(_)) => return NONE,
            Ok(Err(error)) => Ok(error),
            Err(panic) => Err(panic),
        };
        let jit = self.state.jit.as_ref().expect("whose code calls this");
        let first = jit.failure.set(failure).is_ok();
        assert!(first, "a failure that no one was told of");
        NONE
    }
}

/// `CallPrimitive` and `CallPrimitiveDirect`, of a primitive that the site has
/// an entry for.
///
/// # Safety
/// `Caller::new`'s, and `instruction` is one of the frame's code.
pub(super) unsafe extern "C" fn call_primitive(
    vm: *const Mutator,
    frame: *const ValueSlot,
    instruction: *const Instruction,
) -> u64 {
    // SAFETY: the caller's.
    let (caller, instruction) = unsafe { (Caller::new(vm, frame), &*instruction) };
    let (Instruction::CallPrimitive {
        func_id,
        args,
        entry: PrimitiveEntry(Some(handler)),
        ..
    }
    | Instruction::CallPrimitiveDirect {
        func_id,
        args,
        entry: PrimitiveEntry(Some(handler)),
        ..
    }) = instruction
    else {
        unreachable!("{instruction:?} calls no such primitive")
    };
    if !caller.state.enters_primitive(*func_id) {
        return NONE;
    }
    caller.answer(|| {
        let mut buffer = [const { MaybeUninit::uninit() }; INLINE_ARGS];
        let staged = &mut buffer[..args.len()];
        for (slot, &arg) in staged.iter_mut().zip(args) {
            // SAFETY: an operand.
            slot.write(unsafe { caller.register(arg) });
        }
        // SAFETY: each was just written.
        caller
            .state
            .call_cx(*handler, unsafe { staged.assume_init_ref() })
    })
}

/// `MakeClosure`.
///
/// # Safety
/// As [`call_primitive`]'s.
pub(super) unsafe extern "C" fn make_closure(
    vm: *const Mutator,
    frame: *const ValueSlot,
    instruction: *const Instruction,
) -> u64 {
    // SAFETY: the caller's.
    let (caller, instruction) = unsafe { (Caller::new(vm, frame), &*instruction) };
    let Instruction::MakeClosure {
        code, free_vars, ..
    } = instruction
    else {
        unreachable!("{instruction:?} makes no closure")
    };
    // SAFETY: the frame's code, which it roots, and whose instruction this is.
    caller.answer(|| unsafe {
        let desc = (*frame.byte_add(compiled::CODE as usize)).get();
        let maker = CodeRef::of_word(caller.heap(), desc).expect("a frame's code word");
        let value = |i: usize| caller.register(free_vars[i]);
        Ok(maker.make_closure(caller.heap(), code.constant_index(), free_vars.len(), value))
    })
}

/// `AllocCell`, of `value`.
///
/// # Safety
/// As [`call_primitive`]'s.
pub(super) unsafe extern "C" fn alloc_cell(
    vm: *const Mutator,
    frame: *const ValueSlot,
    value: TaggedValue,
) -> u64 {
    // SAFETY: the caller's.
    let caller = unsafe { Caller::new(vm, frame) };
    caller.answer(|| Ok(caller.heap().alloc_mutable_cell(value)))
}

/// `Cons` in a check build, where core counts every object, and stamps it.
///
/// # Safety
/// As [`call_primitive`]'s.
pub(super) unsafe extern "C" fn cons(
    vm: *const Mutator,
    frame: *const ValueSlot,
    car: TaggedValue,
    cdr: TaggedValue,
) -> u64 {
    // SAFETY: the caller's.
    let caller = unsafe { Caller::new(vm, frame) };
    caller.answer(|| Ok(caller.heap().alloc_pair(car, cdr)))
}
