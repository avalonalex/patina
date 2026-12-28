//! What a dispatch loop holds in local variables while it runs bytecode
//! (#1422, stage V3 of `PRD/JIT_PRD.md` §9): the program counter, the top
//! frame's registers and the code they belong to.
//!
//! [`Running`] owns the machine for as long as it lives. It is made of the
//! `&mut VmState` that nothing else then has, and the machine's own program
//! counter, stack length and running code are out of date until it gives that
//! back. There is one way to have it back, [`Running::leave`], which writes
//! them first, so no code can read them stale: what needs the machine whole,
//! a collection, a continuation, a handler, an error's location, is reached
//! through it, and the borrow checker refuses anything else.
//!
//! **What stands while a `Running` lives.**
//!
//! - Nothing collects. Only the loop's driver may ([`VmState::driver`]), and
//!   it is in the machine that this holds. An allocation, or a primitive that
//!   takes the context, only posts a collection.
//! - No prompt, handler or wind opens or closes. What opens one leaves first,
//!   and a return that might close one does ([`Running::floor`]).
//! - The registers and jump targets of an instruction are inside the frame's
//!   window and the code: `check_operands` has read every one when the code
//!   was loaded, and a frame has its code's registers, no fewer (#1410).
//! - The code runs: a frame holds it, so its body, constants and link table
//!   stay where they are (`CodeRef`'s comment).
//!
//! Its methods are `inline(always)`, and none hands `self` to a function that
//! is not: a borrow of it would keep every field in memory.

use super::*;
use crate::runtime::execution_state::{FILLS, argument_slots, fill_value};
use crate::types::code_object::Arity;
use crate::types::frame_stack::Top;
use crate::types::instruction::PrimitiveFnId;
#[cfg(feature = "jit")]
use patina_core::{CODE_COUNT, CODE_ENTRY};
use patina_core::{ValueSlot, VmCodeParts};
use patina_primitives::CxHandler;
use std::mem::{ManuallyDrop, MaybeUninit};

/// What an instruction that ran outside came to: `Some` where it ended the
/// loop, with the value, and otherwise `None`.
pub(super) type Step = Result<Option<TaggedValue>, VmError>;

/// The most arguments a tail call stages here. One of more takes the way
/// outside.
pub(super) const STAGED: usize = 16;

/// See the [module](self).
pub(super) struct Running<'s> {
    state: &'s mut VmState,
    heap: &'s Heap,
    /// The machine's event words, whose poll word a callee's entry and a
    /// return read.
    carrier: &'s Carrier,
    /// The next instruction.
    next: *const Instruction,
    /// The running code's first instruction, which pcs count from.
    first: *const Instruction,
    top: Top,
    /// The running code. Its constants and its link table are its descriptor's,
    /// read there where an instruction asks for one: held here, they took a
    /// register's reload at every instruction.
    code: CodeRef,
    /// A frame whose header is here or below does not return inside: its
    /// return ends the loop, or closes a prompt or a handler. The deepest of
    /// the loop's exit depth and the innermost prompt's and handler's, as
    /// `Return` and `pop_resolved_extents` compare them.
    floor: *const ValueSlot,
    /// Whether any primitive's name has been rebound, or any primitive
    /// replaced: while none has, no instruction asks about its own.
    shadowed: bool,
    /// What a new window's registers hold (`FILL`), opaque to the compiler.
    fill: TaggedValue,
}

/// Puts the machine back where a panic unwinds out of the loop, so that a
/// host that catches it drops a machine whose stack is whole.
impl Drop for Running<'_> {
    #[inline(always)]
    fn drop(&mut self) {
        self.write_back();
    }
}

