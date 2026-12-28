//! Calls, tail calls and returns, by jumps from one fragment to another
//! (`PRD/JIT_PRD.md` §5.4 and §5.5). The frames are the interpreter's, and each
//! is complete before anything else can see it.
//!
//! The interpreter makes every call of a procedure that has no compiled code or
//! takes a list of the rest, and every one that is to wait: for a collection, an
//! interrupt or more of the stack, all of which the poll word says
//! (`Carrier::set_stack_granted`).

use super::body::{Kind, Translator, place};
use super::*;
use crate::compiler::liveness::destination;
use crate::types::Reg;
use crate::types::code_object::{Arity, Tier};
use crate::types::frame_stack::{FRAME_HEADER_BYTES, WORD_BYTES, compiled as frame};
use crate::types::instruction::Instruction;
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types::I32;
use patina_core::tagged_value::TaggedValue;
use patina_core::{GC_CHECK, Mutator, compiled as heap};

/// What a call has read of the procedure it calls.
struct Callee {
    closure: Value,
    code: Value,
    /// Where its compiled code is.
    entry: Value,
    /// The bytes of its registers.
    window: Value,
}

impl Translator<'_, '_> {
    /// The bytes of this body's frame.
    pub(super) fn size(&self) -> i32 {
        (FRAME_HEADER_BYTES + WORD_BYTES * usize::from(self.body.code.num_regs)) as i32
    }

    /// `dst ← func(args)`. The code after the call is a fragment of its own.
    pub(super) fn call(&mut self, func: Reg, args: &[Reg], dst: Reg) -> bool {
        let size = self.size();
        let args: Vec<_> = args.iter().map(|&arg| self.read(arg)).collect();
        let callee = self.callee(func, args.len(), size);
        // The map of this frame at the next pc has the result's register, whose
        // value is still to come.
        let harmless = self.int(TaggedValue::UNSPECIFIED.raw() as i64);
        self.store(harmless, place(dst));
        let next = self.pc + 1;
        let pc = self.b.ins().iconst(I32, frame::meta_at(next));
        self.store(pc, frame::META);

        let address = self.address_of(next);
        let link = self.int(frame::link(size));
        let window = self.b.ins().ishl_imm_u(callee.window, 32);
        let link = self.b.ins().iadd(window, link);
        let meta = self.int(frame::meta(dst));
        self.store(address, size + frame::RETURN);
        self.store(link, size + frame::LINK);
        self.store(callee.code, size + frame::CODE);
        self.store(meta, size + frame::META);
        self.store(callee.closure, size + frame::CLOSURE);
        for (reg, &arg) in args.iter().enumerate() {
            self.store(arg, size + place(reg as Reg));
        }
        let new = self.b.ins().iadd_imm_s(self.frame, i64::from(size));
        self.go(callee.entry, new, callee.closure)
    }

    /// Call `func` with `args` in this frame's place.
    pub(super) fn tail_call(&mut self, func: Reg, args: &[Reg]) -> bool {
        let values: Vec<_> = args.iter().map(|&arg| self.read(arg)).collect();
        if let Some(header) = self.header
            && self.calls_itself(self.pc)
        {
            let callee = self.read(func);
            let closure = self.closure();
            if callee != closure {
                // It looked so when this was compiled.
                let other = self.b.ins().icmp(IntCC::NotEqual, callee, closure);
                self.exit_if(other);
            }
            self.poll(None);
            for (reg, value) in values.into_iter().enumerate() {
                if usize::from(args[reg]) != reg {
                    self.write(reg as Reg, value, Kind::Any);
                }
            }
            self.b.ins().jump(header, &[]);
            return false;
        }
        let callee = self.callee(func, args.len(), 0);
        for (reg, value) in values.into_iter().enumerate() {
            if usize::from(args[reg]) != reg {
                self.store(value, place(reg as Reg));
            }
        }
        // The rest of the header stays, and so where the frame returns to.
        (self.b.ins()).istore32(trusted(), callee.window, self.frame, frame::LINK + 4);
        self.store(callee.code, frame::CODE);
        self.store(callee.closure, frame::CLOSURE);
        self.go(callee.entry, self.frame, callee.closure)
    }

