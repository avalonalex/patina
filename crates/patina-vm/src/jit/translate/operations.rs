//! What compiled code does of the primitives, and how it reads a global: each
//! for the operands that are most common, as the interpreter's own code in line
//! is. For all others, and where the program is to see an error, the code leaves
//! before it has changed anything, and the interpreter does the whole
//! instruction.

use super::body::{Kind, Translator};
use super::*;
use crate::types::Reg;
use crate::types::instruction::{TestOp, literal_operand};
use cranelift_codegen::ir::MemFlagsData;
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::types::F64;
use patina_core::tagged_value::TaggedValue;
use patina_core::{GC_CHECK, LinkIdx, Mutator, compiled as heap};

/// The right operand of an operation on numbers.
#[derive(Clone, Copy)]
pub(super) enum Operand {
    Register(Reg),
    Fixnum(TaggedValue),
}
use Operand::{Fixnum, Register};

#[derive(Clone, Copy)]
pub(super) enum Arithmetic {
    Add,
    Sub,
    Mul,
}

impl Translator<'_, '_> {
    // ── Numbers ─────────────────────────────────────────────────────────

    /// `dst ← a op b`, of two fixnums or of two flonums.
    pub(super) fn arithmetic(&mut self, op: Arithmetic, a: Reg, b: Operand, dst: Reg) {
        let fixnums = |t: &mut Self, x, y| {
            let (result, overflowed) = match op {
                Arithmetic::Add => t.b.ins().sadd_overflow(x, y),
                Arithmetic::Sub => t.b.ins().ssub_overflow(x, y),
                Arithmetic::Mul => {
                    let x = t.b.ins().sshr_imm_u(x, i64::from(heap::FIXNUM_SHIFT));
                    t.b.ins().smul_overflow(x, y)
                }
            };
            t.exit_if(overflowed);
            t.no_number(dst);
            result
        };
        let flonums = |t: &mut Self, x, y| {
            let number = match op {
                Arithmetic::Add => t.b.ins().fadd(x, y),
                Arithmetic::Sub => t.b.ins().fsub(x, y),
                Arithmetic::Mul => t.b.ins().fmul(x, y),
            };
            let word = t.flonum(number);
            t.define_number(dst, number);
            word
        };
        let (word, kind) = self.of_two(a, b, fixnums, flonums);
        self.write(dst, word, kind);
        // Whichever of the two ran has defined it.
        self.known(dst).number = true;
    }

    /// Whether test `test` of `a` and `b` holds.
    pub(super) fn test(&mut self, test: TestOp, a: Reg, b: Reg) -> Value {
        use TestOp::*;
        let zero = Fixnum(TaggedValue::fixnum(0));
        let (b, order) = match test {
            Not => return self.is(a, TaggedValue::FALSE),
            NullP => return self.is(a, TaggedValue::NULL),
            PairP => return self.has_tag(a, heap::PAIR),
            VectorP => return self.has_tag(a, heap::VECTOR),
            SymbolP => return self.has_tag(a, heap::SYMBOL),
            Eq => {
                let (x, y) = (self.read(a), self.read(b));
                return self.b.ins().icmp(IntCC::Equal, x, y);
            }
            ZeroP => (zero, IntCC::Equal),
            Lt => (Register(b), IntCC::SignedLessThan),
            Gt => (Register(b), IntCC::SignedGreaterThan),
            Le => (Register(b), IntCC::SignedLessThanOrEqual),
            Ge => (Register(b), IntCC::SignedGreaterThanOrEqual),
            NumEq => (Register(b), IntCC::Equal),
            LtLiteral => (Fixnum(literal_operand(b)), IntCC::SignedLessThan),
            GtLiteral => (Fixnum(literal_operand(b)), IntCC::SignedGreaterThan),
            LeLiteral => (Fixnum(literal_operand(b)), IntCC::SignedLessThanOrEqual),
            GeLiteral => (Fixnum(literal_operand(b)), IntCC::SignedGreaterThanOrEqual),
            NumEqLiteral => (Fixnum(literal_operand(b)), IntCC::Equal),
        };
        let of_floats = match order {
            IntCC::SignedLessThan => FloatCC::LessThan,
            IntCC::SignedGreaterThan => FloatCC::GreaterThan,
            IntCC::SignedLessThanOrEqual => FloatCC::LessThanOrEqual,
            IntCC::SignedGreaterThanOrEqual => FloatCC::GreaterThanOrEqual,
            _ => FloatCC::Equal,
        };
        let fixnums = |t: &mut Self, x, y| t.b.ins().icmp(order, x, y);
        let flonums = |t: &mut Self, x, y| t.b.ins().fcmp(of_floats, x, y);
        self.of_two(a, b, fixnums, flonums).0
    }

