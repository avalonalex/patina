//! What compiled code calls for an instruction that it does not do itself.
//!
//! Every helper is of the GC plan's class `Leaf` (`PRD/GC_PRD.md` §11.2): it
//! may allocate, but it does not collect or run Scheme. (Of the frames, [`call`]
//! alone writes any: the one it makes.) Three things hold them to it:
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

use crate::compiler::primitive_calls::is_excluded;
use crate::runtime::control::VALUES;
use crate::runtime::vm_state::{INLINE_ARGS, VmState};
use crate::types::Reg;
use crate::types::code_object::{Arity, CodeRef};
use crate::types::frame_stack::{HEADER_WORDS, Top, compiled};
use crate::types::instruction::{Instruction, PrimitiveEntry};
use patina_core::{GC_CHECK, Heap, Mutator, Procedure, TaggedValue, ValueSlot, compiled as heap};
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

    /// The code that the frame runs.
    fn code(self) -> CodeRef {
        // SAFETY: a frame's code word, which the frame roots.
        let code = unsafe {
            let desc = (*self.frame.byte_add(compiled::CODE as usize)).get();
            CodeRef::of_word(self.heap(), desc)
        };
        code.expect("a frame's code word")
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

    /// What `work` answers, if it answers anything. It is not run where a
    /// collection has waited too long: the interpreter's next return has that
    /// (`collect_if_overdue`), and compiled ones do not ask.
    #[inline(always)]
    fn guard<T>(self, work: impl FnOnce() -> Result<Option<T>, EvalError>) -> Option<T> {
        if self.heap().mutator().words().poll_due() && self.heap().collection_overdue() {
            return None;
        }
        match catch_unwind(AssertUnwindSafe(work)) {
            Ok(Ok(answer)) => answer,
            Ok(Err(error)) => self.failed(Ok(error)),
            Err(panic) => self.failed(Err(panic)),
        }
    }

    #[cold]
    #[inline(never)]
    fn failed<T>(self, failure: Failure) -> Option<T> {
        if let Ok(EvalError::ContinuationEscape) = failure {
            // It has done nothing, and is to be called again after a collection.
            // The interpreter's call is to find that too, and so not as one that
            // has been made again (`Heap::room_for`).
            self.heap().call_given_up();
        } else {
            let jit = self.state.jit.as_ref().expect("whose code calls this");
            let first = jit.failure.set(failure).is_ok();
            assert!(first, "a failure that no one was told of");
        }
        None
    }

    /// [`call`], or nothing done where that is the interpreter's.
    ///
    /// # Safety
    /// [`call`]'s.
    unsafe fn call(
        self,
        instruction: &Instruction,
        back: usize,
        pc: usize,
    ) -> Result<Option<Next>, EvalError> {
        use Instruction::*;
        let (func, args, spreads, dst) = match instruction {
            Call { func, args, dst } => (func, args, false, Some(*dst)),
            TailCall { func, args } => (func, args, false, None),
            Apply { func, args, dst } => (func, args, true, Some(*dst)),
            TailApply { func, args } => (func, args, true, None),
            _ => unreachable!("{instruction:?} is no call"),
        };
        let heap = self.heap();
        // SAFETY: an operand.
        let register = |&reg: &Reg| unsafe { self.register(reg) };
        let callee = register(func);
        // Before anything is read for it: most of what this cannot call is a
        // continuation, or one of the primitives that the machine does itself.
        let closure = CodeRef::of_closure(heap, callee);
        let procedure = match closure {
            Some(_) => None,
            None => heap.get_procedure(callee),
        };
        let name = procedure.as_deref().map(|procedure| {
            let Procedure::Primitive { qualified_name, .. } = procedure;
            &**qualified_name
        });
        if closure.is_none() && name.is_none_or(|name| name != VALUES && is_excluded(name)) {
            return Ok(None);
        }
        let (registers, list) = match args.split_last() {
            Some((list, before)) if spreads => match heap.list_to_vec(register(list)) {
                Some(list) => (before, list),
                None => return Ok(None),
            },
            _ => (&args[..], Vec::new()),
        };
        let count = registers.len() + list.len();
        // Read once: another thread may post meanwhile.
        let limit = heap.mutator().words().limit();
        if limit == 0 || count > MOST {
            return Ok(None);
        }
        let mut given = [TaggedValue::NULL; MOST];
        let values = registers.iter().map(register).chain(list);
        given
            .iter_mut()
            .zip(values)
            .for_each(|(slot, value)| *slot = value);
        let given = &given[..count];
        // SAFETY: the frame on top. The limit is no more than one byte past what
        // the stack was granted (`Carrier::set_stack_granted`).
        let mut top = unsafe { Top::at(self.frame, std::ptr::without_provenance(limit - 1)) };

        if let Some(code) = closure {
            let (fixed, rest) = match code.arity {
                Arity::Fixed(fixed) => (usize::from(fixed), false),
                Arity::Variadic(fixed) => (usize::from(fixed), true),
            };
            let entry = code.tier.entry();
            if entry == 0 || count < fixed || (count > fixed && !rest) {
                return Ok(None);
            }
            let rest = rest.then(|| heap.list_from_iter(given[fixed..].iter().copied()));
            // SAFETY: `top` is current, and so is the frame made of it, which has
            // a register for each parameter. What it does not write there holds
            // no freed object's word (`fill_unwritten`).
            unsafe {
                let (desc, count) = (code.desc, code.num_regs);
                let made = match dst {
                    Some(dst) => top.push(pc + 1, desc, callee, dst, count),
                    None => {
                        (top.replace(desc, callee, count, TaggedValue::UNSPECIFIED)).then_some(top)
                    }
                };
                let Some(made) = made else {
                    return Ok(None);
                };
                if let Some(dst) = dst {
                    made.return_to(back);
                    top.reg(dst).set(TaggedValue::UNSPECIFIED);
                }
                for (reg, &value) in given[..fixed].iter().enumerate() {
                    made.reg(reg as Reg).set(value);
                }
                if let Some(rest) = rest {
                    made.reg(fixed as Reg).set(rest);
                }
            }
            return Ok(Some(Next {
                address: entry,
                word: callee.raw(),
            }));
        }

        // SAFETY: `top` is current.
        let address = dst.map_or_else(|| unsafe { top.return_address() }, |_| back);
        let Some(procedure) = procedure.filter(|_| address != 0) else {
            return Ok(None);
        };
        let Procedure::Primitive {
            qualified_name,
            registry_index,
            ..
        } = &*procedure;
        let value = if **qualified_name == *VALUES {
            heap.values_of(given)
        } else {
            let registry = self.state.primitive_registry();
            let index = registry.resolve_index_cached(qualified_name, registry_index);
            let Some(handler) = index.and_then(|index| registry.leaf(index, count)) else {
                return Ok(None);
            };
            self.state.call_cx(handler, given)?
        };
        Ok(Some(Next {
            address,
            word: value.raw(),
        }))
    }
}

