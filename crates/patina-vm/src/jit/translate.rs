//! Bytecode to Cranelift's form, one instruction at a time, by the rules of
//! `PRD/JIT_PRD.md` §5: a body is cut after each call that is not a tail call,
//! and each piece, a *fragment*, is a function of its own in the `Tail`
//! convention, `(vm, fp, word) -> (exit, fp)`. `fp` is a frame's header, and
//! `word` the closure where a call enters a body at its start, or the value
//! where a return enters a later fragment, whose own frame is then below `fp`.
//!
//! Every result is stored in its register's place in the frame at once, and
//! later reads use the machine register that still holds it. Every test an
//! instruction needs comes before anything it changes, so a test that fails
//! *exits*: the interpreter runs the same instruction again, from the frame.

use super::helpers::{self, NO_VALUE};
use crate::compiler::liveness::Liveness;
use crate::types::Reg;
use crate::types::code_object::{Arity, CodeBody};
use crate::types::frame_stack::FRAME_HEADER_BYTES;
use crate::types::instruction::{Instruction, PrimitiveEntry, TestOp, literal_operand};
use cranelift_codegen::binemit::Reloc;
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::types::{F64, I8, I32, I64};
use cranelift_codegen::ir::{
    self, AbiParam, InstBuilder, MemFlagsData, Signature, UserFuncName, Value,
};
use cranelift_codegen::isa::{CallConv, OwnedTargetIsa};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_codegen::{Context, FinalizedRelocTarget};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use patina_core::tagged_value::TaggedValue;
use patina_core::{CODE_ENTRY, CODE_SHAPE, GC_CHECK, LinkTable, Mutator, MutatorOffsets};
use rustc_hash::FxHashMap;

// A frame's words, from its header's start (`types/frame_stack.rs`).
const HEADER: i32 = FRAME_HEADER_BYTES as i32;
pub(super) const RET: i32 = 0;
pub(super) const LINK: i32 = 8;
const CODE: i32 = 16;
pub(super) const META: i32 = 24;
const CLOSURE: i32 = 32;

// The kinds' tags in a word's low bits (`TaggedValue`), which the module's
// test holds to core's.
pub(super) const PAIR: i64 = 0b0100;
pub(super) const PROCEDURE: i64 = 0b0101;
pub(super) const VECTOR: i64 = 0b0110;
pub(super) const SYMBOL: i64 = 0b1101;
pub(super) const HEADERED: i64 = 0b1111;
pub(super) const UNBOUND: i64 = 0x39;
/// A flonum's word is its bits less this, turned left by four.
const FLONUM_BIAS: i64 = 1 << 60;
/// The bits of a heap word that are its address and its tag, in a check build.
const ADDRESS: i64 = (1 << 48) - 1;

const VM: MutatorOffsets = Mutator::JIT_OFFSETS;

/// Why compiled code came back, over the pc to go on at.
pub(super) const GO_ON: i64 = 1 << 32;
pub(super) const RAISE: i64 = 2 << 32;
pub(super) const UNCOMPILED: i64 = 3 << 32;

/// The bit of `Mutator`'s `redefined` word for the primitive at `index`.
pub(crate) fn primitive_bit(index: usize) -> u64 {
    1 << (index % 60)
}

/// And for a control form whose bit is `bit`.
pub(crate) fn control_bit(bit: u8) -> u64 {
    u64::from(bit) << 60
}

/// A shape's argument count for code that no compiled call enters.
pub(super) const UNMATCHED: u64 = u32::MAX as u64;

/// What a compiled caller of `code` checks and needs ([`CODE_SHAPE`]).
pub(super) fn shape(code: &CodeBody) -> u64 {
    let count = match code.arity {
        Arity::Fixed(n) => u64::from(n),
        Arity::Variadic(_) => UNMATCHED,
    };
    count | (frame_bytes(code) as u64) << 32
}

fn frame_bytes(code: &CodeBody) -> i32 {
    HEADER + 8 * i32::from(code.num_regs)
}

fn slot(reg: Reg) -> i32 {
    HEADER + 8 * i32::from(reg)
}

/// A body to compile, and the addresses its code may hold.
pub(super) struct Input<'a> {
    pub(super) code: &'a CodeBody,
    pub(super) desc: TaggedValue,
    pub(super) constants: &'a [TaggedValue],
    pub(super) links: &'a LinkTable,
    /// The values of globals as they stand, for guesses that code tests.
    pub(super) global: &'a dyn Fn(patina_core::LinkIdx) -> Option<TaggedValue>,
    /// The closure that runs as it is compiled.
    pub(super) closure: TaggedValue,
    /// The heap's words for `0.0` and `-0.0`.
    pub(super) zeros: [i64; 2],
    /// What the registers past the arguments start as, if anything.
    pub(super) fill: Option<TaggedValue>,
    pub(super) form: Form,
    /// Whether a result is stored at the next call or exit, if it is still to
    /// be read there, and not at once.
    pub(super) late: bool,
    /// [`Compiler::slow_call`]'s address.
    pub(super) slow_call: u64,
}

/// What to make of a body, for the measurements.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Form {
    Whole,
    /// Code that exits where a call enters it.
    ExitAtOnce,
    /// And code that exits where a return does.
    ExitAtReturn,
}

pub(super) struct Fragment {
    pub(super) start: usize,
    pub(super) bytes: Vec<u8>,
    pub(super) align: usize,
    /// Where an address of a fragment goes, and the pc that one starts at.
    pub(super) relocs: Vec<(usize, usize)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Any,
    Fixnum,
    /// A flonum whose word is its number.
    Flonum,
    /// Any flonum: a zero has a box. Its number is held.
    Number,
    Pair,
    Procedure,
    Vector,
}

/// What is known of each register: whether a variable holds its word, and one
/// its number, which is right where the word is a flonum's own or the kind says
/// so; and its kind.
#[derive(Clone)]
struct State {
    word: Vec<bool>,
    number: Vec<bool>,
    kind: Vec<Kind>,
    /// Held, and not in the frame yet ([`Input::late`]).
    late: Vec<bool>,
}

impl State {
    fn new(regs: usize) -> State {
        State {
            word: vec![false; regs],
            number: vec![false; regs],
            kind: vec![Kind::Any; regs],
            late: vec![false; regs],
        }
    }

    fn meet(&mut self, other: &State) {
        for i in 0..self.word.len() {
            debug_assert!(!self.late[i] && !other.late[i]);
            self.word[i] &= other.word[i];
            self.number[i] &= other.number[i];
            self.kind[i] = match (self.kind[i], other.kind[i]) {
                (a, b) if a == b => a,
                (Kind::Flonum | Kind::Number, Kind::Flonum | Kind::Number) => Kind::Number,
                _ => Kind::Any,
            };
            if self.kind[i] == Kind::Number && !self.number[i] {
                self.kind[i] = Kind::Any;
            }
        }
    }
}

pub(super) struct Compiler {
    isa: OwnedTargetIsa,
    context: Context,
    builder: FunctionBuilderContext,
    started: std::time::Instant,
    /// The time spent on Cranelift's form, and in Cranelift.
    pub(super) built: std::time::Duration,
    pub(super) compiled: std::time::Duration,
}

/// The targets of an instruction that goes on in its own fragment.
fn successors(instruction: &Instruction, pc: usize, mut f: impl FnMut(usize)) {
    use Instruction::*;
    match *instruction {
        Jump { target } => f(target),
        JumpIf { target, .. } | JumpUnless { target, .. } | JumpUnlessShadowed { target, .. } => {
            f(pc + 1);
            f(target);
        }
        // Its slow path runs in the interpreter.
        TestJumpUnless { target, .. } => {
            f(pc + 2);
            f(target);
        }
        Return { .. } | Call { .. } | TailCall { .. } | Apply { .. } | TailApply { .. } => {}
        _ if exits(instruction) => {}
        _ => f(pc + 1),
    }
}

/// Whether the interpreter alone runs `instruction`.
fn exits(instruction: &Instruction) -> bool {
    use Instruction::*;
    match instruction {
        // One that takes no context, but not one with many arguments.
        CallPrimitive { entry, args, .. } | CallPrimitiveDirect { entry, args, .. } => {
            matches!(entry, PrimitiveEntry(None)) && args.len() <= helpers::MAX_ARGS
        }
        LoadConst { .. }
        | LoadImmediate { .. }
        | Move { .. }
        | LoadClosure { .. }
        | LoadSelf { .. }
        | LoadGlobal { .. }
        | AllocCell { .. }
        | ReadCell { .. }
        | WriteCell { .. }
        | MakeClosure { .. }
        | Jump { .. }
        | JumpIf { .. }
        | JumpUnless { .. }
        | JumpUnlessShadowed { .. }
        | Call { .. }
        | TailCall { .. }
        | Apply { .. }
        | TailApply { .. }
        | StoreGlobal { .. }
        | Return { .. }
        | Add { .. }
        | Sub { .. }
        | Mul { .. }
        | Cons { .. }
        | Car { .. }
        | Cdr { .. }
        | Cxr { .. }
        | Test { .. }
        | TestJumpUnless { .. }
        | AddImm { .. }
        | SubImm { .. }
        | VectorRef { .. }
        | VectorSet { .. }
        | Nop => false,
        _ => true,
    }
}