    fn is(&mut self, reg: Reg, value: TaggedValue) -> Value {
        let word = self.read(reg);
        let value = value.raw() as i64;
        self.b.ins().icmp_imm_s(IntCC::Equal, word, value)
    }

    fn has_tag(&mut self, reg: Reg, tag: u64) -> Value {
        let word = self.read(reg);
        let bits = self.b.ins().band_imm_s(word, heap::TAG as i64);
        self.b.ins().icmp_imm_s(IntCC::Equal, bits, tag as i64)
    }

    /// What `fixnums` answers of the words of `a` and `b` where both are
    /// fixnums, or `flonums` of their numbers where both are flonums, with which
    /// it was, if that is known here.
    fn of_two(
        &mut self,
        a: Reg,
        b: Operand,
        fixnums: impl FnOnce(&mut Self, Value, Value) -> Value,
        flonums: impl FnOnce(&mut Self, Value, Value) -> Value,
    ) -> (Value, Kind) {
        let one_is = |t: &mut Self, kind| {
            t.known(a).kind == kind || matches!(b, Register(b) if t.known(b).kind == kind)
        };
        if one_is(self, Kind::Fixnum) {
            let x = self.need(a, Kind::Fixnum);
            let y = match b {
                Register(b) => self.need(b, Kind::Fixnum),
                Fixnum(b) => self.int(b.raw() as i64),
            };
            return (fixnums(self, x, y), Kind::Fixnum);
        }
        if one_is(self, Kind::Flonum) {
            let (x, y) = (self.number(a), self.number_of(b));
            return (flonums(self, x, y), Kind::Flonum);
        }
        let x = self.read(a);
        let (y, both) = match b {
            Register(b) => {
                let y = self.read(b);
                (y, self.b.ins().bor(x, y))
            }
            Fixnum(b) => (self.int(b.raw() as i64), x),
        };
        let no_fixnums = self.lacks(both, heap::FIXNUM_TAG, 0);
        let [fixnum, flonum, on] = [(); 3].map(|()| self.b.create_block());
        self.b.ins().brif(no_fixnums, flonum, &[], fixnum, &[]);
        let before = self.registers.clone();

        self.go_to(fixnum);
        // So that on both ways the numbers of `a` and `b` are held after this:
        // a register that is a flonum here mostly is so again.
        for reg in [Some(a), b.register()].into_iter().flatten() {
            if !self.known(reg).number {
                self.no_number(reg);
                self.known(reg).number = true;
            }
        }
        let answer = fixnums(self, x, y);
        let out = self.b.declare_var(self.b.func.dfg.value_type(answer));
        self.b.def_var(out, answer);
        self.b.ins().jump(on, &[]);
        let after = std::mem::replace(&mut self.registers, before);

        self.go_to(flonum);
        let (x, y) = (self.number(a), self.number_of(b));
        let answer = flonums(self, x, y);
        self.b.def_var(out, answer);
        self.b.ins().jump(on, &[]);

        // The way of the flonums knows all this too.
        self.registers = after;
        self.go_to(on);
        (self.b.use_var(out), Kind::Any)
    }

    /// The number of register `reg`, or an exit where it is no flonum.
    fn number(&mut self, reg: Reg) -> Value {
        let word = self.read(reg);
        let variable = self.number_variable(reg);
        if self.known(reg).kind == Kind::Flonum {
            return self.b.use_var(variable);
        }
        let boxed = self.lacks(word, heap::FLONUM_TAG, heap::FLONUM);
        let [own, zero, on] = [(); 3].map(|()| self.b.create_block());
        self.b.set_cold_block(zero);
        self.b.ins().brif(boxed, zero, &[], own, &[]);
        self.go_to(own);
        if !self.known(reg).number {
            let turned = (self.b.ins()).rotr_imm_u(word, i64::from(heap::FLONUM_TURN));
            let bias = self.int(heap::FLONUM_BIAS as i64);
            let bits = self.b.ins().iadd(turned, bias);
            let number = self.b.ins().bitcast(F64, MemFlagsData::new(), bits);
            self.b.def_var(variable, number);
        }
        self.b.ins().jump(on, &[]);
        // Each of the two zeros is one box, and any other box leaves.
        self.go_to(zero);
        let [plus, minus] = self.body.zeros.map(|zero| zero.raw() as i64);
        let plus = self.b.ins().icmp_imm_s(IntCC::Equal, word, plus);
        let minus = self.b.ins().icmp_imm_s(IntCC::Equal, word, minus);
        let either = self.b.ins().bor(plus, minus);
        let [plus, negative] = [0.0, -0.0].map(|zero| self.b.ins().f64const(zero));
        let number = self.b.ins().select(minus, negative, plus);
        self.b.def_var(variable, number);
        let exit = self.exit();
        self.b.ins().brif(either, on, &[], exit, &[]);
        self.go_to(on);
        self.known(reg).number = true;
        self.known(reg).kind = Kind::Flonum;
        self.b.use_var(variable)
    }