    /// Return register `value` to the compiled code that made the call. A frame
    /// that none did is the interpreter's to return from.
    pub(super) fn return_(&mut self, value: Reg) -> bool {
        let value = self.read(value);
        let at = frame::RETURN;
        let address = self.b.ins().load(I64, trusted(), self.frame, at);
        let none = self.b.ins().icmp_imm_s(IntCC::Equal, address, 0);
        self.exit_if(none);
        self.go(address, self.frame, value)
    }

    /// Whether the instruction at `pc` is a tail call that may well be of the
    /// closure that runs, with as many arguments as that takes: the callee is
    /// read by `LoadSelf`, or is a global that is a closure of this code now.
    pub(super) fn calls_itself(&self, pc: usize) -> bool {
        let code = self.body.code;
        let Instruction::TailCall { func, args } = &code.instructions[pc] else {
            return false;
        };
        if !matches!(code.arity, Arity::Fixed(n) if usize::from(n) == args.len()) {
            return false;
        }
        let before = code.instructions[..pc].iter().rev();
        match { before }.find(|&instruction| destination(instruction) == Some(*func)) {
            Some(Instruction::LoadSelf { .. }) => true,
            Some(&Instruction::LoadGlobal { link, .. }) => (self.body.is_itself)(link),
            _ => false,
        }
    }

    /// Read of register `func` all that a call with `count` arguments needs, or
    /// leave before anything is changed. Its frame is to start `from` bytes into
    /// this one.
    fn callee(&mut self, func: Reg, count: usize, from: i32) -> Callee {
        let closure = self.need(func, Kind::Closure);
        let code = self.field(closure, heap::CLOSURE, heap::CLOSURE_CODE);
        let body = self.field(code, heap::HEADERED, heap::CODE_BODY);
        let [entry, takes, window] = Tier::OFFSETS;
        let takes = self.b.ins().load(I32, trusted(), body, takes);
        let count = count as i64 + 1;
        let other = self.b.ins().icmp_imm_u(IntCC::NotEqual, takes, count);
        self.exit_if(other);
        let window = self.b.ins().uload32(trusted(), body, window);
        let end = self.b.ins().iadd(self.frame, window);
        let above = i64::from(from) + FRAME_HEADER_BYTES as i64;
        let end = self.b.ins().iadd_imm_s(end, above);
        self.poll(Some(end));
        Callee {
            closure,
            code,
            entry: self.b.ins().load(I64, trusted(), body, entry),
            window,
        }
    }

    /// Leave if anything is posted, or if the stack may not reach `top`. It is
    /// the last test of an instruction, since a check build counts it.
    fn poll(&mut self, top: Option<Value>) {
        let at = i32::from(Mutator::REG_LIMIT_OFFSET);
        let limit = self.b.ins().load(I64, trusted(), self.vm, at);
        let due = match top {
            Some(top) => (self.b.ins()).icmp(IntCC::UnsignedGreaterThanOrEqual, top, limit),
            None => self.b.ins().icmp_imm_s(IntCC::Equal, limit, 0),
        };
        self.exit_if(due);
        if GC_CHECK {
            // The interpreter's `Carrier::count_poll`, which is to see the last.
            let at = i32::from(Mutator::TICKS_OFFSET);
            let ticks = self.b.ins().load(I32, trusted(), self.vm, at);
            let last = self.b.ins().icmp_imm_s(IntCC::Equal, ticks, 1);
            self.exit_if(last);
            let counted = self.b.ins().icmp_imm_s(IntCC::NotEqual, ticks, 0);
            let counted = self.b.ins().uextend(I32, counted);
            let left = self.b.ins().isub(ticks, counted);
            self.b.ins().store(trusted(), left, self.vm, at);
        }
    }

    /// Store `value` in the frame, `at` bytes from its header.
    pub(super) fn store(&mut self, value: Value, at: i32) {
        self.b.ins().store(trusted(), value, self.frame, at);
    }

    /// End in the fragment at `address`. Nothing follows.
    fn go(&mut self, address: Value, frame: Value, word: Value) -> bool {
        let args = [self.vm, frame, word];
        (self.b.ins()).return_call_indirect(self.fragment, address, &args);
        false
    }

    /// The address of the fragment that starts at `start`, which is made too.
    fn address_of(&mut self, start: usize) -> Value {
        if !self.starts.contains(&start) {
            self.starts.push(start);
        }
        Compiler::address_of(self.b, self.fragment, start)
    }
}