impl<'s> Running<'s> {
    /// Take the machine, whose top frame runs next.
    #[inline(always)]
    pub(super) fn enter(state: &'s mut VmState, exit_depth: Depth) -> Running<'s> {
        let (top, pc, desc) = state.execution.lend_top();
        // SAFETY: nothing takes the heap whole while this lives (the module's
        // comment), and the `Rc` that `state` holds keeps it where it is.
        let heap: &'s Heap = unsafe { &*std::ptr::from_ref(state.heap.reach()) };
        // SAFETY: as the heap's: the carrier is behind an `Rc` that `state`
        // holds, and nothing puts another there.
        let carrier: &'s Carrier = unsafe { &*std::ptr::from_ref(&*state.mutator) };
        // SAFETY: the top frame's code word, which the frame roots, and whose
        // unit it keeps in use.
        let code = unsafe { CodeRef::of_word(heap, desc) }.expect("a frame's code word");
        let instructions = &code.instructions;
        assert!(
            pc < instructions.len(),
            "pc {pc} is past the end of its code"
        );
        let first = instructions.as_ptr();
        let mut floor = exit_depth;
        if let Some(prompt) = state.execution.prompts().last() {
            floor = floor.max(prompt.stack_depth);
        }
        if let Some(handler) = state.execution.handlers().last() {
            floor = floor.max(handler.stack_depth);
        }
        Running {
            heap,
            carrier,
            next: first.wrapping_add(pc),
            first,
            top,
            code,
            floor: state.execution.stack().address_of(floor.bytes()),
            shadowed: !state.shadowed_primitives.is_empty()
                || !state.replaced_primitives.is_empty(),
            fill: fill_value(),
            state,
        }
    }

    /// Give the machine back, as the instruction just fetched leaves it: its
    /// pc past that instruction, and with it the base of the top frame's
    /// registers, for `ExecutionState::set_top` and `VmState::reg_at`.
    #[inline(always)]
    fn leave(mut self) -> (&'s mut VmState, usize) {
        let base = self.write_back();
        let this = ManuallyDrop::new(self);
        // SAFETY: `this` is not read again, nor dropped, so the one borrow of
        // the machine moves out of it.
        let state = unsafe { std::ptr::read(&this.state) };
        (state, base)
    }

    /// Run the rest of an instruction outside: `rest`, with the machine and
    /// the base of the top frame's registers. Out of line, and each `rest`
    /// with it, so that what is rare costs the loop no more than the call.
    #[inline(always)]
    pub(super) fn outside(self, rest: impl FnOnce(&mut VmState, usize) -> Step) -> Step {
        #[cold]
        #[inline(never)]
        fn aside(
            state: &mut VmState,
            base: usize,
            rest: impl FnOnce(&mut VmState, usize) -> Step,
        ) -> Step {
            rest(state, base)
        }
        let (state, base) = self.leave();
        aside(state, base, rest)
    }

    /// Write the locals back, and answer the base of the top frame's
    /// registers.
    #[inline(always)]
    fn write_back(&mut self) -> usize {
        let pc = self.pc();
        // SAFETY: `top` is current: only this has moved it since `enter`, and
        // `call` wrote every register of each frame it pushed.
        unsafe { (self.state.execution).take_top(self.top, pc, self.code.desc) }
    }

    /// The pc of the next instruction.
    #[inline(always)]
    fn pc(&self) -> usize {
        // SAFETY: both are in the running code's instructions, or one past.
        unsafe { self.next.offset_from_unsigned(self.first) }
    }

    /// The next instruction, with the pc moved past it.
    #[inline(always)]
    pub(super) fn fetch(&mut self) -> &'s Instruction {
        // No `AssertNoGc` window may be open between instructions, whatever
        // the loop: a check build asserts it on every one of every loop,
        // nested or not, rather than only at the polls, which an outermost
        // loop's frame entries alone would reach (#624).
        self.state.assert_no_gc.assert_none_open();
        patina_core::census::vm_instruction();
        debug_assert!(self.pc() < self.code.instructions.len());
        let instruction = self.next;
        self.next = instruction.wrapping_add(1);
        // SAFETY: an instruction of the running code: a pc a frame was left
        // at, a jump's target, or the one after an instruction that goes on,
        // which its code's last does not (`check_operands`). The body
        // outlives the instruction's own run, outside too (`CodeRef`).
        unsafe { &*instruction }
    }

