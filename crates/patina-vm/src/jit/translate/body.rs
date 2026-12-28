//! Bytecode to Cranelift's form, one instruction at a time, by the rules of
//! `PRD/JIT_PRD.md` §5.2 and §5.3:
//!
//! - **Every result is stored in its register's place in the frame at once.**
//!   So the frame is always what the interpreter would have left, and what
//!   leaves compiled code needs no more than a pc. A later read uses the
//!   processor's register that still holds the value.
//! - **An instruction that is not translated is an exit:** the interpreter runs
//!   it, and goes on from there. So is one that cannot answer, since every test
//!   it needs comes before anything it changes.

use super::*;
use crate::types::Reg;
use crate::types::code_object::CodeBody;
use crate::types::frame_stack::{FRAME_HEADER_BYTES, WORD_BYTES};
use crate::types::instruction::Instruction;
use cranelift_codegen::ir::MemFlagsData;
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_frontend::Variable;
use patina_core::tagged_value::TaggedValue;
use patina_core::{GC_CHECK, Heap};
use rustc_hash::FxHashMap;

/// All that the translator is given of a body. What it makes may be run while
/// the body's descriptor is alive, since it names the constants by address.
pub(in super::super) struct Body<'a> {
    pub(in super::super) code: &'a CodeBody,
    /// The constants, where the descriptor holds them.
    pub(in super::super) constants: &'a [TaggedValue],
}

impl Compiler {
    /// The fragment that starts where `body` does. Its word is the closure that
    /// runs, and its frame is complete.
    ///
    /// The body has passed `check_operands`: its operands are there, and its
    /// jumps go forward.
    pub(in super::super) fn body(&mut self, body: &Body<'_>) -> Result<Fragment, Failure> {
        self.function(0, Self::signature(), |b, params| {
            Translator {
                registers: vec![None; body.code.num_regs.into()],
                held: vec![false; body.code.num_regs.into()],
                b,
                body,
                frame: params[1],
                closure: params[2],
                landings: FxHashMap::default(),
                exits: FxHashMap::default(),
                pc: 0,
            }
            .run();
        })
    }
}

/// A pc that a jump behind the walk goes to.
struct Landing {
    block: ir::Block,
    /// The registers held on every way there so far.
    held: Vec<bool>,
}

struct Translator<'a, 'f> {
    b: &'a mut FunctionBuilder<'f>,
    body: &'a Body<'a>,
    /// The frame's header.
    frame: Value,
    closure: Value,
    /// The variable of each register that has been read or written.
    registers: Vec<Option<Variable>>,
    /// Whether a register's variable has its value. If not, only the frame has.
    held: Vec<bool>,
    landings: FxHashMap<usize, Landing>,
    /// The block that leaves for the interpreter at each pc that is left at.
    exits: FxHashMap<usize, ir::Block>,
    /// The instruction that is translated.
    pc: usize,
}

fn trusted() -> MemFlagsData {
    MemFlagsData::trusted()
}

/// Where register `reg` is, from the frame's header.
fn place(reg: Reg) -> i32 {
    (FRAME_HEADER_BYTES + WORD_BYTES * usize::from(reg)) as i32
}

impl Translator<'_, '_> {
    /// Every instruction that is reached, in order. Jumps go forward, so when
    /// the walk comes to a pc, all the ways to it are known.
    fn run(mut self) {
        self.b
            .seal_block(self.b.current_block().expect("the first"));
        let code = self.body.code;
        let reads_closure = |instruction: &Instruction| {
            matches!(
                instruction,
                Instruction::LoadClosure { .. } | Instruction::LoadSelf { .. }
            )
        };
        if code.instructions.iter().any(reads_closure) {
            // The interpreter has the error for a frame that runs no closure.
            let tag = self.b.ins().band_imm_s(self.closure, 15);
            let is = TaggedValue::TAG_CLOSURE as i64;
            let none = self.b.ins().icmp_imm_s(IntCC::NotEqual, tag, is);
            self.exit_if(none);
        }
        let mut goes_on = true;
        for (pc, instruction) in code.instructions.iter().enumerate() {
            if let Some(landing) = self.landings.remove(&pc) {
                if goes_on {
                    self.b.ins().jump(landing.block, &[]);
                    for (held, there) in self.held.iter_mut().zip(landing.held) {
                        *held &= there;
                    }
                } else {
                    self.held = landing.held;
                }
                self.go_to(landing.block);
            } else if !goes_on {
                continue;
            }
            self.pc = pc;
            goes_on = self.instruction(instruction);
        }
        assert!(!goes_on && self.landings.is_empty(), "past the code's end");
        for (pc, block) in std::mem::take(&mut self.exits) {
            self.go_to(block);
            let pc = self.int(pc as i64);
            self.b.ins().return_(&[pc, self.frame]);
        }
    }

