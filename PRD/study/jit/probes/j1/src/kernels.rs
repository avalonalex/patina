//! The timing kernels: real bytecode, translated, installed and run over the VM's own frame layout.
use crate::{
    mem::{CodeMem, counters},
    parse::{Body, Op, listing},
    translate::*,
};
use std::collections::HashMap;

pub struct Kernel {
    pub name: &'static str,
    pub body: Body,
    pub args: Vec<Arg>,
    pub units: u64,
    pub want: Want,
}
#[derive(Clone)]
pub enum Arg {
    Fix(i64),
    Flo(f64),
    Vector(usize),
}
pub enum Want {
    Fix(i64),
    Flo(f64),
}

pub fn all() -> Vec<Kernel> {
    let bodies = listing(include_str!("../kernels.txt"));
    let get = |args: usize, regs: usize, consts: &[f64]| {
        let mut m = bodies.iter().filter(|b| b.args == args && b.regs == regs);
        let mut b = m.next().unwrap().clone();
        assert!(m.next().is_none());
        b.consts = consts.iter().map(|c| Some(*c)).collect();
        b
    };
    let n = 1_000_000i64;
    let ema = (0..n).fold(1.5f64, |x, _| x * 0.5 + 1.0);
    let mand = {
        let (mut zr, mut zi) = (0.1f64, 0.2f64);
        for _ in 0..n {
            let (a, b) = (zr * zr, zi * zi);
            assert!(!(1e9 < a + b));
            let p = zr * zi;
            let r = a - b + -0.5;
            zi = p + p + 0.25;
            zr = r
        }
        zr
    };
    let sum = (1..=1023).rev().fold(1.0f64, |s, i| s + (i as f64 * 0.25 + 1.0));
    use Arg::*;
    vec![
        Kernel { name: "fib", body: get(1, 13, &[]), args: vec![Fix(27)], units: 635_621, want: Want::Fix(196_418) },
        Kernel {
            name: "tak",
            body: get(3, 17, &[]),
            args: vec![Fix(18), Fix(12), Fix(6)],
            units: 63_609,
            want: Want::Fix(7),
        },
        Kernel {
            name: "loop",
            body: get(2, 12, &[]),
            args: vec![Fix(n), Fix(0)],
            units: n as u64,
            want: Want::Fix(n * (n + 1) / 2),
        },
        Kernel {
            name: "ema",
            body: get(2, 14, &[0.5, 1.0]),
            args: vec![Fix(n), Flo(1.5)],
            units: n as u64,
            want: Want::Flo(ema),
        },
        Kernel {
            name: "mand",
            body: get(5, 24, &[1e9]),
            args: vec![Fix(n), Flo(0.1), Flo(0.2), Flo(-0.5), Flo(0.25)],
            units: n as u64,
            want: Want::Flo(mand),
        },
        Kernel {
            name: "sum",
            body: get(3, 16, &[]),
            args: vec![Fix(1023), Flo(1.0), Vector(1024)],
            units: 1023,
            want: Want::Flo(sum),
        },
    ]
}
/// The forms by name, each a list of words joined by `+`.
pub fn form(s: &str) -> Form {
    let mut f = Form::DESIGN;
    for w in s.split('+') {
        match w {
            "design" => {}
            "fill" => f.fill = true,
            "lean" => f.extras = false,
            "known" => f.known = true,
            "cold" => f.cold = true,
            "callee" => f.entry = Entry::TwoLoadsCallee,
            "oneload" => f.entry = Entry::OneLoad,
            "nat" => f.join = Join::NativeTail,
            "nathost" => f.join = Join::NativeHost,
            "nofloat" => f.floats = Floats::Exit,
            "box" => f.floats = Floats::Box,
            "boxc" => f.floats = Floats::BoxCarry,
            "self" => f.floats = Floats::Tagged,
            "track" => f.floats = Floats::TaggedCarry,
            _ => panic!("no such form: {w}"),
        }
    }
    f
}
pub struct World {
    mapped: u64,
    pub at: [u64; 2],
    pub vm: Box<Vm>,
    desc: Box<Desc>,
    stack: *mut u64,
    record: Box<[u64; 4]>,
    cell: Box<Aligned>,
    clo: Box<Aligned>,
    vector: Vec<u64>,
    boxes: Vec<u64>,
    _heap: Vec<u64>,
}
#[repr(C, align(16))]
pub struct Aligned([u64; 4]);
const STACK: usize = 1 << 26;
fn aligned(v: &[u64]) -> u64 {
    (v.as_ptr() as u64).next_multiple_of(16)
}
pub fn tag(x: f64) -> u64 {
    let w = x.to_bits().wrapping_sub(BIAS as u64).rotate_left(4);
    assert!(w & 6 == 2);
    w
}
pub fn untag(w: u64) -> f64 {
    assert!(w & 6 == 2, "{w:x}");
    f64::from_bits(w.rotate_right(4).wrapping_add(BIAS as u64))
}