    /// The number of an operand beside a flonum. A fixnum counts as the flonum
    /// of its value, where there is one.
    fn number_of(&mut self, operand: Operand) -> Value {
        match operand {
            Register(reg) => self.number(reg),
            Fixnum(value) => {
                let n = value.as_fixnum().expect("a fixnum");
                if n.unsigned_abs() > 1 << 53 {
                    let always = self.int(1);
                    self.exit_if(always);
                }
                self.b.ins().f64const(n as f64)
            }
        }
    }

    /// The word of the flonum `number`, or an exit where it is to have a box of
    /// its own.
    fn flonum(&mut self, number: Value) -> Value {
        let bits = self.b.ins().bitcast(I64, MemFlagsData::new(), number);
        let bias = self.int(heap::FLONUM_BIAS as i64);
        let less = self.b.ins().isub(bits, bias);
        let word = (self.b.ins()).rotl_imm_u(less, i64::from(heap::FLONUM_TURN));
        let out = self.b.declare_var(I64);
        self.b.def_var(out, word);
        let boxed = self.lacks(word, heap::FLONUM_TAG, heap::FLONUM);
        let [zero, on] = [(); 2].map(|()| self.b.create_block());
        self.b.set_cold_block(zero);
        self.b.ins().brif(boxed, zero, &[], on, &[]);
        self.go_to(zero);
        let [plus, minus] = self.body.zeros.map(|zero| zero.raw() as i64);
        let (plus, minus) = (self.int(plus), self.int(minus));
        let word = self.b.ins().select(bits, minus, plus);
        self.b.def_var(out, word);
        let magnitude = self.b.ins().ishl_imm_u(bits, 1);
        let exit = self.exit();
        self.b.ins().brif(magnitude, exit, &[], on, &[]);
        self.go_to(on);
        self.b.use_var(out)
    }

    // ── Pairs and vectors ───────────────────────────────────────────────

    /// `dst ←` what the steps of `path` lead to from `src`, as `Cxr` has them.
    pub(super) fn follow(&mut self, src: Reg, mut path: u8, dst: Reg) {
        let mut at = self.need(src, Kind::Pair);
        loop {
            let half = if path & 1 == 1 { heap::CAR } else { heap::CDR };
            at = self.field(at, heap::PAIR, half);
            path >>= 1;
            if path == 1 {
                return self.write(dst, at, Kind::Any);
            }
            let other = self.lacks(at, heap::TAG, heap::PAIR);
            self.exit_if(other);
        }
    }

    /// `dst ← (cons a b)`, in the bytes that the machine has at hand, or an exit
    /// where there are none left. Answers whether the code goes on.
    pub(super) fn cons(&mut self, a: Reg, b: Reg, dst: Reg) -> bool {
        if GC_CHECK {
            // Core counts every object there, and gives it a stamp.
            return self.leave();
        }
        let [next, end] = Mutator::BUFFER_OFFSETS.map(i32::from);
        let (car, cdr) = (self.read(a), self.read(b));
        let at = self.b.ins().load(I64, trusted(), self.vm, next);
        let after = self.b.ins().iadd_imm_s(at, heap::PAIR_BYTES as i64);
        let end = self.b.ins().load(I64, trusted(), self.vm, end);
        let full = (self.b.ins()).icmp(IntCC::UnsignedGreaterThan, after, end);
        self.exit_if(full);
        self.b.ins().store(trusted(), after, self.vm, next);
        self.b.ins().store(trusted(), car, at, heap::CAR as i32);
        self.b.ins().store(trusted(), cdr, at, heap::CDR as i32);
        let pair = self.b.ins().bor_imm_s(at, heap::PAIR as i64);
        self.write(dst, pair, Kind::Pair);
        true
    }

