//! Port of model.c's flat interpreter to stable Rust: one `loop { match }`, raw pointers, the plan's 40-byte frame.
#![allow(dead_code)]
type V = u64;
const FALSE: V = 1; const TRUE: V = 9; const NIL: V = 0x11; const UNSPEC: V = 0x19;
#[repr(C)] struct Frame { ret: V, link: V, code: V, meta: V, clo: V }
#[repr(C)] struct Desc { hdr: V, body: *const u32, nregs: u32, arity: u32, k: [V; 4] }
#[repr(C)] struct Cell { hdr: V, val: V }
struct Mut { reg_limit: *mut u8, shadow: [u64; 4] }
const HDR: usize = 40;
#[inline(always)] fn fb(n: u32) -> usize { HDR + 8 * n as usize }
#[inline(always)] unsafe fn r(fp: *mut Frame, i: u32) -> *mut V { unsafe { (fp as *mut u8).add(HDR).cast::<V>().add(i as usize) } }
#[repr(u8)] #[derive(Clone, Copy, PartialEq)]
enum Op { LtImm, NeqImm, JUnless, Ret, LdGlobal, SubImm, AddImm, Add, Lt, Move, Call, Tail, LdClo, RdCell, TNot, Halt }
#[cold] #[inline(never)] fn cold(op: u32) -> ! { eprintln!("cold {op}"); std::process::exit(4) }
#[inline(never)]
unsafe fn run(mut fp: *mut Frame, m: &Mut, mut d: *const Desc) -> V { unsafe {
    let mut pc = (*d).body;
    macro_rules! a { ($w:ident) => { ($w >> 8) & 255 } } macro_rules! b { ($w:ident) => { ($w >> 16) & 255 } } macro_rules! c { ($w:ident) => { $w >> 24 } }
    macro_rules! shadow { ($w:ident, $id:expr) => { if (m.shadow[$id >> 6] >> ($id & 63)) & 1 != 0 { cold($w) } } }
    loop {
        let w = *pc;
        let op: Op = std::mem::transmute((w & 255) as u8);
        match op {
            Op::LtImm => { shadow!(w, 1); let x = *r(fp, b!(w)); if x & 7 != 0 { cold(w) } *r(fp, a!(w)) = if (x as i64) < *pc.add(1) as i32 as i64 { TRUE } else { FALSE }; pc = pc.add(2) }
            Op::NeqImm => { shadow!(w, 2); let x = *r(fp, b!(w)); if x & 7 != 0 { cold(w) } *r(fp, a!(w)) = if x as i64 == *pc.add(1) as i32 as i64 { TRUE } else { FALSE }; pc = pc.add(2) }
            Op::JUnless => { pc = if *r(fp, a!(w)) == FALSE { pc.offset(((w as i32) >> 16) as isize) } else { pc.add(1) } }
            Op::LdGlobal => { let c = (*d).k[b!(w) as usize] as *const Cell; let v = (*c).val; if v == UNSPEC { cold(w) } *r(fp, a!(w)) = v; pc = pc.add(1) }
            Op::SubImm => { shadow!(w, 3); let x = *r(fp, b!(w)); let (v, o) = (x as i64).overflowing_sub(*pc.add(1) as i32 as i64); if x & 7 != 0 || o { cold(w) } *r(fp, a!(w)) = v as V; pc = pc.add(2) }
            Op::AddImm => { shadow!(w, 4); let x = *r(fp, b!(w)); let (v, o) = (x as i64).overflowing_add(*pc.add(1) as i32 as i64); if x & 7 != 0 || o { cold(w) } *r(fp, a!(w)) = v as V; pc = pc.add(2) }
            Op::Add => { shadow!(w, 4); let (x, y) = (*r(fp, b!(w)), *r(fp, c!(w))); let (v, o) = (x as i64).overflowing_add(y as i64); if (x | y) & 7 != 0 || o { cold(w) } *r(fp, a!(w)) = v as V; pc = pc.add(1) }
            Op::Lt => { shadow!(w, 1); let (x, y) = (*r(fp, b!(w)), *r(fp, c!(w))); if (x | y) & 7 != 0 { cold(w) } *r(fp, a!(w)) = if (x as i64) < y as i64 { TRUE } else { FALSE }; pc = pc.add(1) }
            Op::Move => { *r(fp, a!(w)) = *r(fp, b!(w)); pc = pc.add(1) }
            Op::LdClo => { *r(fp, a!(w)) = *(((*fp).clo - 5) as *const V).add(1 + b!(w) as usize); pc = pc.add(1) }
            Op::RdCell => { *r(fp, a!(w)) = *((*r(fp, b!(w)) + 1) as *const V); pc = pc.add(1) }
            Op::TNot => { shadow!(w, 7); let t = *r(fp, b!(w)) == FALSE; *r(fp, a!(w)) = if t { TRUE } else { FALSE }; pc = if t { pc.add(2) } else { pc.offset(*pc.add(1) as i32 as isize) } }
            Op::Call => {
                let f = *r(fp, b!(w)); let n = c!(w); let mut args = *pc.add(1);
                if f & 7 != 5 { cold(w) }
                let cd = *((f - 5) as *const V) as *const Desc;
                if (*cd).arity != n { cold(w) }
                let dist = fb((*d).nregs); let nr = (*cd).nregs;
                let nf = (fp as *mut u8).add(dist) as *mut Frame;
                if (nf as *mut u8).wrapping_add(fb(nr)) > m.reg_limit { cold(w) }
                (*fp).meta = ((pc.offset_from((*d).body) as u64) << 3) | ((a!(w) as u64) << 35);
                (*nf).ret = 0; (*nf).link = ((dist as u64) << 3) | ((nr as u64) << 35); (*nf).code = cd as u64 | 7; (*nf).clo = f;
                for i in 0..n { *r(nf, i) = *r(fp, args & 255); args >>= 8 }
                for i in n..nr { *r(nf, i) = UNSPEC }
                fp = nf; d = cd; pc = (*cd).body
            }
            Op::Tail => {
                let f = *r(fp, b!(w)); let n = c!(w); let mut args = *pc.add(1); let mut t = [0; 4];
                if f & 7 != 5 { cold(w) }
                let cd = *((f - 5) as *const V) as *const Desc;
                if (*cd).arity != n || n > 4 { cold(w) }
                if (fp as *mut u8).wrapping_add(fb((*cd).nregs)) > m.reg_limit { cold(w) }
                for i in 0..n { t[i as usize] = *r(fp, args & 255); args >>= 8 }
                for i in 0..n { *r(fp, i) = t[i as usize] }
                (*fp).clo = f; (*fp).code = cd as u64 | 7; d = cd; pc = (*cd).body
            }
            Op::Ret => {
                let v = *r(fp, a!(w)); let dist = ((*fp).link >> 3) as u32 as usize;
                fp = (fp as *mut u8).sub(dist) as *mut Frame; d = ((*fp).code & !7) as *const Desc; let mt = (*fp).meta;
                *r(fp, (mt >> 35) as u32 & 0xffff) = v; pc = (*d).body.add((mt >> 3) as u32 as usize + 2)
            }
            Op::Halt => return *r(fp, a!(w)),
        }
    }
} }
const fn w(op: Op, a: u32, b: u32, c: u32) -> u32 { op as u32 | a << 8 | b << 16 | c << 24 }
const fn j(op: Op, a: u32, off: u32) -> u32 { op as u32 | a << 8 | off << 16 }
const fn fx(n: i64) -> u32 { (n << 3) as u32 }
static FIB: &[u32] = &[w(Op::LtImm,2,0,0), fx(2), j(Op::JUnless,2,2), w(Op::Ret,0,0,0), w(Op::LdGlobal,6,0,0), w(Op::SubImm,7,0,0), fx(1), w(Op::Call,5,6,1), 7,
    w(Op::LdGlobal,8,0,0), w(Op::SubImm,9,0,0), fx(2), w(Op::Call,7,8,1), 9, w(Op::Add,1,5,7), w(Op::Ret,1,0,0)];