/// The primitive an instruction has in line, which the program may rebind.
fn in_line(instruction: &Instruction) -> Option<usize> {
    use Instruction::*;
    match *instruction {
        Add { func_id, .. }
        | Sub { func_id, .. }
        | Mul { func_id, .. }
        | Cons { func_id, .. }
        | Car { func_id, .. }
        | Cdr { func_id, .. }
        | Cxr { func_id, .. }
        | Test { func_id, .. }
        | TestJumpUnless { func_id, .. }
        | AddImm { func_id, .. }
        | SubImm { func_id, .. }
        | VectorRef { func_id, .. }
        | VectorSet { func_id, .. } => Some(func_id.0 as usize),
        _ => None,
    }
}

/// The instructions a fragment that starts at `start` may run.
fn reachable(code: &[Instruction], start: usize) -> Vec<bool> {
    let mut here = vec![false; code.len()];
    let mut next = vec![start];
    while let Some(pc) = next.pop() {
        if !std::mem::replace(&mut here[pc], true) {
            successors(&code[pc], pc, |to| next.push(to));
        }
    }
    here
}

/// Where the fragments of a body start: at 0, and after each call that one of
/// them makes.
pub(super) fn starts(code: &[Instruction]) -> Vec<(usize, Vec<bool>)> {
    let mut out = vec![(0, reachable(code, 0))];
    let mut seen = vec![false; code.len()];
    let mut i = 0;
    while i < out.len() {
        let calls: Vec<usize> = (0..code.len())
            .filter(|&pc| {
                let calls = matches!(
                    code[pc],
                    Instruction::Call { .. } | Instruction::Apply { .. }
                );
                out[i].1[pc] && calls
            })
            .collect();
        for pc in calls {
            if !std::mem::replace(&mut seen[pc], true) {
                out.push((pc + 1, reachable(code, pc + 1)));
            }
        }
        i += 1;
    }
    out
}

/// The registers whose numbers a float instruction may read, through moves and
/// round a loop: only theirs are worth holding.
fn numeric(code: &[Instruction], here: &[bool], regs: usize, looped: bool) -> Vec<bool> {
    use Instruction::*;
    use TestOp::*;
    let mut used = vec![false; regs];
    loop {
        let before = used.clone();
        for (_, instruction) in code.iter().enumerate().filter(|&(pc, _)| here[pc]) {
            match instruction {
                &Add { a, b, .. } | &Sub { a, b, .. } | &Mul { a, b, .. } => {
                    used[a as usize] = true;
                    used[b as usize] = true;
                }
                &AddImm { a, .. } | &SubImm { a, .. } => used[a as usize] = true,
                &Test { test, a, b, .. } | &TestJumpUnless { test, a, b, .. } => match test {
                    Not | NullP | PairP | VectorP | SymbolP | Eq => {}
                    Lt | Gt | Le | Ge | NumEq => {
                        used[a as usize] = true;
                        used[b as usize] = true;
                    }
                    _ => used[a as usize] = true,
                },
                &Move { dst, src } if used[dst as usize] => used[src as usize] = true,
                TailCall { args, .. } if looped => {
                    for (i, &arg) in args.iter().enumerate() {
                        if used[i] {
                            used[arg as usize] = true;
                        }
                    }
                }
                _ => {}
            }
        }
        if used == before {
            return used;
        }
    }
}

/// Whether the tail call at `pc` looks to be of the closure that runs, by the
/// instruction that last wrote its operator: a guess, which the code tests.
fn looks_like_self(input: &Input<'_>, pc: usize) -> bool {
    let code = &input.code.instructions;
    let Instruction::TailCall { func, args } = &code[pc] else {
        return false;
    };
    if input.code.arity != Arity::Fixed(args.len() as _) {
        return false;
    }
    let mut func = *func;
    for instruction in code[..pc].iter().rev() {
        if crate::compiler::liveness::destination(instruction) == Some(func) {
            match *instruction {
                Instruction::LoadSelf { .. } => return true,
                Instruction::LoadGlobal { link, .. } => {
                    return (input.global)(link) == Some(input.closure);
                }
                // A loop's own name, in a cell or not.
                Instruction::ReadCell { cell, .. } => func = cell,
                Instruction::Move { src, .. } => func = src,
                Instruction::LoadClosure { .. } => return true,
                _ => return false,
            }
        }
    }
    false
}

fn trusted() -> MemFlagsData {
    MemFlagsData::trusted()
}

struct Translator<'a, 'b> {
    b: FunctionBuilder<'a>,
    input: &'b Input<'b>,
    live: &'b Liveness,
    vm: Value,
    /// The pointer the fragment was given, and how far its own frame is from
    /// it: 0, or a frame back where a return enters it.
    base: Value,
    delta: i32,
    /// The closure, where the fragment was given it.
    closure: Option<Value>,
    words: FxHashMap<Reg, Variable>,
    numbers: FxHashMap<Reg, Variable>,
    state: State,
    /// Truth values of booleans just written, good in this block.
    truths: FxHashMap<Reg, Value>,
    exits: FxHashMap<(i64, Vec<Reg>), ir::Block>,
    pc: usize,
    tail: ir::SigRef,
    shared: ir::SigRef,
    host: CallConv,
    names: FxHashMap<usize, ir::FuncRef>,
    /// The loop a self tail call goes round, and the arguments whose numbers it
    /// carries.
    header: Option<ir::Block>,
    carried: Vec<Reg>,
    numeric: Vec<bool>,
}

type Op = fn(&mut Translator<'_, '_>, Value, Value) -> Value;

impl Translator<'_, '_> {
    fn int(&mut self, n: i64) -> Value {
        self.b.ins().iconst(I64, n)
    }
    fn load(&mut self, at: Value, offset: i32) -> Value {
        self.b.ins().load(I64, trusted(), at, offset)
    }
    fn store(&mut self, value: Value, at: Value, offset: i32) {
        self.b.ins().store(trusted(), value, at, offset);
    }
    fn load_vm(&mut self, offset: i32) -> Value {
        self.load(self.vm, offset)
    }
    /// The poll word, once a check build has counted the poll, as the
    /// interpreter's entries do (`Carrier::count_poll`).
    fn poll_word(&mut self) -> Value {
        if GC_CHECK {
            let (due, on) = (self.b.create_block(), self.b.create_block());
            let ticks = self.b.ins().load(I32, trusted(), self.vm, VM.ticks);
            let counted = self.b.create_block();
            self.b.ins().brif(ticks, counted, &[], on, &[]);
            self.go_to(counted);
            let left = self.b.ins().iadd_imm_s(ticks, -1);
            self.b.ins().store(trusted(), left, self.vm, VM.ticks);
            self.b.ins().brif(left, on, &[], due, &[]);
            self.go_to(due);
            self.helper(helpers::poll_is_due as *const () as usize, &[]);
            self.b.ins().jump(on, &[]);
            self.go_to(on);
        }
        self.load_vm(VM.limit)
    }
    fn load_frame(&mut self, offset: i32) -> Value {
        self.load(self.base, offset + self.delta)
    }
    fn store_frame(&mut self, value: Value, offset: i32) {
        self.store(value, self.base, offset + self.delta);
    }
    /// The address `offset` bytes into the frame, for handing on.
    fn frame(&mut self, offset: i32) -> Value {
        match offset + self.delta {
            0 => self.base,
            n => self.b.ins().iadd_imm_s(self.base, i64::from(n)),
        }
    }
    /// A heap word without its stamp, which a check build's have, and which
    /// says whether the object it names is still there.
    fn unstamped(&mut self, word: Value) -> Value {
        if GC_CHECK {
            self.helper(helpers::check_word as *const () as usize, &[word]);
            self.b.ins().band_imm_s(word, ADDRESS)
        } else {
            word
        }
    }
    /// The word `offset` bytes into the object `word` names, whose tag is `tag`.
    fn field(&mut self, word: Value, tag: i64, offset: i32) -> Value {
        let at = self.unstamped(word);
        self.load(at, offset - tag as i32)
    }