    pub(super) fn vector_ref(&mut self, vector: Reg, index: Reg, dst: Reg) {
        let (at, offset) = self.element(vector, index);
        let value = self.b.ins().load(I64, trusted(), at, offset);
        self.write(dst, value, Kind::Any);
    }

    /// The heap has no write barrier, so a store is one instruction. One that
    /// gets a barrier needs it here.
    pub(super) fn vector_set(&mut self, vector: Reg, index: Reg, value: Reg, dst: Reg) {
        let value = self.read(value);
        let (at, offset) = self.element(vector, index);
        self.b.ins().store(trusted(), value, at, offset);
        self.constant(dst, TaggedValue::UNSPECIFIED);
    }

    /// Where element `index` of `vector` is: an address, and an offset from it.
    fn element(&mut self, vector: Reg, index: Reg) -> (Value, i32) {
        let vector = self.need(vector, Kind::Vector);
        let index = self.need(index, Kind::Fixnum);
        let at = self.unstamped(vector);
        let tag = heap::VECTOR as i32;
        let header = heap::VECTOR_HEADER as i32 - tag;
        let header = self.b.ins().load(I64, trusted(), at, header);
        let length = (self.b.ins()).ushr_imm_u(header, i64::from(heap::VECTOR_LENGTH_SHIFT));
        // A negative one is more than any length, as it is without its sign.
        let place = (self.b.ins()).ushr_imm_u(index, i64::from(heap::FIXNUM_SHIFT));
        let out = (self.b.ins()).icmp(IntCC::UnsignedGreaterThanOrEqual, place, length);
        self.exit_if(out);
        // A fixnum's word is eight times its number, as an element is 8 bytes.
        let at = self.b.ins().iadd(at, index);
        (at, heap::VECTOR_ELEMENTS as i32 - tag)
    }

    // ── Globals ─────────────────────────────────────────────────────────

    /// `dst ←` the global at `link`. The record that links it is there, at one
    /// address, for as long as the unit is.
    pub(super) fn global(&mut self, dst: Reg, link: LinkIdx) {
        let record = self.body.links.entry(link);
        let record = self.int(record.raw() as i64);
        let cell = self.field(record, heap::HEADERED, heap::RECORD_CELL);
        let value = self.field(cell, heap::HEADERED, heap::CELL_VALUE);
        let unbound = heap::UNBOUND as i64;
        let none = self.b.ins().icmp_imm_s(IntCC::Equal, value, unbound);
        self.exit_if(none);
        self.write(dst, value, Kind::Any);
    }

    // ── Registers ───────────────────────────────────────────────────────

    /// The word of register `reg`, or an exit where it is not of `kind`.
    pub(super) fn need(&mut self, reg: Reg, kind: Kind) -> Value {
        let word = self.read(reg);
        if self.known(reg).kind != kind {
            let (mask, tag) = match kind {
                Kind::Fixnum => (heap::FIXNUM_TAG, 0),
                Kind::Pair => (heap::TAG, heap::PAIR),
                Kind::Vector => (heap::TAG, heap::VECTOR),
                Kind::Closure => (heap::TAG, heap::CLOSURE),
                Kind::Flonum | Kind::Any => unreachable!("{kind:?} is no tag"),
            };
            let other = self.lacks(word, mask, tag);
            self.exit_if(other);
            self.known(reg).kind = kind;
        }
        word
    }

    /// Whether the bits `mask` of `word` are not `tag`.
    pub(super) fn lacks(&mut self, word: Value, mask: u64, tag: u64) -> Value {
        let bits = self.b.ins().band_imm_s(word, mask as i64);
        self.b.ins().icmp_imm_s(IntCC::NotEqual, bits, tag as i64)
    }

    /// The number of `reg` where its word is no flonum, which nothing reads.
    fn no_number(&mut self, reg: Reg) {
        let none = self.b.ins().f64const(0.0);
        self.define_number(reg, none);
    }

    fn define_number(&mut self, reg: Reg, number: Value) {
        let variable = self.number_variable(reg);
        self.b.def_var(variable, number);
    }
}

impl Operand {
    fn register(self) -> Option<Reg> {
        match self {
            Register(reg) => Some(reg),
            Fixnum(_) => None,
        }
    }
}