static TAK: &[u32] = &[w(Op::Lt,6,1,0), w(Op::TNot,4,6,0), 3, w(Op::Ret,2,0,0), w(Op::LdGlobal,6,0,0),
    w(Op::LdGlobal,8,0,0), w(Op::SubImm,9,0,0), fx(1), w(Op::Move,11,1,0), w(Op::Move,12,2,0), w(Op::Call,7,8,3), 9 | 11 << 8 | 12 << 16,
    w(Op::LdGlobal,10,0,0), w(Op::SubImm,11,1,0), fx(1), w(Op::Move,13,2,0), w(Op::Move,14,0,0), w(Op::Call,9,10,3), 11 | 13 << 8 | 14 << 16,
    w(Op::LdGlobal,12,0,0), w(Op::SubImm,13,2,0), fx(1), w(Op::Move,15,0,0), w(Op::Move,16,1,0), w(Op::Call,11,12,3), 13 | 15 << 8 | 16 << 16,
    w(Op::Tail,0,6,3), 7 | 9 << 8 | 11 << 16];
static LOOP: &[u32] = &[w(Op::NeqImm,3,0,0), fx(0), j(Op::JUnless,3,2), w(Op::Ret,1,0,0), w(Op::LdClo,5,0,0), w(Op::RdCell,5,5,0), w(Op::SubImm,6,0,0), fx(1), w(Op::Add,8,1,0), w(Op::Tail,0,5,2), 6 | 8 << 8];
static HALT: &[u32] = &[0, 0, w(Op::Halt,1,0,0)];
fn main() { unsafe {
    let a: Vec<String> = std::env::args().collect(); let n: i64 = a[2].parse().unwrap(); let reps: u64 = a[3].parse().unwrap();
    let mut stack = vec![0u64; 1 << 20]; let base = stack.as_mut_ptr() as *mut u8;
    let m = Mut { reg_limit: base.add((8 << 20) - 4096), shadow: std::hint::black_box([0; 4]) };
    let cell = Box::leak(Box::new(Cell { hdr: 0, val: 0 }));
    let (body, nregs, arity) = match a[1].as_str() { "fib" => (FIB, 13, 1), "tak" => (TAK, 17, 3), _ => (LOOP, 12, 2) };
    let d = Box::leak(Box::new(Desc { hdr: 0, body: body.as_ptr(), nregs, arity, k: [cell as *mut Cell as u64, 0, 0, 0] }));
    let clo = Box::leak(Box::new([d as *mut Desc as u64, cell as *mut Cell as u64 | 7]));
    let f = clo.as_ptr() as u64 + 5; cell.val = f;
    let dh = Box::leak(Box::new(Desc { hdr: 0, body: HALT.as_ptr(), nregs: 2, arity: 0, k: [0; 4] }));
    let args: Vec<V> = match a[1].as_str() { "fib" => vec![fx(n) as u64], "tak" => vec![fx(n) as u64, fx(n * 2 / 3) as u64, fx(n / 3) as u64], _ => vec![(n << 3) as u64, 0] };
    let mut v = 0;
    for _ in 0..reps {
        let b0 = base as *mut Frame; (*b0).code = dh as *mut Desc as u64 | 7; (*b0).meta = 1 << 35;
        let fp = base.add(fb(2)) as *mut Frame;
        (*fp).link = (fb(2) as u64) << 3 | (nregs as u64) << 35; (*fp).code = d as *mut Desc as u64 | 7; (*fp).clo = f;
        for (i, x) in args.iter().enumerate() { *r(fp, i as u32) = *x }
        for i in args.len() as u32..nregs { *r(fp, i) = UNSPEC }
        v = run(fp, &m, d);
    }
    println!("{} = {}", a[1], v as i64 >> 3);
} }