    fn exit_to(&mut self, exit: i64) -> ir::Block {
        let late = self.late(self.pc);
        let key = (exit, late);
        if let Some(&block) = self.exits.get(&key) {
            return block;
        }
        let block = self.b.create_block();
        self.b.set_cold_block(block);
        self.exits.insert(key, block);
        block
    }
    /// The registers to store before what reads the frame at `pc`.
    fn late(&self, pc: usize) -> Vec<Reg> {
        if !self.input.late {
            return Vec::new();
        }
        let live = self.live.rows().nth(pc).expect("the map of every pc");
        (0..self.state.late.len() as Reg)
            .filter(|&reg| self.state.late[usize::from(reg)])
            .filter(|&reg| live[usize::from(reg) / 64] >> (reg % 64) & 1 == 1)
            .collect()
    }
    fn settle(&mut self, regs: &[Reg]) {
        for &reg in regs {
            let value = self.read(reg);
            self.store_frame(value, slot(reg));
            self.state.late[usize::from(reg)] = false;
        }
    }
    fn exit(&mut self) -> ir::Block {
        self.exit_to(GO_ON | self.pc as i64)
    }
    fn go_to(&mut self, block: ir::Block) {
        self.b.switch_to_block(block);
        self.b.seal_block(block);
    }
    /// Exit if `bad`.
    fn guard(&mut self, bad: Value) {
        let exit = self.exit();
        let on = self.b.create_block();
        self.b.ins().brif(bad, exit, &[], on, &[]);
        self.go_to(on);
    }

    fn word(&mut self, reg: Reg) -> Variable {
        let b = &mut self.b;
        *self.words.entry(reg).or_insert_with(|| b.declare_var(I64))
    }
    fn number_of(&mut self, reg: Reg) -> Variable {
        let b = &mut self.b;
        *self
            .numbers
            .entry(reg)
            .or_insert_with(|| b.declare_var(F64))
    }
    fn read(&mut self, reg: Reg) -> Value {
        let variable = self.word(reg);
        if self.state.word[reg as usize] {
            return self.b.use_var(variable);
        }
        let value = self.load_frame(slot(reg));
        self.b.def_var(variable, value);
        self.state.word[reg as usize] = true;
        value
    }
    /// A register's new value: in the frame, and held.
    fn write(&mut self, reg: Reg, value: Value, kind: Kind) {
        self.hold(reg, value, kind);
        match self.input.late {
            true => self.state.late[usize::from(reg)] = true,
            false => self.store_frame(value, slot(reg)),
        }
    }
    fn hold(&mut self, reg: Reg, value: Value, kind: Kind) {
        let variable = self.word(reg);
        self.b.def_var(variable, value);
        let i = reg as usize;
        self.state.word[i] = true;
        self.state.number[i] = false;
        self.state.kind[i] = kind;
        self.truths.remove(&reg);
    }
    fn hold_number(&mut self, reg: Reg, number: Value) {
        let variable = self.number_of(reg);
        self.b.def_var(variable, number);
        self.state.number[reg as usize] = true;
    }
    fn held_number(&mut self, reg: Reg) -> Option<Value> {
        self.state.number[reg as usize].then(|| {
            let variable = self.number_of(reg);
            self.b.use_var(variable)
        })
    }
    fn kind(&self, reg: Reg) -> Kind {
        self.state.kind[reg as usize]
    }
    fn tag_is_not(&mut self, word: Value, mask: i64, tag: i64) -> Value {
        let bits = self.b.ins().band_imm_s(word, mask);
        self.b.ins().icmp_imm_s(IntCC::NotEqual, bits, tag)
    }
    /// Register `reg`, tested to be of `kind`.
    fn need(&mut self, reg: Reg, kind: Kind) -> Value {
        let word = self.read(reg);
        if self.kind(reg) != kind {
            let bad = match kind {
                Kind::Fixnum => self.tag_is_not(word, 7, 0),
                Kind::Pair => self.tag_is_not(word, 15, PAIR),
                Kind::Procedure => self.tag_is_not(word, 15, PROCEDURE),
                Kind::Vector => self.tag_is_not(word, 15, VECTOR),
                _ => unreachable!("{kind:?} has a test of its own"),
            };
            self.guard(bad);
            self.state.kind[reg as usize] = kind;
        }
        word
    }
    fn need_fixnums(&mut self, a: Reg, b: Reg) -> (Value, Value) {
        let (x, y) = (self.read(a), self.read(b));
        if self.kind(a) == Kind::Fixnum || self.kind(b) == Kind::Fixnum {
            self.need(a, Kind::Fixnum);
            self.need(b, Kind::Fixnum);
        } else {
            let both = if a == b { x } else { self.b.ins().bor(x, y) };
            let bad = self.tag_is_not(both, 7, 0);
            self.guard(bad);
            self.state.kind[a as usize] = Kind::Fixnum;
            self.state.kind[b as usize] = Kind::Fixnum;
        }
        (x, y)
    }
    fn write_truth(&mut self, reg: Reg, truth: Value, dead: bool) {
        if dead {
            self.state.word[reg as usize] = false;
            self.state.late[reg as usize] = false;
            self.state.number[reg as usize] = false;
            self.state.kind[reg as usize] = Kind::Any;
        } else {
            let wide = self.b.ins().uextend(I64, truth);
            let bits = self.b.ins().ishl_imm_u(wide, 3);
            let word = self.b.ins().bor_imm_u(bits, 1);
            self.write(reg, word, Kind::Any);
        }
        self.truths.insert(reg, truth);
    }
    /// Whether `reg` is not `#f`.
    fn truth(&mut self, reg: Reg) -> Value {
        if let Some(&truth) = self.truths.get(&reg) {
            return truth;
        }
        let word = self.read(reg);
        self.b
            .ins()
            .icmp_imm_s(IntCC::NotEqual, word, TaggedValue::FALSE.raw() as i64)
    }

    // ── Flonums ─────────────────────────────────────────────────────────

    /// The number of a flonum's own word; of any other word, a useless one.
    fn decode(&mut self, word: Value) -> Value {
        let turned = self.b.ins().rotr_imm_u(word, 4);
        let bias = self.int(FLONUM_BIAS);
        let bits = self.b.ins().iadd(turned, bias);
        self.b.ins().bitcast(F64, MemFlagsData::new(), bits)
    }
    /// The number in register `reg`, tested to be a flonum.
    fn number(&mut self, reg: Reg) -> Value {
        let word = self.read(reg);
        match self.kind(reg) {
            Kind::Number => return self.held_number(reg).expect("a number that is held"),
            Kind::Flonum => {
                if let Some(number) = self.held_number(reg) {
                    return number;
                }
                let number = self.decode(word);
                self.hold_number(reg, number);
                return number;
            }
            _ => {}
        }
        let out = self.b.declare_var(F64);
        let (own, zero, zero_too, on) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.set_cold_block(zero);
        self.b.set_cold_block(zero_too);
        let boxed = self.tag_is_not(word, 6, 2);
        self.b.ins().brif(boxed, zero, &[], own, &[]);
        self.go_to(own);
        let number = match self.held_number(reg) {
            Some(number) => number,
            None => self.decode(word),
        };
        self.b.def_var(out, number);
        self.b.ins().jump(on, &[]);
        // A zero, which has a box.
        self.go_to(zero);
        let [plus, minus] = self.input.zeros;
        let is_plus = self.b.ins().icmp_imm_s(IntCC::Equal, word, plus);
        let is_minus = self.b.ins().icmp_imm_s(IntCC::Equal, word, minus);
        let either = self.b.ins().bor(is_plus, is_minus);
        let exit = self.exit();
        self.b.ins().brif(either, zero_too, &[], exit, &[]);
        self.go_to(zero_too);
        let (p, m) = (self.b.ins().f64const(0.0), self.b.ins().f64const(-0.0));
        let number = self.b.ins().select(is_minus, m, p);
        self.b.def_var(out, number);
        self.b.ins().jump(on, &[]);
        self.go_to(on);
        let number = self.b.use_var(out);
        self.state.kind[reg as usize] = Kind::Number;
        self.hold_number(reg, number);
        number
    }
    /// The word of a float result. One that has no word of its own exits, a
    /// zero apart.
    fn flonum(&mut self, number: Value) -> Value {
        let out = self.b.declare_var(I64);
        let bits = self.b.ins().bitcast(I64, MemFlagsData::new(), number);
        let bias = self.int(FLONUM_BIAS);
        let less = self.b.ins().isub(bits, bias);
        let word = self.b.ins().rotl_imm_u(less, 4);
        self.b.def_var(out, word);
        let bad = self.tag_is_not(word, 6, 2);
        let (cold, zero, on) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.set_cold_block(cold);
        self.b.set_cold_block(zero);
        self.b.ins().brif(bad, cold, &[], on, &[]);
        self.go_to(cold);
        let magnitude = self.b.ins().ishl_imm_u(bits, 1);
        let exit = self.exit();
        self.b.ins().brif(magnitude, exit, &[], zero, &[]);
        self.go_to(zero);
        let [plus, minus] = self.input.zeros;
        let (p, m) = (self.int(plus), self.int(minus));
        let word = self.b.ins().select(bits, m, p);
        self.b.def_var(out, word);
        self.b.ins().jump(on, &[]);
        self.go_to(on);
        self.b.use_var(out)
    }

