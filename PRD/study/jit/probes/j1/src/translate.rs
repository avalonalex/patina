//! Bytecode to Cranelift's form, one bytecode at a time, by the rules of `PRD/JIT_PRD.md` §5.2 to §5.8: a body is cut
//! after each call that is not a tail call; every result goes to its frame slot at once and later reads use the register
//! that still holds it; every test an opcode needs comes before it changes anything, and a test that fails leaves with
//! the opcode's program counter.
#![allow(deprecated)] // `ishl_imm` and its like: both versions have them
use crate::clif::{codegen, frontend, native};
use crate::parse::{Body, Op, Test};
use codegen::ir::{
    self, AbiParam, InstBuilder, MemFlagsData, Signature, UserFuncName, Value,
    condcodes::{FloatCC, IntCC},
    types::*,
};
use codegen::isa::{CallConv, OwnedTargetIsa};
use codegen::settings::{self, Configurable};
use codegen::{Context, binemit::Reloc};
use frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use std::collections::HashMap;

// ── Layouts: the frame is `patina-vm`'s (`types/frame_stack.rs`), the tags are `TaggedValue`'s ──
pub const HDR: usize = 40;
const RET: i32 = 0;
const LINK: i32 = 8;
const CODE: i32 = 16;
const META: i32 = 24;
const CLO: i32 = 32;
pub const FALSE: i64 = 1;
pub const NULL: i64 = 0x11;
pub const UNSPEC: i64 = 0x21;
pub const UNBOUND: i64 = 0x39;
pub const T_PAIR: i64 = 4;
pub const T_CLO: i64 = 5;
pub const T_VEC: i64 = 6;
pub const T_HDR: i64 = 15;
pub const FLO_HEADER: i64 = 0x21;
pub const BIAS: i64 = 1 << 60;
pub fn frame_bytes(regs: usize) -> usize {
    HDR + 8 * regs
}
fn slot(r: u16) -> i32 {
    (HDR + 8 * r as usize) as i32
}

