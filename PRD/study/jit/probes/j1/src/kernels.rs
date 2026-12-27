//! The timing kernels: real bytecode, translated, installed and run over the VM's own frame layout.
use crate::{mem::{CodeMem, counters}, parse::{Body, Op, listing}, translate::*};
use std::collections::HashMap;

pub struct Kernel { pub name: &'static str, pub body: Body, pub args: Vec<Arg>, pub units: u64, pub want: Want }
#[derive(Clone)] pub enum Arg { Fix(i64), Flo(f64), Vector(usize) }
pub enum Want { Fix(i64), Flo(f64) }

pub fn all() -> Vec<Kernel> {
    let bodies = listing(include_str!("../kernels.txt"));
    let get = |args: usize, regs: usize, consts: &[f64]| { let mut m = bodies.iter().filter(|b| b.args == args && b.regs == regs); let mut b = m.next().unwrap().clone(); assert!(m.next().is_none()); b.consts = consts.iter().map(|c| Some(*c)).collect(); b };
    let n = 1_000_000i64;
    let ema = (0..n).fold(1.5f64, |x, _| x * 0.5 + 1.0);
    let mand = { let (mut zr, mut zi) = (0.1f64, 0.2f64); for _ in 0..n { let (a, b) = (zr * zr, zi * zi); assert!(!(1e9 < a + b)); let p = zr * zi; let r = a - b + -0.5; zi = p + p + 0.25; zr = r } zr };
    let sum = (1..=1023).rev().fold(1.0f64, |s, i| s + (i as f64 * 0.25 + 1.0));
    use Arg::*;
    vec![
        Kernel { name: "fib", body: get(1, 13, &[]), args: vec![Fix(27)], units: 635_621, want: Want::Fix(196_418) },
        Kernel { name: "tak", body: get(3, 17, &[]), args: vec![Fix(18), Fix(12), Fix(6)], units: 63_609, want: Want::Fix(7) },
        Kernel { name: "loop", body: get(2, 12, &[]), args: vec![Fix(n), Fix(0)], units: n as u64, want: Want::Fix(n * (n + 1) / 2) },
        Kernel { name: "ema", body: get(2, 14, &[0.5, 1.0]), args: vec![Fix(n), Flo(1.5)], units: n as u64, want: Want::Flo(ema) },
        Kernel { name: "mand", body: get(5, 24, &[1e9]), args: vec![Fix(n), Flo(0.1), Flo(0.2), Flo(-0.5), Flo(0.25)], units: n as u64, want: Want::Flo(mand) },
        Kernel { name: "sum", body: get(3, 16, &[]), args: vec![Fix(1023), Flo(1.0), Vector(1024)], units: 1023, want: Want::Flo(sum) },
    ]
}
/// The forms by name, each a list of words joined by `+`.
pub fn form(s: &str) -> Form {
    let mut f = Form::DESIGN;
    for w in s.split('+') { match w {
        "design" => {} "fill" => f.fill = true, "lean" => f.extras = false, "known" => f.known = true,
        "callee" => f.entry = Entry::TwoLoadsCallee, "oneload" => f.entry = Entry::OneLoad,
        "nat" => f.join = Join::NativeTail, "nathost" => f.join = Join::NativeHost,
        "nofloat" => f.floats = Floats::Exit, "box" => f.floats = Floats::Box, "boxc" => f.floats = Floats::BoxCarry, "self" => f.floats = Floats::Tagged, "track" => f.floats = Floats::TaggedCarry,
        _ => panic!("no such form: {w}") } }
    f
}
pub struct World { pub vm: Box<Vm>, desc: Box<Desc>, stack: *mut u64, record: Box<[u64; 4]>, cell: Box<Aligned>, clo: Box<Aligned>, vector: Vec<u64>, boxes: Vec<u64>, _heap: Vec<u64> }
#[repr(C, align(16))] pub struct Aligned([u64; 4]);
const STACK: usize = 1 << 26;
fn aligned(v: &[u64]) -> u64 { (v.as_ptr() as u64).next_multiple_of(16) }
pub fn tag(x: f64) -> u64 { let w = x.to_bits().wrapping_sub(BIAS as u64).rotate_left(4); assert!(w & 6 == 2); w }
pub fn untag(w: u64) -> f64 { assert!(w & 6 == 2, "{w:x}"); f64::from_bits(w.rotate_right(4).wrapping_add(BIAS as u64)) }

impl World {
    /// `buffer` is the allocation buffer's size in bytes: it sets what boxes cost in cache traffic.
    pub fn new(buffer: usize) -> World {
        let stack = unsafe { libc::mmap(std::ptr::null_mut(), STACK, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_ANON | libc::MAP_PRIVATE, -1, 0) } as *mut u64;
        let heap = vec![0u64; buffer / 8 + 2]; let ap = aligned(&heap);
        let vm = Box::new(Vm { ap, ap_limit: ap + buffer as u64, ap_base: ap, shadow: 0, helper: 0, pad: 0, reg_limit: stack as u64 + STACK as u64 });
        World { vm, desc: Box::new(Desc { header: 0, entry: 0, argc: 0, bytes: 0, count: 0, consts: [0; 512] }), stack, record: Box::new([0; 4]), cell: Box::new(Aligned([0; 4])), clo: Box::new(Aligned([0; 4])), vector: vec![0; 1100], boxes: vec![0; 2200], _heap: heap }
    }
    fn flo(&mut self, x: f64, f: &Form, i: usize) -> u64 {
        if matches!(f.floats, Floats::Tagged | Floats::TaggedCarry | Floats::Exit) { return tag(x) }
        let p = aligned(&self.boxes) as *mut u64; unsafe { *p.add(2 * i) = FLO_HEADER as u64; *p.add(2 * i + 1) = x.to_bits(); p.add(2 * i) as u64 + 15 }
    }
    pub fn places(&self) -> Places { let r = self.record.as_ptr() as u64; Places { desc: &*self.desc as *const Desc as u64, global: Box::new(move |_| r) } }
}
pub struct Installed { pub mem: CodeMem, pub entry: extern "C" fn(u64, *mut Vm, *mut u64, u64, u64) -> [u64; 2], pub start: u64 }
/// Puts fragments behind the entry function, `pad` bytes into the chunk, and fills in the addresses they left open.
pub fn install(entry: &[u8], frags: &[Fragment], pad: usize) -> Installed {
    let mut at = entry.len().next_multiple_of(64) + pad; let mut where_ = HashMap::new();
    for f in frags { at = at.next_multiple_of(f.align as usize); where_.insert(f.start, at); at += f.bytes.len() }
    let mem = CodeMem::new(at);
    unsafe {
        std::ptr::copy_nonoverlapping(entry.as_ptr(), mem.base, entry.len());
        for f in frags { let p = mem.base.add(where_[&f.start]); std::ptr::copy_nonoverlapping(f.bytes.as_ptr(), p, f.bytes.len());
            for (o, to) in &f.relocs { (p.add(*o as usize) as *mut u64).write_unaligned(mem.base as u64 + where_[to] as u64) } }
        mem.seal(); let start = mem.base as u64 + where_[&0] as u64; Installed { entry: std::mem::transmute(mem.base), start, mem }
    }
}
impl Drop for Installed { fn drop(&mut self) { unsafe { libc::munmap(self.mem.base.cast(), self.mem.len); } } }

pub struct Built { pub form: Form, pub entry: Vec<u8>, pub frags: Vec<Fragment> }
pub fn build(c: &mut Compiler, k: &Kernel, form: Form, w: &World) -> Built {
    let p = w.places(); let starts = if form.join == Join::Fragments { starts(&k.body) } else { vec![0] };
    Built { form, entry: c.entry(&form), frags: starts.iter().map(|s| c.fragment(&k.body, *s, form, &p)).collect() }
}
impl World {
    pub fn load(&mut self, k: &Kernel, b: &Built, at: &Installed) {
        self.desc.entry = at.start; self.desc.argc = k.body.args as u32; self.desc.bytes = frame_bytes(k.body.regs) as u32;
        let boxed = matches!(b.form.floats, Floats::Box | Floats::BoxCarry);
        for (i, c) in k.body.consts.iter().enumerate() { let c = c.unwrap(); if boxed { self.desc.consts[2 * i] = FLO_HEADER as u64; self.desc.consts[2 * i + 1] = c.to_bits() } else { self.desc.consts[i] = tag(c) } }
        let clo = &self.clo.0 as *const _ as u64 + T_CLO as u64; let cell = &self.cell.0 as *const _ as u64 + T_HDR as u64;
        self.clo.0[0] = if b.form.entry == Entry::OneLoad { at.start } else { &*self.desc as *const Desc as u64 + T_HDR as u64 }; self.clo.0[1] = cell; self.cell.0[1] = clo; self.record[2] = cell;
        let p = aligned(&self.vector) as *mut u64; unsafe { *p = 1024 << 8 | 3; for i in 0..1024 { *p.add(1 + i) = self.flo(i as f64 * 0.25 + 1.0, &b.form, 16 + i) } }
    }
    pub fn run(&mut self, k: &Kernel, b: &Built, at: &Installed) -> [u64; 2] {
        let clo = &self.clo.0 as *const _ as u64 + T_CLO as u64; let fp = self.stack;
        unsafe { *fp = 0; *fp.add(1) = 0; *fp.add(3) = 0;
            for (i, a) in k.args.iter().enumerate() { *fp.add(5 + i) = match a { Arg::Fix(n) => (*n << 3) as u64, Arg::Flo(x) => self.flo(*x, &b.form, i), Arg::Vector(_) => aligned(&self.vector) + T_VEC as u64 } } }
        (at.entry)(at.start, &mut *self.vm, fp, clo, k.body.args as u64)
    }
    /// The answer, or where the code left.
    pub fn answer(&self, k: &Kernel, b: &Built, r: [u64; 2]) -> Result<u64, String> {
        if b.form.join != Join::Fragments { return Ok(r[0]) }
        let pc = (r[0] & 0xffff_ffff) as usize; if r[0] >> 32 != 1 { return Err(format!("not an exit: {:x}", r[0])) }
        let Op::Return(reg) = &k.body.ops[pc] else { return Err(format!("left at {pc}, {:?}", k.body.ops[pc])) };
        if r[1] != self.stack as u64 { return Err(format!("left at {pc} in another frame")) } Ok(unsafe { *self.stack.add(5 + *reg as usize) })
    }
    pub fn check(&self, k: &Kernel, b: &Built, r: [u64; 2]) -> Result<(), String> {
        let w = self.answer(k, b, r)?;
        match k.want { Want::Fix(n) if w == (n << 3) as u64 => Ok(()),
            Want::Flo(x) => { let y = if w & 6 == 2 { untag(w) } else if w & 15 == 15 { f64::from_bits(unsafe { *((w - 15 + 8) as *const u64) }) } else { return Err(format!("word {w:x}")) }; if x.to_bits() == y.to_bits() { Ok(()) } else { Err(format!("{y} for {x}")) } }
            _ => Err(format!("word {w:x}")) }
    }
    pub fn count(&self) -> u64 { self.desc.count }
}
/// Rounds of every form in turn, each round's code at another place. Answers, for each form, each round's readings a unit.
pub fn measure(c: &mut Compiler, k: &Kernel, forms: &[&str], rounds: usize, buffer: usize, ms: f64) -> Vec<Vec<[f64; 3]>> {
    let mut w = World::new(buffer); let built: Vec<Built> = forms.iter().map(|f| build(c, k, form(f), &w)).collect(); let mut out = vec![vec![]; forms.len()];
    let mut reps = 0;
    for r in 0..rounds { for i in 0..built.len() {
        let i = (i + r) % built.len(); let b = &built[i]; let at = install(&b.entry, &b.frags, (r * 1312) % 4096 & !7); w.load(k, b, &at);
        let x = w.run(k, b, &at); w.check(k, b, x).unwrap_or_else(|e| panic!("{} {}: {e}", k.name, forms[i]));
        if reps == 0 { let t = counters(); let mut n = 0; while counters()[2] - t[2] < 3_000_000 { w.run(k, b, &at); n += 1 } reps = ((n as f64 * ms / 3.0) as u64).max(1) }
        let a = counters(); for _ in 0..reps { w.run(k, b, &at); } let z = counters();
        out[i].push([0, 1, 2].map(|j| (z[j] - a[j]) as f64 / (reps * k.units) as f64));
    } }
    out
}
