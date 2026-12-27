//! continuation_toy.rs: what a VM continuation costs today and what it
//! costs as stage 4e builds it, in a model small enough to compare the two
//! (PRD/GC_PRD.md §13, K15 and decision 18; stage 4e, #941). Not Patina's
//! code: a model of it, re-modelled at 4e.1 on the frames #908 left.
//!
//! - **T, today's capture** (`patina-vm` at `1b1baee3`): one buffer of
//!   words, each frame a five-word header (ret, link as a distance with a
//!   run flag, code, meta as pc and return register, closure) and then its
//!   registers; a side vector holding an `Rc` of each run of code, a run
//!   being consecutive frames of one code object, taken back when a run of
//!   the same code starts where a spent one was. A capture copies the
//!   words in one run of stores (`FrameStack::copy`), clones the side
//!   vector's live runs, the wind, prompt and handler vectors and the
//!   re-entry slice, walks the copy's frames under their liveness maps and
//!   clears the dead registers and the hole (`retire_snapshot`), puts the
//!   snapshot in an `Rc` in an `FxHashMap` side table and allocates a heap
//!   ref object charged the snapshot's bytes (`alloc_vm_continuation`). An
//!   arrival copies the words back and clones the runs and the extents.
//! - **A, design A as 4e.5 builds it** (decision 18's interim shape, ruled
//!   2026-11-28): frames hold a reference to a code descriptor instead of
//!   an address and a side vector (4e.2), so a push and a pop do no run
//!   bookkeeping and a pop reads its caller's descriptor; a capture copies
//!   the words into one arena object, the same dead-slot pass reads each
//!   frame's map through its descriptor and sets the descriptor's escaped
//!   bit (4e.3's walk), and the winds, prompts and handlers are separate
//!   heap vectors, one shared empty object when there are none (4e.4). No
//!   side table, no `Rc`. An arrival copies the words back and reads the
//!   extent vectors into the live stacks.
//! - **C′, segmented chunks thawed lazily,** is the 2026-10-07 model, kept
//!   as it was for K15 in `mod k15` with that model's 24-byte frames and
//!   its own T and A (run with the argument `k15`).
//!
//! Each workload is the shape of one of the capture probes in
//! `crates/patina-tests/bench_programs/gc/targets.json`, and has a twin
//! that does the same work without capturing, as the probe's twin does.
//! Each line reports the best of seven runs, in ns per operation of the
//! probe less its twin, and the bytes allocated per operation; the
//! retention line reports the bytes live per kept capture. The A/T column
//! is the expectation that the capture targets reported beside each probe's
//! cycles until 2026-12-27, when their basis moved to a build that has A:
//! not a gate, since the model's descriptor read may be cheaper than
//! 4e.2's real one (ruling 5 on #782, 2026-11-28).
//!
//! A standalone file, not a workspace member: it needs only the standard
//! library. Build and run:
//!   rustc --edition 2021 -C opt-level=3 -o /tmp/continuation_toy scripts/gc_probes/continuation_toy.rs
//!   /tmp/continuation_toy          # T and A
//!   /tmp/continuation_toy k15      # the 2026-10-07 model, with C′
//!
//! Result, Apple M4 Pro, macOS 27.2, 2026-11-29 (about 9 s a run), ns per
//! operation over the twin in one run, and A/T's range over four:
//! - at depth A is T within the model's noise, because today's capture
//!   already is design A's copy and pass (#906, #908): `samedepth1000`
//!   2,957 and 2,935 ns (A/T 0.98–0.99), `ctakdeep` 0.99–1.01,
//!   `escape1000` 0.95–0.98, `pingpong1000` 0.99–1.03, a capture under a
//!   wind and a handler 1.00–1.02;
//! - shallow captures, whose frames alternate procedures so that each
//!   starts a run of today's side vector, lose today's fixed part and the
//!   `Rc` a run: `ctak` 197 and 107 ns (0.44–0.55), `fibc` 305 and 122 ns
//!   (0.39–0.48), and 350–390 fewer bytes a capture;
//! - re-entry and composition: `compose100` 0.81–0.86, `abort100`
//!   0.86–0.97, `reenter1000` 0.81–1.35, the last the noisiest row;
//! - a call and its return between two procedures, today's run
//!   bookkeeping against A's descriptor reads: 1.00–1.01;
//! - retained per kept capture at depth 100: 6,739 and 6,529 B.
//!
//! The 2026-10-07 model (`k15`) read a capture in a same-depth loop at
//! depth 1,000 as T 5.4 us, A 1.5 us and C′ 61 ns; its T cloned a
//! `Vec<CallFrame>` with an `Rc` a frame and had no single word copy.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

