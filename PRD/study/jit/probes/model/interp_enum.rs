//! interp.rs with typed instructions: a Rust `enum` with named fields in place of packed 32-bit words. The same frames,
//! kernels and `loop { match }`. Three layouts: `same` keeps interp.rs's registers, one byte each, with a call's arguments
//! listed, in 8 bytes; `next` has 16-bit registers and a call's arguments in the registers after its procedure, in 8
//! bytes; `wide` is close to the VM's own type, with 16-bit registers and a pointer to the argument list, in 24 bytes.
#![allow(dead_code)]
type V = u64;
const FALSE: V = 1; const TRUE: V = 9; const NIL: V = 0x11; const UNSPEC: V = 0x19;
#[repr(C)] struct Frame { ret: V, link: V, code: V, meta: V, clo: V }
#[repr(C)] struct Desc<I> { hdr: V, body: *const I, nregs: u32, arity: u32, k: [V; 4] }
#[repr(C)] struct Cell { hdr: V, val: V }
struct Mut { reg_limit: *mut u8, shadow: [u64; 4] }
const HDR: usize = 40;
#[inline(always)] fn fb(n: u32) -> usize { HDR + 8 * n as usize }
#[inline(always)] unsafe fn r(fp: *mut Frame, i: u32) -> *mut V { unsafe { (fp as *mut u8).add(HDR).cast::<V>().add(i as usize) } }
/// Copy `n` words; up to four are copied as four, which only ever writes registers nobody reads.
#[inline(always)] unsafe fn copy(from: *const V, to: *mut V, n: u32) { unsafe {
    if n <= 4 { let four = from.cast::<[u128; 2]>().read_unaligned(); to.cast::<[u128; 2]>().write_unaligned(four) } else { std::ptr::copy(from, to, n as usize) }
} }
#[cold] #[inline(never)] fn cold(op: u32) -> ! { eprintln!("cold {op}"); std::process::exit(4) }