impl World {
    /// `buffer` is the allocation buffer's size in bytes: it sets what boxes cost in cache traffic.
    pub fn new(buffer: usize) -> World {
        World::placed(buffer, 0)
    }
    /// Every `turn` puts the frames, the vector and the buffer at other addresses, a few of them apart modulo a page.
    pub fn placed(buffer: usize, turn: u64) -> World {
        let mix = |k: u64| {
            let x = (turn * 4 + k).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            (x ^ x >> 29).wrapping_mul(0xbf58_476d_1ce4_e5b9) >> 40
        };
        let some = |k: u64, n: u64| if turn == 0 { 0 } else { mix(k) % n * 16 };
        let stack = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                STACK,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_ANON | libc::MAP_PRIVATE,
                -1,
                0,
            )
        } as *mut u64;
        let mapped = stack as u64;
        let stack = (mapped + some(0, 1024)) as *mut u64;
        let heap = vec![0u64; buffer / 8 + 2050];
        let ap = aligned(&heap) + some(1, 1024);
        let vm = Box::new(Vm {
            ap,
            ap_limit: ap + buffer as u64,
            ap_base: ap,
            shadow: 0,
            helper: 0,
            pad: 0,
            reg_limit: mapped + STACK as u64 - 16384,
        });
        World {
            mapped,
            at: [some(2, 1024), some(3, 1024)],
            vm,
            desc: Box::new(Desc { header: 0, entry: 0, argc: 0, bytes: 0, count: 0, consts: [0; 512] }),
            stack,
            record: Box::new([0; 4]),
            cell: Box::new(Aligned([0; 4])),
            clo: Box::new(Aligned([0; 4])),
            vector: vec![0; 1100 + 2048],
            boxes: vec![0; 2200 + 2048],
            _heap: heap,
        }
    }
    fn flo(&mut self, x: f64, f: &Form, i: usize) -> u64 {
        if matches!(f.floats, Floats::Tagged | Floats::TaggedCarry | Floats::Exit) {
            return tag(x);
        }
        let p = (aligned(&self.boxes) + self.at[1]) as *mut u64;
        unsafe {
            *p.add(2 * i) = FLO_HEADER as u64;
            *p.add(2 * i + 1) = x.to_bits();
            p.add(2 * i) as u64 + 15
        }
    }
    pub fn places(&self) -> Places {
        let r = self.record.as_ptr() as u64;
        Places { desc: &*self.desc as *const Desc as u64, global: Box::new(move |_| r) }
    }
}
pub struct Installed {
    pub mem: CodeMem,
    pub entry: extern "C" fn(u64, *mut Vm, *mut u64, u64, u64) -> [u64; 2],
    pub start: u64,
}
/// Puts fragments behind the entry function, `pad` bytes into the chunk, and fills in the addresses they left open.
pub fn install(entry: &[u8], frags: &[Fragment], pad: usize) -> Installed {
    let mut at = entry.len().next_multiple_of(64) + pad;
    let mut where_ = HashMap::new();
    for f in frags {
        at = at.next_multiple_of(align().max(f.align as usize));
        where_.insert(f.start, at);
        at += f.bytes.len()
    }
    let mem = CodeMem::new(at);
    unsafe {
        std::ptr::copy_nonoverlapping(entry.as_ptr(), mem.base, entry.len());
        for f in frags {
            let p = mem.base.add(where_[&f.start]);
            std::ptr::copy_nonoverlapping(f.bytes.as_ptr(), p, f.bytes.len());
            for (o, to) in &f.relocs {
                (p.add(*o as usize) as *mut u64).write_unaligned(mem.base as u64 + where_[to] as u64)
            }
        }
        mem.seal();
        let start = mem.base as u64 + where_[&0] as u64;
        Installed { entry: std::mem::transmute(mem.base), start, mem }
    }
}
impl Drop for World {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.mapped as *mut libc::c_void, STACK);
        }
    }
}
impl Drop for Installed {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.mem.base.cast(), self.mem.len);
        }
    }
}