    /// Go on past the next instruction, which the one running stands for too.
    ///
    /// # Safety
    ///
    /// The running instruction is a `TestJumpUnless`.
    #[inline(always)]
    pub(super) unsafe fn skip(&mut self) {
        // One that goes on follows it, by its load's check.
        self.next = self.next.wrapping_add(1);
    }

    /// Go on at `target`.
    ///
    /// # Safety
    ///
    /// `target` is the running instruction's.
    #[inline(always)]
    pub(super) unsafe fn jump(&mut self, target: usize) {
        // SAFETY: inside the code, by its load's check.
        self.next = unsafe { self.first.add(target) };
    }

    /// Register `reg` of the top frame.
    ///
    /// # Safety
    ///
    /// `reg` is an operand of the running instruction.
    #[inline(always)]
    pub(super) unsafe fn get(&self, reg: Reg) -> TaggedValue {
        debug_assert!(usize::from(reg) < self.top.num_regs());
        // SAFETY: `top` is current, and the window has the register by its
        // code's load's check.
        let value = unsafe { self.top.reg(reg) }.get();
        if GC_CHECK && value == TaggedValue::DEAD_SLOT {
            self.read_of_a_retired_register(reg);
        }
        value
    }

    /// Write `value` into register `reg` of the top frame.
    ///
    /// # Safety
    ///
    /// `reg` is an operand of the running instruction.
    #[inline(always)]
    pub(super) unsafe fn set(&mut self, reg: Reg, value: TaggedValue) {
        debug_assert!(usize::from(reg) < self.top.num_regs());
        // SAFETY: as `get`'s.
        unsafe { self.top.reg(reg) }.set(value);
    }

    #[cold]
    #[inline(never)]
    fn read_of_a_retired_register(&self, reg: Reg) -> ! {
        let id = self.code.id;
        retired_register("as an instruction's operand", reg, self.pc() - 1, id)
    }

    /// Constant `index` of the running code.
    ///
    /// # Safety
    ///
    /// `index` is an operand of the running instruction.
    #[inline(always)]
    pub(super) unsafe fn constant(&self, index: usize) -> TaggedValue {
        let parts = self.parts();
        debug_assert!(index < parts.len);
        // SAFETY: in bounds by the code's load's check. The constants are the
        // running descriptor's own (decision D3 on #782).
        unsafe { *parts.constants.add(index) }
    }

    /// What the running code's descriptor holds.
    #[inline(always)]
    fn parts(&self) -> VmCodeParts {
        // SAFETY: the top frame's descriptor, which the frame roots, and whose
        // unit it keeps in use.
        unsafe { self.heap.vm_code_parts_unchecked(self.code.desc) }
    }