    /// An operation of two fixnums or two flonums: `fixnums` of the words or
    /// `flonums` of the numbers, each of which answers a word, a number or a
    /// truth value. Stored in `dst`, or answered where there is none. `b` may be
    /// a literal, which a flonum takes too.
    fn arithmetic(
        &mut self,
        a: Reg,
        b: Operand,
        dst: Option<Reg>,
        fixnums: Op,
        flonums: Op,
    ) -> Option<Value> {
        let (ka, kb) = (self.kind(a), b.kind(self));
        let is_float = |kind| matches!(kind, Kind::Flonum | Kind::Number);
        let literal = matches!(b, Operand::Literal(_));
        if ka == Kind::Fixnum || (!literal && kb == Kind::Fixnum) {
            let (x, y) = self.fixnums(a, b);
            let result = fixnums(self, x, y);
            return match dst {
                Some(dst) => {
                    self.write(dst, result, Kind::Fixnum);
                    None
                }
                None => Some(result),
            };
        }
        if is_float(ka) || (!literal && is_float(kb)) {
            let (x, y) = (self.number(a), b.number(self));
            let result = flonums(self, x, y);
            return match dst {
                Some(dst) => {
                    let word = self.flonum(result);
                    self.write(dst, word, Kind::Any);
                    if self.numeric[dst as usize] {
                        self.hold_number(dst, result);
                        self.state.kind[dst as usize] = Kind::Number;
                    }
                    None
                }
                None => Some(result),
            };
        }
        let x = self.read(a);
        let y = b.word(self);
        let both = match b {
            Operand::Reg(b) if b != a => self.b.ins().bor(x, y),
            _ => x,
        };
        let bad = self.tag_is_not(both, 7, 0);
        let (fixnum, flonum, join) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.ins().brif(bad, flonum, &[], fixnum, &[]);
        let before = self.state.clone();
        let carries = dst.is_some_and(|dst| self.numeric[dst as usize]);
        let out = self.b.declare_var(if dst.is_some() { I64 } else { I8 });
        let number = carries.then(|| self.b.declare_var(F64));
        self.go_to(fixnum);
        let result = fixnums(self, x, y);
        self.b.def_var(out, result);
        if let Some(number) = number {
            let none = self.b.ins().f64const(0.0);
            self.b.def_var(number, none);
        }
        self.b.ins().jump(join, &[]);
        let mut after = std::mem::replace(&mut self.state, before);
        self.go_to(flonum);
        let (p, q) = (self.number(a), b.number(self));
        let result = flonums(self, p, q);
        let word = if dst.is_some() {
            self.flonum(result)
        } else {
            result
        };
        self.b.def_var(out, word);
        if let Some(number) = number {
            self.b.def_var(number, result);
        }
        self.b.ins().jump(join, &[]);
        after.meet(&self.state);
        self.state = after;
        self.go_to(join);
        let result = self.b.use_var(out);
        let Some(dst) = dst else {
            return Some(result);
        };
        self.write(dst, result, Kind::Any);
        if let Some(number) = number {
            let number = self.b.use_var(number);
            self.hold_number(dst, number);
        }
        None
    }
    fn fixnums(&mut self, a: Reg, b: Operand) -> (Value, Value) {
        match b {
            Operand::Reg(b) => self.need_fixnums(a, b),
            Operand::Literal(word) => (self.need(a, Kind::Fixnum), self.int(word)),
        }
    }
    fn compare(&mut self, a: Reg, b: Operand, fix: IntCC, float: FloatCC) -> Value {
        // The operations are functions, so each comparison is one of its own.
        macro_rules! by {
            ($fix:path, $float:path) => {
                (
                    |t: &mut Translator<'_, '_>, x, y| t.b.ins().icmp($fix, x, y),
                    |t: &mut Translator<'_, '_>, x, y| t.b.ins().fcmp($float, x, y),
                )
            };
        }
        let (fixnums, flonums): (Op, Op) = match (fix, float) {
            (IntCC::SignedLessThan, _) => by!(IntCC::SignedLessThan, FloatCC::LessThan),
            (IntCC::SignedGreaterThan, _) => by!(IntCC::SignedGreaterThan, FloatCC::GreaterThan),
            (IntCC::SignedLessThanOrEqual, _) => {
                by!(IntCC::SignedLessThanOrEqual, FloatCC::LessThanOrEqual)
            }
            (IntCC::SignedGreaterThanOrEqual, _) => {
                by!(IntCC::SignedGreaterThanOrEqual, FloatCC::GreaterThanOrEqual)
            }
            _ => by!(IntCC::Equal, FloatCC::Equal),
        };
        self.arithmetic(a, b, None, fixnums, flonums)
            .expect("a comparison answers")
    }
    fn test(&mut self, test: TestOp, a: Reg, b: Reg) -> Value {
        use IntCC::*;
        let reg = Operand::Reg(b);
        let literal = Operand::Literal(literal_operand(b).raw() as i64);
        let (operand, fix, float) = match test {
            TestOp::Not => {
                let truth = self.truth(a);
                return self.b.ins().icmp_imm_s(Equal, truth, 0);
            }
            TestOp::NullP => {
                let word = self.read(a);
                return (self.b.ins()).icmp_imm_s(Equal, word, TaggedValue::NULL.raw() as i64);
            }
            TestOp::PairP | TestOp::VectorP | TestOp::SymbolP => {
                let word = self.read(a);
                let tag = match test {
                    TestOp::PairP => PAIR,
                    TestOp::VectorP => VECTOR,
                    _ => SYMBOL,
                };
                let bits = self.b.ins().band_imm_s(word, 15);
                return self.b.ins().icmp_imm_s(Equal, bits, tag);
            }
            TestOp::Eq => {
                let (x, y) = (self.read(a), self.read(b));
                return self.b.ins().icmp(Equal, x, y);
            }
            TestOp::ZeroP => (Operand::Literal(0), Equal, FloatCC::Equal),
            TestOp::Lt => (reg, SignedLessThan, FloatCC::LessThan),
            TestOp::Gt => (reg, SignedGreaterThan, FloatCC::GreaterThan),
            TestOp::Le => (reg, SignedLessThanOrEqual, FloatCC::LessThanOrEqual),
            TestOp::Ge => (reg, SignedGreaterThanOrEqual, FloatCC::GreaterThanOrEqual),
            TestOp::NumEq => (reg, Equal, FloatCC::Equal),
            TestOp::LtLiteral => (literal, SignedLessThan, FloatCC::LessThan),
            TestOp::GtLiteral => (literal, SignedGreaterThan, FloatCC::GreaterThan),
            TestOp::LeLiteral => (literal, SignedLessThanOrEqual, FloatCC::LessThanOrEqual),
            TestOp::GeLiteral => (
                literal,
                SignedGreaterThanOrEqual,
                FloatCC::GreaterThanOrEqual,
            ),
            TestOp::NumEqLiteral => (literal, Equal, FloatCC::Equal),
        };
        self.compare(a, operand, fix, float)
    }
    /// The result of an operation that says whether it overflowed.
    fn checked(&mut self, (result, overflowed): (Value, Value)) -> Value {
        self.guard(overflowed);
        result
    }

    // ── Calls ───────────────────────────────────────────────────────────

