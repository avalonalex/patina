//! What compiling costs: every hot body of the study's programs, translated, compiled, copied and patched.
use crate::{
    clif,
    kernels::Installed,
    mem::{CodeMem, counters},
    parse::{Body, listing},
    translate::*,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

/// Counts what Rust allocates on this thread. Its cost is two additions a call, in every reading alike.
pub struct Counting;
thread_local! { static NOW: Cell<isize> = const { Cell::new(0) }; static PEAK: Cell<isize> = const { Cell::new(0) }; }
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let n = NOW.get() + l.size() as isize;
        NOW.set(n);
        if n > PEAK.get() {
            PEAK.set(n)
        }
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        NOW.set(NOW.get() - l.size() as isize);
        unsafe { System.dealloc(p, l) }
    }
}
#[derive(Clone, Default)]
struct One {
    program: String,
    ops: usize,
    fragments: usize,
    bytes: usize,
    relocs: usize,
    ns: Vec<u64>,
    peak: isize,
}

fn compile(c: &mut Compiler, b: &Body, form: Form, places: &Places, mem: &CodeMem) -> (usize, usize, usize) {
    let frags: Vec<Fragment> = starts(b).into_iter().map(|s| c.fragment(b, s, form, places)).collect();
    let (mut at, mut relocs) = (0, 0);
    let place: Vec<usize> = frags
        .iter()
        .map(|f| {
            let p = at;
            at = (at + f.bytes.len()).next_multiple_of(16);
            p
        })
        .collect();
    assert!(at <= mem.len);
    for (f, p) in frags.iter().zip(&place) {
        unsafe {
            let p = mem.base.add(*p);
            std::ptr::copy_nonoverlapping(f.bytes.as_ptr(), p, f.bytes.len());
            for (o, to) in &f.relocs {
                let i = frags.iter().position(|g| g.start == *to).unwrap();
                (p.add(*o as usize) as *mut u64).write_unaligned(mem.base as u64 + place[i] as u64);
                relocs += 1
            }
        }
    }
    (frags.len(), at, relocs)
}
/// `hot` has a line for each hot body: program, length, entries, executed bytecodes.
pub fn run(dir: &str, hot: &str, passes: usize) {
    let mut bodies: Vec<(String, Body)> = vec![];
    let mut missing = vec![];
    let mut taken = std::collections::HashMap::new();
    for l in std::fs::read_to_string(hot).unwrap().lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        let n: usize = w[1].parse().unwrap();
        let all = listing(&std::fs::read_to_string(format!("{dir}/{}.txt", w[0])).unwrap());
        let seen = taken.entry((w[0].to_string(), n)).or_insert(0);
        let same: Vec<Body> = all.into_iter().filter(|b| b.ops.len() == n).collect();
        let k = *seen;
        *seen += 1;
        match same.get(k).or(same.first()).cloned() {
            Some(b) => bodies.push((w[0].to_string(), b)),
            None => missing.push(format!("{} {n}", w[0])),
        }
    }
    println!(
        "{{\"bodies\":{},\"bytecodes\":{},\"missing\":{:?}}}",
        bodies.len(),
        bodies.iter().map(|b| b.1.ops.len()).sum::<usize>(),
        missing
    );
    let places = Places { desc: 0x1_2345_6780, global: Box::new(|s| 0x1_2000_0000 + s.len() as u64 * 64) };
    let mem = CodeMem::new(1 << 22);
    for single in [false, true] {
        for (name, form) in [("design", Form::DESIGN), ("nofloat", Form { floats: Floats::Exit, ..Form::DESIGN })] {
            let mut c = Compiler::new(isa(false, single, false));
            let mut out: Vec<One> = vec![One::default(); bodies.len()];
            for pass in 0..passes {
                for (i, (p, b)) in bodies.iter().enumerate() {
                    let start = NOW.get();
                    PEAK.set(start);
                    let a = counters();
                    let (f, bytes, relocs) = compile(&mut c, b, form, &places, &mem);
                    let z = counters();
                    let o = &mut out[i];
                    if pass == 0 {
                        *o = One {
                            program: p.clone(),
                            ops: b.ops.len(),
                            fragments: f,
                            bytes,
                            relocs,
                            ns: vec![],
                            peak: 0,
                        }
                    }
                    o.peak = o.peak.max(PEAK.get() - start);
                    o.ns.push(z[2] - a[2]);
                }
            }
            for o in &out {
                println!(
                    "{{\"cranelift\":\"{}\",\"alloc\":\"{}\",\"form\":\"{name}\",\"program\":\"{}\",\"ops\":{},\"fragments\":{},\"bytes\":{},\"relocs\":{},\"peak\":{},\"ns\":{:?}}}",
                    clif::NAME,
                    if single { "single_pass" } else { "backtracking" },
                    o.program,
                    o.ops,
                    o.fragments,
                    o.bytes,
                    o.relocs,
                    o.peak,
                    o.ns
                )
            }
        }
    }
    // The system's part of putting one body in place: write, make executable, clean the caches.
    let mut t = vec![];
    for _ in 0..400 {
        let a = counters();
        let m = CodeMem::new(16384);
        unsafe { std::ptr::write_bytes(m.base, 0, 4096) }
        m.seal();
        let z = counters();
        t.push(z[2] - a[2]);
        drop(Installed { entry: unsafe { std::mem::transmute(m.base) }, start: 0, mem: m })
    }
    t.sort();
    println!("{{\"cranelift\":\"{}\",\"install_ns\":{}}}", clif::NAME, t[t.len() / 2]);
}