    /// The running code's link table (#946).
    #[inline(always)]
    pub(super) fn links(&self) -> &'s LinkTable {
        // SAFETY: the table the running descriptor holds by `Rc`, and keeps
        // while its unit is in use, as long as an instruction of it runs
        // (`CodeRef`'s comment). Every loaded descriptor holds one, a stub's
        // an empty one.
        unsafe { &*self.parts().links }
    }

    /// The heap, for a read, a store or an allocation: none of them collects.
    #[inline(always)]
    pub(super) fn heap(&self) -> &'s Heap {
        self.heap
    }

    /// The closure the top frame runs, if it runs one.
    #[inline(always)]
    pub(super) fn closure(&self) -> Option<TaggedValue> {
        // SAFETY: `top` is current.
        let closure = unsafe { self.top.closure() };
        closure.is_closure().then_some(closure)
    }

    /// Free variable `slot` of the closure the top frame runs, if it runs one.
    ///
    /// # Safety
    ///
    /// `slot` is an operand of the running instruction, a `LoadClosure`.
    #[inline(always)]
    pub(super) unsafe fn free_variable(&self, slot: u16) -> Option<TaggedValue> {
        let (closure, nfree) = (self.closure()?, usize::from(self.code.num_free));
        // SAFETY: the frame roots its closure, which is of the code it runs
        // (`call`, `tail_call`), and the load checked `slot` against the
        // code's count, the one its descriptor was made with (`load_unit`).
        Some(unsafe { (self.heap).vm_closure_free_var_unchecked(closure, nfree, slot.into()) })
    }

    /// The registers `args`, of which there are at most `N`, in order.
    ///
    /// # Safety
    ///
    /// They are operands of the running instruction.
    #[inline(always)]
    pub(super) unsafe fn stage<'b, const N: usize>(
        &self,
        args: &[Reg],
        buffer: &'b mut [MaybeUninit<TaggedValue>; N],
    ) -> &'b [TaggedValue] {
        let staged = &mut buffer[..args.len()];
        for (slot, &arg) in staged.iter_mut().zip(args) {
            // SAFETY: the caller's.
            slot.write(unsafe { self.get(arg) });
        }
        // SAFETY: each was just written, one for each argument.
        unsafe { staged.assume_init_ref() }
    }

    /// A closure of constant `code`, with the registers `free_vars` for its
    /// free variables.
    ///
    /// # Safety
    ///
    /// Both are operands of the running instruction, a `MakeClosure`.
    #[inline(always)]
    pub(super) unsafe fn make_closure(&self, code: usize, free_vars: &[Reg]) -> TaggedValue {
        // SAFETY: one of the running code's constants, by the contract.
        let code = unsafe { self.constant(code) };
        // The closure holds no environment: its code reads the namespace its
        // unit's link table was linked in, which is the maker's, since a
        // unit's members share one table (`load_unit`).
        debug_assert!(
            (self.heap.vm_code_parts(code))
                .is_some_and(|parts| std::ptr::eq(parts.links, self.links())),
            "a closure of code that does not share its maker's link table (#836)"
        );
        // It can outlive the form: its unit, the maker's, escapes (#943).
        self.code.escaped.set();
        let top = self.top;
        // SAFETY: the descriptor its unit's load made for the member (#942),
        // live while the running one holds it, which a check build checks;
        // and registers of the running frame. The allocation refuses a
        // register whose value is `DEAD_SLOT`, as `get` does.
        unsafe {
            (self.heap)
                .alloc_vm_closure_unchecked(code, free_vars.len(), |i| top.reg(free_vars[i]).get())
        }
    }

    /// Whether the name of primitive `id` still has the primitive.
    #[inline(always)]
    pub(super) fn unshadowed(&self, id: PrimitiveFnId) -> bool {
        !self.shadowed || !self.state.is_primitive_shadowed(id.0 as usize)
    }

    /// Whether the procedure of `form` still has its name.
    #[inline(always)]
    pub(super) fn control_unshadowed(&self, form: ControlForm) -> bool {
        !self.state.is_control_shadowed(form)
    }

    /// Whether a site may call the primitive `id` by its entry: its name
    /// still has it, and the registry still holds it.
    #[inline(always)]
    pub(super) fn enters(&self, id: PrimitiveFnId) -> bool {
        let index = id.0 as usize;
        !self.shadowed
            || !(self.state.is_primitive_shadowed(index) || self.state.is_primitive_replaced(index))
    }

    /// Call `handler`, a primitive that takes the context, on `args`. It
    /// reaches the heap and no frame (#706), so the machine need not be whole.
    #[inline(always)]
    pub(super) fn call_handler(
        &self,
        handler: CxHandler,
        args: &[TaggedValue],
    ) -> Result<TaggedValue, patina_primitives::EvalError> {
        self.state.call_cx(handler, args)
    }

    /// Call the primitive `id` on `args`, if it is one that takes the
    /// context, and `Ok(None)`, with nothing called, if not: any other may
    /// call back, and needs the machine. One that takes the context reaches
    /// the heap and no frame (#706), so the machine need not be whole.
    #[inline(always)]
    pub(super) fn call_primitive(
        &self,
        id: PrimitiveFnId,
        args: &[TaggedValue],
    ) -> Result<Option<TaggedValue>, patina_primitives::EvalError> {
        call_context_primitive(self.state, id, args)
    }

    /// The code of `callee`, if it is a closure that takes `count` arguments:
    /// with no read of a descriptor where it is the running code (#942's
    /// third tuning rule).
    #[inline(always)]
    fn callee(&self, callee: TaggedValue, count: usize) -> Option<CodeRef> {
        let word = self.heap.get_vm_closure_code(callee)?;
        let code = if word.raw() == self.code.desc.raw() {
            self.code
        } else {
            // SAFETY: a closure's code word, which the closure keeps alive,
            // and whose unit escaped when the closure was made.
            unsafe { CodeRef::of_word(self.heap, word) }?
        };
        let takes = match code.arity {
            Arity::Fixed(n) => count == n as usize,
            Arity::Variadic(n) => count >= n as usize,
        };
        takes.then_some(code)
    }

    /// Call `callee` with the registers `args`, its result to go to `dst`:
    /// its frame is pushed, complete, and runs next, once the caller has
    /// polled ([`Self::entry_polls`]). `false`, with nothing done, where that
    /// takes the machine: the callee is no closure or does not take as many
    /// arguments, or the stack was not granted the room.
    ///
    /// # Safety
    ///
    /// `args` and `dst` are operands of the running instruction.
    #[inline(always)]
    pub(super) unsafe fn call(&mut self, callee: TaggedValue, args: &[Reg], dst: Reg) -> bool {
        let Some(code) = self.callee(callee, args.len()) else {
            return false;
        };
        let (pc, arity, num_regs) = (self.pc(), code.arity, code.num_regs);
        // SAFETY: `top` is current, and below every register of the new
        // frame is written.
        let pushed = unsafe { self.top.push(pc, code.desc, callee, dst, num_regs) };
        let Some(frame) = pushed else {
            return false;
        };
        // SAFETY: `args` are this frame's registers, by the contract, and the
        // new one has a register for each parameter.
        unsafe {
            let fixed = match arity {
                Arity::Fixed(_) => args.len(),
                Arity::Variadic(fixed) => {
                    let rest = rest_list(self.heap, self.top, &args[fixed as usize..]);
                    frame.reg(fixed).set(rest);
                    fixed as usize
                }
            };
            for (reg, &arg) in args[..fixed].iter().enumerate() {
                frame.reg(reg as Reg).set(self.get(arg));
            }
            if FILLS {
                for reg in argument_slots(arity)..num_regs as usize {
                    frame.reg(reg as Reg).set(self.fill);
                }
            }
            // The harmless value (`ExecutionState::await_destination`), now
            // that the operands are read.
            self.set(dst, TaggedValue::UNSPECIFIED);
        }
        self.top = frame;
        self.run(code);
        true
    }

    /// Give the top frame to `callee`, called with the registers `args`: it
    /// runs next, once the caller has polled ([`Self::entry_polls`]).
    /// `false`, with nothing done, where that takes the machine, as
    /// [`Self::call`] says, or there are more than [`STAGED`] arguments.
    ///
    /// # Safety
    ///
    /// `args` are operands of the running instruction.
    #[inline(always)]
    pub(super) unsafe fn tail_call(&mut self, callee: TaggedValue, args: &[Reg]) -> bool {
        if args.len() > STAGED {
            return false;
        }
        let Some(code) = self.callee(callee, args.len()) else {
            return false;
        };
        let (arity, num_regs) = (code.arity, code.num_regs);
        // Read before the first is written: the callee's window is this one.
        let mut buffer = [const { MaybeUninit::uninit() }; STAGED];
        // SAFETY: this frame's registers, by the contract.
        let staged = unsafe { self.stage(args, &mut buffer) };
        // SAFETY: `top` is current, and `replace` leaves it so; the frame then
        // has the callee's registers, one for each parameter.
        unsafe {
            if code.desc.raw() == self.code.desc.raw() {
                self.top.restart(callee);
            } else if !(self.top).replace(code.desc, callee, num_regs, self.fill) {
                return false;
            }
            let fixed = match arity {
                Arity::Fixed(_) => args.len(),
                Arity::Variadic(fixed) => {
                    let rest = staged_rest_list(self.heap, &staged[fixed as usize..]);
                    self.top.reg(fixed).set(rest);
                    fixed as usize
                }
            };
            for (reg, &value) in staged[..fixed].iter().enumerate() {
                self.top.reg(reg as Reg).set(value);
            }
            // As `fill_reused`: a read of a register the callee never wrote
            // panics in a check build (#714).
            if GC_CHECK {
                for reg in argument_slots(arity)..num_regs as usize {
                    self.top.reg(reg as Reg).set(self.fill);
                }
            }
        }
        self.run(code);
        true
    }

    /// Return `value` to the frame below, which runs on. `false`, with
    /// nothing done, where that takes the machine: this loop ends there, or a
    /// prompt or a handler does, or the call asked for no value.
    #[inline(always)]
    pub(super) fn return_value(&mut self, value: TaggedValue) -> bool {
        let header = self.top.header_address();
        if header <= self.floor {
            return false;
        }
        // SAFETY: `top` is current, and there is a frame below it, since the
        // floor is at the stack's base or above it.
        let (caller, dst) = unsafe { self.top.caller() };
        // `CallFrame::NO_RETURN` is past every window's end.
        if usize::from(dst) >= caller.num_regs() {
            return false;
        }
        // SAFETY: one of its registers; and the frame's header, whose pc it
        // was left at.
        let (desc, pc) = unsafe {
            caller.reg(dst).set(value);
            caller.code_and_pc()
        };
        self.top = caller;
        if desc.raw() != self.code.desc.raw() {
            // SAFETY: a frame's code word, which the frame roots, and whose
            // unit it keeps in use.
            let code = unsafe { CodeRef::of_word(self.heap, desc) };
            self.code = code.expect("a frame's code word");
            self.first = self.code.instructions.as_ptr();
        }
        // One pc past the frame's code can be, where its last instruction
        // raised, and no handler returns there (`route_error`).
        assert!(pc < self.code.instructions.len());
        self.next = self.first.wrapping_add(pc);
        true
    }

    /// Whether the machine was taken with its top frame at its code's start.
    #[cfg(feature = "jit")]
    #[inline(always)]
    pub(super) fn at_start(&self) -> bool {
        self.next == self.first
    }

    /// Count an entry of the running code, at its start: its address if it is
    /// to run compiled or to be compiled (#1432).
    #[cfg(feature = "jit")]
    #[inline(always)]
    pub(super) fn compiled_entry(&self) -> Option<u64> {
        if !self.may_run_compiled() {
            return None;
        }
        // SAFETY: the top frame's descriptor, which the frame roots.
        unsafe {
            let count = self.heap.vm_code_tier(self.code.desc, CODE_COUNT);
            match count.get() {
                0 => Some(self.heap.vm_code_tier(self.code.desc, CODE_ENTRY).get()),
                left => {
                    count.set(left - 1);
                    None
                }
            }
        }
    }

    /// Whether the top frame may run compiled: not under a handler that an
    /// abort left live in another's stead (`ExecutionState::displace_handlers`),
    /// whose depth can be above the stack, and which the next return below it
    /// closes. Compiled code's returns close nothing. They need not where every
    /// frame it returns from is above the floor, as this has them be: what
    /// opened a prompt or a handler pushed the frame there from Rust, whose
    /// return goes to the interpreter.
    #[cfg(feature = "jit")]
    #[inline(always)]
    pub(super) fn may_run_compiled(&self) -> bool {
        self.top.header_address() >= self.floor && !switches::collect_at_returns()
    }

    /// Whether `entry` is compiled code's.
    #[cfg(feature = "jit")]
    #[inline(always)]
    pub(super) fn is_compiled(&self, entry: u64) -> bool {
        !self.state.jit.is_stub(entry)
    }

    /// The closure word of the top frame.
    #[cfg(feature = "jit")]
    #[inline(always)]
    pub(super) fn top_closure(&self) -> TaggedValue {
        // SAFETY: `top` is current.
        unsafe { self.top.closure() }
    }

    /// The top frame's header, where a call's code finds it.
    #[cfg(feature = "jit")]
    #[inline(always)]
    pub(super) fn top_frame(&self) -> *const ValueSlot {
        self.top.header_address()
    }

    /// The header of the frame that just returned to the top one.
    #[cfg(feature = "jit")]
    #[inline(always)]
    pub(super) fn returned_frame(&self) -> *const ValueSlot {
        self.top.end_address()
    }

    /// Where the top frame's return goes in compiled code, or 0.
    #[cfg(feature = "jit")]
    #[inline(always)]
    pub(super) fn compiled_return(&self) -> u64 {
        // SAFETY: `top` is current.
        unsafe { self.top.compiled_return() }
    }

    /// Run the compiled code at `entry`, which is the top frame's or goes on
    /// from it, with `word` and the header `frame` that it is entered with;
    /// and take up the frame it leaves on top, at the pc it names.
    #[cfg(feature = "jit")]
    #[inline(always)]
    pub(super) fn run_compiled(
        &mut self,
        entry: u64,
        word: TaggedValue,
        frame: *const ValueSlot,
    ) -> crate::jit::Exit {
        let words = self.carrier.words();
        words.set_machine((&raw mut *self.state).cast());
        // SAFETY: `entry` is the top frame's code's, or what its callee's
        // header held to return to, and `frame` goes with it; every frame is
        // complete; and only this holds the machine, which it does not touch.
        let left = unsafe { self.state.jit.enter(entry, words, frame, word) };
        // SAFETY: compiled code answers a complete frame's header, whose window
        // ends the stack, and a pc of its code; and it writes no word past the
        // room granted, to which the poll word is held.
        unsafe {
            self.top = self.top.landed(left.frame);
            let (desc, _) = self.top.code_and_pc();
            if desc.raw() != self.code.desc.raw() {
                let code = CodeRef::of_word(self.heap, desc);
                self.code = code.expect("a frame's code word");
                self.first = self.code.instructions.as_ptr();
            }
            self.next = self.first.wrapping_add(left.pc());
        }
        if self.state.jit.counts_exits() {
            let why = self.why_it_left(left.pc());
            self.state.jit.count_exit(self.code, left.pc(), &why);
        }
        left.why()
    }

    /// What about the instruction at `pc` made compiled code leave, for the
    /// counts.
    #[cfg(feature = "jit")]
    #[cold]
    fn why_it_left(&self, pc: usize) -> String {
        match &self.code.instructions[pc] {
            crate::types::instruction::Instruction::Call { func, args, .. }
            | crate::types::instruction::Instruction::TailCall { func, args } => {
                // SAFETY: an operand of the instruction.
                let callee = unsafe { self.get(*func) };
                if pc == 0 {
                    return "/start".into();
                }
                let desc = self.heap.get_vm_closure_code(callee);
                // SAFETY: a closure's code, which it holds.
                match desc.and_then(|desc| unsafe { CodeRef::of_word(self.heap, desc) }) {
                    None => match self.heap.get_procedure(callee).as_deref() {
                        Some(patina_core::Procedure::Primitive { qualified_name, .. }) => {
                            format!("/{qualified_name}")
                        }
                        _ => format!("/{}", self.heap.type_name(callee)),
                    },
                    Some(code) => match code.arity {
                        Arity::Variadic(_) => "/variadic".into(),
                        Arity::Fixed(n) if n as usize != args.len() => "/arity".into(),
                        _ if self.carrier.limit() == 0 => "/poll".into(),
                        _ => "/room".into(),
                    },
                }
            }
            _ => String::new(),
        }
    }

    /// Run `code` from its start, in the top frame, which is its.
    #[inline(always)]
    fn run(&mut self, code: CodeRef) {
        self.code = code;
        self.first = code.instructions.as_ptr();
        self.next = self.first;
    }

    /// Whether a callee's entry has something to service, asked with its frame
    /// complete and at pc 0: `poll`, whose other half is `poll_slow`, outside.
    #[inline(always)]
    pub(super) fn entry_polls(&self) -> bool {
        self.state.assert_no_gc.assert_none_open();
        if self.carrier.count_poll() {
            self.heap.request_gc();
        }
        self.top.end_address().addr() >= self.carrier.limit()
    }

    /// Whether a return has a collection to ask about
    /// (`collect_if_overdue`), asked once the value is in its register.
    #[inline(always)]
    pub(super) fn return_polls(&self) -> bool {
        self.carrier.poll_due() || switches::collect_at_returns()
    }
}