    /// Test a call of `func` with `args`, whose frame starts `new` bytes into
    /// this one, and write them there: that it is a procedure that takes as
    /// many, and that the stack has room for its frame, which is the poll too.
    /// Anything else goes on in `slow`. Answers the callee's address, and it.
    fn callee(&mut self, func: Reg, args: &[Reg], new: i32, slow: ir::Block) -> (Value, Value) {
        let closure = self.read(func);
        let values: Vec<Value> = args.iter().map(|&arg| self.read(arg)).collect();
        if self.kind(func) != Kind::Procedure {
            let other = self.tag_is_not(closure, 15, PROCEDURE);
            self.unless(other, slow);
        }
        let desc = self.field(closure, PROCEDURE, 0);
        let desc = self.unstamped(desc);
        let at = |offset: usize| offset as i32 - HEADERED as i32;
        let shape = self.load(desc, at(CODE_SHAPE));
        let takes = self.b.ins().ireduce(I32, shape);
        let count = args.len() as i64;
        let other = self.b.ins().icmp_imm_u(IntCC::NotEqual, takes, count);
        self.unless(other, slow);
        let bytes = self.b.ins().ushr_imm_u(shape, 32);
        let end = self.b.ins().iadd(self.base, bytes);
        let end = match new + self.delta {
            0 => end,
            n => self.b.ins().iadd_imm_s(end, i64::from(n)),
        };
        let limit = self.poll_word();
        let bad = (self.b.ins()).icmp(IntCC::UnsignedGreaterThanOrEqual, end, limit);
        self.unless(bad, slow);
        let entry = self.load(desc, at(CODE_ENTRY));
        for (i, value) in values.into_iter().enumerate() {
            // A tail call's argument that is where it goes already.
            if new != 0 || args[i] != i as Reg || self.state.late[i] {
                self.store_frame(value, new + slot(i as Reg));
            }
        }
        (entry, closure)
    }
    fn unless(&mut self, bad: Value, slow: ir::Block) {
        let on = self.b.create_block();
        self.b.ins().brif(bad, slow, &[], on, &[]);
        self.go_to(on);
    }
    /// End in the function that every call shares for what the code in line does
    /// not do ([`Compiler::slow_call`]). A call's frame starts `size` bytes into
    /// this one, and it returns to `back`; a tail call has neither.
    fn slow_call(&mut self, size: i32, back: Option<Value>) {
        let late = self.late(self.pc);
        self.settle(&late);
        let instruction = &raw const self.input.code.instructions[self.pc];
        let instruction = self.int(instruction.addr() as i64);
        let own = self.frame(0);
        let back = back.unwrap_or(own);
        let pack = self.int((self.pc as i64) << 32 | i64::from(size));
        let to = self.int(self.input.slow_call as i64);
        let args = [self.vm, own, instruction, back, pack];
        self.b.ins().return_call_indirect(self.shared, to, &args);
    }
    fn slow_block(&mut self) -> ir::Block {
        let slow = self.b.create_block();
        self.b.set_cold_block(slow);
        slow
    }
    /// What a helper that answered no value has to say: it failed, or did
    /// nothing.
    fn raise_or_exit(&mut self, word: Value) {
        let failed = (self.b.ins()).icmp_imm_s(IntCC::Equal, word, helpers::FAILED as i64);
        let raise = self.exit_to(RAISE | (self.pc + 1) as i64);
        let exit = self.exit();
        self.b.ins().brif(failed, raise, &[], exit, &[]);
    }
    fn call(&mut self, func: Reg, args: Option<&[Reg]>, dst: Reg) {
        let size = frame_bytes(self.input.code);
        let next = self.pc + 1;
        let name = self.name(next);
        let Some(args) = args else {
            let back = self.b.ins().func_addr(I64, name);
            return self.slow_call(size, Some(back));
        };
        let slow = self.slow_block();
        let (entry, word) = self.callee(func, args, size, slow);
        let before = self.state.clone();
        let mut late = self.late(next);
        late.retain(|&reg| reg != dst);
        self.settle(&late);
        let back = self.b.ins().func_addr(I64, name);
        let harmless = self.int(TaggedValue::UNSPECIFIED.raw() as i64);
        self.store_frame(harmless, slot(dst));
        let pc = self.b.ins().iconst(I32, (next as i64) << 3);
        self.store_frame(pc, META);
        let distance = self.b.ins().iconst(I32, i64::from(size) << 3);
        self.store_frame(distance, size + LINK);
        let meta = self.int(i64::from(dst) << 35);
        self.store_frame(meta, size + META);
        self.store_frame(back, size + RET);
        let frame = self.frame(size);
        self.jump_to(entry, frame, word);
        self.state = before;
        self.go_to(slow);
        let back = self.b.ins().func_addr(I64, name);
        self.slow_call(size, Some(back));
    }
    fn jump_to(&mut self, entry: Value, frame: Value, word: Value) {
        let args = [self.vm, frame, word];
        self.b.ins().return_call_indirect(self.tail, entry, &args);
    }
    fn name(&mut self, start: usize) -> ir::FuncRef {
        if let Some(&name) = self.names.get(&start) {
            return name;
        }
        let name = (self.b.func)
            .declare_imported_user_function(ir::UserExternalName::new(0, start as u32));
        let name = self.b.import_function(ir::ExtFuncData {
            name: ir::ExternalName::user(name),
            signature: self.tail,
            colocated: false,
            patchable: false,
        });
        self.names.insert(start, name);
        name
    }
    fn tail_call(&mut self, func: Reg, args: Option<&[Reg]>) {
        let Some(args) = args else {
            return self.slow_call(0, None);
        };
        let slow = self.slow_block();
        let before = self.state.clone();
        if let Some(header) = self.header
            && looks_like_self(self.input, self.pc)
        {
            let callee = self.read(func);
            let closure = self.closure.expect("a loop is in the first fragment");
            let other = self.b.ins().icmp(IntCC::NotEqual, callee, closure);
            self.unless(other, slow);
            self.go_round(header, args);
        } else {
            let (entry, word) = self.callee(func, args, 0, slow);
            let frame = self.frame(0);
            self.jump_to(entry, frame, word);
        }
        self.state = before;
        self.go_to(slow);
        self.slow_call(0, None);
    }
    /// A tail call of the closure that runs: its loop's next round, by way of
    /// the poll.
    fn go_round(&mut self, header: ir::Block, args: &[Reg]) {
        let limit = self.poll_word();
        let bad = self.b.ins().icmp_imm_s(IntCC::Equal, limit, 0);
        self.guard(bad);
        let values: Vec<Value> = args.iter().map(|&arg| self.read(arg)).collect();
        let carried: Vec<(Reg, Value)> = (self.carried.clone().into_iter())
            .map(|i| {
                let arg = args[i as usize];
                let number = match self.held_number(arg) {
                    Some(number) => number,
                    None => self.decode(values[i as usize]),
                };
                (i, number)
            })
            .collect();
        for (i, value) in values.into_iter().enumerate() {
            if args[i] != i as Reg {
                self.write(i as Reg, value, Kind::Any);
            }
        }
        for i in 0..args.len() {
            if self.state.late[i] {
                self.settle(&[i as Reg]);
            }
        }
        for (i, number) in carried {
            self.hold_number(i, number);
        }
        self.b.ins().jump(header, &[]);
    }
    fn return_(&mut self, reg: Reg) {
        let value = self.read(reg);
        let back = self.load_frame(RET);
        let none = self.b.ins().icmp_imm_s(IntCC::Equal, back, 0);
        self.guard(none);
        let frame = self.frame(0);
        self.jump_to(back, frame, value);
    }