/// Where a call finds its arguments: a list of registers, or the registers after the procedure's own.
trait Args: Copy { unsafe fn put(self, fp: *mut Frame, at: u32, n: u32, to: *mut V); }
impl Args for [u8; 4] { #[inline(always)] unsafe fn put(self, fp: *mut Frame, _: u32, n: u32, to: *mut V) { unsafe { for i in 0..n { *to.add(i as usize) = *r(fp, self[i as usize] as u32) } } } }
impl Args for &'static [u16] { #[inline(always)] unsafe fn put(self, fp: *mut Frame, _: u32, _: u32, to: *mut V) { unsafe { for (i, &a) in self.iter().enumerate() { *to.add(i) = *r(fp, a as u32) } } } }
impl Args for () { #[inline(always)] unsafe fn put(self, fp: *mut Frame, at: u32, n: u32, to: *mut V) { unsafe { copy(r(fp, at + 1), to, n) } } }

macro_rules! interpreter { ($name:ident, $reg:ty, $imm:ty, $list:ty, $size:literal) => { mod $name {
    use super::*;
    type R = $reg;
    #[derive(Clone, Copy)]
    pub enum I {
        LtImm { dst: R, a: R, imm: $imm }, EqImm { dst: R, a: R, imm: $imm }, AddImm { dst: R, a: R, imm: $imm }, SubImm { dst: R, a: R, imm: $imm },
        Add { dst: R, a: R, b: R }, Lt { dst: R, a: R, b: R }, Move { dst: R, src: R },
        JumpUnless { cond: R, by: i16 }, TestJumpUnless { a: R, by: i16 },
        Global { dst: R, k: R }, Free { dst: R, i: R }, ReadCell { dst: R, cell: R },
        Return { src: R }, Halt { src: R },
        Call { dst: R, at: R, n: u8, args: $list }, Tail { at: R, n: u8, args: $list }, // `at`: the register with the procedure
    }
    const _: () = assert!(std::mem::size_of::<I>() == $size);
    #[inline(never)]
    pub unsafe fn run(mut fp: *mut Frame, m: &Mut, mut d: *const Desc<I>) -> V { unsafe {
        let mut pc = (*d).body;
        macro_rules! g { ($x:expr) => { *r(fp, $x as u32) } }
        macro_rules! shadow { ($id:expr) => { if (m.shadow[$id >> 6] >> ($id & 63)) & 1 != 0 { cold($id) } } }
        macro_rules! fx { ($n:expr) => { ($n as i64) << 3 } }
        macro_rules! callee { ($f:expr, $n:expr) => {{ let f = $f; if f & 7 != 5 { cold(20) } let cd = *((f - 5) as *const V) as *const Desc<I>; if (*cd).arity != $n as u32 { cold(21) } (f, cd) }} }
        loop {
            match *pc {
                I::LtImm { dst, a, imm } => { shadow!(1); let x = g!(a); if x & 7 != 0 { cold(1) } g!(dst) = if (x as i64) < fx!(imm) { TRUE } else { FALSE }; pc = pc.add(1) }
                I::EqImm { dst, a, imm } => { shadow!(2); let x = g!(a); if x & 7 != 0 { cold(2) } g!(dst) = if x as i64 == fx!(imm) { TRUE } else { FALSE }; pc = pc.add(1) }
                I::AddImm { dst, a, imm } => { shadow!(4); let x = g!(a); let (v, o) = (x as i64).overflowing_add(fx!(imm)); if x & 7 != 0 || o { cold(3) } g!(dst) = v as u64; pc = pc.add(1) }
                I::SubImm { dst, a, imm } => { shadow!(3); let x = g!(a); let (v, o) = (x as i64).overflowing_sub(fx!(imm)); if x & 7 != 0 || o { cold(4) } g!(dst) = v as u64; pc = pc.add(1) }
                I::Add { dst, a, b } => { shadow!(4); let (x, y) = (g!(a), g!(b)); let (v, o) = (x as i64).overflowing_add(y as i64); if (x | y) & 7 != 0 || o { cold(5) } g!(dst) = v as u64; pc = pc.add(1) }
                I::Lt { dst, a, b } => { shadow!(1); let (x, y) = (g!(a), g!(b)); if (x | y) & 7 != 0 { cold(6) } g!(dst) = if (x as i64) < y as i64 { TRUE } else { FALSE }; pc = pc.add(1) }
                I::Move { dst, src } => { g!(dst) = g!(src); pc = pc.add(1) }
                I::JumpUnless { cond, by } => { pc = if g!(cond) == FALSE { pc.offset(by as isize) } else { pc.add(1) } }
                I::TestJumpUnless { a, by } => { shadow!(7); pc = if g!(a) == FALSE { pc.add(1) } else { pc.offset(by as isize) } } // the test is `not`
                I::Global { dst, k } => { let c = (*d).k[k as usize] as *const Cell; let v = (*c).val; if v == UNSPEC { cold(7) } g!(dst) = v; pc = pc.add(1) }
                I::Free { dst, i } => { g!(dst) = *(((*fp).clo - 5) as *const V).add(1 + i as usize); pc = pc.add(1) }
                I::ReadCell { dst, cell } => { g!(dst) = *((g!(cell) + 1) as *const V); pc = pc.add(1) }
                I::Call { dst, at, n, args } => {
                    let (f, cd) = callee!(g!(at), n); let nr = (*cd).nregs;
                    let dist = fb((*d).nregs);
                    let nf = (fp as *mut u8).add(dist) as *mut Frame;
                    if (nf as *mut u8).wrapping_add(fb(nr)) > m.reg_limit { cold(8) }
                    (*fp).meta = ((pc.offset_from((*d).body) as u64) << 3) | ((dst as u64) << 35);
                    (*nf).ret = 0; (*nf).link = ((dist as u64) << 3) | ((nr as u64) << 35); (*nf).code = cd as u64 | 7; (*nf).clo = f;
                    args.put(fp, at as u32, n as u32, r(nf, 0));
                    for i in n as u32..nr { *r(nf, i) = UNSPEC }
                    fp = nf; d = cd; pc = (*cd).body
                }
                I::Tail { at, n, args } => {
                    let (f, cd) = callee!(g!(at), n); let mut t = [0; 4]; if n > 4 { cold(9) }
                    if (fp as *mut u8).wrapping_add(fb((*cd).nregs)) > m.reg_limit { cold(8) }
                    args.put(fp, at as u32, n as u32, t.as_mut_ptr());
                    for i in 0..n as u32 { *r(fp, i) = t[i as usize] }
                    (*fp).clo = f; (*fp).code = cd as u64 | 7; d = cd; pc = (*cd).body
                }
                I::Return { src } => {
                    let v = g!(src); let dist = ((*fp).link >> 3) as u32 as usize;
                    fp = (fp as *mut u8).sub(dist) as *mut Frame; d = ((*fp).code & !7) as *const Desc<I>; let mt = (*fp).meta;
                    *r(fp, (mt >> 35) as u32 & 0xffff) = v; pc = (*d).body.add((mt >> 3) as u32 as usize + 1)
                }
                I::Halt { src } => return g!(src),
            }
        }
    } }
    pub unsafe fn go(kernel: &str, n: i64, reps: u64, body: &'static [I], nregs: u32) { unsafe {
        let arity = match kernel { "fib" => 1, "tak" => 3, _ => 2 };
        let mut stack = vec![0u64; 1 << 20]; let base = stack.as_mut_ptr() as *mut u8;
        let m = Mut { reg_limit: base.add((8 << 20) - 4096), shadow: std::hint::black_box([0; 4]) };
        let cell = Box::leak(Box::new(Cell { hdr: 0, val: 0 }));
        let d = Box::leak(Box::new(Desc { hdr: 0, body: body.as_ptr(), nregs, arity, k: [cell as *mut Cell as u64, 0, 0, 0] }));
        let clo = Box::leak(Box::new([d as *mut Desc<I> as u64, cell as *mut Cell as u64 | 7]));
        let f = clo.as_ptr() as u64 + 5; cell.val = f;
        let halt = Box::leak(Box::new([I::Halt { src: 1 }, I::Halt { src: 1 }]));
        let dh = Box::leak(Box::new(Desc { hdr: 0, body: halt.as_ptr(), nregs: 2, arity: 0, k: [0; 4] }));
        let fx = |n: i64| (n << 3) as u64;
        let args: Vec<V> = match kernel { "fib" => vec![fx(n)], "tak" => vec![fx(n), fx(n * 2 / 3), fx(n / 3)], _ => vec![fx(n), 0] };
        let mut v = 0;
        for _ in 0..reps {
            let b0 = base as *mut Frame; (*b0).code = dh as *mut Desc<I> as u64 | 7; (*b0).meta = 1 << 35;
            let fp = base.add(fb(2)) as *mut Frame;
            (*fp).link = (fb(2) as u64) << 3 | (nregs as u64) << 35; (*fp).code = d as *mut Desc<I> as u64 | 7; (*fp).clo = f;
            for (i, x) in args.iter().enumerate() { *r(fp, i as u32) = *x }
            for i in args.len() as u32..nregs { *r(fp, i) = UNSPEC }
            v = run(fp, &m, d);
        }
        println!("{} = {}", kernel, v as i64 >> 3);
    } }
} } }
interpreter!(same, u8, i32, [u8; 4], 8);
interpreter!(next, u16, i16, (), 8);
interpreter!(wide, u16, i64, &'static [u16], 24);

mod kernels_same { use super::same::I::{self, *};
    pub static FIB: &[I] = &[LtImm { dst: 2, a: 0, imm: 2 }, JumpUnless { cond: 2, by: 2 }, Return { src: 0 }, Global { dst: 6, k: 0 }, SubImm { dst: 7, a: 0, imm: 1 }, Call { dst: 5, at: 6, n: 1, args: [7, 0, 0, 0] },
        Global { dst: 8, k: 0 }, SubImm { dst: 9, a: 0, imm: 2 }, Call { dst: 7, at: 8, n: 1, args: [9, 0, 0, 0] }, Add { dst: 1, a: 5, b: 7 }, Return { src: 1 }];
    pub static TAK: &[I] = &[Lt { dst: 6, a: 1, b: 0 }, TestJumpUnless { a: 6, by: 2 }, Return { src: 2 }, Global { dst: 6, k: 0 },
        Global { dst: 8, k: 0 }, SubImm { dst: 9, a: 0, imm: 1 }, Move { dst: 11, src: 1 }, Move { dst: 12, src: 2 }, Call { dst: 7, at: 8, n: 3, args: [9, 11, 12, 0] },
        Global { dst: 10, k: 0 }, SubImm { dst: 11, a: 1, imm: 1 }, Move { dst: 13, src: 2 }, Move { dst: 14, src: 0 }, Call { dst: 9, at: 10, n: 3, args: [11, 13, 14, 0] },
        Global { dst: 12, k: 0 }, SubImm { dst: 13, a: 2, imm: 1 }, Move { dst: 15, src: 0 }, Move { dst: 16, src: 1 }, Call { dst: 11, at: 12, n: 3, args: [13, 15, 16, 0] },
        Tail { at: 6, n: 3, args: [7, 9, 11, 0] }];
    pub static LOOP: &[I] = &[EqImm { dst: 3, a: 0, imm: 0 }, JumpUnless { cond: 3, by: 2 }, Return { src: 1 }, Free { dst: 5, i: 0 }, ReadCell { dst: 5, cell: 5 }, SubImm { dst: 6, a: 0, imm: 1 }, Add { dst: 8, a: 1, b: 0 }, Tail { at: 5, n: 2, args: [6, 8, 0, 0] }];
}
mod kernels_wide { use super::wide::I::{self, *};
    pub static FIB: &[I] = &[LtImm { dst: 2, a: 0, imm: 2 }, JumpUnless { cond: 2, by: 2 }, Return { src: 0 }, Global { dst: 6, k: 0 }, SubImm { dst: 7, a: 0, imm: 1 }, Call { dst: 5, at: 6, n: 1, args: &[7] },
        Global { dst: 8, k: 0 }, SubImm { dst: 9, a: 0, imm: 2 }, Call { dst: 7, at: 8, n: 1, args: &[9] }, Add { dst: 1, a: 5, b: 7 }, Return { src: 1 }];
    pub static TAK: &[I] = &[Lt { dst: 6, a: 1, b: 0 }, TestJumpUnless { a: 6, by: 2 }, Return { src: 2 }, Global { dst: 6, k: 0 },
        Global { dst: 8, k: 0 }, SubImm { dst: 9, a: 0, imm: 1 }, Move { dst: 11, src: 1 }, Move { dst: 12, src: 2 }, Call { dst: 7, at: 8, n: 3, args: &[9, 11, 12] },
        Global { dst: 10, k: 0 }, SubImm { dst: 11, a: 1, imm: 1 }, Move { dst: 13, src: 2 }, Move { dst: 14, src: 0 }, Call { dst: 9, at: 10, n: 3, args: &[11, 13, 14] },
        Global { dst: 12, k: 0 }, SubImm { dst: 13, a: 2, imm: 1 }, Move { dst: 15, src: 0 }, Move { dst: 16, src: 1 }, Call { dst: 11, at: 12, n: 3, args: &[13, 15, 16] },
        Tail { at: 6, n: 3, args: &[7, 9, 11] }];
    pub static LOOP: &[I] = &[EqImm { dst: 3, a: 0, imm: 0 }, JumpUnless { cond: 3, by: 2 }, Return { src: 1 }, Free { dst: 5, i: 0 }, ReadCell { dst: 5, cell: 5 }, SubImm { dst: 6, a: 0, imm: 1 }, Add { dst: 8, a: 1, b: 0 }, Tail { at: 5, n: 2, args: &[6, 8] }];
}
mod kernels_next { use super::next::I::{self, *};
    pub static FIB: &[I] = &[LtImm { dst: 1, a: 0, imm: 2 }, JumpUnless { cond: 1, by: 2 }, Return { src: 0 }, Global { dst: 2, k: 0 }, SubImm { dst: 3, a: 0, imm: 1 }, Call { dst: 1, at: 2, n: 1, args: () },
        Global { dst: 2, k: 0 }, SubImm { dst: 3, a: 0, imm: 2 }, Call { dst: 2, at: 2, n: 1, args: () }, Add { dst: 1, a: 1, b: 2 }, Return { src: 1 }];
    pub static TAK: &[I] = &[Lt { dst: 3, a: 1, b: 0 }, TestJumpUnless { a: 3, by: 2 }, Return { src: 2 }, Global { dst: 3, k: 0 },
        Global { dst: 4, k: 0 }, SubImm { dst: 5, a: 0, imm: 1 }, Move { dst: 6, src: 1 }, Move { dst: 7, src: 2 }, Call { dst: 4, at: 4, n: 3, args: () },
        Global { dst: 5, k: 0 }, SubImm { dst: 6, a: 1, imm: 1 }, Move { dst: 7, src: 2 }, Move { dst: 8, src: 0 }, Call { dst: 5, at: 5, n: 3, args: () },
        Global { dst: 6, k: 0 }, SubImm { dst: 7, a: 2, imm: 1 }, Move { dst: 8, src: 0 }, Move { dst: 9, src: 1 }, Call { dst: 6, at: 6, n: 3, args: () },
        Tail { at: 3, n: 3, args: () }];
    pub static LOOP: &[I] = &[EqImm { dst: 2, a: 0, imm: 0 }, JumpUnless { cond: 2, by: 2 }, Return { src: 1 }, Free { dst: 2, i: 0 }, ReadCell { dst: 2, cell: 2 }, SubImm { dst: 3, a: 0, imm: 1 }, Add { dst: 4, a: 1, b: 0 }, Tail { at: 2, n: 2, args: () }];
}
fn main() { unsafe {
    let a: Vec<String> = std::env::args().collect(); let n: i64 = a[3].parse().unwrap(); let reps: u64 = a[4].parse().unwrap();
    match (a[1].as_str(), a[2].as_str()) {
        ("same", "fib") => same::go("fib", n, reps, kernels_same::FIB, 13), ("same", "tak") => same::go("tak", n, reps, kernels_same::TAK, 17), ("same", "loop") => same::go("loop", n, reps, kernels_same::LOOP, 12),
        ("next", "fib") => next::go("fib", n, reps, kernels_next::FIB, 4), ("next", "tak") => next::go("tak", n, reps, kernels_next::TAK, 10), ("next", "loop") => next::go("loop", n, reps, kernels_next::LOOP, 5),
        ("wide", "fib") => wide::go("fib", n, reps, kernels_wide::FIB, 13), ("wide", "tak") => wide::go("tak", n, reps, kernels_wide::TAK, 17), ("wide", "loop") => wide::go("loop", n, reps, kernels_wide::LOOP, 12),
        _ => panic!("same|next|wide  fib|tak|loop  N  REPS"),
    }
} }
