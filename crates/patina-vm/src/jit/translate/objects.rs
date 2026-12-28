//! Globals, variables' cells and closures, and what compiled code has a helper
//! do ([`crate::jit::helpers`]).

use super::body::{Kind, Translator};
use super::*;
use crate::jit::helpers;
use crate::types::Reg;
use crate::types::instruction::Instruction;
use cranelift_codegen::ir::condcodes::IntCC;
use patina_core::{LinkIdx, Mutator, ValueSlot, compiled as heap};

/// A helper that reads the operands of its instruction itself.
type OfInstruction =
    unsafe extern "C" fn(*const Mutator, *const ValueSlot, *const Instruction) -> u64;

impl Translator<'_, '_> {
    // ── Globals ─────────────────────────────────────────────────────────

    /// The cell of the global at `link`, and what it holds; an exit where the
    /// name has no value there. The record that links it is there, at one
    /// address, for as long as the unit is.
    fn global_cell(&mut self, link: LinkIdx) -> (Value, Value) {
        let record = self.body.links.entry(link);
        let record = self.int(record.raw() as i64);
        let cell = self.field(record, heap::HEADERED, heap::RECORD_CELL);
        let value = self.field(cell, heap::HEADERED, heap::CELL_VALUE);
        let unbound = heap::UNBOUND as i64;
        let none = self.b.ins().icmp_imm_s(IntCC::Equal, value, unbound);
        self.exit_if(none);
        (cell, value)
    }

    pub(super) fn global(&mut self, dst: Reg, link: LinkIdx) {
        let (_, value) = self.global_cell(link);
        self.write(dst, value, Kind::Any);
    }

    /// The global at `link` ← register `src`. Where that takes a primitive from
    /// the name, the interpreter is to note it. A primitive has no tag of its
    /// own, so no value without one is written over here.
    pub(super) fn set_global(&mut self, link: LinkIdx, src: Reg) {
        let value = self.read(src);
        let (cell, old) = self.global_cell(link);
        let headered = self.b.ins().band_imm_s(old, heap::TAG as i64);
        let headered = (self.b.ins()).icmp_imm_s(IntCC::Equal, headered, heap::HEADERED as i64);
        self.exit_if(headered);
        self.set_field(cell, heap::HEADERED, heap::CELL_VALUE, value);
    }

    // ── Variables' cells ────────────────────────────────────────────────

    pub(super) fn make_cell(&mut self, src: Reg, dst: Reg) {
        let value = self.read(src);
        let cell = self.help(helpers::alloc_cell as *const () as usize, &[value]);
        self.write(dst, cell, Kind::Cell);
    }

    pub(super) fn cell_ref(&mut self, cell: Reg, dst: Reg) {
        let cell = self.cell(cell);
        let value = self.field(cell, heap::HEADERED, heap::VARIABLE_VALUE);
        self.write(dst, value, Kind::Any);
    }

    pub(super) fn set_cell(&mut self, cell: Reg, src: Reg) {
        let (cell, value) = (self.cell(cell), self.read(src));
        self.set_field(cell, heap::HEADERED, heap::VARIABLE_VALUE, value);
    }

    /// The word of register `reg`, or an exit where it is no variable's cell.
    fn cell(&mut self, reg: Reg) -> Value {
        let word = self.read(reg);
        if self.known(reg).kind != Kind::Cell {
            let other = self.lacks(word, heap::TAG, heap::HEADERED);
            self.exit_if(other);
            let header = self.field(word, heap::HEADERED, 0);
            let cell = heap::VARIABLE as i64;
            let other = self.b.ins().icmp_imm_s(IntCC::NotEqual, header, cell);
            self.exit_if(other);
            self.known(reg).kind = Kind::Cell;
        }
        word
    }

    /// Write the word `offset` bytes into the object of `word`, whose tag is
    /// `tag`. The heap has no write barrier ([`suits`]); one that gets
    /// a barrier needs it here, and at a vector's elements.
    fn set_field(&mut self, word: Value, tag: u64, offset: usize, value: Value) {
        let at = self.unstamped(word);
        let offset = offset as i32 - tag as i32;
        self.b.ins().store(trusted(), value, at, offset);
    }

    // ── Helpers ─────────────────────────────────────────────────────────

    /// `dst ←` what `helper` makes of `instruction`, which is of `kind`.
    pub(super) fn do_with(
        &mut self,
        helper: OfInstruction,
        instruction: &Instruction,
        dst: Reg,
        kind: Kind,
    ) {
        // It is where the body has it, which is there while its code is.
        let instruction = self.int((&raw const *instruction).addr() as i64);
        let value = self.help(helper as *const () as usize, &[instruction]);
        self.write(dst, value, kind);
    }

    /// Call the helper at `address` with `args` past the machine's words and the
    /// frame. An exit where it answers no value: the interpreter then does this
    /// instruction, or raises what the helper failed with.
    pub(super) fn help(&mut self, address: usize, args: &[Value]) -> Value {
        if self.body.exit_every.is_some() {
            // Once the helper has done it, the instruction is not done again: its
            // turn to fail is before.
            let never = self.int(0);
            self.exit_if(never);
        }
        let args = [&[self.vm, self.frame], args].concat();
        let mut signature = Signature::new(self.platform);
        signature.params = vec![AbiParam::new(I64); args.len()];
        signature.returns = vec![AbiParam::new(I64)];
        let signature = self.b.import_signature(signature);
        let address = self.int(address as i64);
        let call = self.b.ins().call_indirect(signature, address, &args);
        let value = self.b.inst_results(call)[0];
        let none = helpers::NONE as i64;
        let none = self.b.ins().icmp_imm_s(IntCC::Equal, value, none);
        let exit = self.exit();
        self.go_if(none, exit);
        value
    }
}
