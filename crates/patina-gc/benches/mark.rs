//! The mark microbenchmark (GC stage 5a.11, #1053): the constants of a
//! major's pause budget (`PRD/GC_PRD.md` §9.10), measured on `TestModel`
//! layouts by `MarkRegion`'s major.
//!
//! The budget is c + a·(frames in all rooted stacks) + b·(live MiB), with
//! c ≤ 1 ms, a ≤ 15 ms per million frames and b ≤ 0.35 ms per live MiB, and
//! no term in dead objects or committed heap. This measures:
//!
//! - **b**, for four shapes (§9.10's records, closures and vectors, and
//!   pairs): the slope of the pause over the live MiB, at three sizes;
//! - **a**, for frames of eight registers that a provider reports as slots,
//!   half of them values: the slope of the pause over the frames. It is
//!   the marker's share of a frame; core's walk of its own frames, under
//!   their maps, is not in it;
//! - **c**, the pause of a major with nothing live, and the fits'
//!   intercepts;
//! - the terms §9.10 rules out, which the pause still has until the
//!   post-pause work leaves it (#1057): the pause over the dead MiB a major
//!   finds, and over the committed MiB at a fixed live set.
//!
//! Run it in release, with the model:
//!
//! ```text
//! cargo bench -p patina-gc --features test-model --bench mark
//! cargo bench -p patina-gc --features test-model --bench mark -- --quick
//! ```
//!
//! `--quick` runs the smallest sizes once each, as a smoke test, and
//! `--only NAME` one part (a shape's name, `frames` or `dead`), as a
//! profiler wants; `--runs N` sets the majors timed. The timings are wall
//! time around `major`, the best of the runs after one warm-up, on one
//! thread.

use std::cell::RefCell;
use std::hint::black_box;
use std::time::{Duration, Instant};

use patina_gc::layout::KindLayout;
use patina_gc::space::blocks::BLOCK;
use patina_gc::space::{BumpBuffer, LocalAllocator};
use patina_gc::test_model::{CodeDesc, TestModel, Vector, init_headered, init_pair};
use patina_gc::vm::Mmap;
use patina_gc::{
    Address, HeapSlot, MarkRegion, Reservation, RootPass, RootProvider, RootSet, Roots,
    SlotVisitor, WeakRegistry, Word,
};

const MIB: usize = 1 << 20;
const PAIR: u64 = 0b0100;
const VECTOR: u64 = 0b0110;
const OTHER: u64 = 0b1111;

fn fixnum(n: u64) -> Word {
    Word::from_raw(n << 3)
}

/// The roots of a run: words, pinned, and frames of registers, reported a
/// frame at a time as slots.
struct Frames {
    roots: Vec<Word>,
    registers: RefCell<Vec<Word>>,
    per_frame: usize,
}

// SAFETY: it reports every word it holds, the roots pinned and the
// registers as slots of its own vector, which it keeps borrowed for the
// call; it keeps nothing of the visitor.
unsafe impl RootProvider<TestModel> for Frames {
    fn trace_roots(&self, _: RootPass, visitor: &mut dyn SlotVisitor<TestModel>) {
        for &word in &self.roots {
            visitor.pinned(word);
        }
        let mut registers = self.registers.borrow_mut();
        for frame in registers.chunks_mut(self.per_frame) {
            visitor.slots(HeapSlot::from_mut_slice(frame));
        }
    }

    fn ready(&self) -> bool {
        true
    }
}

/// A collector over a reservation of `MiB`s, with one buffer.
struct Heap {
    gc: MarkRegion<TestModel>,
    buf: BumpBuffer,
    l: LocalAllocator,
    weak: WeakRegistry,
}

impl Heap {
    fn new(mib: usize) -> Self {
        let reservation = Reservation::new_in(Box::new(Mmap), mib * MIB, mib * MIB)
            .expect("the bench's reservation");
        Self {
            gc: MarkRegion::with_reservation(reservation).expect("a collector"),
            buf: BumpBuffer::default(),
            l: LocalAllocator::default(),
            weak: WeakRegistry::default(),
        }
    }

    fn pair(&self, car: Word, cdr: Word) -> Word {
        let p = self.gc.spaces().alloc_small(&self.buf, &self.l, 16);
        // SAFETY: 16 new bytes of the spaces' data, 16-aligned, unread.
        unsafe { init_pair(p, car, cdr) };
        Word::from_raw(p.addr().get() as u64 | PAIR)
    }

    /// A new object of `kind` with a tail of `len`, its words fixnum 0.
    fn headered(&self, kind: KindLayout, tag: u64, len: usize) -> Word {
        let bytes = kind.size_for(len).expect("a size");
        let p = self.gc.spaces().alloc_small(&self.buf, &self.l, bytes);
        // SAFETY: `bytes` new bytes of the spaces' data, 16-aligned, every
        // request a multiple of 16, unread.
        unsafe { init_headered(p, kind.id, len) };
        Word::from_raw(p.addr().get() as u64 | tag)
    }