/// The VM's state as compiled code sees it.
#[repr(C)]
pub struct Vm {
    pub ap: u64,
    pub ap_limit: u64,
    pub ap_base: u64,
    pub shadow: u64,
    pub helper: u64,
    pub pad: u64,
    pub reg_limit: u64,
}
const AP: i32 = 0;
const AP_LIMIT: i32 = 8;
const AP_BASE: i32 = 16;
const SHADOW: i32 = 24;
const LIMIT: i32 = 48;
/// A code descriptor: a header, then the two words §5.3 adds, the entry count, and the constants.
#[repr(C, align(16))]
pub struct Desc {
    pub header: u64,
    pub entry: u64,
    pub argc: u32,
    pub bytes: u32,
    pub count: u64,
    pub consts: [u64; 512],
}
const D_ENTRY: i32 = 8 - 15;
const D_SHAPE: i32 = 16 - 15;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Entry {
    /// The design's: the caller loads the descriptor, tests its shape and jumps to its entry.
    TwoLoads,
    /// The callee makes the tests; the entry is still two loads away.
    TwoLoadsCallee,
    /// The callee makes the tests; the closure holds the entry itself.
    OneLoad,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Floats {
    Exit,
    Box,
    BoxCarry,
    Tagged,
    TaggedCarry,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Join {
    Fragments,
    /// Cranelift's ordinary calls and returns over the same frames, in the `Tail` convention.
    NativeTail,
    /// The same in the platform's own convention, for a body with no tail call.
    NativeHost,
}
#[derive(Clone, Copy, Debug)]
pub struct Form {
    pub join: Join,
    pub entry: Entry,
    pub floats: Floats,
    pub fill: bool,
    /// A self tail call is known to be one: a loop.
    pub known: bool,
    /// The float half of an operation that could be either is moved out of the way.
    pub cold: bool,
    /// The checks the study's C model leaves out: redefined primitives, the entry count, the harmless value.
    pub extras: bool,
}
impl Form {
    pub const DESIGN: Form = Form {
        join: Join::Fragments,
        entry: Entry::TwoLoads,
        floats: Floats::TaggedCarry,
        fill: false,
        known: false,
        cold: false,
        extras: true,
    };
}

/// Addresses the translator may embed.
pub struct Places {
    pub desc: u64,
    pub global: Box<dyn Fn(&str) -> u64>,
}
pub struct Fragment {
    pub start: usize,
    pub bytes: Vec<u8>,
    pub align: u32,
    pub relocs: Vec<(u32, usize)>,
    pub text: Option<String>,
}

pub struct Compiler {
    pub isa: OwnedTargetIsa,
    pub ctx: Context,
    pub fb: FunctionBuilderContext,
    pub text: bool,
    pub clif: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Any,
    Fix,
    Flo,
    Pair,
    Clo,
    Vec,
}
#[derive(Clone)]
struct State {
    w: Vec<bool>,
    d: Vec<bool>,
    k: Vec<Kind>,
}
impl State {
    fn meet(&mut self, o: &State) {
        for i in 0..self.w.len() {
            self.w[i] &= o.w[i];
            self.d[i] &= o.d[i];
            if self.k[i] != o.k[i] {
                self.k[i] = Kind::Any
            }
        }
    }
}

pub fn isa(verify: bool, single_pass: bool, optimize: bool) -> OwnedTargetIsa {
    let mut f = settings::builder();
    let x64 = cfg!(target_arch = "x86_64");
    for (k, v) in [
        ("opt_level", if optimize { "speed" } else { "none" }),
        ("enable_verifier", if verify { "true" } else { "false" }),
        ("regalloc_checker", if verify { "true" } else { "false" }),
        ("unwind_info", "false"),
        ("enable_probestack", "false"),
        ("is_pic", "false"),
        ("preserve_frame_pointers", if x64 { "true" } else { "false" }),
        ("regalloc_algorithm", if single_pass { "single_pass" } else { "backtracking" }),
    ] {
        f.set(k, v).unwrap()
    }
    let mut b = native::builder().unwrap();
    if cfg!(target_arch = "aarch64") {
        b.set("sign_return_address", "false").unwrap()
    }
    b.finish(settings::Flags::new(f)).unwrap()
}

pub fn trusted() -> MemFlagsData {
    MemFlagsData::trusted()
}

struct T<'a, 'b> {
    b: FunctionBuilder<'a>,
    body: &'b Body,
    form: Form,
    places: &'b Places,
    vm: Value,
    /// The pointer the fragment was given, and how far its own frame is from it: 0, or a frame back after a return.
    base: Value,
    delta: i32,
    w: HashMap<u16, Variable>,
    d: HashMap<u16, Variable>,
    st: State,
    cond: HashMap<u16, Value>,
    exits: HashMap<usize, ir::Block>,
    pc: usize,
    tail_sig: ir::SigRef,
    names: HashMap<usize, ir::FuncRef>,
    header: Option<ir::Block>,
    decoded_args: Vec<u16>,
    clo: Value,
    host: CallConv,
    numeric: Vec<bool>,
}

impl<'a, 'b> T<'a, 'b> {
    fn iconst(&mut self, n: i64) -> Value {
        self.b.ins().iconst(I64, n)
    }
    fn load(&mut self, p: Value, off: i32) -> Value {
        self.b.ins().load(I64, trusted(), p, off)
    }
    fn store(&mut self, v: Value, p: Value, off: i32) {
        self.b.ins().store(trusted(), v, p, off);
    }
    fn load_fp(&mut self, off: i32) -> Value {
        self.b.ins().load(I64, trusted(), self.base, off + self.delta)
    }
    fn store_fp(&mut self, v: Value, off: i32) {
        self.b.ins().store(trusted(), v, self.base, off + self.delta);
    }
    /// The address `off` bytes into this frame, for handing on.
    fn frame(&mut self, off: i32) -> Value {
        let n = off + self.delta;
        if n == 0 { self.base } else { self.b.ins().iadd_imm_s(self.base, n as i64) }
    }
    fn exit_block(&mut self) -> ir::Block {
        let pc = self.pc;
        if let Some(b) = self.exits.get(&pc) {
            return *b;
        }
        let b = self.b.create_block();
        self.b.set_cold_block(b);
        self.exits.insert(pc, b);
        b
    }
    /// Leave with this bytecode's program counter if `bad`.
    fn guard(&mut self, bad: Value) {
        let e = self.exit_block();
        let on = self.b.create_block();
        self.b.ins().brif(bad, e, &[], on, &[]);
        self.b.switch_to_block(on);
        self.b.seal_block(on);
    }
    fn var(&mut self, r: u16) -> Variable {
        let b = &mut self.b;
        *self.w.entry(r).or_insert_with(|| b.declare_var(I64))
    }
    fn dvar(&mut self, r: u16) -> Variable {
        let b = &mut self.b;
        *self.d.entry(r).or_insert_with(|| b.declare_var(F64))
    }
    fn read(&mut self, r: u16) -> Value {
        let v = self.var(r);
        if !self.st.w[r as usize] {
            let x = self.load_fp(slot(r));
            self.b.def_var(v, x);
            self.st.w[r as usize] = true;
            return x;
        }
        self.b.use_var(v)
    }
    /// A register's new value, in its variable and in its frame slot.
    fn write(&mut self, r: u16, x: Value, k: Kind) {
        self.store_fp(x, slot(r));
        self.hold(r, x, k)
    }
    fn hold(&mut self, r: u16, x: Value, k: Kind) {
        let v = self.var(r);
        self.b.def_var(v, x);
        let i = r as usize;
        self.st.w[i] = true;
        self.st.d[i] = false;
        self.st.k[i] = k;
        self.cond.remove(&r);
    }
    fn hold_double(&mut self, r: u16, d: Value) {
        let v = self.dvar(r);
        self.b.def_var(v, d);
        self.st.d[r as usize] = true;
    }
    fn kind(&self, r: u16) -> Kind {
        self.st.k[r as usize]
    }
    fn tag_is_not(&mut self, x: Value, mask: i64, tag: i64) -> Value {
        let t = self.b.ins().band_imm_s(x, mask);
        self.b.ins().icmp_imm_s(IntCC::NotEqual, t, tag)
    }
    fn need(&mut self, r: u16, k: Kind) -> Value {
        let x = self.read(r);
        if self.kind(r) == k {
            return x;
        }
        let bad = match k {
            Kind::Fix => self.tag_is_not(x, 7, 0),
            Kind::Pair => self.tag_is_not(x, 15, T_PAIR),
            Kind::Clo => self.tag_is_not(x, 15, T_CLO),
            Kind::Vec => self.tag_is_not(x, 15, T_VEC),
            _ => unreachable!(),
        };
        self.guard(bad);
        self.st.k[r as usize] = k;
        x
    }
    fn need_fix2(&mut self, a: u16, b: u16) -> (Value, Value) {
        let (x, y) = (self.read(a), self.read(b));
        match (self.kind(a) == Kind::Fix, self.kind(b) == Kind::Fix) {
            (true, true) => {}
            (false, true) => {
                self.need(a, Kind::Fix);
            }
            (true, false) => {
                self.need(b, Kind::Fix);
            }
            _ => {
                let o = if a == b { x } else { self.b.ins().bor(x, y) };
                let bad = self.tag_is_not(o, 7, 0);
                self.guard(bad);
                self.st.k[a as usize] = Kind::Fix;
                self.st.k[b as usize] = Kind::Fix;
            }
        }
        (x, y)
    }
    fn boolean(&mut self, c: Value) -> Value {
        let z = self.b.ins().uextend(I64, c);
        let s = self.b.ins().ishl_imm(z, 3);
        self.b.ins().bor_imm_u(s, 1)
    }
    fn write_bool(&mut self, r: u16, c: Value) {
        let w = self.boolean(c);
        self.write(r, w, Kind::Any);
        self.cond.insert(r, c);
    }

    // ── floats ──
    fn carries(&self) -> bool {
        matches!(self.form.floats, Floats::BoxCarry | Floats::TaggedCarry)
    }
    fn tagged(&self) -> bool {
        matches!(self.form.floats, Floats::Tagged | Floats::TaggedCarry)
    }
    fn decode_word(&mut self, x: Value) -> Value {
        let r = self.b.ins().rotr_imm(x, 4);
        let k = self.iconst(BIAS);
        let bits = self.b.ins().iadd(r, k);
        self.b.ins().bitcast(F64, MemFlagsData::new(), bits)
    }
    /// The number a word stands for if it is a flonum; anything else gives a useless one. A box has to be tested first.
    fn decode_any(&mut self, x: Value) -> Value {
        if self.tagged() {
            return self.decode_word(x);
        }
        let v = self.b.declare_var(F64);
        let z = self.b.ins().f64const(0.0);
        self.b.def_var(v, z);
        let (a, c, on) = (self.b.create_block(), self.b.create_block(), self.b.create_block());
        let no = self.tag_is_not(x, 15, T_HDR);
        self.b.ins().brif(no, on, &[], a, &[]);
        self.b.switch_to_block(a);
        self.b.seal_block(a);
        let h = self.b.ins().uload8(I64, trusted(), x, -15);
        let no = self.b.ins().icmp_imm_s(IntCC::NotEqual, h, FLO_HEADER);
        self.b.ins().brif(no, on, &[], c, &[]);
        self.b.switch_to_block(c);
        self.b.seal_block(c);
        let d = self.b.ins().load(F64, trusted(), x, 8 - 15);
        self.b.def_var(v, d);
        self.b.ins().jump(on, &[]);
        self.b.switch_to_block(on);
        self.b.seal_block(on);
        self.b.use_var(v)
    }
    /// The number a register holds, tested if it is not known to be a flonum.
    fn number(&mut self, r: u16) -> Value {
        let x = self.read(r);
        let known = self.kind(r) == Kind::Flo;
        if !known {
            if self.tagged() {
                let bad = self.tag_is_not(x, 6, 2);
                self.guard(bad)
            } else {
                let bad = self.tag_is_not(x, 15, T_HDR);
                self.guard(bad);
                let h = self.b.ins().uload8(I64, trusted(), x, -15);
                let bad = self.b.ins().icmp_imm_s(IntCC::NotEqual, h, FLO_HEADER);
                self.guard(bad)
            }
            self.st.k[r as usize] = Kind::Flo;
        }
        if self.st.d[r as usize] {
            let v = self.dvar(r);
            return self.b.use_var(v);
        }
        let d = if self.tagged() { self.decode_word(x) } else { self.b.ins().load(F64, trusted(), x, 8 - 15) };
        if self.carries() {
            self.hold_double(r, d)
        }
        d
    }
    /// The word of a float result. One with no word of its own (a zero, a huge or tiny magnitude) leaves.
    fn flonum(&mut self, d: Value) -> Value {
        if self.tagged() {
            let bits = self.b.ins().bitcast(I64, MemFlagsData::new(), d);
            let k = self.iconst(BIAS);
            let t = self.b.ins().isub(bits, k);
            let w = self.b.ins().rotl_imm(t, 4);
            let bad = self.tag_is_not(w, 6, 2);
            self.guard(bad);
            return w;
        }
        // A box: bump the pointer. A full buffer starts again at its beginning, so no collection is counted.
        let vm = self.vm;
        let p = self.load(vm, AP);
        let q = self.b.ins().iadd_imm_s(p, 16);
        let lim = self.load(vm, AP_LIMIT);
        let (cold, on) = (self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(cold);
        let v = self.b.declare_var(I64);
        self.b.def_var(v, p);
        let full = self.b.ins().icmp(IntCC::UnsignedGreaterThan, q, lim);
        self.b.ins().brif(full, cold, &[], on, &[]);
        self.b.switch_to_block(cold);
        self.b.seal_block(cold);
        let base = self.load(vm, AP_BASE);
        self.b.def_var(v, base);
        self.b.ins().jump(on, &[]);
        self.b.switch_to_block(on);
        self.b.seal_block(on);
        let p = self.b.use_var(v);
        let q = self.b.ins().iadd_imm_s(p, 16);
        self.store(q, vm, AP);
        let h = self.iconst(FLO_HEADER);
        self.store(h, p, 0);
        self.b.ins().store(trusted(), d, p, 8);
        self.b.ins().iadd_imm_s(p, T_HDR)
    }
    /// `+`, `-`, `*`, `<` and `=` over two fixnums or two flonums. `fix` and `flo` answer the result, a word or a truth value.
    fn arith(
        &mut self,
        a: u16,
        b: u16,
        dst: Option<u16>,
        fix: impl Fn(&mut Self, Value, Value) -> Value,
        flo: impl Fn(&mut Self, Value, Value) -> Value,
    ) -> Option<Value> {
        let (ka, kb) = (self.kind(a), self.kind(b));
        let floats = self.form.floats != Floats::Exit;
        let only_fix = !floats || ka == Kind::Fix || kb == Kind::Fix;
        let only_flo = floats && (ka == Kind::Flo || kb == Kind::Flo);
        if only_fix {
            let (x, y) = self.need_fix2(a, b);
            let r = fix(self, x, y);
            if let Some(d) = dst {
                self.write(d, r, Kind::Fix);
                return None;
            }
            return Some(r);
        }
        if only_flo {
            let (x, y) = (self.number(a), self.number(b));
            let r = flo(self, x, y);
            if let Some(dst) = dst {
                let w = self.flonum(r);
                self.write(dst, w, Kind::Flo);
                if self.carries() && self.numeric[dst as usize] {
                    self.hold_double(dst, r)
                }
                return None;
            }
            return Some(r);
        }
        let (x, y) = (self.read(a), self.read(b));
        let o = if a == b { x } else { self.b.ins().bor(x, y) };
        let not_fix = self.tag_is_not(o, 7, 0);
        let (ff, lf, join) = (self.b.create_block(), self.b.create_block(), self.b.create_block());
        if self.form.cold {
            self.b.set_cold_block(lf)
        }
        self.b.ins().brif(not_fix, lf, &[], ff, &[]);
        self.b.seal_block(ff);
        self.b.seal_block(lf);
        let before = self.st.clone();
        let out = self.b.declare_var(if dst.is_some() { I64 } else { I8 });
        let dout = (self.carries() && dst.is_some_and(|d| self.numeric[d as usize])).then(|| self.b.declare_var(F64));
        self.b.switch_to_block(ff);
        let r = fix(self, x, y);
        self.b.def_var(out, r);
        if let Some(v) = dout {
            let z = self.b.ins().f64const(0.0);
            self.b.def_var(v, z)
        }
        self.b.ins().jump(join, &[]);
        let mut after = self.st.clone();
        self.st = before;
        self.b.switch_to_block(lf);
        let (p, q) = (self.number(a), self.number(b));
        let r = flo(self, p, q);
        let w = if dst.is_some() { self.flonum(r) } else { r };
        self.b.def_var(out, w);
        if let Some(v) = dout {
            self.b.def_var(v, r)
        }
        self.b.ins().jump(join, &[]);
        after.meet(&self.st);
        self.st = after;
        self.b.switch_to_block(join);
        self.b.seal_block(join);
        let r = self.b.use_var(out);
        if let Some(dst) = dst {
            self.write(dst, r, Kind::Any);
            if let Some(v) = dout {
                let d = self.b.use_var(v);
                self.hold_double(dst, d)
            }
            return None;
        }
        Some(r)
    }
    fn test(&mut self, t: Test, a: u16, b: u16) -> Value {
        match t {
            Test::Lt => self
                .arith(
                    a,
                    b,
                    None,
                    |t, x, y| t.b.ins().icmp(IntCC::SignedLessThan, x, y),
                    |t, x, y| t.b.ins().fcmp(FloatCC::LessThan, x, y),
                )
                .unwrap(),
            Test::NumEq => self
                .arith(
                    a,
                    b,
                    None,
                    |t, x, y| t.b.ins().icmp(IntCC::Equal, x, y),
                    |t, x, y| t.b.ins().fcmp(FloatCC::Equal, x, y),
                )
                .unwrap(),
            Test::Eq => {
                let (x, y) = (self.read(a), self.read(b));
                self.b.ins().icmp(IntCC::Equal, x, y)
            }
            Test::Null => {
                let x = self.read(a);
                self.b.ins().icmp_imm_s(IntCC::Equal, x, NULL)
            }
            Test::Not => {
                if let Some(c) = self.cond.get(&a).copied() {
                    return self.b.ins().icmp_imm_s(IntCC::Equal, c, 0);
                }
                let x = self.read(a);
                self.b.ins().icmp_imm_s(IntCC::Equal, x, FALSE)
            }
            Test::Pair | Test::Vector => {
                let x = self.read(a);
                let m = self.b.ins().band_imm_s(x, 15);
                self.b.ins().icmp_imm_s(IntCC::Equal, m, if t == Test::Pair { T_PAIR } else { T_VEC })
            }
        }
    }
    fn checked(&mut self, r: (Value, Value)) -> Value {
        self.guard(r.1);
        r.0
    }

    /// Leave if the program has redefined a primitive this code has inline.
    fn unshadowed(&mut self) {
        let vm = self.vm;
        let s = self.load(vm, SHADOW);
        let m = self.b.ins().band_imm_s(s, 0xfff);
        let bad = self.b.ins().icmp_imm_s(IntCC::NotEqual, m, 0);
        self.guard(bad)
    }

    // ── calls ──
    /// The tests before a call through `f`, whose frame would start `new` bytes into this one: a procedure of this many arguments, and
    /// room for its frame, which is the poll too. Answers the address to jump to.
    fn callee(&mut self, f: u16, new: i32, argc: usize) -> Value {
        let c = self.need(f, Kind::Clo);
        if self.form.entry == Entry::OneLoad {
            return self.load(c, -5);
        }
        let code = self.load(c, -5);
        if self.form.entry == Entry::TwoLoads {
            let shape = self.load(code, D_SHAPE);
            let n = self.b.ins().ireduce(I32, shape);
            let bad = self.b.ins().icmp_imm_u(IntCC::NotEqual, n, argc as i64);
            self.guard(bad);
            let bytes = self.b.ins().ushr_imm(shape, 32);
            let end = self.b.ins().iadd(self.base, bytes);
            let n = new + self.delta;
            let end = if n == 0 { end } else { self.b.ins().iadd_imm_s(end, n as i64) };
            let vm = self.vm;
            let lim = self.load(vm, LIMIT);
            let bad = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, end, lim);
            self.guard(bad);
        }
        self.load(code, D_ENTRY)
    }
    fn jump_args(&mut self, fp: Value, word: Value, argc: usize) -> Vec<Value> {
        let mut a = vec![self.vm, fp, word];
        if self.form.entry != Entry::TwoLoads {
            let n = self.iconst(argc as i64);
            a.push(n)
        }
        a
    }
    fn call(&mut self, dst: u16, f: u16, args: &[u16]) {
        let size = frame_bytes(self.body.regs) as i32;
        let entry = self.callee(f, size, args.len());
        let c = self.read(f);
        let vals: Vec<Value> = args.iter().map(|r| self.read(*r)).collect();
        if self.form.extras {
            let u = self.iconst(UNSPEC);
            self.store_fp(u, slot(dst))
        }
        let next = self.pc + 1;
        let m = self.b.ins().iconst(I32, (next as i64) << 3);
        self.store_fp(m, META);
        let l = self.b.ins().iconst(I32, (size as i64) << 3);
        self.store_fp(l, size + LINK);
        let r = self.iconst((dst as i64) << 35);
        self.store_fp(r, size + META);
        for (i, v) in vals.iter().enumerate() {
            self.store_fp(*v, size + slot(i as u16))
        }
        if self.form.join == Join::Fragments {
            let name = self.name(next);
            let k = self.b.ins().func_addr(I64, name);
            self.store_fp(k, size + RET);
            let new = self.frame(size);
            let a = self.jump_args(new, c, args.len());
            self.b.ins().return_call_indirect(self.tail_sig, entry, &a);
        } else {
            let new = self.frame(size);
            let a = self.jump_args(new, c, args.len());
            let i = self.b.ins().call_indirect(self.tail_sig, entry, &a);
            let r = self.b.inst_results(i)[0];
            let n = self.st.w.len();
            self.st = State { w: vec![false; n], d: vec![false; n], k: vec![Kind::Any; n] };
            self.cond.clear();
            self.write(dst, r, Kind::Any);
            // The callee may have redefined a primitive: what a fragment asks at its start, this asks after each call.
            if self.form.extras {
                self.pc = next;
                self.unshadowed()
            }
        }
    }
    fn name(&mut self, start: usize) -> ir::FuncRef {
        if let Some(f) = self.names.get(&start) {
            return *f;
        }
        let n = self.b.func.declare_imported_user_function(ir::UserExternalName::new(0, start as u32));
        let f = self.b.import_function(ir::ExtFuncData {
            name: ir::ExternalName::user(n),
            signature: self.tail_sig,
            colocated: false,
            patchable: false,
        });
        self.names.insert(start, f);
        f
    }
    fn tail_call(&mut self, f: u16, args: &[u16]) {
        let vals: Vec<Value> = args.iter().map(|r| self.read(*r)).collect();
        if let Some(h) = self.header {
            let ds: Vec<(u16, Value)> = self
                .decoded_args
                .clone()
                .into_iter()
                .map(|i| {
                    let r = args[i as usize];
                    if self.st.d[r as usize] {
                        let v = self.dvar(r);
                        return (i, self.b.use_var(v));
                    }
                    (i, self.decode_any(vals[i as usize]))
                })
                .collect();
            let vm = self.vm;
            let lim = self.load(vm, LIMIT);
            let bad = self.b.ins().icmp_imm_s(IntCC::Equal, lim, 0);
            self.guard(bad);
            for (i, v) in vals.iter().enumerate() {
                if args[i] != i as u16 {
                    self.write(i as u16, *v, Kind::Any)
                }
            }
            for (i, d) in ds {
                let v = self.dvar(i);
                self.b.def_var(v, d)
            }
            self.b.ins().jump(h, &[]);
            return;
        }
        let entry = self.callee(f, 0, args.len());
        let c = self.read(f);
        for (i, v) in vals.iter().enumerate() {
            if args[i] != i as u16 {
                self.store_fp(*v, slot(i as u16))
            }
        }
        let fp = self.frame(0);
        let a = self.jump_args(fp, c, args.len());
        self.b.ins().return_call_indirect(self.tail_sig, entry, &a);
    }
    fn ret(&mut self, r: u16) {
        let v = self.read(r);
        if self.form.join != Join::Fragments {
            self.b.ins().return_(&[v]);
            return;
        }
        let k = self.load_fp(RET);
        let none = self.b.ins().icmp_imm_s(IntCC::Equal, k, 0);
        self.guard(none);
        let fp = self.frame(0);
        let a = self.jump_args(fp, v, 0);
        self.b.ins().return_call_indirect(self.tail_sig, k, &a);
    }
    /// One helper for what is not inline: the operands are in the frame already, and the helper stores the result.
    fn helper(&mut self, dst: u16, which: i64, args: &[u16]) {
        let mut sig = Signature::new(self.host);
        for _ in 0..3 {
            sig.params.push(AbiParam::new(I64))
        }
        sig.returns.push(AbiParam::new(I64));
        let s = self.b.import_signature(sig);
        let vm = self.vm;
        let h = self.load(vm, 32);
        let fp = self.frame(0);
        let what = self.iconst(which << 32 | self.pc as i64);
        let _ = args;
        let i = self.b.ins().call_indirect(s, h, &[vm, fp, what]);
        let r = self.b.inst_results(i)[0];
        let bad = self.b.ins().icmp_imm_s(IntCC::Equal, r, 0);
        self.guard(bad);
        self.hold(dst, r, Kind::Any);
    }
    fn index(&mut self, v: u16, i: u16) -> Value {
        let x = self.need(v, Kind::Vec);
        let n = self.need(i, Kind::Fix);
        let h = self.load(x, -6);
        let len = self.b.ins().ushr_imm(h, 8);
        let k = self.b.ins().ushr_imm(n, 3);
        let bad = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, k, len);
        self.guard(bad);
        self.b.ins().iadd(x, n)
    }
}

/// Where a body's fragments start: 0, and after each reachable call that is not a tail call.
pub fn starts(body: &Body) -> Vec<usize> {
    let mut out = vec![0];
    let mut seen = vec![false; body.ops.len()];
    let mut i = 0;
    while i < out.len() {
        let mut todo = vec![out[i]];
        let mut here = vec![false; body.ops.len()];
        while let Some(pc) = todo.pop() {
            if here[pc] {
                continue;
            }
            here[pc] = true;
            match &body.ops[pc] {
                Op::Call(..) => {
                    if !seen[pc] {
                        seen[pc] = true;
                        out.push(pc + 1)
                    }
                }
                Op::TailCall(..) | Op::Return(_) | Op::Exit(_) => {}
                Op::Jump(t) => todo.push(*t),
                Op::JumpIf(_, t) | Op::JumpUnless(_, t) | Op::JumpUnlessShadowed(t) | Op::TestJump(.., t) => {
                    todo.push(pc + 1);
                    todo.push(*t)
                }
                _ => todo.push(pc + 1),
            }
        }
        i += 1;
    }
    out
}
/// Registers a float operation reads, also through a move or round a loop: only their numbers are worth carrying.
fn numeric(body: &Body, here: &[bool], known: bool) -> Vec<bool> {
    let mut u = vec![false; body.regs.max(body.args) + 1];
    loop {
        let before = u.clone();
        for (i, o) in body.ops.iter().enumerate() {
            if here[i] {
                match o {
                    Op::Add(_, a, b)
                    | Op::Sub(_, a, b)
                    | Op::Mul(_, a, b)
                    | Op::Test(Test::Lt | Test::NumEq, _, a, b)
                    | Op::TestJump(Test::Lt | Test::NumEq, _, a, b, _) => {
                        u[*a as usize] = true;
                        u[*b as usize] = true
                    }
                    Op::Move(d, s) if u[*d as usize] => u[*s as usize] = true,
                    Op::TailCall(_, a) if known => {
                        for (i, r) in a.iter().enumerate() {
                            if u[i] {
                                u[*r as usize] = true
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if u == before {
            return u;
        }
    }
}
fn reachable(body: &Body, start: usize, whole: bool) -> Vec<bool> {
    let mut here = vec![false; body.ops.len()];
    let mut todo = vec![start];
    while let Some(pc) = todo.pop() {
        if here[pc] {
            continue;
        }
        here[pc] = true;
        match &body.ops[pc] {
            Op::Call(..) => {
                if whole {
                    todo.push(pc + 1)
                }
            }
            Op::TailCall(..) | Op::Return(_) | Op::Exit(_) => {}
            Op::Jump(t) => todo.push(*t),
            Op::JumpIf(_, t) | Op::JumpUnless(_, t) | Op::JumpUnlessShadowed(t) | Op::TestJump(.., t) => {
                todo.push(pc + 1);
                todo.push(*t)
            }
            _ => todo.push(pc + 1),
        }
    }
    here
}

impl Compiler {
    pub fn new(isa: OwnedTargetIsa) -> Compiler {
        Compiler { isa, ctx: Context::new(), fb: FunctionBuilderContext::new(), text: false, clif: false }
    }
    pub fn signature(&self, form: &Form) -> Signature {
        let mut s =
            Signature::new(if form.join == Join::NativeHost { self.isa.default_call_conv() } else { CallConv::Tail });
        for _ in 0..(if form.entry == Entry::TwoLoads { 3 } else { 4 }) {
            s.params.push(AbiParam::new(I64))
        }
        for _ in 0..(if form.join == Join::Fragments { 2 } else { 1 }) {
            s.returns.push(AbiParam::new(I64))
        }
        s
    }
    /// The entry function: the platform's convention outside, a fragment's inside.
    pub fn entry(&mut self, form: &Form) -> Vec<u8> {
        let inner = self.signature(form);
        let mut sig = Signature::new(self.isa.default_call_conv());
        for _ in 0..5 {
            sig.params.push(AbiParam::new(I64))
        }
        for _ in 0..2 {
            sig.returns.push(AbiParam::new(I64))
        }
        self.ctx.func = ir::Function::with_name_signature(UserFuncName::user(1, 0), sig);
        let mut b = FunctionBuilder::new(&mut self.ctx.func, &mut self.fb);
        let e = b.create_block();
        b.append_block_params_for_function_params(e);
        b.switch_to_block(e);
        let p = b.block_params(e).to_vec();
        let n = inner.params.len();
        let s = b.import_signature(inner);
        let i = b.ins().call_indirect(s, p[0], &p[1..=n]);
        let mut r = b.inst_results(i).to_vec();
        if r.len() == 1 {
            r.push(p[2])
        }
        b.ins().return_(&r);
        b.seal_all_blocks();
        b.finalize(self.isa.frontend_config());
        self.finish(0).bytes
    }
    pub fn finish(&mut self, start: usize) -> Fragment {
        if self.clif {
            println!("{}", self.ctx.func.display())
        }
        self.ctx.set_disasm(self.text);
        let code = self.ctx.compile(&*self.isa, &mut Default::default()).unwrap_or_else(|e| panic!("{e:?}"));
        let relocs = code
            .buffer
            .relocs()
            .iter()
            .map(|r| {
                assert_eq!(r.kind, Reloc::Abs8, "a relocation the installer does not know");
                assert_eq!(r.addend, 0);
                let crate::clif::RelocTarget::ExternalName(ir::ExternalName::User(n)) = &r.target else {
                    panic!("{:?}", r.target)
                };
                (r.offset, n.as_u32() as usize)
            })
            .collect::<Vec<_>>();
        let f = Fragment {
            start,
            bytes: code.code_buffer().to_vec(),
            align: crate::clif::alignment(code).max(8),
            relocs,
            text: code.vcode.clone(),
        };
        // `relocs` holds the names' numbers in the function; turn each into the fragment it stands for.
        let names = &self.ctx.func.params.user_named_funcs();
        let relocs = f
            .relocs
            .iter()
            .map(|(o, n)| (*o, names[ir::UserExternalNameRef::from_u32(*n as u32)].index as usize))
            .collect();
        let f = Fragment { relocs, ..f };
        self.ctx.clear();
        f
    }
    pub fn fragment(&mut self, body: &Body, start: usize, form: Form, places: &Places) -> Fragment {
        let sig = self.signature(&form);
        let whole = form.join != Join::Fragments;
        self.ctx.func = ir::Function::with_name_signature(UserFuncName::user(0, start as u32), sig.clone());
        let mut b = FunctionBuilder::new(&mut self.ctx.func, &mut self.fb);
        let e = b.create_block();
        b.append_block_params_for_function_params(e);
        b.switch_to_block(e);
        b.seal_block(e);
        let p = b.block_params(e).to_vec();
        let tail_sig = b.import_signature(sig);
        let n = body.regs.max(body.args) + 1;
        let mut t = T {
            b,
            body,
            form,
            places,
            vm: p[0],
            base: p[1],
            delta: if start == 0 { 0 } else { -(frame_bytes(body.regs) as i32) },
            w: HashMap::new(),
            d: HashMap::new(),
            st: State { w: vec![false; n], d: vec![false; n], k: vec![Kind::Any; n] },
            cond: HashMap::new(),
            exits: HashMap::new(),
            pc: start,
            tail_sig,
            names: HashMap::new(),
            header: None,
            decoded_args: vec![],
            clo: p[2],
            host: self.isa.default_call_conv(),
            numeric: vec![],
        };
        let size = frame_bytes(body.regs) as i64;
        let here = reachable(body, start, whole);
        let mut desc = None;
        if start == 0 {
            let fp = t.base;
            if form.entry != Entry::TwoLoads {
                let bad = t.b.ins().icmp_imm_u(IntCC::NotEqual, p[3], body.args as i64);
                t.guard(bad);
                let end = t.b.ins().iadd_imm_s(fp, size);
                let vm = t.vm;
                let lim = t.load(vm, LIMIT);
                let bad = t.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, end, lim);
                t.guard(bad);
            }
            let d = t.iconst(places.desc as i64);
            desc = Some(d);
            let dw = t.b.ins().iadd_imm_s(d, T_HDR);
            t.store(dw, fp, CODE);
            t.store(p[2], fp, CLO);
            let l = t.b.ins().iconst(I32, (body.regs as i64) << 3);
            t.b.ins().store(trusted(), l, fp, LINK + 4);
            if form.fill {
                let u = t.iconst(UNSPEC);
                for r in body.args..body.regs {
                    t.store(u, fp, slot(r as u16))
                }
            }
        } else {
            let Op::Call(dst, ..) = &body.ops[start - 1] else { panic!() };
            t.write(*dst, p[2], Kind::Any);
        }
        let primitives = (0..body.ops.len()).any(|i| {
            here[i]
                && matches!(
                    body.ops[i],
                    Op::Add(..)
                        | Op::Sub(..)
                        | Op::Mul(..)
                        | Op::Test(..)
                        | Op::TestJump(..)
                        | Op::AddImm(..)
                        | Op::SubImm(..)
                        | Op::LtImm(..)
                        | Op::NumEqImm(..)
                        | Op::Cons(..)
                        | Op::Car(..)
                        | Op::Cdr(..)
                        | Op::VectorRef(..)
                        | Op::VectorSet(..)
                )
        });
        if form.extras && primitives {
            t.unshadowed()
        }
        if form.extras && start == 0 {
            let d = desc.unwrap();
            let c = t.load(d, 24);
            let c = t.b.ins().iadd_imm_s(c, 1);
            t.store(c, d, 24)
        }
        t.numeric = numeric(body, &here, form.known);
        if form.known && start == 0 {
            // The registers a float operation reads: an argument among them is carried around the loop decoded.
            let used = t.numeric.clone();
            for r in 0..body.args as u16 {
                let x = t.read(r);
                if t.carries() && used[r as usize] {
                    t.decoded_args.push(r);
                    let d = t.decode_any(x);
                    t.hold_double(r, d)
                }
            }
            let h = t.b.create_block();
            t.b.ins().jump(h, &[]);
            t.b.switch_to_block(h);
            t.header = Some(h);
        }
        // Basic blocks: a block for each jump target. All jumps go forward, so a target's state is complete when it is reached.
        let mut blocks: HashMap<usize, (ir::Block, Option<State>)> = HashMap::new();
        for (i, o) in body.ops.iter().enumerate() {
            if here[i] {
                if let Op::Jump(x)
                | Op::JumpIf(_, x)
                | Op::JumpUnless(_, x)
                | Op::JumpUnlessShadowed(x)
                | Op::TestJump(.., x) = o
                {
                    assert!(*x > i, "a backward jump");
                    let b = &mut t.b;
                    blocks.entry(*x).or_insert_with(|| (b.create_block(), None));
                }
            }
        }
        let mut open = true;
        for pc in start..body.ops.len() {
            if !here[pc] {
                continue;
            }
            if let Some((blk, s)) = blocks.get(&pc).cloned() {
                if open {
                    t.b.ins().jump(blk, &[]);
                }
                t.st = match (open, s) {
                    (true, Some(mut s)) => {
                        s.meet(&t.st);
                        s
                    }
                    (true, None) => t.st.clone(),
                    (false, s) => s.unwrap(),
                };
                t.b.switch_to_block(blk);
                t.b.seal_block(blk);
                t.cond.clear();
            } else if !open {
                continue;
            }
            t.pc = pc;
            open = true;
            macro_rules! branch {
                ($c:expr, $x:expr, $when:expr) => {{
                    let c = $c;
                    let tgt = blocks.get_mut($x).unwrap();
                    match &mut tgt.1 {
                        Some(s) => s.meet(&t.st),
                        None => tgt.1 = Some(t.st.clone()),
                    }
                    let tb = tgt.0;
                    let on = t.b.create_block();
                    if $when {
                        t.b.ins().brif(c, tb, &[], on, &[]);
                    } else {
                        t.b.ins().brif(c, on, &[], tb, &[]);
                    }
                    t.b.switch_to_block(on);
                    t.b.seal_block(on);
                }};
            }
            match &body.ops[pc] {
                Op::Imm(d, w) => {
                    let v = t.iconst(*w as i64);
                    t.write(*d, v, if w & 7 == 0 { Kind::Fix } else { Kind::Any })
                }
                Op::Const(d, i) => match body.consts.get(*i).copied().flatten() {
                    Some(x) if form.floats != Floats::Exit => {
                        let w = if t.tagged() {
                            (x.to_bits().wrapping_sub(BIAS as u64)).rotate_left(4)
                        } else {
                            places.desc + 32 + 16 * *i as u64 + 15
                        };
                        let v = t.iconst(w as i64);
                        t.write(*d, v, Kind::Flo);
                        let f = t.b.ins().f64const(x);
                        t.hold_double(*d, f)
                    }
                    _ => {
                        let k = t.iconst(places.desc as i64);
                        let v = t.load(k, 32 + 8 * *i as i32);
                        t.write(*d, v, Kind::Any)
                    }
                },
                Op::Move(d, s) => {
                    let v = t.read(*s);
                    let k = t.kind(*s);
                    let dd = t.st.d[*s as usize].then(|| {
                        let x = t.dvar(*s);
                        t.b.use_var(x)
                    });
                    t.write(*d, v, k);
                    if let Some(x) = dd {
                        t.hold_double(*d, x)
                    }
                }
                Op::LoadClosure(d, i) => {
                    let c = if start == 0 && !whole { t.clo } else { t.load_fp(CLO) };
                    let v = t.load(c, 8 + 8 * *i as i32 - 5);
                    t.write(*d, v, Kind::Any)
                }
                Op::LoadGlobal(d, name) => {
                    if form.known
                        && matches!(body.ops.iter().rev().find(|o| matches!(o, Op::TailCall(..))), Some(Op::TailCall(f, _)) if f == d)
                    {
                        let v = t.iconst(UNSPEC);
                        t.hold(*d, v, Kind::Any);
                        continue;
                    }
                    let r = t.iconst((places.global)(name) as i64);
                    let cell = t.load(r, 16);
                    let v = t.load(cell, 8 - 15);
                    let bad = t.b.ins().icmp_imm_s(IntCC::Equal, v, UNBOUND);
                    t.guard(bad);
                    t.write(*d, v, Kind::Any)
                }
                Op::ReadCell(d, c) => {
                    let c = t.read(*c);
                    let v = t.load(c, 8 - 15);
                    t.write(*d, v, Kind::Any)
                }
                Op::WriteCell(c, s) => {
                    let c = t.read(*c);
                    let v = t.read(*s);
                    t.store(v, c, 8 - 15)
                }
                Op::AllocCell(d, s) => t.helper(*d, 1, &[*s]),
                Op::MakeClosure(d, a) => t.helper(*d, 2, a),
                Op::Prim(d, a) => t.helper(*d, 3, a),
                Op::Jump(x) => {
                    let tgt = blocks.get_mut(x).unwrap();
                    match &mut tgt.1 {
                        Some(s) => s.meet(&t.st),
                        None => tgt.1 = Some(t.st.clone()),
                    }
                    let tb = tgt.0;
                    t.b.ins().jump(tb, &[]);
                    open = false
                }
                Op::JumpIf(c, x) => {
                    let v = match t.cond.get(c) {
                        Some(c) => *c,
                        None => {
                            let w = t.read(*c);
                            t.b.ins().icmp_imm_s(IntCC::NotEqual, w, FALSE)
                        }
                    };
                    branch!(v, x, true)
                }
                Op::JumpUnless(c, x) => {
                    let v = match t.cond.get(c) {
                        Some(c) => *c,
                        None => {
                            let w = t.read(*c);
                            t.b.ins().icmp_imm_s(IntCC::NotEqual, w, FALSE)
                        }
                    };
                    branch!(v, x, false)
                }
                Op::JumpUnlessShadowed(x) => {
                    let vm = t.vm;
                    let s = t.load(vm, SHADOW);
                    let m = t.b.ins().band_imm_s(s, 1 << 16);
                    branch!(m, x, false)
                }
                Op::Call(d, f, a) => {
                    t.call(*d, *f, a);
                    open = whole
                }
                Op::TailCall(f, a) => {
                    t.tail_call(*f, a);
                    open = false
                }
                Op::Return(r) => {
                    t.ret(*r);
                    open = false
                }
                Op::Add(d, a, b) => {
                    t.arith(
                        *a,
                        *b,
                        Some(*d),
                        |t, x, y| {
                            let r = t.b.ins().sadd_overflow(x, y);
                            t.checked(r)
                        },
                        |t, x, y| t.b.ins().fadd(x, y),
                    );
                }
                Op::Sub(d, a, b) => {
                    t.arith(
                        *a,
                        *b,
                        Some(*d),
                        |t, x, y| {
                            let r = t.b.ins().ssub_overflow(x, y);
                            t.checked(r)
                        },
                        |t, x, y| t.b.ins().fsub(x, y),
                    );
                }
                Op::Mul(d, a, b) => {
                    t.arith(
                        *a,
                        *b,
                        Some(*d),
                        |t, x, y| {
                            let x = t.b.ins().sshr_imm(x, 3);
                            let r = t.b.ins().smul_overflow(x, y);
                            t.checked(r)
                        },
                        |t, x, y| t.b.ins().fmul(x, y),
                    );
                }
                Op::AddImm(d, a, n) => {
                    let x = t.need(*a, Kind::Fix);
                    let y = t.iconst(*n);
                    let r = t.b.ins().sadd_overflow(x, y);
                    let r = t.checked(r);
                    t.write(*d, r, Kind::Fix)
                }
                Op::SubImm(d, a, n) => {
                    let x = t.need(*a, Kind::Fix);
                    let y = t.iconst(*n);
                    let r = t.b.ins().ssub_overflow(x, y);
                    let r = t.checked(r);
                    t.write(*d, r, Kind::Fix)
                }
                Op::LtImm(d, a, n) => {
                    let x = t.need(*a, Kind::Fix);
                    let c = t.b.ins().icmp_imm_s(IntCC::SignedLessThan, x, *n);
                    t.write_bool(*d, c)
                }
                Op::NumEqImm(d, a, n) => {
                    let x = t.need(*a, Kind::Fix);
                    let c = t.b.ins().icmp_imm_s(IntCC::Equal, x, *n);
                    t.write_bool(*d, c)
                }
                Op::Test(k, d, a, b) => {
                    let c = t.test(*k, *a, *b);
                    t.write_bool(*d, c)
                }
                Op::TestJump(k, d, a, b, x) => {
                    let c = t.test(*k, *a, *b);
                    t.write_bool(*d, c);
                    branch!(c, x, false)
                }
                Op::Car(d, s) => {
                    let p = t.need(*s, Kind::Pair);
                    let v = t.load(p, -4);
                    t.write(*d, v, Kind::Any)
                }
                Op::Cdr(d, s) => {
                    let p = t.need(*s, Kind::Pair);
                    let v = t.load(p, 4);
                    t.write(*d, v, Kind::Any)
                }
                Op::Cons(d, a, b) => {
                    let (x, y) = (t.read(*a), t.read(*b));
                    let vm = t.vm;
                    let p = t.load(vm, AP);
                    let q = t.b.ins().iadd_imm_s(p, 16);
                    let l = t.load(vm, AP_LIMIT);
                    let full = t.b.ins().icmp(IntCC::UnsignedGreaterThan, q, l);
                    t.guard(full);
                    t.store(q, vm, AP);
                    t.store(x, p, 0);
                    t.store(y, p, 8);
                    let w = t.b.ins().iadd_imm_s(p, T_PAIR);
                    t.write(*d, w, Kind::Pair)
                }
                Op::VectorRef(d, v, i) => {
                    let a = t.index(*v, *i);
                    let x = t.load(a, 8 - 6);
                    t.write(*d, x, Kind::Any)
                }
                Op::VectorSet(d, v, i, s) => {
                    let a = t.index(*v, *i);
                    let x = t.read(*s);
                    t.store(x, a, 8 - 6);
                    let u = t.iconst(UNSPEC);
                    t.write(*d, u, Kind::Any)
                }
                Op::Exit(_) => {
                    let e = t.exit_block();
                    t.b.ins().jump(e, &[]);
                    open = false
                }
            }
        }
        for (pc, e) in std::mem::take(&mut t.exits) {
            t.b.switch_to_block(e);
            if form.join == Join::Fragments {
                let k = t.iconst(1 << 32 | pc as i64);
                let fp = t.frame(0);
                t.b.ins().return_(&[k, fp]);
            } else {
                t.b.ins().trap(ir::TrapCode::unwrap_user(1));
            }
        }
        t.b.seal_all_blocks();
        t.b.finalize(self.isa.frontend_config());
        self.finish(start)
    }
}