    /// Call the helper at `address` with `args` past the machine's words.
    fn helper(&mut self, address: usize, args: &[Value]) -> Value {
        self.host_call(address, args)
    }
    fn host_call(&mut self, address: usize, args: &[Value]) -> Value {
        let mut signature = Signature::new(self.host);
        signature.params = vec![AbiParam::new(I64); args.len() + 1];
        signature.returns = vec![AbiParam::new(I64)];
        let signature = self.b.import_signature(signature);
        let address = self.int(address as i64);
        let all: Vec<Value> = std::iter::once(self.vm)
            .chain(args.iter().copied())
            .collect();
        let call = self.b.ins().call_indirect(signature, address, &all);
        self.b.inst_results(call)[0]
    }
    /// And with the frame and the running instruction, for one that reads them.
    fn helper_of_instruction(&mut self, address: usize) -> Value {
        let late = self.late(self.pc);
        self.settle(&late);
        let frame = self.frame(0);
        let instruction = &raw const self.input.code.instructions[self.pc];
        let instruction = self.int(instruction.addr() as i64);
        self.helper(address, &[frame, instruction])
    }
    fn primitive(&mut self, dst: Reg) {
        let word = self.helper_of_instruction(helpers::call_primitive as *const () as usize);
        let (mask, not) = NO_VALUE;
        let bits = self.b.ins().band_imm_s(word, mask);
        let none = self.b.ins().icmp_imm_s(IntCC::Equal, bits, not);
        let (cold, on) = (self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(cold);
        self.b.ins().brif(none, cold, &[], on, &[]);
        self.go_to(cold);
        self.raise_or_exit(word);
        self.go_to(on);
        self.write(dst, word, Kind::Any);
    }
    fn cons(&mut self, a: Reg, b: Reg, dst: Reg) {
        let (car, cdr) = (self.read(a), self.read(b));
        let slow = helpers::cons as *const () as usize;
        if patina_core::COUNTS_OBJECTS {
            let word = self.helper(slow, &[car, cdr]);
            return self.write(dst, word, Kind::Pair);
        }
        let out = self.b.declare_var(I64);
        let at = self.load_vm(VM.ap);
        let end = self.b.ins().iadd_imm_s(at, 16);
        let limit = self.load_vm(VM.ap_end);
        let full = self.b.ins().icmp(IntCC::UnsignedGreaterThan, end, limit);
        let (cold, room, on) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.set_cold_block(cold);
        self.b.ins().brif(full, cold, &[], room, &[]);
        self.go_to(cold);
        let word = self.helper(slow, &[car, cdr]);
        self.b.def_var(out, word);
        self.b.ins().jump(on, &[]);
        self.go_to(room);
        self.store(end, self.vm, VM.ap);
        self.store(car, at, 0);
        self.store(cdr, at, 8);
        let word = self.b.ins().iadd_imm_s(at, PAIR);
        self.b.def_var(out, word);
        self.b.ins().jump(on, &[]);
        self.go_to(on);
        let word = self.b.use_var(out);
        self.write(dst, word, Kind::Pair);
    }
    /// Half of the pair in register `src`: the car, or the cdr.
    fn half(&mut self, src: Reg, car: bool) -> Value {
        let pair = self.need(src, Kind::Pair);
        self.field(pair, PAIR, if car { 0 } else { 8 })
    }
    /// The address of element `index` of the vector in `vector`, less the
    /// header's 8 bytes and with the tag, both tested.
    fn element(&mut self, vector: Reg, index: Reg) -> Value {
        let word = self.need(vector, Kind::Vector);
        let word = self.unstamped(word);
        let index = self.need(index, Kind::Fixnum);
        let header = self.load(word, -(VECTOR as i32));
        let length = self.b.ins().ushr_imm_u(header, 16);
        let place = self.b.ins().ushr_imm_u(index, 3);
        let bad = (self.b.ins()).icmp(IntCC::UnsignedGreaterThanOrEqual, place, length);
        self.guard(bad);
        self.b.ins().iadd(word, index)
    }
    fn closure(&mut self) -> Value {
        match self.closure {
            Some(closure) => closure,
            None => self.load_frame(CLOSURE),
        }
    }
    /// Exit if the program has rebound a primitive whose bit is in `bits`.
    fn unshadowed(&mut self, bits: u64) {
        let word = self.load_vm(VM.redefined);
        let bits = self.b.ins().band_imm_u(word, bits as i64);
        self.guard(bits);
    }

    /// `instruction`, which goes on or ends its block; not a branch.
    fn instruction(&mut self, instruction: &Instruction) {
        use Instruction::*;
        if exits(instruction) {
            let exit = self.exit();
            self.b.ins().jump(exit, &[]);
            return;
        }
        match instruction {
            &LoadImmediate { dst, val } => self.constant(dst, val, None),
            &LoadConst { dst, idx } => {
                let index = idx as usize;
                self.constant(dst, self.input.constants[index], Some(index));
            }
            &Move { dst, src } => {
                let (value, kind) = (self.read(src), self.kind(src));
                let number = self.held_number(src);
                self.write(dst, value, kind);
                if let Some(number) = number {
                    self.hold_number(dst, number);
                }
            }
            &LoadClosure { dst, slot } => {
                let closure = self.closure();
                let value = self.field(closure, PROCEDURE, 8 + 8 * i32::from(slot));
                self.write(dst, value, Kind::Any);
            }
            &LoadSelf { dst } => {
                let closure = self.closure();
                self.write(dst, closure, Kind::Any);
            }
            &LoadGlobal { dst, link } => {
                let record = self.input.links.entry(link).raw() as i64;
                let record = self.int(record);
                let cell = self.field(record, HEADERED, 8);
                let value = self.field(cell, HEADERED, 8);
                let bad = self.b.ins().icmp_imm_s(IntCC::Equal, value, UNBOUND);
                self.guard(bad);
                self.write(dst, value, Kind::Any);
            }
            &ReadCell { dst, cell } => {
                let cell = self.read(cell);
                let value = self.field(cell, HEADERED, 8);
                self.write(dst, value, Kind::Any);
            }
            &WriteCell { cell, src } => {
                let (cell, value) = (self.read(cell), self.read(src));
                let cell = self.unstamped(cell);
                self.store(value, cell, 8 - HEADERED as i32);
            }
            &AllocCell { dst, src } => {
                let value = self.read(src);
                let cell = self.helper(helpers::alloc_cell as *const () as usize, &[value]);
                self.write(dst, cell, Kind::Any);
            }
            &MakeClosure { dst, .. } => {
                let word = self.helper_of_instruction(helpers::make_closure as *const () as usize);
                self.write(dst, word, Kind::Procedure);
            }
            &CallPrimitive { dst, .. } | &CallPrimitiveDirect { dst, .. } => self.primitive(dst),
            &Add { a, b, dst, .. } => {
                self.arithmetic(a, Operand::Reg(b), Some(dst), add, |t, x, y| {
                    t.b.ins().fadd(x, y)
                });
            }
            &Sub { a, b, dst, .. } => {
                self.arithmetic(a, Operand::Reg(b), Some(dst), sub, |t, x, y| {
                    t.b.ins().fsub(x, y)
                });
            }
            &Mul { a, b, dst, .. } => {
                let fixnums: Op = |t, x, y| {
                    let x = t.b.ins().sshr_imm_u(x, 3);
                    let result = t.b.ins().smul_overflow(x, y);
                    t.checked(result)
                };
                self.arithmetic(a, Operand::Reg(b), Some(dst), fixnums, |t, x, y| {
                    t.b.ins().fmul(x, y)
                });
            }
            &AddImm { a, imm, dst, .. } => {
                self.arithmetic(a, Operand::literal(imm), Some(dst), add, |t, x, y| {
                    t.b.ins().fadd(x, y)
                });
            }
            &SubImm { a, imm, dst, .. } => {
                self.arithmetic(a, Operand::literal(imm), Some(dst), sub, |t, x, y| {
                    t.b.ins().fsub(x, y)
                });
            }
            &Cons { a, b, dst, .. } => self.cons(a, b, dst),
            &Car { src, dst, .. } => {
                let value = self.half(src, true);
                self.write(dst, value, Kind::Any);
            }
            &Cdr { src, dst, .. } => {
                let value = self.half(src, false);
                self.write(dst, value, Kind::Any);
            }
            &Cxr { path, src, dst, .. } => {
                let mut value = self.half(src, path & 1 == 1);
                let mut path = path >> 1;
                while path > 1 {
                    let bad = self.tag_is_not(value, 15, PAIR);
                    self.guard(bad);
                    value = self.field(value, PAIR, if path & 1 == 1 { 0 } else { 8 });
                    path >>= 1;
                }
                self.write(dst, value, Kind::Any);
            }
            &VectorRef { v, i, dst, .. } => {
                let at = self.element(v, i);
                let value = self.load(at, 8 - VECTOR as i32);
                self.write(dst, value, Kind::Any);
            }
            &VectorSet { v, i, val, dst, .. } => {
                let value = self.read(val);
                let at = self.element(v, i);
                self.store(value, at, 8 - VECTOR as i32);
                let unspecified = self.int(TaggedValue::UNSPECIFIED.raw() as i64);
                self.write(dst, unspecified, Kind::Any);
            }
            &Test {
                test, a, b, dst, ..
            } => {
                let truth = self.test(test, a, b);
                self.write_truth(dst, truth, false);
            }
            Call { func, args, dst } => self.call(*func, Some(args), *dst),
            Apply { func, dst, .. } => self.call(*func, None, *dst),
            TailCall { func, args } => self.tail_call(*func, Some(args)),
            TailApply { func, .. } => self.tail_call(*func, None),
            &StoreGlobal { link, src } => {
                let value = self.read(src);
                let (frame, link) = (self.frame(0), self.int(i64::from(link)));
                let store = helpers::store_global as *const () as usize;
                let done = self.helper(store, &[frame, link, value]);
                self.guard(done);
            }
            &Return { val } => self.return_(val),
            Nop => {}
            _ => unreachable!("{instruction:?} is a branch, or exits"),
        }
    }
    /// The constant `value`: in the code if it is no object, and otherwise read
    /// where the descriptor holds it, at `index`.
    fn constant(&mut self, dst: Reg, value: TaggedValue, index: Option<usize>) {
        let raw = value.raw() as i64;
        let kind = match raw & 15 {
            _ if raw & 7 == 0 => Kind::Fixnum,
            _ if raw & 6 == 2 => Kind::Flonum,
            PAIR => Kind::Pair,
            PROCEDURE => Kind::Procedure,
            VECTOR => Kind::Vector,
            _ => Kind::Any,
        };
        let zero = self.input.zeros.iter().position(|&zero| zero == raw);
        let word = match index {
            Some(index) if raw & 4 != 0 && zero.is_none() => {
                let constants = self.int(self.input.constants.as_ptr().addr() as i64);
                self.load(constants, 8 * index as i32)
            }
            _ => self.int(raw),
        };
        self.write(dst, word, kind);
        if self.numeric[dst as usize] {
            let number = match zero {
                Some(0) => Some(0.0),
                Some(_) => Some(-0.0),
                None if kind == Kind::Flonum => Some(f64::from_bits(
                    (raw as u64)
                        .rotate_right(4)
                        .wrapping_add(FLONUM_BIAS as u64),
                )),
                None => None,
            };
            if let Some(number) = number {
                let number = self.b.ins().f64const(number);
                self.hold_number(dst, number);
                self.state.kind[dst as usize] = Kind::Number;
            }
        }
    }
}

fn add(t: &mut Translator<'_, '_>, x: Value, y: Value) -> Value {
    let result = t.b.ins().sadd_overflow(x, y);
    t.checked(result)
}

fn sub(t: &mut Translator<'_, '_>, x: Value, y: Value) -> Value {
    let result = t.b.ins().ssub_overflow(x, y);
    t.checked(result)
}

/// The right operand of an operation: a register, or a fixnum's word.
#[derive(Clone, Copy)]
enum Operand {
    Reg(Reg),
    Literal(i64),
}

impl Operand {
    fn literal(value: TaggedValue) -> Operand {
        Operand::Literal(value.raw() as i64)
    }
    fn kind(self, t: &Translator<'_, '_>) -> Kind {
        match self {
            Operand::Reg(reg) => t.kind(reg),
            Operand::Literal(_) => Kind::Fixnum,
        }
    }
    fn word(self, t: &mut Translator<'_, '_>) -> Value {
        match self {
            Operand::Reg(reg) => t.read(reg),
            Operand::Literal(word) => t.int(word),
        }
    }
    /// Its number, beside a flonum: a literal's own, where a flonum holds it
    /// exactly, and no other fixnum's.
    fn number(self, t: &mut Translator<'_, '_>) -> Value {
        match self {
            Operand::Reg(reg) => t.number(reg),
            Operand::Literal(word) => {
                let n = word >> 3;
                if n.unsigned_abs() > 1 << 53 {
                    let always = t.b.ins().iconst(I8, 1);
                    t.guard(always);
                }
                t.b.ins().f64const(n as f64)
            }
        }
    }
}

/// The settings of the design: no optimizing passes, no unwind tables, no
/// signed return addresses, and the verifier where the build has assertions.
fn isa() -> Option<OwnedTargetIsa> {
    let mut flags = settings::builder();
    let x64 = cfg!(target_arch = "x86_64");
    let checks = cfg!(debug_assertions) || std::env::var_os("PATINA_JIT_VERIFY").is_some();
    let checks = if checks { "true" } else { "false" };
    for (name, value) in [
        ("opt_level", "none"),
        ("enable_verifier", checks),
        ("regalloc_checker", checks),
        ("unwind_info", "false"),
        ("enable_probestack", "false"),
        ("is_pic", "false"),
        (
            "preserve_frame_pointers",
            if x64 { "true" } else { "false" },
        ),
    ] {
        flags.set(name, value).ok()?;
    }
    if std::env::var_os("PATINA_JIT_FAST_ALLOC").is_some() {
        flags.set("regalloc_algorithm", "single_pass").ok()?;
    }
    let mut isa = cranelift_native::builder().ok()?;
    if cfg!(target_arch = "aarch64") {
        isa.set("sign_return_address", "false").ok()?;
    }
    isa.finish(settings::Flags::new(flags)).ok()
}

impl Compiler {
    pub(super) fn new() -> Option<Compiler> {
        Some(Compiler {
            isa: isa()?,
            context: Context::new(),
            builder: FunctionBuilderContext::new(),
            started: std::time::Instant::now(),
            built: Default::default(),
            compiled: Default::default(),
        })
    }