    fn set(&self, object: Word, k: usize, value: Word) {
        let at = Address::new((object.raw() & !15) as usize + 8 * k);
        self.gc.spaces().regions().slot(at).store(value);
    }

    /// A major from `frames`: its wall time.
    fn major(&mut self, frames: &Frames) -> Duration {
        let lent: [&dyn RootProvider<TestModel>; 1] = [frames];
        let set = RootSet::default();
        let roots = Roots::new(&lent, &set);
        let (buf, l) = (&self.buf, &self.l);
        let start = Instant::now();
        black_box(self.gc.major(&[(buf, l)], &roots, &mut (), &mut self.weak));
        start.elapsed()
    }

    /// The best of `runs` majors from `frames`, after one.
    fn best(&mut self, frames: &Frames, runs: usize) -> Duration {
        self.major(frames);
        (0..runs).map(|_| self.major(frames)).min().unwrap()
    }

    fn committed_mib(&self) -> f64 {
        let blocks = self.gc.spaces().pool().committed_blocks() as f64;
        blocks * BLOCK as f64 / MIB as f64
    }
}

/// A shape of live data: its name, the bytes of one object (or of one unit
/// of several), and a builder of `n` units reachable from the word it
/// answers.
struct Shape {
    name: &'static str,
    unit_bytes: usize,
    objects_per_unit: usize,
    build: fn(&Heap, usize) -> Word,
}

/// A list of pairs, each car a fixnum.
fn pairs(heap: &Heap, n: usize) -> Word {
    (0..n).fold(fixnum(0), |list, k| heap.pair(fixnum(k as u64), list))
}

/// A chain of five-word records (48 bytes): the next record, three
/// fixnums, and a field naming one shared pair.
fn records(heap: &Heap, n: usize) -> Word {
    let shared = heap.pair(fixnum(1), fixnum(2));
    (0..n).fold(fixnum(0), |next, k| {
        let r = heap.headered(Vector::LAYOUT, VECTOR, 5);
        heap.set(r, 1, next);
        heap.set(r, 2, fixnum(k as u64));
        heap.set(r, 3, fixnum(3));
        heap.set(r, 4, shared);
        heap.set(r, 5, fixnum(5));
        r
    })
}

/// A chain of closures (32 bytes): a shared code descriptor and two free
/// variables, the next closure and a fixnum.
fn closures(heap: &Heap, n: usize) -> Word {
    let code = heap.headered(CodeDesc::LAYOUT, OTHER, 0);
    (0..n).fold(fixnum(0), |next, k| {
        let c = heap.headered(Vector::LAYOUT, VECTOR, 3);
        heap.set(c, 1, code);
        heap.set(c, 2, next);
        heap.set(c, 3, fixnum(k as u64));
        c
    })
}

/// A chain of 15-element vectors (128 bytes), the first element the next
/// vector, each other a pair of its own (16 bytes).
fn vectors(heap: &Heap, n: usize) -> Word {
    (0..n).fold(fixnum(0), |next, k| {
        let v = heap.headered(Vector::LAYOUT, VECTOR, 15);
        heap.set(v, 1, next);
        for e in 2..=15 {
            heap.set(v, e, heap.pair(fixnum(k as u64), fixnum(e as u64)));
        }
        v
    })
}

const SHAPES: [Shape; 4] = [
    Shape {
        name: "pairs",
        unit_bytes: 16,
        objects_per_unit: 1,
        build: pairs,
    },
    Shape {
        name: "records",
        unit_bytes: 48,
        objects_per_unit: 1,
        build: records,
    },
    Shape {
        name: "closures",
        unit_bytes: 32,
        objects_per_unit: 1,
        build: closures,
    },
    Shape {
        name: "vectors",
        unit_bytes: 128 + 14 * 16,
        objects_per_unit: 15,
        build: vectors,
    },
];