    /// Translate `instruction`. Whether the next one follows it.
    fn instruction(&mut self, instruction: &Instruction) -> bool {
        use Instruction::*;
        match *instruction {
            LoadImmediate { dst, val } => {
                let value = self.int(val.raw() as i64);
                self.write(dst, value);
            }
            LoadConst { dst, idx } => {
                let constant = &self.body.constants[idx as usize];
                let value = if constant.is_heap_pointer() {
                    // Read where it is, not written into the code: a collector
                    // may move its object one day.
                    let at = self.int((&raw const *constant).addr() as i64);
                    self.b.ins().load(I64, trusted(), at, 0)
                } else {
                    self.int(constant.raw() as i64)
                };
                self.write(dst, value);
            }
            Move { dst, src } => {
                let value = self.read(src);
                self.write(dst, value);
            }
            LoadClosure { dst, slot } => {
                let nfree = self.body.code.num_free;
                let Some(at) = Heap::free_variable_offset(nfree.into(), slot.into()) else {
                    return self.leave();
                };
                let value = self.field(self.closure, TaggedValue::TAG_CLOSURE, at);
                self.write(dst, value);
            }
            LoadSelf { dst } => self.write(dst, self.closure),
            Jump { target } => {
                let to = self.landing(target);
                self.b.ins().jump(to, &[]);
                return false;
            }
            JumpIf { cond, target } => {
                let (truth, to) = (self.truth(cond), self.landing(target));
                let on = self.b.create_block();
                self.b.ins().brif(truth, to, &[], on, &[]);
                self.go_to(on);
            }
            JumpUnless { cond, target } => {
                let (truth, to) = (self.truth(cond), self.landing(target));
                let on = self.b.create_block();
                self.b.ins().brif(truth, on, &[], to, &[]);
                self.go_to(on);
            }
            Nop => {}
            _ => return self.leave(),
        }
        true
    }

    fn int(&mut self, n: i64) -> Value {
        self.b.ins().iconst(I64, n)
    }

    /// Go on in `block`, to which every way is known.
    fn go_to(&mut self, block: ir::Block) {
        self.b.switch_to_block(block);
        self.b.seal_block(block);
    }

    /// The block of the instruction at `target`, for a jump from here.
    fn landing(&mut self, target: usize) -> ir::Block {
        let landing = (self.landings.entry(target)).or_insert_with(|| Landing {
            block: self.b.create_block(),
            held: self.held.clone(),
        });
        for (there, held) in landing.held.iter_mut().zip(&self.held) {
            *there &= held;
        }
        landing.block
    }

    /// The block that has the interpreter run this instruction.
    fn exit(&mut self) -> ir::Block {
        *self.exits.entry(self.pc).or_insert_with(|| {
            let block = self.b.create_block();
            self.b.set_cold_block(block);
            block
        })
    }

    fn exit_if(&mut self, bad: Value) {
        let (exit, on) = (self.exit(), self.b.create_block());
        self.b.ins().brif(bad, exit, &[], on, &[]);
        self.go_to(on);
    }

    /// Have the interpreter run this instruction, which so has none after it.
    fn leave(&mut self) -> bool {
        let exit = self.exit();
        self.b.ins().jump(exit, &[]);
        false
    }

    fn variable(&mut self, reg: Reg) -> Variable {
        *self.registers[usize::from(reg)].get_or_insert_with(|| self.b.declare_var(I64))
    }

    fn read(&mut self, reg: Reg) -> Value {
        let variable = self.variable(reg);
        if self.held[usize::from(reg)] {
            return self.b.use_var(variable);
        }
        let value = self.b.ins().load(I64, trusted(), self.frame, place(reg));
        if GC_CHECK {
            // A read of a retired register (#625): the interpreter's panics.
            let retired = TaggedValue::DEAD_SLOT.raw() as i64;
            let bad = self.b.ins().icmp_imm_s(IntCC::Equal, value, retired);
            self.exit_if(bad);
        }
        self.b.def_var(variable, value);
        self.held[usize::from(reg)] = true;
        value
    }

    fn write(&mut self, reg: Reg, value: Value) {
        self.b.ins().store(trusted(), value, self.frame, place(reg));
        let variable = self.variable(reg);
        self.b.def_var(variable, value);
        self.held[usize::from(reg)] = true;
    }

    /// Whether register `reg` is not `#f`.
    fn truth(&mut self, reg: Reg) -> Value {
        let value = self.read(reg);
        let no = TaggedValue::FALSE.raw() as i64;
        self.b.ins().icmp_imm_s(IntCC::NotEqual, value, no)
    }

    /// The word `offset` bytes into the object of `word`, whose tag is `tag`.
    fn field(&mut self, word: Value, tag: u64, offset: usize) -> Value {
        let at = if GC_CHECK {
            // Without its stamp.
            let bits = TaggedValue::ADDRESS_AND_TAG as i64;
            self.b.ins().band_imm_s(word, bits)
        } else {
            word
        };
        let offset = offset as i32 - tag as i32;
        self.b.ins().load(I64, trusted(), at, offset)
    }
}