    fn signature() -> Signature {
        let mut signature = Signature::new(CallConv::Tail);
        signature.params = vec![AbiParam::new(I64); 3];
        signature.returns = vec![AbiParam::new(I64); 2];
        signature
    }

    /// The function through which the loop enters compiled code: the
    /// platform's convention outside, a fragment's inside.
    pub(super) fn enter(&mut self) -> Option<Fragment> {
        let mut signature = Signature::new(self.isa.default_call_conv());
        signature.params = vec![AbiParam::new(I64); 4];
        signature.returns = vec![AbiParam::new(I64); 2];
        self.context.func = ir::Function::with_name_signature(UserFuncName::user(1, 0), signature);
        let mut b = FunctionBuilder::new(&mut self.context.func, &mut self.builder);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let params = b.block_params(entry).to_vec();
        let inner = b.import_signature(Self::signature());
        let call = b.ins().call_indirect(inner, params[0], &params[1..]);
        let results = b.inst_results(call).to_vec();
        b.ins().return_(&results);
        b.seal_all_blocks();
        b.finalize(self.isa.frontend_config());
        self.finish(0)
    }

    /// What the descriptor of an uncompiled body has for its address: it
    /// finishes the header that a compiled caller began, and exits.
    pub(super) fn stub(&mut self) -> Option<Fragment> {
        self.context.func =
            ir::Function::with_name_signature(UserFuncName::user(1, 1), Self::signature());
        let mut b = FunctionBuilder::new(&mut self.context.func, &mut self.builder);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let params = b.block_params(entry).to_vec();
        let (frame, closure) = (params[1], params[2]);
        let bare = |b: &mut FunctionBuilder<'_>, word| match GC_CHECK {
            true => b.ins().band_imm_s(word, ADDRESS),
            false => word,
        };
        let at = bare(&mut b, closure);
        let desc = b.ins().load(I64, trusted(), at, -(PROCEDURE as i32));
        b.ins().store(trusted(), desc, frame, CODE);
        b.ins().store(trusted(), closure, frame, CLOSURE);
        let at = bare(&mut b, desc);
        let shape = CODE_SHAPE as i32 - HEADERED as i32;
        let bytes = b.ins().load(I32, trusted(), at, shape + 4);
        // Its registers' number, eight times over, as the link word has it.
        let regs = b.ins().iadd_imm_s(bytes, i64::from(-HEADER));
        b.ins().store(trusted(), regs, frame, LINK + 4);
        let exit = b.ins().iconst(I64, UNCOMPILED);
        b.ins().return_(&[exit, frame]);
        b.seal_all_blocks();
        b.finalize(self.isa.frontend_config());
        self.finish(0)
    }

    /// A function that ends a fragment: `(vm, frame, a, b, c)`.
    fn shared_signature() -> Signature {
        let mut signature = Self::signature();
        signature.params = vec![AbiParam::new(I64); 5];
        signature
    }

    /// Where a call goes that the code in line does not make: [`helpers::call`]
    /// makes it, or says how to exit.
    pub(super) fn slow_call(&mut self) -> Option<Fragment> {
        self.context.func =
            ir::Function::with_name_signature(UserFuncName::user(1, 2), Self::shared_signature());
        let mut host = Signature::new(self.isa.default_call_conv());
        host.params = vec![AbiParam::new(I64); 5];
        host.returns = vec![AbiParam::new(I64); 2];
        let mut b = FunctionBuilder::new(&mut self.context.func, &mut self.builder);
        let (entry, goes, exits) = (b.create_block(), b.create_block(), b.create_block());
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let params = b.block_params(entry).to_vec();
        let host = b.import_signature(host);
        let address = helpers::call as *const () as usize;
        let to = b.ins().iconst(I64, address as i64);
        let call = b.ins().call_indirect(host, to, &params);
        let results = b.inst_results(call).to_vec();
        b.ins().brif(results[0], goes, &[], exits, &[]);
        b.switch_to_block(goes);
        let size = b.ins().ireduce(I32, params[4]);
        let size = b.ins().uextend(I64, size);
        let frame = b.ins().iadd(params[1], size);
        let tail = b.import_signature(Self::signature());
        (b.ins()).return_call_indirect(tail, results[0], &[params[0], frame, results[1]]);
        b.switch_to_block(exits);
        b.ins().return_(&[results[1], params[1]]);
        b.seal_all_blocks();
        b.finalize(self.isa.frontend_config());
        self.finish(0)
    }

    fn finish(&mut self, start: usize) -> Option<Fragment> {
        if std::env::var_os("PATINA_JIT_CLIF").is_some() {
            eprintln!("{}", self.context.func.display());
        }
        // The names are given while the function is built, and compiling adds
        // none; it holds the function meanwhile.
        let names = self.context.func.params.user_named_funcs().clone();
        self.built += self.started.elapsed();
        let started = std::time::Instant::now();
        let done = self.context.compile(&*self.isa, &mut Default::default());
        let fragment = match done {
            Ok(code) => {
                let relocs = (code.buffer.relocs().iter())
                    .map(|reloc| {
                        let FinalizedRelocTarget::ExternalName(ir::ExternalName::User(name)) =
                            &reloc.target
                        else {
                            return None;
                        };
                        (reloc.kind == Reloc::Abs8 && reloc.addend == 0)
                            .then(|| (reloc.offset as usize, names[*name].index as usize))
                    })
                    .collect::<Option<Vec<_>>>();
                relocs.map(|relocs| Fragment {
                    start,
                    bytes: code.code_buffer().to_vec(),
                    align: (code.buffer.alignment as usize).max(8),
                    relocs,
                })
            }
            Err(error) => {
                if cfg!(debug_assertions) || std::env::var_os("PATINA_JIT_VERIFY").is_some() {
                    panic!("{error:?}");
                }
                None
            }
        };
        #[cfg(feature = "jit-timing")]
        {
            static DONE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
            let done = DONE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if done % 350 == 0 {
                eprintln!("{}", cranelift_codegen::timing::take_current());
            }
        }
        self.context.clear();
        self.compiled += started.elapsed();
        fragment
    }