/// The list of a call's arguments past its fixed parameters, the registers
/// `args` of the frame `top`: out of line, for the loop's sake.
///
/// # Safety
///
/// `top` is current, and has the registers.
#[inline(never)]
unsafe fn rest_list(heap: &Heap, top: Top, args: &[Reg]) -> TaggedValue {
    heap.list_from_iter(args.iter().map(|&arg| {
        // SAFETY: the caller's.
        let value = unsafe { top.reg(arg) }.get();
        assert!(
            !GC_CHECK || value != TaggedValue::DEAD_SLOT,
            "read of a retired register as a call's argument: r{arg}"
        );
        value
    }))
}

/// [`rest_list`] of a tail call's arguments, which are read already.
#[inline(never)]
fn staged_rest_list(heap: &Heap, args: &[TaggedValue]) -> TaggedValue {
    heap.list_from_iter(args.iter().copied())
}

/// [`Running::call_primitive`], out of line: one copy, whose saves and
/// restores are the call's and not the loop's.
#[inline(never)]
fn call_context_primitive(
    state: &VmState,
    id: PrimitiveFnId,
    args: &[TaggedValue],
) -> Result<Option<TaggedValue>, patina_primitives::EvalError> {
    let index = id.0 as usize;
    let registry = state.primitive_registry();
    let Some(handler) = registry.cx_handler(index) else {
        return Ok(None);
    };
    registry.check_arity(index, args.len())?;
    state.call_cx(handler, args).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    /// A panic that unwinds out of the loop leaves the machine as the
    /// instruction found it (`Running`'s `Drop`): both frames of a call made
    /// in the loop, each at its pc. Without it the stack would end where it
    /// did when the loop took it, inside a caller whose header says that it
    /// is suspended. The panic is a check build's, of a register that the
    /// callee reads and never wrote.
    #[test]
    fn a_panic_in_the_loop_leaves_both_frames_where_they_were() {
        if !GC_CHECK {
            return;
        }
        let mut state = VmState::on_a_fresh_heap();
        let code = |num_regs, instructions, constants| {
            let mut code = super::super::tests::code();
            code.body.num_regs = num_regs;
            code.body.instructions = instructions;
            code.constants = constants;
            code
        };
        let callee = state.load(code(
            3,
            vec![Instruction::Nop, Instruction::Return { val: 2 }],
            Vec::new(),
        ));
        let closure = state.heap.borrow().alloc_vm_closure(callee, &[]);
        let caller = state.load(code(
            2,
            vec![
                Instruction::LoadConst { dst: 0, idx: 0 },
                Instruction::Call {
                    func: 0,
                    args: Vec::new(),
                    dst: 1,
                },
                Instruction::Return { val: 1 },
            ],
            vec![closure],
        ));
        let top = state.code_ref(caller).expect("loaded");
        let base = (state.execution)
            .push_frame(top, CallFrame::NO_CLOSURE, 0)
            .unwrap();
        assert!(catch_unwind(AssertUnwindSafe(|| run_top_frame(&mut state))).is_err());

        let frames: Vec<_> = (state.execution.stack().frames())
            .map(|frame| (frame.desc, frame.pc, frame.num_regs))
            .collect();
        assert_eq!(frames, [(callee, 2, 3), (caller, 2, 2)]);
        state.execution.stack().assert_frames_tile();
        assert_eq!(state.execution.running(), callee);
        assert_eq!(state.execution.pop_frame().return_reg, 1);
        assert_eq!(state.execution.top_base(), base);
    }
}