/// The least-squares line through `points`: its slope and intercept.
fn fit(points: &[(f64, f64)]) -> (f64, f64) {
    let n = points.len() as f64;
    let (sx, sy) = points
        .iter()
        .fold((0.0, 0.0), |(sx, sy), &(x, y)| (sx + x, sy + y));
    let (mx, my) = (sx / n, sy / n);
    let (sxy, sxx) = points.iter().fold((0.0, 0.0), |(sxy, sxx), &(x, y)| {
        (sxy + (x - mx) * (y - my), sxx + (x - mx) * (x - mx))
    });
    let slope = sxy / sxx;
    (slope, my - slope * mx)
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let quick = args.iter().any(|a| a == "--quick");
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let only = value("--only");
    let part = |name: &str| only.as_deref().is_none_or(|o| o == name);
    let runs = value("--runs")
        .map(|n| n.parse().expect("--runs takes a count"))
        .unwrap_or(if quick { 1 } else { 5 });
    let live_mib: &[usize] = if quick { &[1, 2] } else { &[8, 32, 128] };
    let frame_counts: &[usize] = if quick {
        &[1_000, 10_000]
    } else {
        &[100_000, 1_000_000, 4_000_000]
    };
    let dead_mib: &[usize] = if quick { &[0, 2] } else { &[0, 64, 256] };
    let none = || Frames {
        roots: Vec::new(),
        registers: RefCell::new(Vec::new()),
        per_frame: 8,
    };

    // c: nothing live, on a fresh heap.
    let mut heap = Heap::new(64);
    let empty = heap.best(&none(), runs * 4);
    println!(
        "c: a major with nothing live: {:.1} µs (budget 1 ms)",
        empty.as_secs_f64() * 1e6
    );

    // b: each shape at each live size.
    println!();
    println!(
        "{:<9} {:>9} {:>10} {:>9} {:>11}",
        "shape", "live MiB", "objects", "pause ms", "ns/object"
    );
    let mut bs = Vec::new();
    for shape in SHAPES.iter().filter(|s| part(s.name)) {
        let mut points = Vec::new();
        for &mib in live_mib {
            let units = mib * MIB / shape.unit_bytes;
            let mut heap = Heap::new(mib * 3 + 16);
            let root = (shape.build)(&heap, units);
            let frames = Frames {
                roots: vec![root],
                ..none()
            };
            let pause = heap.best(&frames, runs);
            let marked = heap.gc.last_mark().marked_bytes as f64 / MIB as f64;
            let objects = units * shape.objects_per_unit;
            println!(
                "{:<9} {:>9.1} {:>10} {:>9.3} {:>11.2}",
                shape.name,
                marked,
                objects,
                ms(pause),
                pause.as_nanos() as f64 / objects as f64
            );
            points.push((marked, ms(pause)));
        }
        let (slope, intercept) = fit(&points);
        bs.push((shape.name, slope, intercept));
    }

    // a: frames of eight registers, half values, over a small live set.
    println!();
    let mut points = Vec::new();
    for &frames in frame_counts.iter().filter(|_| part("frames")) {
        let mut heap = Heap::new(64);
        let shared: Vec<Word> = (0..64).map(|k| heap.pair(fixnum(k), fixnum(0))).collect();
        let registers: Vec<Word> = (0..frames * 8)
            .map(|k| {
                if k % 2 == 0 {
                    shared[k / 2 % shared.len()]
                } else {
                    fixnum(k as u64)
                }
            })
            .collect();
        let roots = Frames {
            roots: Vec::new(),
            registers: RefCell::new(registers),
            per_frame: 8,
        };
        let pause = heap.best(&roots, runs);
        println!(
            "frames {:>9}: pause {:>8.3} ms, {:>6.2} ns per frame",
            frames,
            ms(pause),
            pause.as_nanos() as f64 / frames as f64
        );
        points.push((frames as f64 / 1e6, ms(pause)));
    }
    let (a, a_intercept) = fit(&points);

    // The terms §9.10 rules out: dead MiB found by a major, then committed
    // MiB at a fixed live set, the major after.
    println!();
    let live = if quick { 1 } else { 8 };
    let mut dead_points = Vec::new();
    let mut committed_points = Vec::new();
    for &dead in dead_mib.iter().filter(|_| part("dead")) {
        let mut heap = Heap::new(live * 3 + dead * 2 + 16);
        let root = pairs(&heap, live * MIB / 16);
        let frames = Frames {
            roots: vec![root],
            ..none()
        };
        heap.major(&frames);
        black_box(pairs(&heap, dead * MIB / 16));
        let finding = heap.major(&frames);
        let after = heap.best(&frames, runs);
        let committed = heap.committed_mib();
        println!(
            "dead {:>4} MiB: the major that finds it {:>8.3} ms; after, {:>8.3} ms at {:>6.1} MiB committed",
            dead,
            ms(finding),
            ms(after),
            committed
        );
        dead_points.push((dead as f64, ms(finding)));
        committed_points.push((committed, ms(after)));
    }
    let (per_dead, _) = fit(&dead_points);
    let (per_committed, _) = fit(&committed_points);

    if only.is_some() {
        return;
    }
    println!();
    println!("Against PRD §9.10's major budget:");
    for (name, slope, intercept) in &bs {
        println!(
            "  b ({name:<8}) = {slope:.3} ms per live MiB (budget 0.35), intercept {intercept:.3} ms"
        );
    }
    println!(
        "  a = {a:.2} ms per million frames of 8 registers (budget 15), intercept {a_intercept:.3} ms"
    );
    println!(
        "  c = {:.1} µs with nothing live (budget 1 ms)",
        empty.as_secs_f64() * 1e6
    );
    println!(
        "  dead term = {per_dead:.4} ms per dead MiB; committed term = {per_committed:.4} ms per committed MiB (budget: none of either)"
    );
}