/// The most arguments that [`call`] passes on.
const MOST: usize = 16;

/// Where a call that a helper made goes on in compiled code, and the word that
/// it has there. At address 0 there is no such place, and the word is the pc of
/// the call, which is the interpreter's.
#[repr(C)]
pub(super) struct Next {
    address: usize,
    word: u64,
}

/// `Call`, `TailCall`, `Apply` or `TailApply`, of what compiled code cannot call
/// itself: a closure whose arguments are a list or take one, a primitive or
/// `values`. A call comes back to the code at `back`, and a tail call has 0
/// there.
///
/// # Safety
/// As [`call_primitive`]'s, and `back` is the address of the fragment that
/// starts at the next pc.
pub(super) unsafe extern "C" fn call(
    vm: *const Mutator,
    frame: *const ValueSlot,
    instruction: *const Instruction,
    back: usize,
) -> Next {
    // SAFETY: the caller's.
    unsafe {
        let caller = Caller::new(vm, frame);
        let pc = instruction.offset_from_unsigned(caller.code().instructions.as_ptr());
        let made = caller.guard(|| caller.call(&*instruction, back, pc));
        made.unwrap_or(Next {
            address: 0,
            word: pc as u64,
        })
    }
}

/// `value` as a helper answers it.
fn word(value: Option<TaggedValue>) -> u64 {
    value.map_or(NONE, TaggedValue::raw)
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
    word(caller.guard(|| {
        let mut buffer = [const { MaybeUninit::uninit() }; INLINE_ARGS];
        let staged = &mut buffer[..args.len()];
        for (slot, &arg) in staged.iter_mut().zip(args) {
            // SAFETY: an operand.
            slot.write(unsafe { caller.register(arg) });
        }
        // SAFETY: each was just written.
        let staged = unsafe { staged.assume_init_ref() };
        caller.state.call_cx(*handler, staged).map(Some)
    }))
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
    word(caller.guard(|| unsafe {
        let value = |i: usize| caller.register(free_vars[i]);
        let (constant, count) = (code.constant_index(), free_vars.len());
        Ok(Some(caller.code().make_closure(
            caller.heap(),
            constant,
            count,
            value,
        )))
    }))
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
    word(caller.guard(|| Ok(Some(caller.heap().alloc_mutable_cell(value)))))
}

/// `Cons` in a build where core has to see every object: a check build counts
/// and stamps it, and a census build enters it in the census.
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
    word(caller.guard(|| Ok(Some(caller.heap().alloc_pair(car, cdr)))))
}