pub struct Built {
    pub form: Form,
    pub entry: Vec<u8>,
    pub frags: Vec<Fragment>,
}
pub fn build(c: &mut Compiler, k: &Kernel, form: Form, w: &World) -> Built {
    let p = w.places();
    let starts = if form.join == Join::Fragments { starts(&k.body) } else { vec![0] };
    Built { form, entry: c.entry(&form), frags: starts.iter().map(|s| c.fragment(&k.body, *s, form, &p)).collect() }
}
impl World {
    pub fn load(&mut self, k: &Kernel, b: &Built, at: &Installed) {
        self.desc.entry = at.start;
        self.desc.argc = k.body.args as u32;
        self.desc.bytes = frame_bytes(k.body.regs) as u32;
        let boxed = matches!(b.form.floats, Floats::Box | Floats::BoxCarry);
        for (i, c) in k.body.consts.iter().enumerate() {
            let c = c.unwrap();
            if boxed {
                self.desc.consts[2 * i] = FLO_HEADER as u64;
                self.desc.consts[2 * i + 1] = c.to_bits()
            } else {
                self.desc.consts[i] = tag(c)
            }
        }
        let clo = &self.clo.0 as *const _ as u64 + T_CLO as u64;
        let cell = &self.cell.0 as *const _ as u64 + T_HDR as u64;
        self.clo.0[0] =
            if b.form.entry == Entry::OneLoad { at.start } else { &*self.desc as *const Desc as u64 + T_HDR as u64 };
        self.clo.0[1] = cell;
        self.cell.0[1] = clo;
        self.record[2] = cell;
        let p = (aligned(&self.vector) + self.at[0]) as *mut u64;
        unsafe {
            *p = 1024 << 8 | 3;
            for i in 0..1024 {
                *p.add(1 + i) = self.flo(i as f64 * 0.25 + 1.0, &b.form, 16 + i)
            }
        }
    }
    pub fn run(&mut self, k: &Kernel, b: &Built, at: &Installed) -> [u64; 2] {
        let clo = &self.clo.0 as *const _ as u64 + T_CLO as u64;
        let fp = self.stack;
        unsafe {
            *fp = 0;
            *fp.add(1) = 0;
            *fp.add(3) = 0;
            for (i, a) in k.args.iter().enumerate() {
                *fp.add(5 + i) = match a {
                    Arg::Fix(n) => (*n << 3) as u64,
                    Arg::Flo(x) => self.flo(*x, &b.form, i),
                    Arg::Vector(_) => aligned(&self.vector) + self.at[0] + T_VEC as u64,
                }
            }
        }
        (at.entry)(at.start, &mut *self.vm, fp, clo, k.body.args as u64)
    }
    /// The answer, or where the code left.
    pub fn answer(&self, k: &Kernel, b: &Built, r: [u64; 2]) -> Result<u64, String> {
        if b.form.join != Join::Fragments {
            return Ok(r[0]);
        }
        let pc = (r[0] & 0xffff_ffff) as usize;
        if r[0] >> 32 != 1 {
            return Err(format!("not an exit: {:x}", r[0]));
        }
        let Op::Return(reg) = &k.body.ops[pc] else { return Err(format!("left at {pc}, {:?}", k.body.ops[pc])) };
        if r[1] != self.stack as u64 {
            return Err(format!("left at {pc} in another frame"));
        }
        Ok(unsafe { *self.stack.add(5 + *reg as usize) })
    }
    pub fn check(&self, k: &Kernel, b: &Built, r: [u64; 2]) -> Result<(), String> {
        let w = self.answer(k, b, r)?;
        match k.want {
            Want::Fix(n) if w == (n << 3) as u64 => Ok(()),
            Want::Flo(x) => {
                let y = if w & 6 == 2 {
                    untag(w)
                } else if w & 15 == 15 {
                    f64::from_bits(unsafe { *((w - 15 + 8) as *const u64) })
                } else {
                    return Err(format!("word {w:x}"));
                };
                if x.to_bits() == y.to_bits() { Ok(()) } else { Err(format!("{y} for {x}")) }
            }
            _ => Err(format!("word {w:x}")),
        }
    }
    pub fn count(&self) -> u64 {
        self.desc.count
    }
}
/// Rounds of every form in turn, each round's code at another place. Answers, for each form, each round's readings a unit.
pub fn measure(
    c: &mut Compiler,
    k: &Kernel,
    forms: &[&str],
    rounds: usize,
    buffer: usize,
    ms: f64,
) -> Vec<Vec<[f64; 3]>> {
    let mut out = vec![vec![]; forms.len()];
    let mut reps = 0;
    for r in 0..rounds {
        // The code holds the data's addresses, so each round builds it anew.
        let mut w = World::placed(buffer, r as u64 + 1 + (std::process::id() as u64) * 64);
        let built: Vec<Built> = forms.iter().map(|f| build(c, k, form(f), &w)).collect();
        for i in 0..built.len() {
            let i = (i + r) % built.len();
            let b = &built[i];
            let at = install(&b.entry, &b.frags, anywhere(r, i));
            w.load(k, b, &at);
            let x = w.run(k, b, &at);
            w.check(k, b, x).unwrap_or_else(|e| panic!("{} {}: {e}", k.name, forms[i]));
            if reps == 0 {
                let t = counters();
                let mut n = 0;
                while counters()[2] - t[2] < 3_000_000 {
                    w.run(k, b, &at);
                    n += 1
                }
                reps = ((n as f64 * ms / 3.0) as u64).max(1)
            }
            let a = counters();
            for _ in 0..reps {
                w.run(k, b, &at);
            }
            let z = counters();
            out[i].push([0, 1, 2].map(|j| (z[j] - a[j]) as f64 / (reps * k.units) as f64));
        }
    }
    out
}

