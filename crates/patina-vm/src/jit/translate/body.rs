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

use super::operations::{Arithmetic, Operand};
use super::*;
use crate::compiler::liveness::Liveness;
use crate::jit::marks;
use crate::types::Reg;
use crate::types::code_object::CodeBody;
use crate::types::frame_stack::{FRAME_HEADER_BYTES, WORD_BYTES};
use crate::types::instruction::Instruction;
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types::{F64, I16, I32};
use cranelift_frontend::Variable;
use patina_core::tagged_value::TaggedValue;
use patina_core::{GC_CHECK, Heap, LinkTable, Mutator, StampTable, compiled as heap};
use rustc_hash::FxHashMap;

/// All that the translator is given of a body. What it makes may be run while
/// the body's descriptor is alive, since it names the constants by address.
pub(in super::super) struct Body<'a> {
    pub(in super::super) code: &'a CodeBody,
    /// The constants, where the descriptor holds them.
    pub(in super::super) constants: &'a [TaggedValue],
    /// The table of the globals, linked.
    pub(in super::super) links: &'a LinkTable,
    /// The heap's two zeros that are flonums, and its stamps if it has any.
    pub(in super::super) zeros: [TaggedValue; 2],
    pub(in super::super) stamps: Option<StampTable>,
}

impl Compiler {
    /// The fragment that starts where `body` does. Its word is the closure that
    /// runs, and its frame is complete.
    ///
    /// The body has passed `check_operands`: its operands are there, and its
    /// jumps go forward.
    pub(in super::super) fn body(&mut self, body: &Body<'_>) -> Result<Fragment, Failure> {
        self.function(0, Self::signature(), |b, params| {
            let count = usize::from(body.code.num_regs);
            Translator {
                live: Liveness::where_reached(&body.code.instructions, body.code.num_regs),
                registers: vec![Known::default(); count],
                words: vec![None; count],
                numbers: vec![None; count],
                b,
                body,
                vm: params[0],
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

/// What a value is known to be, from what made it or from a test that it passed.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    #[default]
    Any,
    Fixnum,
    /// One whose number is held.
    Flonum,
    Pair,
    Vector,
}

/// What is known of a register at one place in the code.
#[derive(Clone, Copy, Default)]
pub(super) struct Known {
    /// The register's variable has its word. If not, only the frame has.
    word: bool,
    /// The variable of its number has that, if the word is a flonum. Finding it
    /// again from the word is most of what an operation on flonums costs.
    pub(super) number: bool,
    /// Not `Any` only where the word is held.
    pub(super) kind: Kind,
}

/// A pc that a jump behind the walk goes to.
struct Landing {
    block: ir::Block,
    /// What is known on every way there so far.
    registers: Vec<Known>,
}

pub(super) struct Translator<'a, 'f> {
    pub(super) b: &'a mut FunctionBuilder<'f>,
    pub(super) body: &'a Body<'a>,
    live: Liveness,
    /// The machine's words.
    pub(super) vm: Value,
    /// The frame's header.
    frame: Value,
    closure: Value,
    pub(super) registers: Vec<Known>,
    /// The variables of each register that has been read or written.
    words: Vec<Option<Variable>>,
    numbers: Vec<Option<Variable>>,
    landings: FxHashMap<usize, Landing>,
    /// The block that leaves for the interpreter at each pc that is left at.
    exits: FxHashMap<usize, ir::Block>,
    /// The instruction that is translated.
    pc: usize,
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
        let marks = marks::of_body(code);
        if marks != 0 {
            let at = i32::from(Mutator::REDEFINED_OFFSET);
            let set = self.b.ins().load(I32, trusted(), self.vm, at);
            let set = self.b.ins().band_imm_u(set, i64::from(marks));
            self.exit_if(set);
        }
        let reads_closure = |instruction: &Instruction| {
            matches!(
                instruction,
                Instruction::LoadClosure { .. } | Instruction::LoadSelf { .. }
            )
        };
        if code.instructions.iter().any(reads_closure) {
            // The interpreter has the error for a frame that runs no closure.
            let none = self.lacks(self.closure, heap::TAG, heap::CLOSURE);
            self.exit_if(none);
        }
        let mut goes_on = true;
        for (pc, instruction) in code.instructions.iter().enumerate() {
            if let Some(landing) = self.landings.remove(&pc) {
                if goes_on {
                    self.b.ins().jump(landing.block, &[]);
                    self.meet(&landing.registers);
                } else {
                    self.registers = landing.registers;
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
            LoadImmediate { dst, val } => self.constant(dst, val),
            LoadConst { dst, idx } => {
                let constant = &self.body.constants[idx as usize];
                if !constant.is_heap_pointer() {
                    self.constant(dst, *constant);
                    return true;
                }
                // Read where it is, not written into the code: a collector may
                // move its object one day.
                let at = self.int((&raw const *constant).addr() as i64);
                let value = self.b.ins().load(I64, trusted(), at, 0);
                self.write(dst, value, Kind::Any);
            }
            Move { dst, src } => {
                let value = self.read(src);
                let Known { number, kind, .. } = *self.known(src);
                if number {
                    let from = self.number_variable(src);
                    let to = self.number_variable(dst);
                    let number = self.b.use_var(from);
                    self.b.def_var(to, number);
                }
                self.write(dst, value, kind);
                self.known(dst).number = number;
            }
            LoadClosure { dst, slot } => {
                let nfree = self.body.code.num_free;
                let Some(at) = Heap::free_variable_offset(nfree.into(), slot.into()) else {
                    return self.leave();
                };
                let value = self.field(self.closure, heap::CLOSURE, at);
                self.write(dst, value, Kind::Any);
            }
            LoadSelf { dst } => self.write(dst, self.closure, Kind::Any),
            LoadGlobal { dst, link } => self.global(dst, link),
            Add { a, b, dst, .. } => {
                self.arithmetic(Arithmetic::Add, a, Operand::Register(b), dst);
            }
            Sub { a, b, dst, .. } => {
                self.arithmetic(Arithmetic::Sub, a, Operand::Register(b), dst);
            }
            Mul { a, b, dst, .. } => {
                self.arithmetic(Arithmetic::Mul, a, Operand::Register(b), dst);
            }
            AddImm { a, imm, dst, .. } => {
                self.arithmetic(Arithmetic::Add, a, Operand::Fixnum(imm), dst);
            }
            SubImm { a, imm, dst, .. } => {
                self.arithmetic(Arithmetic::Sub, a, Operand::Fixnum(imm), dst);
            }
            Cons { a, b, dst, .. } => return self.cons(a, b, dst),
            // The path of the one step.
            Car { src, dst, .. } => self.follow(src, 0b11, dst),
            Cdr { src, dst, .. } => self.follow(src, 0b10, dst),
            Cxr { path, src, dst, .. } => self.follow(src, path, dst),
            VectorRef { v, i, dst, .. } => self.vector_ref(v, i, dst),
            VectorSet { v, i, val, dst, .. } => self.vector_set(v, i, val, dst),
            Test {
                test, a, b, dst, ..
            } => {
                let holds = self.test(test, a, b);
                self.write_truth(dst, holds);
            }
            TestJumpUnless {
                test,
                a,
                b,
                dst,
                target,
                ..
            } => {
                let holds = self.test(test, a, b);
                // Past the `JumpUnless` that the interpreter keeps for itself.
                let next = self.pc + 2;
                if self.live.has(next, dst) || self.live.has(target, dst) {
                    self.write_truth(dst, holds);
                } else {
                    // Nothing reads it, here or in the interpreter.
                    *self.known(dst) = Known::default();
                }
                let (yes, no) = (self.landing(next), self.landing(target));
                self.b.ins().brif(holds, yes, &[], no, &[]);
                return false;
            }
            // The mark of its form is not set, or none of this would run.
            Jump { target } | JumpUnlessShadowed { target, .. } => {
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

    pub(super) fn int(&mut self, n: i64) -> Value {
        self.b.ins().iconst(I64, n)
    }

    /// Go on in `block`, to which every way is known.
    pub(super) fn go_to(&mut self, block: ir::Block) {
        self.b.switch_to_block(block);
        self.b.seal_block(block);
    }

    /// The block of the instruction at `target`, for a jump from here.
    fn landing(&mut self, target: usize) -> ir::Block {
        let landing = (self.landings.entry(target)).or_insert_with(|| Landing {
            block: self.b.create_block(),
            registers: self.registers.clone(),
        });
        for (there, &here) in landing.registers.iter_mut().zip(&self.registers) {
            there.meet(here);
        }
        landing.block
    }

    /// Know no more than is known on another way to here too.
    fn meet(&mut self, other: &[Known]) {
        for (known, &there) in self.registers.iter_mut().zip(other) {
            known.meet(there);
        }
    }

    pub(super) fn known(&mut self, reg: Reg) -> &mut Known {
        &mut self.registers[usize::from(reg)]
    }

    /// The block that has the interpreter run this instruction.
    pub(super) fn exit(&mut self) -> ir::Block {
        *self.exits.entry(self.pc).or_insert_with(|| {
            let block = self.b.create_block();
            self.b.set_cold_block(block);
            block
        })
    }

    pub(super) fn exit_if(&mut self, bad: Value) {
        let (exit, on) = (self.exit(), self.b.create_block());
        self.b.ins().brif(bad, exit, &[], on, &[]);
        self.go_to(on);
    }

    /// Have the interpreter run this instruction, which so has none after it.
    pub(super) fn leave(&mut self) -> bool {
        let exit = self.exit();
        self.b.ins().jump(exit, &[]);
        false
    }

    fn variable(&mut self, reg: Reg) -> Variable {
        *self.words[usize::from(reg)].get_or_insert_with(|| self.b.declare_var(I64))
    }

    pub(super) fn number_variable(&mut self, reg: Reg) -> Variable {
        *self.numbers[usize::from(reg)].get_or_insert_with(|| self.b.declare_var(F64))
    }

    pub(super) fn read(&mut self, reg: Reg) -> Value {
        let variable = self.variable(reg);
        if self.known(reg).word {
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
        self.known(reg).word = true;
        value
    }

    pub(super) fn write(&mut self, reg: Reg, value: Value, kind: Kind) {
        self.b.ins().store(trusted(), value, self.frame, place(reg));
        let variable = self.variable(reg);
        self.b.def_var(variable, value);
        *self.known(reg) = Known {
            word: true,
            number: false,
            kind,
        };
    }

    /// `reg ← value`, which is no object.
    pub(super) fn constant(&mut self, reg: Reg, value: TaggedValue) {
        let word = self.int(value.raw() as i64);
        let number = value.as_immediate_flonum();
        let kind = match number {
            Some(_) => Kind::Flonum,
            None if value.is_fixnum() => Kind::Fixnum,
            None => Kind::Any,
        };
        self.write(reg, word, kind);
        if let Some(number) = number {
            let number = self.b.ins().f64const(number);
            let variable = self.number_variable(reg);
            self.b.def_var(variable, number);
            self.known(reg).number = true;
        }
    }

    fn write_truth(&mut self, reg: Reg, holds: Value) {
        let [yes, no] = [true, false].map(|b| self.int(TaggedValue::boolean(b).raw() as i64));
        let value = self.b.ins().select(holds, yes, no);
        self.write(reg, value, Kind::Any);
    }

    /// Whether register `reg` is not `#f`.
    fn truth(&mut self, reg: Reg) -> Value {
        let value = self.read(reg);
        let no = TaggedValue::FALSE.raw() as i64;
        self.b.ins().icmp_imm_s(IntCC::NotEqual, value, no)
    }

    /// The word `offset` bytes into the object of `word`, whose tag is `tag`.
    pub(super) fn field(&mut self, word: Value, tag: u64, offset: usize) -> Value {
        let at = self.unstamped(word);
        let offset = offset as i32 - tag as i32;
        self.b.ins().load(I64, trusted(), at, offset)
    }

    /// The object `word`'s address and tag. In a check build that is its word
    /// without the stamp, and an object that has been freed leaves: its stamp is
    /// another's by then, which the interpreter's accessor panics at.
    pub(super) fn unstamped(&mut self, word: Value) -> Value {
        let Some(StampTable { data, bytes, bias }) = self.body.stamps else {
            return word;
        };
        let bits = heap::ADDRESS_AND_TAG as i64;
        let at = self.b.ins().band_imm_s(word, bits);
        let data = self.int(data as i64);
        let into = self.b.ins().isub(at, data);
        let inside = (self.b.ins()).icmp_imm_u(IntCC::UnsignedLessThan, into, bytes as i64);
        // An object outside the data has none: the first one's is read for it.
        let checked = self.b.ins().select(inside, at, data);
        let granule = self.b.ins().ushr_imm_u(checked, 4);
        let entry = self.b.ins().ishl_imm_u(granule, 1);
        let bias = self.int(bias as i64);
        let entry = self.b.ins().iadd(entry, bias);
        let less_one = self.b.ins().load(I16, trusted(), entry, 0);
        let less_one = self.b.ins().uextend(I64, less_one);
        let stamp = self.b.ins().iadd_imm_s(less_one, 1);
        let given = (self.b.ins()).ushr_imm_u(word, i64::from(heap::STAMP_SHIFT));
        let other = self.b.ins().icmp(IntCC::NotEqual, stamp, given);
        let stale = self.b.ins().band(inside, other);
        self.exit_if(stale);
        at
    }
}

impl Known {
    /// Know no more than `other` does too.
    fn meet(&mut self, other: Known) {
        self.word &= other.word;
        self.number &= other.number;
        if self.kind != other.kind {
            self.kind = Kind::Any;
        }
    }
}