/// rustc-hash's FxHasher, the hash of the VM's side tables.
#[derive(Default, Clone, Copy)]
struct FxHasher(u64);
impl std::hash::Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(b as u64);
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}
type FxHashMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<FxHasher>>;

struct Counting;
static ALLOCATED: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ALLOCATED.fetch_add(l.size(), Relaxed);
        LIVE.fetch_add(l.size(), Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static GLOBAL: Counting = Counting;

type TV = u64;
const NULL: TV = 0x2;
const RETIRED: TV = 0x1A;
const HEADER: usize = 5;
// A header word's place below its frame's first register, as in
// frame_stack.rs.
const LINK: usize = 4;
const CODE: usize = 3;
const META: usize = 2;
// Bit 59 of the payload, bit 62 of the word, as in frame_stack.rs.
const RUN_FLAG: u64 = 1 << 59;
const NREGS_SHIFT: u32 = 32;

/// A code object: its register count and a liveness map per pc (#906).
struct Code {
    num_regs: u16,
    maps: Vec<Vec<u64>>,
}

/// The procedures a workload's frames run: `deep`, the recursion every
/// probe sits under, and a few small ones above it.
fn make_codes() -> Vec<Code> {
    (0..6)
        .map(|i| {
            let n = 3 + (i % 4) as u16;
            Code {
                num_regs: n,
                maps: (0..16).map(|pc| vec![if pc % 3 == 0 { 0b011 } else { 0b1111_1111 }]).collect(),
            }
        })
        .collect()
}

fn link_word(distance: usize, nregs: u16, run: bool) -> u64 {
    ((distance as u64) | ((nregs as u64) << NREGS_SHIFT) | if run { RUN_FLAG } else { 0 }) << 3
}
fn link_distance(w: u64) -> usize {
    ((w >> 3) & 0xFFFF_FFFF) as usize
}
fn link_nregs(w: u64) -> usize {
    (((w >> 3) >> NREGS_SHIFT) & 0xFFFF) as usize
}
fn link_run(w: u64) -> bool {
    (w >> 3) & RUN_FLAG != 0
}

/// The dead-slot pass both designs run over a copy: each frame, top
/// first, against the map at its pc, clearing what the map does not keep.
/// `visit` is handed each frame's code word: A reads the descriptor
/// through it and sets its escaped bit. The walk stops at the outermost
/// frame, whose caller is not in the copy (a delimited capture's slice) or
/// is not there (the stack's bottom).
#[inline(always)]
fn retire(words: &mut [TV], mut base: usize, top_pc: usize, codes: &[Code], mut visit: impl FnMut(usize)) {
    let mut pc = top_pc;
    while base >= HEADER {
        let link = words[base - LINK];
        let code = words[base - CODE] as usize;
        visit(code);
        let nregs = link_nregs(link);
        if let Some(map) = codes[code].maps.get(pc) {
            for r in 0..nregs {
                if map[r / 64] & (1 << (r % 64)) == 0 {
                    words[base + r] = RETIRED;
                }
            }
        }
        let distance = link_distance(link);
        if distance + HEADER > base {
            break;
        }
        base -= distance;
        pc = (words[base - META] >> 3) as usize & 0xFFFF;
    }
}

trait Machine {
    fn push(&mut self, code: usize, ret: u16);
    fn pop(&mut self);
    fn touch(&mut self, v: TV);
    fn top_r0(&self) -> TV;
    fn capture(&mut self, deliver: u16) -> usize;
    fn invoke(&mut self, h: usize, v: TV);
    fn drop_handle(&mut self, h: usize);
    /// A delimited capture of the frames above byte depth `from`, cut off
    /// the live stack (an abort to a prompt there, which hands its handler
    /// the continuation).
    fn abort_capture(&mut self, from: usize) -> usize;
    /// Append a delimited continuation's frames to the live stack.
    fn compose(&mut self, h: usize, v: TV);
    fn depth_words(&self) -> usize;
    fn enter_extent(&mut self);
    fn leave_extent(&mut self);
}

// ───────────────────────── the stack both designs share ─────────────────────────

/// The live stack's words and the top frame's registers' index, and the
/// top frame's pc, which its header does not hold (frame_stack.rs).
struct Words {
    words: Vec<TV>,
    base: usize,
    pc: usize,
}
impl Words {
    fn new() -> Self {
        Words { words: Vec::with_capacity(1 << 20), base: 0, pc: 0 }
    }
    #[inline(always)]
    fn push(&mut self, code: usize, nregs: u16, ret: u16, run: bool) {
        if self.base >= HEADER {
            let b = self.base;
            self.words[b - META] = ((self.pc as u64) | ((ret as u64) << NREGS_SHIFT)) << 3;
        }
        let at = self.words.len();
        let base = at + HEADER;
        let distance = if self.base >= HEADER { base - self.base } else { HEADER };
        self.words.extend_from_slice(&[0, link_word(distance, nregs, run), code as u64, 0, NULL]);
        self.words.resize(base + nregs as usize, NULL);
        self.words[base] = (at as u64) << 3;
        self.base = base;
        self.pc = 1 + code;
    }
    /// Pop the top frame: whether it started a run, and its caller's code.
    #[inline(always)]
    fn pop(&mut self) -> (bool, usize) {
        let b = self.base;
        let link = self.words[b - LINK];
        self.words.truncate(b - HEADER);
        let distance = link_distance(link);
        self.base = if b == HEADER { 0 } else { b - distance };
        if self.base >= HEADER {
            self.pc = (self.words[self.base - META] >> 3) as usize & 0xFFFF;
            (link_run(link), self.words[self.base - CODE] as usize)
        } else {
            (link_run(link), usize::MAX)
        }
    }
}

// ───────────────────────── T: today's capture ─────────────────────────

/// A wind record, as core's `WindRecord`: its id, thunks and the handlers
/// in place where it was made, an `Rc` slice shared with the live stack.
#[derive(Clone)]
struct WindT {
    _id: u64,
    _before: TV,
    _after: TV,
    _handlers: Rc<[[u64; 2]]>,
}
/// A snapshot: `VmContinuation`'s fields.
#[allow(dead_code)]
struct ContT {
    words: Vec<TV>,
    codes: Vec<Rc<Code>>,
    runs: usize,
    base: usize,
    pc: usize,
    winds: Vec<WindT>,
    prompts: Vec<[u64; 6]>,
    handlers: Vec<[u64; 2]>,
    deliver: u16,
    reentry: Rc<[u64]>,
}
impl ContT {
    fn payload_bytes(&self) -> usize {
        2 * 8 + std::mem::size_of::<Self>()
            + self.words.capacity() * 8
            + self.codes.capacity() * 8
            + self.winds.capacity() * std::mem::size_of::<WindT>()
            + self.prompts.capacity() * 48
            + self.handlers.capacity() * 16
            + self.reentry.len() * 8
    }
}
/// The heap's ref object: an id and the bytes charged.
struct RefObject {
    _id: u64,
    _bytes: usize,
}
struct MT {
    store_codes: Vec<Rc<Code>>,
    stack: Words,
    codes: Vec<Rc<Code>>,
    runs: usize,
    top_code: usize,
    winds: Vec<WindT>,
    prompts: Vec<[u64; 6]>,
    handlers: Vec<[u64; 2]>,
    reentry: Rc<[u64]>,
    store: FxHashMap<u64, Rc<ContT>>,
    delimited: FxHashMap<u64, Rc<ContT>>,
    refs: Slots<RefObject>,
    next: u64,
    plain: Vec<Code>,
}
impl MT {
    fn new(codes: &[Code]) -> Self {
        let rc: Vec<Rc<Code>> =
            codes.iter().map(|c| Rc::new(Code { num_regs: c.num_regs, maps: c.maps.clone() })).collect();
        MT {
            store_codes: rc,
            stack: Words::new(),
            codes: Vec::new(),
            runs: 0,
            top_code: usize::MAX,
            winds: Vec::new(),
            prompts: Vec::new(),
            handlers: Vec::new(),
            reentry: Rc::from(Vec::new()),
            store: FxHashMap::default(),
            delimited: FxHashMap::default(),
            refs: Slots::new(),
            next: 0,
            plain: codes.iter().map(|c| Code { num_regs: c.num_regs, maps: c.maps.clone() }).collect(),
        }
    }
    fn snapshot(&self, from: usize, deliver: u16) -> ContT {
        // The runs the slice holds: today's `stack_above` keeps those of
        // its frames; at a whole capture, all the live ones.
        let codes = if from == 0 { self.codes[..self.runs].to_vec() } else { vec![self.codes[self.runs - 1].clone()] };
        let runs = codes.len();
        ContT {
            words: self.stack.words[from..].to_vec(),
            codes,
            runs,
            base: self.stack.base - from,
            pc: self.stack.pc,
            winds: self.winds.clone(),
            prompts: self.prompts.clone(),
            handlers: self.handlers.clone(),
            deliver,
            reentry: self.reentry.clone(),
        }
    }
    fn alloc(&mut self, mut c: ContT, delimited: bool) -> usize {
        let hole = c.base + c.deliver as usize;
        retire(&mut c.words, c.base, c.pc, &self.plain, |_| {});
        c.words[hole] = RETIRED;
        let bytes = c.payload_bytes();
        let id = self.next;
        self.next += 1;
        let h = self.refs.put(RefObject { _id: id, _bytes: bytes });
        if delimited { self.delimited.insert(h as u64, Rc::new(c)) } else { self.store.insert(h as u64, Rc::new(c)) };
        h
    }
}
impl Machine for MT {
    fn push(&mut self, c: usize, ret: u16) {
        let code = &self.store_codes[c];
        let run = self.top_code != c;
        if run {
            // A run of the same code where a spent one was takes it back.
            if self.codes.len() > self.runs && Rc::ptr_eq(&self.codes[self.runs], code) {
            } else {
                self.codes.truncate(self.runs);
                self.codes.push(code.clone());
            }
            self.runs += 1;
        }
        let nregs = code.num_regs;
        self.stack.push(c, nregs, ret, run);
        self.top_code = c;
    }
    fn pop(&mut self) {
        let (run, caller) = self.stack.pop();
        if run {
            self.runs -= 1;
        }
        self.top_code = caller;
    }
    fn touch(&mut self, v: TV) {
        let b = self.stack.base;
        self.stack.words[b + 1] = v;
    }
    fn top_r0(&self) -> TV {
        self.stack.words[self.stack.base]
    }
    fn capture(&mut self, deliver: u16) -> usize {
        let c = self.snapshot(0, deliver);
        self.alloc(c, false)
    }
    fn invoke(&mut self, h: usize, v: TV) {
        let c = self.store.get(&(h as u64)).unwrap().clone();
        self.stack.words.clear();
        self.stack.words.extend_from_slice(&c.words);
        self.codes.truncate(c.runs);
        let kept = self.codes.len();
        self.codes.clone_from_slice(&c.codes[..kept]);
        self.codes.extend_from_slice(&c.codes[kept..c.runs]);
        self.runs = c.runs;
        self.stack.base = c.base;
        self.stack.pc = c.pc;
        self.top_code = self.stack.words[c.base - CODE] as usize;
        self.winds = c.winds.clone();
        self.prompts = c.prompts.clone();
        self.handlers = c.handlers.clone();
        let b = self.stack.base;
        self.stack.words[b + c.deliver as usize] = v;
    }
    fn drop_handle(&mut self, h: usize) {
        if self.store.remove(&(h as u64)).is_none() {
            self.delimited.remove(&(h as u64));
        }
        self.refs.take(h);
    }
    fn abort_capture(&mut self, from: usize) -> usize {
        let c = self.snapshot(from, 2);
        let h = self.alloc(c, true);
        while self.stack.words.len() > from {
            self.pop();
        }
        h
    }
    fn compose(&mut self, h: usize, v: TV) {
        let c = self.delimited.get(&(h as u64)).unwrap().clone();
        let at = self.stack.words.len();
        let below = self.stack.base;
        self.stack.words[below - META] = ((self.stack.pc as u64) | (2 << NREGS_SHIFT)) << 3;
        self.stack.words.extend_from_slice(&c.words);
        self.codes.truncate(self.runs);
        self.codes.extend_from_slice(&c.codes[..c.runs]);
        self.runs = self.codes.len();
        let outer = at + HEADER;
        let link = self.stack.words[outer - LINK];
        self.stack.words[outer - LINK] = link_word(outer - below, link_nregs(link) as u16, true);
        self.stack.base = at + c.base;
        self.stack.pc = c.pc;
        self.top_code = self.stack.words[self.stack.base - CODE] as usize;
        let b = self.stack.base;
        self.stack.words[b + c.deliver as usize] = v;
    }
    fn depth_words(&self) -> usize {
        self.stack.words.len()
    }
    fn enter_extent(&mut self) {
        let handlers: Rc<[[u64; 2]]> = Rc::from(self.handlers.clone());
        self.winds.push(WindT { _id: self.next, _before: NULL, _after: NULL, _handlers: handlers });
        self.handlers.push([NULL, self.stack.words.len() as u64]);
    }
    fn leave_extent(&mut self) {
        self.winds.pop();
        self.handlers.pop();
    }
}

// ───────────────────────── A: design A as 4e.5 builds it ─────────────────────────

/// A code descriptor (4e.2): the code body's fields, and the escaped bit
/// a capture sets (4e.3).
struct Descriptor {
    code: Code,
    escaped: Cell<bool>,
}
/// A wind record of the VM's own (D5): handlers as a heap vector's index.
#[derive(Clone, Copy)]
struct WindA {
    _id: u64,
    _before: TV,
    _after: TV,
    _handlers: u32,
}
/// The continuation object: one arena object of words, and its extents
/// as references to heap vectors, 0 the shared empty one.
#[allow(dead_code)]
struct ContA {
    words: Box<[TV]>,
    base: usize,
    pc: usize,
    deliver: u16,
    winds: u32,
    prompts: u32,
    handlers: u32,
}
enum Extent {
    Winds(Box<[WindA]>),
    Prompts(Box<[[u64; 6]]>),
    Handlers(Box<[[u64; 2]]>),
}
struct MA {
    descriptors: Vec<Descriptor>,
    stack: Words,
    top: usize,
    winds: Vec<WindA>,
    prompts: Vec<[u64; 6]>,
    handlers: Vec<[u64; 2]>,
    conts: Slots<ContA>,
    extents: Slots<Extent>,
    plain: Vec<Code>,
}
impl MA {
    fn new(codes: &[Code]) -> Self {
        let mut extents = Slots::new();
        extents.put(Extent::Handlers(Box::new([]))); // 0: the shared empty extent
        MA {
            descriptors: codes
                .iter()
                .map(|c| Descriptor { code: Code { num_regs: c.num_regs, maps: c.maps.clone() }, escaped: Cell::new(false) })
                .collect(),
            stack: Words::new(),
            top: usize::MAX,
            winds: Vec::new(),
            prompts: Vec::new(),
            handlers: Vec::new(),
            conts: Slots::new(),
            extents,
            plain: codes.iter().map(|c| Code { num_regs: c.num_regs, maps: c.maps.clone() }).collect(),
        }
    }
    fn object(&mut self, from: usize, deliver: u16) -> usize {
        let mut words: Box<[TV]> = self.stack.words[from..].into();
        let base = self.stack.base - from;
        let descriptors = &self.descriptors;
        retire(&mut words, base, self.stack.pc, &self.plain, |code| {
            // The descriptor-reference read, and the escape marking.
            let d = black_box(&descriptors[code]);
            if !d.escaped.get() {
                d.escaped.set(true);
            }
        });
        words[base + deliver as usize] = RETIRED;
        // One heap vector a non-empty extent, copied once from the live
        // stack, as 4e.4 writes them.
        let extents = &mut self.extents;
        let w = if self.winds.is_empty() { 0 } else { extents.put(Extent::Winds(self.winds.as_slice().into())) as u32 };
        let p = if self.prompts.is_empty() { 0 } else { extents.put(Extent::Prompts(self.prompts.as_slice().into())) as u32 };
        let hd =
            if self.handlers.is_empty() { 0 } else { extents.put(Extent::Handlers(self.handlers.as_slice().into())) as u32 };
        self.conts.put(ContA { words, base, pc: self.stack.pc, deliver, winds: w, prompts: p, handlers: hd })
    }
    fn read_extents(&mut self, w: u32, p: u32, hd: u32) {
        self.winds.clear();
        self.prompts.clear();
        self.handlers.clear();
        if w != 0 {
            if let Extent::Winds(x) = self.extents.get(w as usize) {
                self.winds.extend_from_slice(x);
            }
        }
        if p != 0 {
            if let Extent::Prompts(x) = self.extents.get(p as usize) {
                self.prompts.extend_from_slice(x);
            }
        }
        if hd != 0 {
            if let Extent::Handlers(x) = self.extents.get(hd as usize) {
                self.handlers.extend_from_slice(x);
            }
        }
    }
}
impl Machine for MA {
    fn push(&mut self, c: usize, ret: u16) {
        // The frame's code word is the descriptor; entry reads it.
        let nregs = black_box(&self.descriptors[c]).code.num_regs;
        self.stack.push(c, nregs, ret, false);
        self.top = c;
    }
    fn pop(&mut self) {
        let (_, caller) = self.stack.pop();
        if caller != usize::MAX {
            // The return refreshes the running descriptor (D3).
            black_box(&self.descriptors[caller]);
        }
        self.top = caller;
    }
    fn touch(&mut self, v: TV) {
        let b = self.stack.base;
        self.stack.words[b + 1] = v;
    }
    fn top_r0(&self) -> TV {
        self.stack.words[self.stack.base]
    }
    fn capture(&mut self, deliver: u16) -> usize {
        self.object(0, deliver)
    }
    fn invoke(&mut self, h: usize, v: TV) {
        let c = self.conts.get(h);
        let (base, pc, deliver, w, p, hd) = (c.base, c.pc, c.deliver, c.winds, c.prompts, c.handlers);
        self.stack.words.clear();
        self.stack.words.extend_from_slice(&self.conts.get(h).words);
        self.stack.base = base;
        self.stack.pc = pc;
        self.top = black_box(self.stack.words[base - CODE] as usize);
        self.read_extents(w, p, hd);
        self.stack.words[base + deliver as usize] = v;
    }
    fn drop_handle(&mut self, h: usize) {
        let c = self.conts.get(h);
        let (w, p, hd) = (c.winds, c.prompts, c.handlers);
        for e in [w, p, hd] {
            if e != 0 {
                self.extents.take(e as usize);
            }
        }
        self.conts.take(h);
    }
    fn abort_capture(&mut self, from: usize) -> usize {
        let h = self.object(from, 2);
        while self.stack.words.len() > from {
            self.pop();
        }
        h
    }
    fn compose(&mut self, h: usize, v: TV) {
        let at = self.stack.words.len();
        let below = self.stack.base;
        self.stack.words[below - META] = ((self.stack.pc as u64) | (2 << NREGS_SHIFT)) << 3;
        let (base, pc, deliver) = {
            let c = self.conts.get(h);
            (c.base, c.pc, c.deliver)
        };
        self.stack.words.extend_from_slice(&self.conts.get(h).words);
        let outer = at + HEADER;
        let link = self.stack.words[outer - LINK];
        self.stack.words[outer - LINK] = link_word(outer - below, link_nregs(link) as u16, false);
        self.stack.base = at + base;
        self.stack.pc = pc;
        self.top = self.stack.words[self.stack.base - CODE] as usize;
        let b = self.stack.base;
        self.stack.words[b + deliver as usize] = v;
    }
    fn depth_words(&self) -> usize {
        self.stack.words.len()
    }
    fn enter_extent(&mut self) {
        let hd = if self.handlers.is_empty() {
            0
        } else {
            self.extents.put(Extent::Handlers(self.handlers.as_slice().into())) as u32
        };
        self.winds.push(WindA { _id: 0, _before: NULL, _after: NULL, _handlers: hd });
        self.handlers.push([NULL, self.stack.words.len() as u64]);
    }
    fn leave_extent(&mut self) {
        if let Some(w) = self.winds.pop() {
            if w._handlers != 0 {
                self.extents.take(w._handlers as usize);
            }
        }
        self.handlers.pop();
    }
}

struct Slots<T> {
    v: Vec<Option<T>>,
    free: Vec<usize>,
}
impl<T> Slots<T> {
    fn new() -> Self {
        Slots { v: Vec::new(), free: Vec::new() }
    }
    fn put(&mut self, t: T) -> usize {
        if let Some(i) = self.free.pop() {
            self.v[i] = Some(t);
            i
        } else {
            self.v.push(Some(t));
            self.v.len() - 1
        }
    }
    fn get(&self, i: usize) -> &T {
        self.v[i].as_ref().unwrap()
    }
    fn take(&mut self, i: usize) {
        self.v[i] = None;
        self.free.push(i);
    }
}

// ───────────────────────── workloads, each with its twin ─────────────────────────
const DST: u16 = 2;
const DEEP: usize = 0;
const LAMBDA: usize = 1;

fn descend<M: Machine + ?Sized>(m: &mut M, d: usize) {
    for _ in 0..d {
        m.push(DEEP, DST);
    }
}

/// samedepth1000: a loop under `d` frames, a call/cc of a lambda each
/// iteration, the continuation dropped. The twin calls the lambda.
fn same_depth<M: Machine + ?Sized>(m: &mut M, d: usize, n: usize, capture: bool, extents: bool) -> u64 {
    descend(m, d);
    if extents {
        m.enter_extent();
    }
    let mut acc = 0;
    for it in 0..n {
        m.push(LAMBDA, DST);
        if capture {
            let h = m.capture(DST);
            m.drop_handle(h);
        }
        m.touch(it as TV);
        m.pop();
        acc += m.top_r0();
    }
    if extents {
        m.leave_extent();
    }
    acc
}

/// Push `frames` frames whose code changes at every frame, as ctak's and
/// fibc's procedures and lambdas alternate: each starts a run of its own
/// on today's stack.
fn alternate<M: Machine + ?Sized>(m: &mut M, frames: usize) {
    for i in 0..frames {
        m.push(1 + i % 4, DST);
    }
}

/// escape1000, ctakdeep, ctak, fibc: under `d` frames of one procedure and
/// `alt` of alternating ones, capture, call `dive` frames deeper, and leave
/// by the continuation. The twin returns through them.
fn escape<M: Machine + ?Sized>(m: &mut M, d: usize, alt: usize, dive: usize, n: usize, capture: bool) -> u64 {
    // escape1000's dive is one procedure; ctak's and fibc's alternate.
    let alternating = alt > 0;
    descend(m, d);
    alternate(m, alt);
    let mut acc = 0;
    for it in 0..n {
        let h = if capture { Some(m.capture(DST)) } else { None };
        m.push(LAMBDA, DST);
        for i in 0..dive {
            m.push(if alternating { 2 + i % 3 } else { 2 }, DST);
        }
        match h {
            Some(h) => {
                m.invoke(h, it as TV);
                m.drop_handle(h);
            }
            None => {
                for _ in 0..dive + 1 {
                    m.pop();
                }
            }
        }
        acc += m.top_r0();
    }
    acc
}

/// pingpong1000: two coroutines over `d` frames switching by full
/// continuations; the twin's switch captures nothing.
fn pingpong<M: Machine + ?Sized>(m: &mut M, d: usize, n: usize, capture: bool) -> u64 {
    descend(m, d);
    m.push(3, DST);
    let mut other = if capture { Some(m.capture(DST)) } else { None };
    m.push(4, DST);
    let mut acc = 0;
    for it in 0..n {
        m.push(LAMBDA, DST);
        if let Some(o) = other {
            let me = m.capture(DST);
            m.invoke(o, it as TV);
            m.drop_handle(o);
            other = Some(me);
        } else {
            m.touch(it as TV);
        }
        // `switch!` returns, on whichever coroutine's stack it is now.
        m.pop();
        acc += m.top_r0();
    }
    if let Some(o) = other {
        m.drop_handle(o);
    }
    acc
}

/// reenter1000: one capture 10 frames above `d`, re-entered n times, each
/// time returning through the 10. The twin returns through them once and
/// then loops at the bottom, as the probe's twin does.
fn reenter<M: Machine + ?Sized>(m: &mut M, d: usize, n: usize, capture: bool) -> u64 {
    descend(m, d);
    for _ in 0..10 {
        m.push(2, DST);
    }
    let h = if capture { Some(m.capture(DST)) } else { None };
    let mut acc = 0;
    for it in 0..n {
        match h {
            Some(h) => m.invoke(h, it as TV),
            None if it > 0 => {
                m.touch(it as TV);
                acc += m.top_r0();
                continue;
            }
            None => {}
        }
        for _ in 0..10 {
            m.pop();
        }
        acc += m.top_r0();
    }
    if let Some(h) = h {
        m.drop_handle(h);
    }
    acc
}

/// abort100: 100 frames under a prompt, cut by an abort that hands its
/// handler the delimited continuation; the twin returns through them.
fn abort<M: Machine + ?Sized>(m: &mut M, n: usize, capture: bool) -> u64 {
    m.push(3, DST);
    let mut acc = 0;
    for _ in 0..n {
        let from = m.depth_words();
        descend(m, 100);
        if capture {
            let h = m.abort_capture(from);
            m.drop_handle(h);
        } else {
            for _ in 0..100 {
                m.pop();
            }
        }
        acc += m.top_r0();
    }
    acc
}

/// compose100: one 100-frame delimited continuation applied n times, each
/// application returning through its frames; the twin calls a procedure.
fn compose<M: Machine + ?Sized>(m: &mut M, n: usize, capture: bool) -> u64 {
    m.push(3, DST);
    let from = m.depth_words();
    descend(m, 100);
    let h = m.abort_capture(from);
    let mut acc = 0;
    for it in 0..n {
        if capture {
            m.compose(h, it as TV);
            for _ in 0..100 {
                m.pop();
            }
        } else {
            m.push(LAMBDA, DST);
            m.pop();
        }
        acc += m.top_r0();
    }
    m.drop_handle(h);
    acc
}

/// retained-continuations: captures at depth 100, the last 1,000 kept in
/// a ring; the twin keeps nothing. Returns the bytes live per kept
/// capture at the end.
fn retained<M: Machine + ?Sized>(m: &mut M, n: usize, capture: bool) -> u64 {
    let mut ring = vec![usize::MAX; 1000];
    for i in 0..n {
        descend(m, 100);
        if capture {
            let h = m.capture(DST);
            let slot = &mut ring[i % 1000];
            if *slot != usize::MAX {
                m.drop_handle(*slot);
            }
            *slot = h;
        }
        for _ in 0..100 {
            m.pop();
        }
    }
    let live = LIVE.load(Relaxed) as u64;
    for h in ring {
        if h != usize::MAX {
            m.drop_handle(h);
        }
    }
    live
}

/// Best of seven: ns and bytes allocated per op of `f`.
fn time<M: Machine>(mk: &impl Fn() -> M, f: &impl Fn(&mut M) -> u64, ops: usize) -> (f64, f64) {
    let mut best = f64::MAX;
    let mut alloc = 0;
    for _ in 0..7 {
        let mut m = mk();
        m.push(5, DST); // the outer frame
        let a0 = ALLOCATED.load(Relaxed);
        let t = Instant::now();
        black_box(f(&mut m));
        best = best.min(t.elapsed().as_secs_f64());
        alloc = ALLOCATED.load(Relaxed) - a0;
    }
    (best * 1e9 / ops as f64, alloc as f64 / ops as f64)
}

fn row(label: &str, ops: usize, codes: &[Code], probe: impl Fn(&mut dyn Machine) -> u64, twin: impl Fn(&mut dyn Machine) -> u64) {
    let mut out = Vec::new();
    for which in 0..2 {
        let mk = || -> Box<dyn Machine> { if which == 0 { Box::new(MT::new(codes)) } else { Box::new(MA::new(codes)) } };
        let (p, pb) = time(&mk, &|m: &mut Box<dyn Machine>| probe(m.as_mut()), ops);
        let (t, tb) = time(&mk, &|m: &mut Box<dyn Machine>| twin(m.as_mut()), ops);
        out.push((p - t, pb - tb, t));
    }
    let (t, a) = (out[0], out[1]);
    println!(
        "{label:<24} T {:>9.1} ns {:>9.0} B   A {:>9.1} ns {:>9.0} B   A/T {:>5.2}   (twin T {:.1} A {:.1} ns)",
        t.0, t.1, a.0, a.1, a.0 / t.0, t.2, a.2
    );
}

impl<M: Machine + ?Sized> Machine for Box<M> {
    fn push(&mut self, c: usize, r: u16) { (**self).push(c, r) }
    fn pop(&mut self) { (**self).pop() }
    fn touch(&mut self, v: TV) { (**self).touch(v) }
    fn top_r0(&self) -> TV { (**self).top_r0() }
    fn capture(&mut self, d: u16) -> usize { (**self).capture(d) }
    fn invoke(&mut self, h: usize, v: TV) { (**self).invoke(h, v) }
    fn drop_handle(&mut self, h: usize) { (**self).drop_handle(h) }
    fn abort_capture(&mut self, f: usize) -> usize { (**self).abort_capture(f) }
    fn compose(&mut self, h: usize, v: TV) { (**self).compose(h, v) }
    fn depth_words(&self) -> usize { (**self).depth_words() }
    fn enter_extent(&mut self) { (**self).enter_extent() }
    fn leave_extent(&mut self) { (**self).leave_extent() }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("k15") {
        return k15::main();
    }
    let codes = make_codes();
    let n = 20_000;
    let c = &codes;
    row("samedepth1000", n, c, |m| same_depth(m, 1000, n, true, false), |m| same_depth(m, 1000, n, false, false));
    row("escape1000", n, c, |m| escape(m, 1000, 0, 10, n, true), |m| escape(m, 1000, 0, 10, n, false));
    row("pingpong1000", 2 * n, c, |m| pingpong(m, 1000, 2 * n, true), |m| pingpong(m, 1000, 2 * n, false));
    row("ctakdeep", n, c, |m| escape(m, 1000, 18, 2, n, true), |m| escape(m, 1000, 18, 2, n, false));
    row("abort100", n, c, |m| abort(m, n, true), |m| abort(m, n, false));
    row("reenter1000", n, c, |m| reenter(m, 1000, n, true), |m| reenter(m, 1000, n, false));
    row("compose100", n, c, |m| compose(m, n, true), |m| compose(m, n, false));
    row("capture-extents1000", n, c, |m| same_depth(m, 1000, n, true, true), |m| same_depth(m, 1000, n, false, true));
    row("ctak", n, c, |m| escape(m, 0, 20, 2, n, true), |m| escape(m, 0, 20, 2, n, false));
    row("fibc", n, c, |m| escape(m, 0, 25, 1, n, true), |m| escape(m, 0, 25, 1, n, false));
    // A call and its return, between two procedures: today's run
    // bookkeeping against A's descriptor reads. Not a capture probe.
    row("call/return, no capture", 100 * n, c, |m| { descend(m, 10); for _ in 0..100 * n { m.push(LAMBDA, DST); m.pop() }; 0 }, |m| { descend(m, 10); 0 });
    // Retention: the bytes live per kept capture with the ring full.
    for which in 0..2 {
        let mut m: Box<dyn Machine> = if which == 0 { Box::new(MT::new(c)) } else { Box::new(MA::new(c)) };
        m.push(5, DST);
        let before = LIVE.load(Relaxed) as u64;
        let live = retained(&mut m, 30_000, true);
        println!("retained-continuations   {}: {:>8.0} B live per kept capture", ["T", "A"][which], (live - before) as f64 / 1000.0);
    }
}

/// The 2026-10-07 model, kept as it was for K15: 24-byte frames and no
/// dead-slot pass in its A and C′ (PRD/GC_PRD.md §13).
#[path = "continuation_toy_k15.rs"]
mod k15;