/// 64 places that call one small procedure, reached in an order no predictor learns: what a return by an indirect
/// jump costs where a processor's return predictor would help. A loop picks a place from a vector; the place calls the
/// procedure and goes back to the loop.
pub fn sites(c: &mut Compiler, forms: &[&str], places: usize, rounds: usize, ms: f64) -> Vec<Vec<[f64; 3]>> {
    let b = |args, regs, ops| Body { id: 0, args, variadic: false, regs, ops, consts: vec![] };
    let main = b(
        3,
        12,
        vec![
            Op::NumEqImm(3, 0, 0),
            Op::JumpUnless(3, 3),
            Op::Return(0),
            Op::VectorRef(5, 1, 0),
            Op::Move(6, 0),
            Op::Move(7, 1),
            Op::Move(8, 2),
            Op::TailCall(5, vec![6, 7, 8]),
        ],
    );
    let site = b(
        3,
        12,
        vec![
            Op::Move(5, 0),
            Op::LoadClosure(4, 0),
            Op::Call(6, 4, vec![5]),
            Op::SubImm(7, 6, 8),
            Op::LoadClosure(5, 1),
            Op::Move(8, 1),
            Op::Move(9, 2),
            Op::TailCall(5, vec![7, 8, 9]),
        ],
    );
    let leaf = b(1, 8, vec![Op::Return(0)]);
    const N: usize = 1 << 17;
    let mut v = vec![0u64; N + 4];
    let vp = aligned(&v) as *mut u64;
    let _ = &mut v;
    let stack = World::new(4096);
    let mut out = vec![vec![]; forms.len()];
    let mut reps = 0;
    for r in 0..rounds {
        for i in 0..forms.len() {
            let i = (i + r) % forms.len();
            let fm = form(forms[i]);
            let entry = c.entry(&fm);
            let n = places + 2;
            let mut descs: Vec<Box<Desc>> = (0..n)
                .map(|_| Box::new(Desc { header: 0, entry: 0, argc: 0, bytes: 0, count: 0, consts: [0; 512] }))
                .collect();
            let mut clos: Vec<Box<Aligned>> = (0..n).map(|_| Box::new(Aligned([0; 4]))).collect();
            let mut code = vec![];
            for (j, d) in descs.iter_mut().enumerate() {
                let body = match j {
                    0 => &main,
                    1 => &leaf,
                    _ => &site,
                };
                let p = Places { desc: &**d as *const Desc as u64, global: Box::new(|_| 0) };
                let s = if fm.join == Join::Fragments { starts(body) } else { vec![0] };
                let f: Vec<Fragment> = s.iter().map(|s| c.fragment(body, *s, fm, &p)).collect();
                d.argc = body.args as u32;
                d.bytes = frame_bytes(body.regs) as u32;
                code.push(install(&entry, &f, anywhere(r, i * 100 + j)));
                d.entry = code[j].start
            }
            let tagc = |c: &Aligned| &c.0 as *const _ as u64 + T_CLO as u64;
            let (m, l) = (tagc(&clos[0]), tagc(&clos[1]));
            for j in 0..n {
                clos[j].0[0] = if fm.entry == Entry::OneLoad {
                    descs[j].entry
                } else {
                    &*descs[j] as *const Desc as u64 + T_HDR as u64
                };
                clos[j].0[1] = l;
                clos[j].0[2] = m
            }
            let mut x = 88172645463325252u64;
            unsafe {
                *vp = (N as u64) << 8 | 3;
                for k in 0..N {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    *vp.add(1 + k) = tagc(&clos[2 + (x >> 20) as usize % places])
                }
            }
            let mut run = || {
                let fp = stack.stack;
                unsafe {
                    *fp = 0;
                    *fp.add(1) = 0;
                    *fp.add(3) = 0;
                    *fp.add(5) = ((N as u64) - 1) << 3;
                    *fp.add(6) = vp as u64 + T_VEC as u64;
                    *fp.add(7) = 1;
                }
                (code[0].entry)(code[0].start, &*stack.vm as *const Vm as *mut Vm, fp, m, 3)
            };
            let x = run();
            assert!(fm.join != Join::Fragments || x == [1 << 32 | 2, stack.stack as u64], "{x:x?}");
            assert_eq!(unsafe { *stack.stack.add(5) }, 0);
            if fm.extras {
                assert_eq!(descs[1].count, N as u64 - 1)
            }
            if reps == 0 {
                let t = counters();
                let mut n = 0;
                while counters()[2] - t[2] < 3_000_000 {
                    run();
                    n += 1
                }
                reps = ((n as f64 * ms / 3.0) as u64).max(1)
            }
            let a = counters();
            for _ in 0..reps {
                run();
            }
            let z = counters();
            out[i].push([0, 1, 2].map(|j| (z[j] - a[j]) as f64 / (reps * (N as u64 - 1)) as f64));
        }
    }
    out
}

/// Where in 16 KiB a piece of code goes: another place for each process, round and form, 16 bytes aligned.
fn anywhere(round: usize, form: usize) -> usize {
    let x =
        ((std::process::id() as u64) << 24 ^ (round as u64) << 12 ^ form as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    ((x ^ x >> 29).wrapping_mul(0xbf58_476d_1ce4_e5b9) >> 40) as usize % 1024 * 16
}
/// Fragments start at multiples of this: 32 bytes, what Cranelift prefers for a function on arm64.
fn align() -> usize {
    static A: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *A.get_or_init(|| std::env::var("ALIGN").map_or(32, |v| v.parse().unwrap()))
}