    /// The fragment of `input` that starts at `start` and may run `here`.
    pub(super) fn fragment(
        &mut self,
        input: &Input<'_>,
        live: &Liveness,
        start: usize,
        here: &[bool],
    ) -> Option<Fragment> {
        self.started = std::time::Instant::now();
        let code = &input.code.instructions;
        let regs = usize::from(input.code.num_regs).max(1);
        self.context.func = ir::Function::with_name_signature(
            UserFuncName::user(0, start as u32),
            Self::signature(),
        );
        let host = self.isa.default_call_conv();
        let mut b = FunctionBuilder::new(&mut self.context.func, &mut self.builder);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        b.seal_block(entry);
        let params = b.block_params(entry).to_vec();
        let tail = b.import_signature(Self::signature());
        let shared = b.import_signature(Self::shared_signature());
        let loops = start == 0 && (0..code.len()).any(|pc| here[pc] && looks_like_self(input, pc));
        let mut t = Translator {
            b,
            input,
            live,
            vm: params[0],
            base: params[1],
            delta: if start == 0 {
                0
            } else {
                -frame_bytes(input.code)
            },
            closure: (start == 0).then_some(params[2]),
            words: FxHashMap::default(),
            numbers: FxHashMap::default(),
            state: State::new(regs),
            truths: FxHashMap::default(),
            exits: FxHashMap::default(),
            pc: start,
            tail,
            shared,
            host,
            names: FxHashMap::default(),
            header: None,
            carried: Vec::new(),
            numeric: numeric(code, here, regs, loops),
        };
        if start == 0 {
            t.enter_body(params[2]);
        } else {
            let (Instruction::Call { dst, .. } | Instruction::Apply { dst, .. }) = &code[start - 1]
            else {
                unreachable!("a fragment starts after a call")
            };
            t.write(*dst, params[2], Kind::Any);
        }
        let exits_at_once = match input.form {
            Form::Whole => false,
            Form::ExitAtOnce => true,
            Form::ExitAtReturn => start != 0,
        };
        if exits_at_once {
            let exit = t.exit();
            t.b.ins().jump(exit, &[]);
        } else {
            let bits = (code.iter().enumerate())
                .filter(|&(pc, _)| here[pc])
                .filter_map(|(_, instruction)| in_line(instruction))
                .fold(0, |bits, index| bits | primitive_bit(index));
            if bits != 0 {
                t.unshadowed(bits);
            }
            if loops {
                t.open_loop();
            }
            t.body(start, here);
        }
        for ((exit, late), block) in std::mem::take(&mut t.exits) {
            t.b.switch_to_block(block);
            for reg in late {
                let variable = t.word(reg);
                let value = t.b.use_var(variable);
                t.store_frame(value, slot(reg));
            }
            let exit = t.int(exit);
            let frame = t.frame(0);
            t.b.ins().return_(&[exit, frame]);
        }
        t.b.seal_all_blocks();
        t.b.finalize(self.isa.frontend_config());
        self.finish(start)
    }
}

impl Translator<'_, '_> {
    /// A body's start: the rest of the frame's header, and what its registers
    /// past the arguments start as.
    fn enter_body(&mut self, closure: Value) {
        let code = self.input.code;
        let desc = self.int(self.input.desc.raw() as i64);
        self.store_frame(desc, CODE);
        self.store_frame(closure, CLOSURE);
        let regs = self.b.ins().iconst(I32, i64::from(code.num_regs) << 3);
        self.store_frame(regs, LINK + 4);
        if let Some(fill) = self.input.fill {
            let fill = self.int(fill.raw() as i64);
            let first = crate::runtime::argument_slots(code.arity);
            for reg in first..usize::from(code.num_regs) {
                self.store_frame(fill, slot(reg as Reg));
            }
        }
    }
    /// The block a self tail call comes back to, with every argument held, and
    /// the numbers of those a float instruction reads.
    fn open_loop(&mut self) {
        let Arity::Fixed(count) = self.input.code.arity else {
            unreachable!("a loop's body has fixed arguments")
        };
        for reg in 0..count as Reg {
            let word = self.read(reg);
            if self.numeric[reg as usize] {
                self.carried.push(reg);
                let number = self.decode(word);
                self.hold_number(reg, number);
            }
        }
        let header = self.b.create_block();
        self.b.ins().jump(header, &[]);
        self.b.switch_to_block(header);
        self.header = Some(header);
    }
    /// The instructions `here`, from `start` on. Jumps go forward, so what a
    /// target is reached with is known when the walk comes to it.
    fn body(&mut self, start: usize, here: &[bool]) {
        let code: &[Instruction] = &self.input.code.instructions;
        let live: Vec<&[u64]> = self.live.rows().collect();
        let dead = |reg: Reg, pc: usize| live[pc][usize::from(reg) / 64] >> (reg % 64) & 1 == 0;
        let mut targets: FxHashMap<usize, (ir::Block, Option<State>)> = FxHashMap::default();
        for (pc, instruction) in code.iter().enumerate().filter(|&(pc, _)| here[pc]) {
            let mut land = |to: usize| {
                let b = &mut self.b;
                (targets.entry(to)).or_insert_with(|| (b.create_block(), None));
            };
            match *instruction {
                Instruction::Jump { target }
                | Instruction::JumpIf { target, .. }
                | Instruction::JumpUnless { target, .. }
                | Instruction::JumpUnlessShadowed { target, .. } => land(target),
                Instruction::TestJumpUnless { target, .. } => {
                    land(target);
                    land(pc + 2);
                }
                _ => {}
            }
        }
        let mut open = true;
        for pc in (start..code.len()).filter(|&pc| here[pc]) {
            if let Some((block, state)) = targets.remove(&pc) {
                if open {
                    let late = self.late(pc);
                    self.settle(&late);
                    self.state.late.fill(false);
                    self.b.ins().jump(block, &[]);
                }
                match (open, state) {
                    (true, Some(state)) => self.state.meet(&state),
                    (true, None) => {}
                    (false, Some(state)) => self.state = state,
                    (false, None) => unreachable!("pc {pc} is reached by nothing"),
                }
                self.go_to(block);
                self.truths.clear();
            }
            self.pc = pc;
            open = true;
            let mut edges: Vec<(ir::Block, Vec<Reg>, ir::Block)> = Vec::new();
            // What the target reads is in the frame there, stored on the way in a
            // block of its own if anything is to be.
            let mut land = |t: &mut Self, to: usize| {
                let (block, state) = targets.get_mut(&to).expect("a target has a block");
                let (block, late) = (*block, t.late(to));
                let mut there = t.state.clone();
                there.late.fill(false);
                match state {
                    Some(state) => state.meet(&there),
                    None => *state = Some(there),
                }
                if late.is_empty() {
                    return block;
                }
                let edge = t.b.create_block();
                edges.push((edge, late, block));
                edge
            };
            match code[pc] {
                Instruction::Jump { target } => {
                    let to = land(self, target);
                    self.b.ins().jump(to, &[]);
                    open = false;
                }
                Instruction::JumpIf { cond, target } => {
                    let truth = self.truth(cond);
                    let to = land(self, target);
                    let on = self.b.create_block();
                    self.b.ins().brif(truth, to, &[], on, &[]);
                    self.go_to(on);
                }
                Instruction::JumpUnless { cond, target } => {
                    let truth = self.truth(cond);
                    let to = land(self, target);
                    let on = self.b.create_block();
                    self.b.ins().brif(truth, on, &[], to, &[]);
                    self.go_to(on);
                }
                Instruction::JumpUnlessShadowed { form, target } => {
                    let word = self.load_vm(VM.redefined);
                    let bit = control_bit(form.bit());
                    let shadowed = self.b.ins().band_imm_u(word, bit as i64);
                    let to = land(self, target);
                    let on = self.b.create_block();
                    self.b.ins().brif(shadowed, on, &[], to, &[]);
                    self.go_to(on);
                }
                Instruction::TestJumpUnless {
                    test,
                    a,
                    b,
                    dst,
                    target,
                    ..
                } => {
                    let truth = self.test(test, a, b);
                    self.write_truth(dst, truth, dead(dst, target) && dead(dst, pc + 2));
                    let (holds, fails) = (land(self, pc + 2), land(self, target));
                    self.b.ins().brif(truth, holds, &[], fails, &[]);
                    open = false;
                }
                ref instruction => {
                    self.instruction(instruction);
                    let mut goes_on = false;
                    successors(instruction, pc, |_| goes_on = true);
                    open = goes_on;
                }
            }
            if !edges.is_empty() {
                let (here, state) = (self.b.current_block(), self.state.clone());
                for (edge, late, to) in edges {
                    self.go_to(edge);
                    for reg in late {
                        let variable = self.word(reg);
                        let value = self.b.use_var(variable);
                        self.store_frame(value, slot(reg));
                    }
                    self.b.ins().jump(to, &[]);
                }
                self.state = state;
                if open && let Some(here) = here {
                    self.b.switch_to_block(here);
                }
            }
        }
        debug_assert!(targets.is_empty(), "a target past the code");
    }
}
